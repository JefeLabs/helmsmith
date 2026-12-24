//! The chat of an agent's tab, drawn in the center's content area: a header
//! naming the agent, the transcript, the sentences under it, and the
//! composer that sends.
//!
//! The view keeps only GPUI parts; the chats domain ([`ChatsState`]) keeps
//! the transcript, and the view follows its events for its own agent.
//! - The header's status dot is the agents pane's row's for the agent: an
//!   idle or done agent whose program is held or cannot run is blocked. The
//!   view keeps it and follows the agents and the programs status.
//! - A stored row's text state is made by the scroller's row renderer the
//!   first time it lays the row out, into a cache the view shares with it.
//! - A held reply's state is made when it is taken, so it parses while the
//!   turn runs; a tool message gets none. Of those, only a notice of the
//!   daemon's own is a row, its sentence drawn as a label: a warning's or an
//!   error's in the center's text, as the replies are, after a mark in its
//!   tone, any other's muted.
//! - The person's sent text gets its state when the turn begins; when its
//!   stored message takes its place, the same state moves into the cache.
//! - The live reply's state is made with the turn's first text and fed the
//!   rest. When the turn ends it stays drawn in place of the turn's replies
//!   until their states have parsed, or [`SWAP_WAIT`] has passed, so no
//!   frame shows neither; a new turn ends that wait at once.
//! - The composer's box is the view's own, so each open tab keeps its typed
//!   text; it starts with the draft the agent's last tab left, and a text
//!   the person typed that the daemon did not take comes back into it.
//! - The composer's mode dropdown offers Agent always, and the other modes
//!   the daemon's programs status lists for the agent's program, but none of
//!   them for an agent in a Strands Box. A message is sent in the mode it
//!   shows, and the person's messages sent in Ask or Plan are marked.
//! - The composer's model and thinking dropdowns show the agent's own
//!   choice, else the runtime's as "Default (…)", from the lists the
//!   daemon's programs status gives for the agent's program; the thinking
//!   dropdown is left out for a program with no levels. A choice shows from
//!   the click until the daemon answers it, and the header follows the
//!   agent the daemon answers with. Send is off until every choice is
//!   answered, so a message runs on the choice the row shows.

mod cli;
mod composer;
mod header;
mod transcript;

pub use self::cli::{
    cli_mark_id, CHAT_CLI_HINT_ID, CHAT_CLI_ID, CHAT_CLI_IMPORTING_ID, CHAT_CLI_LOCK_ID,
    CHAT_CLI_TOGGLE_CHAT_ID, CHAT_CLI_TOGGLE_CLI_ID, CHAT_CLI_USE_HERE_ID,
};

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::component::text::TextViewState;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Task, TestSupportExt as _, Window,
};
use helmsmith_protocol::agent::{Agent, AgentState, Effort, TurnMode};
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::terminal::TerminalKind;
use helmsmith_theme::regions::Part;

use self::composer::{BottomRow, OnMode, OnPatch};
use self::transcript::{kept_state, new_state, replies_after, row_text, rows, Row, RowParts};
use crate::agent_rows_vm::{agent_dot, state_dot, state_kind};
use crate::agent_tools_vm::{AgentTool, ToolLight};
use crate::chat_vm::{
    effort_menu, given_back, header_detail, mine_markdown, model_menu, offered_modes, placeholder,
    status_sentence, Menu, Transcript,
};
use crate::model::Action;
use crate::programs_vm::ProgramWarning;
use crate::shell_state::agents::{view_reads, AgentsOf};
use crate::shell_state::chats::ChatsOf;
use crate::shell_state::{ChatNotice, ChatsEvent, ShellDispatcher, ShellServices};
use crate::theme_adapter::{
    agent_accent, part_paint, region_paint, region_token_paint, srgb_to_hsla, Region,
};
use crate::view_models::{DotStyle, StateKind};
use crate::views::agent_tools::tool_light_for;
use crate::views::row_programs::{row_programs, ProgramsNow};
use helmsmith_desktop_model::center_tabs::AT_MOST_FOUR;

/// Element id of the chat's root.
pub const CHAT_ID: &str = "chat";
/// Element id of the header.
pub const CHAT_HEADER_ID: &str = "chat-header";
/// Element id of the ring in the agent's hue around its status dot.
pub const CHAT_RING_ID: &str = "chat-ring";
/// Element id of the agent's name.
pub const CHAT_TITLE_ID: &str = "chat-title";
/// Element id of the program and its defaults.
pub const CHAT_DETAIL_ID: &str = "chat-detail";
/// Element id of the header's actions, at its right end.
pub const CHAT_ACTIONS_ID: &str = "chat-actions";
/// Element id of the header's Sidekick button.
pub const CHAT_SIDEKICK_ID: &str = "chat-sidekick";
/// The Sidekick button's text.
pub const SIDEKICK: &str = "Sidekick";
/// Element id of an empty chat's two lines.
pub const CHAT_EMPTY_ID: &str = "chat-empty";
/// Element id of an empty chat's first line.
pub const CHAT_EMPTY_FIRST_ID: &str = "chat-empty-first";
/// Element id of an empty chat's second line.
pub const CHAT_EMPTY_SECOND_ID: &str = "chat-empty-second";
/// Element id of the transcript.
pub const CHAT_LIST_ID: &str = "chat-list";
/// Element id of the person's sent text before its stored message comes.
pub const CHAT_PENDING_ID: &str = "chat-pending";
/// Element id of the live reply.
pub const CHAT_LIVE_ID: &str = "chat-live";
/// Element id of the live reply's `Working…`.
pub const CHAT_WORKING_ID: &str = "chat-working";
/// Element id of the sentence for the agent's state.
pub const CHAT_STATUS_ID: &str = "chat-status";
/// Element id of the chat's notice.
pub const CHAT_NOTICE_LINE_ID: &str = "chat-notice-line";
/// Element id of the composer card.
pub const COMPOSER_ID: &str = "chat-composer";
/// The composer card's key context: Escape there stays the composer's, never the end of a
/// zoom.
pub const COMPOSER_CONTEXT: &str = "ChatComposer";
/// Element id of the frame of the composer's box.
pub const COMPOSER_INPUT_ID: &str = "chat-composer-input";
/// Element id of the send button.
pub const SEND_ID: &str = "chat-send";
/// Element id of the composer's program name.
pub const COMPOSER_PROGRAM_ID: &str = "chat-composer-program";
/// Element id of the composer's mode dropdown.
pub const COMPOSER_MODE_ID: &str = "chat-composer-mode";
/// Element id of the composer's model dropdown.
pub const COMPOSER_MODEL_ID: &str = "chat-composer-model";
/// Element id of the composer's thinking dropdown.
pub const COMPOSER_EFFORT_ID: &str = "chat-composer-effort";

/// Element id of the stored message `seq`'s row.
pub fn message_row_id(seq: u64) -> ElementId {
    ("chat-message", seq).into()
}

/// Element id of the mark under the person's stored message `seq`, sent in
/// Ask or Plan.
pub fn mode_mark_id(seq: u64) -> ElementId {
    ("chat-mode-mark", seq).into()
}

/// Element id of the sentence of the stored notice `seq`.
pub fn notice_text_id(seq: u64) -> ElementId {
    ("chat-notice-text", seq).into()
}

/// Element id of the mark before the sentence of the stored notice `seq`, a
/// warning or an error.
pub fn notice_mark_id(seq: u64) -> ElementId {
    ("chat-notice-mark", seq).into()
}

/// How long at most the live reply stands in for the replies of the turn
/// that ended while their text parses.
const SWAP_WAIT: Duration = Duration::from_secs(1);

/// The stored rows' text states by `seq`, shared with the row renderer.
type States = Rc<RefCell<HashMap<u64, Entity<TextViewState>>>>;

/// Whether `state`'s last text has been parsed: its rendered source is not empty.
pub(crate) fn parsed(state: &Entity<TextViewState>, cx: &App) -> bool {
    !state.read(cx).rendered_text().source().is_empty()
}

/// The chat of one open tab.
pub struct ChatView {
    agent: AgentId,
    services: ShellServices,
    scroller: Entity<MessageScrollerState>,
    /// The rows as the scroller holds them.
    rows: Rc<Vec<Row>>,
    states: States,
    /// How many text states the view and its renderer made.
    made: Rc<Cell<usize>>,
    /// The person's sent text's state, until its stored message comes.
    pending: Option<Entity<TextViewState>>,
    /// The live reply's state.
    live: Option<Entity<TextViewState>>,
    swap: Option<Swap>,
    /// The header's program, with why while it is warned of, and defaults.
    detail: String,
    /// The header's status dot.
    dot: DotStyle,
    /// The modes the agent's turns may run in.
    offered: Vec<TurnMode>,
    /// The composer's model and thinking dropdowns.
    menus: Menus,
    /// The composer's box.
    composer: Entity<TextareaState>,
    /// The app's zone, for a CLI divider's times.
    zone: Rc<dyn helmsmith_desktop_model::times::LocalZone>,
    /// The window it is drawn in: the holder of a CLI is a window.
    window: gpui_kit::AnyWindowHandle,
    /// The agent's CLI, as this view has it.
    cli: cli::ChatCli,
    _subscriptions: Vec<Subscription>,
}

/// The live reply standing in for the replies of the turn that ended.
struct Swap {
    /// The replies' `seq`s.
    replies: Vec<u64>,
    /// Their states' notifications, and the bound on the wait.
    _parses: Vec<Subscription>,
    _bound: Task<()>,
}

/// The colours one frame of the chat paints with: the center's, the muted
/// tier's (the composer's card), the error and warning tones, the agent's
/// hue, its status dot's token, and the person's bubbles (the Your messages
/// parts).
#[derive(Clone, Copy)]
struct Paint {
    surface: Hsla,
    /// The center's text (the Chat text part), which the replies inherit; the
    /// labels drawn in it are given it, as a kit `Label` would paint the
    /// toolkit's own foreground.
    chat_text: Hsla,
    muted: Hsla,
    foreground: Hsla,
    muted_foreground: Hsla,
    error: Hsla,
    warning: Hsla,
    accent: Hsla,
    dot: Hsla,
    bubble: Hsla,
    bubble_text: Hsla,
}

impl Paint {
    fn new(services: &ShellServices, agent: &Agent, dot: DotStyle, cx: &App) -> Self {
        let native = services.appearance.read(cx).native_theme();
        let (surface, chat_text) = region_paint(native, Region::Center, cx);
        let token = |name: &str| region_token_paint(native, Region::Center, name, cx);
        Self {
            surface,
            chat_text,
            muted: token("muted"),
            foreground: token("foreground"),
            muted_foreground: token("muted-foreground"),
            error: token("destructive"),
            warning: token("status-warn"),
            accent: native.map_or(chat_text, |native| {
                srgb_to_hsla(agent_accent(native, agent.color.h))
            }),
            dot: token(dot.token),
            bubble: part_paint(native, Part::MessageBackground, cx),
            bubble_text: part_paint(native, Part::MessageText, cx),
        }
    }
}

/// The agent an event is for.
fn agent_of(event: &ChatsEvent) -> AgentId {
    match event {
        ChatsEvent::TurnBegan { agent }
        | ChatsEvent::Text { agent, .. }
        | ChatsEvent::Taken { agent, .. }
        | ChatsEvent::Claimed { agent, .. }
        | ChatsEvent::TurnEnded { agent, .. }
        | ChatsEvent::GaveBack { agent, .. }
        | ChatsEvent::Dropped { agent } => *agent,
    }
}

/// The header's program and defaults for `agent`, the program named as the
/// agents pane's row names it while it is held or cannot run
/// ([`header_detail`], from [`row_programs`]); empty for an agent the agents
/// domain does not hold.
fn detail_of(services: &ShellServices, agent: AgentId, cx: &App) -> String {
    let agents = services.agents().read(cx);
    let defaults = agents.agent_defaults();
    agents
        .agent(agent)
        .map(|agent| header_detail(agent, defaults, warning_of(services, agent, cx)))
        .unwrap_or_default()
}

/// The header's status dot for `agent`, as the agents pane draws its row's
/// ([`agent_dot`]: blocked while it is idle or done and its program is held
/// or cannot run); the idle dot for an agent the agents domain does not hold
/// (no header is drawn then).
fn dot_of(services: &ShellServices, agent: AgentId, cx: &App) -> DotStyle {
    let Some(agent) = services.agents().read(cx).agent(agent) else {
        return state_dot(StateKind::Idle);
    };
    agent_dot(state_kind(agent.state), warning_of(services, agent, cx))
}

/// Why `agent`'s program is warned of, as the agents pane's row reads it
/// ([`row_programs`]); `None` while it is fine.
fn warning_of(services: &ShellServices, agent: &Agent, cx: &App) -> Option<ProgramWarning> {
    let reads = view_reads(services);
    let now = ProgramsNow::new(
        reads.as_ref().and_then(|reads| reads.programs.get(cx)),
        services.agents().read(cx).agent_defaults(),
        // The limits change only a hold's sentence, never the warning's
        // kind, which is all the chat reads.
        None,
    );
    row_programs(services.meta.read(cx), now, services.connection.read(cx))
        .warning_kind_of(agent.program)
}

/// The slot the header's Sidekick button opens `agent`'s sidekick in, or why
/// it opens none: the rail's Terminal's reason while the agent can have no
/// terminal ([`tool_light_for`]), else the `+` menu's while all its terminal
/// tabs are open. The `+` menu's own rule picks the slot
/// ([`crate::shell_state::TabsState::next_terminal_slot`]).
fn sidekick_slot(services: &ShellServices, agent: &Agent, cx: &App) -> Result<u8, &'static str> {
    if let ToolLight::Muted(why) = tool_light_for(AgentTool::Terminal, agent, services, cx) {
        return Err(why);
    }
    services
        .tabs
        .read(cx)
        .next_terminal_slot(agent.id)
        .ok_or(AT_MOST_FOUR)
}

/// The composer's model and thinking dropdowns; `None` is one left out.
#[derive(Default, PartialEq)]
struct Menus {
    model: Option<Menu<String>>,
    effort: Option<Menu<Effort>>,
}

/// The model and thinking dropdowns of `agent`'s composer ([`model_menu`],
/// [`effort_menu`]), on the agent with its choices not yet answered laid
/// over it, under the daemon's programs status and the runtime's defaults;
/// none for an agent the agents domain does not hold.
fn menus_of(services: &ShellServices, agent: AgentId, cx: &App) -> Menus {
    let Some(held) = services.agents().read(cx).agent(agent) else {
        return Menus::default();
    };
    let shown = services.chats().read(cx).shown_agent(held);
    let programs = view_reads(services).and_then(|reads| reads.programs.get(cx));
    let status = programs.and_then(|programs| {
        programs
            .programs
            .iter()
            .find(|status| status.program == held.program)
    });
    let defaults = services.agents().read(cx).agent_defaults();
    Menus {
        model: model_menu(&shown, status, defaults),
        effort: effort_menu(&shown, status, defaults),
    }
}

/// The modes `agent`'s turns may run in, by the daemon's programs status
/// ([`offered_modes`]); Agent alone for an agent the agents domain does not
/// hold.
fn offered_of(services: &ShellServices, agent: AgentId, cx: &App) -> Vec<TurnMode> {
    let programs = view_reads(services).and_then(|reads| reads.programs.get(cx));
    services.agents().read(cx).agent(agent).map_or_else(
        || vec![TurnMode::Agent],
        |agent| offered_modes(agent, programs),
    )
}

/// The sentence under the chat for an agent in `state`, but not the working
/// one while the chat's own turn runs (`own_turn`): its reply is drawn
/// above.
fn status_line(state: AgentState, own_turn: bool) -> Option<&'static str> {
    if own_turn && matches!(state, AgentState::Working | AgentState::Quiet) {
        return None;
    }
    status_sentence(state)
}

impl ChatView {
    /// The programs status changed: the header, its dot, the
    /// modes and the dropdowns are read again, and the chat is told when
    /// any of them changed.
    fn status_changed(&mut self, cx: &mut Context<Self>) {
        let detail = detail_of(&self.services, self.agent, cx);
        let dot = dot_of(&self.services, self.agent, cx);
        let offered = offered_of(&self.services, self.agent, cx);
        let menus = menus_of(&self.services, self.agent, cx);
        if detail != self.detail
            || dot != self.dot
            || offered != self.offered
            || menus != self.menus
        {
            self.detail = detail;
            self.dot = dot;
            self.offered = offered;
            self.menus = menus;
            cx.notify();
        }
    }

    /// The chat of `agent`'s tab. Its session in the chats domain may not
    /// exist yet: it is drawn empty until it does. Its box starts with the
    /// draft the agent's last tab left.
    pub fn new(
        agent: AgentId,
        services: ShellServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = services.agents().read(cx).agent(agent).map(placeholder);
        let draft = services
            .chats()
            .update(cx, |chats, _| chats.take_draft(agent));
        let composer = composer::new_box(name.unwrap_or_default(), draft, window, cx);
        let mut subscriptions = vec![
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if composer::sends(event) {
                        this.send(window, cx);
                    } else if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &services.chats(),
                window,
                |this, _, event: &ChatsEvent, window, cx| {
                    if agent_of(event) == this.agent {
                        this.take_event(event, window, cx);
                    }
                },
            ),
            cx.observe(&services.chats(), |this, _, cx| {
                this.sync_rows(cx);
                this.menus = menus_of(&this.services, this.agent, cx);
                cx.notify();
            }),
            // An ended CLI is let go, and the holder's tab attaches again.
            cx.observe_in(&services.agents(), window, |this, _, window, cx| {
                this.follow_cli(window, cx);
            }),
            cx.observe(&services.agents(), |this, _, cx| {
                this.detail = detail_of(&this.services, this.agent, cx);
                this.dot = dot_of(&this.services, this.agent, cx);
                this.offered = offered_of(&this.services, this.agent, cx);
                this.menus = menus_of(&this.services, this.agent, cx);
                cx.notify();
            }),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            // Send is off while the app is not connected.
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            // The header's dot is drawn in the shown runtime's shape.
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            // The Sidekick button is off while all the agent's terminal tabs are open.
            cx.observe(&services.tabs, |_, _, cx| cx.notify()),
        ];
        // The agent defaults (the agents domain's, above) change the header
        // and the dropdowns' first items; the programs status the chat is
        // given, the header's dot (a hold blocks an idle or done agent), its
        // detail's words (a held program reads so in any state) and the
        // modes, models and thinking levels offered.
        if let Some(reads) = view_reads(&services) {
            subscriptions.push(reads.programs.observe(cx, Self::status_changed));
            // A flow run's step agent has no terminal: the Sidekick button reads its intent.
            subscriptions.push(reads.intents.observe(cx, |_, cx| cx.notify()));
        }
        let rows = rows(services.chats().read(cx).transcript(agent), &[]);
        let count = rows.len();
        let scroller = cx.new(|cx| MessageScrollerState::new(count, cx));
        let detail = detail_of(&services, agent, cx);
        let dot = dot_of(&services, agent, cx);
        let offered = offered_of(&services, agent, cx);
        let menus = menus_of(&services, agent, cx);
        let services_zone = services.connection.read(cx).zone();
        let mut this = Self {
            agent,
            services,
            scroller,
            rows: Rc::new(rows),
            states: Rc::default(),
            made: Rc::default(),
            pending: None,
            live: None,
            swap: None,
            detail,
            dot,
            offered,
            menus,
            composer,
            zone: Rc::from(services_zone),
            window: window.window_handle(),
            cli: cli::ChatCli::default(),
            _subscriptions: subscriptions,
        };
        // The holder's tab, made again after the person came back to it, attaches.
        this.follow_cli(window, cx);
        this
    }

    /// The composer's box.
    pub fn composer(&self) -> &Entity<TextareaState> {
        &self.composer
    }

    /// Sends what the box holds, as typed, in the mode the composer shows,
    /// and empties the box when the chats domain sent it.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        let agent = self.agent;
        let Some(mode) = self
            .services
            .agents()
            .read(cx)
            .agent(agent)
            .map(|held| self.mode(held, cx))
        else {
            return;
        };
        let sent = self
            .services
            .chats()
            .update(cx, |chats, cx| chats.send_as(agent, text, mode, cx));
        if sent {
            self.composer
                .update(cx, |state, cx| state.set_value("", window, cx));
            cx.notify();
        }
    }

    /// The mode the composer shows for `agent`, this view's: the person's
    /// choice among the modes offered, else the one it opens on. What it
    /// shows is what it sends.
    fn mode(&self, agent: &Agent, cx: &App) -> TurnMode {
        self.services.chats().read(cx).mode(agent, &self.offered)
    }

    /// What choosing a mode does: it becomes the person's choice.
    fn on_mode(&self) -> OnMode {
        let (chats, agent) = (self.services.chats().downgrade(), self.agent);
        Rc::new(move |mode, _, cx| {
            let _ = chats.update(cx, |chats, cx| chats.set_mode(agent, mode, cx));
        })
    }

    /// What choosing a model or a thinking level does: the chats domain sends
    /// it, and the agent the daemon answers with goes to the agents domain.
    fn on_patch(&self) -> OnPatch {
        let (services, agent) = (self.services.clone(), self.agent);
        Rc::new(move |patch, _, cx| {
            let answered_to = services.clone();
            services.chats().update(cx, |chats, cx| {
                chats.choose(
                    agent,
                    patch,
                    move |answered, cx| {
                        ShellDispatcher::dispatch(
                            &answered_to,
                            Action::AgentAnswered(answered),
                            cx,
                        );
                    },
                    cx,
                );
            });
        })
    }

    /// The Sidekick button's press: a sidekick opens for the agent as the `+`
    /// menu opens one, in the slot free now, and is shown; nothing while the
    /// button is off.
    fn open_sidekick(&mut self, cx: &mut Context<Self>) {
        let agent = self.agent;
        let Some(held) = self.services.agents().read(cx).agent(agent) else {
            return;
        };
        let slot = match sidekick_slot(&self.services, held, cx) {
            Ok(slot) => slot,
            Err(why) => {
                tracing::debug!(%agent, why, "no sidekick opens");
                return;
            }
        };
        let kind = TerminalKind::Sidekick;
        ShellDispatcher::dispatch(
            &self.services,
            Action::OpenTerminal { agent, slot, kind },
            cx,
        );
    }

    /// Whether Send is on now: the chats domain would send the box's text.
    fn can_send(&self, cx: &App) -> bool {
        let text = self.composer.read(cx).value();
        self.services
            .chats()
            .read(cx)
            .may_send(self.agent, &text, cx)
    }

    /// The header's dot as last stored by the view's observers: what the
    /// next frame draws.
    pub fn header_dot(&self) -> DotStyle {
        self.dot
    }

    /// The live reply's state: from the turn's first text until the turn's
    /// replies have parsed.
    pub fn live_state(&self) -> Option<&Entity<TextViewState>> {
        self.live.as_ref()
    }

    /// The person's sent text's state, until its stored message comes.
    pub fn pending_state(&self) -> Option<&Entity<TextViewState>> {
        self.pending.as_ref()
    }

    /// The stored message `seq`'s state, once its row was laid out (or, for
    /// a reply, taken while held).
    pub fn message_state(&self, seq: u64) -> Option<Entity<TextViewState>> {
        self.states.borrow().get(&seq).cloned()
    }

    /// How many text states the chat made.
    pub fn text_states_made(&self) -> usize {
        self.made.get()
    }

    fn take_event(&mut self, event: &ChatsEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ChatsEvent::TurnBegan { .. } => self.turn_began(cx),
            ChatsEvent::Text { text, .. } => match &self.live {
                Some(live) => live.update(cx, |live, cx| live.push_str(text, cx)),
                None => self.live = Some(new_state(text, &self.made, cx)),
            },
            ChatsEvent::Taken { seqs, .. } => self.take_held(seqs, cx),
            ChatsEvent::Claimed { seq, .. } => {
                if let Some(pending) = self.pending.take() {
                    self.states.borrow_mut().insert(*seq, pending);
                }
            }
            ChatsEvent::TurnEnded { after, .. } => self.turn_ended(*after, cx),
            ChatsEvent::GaveBack { text, .. } => {
                self.pending = None;
                self.live = None;
                self.give_back(text, window, cx);
            }
            ChatsEvent::Dropped { .. } => {
                self.pending = None;
                self.live = None;
            }
        }
    }

    /// A sent text the daemon did not take: into an empty box as it is, with
    /// the caret after it, else on a new line after what the box holds, with
    /// the person's selection kept. What the box held stays its start, so the
    /// kept offsets still point where they did. The caret moves without
    /// taking focus.
    fn give_back(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |state, cx| {
            let held = state.value();
            let (range, reversed) = (state.selected_range(), state.is_selection_reversed());
            let value = given_back(&held, text);
            let end = value.len();
            state.set_value(value, window, cx);
            if held.is_empty() {
                state.set_selected_range(end..end, cx);
            } else {
                state.set_selected_range_with_direction(range, reversed, cx);
            }
        });
        cx.notify();
    }

    /// A send began: a swap still waiting ends, and the sent text gets its
    /// state.
    fn turn_began(&mut self, cx: &mut Context<Self>) {
        self.swap = None;
        self.live = None;
        let text = self
            .services
            .chats()
            .read(cx)
            .transcript(self.agent)
            .and_then(|transcript| transcript.pending_text())
            .map(mine_markdown);
        self.pending = text.map(|text| new_state(&text, &self.made, cx));
        self.sync_rows(cx);
    }

    /// Makes the state of each held reply among `seqs` that has none.
    fn take_held(&self, seqs: &[u64], cx: &mut Context<Self>) {
        let held = self
            .services
            .chats()
            .read(cx)
            .transcript(self.agent)
            .map(Transcript::held)
            .unwrap_or_default();
        for seq in seqs.iter().filter(|seq| held.contains(seq)) {
            self.reply_state(*seq, cx);
        }
    }

    /// The stored reply `seq`'s state, made now when it has none.
    fn reply_state(&self, seq: u64, cx: &mut Context<Self>) -> Option<Entity<TextViewState>> {
        let chats = &self.services.chats();
        let text = |cx: &App| row_text(chats.read(cx).transcript(self.agent), seq, false);
        kept_state(&self.states, &self.made, seq, text, cx)
    }

    /// The turn ended: its replies are the stored ones after `after`. The
    /// live reply stands in for them until each has parsed, or for
    /// [`SWAP_WAIT`].
    fn turn_ended(&mut self, after: u64, cx: &mut Context<Self>) {
        self.pending = None;
        self.swap = None;
        let replies = replies_after(self.services.chats().read(cx).transcript(self.agent), after);
        let mut waiting = Vec::new();
        for seq in &replies {
            let state = self.reply_state(*seq, cx);
            waiting.extend(state.filter(|state| !parsed(state, cx)));
        }
        if self.live.is_none() || waiting.is_empty() {
            self.live = None;
            self.sync_rows(cx);
            return;
        }
        let parses = waiting
            .iter()
            .map(|state| cx.observe(state, |this, _, cx| this.swap_may_end(cx)))
            .collect();
        let bound = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SWAP_WAIT).await;
            let _ = this.update(cx, |this, cx| this.end_swap(cx));
        });
        self.swap = Some(Swap {
            replies,
            _parses: parses,
            _bound: bound,
        });
        self.sync_rows(cx);
    }

    /// Ends the swap once every reply it stands in for has parsed.
    fn swap_may_end(&mut self, cx: &mut Context<Self>) {
        let Some(swap) = &self.swap else {
            return;
        };
        let states = self.states.borrow();
        let all = swap
            .replies
            .iter()
            .all(|seq| states.get(seq).is_none_or(|state| parsed(state, cx)));
        drop(states);
        if all {
            self.end_swap(cx);
        }
    }

    /// The live reply gives way to the turn's replies.
    fn end_swap(&mut self, cx: &mut Context<Self>) {
        if self.swap.take().is_some() {
            self.live = None;
            self.sync_rows(cx);
            cx.notify();
        }
    }

    /// Lays the rows out again in the scroller when they changed, from the
    /// first that did.
    fn sync_rows(&mut self, cx: &mut Context<Self>) {
        let standing_in = self.swap.as_ref().map_or(&[][..], |swap| &swap.replies);
        let rows = rows(
            self.services.chats().read(cx).transcript(self.agent),
            standing_in,
        );
        if *self.rows == rows {
            return;
        }
        let same = self
            .rows
            .iter()
            .zip(&rows)
            .take_while(|(old, new)| old == new)
            .count();
        let (old, new) = (self.rows.len(), rows.len());
        self.scroller.update(cx, |scroller, cx| {
            scroller.splice(same..old, new - same, cx);
        });
        self.rows = Rc::new(rows);
    }

    /// The rows under the header: the transcript, an empty chat's lines once
    /// a read showed it empty, or room for them before that.
    fn body(&self, agent: &Agent, ready: bool, paint: &Paint) -> AnyElement {
        if !self.rows.is_empty() {
            let parts = RowParts {
                rows: self.rows.clone(),
                states: self.states.clone(),
                made: self.made.clone(),
                pending: self.pending.clone(),
                live: self.live.clone(),
                chats: self.services.chats().downgrade(),
                agent: self.agent,
                chat_text: paint.chat_text,
                muted: paint.muted,
                muted_foreground: paint.muted_foreground,
                bubble: paint.bubble,
                bubble_text: paint.bubble_text,
                warning: paint.warning,
                error: paint.error,
                zone: self.zone.clone(),
            };
            transcript::list(&self.scroller, parts, paint.surface).into_any_element()
        } else if ready {
            transcript::empty(agent, paint.chat_text, paint.muted_foreground).into_any_element()
        } else {
            div().flex_1().min_h_0().into_any_element()
        }
    }
}

impl Render for ChatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let agents = self.services.agents().read(cx);
        let Some(agent) = agents.agent(self.agent) else {
            return div().id(CHAT_ID).into_any_element();
        };
        let paint = Paint::new(&self.services, agent, self.dot, cx);
        let chats = self.services.chats().read(cx);
        let ready = chats.ready(self.agent);
        let own_turn = chats
            .transcript(self.agent)
            .and_then(|transcript| transcript.live_text())
            .is_some();
        let status = status_line(agent.state, own_turn);
        let notice = chats.notice(self.agent).map(ChatNotice::text);
        let row = BottomRow {
            program: agent.program.name(),
            mode: self.mode(agent, cx),
            modes: self.offered.clone(),
            model: self.menus.model.clone(),
            effort: self.menus.effort.clone(),
        };
        let agent = agent.clone();
        let toggle_vm = self.cli_toggle(&agent, cx);
        let toggle = self.cli_toggle_element(&toggle_vm, cx);
        let header = header::header(
            &agent,
            &self.detail,
            self.dot,
            self.services.meta.read(cx).shown_shape(),
            &paint,
            header::Actions {
                sidekick: sidekick_slot(&self.services, &agent, cx),
                on_sidekick: cx.listener(|this, _: &ClickEvent, _, cx| this.open_sidekick(cx)),
                cli_toggle: toggle,
            },
        );
        // The holder draws its CLI in place of the transcript and the composer.
        if let Some(cli) = self.cli_body(&paint) {
            return v_flex()
                .id(CHAT_ID)
                .test_support()
                .size_full()
                .min_h_0()
                .child(header)
                .child(cli)
                .into_any_element();
        }
        let locked = agent
            .in_cli
            .is_some()
            .then(|| self.cli_lock(&agent, cx, &paint));
        let agent = &agent;
        v_flex()
            .id(CHAT_ID)
            .test_support()
            .size_full()
            .min_h_0()
            .child(header)
            .child(self.body(agent, ready, &paint))
            .child(
                v_flex()
                    .flex_none()
                    .w_full()
                    .px_4()
                    .pb_2()
                    .gap_1()
                    .text_xs()
                    .when_some(status, |this, status| {
                        this.child(
                            Label::new(status)
                                .id(CHAT_STATUS_ID)
                                .text_color(paint.muted_foreground),
                        )
                    })
                    .when_some(notice, |this, notice| {
                        this.child(
                            Label::new(notice)
                                .id(CHAT_NOTICE_LINE_ID)
                                .text_color(paint.error),
                        )
                    }),
            )
            .map(|this| match locked {
                // In CLI elsewhere: the lock line in the composer's place.
                Some(locked) => this.child(locked),
                None => this.child(composer::card(
                    &self.composer,
                    row,
                    self.can_send(cx),
                    composer::CardPaint {
                        surface: paint.muted,
                        foreground: paint.foreground,
                        muted_foreground: paint.muted_foreground,
                        accent: paint.accent,
                    },
                    cx.listener(|this, _: &ClickEvent, window, cx| this.send(window, cx)),
                    self.on_mode(),
                    self.on_patch(),
                )),
            })
            .into_any_element()
    }
}
