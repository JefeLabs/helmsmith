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

use common::steps::{frame, with_window};
use common::tab_groups::{at, drag, press_and_move, release, TabsShell};
use common::ui::{agent, dark_native, fake_connection, open_shell_options, quad_at};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, AppContext as _, Background, ElementId, Hsla, Pixels, Point, TestAppContext,
};
use serde_json::{json, Value};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_app::theme_adapter::srgb_to_hsla;
use smithagents_app::view_models::LeftPaneMode;
use smithagents_app::views::agents::{agent_marker_id, agent_row_id};
use smithagents_app::workspaces::{RuntimeId, WorkspaceId};
use smithagents_core::agent::Agent;
use smithagents_core::ids::AgentId;

const STUDIO: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
const GPU: &str = "5b1c2d3e-4f5a-4b6c-8d7e-9f0a1b2c3d4e";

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
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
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

/// The theme's primary colour, which the landing line is drawn in.
fn primary() -> Hsla {
    srgb_to_hsla(dark_native().colors["primary"])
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
        (primary().into(), f32::from(onto.top()), 2.),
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
        (primary(), 0., 2.),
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
