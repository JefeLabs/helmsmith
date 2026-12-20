//! The annotator over the shell, as the shell shows it: it hides the web
//! engine's tabs only while it is open, holds the focus while it is open
//! (and takes back a focus lost meanwhile), and once done leaves the
//! Feedback pane on screen. No real capture: the feedback setup's
//! capturer, and no screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::feedback::{act, capture_now, FeedbackSetup};
use common::panes::{annotator, feedback};
use common::steps::frame;
use common::ui::open_shell_options;
use gpui_kit::{AppContext as _, Focusable as _, TestAppContext};
use helmsmith_center_host::RecordingHost;
use helmsmith_desktop_app::app::engine::Engine;
use helmsmith_desktop_app::app::tabs::SharedHost;
use helmsmith_desktop_app::app::views::rail::RailEntry;

#[gpui_kit::test]
fn the_annotator_hides_the_engine_only_while_it_is_open(cx: &mut TestAppContext) {
    let setup = FeedbackSetup::new();
    let engine = Engine::new(Box::new(SharedHost::new(RecordingHost::default())));
    let mut options = setup.options();
    options.engine = Some(engine.clone());
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);
    assert!(!engine.is_hidden(), "nothing covers the engine yet");
    let feedback = shell.read_with(cx, feedback);
    capture_now(cx, window, &feedback, &setup);
    frame(cx, window);
    let open = shell.read_with(cx, |shell, _| annotator(shell).is_some());
    assert!(open, "the annotator is open");
    assert!(engine.is_hidden(), "the annotator hides the engine");
    act(cx, window, &feedback, |feedback, _, cx| {
        feedback.finish_annotating(cx)
    });
    frame(cx, window);
    let open = shell.read_with(cx, |shell, _| annotator(shell).is_some());
    assert!(!open, "the annotator closed");
    assert!(!engine.is_hidden(), "the engine shows again");
    let shown = shell.read_with(cx, |shell, cx| shell.rail_active(cx));
    assert_eq!(
        shown,
        Some(RailEntry::Feedback),
        "back on the Feedback pane"
    );
}

#[gpui_kit::test]
fn the_annotator_holds_the_focus_and_takes_back_a_lost_one(cx: &mut TestAppContext) {
    let setup = FeedbackSetup::new();
    let (window, shell) = open_shell_options(cx, setup.options(), (1200., 800.));
    frame(cx, window);
    let feedback = shell.read_with(cx, feedback);
    capture_now(cx, window, &feedback, &setup);
    frame(cx, window);
    let Some(open) = shell.read_with(cx, |shell, _| annotator(shell)) else {
        panic!("the annotator is open");
    };
    let focused = |cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, window, cx| {
            open.read(cx).focus_handle(cx).is_focused(window)
        })
        .unwrap_or_else(|e| panic!("the shell's window: {e}"))
    };
    assert!(focused(cx), "the annotator has the focus");
    cx.update_window(window.into(), |_, window, cx| window.blur(cx))
        .unwrap_or_else(|e| panic!("the shell's window: {e}"));
    frame(cx, window);
    assert!(focused(cx), "a lost focus goes back to the annotator");
}
