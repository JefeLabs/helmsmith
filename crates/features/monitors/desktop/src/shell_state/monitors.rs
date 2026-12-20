//! The monitors' model, which the plugins' state hosts for the monitors
//! ([`HostedModel`]), so that its actions and the daemon's events change it
//! with the plugins' own; and how the monitors read it ([`MonitorsIn`]).

use std::any::Any;
use std::sync::LazyLock;

use gpui_kit::App;
use helmsmith_protocol::event::EventKind;

use crate::monitors::{MonitorsAction, MonitorsModel, FEATURE};
use crate::registry::{ActionRoute, FeatureAction, FeatureId};
use crate::shell_state::plugins::{route, HostedModel};
use crate::shell_state::{PluginsState, StateParts};

/// The monitors' model as the plugins' state hosts it.
#[derive(Default)]
struct MonitorsSlot {
    model: MonitorsModel,
}

impl HostedModel for MonitorsSlot {
    fn feature(&self) -> FeatureId {
        FEATURE
    }

    fn apply(&mut self, action: FeatureAction) -> Option<bool> {
        action
            .into_message::<MonitorsAction>()
            .map(|action| self.model.apply(action))
    }

    fn apply_event(&mut self, kind: &EventKind) -> bool {
        self.model.apply_event(kind)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Hosts the monitors' model in the plugins' state of a shell's state.
pub fn host(parts: &StateParts<'_>, cx: &mut App) {
    let Some(plugins) = parts.parts().expect::<gpui_kit::Entity<PluginsState>>() else {
        return;
    };
    plugins.update(cx, |plugins, _| {
        plugins.host(Box::new(MonitorsSlot::default()));
    });
}

/// The route of the monitors' actions: to their model in `plugins`.
pub fn action_route(plugins: &gpui_kit::Entity<PluginsState>) -> (FeatureId, ActionRoute) {
    (FEATURE, route(plugins))
}

/// The monitors' model, as the plugins' state holds it for the monitors.
pub trait MonitorsIn {
    /// The monitors and their alerts.
    fn monitors(&self) -> &MonitorsModel;
}

/// What a read finds when the monitors' model was not hosted: none.
static NONE_HOSTED: LazyLock<MonitorsModel> = LazyLock::new(MonitorsModel::default);

impl MonitorsIn for PluginsState {
    /// The hosted model; when none was hosted, the mistake is reported (an
    /// error log and a `debug_assert!`) and an empty model is read.
    fn monitors(&self) -> &MonitorsModel {
        self.hosted::<MonitorsSlot>().map_or_else(
            || {
                tracing::error!("the monitors' model was not hosted");
                debug_assert!(false, "the monitors' model was not hosted");
                &*NONE_HOSTED
            },
            |slot| &slot.model,
        )
    }
}
