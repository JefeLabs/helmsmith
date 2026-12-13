//! What the app logs of prompt-based operations: ids, counts and a refusal's
//! status and code, and nothing an operation or the daemon said (an
//! operation's label or prompt, a refusal's sentence). Flows so far: the
//! watch's read, and a read the daemon refuses with a sentence that names a
//! value.
//! Headless (`#[gpui_kit::test]`): no daemon, no real window.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own, so it hears every line the app writes on any thread. No failure
//! message here prints the log: it is what is searched.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::operations::{caps, operation, FakeOperations};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, WindowHandle};
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_core::prompt_operation::OperationScope;

/// Values no log line may hold.
const NEVER: [&str; 3] = ["Secret Label", "Secret prompt", "cannot be read"];

/// The daemon's fixed sentence when a stored operation cannot be read.
const STORE_SENTENCE: &str = "a stored prompt-based operation cannot be read";

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self
            .0
            .lock()
            .unwrap_or_else(|e| panic!("the capture is poisoned: {e}"));
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|e| io::Error::other(e.to_string()))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

/// The one line of `log` that holds `text`.
fn line_with<'a>(log: &'a str, text: &str) -> &'a str {
    let mut lines = log.lines().filter(|line| line.contains(text));
    let line = lines
        .next()
        .unwrap_or_else(|| panic!("no line says {text:?}"));
    assert!(lines.next().is_none(), "more than one line says {text:?}");
    line
}

#[gpui_kit::test]
fn the_log_holds_ids_counts_and_codes_only(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    cx.update(|cx| cx.set_reduce_motion(true));

    // The watch's read at connect: one operation whose label and prompt are
    // secrets, and the follow-ups refused with the store's fixed sentence.
    let fake = FakeOperations::default();
    let mut secret = operation("op1", OperationScope::Row);
    secret.label = "Secret Label Triage".into();
    secret.prompt = "Secret prompt {row.title}".into();
    fake.answer_operations(Ok(vec![secret]));
    fake.answer_follow_ups(Err(FakeOperations::api_error(
        500,
        "internal",
        STORE_SENTENCE,
    )));
    fake.answer_caps(Ok(caps(Some(2000), Some(5))));
    fake.answer_calls(Ok(Vec::new()));
    let mut options = ShellOptions {
        operation_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(Duration::from_millis(200)),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);
    let held = shell.read_with(cx, |shell, cx| {
        shell.services().plugins.read(cx).operations().clone()
    });
    assert!(held.known(), "the read was not loaded");

    let log = captured.text();
    // The read is logged by whether it reads the calls, then by its counts:
    // the follow-ups' count is absent, since their read was refused.
    let reading = line_with(&log, "reading the prompt-based operations");
    assert!(
        reading.contains("calls=true"),
        "the read's calls are not logged"
    );
    let read = line_with(&log, "prompt-based operations read");
    assert!(
        read.contains("operations=1") && read.contains("calls=0"),
        "the read's counts are not logged"
    );
    assert!(
        !read.contains("follow_ups="),
        "a list that was not read has a count"
    );
    // The refusal is there by its list, status and code.
    let refused = line_with(&log, "cannot read the prompt-based operations");
    assert!(
        refused.contains("follow_ups") && refused.contains("500 internal"),
        "the refusal's list, status and code are not logged"
    );
    for value in NEVER {
        assert!(!log.contains(value), "the log holds a value it must not");
    }
}
