//! What the tabs' area logs when it puts back a saved arrangement: counts, never an agent's
//! name, an id, a path or the saved layout. Headless (`#[gpui_kit::test]`): an offline shell
//! over a scratch home, a fake connection, no daemon.
//!
//! A test binary of its own, with one test, for the reason `layout_log.rs` gives: `tracing`
//! keeps whether a statement is enabled in one cache for the whole process.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::path::Path;

use common::steps::frame;
use common::tab_groups::TabsShell;
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::component::dock::{PanelInfo, PanelState};
use gpui_kit::{px, AppContext as _, Axis, TestAppContext};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_protocol::agent::Agent;
use helmsmith_test_support::log_capture;
use serde_json::json;

/// Where the tabs' area writes its lines.
const TARGET: &str = "helmsmith_desktop::views::tabs_area";

/// A saved tab: a panel named `name` whose state names `agent`.
fn tab(name: &str, agent: &Agent) -> PanelState {
    let mut state = PanelState::new(name);
    state.info = PanelInfo::panel(json!({ "agent": agent.id.0.to_string() }));
    state
}

/// Writes, as `home`'s saved layout, one group of `tabs` in a row.
fn write_layout(home: &Path, tabs: Vec<PanelState>) {
    let group = PanelState {
        panel_name: "TabPanel".into(),
        children: tabs,
        info: PanelInfo::tabs(1),
    };
    let layout = PanelState {
        panel_name: "StackPanel".into(),
        children: vec![group],
        info: PanelInfo::stack(vec![px(900.)], Axis::Horizontal),
    };
    let layout = serde_json::to_value(layout).unwrap_or_else(|e| panic!("not JSON: {e}"));
    let file = json!({ "tab_layout": layout });
    std::fs::write(home.join("app-state.json"), file.to_string())
        .unwrap_or_else(|e| panic!("cannot write the app state: {e}"));
}

/// Opens a shell over `home` and gives it its first snapshot, of `agents`, and the connection.
fn open_and_connect(cx: &mut TestAppContext, home: &Path, agents: &[&Agent]) -> TabsShell {
    let options = ShellOptions {
        app_state: Some(AppStateStore::new(home)),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    let shell = TabsShell {
        window,
        shell,
        state,
    };
    let agents = agents.iter().map(|agent| (*agent).clone()).collect();
    shell.dispatch(
        cx,
        Action::Snapshot {
            agents,
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    shell.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    shell
}

/// Shuts `shell` down and closes its window.
fn close(cx: &mut TestAppContext, shell: TabsShell) {
    shell
        .shell
        .update(cx, |shell, cx| shell.shut_down(None, cx));
    let window = shell.window;
    drop(shell);
    let closed = cx.update_window(window.into(), |_, window, _| window.remove_window());
    if let Err(e) = closed {
        panic!("the shell's window: {e}");
    }
    cx.run_until_parked();
}

/// The tabs' area's own lines of `log`. Other lines of the app (a shell effect's debug line
/// names the tab it opens) are not this test's.
fn own_lines(log: &str) -> Vec<&str> {
    log.lines().filter(|line| line.contains(TARGET)).collect()
}

/// Fails with the first line of `log` that holds `needle`, and that line alone.
fn assert_no_line_holds(log: &str, needle: &str, what: &str) {
    if let Some(line) = log.lines().find(|line| line.contains(needle)) {
        panic!("{what}: {line}");
    }
}

#[gpui_kit::test]
fn the_restore_logs_counts_and_never_a_name_an_id_or_the_layout(cx: &mut TestAppContext) {
    let (_log, captured) = log_capture();
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));

    // Every saved agent is gone: nothing is put back, and the line says so.
    let gone = tempfile::tempdir().unwrap();
    write_layout(gone.path(), vec![tab("Chat", &venus)]);
    let shell = open_and_connect(cx, gone.path(), &[&mercury]);
    assert_eq!(shell.text(cx), "");
    close(cx, shell);
    let log = captured.text();
    assert_no_line_holds(&log, "restored the tab layout", "nothing was restored");
    let lines = own_lines(&log);
    let Some(nothing) = lines
        .iter()
        .find(|line| line.contains("no saved tab came back"))
    else {
        panic!("no line says that no saved tab came back");
    };
    assert!(nothing.contains("left_out=1"), "{nothing}");

    // Venus is gone and the app has no builder for a scratchpad: two saved tabs are left out.
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let tabs = vec![
        tab("Chat", &mercury),
        tab("Scratchpad", &mercury),
        tab("Chat", &venus),
    ];
    write_layout(&home, tabs);
    let shell = open_and_connect(cx, &home, &[&mercury]);
    assert_eq!(shell.text(cx), "[Mercury*]");

    let log = captured.text();
    let lines = own_lines(&log);
    let Some(restored) = lines
        .iter()
        .find(|line| line.contains("restored the tab layout"))
    else {
        panic!("no line says the layout was restored");
    };
    assert!(restored.contains("left_out=2"), "{restored}");
    assert!(restored.contains("groups=1"), "{restored}");
    assert!(restored.contains("tabs=1"), "{restored}");
    let folders = [
        home.display().to_string(),
        gone.path().display().to_string(),
    ];
    let ids = [mercury.id.0.to_string(), venus.id.0.to_string()];
    let names = [mercury.name.as_str(), venus.name.as_str()];
    for line in &lines {
        for secret in names.iter().copied().chain(ids.iter().map(String::as_str)) {
            assert!(!line.contains(secret), "{line}");
        }
    }
    // Nowhere in the log: the saved layout, a home, or the toolkit's own restore (which names a
    // saved panel it has no builder for).
    assert_no_line_holds(&log, "panel_name", "the saved layout is logged");
    for folder in &folders {
        assert_no_line_holds(&log, folder, "a home is logged");
    }
    assert_no_line_holds(
        &log,
        "not registered in PanelRegistry",
        "the toolkit restored",
    );
}
