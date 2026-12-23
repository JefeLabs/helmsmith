//! The features' watches a shell keeps, and the order it hands them the
//! plugins' news in: the runs' watch is told before the operations' one,
//! as the shell told them before they were registered.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::ui::open_shell_options;
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::shell::{
    ShellOptions, ALERTS_WATCH, HOSTS_WATCH, OPERATIONS_WATCH, RUNS_WATCH,
};
use helmsmith_desktop_app::app::views::routines_watch::ROUTINES_WATCH;

#[gpui_kit::test]
fn the_watches_are_made_and_told_the_news_in_today_s_order(cx: &mut TestAppContext) {
    let (_window, shell) = open_shell_options(cx, ShellOptions::default(), (1200., 800.));
    let (made, told) = shell.read_with(cx, |shell, _| {
        (shell.registry().watch_ids(), shell.registry().news_ids())
    });
    assert_eq!(
        made,
        [
            OPERATIONS_WATCH,
            RUNS_WATCH,
            ALERTS_WATCH,
            HOSTS_WATCH,
            ROUTINES_WATCH
        ],
        "the operations' watch first, made before Settings; the routines' last: it needs no \
         other watch, and tells its notices itself"
    );
    // The routines' watch is told no news: it follows the routines' state.
    assert_eq!(told, [RUNS_WATCH, OPERATIONS_WATCH]);
    let kept = shell.read_with(cx, |shell, _| {
        [
            OPERATIONS_WATCH,
            RUNS_WATCH,
            ALERTS_WATCH,
            HOSTS_WATCH,
            ROUTINES_WATCH,
        ]
        .map(|id| shell.watch(id).is_some())
    });
    assert_eq!(kept, [true; 5]);
}
