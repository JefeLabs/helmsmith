//! What other features add to the Intents pane ([`IntentsPaneParts`]): the
//! parts of an intent's action bar the pane does not draw itself, after what
//! the intent's state offers, drawn with the command the pane is waiting for
//! ([`PaneNow`]), and with a handle on the pane ([`IntentsPaneHost`])
//! through which a press runs its command through [`IntentsPane::run`]'s
//! path: one at a time, its failure on the screen's error line.
//!
//! The intents provide the store as one of the shell's parts; a feature adds
//! its part when it registers. The pane makes its own of each part, with its
//! services and its handle; the store keeps only the makers, which hold
//! nothing of a shell, so the shell's parts store never keeps the shell's
//! services alive through it.

use std::cell::RefCell;
use std::time::Duration;

use gpui_kit::{AnyElement, App, Context, WeakEntity, Window};
use helmsmith_protocol::intent::Intent;

use super::{Busy, IntentsPane};
use crate::link::IntentAnswer;
use crate::shell_state::ShellServices;

/// What a feature adds to the Intents pane: made by the pane when it is
/// made ([`MakeIntentsPanePart`]).
pub trait IntentsPanePart {
    /// What this part adds to `intent`'s action bar, after what the intent's
    /// state offers; empty when it adds nothing to this intent.
    fn detail_actions(&self, intent: &Intent, pane: &PaneNow, cx: &App) -> Vec<AnyElement>;
}

/// What a part reads of the pane as the pane draws it: the command it
/// waits for, if any.
pub struct PaneNow {
    busy: Option<Busy>,
}

impl PaneNow {
    pub(super) fn new(busy: Option<Busy>) -> Self {
        Self { busy }
    }

    /// The command in flight, if any: every command is off then, and the
    /// control that sent it shows the spinner.
    pub fn busy(&self) -> Option<Busy> {
        self.busy
    }
}

/// Makes the pane's own of a part, with the pane's services and its handle.
pub type MakeIntentsPanePart =
    Box<dyn Fn(&ShellServices, &IntentsPaneHost, &mut App) -> Box<dyn IntentsPanePart>>;

/// What the features add to the Intents pane, in the order they added it:
/// the intents provide it ([`crate::shell_state::intents::provide`]), and a
/// feature adds its part when it registers.
#[derive(Default)]
pub struct IntentsPaneParts {
    parts: RefCell<Vec<MakeIntentsPanePart>>,
}

impl IntentsPaneParts {
    /// Adds a part, after those added before.
    pub fn add(&self, make: MakeIntentsPanePart) {
        self.parts.borrow_mut().push(make);
    }

    /// The pane's own of each part, with its `services` and its handle
    /// `host`, in the order they were added.
    pub fn make(
        &self,
        services: &ShellServices,
        host: &IntentsPaneHost,
        cx: &mut App,
    ) -> Vec<Box<dyn IntentsPanePart>> {
        self.parts
            .borrow()
            .iter()
            .map(|make| make(services, host, cx))
            .collect()
    }
}

/// A part's handle on the Intents pane, for its presses: the command in
/// flight, a run of a part's command, and the error line. It holds the pane
/// weakly: once the pane is gone it waits for nothing and runs nothing.
#[derive(Clone)]
pub struct IntentsPaneHost {
    pane: WeakEntity<IntentsPane>,
}

impl IntentsPaneHost {
    pub(super) fn new(pane: WeakEntity<IntentsPane>) -> Self {
        Self { pane }
    }

    /// Whether the pane still exists.
    pub fn alive(&self) -> bool {
        self.pane.upgrade().is_some()
    }

    /// The command in flight, if any.
    pub fn busy(&self, cx: &App) -> Option<Busy> {
        self.pane.upgrade().and_then(|pane| pane.read(cx).busy())
    }

    /// Runs `command` as `key` through the pane's one command path
    /// ([`IntentsPane::run`]'s), waiting for its answer at most `timeout`;
    /// `done` gets the answered intent. Nothing when the pane is gone, or
    /// while another command is in flight.
    pub fn run(
        &self,
        key: Busy,
        timeout: Duration,
        command: IntentAnswer,
        done: impl FnOnce(&mut IntentsPane, Intent, &mut Window, &mut Context<IntentsPane>) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(pane) = self.pane.upgrade() else {
            return;
        };
        pane.update(cx, |pane, cx| {
            pane.run_waiting(key, timeout, command, done, window, cx);
        });
    }

    /// Puts `text` on the screen's error line.
    pub fn show_error(&self, text: String, cx: &mut App) {
        let Some(pane) = self.pane.upgrade() else {
            return;
        };
        pane.update(cx, |pane, cx| {
            pane.error = Some(text);
            cx.notify();
        });
    }
}
