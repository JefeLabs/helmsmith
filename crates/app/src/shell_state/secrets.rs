//! The daemon's secrets overview: [`SecretsState`].

use gpui_kit::Entity;
use helmsmith_protocol::secrets::SecretsOverview;

use crate::model::{Action, ShellModel};

use super::ShellServices;

/// Owned ONLY by [`SecretsState`] and observed by these Settings views:
/// [`SecretsSection`](crate::views::settings::secrets::SecretsSection),
/// Sign-ins' `SignInsSection` and its `AssignForm`, and the Sandbox part's
/// secrets list (`SandboxRoutes`).
#[derive(Default)]
pub struct SecretsState {
    secrets: Option<SecretsOverview>,
}

impl SecretsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn secrets(&self) -> Option<&SecretsOverview> {
        self.secrets.as_ref()
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.secrets = model.secrets().cloned();
    }

    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::SecretsLoaded(overview) => {
                let changed = self.secrets.as_ref() != Some(&overview);
                self.secrets = Some(overview);
                changed
            }
            Action::SecretsUnknown => self.secrets.take().is_some(),
            _ => false,
        }
    }
}

/// The secrets overview as a shell's services hold it.
pub trait SecretsOf {
    /// The state.
    fn secrets(&self) -> Entity<SecretsState>;
}

impl SecretsOf for ShellServices {
    fn secrets(&self) -> Entity<SecretsState> {
        self.secrets_state.clone()
    }
}
