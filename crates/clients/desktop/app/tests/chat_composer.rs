//! The chat's composer (the chat view's card under the transcript) on a
//! headless shell, with [`FakeChat`] standing in for the daemon's chat: Enter
//! sends and empties the box, Shift+Enter breaks the line, the send button
//! follows the chat and the agent, a text the daemon did not take comes back,
//! typed text outlives its tab, the mode dropdown offers the agent's modes
//! and sends the one it shows, and the model and thinking dropdowns send a
//! choice, one at a time for each agent, and follow its answer, with Send off
//! until it is answered. Tabs open as `tests/chat_ui.rs` opens them, on a
//! recording host with a fake connection seam, on a model seeded connected.
//! No daemon, no real window.
//!
//! The kit's `Textarea` takes no element id of its own, so the composer's
//! frame carries [`COMPOSER_INPUT_ID`] and the box is the one multi-line text
//! field inside it.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use chrono::Utc;
use common::chat::{message, turn_in_progress, FakeChat, TURN_IN_PROGRESS};
use common::page::choose_in_menu;
use common::panes::chat;
use common::programs::{programs_with_models, programs_with_modes};
use common::steps::{click, disabled, drawn, frame, label_of, name_of, type_into, with_window};
use common::ui::{agent, fake_connection, open_shell_options};
use futures::channel::oneshot;
use gpui_kit::base::Root;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::test::{ElementSnapshot, TestWindowExt as _};
use gpui_kit::{
    div, px, size, AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _,
    Pixels, Point, Render, Role, Styled as _, Subscription, TestAppContext, Window, WindowBounds,
    WindowHandle, WindowOptions,
};
use helmsmith_center_host::{CenterTabHost, RecordingHost};
use helmsmith_client::{ClientError, ReplyChunk};
use helmsmith_desktop_app::accessors::ChatsOf;
use helmsmith_desktop_app::app::chat_vm::{status_sentence, LOST, STILL_WORKING};
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection, ShellModel};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::tabs::SharedHost;
use helmsmith_desktop_app::app::views::chat::{
    CHAT_DETAIL_ID, CHAT_NOTICE_LINE_ID, CHAT_STATUS_ID, COMPOSER_EFFORT_ID, COMPOSER_INPUT_ID,
    COMPOSER_MODEL_ID, COMPOSER_MODE_ID, COMPOSER_PROGRAM_ID, SEND_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{
    Agent, AgentPatch, AgentProgram, AgentState, Effort, Role as MessageRole, TurnMode,
    INVALID_MODEL, MODE_UNAVAILABLE,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::{AgentDefaults, ProgramDefaults};
use helmsmith_protocol::sandbox::{AgentSandbox, SandboxKind};

/// A shell with the fake chat.
struct Chat {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    fake: Rc<FakeChat>,
}

/// Opens the shell on a model seeded connected with `agents`, and draws a
/// frame.
fn open(cx: &mut TestAppContext, agents: &[Agent], fake: Rc<FakeChat>) -> Chat {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: agents.to_vec(),
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let host = SharedHost::new(RecordingHost::default());
    let options = ShellOptions {
        model,
        tab_host: Some(Box::new(move |_: &mut gpui_kit::App| {
            Box::new(host) as Box<dyn CenterTabHost>
        })),
        connection_info: Some(fake_connection()),
        chat_commands: Some(fake.clone()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);
    Chat {
        window,
        shell,
        fake,
    }
}

/// A shell with `earth`'s tab open on an empty transcript, read.
fn reading(cx: &mut TestAppContext, earth: &Agent) -> Chat {
    let h = open(cx, std::slice::from_ref(earth), FakeChat::new());
    h.open_tab(cx, earth.id);
    h
}

impl Chat {
    fn act(&self, cx: &mut TestAppContext, action: Action) {
        let state = self.shell.read_with(cx, |shell, _| shell.state().clone());
        state.update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, self.window);
    }

    fn open_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.act(cx, Action::OpenTab(id));
    }

    fn close_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.act(cx, Action::CloseTab(CenterTab::Chat(id)));
    }

    /// `agent` in `state`, as the daemon tells it.
    fn set_state(&self, cx: &mut TestAppContext, agent: &Agent, state: AgentState, seq: u64) {
        let mut updated = agent.clone();
        updated.state = state;
        self.act(
            cx,
            Action::Event(Event {
                seq,
                at: Utc::now(),
                kind: EventKind::AgentUpdated(updated),
            }),
        );
    }

    /// Sends `text` through the chats domain, as the composer would, and
    /// draws a frame.
    fn send(&self, cx: &mut TestAppContext, agent: AgentId, text: &str) -> bool {
        let chats = self
            .shell
            .read_with(cx, |shell, _| shell.services().chats().clone());
        let sent = chats.update(cx, |chats, cx| chats.send(agent, text.to_owned(), cx));
        frame(cx, self.window);
        sent
    }

    fn sent(&self) -> Vec<(AgentId, String)> {
        self.fake.sent()
    }

    /// The daemon's programs status, as the link hands it over: Claude Code
    /// lists every mode, agy Agent alone.
    fn load_programs(&self, cx: &mut TestAppContext) {
        self.act(cx, Action::ProgramsLoaded(programs_with_modes()));
    }

    /// The daemon's programs status with Claude Code's models and thinking
    /// levels, and the runtime's defaults: Claude Code on `opus`, with no
    /// thinking level.
    fn load_models(&self, cx: &mut TestAppContext) {
        self.act(cx, Action::ProgramsLoaded(programs_with_models()));
        let mut defaults = AgentDefaults::default();
        defaults.programs.claude_code = ProgramDefaults {
            model: Some("opus".to_owned()),
            effort: None,
        };
        self.act(cx, Action::AgentDefaultsLoaded(defaults));
    }

    /// Chooses `item` in the dropdown `id`.
    fn pick(&self, cx: &mut TestAppContext, id: &'static str, item: &str) {
        click(cx, self.window, id);
        choose_in_menu(cx, self.window, item);
    }

    /// What the row's model dropdown and the header's detail say.
    fn model_and_header(&self, cx: &mut TestAppContext) -> (Option<String>, Option<String>) {
        (
            label_of(cx, self.window, COMPOSER_MODEL_ID),
            label_of(cx, self.window, CHAT_DETAIL_ID),
        )
    }

    /// Gives `agent`'s box the focus as the kit does, without a click that
    /// would place the caret.
    fn focus_box(&self, cx: &mut TestAppContext, agent: AgentId) {
        let composer = self
            .shell
            .read_with(cx, |shell, cx| {
                let center = shell.center_panel().read(cx);
                chat(center, agent, cx).map(|chat| chat.read(cx).composer().clone())
            })
            .unwrap_or_else(|| panic!("the open tab has no chat view"));
        with_window(cx, self.window, |window, cx| {
            composer.update(cx, |state, cx| state.focus(window, cx));
        });
        frame(cx, self.window);
    }
}

/// Presses `key` in the window, then lets what it started run.
fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Types `text` where the focus is, after what is there.
fn input(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    with_window(cx, window, |window, cx| window.input(text, cx));
    frame(cx, window);
}

/// The composer's box as drawn: the one multi-line text field in its frame.
fn field(cx: &mut TestAppContext, window: WindowHandle<Root>) -> ElementSnapshot {
    with_window(cx, window, |window, _| {
        let mut fields = window
            .within(COMPOSER_INPUT_ID)
            .find_all_by_role(Role::MultilineTextInput);
        assert_eq!(fields.len(), 1, "the composer has one text field");
        fields
            .pop()
            .unwrap_or_else(|| panic!("the composer has no text field"))
    })
}

/// What the composer's box holds.
fn box_text(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    field(cx, window).value().unwrap_or_default().to_owned()
}

/// The box's height on screen.
fn box_height(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Pixels {
    field(cx, window).bounds().size.height
}

/// Types `text` into the composer's box and checks it reads back.
fn type_text(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    type_into(cx, window, COMPOSER_INPUT_ID, text);
    assert_eq!(box_text(cx, window), text, "the box holds what was typed");
}

fn sent(agent: AgentId, text: &str) -> Vec<(AgentId, String)> {
    vec![(agent, text.to_owned())]
}

/// Whether a menu is open.
fn menu_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    with_window(cx, window, |window, _| {
        window.try_find("popup-menu").is_some()
    })
}

/// The open menu's items, top to bottom: each one's name and what it says it
/// does.
fn menu_items(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, String)> {
    with_window(cx, window, |window, _| {
        window
            .within("popup-menu")
            .find_all_by_role(Role::Group)
            .into_iter()
            .map(|item| {
                (
                    item.label().unwrap_or_default().to_owned(),
                    item.description().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    })
}

fn item(label: &str, meaning: &str) -> (String, String) {
    (label.to_owned(), meaning.to_owned())
}

/// Whether each of the open menu's items is checked, top to bottom.
fn menu_checks(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<Option<bool>> {
    with_window(cx, window, |window, _| {
        window
            .within("popup-menu")
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .map(|item| item.checked())
            .collect()
    })
}

/// The mode the composer shows, and whether it is the only one offered.
fn mode_shown(cx: &mut TestAppContext, window: WindowHandle<Root>) -> (Option<String>, bool) {
    (
        label_of(cx, window, COMPOSER_MODE_ID),
        disabled(cx, window, COMPOSER_MODE_ID),
    )
}

/// A choice of the model `id`; `None` is the runtime's.
fn model(id: Option<&str>) -> AgentPatch {
    AgentPatch {
        model: Some(id.map(str::to_owned)),
        effort: None,
    }
}

/// A choice of the thinking level `effort`.
fn thinking(effort: Effort) -> AgentPatch {
    AgentPatch {
        model: None,
        effort: Some(Some(effort)),
    }
}

/// Sends a late choice's answer, and draws a frame.
fn release(cx: &mut TestAppContext, window: WindowHandle<Root>, answer: oneshot::Sender<()>) {
    assert!(answer.send(()).is_ok(), "the choice no longer waits");
    frame(cx, window);
}

/// Both texts as `Some`, for comparing with what is drawn.
fn both(first: &str, second: &str) -> (Option<String>, Option<String>) {
    (Some(first.to_owned()), Some(second.to_owned()))
}

/// What the daemon answers a model it does not take, with its own sentence.
fn invalid_model() -> LinkError {
    LinkError::Client(ClientError::Api {
        status: 400,
        code: "invalid_model".to_owned(),
        message: INVALID_MODEL.to_owned(),
    })
}

/// What the daemon answers a message in a mode its agent's sandbox cannot
/// run, with the daemon's own sentence.
fn mode_unavailable() -> LinkError {
    LinkError::Client(ClientError::Api {
        status: 409,
        code: "mode_unavailable".to_owned(),
        message: MODE_UNAVAILABLE.to_owned(),
    })
}

#[gpui_kit::test]
fn the_composer_says_message_name(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    assert_eq!(field(cx, h.window).placeholder(), Some("Message Earth"));
}

#[gpui_kit::test]
fn the_composer_names_the_agent_s_program(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    assert_eq!(
        label_of(cx, h.window, COMPOSER_PROGRAM_ID).as_deref(),
        Some("Claude Code")
    );
}

#[gpui_kit::test]
fn enter_sends_and_empties_the_box(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(box_text(cx, h.window), "");
}

#[gpui_kit::test]
fn shift_enter_makes_a_new_line_and_sends_nothing(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "a");
    press(cx, h.window, "shift-enter");
    input(cx, h.window, "b");
    assert_eq!(box_text(cx, h.window), "a\nb");
    assert_eq!(h.sent(), Vec::new());
}

#[gpui_kit::test]
fn cmd_enter_sends(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    press(cx, h.window, "secondary-enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(box_text(cx, h.window), "");
}

#[gpui_kit::test]
fn enter_on_an_empty_or_blank_box_sends_nothing(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), Vec::new(), "an empty box");
    assert_eq!(box_text(cx, h.window), "");

    type_text(cx, h.window, "   ");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), Vec::new(), "a blank box");
    assert_eq!(box_text(cx, h.window), "   ", "the box keeps what it holds");
}

#[gpui_kit::test]
fn enter_twice_quickly_sends_once(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    let _another = h.fake.reply();
    type_text(cx, h.window, "hello");
    with_window(cx, h.window, |window, cx| {
        window.press("enter", cx);
        window.press("enter", cx);
    });
    frame(cx, h.window);
    assert_eq!(h.sent(), sent(earth.id, "hello"));
}

#[gpui_kit::test]
fn the_send_button_sends_and_is_named_send_enter(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    assert_eq!(
        name_of(cx, h.window, SEND_ID).as_deref(),
        Some("Send (Enter)")
    );
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    click(cx, h.window, SEND_ID);
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(box_text(cx, h.window), "");
}

#[gpui_kit::test]
fn sending_is_off_while_a_reply_streams_and_while_the_agent_works(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"), "the first message is sent");
    type_text(cx, h.window, "more");
    assert!(disabled(cx, h.window, SEND_ID), "while the reply streams");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"), "Enter while it streams");
    assert_eq!(box_text(cx, h.window), "more");

    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, MessageRole::User, "hello"),
            message(earth.id, 2, MessageRole::Assistant, "Hi"),
        ],
    );
    let finished = reply.unbounded_send(Ok(ReplyChunk::Finish));
    assert!(finished.is_ok(), "the reply's stream is still read");
    frame(cx, h.window);
    assert!(!disabled(cx, h.window, SEND_ID), "once the turn ended");

    h.set_state(cx, &earth, AgentState::Working, 2);
    assert!(disabled(cx, h.window, SEND_ID), "while the agent works");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"), "Enter while it works");

    // Before the first read answers.
    let mercury = agent("Mercury");
    let fake = FakeChat::new();
    fake.pause_reads();
    let h = open(cx, std::slice::from_ref(&mercury), fake);
    h.open_tab(cx, mercury.id);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    assert!(disabled(cx, h.window, SEND_ID), "before the first read");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), Vec::new(), "Enter before the first read");
    h.fake.release_reads();
    frame(cx, h.window);
    assert!(!disabled(cx, h.window, SEND_ID), "once the read answered");
}

#[gpui_kit::test]
fn a_dead_agent_s_box_sends(cx: &mut TestAppContext) {
    let mut earth = agent("Earth");
    earth.state = AgentState::Dead;
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    assert!(
        !disabled(cx, h.window, SEND_ID),
        "a dead agent takes a message"
    );
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
}

#[gpui_kit::test]
fn send_is_off_while_the_app_is_not_connected(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    assert!(!disabled(cx, h.window, SEND_ID), "on while connected");
    // A lost link is the model's `Reconnecting`.
    h.act(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert!(disabled(cx, h.window, SEND_ID), "off once the link is lost");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), Vec::new(), "Enter while the link is lost");
    assert_eq!(box_text(cx, h.window), "hello", "the box keeps its text");
}

#[gpui_kit::test]
fn a_refused_message_comes_back_to_an_empty_box_and_the_chat_says_why(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let answer = h.fake.later();
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    // Another client's turn began meanwhile: the agent is seen working.
    h.set_state(cx, &earth, AgentState::Working, 2);
    let refused = answer.send(Err(turn_in_progress()));
    assert!(refused.is_ok(), "the send still waits for its answer");
    frame(cx, h.window);
    assert_eq!(box_text(cx, h.window), "hello");
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(STILL_WORKING)
    );
    input(cx, h.window, "!");
    assert_eq!(
        box_text(cx, h.window),
        "hello!",
        "typing goes on after the text that came back"
    );
}

#[gpui_kit::test]
fn a_refused_message_is_added_to_new_typing(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let answer = h.fake.later();
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(box_text(cx, h.window), "", "the sent text left the box");

    type_text(cx, h.window, "new");
    let refused = answer.send(Err(turn_in_progress()));
    assert!(refused.is_ok(), "the send still waits for its answer");
    frame(cx, h.window);
    assert_eq!(box_text(cx, h.window), "new\nhello");
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(TURN_IN_PROGRESS),
        "no turn was seen: the daemon's sentence"
    );
    input(cx, h.window, "!");
    assert_eq!(
        box_text(cx, h.window),
        "new!\nhello",
        "typing goes on where it was"
    );
}

#[gpui_kit::test]
fn the_refusals_sentence_goes_once_a_turn_is_seen_working_and_then_not(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.fake.refuse(turn_in_progress());
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    h.set_state(cx, &earth, AgentState::Working, 2);
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(TURN_IN_PROGRESS),
        "while it works"
    );
    h.set_state(cx, &earth, AgentState::Idle, 3);
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID),
        None,
        "the turn ended"
    );
    assert_eq!(box_text(cx, h.window), "hello", "the draft is kept");
}

#[gpui_kit::test]
fn each_tab_keeps_its_own_draft(cx: &mut TestAppContext) {
    let (earth, mercury) = (agent("Earth"), agent("Mercury"));
    let h = open(cx, &[earth.clone(), mercury.clone()], FakeChat::new());
    h.open_tab(cx, earth.id);
    type_text(cx, h.window, "to Earth");
    h.open_tab(cx, mercury.id);
    assert_eq!(box_text(cx, h.window), "", "Mercury's box starts empty");
    type_text(cx, h.window, "to Mercury");

    h.open_tab(cx, earth.id);
    assert_eq!(box_text(cx, h.window), "to Earth");
    h.open_tab(cx, mercury.id);
    assert_eq!(box_text(cx, h.window), "to Mercury");
}

#[gpui_kit::test]
fn a_closed_tab_s_draft_comes_back_when_it_opens_again(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    type_text(cx, h.window, "half");
    h.close_tab(cx, earth.id);
    h.open_tab(cx, earth.id);
    assert_eq!(box_text(cx, h.window), "half");
    h.focus_box(cx, earth.id);
    input(cx, h.window, "!");
    assert_eq!(
        box_text(cx, h.window),
        "half!",
        "typing goes on after the draft"
    );
}

#[gpui_kit::test]
fn a_tab_closed_during_an_unanswered_send_gives_the_text_back_on_the_next_open(
    cx: &mut TestAppContext,
) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let _answer = h.fake.later();
    assert!(h.send(cx, earth.id, "hello"), "the message is sent");
    type_text(cx, h.window, "more");
    h.close_tab(cx, earth.id);
    h.open_tab(cx, earth.id);
    assert_eq!(box_text(cx, h.window), "hello\nmore");
}

#[gpui_kit::test]
fn the_box_grows_to_eight_rows_then_stops(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    let mut height = |lines: usize| {
        let text = (1..=lines)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        type_text(cx, h.window, &text);
        box_height(cx, h.window)
    };
    let (one, three, eight, twelve) = (height(1), height(3), height(8), height(12));
    assert!(
        three > one,
        "3 lines ({three:?}) are taller than 1 ({one:?})"
    );
    assert!(
        eight > three,
        "8 lines ({eight:?}) are taller than 3 ({three:?})"
    );
    assert_eq!(twelve, eight, "12 lines are as tall as 8");
}

/// A bare box with `submit_on_enter`, and the Enters it reported.
struct Probe {
    state: Entity<TextareaState>,
    enters: Vec<(bool, bool)>,
    _enters: Subscription,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p_4()
            .child(Textarea::new(&self.state).w_full())
    }
}

#[gpui_kit::test]
fn submit_on_enter_is_still_honoured_by_the_kit(cx: &mut TestAppContext) {
    let opened = cx.update(|cx| {
        gpui_kit::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: Point::default(),
                size: size(px(480.), px(240.)),
            })),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| {
                let state = cx.new(|cx| TextareaState::new(window, cx).submit_on_enter(true));
                let enters = cx.subscribe(&state, |this: &mut Probe, _, event, _| {
                    if let InputEvent::PressEnter { secondary, shift } = event {
                        this.enters.push((*secondary, *shift));
                    }
                });
                Probe {
                    state,
                    enters: Vec::new(),
                    _enters: enters,
                }
            })
        })
    });
    let (window, probe) = opened.unwrap_or_else(|e| panic!("the probe's window: {e}"));
    let window = window
        .downcast::<Root>()
        .unwrap_or_else(|| panic!("the probe's window has no root"));
    let state = probe.read_with(cx, |probe, _| probe.state.clone());
    let target = ("input", state.entity_id());
    with_window(cx, window, |window, cx| {
        window.click(target, cx);
        window.input("a", cx);
        window.press("enter", cx);
    });
    frame(cx, window);
    let value = state.read_with(cx, |state, _| state.value().to_string());
    assert_eq!(value, "a", "Enter inserts no line");
    let enters = probe.read_with(cx, |probe, _| probe.enters.clone());
    assert_eq!(enters, vec![(false, false)], "Enter is reported unshifted");

    press(cx, window, "shift-enter");
    let value = state.read_with(cx, |state, _| state.value().to_string());
    assert_eq!(value, "a\n", "Shift+Enter inserts a line");
    let enters = probe.read_with(cx, |probe, _| probe.enters.clone());
    assert_eq!(
        enters,
        vec![(false, false), (false, true)],
        "Shift+Enter is still reported, shifted"
    );
}

#[gpui_kit::test]
fn the_mode_dropdown_opens_on_ask_and_sends_the_chosen_mode(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    assert_eq!(
        mode_shown(cx, h.window),
        (Some("Agent".to_owned()), true),
        "before the programs status, Agent alone"
    );
    h.load_programs(cx);
    assert_eq!(mode_shown(cx, h.window), (Some("Ask".to_owned()), false));

    assert!(!menu_open(cx, h.window), "a menu open before the click");
    click(cx, h.window, COMPOSER_MODE_ID);
    assert!(menu_open(cx, h.window), "the click opened no menu");
    assert_eq!(
        menu_items(cx, h.window),
        [
            item("Ask", "Answers without changing files"),
            item("Plan", "Writes a plan without changing files"),
            item("Agent", "Works in this agent's folder"),
        ]
    );
    assert_eq!(menu_checks(cx, h.window), [Some(true), None, None]);
    choose_in_menu(cx, h.window, "Plan");
    assert_eq!(mode_shown(cx, h.window), (Some("Plan".to_owned()), false));
    click(cx, h.window, COMPOSER_MODE_ID);
    assert_eq!(
        menu_checks(cx, h.window),
        [None, Some(true), None],
        "the menu opened again checks the mode chosen"
    );
    choose_in_menu(cx, h.window, "Plan");

    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
    assert_eq!(h.fake.sent_modes(), [TurnMode::Plan]);
}

#[gpui_kit::test]
fn an_intent_s_agent_opens_on_agent(cx: &mut TestAppContext) {
    let earth = Agent {
        intent_id: Some(IntentId::new()),
        ..agent("Earth")
    };
    let h = reading(cx, &earth);
    h.load_programs(cx);
    assert_eq!(mode_shown(cx, h.window), (Some("Agent".to_owned()), false));
}

#[gpui_kit::test]
fn an_agy_agent_s_mode_is_agent_and_cannot_change(cx: &mut TestAppContext) {
    let mercury = Agent {
        program: AgentProgram::Agy,
        ..agent("Mercury")
    };
    let h = reading(cx, &mercury);
    h.load_programs(cx);
    assert_eq!(mode_shown(cx, h.window), (Some("Agent".to_owned()), true));
    click(cx, h.window, COMPOSER_MODE_ID);
    assert!(
        !menu_open(cx, h.window),
        "the disabled mode button opened its menu"
    );
}

#[gpui_kit::test]
fn a_strands_box_agent_offers_agent_only(cx: &mut TestAppContext) {
    let venus = Agent {
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: None,
        }),
        ..agent("Venus")
    };
    let h = reading(cx, &venus);
    h.load_programs(cx);
    assert_eq!(mode_shown(cx, h.window), (Some("Agent".to_owned()), true));
    click(cx, h.window, COMPOSER_MODE_ID);
    assert!(
        !menu_open(cx, h.window),
        "the disabled mode button opened its menu"
    );
}

#[gpui_kit::test]
fn a_refused_mode_says_the_daemon_s_sentence(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.load_programs(cx);
    h.fake.refuse(mode_unavailable());
    type_text(cx, h.window, "hello");
    press(cx, h.window, "enter");
    assert_eq!(h.fake.sent_modes(), [TurnMode::Ask], "the mode shown");
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(MODE_UNAVAILABLE)
    );
    assert_eq!(box_text(cx, h.window), "hello");
}

#[gpui_kit::test]
fn choosing_a_model_sends_the_patch_and_the_row_follows_the_answer(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.load_models(cx);
    assert_eq!(
        h.model_and_header(cx),
        both("Default (Claude Opus)", "Claude Code · opus")
    );
    h.fake.hold(earth.clone());
    let answer = h.fake.later_choice();
    click(cx, h.window, COMPOSER_MODEL_ID);
    assert_eq!(
        menu_checks(cx, h.window),
        [Some(true), None, None, None, None, None],
        "the runtime's model is checked"
    );
    choose_in_menu(cx, h.window, "Claude Sonnet");
    assert_eq!(h.fake.chosen(), [(earth.id, model(Some("sonnet")))]);
    assert_eq!(
        h.model_and_header(cx),
        both("Claude Sonnet", "Claude Code · opus"),
        "the row shows the choice from the click, and the header waits for the answer"
    );

    release(cx, h.window, answer);
    assert_eq!(
        h.model_and_header(cx),
        both("Claude Sonnet", "Claude Code · sonnet"),
        "the answer, with no event"
    );

    h.pick(cx, COMPOSER_MODEL_ID, "Default (Claude Opus)");
    assert_eq!(h.fake.chosen().last(), Some(&(earth.id, model(None))));
    assert_eq!(
        h.model_and_header(cx),
        both("Default (Claude Opus)", "Claude Code · opus"),
        "back to the runtime's model"
    );
}

/// What the row's model and thinking dropdowns say.
fn row(cx: &mut TestAppContext, window: WindowHandle<Root>) -> (Option<String>, Option<String>) {
    (
        label_of(cx, window, COMPOSER_MODEL_ID),
        label_of(cx, window, COMPOSER_EFFORT_ID),
    )
}

/// An agent on Sonnet: chooses Haiku, then, before its answer comes, Sonnet,
/// High thinking and the runtime's model; the daemon takes Haiku or refuses
/// it (`haiku_refused`). Only Haiku is sent until it answers; then the three
/// made meanwhile go as one patch, the runtime's model over Sonnet, and the
/// row and the header end on them.
fn choices_made_while_one_is_in_flight(cx: &mut TestAppContext, haiku_refused: bool) {
    let earth = Agent {
        model: Some("sonnet".to_owned()),
        ..agent("Earth")
    };
    let h = reading(cx, &earth);
    h.load_models(cx);
    h.fake.hold(earth.clone());
    if haiku_refused {
        h.fake.refuse_choice(invalid_model());
    }
    let (haiku, merged) = (h.fake.later_choice(), h.fake.later_choice());
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Haiku");
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    h.pick(cx, COMPOSER_EFFORT_ID, "High thinking");
    h.pick(cx, COMPOSER_MODEL_ID, "Default (Claude Opus)");
    assert_eq!(
        h.fake.chosen(),
        [(earth.id, model(Some("haiku")))],
        "the picks made while Haiku is in flight send nothing"
    );
    assert_eq!(
        row(cx, h.window),
        both("Default (Claude Opus)", "High thinking"),
        "the row shows the last choices from the click"
    );

    release(cx, h.window, haiku);
    let runtime_s_and_high = AgentPatch {
        model: Some(None),
        effort: Some(Some(Effort::High)),
    };
    assert_eq!(
        h.fake.chosen(),
        [
            (earth.id, model(Some("haiku"))),
            (earth.id, runtime_s_and_high)
        ],
        "Haiku's answer sends the choices made meanwhile as one patch, Haiku refused: \
         {haiku_refused}"
    );
    assert_eq!(
        h.model_and_header(cx),
        both("Default (Claude Opus)", "Claude Code · sonnet"),
        "Haiku's answer, which a later model choice superseded, is not taken"
    );

    release(cx, h.window, merged);
    assert_eq!(
        row(cx, h.window),
        both("Default (Claude Opus)", "High thinking")
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("Claude Code · opus · thinking high"),
        "the header ends on the last choices, Haiku refused: {haiku_refused}"
    );
    assert!(
        !drawn(cx, h.window, CHAT_NOTICE_LINE_ID),
        "a refusal a later choice superseded is not said"
    );
}

#[gpui_kit::test]
fn choices_made_while_one_is_in_flight_wait_and_go_as_one_patch(cx: &mut TestAppContext) {
    choices_made_while_one_is_in_flight(cx, false);
}

#[gpui_kit::test]
fn choices_made_while_a_refused_one_is_in_flight_are_still_sent(cx: &mut TestAppContext) {
    choices_made_while_one_is_in_flight(cx, true);
}

#[gpui_kit::test]
fn a_model_choice_and_a_thinking_choice_made_meanwhile_both_stay(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.load_models(cx);
    h.fake.hold(earth.clone());
    let (sonnet, high) = (h.fake.later_choice(), h.fake.later_choice());
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    h.pick(cx, COMPOSER_EFFORT_ID, "High thinking");
    assert_eq!(h.fake.chosen(), [(earth.id, model(Some("sonnet")))]);
    assert_eq!(
        row(cx, h.window),
        both("Claude Sonnet", "High thinking"),
        "chosen"
    );

    release(cx, h.window, sonnet);
    assert_eq!(
        h.fake.chosen(),
        [
            (earth.id, model(Some("sonnet"))),
            (earth.id, thinking(Effort::High))
        ]
    );
    assert_eq!(
        row(cx, h.window),
        both("Claude Sonnet", "High thinking"),
        "after the model's answer"
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("Claude Code · sonnet"),
        "the model's answer is taken while the thinking level is in flight"
    );

    release(cx, h.window, high);
    assert_eq!(
        row(cx, h.window),
        both("Claude Sonnet", "High thinking"),
        "after both answers"
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("Claude Code · sonnet · thinking high")
    );
}

/// A model choice the daemon refuses, then a thinking choice made before
/// its answer, which the daemon takes: the refusal is said and the model
/// goes back to the stored one, and the level taken stays.
#[gpui_kit::test]
fn a_refused_model_is_said_when_a_thinking_choice_made_meanwhile_is_taken(cx: &mut TestAppContext) {
    let earth = Agent {
        model: Some("haiku".to_owned()),
        ..agent("Earth")
    };
    let h = reading(cx, &earth);
    h.load_models(cx);
    h.fake.hold(earth.clone());
    h.fake.refuse_choice(invalid_model());
    let (refused, taken) = (h.fake.later_choice(), h.fake.later_choice());
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    h.pick(cx, COMPOSER_EFFORT_ID, "High thinking");
    release(cx, h.window, refused);
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(INVALID_MODEL),
        "the model's refusal is said"
    );
    assert_eq!(
        row(cx, h.window),
        both("Claude Haiku", "High thinking"),
        "the stored model, and the level still in flight"
    );

    release(cx, h.window, taken);
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(INVALID_MODEL),
        "the level's answer leaves the model's refusal"
    );
    assert_eq!(
        row(cx, h.window),
        both("Claude Haiku", "High thinking"),
        "the stored model, and the level taken"
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("Claude Code · haiku · thinking high")
    );
}

/// Sonnet in flight, then Haiku and High thinking merged and refused whole:
/// the refusal is said for both members, a taken model choice leaves it
/// (the level is still the refused one), and a taken level choice then
/// clears it.
#[gpui_kit::test]
fn a_merged_refusal_is_cleared_member_by_member(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.load_models(cx);
    h.fake.hold(earth.clone());
    let sonnet = h.fake.later_choice();
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    h.fake.refuse_choice(invalid_model());
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Haiku");
    h.pick(cx, COMPOSER_EFFORT_ID, "High thinking");
    release(cx, h.window, sonnet);
    assert_eq!(h.fake.chosen().len(), 2, "the merged patch was sent");
    let notice = |cx: &mut TestAppContext| label_of(cx, h.window, CHAT_NOTICE_LINE_ID);
    assert_eq!(
        notice(cx).as_deref(),
        Some(INVALID_MODEL),
        "the merged refusal is said"
    );

    h.pick(cx, COMPOSER_MODEL_ID, "Claude Haiku");
    assert_eq!(
        notice(cx).as_deref(),
        Some(INVALID_MODEL),
        "a taken model leaves the refusal of the level"
    );

    h.pick(cx, COMPOSER_EFFORT_ID, "Low thinking");
    assert_eq!(notice(cx), None, "a taken level clears what was left");
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("Claude Code · haiku · thinking low")
    );
}

/// Send is off while a choice is in flight or waits, so a turn runs on the
/// choice the row shows: off after two picks, still off once the first
/// answers and the second is in flight, on once both are answered.
#[gpui_kit::test]
fn sending_is_off_while_a_choice_is_in_flight_or_waits(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.load_models(cx);
    h.fake.hold(earth.clone());
    let _reply = h.fake.reply();
    type_text(cx, h.window, "hello");
    assert!(!disabled(cx, h.window, SEND_ID), "on before a choice");
    let (sonnet, high) = (h.fake.later_choice(), h.fake.later_choice());
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    h.pick(cx, COMPOSER_EFFORT_ID, "High thinking");
    assert!(disabled(cx, h.window, SEND_ID), "while Sonnet is in flight");
    assert!(!h.send(cx, earth.id, "hello"), "the domain sends nothing");

    release(cx, h.window, sonnet);
    assert!(disabled(cx, h.window, SEND_ID), "while High is in flight");
    assert!(!h.send(cx, earth.id, "hello"), "the domain sends nothing");
    assert_eq!(h.sent(), Vec::new());

    release(cx, h.window, high);
    assert!(!disabled(cx, h.window, SEND_ID), "once both are answered");
    h.focus_box(cx, earth.id);
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
}

/// Earth's tab with the models loaded and "hello" typed: Send is on.
fn hello_typed(cx: &mut TestAppContext) -> (Chat, Agent) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.load_models(cx);
    h.fake.hold(earth.clone());
    type_text(cx, h.window, "hello");
    assert!(!disabled(cx, h.window, SEND_ID), "on before a choice");
    (h, earth)
}

#[gpui_kit::test]
fn enter_while_a_choice_settles_sends_nothing_and_keeps_the_text(cx: &mut TestAppContext) {
    let (h, earth) = hello_typed(cx);
    let _reply = h.fake.reply();
    let sonnet = h.fake.later_choice();
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    h.focus_box(cx, earth.id);
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), Vec::new(), "Enter while the choice is in flight");
    assert_eq!(box_text(cx, h.window), "hello", "the box keeps its text");

    release(cx, h.window, sonnet);
    assert!(
        !disabled(cx, h.window, SEND_ID),
        "Send is back on once the choice is answered, with no further input"
    );
    press(cx, h.window, "enter");
    assert_eq!(h.sent(), sent(earth.id, "hello"));
}

#[gpui_kit::test]
fn sending_comes_back_after_a_refused_choice(cx: &mut TestAppContext) {
    let (h, _) = hello_typed(cx);
    h.fake.refuse_choice(invalid_model());
    let refused = h.fake.later_choice();
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    assert!(
        disabled(cx, h.window, SEND_ID),
        "while the choice is in flight"
    );

    release(cx, h.window, refused);
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(INVALID_MODEL)
    );
    assert!(
        !disabled(cx, h.window, SEND_ID),
        "on once the refusal is answered"
    );
}

#[gpui_kit::test]
fn sending_comes_back_after_the_link_is_lost_with_a_choice_in_flight(cx: &mut TestAppContext) {
    let (h, _) = hello_typed(cx);
    let gone = LinkError::Client(ClientError::Transport("the connection went".to_owned()));
    h.fake.refuse_choice(gone);
    let lost = h.fake.later_choice();
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    assert!(
        disabled(cx, h.window, SEND_ID),
        "while the choice is in flight"
    );
    h.act(cx, Action::ConnectionChanged(Connection::Reconnecting));
    release(cx, h.window, lost);
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(LOST),
        "the choice in flight ends with the link"
    );

    h.act(cx, Action::ConnectionChanged(Connection::Connected));
    assert!(!disabled(cx, h.window, SEND_ID), "on once the link is back");
}

#[gpui_kit::test]
fn sending_comes_back_after_a_waiting_choice_falls_due_with_no_connection(cx: &mut TestAppContext) {
    let (h, earth) = hello_typed(cx);
    let sonnet = h.fake.later_choice();
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    h.fake.refuse_choice(LinkError::NotConnected);
    h.pick(cx, COMPOSER_EFFORT_ID, "High thinking");
    assert!(
        disabled(cx, h.window, SEND_ID),
        "while Sonnet is in flight and High waits"
    );

    release(cx, h.window, sonnet);
    assert_eq!(
        h.fake.chosen(),
        [
            (earth.id, model(Some("sonnet"))),
            (earth.id, thinking(Effort::High))
        ],
        "High fell due and was sent"
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(LOST),
        "and answered that there is no connection"
    );
    assert!(
        !disabled(cx, h.window, SEND_ID),
        "on once the waiting choice is answered"
    );
}

#[gpui_kit::test]
fn an_answer_never_undoes_a_newer_event(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth);
    h.load_models(cx);
    h.fake.hold(earth.clone());
    let answer = h.fake.later_choice();
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    h.set_state(cx, &earth, AgentState::Working, 2);
    let working = status_sentence(AgentState::Working);
    assert_eq!(label_of(cx, h.window, CHAT_STATUS_ID).as_deref(), working);

    release(cx, h.window, answer);
    assert_eq!(
        label_of(cx, h.window, CHAT_STATUS_ID).as_deref(),
        working,
        "the answer's older state is not put back"
    );
    assert_eq!(
        h.model_and_header(cx),
        both("Claude Sonnet", "Claude Code · sonnet"),
        "the answer's model is taken"
    );
}

#[gpui_kit::test]
fn an_agy_agent_has_no_thinking_dropdown(cx: &mut TestAppContext) {
    let mercury = Agent {
        program: AgentProgram::Agy,
        ..agent("Mercury")
    };
    let earth = agent("Earth");
    let h = open(cx, &[mercury.clone(), earth.clone()], FakeChat::new());
    h.load_models(cx);
    h.open_tab(cx, mercury.id);
    assert!(
        !drawn(cx, h.window, COMPOSER_EFFORT_ID),
        "agy lists no thinking level"
    );
    assert_eq!(
        label_of(cx, h.window, COMPOSER_MODEL_ID).as_deref(),
        Some("Default"),
        "agy lists a model, and the runtime names none for it"
    );
    h.open_tab(cx, earth.id);
    assert_eq!(
        label_of(cx, h.window, COMPOSER_EFFORT_ID).as_deref(),
        Some("Default thinking"),
        "Claude Code lists its levels"
    );
}

#[gpui_kit::test]
fn a_refused_choice_says_the_daemon_s_sentence(cx: &mut TestAppContext) {
    let earth = Agent {
        model: Some("haiku".to_owned()),
        ..agent("Earth")
    };
    let h = reading(cx, &earth);
    h.load_models(cx);
    h.fake.refuse_choice(invalid_model());
    let answer = h.fake.later_choice();
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    assert_eq!(h.fake.chosen(), [(earth.id, model(Some("sonnet")))]);
    assert_eq!(
        label_of(cx, h.window, COMPOSER_MODEL_ID).as_deref(),
        Some("Claude Sonnet"),
        "the choice, until the answer"
    );

    release(cx, h.window, answer);
    assert_eq!(
        label_of(cx, h.window, CHAT_NOTICE_LINE_ID).as_deref(),
        Some(INVALID_MODEL)
    );
    assert_eq!(
        h.model_and_header(cx),
        both("Claude Haiku", "Claude Code · haiku"),
        "the row puts back the agent's stored choice"
    );

    h.fake.hold(earth.clone());
    h.pick(cx, COMPOSER_MODEL_ID, "Claude Sonnet");
    assert!(
        !drawn(cx, h.window, CHAT_NOTICE_LINE_ID),
        "a choice the daemon takes clears the refusal's notice"
    );
    assert_eq!(
        h.model_and_header(cx),
        both("Claude Sonnet", "Claude Code · sonnet")
    );
}
