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
            "detail": self.detail,
            "result": self.result,
        })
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
    record.detail = bounded_detail(detail);
    record.result = result.map(bounded);
    record.generation = generation();
    save(dir, &records).is_ok()
}

/// `GET /v1/operations`: newest first, at most `limit` records.
pub fn list_json(dir: &Path, limit: usize, now: u64) -> (u16, Value) {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let records = load(dir, now);
    let total = records.len();
    let returned: Vec<Value> = records
        .iter()
        .rev()
        .take(limit.clamp(1, MAX_RECORDS))
        .map(Operation::view)
        .collect();
    (
        200,
        json!({
            "operations": returned,
            "total": total,
            "returned": returned.len(),
            "limit": limit.clamp(1, MAX_RECORDS),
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
