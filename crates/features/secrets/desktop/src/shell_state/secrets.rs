//! The daemon's secrets overview: [`SecretsState`].

use gpui_kit::{App, AppContext as _, Entity};
use helmsmith_protocol::secrets::SecretsOverview;

use crate::model::{Action, ShellModel};
use crate::registry::ActionTaker;

use super::{ShellServices, StateParts};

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
        self.state::<SecretsState>()
    }
}

/// The secrets' taker of the shell's own actions: the overview loaded, or
/// unknown.
pub fn action_taker(state: &Entity<SecretsState>) -> ActionTaker {
    let (take, notify) = (state.downgrade(), state.downgrade());
    ActionTaker {
        owner: state.entity_id(),
        owns: |action| matches!(action, Action::SecretsLoaded(_) | Action::SecretsUnknown),
        take: Box::new(move |action, cx| {
            take.update(cx, |secrets, _| secrets.apply_action(action))
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// Makes the secrets' state of a shell's state, seeds it from the model and
/// provides it.
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let secrets = cx.new(|_| SecretsState::new());
    secrets.update(cx, |secrets, _| secrets.seed_from_model(parts.model()));
    parts.parts().provide(secrets);
}
