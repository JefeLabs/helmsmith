//! The strings the shell writes for the tabs' arrangement in `app-state.json`
//! (the panels' names and what a chat tab keeps of its agent), as today's
//! build writes them: a later build must read and write the same ones.
//! Headless: an offline shell over a scratch home, no daemon, no screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use common::steps::frame;
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::shell::ShellOptions;
use serde_json::{json, Value};

/// How long the shell waits after a change before it writes the layout.
const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(500);

/// What `home`'s file holds, as text.
fn file_text(home: &Path) -> String {
    fs::read_to_string(home.join("app-state.json"))
        .unwrap_or_else(|e| panic!("the app state was written: {e}"))
}

#[gpui_kit::test]
fn the_tabs_arrangement_is_written_with_today_s_names(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let options = ShellOptions {
        model: ShellModel::new(),
        app_state: Some(AppStateStore::new(home.path())),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1780., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    let dispatch = |cx: &mut TestAppContext, action| {
        state.update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, window);
    };
    dispatch(
        cx,
        Action::Snapshot {
            agents: vec![mercury.clone(), venus.clone()],
            repos: Vec::new(),
            latest_seq: 1,
        },
    );
    dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    dispatch(cx, Action::OpenTab(mercury.id));
    dispatch(cx, Action::OpenTab(venus.id));
    cx.executor().advance_clock(LAYOUT_SAVE_DELAY * 2);
    cx.run_until_parked();

    let text = file_text(home.path());
    let file: Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("the app state is JSON: {e}"));
    let chat = |id: String| {
        json!({
            "panel_name": "Chat",
            "children": [],
            "info": {"panel": {"agent": id}},
        })
    };
    let group = &file["tab_layout"]["children"][0];
    assert_eq!(group["panel_name"], json!("TabPanel"));
    assert_eq!(
        group["children"],
        json!([chat(mercury.id.0.to_string()), chat(venus.id.0.to_string())])
    );
    assert_eq!(file["tab_layout"]["panel_name"], json!("StackPanel"));
}
