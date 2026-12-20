//! The parts of the plugins' view models that name GPUI types, so they stay
//! with the app while the rest is GPUI-free: the rail's tool buttons
//! ([`rail_tools`], each with its icon from the app's catalog) and the
//! element ids of the rail's buttons and of the record pane's actions.

use std::collections::HashMap;

use gpui_kit::ElementId;
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::plugin::{PluginState, ToolInfo};

use crate::desktop_model::rail::{level_token, AlertMark};
use crate::plugins_model::PluginsModel;
use crate::record_actions_vm::HostAction;
use crate::registry::ToolPlace;
use crate::tool_icons::{IconCache, ToolIcon};
use crate::tools_vm::{placement, plugin_name, state_mark, tool_label, Placement};
use crate::views::rail::RailTool;

/// One tool's button on the rail.
#[derive(Debug, Clone, PartialEq)]
pub struct RailToolVm {
    /// The tool's full id, `<plugin>:<tool>`.
    pub id: String,
    /// The label as shown: one line, at most
    /// [`MAX_SHOWN_LABEL_CHARS`](crate::tools_vm::MAX_SHOWN_LABEL_CHARS).
    pub label: String,
    /// Its plugin's name as shown ([`plugin_name`]).
    pub plugin: String,
    pub icon: ToolIcon,
    /// The token of its dot: the worse of the one its plugin's state puts on
    /// it ([`state_mark`], none for a plugin never set up) and the one its
    /// open alerts put on it ([`level_token`]).
    pub mark: Option<&'static str>,
    /// Its plugin's state puts a dot on it: the plugin needs attention.
    pub needs_attention: bool,
    /// The open alerts, not muted, about what the tool shows.
    pub alerts: Option<AlertMark>,
    /// Its pane is on screen.
    pub selected: bool,
}

impl RailToolVm {
    /// The tooltip and accessible name: `<label> (<plugin>)`, with `needs
    /// attention` after the plugin's name while its state marks the button,
    /// and `<n> open alert` or `alerts` after that while alerts do: `<label>
    /// (<plugin>, needs attention, <n> open alerts)`. The plugin's name tells
    /// two plugins' tools of one label apart, and a tool from a built-in
    /// entry of the same label and icon.
    pub fn accessible_label(&self) -> String {
        let mut facts = self.plugin.clone();
        if self.needs_attention {
            facts.push_str(", needs attention");
        }
        if let Some(alerts) = self.alerts {
            let plural = if alerts.open == 1 { "" } else { "s" };
            facts.push_str(&format!(", {} open alert{plural}", alerts.open));
        }
        format!("{} ({facts})", self.label)
    }
}

/// What the rail draws of a plugin's tool: its ids, its accessible label,
/// its icon, its dot and whether its pane is on screen.
pub fn rail_tool(tool: RailToolVm) -> RailTool {
    RailTool {
        button_id: tool_button_id(&tool.id),
        dot_id: tool_dot_id(&tool.id),
        label: tool.accessible_label(),
        mark: tool.mark,
        selected: tool.selected,
        icon: tool.icon,
        id: tool.id,
    }
}

/// Where `tool`'s view opens, as the shell names it.
pub fn tool_place(tool: &ToolInfo) -> ToolPlace {
    match placement(tool) {
        Placement::Bottom => ToolPlace::Bottom,
        Placement::Right => ToolPlace::Right,
    }
}

/// The tools of `plugins` in its order (the daemon's), each marked by its
/// plugin's state and by `marks`, its open alerts by tool id; `shown` the
/// ids whose pane is on screen. A tool listed twice gets one button, the
/// first.
pub fn rail_tools(
    plugins: &PluginsModel,
    marks: &HashMap<String, AlertMark>,
    icons: &IconCache,
    shown: &[String],
) -> Vec<RailToolVm> {
    let mut seen = std::collections::HashSet::new();
    plugins
        .tools()
        .iter()
        .filter(|tool| seen.insert(tool.id.as_str()))
        .map(|tool| {
            let state = tool_mark(tool, plugins);
            let alerts = marks.get(&tool.id).copied();
            RailToolVm {
                id: tool.id.clone(),
                label: tool_label(tool),
                plugin: plugin_name(plugins, &tool.plugin_id),
                icon: icons.icon(tool),
                mark: worse_mark(state, alerts.map(|alerts| level_token(alerts.level))),
                needs_attention: state.is_some(),
                alerts,
                selected: shown.contains(&tool.id),
            }
        })
        .collect()
}

/// The worse of two dots' tokens: `status-error`, then `status-warn`, then none.
fn worse_mark(a: Option<&'static str>, b: Option<&'static str>) -> Option<&'static str> {
    let rank = |token: Option<&str>| match token {
        Some("status-error") => 2,
        Some(_) => 1,
        None => 0,
    };
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

/// The mark on a tool's button: its plugin's state's ([`state_mark`]),
/// except for a plugin that needs settings while none of its resources has
/// ever synced (or the model does not hold the plugin). That one was never
/// set up, as the GitHub plugin that ships enabled is on a new home: nothing
/// went wrong, so its tools carry no mark, and the pane still says what it
/// needs. One that worked and then lost its settings keeps the mark.
fn tool_mark(tool: &ToolInfo, plugins: &PluginsModel) -> Option<&'static str> {
    let never_set_up = matches!(tool.state, PluginState::NeedsSettings { .. })
        && plugins.plugin(&tool.plugin_id).is_none_or(|plugin| {
            plugin
                .resources
                .iter()
                .all(|resource| resource.last_ok_at.is_none())
        });
    if never_set_up {
        None
    } else {
        state_mark(&tool.state)
    }
}

/// `rail-tool-<full id>`. The prefix is fixed, so two different ids never
/// give one element id, and no tool's id equals a built-in entry's.
pub fn tool_button_id(id: &str) -> ElementId {
    ElementId::Name(format!("rail-tool-{id}").into())
}

/// `rail-dot-<full id>`: the dot over a tool's button while it is marked. Its
/// prefix is not `rail-tool-`, so no tool's id makes it a button's.
pub fn tool_dot_id(id: &str) -> ElementId {
    ElementId::Name(format!("rail-dot-{id}").into())
}

/// The element id of `action`'s button: `record-create-intent`,
/// `record-start-agent` or `record-clone`.
pub fn host_action_id(action: &HostAction) -> ElementId {
    let name = match action {
        HostAction::CreateIntent => "record-create-intent",
        HostAction::StartAgent { .. } => "record-start-agent",
        HostAction::Clone { .. } => "record-clone",
        HostAction::OpenAgent { .. } => "record-open-agent",
        HostAction::OpenIntent { .. } => "record-open-intent",
    };
    ElementId::Name(name.into())
}

/// A menu entry of several linked agents: `record-open-agent-<id>`.
pub fn open_agent_entry_id(id: AgentId) -> ElementId {
    ElementId::Name(format!("record-open-agent-{id}").into())
}

/// A menu entry of several linked intents: `record-open-intent-<id>`.
pub fn open_intent_entry_id(id: IntentId) -> ElementId {
    ElementId::Name(format!("record-open-intent-{id}").into())
}
