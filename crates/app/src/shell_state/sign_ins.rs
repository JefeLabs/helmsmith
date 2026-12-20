//! The daemon's sign-ins overview: [`SignInsState`].

use gpui_kit::Entity;
use helmsmith_protocol::sign_ins::SignInsOverview;

use crate::model::{Action, ShellModel};
use crate::registry::ActionTaker;

use super::ShellServices;

/// Owned ONLY by [`SignInsState`]: the daemon's sign-ins overview, which the
/// sign-ins views of this shell's runtime observe. A twin of
/// [`SecretsState`](super::secrets::SecretsState).
#[derive(Default)]
pub struct SignInsState {
    sign_ins: Option<SignInsOverview>,
}

impl SignInsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sign_ins(&self) -> Option<&SignInsOverview> {
        self.sign_ins.as_ref()
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.sign_ins = model.sign_ins().cloned();
    }

    /// Whether `action` changed what the state holds.
    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::SignInsLoaded(overview) => {
                let changed = self.sign_ins.as_ref() != Some(&overview);
                self.sign_ins = Some(overview);
                changed
            }
            Action::SignInsUnknown => self.sign_ins.take().is_some(),
            _ => false,
        }
    }
}

/// The sign-ins overview as a shell's services hold it.
pub trait SignInsOf {
    /// The state.
    fn sign_ins(&self) -> Entity<SignInsState>;
}

impl SignInsOf for ShellServices {
    fn sign_ins(&self) -> Entity<SignInsState> {
        self.sign_ins_state.clone()
    }
}

/// The sign-ins' taker of the shell's own actions: the overview loaded, or
/// unknown.
pub fn action_taker(state: &Entity<SignInsState>) -> ActionTaker {
    let (take, notify) = (state.downgrade(), state.downgrade());
    ActionTaker {
        owner: state.entity_id(),
        owns: |action| matches!(action, Action::SignInsLoaded(_) | Action::SignInsUnknown),
        take: Box::new(move |action, cx| {
            take.update(cx, |sign_ins, _| sign_ins.apply_action(action))
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}
