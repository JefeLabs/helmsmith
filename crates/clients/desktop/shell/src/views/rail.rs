//! The icon rail at the far right edge. Its first buttons are the entries
//! registered with the shell ([`registry::RailEntry`]), in their order, each
//! with the badge its feature gives. Each entry shows its view in a dock or
//! the bottom pane; Settings, Feedback and Intents share the right dock, one
//! at a time: the
//! state keeps which one (`ShellState::right_entry`), and
//! `Shell::show_rail_entry` switches it. The Feedback button is a view of its
//! own (`HoldButton`): holding it
//! captures.
//!
//! Below the built-in entries, after a divider, the active agent's tools
//! ([`AgentTool`], [`AgentToolButton`]): bright with a left border in the
//! agent's colour, or muted, never hidden. After another divider, the
//! plugins' tools in the daemon's order ([`RailTool`]), in a group that
//! scrolls when it does not fit. A tool whose plugin is not ready carries a
//! dot in its mark's token at its top right. `Shell::select_tool` opens a tool in the bottom pane or
//! the right dock.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::component::{
    v_flex, ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, transparent_black, AnyElement, App, ClickEvent, ElementId, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};
use helmsmith_theme::native::NativeTheme;
use helmsmith_theme::regions::Part;

use crate::desktop_model::rail::{AgentTool, ToolLight};
use crate::registry::{self, PaneId};
use crate::theme_adapter::{part_paint, region_paint, region_token_paint, Region};
use crate::tool_icons::{icon_element, ToolIcon};

/// Element id of the rail.
pub const RAIL_ID: &str = "icon-rail";

/// Width of the rail.
pub const RAIL_WIDTH: f32 = 40.;

/// Element id of the rail's group of plugin tools, which scrolls.
pub const RAIL_TOOLS_ID: &str = "rail-tools";

/// The size of the dot on a tool whose plugin is not ready, and its inset
/// from the button's top right corner.
const MARK_SIZE: f32 = 6.;
const MARK_INSET: f32 = 3.;

/// One rail button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RailEntry {
    Settings,
    Feedback,
    Intents,
    /// One of the active agent's tools, in their own group.
    Agent(AgentTool),
}

impl RailEntry {
    /// Every built-in entry, top to bottom; the agent's tools follow in
    /// [`AgentTool::ALL`]'s order.
    pub const ALL: &'static [RailEntry] =
        &[RailEntry::Settings, RailEntry::Feedback, RailEntry::Intents];

    /// The tooltip and accessible name.
    pub fn label(self) -> &'static str {
        match self {
            RailEntry::Settings => "Settings",
            RailEntry::Feedback => "Feedback",
            RailEntry::Intents => "Intents",
            RailEntry::Agent(tool) => tool.label(),
        }
    }

    /// The element id of the entry's button.
    pub fn element_id(self) -> ElementId {
        match self {
            RailEntry::Settings => "rail-settings".into(),
            RailEntry::Feedback => "rail-feedback".into(),
            RailEntry::Intents => "rail-intents".into(),
            RailEntry::Agent(AgentTool::Intent) => "rail-agent-intent".into(),
            RailEntry::Agent(AgentTool::Files) => "rail-files".into(),
            RailEntry::Agent(AgentTool::ChangedFiles) => "rail-changed-files".into(),
            RailEntry::Agent(AgentTool::Terminal) => "rail-terminal".into(),
        }
    }

    /// The button's icon, from the catalog
    /// [`AppAssets`](crate::assets::AppAssets) serves whole.
    pub fn icon(self) -> IconName {
        match self {
            RailEntry::Settings => IconName::Settings,
            RailEntry::Feedback => IconName::MessageSquarePlus,
            RailEntry::Intents => IconName::Lightbulb,
            RailEntry::Agent(AgentTool::Intent) => IconName::Target,
            RailEntry::Agent(AgentTool::Files) => IconName::FolderTree,
            RailEntry::Agent(AgentTool::ChangedFiles) => IconName::FileDiff,
            RailEntry::Agent(AgentTool::Terminal) => IconName::SquareTerminal,
        }
    }

    /// The dock the entry's view lives in.
    pub fn placement(self) -> DockPlacement {
        match self {
            RailEntry::Settings
            | RailEntry::Feedback
            | RailEntry::Intents
            | RailEntry::Agent(_) => DockPlacement::Right,
        }
    }

    /// The name `app-state.json` keeps. Never change one once shipped.
    pub fn as_str(self) -> &'static str {
        match self {
            RailEntry::Settings => "settings",
            RailEntry::Feedback => "feedback",
            RailEntry::Intents => "intents",
            RailEntry::Agent(AgentTool::Intent) => "agent_intent",
            RailEntry::Agent(AgentTool::Files) => "files",
            RailEntry::Agent(AgentTool::ChangedFiles) => "changed_files",
            RailEntry::Agent(AgentTool::Terminal) => "terminal",
        }
    }

    /// The pane the entry opens, by the name [`RailEntry::as_str`] gives it.
    pub fn pane(self) -> PaneId {
        PaneId(self.as_str())
    }

    /// The entry [`RailEntry::as_str`] names, or `None` for any other text.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .chain(AgentTool::ALL.map(RailEntry::Agent))
            .find(|entry| entry.as_str() == text)
    }
}

/// A ghost button of the rail, drawn selected when `selected`, its fill then
/// `tile` (the Selected tile part). The fill is set only then: a fill set on
/// the button is its normal state's, so set always it would paint every
/// unselected button with the tile.
fn rail_ghost(id: impl Into<ElementId>, selected: bool, tile: Hsla) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .selected(selected)
        .when(selected, |button| button.bg(tile))
}

/// The button the rail draws for `entry`, without its click: an icon in
/// `foreground` on `tile` while `selected`, named and described by the
/// entry's label.
pub fn rail_button(entry: RailEntry, selected: bool, foreground: Hsla, tile: Hsla) -> Button {
    rail_ghost(entry.element_id(), selected, tile)
        .icon(Icon::new(entry.icon()).text_color(foreground))
        .tooltip(entry.label())
        .accessibility_label(entry.label())
}

/// One plugin tool's button, as the rail draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct RailTool {
    /// The tool's full id, `<plugin>:<tool>`, which its click is called with.
    pub id: String,
    /// The element id of its button.
    pub button_id: ElementId,
    /// The element id of the dot over its button.
    pub dot_id: ElementId,
    /// Its tooltip and accessible name.
    pub label: String,
    pub icon: ToolIcon,
    /// The token of its dot, while it has one.
    pub mark: Option<&'static str>,
    /// Its pane is on screen.
    pub selected: bool,
}

/// A plugin tool's button: its icon in `foreground` on `tile` while
/// selected, named and described by its label, a click calling `on_click`;
/// with its mark's dot in `mark` over its top right corner.
fn tool_button(
    tool: RailTool,
    foreground: Hsla,
    tile: Hsla,
    mark: Option<Hsla>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let button = rail_ghost(tool.button_id, tool.selected, tile)
        .icon(icon_element(&tool.icon, foreground))
        .tooltip(tool.label.clone())
        .accessibility_label(tool.label)
        .on_click(on_click);
    with_dot(button, mark, Some(tool.dot_id))
}

/// `button` over which a dot in `color` sits at the top right corner, while
/// there is a colour: the one mark every button of the rail carries. The dot
/// is named `dot_id` for assistive technology and tests, when one is given.
fn with_dot(button: Button, color: Option<Hsla>, dot_id: Option<ElementId>) -> AnyElement {
    div()
        .relative()
        .flex_none()
        .child(button)
        .when_some(color, |this, color| {
            let dot = div()
                .absolute()
                .top(px(MARK_INSET))
                .right(px(MARK_INSET))
                .size(px(MARK_SIZE))
                .rounded_full()
                .bg(color);
            match dot_id {
                Some(id) => this.child(dot.id(id).test_support()),
                None => this.child(dot),
            }
        })
        .into_any_element()
}

/// Element id of the Changes button ([`entry_button_id`] of its pane).
pub const RAIL_CHANGES_ID: &str = "rail-changes";
/// Element id of the Alerts button ([`entry_button_id`] of its pane).
pub const RAIL_ALERTS_ID: &str = "rail-alerts";
/// Element id of the dot on the Alerts button ([`entry_dot_id`] of its
/// pane).
pub const RAIL_ALERTS_DOT_ID: &str = "rail-alerts-dot";

/// `rail-<pane>`: the button of the registered entry that opens `pane`.
pub fn entry_button_id(pane: PaneId) -> ElementId {
    ElementId::Name(format!("rail-{}", pane.0).into())
}

/// `rail-<pane>-dot`: the dot over the button of the registered entry that
/// opens `pane`, while its badge is given.
pub fn entry_dot_id(pane: PaneId) -> ElementId {
    ElementId::Name(format!("rail-{}-dot", pane.0).into())
}

/// A registered entry's button: its icon in `foreground` on `tile` while
/// `selected`, named and described by its label, a click calling `on_open`
/// with its pane. An entry with a badge carries the badge's dot, in its
/// token, over its top right corner while the badge is given, and is named
/// by the badge's label while it has one.
fn entry_button(
    entry: &registry::RailEntry,
    selected: bool,
    (foreground, tile): (Hsla, Hsla),
    native: Option<&NativeTheme>,
    cx: &App,
    on_open: impl Fn(PaneId, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let pane = entry.opens;
    let badge = entry.badge.as_ref().and_then(|badge| badge(cx));
    let label = badge
        .as_ref()
        .and_then(|badge| badge.label.clone())
        .unwrap_or_else(|| entry.label.to_owned());
    let button = rail_ghost(entry_button_id(pane), selected, tile)
        .icon(Icon::new(entry.icon).text_color(foreground))
        .tooltip(label.clone())
        .accessibility_label(label)
        .on_click(move |_, window, cx| on_open(pane, window, cx));
    if entry.badge.is_none() {
        return button.into_any_element();
    }
    let dot = badge.map(|badge| region_token_paint(native, Region::Rail, badge.token, cx));
    with_dot(button, dot, Some(entry_dot_id(pane)))
}

/// What one of the agent's tools draws on the rail.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AgentToolButton {
    /// The tool's entry, [`RailEntry::Agent`].
    pub entry: RailEntry,
    /// Bright, or muted and why.
    pub light: ToolLight,
    /// The active agent's colour, for a bright tool's left border.
    pub accent: Option<Hsla>,
}

/// One of the agent's tools in its frame, whose 2 px left border is the
/// agent's colour while the tool is bright and transparent otherwise, so the
/// icons keep their places. Either way it is drawn selected (on `tile`)
/// while `active`, its panel on screen. Bright: the icon in `foreground`, the
/// tool's name as its tooltip, a click calling `on_select`. Muted: the icon
/// in `muted` and its sentence as its tooltip; it never opens its panel, so
/// it is disabled, except while `active`: then its click calls `on_close`,
/// which closes the dock its panel is shown in and never shows anything.
fn agent_tool_button(
    tool: AgentToolButton,
    active: bool,
    (foreground, muted, tile): (Hsla, Hsla, Hsla),
    on_select: impl Fn(RailEntry, &mut Window, &mut App) + 'static,
    on_close: impl Fn(RailEntry, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let entry = tool.entry;
    let (button, border) = match tool.light {
        ToolLight::Bright => (
            rail_button(entry, active, foreground, tile)
                .on_click(move |_, window, cx| on_select(entry, window, cx)),
            tool.accent.unwrap_or_else(transparent_black),
        ),
        ToolLight::Muted(sentence) => {
            // The sentence replaces the label as the tooltip; the label stays its name.
            let button = rail_button(entry, active, muted, tile).tooltip(sentence);
            let button = if active {
                button.on_click(move |_, window, cx| on_close(entry, window, cx))
            } else {
                button.disabled(true)
            };
            (button, transparent_black())
        }
    };
    div()
        .flex_none()
        .border_l_2()
        .border_color(border)
        .child(button)
        .into_any_element()
}

/// The thin line between two groups of the rail.
fn divider(color: Hsla) -> AnyElement {
    div()
        .flex_none()
        .my_1()
        .w(px(RAIL_WIDTH / 2.))
        .h(px(1.))
        .bg(color)
        .into_any_element()
}

/// The registered entries the rail draws, and how: `shown` says whether an
/// entry's pane is on screen (it draws selected, on the Selected tile part),
/// and clicking an entry calls `on_open` with its pane. `own_buttons` are
/// drawn in place of the plain buttons of the entries whose panes they name.
pub struct RailEntries<'a, Shown, Open> {
    pub entries: &'a [registry::RailEntry],
    pub shown: Shown,
    pub on_open: Open,
    pub own_buttons: Vec<(PaneId, AnyElement)>,
}

/// Draws the rail: the registered entries in their order ([`RailEntries`]),
/// then the agent's tools, between two dividers, in `agent_tools`' order. A
/// bright tool calls `on_select` with its entry; a muted one is dimmed and
/// answers no click unless it is `active` (its panel on screen), when its
/// click calls `on_close` with its entry (closing its dock, never showing
/// anything). `tools` follow, each drawn selected while its pane is on
/// screen; clicking one calls `on_tool` with its full id.
#[allow(clippy::too_many_arguments)]
pub fn rail(
    registered: RailEntries<
        '_,
        impl Fn(PaneId) -> bool,
        impl Fn(PaneId, &mut Window, &mut App) + Clone + 'static,
    >,
    active: Option<RailEntry>,
    (on_select, on_close): (
        impl Fn(RailEntry, &mut Window, &mut App) + Clone + 'static,
        impl Fn(RailEntry, &mut Window, &mut App) + Clone + 'static,
    ),
    agent_tools: Vec<AgentToolButton>,
    tools: Vec<RailTool>,
    on_tool: impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
    native: Option<&NativeTheme>,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let (surface, foreground) = region_paint(native, Region::Rail, cx);
    let tile = part_paint(native, Part::RailSelectedTile, cx);
    let muted = region_token_paint(native, Region::Rail, "muted-foreground", cx);
    let agent_buttons: Vec<AnyElement> = agent_tools
        .into_iter()
        .map(|tool| {
            let selected = active == Some(tool.entry);
            agent_tool_button(
                tool,
                selected,
                (foreground, muted, tile),
                on_select.clone(),
                on_close.clone(),
            )
        })
        .collect();
    let RailEntries {
        entries,
        shown,
        on_open,
        mut own_buttons,
    } = registered;
    let entry_buttons: Vec<AnyElement> = entries
        .iter()
        .map(|entry| {
            match own_buttons
                .iter()
                .position(|(pane, _)| *pane == entry.opens)
            {
                Some(ix) => own_buttons.swap_remove(ix).1,
                None => entry_button(
                    entry,
                    shown(entry.opens),
                    (foreground, tile),
                    native,
                    cx,
                    on_open.clone(),
                ),
            }
        })
        .collect();
    let has_tools = !tools.is_empty();
    let tool_buttons: Vec<AnyElement> = tools
        .into_iter()
        .map(|tool| {
            let mark = tool
                .mark
                .map(|token| region_token_paint(native, Region::Rail, token, cx));
            let on_tool = on_tool.clone();
            let id = tool.id.clone();
            tool_button(tool, foreground, tile, mark, move |_, window, cx| {
                on_tool(&id, window, cx)
            })
        })
        .collect();
    v_flex()
        .id(RAIL_ID)
        .test_support()
        .flex_none()
        .h_full()
        .w(px(RAIL_WIDTH))
        .items_center()
        .gap_1()
        .py_2()
        .bg(surface)
        .text_color(foreground)
        .children(entry_buttons)
        .child(divider(theme.border))
        .children(agent_buttons)
        .when(has_tools, |this| {
            this.child(divider(theme.border)).child(
                div()
                    .id(RAIL_TOOLS_ID)
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .children(tool_buttons),
                    ),
            )
        })
}
