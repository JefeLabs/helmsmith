//! What the plugins' feature holds of the daemon's plugins: each plugin's
//! status and the tools, as the link loads them at connect and the daemon's
//! events change them, and a data revision for each resource that tells an
//! open table when to read its records again. GPUI-free; its own actions
//! ([`PluginsAction`]) and the daemon's events drive it.

use std::collections::{BTreeMap, BTreeSet};

use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::plugin::{PluginStatus, ResourceStatus, ToolInfo};

use helmsmith_desktop_model::shell_model::{FeatureAction, FeatureId};

/// The plugins' feature, as its actions name it.
pub const FEATURE: FeatureId = FeatureId("plugins");

/// What happened to the plugins and their tools: from the link.
#[derive(Debug, Clone, PartialEq)]
pub enum PluginsAction {
    /// Every plugin's status and the tools, as the link reads them at
    /// connect, or after a plugin event while they are not known: replaces
    /// both.
    Loaded {
        plugins: Vec<PluginStatus>,
        tools: Vec<ToolInfo>,
    },
    /// The plugins or the tools could not be read at connect, and this is
    /// sent in the place of `Loaded`: drops both, which may be from a
    /// daemon that has restarted since, so nothing of the plugins is drawn.
    Unknown,
    /// The tools, as the link reads them again after a plugin event:
    /// replaces the tools; ignored while the plugins are not known.
    ToolsLoaded(Vec<ToolInfo>),
    /// Plugins' statuses as the link reads them again after `plugin_updated`
    /// events (each plugin the events named; this app's own saves come so too).
    /// Only each resource's `fields` are taken (`PluginsModel::take_fields`).
    FieldsRead(Vec<PluginStatus>),
}

impl From<PluginsAction> for FeatureAction {
    fn from(action: PluginsAction) -> Self {
        FeatureAction::new(FEATURE, action)
    }
}

/// Whether `action` is the plugins and their tools as read
/// ([`PluginsAction::Loaded`]).
pub fn lists_plugins(action: &FeatureAction) -> bool {
    action.feature == FEATURE
        && matches!(
            action.message::<PluginsAction>(),
            Some(PluginsAction::Loaded { .. })
        )
}

/// The plugins and the tools of one daemon, as the model has them.
#[derive(Debug, Clone, Default)]
pub struct PluginsModel {
    /// Every plugin's status, as the last load gave it with the events since
    /// merged in; `None` before a load, and after one that failed.
    statuses: Option<Vec<PluginStatus>>,
    /// In the daemon's rail order; empty while the statuses are not known.
    tools: Vec<ToolInfo>,
    /// Each resource's data revision, by plugin and kind. Never lowered, and
    /// kept when the statuses are dropped, so a value is never seen twice.
    revisions: BTreeMap<(String, String), u64>,
    /// A `PluginsUnknown` was applied, and no `PluginsLoaded` since.
    unreadable: bool,
}

impl PluginsModel {
    /// A `PluginsLoaded` was applied, and no `PluginsUnknown` since.
    pub fn known(&self) -> bool {
        self.statuses.is_some()
    }

    /// The plugins could not be read: a `PluginsUnknown` was applied, and no
    /// `PluginsLoaded` since. Not known and not unreadable is not read yet.
    pub fn unreadable(&self) -> bool {
        self.unreadable
    }

    /// The tools in the daemon's rail order; empty while not known.
    pub fn tools(&self) -> &[ToolInfo] {
        &self.tools
    }

    /// A tool by its full id (`<plugin>:<tool>`).
    pub fn tool(&self, id: &str) -> Option<&ToolInfo> {
        self.tools.iter().find(|t| t.id == id)
    }

    /// A plugin's status, while known.
    pub fn plugin(&self, id: &str) -> Option<&PluginStatus> {
        self.statuses.as_ref()?.iter().find(|p| p.id == id)
    }

    /// A resource of a plugin, while known.
    pub fn resource(&self, plugin: &str, kind: &str) -> Option<&ResourceStatus> {
        self.plugin(plugin)?
            .resources
            .iter()
            .find(|r| r.kind == kind)
    }

    /// The label of a plugin's resource, while known.
    pub fn resource_label(&self, plugin: &str, kind: &str) -> Option<String> {
        self.resource(plugin, kind)
            .map(|resource| resource.label.clone())
    }

    /// The roles the resources of `shape` give their fields, each once, in
    /// plugin order then field order. Every plugin held counts, whatever its
    /// state, as the daemon's check of a shape operation's placeholders
    /// reads every plugin's resources.
    pub fn shape_roles(&self, shape: &str) -> Vec<String> {
        let mut roles: Vec<String> = Vec::new();
        let fields = self
            .statuses
            .iter()
            .flatten()
            .flat_map(|plugin| &plugin.resources)
            .filter(|resource| resource.shape.as_deref() == Some(shape))
            .flat_map(|resource| &resource.fields);
        for role in fields.filter_map(|field| field.role.as_ref()) {
            if !roles.contains(role) {
                roles.push(role.clone());
            }
        }
        roles
    }

    /// Moves when the resource's records may have changed; 0 before. It is
    /// raised for every resource by each load, for a resource by a
    /// `resource_synced` that names it and by a `plugin_updated` that changes
    /// its count, and for every resource under it (by its parent refs) by a
    /// `resource_synced` that removed records, whose children the daemon
    /// removed with them and names in no event.
    pub fn data_revision(&self, plugin: &str, kind: &str) -> u64 {
        self.revisions
            .get(&(plugin.to_owned(), kind.to_owned()))
            .copied()
            .unwrap_or(0)
    }

    /// Applies `action`; returns whether anything held changed.
    pub fn apply(&mut self, action: PluginsAction) -> bool {
        match action {
            PluginsAction::Loaded { plugins, tools } => self.load(plugins, tools),
            PluginsAction::Unknown => self.forget(),
            PluginsAction::ToolsLoaded(tools) => self.load_tools(tools),
            PluginsAction::FieldsRead(statuses) => self.take_fields(statuses),
        }
    }

    /// Applies the daemon's event `kind` (`plugin_updated`,
    /// `resource_synced`; any other changes nothing); returns whether
    /// anything held changed.
    pub fn apply_event(&mut self, kind: &EventKind) -> bool {
        match kind {
            EventKind::PluginUpdated(status) => self.apply_update(status.clone()),
            EventKind::ResourceSynced {
                plugin_id,
                resource,
                deleted,
                ..
            } => self.apply_synced(plugin_id, resource, *deleted),
            _ => false,
        }
    }

    /// Takes in `plugins` and `tools` in place of what is held (a
    /// `PluginsLoaded`), and raises the data revision of every resource it
    /// lists or that was ever held: the records may have changed while
    /// nothing was followed. Returns whether anything held changed, which a
    /// load always does once any resource was ever held; before that, only
    /// when the plugins or the tools differ.
    pub(crate) fn load(&mut self, plugins: Vec<PluginStatus>, tools: Vec<ToolInfo>) -> bool {
        let mut raised: BTreeSet<(String, String)> = self.revisions.keys().cloned().collect();
        raised.extend(
            plugins
                .iter()
                .flat_map(|p| p.resources.iter().map(|r| (p.id.clone(), r.kind.clone()))),
        );
        let changed =
            !raised.is_empty() || self.statuses.as_ref() != Some(&plugins) || self.tools != tools;
        for key in raised {
            *self.revisions.entry(key).or_default() += 1;
        }
        self.statuses = Some(plugins);
        self.tools = tools;
        self.unreadable = false;
        changed
    }

    /// Drops the statuses and the tools (a `PluginsUnknown`), which are now
    /// unreadable; returns whether any were held. Being unreadable alone is
    /// no change: the link sends `PluginsUnknown` before it says connected.
    pub(crate) fn forget(&mut self) -> bool {
        self.unreadable = true;
        let held = self.statuses.take().is_some() || !self.tools.is_empty();
        self.tools.clear();
        held
    }

    /// Takes in `tools` in place of the tools held (a `ToolsLoaded`),
    /// unless the statuses are not known: tools alone are not taken. Returns
    /// whether the tools changed.
    pub(crate) fn load_tools(&mut self, tools: Vec<ToolInfo>) -> bool {
        if !self.known() || self.tools == tools {
            return false;
        }
        self.tools = tools;
        true
    }

    /// Takes each resource's `fields` from `statuses` in place of those held,
    /// matched by plugin id and resource kind; a plugin or a resource not held
    /// is skipped. Nothing else is taken: not a count, a state, a sync time, a
    /// shape, a tool or an action (a read may have begun before a later event),
    /// and no data revision moves. Returns whether any held field list changed.
    pub(crate) fn take_fields(&mut self, statuses: Vec<PluginStatus>) -> bool {
        let Some(held) = self.statuses.as_mut() else {
            return false;
        };
        let mut changed = false;
        for read in statuses {
            let Some(plugin) = held.iter_mut().find(|p| p.id == read.id) else {
                continue;
            };
            for read in read.resources {
                let Some(resource) = plugin.resources.iter_mut().find(|r| r.kind == read.kind)
                else {
                    continue;
                };
                if resource.fields != read.fields {
                    resource.fields = read.fields;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Merges the status a `plugin_updated` event carries into the held
    /// status of its plugin ([`PluginStatus::apply_event`]), so what the
    /// event leaves out (fields, shape, tools, views) stays; the plugin's
    /// entries among the tools take its state. An event of a plugin not
    /// held is ignored. Returns whether anything held changed.
    pub(crate) fn apply_update(&mut self, event: PluginStatus) -> bool {
        let Some(held) = self
            .statuses
            .as_mut()
            .and_then(|statuses| statuses.iter_mut().find(|p| p.id == event.id))
        else {
            return false;
        };
        let before = held.clone();
        held.apply_event(event);
        let mut changed = *held != before;
        let counted = held.resources.iter().filter(|r| {
            before
                .resources
                .iter()
                .find(|old| old.kind == r.kind)
                .is_none_or(|old| old.item_count != r.item_count)
        });
        for resource in counted {
            *self
                .revisions
                .entry((held.id.clone(), resource.kind.clone()))
                .or_default() += 1;
            changed = true;
        }
        for tool in self.tools.iter_mut().filter(|t| t.plugin_id == held.id) {
            if tool.state != held.state {
                tool.state = held.state.clone();
                changed = true;
            }
        }
        changed
    }

    /// Takes in a `resource_synced` event: raises `resource`'s data
    /// revision and, when the run removed records (`deleted`), that of every
    /// resource of the plugin under it, by its parent refs. An event of a
    /// plugin not held is ignored. Returns whether a revision moved.
    pub(crate) fn apply_synced(&mut self, plugin: &str, resource: &str, deleted: u32) -> bool {
        let Some(status) = self.plugin(plugin) else {
            return false;
        };
        let mut raised = vec![resource.to_owned()];
        if deleted > 0 {
            raised.extend(
                status
                    .resources
                    .iter()
                    .filter(|r| r.kind != resource && descends_from(status, &r.kind, resource))
                    .map(|r| r.kind.clone()),
            );
        }
        for kind in raised {
            *self.revisions.entry((plugin.to_owned(), kind)).or_default() += 1;
        }
        true
    }
}

/// Whether following `kind`'s parent refs (`ref` fields with `parent` set),
/// and theirs, reaches `ancestor`. A loop of refs ends the search.
fn descends_from(status: &PluginStatus, kind: &str, ancestor: &str) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = vec![kind];
    while let Some(kind) = next.pop() {
        if !seen.insert(kind) {
            continue;
        }
        let Some(resource) = status.resources.iter().find(|r| r.kind == kind) else {
            continue;
        };
        for parent in resource
            .fields
            .iter()
            .filter(|f| f.parent)
            .filter_map(|f| f.to.as_deref())
        {
            if parent == ancestor {
                return true;
            }
            next.push(parent);
        }
    }
    false
}
