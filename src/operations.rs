//! Durable operation records (ADR-0060 decision 4).
//!
//! A long action starts a record before it runs and finishes it when it ends, so a client that
//! closes the app or the browser can reconnect and read the real outcome instead of guessing.
//! The store is a bounded JSON array in `<state_dir>/operations.json` (0600, atomic replace).
//!
//! Two rules keep the ledger honest:
//! - a record is `succeeded`, `failed` or `cancelled` only when the work itself returned that;
//! - a record that is still `queued` or `running` when another process reads it becomes
//!   `interrupted`, because the process that owned it is gone. It never becomes a success.
use std::collections::VecDeque;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const FILE: &str = "operations.json";
pub const VERSION: u32 = 1;
/// Newest records kept; older ones are dropped, so the file cannot grow without bound.
pub const MAX_RECORDS: usize = 100;
/// Refuse to read a file larger than this (bounds the work a corrupt file can cause).
const MAX_FILE_BYTES: u64 = 256 * 1024;
const MAX_RESULT_BYTES: usize = 2 * 1024;
const MAX_DETAIL_CHARS: usize = 200;
/// Kinds the agent may record. A producer passes one of these, never client text.
pub const KINDS: [&str; 4] = [
    "tunnel.lifecycle",
    "tunnel.edit",
    "tunnel.remove",
    "setup.apply",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    /// The process that owned the record went away before it finished. Outcome unknown.
    Interrupted,
}

impl State {
    /// A final state carries the real outcome; nothing may change it afterwards.
    pub fn is_final(self) -> bool {
        matches!(self, State::Succeeded | State::Failed | State::Cancelled)
    }

    pub fn parse(value: &str) -> Option<State> {
        Some(match value {
            "queued" => State::Queued,
            "running" => State::Running,
            "succeeded" => State::Succeeded,
            "failed" => State::Failed,
            "cancelled" => State::Cancelled,
            "interrupted" => State::Interrupted,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Operation {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    pub state: State,
    pub started_unix: u64,
    pub updated_unix: u64,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub result: Option<Value>,
    /// Process generation that wrote the record; a different value means another process.
    #[serde(default)]
    generation: u64,
}

impl Operation {
    fn view(&self) -> Value {
        json!({
            "id": self.id,
            "kind": self.kind,
            "target": self.target,
            "idempotency_key": self.idempotency_key,
            "state": self.state,
            "started_unix": self.started_unix,
            "updated_unix": self.updated_unix,
            "duration_s": self.updated_unix.saturating_sub(self.started_unix),
            // Detail is redacted again on the way out: a record written by an older build may
            // predate the redaction on the write path.
            "detail": self.detail.as_deref().map(redact_text),
            "result": self.result.as_ref().map(redact_value),
        })
    }
}

/// Words that introduce a secret in a message. A value that follows one of them is replaced
/// before anything is written or returned.
const SECRET_WORDS: [&str; 4] = ["password", "token", "secret", "authorization"];

/// Replace the value of an obvious secret (`token=...`, `password: ...`, `Authorization: Bearer
/// ...`) with `[redacted]`. Detail text is short and produced by the agent itself; this is a
/// second line of defence, not the only one.
pub fn redact_text(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut mask_next = false;
    for word in text.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        if mask_next {
            if lower.trim_end_matches([':', ',', ';']).ends_with("bearer") {
                out.push(word.to_owned());
                continue;
            }
            out.push("[redacted]".to_owned());
            mask_next = false;
            continue;
        }
        let marker = SECRET_WORDS.iter().find(|needle| lower.contains(*needle));
        if marker.is_some() {
            match word.find(['=', ':']) {
                Some(at) => {
                    let (head, tail) = word.split_at(at + 1);
                    out.push(format!("{head}[redacted]"));
                    // `token: abc` keeps the value in the next word, so that one goes too.
                    if tail.is_empty() {
                        mask_next = true;
                    }
                }
                None => out.push(word.to_owned()),
            }
            continue;
        }
        out.push(word.to_owned());
    }
    out.join(" ")
}

/// Redact every string inside a result value. A result with many strings is bounded before this
/// runs (`MAX_RESULT_BYTES`), so the walk is short.
fn redact_value(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact_text(text)),
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        // Keys are redacted too: a structured error may carry a message as its key.
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (redact_text(key), redact_value(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Query of `GET /v1/operations` (ADR-0060 decision 4). Unknown or invalid values are refused
/// with 400 instead of being ignored silently.
#[derive(Clone, Debug)]
pub struct Filter {
    pub limit: usize,
    pub offset: usize,
    pub kind: Option<String>,
    pub state: Option<State>,
    pub target: Option<String>,
    pub since: Option<u64>,
    pub until: Option<u64>,
}

impl Default for Filter {
    fn default() -> Filter {
        Filter {
            limit: 50,
            offset: 0,
            kind: None,
            state: None,
            target: None,
            since: None,
            until: None,
        }
    }
}

fn parse_unix(value: &str) -> Result<u64, &'static str> {
    value.parse::<u64>().map_err(|_| "invalid timestamp")
}

/// Parse `limit`, `offset`, `kind`, `state`, `target`, `since` and `until`. A query without
/// parameters is the default filter.
pub fn parse_query(query: &str) -> Result<Filter, &'static str> {
    let mut filter = Filter::default();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = value.trim();
        match key {
            "limit" => {
                let limit = value.parse::<usize>().map_err(|_| "invalid limit")?;
                if !(1..=MAX_RECORDS).contains(&limit) {
                    return Err("limit must be between 1 and 100");
                }
                filter.limit = limit;
            }
            "offset" => filter.offset = value.parse::<usize>().map_err(|_| "invalid offset")?,
            "kind" => {
                if !KINDS.contains(&value) {
                    return Err("unknown operation kind");
                }
                filter.kind = Some(value.to_owned());
            }
            "state" => {
                filter.state = Some(State::parse(value).ok_or("unknown operation state")?);
            }
            "target" => {
                if value.is_empty()
                    || value.len() > 64
                    || !value.bytes().all(|b| b.is_ascii_graphic())
                {
                    return Err("invalid target filter");
                }
                filter.target = Some(value.to_owned());
            }
            "since" => filter.since = Some(parse_unix(value)?),
            "until" => filter.until = Some(parse_unix(value)?),
            _ => return Err("unknown query parameter"),
        }
    }
    if let (Some(since), Some(until)) = (filter.since, filter.until) {
        if since > until {
            return Err("since is after until");
        }
    }
    Ok(filter)
}

impl Filter {
    fn matches(&self, record: &Operation) -> bool {
        let time = record.started_unix;
        self.kind.as_deref().is_none_or(|k| record.kind == k)
            && self.state.is_none_or(|s| record.state == s)
            && self
                .target
                .as_deref()
                .is_none_or(|t| record.target.as_deref() == Some(t))
            && self.since.is_none_or(|s| time >= s)
            && self.until.is_none_or(|u| time <= u)
    }
}

#[derive(Serialize, Deserialize)]
struct Document {
    operations_version: u32,
    #[serde(default)]
    operations: Vec<Operation>,
}

/// Result of `begin`: the record to finish, and whether an earlier call already made it.
pub struct Started {
    pub operation: Operation,
    pub replayed: bool,
}

/// One lock per process: the agent is the only writer of its own instance state.
fn store_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Identifies this process among the processes that wrote the file. Never 0, so a test can use 0
/// to mean "written by another process".
fn generation() -> u64 {
    static GENERATION: OnceLock<u64> = OnceLock::new();
    *GENERATION.get_or_init(|| rand::random::<u64>() | 1)
}

fn file_path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

fn new_id() -> String {
    format!("{:016x}", rand::random::<u64>())
}

fn bounded(mut value: Value) -> Value {
    let size = serde_json::to_vec(&value)
        .map(|v| v.len())
        .unwrap_or(usize::MAX);
    if size > MAX_RESULT_BYTES {
        value = json!({"truncated": true, "bytes": size});
    }
    value
}

fn bounded_detail(detail: Option<&str>) -> Option<String> {
    detail.map(|d| d.chars().take(MAX_DETAIL_CHARS).collect())
}

/// Load the document, drop records from other processes to `interrupted`, and save when that
/// changed anything. A missing or unreadable file is an empty ledger, never an error the caller
/// has to handle.
fn load(dir: &Path, now: u64) -> VecDeque<Operation> {
    let path = file_path(dir);
    let mut records: VecDeque<Operation> = match std::fs::metadata(&path) {
        Ok(meta) if meta.len() <= MAX_FILE_BYTES => std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Document>(&bytes).ok())
            .filter(|doc| doc.operations_version == VERSION)
            .map(|doc| doc.operations.into_iter().collect())
            .unwrap_or_default(),
        _ => VecDeque::new(),
    };
    let mine = generation();
    let mut changed = records.len() > MAX_RECORDS;
    while records.len() > MAX_RECORDS {
        records.pop_front();
    }
    for record in records.iter_mut() {
        if record.generation != mine && !record.state.is_final() {
            record.state = State::Interrupted;
            record.updated_unix = now;
            record.detail = bounded_detail(Some(
                "the agent stopped before this operation finished; the outcome is unknown",
            ));
            record.result = None;
            changed = true;
        }
    }
    // Records written by another process stay attributed to it, so the next read does not
    // rewrite them: mark them as ours once they are interrupted.
    if changed {
        for record in records.iter_mut() {
            record.generation = mine;
        }
        let _ = save(dir, &records);
    }
    records
}

fn save(dir: &Path, records: &VecDeque<Operation>) -> std::io::Result<()> {
    let doc = Document {
        operations_version: VERSION,
        operations: records.iter().cloned().collect(),
    };
    let bytes = serde_json::to_vec(&doc).map_err(std::io::Error::other)?;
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

/// Start a record. With a known `idempotency_key` the first record is returned and nothing new is
/// created, so a retried request cannot run the work twice or hide the first outcome.
pub fn begin(
    dir: &Path,
    kind: &str,
    target: Option<&str>,
    idempotency_key: Option<&str>,
    now: u64,
) -> Option<Started> {
    if !KINDS.contains(&kind) {
        return None;
    }
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut records = load(dir, now);
    if let Some(key) = idempotency_key {
        if let Some(found) = records
            .iter()
            .rev()
            .find(|r| r.idempotency_key.as_deref() == Some(key))
        {
            return Some(Started {
                operation: found.clone(),
                replayed: true,
            });
        }
    }
    let record = Operation {
        id: new_id(),
        kind: kind.to_owned(),
        target: target.map(str::to_owned),
        idempotency_key: idempotency_key.map(str::to_owned),
        state: State::Running,
        started_unix: now,
        updated_unix: now,
        detail: None,
        result: None,
        generation: generation(),
    };
    records.push_back(record.clone());
    while records.len() > MAX_RECORDS {
        records.pop_front();
    }
    let _ = save(dir, &records);
    Some(Started {
        operation: record,
        replayed: false,
    })
}

/// Finish a record this process owns. A final state is never overwritten, and a record from an
/// earlier process is refused, because this process cannot know what that one did.
pub fn finish(
    dir: &Path,
    id: &str,
    state: State,
    result: Option<Value>,
    detail: Option<&str>,
    now: u64,
) -> bool {
    if !state.is_final() && state != State::Interrupted {
        return false;
    }
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut records = load(dir, now);
    let Some(record) = records.iter_mut().find(|r| r.id == id) else {
        return false;
    };
    // Only a record this process started may be finished: a final one already has its outcome,
    // and an interrupted one belongs to a process that is gone (its result cannot be known here).
    if !matches!(record.state, State::Queued | State::Running) || record.generation != generation()
    {
        return false;
    }
    record.state = state;
    record.updated_unix = now;
    record.detail = bounded_detail(detail).map(|d| redact_text(&d));
    record.result = result.map(bounded).map(|v| redact_value(&v));
    record.generation = generation();
    save(dir, &records).is_ok()
}

/// `GET /v1/operations`: newest first, at most `limit` records.
pub fn list_json(dir: &Path, limit: usize, now: u64) -> (u16, Value) {
    let filter = Filter {
        limit: limit.clamp(1, MAX_RECORDS),
        ..Filter::default()
    };
    list_filtered(dir, &filter, now)
}

/// `GET /v1/operations` with a filter and a page. `total` is the number of records that match the
/// filter, not the number in the store, so a client can page through a filtered view.
pub fn list_filtered(dir: &Path, filter: &Filter, now: u64) -> (u16, Value) {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let records = load(dir, now);
    let matching: Vec<&Operation> = records.iter().rev().filter(|r| filter.matches(r)).collect();
    let total = matching.len();
    let limit = filter.limit.clamp(1, MAX_RECORDS);
    let page: Vec<Value> = matching
        .into_iter()
        .skip(filter.offset)
        .take(limit)
        .map(Operation::view)
        .collect();
    let returned = page.len();
    let next = filter.offset + returned;
    (
        200,
        json!({
            "operations": page,
            "total": total,
            "returned": returned,
            "limit": limit,
            "offset": filter.offset,
            "next_offset": (next < total).then_some(next),
        }),
    )
}

/// `GET /v1/operations/{id}`.
pub fn get_json(dir: &Path, id: &str, now: u64) -> (u16, Value) {
    if id.is_empty() || id.len() > 32 || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return (400, json!({"error": "invalid operation id"}));
    }
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let records = load(dir, now);
    match records.iter().find(|r| r.id == id) {
        Some(record) => (200, record.view()),
        None => (404, json!({"error": "unknown operation"})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("baft-ops-{tag}-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_finished_operation_is_listed_with_its_real_result() {
        let dir = temp_dir("round-trip");
        let started = begin(
            &dir,
            "tunnel.lifecycle",
            Some("edge"),
            Some("key-123456"),
            100,
        )
        .unwrap();
        assert!(!started.replayed);
        assert_eq!(started.operation.state, State::Running);
        assert!(finish(
            &dir,
            &started.operation.id,
            State::Succeeded,
            Some(json!({"result": "started", "id": "r-1"})),
            Some("start"),
            120
        ));
        let (code, body) = list_json(&dir, 10, 130);
        assert_eq!(code, 200);
        assert_eq!(body["operations"][0]["state"], "succeeded");
        assert_eq!(body["operations"][0]["result"]["result"], "started");
        assert_eq!(body["operations"][0]["target"], "edge");
        assert_eq!(body["operations"][0]["updated_unix"], 120);
        // Private file: nothing here is for other users on the host.
        let mode = std::fs::metadata(dir.join(FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_same_idempotency_key_returns_the_first_record() {
        let dir = temp_dir("replay");
        let first = begin(
            &dir,
            "tunnel.lifecycle",
            Some("edge"),
            Some("key-123456"),
            100,
        )
        .unwrap();
        let again = begin(
            &dir,
            "tunnel.lifecycle",
            Some("edge"),
            Some("key-123456"),
            200,
        )
        .unwrap();
        assert!(again.replayed);
        assert_eq!(again.operation.id, first.operation.id);
        assert_eq!(list_json(&dir, 10, 300).1["total"], 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_record_from_an_earlier_process_reads_interrupted_and_stays_that_way() {
        let dir = temp_dir("interrupted");
        let started = begin(&dir, "tunnel.edit", Some("edge"), None, 100).unwrap();
        // Rewrite the record as another process would have left it.
        let mut doc: Document =
            serde_json::from_slice(&std::fs::read(dir.join(FILE)).unwrap()).unwrap();
        doc.operations[0].generation = 0;
        std::fs::write(dir.join(FILE), serde_json::to_vec(&doc).unwrap()).unwrap();
        let (code, body) = get_json(&dir, &started.operation.id, 500);
        assert_eq!(code, 200);
        assert_eq!(body["state"], "interrupted");
        assert!(body["result"].is_null());
        assert!(body["detail"].as_str().unwrap().contains("unknown"));
        // The process that comes later cannot claim a success it did not see.
        assert!(!finish(
            &dir,
            &started.operation.id,
            State::Succeeded,
            Some(json!({"result": "edited"})),
            None,
            600
        ));
        assert_eq!(
            list_json(&dir, 10, 700).1["operations"][0]["state"],
            "interrupted"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_ledger_keeps_the_newest_records_only() {
        let dir = temp_dir("bounded");
        for i in 0..(MAX_RECORDS + 5) {
            begin(&dir, "tunnel.lifecycle", None, None, i as u64).unwrap();
        }
        let (_, body) = list_json(&dir, MAX_RECORDS, 0);
        assert_eq!(body["total"], MAX_RECORDS);
        // Newest first: the store drops the oldest five.
        assert_eq!(
            body["operations"][0]["started_unix"],
            (MAX_RECORDS + 4) as u64
        );
        let bytes = std::fs::metadata(dir.join(FILE)).unwrap().len();
        assert!(bytes < MAX_FILE_BYTES);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_oversized_result_is_replaced_by_a_truncation_marker() {
        let dir = temp_dir("oversize");
        let started = begin(&dir, "setup.apply", None, None, 10).unwrap();
        let huge = json!({"blob": "x".repeat(MAX_RESULT_BYTES * 2)});
        assert!(finish(
            &dir,
            &started.operation.id,
            State::Failed,
            Some(huge),
            None,
            20
        ));
        let body = list_json(&dir, 5, 30).1;
        assert_eq!(body["operations"][0]["result"]["truncated"], true);
        assert!(body["operations"][0]["result"].get("blob").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_corrupt_file_is_an_empty_ledger_and_the_next_write_recovers() {
        let dir = temp_dir("corrupt");
        std::fs::write(dir.join(FILE), b"{ not json").unwrap();
        let (code, body) = list_json(&dir, 5, 10);
        assert_eq!(code, 200);
        assert_eq!(body["total"], 0);
        let started = begin(&dir, "tunnel.remove", None, None, 20).unwrap();
        assert!(finish(
            &dir,
            &started.operation.id,
            State::Cancelled,
            None,
            Some("no change made"),
            30
        ));
        assert_eq!(
            list_json(&dir, 5, 40).1["operations"][0]["state"],
            "cancelled"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unknown_ids_and_unknown_kinds_are_refused() {
        let dir = temp_dir("refuse");
        // Ids are 16 hex characters; anything else is refused before the file is read.
        assert_eq!(get_json(&dir, "does-not-exist", 10).0, 400);
        assert_eq!(get_json(&dir, "../etc/passwd", 10).0, 400);
        assert_eq!(get_json(&dir, "0000000000000000", 10).0, 404);
        assert!(begin(&dir, "shell.exec", None, None, 10).is_none());
        assert_eq!(list_json(&dir, 10, 20).1["total"], 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn filters_and_pages_select_the_same_records_in_a_stable_order() {
        let dir = temp_dir("filter");
        let a = begin(&dir, "tunnel.lifecycle", Some("edge"), None, 100).unwrap();
        finish(
            &dir,
            &a.operation.id,
            State::Succeeded,
            None,
            Some("start"),
            110,
        );
        let b = begin(&dir, "tunnel.edit", Some("edge"), None, 200).unwrap();
        finish(
            &dir,
            &b.operation.id,
            State::Failed,
            Some(json!({"error": "unit refused"})),
            Some("edit"),
            220,
        );
        let c = begin(&dir, "tunnel.remove", Some("other"), None, 300).unwrap();
        finish(&dir, &c.operation.id, State::Failed, None, None, 340);

        let by = |filter: Filter| list_filtered(&dir, &filter, 400).1;
        // Newest first within a filtered view.
        let failed = by(Filter {
            state: Some(State::Failed),
            ..Filter::default()
        });
        assert_eq!(failed["total"], 2);
        assert_eq!(failed["operations"][0]["id"], c.operation.id.as_str());
        assert_eq!(failed["operations"][1]["id"], b.operation.id.as_str());
        assert_eq!(
            by(Filter {
                target: Some("edge".into()),
                ..Filter::default()
            })["total"],
            2
        );
        assert_eq!(
            by(Filter {
                kind: Some("tunnel.edit".into()),
                ..Filter::default()
            })["total"],
            1
        );
        let window = by(Filter {
            since: Some(200),
            until: Some(300),
            ..Filter::default()
        });
        assert_eq!(window["total"], 2);

        // Paging covers every matching record once, in the same order.
        let mut seen = Vec::new();
        let mut offset = 0;
        loop {
            let page = by(Filter {
                limit: 1,
                offset,
                ..Filter::default()
            });
            for record in page["operations"].as_array().unwrap() {
                seen.push(record["id"].as_str().unwrap().to_owned());
            }
            match page["next_offset"].as_u64() {
                Some(next) => offset = next as usize,
                None => break,
            }
        }
        assert_eq!(
            seen,
            vec![
                c.operation.id.clone(),
                b.operation.id.clone(),
                a.operation.id.clone()
            ]
        );
        assert_eq!(by(Filter::default())["operations"][0]["duration_s"], 40);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_secret_value_is_redacted_before_it_is_stored_or_read() {
        let dir = temp_dir("redact");
        let started = begin(&dir, "tunnel.lifecycle", None, None, 10).unwrap();
        assert!(finish(
            &dir,
            &started.operation.id,
            State::Failed,
            Some(json!({"error": "login password=hunter2 refused", "token: abc123": 1})),
            Some("Authorization: Bearer deadbeef"),
            20
        ));
        let stored = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(!stored.contains("hunter2"));
        assert!(!stored.contains("abc123"));
        assert!(!stored.contains("deadbeef"));
        let body = get_json(&dir, &started.operation.id, 30).1;
        assert!(body["detail"].as_str().unwrap().contains("[redacted]"));
        assert!(
            body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("password=[redacted]")
        );
        // A record written before redaction existed is redacted on the way out too.
        let mut doc: Document =
            serde_json::from_slice(&std::fs::read(dir.join(FILE)).unwrap()).unwrap();
        doc.operations[0].detail = Some("secret: leaked-value".into());
        std::fs::write(dir.join(FILE), serde_json::to_vec(&doc).unwrap()).unwrap();
        let body = get_json(&dir, &started.operation.id, 40).1;
        assert!(!body.to_string().contains("leaked-value"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_query_parser_refuses_what_it_cannot_honour() {
        let filter = parse_query("limit=2&offset=1&state=failed&kind=tunnel.edit").unwrap();
        assert_eq!((filter.limit, filter.offset), (2, 1));
        assert_eq!(filter.state, Some(State::Failed));
        assert_eq!(parse_query("").unwrap().limit, 50);
        for bad in [
            "limit=0",
            "limit=101",
            "limit=x",
            "offset=-1",
            "state=done",
            "kind=shell.exec",
            "target=",
            "since=later",
            "since=9&until=8",
            "unexpected=1",
        ] {
            assert!(parse_query(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_final_state_is_never_overwritten() {
        let dir = temp_dir("final");
        let started = begin(&dir, "tunnel.lifecycle", None, None, 10).unwrap();
        assert!(finish(
            &dir,
            &started.operation.id,
            State::Failed,
            None,
            Some("unit refused"),
            20
        ));
        assert!(!finish(
            &dir,
            &started.operation.id,
            State::Succeeded,
            Some(json!({"result": "started"})),
            None,
            30
        ));
        let body = list_json(&dir, 5, 40).1;
        assert_eq!(body["operations"][0]["state"], "failed");
        assert_eq!(body["operations"][0]["detail"], "unit refused");
        let _ = std::fs::remove_dir_all(dir);
    }
}
