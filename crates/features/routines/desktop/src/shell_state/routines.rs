//! The routines' state of a shell: the model ([`RoutinesModel`]), which the
//! feature's actions and the daemon's `routines_changed` and
//! `routine_run_updated` change; how a view reads it ([`RoutinesOf`]); its
//! subscriber to the events and the route of its actions.

use gpui_kit::{App, AppContext as _, Context, Entity};
use helmsmith_protocol::event::EventKind;

use crate::registry::{ActionRoute, EventSubscriber, FeatureAction, FeatureId};
use crate::routines::{RoutinesAction, RoutinesModel, FEATURE};
use crate::shell_state::{ShellServices, StateParts};

/// The routines the shell holds, and nothing else.
#[derive(Debug, Default)]
pub struct RoutinesState {
    model: RoutinesModel,
}

impl RoutinesState {
    /// The model.
    pub fn model(&self) -> &RoutinesModel {
        &self.model
    }

    /// The runs live events brought since the last take ([`RoutinesModel::take_news`]).
    pub fn take_news(&mut self) -> Vec<helmsmith_protocol::routine::RoutineRun> {
        self.model.take_news()
    }

    /// Applies one of the feature's actions; notifies when it changed the
    /// model, and says whether it did.
    pub fn apply(&mut self, action: RoutinesAction, cx: &mut Context<Self>) -> bool {
        let changed = self.model.apply(action);
        if changed {
            cx.notify();
        }
        changed
    }
}

/// Makes the routines' state of a shell's state.
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let state = cx.new(|_| RoutinesState::default());
    parts.parts().provide(state);
}

/// The routines' subscriber to the daemon's events: `routines_changed` and
/// `routine_run_updated`.
pub fn events(state: &Entity<RoutinesState>) -> EventSubscriber {
    let (apply, notify) = (state.downgrade(), state.downgrade());
    EventSubscriber {
        owner: state.entity_id(),
        apply: Box::new(move |event, cx| {
            let ours = matches!(
                event.kind,
                EventKind::RoutinesChanged {} | EventKind::RoutineRunUpdated(_)
            );
            ours && apply
                .update(cx, |state, _| state.model.apply_event(&event.kind))
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// The route of the routines' actions: to their state, which is told when
/// one changed it.
pub fn action_route(state: &Entity<RoutinesState>) -> (FeatureId, ActionRoute) {
    let state = state.downgrade();
    let route: ActionRoute = Box::new(move |action: FeatureAction, cx| {
        let Some(action) = action.into_message::<RoutinesAction>() else {
            tracing::error!("an action the routines' state does not hold");
            return false;
        };
        state
            .update(cx, |state, cx| state.apply(action, cx))
            .unwrap_or(false)
    });
    (FEATURE, route)
}

/// The routines' state, as a shell's services hold it.
pub trait RoutinesOf {
    /// The state.
    fn routines(&self) -> Entity<RoutinesState>;
}

impl RoutinesOf for ShellServices {
    fn routines(&self) -> Entity<RoutinesState> {
        self.state::<RoutinesState>()
    }
}
