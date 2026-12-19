//! Which feature fills which slot, as the app registers them: each slot a
//! view offers has its filler, so a view's tests that see nothing drawn in a
//! slot are not passing only because nothing was registered there.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::ui::open_shell;
use gpui_kit::TestAppContext;
use helmsmith_app::model::ShellModel;
use helmsmith_app::registry::{ALERT_ACTIONS, ALERT_LINES, MONITOR_ACTIONS, MONITOR_LINES};

#[gpui_kit::test]
fn operations_fills_the_alerts_view_s_four_slots(cx: &mut TestAppContext) {
    let (_, shell) = open_shell(cx, ShellModel::default());
    let filled = shell.read_with(cx, |shell, _| {
        [ALERT_LINES, ALERT_ACTIONS, MONITOR_LINES, MONITOR_ACTIONS]
            .map(|slot| shell.registry().slot(slot).len())
    });
    assert_eq!(filled, [1, 1, 1, 1]);
}
