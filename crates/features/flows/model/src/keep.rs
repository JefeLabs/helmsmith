//! What the app keeps of each flow on this computer, apart from the daemon:
//! a draft of the person's unsaved edits, and the canvas positions. They
//! live in the Workspace's folder, one folder per runtime:
//! `app-flows/<runtime id>/drafts/<flow id>.json` and
//! `…/layouts/<flow id>.json`. Positions never go into a flow's file.
//!
//! An emptied draft or layout is the JSON `null` in its file: the
//! persistence worker writes files and has no removal, and a removal of its
//! own could overtake a write still queued.
//!
//! No log line here holds a flow, a flow's id, a draft or a path: counts
//! only.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_desktop_model::atomic_file;
use helmsmith_desktop_model::persistence::PersistenceWorker;
use helmsmith_desktop_model::workspaces::RuntimeId;
use helmsmith_protocol::flow::is_flow_id;
use helmsmith_protocol::flow_page::FlowLayout;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The folder, in a Workspace's folder, of the app's own flow files.
pub const APP_FLOWS_FOLDER: &str = "app-flows";
/// The draft files' format.
pub const DRAFT_FORMAT: u32 = 1;
/// The largest kept file read, in bytes.
pub const MAX_KEPT_BYTES: u64 = 4 * 1024 * 1024;
/// How long a load waits for the writes queued before it.
const FLUSH_PATIENCE: Duration = Duration::from_secs(5);

const DRAFTS: &str = "drafts";
const LAYOUTS: &str = "layouts";

/// A flow as the daemon last gave it: the revision it was read at.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub revision: String,
    pub flow: Value,
}

/// Only the revision: never the flow.
impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Saved")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

/// The person's unsaved edits of one flow.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    /// [`DRAFT_FORMAT`].
    pub format: u32,
    /// The saved version the edits were made on; none for a flow never
    /// saved.
    pub base: Option<Saved>,
    /// The flow as the person has it.
    pub flow: Value,
    /// Text that was in a field and is not in `flow`.
    pub typed: Option<String>,
    pub saved_at: DateTime<Utc>,
}

impl Draft {
    /// A draft of `flow` on `base`, kept `now`.
    pub fn new(base: Option<Saved>, flow: Value, now: DateTime<Utc>) -> Self {
        Self {
            format: DRAFT_FORMAT,
            base,
            flow,
            typed: None,
            saved_at: now,
        }
    }
}

/// Whether it has a base and typed text, and when: never the flow or the
/// text.
impl std::fmt::Debug for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Draft")
            .field("format", &self.format)
            .field("base", &self.base)
            .field("typed", &self.typed.as_ref().map(|t| t.chars().count()))
            .field("saved_at", &self.saved_at)
            .finish_non_exhaustive()
    }
}

/// Everything kept for a runtime: drafts and positions, by flow id.
#[derive(Clone, Default, PartialEq)]
pub struct Kept {
    pub drafts: BTreeMap<String, Draft>,
    pub layouts: BTreeMap<String, FlowLayout>,
}

/// Counts only.
impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kept")
            .field("drafts", &self.drafts.len())
            .field("layouts", &self.layouts.len())
            .finish()
    }
}

/// A runtime's flow files on this computer. Writes go through the
/// persistence worker when there is one, else they are made at once. In a
/// process that does not hold the app home's lock, nothing is written
/// ([`FlowFiles::in_memory`]).
#[derive(Clone)]
pub struct FlowFiles {
    /// `<Workspace folder>/app-flows/<runtime id>`; `None` when the
    /// runtime's id cannot name a folder, and then nothing is kept.
    folder: Option<PathBuf>,
    worker: Option<Arc<PersistenceWorker>>,
    in_memory: bool,
}

impl std::fmt::Debug for FlowFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FlowFiles")
            .field("worker", &self.worker.is_some())
            .field("in_memory", &self.in_memory)
            .finish_non_exhaustive()
    }
}

impl FlowFiles {
    /// The files of runtime `runtime`, in the Workspace's folder
    /// `workspace_folder`.
    pub fn new(workspace_folder: &Path, runtime: &RuntimeId) -> Self {
        let id = runtime.as_str();
        let plain = !id.is_empty() && id != "." && id != ".." && !id.contains(['/', '\\']);
        if !plain {
            tracing::warn!("a runtime's id cannot name a folder: its flow files are not kept");
        }
        Self {
            folder: plain.then(|| workspace_folder.join(APP_FLOWS_FOLDER).join(id)),
            worker: None,
            in_memory: false,
        }
    }

    /// Files kept nowhere: nothing is read or written.
    pub fn nowhere() -> Self {
        Self {
            folder: None,
            worker: None,
            in_memory: true,
        }
    }

    /// Writes go through `worker`.
    #[must_use]
    pub fn with_worker(self, worker: Arc<PersistenceWorker>) -> Self {
        Self {
            worker: Some(worker),
            ..self
        }
    }

    /// Nothing is written: this process does not hold the app home's lock,
    /// so another one may write the same files.
    #[must_use]
    pub fn in_memory(self) -> Self {
        Self {
            in_memory: true,
            ..self
        }
    }

    /// Whether nothing is written.
    pub fn is_in_memory(&self) -> bool {
        self.in_memory || self.folder.is_none()
    }

    /// What is kept: once the writes queued before it are made, every
    /// `<flow id>.json` whose name is a flow's id, at most
    /// [`MAX_KEPT_BYTES`]. A file that cannot be read, or holds another
    /// format, is skipped and counted in one log line; `null` is nothing.
    /// It reads files: call it off the UI thread.
    pub async fn load(&self) -> Kept {
        if let Some(worker) = &self.worker {
            if !worker.flush_async(FLUSH_PATIENCE).await {
                tracing::warn!("the flow files queued before a load were not all written in time");
            }
        }
        let Some(folder) = &self.folder else {
            return Kept::default();
        };
        let mut skipped = 0usize;
        let drafts = read_all(&folder.join(DRAFTS), read_draft, &mut skipped);
        let layouts = read_all(&folder.join(LAYOUTS), read_layout, &mut skipped);
        if skipped > 0 {
            tracing::warn!(skipped, "flow files that could not be read were skipped");
        }
        Kept { drafts, layouts }
    }

    /// Keeps `draft` for flow `id`; `None` empties it.
    pub fn write_draft(&self, id: &str, draft: Option<&Draft>) {
        self.write(DRAFTS, id, draft);
    }

    /// Keeps `layout` for flow `id`; `None` empties it.
    pub fn write_layout(&self, id: &str, layout: Option<&FlowLayout>) {
        self.write(LAYOUTS, id, layout);
    }

    fn write<T: Serialize>(&self, kind: &'static str, id: &str, value: Option<&T>) {
        if self.in_memory || !is_flow_id(id) {
            return;
        }
        let Some(folder) = &self.folder else {
            return;
        };
        let bytes = match serde_json::to_vec_pretty(&value) {
            Ok(bytes) => bytes,
            Err(_) => {
                tracing::warn!(kind, "a kept flow file could not be written as JSON");
                return;
            }
        };
        let (dir, name) = (folder.join(kind), format!("{id}.json"));
        match &self.worker {
            Some(worker) => worker.enqueue(
                dir,
                name,
                bytes,
                Some(Box::new(move |_| {
                    tracing::warn!(kind, "a kept flow file could not be written");
                })),
            ),
            None => {
                if atomic_file::write_private(&dir, &name, &bytes).is_err() {
                    tracing::warn!(kind, "a kept flow file could not be written");
                }
            }
        }
    }
}

/// Every file `<flow id>.json` of `dir`, read by `read`: `Ok(None)` is an
/// emptied file, an error a skipped one.
fn read_all<T>(
    dir: &Path,
    read: fn(&[u8]) -> Result<Option<T>, ()>,
    skipped: &mut usize,
) -> BTreeMap<String, T> {
    let mut out = BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
            continue;
        };
        if !is_flow_id(id) {
            *skipped += 1;
            continue;
        }
        let path = entry.path();
        let small = fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_KEPT_BYTES);
        let bytes = if small { fs::read(&path).ok() } else { None };
        match bytes.map(|b| read(&b)) {
            Some(Ok(Some(value))) => {
                out.insert(id.to_owned(), value);
            }
            Some(Ok(None)) => {}
            Some(Err(())) | None => *skipped += 1,
        }
    }
    out
}

fn read_draft(bytes: &[u8]) -> Result<Option<Draft>, ()> {
    let value: Value = serde_json::from_slice(bytes).map_err(drop)?;
    if value.is_null() {
        return Ok(None);
    }
    if value.get("format").and_then(Value::as_u64) != Some(u64::from(DRAFT_FORMAT)) {
        return Err(());
    }
    serde_json::from_value(value).map(Some).map_err(drop)
}

fn read_layout(bytes: &[u8]) -> Result<Option<FlowLayout>, ()> {
    serde_json::from_slice::<Option<FlowLayout>>(bytes).map_err(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_protocol::daemon::{home_entry, HomeEntry};
    use helmsmith_protocol::flow_page::FlowPoint;
    use serde_json::json;

    fn runtime(id: &str) -> RuntimeId {
        RuntimeId::parse(id).unwrap()
    }

    const ONE: &str = "6d1f0d4e-27a4-4f3c-9c1e-0b8f1f8b2c11";
    const TWO: &str = "0e2b5c3a-6f71-4d2e-8a59-2f4a5b6c7d80";

    fn at() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-21T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn draft(flow: Value) -> Draft {
        Draft::new(
            Some(Saved {
                revision: "r1".into(),
                flow: json!({ "id": "a", "nodes": [], "edges": [] }),
            }),
            flow,
            at(),
        )
    }

    fn layout(x: f64) -> FlowLayout {
        [("start".to_owned(), FlowPoint { x, y: 2.0 })]
            .into_iter()
            .collect()
    }

    fn load(files: &FlowFiles) -> Kept {
        futures::executor::block_on(files.load())
    }

    fn files_in(dir: &Path, id: &str) -> FlowFiles {
        FlowFiles::new(dir, &runtime(id))
    }

    #[test]
    fn a_draft_and_a_layout_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let files = files_in(dir.path(), ONE);
        let mut kept = draft(json!({ "id": "a", "nodes": [1], "edges": [] }));
        kept.typed = Some("{ \"half\": ".into());
        files.write_draft("a", Some(&kept));
        files.write_layout("a", Some(&layout(1.5)));
        let back = load(&files);
        assert_eq!(back.drafts.get("a"), Some(&kept));
        assert_eq!(back.layouts.get("a"), Some(&layout(1.5)));
        assert!(dir
            .path()
            .join("app-flows")
            .join(ONE)
            .join("drafts/a.json")
            .is_file());
    }

    #[test]
    fn each_runtime_keeps_its_own_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (files_in(dir.path(), ONE), files_in(dir.path(), TWO));
        one.write_draft("review-and-ship", Some(&draft(json!({ "one": 1 }))));
        two.write_draft("review-and-ship", Some(&draft(json!({ "two": 2 }))));
        one.write_layout("review-and-ship", Some(&layout(1.0)));
        assert_eq!(
            load(&one).drafts["review-and-ship"].flow,
            json!({ "one": 1 })
        );
        assert_eq!(
            load(&two).drafts["review-and-ship"].flow,
            json!({ "two": 2 })
        );
        assert!(load(&two).layouts.is_empty());
    }

    #[test]
    fn an_emptied_draft_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let files = files_in(dir.path(), ONE);
        files.write_draft("a", Some(&draft(json!({}))));
        files.write_layout("a", Some(&layout(1.0)));
        files.write_draft("a", None);
        files.write_layout("a", None);
        let back = load(&files);
        assert!(back.drafts.is_empty() && back.layouts.is_empty());
        let text = fs::read_to_string(dir.path().join("app-flows").join(ONE).join("drafts/a.json"))
            .unwrap();
        assert_eq!(text, "null");
    }

    #[test]
    fn a_broken_or_foreign_file_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let files = files_in(dir.path(), ONE);
        files.write_draft("good", Some(&draft(json!({}))));
        let drafts = dir.path().join("app-flows").join(ONE).join("drafts");
        let mut other = serde_json::to_value(draft(json!({}))).unwrap();
        other["format"] = json!(2);
        for (name, text) in [
            ("..json", "null".to_owned()),
            ("UP.json", serde_json::to_string(&draft(json!({}))).unwrap()),
            ("half.json", "{\"format\": 1, \"fl".to_owned()),
            ("later.json", other.to_string()),
            ("notes.txt", "hello".to_owned()),
        ] {
            fs::write(drafts.join(name), text).unwrap();
        }
        let big = vec![b' '; usize::try_from(MAX_KEPT_BYTES).unwrap() + 1];
        fs::write(drafts.join("big.json"), big).unwrap();
        let back = load(&files);
        assert_eq!(back.drafts.keys().collect::<Vec<_>>(), vec!["good"]);
    }

    #[test]
    fn a_flow_s_keys_keep_their_order() {
        let dir = tempfile::tempdir().unwrap();
        let files = files_in(dir.path(), ONE);
        let flow: Value = serde_json::from_str(r#"{"nodes":[],"id":"a","edges":[]}"#).unwrap();
        files.write_draft("a", Some(&draft(flow)));
        let back = load(&files);
        assert_eq!(
            serde_json::to_string(&back.drafts["a"].flow).unwrap(),
            r#"{"nodes":[],"id":"a","edges":[]}"#
        );
    }

    #[cfg(unix)]
    #[test]
    fn files_are_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let files = files_in(dir.path(), ONE);
        files.write_draft("a", Some(&draft(json!({}))));
        let folder = dir.path().join("app-flows").join(ONE);
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join("app-flows")), 0o700);
        assert_eq!(mode(&folder), 0o700);
        assert_eq!(mode(&folder.join("drafts")), 0o700);
        assert_eq!(mode(&folder.join("drafts/a.json")), 0o600);
    }

    /// A guard: a move of the data folder takes every `app-` name along.
    #[test]
    fn the_folder_is_the_home_s_own() {
        assert_eq!(home_entry(APP_FLOWS_FOLDER), Some(HomeEntry::Whole));
    }

    #[test]
    fn in_memory_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let files = files_in(dir.path(), ONE).in_memory();
        assert!(files.is_in_memory());
        files.write_draft("a", Some(&draft(json!({}))));
        files.write_layout("a", Some(&layout(1.0)));
        assert!(!dir.path().join("app-flows").exists());
    }

    #[test]
    fn files_kept_nowhere_read_and_write_nothing() {
        let files = FlowFiles::nowhere();
        assert!(files.is_in_memory());
        files.write_draft("a", Some(&draft(json!({}))));
        assert_eq!(load(&files), Kept::default());
    }

    #[test]
    fn load_reads_what_was_queued_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let worker = Arc::new(PersistenceWorker::held());
        let files = files_in(dir.path(), ONE).with_worker(worker.clone());
        files.write_draft("a", Some(&draft(json!({ "queued": true }))));
        assert_eq!(worker.queued().len(), 1);
        assert!(!dir.path().join("app-flows").exists());
        // A shell made again reads what the one before it queued.
        let again = files_in(dir.path(), ONE).with_worker(worker);
        assert_eq!(load(&again).drafts["a"].flow, json!({ "queued": true }));
    }

    #[test]
    fn an_id_that_is_not_a_flow_s_is_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let files = files_in(dir.path(), ONE);
        for id in ["../escape", "UP", ""] {
            files.write_draft(id, Some(&draft(json!({}))));
        }
        assert!(!dir.path().join("app-flows").exists());
        assert!(!dir.path().join("escape.json").exists());
    }

    #[test]
    fn debug_prints_no_flow() {
        let mut kept = draft(json!({ "description": "sekrit-words" }));
        kept.typed = Some("sekrit-words".into());
        let printed = format!("{kept:?}");
        assert!(!printed.contains("sekrit-words"), "{printed}");
    }
}
