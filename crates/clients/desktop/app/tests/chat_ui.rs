//! The chat view in the center tab ([`ChatView`]) on a headless shell, with
//! [`FakeChat`] standing in for the daemon's chat: its header, its rows, the
//! live reply and its swap for the stored one, the mark under the person's
//! Ask and Plan messages, the composer's model and thinking as the agent's
//! events change them, the status sentence and what its text may open or
//! fetch. Tabs open as `tests/chats_state.rs` opens them, on a recording host
//! with a fake connection seam, on a model seeded connected. No daemon, no
//! real window.
//!
//! A frame-by-frame check runs the tasks one at a time and draws a frame
//! after each. Only the test of the swap's one-second bound moves the clock,
//! so in every other test no timer fires.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use chrono::Utc;
use common::chat::{message, message_as, notice, FakeChat};
use common::panes::{agents_pane, chat, intents_pane};
use common::programs::{held, program_entry, programs_with_models, status_of};
use common::steps::{as_drawn, drawn, frame, label_of, with_window};
use common::ui::{
    agent, dark_native, fake_connection, open_shell_options, painted_at, show_runtime,
    studio_of_two,
};
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::base::Root;
use gpui_kit::component::text::TextViewState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, App, Background, Entity, Subscription, TestAppContext, Window, WindowHandle,
};
use helmsmith_center_host::{CenterTabHost, RecordingHost};
use helmsmith_client::ReplyChunk;
use helmsmith_desktop_app::accessors::ChatsOf;
use helmsmith_desktop_app::app::agent_rows_vm::state_dot;
use helmsmith_desktop_app::app::chat_vm::{status_sentence, WORKING};
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::{ChatsEvent, ChatsState};
use helmsmith_desktop_app::app::tabs::SharedHost;
use helmsmith_desktop_app::app::theme_adapter::srgb_to_hsla;
use helmsmith_desktop_app::app::view_models::{DotFill, StateKind};
use helmsmith_desktop_app::app::views::center::EMPTY_HINT_ID;
use helmsmith_desktop_app::app::views::chat::{
    message_row_id, mode_mark_id, notice_mark_id, notice_text_id, ChatView, CHAT_DETAIL_ID,
    CHAT_EMPTY_FIRST_ID, CHAT_EMPTY_SECOND_ID, CHAT_ID, CHAT_LIVE_ID, CHAT_RING_ID, CHAT_STATUS_ID,
    CHAT_TITLE_ID, CHAT_WORKING_ID, COMPOSER_EFFORT_ID, COMPOSER_MODEL_ID,
};
use helmsmith_desktop_app::app::views::chat_panel::chat_content_id;
use helmsmith_desktop_app::app::views::status_dot::dot_look_id;
use helmsmith_desktop_app::app::workspaces::RuntimeShape;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{
    Agent, AgentProgram, AgentState, ChatMessage, Effort, Role, TurnMode, KEY_SOURCE_NOTICE,
    SETTINGS_KEY_NOTICE,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::intent::{AgentDefaults, ProgramDefaults};
use helmsmith_protocol::parts::NoticeSeverity;
use helmsmith_protocol::program::{HoldReason, ProgramState, ProgramStatus};
use helmsmith_theme::regions::Part;

/// A reply's chunks, as the test sends them.
type Reply = UnboundedSender<Result<ReplyChunk, LinkError>>;

/// A shell with the fake chat, and every event its chats domain emitted.
struct Chat {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    fake: Rc<FakeChat>,
    events: Rc<RefCell<Vec<ChatsEvent>>>,
    _events: Subscription,
    /// The last event's `seq`: each event the test sends comes after it.
    seq: Cell<u64>,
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
    let chats = shell.read_with(cx, |shell, _| shell.services().chats().clone());
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    let subscription = cx.update(|cx| {
        cx.subscribe(&chats, move |_, event: &ChatsEvent, _| {
            sink.borrow_mut().push(event.clone());
        })
    });
    frame(cx, window);
    Chat {
        window,
        shell,
        fake,
        events,
        _events: subscription,
        seq: Cell::new(1),
    }
}

/// A shell with `earth`'s tab open, its first read answered from `stored`.
fn reading(cx: &mut TestAppContext, earth: &Agent, stored: Vec<ChatMessage>) -> Chat {
    let fake = FakeChat::new();
    fake.store(earth.id, stored);
    let h = open(cx, std::slice::from_ref(earth), fake);
    h.open_tab(cx, earth.id);
    h
}

impl Chat {
    fn chats(&self, cx: &mut TestAppContext) -> Entity<ChatsState> {
        self.shell
            .read_with(cx, |shell, _| shell.services().chats().clone())
    }

    /// Dispatches `action` and lets what it started run, with no frame.
    fn dispatch(&self, cx: &mut TestAppContext, action: Action) {
        let state = self.shell.read_with(cx, |shell, _| shell.state().clone());
        state.update(cx, |state, cx| state.dispatch(action, cx));
    }

    fn act(&self, cx: &mut TestAppContext, action: Action) {
        self.dispatch(cx, action);
        frame(cx, self.window);
    }

    fn open_tab(&self, cx: &mut TestAppContext, id: AgentId) {
        self.act(cx, Action::OpenTab(id));
    }

    /// The action of an event of `kind`, after every event before it.
    fn event(&self, kind: EventKind) -> Action {
        let seq = self.seq.get() + 1;
        self.seq.set(seq);
        Action::Event(Event {
            seq,
            at: Utc::now(),
            kind,
        })
    }

    fn append(&self, cx: &mut TestAppContext, message: ChatMessage) {
        let action = self.event(EventKind::MessageAppended(message));
        self.act(cx, action);
    }

    /// `agent` in `state`, as the daemon tells it.
    fn set_state(&self, cx: &mut TestAppContext, agent: &Agent, state: AgentState) {
        let mut updated = agent.clone();
        updated.state = state;
        let action = self.event(EventKind::AgentUpdated(updated));
        self.act(cx, action);
    }

    /// Sends `text` with no frame after it.
    fn send_now(&self, cx: &mut TestAppContext, agent: AgentId, text: &str) -> bool {
        let chats = self.chats(cx);
        chats.update(cx, |chats, cx| chats.send(agent, text.to_owned(), cx))
    }

    fn send(&self, cx: &mut TestAppContext, agent: AgentId, text: &str) -> bool {
        let sent = self.send_now(cx, agent, text);
        frame(cx, self.window);
        sent
    }

    /// `agent`'s chat view.
    fn view(&self, cx: &mut TestAppContext, agent: AgentId) -> Entity<ChatView> {
        self.shell
            .read_with(cx, |shell, cx| {
                chat(shell.center_panel().read(cx), agent, cx)
            })
            .unwrap_or_else(|| panic!("the open tab has no chat view"))
    }

    fn live(&self, cx: &mut TestAppContext, agent: AgentId) -> Option<Entity<TextViewState>> {
        let view = self.view(cx, agent);
        view.read_with(cx, |view, _| view.live_state().cloned())
    }

    fn state_of(
        &self,
        cx: &mut TestAppContext,
        agent: AgentId,
        seq: u64,
    ) -> Option<Entity<TextViewState>> {
        let view = self.view(cx, agent);
        view.read_with(cx, |view, _| view.message_state(seq))
    }

    fn states_made(&self, cx: &mut TestAppContext, agent: AgentId) -> usize {
        let view = self.view(cx, agent);
        view.read_with(cx, |view, _| view.text_states_made())
    }

    fn turn_ended(&self) -> bool {
        let events = self.events.borrow();
        events
            .iter()
            .any(|e| matches!(e, ChatsEvent::TurnEnded { .. }))
    }
}

fn text(reply: &Reply, text: &str) {
    let sent = reply.unbounded_send(Ok(ReplyChunk::Text(text.to_owned())));
    assert!(sent.is_ok(), "the reply's stream is still read");
}

fn finish(reply: &Reply) {
    let sent = reply.unbounded_send(Ok(ReplyChunk::Finish));
    assert!(sent.is_ok(), "the reply's stream is still read");
}

/// Whether `state`'s last text has been parsed.
fn parsed(state: &Entity<TextViewState>, cx: &App) -> bool {
    !state.read(cx).rendered_text().source().is_empty()
}

/// The text `state` draws, without the line break the kit ends its last
/// block with.
fn rendered(cx: &mut TestAppContext, state: &Entity<TextViewState>) -> String {
    state.read_with(cx, |state, _| {
        let text = state.rendered_text();
        text.as_str()
            .strip_suffix('\n')
            .unwrap_or(text.as_str())
            .to_owned()
    })
}

/// A text of about 6 KiB: over the 4 KiB a text state parses at once, so its
/// parse lands in the background.
fn six_kib() -> String {
    "lorem ipsum dolor ".repeat(342)
}

/// Runs the tasks one at a time and draws a frame before each and after the
/// last; `check` sees each frame and says when the wait is over.
fn frame_by_frame(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    mut check: impl FnMut(&mut Window, &mut App) -> bool,
) {
    for _ in 0..10_000 {
        if with_window(cx, window, &mut check) {
            return;
        }
        assert!(
            cx.executor().tick(),
            "the tasks ran out before the wait ended"
        );
    }
    panic!("the wait never ended");
}

#[gpui_kit::test]
fn an_open_tab_draws_its_chat_in_the_center_content(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    with_window(cx, h.window, |window, _| {
        let content = window.find(chat_content_id(earth.id)).bounds();
        let chat = window.try_find(CHAT_ID).map(|chat| chat.bounds());
        assert!(chat.is_some(), "the open tab's chat is drawn");
        let chat = chat.unwrap_or(content);
        assert!(chat.size.height > px(0.), "the chat takes room");
        assert!(
            chat.origin.x >= content.origin.x
                && chat.origin.y >= content.origin.y
                && chat.right() <= content.right()
                && chat.bottom() <= content.bottom(),
            "the chat ({chat:?}) lies inside the content area ({content:?})"
        );
    });
    assert!(!drawn(cx, h.window, EMPTY_HINT_ID), "no hint over a chat");
}

#[gpui_kit::test]
fn the_header_names_the_agent_its_program_and_the_defaults(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    assert_eq!(
        label_of(cx, h.window, CHAT_TITLE_ID).as_deref(),
        Some("Earth")
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("Claude Code")
    );

    let mut defaults = AgentDefaults::default();
    defaults.programs.claude_code = ProgramDefaults {
        model: Some("opus".to_owned()),
        effort: Some(Effort::High),
    };
    h.act(cx, Action::AgentDefaultsLoaded(defaults));
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("Claude Code · opus · thinking high")
    );
}

#[gpui_kit::test]
fn a_stopped_agent_s_header_dot_is_split(cx: &mut TestAppContext) {
    let mut earth = agent("Earth");
    earth.state = AgentState::Dead;
    let h = reading(cx, &earth, vec![]);
    let look = dot_look_id(RuntimeShape::Circle, DotFill::Split);
    let held = with_window(cx, h.window, |window, _| {
        window.within(CHAT_RING_ID).try_find(look.clone()).is_some()
    });
    assert!(held, "the header's dot holds {look:?}");
}

/// The view keeps the header dot a hold gives, with no frame drawn. Since
/// the header's detail names a warned program ("agy (held)"), every hold
/// that changes the dot changes the detail too, and the detail carries the
/// notify: the observer's comparison of the dot stays as a defence, and this
/// test pins the stored dot's value, not that comparison.
#[gpui_kit::test]
fn the_header_dot_follows_a_hold_with_no_frame_drawn(cx: &mut TestAppContext) {
    let mut earth = agent("Earth");
    earth.state = AgentState::Done;
    let h = reading(cx, &earth, vec![]);
    let fine = || program_entry(earth.program, ProgramState::Ok);
    // A usage limit's hold leaves the program's state, so the modes and the
    // menus offered stay as they were: only the dot and the detail's words
    // change.
    let on_hold = || held(fine(), HoldReason::Limit, None);
    let loaded = |entry: ProgramStatus| Action::ProgramsLoaded(status_of(vec![entry]));
    let header_dot = |cx: &mut TestAppContext| {
        h.view(cx, earth.id)
            .read_with(cx, |view, _| view.header_dot())
    };
    h.dispatch(cx, loaded(fine()));
    assert_eq!(header_dot(cx), state_dot(StateKind::Done));

    // Done while its program is held: blocked, with no frame drawn.
    h.dispatch(cx, loaded(on_hold()));
    assert_eq!(header_dot(cx), state_dot(StateKind::Dead), "held");
    h.dispatch(cx, loaded(fine()));
    assert_eq!(header_dot(cx), state_dot(StateKind::Done), "fine again");

    // A frame draws the dot the view keeps.
    let drawn = |cx: &mut TestAppContext, fill: DotFill| {
        let look = dot_look_id(RuntimeShape::Circle, fill);
        with_window(cx, h.window, |window, _| {
            window.within(CHAT_RING_ID).try_find(look).is_some()
        })
    };
    assert!(drawn(cx, DotFill::Half), "done");
    h.dispatch(cx, loaded(on_hold()));
    assert!(drawn(cx, DotFill::Split), "blocked");
}

/// An agent of agy named `name`, in `state`, and agent defaults that give
/// agy a model and a thinking level.
fn agy_agent(name: &str, state: AgentState) -> (Agent, AgentDefaults) {
    let mut mars = agent(name);
    mars.program = AgentProgram::Agy;
    mars.state = state;
    let mut defaults = AgentDefaults::default();
    defaults.programs.agy = ProgramDefaults {
        model: Some("gemini-test".to_owned()),
        effort: Some(Effort::High),
    };
    (mars, defaults)
}

#[gpui_kit::test]
fn the_header_detail_names_a_held_program_in_any_state(cx: &mut TestAppContext) {
    let (mars, defaults) = agy_agent("Mars", AgentState::Idle);
    let h = reading(cx, &mars, vec![]);
    h.act(cx, Action::AgentDefaultsLoaded(defaults));
    let on_hold = held(
        program_entry(AgentProgram::Agy, ProgramState::Ok),
        HoldReason::Refused,
        None,
    );
    h.act(cx, Action::ProgramsLoaded(status_of(vec![on_hold])));
    // Idle while agy is held: the dot is red, and the words say why, as the
    // row's line 1 does; a screen reader hears them.
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("agy (held) · gemini-test · thinking high"),
        "idle"
    );
    h.set_state(cx, &mars, AgentState::Working);
    assert_eq!(
        label_of(cx, h.window, CHAT_DETAIL_ID).as_deref(),
        Some("agy (held) · gemini-test · thinking high"),
        "working: the dot is green, and the words stay"
    );
}

#[gpui_kit::test]
fn the_header_detail_s_words_follow_a_hold_after_the_first_frame(cx: &mut TestAppContext) {
    // Working: a hold leaves the dot green, so only the detail changes.
    let (mars, defaults) = agy_agent("Mars", AgentState::Working);
    let h = reading(cx, &mars, vec![]);
    h.act(cx, Action::AgentDefaultsLoaded(defaults));
    let fine = || program_entry(AgentProgram::Agy, ProgramState::Ok);
    let loaded = |entry: ProgramStatus| Action::ProgramsLoaded(status_of(vec![entry]));
    let detail = |cx: &mut TestAppContext| {
        as_drawn(cx, h.window, |window, _| {
            window
                .try_find(CHAT_DETAIL_ID)
                .and_then(|e| e.value().or(e.label()).map(str::to_owned))
        })
    };
    h.act(cx, loaded(fine()));
    assert_eq!(
        detail(cx).as_deref(),
        Some("agy · gemini-test · thinking high")
    );
    h.dispatch(cx, loaded(held(fine(), HoldReason::Limit, None)));
    assert_eq!(
        detail(cx).as_deref(),
        Some("agy (held) · gemini-test · thinking high"),
        "held"
    );
    h.dispatch(cx, loaded(fine()));
    assert_eq!(
        detail(cx).as_deref(),
        Some("agy · gemini-test · thinking high"),
        "the hold lifted: the words go"
    );
}

#[gpui_kit::test]
fn the_chat_view_is_told_when_a_hold_changes_its_header_s_words(cx: &mut TestAppContext) {
    // The bar above the chat redraws the center on every change of the
    // programs, so the drawn frame alone would not show the chat view going
    // untold: count what it is told. Working: only the detail changes.
    let (mars, defaults) = agy_agent("Mars", AgentState::Working);
    let h = reading(cx, &mars, vec![]);
    h.act(cx, Action::AgentDefaultsLoaded(defaults));
    let fine = || program_entry(AgentProgram::Agy, ProgramState::Ok);
    h.act(cx, Action::ProgramsLoaded(status_of(vec![fine()])));
    let view = h.view(cx, mars.id);
    let told = Rc::new(Cell::new(0_u32));
    let _watch = cx.update(|cx| {
        let told = told.clone();
        cx.observe(&view, move |_, _| told.set(told.get() + 1))
    });
    let on_hold = held(fine(), HoldReason::Limit, None);
    h.dispatch(cx, Action::ProgramsLoaded(status_of(vec![on_hold])));
    assert!(
        told.get() > 0,
        "the chat view is told to redraw its header's words"
    );
}

#[gpui_kit::test]
fn the_header_ring_holds_the_shown_runtime_s_shape(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let state = h.shell.read_with(cx, |shell, _| shell.state().clone());
    let ring_holds = |cx: &mut TestAppContext, shape: RuntimeShape| {
        let look = dot_look_id(shape, DotFill::Ring);
        as_drawn(cx, h.window, |window, _| {
            window.within(CHAT_RING_ID).try_find(look).is_some()
        })
    };
    assert!(
        ring_holds(cx, RuntimeShape::Circle),
        "one runtime: the circle"
    );
    let (list, studio, _, build_box) = studio_of_two();
    show_runtime(cx, &state, &list, &studio, &build_box);
    assert!(
        ring_holds(cx, RuntimeShape::Triangle),
        "the header's dot is build box's triangle in the frame the app drew"
    );
}

#[gpui_kit::test]
fn the_empty_chat_says_who_and_which_session(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let mut mercury = agent("Mercury");
    mercury.harness_session_id = Some("0123456789abcdef".to_owned());
    let h = open(cx, &[earth.clone(), mercury.clone()], FakeChat::new());

    h.open_tab(cx, earth.id);
    assert_eq!(
        label_of(cx, h.window, CHAT_EMPTY_FIRST_ID).as_deref(),
        Some("Say something to Earth.")
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_EMPTY_SECOND_ID).as_deref(),
        Some("Its first message starts a session.")
    );

    h.open_tab(cx, mercury.id);
    assert_eq!(
        label_of(cx, h.window, CHAT_EMPTY_FIRST_ID).as_deref(),
        Some("Say something to Mercury.")
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_EMPTY_SECOND_ID).as_deref(),
        Some("This chat is session 01234567; every message resumes it.")
    );
}

#[gpui_kit::test]
fn the_empty_chat_s_lines_wait_for_the_first_read(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let fake = FakeChat::new();
    fake.pause_reads();
    let h = open(cx, std::slice::from_ref(&earth), fake);
    h.open_tab(cx, earth.id);
    assert!(drawn(cx, h.window, CHAT_ID), "the chat is drawn");
    assert!(
        !drawn(cx, h.window, CHAT_EMPTY_FIRST_ID) && !drawn(cx, h.window, CHAT_EMPTY_SECOND_ID),
        "a chat whose first read has not answered says nothing of being empty"
    );

    h.fake.release_reads();
    frame(cx, h.window);
    assert!(
        drawn(cx, h.window, CHAT_EMPTY_FIRST_ID) && drawn(cx, h.window, CHAT_EMPTY_SECOND_ID),
        "the read showed the chat empty"
    );
}

#[gpui_kit::test]
fn each_stored_message_is_a_row_in_seq_order(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let stored = vec![
        message(earth.id, 1, Role::User, "first"),
        message(earth.id, 2, Role::Tool, "a tool's output"),
        message(earth.id, 3, Role::Assistant, "third"),
    ];
    let h = reading(cx, &earth, stored);
    with_window(cx, h.window, |window, _| {
        let first = window.try_find(message_row_id(1)).map(|row| row.bounds());
        let third = window.try_find(message_row_id(3)).map(|row| row.bounds());
        assert!(first.is_some() && third.is_some(), "rows 1 and 3 are drawn");
        if let (Some(first), Some(third)) = (first, third) {
            assert!(first.origin.y < third.origin.y, "row 1 is above row 3");
        }
        assert!(
            window.try_find(message_row_id(2)).is_none(),
            "a tool message has no row"
        );
    });
    let first = h.state_of(cx, earth.id, 1);
    assert!(first.is_some(), "row 1 has a text state");
    if let Some(first) = first {
        assert_eq!(rendered(cx, &first), "first");
    }
}

#[gpui_kit::test]
fn a_message_appended_draws_a_row(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![message(earth.id, 1, Role::User, "first")]);
    assert!(!drawn(cx, h.window, message_row_id(2)));

    h.append(cx, message(earth.id, 2, Role::Assistant, "second"));
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "the appended row is drawn"
    );
}

#[gpui_kit::test]
fn the_live_reply_draws_working_then_its_text(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    assert!(
        drawn(cx, h.window, CHAT_WORKING_ID),
        "Working… is drawn before any text"
    );
    assert_eq!(
        label_of(cx, h.window, CHAT_WORKING_ID).as_deref(),
        Some(WORKING)
    );

    text(&reply, "Hi");
    frame(cx, h.window);
    assert!(
        !drawn(cx, h.window, CHAT_WORKING_ID),
        "the text replaces Working…"
    );
    let live = h.live(cx, earth.id);
    assert!(live.is_some(), "the reply has a live state");
    let Some(live) = live else { return };
    assert_eq!(rendered(cx, &live), "Hi");

    text(&reply, " there");
    frame(cx, h.window);
    let again = h.live(cx, earth.id);
    assert_eq!(
        again.as_ref().map(Entity::entity_id),
        Some(live.entity_id()),
        "the text is added to the same state"
    );
    assert_eq!(rendered(cx, &live), "Hi there");
}

/// The break the client gives where the reply's next text begins (after a
/// tool call or another part) arrives as a chunk of its own.
#[gpui_kit::test]
fn the_live_reply_keeps_the_break_between_two_texts(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    for chunk in ["## Plan", "\n\n", "First"] {
        text(&reply, chunk);
        frame(cx, h.window);
    }
    let live_text = h.chats(cx).read_with(cx, |chats, _| {
        chats
            .transcript(earth.id)
            .and_then(|t| t.live_text().map(str::to_owned))
    });
    assert_eq!(live_text.as_deref(), Some("## Plan\n\nFirst"));
    let Some(live) = h.live(cx, earth.id) else {
        panic!("the reply has no live state");
    };
    assert_eq!(rendered(cx, &live), "Plan\nFirst");
}

#[gpui_kit::test]
fn a_first_chunk_over_four_kib_draws_working_until_it_is_parsed(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    let view = h.view(cx, earth.id);

    text(&reply, &six_kib());
    frame_by_frame(cx, h.window, |window, cx| {
        let working = window.try_find(CHAT_WORKING_ID).is_some();
        let live = view.read(cx).live_state().cloned();
        let ready = live.is_some_and(|live| parsed(&live, cx));
        assert!(
            working || ready,
            "a frame drew neither Working… nor the parsed reply"
        );
        ready
    });
    assert!(
        !drawn(cx, h.window, CHAT_WORKING_ID),
        "the parsed reply replaces Working…"
    );
}

/// A 6 KiB reply streams, and its stored row comes while it is held
/// (`held_first`) or in the read after `Finish`. From `Finish` on, every
/// frame draws the live reply or the row's parsed state, until the row has
/// parsed and the live state is gone; no clock moves, so the parse ends the
/// wait and not the one-second bound.
fn a_held_reply_swaps(cx: &mut TestAppContext, held_first: bool) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    let long = six_kib();
    text(&reply, &long);
    frame(cx, h.window);
    let view = h.view(cx, earth.id);

    let mine = message(earth.id, 1, Role::User, "hello");
    let stored = message(earth.id, 2, Role::Assistant, &long);
    h.fake.store(earth.id, vec![mine.clone(), stored.clone()]);
    if held_first {
        let action = h.event(EventKind::MessageAppended(mine));
        h.dispatch(cx, action);
        let action = h.event(EventKind::MessageAppended(stored));
        h.dispatch(cx, action);
    }
    finish(&reply);
    frame_by_frame(cx, h.window, |window, cx| {
        let view = view.read(cx);
        let row = view.message_state(2).is_some_and(|row| parsed(&row, cx));
        assert!(
            window.try_find(CHAT_LIVE_ID).is_some() || row,
            "a frame drew neither the live reply nor the stored one"
        );
        row && view.live_state().is_none()
    });
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "the stored reply is drawn"
    );
    assert!(!drawn(cx, h.window, CHAT_LIVE_ID), "the live reply is gone");
}

#[gpui_kit::test]
fn a_held_reply_over_four_kib_swaps_with_no_empty_frame_held_before_the_finish(
    cx: &mut TestAppContext,
) {
    a_held_reply_swaps(cx, true);
}

#[gpui_kit::test]
fn a_held_reply_over_four_kib_swaps_with_no_empty_frame_read_after_the_finish(
    cx: &mut TestAppContext,
) {
    a_held_reply_swaps(cx, false);
}

#[gpui_kit::test]
fn a_reply_that_never_counts_as_parsed_gives_way_after_one_second(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    text(&reply, "Hi");
    frame(cx, h.window);
    // A stored reply with no text renders nothing: its source stays empty
    // after its parse, so only the bound ends the wait.
    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, "hello"),
            message(earth.id, 2, Role::Assistant, ""),
        ],
    );
    finish(&reply);
    cx.run_until_parked();
    assert!(h.turn_ended(), "the read after the finish ended the turn");
    assert!(
        h.live(cx, earth.id).is_some(),
        "the live reply stands in for the stored one"
    );

    cx.executor().advance_clock(Duration::from_millis(999));
    cx.run_until_parked();
    assert!(
        h.live(cx, earth.id).is_some(),
        "the live reply stands in until the second has passed"
    );
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(h.live(cx, earth.id).is_none(), "the bound ended the wait");
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "the stored reply is drawn"
    );
    assert!(!drawn(cx, h.window, CHAT_LIVE_ID), "the live reply is gone");
}

#[gpui_kit::test]
fn a_send_during_the_swap_ends_its_wait(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    let long = six_kib();
    text(&reply, &long);
    frame(cx, h.window);
    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, "hello"),
            message(earth.id, 2, Role::Assistant, &long),
        ],
    );

    // Up to the read that ends the turn, one task at a time and no frame:
    // the stored reply's parse has not landed.
    finish(&reply);
    while !h.turn_ended() {
        assert!(cx.executor().tick(), "the turn never ended");
    }
    assert!(h.live(cx, earth.id).is_some(), "the swap waits");
    let row = h.state_of(cx, earth.id, 2);
    assert!(row.is_some(), "the stored reply has a state");
    let Some(row) = row else { return };
    assert!(!cx.read(|cx| parsed(&row, cx)), "its parse has not landed");

    let next = h.fake.reply();
    assert!(h.send_now(cx, earth.id, "again"));
    assert!(
        h.live(cx, earth.id).is_none(),
        "a new turn ends the wait at once"
    );
    // Before any task runs: the send itself ended the swap, so the old reply
    // is drawn as its own row (a kept swap would draw it as the live reply),
    // whichever order the scheduler then picks.
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "the send ended the swap: the old reply is drawn as itself"
    );
    assert!(
        !cx.read(|cx| parsed(&row, cx)),
        "checked before the old parse landed"
    );

    // The old reply's parse lands after the new turn began, before or after
    // its first text (which comes first is the test scheduler's choice, by
    // its seed): either way that parse must not end a wait that is no
    // longer there, nor take the new turn's live reply with it.
    text(&next, "Second");
    while h.live(cx, earth.id).is_none() {
        assert!(cx.executor().tick(), "the new turn's text never came");
    }
    frame(cx, h.window);
    assert!(
        cx.read(|cx| parsed(&row, cx)),
        "the old reply's parse has landed"
    );
    let live = h.live(cx, earth.id);
    assert!(live.is_some(), "the new turn's reply is still live");
    if let Some(live) = live {
        assert_eq!(rendered(cx, &live), "Second");
    }
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "the old turn's reply is drawn"
    );
}

#[gpui_kit::test]
fn a_sent_text_over_four_kib_never_draws_empty(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let _reply = h.fake.reply();
    let long = six_kib();
    assert!(h.send(cx, earth.id, &long));
    let view = h.view(cx, earth.id);
    let pending = view.read_with(cx, |view, _| view.pending_state().cloned());
    assert!(pending.is_some(), "the sent text has a state");
    let Some(pending) = pending else { return };

    let action = h.event(EventKind::MessageAppended(message(
        earth.id,
        1,
        Role::User,
        &long,
    )));
    h.dispatch(cx, action);
    let shown = |view: &ChatView, cx: &App| {
        view.pending_state().is_some_and(|state| parsed(state, cx))
            || view
                .message_state(1)
                .is_some_and(|state| parsed(&state, cx))
    };
    frame_by_frame(cx, h.window, |_, cx| {
        let view = view.read(cx);
        assert!(shown(view, cx), "a frame drew the sent text empty");
        view.pending_state().is_none()
    });
    // The frame after the claim's.
    with_window(cx, h.window, |_, cx| {
        assert!(shown(view.read(cx), cx), "a frame drew the sent text empty");
    });
    let claimed = view.read_with(cx, |view, _| view.message_state(1));
    assert_eq!(
        claimed.as_ref().map(Entity::entity_id),
        Some(pending.entity_id()),
        "the stored message draws the sent text's state"
    );
}

#[gpui_kit::test]
fn a_tool_message_gets_no_state(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let _reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    h.append(cx, message(earth.id, 1, Role::User, "hello"));
    let made = h.states_made(cx, earth.id);

    h.append(cx, message(earth.id, 2, Role::Tool, "a tool's output"));
    assert!(
        h.state_of(cx, earth.id, 2).is_none(),
        "a tool message has no state"
    );
    assert_eq!(h.states_made(cx, earth.id), made, "none was made for it");

    h.append(cx, message(earth.id, 3, Role::Assistant, "the reply"));
    assert!(
        h.state_of(cx, earth.id, 3).is_some(),
        "a held reply has its state"
    );
    assert_eq!(h.states_made(cx, earth.id), made + 1);
}

#[gpui_kit::test]
fn a_long_transcript_makes_states_only_for_the_rows_laid_out(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let stored = (1..=2_000)
        .map(|seq| {
            let role = if seq % 2 == 1 {
                Role::User
            } else {
                Role::Assistant
            };
            message(earth.id, seq, role, &format!("message {seq}"))
        })
        .collect();
    let h = reading(cx, &earth, stored);
    frame(cx, h.window);
    frame(cx, h.window);

    assert!(
        h.state_of(cx, earth.id, 2_000).is_some(),
        "the last row is laid out"
    );
    let made = h.states_made(cx, earth.id);
    assert!(made < 100, "{made} text states were made for 2000 rows");
}

#[gpui_kit::test]
fn the_status_sentence_follows_the_agent(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);

    h.set_state(cx, &earth, AgentState::Waiting);
    assert_eq!(
        label_of(cx, h.window, CHAT_STATUS_ID).as_deref(),
        Some("This agent is waiting for input.")
    );
    h.set_state(cx, &earth, AgentState::Dead);
    assert_eq!(
        label_of(cx, h.window, CHAT_STATUS_ID).as_deref(),
        Some("This agent stopped unexpectedly.")
    );
    h.set_state(cx, &earth, AgentState::Done);
    assert_eq!(label_of(cx, h.window, CHAT_STATUS_ID), None);
}

#[gpui_kit::test]
fn the_working_sentence_is_not_drawn_beside_the_chat_s_own_reply(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    h.set_state(cx, &earth, AgentState::Working);
    assert!(
        !drawn(cx, h.window, CHAT_STATUS_ID),
        "no working sentence beside the chat's own reply"
    );

    // The turn ends while the agent still works: the sentence is back.
    finish(&reply);
    frame(cx, h.window);
    assert_eq!(
        label_of(cx, h.window, CHAT_STATUS_ID).as_deref(),
        status_sentence(AgentState::Working)
    );
}

#[gpui_kit::test]
fn a_turn_started_elsewhere_draws_its_messages_as_they_come(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![message(earth.id, 1, Role::User, "first")]);
    h.set_state(cx, &earth, AgentState::Working);
    assert_eq!(
        label_of(cx, h.window, CHAT_STATUS_ID).as_deref(),
        status_sentence(AgentState::Working)
    );

    h.append(cx, message(earth.id, 2, Role::User, "from elsewhere"));
    assert!(
        drawn(cx, h.window, message_row_id(2)),
        "its message is drawn"
    );
    h.append(cx, message(earth.id, 3, Role::Assistant, "its reply"));
    assert!(drawn(cx, h.window, message_row_id(3)), "its reply is drawn");
}

#[gpui_kit::test]
fn switching_tabs_keeps_each_chat(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let mercury = agent("Mercury");
    let fake = FakeChat::new();
    fake.store(earth.id, vec![message(earth.id, 1, Role::User, "first")]);
    fake.store(
        mercury.id,
        vec![message(mercury.id, 1, Role::User, "first")],
    );
    let h = open(cx, &[earth.clone(), mercury.clone()], fake);
    h.open_tab(cx, earth.id);
    let before = h.state_of(cx, earth.id, 1);
    assert!(before.is_some(), "Earth's first row has a state");

    h.open_tab(cx, mercury.id);
    h.open_tab(cx, earth.id);
    let after = h.state_of(cx, earth.id, 1);
    assert_eq!(
        after.as_ref().map(Entity::entity_id),
        before.as_ref().map(Entity::entity_id),
        "the row keeps its state"
    );
}

#[gpui_kit::test]
fn chat_text_fetches_no_remote_images(cx: &mut TestAppContext) {
    // Replies are model output, and the person's text may hold anything:
    // neither Markdown's image syntax nor an HTML `<img>` makes the app fetch.
    use gpui_kit::http_client::{FakeHttpClient, Response};
    use std::sync::{Arc, Mutex};
    let requested = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = requested.clone();
    let client = FakeHttpClient::create(move |request| {
        seen.lock()
            .unwrap_or_else(|e| panic!("the request list: {e}"))
            .push(request.uri().to_string());
        async move { Ok(Response::builder().status(404).body(Default::default())?) }
    });
    cx.update(|cx| cx.set_http_client(client));

    let images = "![x](https://example.invalid/a.png)\n\n\
                  <img src=\"https://example.invalid/b.gif\">\n";
    let earth = agent("Earth");
    let stored = vec![
        message(earth.id, 1, Role::User, images),
        message(earth.id, 2, Role::Assistant, images),
    ];
    let h = reading(cx, &earth, stored);
    for _ in 0..3 {
        frame(cx, h.window);
    }
    assert!(
        drawn(cx, h.window, message_row_id(1)) && drawn(cx, h.window, message_row_id(2)),
        "both rows are drawn"
    );
    let requested = requested
        .lock()
        .unwrap_or_else(|e| panic!("the request list: {e}"))
        .clone();
    assert_eq!(requested, Vec::<String>::new());
}

#[gpui_kit::test]
fn chat_links_open_only_over_http(cx: &mut TestAppContext) {
    // Each reply is just its link, so a click near its row's top-left corner
    // lands on it; the second, which opens, shows that the clicks do.
    let earth = agent("Earth");
    let stored = vec![
        message(earth.id, 1, Role::Assistant, "[f](file:///etc/hosts)"),
        message(
            earth.id,
            2,
            Role::Assistant,
            "[w](https://example.invalid/x)",
        ),
    ];
    let h = reading(cx, &earth, stored);
    let click_row = |cx: &mut TestAppContext, seq: u64| {
        with_window(cx, h.window, |window, cx| {
            window.click_at(message_row_id(seq), point(px(4.), px(8.)), cx);
        });
        frame(cx, h.window);
    };

    click_row(cx, 1);
    assert_eq!(cx.opened_url(), None, "a file link opens nothing");
    click_row(cx, 2);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://example.invalid/x")
    );
}

#[gpui_kit::test]
fn a_streamed_chunk_wakes_the_chat_and_not_the_panes(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    let (agents_pane, intents_pane, settings_pane) = h.shell.read_with(cx, |shell, _| {
        (
            agents_pane(shell),
            intents_pane(shell),
            shell.settings_pane().clone(),
        )
    });
    let chat = h.view(cx, earth.id);

    let panes = Rc::new(Cell::new(0usize));
    let chat_wakes = Rc::new(Cell::new(0usize));
    let _subs = cx.update(|cx| {
        let (a, i, s, c) = (
            panes.clone(),
            panes.clone(),
            panes.clone(),
            chat_wakes.clone(),
        );
        vec![
            cx.observe(&agents_pane, move |_, _| a.set(a.get() + 1)),
            cx.observe(&intents_pane, move |_, _| i.set(i.get() + 1)),
            cx.observe(&settings_pane, move |_, _| s.set(s.get() + 1)),
            cx.observe(&chat, move |_, _| c.set(c.get() + 1)),
        ]
    });

    text(&reply, "Hi");
    cx.run_until_parked();
    assert!(chat_wakes.get() > 0, "the chat wakes for its reply");
    assert_eq!(panes.get(), 0, "no pane wakes for a reply's chunk");
}

#[gpui_kit::test]
fn the_persons_message_paints_your_messages_colours(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![message(earth.id, 1, Role::User, "first")]);
    let native = dark_native();
    let bubble = native.regions.get(Part::MessageBackground).unwrap();
    assert_eq!(bubble, native.colors["muted"], "today's muted bubble");
    let painted = with_window(cx, h.window, |window, _| {
        // The bubble sits at the row's trailing edge; its text is no quad.
        let row = window.find(message_row_id(1)).bounds();
        painted_at(window, point(row.right() - px(4.), row.center().y))
    });
    assert_eq!(painted, Background::from(srgb_to_hsla(bubble)));
}

#[gpui_kit::test]
fn the_person_s_ask_and_plan_messages_are_marked(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let stored = vec![
        message_as(earth.id, 1, "What does it do?", TurnMode::Ask),
        message(earth.id, 2, Role::Assistant, "It counts."),
        message_as(earth.id, 3, "Count to three.", TurnMode::Agent),
        message(earth.id, 4, Role::Assistant, "Done."),
        message_as(earth.id, 5, "How would you count on?", TurnMode::Plan),
        message(earth.id, 6, Role::Assistant, "Like this."),
    ];
    let h = reading(cx, &earth, stored);
    assert_eq!(
        label_of(cx, h.window, mode_mark_id(1)).as_deref(),
        Some("Ask")
    );
    assert_eq!(
        label_of(cx, h.window, mode_mark_id(5)).as_deref(),
        Some("Plan")
    );
    assert!(
        drawn(cx, h.window, message_row_id(3)),
        "the Agent message is drawn"
    );
    assert!(
        !drawn(cx, h.window, mode_mark_id(3)),
        "the Agent message is marked"
    );
}

/// Row `top`'s and row `below`'s tops, `top` drawn above `below`.
fn above(cx: &mut TestAppContext, window: WindowHandle<Root>, top: u64, below: u64) {
    with_window(cx, window, |window, _| {
        let top_row = window.try_find(message_row_id(top)).map(|row| row.bounds());
        let below_row = window
            .try_find(message_row_id(below))
            .map(|row| row.bounds());
        assert!(
            top_row.is_some() && below_row.is_some(),
            "rows {top} and {below} are drawn"
        );
        if let (Some(top_row), Some(below_row)) = (top_row, below_row) {
            assert!(
                top_row.origin.y < below_row.origin.y,
                "row {top} is above row {below}"
            );
        }
    });
}

/// A made-up sentence of a sandbox's, drawn muted.
const SANDBOX_SAID: &str = "Mercury's sandbox kept one file outside its folder.";

/// Made-up sentences of an error notice and of one of another severity.
const STOPPED_SAID: &str = "Mercury's sandbox stopped.";
const OTHER_SAID: &str = "Mercury's sandbox moved.";

#[gpui_kit::test]
fn a_warning_or_error_notice_is_marked_and_an_info_or_other_one_muted(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let stored = vec![
        message_as(earth.id, 1, "What does it do?", TurnMode::Ask),
        message(earth.id, 2, Role::Assistant, "It counts."),
        notice(earth.id, 3, KEY_SOURCE_NOTICE, NoticeSeverity::Warning),
        message(earth.id, 4, Role::User, "Count on."),
        message(earth.id, 5, Role::Assistant, "Four."),
        notice(earth.id, 6, SANDBOX_SAID, NoticeSeverity::Info),
        notice(earth.id, 7, STOPPED_SAID, NoticeSeverity::Error),
        notice(earth.id, 8, OTHER_SAID, NoticeSeverity::Other),
    ];
    let h = reading(cx, &earth, stored);
    above(cx, h.window, 2, 3);
    above(cx, h.window, 3, 4);
    above(cx, h.window, 5, 6);
    for (seq, said, marked) in [
        (3, KEY_SOURCE_NOTICE, true),
        (6, SANDBOX_SAID, false),
        (7, STOPPED_SAID, true),
        (8, OTHER_SAID, false),
    ] {
        assert_eq!(
            label_of(cx, h.window, notice_text_id(seq)).as_deref(),
            Some(said)
        );
        assert_eq!(
            drawn(cx, h.window, notice_mark_id(seq)),
            marked,
            "notice {seq} is marked: {marked}"
        );
    }
    assert!(
        h.state_of(cx, earth.id, 3).is_none(),
        "a notice has no text state"
    );
    let (long, short) = with_window(cx, h.window, |window, _| {
        (
            window.find(message_row_id(3)).bounds(),
            window.find(message_row_id(6)).bounds(),
        )
    });
    assert!(
        long.size.height >= short.size.height * 2.,
        "the long sentence wraps onto more lines: {long:?}, {short:?}"
    );
}

#[gpui_kit::test]
fn the_settings_key_notice_is_drawn_after_a_failed_turn(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "look"));
    h.fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, "look"),
            message(
                earth.id,
                2,
                Role::Assistant,
                "Not logged in · Please run /login",
            ),
            notice(earth.id, 3, SETTINGS_KEY_NOTICE, NoticeSeverity::Warning),
        ],
    );
    let sent = reply.unbounded_send(Ok(ReplyChunk::Error(
        "The agent stopped unexpectedly.".to_owned(),
    )));
    assert!(sent.is_ok(), "the reply's stream is still read");
    finish(&reply);
    frame(cx, h.window);
    assert!(h.turn_ended(), "the read settled the turn");
    above(cx, h.window, 1, 2);
    above(cx, h.window, 2, 3);
    assert_eq!(
        label_of(cx, h.window, notice_text_id(3)).as_deref(),
        Some(SETTINGS_KEY_NOTICE)
    );
    assert!(
        drawn(cx, h.window, notice_mark_id(3)),
        "the warning is marked"
    );
}

#[gpui_kit::test]
fn a_notice_stored_mid_turn_is_drawn_in_its_place_once_the_turn_ends(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    let reply = h.fake.reply();
    assert!(h.send(cx, earth.id, "hello"));
    text(&reply, "Hi");
    let rows = vec![
        message(earth.id, 1, Role::User, "hello"),
        notice(earth.id, 2, SANDBOX_SAID, NoticeSeverity::Info),
        message(earth.id, 3, Role::Assistant, "Hi"),
    ];
    h.fake.store(earth.id, rows.clone());
    for row in rows {
        h.append(cx, row);
    }
    assert!(
        !drawn(cx, h.window, message_row_id(2)),
        "held while the turn runs"
    );
    assert!(drawn(cx, h.window, CHAT_LIVE_ID), "the live reply is drawn");

    finish(&reply);
    frame(cx, h.window);
    assert!(h.turn_ended(), "the read settled the turn");
    above(cx, h.window, 1, 2);
    above(cx, h.window, 2, 3);
    assert!(!drawn(cx, h.window, CHAT_LIVE_ID), "the live reply is gone");
}

#[gpui_kit::test]
fn a_late_agent_updated_keeps_the_row_in_step(cx: &mut TestAppContext) {
    let earth = agent("Earth");
    let h = reading(cx, &earth, vec![]);
    h.act(cx, Action::ProgramsLoaded(programs_with_models()));
    let row = |cx: &mut TestAppContext| {
        (
            label_of(cx, h.window, COMPOSER_MODEL_ID),
            label_of(cx, h.window, COMPOSER_EFFORT_ID),
        )
    };
    assert_eq!(
        row(cx),
        (
            Some("Default".to_owned()),
            Some("Default thinking".to_owned())
        )
    );
    let updated = Agent {
        model: Some("haiku".to_owned()),
        effort: Some(Effort::Low),
        ..earth.clone()
    };
    let action = h.event(EventKind::AgentUpdated(updated));
    h.act(cx, action);
    assert_eq!(
        row(cx),
        (
            Some("Claude Haiku".to_owned()),
            Some("Low thinking".to_owned())
        )
    );
}
