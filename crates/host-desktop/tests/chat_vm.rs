//! The chat's transcript and its texts (`chat_vm`): which stored messages
//! are drawn while the chat's own reply streams beside them, how a turn of
//! the chat is settled by a read, the `seq` up to which the transcript holds
//! every message, the sentences the chat says, and the composer's model and
//! thinking menus and the header that follows them. Pure, but for one
//! headless parse of the person's own markdown (`#[gpui_kit::test]`).
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::chat::{message, message_as, notice, tool_call};
use common::programs::{entry_of, programs_with_models};
use common::ui::agent;
use gpui_kit::component::text::TextViewState;
use gpui_kit::{AppContext as _, TestAppContext};
use helmsmith_desktop_app::app::chat_vm::{
    effort_label, effort_menu, empty_lines, given_back, header_detail, mine_markdown, mode_label,
    mode_meaning, model_menu, offered_modes, opening_mode, placeholder, program_effort_menu,
    program_model_menu, send_allowed, status_sentence, ChatItem, Menu, Settled, Transcript, LOST,
    NO_ANSWER, SEND_LABEL, STILL_WORKING, WORKING,
};
use helmsmith_desktop_app::app::programs_vm::ProgramWarning;
use helmsmith_protocol::agent::{
    Agent, AgentProgram, AgentState, ChatMessage, Effort, Isolation, Role, TurnMode,
    KEY_SOURCE_NOTICE, SETTINGS_KEY_NOTICE,
};
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::{AgentDefaults, ProgramDefaults};
use helmsmith_protocol::parts::NoticeSeverity;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::sandbox::{AgentSandbox, SandboxKind};

fn user(seq: u64, text: &str) -> ChatMessage {
    message(AgentId::new(), seq, Role::User, text)
}

fn reply(seq: u64, text: &str) -> ChatMessage {
    message(AgentId::new(), seq, Role::Assistant, text)
}

fn tool(seq: u64) -> ChatMessage {
    message(AgentId::new(), seq, Role::Tool, "Read src/lib.rs")
}

fn mine(seq: u64, text: &str) -> ChatItem<'_> {
    ChatItem::Mine {
        seq: Some(seq),
        text,
    }
}

fn pending(text: &str) -> ChatItem<'_> {
    ChatItem::Mine { seq: None, text }
}

fn stored(seq: u64, text: &str) -> ChatItem<'_> {
    ChatItem::Reply { seq, text }
}

fn live(text: &str) -> ChatItem<'_> {
    ChatItem::Live { text }
}

/// A transcript whose turn sent `text` and got no answer: its stream never
/// opened.
fn unanswered(text: &str) -> Transcript {
    let mut transcript = Transcript::default();
    transcript.begin_turn(text.to_owned());
    transcript.stream_ended();
    transcript
}

#[test]
fn the_transcript_orders_by_seq_and_keeps_each_message_once() {
    let mut transcript = Transcript::default();
    transcript.take(vec![user(3, "three")]);
    transcript.take(vec![user(1, "one")]);
    transcript.take(vec![reply(2, "two")]);
    assert_eq!(transcript.take(vec![reply(2, "two")]), Vec::<u64>::new());
    assert_eq!(
        transcript.items(),
        vec![mine(1, "one"), stored(2, "two"), mine(3, "three")]
    );

    let read = vec![
        user(1, "one"),
        reply(2, "two"),
        user(3, "three"),
        reply(4, "four"),
    ];
    assert_eq!(transcript.take_read(0, read), vec![4]);
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "one"),
            stored(2, "two"),
            mine(3, "three"),
            stored(4, "four"),
        ]
    );
}

#[test]
fn whole_through_follows_reads_and_events_with_no_gap() {
    let mut transcript = Transcript::default();
    assert_eq!(transcript.whole_through(), 0);
    // A first read failed, then an event came.
    transcript.take(vec![reply(7, "seven")]);
    assert_eq!(transcript.whole_through(), 0);

    let first = (1..=7).map(|seq| reply(seq, "text")).collect();
    transcript.take_read(0, first);
    assert_eq!(transcript.whole_through(), 7);
    transcript.take(vec![reply(8, "eight")]);
    assert_eq!(transcript.whole_through(), 8);
    // A gap: 9 has not come.
    transcript.take(vec![reply(10, "ten")]);
    assert_eq!(transcript.whole_through(), 8);
    // The read fills the gap and the mark rises over the held 10.
    transcript.take_read(8, vec![reply(9, "nine")]);
    assert_eq!(transcript.whole_through(), 10);
    transcript.take_read(10, Vec::new());
    assert_eq!(transcript.whole_through(), 10);

    let mut tail = Transcript::default();
    tail.take_tail((901..=1000).map(|seq| reply(seq, "text")).collect());
    assert_eq!(tail.whole_through(), 1000);

    // The agent's first message, taken by an event, is held whole.
    let mut first = Transcript::default();
    first.take(vec![reply(1, "one")]);
    assert_eq!(first.whole_through(), 1);

    // The tail rises over what events brought while it was read.
    let mut tail = Transcript::default();
    tail.take(vec![reply(1001, "text")]);
    tail.take_tail((901..=1000).map(|seq| reply(seq, "text")).collect());
    assert_eq!(tail.whole_through(), 1001);

    // A tail never lowers the mark.
    let mut read = Transcript::default();
    read.take_read(10, Vec::new());
    read.take_tail(vec![reply(3, "text"), reply(4, "text")]);
    assert_eq!(read.whole_through(), 10);
}

#[test]
fn a_claimed_message_is_noted() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    assert_eq!(transcript.pending_text(), Some("hi"));
    assert_eq!(transcript.claimed(), None);

    transcript.take(vec![user(3, "hi")]);
    assert_eq!(transcript.pending_text(), None);
    assert_eq!(transcript.claimed(), Some(3));
}

#[test]
fn only_a_send_never_taken_is_unsettled() {
    let mut never_opened = Transcript::default();
    never_opened.begin_turn("hi".to_owned());
    assert_eq!(never_opened.unsettled_text(), Some("hi"));
    never_opened.stream_ended();
    assert_eq!(never_opened.unsettled_text(), Some("hi"));

    let mut opened = Transcript::default();
    opened.begin_turn("hi".to_owned());
    opened.stream_opened();
    assert_eq!(opened.unsettled_text(), None);

    let mut seen = Transcript::default();
    seen.begin_turn("hi".to_owned());
    seen.take(vec![user(3, "hi")]);
    assert_eq!(seen.unsettled_text(), None);
}

#[test]
fn tool_messages_are_held_but_are_no_item() {
    let mut transcript = Transcript::default();
    transcript.take(vec![user(1, "look"), tool(2)]);
    assert_eq!(transcript.items(), vec![mine(1, "look")]);
    assert_eq!(transcript.last_seq(), 2);

    transcript.begin_turn("hi".to_owned());
    transcript.take(vec![user(3, "hi"), reply(4, "Looking."), tool(5)]);
    assert_eq!(transcript.held(), vec![4]);
}

/// A made-up sentence of a sandbox's, drawn muted.
const SANDBOX_SAID: &str = "Mercury's sandbox kept one file outside its folder.";

fn noticed(seq: u64, title: &str, severity: NoticeSeverity) -> ChatMessage {
    notice(AgentId::new(), seq, title, severity)
}

fn notice_item(seq: u64, title: &str, severity: NoticeSeverity) -> ChatItem<'_> {
    ChatItem::Notice {
        seq,
        title,
        severity,
    }
}

#[test]
fn a_key_source_notice_is_drawn_after_its_reply() {
    let mut transcript = Transcript::default();
    transcript.take_read(
        0,
        vec![
            user(1, "look"),
            reply(2, "It counts."),
            noticed(3, KEY_SOURCE_NOTICE, NoticeSeverity::Warning),
            user(4, "and then?"),
            reply(5, "It stops."),
            noticed(6, SANDBOX_SAID, NoticeSeverity::Info),
        ],
    );
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "look"),
            stored(2, "It counts."),
            notice_item(3, KEY_SOURCE_NOTICE, NoticeSeverity::Warning),
            mine(4, "and then?"),
            stored(5, "It stops."),
            notice_item(6, SANDBOX_SAID, NoticeSeverity::Info),
        ]
    );
    assert_eq!(
        transcript.notice(3),
        Some((KEY_SOURCE_NOTICE, NoticeSeverity::Warning))
    );
    assert_eq!(transcript.notice(2), None, "a reply is no notice");
}

#[test]
fn the_settings_key_notice_is_drawn_after_a_failed_turn() {
    let failure = "Not logged in · Please run /login";
    let mut transcript = Transcript::default();
    transcript.begin_turn("look".to_owned());
    transcript.stream_opened();
    transcript.stream_ended();
    transcript.take_read(
        0,
        vec![
            user(1, "look"),
            reply(2, failure),
            noticed(3, SETTINGS_KEY_NOTICE, NoticeSeverity::Warning),
        ],
    );
    assert_eq!(transcript.settle(), Settled::Ended);
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "look"),
            stored(2, failure),
            notice_item(3, SETTINGS_KEY_NOTICE, NoticeSeverity::Warning),
        ]
    );
}

/// A notice stored while the chat's turn runs, its rows taken by events as
/// they come (`by_read` false) or by the read after the stream ended.
fn a_notice_mid_turn(by_read: bool) {
    let mut transcript = Transcript::default();
    transcript.take_read(0, vec![user(1, "before"), reply(2, "an answer")]);
    transcript.begin_turn("hi".to_owned());
    transcript.stream_opened();
    let rows = vec![
        user(3, "hi"),
        noticed(4, SANDBOX_SAID, NoticeSeverity::Info),
        reply(5, "Hi"),
    ];
    let running = vec![
        mine(1, "before"),
        stored(2, "an answer"),
        mine(3, "hi"),
        live("Hi"),
    ];
    transcript.push_text("Hi");
    if by_read {
        transcript.stream_ended();
        transcript.take_read(2, rows.clone());
    } else {
        transcript.take(rows.clone());
        assert_eq!(transcript.items(), running, "held while the reply streams");
        transcript.stream_ended();
    }
    assert_eq!(transcript.items(), running, "held until the turn settles");
    assert_eq!(
        transcript.held(),
        vec![5],
        "a held notice needs no text state"
    );

    assert_eq!(transcript.settle(), Settled::Ended);
    let settled = vec![
        mine(1, "before"),
        stored(2, "an answer"),
        mine(3, "hi"),
        notice_item(4, SANDBOX_SAID, NoticeSeverity::Info),
        stored(5, "Hi"),
    ];
    assert_eq!(transcript.items(), settled, "in its place, once");
    assert_eq!(transcript.take_read(5, rows), Vec::<u64>::new());
    assert_eq!(transcript.items(), settled, "read again, still once");
}

#[test]
fn a_notice_taken_mid_turn_is_held_then_drawn_once_in_its_place() {
    a_notice_mid_turn(false);
}

#[test]
fn a_notice_read_after_the_turn_is_held_then_drawn_once_in_its_place() {
    a_notice_mid_turn(true);
}

#[test]
fn another_part_and_a_notice_with_no_title_to_read_are_no_row() {
    let agent = AgentId::new();
    let blank = noticed(3, " \n", NoticeSeverity::Warning);
    let no_title = ChatMessage {
        part: Some(serde_json::json!({"severity": "warning"})),
        ..noticed(4, "a sentence kept as text alone", NoticeSeverity::Warning)
    };
    let no_part = ChatMessage {
        part: None,
        ..noticed(5, "a sentence kept as text alone", NoticeSeverity::Info)
    };
    let mut transcript = Transcript::default();
    transcript.take_read(
        0,
        vec![
            user(1, "look"),
            tool_call(agent, 2),
            blank,
            no_title,
            no_part,
            tool(6),
        ],
    );
    assert_eq!(transcript.items(), vec![mine(1, "look")]);
    for seq in 2..=6 {
        assert_eq!(transcript.notice(seq), None, "row {seq}");
    }
}

#[test]
fn a_notice_whose_severity_does_not_read_is_drawn_as_other() {
    let loud = ChatMessage {
        part: Some(serde_json::json!({
            "title": SANDBOX_SAID,
            "severity": "loud",
            "_meta": {"source": "sandbox", "more": false},
        })),
        ..noticed(1, SANDBOX_SAID, NoticeSeverity::Warning)
    };
    let mut transcript = Transcript::default();
    transcript.take(vec![loud]);
    assert_eq!(
        transcript.items(),
        vec![notice_item(1, SANDBOX_SAID, NoticeSeverity::Other)]
    );
}

#[test]
fn a_sent_message_shows_as_mine_until_the_stored_one_comes() {
    let mut transcript = Transcript::default();
    transcript.take_read(0, vec![user(1, "before"), reply(2, "an answer")]);
    transcript.begin_turn("hi".to_owned());
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "before"),
            stored(2, "an answer"),
            pending("hi"),
            live("")
        ]
    );

    transcript.take(vec![user(3, "hi")]);
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "before"),
            stored(2, "an answer"),
            mine(3, "hi"),
            live("")
        ]
    );
}

#[test]
fn a_later_user_message_with_other_text_is_not_ours() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    transcript.take(vec![user(3, "from elsewhere")]);
    assert_eq!(
        transcript.items(),
        vec![mine(3, "from elsewhere"), pending("hi"), live("")]
    );
    assert_eq!(transcript.claimed(), None);
    assert_eq!(transcript.pending_text(), Some("hi"));
}

#[test]
fn stored_replies_of_the_running_turn_are_held_until_it_settles() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    transcript.take(vec![user(3, "hi"), reply(4, "Hi")]);
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("")]);
    assert_eq!(transcript.held(), vec![4]);

    transcript.push_text("Hi");
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("Hi")]);

    transcript.stream_opened();
    transcript.stream_ended();
    assert!(transcript.is_settling());
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("Hi")]);

    assert_eq!(transcript.settle(), Settled::Ended);
    assert_eq!(transcript.items(), vec![mine(3, "hi"), stored(4, "Hi")]);
    assert_eq!(transcript.held(), Vec::<u64>::new());
    assert_eq!(transcript.live_text(), None);
}

#[test]
fn a_held_reply_s_text_is_read_by_its_seq() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    transcript.take(vec![user(3, "hi"), reply(4, "Hi")]);
    assert_eq!(transcript.held(), vec![4]);
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("")]);
    assert_eq!(transcript.text(4), Some("Hi"));
    assert_eq!(transcript.text(5), None);
}

#[test]
fn a_reply_stored_before_the_user_s_own_message_is_still_held() {
    let mut transcript = Transcript::default();
    transcript.begin_turn("hi".to_owned());
    transcript.stream_opened();
    transcript.take(vec![reply(4, "Hi")]);
    assert_eq!(transcript.items(), vec![pending("hi"), live("")]);

    transcript.take(vec![user(3, "hi")]);
    transcript.push_text("Hi");
    assert_eq!(transcript.items(), vec![mine(3, "hi"), live("Hi")]);

    transcript.stream_ended();
    assert_eq!(transcript.settle(), Settled::Ended);
    assert_eq!(transcript.items(), vec![mine(3, "hi"), stored(4, "Hi")]);
}

#[test]
fn replies_from_before_the_turn_stay_drawn() {
    let mut transcript = Transcript::default();
    transcript.take_read(0, vec![user(1, "first"), reply(2, "an earlier reply")]);
    transcript.begin_turn("hi".to_owned());
    transcript.stream_opened();
    transcript.take(vec![user(3, "hi"), reply(4, "the new reply")]);
    assert_eq!(
        transcript.items(),
        vec![
            mine(1, "first"),
            stored(2, "an earlier reply"),
            mine(3, "hi"),
            live("")
        ]
    );
    assert_eq!(transcript.held(), vec![4]);
    assert_eq!(transcript.turn_after(), Some(2));
}

#[test]
fn a_refused_turn_gives_its_text_back_and_leaves_no_trace() {
    let mut transcript = Transcript::default();
    transcript.take_read(0, vec![user(1, "first"), reply(2, "an earlier reply")]);
    transcript.begin_turn("hi".to_owned());

    assert_eq!(
        transcript.refuse_turn(),
        Some(Settled::GaveBack("hi".to_owned()))
    );
    assert_eq!(
        transcript.items(),
        vec![mine(1, "first"), stored(2, "an earlier reply")]
    );
    assert!(!transcript.is_streaming());
    assert!(!transcript.is_settling());
    assert_eq!(transcript.live_text(), None);
    assert_eq!(transcript.turn_after(), None);
    assert_eq!(transcript.pending_text(), None);
    assert_eq!(transcript.unsettled_text(), None);
}

#[test]
fn an_unanswered_turn_is_settled_by_what_the_read_found() {
    let transcript = unanswered("hi");
    assert_eq!(transcript.items(), vec![pending("hi")]);
    assert!(transcript.is_settling());

    let mut found = unanswered("hi");
    found.take_read(0, vec![user(3, "hi")]);
    assert_eq!(found.settle(), Settled::Ended);
    assert_eq!(found.items(), vec![mine(3, "hi")]);

    let mut nothing = unanswered("hi");
    nothing.take_read(0, Vec::new());
    assert_eq!(nothing.settle(), Settled::GaveBack("hi".to_owned()));
    assert_eq!(nothing.items(), Vec::<ChatItem<'_>>::new());
    assert_eq!(nothing.live_text(), None);

    let mut other = unanswered("hi");
    other.take_read(0, vec![user(3, "other")]);
    assert_eq!(other.settle(), Settled::GaveBack("hi".to_owned()));
    assert_eq!(other.items(), vec![mine(3, "other")]);
}

#[test]
fn a_text_the_person_did_not_type_never_goes_back() {
    let mut refused = Transcript::default();
    refused.begin_untyped_turn("go on".to_owned());
    assert_eq!(refused.items(), vec![pending("go on"), live("")]);
    assert_eq!(refused.unsettled_text(), None, "a closing tab keeps it");
    assert_eq!(refused.refuse_turn(), Some(Settled::Dropped));
    assert_eq!(refused.items(), Vec::<ChatItem<'_>>::new());
    assert_eq!(refused.live_text(), None);

    let mut unanswered = Transcript::default();
    unanswered.begin_untyped_turn("go on".to_owned());
    unanswered.stream_ended();
    unanswered.take_read(0, Vec::new());
    assert_eq!(unanswered.settle(), Settled::Dropped);
    assert_eq!(unanswered.items(), Vec::<ChatItem<'_>>::new());

    let mut found = Transcript::default();
    found.begin_untyped_turn("go on".to_owned());
    found.stream_ended();
    found.take_read(0, vec![user(3, "go on")]);
    assert_eq!(found.settle(), Settled::Ended, "the daemon took it");
}

#[test]
fn status_sentences_follow_the_state() {
    let working = "This agent is still working. The reply will appear here when it finishes.";
    assert_eq!(status_sentence(AgentState::Working), Some(working));
    assert_eq!(status_sentence(AgentState::Quiet), Some(working));
    assert_eq!(
        status_sentence(AgentState::Waiting),
        Some("This agent is waiting for input.")
    );
    assert_eq!(
        status_sentence(AgentState::Blocked),
        Some("This agent is blocked.")
    );
    assert_eq!(
        status_sentence(AgentState::Dead),
        Some("This agent stopped unexpectedly.")
    );
    assert_eq!(
        status_sentence(AgentState::Stopped),
        Some("This agent has stopped.")
    );
    assert_eq!(status_sentence(AgentState::Idle), None);
    assert_eq!(status_sentence(AgentState::Done), None);
}

#[test]
fn the_empty_state_names_the_agent_and_its_session() {
    let mut earth = agent("Earth");
    assert_eq!(
        empty_lines(&earth),
        (
            "Say something to Earth.".to_owned(),
            "Its first message starts a session.".to_owned()
        )
    );

    earth.harness_session_id = Some("6ba214dc-1111-2222-3333-444455556666".to_owned());
    assert_eq!(
        empty_lines(&earth),
        (
            "Say something to Earth.".to_owned(),
            "This chat is session 6ba214dc; every message resumes it.".to_owned()
        )
    );
}

#[test]
fn the_header_detail_is_the_program_then_the_defaults() {
    let earth = agent("Earth");
    assert_eq!(header_detail(&earth, None, None), "Claude Code");
    let mut defaults = AgentDefaults::default();
    assert_eq!(header_detail(&earth, Some(&defaults), None), "Claude Code");

    defaults.programs.claude_code = ProgramDefaults {
        model: Some("opus".to_owned()),
        effort: Some(Effort::High),
    };
    assert_eq!(
        header_detail(&earth, Some(&defaults), None),
        "Claude Code · opus · thinking high"
    );
    // Another program's agent shows its own program's defaults.
    let mut mars = agent("Mars");
    mars.program = AgentProgram::Agy;
    assert_eq!(header_detail(&mars, Some(&defaults), None), "agy");

    defaults.programs.claude_code = ProgramDefaults {
        model: None,
        effort: Some(Effort::Max),
    };
    assert_eq!(
        header_detail(&earth, Some(&defaults), None),
        "Claude Code · thinking max"
    );
}

#[test]
fn the_header_detail_begins_with_a_warned_program_s_words() {
    let mut defaults = AgentDefaults::default();
    defaults.programs.agy = ProgramDefaults {
        model: Some("gemini-test".to_owned()),
        effort: Some(Effort::High),
    };
    let mut mars = agent("Mars");
    mars.program = AgentProgram::Agy;
    assert_eq!(
        header_detail(&mars, Some(&defaults), Some(ProgramWarning::Held)),
        "agy (held) · gemini-test · thinking high"
    );
    let mut venus = agent("Venus");
    venus.program = AgentProgram::Codex;
    assert_eq!(
        header_detail(&venus, None, Some(ProgramWarning::CannotRun)),
        "Codex (cannot run)"
    );
    // A program that is fine reads its name alone, as line 1 draws it.
    assert_eq!(
        header_detail(&mars, Some(&defaults), None),
        "agy · gemini-test · thinking high"
    );
}

/// Agent defaults whose Claude Code entry names `model` and `effort`.
fn runtime(model: Option<&str>, effort: Option<Effort>) -> AgentDefaults {
    let mut defaults = AgentDefaults::default();
    defaults.programs.claude_code = ProgramDefaults {
        model: model.map(str::to_owned),
        effort,
    };
    defaults
}

/// A menu's items' texts, top to bottom.
fn texts<T>(menu: &Menu<T>) -> Vec<&str> {
    menu.items.iter().map(|(_, text)| text.as_str()).collect()
}

/// A menu's first item's text.
fn first_text<T>(menu: Option<Menu<T>>) -> Option<String> {
    menu.and_then(|menu| menu.items.into_iter().next())
        .map(|(_, text)| text)
}

#[test]
fn the_model_menu_starts_with_the_runtime_s_default() {
    let earth = agent("Earth");
    let claude_code = entry_of(&programs_with_models(), AgentProgram::ClaudeCode);
    let menu = model_menu(
        &earth,
        Some(&claude_code),
        Some(&runtime(Some("opus"), None)),
    )
    .unwrap_or_else(|| panic!("a Claude Code agent has no model menu"));
    assert_eq!(
        texts(&menu),
        [
            "Default (Claude Opus)",
            "Claude Opus",
            "Claude Sonnet",
            "Claude Haiku",
            "Claude Opus · 1M context",
            "Claude Sonnet · 1M context",
        ]
    );
    let values: Vec<Option<&str>> = menu
        .items
        .iter()
        .map(|(value, _)| value.as_deref())
        .collect();
    assert_eq!(
        values,
        [
            None,
            Some("opus"),
            Some("sonnet"),
            Some("haiku"),
            Some("opus[1m]"),
            Some("sonnet[1m]"),
        ]
    );
    assert_eq!(
        (menu.shown.as_str(), menu.chosen),
        ("Default (Claude Opus)", None)
    );

    let first = |defaults: Option<&AgentDefaults>| {
        first_text(model_menu(&earth, Some(&claude_code), defaults))
    };
    assert_eq!(
        first(Some(&runtime(Some("opus[1m]"), None))).as_deref(),
        Some("Default (Claude Opus · 1M context)"),
        "the runtime's model as its own row reads, so it differs from opus"
    );
    assert_eq!(
        first(Some(&runtime(Some("claude-opus-5-5"), None))).as_deref(),
        Some("Default (claude-opus-5-5)"),
        "a runtime model outside the list"
    );
    assert_eq!(
        first(Some(&runtime(None, Some(Effort::High)))).as_deref(),
        Some("Default"),
        "no runtime model"
    );
    assert_eq!(first(None).as_deref(), Some("Default"), "no defaults");

    let mut unlisted = claude_code.clone();
    unlisted.models.clear();
    assert_eq!(
        model_menu(&earth, Some(&unlisted), None),
        None,
        "no model listed and none stored"
    );
    assert_eq!(model_menu(&earth, None, None), None, "no programs status");
}

#[test]
fn a_stored_model_outside_the_list_shows_as_itself() {
    let claude_code = entry_of(&programs_with_models(), AgentProgram::ClaudeCode);
    let defaults = runtime(Some("opus"), None);
    let earth = Agent {
        model: Some("claude-opus-5-5".to_owned()),
        ..agent("Earth")
    };
    let menu = model_menu(&earth, Some(&claude_code), Some(&defaults))
        .unwrap_or_else(|| panic!("an agent with a model of its own has no model menu"));
    assert_eq!(menu.shown, "claude-opus-5-5");
    assert_eq!(menu.chosen.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(menu.items.len(), 7, "the list, then the stored model");
    assert_eq!(
        menu.items.last(),
        Some(&(
            Some("claude-opus-5-5".to_owned()),
            "claude-opus-5-5".to_owned()
        )),
        "the stored model is the last item"
    );

    let listed = Agent {
        model: Some("sonnet".to_owned()),
        ..agent("Mercury")
    };
    let menu = model_menu(&listed, Some(&claude_code), Some(&defaults))
        .unwrap_or_else(|| panic!("an agent with a listed model has no model menu"));
    assert_eq!(
        (menu.shown.as_str(), menu.items.len()),
        ("Claude Sonnet", 6),
        "a listed model is its item"
    );

    let menu = model_menu(&earth, None, None)
        .unwrap_or_else(|| panic!("a stored model with no list hides the menu"));
    assert_eq!(texts(&menu), ["Default", "claude-opus-5-5"]);
}

#[test]
fn the_thinking_menu_is_hidden_for_a_program_without_levels() {
    let status = programs_with_models();
    let defaults = runtime(Some("opus"), Some(Effort::High));
    let mars = Agent {
        program: AgentProgram::Agy,
        ..agent("Mars")
    };
    let agy = entry_of(&status, AgentProgram::Agy);
    assert_eq!(effort_menu(&mars, Some(&agy), Some(&defaults)), None, "agy");
    let earth = agent("Earth");
    assert_eq!(
        effort_menu(&earth, None, Some(&defaults)),
        None,
        "no programs status"
    );

    let claude_code = entry_of(&status, AgentProgram::ClaudeCode);
    let menu = effort_menu(&earth, Some(&claude_code), Some(&defaults))
        .unwrap_or_else(|| panic!("a Claude Code agent has no thinking menu"));
    assert_eq!(
        texts(&menu),
        [
            "Default (High thinking)",
            "Low thinking",
            "Medium thinking",
            "High thinking",
            "Extra high thinking",
            "Max thinking",
        ]
    );
    let values: Vec<Option<Effort>> = menu.items.iter().map(|(value, _)| *value).collect();
    let mut every = vec![None];
    every.extend(Effort::ALL.map(Some));
    assert_eq!(values, every);
    assert_eq!(
        (menu.shown.as_str(), menu.chosen),
        ("Default (High thinking)", None)
    );
    assert_eq!(
        first_text(effort_menu(
            &earth,
            Some(&claude_code),
            Some(&runtime(Some("opus"), None))
        ))
        .as_deref(),
        Some("Default thinking"),
        "no runtime level"
    );
    assert_eq!(
        first_text(effort_menu(&earth, Some(&claude_code), None)).as_deref(),
        Some("Default thinking"),
        "no defaults"
    );

    let venus = Agent {
        effort: Some(Effort::Xhigh),
        ..agent("Venus")
    };
    let menu = effort_menu(&venus, Some(&claude_code), Some(&defaults))
        .unwrap_or_else(|| panic!("an agent with a level of its own has no thinking menu"));
    assert_eq!(
        (menu.shown.as_str(), menu.chosen),
        ("Extra high thinking", Some(Effort::Xhigh))
    );

    // A program that lists two levels, and an agent on a third.
    let mut two = claude_code.clone();
    two.efforts = vec![Effort::Low, Effort::High];
    let jupiter = Agent {
        effort: Some(Effort::Max),
        ..agent("Jupiter")
    };
    let menu = effort_menu(&jupiter, Some(&two), Some(&defaults))
        .unwrap_or_else(|| panic!("an agent on an unlisted level has no thinking menu"));
    assert_eq!(
        texts(&menu),
        [
            "Default (High thinking)",
            "Low thinking",
            "High thinking",
            "Max thinking"
        ],
        "the stored level after the program's"
    );
    assert_eq!(
        (menu.shown.as_str(), menu.chosen),
        ("Max thinking", Some(Effort::Max)),
        "the button shows the stored level"
    );
    assert_eq!(
        Effort::ALL.map(effort_label),
        ["Low", "Medium", "High", "Extra high", "Max"]
    );
}

#[test]
fn the_composer_s_menus_are_the_program_s_menus() {
    let status = programs_with_models();
    let claude_code = entry_of(&status, AgentProgram::ClaudeCode);
    let defaults = runtime(Some("opus"), Some(Effort::High));
    // A runtime that names a model of each program: a menu built for the
    // wrong program reads the wrong default.
    let mut both = defaults.clone();
    both.programs.agy = ProgramDefaults {
        model: Some("gemini-test".to_owned()),
        effort: None,
    };
    let agents = [
        Agent {
            model: Some("sonnet".to_owned()),
            effort: Some(Effort::Low),
            ..agent("Earth")
        },
        Agent {
            model: Some("claude-opus-5-5".to_owned()),
            effort: Some(Effort::Max),
            ..agent("Mars")
        },
        agent("Mercury"),
        Agent {
            program: AgentProgram::Agy,
            model: Some("gemini-other".to_owned()),
            ..agent("Venus")
        },
    ];
    for agent in &agents {
        // Each agent's own program's entry, as the composer passes it.
        let entry = entry_of(&status, agent.program);
        for defaults in [None, Some(&defaults), Some(&both)] {
            assert_eq!(
                model_menu(agent, Some(&entry), defaults),
                program_model_menu(
                    agent.program,
                    agent.model.as_deref(),
                    Some(&entry),
                    defaults
                ),
                "{}'s models",
                agent.name
            );
            assert_eq!(
                effort_menu(agent, Some(&entry), defaults),
                program_effort_menu(agent.program, agent.effort, Some(&entry), defaults),
                "{}'s thinking levels",
                agent.name
            );
        }
    }

    // A program's own menus, with no agent.
    let menu = program_model_menu(
        AgentProgram::ClaudeCode,
        Some("sonnet"),
        Some(&claude_code),
        Some(&defaults),
    )
    .unwrap_or_else(|| panic!("Claude Code has no model menu"));
    assert_eq!(
        (menu.shown.as_str(), menu.chosen.as_deref()),
        ("Claude Sonnet", Some("sonnet"))
    );
    assert_eq!(texts(&menu).first().copied(), Some("Default (Claude Opus)"));
    let menu = program_effort_menu(
        AgentProgram::ClaudeCode,
        None,
        Some(&claude_code),
        Some(&defaults),
    )
    .unwrap_or_else(|| panic!("Claude Code has no thinking menu"));
    assert_eq!(
        (menu.shown.as_str(), menu.chosen),
        ("Default (High thinking)", None)
    );
    // The program picks the runtime's defaults: these name none for agy.
    let agy = entry_of(&status, AgentProgram::Agy);
    assert_eq!(
        first_text(program_model_menu(
            AgentProgram::Agy,
            None,
            Some(&agy),
            Some(&defaults)
        ))
        .as_deref(),
        Some("Default")
    );
    assert_eq!(
        program_effort_menu(AgentProgram::Agy, None, Some(&agy), Some(&defaults)),
        None,
        "agy lists no thinking level"
    );
    assert_eq!(
        program_model_menu(AgentProgram::ClaudeCode, None, None, None),
        None,
        "no model listed and none chosen"
    );
}

#[test]
fn the_header_follows_the_agent_s_own_choice() {
    let defaults = runtime(Some("opus"), Some(Effort::High));
    let earth = Agent {
        model: Some("sonnet".to_owned()),
        ..agent("Earth")
    };
    assert_eq!(
        header_detail(&earth, Some(&defaults), None),
        "Claude Code · sonnet · thinking high"
    );
    let mercury = Agent {
        effort: Some(Effort::Low),
        ..agent("Mercury")
    };
    assert_eq!(
        header_detail(&mercury, Some(&defaults), None),
        "Claude Code · opus · thinking low"
    );
    assert_eq!(
        header_detail(&earth, None, None),
        "Claude Code · sonnet",
        "with no defaults"
    );
}

/// One program's entry of a programs status, made up: `modes` as listed, or
/// no `modes` member at all (`None`), as a daemon that lists none answers.
fn program_entry(program: &str, modes: Option<&[TurnMode]>) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "program": program, "plugin_id": null, "name": program, "command": null,
        "state": "ok", "path": null, "version": null, "minimum": null,
        "installable": false, "install_url": null, "message": null, "checked_at": null
    });
    if let Some(modes) = modes {
        entry["modes"] = serde_json::to_value(modes)
            .unwrap_or_else(|e| panic!("the modes of a status entry: {e}"));
    }
    entry
}

/// A programs status with a Claude Code entry listing `claude_code`'s modes
/// and an agy entry listing Agent.
fn listing(claude_code: Option<&[TurnMode]>) -> ProgramsStatus {
    serde_json::from_value(serde_json::json!({
        "programs": [
            program_entry("claude_code", claude_code),
            program_entry("agy", Some(&[TurnMode::Agent])),
        ],
        "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
    }))
    .unwrap_or_else(|e| panic!("a programs status: {e}"))
}

fn in_sandbox(provider: SandboxKind) -> Agent {
    Agent {
        sandbox: Some(AgentSandbox {
            provider,
            policy: None,
        }),
        ..agent("Earth")
    }
}

#[test]
fn the_offered_modes_follow_the_program_and_the_sandbox() {
    use TurnMode::{Agent as Work, Ask, Plan};
    // Listed in another order, offered in the composer's.
    let three = listing(Some(&[Work, Plan, Ask]));
    let earth = agent("Earth");
    assert_eq!(offered_modes(&earth, Some(&three)), [Ask, Plan, Work]);
    let mars = Agent {
        program: AgentProgram::Agy,
        ..agent("Mars")
    };
    assert_eq!(offered_modes(&mars, Some(&three)), [Work], "agy");
    let venus = Agent {
        program: AgentProgram::Codex,
        ..agent("Venus")
    };
    assert_eq!(offered_modes(&venus, Some(&three)), [Work], "no entry");
    assert_eq!(offered_modes(&earth, None), [Work], "no status");
    assert_eq!(
        offered_modes(&earth, Some(&listing(None))),
        [Work],
        "an older daemon's entry lists no modes"
    );
    assert_eq!(
        offered_modes(&in_sandbox(SandboxKind::StrandsBox), Some(&three)),
        [Work],
        "Strands Box"
    );
    assert_eq!(
        offered_modes(&in_sandbox(SandboxKind::DockerSandboxes), Some(&three)),
        [Ask, Plan, Work],
        "Docker Sandboxes"
    );
    let in_a_container = Agent {
        isolation: Isolation::Container,
        ..agent("Mercury")
    };
    assert_eq!(
        offered_modes(&in_a_container, Some(&three)),
        [Ask, Plan, Work],
        "a container"
    );
    assert_eq!(
        offered_modes(&earth, Some(&listing(Some(&[Ask, Plan])))),
        [Ask, Plan, Work],
        "Agent is offered even when an entry leaves it out"
    );
}

#[test]
fn the_opening_mode_is_the_last_used_else_ask_for_new_agent_else_agent_for_an_intent() {
    let all = TurnMode::ALL;
    let earth = agent("Earth");
    let mercury = Agent {
        intent_id: Some(IntentId::new()),
        ..agent("Mercury")
    };
    assert_eq!(
        opening_mode(&earth, Some(TurnMode::Plan), &all),
        TurnMode::Plan
    );
    assert_eq!(opening_mode(&earth, None, &all), TurnMode::Ask);
    assert_eq!(opening_mode(&mercury, None, &all), TurnMode::Agent);
    let agent_only = [TurnMode::Agent];
    assert_eq!(
        opening_mode(&earth, Some(TurnMode::Plan), &agent_only),
        TurnMode::Agent
    );
    assert_eq!(opening_mode(&earth, None, &agent_only), TurnMode::Agent);
}

#[test]
fn the_last_user_mode_reads_the_person_s_last_stored_message() {
    let id = AgentId::new();
    let mut transcript = Transcript::default();
    transcript.take(vec![
        message_as(id, 1, "plan it", TurnMode::Plan),
        reply(2, "A plan"),
        user(3, "and now?"),
    ]);
    assert_eq!(transcript.last_user_mode(), Some(TurnMode::Agent));
    assert_eq!(transcript.mode_of(1), Some(TurnMode::Plan));
    assert_eq!(transcript.mode_of(3), None, "stored with no mode");

    let mut replies = Transcript::default();
    replies.take(vec![reply(1, "Hello"), reply(2, "Still here")]);
    assert_eq!(replies.last_user_mode(), None);
}

#[test]
fn sending_is_allowed_only_with_text_and_a_free_connected_agent() {
    assert!(!send_allowed("", false, AgentState::Idle, true));
    assert!(!send_allowed("   ", false, AgentState::Idle, true));
    assert!(!send_allowed("hi", true, AgentState::Idle, true));
    for state in [AgentState::Working, AgentState::Quiet, AgentState::Stopped] {
        assert!(!send_allowed("hi", false, state, true), "{state:?}");
    }
    assert!(!send_allowed("hi", false, AgentState::Idle, false));

    for state in [
        AgentState::Idle,
        AgentState::Done,
        AgentState::Waiting,
        AgentState::Blocked,
        AgentState::Dead,
    ] {
        assert!(send_allowed("hi", false, state, true), "{state:?}");
    }
}

#[gpui_kit::test]
fn a_user_s_line_breaks_are_kept(cx: &mut TestAppContext) {
    assert_eq!(mine_markdown("a\nb"), "a  \nb");
    assert_eq!(mine_markdown("a\n\nb"), "a\n\nb");
    let fenced = "```\nx\ny\n```";
    assert_eq!(mine_markdown(fenced), fenced);
    assert!(mine_markdown("a\n```\nx\ny\n```\nb").contains("\n```\nx\ny\n```\n"));
    // A fence opened on a list marker's line, or inside a block quote, is
    // seen, and so is its close: the lines after it keep their breaks.
    assert_eq!(
        mine_markdown("- ```\n  x\n  y\n  ```\nafter\nmore"),
        "- ```\n  x\n  y\n  ```\nafter  \nmore"
    );
    assert_eq!(
        mine_markdown("> ```\n> x\n> y\n> ```\nafter\nmore"),
        "> ```\n> x\n> y\n> ```\nafter  \nmore"
    );
    // A line's `\r` stays at its end, after the two spaces.
    assert_eq!(mine_markdown("a\r\nb"), "a  \r\nb");

    cx.update(gpui_kit::init);
    let sources = [
        ("- a\n- b", ["a", "b"]),
        ("a\n```\nx\n```", ["a", "x"]),
        ("a\n# h", ["a", "h"]),
    ];
    for (input, (source, words)) in sources.into_iter().enumerate() {
        let markdown = mine_markdown(source);
        let state = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&markdown, cx)));
        cx.run_until_parked();
        let rendered = state.read_with(cx, |state, _| state.rendered_text().as_str().to_owned());
        assert!(
            words.iter().all(|word| rendered.contains(word)),
            "input {input} was not parsed"
        );
        assert!(!rendered.contains('\\'), "input {input} draws a backslash");
    }
}

#[test]
fn a_given_back_text_never_replaces_typing() {
    assert_eq!(given_back("", "hi"), "hi");
    assert_eq!(given_back("new", "hi"), "new\nhi");
}

#[test]
fn the_chat_s_fixed_words_are_these() {
    assert_eq!(WORKING, "Working…");
    assert_eq!(
        STILL_WORKING,
        "This agent is still working on the last message."
    );
    assert_eq!(LOST, "Lost the connection to the daemon.");
    assert_eq!(NO_ANSWER, "The daemon did not answer in time.");
    assert_eq!(SEND_LABEL, "Send (Enter)");
    assert_eq!(placeholder(&agent("Earth")), "Message Earth");
    let modes: Vec<(&str, &str)> = TurnMode::ALL
        .into_iter()
        .map(|mode| (mode_label(mode), mode_meaning(mode)))
        .collect();
    assert_eq!(
        modes,
        [
            ("Ask", "Answers without changing files"),
            ("Plan", "Writes a plan without changing files"),
            ("Agent", "Works in this agent's folder"),
        ]
    );
}
