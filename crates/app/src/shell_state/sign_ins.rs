//! The daemon's sign-ins overview: [`SignInsState`].

use helmsmith_protocol::sign_ins::SignInsOverview;

use crate::model::{Action, ShellModel};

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
