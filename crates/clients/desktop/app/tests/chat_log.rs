//! What the chats domain logs: kinds and codes, never a message's text, a
//! reply's chunk, an error chunk's text, a refusal's sentence or a notice's.
//! A message is sent and its reply streamed, a notice drawn after it, then a
//! second message is refused, on a headless shell with `FakeChat` standing
//! in for the daemon's chat; each text is a canary. No daemon, no real
//! window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own. No failure message here prints the log: it is what is searched.

mod common;

use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::Utc;
use common::chat::{message, notice, FakeChat};
use common::steps::{drawn, frame};
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::TestAppContext;
use helmsmith_center_host::{CenterTabHost, RecordingHost};
use helmsmith_client::{ClientError, ReplyChunk};
use helmsmith_desktop_app::accessors::ChatsOf;
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::tabs::SharedHost;
use helmsmith_desktop_app::app::views::chat::notice_text_id;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::Role;
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::parts::NoticeSeverity;

const SENT: &str = "CANARY-CHAT-SENT-TEXT";
const REPLY: &str = "CANARY-CHAT-REPLY-CHUNK";
const ERROR: &str = "CANARY-CHAT-ERROR-CHUNK";
const REFUSAL: &str = "CANARY-CHAT-REFUSAL-SENTENCE";
const STORED: &str = "CANARY-CHAT-STORED-MESSAGE";
const NAME: &str = "CANARY-CHAT-AGENT-NAME";
const NOTICE: &str = "CANARY-CHAT-NOTICE-TITLE";

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(PoisonError::into_inner)).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// From now on, every log line of the process, kept: the process's global
/// subscriber at TRACE.
fn capture() -> Captured {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    captured
}

#[gpui_kit::test]
fn the_chat_logs_kinds_and_codes_and_no_text(cx: &mut TestAppContext) {
    let captured = capture();
    let earth = agent(NAME);
    let fake = FakeChat::new();
    fake.store(earth.id, vec![message(earth.id, 1, Role::User, STORED)]);
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![earth.clone()],
        repos: vec![],
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model.apply(Action::OpenTab(earth.id));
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
    frame(cx, window);

    // Each send's kind is searched for below, so a send that did not go
    // fails the test there.
    let tx = fake.reply();
    chats.update(cx, |chats, cx| chats.send(earth.id, SENT.to_owned(), cx));
    frame(cx, window);
    let stored_reply = message(earth.id, 3, Role::Assistant, REPLY);
    let stored_notice = notice(earth.id, 4, NOTICE, NoticeSeverity::Warning);
    fake.store(
        earth.id,
        vec![
            message(earth.id, 1, Role::User, STORED),
            message(earth.id, 2, Role::User, SENT),
            stored_reply.clone(),
            stored_notice.clone(),
        ],
    );
    // The stored reply and the notice come by their events as well as by
    // the read.
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    for (seq, stored) in [(2, stored_reply), (3, stored_notice)] {
        state.update(cx, |state, cx| {
            state.dispatch(
                Action::Event(Event {
                    seq,
                    at: Utc::now(),
                    kind: EventKind::MessageAppended(stored),
                }),
                cx,
            );
        });
    }
    for chunk in [
        ReplyChunk::Text(REPLY.to_owned()),
        ReplyChunk::Error(ERROR.to_owned()),
        ReplyChunk::Finish,
    ] {
        assert!(
            tx.unbounded_send(Ok(chunk)).is_ok(),
            "the reply's reader is gone"
        );
    }
    frame(cx, window);
    assert!(
        drawn(cx, window, notice_text_id(4)),
        "the notice is drawn once the turn ends"
    );

    fake.refuse(LinkError::Client(ClientError::Api {
        status: 409,
        code: "turn_in_progress".to_owned(),
        message: REFUSAL.to_owned(),
    }));
    chats.update(cx, |chats, cx| chats.send(earth.id, SENT.to_owned(), cx));
    frame(cx, window);

    let log = captured.text();
    assert!(!log.is_empty(), "the capture heard nothing");
    for (canary, what) in [
        (SENT, "the sent text"),
        (REPLY, "a reply's chunk"),
        (ERROR, "an error chunk's text"),
        (REFUSAL, "a refusal's sentence"),
        (STORED, "a stored message"),
        (NAME, "an agent's name"),
        (NOTICE, "a notice's sentence"),
    ] {
        assert!(!log.contains(canary), "the log holds {what}");
    }
    assert!(
        log.contains(r#"kind="refused""#),
        "the refusal's kind is not logged"
    );
    assert!(
        log.contains(r#"kind="ended""#),
        "the reply's end is not logged"
    );
}
