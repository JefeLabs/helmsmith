//! `flows_changed`: published after a save or a delete, and when a read
//! finds what it reads from changed since the last read, whoever changed it
//! (a pull, a fetch, a commit or a file edited by hand).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use helmsmith_kernel::events::EventBus;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::flow::FlowsKept;

use crate::plumbing::Refs;
use crate::runtime_folder::{runtime_revision, RuntimeFile};

/// What one read read from, always whole: where flows are kept, META's
/// default branch and `origin`'s (two keys, never folded into the one read
/// from), every `flows/*` branch's tip, and each runtime file's revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    kept: FlowsKept,
    refs: BTreeMap<String, String>,
}

impl Seen {
    pub(crate) fn new(kept: FlowsKept) -> Seen {
        Seen {
            kept,
            refs: BTreeMap::new(),
        }
    }

    /// Where flows are kept.
    pub(crate) fn kept(&self) -> FlowsKept {
        self.kept
    }

    /// META's refs as one `for-each-ref` read them, its default `default`.
    pub(crate) fn with_refs(mut self, default: &str, refs: &Refs) -> Seen {
        if let Some(local) = &refs.local {
            self.refs
                .insert(format!("refs/heads/{default}"), local.clone());
        }
        if let Some(fetched) = &refs.fetched {
            self.refs
                .insert(format!("refs/remotes/origin/{default}"), fetched.clone());
        }
        for branch in &refs.branches {
            let tip = if branch.link {
                format!("link {}", branch.tip)
            } else {
                branch.tip.clone()
            };
            self.refs
                .insert(format!("refs/heads/flows/{}", branch.name), tip);
        }
        self
    }

    /// The runtime folder's files, each by its revision (or why it is not a
    /// flow's file).
    pub(crate) fn with_files(mut self, files: &[RuntimeFile]) -> Seen {
        for file in files {
            let revision = match &file.read {
                Ok(bytes) => runtime_revision(bytes),
                Err(reason) => (*reason).to_owned(),
            };
            self.refs.insert(format!("runtime:{}", file.name), revision);
        }
        self
    }
}

/// The last [`Seen`], and the event it publishes.
#[derive(Default)]
pub(crate) struct Changes {
    last: Mutex<Option<Seen>>,
}

impl Changes {
    /// Records `now`; publishes one `FlowsChanged` when a last one existed
    /// and differs. The first read since the daemon started publishes
    /// nothing.
    pub(crate) fn after_read(&self, now: Seen, bus: &EventBus) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = last.as_ref().is_some_and(|last| *last != now);
        *last = Some(now);
        drop(last);
        if changed {
            bus.publish(EventKind::FlowsChanged {});
        }
    }

    /// Records `now` and publishes one `FlowsChanged`.
    pub(crate) fn after_write(&self, now: Seen, bus: &EventBus) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
        bus.publish(EventKind::FlowsChanged {});
    }
}
