//! The plugins and their tools, the selected record, the action runs, and
//! the models other features keep with them ([`HostedModel`]: the monitors'
//! and the operations'): [`PluginsState`].

use std::any::Any;
use std::rc::Rc;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, WeakEntity};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::plugin::{PluginState, ResourceItem};

use crate::action_runs::{self, ActionRunsAction, ActionRunsModel};
use crate::link::tools::ToolsRecordChoices;
use crate::plugins_model::{self, PluginsAction, PluginsModel};
use crate::registry::{
    ActionRoute, BatchHook, EventSubscriber, FeatureAction, FeatureId, Settled, ViewWatch,
};
use crate::shell::Shell;
use crate::tool_icons::IconCache;
use crate::tools_vm::{placement, Placement};
use crate::views::input_form::RecordChoices;
use crate::views::record_pane::parts::RecordPaneParts;
use crate::views::tool_view::parts::ToolViewParts;

use super::domains::{ChromeState, RecordSelection, RightDockReads, SharedHooks};
use super::facade::ShellState;
use super::{SelectedRecord, ShellServices, StateParts};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginsEvent {
    ShowRecord,
}

/// A model another feature keeps in the plugins' state, so that its actions
/// and the daemon's events change it with the plugins' own, told in the
/// plugins' one notify per batch: the monitors' and the operations'. Each
/// feature hosts its own when the shell's states are made, in the order its
/// events are applied after the plugins' and the runs'.
pub trait HostedModel {
    /// The feature whose actions it takes.
    fn feature(&self) -> FeatureId;
    /// Applies one of its feature's actions; whether it changed. `None` when
    /// the action is not of its feature's kind.
    fn apply(&mut self, action: FeatureAction) -> Option<bool>;
    /// Before the daemon's event `kind` is applied, with the plugins as they
    /// were: what the model reads of them.
    fn before_event(&mut self, _kind: &EventKind, _plugins: &PluginsModel) {}
    /// Applies the daemon's event `kind`, after the plugins' and the runs'
    /// models; whether it changed.
    fn apply_event(&mut self, kind: &EventKind) -> bool;
    /// The model, for its feature's accessor.
    fn as_any(&self) -> &dyn Any;
}

pub struct PluginsState {
    plugins: PluginsModel,
    tool_icons: IconCache,
    selected_record: Option<SelectedRecord>,
    action_runs: ActionRunsModel,
    /// The models other features keep here, in the order they were hosted.
    hosted: Vec<Box<dyn HostedModel>>,
    /// Whether a feature's action changed a model since the last batch settled.
    batch_changed: bool,
    hooks: Rc<SharedHooks>,
    chrome: WeakEntity<ChromeState>,
    compat: Option<WeakEntity<ShellState>>,
}

impl EventEmitter<PluginsEvent> for PluginsState {}

impl PluginsState {
    pub(crate) fn new(hooks: Rc<SharedHooks>) -> Self {
        Self {
            plugins: PluginsModel::default(),
            tool_icons: IconCache::default(),
            selected_record: None,
            action_runs: ActionRunsModel::default(),
            hosted: Vec::new(),
            batch_changed: false,
            hooks,
            chrome: WeakEntity::new_invalid(),
            compat: None,
        }
    }

    /// Wires the state to the shell's chrome, which it also gives what the
    /// right dock reads of its tools and records, and to the test facade.
    pub(crate) fn wire(
        &mut self,
        chrome: WeakEntity<ChromeState>,
        compat: WeakEntity<ShellState>,
        cx: &mut Context<Self>,
    ) {
        let reads = right_dock_reads(cx.weak_entity());
        let _ = chrome.update(cx, |chrome, _| chrome.set_right_reads(reads));
        self.chrome = chrome;
        self.compat = Some(compat);
    }

    pub fn plugins(&self) -> &PluginsModel {
        &self.plugins
    }

    pub fn tool_icons(&self) -> &IconCache {
        &self.tool_icons
    }

    pub fn selected_record(&self) -> Option<&SelectedRecord> {
        self.selected_record.as_ref()
    }

    pub fn action_runs(&self) -> &ActionRunsModel {
        &self.action_runs
    }

    /// Keeps `model` with the plugins', after those hosted before. A second
    /// model of one feature is a mistake: an error log and a
    /// `debug_assert!`, and the first stays.
    pub fn host(&mut self, model: Box<dyn HostedModel>) {
        let feature = model.feature();
        if self.hosted.iter().any(|held| held.feature() == feature) {
            tracing::error!(feature = feature.0, "a feature's model hosted twice");
            debug_assert!(false, "a feature's model hosted twice: {}", feature.0);
            return;
        }
        self.hosted.push(model);
    }

    /// The hosted model of type `T`, if a feature hosted one.
    pub fn hosted<T: 'static>(&self) -> Option<&T> {
        self.hosted
            .iter()
            .find_map(|held| held.as_any().downcast_ref::<T>())
    }

    pub fn record_tool_listed(&self, record: &SelectedRecord) -> bool {
        self.plugins.tool(&record.tool_id).is_some_and(|tool| {
            tool.plugin_id == record.plugin_id && !matches!(tool.state, PluginState::Disabled)
        })
    }

    pub fn select_record(&mut self, record: SelectedRecord, cx: &mut Context<Self>) {
        if !self.record_tool_listed(&record) {
            tracing::debug!("a record of a tool not listed is not selected");
            return;
        }
        tracing::debug!("record selected");
        self.selected_record = Some(record.clone());
        cx.emit(PluginsEvent::ShowRecord);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_selected_record_from_domain(Some(record), true, cx);
                });
            }
        }
        cx.notify();
    }

    pub fn refresh_selected(
        &mut self,
        plugin_id: &str,
        resource: &str,
        item: &ResourceItem,
        cx: &mut Context<Self>,
    ) {
        let Some(held) = self.selected_record.as_mut() else {
            return;
        };
        let same =
            held.plugin_id == plugin_id && held.resource == resource && held.item.id == item.id;
        if !same || item.synced_at < held.item.synced_at || held.item == *item {
            return;
        }
        tracing::trace!("a newer copy of the selected record");
        held.item = item.clone();
        let updated = held.clone();
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_selected_record_from_domain(Some(updated), false, cx);
                });
            }
        }
        cx.notify();
    }

    /// Hands the daemon's event `kind` to each model this state holds, the
    /// plugins', the runs', then each hosted one; whether any changed. Each
    /// hosted model first reads what it needs of the plugins as they were
    /// before the event ([`HostedModel::before_event`]).
    pub(crate) fn apply_event(&mut self, kind: &EventKind) -> bool {
        for held in &mut self.hosted {
            held.before_event(kind, &self.plugins);
        }
        let plugins = self.plugins.apply_event(kind);
        let runs = self.action_runs.apply_event(kind);
        let mut hosted = false;
        for held in &mut self.hosted {
            hosted |= held.apply_event(kind);
        }
        plugins || runs || hosted
    }

    /// Applies one of the actions of the plugins, the runs or a hosted
    /// model's feature, which this state holds; whether anything changed.
    pub(crate) fn apply_feature(&mut self, action: FeatureAction) -> bool {
        let feature = action.feature;
        let applied = match feature {
            plugins_model::FEATURE => action
                .into_message::<PluginsAction>()
                .map(|action| self.plugins.apply(action)),
            action_runs::FEATURE => action
                .into_message::<ActionRunsAction>()
                .map(|action| self.action_runs.apply(action)),
            _ => self
                .hosted
                .iter_mut()
                .find(|held| held.feature() == feature)
                .and_then(|held| held.apply(action)),
        };
        let changed = applied.unwrap_or_else(|| {
            tracing::error!(
                feature = feature.0,
                "an action the plugins domain does not hold"
            );
            false
        });
        self.batch_changed |= changed;
        changed
    }

    /// Settles a batch: lets go of a selected record whose tool is no longer
    /// listed, and says whether the batch's features' actions or that
    /// changed the state.
    fn settle(&mut self, cx: &mut Context<Self>) -> Settled {
        let record_let_go = self.clear_unlisted_record(cx);
        let routed = std::mem::take(&mut self.batch_changed);
        Settled {
            changed: routed || record_let_go,
            record_let_go,
        }
    }

    pub(crate) fn clear_unlisted_record(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .selected_record
            .as_ref()
            .is_some_and(|record| !self.record_tool_listed(record))
        {
            tracing::debug!("the selected record's tool is gone; its detail closes");
            self.selected_record = None;
            let _ = self.chrome.update(cx, |chrome, cx| {
                chrome.clear_right_record(cx);
            });
            cx.notify();
            true
        } else {
            false
        }
    }
}

/// The routes of the plugins' own features: the plugins and the runs of
/// their actions. Each applies its feature's actions to `plugins` while it
/// exists. A hosted model's feature registers its own ([`route`]).
pub fn action_routes(plugins: &Entity<PluginsState>) -> Vec<(FeatureId, ActionRoute)> {
    [plugins_model::FEATURE, action_runs::FEATURE]
        .into_iter()
        .map(|feature| (feature, route(plugins)))
        .collect()
}

/// A route that applies its feature's actions to `plugins`, the plugins' own
/// or a hosted model's, while it exists.
pub fn route(plugins: &Entity<PluginsState>) -> ActionRoute {
    let plugins = plugins.downgrade();
    Box::new(move |action, cx| {
        plugins
            .update(cx, |plugins, _| plugins.apply_feature(action))
            .unwrap_or(false)
    })
}

/// The subscriber of the features whose models `plugins` holds to the
/// daemon's events: a plugin's update and a resource's sync, a run's update,
/// and what the hosted models take: an alert raised or recovered, a
/// monitor's update, the operations' change and a call's update.
pub fn event_subscriber(plugins: &Entity<PluginsState>) -> EventSubscriber {
    let (apply, notify) = (plugins.downgrade(), plugins.downgrade());
    EventSubscriber {
        owner: plugins.entity_id(),
        apply: Box::new(move |event, cx| {
            let ours = matches!(
                event.kind,
                EventKind::PluginUpdated(_)
                    | EventKind::ResourceSynced { .. }
                    | EventKind::ActionRunUpdated(_)
                    | EventKind::AlertRaised(_)
                    | EventKind::AlertRecovered(_)
                    | EventKind::MonitorUpdated(_)
                    | EventKind::PromptOperationsUpdated {}
                    | EventKind::OperationCallUpdated(_)
            );
            ours && apply
                .update(cx, |plugins, _| plugins.apply_event(&event.kind))
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// The plugins, their tools, the selected record, the action runs and the hosted models as a shell's services hold them.
pub trait PluginsOf {
    /// The state.
    fn plugins(&self) -> Entity<PluginsState>;
}

impl PluginsOf for ShellServices {
    fn plugins(&self) -> Entity<PluginsState> {
        self.state::<PluginsState>()
    }
}

/// What the plugins watch for the shell: on their news the shell lets go of
/// the tool views that no longer show their tool, tells its watches, and
/// makes the shown tools' views; a record asked to be shown is shown.
pub fn shell_watch() -> ViewWatch<Shell> {
    Box::new(|services, window, cx| {
        let plugins = services.plugins();
        vec![
            cx.observe_in(&plugins, window, |shell, _, window, cx| {
                shell.plugins_changed(window, cx);
            }),
            cx.subscribe_in(
                &plugins,
                window,
                |shell, _, event: &PluginsEvent, window, cx| match event {
                    PluginsEvent::ShowRecord => shell.record_asked(window, cx),
                },
            ),
        ]
    })
}

/// The plugins' record selection, as the shell's facade keeps it in step.
struct PluginsRecordSelection(WeakEntity<PluginsState>);

impl RecordSelection for PluginsRecordSelection {
    fn select(&self, record: SelectedRecord, cx: &mut App) {
        if let Some(plugins) = self.0.upgrade() {
            plugins.update(cx, |plugins, cx| plugins.select_record(record, cx));
        }
    }

    fn refresh(&self, plugin_id: &str, resource: &str, item: &ResourceItem, cx: &mut App) {
        if let Some(plugins) = self.0.upgrade() {
            plugins.update(cx, |plugins, cx| {
                plugins.refresh_selected(plugin_id, resource, item, cx);
            });
        }
    }

    fn selected(&self, cx: &App) -> bool {
        self.0
            .upgrade()
            .is_some_and(|plugins| plugins.read(cx).selected_record().is_some())
    }
}

/// The plugins' hook around each batch: at its end, the record of a tool no
/// longer listed is let go of, and the state is told when the features'
/// actions or that changed it.
pub fn batch_hook(plugins: &Entity<PluginsState>) -> BatchHook {
    let settle = plugins.downgrade();
    BatchHook {
        owner: plugins.entity_id(),
        before: Box::new(|_, _| {}),
        settle: Box::new(move |cx| {
            settle
                .update(cx, |plugins, cx| plugins.settle(cx))
                .unwrap_or_default()
        }),
        after: Box::new(|_| {}),
    }
}

/// What the right dock reads of the plugins' state: the record selected
/// and the tools placed on the right.
fn right_dock_reads(plugins: WeakEntity<PluginsState>) -> Rc<dyn RightDockReads> {
    Rc::new(PluginsRightReads(plugins))
}

/// [`right_dock_reads`]' reader.
struct PluginsRightReads(WeakEntity<PluginsState>);

impl RightDockReads for PluginsRightReads {
    fn record_shown(&self, cx: &App) -> bool {
        self.0.upgrade().is_some_and(|plugins| {
            let plugins = plugins.read(cx);
            plugins
                .selected_record()
                .is_some_and(|record| plugins.record_tool_listed(record))
        })
    }

    fn record_listed(&self, record: &SelectedRecord, cx: &App) -> bool {
        self.0
            .upgrade()
            .is_some_and(|plugins| plugins.read(cx).record_tool_listed(record))
    }

    fn tool_on_right(&self, id: &str, cx: &App) -> bool {
        self.0.upgrade().is_some_and(|plugins| {
            plugins
                .read(cx)
                .plugins()
                .tool(id)
                .is_some_and(|tool| placement(tool) == Placement::Right)
        })
    }
}

/// Makes the plugins' state of a shell's state, wires it to the chrome (and
/// the test facade) and provides it, with what other features add to the
/// tool views ([`ToolViewParts`]) and to the Record panel
/// ([`RecordPaneParts`]).
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let plugins = cx.new(|_| PluginsState::new(parts.hooks().clone()));
    plugins.update(cx, |plugins, cx| {
        plugins.wire(parts.chrome().downgrade(), parts.compat().clone(), cx);
    });
    let selection: Rc<dyn RecordSelection> = Rc::new(PluginsRecordSelection(plugins.downgrade()));
    parts.parts().provide(selection);
    let choices: Rc<dyn RecordChoices> = Rc::new(ToolsRecordChoices);
    parts.parts().provide(choices);
    parts.parts().provide(Rc::new(ToolViewParts::default()));
    parts.parts().provide(Rc::new(RecordPaneParts::default()));
    parts.parts().provide(plugins);
}
