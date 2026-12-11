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

use common::steps::frame;
use common::tab_groups::TabsShell;
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::component::dock::{PanelInfo, PanelState};
use gpui_kit::{px, Axis, TestAppContext};
use serde_json::json;
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_core::agent::Agent;
use smithagents_test_support::log_capture;

/// Where the tabs' area writes its lines.
const TARGET: &str = "smithagents_app::views::tabs_area";

/// A saved chat tab of `agent`.
fn chat(agent: &Agent) -> PanelState {
    let mut state = PanelState::new("Chat");
    state.info = PanelInfo::panel(json!({ "agent": agent.id.0.to_string() }));
    state
}

#[gpui_kit::test]
fn the_restore_logs_counts_and_never_a_name_an_id_or_the_layout(cx: &mut TestAppContext) {
    let (_log, captured) = log_capture();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_owned();
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let group = PanelState {
        panel_name: "TabPanel".into(),
        children: vec![chat(&mercury), chat(&venus)],
        info: PanelInfo::tabs(1),
    };
    let layout = PanelState {
        panel_name: "StackPanel".into(),
        children: vec![group],
        info: PanelInfo::stack(vec![px(900.)], Axis::Horizontal),
    };
    let file = json!({ "tab_layout": serde_json::to_value(layout).unwrap() });
    std::fs::write(home.join("app-state.json"), file.to_string()).unwrap();

    let options = ShellOptions {
        app_state: Some(AppStateStore::new(&home)),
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
    // Venus is gone: one saved tab is left out.
    shell.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![mercury.clone()],
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    shell.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(shell.text(cx), "[Mercury*]");

    let log = captured.text();
    // The tabs' area's own lines. Other lines of the app (a shell effect's debug line names
    // the tab it opens) are not this test's.
    let lines: Vec<&str> = log.lines().filter(|line| line.contains(TARGET)).collect();
    let restored = lines
        .iter()
        .find(|line| line.contains("restored the tab layout"))
        .unwrap_or_else(|| panic!("no line says the layout was restored: {log}"));
    assert!(restored.contains("left_out=1"), "{restored}");
    assert!(restored.contains("groups=1"), "{restored}");
    assert!(restored.contains("tabs=1"), "{restored}");
    let folder = home.display().to_string();
    let ids = [mercury.id.0.to_string(), venus.id.0.to_string()];
    let names = [mercury.name.as_str(), venus.name.as_str()];
    for line in &lines {
        for secret in names.iter().copied().chain(ids.iter().map(String::as_str)) {
            assert!(!line.contains(secret), "{line}");
        }
    }
    // Nowhere in the log: the saved layout, the home, or the toolkit's own restore (which names
    // a saved panel it has no builder for).
    assert!(!log.contains("panel_name"), "{log}");
    assert!(!log.contains(&folder), "{log}");
    assert!(!log.contains("not registered in PanelRegistry"), "{log}");
}
