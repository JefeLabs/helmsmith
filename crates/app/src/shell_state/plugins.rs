//! The plugins and their tools, the selected record, the action runs, the
//! monitors and the operations: [`PluginsState`].

use std::rc::Rc;

use gpui_kit::{Context, Entity, EventEmitter, WeakEntity};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::plugin::{PluginState, ResourceItem};

use crate::action_runs::{self, ActionRunsAction, ActionRunsModel};
use crate::model::{Action, ShellModel};
use crate::monitors::{self, MonitorsAction, MonitorsModel};
use crate::operations::{self, moves_operations, OperationsAction, OperationsModel};
use crate::plugins_model::{self, PluginsAction, PluginsModel};
use crate::registry::{ActionRoute, FeatureAction, FeatureId};
use crate::tool_icons::IconCache;

use super::domains::{ChromeState, SharedHooks};
use super::facade::ShellState;
use super::SelectedRecord;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginsEvent {
    ShowRecord,
}

pub struct PluginsState {
    plugins: PluginsModel,
    tool_icons: IconCache,
    selected_record: Option<SelectedRecord>,
    action_runs: ActionRunsModel,
    monitors: MonitorsModel,
    operations: OperationsModel,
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
            monitors: MonitorsModel::default(),
            operations: OperationsModel::default(),
            hooks,
            chrome: WeakEntity::new_invalid(),
            compat: None,
        }
    }

    pub(crate) fn wire(&mut self, chrome: WeakEntity<ChromeState>, compat: WeakEntity<ShellState>) {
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

    pub fn monitors(&self) -> &MonitorsModel {
        &self.monitors
    }

    pub fn operations(&self) -> &OperationsModel {
        &self.operations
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

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.plugins = model.plugins().clone();
        self.action_runs = model.action_runs().clone();
        self.monitors = model.monitors().clone();
        self.operations = model.operations().clone();
    }

    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::PluginsLoaded { plugins, tools } => self.plugins.load(plugins, tools),
            Action::PluginsUnknown => self.plugins.forget(),
            Action::ToolsLoaded(tools) => self.plugins.load_tools(tools),
            Action::PluginFieldsRead(statuses) => self.plugins.take_fields(statuses),
            Action::ActionRunsLoaded { newest, awaiting } => {
                self.action_runs.load(newest, awaiting)
            }
            Action::ActionRunsOlderLoaded { epoch, page } => {
                self.action_runs.load_older(epoch, page)
            }
            Action::ActionRunsUpserted(runs) => self.action_runs.upsert(runs),
            Action::ActionRunsUnknown => self.action_runs.forget(),
            Action::MonitorsReadStarted => {
                self.monitors.read_started();
                false
            }
            // Returns what `mark_stale` did, so the watch is woken to read.
            Action::MonitorsStale => self.monitors.mark_stale(),
            Action::MonitorsLoaded {
                monitors,
                alerts,
                capped,
            } => self.monitors.load(monitors, alerts, capped),
            Action::MonitorsUnknown => self.monitors.forget(),
            Action::MonitorUpserted(monitor) => self.monitors.upsert_monitor(monitor),
            Action::MonitorRemoved(id) => self.monitors.remove_monitor(&id),
            Action::AlertUpserted(alert) => self.monitors.upsert_alert(alert),
            // A call sheet draws whether a read is out.
            Action::OperationsReadStarted(number) => {
                let was = self.operations.reading();
                self.operations.read_started(number);
                was != self.operations.reading()
            }
            // Return what the marks did, so the watch is woken to read and a
            // call sheet is told when the operations stop being current.
            Action::OperationsStale => self.operations.mark_stale(),
            Action::FollowUpsStale => self.operations.mark_follow_ups_stale(),
            Action::OperationsRead(read) => self.operations.load(read),
            Action::OperationUpserted(operation) => self.operations.upsert_operation(operation),
            Action::OperationRemoved(id) => self.operations.remove_operation(&id),
            Action::FollowUpSet(follow_up) => self.operations.set_follow_up(follow_up),
            Action::FollowUpRemoved(monitor_id) => self.operations.remove_follow_up(&monitor_id),
            Action::OperationCapsSet(caps) => self.operations.set_caps(caps),
            Action::Event(event) => match event.kind {
                kind @ (EventKind::AlertRaised(_) | EventKind::AlertRecovered(_)) => {
                    self.monitors.apply_event(&kind)
                }
                // A monitor's change also moves its follow-up: both are told.
                kind @ EventKind::MonitorUpdated(_) => {
                    let monitors = self.monitors.apply_event(&kind);
                    let operations = self.operations.apply_event(&kind);
                    monitors || operations
                }
                kind @ (EventKind::PromptOperationsUpdated {}
                | EventKind::OperationCallUpdated(_)) => self.operations.apply_event(&kind),
                EventKind::PluginUpdated(status) => {
                    let moved = moves_operations(self.plugins.plugin(&status.id), &status);
                    let applied = self.plugins.apply_update(status);
                    let marked = moved && self.operations.mark_stale();
                    applied || marked
                }
                EventKind::ResourceSynced {
                    plugin_id,
                    resource,
                    deleted,
                    ..
                } => self.plugins.apply_synced(&plugin_id, &resource, deleted),
                EventKind::ActionRunUpdated(run) => self.action_runs.upsert(vec![run]),
                _ => false,
            },
            _ => false,
        }
    }

    /// Applies one of the actions of the plugins, the runs, the monitors or
    /// the operations, which this state holds; whether anything changed.
    pub(crate) fn apply_feature(&mut self, action: FeatureAction) -> bool {
        let feature = action.feature;
        let applied = match feature {
            plugins_model::FEATURE => action
                .into_message::<PluginsAction>()
                .map(|action| self.plugins.apply(action)),
            action_runs::FEATURE => action
                .into_message::<ActionRunsAction>()
                .map(|action| self.action_runs.apply(action)),
            monitors::FEATURE => action
                .into_message::<MonitorsAction>()
                .map(|action| self.monitors.apply(action)),
            operations::FEATURE => action
                .into_message::<OperationsAction>()
                .map(|action| self.operations.apply(action)),
            _ => None,
        };
        applied.unwrap_or_else(|| {
            tracing::error!(
                feature = feature.0,
                "an action the plugins domain does not hold"
            );
            false
        })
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

/// The routes of the features whose models `plugins` holds: the plugins, the
/// runs of their actions, the monitors and the operations. Each applies its
/// feature's actions to `plugins` while it exists.
pub(crate) fn action_routes(plugins: &Entity<PluginsState>) -> Vec<(FeatureId, ActionRoute)> {
    [
        plugins_model::FEATURE,
        action_runs::FEATURE,
        monitors::FEATURE,
        operations::FEATURE,
    ]
    .into_iter()
    .map(|feature| {
        let plugins = plugins.downgrade();
        let route: ActionRoute = Box::new(move |action, cx| {
            plugins
                .update(cx, |plugins, _| plugins.apply_feature(action))
                .unwrap_or(false)
        });
        (feature, route)
    })
    .collect()
}
