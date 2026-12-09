//! Operator accounts, sessions and roles (ADR-0061).
//!
//! The agent's own token stays the root credential: a caller that presents it keeps the full
//! authority it had before this module existed. This module adds a second, narrower credential —
//! an operator session — so several people can manage one node without sharing the token, and so
//! every session-backed request can be attributed and limited by role.
//!
//! Rules that keep the model honest:
//! - the role is read from the operator record on every request, never copied into the session,
//!   so a role change takes effect at the next request and never needs a re-login;
//! - a session is accepted only while it is unexpired and unrevoked, and its secret is compared
//!   in constant time against a stored hash (the secret itself is never stored);
//! - a password is stored only as PBKDF2-HMAC-SHA256 with a per-operator random salt;
//! - authorization is decided here from the method and the route, and both clients are only
//!   views of that decision (ADR-0060 decision 1).
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const FILE: &str = "operators.json";
pub const VERSION: u32 = 1;
/// Newest sessions kept; the oldest revoked or expired ones are dropped first.
pub const MAX_SESSIONS: usize = 128;
pub const MAX_OPERATORS: usize = 32;
const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Nominal session lifetime; the hard limit caps every renewal.
pub const SESSION_TTL_S: u64 = 12 * 60 * 60;
pub const SESSION_MAX_S: u64 = 7 * 24 * 60 * 60;
/// PBKDF2 work factor for a new password (OWASP 2023 guidance for PBKDF2-HMAC-SHA256).
pub const DEFAULT_ITERATIONS: u32 = 210_000;
/// Failed logins allowed before an account is locked for a while.
const MAX_FAILURES: u32 = 5;
const LOCK_BASE_S: u64 = 60;
const LOCK_MAX_S: u64 = 15 * 60;

/// Token prefix of an operator session. The root agent token has no prefix, so the two can never
/// be confused and a session token cannot be mistaken for the root credential.
pub const SESSION_PREFIX: &str = "btops_";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Read-only.
    Viewer,
    /// May run the explicitly permitted maintenance actions; no security settings, no accounts.
    Operator,
    /// Manages tunnels and servers; no security settings, no accounts.
    Administrator,
    /// Full authority: accounts, roles, Fleet membership, privileged approvals.
    Owner,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Operator => "operator",
            Role::Administrator => "administrator",
            Role::Owner => "owner",
        }
    }

    pub fn parse(value: &str) -> Option<Role> {
        match value {
            "viewer" => Some(Role::Viewer),
            "operator" => Some(Role::Operator),
            "administrator" => Some(Role::Administrator),
            "owner" => Some(Role::Owner),
            _ => None,
        }
    }
}

/// The minimum role a route needs. `None` means the route is not classified and is refused: a
/// route added later without a decision stays closed to sessions until it gets one.
pub fn required_role(method: &str, path: &str) -> Option<Role> {
    if path == "/v1/auth/whoami" || path == "/v1/auth/logout" || path == "/v1/auth/renew" {
        return Some(Role::Viewer);
    }
    if path == "/v1/operators" || path.starts_with("/v1/operators/") {
        // Accounts and roles are the owner's alone, reads included.
        return Some(Role::Owner);
    }
    // The ledger is a read view; a method it does not offer still answers 405, not 403.
    if path == "/v1/operations" || path.starts_with("/v1/operations/") {
        return Some(Role::Viewer);
    }
    // Security settings, certificates, pairing and Fleet membership stay with the owner.
    if matches!(
        path,
        "/v1/policy/apply"
            | "/v1/pki/csr/create"
            | "/v1/pki/csr/read"
            | "/v1/pki/certificate/install"
            | "/v1/pair/offer"
            | "/v1/pair/accept"
            | "/v1/pair/approve"
            | "/v1/fleet/hub/provision"
            | "/v1/fleet/hub/restart"
            | "/v1/fleet/enroll/offer"
            | "/v1/fleet/enroll/confirm"
            | "/v1/fleet/enroll/deny"
    ) {
        return Some(Role::Owner);
    }
    // Maintenance actions an administrator may run on this node.
    if matches!(
        path,
        "/v1/setup/plan"
            | "/v1/setup/preflight"
            | "/v1/setup/apply"
            | "/v1/setup/bundle/inspect"
            | "/v1/tunnel/lifecycle"
            | "/v1/tunnel/edit"
            | "/v1/tunnel/remove"
            | "/v1/desired"
            | "/v1/probe/consent"
    ) {
        return (method != "GET")
            .then_some(Role::Administrator)
            .or(Some(Role::Viewer));
    }
    if matches!(path, "/v1/verify" | "/v1/probe/run" | "/v1/diagnostics") {
        return (method != "GET")
            .then_some(Role::Operator)
            .or(Some(Role::Viewer));
    }
    // Every read route of the management API is visible to a viewer. The method is not part of
    // this check: a method a read route does not offer is answered 405 by the handler, so the
    // owner sees the same refusal it saw before roles existed.
    if matches!(
        path,
        "/v1/status"
            | "/v1/history"
            | "/v1/security"
            | "/v1/audit"
            | "/v1/engines"
            | "/v1/traffic"
            | "/v1/metrics"
            | "/v1/support"
            | "/v1/update"
            | "/v1/host/tunnels"
            | "/v1/geo"
            | "/v1/fleet/nodes"
            | "/v1/fleet/enroll"
            | "/v1/pair/status"
            | "/v1/setup/bundle"
            | "/v1/desired"
            | "/v1/probe/consent"
    ) {
        return Some(Role::Viewer);
    }
    None
}

pub fn permits(role: Role, method: &str, path: &str) -> bool {
    required_role(method, path).is_some_and(|needed| role >= needed)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Account {
    operator: String,
    role: Role,
    salt: String,
    hash: String,
    iterations: u32,
    created_unix: u64,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    failures: u32,
    #[serde(default)]
    locked_until_unix: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Session {
    id: String,
    operator: String,
    /// SHA-256 of the session secret, hex. The secret itself is never written.
    secret_hash: String,
    created_unix: u64,
    expires_unix: u64,
    hard_expires_unix: u64,
    #[serde(default)]
    revoked_unix: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct Document {
    operators_version: u32,
    #[serde(default)]
    operators: Vec<Account>,
    #[serde(default)]
    sessions: Vec<Session>,
}

/// The identity a request is authorized as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Credential {
    /// The agent's own token: the root credential, always the owner.
    AgentToken,
    /// An operator session; the role is the one on the account right now.
    Session {
        operator: String,
        role: Role,
        session_id: String,
        expires_unix: u64,
    },
}

impl Credential {
    pub fn role(&self) -> Role {
        match self {
            Credential::AgentToken => Role::Owner,
            Credential::Session { role, .. } => *role,
        }
    }

    pub fn operator(&self) -> Option<&str> {
        match self {
            Credential::AgentToken => None,
            Credential::Session { operator, .. } => Some(operator),
        }
    }

    /// Non-secret description for audit lines and `GET /v1/auth/whoami`.
    pub fn view(&self) -> Value {
        match self {
            Credential::AgentToken => json!({
                "kind": "agent_token",
                "operator": null,
                "role": Role::Owner.as_str(),
            }),
            Credential::Session {
                operator,
                role,
                session_id,
                expires_unix,
            } => json!({
                "kind": "operator_session",
                "operator": operator,
                "role": role.as_str(),
                "session_id": session_id,
                "expires_unix": expires_unix,
            }),
        }
    }
}

#[derive(Debug)]
pub enum LoginError {
    /// The account does not exist, the password is wrong, or the account is disabled: one answer
    /// for all three, so the reply never says which accounts exist.
    Refused,
    Locked {
        retry_after_s: u64,
    },
    /// The store holds no account with a usable record, or cannot be written.
    Unavailable,
}

pub struct Login {
    pub token: String,
    pub operator: String,
    pub role: Role,
    pub expires_unix: u64,
}

fn store_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn file_path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

fn new_id() -> String {
    format!("{:016x}", rand::random::<u64>())
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    hex::encode(buf)
}

fn sha256_hex(value: &[u8]) -> String {
    hex::encode(Sha256::digest(value))
}

fn load(dir: &Path) -> Document {
    let path = file_path(dir);
    let mut doc = match std::fs::metadata(&path) {
        Ok(meta) if meta.len() <= MAX_FILE_BYTES => std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Document>(&bytes).ok())
            .filter(|doc| doc.operators_version == VERSION)
            .unwrap_or(Document {
                operators_version: VERSION,
                operators: Vec::new(),
                sessions: Vec::new(),
            }),
        _ => Document {
            operators_version: VERSION,
            operators: Vec::new(),
            sessions: Vec::new(),
        },
    };
    doc.operators.truncate(MAX_OPERATORS);
    trim_sessions(&mut doc.sessions, u64::MAX);
    doc
}

/// Keep the session list bounded: revoked and expired records go first, then the oldest.
fn trim_sessions(sessions: &mut Vec<Session>, now: u64) {
    if sessions.len() <= MAX_SESSIONS {
        return;
    }
    sessions.retain(|s| s.revoked_unix.is_none() && s.expires_unix > now);
    if sessions.len() > MAX_SESSIONS {
        let excess = sessions.len() - MAX_SESSIONS;
        sessions.drain(0..excess);
    }
}

fn save(dir: &Path, doc: &Document) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(doc).map_err(std::io::Error::other)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, file_path(dir))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// HMAC-SHA256 (RFC 2104). sha2 is already a dependency; a second hash crate would be a new
/// dependency for 12 lines.
fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    let mut outer = Sha256::new();
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block[i];
        opad[i] ^= block[i];
    }
    inner.update(ipad);
    inner.update(data);
    outer.update(opad);
    outer.update(inner.finalize());
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

/// PBKDF2-HMAC-SHA256 with a 32-byte output (RFC 8018).
fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let iterations = iterations.max(1);
    let mut first = Vec::with_capacity(salt.len() + 4);
    first.extend_from_slice(salt);
    first.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &first);
    let mut out = u;
    for _ in 1..iterations {
        u = hmac_sha256(password, &u);
        for (o, x) in out.iter_mut().zip(u.iter()) {
            *o ^= x;
        }
    }
    out
}

fn derive(password: &str, salt: &[u8], iterations: u32) -> String {
    hex::encode(pbkdf2_sha256(password.as_bytes(), salt, iterations))
}

/// Operator names are short, lower-case and printable: no separators, no leading dash or dot.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && !name.starts_with('-')
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

fn valid_password(password: &str) -> bool {
    (12..=256).contains(&password.chars().count())
}

fn lock_seconds(failures: u32) -> u64 {
    let extra = failures.saturating_sub(MAX_FAILURES).min(8);
    (LOCK_BASE_S << extra).min(LOCK_MAX_S)
}

fn find_account<'a>(doc: &'a mut Document, name: &str) -> Option<&'a mut Account> {
    doc.operators.iter_mut().find(|a| a.operator == name)
}

/// `POST /v1/auth/login`.
pub fn login(dir: &Path, name: &str, password: &str, now: u64) -> Result<Login, LoginError> {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load(dir);
    // Same work for an unknown account as for a real one, so a failed login does not reveal which
    // accounts exist through its timing.
    let work = doc
        .operators
        .iter()
        .map(|a| a.iterations)
        .max()
        .unwrap_or(DEFAULT_ITERATIONS)
        .max(1);
    let Some(index) = doc.operators.iter().position(|a| a.operator == name) else {
        let _ = derive(password, b"baft-tunnel/absent-account/v1", work);
        return Err(LoginError::Refused);
    };
    let (disabled, locked_until, salt_hex, iterations, hash) = {
        let account = &doc.operators[index];
        (
            account.disabled,
            account.locked_until_unix,
            account.salt.clone(),
            account.iterations,
            account.hash.clone(),
        )
    };
    if disabled {
        let _ = derive(password, &hex::decode(&salt_hex).unwrap_or_default(), work);
        return Err(LoginError::Refused);
    }
    if locked_until > now {
        return Err(LoginError::Locked {
            retry_after_s: locked_until.saturating_sub(now),
        });
    }
    let Ok(salt) = hex::decode(&salt_hex) else {
        return Err(LoginError::Unavailable);
    };
    let derived = derive(password, &salt, iterations);
    if !constant_time_eq(derived.as_bytes(), hash.as_bytes()) {
        let failures = doc.operators[index].failures.saturating_add(1);
        let mut locked = 0;
        if failures >= MAX_FAILURES {
            locked = now + lock_seconds(failures);
            doc.operators[index].failures = 0;
            doc.operators[index].locked_until_unix = locked;
        } else {
            doc.operators[index].failures = failures;
        }
        let _ = save(dir, &doc);
        return Err(if locked > now {
            LoginError::Locked {
                retry_after_s: locked.saturating_sub(now),
            }
        } else {
            LoginError::Refused
        });
    }
    let (operator, role) = (
        doc.operators[index].operator.clone(),
        doc.operators[index].role,
    );
    let secret = random_hex(32);
    let id = new_id();
    doc.sessions.push(Session {
        id: id.clone(),
        operator: operator.clone(),
        secret_hash: sha256_hex(secret.as_bytes()),
        created_unix: now,
        expires_unix: now + SESSION_TTL_S,
        hard_expires_unix: now + SESSION_MAX_S,
        revoked_unix: None,
    });
    trim_sessions(&mut doc.sessions, now);
    doc.operators[index].failures = 0;
    doc.operators[index].locked_until_unix = 0;
    save(dir, &doc).map_err(|_| LoginError::Unavailable)?;
    Ok(Login {
        token: format!("{SESSION_PREFIX}{id}_{secret}"),
        operator,
        role,
        expires_unix: now + SESSION_TTL_S,
    })
}

/// Why a presented session token was not accepted. The caller maps this to a status; none of
/// these values is secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionRefusal {
    Unknown,
    Expired,
    Revoked,
    Disabled,
}

impl SessionRefusal {
    /// A stable, non-secret reason a client can show ("sign in again" vs "this session was
    /// revoked"). It never says whether an account exists.
    pub fn as_str(self) -> &'static str {
        match self {
            SessionRefusal::Unknown => "unknown_session",
            SessionRefusal::Expired => "session_expired",
            SessionRefusal::Revoked => "session_revoked",
            SessionRefusal::Disabled => "account_disabled",
        }
    }
}

fn split_token(token: &str) -> Option<(&str, &str)> {
    let rest = token.strip_prefix(SESSION_PREFIX)?;
    let (id, secret) = rest.split_once('_')?;
    if id.len() != 16
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || secret.len() != 64
        || !secret.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some((id, secret))
}

fn check(
    dir: &Path,
    token: &str,
    now: u64,
) -> Result<(Document, usize, Credential), SessionRefusal> {
    let (id, secret) = split_token(token).ok_or(SessionRefusal::Unknown)?;
    let doc = load(dir);
    let index = doc
        .sessions
        .iter()
        .position(|s| s.id == id)
        .ok_or(SessionRefusal::Unknown)?;
    let (secret_hash, revoked, expires, hard_expires, owner_name, session_id) = {
        let session = &doc.sessions[index];
        (
            session.secret_hash.clone(),
            session.revoked_unix.is_some(),
            session.expires_unix,
            session.hard_expires_unix,
            session.operator.clone(),
            session.id.clone(),
        )
    };
    if !constant_time_eq(
        sha256_hex(secret.as_bytes()).as_bytes(),
        secret_hash.as_bytes(),
    ) {
        return Err(SessionRefusal::Unknown);
    }
    // A disabled account is reported as such even though disabling also revokes its sessions:
    // the client then shows "this account is disabled" instead of "sign in again".
    let account = doc
        .operators
        .iter()
        .find(|a| a.operator == owner_name)
        .ok_or(SessionRefusal::Unknown)?;
    if account.disabled {
        return Err(SessionRefusal::Disabled);
    }
    if revoked {
        return Err(SessionRefusal::Revoked);
    }
    if now >= expires || now >= hard_expires {
        return Err(SessionRefusal::Expired);
    }
    let credential = Credential::Session {
        operator: account.operator.clone(),
        role: account.role,
        session_id,
        expires_unix: expires,
    };
    Ok((doc, index, credential))
}

/// Accept a presented session token. Read-only: nothing is written, so a read does not fail
/// because the store cannot be written.
pub fn authenticate(dir: &Path, token: &str, now: u64) -> Result<Credential, SessionRefusal> {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    check(dir, token, now).map(|(_, _, credential)| credential)
}

/// `POST /v1/auth/renew`: rotate the secret of a live session and extend its expiry, still
/// bounded by the session's hard limit. The old secret stops working at once.
pub fn renew(dir: &Path, token: &str, now: u64) -> Result<Login, SessionRefusal> {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let (mut doc, index, credential) = check(dir, token, now)?;
    let secret = random_hex(32);
    let session = &mut doc.sessions[index];
    session.secret_hash = sha256_hex(secret.as_bytes());
    session.expires_unix = (now + SESSION_TTL_S).min(session.hard_expires_unix);
    let (id, expires) = (session.id.clone(), session.expires_unix);
    save(dir, &doc).map_err(|_| SessionRefusal::Unknown)?;
    Ok(Login {
        token: format!("{SESSION_PREFIX}{id}_{secret}"),
        operator: credential.operator().unwrap_or_default().to_owned(),
        role: credential.role(),
        expires_unix: expires,
    })
}

/// Revoke one session. Returns whether a live session was revoked; a replayed logout is a no-op.
pub fn logout(dir: &Path, token: &str, now: u64) -> bool {
    let Some((id, secret)) = split_token(token) else {
        return false;
    };
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load(dir);
    let digest = sha256_hex(secret.as_bytes());
    let Some(session) = doc
        .sessions
        .iter_mut()
        .find(|s| s.id == id && constant_time_eq(s.secret_hash.as_bytes(), digest.as_bytes()))
    else {
        return false;
    };
    if session.revoked_unix.is_some() {
        return false;
    }
    session.revoked_unix = Some(now);
    let _ = save(dir, &doc);
    true
}

/// Add an account. Refuses a duplicate name, a bad name, a weak password and a full store.
pub fn create_operator(
    dir: &Path,
    name: &str,
    role: Role,
    password: &str,
    now: u64,
) -> Result<(), &'static str> {
    create_with_iterations(dir, name, role, password, now, DEFAULT_ITERATIONS)
}

fn create_with_iterations(
    dir: &Path,
    name: &str,
    role: Role,
    password: &str,
    now: u64,
    iterations: u32,
) -> Result<(), &'static str> {
    if !valid_name(name) {
        return Err("invalid operator name");
    }
    if !valid_password(password) {
        return Err("the password must be at least 12 characters");
    }
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load(dir);
    if doc.operators.iter().any(|a| a.operator == name) {
        return Err("an operator with this name exists");
    }
    if doc.operators.len() >= MAX_OPERATORS {
        return Err("the operator list is full");
    }
    let salt = random_hex(16);
    doc.operators.push(Account {
        operator: name.to_owned(),
        role,
        salt: salt.clone(),
        hash: derive(
            password,
            &hex::decode(&salt).unwrap_or_default(),
            iterations,
        ),
        iterations,
        created_unix: now,
        disabled: false,
        failures: 0,
        locked_until_unix: 0,
    });
    save(dir, &doc).map_err(|_| "cannot write the operator store")?;
    Ok(())
}

fn enabled_owners(doc: &Document) -> usize {
    doc.operators
        .iter()
        .filter(|a| a.role == Role::Owner && !a.disabled)
        .count()
}

/// Change a role. The last enabled owner cannot be demoted, so the node never loses its only
/// account that can manage accounts.
pub fn set_role(dir: &Path, name: &str, role: Role, _now: u64) -> Result<Role, &'static str> {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load(dir);
    let current = doc
        .operators
        .iter()
        .find(|a| a.operator == name)
        .map(|a| a.role)
        .ok_or("unknown operator")?;
    if current == Role::Owner && role != Role::Owner && enabled_owners(&doc) <= 1 {
        return Err("the last owner cannot be demoted");
    }
    let Some(account) = find_account(&mut doc, name) else {
        return Err("unknown operator");
    };
    account.role = role;
    save(dir, &doc).map_err(|_| "cannot write the operator store")?;
    Ok(role)
}

/// Disable or enable an account. Disabling revokes every session of that account at once.
pub fn set_disabled(dir: &Path, name: &str, disabled: bool, now: u64) -> Result<(), &'static str> {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load(dir);
    if !doc.operators.iter().any(|a| a.operator == name) {
        return Err("unknown operator");
    }
    if disabled {
        let would_leave = doc
            .operators
            .iter()
            .filter(|a| a.operator == name && a.role == Role::Owner)
            .count()
            > 0;
        if would_leave && enabled_owners(&doc) <= 1 {
            return Err("the last owner cannot be disabled");
        }
    }
    let Some(account) = find_account(&mut doc, name) else {
        return Err("unknown operator");
    };
    account.disabled = disabled;
    account.failures = 0;
    account.locked_until_unix = 0;
    if disabled {
        for session in doc.sessions.iter_mut().filter(|s| s.operator == name) {
            session.revoked_unix.get_or_insert(now);
        }
    }
    save(dir, &doc).map_err(|_| "cannot write the operator store")?;
    Ok(())
}

/// Revoke every session of one account. Returns how many were live.
pub fn revoke_sessions(dir: &Path, name: &str, now: u64) -> usize {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = load(dir);
    let mut count = 0;
    for session in doc.sessions.iter_mut().filter(|s| s.operator == name) {
        if session.revoked_unix.is_none() && now < session.expires_unix {
            session.revoked_unix = Some(now);
            count += 1;
        }
    }
    let _ = save(dir, &doc);
    count
}

/// `GET /v1/operators`: accounts without any secret material, plus their live session count.
pub fn list_json(dir: &Path, now: u64) -> (u16, Value) {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let doc = load(dir);
    let operators: Vec<Value> = doc
        .operators
        .iter()
        .map(|a| {
            let sessions = doc
                .sessions
                .iter()
                .filter(|s| {
                    s.operator == a.operator && s.revoked_unix.is_none() && now < s.expires_unix
                })
                .count();
            json!({
                "operator": a.operator,
                "role": a.role,
                "disabled": a.disabled,
                "created_unix": a.created_unix,
                "active_sessions": sessions,
                "locked": a.locked_until_unix > now,
            })
        })
        .collect();
    (
        200,
        json!({ "operators": operators, "count": operators.len() }),
    )
}

/// Whether a role may approve a destructive action. The UI asks this before it shows a
/// confirmation; the server still decides the request itself.
pub fn may_approve_privileged(role: Role) -> bool {
    role >= Role::Owner
}

/// Account creation for tests: same code path as production, with a low work factor so a test
/// does not spend a second per login.
#[cfg(test)]
pub(crate) fn create_test_account(
    dir: &Path,
    name: &str,
    role: Role,
    password: &str,
) -> Result<(), &'static str> {
    create_with_iterations(dir, name, role, password, 1_000, 1_000)
}

/// Coarse capabilities of a role, for a client that wants to hide what it cannot do. Never a
/// security control: `permits` is the decision.
pub fn permissions(role: Role) -> Vec<&'static str> {
    let mut list = vec!["read"];
    if role >= Role::Operator {
        list.push("operate");
    }
    if role >= Role::Administrator {
        list.push("manage");
    }
    if role >= Role::Owner {
        list.push("accounts");
        list.push("security");
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("baft-auth-{tag}-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const PASSWORD: &str = "correct horse battery";

    fn account(dir: &Path, name: &str, role: Role) {
        create_with_iterations(dir, name, role, PASSWORD, 10, 1_000).unwrap();
    }

    #[test]
    fn pbkdf2_matches_the_published_sha256_vectors() {
        // Widely published PBKDF2-HMAC-SHA256 vectors (password / salt / 32-byte output).
        let cases = [
            (
                1u32,
                "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b",
            ),
            (
                2,
                "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43",
            ),
            (
                4096,
                "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a",
            ),
        ];
        for (iterations, expected) in cases {
            let out = pbkdf2_sha256(b"password", b"salt", iterations);
            assert_eq!(hex::encode(out), expected, "iterations {iterations}");
        }
    }

    #[test]
    fn hmac_sha256_matches_rfc_4231_case_2() {
        let tag = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(tag),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn a_login_issues_a_session_and_the_role_comes_from_the_account() {
        let dir = temp_dir("login");
        account(&dir, "alice", Role::Administrator);
        let login = login(&dir, "alice", PASSWORD, 100).unwrap();
        assert!(login.token.starts_with(SESSION_PREFIX));
        assert_eq!(login.role, Role::Administrator);
        assert_eq!(login.expires_unix, 100 + SESSION_TTL_S);
        let credential = authenticate(&dir, &login.token, 200).unwrap();
        assert_eq!(credential.role(), Role::Administrator);
        assert_eq!(credential.operator(), Some("alice"));
        // Neither the password nor the session secret is written to the store.
        let raw = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!raw.contains(PASSWORD));
        assert!(!raw.contains(login.token.trim_start_matches(SESSION_PREFIX)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wrong_password_is_refused_and_repeated_failures_lock_the_account() {
        let dir = temp_dir("lock");
        account(&dir, "alice", Role::Owner);
        assert!(matches!(
            login(&dir, "alice", "wrong password 1", 100),
            Err(LoginError::Refused)
        ));
        assert!(matches!(
            login(&dir, "nobody", PASSWORD, 100),
            Err(LoginError::Refused)
        ));
        for i in 0..MAX_FAILURES {
            let _ = login(&dir, "alice", "wrong password 1", 200 + u64::from(i));
        }
        // The right password does not bypass the lock; the reply says how long to wait.
        match login(&dir, "alice", PASSWORD, 210) {
            Err(LoginError::Locked { retry_after_s }) => assert!(retry_after_s > 0),
            other => panic!("expected a lock, got {:?}", other.err()),
        }
        // After the lock expires, the real password works again.
        assert!(login(&dir, "alice", PASSWORD, 210 + LOCK_MAX_S).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_expired_or_revoked_session_is_refused() {
        let dir = temp_dir("expire");
        account(&dir, "alice", Role::Viewer);
        let issued = login(&dir, "alice", PASSWORD, 100).unwrap();
        assert_eq!(
            authenticate(&dir, &issued.token, 100 + SESSION_TTL_S),
            Err(SessionRefusal::Expired)
        );
        let second = login(&dir, "alice", PASSWORD, 200).unwrap();
        assert!(logout(&dir, &second.token, 210));
        assert_eq!(
            authenticate(&dir, &second.token, 220),
            Err(SessionRefusal::Revoked)
        );
        assert!(!logout(&dir, &second.token, 230), "a replay is a no-op");
        // Another session of the same account is unaffected by that logout.
        assert!(authenticate(&dir, &issued.token, 220).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_cannot_outlive_its_hard_limit_even_when_renewed() {
        let dir = temp_dir("hard");
        account(&dir, "alice", Role::Viewer);
        let login = login(&dir, "alice", PASSWORD, 0).unwrap();
        let mut token = login.token;
        let mut now = 0;
        let mut expiry = login.expires_unix;
        for _ in 0..40 {
            now += SESSION_TTL_S - 1;
            match renew(&dir, &token, now) {
                Ok(next) => {
                    token = next.token;
                    assert!(next.expires_unix <= SESSION_MAX_S);
                    assert!(next.expires_unix >= expiry, "a renewal never shortens");
                    expiry = next.expires_unix;
                }
                Err(reason) => {
                    assert_eq!(reason, SessionRefusal::Expired);
                    break;
                }
            }
        }
        assert_eq!(expiry, SESSION_MAX_S, "renewal stops at the hard limit");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn renewal_rotates_the_secret_and_the_old_one_stops_working() {
        let dir = temp_dir("renew");
        account(&dir, "alice", Role::Operator);
        let login = login(&dir, "alice", PASSWORD, 100).unwrap();
        let renewed = renew(&dir, &login.token, 200).unwrap();
        assert_ne!(renewed.token, login.token);
        assert_eq!(renewed.operator, "alice");
        assert_eq!(
            authenticate(&dir, &login.token, 210),
            Err(SessionRefusal::Unknown)
        );
        assert!(authenticate(&dir, &renewed.token, 210).is_ok());
        // The session keeps its id and its hard limit.
        let old_id = split_token(&login.token).unwrap().0;
        assert_eq!(split_token(&renewed.token).unwrap().0, old_id);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_role_change_applies_to_a_live_session() {
        let dir = temp_dir("role");
        account(&dir, "alice", Role::Viewer);
        let login = login(&dir, "alice", PASSWORD, 100).unwrap();
        assert!(!permits(
            authenticate(&dir, &login.token, 110).unwrap().role(),
            "POST",
            "/v1/tunnel/lifecycle"
        ));
        assert_eq!(
            set_role(&dir, "alice", Role::Administrator, 120),
            Ok(Role::Administrator)
        );
        assert!(permits(
            authenticate(&dir, &login.token, 130).unwrap().role(),
            "POST",
            "/v1/tunnel/lifecycle"
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_disabled_account_loses_its_sessions_at_once() {
        let dir = temp_dir("disable");
        account(&dir, "alice", Role::Administrator);
        account(&dir, "root", Role::Owner);
        let issued = login(&dir, "alice", PASSWORD, 100).unwrap();
        assert_eq!(set_disabled(&dir, "alice", true, 150), Ok(()));
        assert_eq!(
            authenticate(&dir, &issued.token, 160),
            Err(SessionRefusal::Disabled)
        );
        assert!(matches!(
            login(&dir, "alice", PASSWORD, 170),
            Err(LoginError::Refused)
        ));
        // The account can be enabled again, and then a new login works.
        assert_eq!(set_disabled(&dir, "alice", false, 180), Ok(()));
        assert!(login(&dir, "alice", PASSWORD, 190).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_last_owner_cannot_be_demoted_disabled_or_removed() {
        let dir = temp_dir("lastowner");
        account(&dir, "root", Role::Owner);
        assert_eq!(
            set_role(&dir, "root", Role::Administrator, 100),
            Err("the last owner cannot be demoted")
        );
        assert_eq!(
            set_disabled(&dir, "root", true, 100),
            Err("the last owner cannot be disabled")
        );
        account(&dir, "second", Role::Owner);
        assert_eq!(set_role(&dir, "root", Role::Viewer, 110), Ok(Role::Viewer));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn names_and_passwords_are_validated_and_duplicates_refused() {
        let dir = temp_dir("validate");
        for bad in ["", "-x", ".x", "Upper", "with space", "semi;colon"] {
            assert!(
                create_with_iterations(&dir, bad, Role::Viewer, PASSWORD, 1, 1).is_err(),
                "{bad}"
            );
        }
        assert!(create_with_iterations(&dir, "alice", Role::Viewer, "short", 1, 1).is_err());
        account(&dir, "alice", Role::Viewer);
        assert!(
            create_with_iterations(&dir, "alice", Role::Viewer, PASSWORD, 2, 1).is_err(),
            "duplicate"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_store_is_private_and_bounded() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("perm");
        account(&dir, "alice", Role::Viewer);
        let _ = login(&dir, "alice", PASSWORD, 10).unwrap();
        let mode = std::fs::metadata(dir.join(FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        for i in 0..(MAX_SESSIONS + 10) {
            let _ = login(&dir, "alice", PASSWORD, 100 + i as u64).unwrap();
        }
        let (_, body) = list_json(&dir, 10_000);
        assert_eq!(body["operators"][0]["active_sessions"], MAX_SESSIONS);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn roles_are_ordered_and_the_table_refuses_unclassified_routes() {
        assert!(Role::Owner > Role::Administrator);
        assert!(Role::Administrator > Role::Operator);
        assert!(Role::Operator > Role::Viewer);
        assert_eq!(Role::parse("owner"), Some(Role::Owner));
        assert_eq!(Role::parse("root"), None);
        // Read-only for a viewer, refused for an unclassified mutating route.
        assert!(permits(Role::Viewer, "GET", "/v1/status"));
        assert!(permits(Role::Viewer, "GET", "/v1/operations"));
        assert!(!permits(Role::Viewer, "POST", "/v1/tunnel/lifecycle"));
        assert!(permits(Role::Administrator, "POST", "/v1/tunnel/lifecycle"));
        assert!(!permits(Role::Administrator, "POST", "/v1/policy/apply"));
        assert!(permits(Role::Owner, "POST", "/v1/policy/apply"));
        assert!(!permits(Role::Operator, "POST", "/v1/setup/apply"));
        assert!(permits(Role::Operator, "POST", "/v1/verify"));
        // A method a read route does not offer reaches the handler, which answers 405.
        assert_eq!(required_role("DELETE", "/v1/status"), Some(Role::Viewer));
        assert_eq!(required_role("POST", "/v1/shell"), None);
        assert!(!permits(Role::Owner, "POST", "/v1/shell"));
        // Accounts are the owner's alone, reads included.
        assert!(permits(Role::Owner, "GET", "/v1/operators"));
        assert!(!permits(Role::Administrator, "GET", "/v1/operators"));
        assert!(!permits(Role::Administrator, "POST", "/v1/operators"));
    }
}
