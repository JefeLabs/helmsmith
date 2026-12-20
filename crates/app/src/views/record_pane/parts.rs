//! What other features add to the Record panel ([`RecordPaneParts`]): the
//! buttons of the host actions the pane does not draw itself, each at its
//! action's place in the row of host actions ([`RecordPanePart::host_action`]),
//! with a handle on the pane ([`RecordPaneHost`]) through which a press runs
//! its command in the pane's one command slot, as the pane's own actions do.
//!
//! The plugins provide the store as one of the shell's parts; a feature adds
//! its part when it registers. The pane makes its own of each part, with its
//! services and its handle; the store keeps only the makers, which hold
//! nothing of a shell, so the shell's parts store never keeps the shell's
//! services alive through it.

use std::cell::RefCell;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use gpui_kit::{AnyElement, App, WeakEntity, Window};

use super::actions::Command;
use super::{RecordKey, RecordPanel};
use crate::link::LinkError;
use crate::record_actions_vm::HostAction;
use crate::shell_state::ShellServices;
use crate::views::command_slot::CommandOutcome;

/// What a feature adds to the Record panel: made by the pane when it is
/// made ([`MakeRecordPanePart`]).
pub trait RecordPanePart {
    /// The button of `action`, a host action of the record `record` shown,
    /// when this part draws that action; `None` otherwise.
    fn host_action(
        &self,
        record: &RecordKey,
        action: &HostAction,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement>;
}

/// Makes the pane's own of a part, with the pane's services and its handle.
pub type MakeRecordPanePart =
    Box<dyn Fn(&ShellServices, &RecordPaneHost, &mut App) -> Box<dyn RecordPanePart>>;

/// What the features add to the Record panel, in the order they added it:
/// the plugins provide it ([`crate::shell_state::plugins::provide`]), and a
/// feature adds its part when it registers.
#[derive(Default)]
pub struct RecordPaneParts {
    parts: RefCell<Vec<MakeRecordPanePart>>,
}

impl RecordPaneParts {
    /// Adds a part, after those added before.
    pub fn add(&self, make: MakeRecordPanePart) {
        self.parts.borrow_mut().push(make);
    }

    /// The pane's own of each part, with its `services` and its handle
    /// `host`, in the order they were added.
    pub fn make(
        &self,
        services: &ShellServices,
        host: &RecordPaneHost,
        cx: &mut App,
    ) -> Vec<Box<dyn RecordPanePart>> {
        self.parts
            .borrow()
            .iter()
            .map(|make| make(services, host, cx))
            .collect()
    }
}

/// A part's handle on the Record panel: whether the pane's command slot is
/// busy, whether it waits for a part's command on a record, and a run of a
/// part's command in it. It holds the pane weakly: once the pane is gone it
/// is busy with nothing and runs nothing.
#[derive(Clone)]
pub struct RecordPaneHost {
    pane: WeakEntity<RecordPanel>,
}

impl RecordPaneHost {
    /// The handle on `pane`, which the pane makes its parts with.
    pub fn new(pane: WeakEntity<RecordPanel>) -> Self {
        Self { pane }
    }

    /// Whether the pane still exists.
    pub fn alive(&self) -> bool {
        self.pane.upgrade().is_some()
    }

    /// Whether a command of the pane's waits: every action is off then.
    pub fn busy(&self, cx: &App) -> bool {
        self.pane
            .upgrade()
            .is_some_and(|pane| pane.read(cx).command_slot.is_busy())
    }

    /// Whether the command the pane waits for is the part `part`'s, on
    /// `record`.
    pub fn waits_for(&self, part: &'static str, record: &RecordKey, cx: &App) -> bool {
        self.pane
            .upgrade()
            .is_some_and(|pane| pane.read(cx).waits_for(Command::Part(part), record))
    }

    /// Runs the part `part`'s `command` on `record` in the pane's command
    /// slot, waiting at most `timeout`; `on_done` gets its outcome, and the
    /// pane is told after it. Nothing when the pane is gone.
    #[allow(clippy::too_many_arguments)]
    pub fn run<T: 'static>(
        &self,
        part: &'static str,
        record: RecordKey,
        timeout: Duration,
        command: LocalBoxFuture<'static, Result<T, LinkError>>,
        window: &mut Window,
        cx: &mut App,
        on_done: impl FnOnce(CommandOutcome<T>, &mut Window, &mut App) + 'static,
    ) {
        let Some(pane) = self.pane.upgrade() else {
            return;
        };
        pane.update(cx, |pane, cx| {
            pane.command_slot.spawn_in(
                |this| &mut this.command_slot,
                (record, Command::Part(part)),
                timeout,
                command,
                window,
                cx,
                move |_, _, outcome, window, cx| {
                    on_done(outcome, window, cx);
                    cx.notify();
                },
            );
        });
    }
}
