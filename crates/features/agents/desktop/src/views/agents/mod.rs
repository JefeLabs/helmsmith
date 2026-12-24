//! The agents pane: the left pane's content, in both of its modes.
//!
//! - **Expanded:** a header with the title and a New agent button, then one
//!   row per agent: a left accent bar in the agent's color; on its first line
//!   the status dot, the name (always shown), the agent's program's name
//!   when the row draws it ([`AgentRowVm::program`]: in `status-warn`,
//!   followed by "(held)" or "(cannot run)", while the program is held or
//!   cannot run, else muted when it is not the runtime's default program)
//!   and the marks; on its second, starting under the name, the title of the
//!   agent's intent, else the state's words, on one line cut to the row. As
//!   a row narrows, its first line's parts leave in a fixed order
//!   (`row_first_line`): the program's name first, its warning staying
//!   alone, then the marks, then the warning; the name stays, cut to the
//!   row, and nothing passes the row's edge.
//! - **Compact** (the fixed 56 px strip, about 55 px of content): an icon-only
//!   New agent button, then one marker per agent: the agent's color as an
//!   outline around its initial, and its status dot. The accessibility
//!   label carries "<name>, <program>, <state>" ("<program> is held" or
//!   "<program> cannot run" while it is warned of), then the marks and the
//!   intent's title, so the color is never the only identifier and colliding
//!   initials (Mercury, Mars) are told apart.
//!
//! In both modes the pointer resting on a row or a marker shows the agent's
//! card ([`AGENT_CARD_ID`], [`agent_card`]) after the kit's tooltip delay,
//! and leaving hides it: the intent's title and its description as plain
//! text (the agent's line first, with its state's words), else the name,
//! then the description or the state's words; a divider; then the runtime,
//! program, model, thinking and folder; then the program's note
//! ([`AGENT_CARD_NOTE_ID`]) and its warning ([`AGENT_CARD_WARNING_ID`], in
//! `status-warn`), when there are any. Its width is fixed, so a long text
//! wraps or is cut and never widens it. It is built when it shows, from the
//! agents, the intents, the programs status and the runtime shown.
//!
//! The status dot's fill is a second cue next to its color
//! ([`agent_dot`](crate::agent_rows_vm::agent_dot)): idle is a clear ring,
//! working a solid green dot, quiet the working dot dimmed, done a yellow dot
//! solid below its centre with the ring above it, and stopped unexpectedly a
//! red dot cut across by an unpainted band. An idle or done agent whose
//! program is held or cannot run is blocked: red and cut across, as a
//! stopped one is, while a working one stays green. Line 2 and the label keep
//! the state's words, so blocked and stopped are told apart there.
//!
//! In both modes a click opens the agent's chat tab (or makes it the active
//! one). On the focused row or marker (listbox keys), Space selects and Enter
//! opens; Up and Down move the selection, the keyboard focus and the scroll
//! position with it. The context menu's "Close agent", or Backspace or Delete
//! on the focused row or marker (gpui-component's context menu opens only on
//! a right click), asks first; the confirmation's default (Enter) is Cancel.
//! A row and a marker of the same agent share one focus handle, so switching
//! modes keeps the focus. When the focused agent leaves the list, the focus
//! moves to the row below it (else above), or, when none is left, to the New
//! agent button while it is enabled, else to the pane, so the list keys keep
//! working.
//!
//! The list is in the order the person gave it
//! ([`WorkspaceAgentsState::agents`]); new agents join at the bottom. In
//! both modes a row or a marker dragged onto another moves its agent to that
//! place ([`AgentDrag`]); while it is held over one, a line on that item's
//! top edge (for an agent coming from below) or bottom edge (from above)
//! shows where it will land. Alt-Up and Alt-Down (Option on macOS) move the
//! focused row's or marker's agent one place, and the focus stays on it.
//!
//! New agent makes an agent in one click with the runtime's defaults
//! ([`new_agent_click`](crate::agent_rows_vm::new_agent_click)): it sends the
//! repository alone, the one last chosen in its menu on this runtime, else
//! the oldest with source control, else the oldest
//! ([`new_agent_repo`](crate::agent_rows_vm::new_agent_repo)), so the runtime's
//! default program, isolation and sandbox apply. Beside it (under it when
//! compact) its caret, a menu button named `Choose the program and repository
//! for a new agent`, is the chooser: it lists the programs, `New agent with
//! agy`, the default's ending ` (default)`. Each one that can run agents makes
//! its agent under it, and where there is a choice ([`new_agent_plan_with`]:
//! several repositories, or one with source control when the other isolation
//! is offered, `<name> in a container` or `<name> in a worktree`, or any one
//! when a sandbox is offered, `<name> in Strands Box`, `<name> in Docker
//! Sandboxes` or `<name> without a sandbox`, after each repository's own
//! entries) it heads those entries, New agent's repository first and none
//! checked; a repository chosen there becomes New agent's. One that cannot
//! run agents is disabled, with its status line. The caret is disabled while
//! the programs status is unknown.
//!
//! New agent cannot make an agent while the shell is not connected to the
//! daemon, or while the runtime has no repository. In the expanded pane it is
//! disabled then, the reason in its tooltip and on a line under the header
//! ([`NEW_AGENT_NOTE_ID`]); without a repository that line opens Settings on
//! Source repositories. In the compact strip it stays enabled, and its click
//! says why (and, without a repository, opens Settings there). The caret is
//! disabled in both modes then. While a create makes working copies of two or
//! more repositories, the line under the header (the compact strip's tooltip)
//! says so.
//!
//! A create in flight disables both buttons. Agents are never inserted here: a
//! created agent arrives through the daemon's events and is selected when it
//! appears, unless the user selected another agent meanwhile. A failed
//! command shows a transient notification with the daemon's message. A
//! command the daemon does not answer within the shell's command timeout, or
//! that is still waiting when the connection drops, is given up with "The
//! daemon did not answer", so a create never keeps the button disabled.
//!
//! Every color comes from the theme: the region's surface and foreground
//! ([`region_paint`]), the status and selection tokens as the pane reads
//! them ([`region_token_paint`]: the selected row is the Selected row part)
//! and the agent accent ([`agent_accent`]).

mod close;
mod configs;
mod first_line;
mod new_agent;

use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName as KitIcon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    container_query, div, px, rems, AnyElement, AnyView, App, AppContext as _, ClickEvent, Context,
    Div, ElementId, Entity, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, KeyBinding, KeyboardButton, KeyboardClickEvent, NoAction, ParentElement as _,
    Pixels, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement, StyleRefinement,
    Styled as _, Subscription, TestSupportExt as _, Window,
};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::Intent;
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::prompt_operation::OperationCall;
use helmsmith_theme::native::NativeTheme;

use crate::agent_card_vm::{agent_card, operation_detail, AgentCardVm};
use crate::agent_rows_vm::{
    agent_rows_with, new_agent_entries_with, new_agent_plan_with, AgentMark, AgentRowVm,
    NewAgentClick, NewAgentEntryVm, NewAgentPlan,
};
use crate::link::LinkError;
use crate::model::Action;
use crate::registry::Read;
use crate::shell_state::agents::AgentsOf;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::{
    ChromeState, ConnectionEvent, ConnectionState, PluginsState, ShellDispatcher, ShellServices,
    WorkspaceAgentsState, WorkspaceMeta,
};
use crate::theme_adapter::{agent_accent, region_paint, region_token_paint, srgb_to_hsla, Region};
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{
    close_description, command_error_text, DotStyle, LeftPaneMode, StatusMessage,
    MAKING_COPIES_TEXT, NEED_REPO_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::chat::COMPOSER_CONTEXT;
use crate::views::command_slot::{CommandMap, CommandSlot};
use crate::views::row_programs::{row_programs, ProgramsNow};
use crate::views::status_dot::status_dot;
use crate::workspace_vm::{runtime_shown_name, THIS_COMPUTER};
use first_line::FirstLine;
use helmsmith_desktop::left_menu_state::waiting_on_you;

gpui_kit::actions!(
    helmsmith_agents,
    [
        /// Select the agent above the selected one (the last if none is), and
        /// move the keyboard focus to it.
        SelectPreviousAgent,
        /// Select the agent below the selected one (the first if none is), and
        /// move the keyboard focus to it.
        SelectNextAgent,
        /// Ask to close the agent whose row or marker has the keyboard focus.
        CloseFocusedAgent,
        /// Move the agent whose row or marker has the keyboard focus one place
        /// up the list; the focus stays on it.
        MoveAgentUp,
        /// Move the agent whose row or marker has the keyboard focus one place
        /// down the list; the focus stays on it.
        MoveAgentDown,
    ]
);

/// Key context of the pane, for its key bindings.
pub const KEY_CONTEXT: &str = "AgentsPane";
/// Element id of the pane's root, which holds the pane's focus in both modes.
pub const LEFT_PANE_CONTENT_ID: &str = "agents-pane";
/// Element id of the "Agents" title (expanded only).
pub const EXPANDED_TITLE_ID: &str = "agents-title";
/// Element id of the New agent button, in both modes.
pub const NEW_AGENT_ID: &str = "new-agent";
/// Element id of New agent's chooser, the menu button that chooses a new
/// agent's program and repository, beside New agent (under it when compact).
pub const NEW_AGENT_PROGRAM_ID: &str = "new-agent-program";
/// Element id of the last line of New agent's chooser, which says that new agents get a working
/// copy of every repository with source control.
pub const NEW_AGENT_SET_NOTE_ID: &str = "new-agent-set-note";
/// Element id of the line under the expanded pane's header: why New agent is disabled, or,
/// while its create makes working copies of two or more repositories, that it makes them.
pub const NEW_AGENT_NOTE_ID: &str = "new-agent-note";
/// Element id of the list of rows or markers.
pub const AGENT_LIST_ID: &str = "agent-list";
/// Element id of the hint shown when there is no agent (expanded only).
pub const AGENTS_EMPTY_ID: &str = "agents-empty";
/// Element id of a row's accent bar, inside the row.
pub const ACCENT_BAR_ID: &str = "accent";
/// Element id of a marker's square outlined in the agent's color, inside the
/// marker.
pub const SWATCH_ID: &str = "swatch";
/// Element id of a row's or a marker's status dot, inside it.
pub const STATUS_DOT_ID: &str = "status";
/// Element id of a row's second line, inside the row.
pub const ROW_DETAIL_ID: &str = "detail";
/// Element id of the card that shows while the pointer rests on a row or a
/// marker.
pub const AGENT_CARD_ID: &str = "agent-card";
/// Element id of the card's line that says its agent's program did not say
/// its version.
pub const AGENT_CARD_NOTE_ID: &str = "agent-card-program-note";
/// Element id of the card's last line while its agent's program is held or
/// cannot run.
pub const AGENT_CARD_WARNING_ID: &str = "agent-card-program-warning";
/// Element id of the text of the pane's notification.
pub const NOTICE_ID: &str = "agents-notice";

/// The New agent button's words (its label when expanded, its tooltip and
/// accessible name always).
pub const NEW_AGENT_LABEL: &str = "New agent";
/// The context action's words, and the confirmation's close button.
pub const CLOSE_AGENT_LABEL: &str = "Close agent";
/// Element id of the confirmation's title ("Close <name>?").
pub const CLOSE_TITLE_ID: &str = "close-agent-title";
/// Element id of the confirmation's text (what stays on disk).
pub const CLOSE_DESCRIPTION_ID: &str = "close-agent-description";
/// Element id of the confirmation's Cancel button (focused when it opens).
pub const CANCEL_CLOSE_ID: &str = "cancel-close-agent";
/// Element id of the confirmation's "Close agent" button.
pub const CONFIRM_CLOSE_ID: &str = "confirm-close-agent";
/// Element id of the second question's title ("Discard the work of <name>?").
pub const DISCARD_TITLE_ID: &str = "discard-title";
/// Element id of the second question's text (the daemon's sentence).
pub const DISCARD_DESCRIPTION_ID: &str = "discard-description";
/// Element id of the second question's Cancel button (focused when it opens).
pub const CANCEL_DISCARD_ID: &str = "cancel-discard";
/// Element id of the second question's "Close and discard" button.
pub const CONFIRM_DISCARD_ID: &str = "confirm-discard";
/// What the expanded pane says when there is no agent.
pub const NO_AGENTS_TEXT: &str = "No agents yet";

/// The least height of an expanded row, in rems: its two lines of text
/// ([`LINE_REMS`] each), 40 px at 100%. The row grows with its content, so
/// the text scale never makes rows overlap.
const ROW_MIN_HEIGHT_REMS: f32 = 2.5;
/// A `Label` line's height, in rems: a row's line 1 is one.
const LINE_REMS: f32 = 1.25;
const ACCENT_BAR_WIDTH: f32 = 3.;
const ROW_DOT: f32 = 8.;
/// A compact marker's box: a 2 px selection ring, 2 px of space, then the
/// 32 px square with its 2 px outline in the agent's color.
const MARKER_SIZE: f32 = 40.;
const MARKER_INSET: f32 = 2.;
/// A marker's status dot, including its 2 px ring in the pane's surface color
/// that sets it off from the agent color.
const MARKER_DOT: f32 = 12.;
const MARKER_DOT_GAP: f32 = 2.;
/// The width of the line that shows where a dragged agent will land.
const LANDING_LINE: f32 = 2.;
/// The agent card's width, in rems.
const CARD_WIDTH_REMS: f32 = 20.;
/// The most lines the card's heading takes, then "…".
const CARD_HEADING_LINES: usize = 2;
/// The most lines the card's body takes, then "…".
const CARD_BODY_LINES: usize = 4;
/// The width of the card's label column, in rems.
const CARD_LABEL_REMS: f32 = 4.5;

/// Registers the pane's key bindings: Up and Down move the selection;
/// Alt-Up and Alt-Down (Option on macOS) move the focused agent up or down
/// the list; Backspace and Delete ask to close the focused agent. Enter and
/// Space need no binding: they activate the focused row or marker (a GPUI
/// keyboard click), Enter to open and Space to select. Escape in a chat's composer is
/// left to the composer: it never ends a zoom from there.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPreviousAgent, Some(KEY_CONTEXT)),
        KeyBinding::new("down", SelectNextAgent, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-up", MoveAgentUp, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-down", MoveAgentDown, Some(KEY_CONTEXT)),
        KeyBinding::new("backspace", CloseFocusedAgent, Some(KEY_CONTEXT)),
        KeyBinding::new("delete", CloseFocusedAgent, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", NoAction, Some(COMPOSER_CONTEXT)),
    ]);
}

/// Element id of an agent's expanded row.
pub fn agent_row_id(id: AgentId) -> ElementId {
    ElementId::Name(format!("agent-row-{id}").into())
}

/// Element id of an agent's compact marker.
pub fn agent_marker_id(id: AgentId) -> ElementId {
    ElementId::Name(format!("agent-marker-{id}").into())
}

/// The name on a row's line 1: element id "agent-name-<id>".
pub fn agent_name_id(id: AgentId) -> ElementId {
    ElementId::Name(format!("agent-name-{id}").into())
}

/// The program's name on a row's line 1: element id "agent-program-<id>".
pub fn agent_program_id(id: AgentId) -> ElementId {
    ElementId::Name(format!("agent-program-{id}").into())
}

/// Element id of the mark an agent's expanded row shows while one of its sidekicks is open.
pub fn agent_sidekick_mark_id(id: AgentId) -> ElementId {
    ElementId::Name(format!("agent-sidekick-{id}").into())
}

/// The sidekick mark's tooltip.
pub const SIDEKICK_OPEN: &str = "Sidekick open";

/// Element id of `mark` on an agent's expanded row.
pub fn agent_mark_id(id: AgentId, mark: AgentMark) -> ElementId {
    ElementId::Name(format!("agent-mark-{id}-{}", mark.word()).into())
}

/// Element id of `program`'s item in New agent's chooser:
/// "new-agent-program-<adapter>".
pub fn new_agent_program_item_id(program: AgentProgram) -> ElementId {
    ElementId::Name(format!("new-agent-program-{}", program.adapter()).into())
}

/// Element id of `program`'s repository entry `ix` in New agent's chooser
/// (in the chooser's order): "new-agent-program-<adapter>-repo-<ix>".
pub fn program_repo_choice_id(program: AgentProgram, ix: usize) -> ElementId {
    ElementId::Name(format!("new-agent-program-{}-repo-{ix}", program.adapter()).into())
}

/// An agent's row or marker being dragged to a new place in the list: the
/// agent, its place when the drag began, and its name, which the chip under
/// the pointer shows.
#[derive(Clone)]
pub struct AgentDrag {
    pub agent: AgentId,
    pub from: usize,
    pub name: SharedString,
}

impl Render for AgentDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_0p5()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .text_sm()
            .child(self.name.clone())
    }
}

/// The agent a successful create returned, until the daemon's event adds it.
#[derive(Debug, Clone, Copy)]
struct AwaitedAgent {
    id: AgentId,
    /// The selection when the create started: if it changed by the time the
    /// agent appears, the user chose another agent and keeps it.
    selected_before: Option<AgentId>,
}

/// The pane's notifications replace each other rather than stack.
struct AgentsNotice;

/// What the agents pane reads of the intents' state: the runtime's programs
/// status and limits status, which its rows' programs and New agent read,
/// and the intents, whose titles its rows and cards show; and of the
/// operations', the call of a prompt-based operation that made an agent,
/// which its card shows.
#[derive(Clone)]
pub struct AgentsPaneReads {
    pub programs: Read<ProgramsStatus>,
    pub limits: Read<LimitsStatus>,
    pub intents: Read<[Intent]>,
    pub operation_call: OperationCallOf,
}

/// The call of a prompt-based operation that made the agent, as the app
/// holds it now; `None` when no call held made it.
pub type OperationCallOf = Rc<dyn Fn(AgentId, &App) -> Option<OperationCall>>;

impl AgentsPaneReads {
    /// The programs status, agent defaults and limits status the rows' and
    /// the cards' programs read, with `agents`' defaults.
    fn programs_now<'a>(&self, agents: &'a WorkspaceAgentsState, cx: &'a App) -> ProgramsNow<'a> {
        ProgramsNow::new(
            self.programs.get(cx),
            agents.agent_defaults(),
            self.limits.get(cx),
        )
    }

    /// The intent `id`, as the app holds it now.
    fn intent<'a>(&self, id: IntentId, cx: &'a App) -> Option<&'a Intent> {
        self.intents.get(cx)?.iter().find(|intent| intent.id == id)
    }
}

pub struct AgentsPane {
    services: ShellServices,
    reads: AgentsPaneReads,
    /// The pane's own focus, tracked on its root in both modes.
    focus: FocusHandle,
    /// One focus handle per agent, shared by its row and its marker.
    item_focus: HashMap<AgentId, FocusHandle>,
    /// The agents in the order last drawn, to find a gone one's neighbour.
    order: Vec<AgentId>,
    /// The New agent button's focus, where the focus goes when the last
    /// agent leaves.
    new_agent_focus: FocusHandle,
    /// The list's scroll position, so the keyboard keeps the selection in
    /// view.
    scroll: ScrollHandle,
    /// The create in flight, if any; the New agent button is disabled while
    /// it runs. Cancelling or giving up drops it.
    create_slot: CommandSlot,
    /// Whether the create in flight makes working copies of two or more
    /// repositories.
    making_copies: bool,
    awaiting: Option<AwaitedAgent>,
    /// Closes in flight, so a second request for the same agent sends
    /// nothing.
    closing: CommandMap<AgentId>,
    _subscriptions: Vec<Subscription>,
}

impl AgentsPane {
    /// The pane on `services`, which reads the intents' state through
    /// `reads`.
    pub fn new(
        services: ShellServices,
        reads: AgentsPaneReads,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe_in(&services.agents(), window, |this, _, window, cx| {
                this.on_agents_changed(window, cx);
            }),
            // The rows show the selection and the open tabs.
            cx.observe_in(&services.tabs, window, |this, _, window, cx| {
                this.on_agents_changed(window, cx);
            }),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.chrome, |_, _, cx| cx.notify()),
            // The dots are drawn in the shown runtime's shape, and the
            // labels name it.
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            // New agent follows the connection.
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) {
                        this.give_up_commands();
                        cx.notify();
                    }
                },
            ),
        ];
        Self {
            services,
            reads,
            focus: cx.focus_handle(),
            item_focus: HashMap::new(),
            order: Vec::new(),
            new_agent_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            create_slot: CommandSlot::new(),
            making_copies: false,
            awaiting: None,
            closing: CommandMap::new(),
            _subscriptions: subscriptions,
        }
    }

    fn on_agents_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_awaited(cx);
        self.keep_focus_in_the_list(window, cx);
        cx.notify();
    }

    /// The focused agent left the list: its focus handle is about to go,
    /// which would drop the focus out of the pane. Move it to the agent drawn
    /// below it (else above), or, when none is left, to the New agent button
    /// while it is enabled, else to the pane (a disabled button takes no
    /// focus): New agent is disabled while a create runs, and in the expanded
    /// pane while one click cannot make an agent.
    fn keep_focus_in_the_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<AgentId> = self
            .services
            .agents()
            .read(cx)
            .agents()
            .into_iter()
            .map(|agent| agent.id)
            .collect();
        let Some(gone) = self
            .item_focus
            .iter()
            .find(|(id, focus)| !ids.contains(id) && focus.is_focused(window))
            .map(|(id, _)| *id)
        else {
            return;
        };
        let stays = |id: &&AgentId| ids.contains(id);
        let neighbour = self.order.iter().position(|id| *id == gone).and_then(|at| {
            self.order[at + 1..]
                .iter()
                .find(stays)
                .or_else(|| self.order[..at].iter().rev().find(stays))
                .copied()
        });
        tracing::debug!(agent = %gone, ?neighbour, "the focused agent left the list");
        match neighbour.and_then(|id| self.item_focus.get(&id)) {
            Some(focus) => focus.focus(window, cx),
            None => {
                let compact =
                    self.services.chrome.read(cx).left_pane_mode() == LeftPaneMode::Compact;
                if self.creating() || self.new_agent_click(cx).button_disabled(compact) {
                    self.focus.focus(window, cx);
                } else {
                    self.new_agent_focus.focus(window, cx);
                }
            }
        }
    }

    /// The agent whose row or marker has the keyboard focus, if any.
    fn focused_agent(&self, window: &Window) -> Option<AgentId> {
        self.item_focus
            .iter()
            .find(|(_, focus)| focus.is_focused(window))
            .map(|(id, _)| *id)
    }

    /// Backspace or Delete: asks to close the agent whose row or marker has
    /// the focus (the same confirmation as the context menu's).
    fn close_focused(
        &mut self,
        _: &CloseFocusedAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.focused_agent(window) else {
            return;
        };
        let Some((name, description)) = self
            .services
            .agents()
            .read(cx)
            .agent(id)
            .map(|agent| (agent.name.clone(), close_description(agent)))
        else {
            return;
        };
        tracing::debug!(agent = %id, source = "keyboard", "close agent asked");
        close::confirm_close(cx.entity().downgrade(), id, name, description, window, cx);
    }

    /// The connection dropped while commands waited: their answers may never
    /// come (the daemon may still have done the work, which then arrives with
    /// the next snapshot), so stop waiting and notify.
    fn give_up_commands(&mut self) {
        self.create_slot.give_up();
        self.closing.give_up_all();
    }

    /// Whether a create is in flight.
    fn creating(&self) -> bool {
        self.create_slot.is_busy()
    }

    fn dispatch(&self, action: Action, cx: &mut Context<Self>) {
        ShellDispatcher::dispatch(&self.services, action, cx);
    }

    /// A click on an item, or Enter on the focused item, opens the agent's
    /// tab (or makes it the active one), leaving a full view open over the
    /// center; Space on the focused item only selects.
    fn on_item_click(&mut self, id: AgentId, event: &ClickEvent, cx: &mut Context<Self>) {
        let opens = match event {
            ClickEvent::Keyboard(KeyboardClickEvent { button, .. }) => {
                *button == KeyboardButton::Enter
            }
            _ => true,
        };
        if opens {
            tracing::debug!(agent = %id, keyboard = event.is_keyboard(), "open agent tab");
            // The person's act leaves a full view open over the center;
            // an `OpenTab` sent by itself never does.
            self.services
                .chrome
                .update(cx, |chrome, cx| chrome.leave_full_view(cx));
            self.dispatch(Action::OpenTab(id), cx);
        } else {
            self.dispatch(Action::SelectAgent(id), cx);
        }
    }

    fn select_previous(
        &mut self,
        _: &SelectPreviousAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(false, window, cx);
    }

    fn select_next(&mut self, _: &SelectNextAgent, window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(true, window, cx);
    }

    /// Moves the selection one agent down (or up), stopping at the ends,
    /// focuses the newly selected item so Enter opens it, and scrolls it into
    /// view.
    fn move_selection(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (ids, selected) = {
            let agents_state = self.services.agents().read(cx);
            let ids: Vec<AgentId> = agents_state
                .agents()
                .into_iter()
                .map(|agent| agent.id)
                .collect();
            (ids, self.services.tabs.read(cx).selected())
        };
        let Some(last) = ids.len().checked_sub(1) else {
            return;
        };
        let current = selected.and_then(|selected| ids.iter().position(|id| *id == selected));
        let next = match (current, down) {
            (Some(ix), true) => (ix + 1).min(last),
            (Some(ix), false) => ix.saturating_sub(1),
            (None, true) => 0,
            (None, false) => last,
        };
        let id = ids[next];
        self.dispatch(Action::SelectAgent(id), cx);
        // The list's children are the rows (or markers), in this order.
        self.scroll.scroll_to_item(next);
        if let Some(focus) = self.item_focus.get(&id) {
            focus.focus(window, cx);
        }
    }

    fn move_up(&mut self, _: &MoveAgentUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_focused(false, window, cx);
    }

    fn move_down(&mut self, _: &MoveAgentDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_focused(true, window, cx);
    }

    /// Alt-Up or Alt-Down: moves the agent whose row or marker has the focus
    /// one place up (or down) the list, stopping at the ends. The focus stays
    /// on its row (its handle is the agent's), which is scrolled into view.
    fn move_focused(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.focused_agent(window) else {
            return;
        };
        let (from, last) = {
            let agents = self.services.agents().read(cx).agents();
            let from = agents.iter().position(|agent| agent.id == id);
            (from, agents.len().saturating_sub(1))
        };
        let Some(from) = from else {
            return;
        };
        let to = if down {
            (from + 1).min(last)
        } else {
            from.saturating_sub(1)
        };
        if to == from {
            return;
        }
        tracing::debug!(agent = %id, from, to, source = "keyboard", "move agent asked");
        self.move_agent(id, to, cx);
        // The list's children are the rows (or markers), in this order.
        self.scroll.scroll_to_item(to);
    }

    /// Moves `id` to place `to` of the list; the agents state saves the order.
    fn move_agent(&self, id: AgentId, to: usize, cx: &mut Context<Self>) {
        self.services
            .agents()
            .update(cx, |agents, cx| agents.move_agent(id, to, cx));
    }

    /// Keeps one focus handle per open agent, and their order.
    fn sync_item_focus(&mut self, rows: &[AgentRowVm], cx: &mut Context<Self>) {
        self.order = rows.iter().map(|row| row.id).collect();
        self.item_focus
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
        for row in rows {
            self.item_focus
                .entry(row.id)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
    }

    // ---- Drawing ----------------------------------------------------------

    /// The tooltip of agent `id`'s row and marker: its card, read each time
    /// it is drawn ([`card_of`]), so no card is built for an agent nobody
    /// points at. It keeps only the five handles the card reads, and `warn`,
    /// the color of its program's warning.
    fn card_tooltip(
        &self,
        id: AgentId,
        warn: Hsla,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let sources = CardSources {
            meta: self.services.meta.clone(),
            connection: self.services.connection.clone(),
            agents: self.services.agents().clone(),
            reads: self.reads.clone(),
            plugins: self.services.plugins().clone(),
        };
        move |window, cx| {
            let sources = sources.clone();
            Tooltip::element(move |_, cx| {
                div()
                    .children(card_of(&sources, id, cx).map(|card| agent_card_view(card, warn, cx)))
            })
            .build(window, cx)
        }
    }

    /// The rows of the agents, each with what the runtime's programs status
    /// and agent defaults say of its program ([`row_programs`]), its dot in
    /// the shown runtime's shape, and its label naming the shown runtime
    /// while the Workspace has two or more usable runtimes.
    fn rows(&self, cx: &App) -> Vec<AgentRowVm> {
        let services = &self.services;
        let agents = services.agents().read(cx);
        let meta = services.meta.read(cx);
        let programs = row_programs(
            meta,
            self.reads.programs_now(agents, cx),
            services.connection.read(cx),
        );
        agent_rows_with(
            agents.agents(),
            services.tabs.read(cx).selected(),
            services.tabs.read(cx).tabs(),
            |id| self.reads.intent(id, cx).map(|i| i.content.title.clone()),
            &programs,
            meta.shown_shape(),
            meta.shown_in_sentence().as_deref(),
        )
    }

    /// Makes `item`, the row or marker of `row`'s agent at place `ix` of the
    /// list, one that drags onto another: it drags as a chip with the agent's
    /// name, an agent dropped on it moves to its place, and while one is held
    /// over it a line in `line` shows the edge it will land by.
    fn reorderable<E: StatefulInteractiveElement>(
        &self,
        item: E,
        row: &AgentRowVm,
        ix: usize,
        line: Hsla,
        cx: &Context<Self>,
    ) -> E {
        let drag = AgentDrag {
            agent: row.id,
            from: ix,
            name: row.name.clone().into(),
        };
        item.on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .on_drop(cx.listener(move |this, drag: &AgentDrag, _, cx| {
                tracing::debug!(agent = %drag.agent, to = ix, source = "drag", "move agent asked");
                this.move_agent(drag.agent, ix, cx);
            }))
            .drag_over::<AgentDrag>(move |style, drag, _, _| {
                landing_line(style, drag.from, ix, line)
            })
    }

    fn expanded_row(
        &self,
        ix: usize,
        row: AgentRowVm,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let id = row.id;
        let selected = row.selected;
        let (row_bg, name_color) = if selected {
            (paint.selected, paint.selected_foreground)
        } else {
            (paint.surface, paint.foreground)
        };
        let ring = paint.ring;
        let hover = paint.hover;
        // This window's tabs: another window's sidekick is not shown.
        let sidekick = self.services.tabs.read(cx).has_sidekick(id);
        let muted = paint.muted_foreground;
        h_flex()
            .id(agent_row_id(id))
            .role(Role::ListBoxOption)
            .test_support()
            .track_focus(&self.item_focus[&id])
            .aria_label(row.a11y_label.clone())
            .aria_selected(selected)
            .when(row.has_open_tab, |this| this.aria_description("Chat open"))
            .flex_none()
            .w_full()
            .min_h(rems(ROW_MIN_HEIGHT_REMS))
            .items_center()
            .gap_2()
            .pr_2()
            .bg(row_bg)
            .border_1()
            .border_color(row_bg)
            .when(!selected, |this| this.hover(move |style| style.bg(hover)))
            .focus_visible(move |style| style.border_color(ring))
            .on_click(cx.listener(move |this, event, _, cx| this.on_item_click(id, event, cx)))
            .map(|item| self.reorderable(item, &row, ix, paint.line, cx))
            .tooltip(self.card_tooltip(id, paint.warn))
            .child(
                div()
                    .id(ACCENT_BAR_ID)
                    .test_support()
                    .flex_none()
                    .w(px(ACCENT_BAR_WIDTH))
                    // The row's height comes from its text, so stretch.
                    .self_stretch()
                    .when_some(paint.accent(row.accent_hue), |this, accent| this.bg(accent)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(row_first_line(&row, name_color, paint, cx))
                    .child(
                        // A space as wide as the dot, then line 1's gap: the
                        // second line starts under the name at any text size.
                        h_flex()
                            .min_w_0()
                            .gap_1p5()
                            .child(div().flex_none().w(px(ROW_DOT)))
                            .child(
                                Label::new(
                                    row.intent_title
                                        .map_or(SharedString::from(row.state_label), Into::into),
                                )
                                .id(ROW_DETAIL_ID)
                                .text_xs()
                                .text_color(paint.muted_foreground)
                                .truncate(),
                            ),
                    ),
            )
            .when(sidekick, |this| {
                this.child(
                    div()
                        .id(agent_sidekick_mark_id(id))
                        .test_support()
                        .aria_label(SIDEKICK_OPEN)
                        .flex_none()
                        .child(Icon::new(KitIcon::Bot).xsmall().text_color(muted))
                        .tooltip(|window, cx| {
                            Tooltip::element(|_, _| Label::new(SIDEKICK_OPEN)).build(window, cx)
                        }),
                )
            })
            .context_menu(self.close_menu(id, row.name, cx))
    }

    fn compact_marker(
        &self,
        ix: usize,
        row: AgentRowVm,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let id = row.id;
        let (dot_style, dot_color) = paint.dot(&row, cx);
        let focus_ring = paint.foreground;
        div()
            .id(agent_marker_id(id))
            .role(Role::ListBoxOption)
            .test_support()
            .track_focus(&self.item_focus[&id])
            .aria_label(row.a11y_label.clone())
            .aria_selected(row.selected)
            .when(row.has_open_tab, |this| this.aria_description("Chat open"))
            .tooltip(self.card_tooltip(id, paint.warn))
            .relative()
            .flex_none()
            .size(px(MARKER_SIZE))
            .p(px(MARKER_INSET))
            .rounded(paint.radius + px(MARKER_INSET * 2.))
            .border_2()
            .border_color(if row.selected {
                paint.ring
            } else {
                paint.surface
            })
            .focus_visible(move |style| style.border_color(focus_ring))
            .on_click(cx.listener(move |this, event, _, cx| this.on_item_click(id, event, cx)))
            .map(|item| self.reorderable(item, &row, ix, paint.line, cx))
            .child(
                div()
                    .id(SWATCH_ID)
                    .test_support()
                    .size_full()
                    .rounded(paint.radius)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(paint.accent(row.accent_hue), |this, accent| {
                        this.border_2().border_color(accent)
                    })
                    .child(
                        Label::new(row.initial.clone())
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(paint.foreground),
                    ),
            )
            .child(
                // A ring in the pane's surface sets the dot off from the
                // agent color.
                div()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(MARKER_DOT))
                    .p(px(MARKER_DOT_GAP))
                    .rounded_full()
                    .bg(paint.surface)
                    .child(
                        status_dot(
                            dot_style,
                            row.shape,
                            MARKER_DOT - 2. * MARKER_DOT_GAP,
                            dot_color,
                        )
                        .id(STATUS_DOT_ID)
                        .test_support(),
                    ),
            )
            .context_menu(self.close_menu(id, row.name, cx))
    }

    /// The list's items in its order: a row per agent, or a marker per agent
    /// when `compact`.
    fn items(
        &self,
        rows: Vec<AgentRowVm>,
        compact: bool,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        rows.into_iter()
            .enumerate()
            .map(|(ix, row)| {
                if compact {
                    self.compact_marker(ix, row, paint, cx).into_any_element()
                } else {
                    self.expanded_row(ix, row, paint, cx).into_any_element()
                }
            })
            .collect()
    }

    /// New agent and, beside it (under it when compact), the menu button
    /// that is its chooser: of the program and, where `repos_plan` gives a
    /// choice, the repository, isolation or sandbox.
    fn new_agent_buttons(
        &self,
        compact: bool,
        click: NewAgentClick,
        repos_plan: (NewAgentPlan, Vec<NewAgentEntryVm>),
        paint: &Paint,
        cx: &Context<Self>,
    ) -> Div {
        let (plan, entries) = repos_plan;
        let picker = matches!(plan, NewAgentPlan::Pick { .. }).then_some(entries);
        let program = self.new_agent_program_button(picker, click.why_not().is_none(), paint, cx);
        let new_agent = self.new_agent_button(compact, click, paint, cx);
        if compact {
            v_flex().items_center()
        } else {
            h_flex().items_center()
        }
        .flex_none()
        .gap_0p5()
        .child(new_agent)
        .child(program)
    }

    /// The line under the expanded pane's header ([`NEW_AGENT_NOTE_ID`]),
    /// muted and wrapping: why New agent cannot make an agent (without a
    /// repository, a button that opens Settings on Source repositories), or,
    /// while its create makes working copies of two or more repositories,
    /// that it makes them; else none.
    fn new_agent_note(
        &self,
        click: NewAgentClick,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let muted = paint.muted_foreground;
        // Wraps at the pane's edge, never cut: the kit's button content does
        // not wrap, so the sentence is a label told to.
        let sentence = |label: Label| {
            label
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .text_xs()
                .text_color(muted)
        };
        let line = |text: &'static str| {
            sentence(Label::new(text))
                .id(NEW_AGENT_NOTE_ID)
                .into_any_element()
        };
        let note = match click {
            NewAgentClick::NeedRepo => Button::new(NEW_AGENT_NOTE_ID)
                .ghost()
                .xsmall()
                .w_full()
                .h_auto()
                .justify_start()
                .accessibility_label(NEED_REPO_TEXT)
                .text_color(muted)
                .child(sentence(Label::new(NEED_REPO_TEXT)).flex_1())
                .on_click(cx.listener(|this, _, _, cx| this.open_source_repositories(cx)))
                .into_any_element(),
            NewAgentClick::NotConnected => line(NOT_CONNECTED_TEXT),
            NewAgentClick::Create(_) if self.creating() && self.making_copies => {
                line(MAKING_COPIES_TEXT)
            }
            NewAgentClick::Create(_) => return None,
        };
        Some(div().px_3().pb_2().child(note).into_any_element())
    }
}

impl AgentsPane {
    /// The list the left menu shows, how many agents wait on you, and the
    /// Configs the shell gives.
    fn menu_lists(&self, cx: &App) -> configs::MenuLists {
        let chrome = self.services.chrome.read(cx);
        let waiting = waiting_on_you(
            self.services
                .agents()
                .read(cx)
                .agents()
                .iter()
                .map(|agent| agent.state),
        );
        configs::MenuLists {
            list: chrome.left_menu_list(),
            waiting,
            configs: chrome.left_menu_configs(),
        }
    }
}

/// The Configs list while it shows in the agents' place.
fn configs_list_shown(
    lists: &configs::MenuLists,
    compact: bool,
    paint: &Paint,
    cx: &App,
) -> Option<AnyElement> {
    let configs = lists.configs.as_ref().filter(|_| lists.configs_shown())?;
    Some(configs::configs_list(
        configs,
        compact,
        paint.native.as_deref(),
        (paint.foreground, paint.hover),
        cx,
    ))
}

impl Focusable for AgentsPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AgentsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Read at each frame, not observed: the pane is a plain child of the
        // shell, drawn again when the agents' or the intents' state notifies.
        let offer = self.isolation_offered(cx);
        let sandboxes = self.sandboxes_offered(cx);
        let click = self.new_agent_click(cx);
        let (mode, rows, plan) = {
            let agents_state = self.services.agents().read(cx);
            let repos = agents_state.repos();
            let last = agents_state.last_agent_repo_id();
            let plan = new_agent_plan_with(repos, last, offer, &sandboxes);
            let choices = match &plan {
                NewAgentPlan::Pick { repos: picked } => {
                    new_agent_entries_with(repos, picked, offer, &sandboxes)
                }
                _ => Vec::new(),
            };
            (
                self.services.chrome.read(cx).left_pane_mode(),
                self.rows(cx),
                (plan, choices),
            )
        };
        self.sync_item_focus(&rows, cx);
        let paint = Paint::new(self.services.appearance.read(cx).shared_native_theme(), cx);
        let compact = mode == LeftPaneMode::Compact;
        let lists = self.menu_lists(cx);
        let configs_shown = lists.configs_shown();
        let toggle =
            configs::configs_toggle(&lists, &self.services, (paint.foreground, paint.warn));
        // While the Configs show, New agent and its chooser are not drawn.
        let new_agent = (!configs_shown).then(|| {
            self.new_agent_buttons(compact, click, plan, &paint, cx)
                .into_any_element()
        });
        let configs_list = configs_list_shown(&lists, compact, &paint, cx);
        let list = v_flex()
            .id(AGENT_LIST_ID)
            .role(Role::ListBox)
            .test_support()
            .aria_label("Agents")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);

        // The focus is tracked on the root in both modes, so switching modes
        // never drops a focused pane out of the tree.
        v_flex()
            .id(LEFT_PANE_CONTENT_ID)
            // Observed before `track_focus`, so tests can read its focus.
            .test_support()
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::close_focused))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .size_full()
            .bg(paint.surface)
            .text_color(paint.foreground)
            .map(|this| match mode {
                LeftPaneMode::Expanded => this
                    .child(configs::expanded_header(
                        &lists, toggle, new_agent, paint.warn,
                    ))
                    .children(
                        (!configs_shown)
                            .then(|| self.new_agent_note(click, &paint, cx))
                            .flatten(),
                    )
                    .child(if let Some(configs_list) = configs_list {
                        configs_list
                    } else if rows.is_empty() {
                        // A `Label` is in the accessibility tree; plain text
                        // is not.
                        Label::new(NO_AGENTS_TEXT)
                            .id(AGENTS_EMPTY_ID)
                            .px_3()
                            .text_xs()
                            .text_color(paint.muted_foreground)
                            .into_any_element()
                    } else {
                        list.gap_0p5()
                            .children(self.items(rows, false, &paint, cx))
                            .into_any_element()
                    }),
                LeftPaneMode::Compact => this
                    .items_center()
                    .gap_2()
                    .pt_2()
                    .children(toggle)
                    .children(new_agent)
                    .child(match configs_list {
                        Some(configs_list) => configs_list,
                        None => list
                            .items_center()
                            .gap_1p5()
                            .pb_2()
                            .children(self.items(rows, true, &paint, cx))
                            .into_any_element(),
                    }),
            })
    }
}

/// `style` with a line of [`LANDING_LINE`] px in `color` on the edge where
/// an agent dragged from place `from` lands when dropped on place `ix`: the
/// top when it comes from below, the bottom when it comes from above, and
/// none on its own place. The item's other borders give way to it.
fn landing_line(style: StyleRefinement, from: usize, ix: usize, color: Hsla) -> StyleRefinement {
    match from.cmp(&ix) {
        Ordering::Greater => style
            .border_0()
            .border_t(px(LANDING_LINE))
            .border_color(color),
        Ordering::Less => style
            .border_0()
            .border_b(px(LANDING_LINE))
            .border_color(color),
        Ordering::Equal => style,
    }
}

/// What an agent's card reads: the runtime shown, the connection's clock,
/// the agents with the runtime's agent defaults, the intents and the
/// runtime's programs status, and the plugins with the calls of
/// prompt-based operations.
#[derive(Clone)]
struct CardSources {
    meta: Entity<WorkspaceMeta>,
    connection: Entity<ConnectionState>,
    agents: Entity<WorkspaceAgentsState>,
    reads: AgentsPaneReads,
    plugins: Entity<PluginsState>,
}

/// The card of agent `id` as `sources` have it now: its intent, the
/// runtime's agent defaults, the runtime as the runtime selector names it,
/// after the folder's line the call of a prompt-based operation that made
/// it, when one is held, and then its program's note and warning
/// ([`row_programs`]), when there are any. `None` once the agent is gone.
fn card_of(sources: &CardSources, id: AgentId, cx: &App) -> Option<AgentCardVm> {
    let meta = sources.meta.read(cx);
    let runtime = meta
        .shown_runtime()
        .map_or_else(|| THIS_COMPUTER.to_owned(), runtime_shown_name);
    let agents = sources.agents.read(cx);
    let agent = agents.agent(id)?;
    let intent = agent
        .intent_id
        .and_then(|intent| sources.reads.intent(intent, cx));
    let mut card = agent_card(agent, intent, &runtime, agents.agent_defaults());
    if let Some(call) = (sources.reads.operation_call)(id, cx) {
        let plugins = sources.plugins.read(cx);
        card.details
            .push(operation_detail(&call, plugins.plugins()));
    }
    let programs = row_programs(
        meta,
        sources.reads.programs_now(agents, cx),
        sources.connection.read(cx),
    );
    Some(card.with_program_lines(
        programs.note_of(agent.program).map(str::to_owned),
        programs.warning_of(agent.program).map(str::to_owned),
    ))
}

/// The card ([`AgentCardVm`]) inside the kit's tooltip, at a fixed width:
/// the agent's line, the heading (semibold, at most two lines) and the body
/// (at most four lines; none when it is empty), each cut with "…"; a
/// divider; then the details, a label column and a value column whose
/// values are cut to one line; then the program's note, plain, and its
/// warning, in `warn`, each wrapped to the card's width. The body is plain
/// text, so nothing in it can be clicked.
fn agent_card_view(card: AgentCardVm, warn: Hsla, cx: &App) -> impl IntoElement {
    let (foreground, muted) = (cx.theme().popover_foreground, cx.theme().muted_foreground);
    v_flex()
        .id(AGENT_CARD_ID)
        .test_support()
        .w(rems(CARD_WIDTH_REMS))
        .gap_1()
        .py_1()
        .when_some(card.agent_line, |this, line| {
            this.child(Label::new(line).text_xs().text_color(muted).truncate())
        })
        .child(
            Label::new(card.heading)
                .text_sm()
                .text_color(foreground)
                .font_weight(FontWeight::SEMIBOLD)
                .line_clamp(CARD_HEADING_LINES)
                .text_ellipsis(),
        )
        .when(!card.body.is_empty(), |this| {
            this.child(
                Label::new(card.body)
                    .text_xs()
                    .text_color(muted)
                    .line_clamp(CARD_BODY_LINES)
                    .text_ellipsis(),
            )
        })
        .child(div().my_1().h(px(1.)).w_full().bg(cx.theme().border))
        .children(card.details.into_iter().map(|(label, value)| {
            h_flex()
                .id(label)
                .w_full()
                .gap_2()
                .child(
                    Label::new(label)
                        .flex_none()
                        .w(rems(CARD_LABEL_REMS))
                        .text_xs()
                        .text_color(muted),
                )
                .child(
                    Label::new(value)
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(foreground)
                        .truncate(),
                )
        }))
        .when_some(card.note, |this, note| {
            this.child(
                Label::new(note)
                    .id(AGENT_CARD_NOTE_ID)
                    .text_xs()
                    .text_color(foreground),
            )
        })
        .when_some(card.warning, |this, warning| {
            this.child(
                Label::new(warning)
                    .id(AGENT_CARD_WARNING_ID)
                    .text_xs()
                    .text_color(warn),
            )
        })
}

/// A row's line 1: its status dot ([`AgentRowVm::dot`], from
/// [`agent_dot`](crate::agent_rows_vm::agent_dot), in [`AgentRowVm::shape`]),
/// its name in `name_color`, its program's words when the row draws them
/// ([`AgentRowVm::program`], in its token, the name followed by why while it
/// is warned of), then its marks. It is built once its own width is known,
/// and as it narrows its parts leave in a fixed order ([`first_line`]): the
/// program's name goes, and its warning ("(held)", "(cannot run)") stays
/// alone; the name is cut down to min(its width, 4 rem); the marks go; the
/// name is cut down to 2 rem; the warning goes, and the name stands alone,
/// cut to the row. A part that has gone does not come back while the line
/// narrows, and no part passes the row's edge.
fn row_first_line(row: &AgentRowVm, name_color: Hsla, paint: &Paint, cx: &App) -> impl IntoElement {
    let line = FirstLine::new(row, name_color, paint, cx);
    // Its contents are built after layout, so its height is set: one line.
    container_query(move |size, window, _| line.draw(size.width, window))
        .w_full()
        .h(rems(LINE_REMS))
}

/// The colors one frame of the pane paints with, all from the theme.
struct Paint {
    /// Shared with the state: no copy of the theme per frame.
    native: Option<Rc<NativeTheme>>,
    surface: Hsla,
    foreground: Hsla,
    muted_foreground: Hsla,
    /// A selected row's background and text.
    selected: Hsla,
    selected_foreground: Hsla,
    hover: Hsla,
    /// The selection ring of a marker and the focus ring of a row.
    ring: Hsla,
    /// The line that shows where a dragged agent will land: the Accent
    /// part, which shows on a selected row too.
    line: Hsla,
    /// The agent card's warning: `status-warn`, as the runtime's popover
    /// reads it.
    warn: Hsla,
    radius: Pixels,
}

impl Paint {
    fn new(native: Option<Rc<NativeTheme>>, cx: &App) -> Self {
        let (surface, foreground) = region_paint(native.as_deref(), Region::LeftPane, cx);
        let token = |name: &str| region_token_paint(native.as_deref(), Region::LeftPane, name, cx);
        Self {
            surface,
            foreground,
            muted_foreground: token("muted-foreground"),
            selected: token("accent"),
            selected_foreground: token("accent-foreground"),
            hover: token("muted"),
            ring: token("ring"),
            line: token("primary"),
            warn: token("status-warn"),
            radius: cx.theme().radius,
            native,
        }
    }

    /// `token`'s color read in the pane ([`region_token_paint`]).
    fn token(&self, token: &str, cx: &App) -> Hsla {
        region_token_paint(self.native.as_deref(), Region::LeftPane, token, cx)
    }

    /// The agent color for `hue`; `None` only without a native theme.
    fn accent(&self, hue: f32) -> Option<Hsla> {
        self.native
            .as_ref()
            .map(|native| srgb_to_hsla(agent_accent(native, hue)))
    }

    /// A row's status dot: its fill
    /// ([`agent_dot`](crate::agent_rows_vm::agent_dot)) and its token's color,
    /// read in the pane ([`region_token_paint`]: an idle dot's
    /// `muted-foreground` is the pane's muted text).
    fn dot(&self, row: &AgentRowVm, cx: &App) -> (DotStyle, Hsla) {
        (row.dot, self.token(row.dot.token, cx))
    }
}

/// A failed command: a notification, and the status bar's error message
/// "<title>: <text>".
fn notify_failure(
    chrome: &Entity<ChromeState>,
    title: &'static str,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = text.into();
    chrome.update(cx, |chrome, cx| {
        chrome.set_status(StatusMessage::error(format!("{title}: {text}")), false, cx);
    });
    notify(NotificationType::Error, Some(title), text, window, cx);
}

/// A failure caused by the connection (not connected, the link stopped, the
/// daemon silent): a notification only. The status bar already says what the
/// connection is doing, and an error left there would outlive it.
pub(crate) fn notify_unreachable(
    title: &'static str,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    notify(NotificationType::Error, Some(title), text, window, cx);
}

/// A command's [`LinkError`]: an unreachable daemon is a notification only,
/// anything the daemon answered is a failure with a status.
pub(crate) fn notify_link_error(
    chrome: &Entity<ChromeState>,
    title: &'static str,
    error: &LinkError,
    window: &mut Window,
    cx: &mut App,
) {
    let text = command_error_text(error);
    match error {
        LinkError::NotConnected | LinkError::Stopped => notify_unreachable(title, text, window, cx),
        LinkError::Client(_) => notify_failure(chrome, title, text, window, cx),
    }
}

/// As [`notify_link_error`], with the daemon's sentence on one line of at most
/// `MAX_SHOWN_MESSAGE_CHARS` ([`shown_text`]): for a sentence that may hold a plugin's or a
/// sign-in row's words.
pub(crate) fn notify_link_error_in_one_line(
    chrome: &Entity<ChromeState>,
    title: &'static str,
    error: &LinkError,
    window: &mut Window,
    cx: &mut App,
) {
    let text = shown_text(&command_error_text(error), MAX_SHOWN_MESSAGE_CHARS);
    match error {
        LinkError::NotConnected | LinkError::Stopped => notify_unreachable(title, text, window, cx),
        LinkError::Client(_) => notify_failure(chrome, title, text, window, cx),
    }
}

/// Shows a transient notification whose text is a [`Label`] with id
/// [`NOTICE_ID`] (so it is readable by assistive technology and by tests). A
/// newer one replaces an older one.
fn notify(
    kind: NotificationType,
    title: Option<&'static str>,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = text.into();
    // The title and the kind only: the text can quote a repository, a branch or a plugin's words.
    tracing::debug!(kind = ?kind, title = title.unwrap_or(""), "agents notice");
    window.push_notification(
        Notification::new()
            .id::<AgentsNotice>()
            .with_type(kind)
            .when_some(title, |note, title| note.title(title))
            .content(move |_, _, cx| {
                Label::new(text.clone())
                    .id(NOTICE_ID)
                    .text_sm()
                    .text_color(cx.theme().popover_foreground)
                    .into_any_element()
            }),
        cx,
    );
}
