//! The active agent's tools in the right dock: the Intent, Files and Changed files panels,
//! shown one at a time as the rail's other entries are.
//!
//! Each panel draws its title, then the active agent's header (its colour as a bar, its name,
//! and a refresh button where the tool has one, while the tool applies), then, while its tool
//! is muted, the sentence that says why. With no active agent there is no header, only the
//! sentence. A shown panel follows the active agent and never switches the dock by itself.
//! Which agent is active is [`WorkspaceAgentsState::active_agent`]'s to say (read through
//! [`active_agent_of`]), and whether a tool applies is [`tool_light`]'s.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    div, px, App, Context, FocusHandle, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, Subscription, TestSupportExt as _,
};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::AgentId;
use helmsmith_theme::native::NativeTheme;

use crate::agent_tools_vm::{tool_light, AgentTool, Seen, ToolLight, ToolSubject, REFRESH};
use crate::shell_state::agents::{view_reads, AgentsOf};
use crate::shell_state::{RightView, ShellServices, TabsState, WorkspaceAgentsState};
use crate::theme_adapter::{agent_accent, region_paint, region_token_paint, srgb_to_hsla, Region};
use crate::views::pane_heading;
use crate::views::rail::RailEntry;

/// The dock's side of an agent tool's panel `$panel`, of the tool `$tool`, kept in the
/// layout as `$name`: drawn only while the right view is the tool's entry (so the dock's
/// group has one visible panel and draws no tab bar), never closed or zoomed, and without
/// the dock's title bar (the panel draws its own title).
///
/// Every panel struct it is used on needs the fields `services` ([`ShellServices`]), which
/// says whether the panel is drawn, and `focus` ([`FocusHandle`]), its focus.
macro_rules! agent_tool_panel {
    ($panel:ty, $tool:expr, $name:expr) => {
        impl gpui_kit::component::dock::BasePanel for $panel {
            fn panel_name(&self) -> &'static str {
                $name
            }

            fn visible(&self, cx: &gpui_kit::App) -> bool {
                $crate::views::agent_tools::tool_is_the_right_view($tool, &self.services, cx)
            }

            fn closable(&self, _: &gpui_kit::App) -> bool {
                false
            }

            fn zoomable(&self, _: &gpui_kit::App) -> bool {
                false
            }
        }

        impl gpui_kit::component::dock::Panel for $panel {
            fn tab_name(&self, _: &gpui_kit::App) -> Option<gpui_kit::SharedString> {
                Some($tool.label().into())
            }

            fn title(
                &mut self,
                _: &mut gpui_kit::Window,
                _: &mut gpui_kit::Context<Self>,
            ) -> impl gpui_kit::IntoElement {
                $tool.label()
            }

            fn zoom_control(
                &self,
                _: &gpui_kit::App,
            ) -> Option<gpui_kit::component::dock::PanelControl> {
                None
            }

            fn inner_padding(&self, _: &gpui_kit::App) -> bool {
                false
            }

            fn title_bar(&self, _: &gpui_kit::App) -> bool {
                false
            }
        }

        impl gpui_kit::EventEmitter<gpui_kit::component::dock::PanelEvent> for $panel {}

        impl gpui_kit::Focusable for $panel {
            fn focus_handle(&self, _: &gpui_kit::App) -> gpui_kit::FocusHandle {
                self.focus.clone()
            }
        }
    };
}

mod changed_files;
mod files;
mod intent;

pub use changed_files::ChangedFilesPanel;
pub use files::FilesPanel;
pub use intent::IntentToolPanel;

/// Element id of the Intent panel's title.
pub const AGENT_INTENT_TITLE_ID: &str = "agent-intent-title";
/// Element id of the Files panel's title.
pub const FILES_TITLE_ID: &str = "files-title";
/// Element id of the Changed files panel's title.
pub const CHANGED_FILES_TITLE_ID: &str = "changed-files-title";
/// Element id of the Intent panel's header bar, in the agent's colour.
pub const AGENT_INTENT_BAR_ID: &str = "agent-intent-bar";
/// Element id of the Files panel's header bar.
pub const FILES_BAR_ID: &str = "files-bar";
/// Element id of the Changed files panel's header bar.
pub const CHANGED_FILES_BAR_ID: &str = "changed-files-bar";
/// Element id of the Files panel's refresh button.
pub const FILES_REFRESH_ID: &str = "files-refresh";
/// Element id of the Changed files panel's refresh button.
pub const CHANGED_FILES_REFRESH_ID: &str = "changed-files-refresh";
/// Element id of the Intent panel's sentence while its tool is muted.
pub const AGENT_INTENT_SENTENCE_ID: &str = "agent-intent-sentence";
/// Element id of the Files panel's sentence while its tool is muted.
pub const FILES_SENTENCE_ID: &str = "files-sentence";
/// Element id of the Changed files panel's sentence while its tool is muted.
pub const CHANGED_FILES_SENTENCE_ID: &str = "changed-files-sentence";
/// Element id of the Intent panel's body, the intent's Markdown.
pub const AGENT_INTENT_BODY_ID: &str = "agent-intent-body";
/// Element id of the Intent panel's button that shows the intent in the Intents pane.
pub const AGENT_INTENT_OPEN_ID: &str = "agent-intent-open";
/// Element id prefix of a copy's heading in Changed files, `(CHANGED_FILES_COPY_ID, copy index)`.
pub const CHANGED_FILES_COPY_ID: &str = "changed-files-copy";
/// Element id prefix of the one line under a copy's heading, `(CHANGED_FILES_COPY_NOTE_ID, copy index)`.
pub const CHANGED_FILES_COPY_NOTE_ID: &str = "changed-files-copy-note";

/// The light of `tool` for the active agent: its repository, whether the app knows its
/// intent and whether that intent is a flow run's step, read from the state, then the tool's
/// own rule.
pub fn active_tool_light(tool: AgentTool, services: &ShellServices, cx: &App) -> ToolLight {
    let agents = services.agents().read(cx);
    let Some(agent) = active_agent_of(services.tabs.read(cx), agents) else {
        return tool_light(tool, None);
    };
    tool_light_for(tool, agent, services, cx)
}

/// The light of `tool` for `agent`, read as [`active_tool_light`] reads the active agent's:
/// what the chat's Sidekick button follows of the rail's Terminal.
pub fn tool_light_for(
    tool: AgentTool,
    agent: &Agent,
    services: &ShellServices,
    cx: &App,
) -> ToolLight {
    let agents = services.agents().read(cx);
    let repo = agents.repos().iter().find(|repo| repo.id == agent.repo_id);
    let reads = view_reads(services);
    let intent = agent
        .intent_id
        .and_then(|id| reads.and_then(|reads| reads.intent(id, cx)));
    let intent_known = intent.is_some();
    let flow_step = intent.is_some_and(|intent| intent.flow_step_origin().is_some());
    tool_light(
        tool,
        Some(&ToolSubject {
            agent,
            repo,
            intent_known,
            flow_step,
        }),
    )
}

/// The active agent ([`TabsState::active_agent`]) as the agents' state holds it: `None`
/// with no tab open or when that agent is gone. The rail's agent tools and their panels ask
/// it and nothing else.
pub fn active_agent_of<'a>(
    tabs: &TabsState,
    agents: &'a WorkspaceAgentsState,
) -> Option<&'a Agent> {
    agents.agent(tabs.active_agent()?)
}

/// `agent`'s colour, as its tabs and its row's bar draw it; `None` without a native theme.
pub fn agent_colour(agent: &Agent, native: Option<&NativeTheme>) -> Option<Hsla> {
    native.map(|native| srgb_to_hsla(agent_accent(native, agent.color.h)))
}

/// Whether `tool`'s panel is on screen: the right dock shows it and is open.
pub fn tool_shown(tool: AgentTool, services: &ShellServices, cx: &App) -> bool {
    services.chrome.read(cx).right_dock_open() && tool_is_the_right_view(tool, services, cx)
}

/// Whether the right dock's view is `tool`'s, open or not.
pub(crate) fn tool_is_the_right_view(tool: AgentTool, services: &ShellServices, cx: &App) -> bool {
    services.chrome.read(cx).right_view(cx) == RightView::Entry(RailEntry::Agent(tool))
}

/// Redraws a panel when what its frame shows changes: the agents and the shown tab, the
/// right dock, the intents and the theme. The dock draws its panels from a cache, so the
/// state reaches them through these alone.
pub(crate) fn redraw_on<V: 'static>(
    services: &ShellServices,
    cx: &mut Context<V>,
) -> Vec<Subscription> {
    let mut subscriptions = vec![
        cx.observe(&services.agents(), |_, _, cx| cx.notify()),
        cx.observe(&services.tabs, |_, _, cx| cx.notify()),
        cx.observe(&services.chrome, |_, _, cx| cx.notify()),
        cx.observe(&services.appearance, |_, _, cx| cx.notify()),
    ];
    if let Some(reads) = view_reads(services) {
        subscriptions.push(reads.intents.observe(cx, |_, cx| cx.notify()));
    }
    subscriptions
}

/// A panel that reads from the active agent's daemon: Files and Changed files.
pub(crate) trait Follows: Sized + 'static {
    /// Reads, or stops reading, as what the panel sees asks ([`seen`]); then redraws.
    fn follow(&mut self, cx: &mut Context<Self>);
}

/// The observers of a panel that reads from the agent's daemon: the agents (the active
/// agent, its ended turns and its repository), the chrome (the right view and the dock),
/// the intents (the tools' lights) and the connection (each return reads again) call its
/// [`Follows::follow`]; the theme redraws it. The dock draws its panels from a cache, so
/// the state reaches them through these alone.
pub(crate) fn follow_on<V: Follows>(
    services: &ShellServices,
    cx: &mut Context<V>,
) -> Vec<Subscription> {
    let mut subscriptions = vec![
        cx.observe(&services.agents(), |this, _, cx| this.follow(cx)),
        cx.observe(&services.tabs, |this, _, cx| this.follow(cx)),
        cx.observe(&services.chrome, |this, _, cx| this.follow(cx)),
        cx.observe(&services.connection, |this, _, cx| this.follow(cx)),
        cx.observe(&services.appearance, |_, _, cx| cx.notify()),
    ];
    if let Some(reads) = view_reads(services) {
        subscriptions.push(reads.intents.observe(cx, |this, cx| this.follow(cx)));
    }
    subscriptions
}

/// What a panel of `tool` that reads from the agent's daemon sees now: whether it is on
/// screen, whether `tool` is bright for the active agent, that agent and how many of its
/// turns have ended, and how many times the app has connected to the daemon. The one place
/// such a panel reads the light and the active agent.
pub(crate) fn seen(tool: AgentTool, services: &ShellServices, cx: &App) -> Seen {
    let agents = services.agents().read(cx);
    let agent = active_agent_of(services.tabs.read(cx), agents).map(|agent| agent.id);
    Seen {
        shown: tool_shown(tool, services, cx),
        applies: active_tool_light(tool, services, cx) == ToolLight::Bright,
        agent,
        turns_ended: agent.map_or(0, |agent| agents.turns_ended(agent)),
        connects: services.connection.read(cx).connects(),
    }
}

/// The agent whose list a panel of `tool` may draw: the active agent while `tool` is bright
/// for it, else `None`. A panel draws what it holds only when it holds this agent's, so
/// nothing of another agent's shows while a read is out.
pub(crate) fn drawn_agent(tool: AgentTool, services: &ShellServices, cx: &App) -> Option<AgentId> {
    let seen = seen(tool, services, cx);
    seen.agent.filter(|_| seen.applies)
}

/// The colours of the rows of a panel that reads from the agent's daemon.
pub(crate) struct RowPaint {
    /// Icons, marks, counts and the panel's own lines.
    pub(crate) muted: Hsla,
    selected: Hsla,
    selected_foreground: Hsla,
    hover: Hsla,
}

impl RowPaint {
    /// The colours of the theme now shown.
    pub(crate) fn new(services: &ShellServices, cx: &App) -> Self {
        let native = services.appearance.read(cx).shared_native_theme();
        let token = |name: &str| region_token_paint(native.as_deref(), Region::RightPane, name, cx);
        Self {
            muted: token("muted-foreground"),
            selected: token("accent"),
            selected_foreground: token("accent-foreground"),
            hover: token("muted"),
        }
    }

    /// `row` painted as selected, or lit under the pointer while it is not.
    pub(crate) fn row<E>(&self, row: E, selected: bool) -> E
    where
        E: InteractiveElement + Styled + FluentBuilder,
    {
        let hover = self.hover;
        row.when(selected, |row| {
            row.bg(self.selected).text_color(self.selected_foreground)
        })
        .when(!selected, |row| row.hover(move |style| style.bg(hover)))
    }
}

/// The element ids of one panel's frame.
pub(crate) struct FrameIds {
    pub(crate) title: &'static str,
    pub(crate) bar: &'static str,
    pub(crate) sentence: &'static str,
}

/// A panel's refresh button, `↻`, named and described by [`REFRESH`].
pub(crate) fn refresh_button(id: &'static str) -> Button {
    Button::new(id)
        .icon(Icon::new(IconName::RotateCw))
        .ghost()
        .xsmall()
        .tooltip(REFRESH)
        .accessibility_label(REFRESH)
}

/// The panel `name` of `tool`: its whole area painted as the right pane, holding the focus,
/// with `tool`'s frame (its title `title`, the header, and the sentence while the tool is
/// muted) on top. `refresh` is drawn in the header while the tool applies. The panel's body
/// follows the frame.
pub(crate) fn panel(
    name: &'static str,
    focus: &FocusHandle,
    tool: AgentTool,
    (ids, title): (&FrameIds, SharedString),
    refresh: Option<Button>,
    services: &ShellServices,
    cx: &App,
) -> impl IntoElement + ParentElement {
    let native = services.appearance.read(cx).shared_native_theme();
    let native = native.as_deref();
    let (surface, foreground) = region_paint(native, Region::RightPane, cx);
    let muted = region_token_paint(native, Region::RightPane, "muted-foreground", cx);
    let light = active_tool_light(tool, services, cx);
    let agent = active_agent_of(services.tabs.read(cx), services.agents().read(cx));
    let header = agent.map(|agent| {
        let colour = agent_colour(agent, native);
        h_flex()
            .flex_none()
            .w_full()
            .gap_2()
            .px_3()
            .pb_2()
            .items_center()
            .child(
                div()
                    .id(ids.bar)
                    .test_support()
                    .flex_none()
                    .w(px(2.))
                    .h_4()
                    .when_some(colour, |bar, colour| bar.bg(colour)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(Label::new(agent.name.clone())),
            )
            .when_some(
                refresh.filter(|_| light == ToolLight::Bright),
                |header, refresh| header.child(refresh),
            )
    });
    let sentence = match light {
        ToolLight::Muted(sentence) => Some(
            div()
                .id(ids.sentence)
                .test_support()
                .flex_none()
                .px_3()
                .pb_2()
                .text_sm()
                .text_color(muted)
                .child(Label::new(sentence)),
        ),
        ToolLight::Bright => None,
    };
    v_flex()
        .id(name)
        .test_support()
        .track_focus(focus)
        .size_full()
        .bg(surface)
        .text_color(foreground)
        .child(
            pane_heading(ids.title, title, foreground)
                .flex_none()
                .px_3()
                .pt_3()
                .pb_2(),
        )
        .children(header)
        .children(sentence)
}
