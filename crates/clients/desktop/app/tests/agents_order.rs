//! The agents list's order: a row (or a compact marker) dragged onto another moves its agent
//! there, with a line on the edge it lands by; Alt-Up and Alt-Down move the focused row's agent;
//! new agents join at the bottom and a closed one leaves; the order is kept in the runtime's own
//! place in `app-state.json`. Rows are read top to bottom by where they are drawn. Headless
//! (`#[gpui_kit::test]`): an offline shell over a scratch home, a fake connection, no daemon, no
//! screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use common::steps::{frame, with_window};
use common::tab_groups::{at, drag, inside, press_and_move, release, TabsShell};
use common::ui::{agent, dark_native, fake_connection, open_shell_options, quad_at};
use gpui_kit::base::Placement;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, AppContext as _, Background, ElementId, Hsla, Pixels, Point, TestAppContext,
};
use helmsmith_desktop_app::accessors::AgentsOf;
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::shell::ShellOptions;
use helmsmith_desktop_app::app::theme_adapter::srgb_to_hsla;
use helmsmith_desktop_app::app::view_models::LeftPaneMode;
use helmsmith_desktop_app::app::views::agents::{agent_marker_id, agent_row_id, AGENT_LIST_ID};
use helmsmith_desktop_app::app::workspaces::{RuntimeId, WorkspaceId};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::AgentId;
use helmsmith_theme::regions::Part;
use serde_json::{json, Value};

const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
const GPU: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";
/// How long the shell waits after a change of the tabs before it writes their arrangement.
const LAYOUT_SAVE_DELAY: Duration = Duration::from_millis(500);

/// An agent named `name`, created `minutes` after the fixture's start.
fn made(name: &str, minutes: i64) -> Agent {
    let base = agent(name);
    Agent {
        created_at: base.created_at + chrono::Duration::minutes(minutes),
        ..base
    }
}

/// Four agents created a minute apart: Mercury, Venus, Mars, Ceres.
fn planets() -> [Agent; 4] {
    [
        made("Mercury", 0),
        made("Venus", 1),
        made("Mars", 2),
        made("Ceres", 3),
    ]
}

/// The shell, connected and holding `agents`, remembering its values in `app_state`.
fn open(cx: &mut TestAppContext, app_state: Option<AppStateStore>, agents: &[&Agent]) -> TabsShell {
    open_sized(cx, app_state, agents, (1200., 800.))
}

/// [`open`], in a window of `size`.
fn open_sized(
    cx: &mut TestAppContext,
    app_state: Option<AppStateStore>,
    agents: &[&Agent],
    size: (f32, f32),
) -> TabsShell {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: agents.iter().map(|agent| (*agent).clone()).collect(),
        repos: Vec::new(),
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    let options = ShellOptions {
        model,
        app_state,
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

/// A snapshot from the daemon holding `agents`.
fn snapshot(cx: &mut TestAppContext, shell: &TabsShell, agents: &[&Agent]) {
    let agents = agents.iter().map(|agent| (*agent).clone()).collect();
    shell.dispatch(
        cx,
        Action::Snapshot {
            agents,
            repos: Vec::new(),
            latest_seq: 2,
        },
    );
}

/// The names of `agents` whose element `id_of` names is drawn, top to bottom.
fn drawn(
    cx: &mut TestAppContext,
    shell: &TabsShell,
    agents: &[&Agent],
    id_of: fn(AgentId) -> ElementId,
) -> Vec<String> {
    let mut found: Vec<(f32, String)> = Vec::new();
    for agent in agents {
        if let Some(bounds) = shell.try_bounds(cx, id_of(agent.id)) {
            found.push((f32::from(bounds.top()), agent.name.clone()));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, name)| name).collect()
}

/// The expanded rows of `agents`, top to bottom.
fn rows(cx: &mut TestAppContext, shell: &TabsShell, agents: &[&Agent]) -> Vec<String> {
    drawn(cx, shell, agents, agent_row_id)
}

/// The compact markers of `agents`, top to bottom.
fn markers(cx: &mut TestAppContext, shell: &TabsShell, agents: &[&Agent]) -> Vec<String> {
    drawn(cx, shell, agents, agent_marker_id)
}

/// Drags the element `moved` onto the middle of the element `onto`, and lets the drop land.
fn drag_onto(cx: &mut TestAppContext, shell: &TabsShell, moved: ElementId, onto: ElementId) {
    let from = shell.bounds(cx, moved).center();
    let to = shell.bounds(cx, onto).center();
    drag(cx, shell.window, from, to);
}

/// Presses `keys` in the shell's window, then draws a frame.
fn press(cx: &mut TestAppContext, shell: &TabsShell, keys: &str) {
    with_window(cx, shell.window, |window, cx| window.press(keys, cx));
    frame(cx, shell.window);
}

/// Shows the left pane compact.
fn compact(cx: &mut TestAppContext, shell: &TabsShell) {
    shell.state.update(cx, |state, cx| {
        state.set_left_pane_mode(LeftPaneMode::Compact, cx);
    });
    frame(cx, shell.window);
}

/// The Accent part, which the landing line is drawn in.
fn accent() -> Hsla {
    let native = dark_native();
    let accent = native
        .regions
        .get(Part::Accent)
        .unwrap_or_else(|| panic!("the dark theme has an accent part"));
    srgb_to_hsla(accent)
}

/// A row's border (square corners) is painted as a quad of its colour clipped to its edge: the
/// colour of the topmost quad painted at `at`, and the top and the height, in pixels, of the
/// area it is clipped to.
fn square_edge_at(
    cx: &mut TestAppContext,
    shell: &TabsShell,
    at: Point<Pixels>,
) -> (Background, f32, f32) {
    with_window(cx, shell.window, |window, _| {
        let scale = window.scale_factor();
        let quad = quad_at(window, at);
        let clip = quad.content_mask.bounds;
        (
            quad.background,
            clip.origin.y.0 / scale,
            clip.size.height.0 / scale,
        )
    })
}

/// A marker's border (round corners) is the quad's own: the border colour of the topmost quad
/// painted at `at`, and its top and bottom border widths, in pixels.
fn round_edge_at(
    cx: &mut TestAppContext,
    shell: &TabsShell,
    at: Point<Pixels>,
) -> (Hsla, f32, f32) {
    with_window(cx, shell.window, |window, _| {
        let scale = window.scale_factor();
        let quad = quad_at(window, at);
        (
            quad.border_color,
            quad.border_widths.top.0 / scale,
            quad.border_widths.bottom.0 / scale,
        )
    })
}

/// What `home`'s file holds as an agent order at `pointer` (a JSON pointer), each id named by
/// the agent of `agents` it is (else `?`); empty when it holds none.
fn saved_order(home: &Path, pointer: &str, agents: &[&Agent]) -> Vec<String> {
    let Ok(text) = fs::read_to_string(home.join("app-state.json")) else {
        panic!("the app state cannot be read");
    };
    let Ok(file) = serde_json::from_str::<Value>(&text) else {
        panic!("the app state is not JSON");
    };
    let name = |id: &Value| {
        agents
            .iter()
            .find(|agent| id.as_str() == Some(agent.id.to_string().as_str()))
            .map_or_else(|| "?".to_owned(), |agent| agent.name.clone())
    };
    file.pointer(pointer)
        .and_then(Value::as_array)
        .map(|order| order.iter().map(name).collect())
        .unwrap_or_default()
}

/// What `home`'s file holds at `pointer` (a JSON pointer); `None` when it holds nothing there,
/// or there is no file.
fn saved_value(home: &Path, pointer: &str) -> Option<Value> {
    let text = fs::read_to_string(home.join("app-state.json")).ok()?;
    let Ok(file) = serde_json::from_str::<Value>(&text) else {
        panic!("the app state is not JSON");
    };
    file.pointer(pointer).cloned()
}

/// Lets every pending save of the tabs' arrangement land.
fn wait_for_saves(cx: &mut TestAppContext) {
    cx.executor().advance_clock(LAYOUT_SAVE_DELAY * 2);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn dragging_a_row_moves_the_agent_and_the_compact_strip_follows(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open(cx, None, &all);
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mercury", "Venus", "Mars", "Ceres"]
    );

    // Held over a row above its own, a line on that row's top edge shows where it lands.
    let onto = shell.bounds(cx, agent_row_id(mercury.id));
    let from = shell.bounds(cx, agent_row_id(mars.id)).center();
    press_and_move(cx, shell.window, from, onto.center());
    assert_eq!(
        square_edge_at(cx, &shell, at(onto, 0.9, 0.) + point(px(0.), px(1.))),
        (accent().into(), f32::from(onto.top()), 2.),
        "a line on Mercury's top edge"
    );
    release(cx, shell.window, onto.center());
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mars", "Mercury", "Venus", "Ceres"]
    );

    compact(cx, &shell);
    assert_eq!(
        markers(cx, &shell, &all),
        ["Mars", "Mercury", "Venus", "Ceres"],
        "the compact strip follows"
    );

    // A marker held over one below its own: the line is on that marker's bottom edge.
    let onto = shell.bounds(cx, agent_marker_id(ceres.id));
    let from = shell.bounds(cx, agent_marker_id(mercury.id)).center();
    press_and_move(cx, shell.window, from, onto.center());
    assert_eq!(
        round_edge_at(cx, &shell, at(onto, 0.5, 1.) - point(px(0.), px(1.))),
        (accent(), 0., 2.),
        "a line on Ceres's bottom edge"
    );
    release(cx, shell.window, onto.center());
    assert_eq!(
        markers(cx, &shell, &all),
        ["Mars", "Venus", "Ceres", "Mercury"]
    );
}

#[gpui_kit::test]
fn alt_up_and_alt_down_move_the_focused_row(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let shell = open(cx, None, &all);
    with_window(cx, shell.window, |window, cx| {
        window.click(agent_row_id(venus.id), cx);
    });
    frame(cx, shell.window);

    press(cx, &shell, "alt-up");
    assert_eq!(
        rows(cx, &shell, &all),
        ["Venus", "Mercury", "Mars", "Ceres"]
    );
    press(cx, &shell, "alt-down");
    press(cx, &shell, "alt-down");
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mercury", "Mars", "Venus", "Ceres"]
    );
    let focused = with_window(cx, shell.window, |window, _| {
        window.find(agent_row_id(venus.id)).focused()
    });
    assert_eq!(focused, Some(true), "Venus's row keeps the focus");
}

#[gpui_kit::test]
fn a_new_agent_joins_at_the_bottom_and_a_closed_one_leaves_the_order(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let pluto = made("Pluto", 4);
    let all = [&mercury, &venus, &mars, &ceres, &pluto];
    let home = tempfile::tempdir().unwrap();
    let shell = open(cx, Some(AppStateStore::new(home.path())), &all[..4]);
    drag_onto(cx, &shell, agent_row_id(mars.id), agent_row_id(mercury.id));
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mars", "Mercury", "Venus", "Ceres"]
    );

    snapshot(cx, &shell, &all);
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mars", "Mercury", "Venus", "Ceres", "Pluto"],
        "a new agent joins at the bottom"
    );
    snapshot(cx, &shell, &[&mercury, &venus, &ceres, &pluto]);
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mercury", "Venus", "Ceres", "Pluto"],
        "a closed agent has no row"
    );
    assert_eq!(
        saved_order(home.path(), "/agent_order", &all),
        ["Mars", "Mercury", "Venus", "Ceres"],
        "a snapshot never writes the order"
    );

    drag_onto(cx, &shell, agent_row_id(pluto.id), agent_row_id(ceres.id));
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mercury", "Venus", "Pluto", "Ceres"]
    );
    assert_eq!(
        saved_order(home.path(), "/agent_order", &all),
        ["Mercury", "Venus", "Pluto", "Ceres"],
        "the next move writes the order without the closed agent"
    );
}

#[gpui_kit::test]
fn the_order_comes_back_for_its_runtime_only(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let home = tempfile::tempdir().unwrap();
    let studio = WorkspaceId::parse(STUDIO).unwrap();
    let gpu = RuntimeId::parse(GPU).unwrap();
    let gpu_store = || AppStateStore::for_runtime(home.path(), &studio, &gpu);

    let shell = open(cx, Some(gpu_store()), &all);
    drag_onto(cx, &shell, agent_row_id(ceres.id), agent_row_id(venus.id));
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mercury", "Ceres", "Venus", "Mars"]
    );
    close(cx, shell);

    let shell = open(cx, Some(gpu_store()), &all);
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mercury", "Ceres", "Venus", "Mars"],
        "the runtime's order comes back"
    );
    close(cx, shell);

    let own = AppStateStore::for_runtime(home.path(), &studio, &RuntimeId::of_workspace(&studio));
    let shell = open(cx, Some(own), &all);
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mercury", "Venus", "Mars", "Ceres"],
        "another runtime's list is in creation order"
    );
}

#[gpui_kit::test]
fn an_order_naming_unknown_or_twice_named_agents_shows_each_agent_once(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let home = tempfile::tempdir().unwrap();
    let venus_id = venus.id.to_string();
    let text = json!({ "agent_order": [venus_id, AgentId::new().to_string(), "junk", venus_id] });
    fs::write(
        home.path().join("app-state.json"),
        serde_json::to_vec(&text).unwrap(),
    )
    .unwrap();

    let shell = open(cx, Some(AppStateStore::new(home.path())), &all);
    assert_eq!(
        rows(cx, &shell, &all),
        ["Venus", "Mercury", "Mars", "Ceres"]
    );
}

#[gpui_kit::test]
fn alt_up_scrolls_the_moved_row_into_view(cx: &mut TestAppContext) {
    let agents: Vec<Agent> = (0..12)
        .map(|ix| made(&format!("Agent {ix:02}"), ix))
        .collect();
    let all: Vec<&Agent> = agents.iter().collect();
    let shell = open_sized(cx, None, &all, (1200., 400.));
    let list = shell.bounds(cx, AGENT_LIST_ID);
    let last = shell.bounds(cx, agent_row_id(agents[11].id));
    assert!(
        last.bottom() > list.bottom(),
        "the list is taller than its room"
    );

    // Down to the last row, which scrolls the list to its end; then up to the topmost row
    // drawn whole.
    with_window(cx, shell.window, |window, cx| {
        window.click(agent_row_id(agents[0].id), cx);
    });
    frame(cx, shell.window);
    for _ in 0..11 {
        press(cx, &shell, "down");
    }
    let in_view = |cx: &mut TestAppContext, agent: &Agent| {
        shell
            .try_bounds(cx, agent_row_id(agent.id))
            .is_some_and(|row| inside(row, list))
    };
    let Some(top) = (0..12).find(|ix| in_view(cx, &agents[*ix])) else {
        panic!("no row is drawn whole");
    };
    assert!(top > 0, "the list is scrolled");
    for _ in top..11 {
        press(cx, &shell, "up");
    }

    press(cx, &shell, "alt-up");
    assert_eq!(
        rows(cx, &shell, &all)[top - 1],
        agents[top].name,
        "the row moved up"
    );
    assert!(
        in_view(cx, &agents[top]),
        "the moved row is scrolled into view"
    );
}

#[gpui_kit::test]
fn a_move_of_an_agent_not_in_the_list_changes_nothing(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let home = tempfile::tempdir().unwrap();
    let shell = open(cx, Some(AppStateStore::new(home.path())), &all);
    let agents = shell
        .shell
        .read_with(cx, |shell, _| shell.services().agents().clone());
    let stranger = AgentId::new();
    let move_the_stranger = |cx: &mut TestAppContext| {
        agents.update(cx, |agents, cx| agents.move_agent(stranger, 0, cx));
        frame(cx, shell.window);
    };

    move_the_stranger(cx);
    assert_eq!(
        rows(cx, &shell, &all),
        ["Mercury", "Venus", "Mars", "Ceres"]
    );
    assert_eq!(
        saved_value(home.path(), "/agent_order"),
        None,
        "no order is written"
    );

    drag_onto(cx, &shell, agent_row_id(venus.id), agent_row_id(mercury.id));
    let order = ["Venus", "Mercury", "Mars", "Ceres"];
    assert_eq!(rows(cx, &shell, &all), order);
    let file = home.path().join("app-state.json");
    let before = fs::read(&file).unwrap();
    move_the_stranger(cx);
    assert_eq!(rows(cx, &shell, &all), order);
    assert!(fs::read(&file).unwrap() == before, "the file is unchanged");
}

#[gpui_kit::test]
fn the_agents_order_and_the_tabs_arrangement_leave_each_other_alone(cx: &mut TestAppContext) {
    let [mercury, venus, mars, ceres] = planets();
    let all = [&mercury, &venus, &mars, &ceres];
    let home = tempfile::tempdir().unwrap();
    let shell = open(cx, Some(AppStateStore::new(home.path())), &all);
    // The first snapshot puts back the (empty) saved arrangement: from then on it is saved.
    snapshot(cx, &shell, &all);
    for agent in [&mercury, &venus, &mars] {
        shell.dispatch(cx, Action::OpenTab(agent.id));
    }
    shell.split(cx, &mars, 0, Placement::Right);
    let arranged = "H([Mercury,Venus*] | [Mars*])";
    assert_eq!(shell.text(cx), arranged);
    wait_for_saves(cx);
    let (layout, active) = (saved_value(home.path(), "/tab_layout"), shell.active(cx));
    assert!(layout.is_some(), "the arrangement is saved");

    // The list reordered: the tabs stay as they are.
    drag_onto(cx, &shell, agent_row_id(venus.id), agent_row_id(mercury.id));
    let order = ["Venus", "Mercury", "Mars", "Ceres"];
    assert_eq!(rows(cx, &shell, &all), order);
    wait_for_saves(cx);
    assert_eq!(shell.text(cx), arranged);
    assert_eq!(shell.active(cx), active, "the active agent is the same");
    assert!(
        saved_value(home.path(), "/tab_layout") == layout,
        "the saved arrangement is the same"
    );

    // The tabs rearranged: the list stays as it is.
    shell.split(cx, &venus, 0, Placement::Bottom);
    assert_eq!(shell.text(cx), "H(V([Mercury*] / [Venus*]) | [Mars*])");
    wait_for_saves(cx);
    assert_eq!(rows(cx, &shell, &all), order);
    assert_eq!(saved_order(home.path(), "/agent_order", &all), order);
}
