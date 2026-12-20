//! The operations' model, which the plugins' state hosts for the operations
//! ([`HostedModel`]), so that its actions and the daemon's events change it
//! with the plugins' own; and how the operations read it ([`OperationsIn`]).

use std::any::Any;
use std::sync::LazyLock;

use gpui_kit::App;
use helmsmith_protocol::event::EventKind;

use crate::operations::{moves_operations, OperationsAction, OperationsModel, FEATURE};
use crate::plugins_model::PluginsModel;
use crate::registry::{ActionRoute, FeatureAction, FeatureId};
use crate::shell_state::plugins::{route, HostedModel};
use crate::shell_state::{PluginsState, StateParts};

/// The operations' model as the plugins' state hosts it.
#[derive(Default)]
struct OperationsSlot {
    model: OperationsModel,
    /// The event being applied is a plugin's update that may change the
    /// operations listed, judged against the plugin's status before it.
    moved: bool,
}

impl HostedModel for OperationsSlot {
    fn feature(&self) -> FeatureId {
        FEATURE
    }

    fn apply(&mut self, action: FeatureAction) -> Option<bool> {
        action
            .into_message::<OperationsAction>()
            .map(|action| self.model.apply(action))
    }

    fn before_event(&mut self, kind: &EventKind, plugins: &PluginsModel) {
        self.moved = match kind {
            EventKind::PluginUpdated(status) => {
                moves_operations(plugins.plugin(&status.id), status)
            }
            _ => false,
        };
    }

    /// Applies the event; a plugin's update that may change the operations
    /// listed marks them to be read again.
    fn apply_event(&mut self, kind: &EventKind) -> bool {
        let applied = self.model.apply_event(kind);
        let marked = std::mem::take(&mut self.moved) && self.model.mark_stale();
        applied || marked
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Hosts the operations' model in the plugins' state of a shell's state.
pub fn host(parts: &StateParts<'_>, cx: &mut App) {
    let Some(plugins) = parts.parts().expect::<gpui_kit::Entity<PluginsState>>() else {
        return;
    };
    plugins.update(cx, |plugins, _| {
        plugins.host(Box::new(OperationsSlot::default()));
    });
}

/// The route of the operations' actions: to their model in `plugins`.
pub fn action_route(plugins: &gpui_kit::Entity<PluginsState>) -> (FeatureId, ActionRoute) {
    (FEATURE, route(plugins))
}

/// The operations' model, as the plugins' state holds it for the
/// operations.
pub trait OperationsIn {
    /// The prompt-based operations, their follow-ups, caps and calls.
    fn operations(&self) -> &OperationsModel;
}

/// What a read finds when the operations' model was not hosted: none.
static NONE_HOSTED: LazyLock<OperationsModel> = LazyLock::new(OperationsModel::default);

impl OperationsIn for PluginsState {
    /// The hosted model; when none was hosted, the mistake is reported (an
    /// error log and a `debug_assert!`) and an empty model is read.
    fn operations(&self) -> &OperationsModel {
        self.hosted::<OperationsSlot>().map_or_else(
            || {
                tracing::error!("the operations' model was not hosted");
                debug_assert!(false, "the operations' model was not hosted");
                &*NONE_HOSTED
            },
            |slot| &slot.model,
        )
    }
}
