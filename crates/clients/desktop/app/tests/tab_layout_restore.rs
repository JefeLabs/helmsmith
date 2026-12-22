//! Saving and restoring the tabs' arrangement: the shell writes it into `app-state.json` once
//! it has put back what was saved, and puts it back at its first snapshot from the daemon, while
//! connected. Headless (`#[gpui_kit::test]`): an offline shell over a scratch home, a fake
//! connection, no daemon, no screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use common::steps::frame;
use common::tab_groups::TabsShell;
use common::ui::{agent, fake_connection, open_shell_options};
use gpui_kit::base::Placement;
use gpui_kit::component::dock::{DockPlacement, PaneRef, PanelInfo, PanelState};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, AppContext as _, Axis, Bounds, Pixels, TestAppContext};
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::model::{Action, CenterTab, Connection, ShellModel};
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_desktop_app::app::views::center::TABS_AREA_ID;
use helmsmith_desktop_app::app::views::chat_panel::chat_panel_id;
use helmsmith_protocol::agent::Agent;
use serde_json::{json, Value};

/// How long the shell waits after a change before it writes the layout.
const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(500);
/// A window whose tabs' area is 1200 px wide, beside the side panels.
const WIDE: (f32, f32) = (1780., 800.);
/// A window of 1200 px.
const NARROW: (f32, f32) = (1200., 800.);

/// Opens the shell over `home` in a window of `size`, with the fake connection and `model`.
fn open(cx: &mut TestAppContext, home: &Path, model: ShellModel, size: (f32, f32)) -> TabsShell {
    let options = ShellOptions {
        model,
        app_state: Some(AppStateStore::new(home)),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, size);
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    TabsShell {
        window,
        shell,
        state,
    }
}

/// The daemon's first snapshot, holding `agents`, then the connection, as the link sends them.
fn connect(cx: &mut TestAppContext, shell: &TabsShell, agents: &[&Agent]) {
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
}

/// The connection drops, and comes back with a snapshot of `agents`.
fn reconnect(cx: &mut TestAppContext, shell: &TabsShell, agents: &[&Agent]) {
    shell.dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    connect(cx, shell, agents);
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

/// Shuts `shell` down and opens a second shell over the same `home`.
fn reopen(cx: &mut TestAppContext, home: &Path, shell: TabsShell, size: (f32, f32)) -> TabsShell {
    close(cx, shell);
    open(cx, home, ShellModel::new(), size)
}

/// Lets every pending save land.
fn wait_for_saves(cx: &mut TestAppContext, times: u32) {
    cx.executor().advance_clock(LAYOUT_SAVE_DELAY * times);
    cx.run_until_parked();
}

/// The layout `home`'s file holds for its runtime.
fn saved(home: &Path) -> Option<Value> {
    AppStateStore::new(home).load().tab_layout
}

/// Writes `layout` as the saved layout of `home`'s runtime.
fn write_layout(home: &Path, layout: &Value) {
    let text = json!({ "tab_layout": layout });
    let bytes = serde_json::to_vec_pretty(&text).unwrap_or_else(|e| panic!("not JSON: {e}"));
    fs::write(home.join("app-state.json"), bytes)
        .unwrap_or_else(|e| panic!("cannot write the app state: {e}"));
}

/// A saved tab: a panel named `name` whose state names `agent`.
fn tab(name: &str, agent: &str) -> PanelState {
    let mut state = PanelState::new(name);
    state.info = PanelInfo::panel(json!({ "agent": agent }));
    state
}

/// A saved chat tab of `agent`.
fn chat(agent: &Agent) -> PanelState {
    tab("Chat", &agent.id.0.to_string())
}

/// A saved group of `tabs`, showing tab `shown`.
fn group(tabs: Vec<PanelState>, shown: usize) -> PanelState {
    PanelState {
        panel_name: "TabPanel".into(),
        children: tabs,
        info: PanelInfo::tabs(shown),
    }
}

/// A saved split of `groups` along `axis`, with `sizes`, as the area saves it.
fn stack(axis: Axis, groups: Vec<PanelState>, sizes: &[f32]) -> Value {
    let state = PanelState {
        panel_name: "StackPanel".into(),
        children: groups,
        info: PanelInfo::stack(sizes.iter().map(|size| px(*size)).collect(), axis),
    };
    serde_json::to_value(state).unwrap_or_else(|e| panic!("a layout is JSON: {e}"))
}

/// A saved row of `groups`, side by side, with `sizes`, as the area saves it.
fn row(groups: Vec<PanelState>, sizes: &[f32]) -> Value {
    stack(Axis::Horizontal, groups, sizes)
}

/// The number of groups in a saved layout.
fn saved_groups(layout: &Value) -> usize {
    fn count(state: &PanelState) -> usize {
        let own = usize::from(matches!(state.info, PanelInfo::Tabs { .. }));
        own + state.children.iter().map(count).sum::<usize>()
    }
    let state: PanelState = serde_json::from_value(layout.clone())
        .unwrap_or_else(|e| panic!("a saved layout reads: {e}"));
    count(&state)
}

/// Whether `bounds` lie inside a window of [`NARROW`].
fn inside_the_window(bounds: Bounds<Pixels>) -> bool {
    bounds.left() >= px(0.)
        && bounds.top() >= px(0.)
        && bounds.right() <= px(NARROW.0)
        && bounds.bottom() <= px(NARROW.1)
}

/// The width of the shown chat of `agent`.
fn chat_width(cx: &mut TestAppContext, shell: &TabsShell, agent: &Agent) -> Pixels {
    shell.bounds(cx, chat_panel_id(agent.id)).size.width
}

/// The heights of the shown chats of `agents`.
fn chat_heights(cx: &mut TestAppContext, shell: &TabsShell, agents: &[&Agent]) -> Vec<f32> {
    agents
        .iter()
        .map(|agent| f32::from(shell.bounds(cx, chat_panel_id(agent.id)).size.height))
        .collect()
}

/// Whether `now` is `then`, each within a pixel.
fn near(now: &[f32], then: &[f32]) -> bool {
    now.len() == then.len() && now.iter().zip(then).all(|(a, b)| (a - b).abs() <= 1.)
}

/// Gives the first stacked split of `shell`'s tabs' area, as tall as the area, unequal
/// heights: 200 px over the rest.
fn size_the_column(cx: &mut TestAppContext, shell: &TabsShell) {
    let room = shell.bounds(cx, TABS_AREA_ID).size.height;
    let area = shell.area(cx);
    let found = cx.read(|cx| {
        let tree = area.read(cx).layout(DockPlacement::Center)?;
        let mut column = None;
        tree.root().walk(&mut |node| {
            if let (None, PaneRef::Split { axis, .. }) = (column, node.kind()) {
                column = (axis == Axis::Vertical).then(|| node.id());
            }
        });
        column
    });
    let Some(column) = found else {
        panic!("the tabs' area has no stacked split");
    };
    shell.edit(cx, |area, window, cx| {
        area.set_split_sizes(column, vec![px(200.), room - px(200.)], window, cx);
    });
}

/// Sizes the stacked split `shell` shows (as [`size_the_column`]), restarts over `home` and
/// checks that the chats of `stacked`, one per stacked group, come back at their heights.
fn heights_come_back(
    cx: &mut TestAppContext,
    home: &Path,
    shell: TabsShell,
    stacked: &[&Agent],
    all: &[&Agent],
) {
    size_the_column(cx, &shell);
    let text = shell.text(cx);
    let then = chat_heights(cx, &shell, stacked);
    let unequal = then.windows(2).all(|pair| (pair[0] - pair[1]).abs() > 50.);
    assert!(unequal, "the stacked groups have unequal heights: {then:?}");
    wait_for_saves(cx, 2);

    let second = reopen(cx, home, shell, NARROW);
    connect(cx, &second, all);
    assert_eq!(second.text(cx), text);
    let now = chat_heights(cx, &second, stacked);
    assert!(
        near(&now, &then),
        "the saved heights {then:?} come back: {now:?}"
    );
}

#[gpui_kit::test]
fn the_groups_tabs_shown_tabs_and_sizes_come_back(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let all = [&mercury, &venus, &mars];
    let first = open(cx, home.path(), ShellModel::new(), WIDE);
    connect(cx, &first, &all);
    let room = first.bounds(cx, TABS_AREA_ID).size.width;
    assert_eq!(room, px(1200.), "the tabs' area of the wide window");
    for agent in all {
        first.dispatch(cx, Action::OpenTab(agent.id));
    }
    first.split(cx, &mars, 0, Placement::Right);
    assert_eq!(first.text(cx), "H([Mercury,Venus*] | [Mars*])");
    let area = first.area(cx);
    let Some(root) = cx.read(|cx| {
        let area = area.read(cx);
        area.layout(DockPlacement::Center)
            .map(|tree| tree.root().id())
    }) else {
        panic!("the tabs' area has no center");
    };
    first.edit(cx, |area, window, cx| {
        area.set_split_sizes(root, vec![px(400.), px(800.)], window, cx);
    });
    wait_for_saves(cx, 2);

    let second = reopen(cx, home.path(), first, WIDE);
    connect(cx, &second, &all);
    assert_eq!(second.text(cx), "H([Mercury,Venus*] | [Mars*])");
    assert_eq!(
        second.active(cx),
        Some(venus.id),
        "the first group's shown tab"
    );
    let widths = [
        chat_width(cx, &second, &venus),
        chat_width(cx, &second, &mars),
    ];
    let near = widths
        .iter()
        .zip([400., 800.])
        .all(|(width, want)| (f32::from(*width) - want).abs() <= 1.);
    assert!(near, "the saved widths come back: {widths:?}");
}

#[gpui_kit::test]
fn stacked_groups_get_their_saved_heights_back(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let all = [&mercury, &venus, &mars];
    let first = open(cx, home.path(), ShellModel::new(), NARROW);
    connect(cx, &first, &all);
    for agent in all {
        first.dispatch(cx, Action::OpenTab(agent.id));
    }
    first.split(cx, &mars, 0, Placement::Bottom);
    assert_eq!(first.text(cx), "V([Mercury,Venus*] / [Mars*])");
    heights_come_back(cx, home.path(), first, &[&venus, &mars], &all);
}

#[gpui_kit::test]
fn a_column_in_a_row_gets_its_saved_heights_back(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let all = [&mercury, &venus, &mars];
    let first = open(cx, home.path(), ShellModel::new(), NARROW);
    connect(cx, &first, &all);
    for agent in all {
        first.dispatch(cx, Action::OpenTab(agent.id));
    }
    first.split(cx, &venus, 0, Placement::Right);
    first.split(cx, &mars, 1, Placement::Bottom);
    assert_eq!(first.text(cx), "H([Mercury*] | V([Venus*] / [Mars*]))");
    heights_come_back(cx, home.path(), first, &[&venus, &mars], &all);
}

#[gpui_kit::test]
fn ctrl_tab_follows_the_strip_after_a_restore(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let all = [&mercury, &venus, &mars];
    let tabs = vec![chat(&mercury), chat(&venus), chat(&mars)];
    write_layout(home.path(), &row(vec![group(tabs, 1)], &[900.]));
    let shell = open(cx, home.path(), ShellModel::new(), NARROW);
    connect(cx, &shell, &all);
    assert_eq!(shell.text(cx), "[Mercury,Venus*,Mars]");
    let active = |cx: &TestAppContext| {
        let id = shell.active(cx);
        all.iter()
            .find(|agent| Some(agent.id) == id)
            .map_or("none", |agent| agent.name.as_str())
    };
    let mut cycled = vec![active(cx)];
    for _ in 0..3 {
        let pressed = cx.update_window(shell.window.into(), |_, window, cx| {
            window.press("ctrl-tab", cx);
        });
        if let Err(e) = pressed {
            panic!("the shell's window: {e}");
        }
        frame(cx, shell.window);
        cycled.push(active(cx));
    }
    assert_eq!(
        cycled,
        ["Venus", "Mars", "Mercury", "Venus"],
        "Ctrl-Tab goes as the strip shows the tabs"
    );
}

#[gpui_kit::test]
fn a_gone_agent_is_left_out_and_the_tab_before_it_is_shown(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let tabs = vec![chat(&mercury), chat(&venus), chat(&mars)];
    write_layout(home.path(), &row(vec![group(tabs, 1)], &[900.]));
    let shell = open(cx, home.path(), ShellModel::new(), NARROW);
    connect(cx, &shell, &[&mercury, &mars]);
    assert_eq!(shell.text(cx), "[Mercury*,Mars]");
    assert_eq!(shell.active(cx), Some(mercury.id));
}

#[gpui_kit::test]
fn nothing_is_saved_before_the_first_snapshot(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let tabs = vec![chat(&mercury), chat(&venus)];
    write_layout(home.path(), &row(vec![group(tabs, 0)], &[900.]));
    let before = fs::read_to_string(home.path().join("app-state.json")).unwrap();
    // Connected, with two tabs open, but no snapshot from the daemon yet.
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![mercury.clone(), venus.clone()],
        repos: Vec::new(),
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model.apply(Action::OpenTab(mercury.id));
    model.apply(Action::OpenTab(venus.id));
    let shell = open(cx, home.path(), model, NARROW);
    assert_eq!(shell.text(cx), "[Mercury,Venus*]");
    // The person splits the area: a change the shell would save.
    shell.split(cx, &venus, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    wait_for_saves(cx, 4);
    assert_eq!(
        fs::read_to_string(home.path().join("app-state.json")).unwrap(),
        before,
        "the saved layout is never written over before it was put back"
    );
}

#[gpui_kit::test]
fn a_second_snapshot_never_restores_again(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let both = [&mercury, &venus];
    let tabs = vec![chat(&mercury), chat(&venus)];
    write_layout(home.path(), &row(vec![group(tabs, 0)], &[900.]));
    let shell = open(cx, home.path(), ShellModel::new(), NARROW);
    connect(cx, &shell, &both);
    assert_eq!(shell.text(cx), "[Mercury*,Venus]");
    for agent in both {
        shell.dispatch(cx, Action::CloseTab(CenterTab::Chat(agent.id)));
    }
    assert_eq!(shell.text(cx), "");
    // Before the closes are saved, and after.
    reconnect(cx, &shell, &both);
    assert_eq!(shell.text(cx), "", "a reconnect restores nothing");
    wait_for_saves(cx, 2);
    reconnect(cx, &shell, &both);
    assert_eq!(shell.text(cx), "", "nor does a later one");
    let Some(layout) = saved(home.path()) else {
        panic!("the closes were saved");
    };
    assert_eq!(
        saved_groups(&layout),
        0,
        "the saved layout is the empty one"
    );
    let area = shell.area(cx);
    let now = cx.read(|cx| area.read(cx).dump(cx).center);
    assert_eq!(layout, serde_json::to_value(now).unwrap());
}

#[gpui_kit::test]
fn tabs_open_at_the_first_snapshot_are_kept_and_nothing_is_restored(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let tabs = vec![chat(&venus), chat(&mars)];
    write_layout(home.path(), &row(vec![group(tabs, 0)], &[900.]));
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![mercury.clone(), venus.clone(), mars.clone()],
        repos: Vec::new(),
        latest_seq: 1,
    });
    model.apply(Action::OpenTab(mercury.id));
    let shell = open(cx, home.path(), model, NARROW);
    assert_eq!(shell.text(cx), "[Mercury*]");
    connect(cx, &shell, &[&mercury, &venus, &mars]);
    assert_eq!(shell.text(cx), "[Mercury*]");
    assert_eq!(shell.active(cx), Some(mercury.id));
}

/// What the tabs' area shows once a shell over a home whose saved layout is `layout` has its
/// first snapshot, of `agents`.
fn restored_text(cx: &mut TestAppContext, layout: &Value, agents: &[&Agent]) -> String {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    write_layout(home.path(), layout);
    let shell = open(cx, home.path(), ShellModel::new(), NARROW);
    connect(cx, &shell, agents);
    let text = shell.text(cx);
    close(cx, shell);
    text
}

#[gpui_kit::test]
fn a_junk_or_twice_naming_layout_restores_each_agent_once(cx: &mut TestAppContext) {
    let (mercury, venus, mars) = (agent("Mercury"), agent("Venus"), agent("Mars"));
    let all = [&mercury, &venus, &mars];
    assert_eq!(restored_text(cx, &json!({"not": "a layout"}), &all), "");

    let twice = row(
        vec![
            group(vec![chat(&mercury)], 0),
            group(vec![chat(&mercury), chat(&venus)], 1),
        ],
        &[450., 450.],
    );
    assert_eq!(restored_text(cx, &twice, &all), "H([Mercury*] | [Venus*])");

    // A panel of a kind the app has no builder for, and a chat that names no agent's id.
    let tabs = vec![
        chat(&mercury),
        tab("Scratchpad", &mars.id.0.to_string()),
        tab("Chat", "Mars"),
        chat(&venus),
    ];
    let wrong = row(vec![group(tabs, 3)], &[900.]);
    assert_eq!(restored_text(cx, &wrong, &all), "[Mercury,Venus*]");
}

#[gpui_kit::test]
fn saved_sizes_wider_than_the_window_still_show_every_group(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let groups = vec![group(vec![chat(&mercury)], 0), group(vec![chat(&venus)], 0)];
    write_layout(home.path(), &row(groups, &[3000., 1000.]));
    let shell = open(cx, home.path(), ShellModel::new(), NARROW);
    connect(cx, &shell, &[&mercury, &venus]);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    for agent in [&mercury, &venus] {
        let bounds = shell.bounds(cx, chat_panel_id(agent.id));
        assert!(bounds.size.width > px(0.), "{} has some width", agent.name);
        assert!(
            inside_the_window(bounds),
            "{} lies inside the window: {bounds:?}",
            agent.name
        );
    }
    let widths = [
        f32::from(chat_width(cx, &shell, &mercury)),
        f32::from(chat_width(cx, &shell, &venus)),
    ];
    assert!(
        (widths[0] - widths[1]).abs() <= 1.,
        "the groups share the width equally: {widths:?}"
    );
}

#[gpui_kit::test]
fn saved_heights_taller_than_the_area_give_each_group_an_equal_share(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let groups = vec![group(vec![chat(&mercury)], 0), group(vec![chat(&venus)], 0)];
    // Taller than the tabs' area, though not wider than it.
    write_layout(home.path(), &stack(Axis::Vertical, groups, &[900., 300.]));
    let shell = open(cx, home.path(), ShellModel::new(), WIDE);
    connect(cx, &shell, &[&mercury, &venus]);
    assert_eq!(shell.text(cx), "V([Mercury*] / [Venus*])");
    let room = shell.bounds(cx, TABS_AREA_ID).size;
    assert!(
        room.height < px(1200.) && room.width >= px(1200.),
        "{room:?}"
    );
    let heights = chat_heights(cx, &shell, &[&mercury, &venus]);
    assert!(
        (heights[0] - heights[1]).abs() <= 1.,
        "the groups share the height equally: {heights:?}"
    );
}

#[gpui_kit::test]
fn a_pending_save_is_written_at_shut_down(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let tabs = vec![chat(&mercury), chat(&venus)];
    write_layout(home.path(), &row(vec![group(tabs, 0)], &[900.]));
    let shell = open(cx, home.path(), ShellModel::new(), NARROW);
    connect(cx, &shell, &[&mercury, &venus]);
    assert_eq!(shell.text(cx), "[Mercury*,Venus]");
    wait_for_saves(cx, 2);

    shell.split(cx, &venus, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    close(cx, shell);
    let Some(layout) = saved(home.path()) else {
        panic!("a layout is saved");
    };
    assert_eq!(
        saved_groups(&layout),
        2,
        "the split was written at shut-down"
    );
}

#[gpui_kit::test]
fn nothing_is_saved_after_the_shut_down(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let tabs = vec![chat(&mercury), chat(&venus)];
    write_layout(home.path(), &row(vec![group(tabs, 0)], &[900.]));
    let shell = open(cx, home.path(), ShellModel::new(), NARROW);
    connect(cx, &shell, &[&mercury, &venus]);
    assert_eq!(shell.text(cx), "[Mercury*,Venus]");
    wait_for_saves(cx, 2);
    shell.split(cx, &venus, 0, Placement::Right);

    // The window stays open: the area could still save.
    shell
        .shell
        .update(cx, |shell, cx| shell.shut_down(None, cx));
    cx.run_until_parked();
    let file = home.path().join("app-state.json");
    let at_shut_down = fs::read_to_string(&file).unwrap();
    wait_for_saves(cx, 4);
    let now = fs::read_to_string(&file).unwrap();
    assert!(
        now == at_shut_down,
        "nothing is written after the shut-down"
    );
    let Some(layout) = saved(home.path()) else {
        panic!("a layout is saved");
    };
    assert_eq!(saved_groups(&layout), 2, "the split, written at shut-down");
}
