//! A runtime's flows as a shell holds them: [`FlowsState`]. The list, read
//! when a view asks and again after each `flows_changed` once it was read;
//! and the drafts and canvas positions this computer keeps for the
//! runtime ([`Kept`]), loaded off the UI thread when the shell is made.
//!
//! No log line here holds a flow, a flow's id, a draft or a daemon's
//! sentence: kinds and counts only.

use std::collections::BTreeMap;

use gpui_kit::{App, AppContext as _, Context, Entity, Task, WeakEntity};
use helmsmith_desktop::app_root::RootPersistence;
use helmsmith_desktop::link::CommandSource as _;
use helmsmith_desktop::registry::EventSubscriber;
use helmsmith_flows_model::keep::{Draft, FlowFiles, Kept};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::flow::FlowList;
use helmsmith_protocol::flow_page::FlowLayout;

use super::{ConnectionState, HomeNotHeld, ShellServices, StateParts};
use crate::link::FlowCommandsOf as _;

/// Changes made before the kept files were loaded, laid over them once
/// they are: an entry of `None` empties it.
#[derive(Default)]
struct Early {
    drafts: BTreeMap<String, Option<Draft>>,
    layouts: BTreeMap<String, Option<FlowLayout>>,
}

/// A runtime's flows: the list and what this computer keeps of them.
pub struct FlowsState {
    connection: WeakEntity<ConnectionState>,
    list: Option<FlowList>,
    list_failed: bool,
    /// Whether a view asked for the list: then each `flows_changed` reads
    /// it again.
    list_asked: bool,
    /// The number of the last read of the list: an older answer is dropped.
    list_reads: u64,
    list_task: Option<Task<()>>,
    files: FlowFiles,
    /// This process does not hold the app home's lock.
    not_held: bool,
    kept: Option<Kept>,
    early: Early,
    load_task: Option<Task<()>>,
    changes: u64,
    /// The Flows view, once it is made.
    panel: Option<WeakEntity<crate::views::flow_panel::FlowPanel>>,
    /// A flow asked to be shown before the view was made.
    to_show: Option<String>,
}

impl FlowsState {
    /// The state of a shell whose connection is `connection`, keeping its
    /// files in `files`; the kept files are loaded at once, off the UI
    /// thread.
    pub fn new(
        connection: WeakEntity<ConnectionState>,
        files: FlowFiles,
        cx: &mut Context<Self>,
    ) -> Self {
        let loading = files.clone();
        let load = cx.background_spawn(async move { loading.load().await });
        let load_task = cx.spawn(async move |this, cx| {
            let kept = load.await;
            let _ = this.update(cx, |this, cx| this.loaded(kept, cx));
        });
        Self {
            connection,
            list: None,
            list_failed: false,
            list_asked: false,
            list_reads: 0,
            list_task: None,
            files,
            not_held: false,
            kept: None,
            early: Early::default(),
            load_task: Some(load_task),
            changes: 0,
            panel: None,
            to_show: None,
        }
    }

    /// The list as last read; `None` before the first answer.
    pub fn list(&self) -> Option<&FlowList> {
        self.list.as_ref()
    }

    /// Whether the last read of the list failed.
    pub fn list_failed(&self) -> bool {
        self.list_failed
    }

    /// Reads the list; from then on, each `flows_changed` reads it again.
    /// An answer older than the last read asked for is dropped.
    pub fn read_list(&mut self, cx: &mut Context<Self>) {
        self.list_asked = true;
        self.list_reads += 1;
        let read = self.list_reads;
        let answer = self.connection.upgrade().and_then(|connection| {
            connection
                .read(cx)
                .flow_commands()
                .map(|commands| commands.flows())
        });
        let Some(answer) = answer else {
            tracing::debug!("the flows could not be read: no commands");
            self.list_failed = true;
            cx.notify();
            return;
        };
        self.list_task = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if read != this.list_reads {
                    return;
                }
                match answer {
                    Ok(list) => {
                        this.list = Some(list);
                        this.list_failed = false;
                    }
                    Err(e) => {
                        tracing::debug!(failure = %e.logged(), "the flows could not be read");
                        this.list_failed = true;
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Takes `list` as the list read, as a fetch answers it.
    pub fn set_list(&mut self, list: FlowList, cx: &mut Context<Self>) {
        self.list_reads += 1;
        self.list = Some(list);
        self.list_failed = false;
        cx.notify();
    }

    /// What this computer keeps for the runtime; `None` until it is loaded.
    pub fn kept(&self) -> Option<&Kept> {
        self.kept.as_ref()
    }

    /// Whether nothing is written to disk: this process does not hold the
    /// app home's lock, so a flow's tab keeps its edits in memory only.
    pub fn in_memory(&self) -> bool {
        self.files.is_in_memory()
    }

    /// Whether this process does not hold the app home's lock, so edits are kept in memory
    /// only until the other window closes. Files kept nowhere at all (a shell given none) are
    /// not this.
    pub fn not_held(&self) -> bool {
        self.not_held
    }

    /// Keeps `draft` for flow `id` (`None` empties it): in memory at once,
    /// then in its file.
    pub fn keep_draft(&mut self, id: &str, draft: Option<Draft>, cx: &mut Context<Self>) {
        self.files.write_draft(id, draft.as_ref());
        match &mut self.kept {
            Some(kept) => match draft {
                Some(draft) => {
                    kept.drafts.insert(id.to_owned(), draft);
                }
                None => {
                    kept.drafts.remove(id);
                }
            },
            None => {
                self.early.drafts.insert(id.to_owned(), draft);
            }
        }
        cx.notify();
    }

    /// Keeps `layout` for flow `id` (`None` empties it): in memory at once,
    /// then in its file.
    pub fn keep_layout(&mut self, id: &str, layout: Option<FlowLayout>) {
        self.files.write_layout(id, layout.as_ref());
        match &mut self.kept {
            Some(kept) => match layout {
                Some(layout) => {
                    kept.layouts.insert(id.to_owned(), layout);
                }
                None => {
                    kept.layouts.remove(id);
                }
            },
            None => {
                self.early.layouts.insert(id.to_owned(), layout);
            }
        }
    }

    /// The Flows view, once it is made.
    pub fn panel(&self) -> Option<Entity<crate::views::flow_panel::FlowPanel>> {
        self.panel.as_ref().and_then(WeakEntity::upgrade)
    }

    pub(crate) fn set_panel(&mut self, panel: WeakEntity<crate::views::flow_panel::FlowPanel>) {
        self.panel = Some(panel);
    }

    /// Keeps flow `id` to be shown once the Flows view is made.
    pub fn ask_to_show(&mut self, id: &str) {
        self.to_show = Some(id.to_owned());
    }

    /// The flow asked to be shown before the view was made.
    pub(crate) fn take_to_show(&mut self) -> Option<String> {
        self.to_show.take()
    }

    /// One more at each `flows_changed`: a flow's tab reads its flow again
    /// when it moves on.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Takes in one of the daemon's events; whether anything changed.
    pub fn apply_event(&mut self, kind: &EventKind, cx: &mut Context<Self>) -> bool {
        if !matches!(kind, EventKind::FlowsChanged {}) {
            return false;
        }
        self.changes += 1;
        if self.list_asked {
            self.read_list(cx);
        }
        true
    }

    fn loaded(&mut self, mut kept: Kept, cx: &mut Context<Self>) {
        let early = std::mem::take(&mut self.early);
        for (id, draft) in early.drafts {
            match draft {
                Some(draft) => kept.drafts.insert(id, draft),
                None => kept.drafts.remove(&id),
            };
        }
        for (id, layout) in early.layouts {
            match layout {
                Some(layout) => kept.layouts.insert(id, layout),
                None => kept.layouts.remove(&id),
            };
        }
        tracing::debug!(
            drafts = kept.drafts.len(),
            layouts = kept.layouts.len(),
            "the kept flow files were loaded"
        );
        self.kept = Some(kept);
        self.load_task = None;
        cx.notify();
    }
}

/// The flows as a shell's services hold them.
pub trait FlowsOf {
    /// The state.
    fn flows(&self) -> Entity<FlowsState>;
}

impl FlowsOf for ShellServices {
    fn flows(&self) -> Entity<FlowsState> {
        self.state::<FlowsState>()
    }
}

/// The flows' subscriber to the daemon's events: `flows_changed`.
pub fn event_subscriber(flows: &Entity<FlowsState>) -> EventSubscriber {
    let (apply, notify) = (flows.downgrade(), flows.downgrade());
    EventSubscriber {
        owner: flows.entity_id(),
        apply: Box::new(move |event, cx| {
            matches!(event.kind, EventKind::FlowsChanged {})
                && apply
                    .update(cx, |flows, cx| flows.apply_event(&event.kind, cx))
                    .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// Makes the flows' state of a shell's state and provides it. Its files are
/// the ones the shell was given (none: kept in memory only), written by the
/// root's persistence worker when there is one, and in memory only in a
/// process that does not hold the app home's lock.
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let connection = parts.connection().clone();
    let not_held = connection.read(cx).given().get::<HomeNotHeld>().is_some();
    let files = {
        let given = connection.read(cx).given();
        let mut files = given.get::<FlowFiles>().cloned();
        if let (Some(f), Some(RootPersistence(Some(worker)))) =
            (files.as_mut(), given.get::<RootPersistence>())
        {
            *f = f.clone().with_worker(worker.clone());
        }
        match files {
            Some(files) if !not_held => files,
            Some(files) => files.in_memory(),
            None => FlowFiles::nowhere(),
        }
    };
    let weak = connection.downgrade();
    let flows = cx.new(|cx| {
        let mut flows = FlowsState::new(weak, files, cx);
        flows.not_held = not_held;
        flows
    });
    parts.parts().provide(flows);
}
