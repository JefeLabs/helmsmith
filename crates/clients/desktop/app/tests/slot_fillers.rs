//! Which feature fills which slot, as the app registers them: each slot a
//! view offers has its filler, so a view's tests that see nothing drawn in a
//! slot are not passing only because nothing was registered there.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::ui::open_shell;
use gpui_kit::{AppContext as _, TestAppContext};
use helmsmith_desktop_app::accessors::PluginsOf;
use helmsmith_desktop_app::app::model::ShellModel;
use helmsmith_desktop_app::app::registry::{
    AGENT_TOOLS_INTENT, ALERT_ACTIONS, ALERT_LINES, MONITOR_ACTIONS, MONITOR_LINES,
    RECORD_PANE_ACTIONS, TOOL_ACTIONS,
};

#[gpui_kit::test]
fn operations_fills_the_alerts_view_s_four_slots(cx: &mut TestAppContext) {
    let (_, shell) = open_shell(cx, ShellModel::default());
    let filled = shell.read_with(cx, |shell, _| {
        [ALERT_LINES, ALERT_ACTIONS, MONITOR_LINES, MONITOR_ACTIONS]
            .map(|slot| shell.registry().slot(slot).len())
    });
    assert_eq!(filled, [1, 1, 1, 1]);
}

#[gpui_kit::test]
fn operations_fills_the_record_pane_s_actions(cx: &mut TestAppContext) {
    let (_, shell) = open_shell(cx, ShellModel::default());
    let filled = shell.read_with(cx, |shell, _| {
        shell.registry().slot(RECORD_PANE_ACTIONS).len()
    });
    assert_eq!(filled, 1);
}

#[gpui_kit::test]
fn operations_fills_the_end_of_a_tool_s_toolbar(cx: &mut TestAppContext) {
    let (_, shell) = open_shell(cx, ShellModel::default());
    let filled = shell.read_with(cx, |shell, _| shell.registry().slot(TOOL_ACTIONS).len());
    assert_eq!(filled, 1);
}

#[gpui_kit::test]
fn intents_fills_the_agent_s_intent_tool(cx: &mut TestAppContext) {
    let (_, shell) = open_shell(cx, ShellModel::default());
    let filled = shell.read_with(cx, |shell, _| {
        shell.registry().slot(AGENT_TOOLS_INTENT).len()
    });
    assert_eq!(filled, 1);
}

#[gpui_kit::test]
fn a_closed_shell_s_fillers_let_go_of_its_states(cx: &mut TestAppContext) {
    let (window, shell) = open_shell(cx, ShellModel::default());
    let (state, connection, plugins) = shell.read_with(cx, |shell, _| {
        let services = shell.services();
        (
            shell.state().downgrade(),
            services.connection.downgrade(),
            services.plugins().downgrade(),
        )
    });
    drop(shell);

    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();

    assert!(state.upgrade().is_none(), "the shell's state is kept");
    assert!(connection.upgrade().is_none(), "the connection is kept");
    assert!(plugins.upgrade().is_none(), "the plugins' state is kept");
}
