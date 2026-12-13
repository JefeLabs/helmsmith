//! Headless checks of the bar's record line and the record sheet, through gpui-kit's
//! `test-support`. The reads of an agent's sandbox records are answered by `FakeSandboxes`,
//! so no daemon runs.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::fs;
use std::rc::Rc;

use common::bar::{agent_event, label_of, open_tab, texts_within};
use common::hosts::git_repo;
use common::intents::FakeIntents;
use common::sandboxes::{box_row, docker_row, in_sandbox, row, FakeSandboxes, SandboxCall};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::base::{test_support, Placement, Root};
use gpui_kit::component::dock::{PanelInfo, PanelState};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, AppContext as _, Axis, ElementId, Entity, Pixels, TestAppContext, WindowHandle,
};
use serde_json::{json, Value};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::views::agent_bar::{
    agent_bar_unplaced_id, AGENT_BAR_HELD_BACK_ID, AGENT_BAR_PLACE_ID, AGENT_BAR_RECORD_LINE_ID,
    AGENT_BAR_RECORD_SAID_ID,
};
use smithagents_app::views::chat_panel::chat_panel_id;
use smithagents_core::agent::{Agent, AgentState, Repo};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::sandbox::{RecordState, SandboxKind};

fn connected(agents: Vec<Agent>, repos: Vec<Repo>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents,
        repos,
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

/// The shell's options: these agents and repositories, `fake` for the record reads.
fn with_sandboxes(agents: Vec<Agent>, repos: Vec<Repo>, fake: &Rc<FakeSandboxes>) -> ShellOptions {
    ShellOptions {
        model: connected(agents, repos),
        sandbox_commands: Some(fake.clone()),
        connection_info: Some(fake_connection()),
        ..Default::default()
    }
}

/// Opens the shell from `options` in a 1200x800 window and draws a frame.
fn open_bar(
    cx: &mut TestAppContext,
    options: ShellOptions,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    // A dialog closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
    (window, state)
}

/// Sends the daemon's events, each with its number, in one update: the agents hear of them
/// together, as of one batch.
fn agent_events(
    cx: &mut TestAppContext,
    state: &Entity<ShellState>,
    events: Vec<(EventKind, u64)>,
) {
    let at = "2026-11-24T10:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"));
    state.update(cx, |state, cx| {
        for (kind, seq) in events {
            state.dispatch(Action::Event(Event { seq, at, kind }), cx);
        }
    });
    cx.run_until_parked();
}

/// Hands the shell `action` and lets what it started run.
fn dispatch(cx: &mut TestAppContext, state: &Entity<ShellState>, action: Action) {
    state.update(cx, |state, cx| state.dispatch(action, cx));
    cx.run_until_parked();
}

/// The daemon's word that `agent` is now in `now`.
fn update_of(agent: &Agent, now: AgentState) -> EventKind {
    EventKind::AgentUpdated(Agent {
        state: now,
        ..agent.clone()
    })
}

/// The record line drawn in `agent`'s chat panel in a fresh frame.
fn record_line_in(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    agent: AgentId,
) -> Option<String> {
    let panel = chat_panel_id(agent);
    let line = ElementId::from(AGENT_BAR_RECORD_LINE_ID);
    let mut found = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        found = test_support::texts(window)
            .into_iter()
            .find(|text| text.path().contains(&panel) && text.path().contains(&line))
            .map(|text| text.text().to_owned());
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    found
}

/// A saved row of groups side by side, each with one chat tab, of `agents` in order, as the
/// tabs' area saves it.
fn saved_row(agents: &[&Agent]) -> Value {
    let groups = agents
        .iter()
        .map(|agent| {
            let mut chat = PanelState::new("Chat");
            chat.info = PanelInfo::panel(json!({ "agent": agent.id.0.to_string() }));
            PanelState {
                panel_name: "TabPanel".into(),
                children: vec![chat],
                info: PanelInfo::tabs(0),
            }
        })
        .collect();
    let sizes = agents.iter().map(|_| px(450.)).collect();
    let row = PanelState {
        panel_name: "StackPanel".into(),
        children: groups,
        info: PanelInfo::stack(sizes, Axis::Horizontal),
    };
    serde_json::to_value(row).unwrap_or_else(|e| panic!("a layout is JSON: {e}"))
}

/// The top of the first text drawn inside `id` in a fresh frame; it is drawn.
fn top_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) -> Pixels {
    let mut top = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        top = texts_within(window, &id)
            .first()
            .map(|(_, bounds)| bounds.origin.y);
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    top.unwrap_or_else(|| panic!("a line the test reads is not drawn"))
}

#[gpui_kit::test]
fn the_injected_sandbox_commands_are_the_shell_s(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeSandboxes::default());
    let (_window, state) = open_bar(cx, with_sandboxes(vec![], vec![], &fake));
    let id = AgentId::new();
    let asked = state.read_with(cx, |state, _| {
        state
            .sandbox_commands()
            .map(|commands| commands.sandbox_records(id, 1))
    });
    assert!(asked.is_some(), "no sandbox commands");
    assert_eq!(
        *fake.calls.borrow(),
        [SandboxCall::Records {
            agent: id,
            limit: 1
        }]
    );
}

#[gpui_kit::test]
fn the_bar_reads_the_newest_record_when_it_first_shows_a_sandboxed_agent(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(7, 31, 2)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    assert!(
        fake.calls.borrow().is_empty(),
        "nothing is read before the agent is shown"
    );
    open_tab(cx, &state, mercury.id);
    assert_eq!(
        *fake.calls.borrow(),
        [SandboxCall::Records {
            agent: mercury.id,
            limit: 1
        }]
    );
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 31 allowed, 2 denied.")
    );
}

#[gpui_kit::test]
fn a_turn_s_end_reads_the_record_again_and_a_running_turn_does_not(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::DockerSandboxes, AgentState::Working);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID),
        None,
        "no record yet"
    );
    agent_event(
        cx,
        &state,
        EventKind::AgentUpdated(Agent {
            state: AgentState::Quiet,
            ..mercury.clone()
        }),
        2,
    );
    assert_eq!(
        fake.calls.borrow().len(),
        1,
        "a turn still running is not read"
    );
    fake.queue_rows(Ok(vec![docker_row(8, 2, 1)]));
    agent_event(
        cx,
        &state,
        EventKind::AgentUpdated(Agent {
            state: AgentState::Done,
            ..mercury.clone()
        }),
        3,
    );
    assert_eq!(fake.calls.borrow().len(), 2);
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Docker Sandboxes: 3 hosts, 1 blocked.")
    );
}

#[gpui_kit::test]
fn a_turn_that_ends_behind_another_tab_is_read_when_its_tab_returns(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Working);
    let venus = in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    let (window, state) = open_bar(
        cx,
        with_sandboxes(vec![mercury.clone(), venus.clone()], vec![], &fake),
    );
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(Ok(vec![box_row(2, 2, 0)]));
    open_tab(cx, &state, venus.id);
    agent_event(
        cx,
        &state,
        EventKind::AgentUpdated(Agent {
            state: AgentState::Done,
            ..mercury.clone()
        }),
        2,
    );
    assert_eq!(
        fake.calls.borrow().len(),
        2,
        "an agent not shown is read when it is shown"
    );
    fake.queue_rows(Ok(vec![box_row(3, 5, 1)]));
    open_tab(cx, &state, mercury.id);
    assert_eq!(
        fake.calls.borrow().last(),
        Some(&SandboxCall::Records {
            agent: mercury.id,
            limit: 1
        })
    );
    assert_eq!(fake.calls.borrow().len(), 3);
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 5 allowed, 1 denied.")
    );
}

#[gpui_kit::test]
fn a_tab_shown_while_another_s_read_runs_is_read_when_that_read_ends(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let venus = in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    let held = fake.hold_rows();
    let (window, state) = open_bar(
        cx,
        with_sandboxes(vec![mercury.clone(), venus.clone()], vec![], &fake),
    );
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(Ok(vec![box_row(2, 2, 0)]));
    open_tab(cx, &state, venus.id);
    assert_eq!(
        fake.calls.borrow().len(),
        1,
        "the read in flight is not replaced"
    );
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
    assert!(
        held.send(Ok(vec![box_row(1, 1, 0)])).is_ok(),
        "the read waits"
    );
    cx.run_until_parked();
    assert_eq!(
        fake.calls.borrow().last(),
        Some(&SandboxCall::Records {
            agent: venus.id,
            limit: 1
        })
    );
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 2 allowed, 0 denied.")
    );
    open_tab(cx, &state, mercury.id);
    assert_eq!(
        fake.calls.borrow().len(),
        2,
        "what the read that ran on found is kept"
    );
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 1 allowed, 0 denied.")
    );
}

#[gpui_kit::test]
fn every_group_s_shown_sandboxed_agent_is_read(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Working);
    let venus = in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Working);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    fake.queue_rows(Ok(vec![box_row(2, 2, 0)]));
    let options = ShellOptions {
        sandbox_commands: Some(fake.clone()),
        ..Default::default()
    };
    let shell = open_tabs_shell_with(
        cx,
        options,
        (1200., 800.),
        &[&mercury, &venus],
        &[&mercury, &venus],
    );
    shell.split(cx, &venus, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    assert_eq!(
        record_line_in(cx, shell.window, mercury.id).as_deref(),
        Some("Strands Box: 1 allowed, 0 denied.")
    );
    assert_eq!(
        record_line_in(cx, shell.window, venus.id).as_deref(),
        Some("Strands Box: 2 allowed, 0 denied.")
    );
    // The active agent's group is read first.
    fake.queue_rows(Ok(vec![box_row(3, 3, 0)]));
    fake.queue_rows(Ok(vec![box_row(4, 4, 1)]));
    agent_events(
        cx,
        &shell.state,
        vec![
            (update_of(&mercury, AgentState::Done), 2),
            (update_of(&venus, AgentState::Done), 3),
        ],
    );
    let read_after: Vec<SandboxCall> = fake.calls.borrow().iter().skip(2).copied().collect();
    assert_eq!(
        read_after,
        vec![
            SandboxCall::Records {
                agent: venus.id,
                limit: 1
            },
            SandboxCall::Records {
                agent: mercury.id,
                limit: 1
            },
        ]
    );
    assert_eq!(
        record_line_in(cx, shell.window, venus.id).as_deref(),
        Some("Strands Box: 3 allowed, 0 denied.")
    );
    assert_eq!(
        record_line_in(cx, shell.window, mercury.id).as_deref(),
        Some("Strands Box: 4 allowed, 1 denied.")
    );
}

#[gpui_kit::test]
fn a_restored_arrangement_s_shown_sandboxed_agents_are_read(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let venus = in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Idle);
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let saved = json!({ "tab_layout": saved_row(&[&mercury, &venus]) });
    let bytes = serde_json::to_vec_pretty(&saved).unwrap_or_else(|e| panic!("not JSON: {e}"));
    fs::write(home.path().join("app-state.json"), bytes)
        .unwrap_or_else(|e| panic!("cannot write the app state: {e}"));
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    fake.queue_rows(Ok(vec![box_row(2, 2, 0)]));
    let options = ShellOptions {
        app_state: Some(AppStateStore::new(home.path())),
        sandbox_commands: Some(fake.clone()),
        connection_info: Some(fake_connection()),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let restored = TabsShell {
        window,
        shell,
        state,
    };
    // As the link does: the first snapshot, then its word that it is connected, which puts the
    // saved arrangement back.
    restored.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![mercury.clone(), venus.clone()],
            repos: vec![],
            latest_seq: 1,
        },
    );
    restored.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(restored.text(cx), "H([Mercury*] | [Venus*])");
    assert_eq!(
        fake.calls.borrow().clone(),
        vec![
            SandboxCall::Records {
                agent: mercury.id,
                limit: 1
            },
            SandboxCall::Records {
                agent: venus.id,
                limit: 1
            },
        ],
        "the active agent's group first, then the other"
    );
    assert_eq!(
        record_line_in(cx, window, mercury.id).as_deref(),
        Some("Strands Box: 1 allowed, 0 denied.")
    );
    assert_eq!(
        record_line_in(cx, window, venus.id).as_deref(),
        Some("Strands Box: 2 allowed, 0 denied.")
    );
}

#[gpui_kit::test]
fn the_notes_and_the_place_line(cx: &mut TestAppContext) {
    let alpha = git_repo(RepoId::new(), "/path/to/alpha");
    // Listed first, so the place line names the agent's own repository, not the first one.
    let beta = git_repo(RepoId::new(), "/path/to/beta");
    let mercury = Agent {
        repo_id: alpha.id,
        ..in_sandbox("Mercury", SandboxKind::DockerSandboxes, AgentState::Idle)
    };
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![row(
        9,
        SandboxKind::DockerSandboxes,
        RecordState::Read,
        json!({
            "counts": {"hosts": {"allowed": 1, "blocked": 0}},
            "held_back": ["LOG_LEVEL"],
            "said": "Its branch agent/Mercury is on this computer.",
            "unplaced": [{"variable": "NPM_TOKEN", "reason": "header"}],
        }),
    )]));
    let (window, state) = open_bar(
        cx,
        with_sandboxes(vec![mercury.clone()], vec![beta, alpha], &fake),
    );
    open_tab(cx, &state, mercury.id);
    assert_eq!(
        label_of(cx, window, AGENT_BAR_PLACE_ID).as_deref(),
        Some("agent/Mercury in /path/to/alpha (in its sandbox)")
    );
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_SAID_ID).as_deref(),
        Some("Its branch agent/Mercury is on this computer.")
    );
    assert_eq!(label_of(cx, window, AGENT_BAR_HELD_BACK_ID).as_deref(),
               Some("Not given to this sandboxed agent: LOG_LEVEL. Give each a route in Settings to pass it."));
    assert_eq!(label_of(cx, window, agent_bar_unplaced_id(0)).as_deref(),
               Some("Docker Sandboxes cannot place the header of NPM_TOKEN: change each route's header to bearer, token or a named header."));
    let lines = [
        ElementId::from(AGENT_BAR_PLACE_ID),
        ElementId::from(AGENT_BAR_RECORD_LINE_ID),
        ElementId::from(AGENT_BAR_RECORD_SAID_ID),
        ElementId::from(AGENT_BAR_HELD_BACK_ID),
        agent_bar_unplaced_id(0),
    ];
    let tops: Vec<Pixels> = lines.into_iter().map(|id| top_of(cx, window, id)).collect();
    assert!(
        tops.windows(2).all(|pair| pair[0] < pair[1]),
        "the place, the record's line, what followed, what was held back, then what was not placed: {tops:?}"
    );
}

#[gpui_kit::test]
fn a_read_given_up_when_the_link_goes_away_is_made_again_after(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    let _unanswered = fake.hold_rows();
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(fake.calls.borrow().len(), 1, "nothing is read while away");
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    // As the link does: its snapshot, then its word that it is connected.
    dispatch(
        cx,
        &state,
        Action::Snapshot {
            agents: vec![mercury.clone()],
            repos: vec![],
            latest_seq: 2,
        },
    );
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(fake.calls.borrow().len(), 2, "the read is made again");
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 1 allowed, 0 denied.")
    );
}

#[gpui_kit::test]
fn an_answer_that_comes_as_the_link_goes_away_is_read_again_when_it_returns(
    cx: &mut TestAppContext,
) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    let held = fake.hold_rows();
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    // The answer is ready when the link goes away, and the read sees it before the drop.
    assert!(
        held.send(Ok(vec![box_row(1, 1, 0)])).is_ok(),
        "the read waits"
    );
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID),
        None,
        "while the link is away, what came may not be the last turn's record"
    );
    fake.queue_rows(Ok(vec![box_row(2, 5, 1)]));
    // As the link does: its snapshot, then its word that it is connected.
    dispatch(
        cx,
        &state,
        Action::Snapshot {
            agents: vec![mercury.clone()],
            repos: vec![],
            latest_seq: 2,
        },
    );
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(fake.calls.borrow().len(), 2, "the agent is read again");
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 5 allowed, 1 denied.")
    );
}

#[gpui_kit::test]
fn nothing_is_read_while_the_link_is_away_and_every_shown_agent_is_read_when_it_returns(
    cx: &mut TestAppContext,
) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Working);
    let venus = in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    fake.queue_rows(Ok(vec![box_row(2, 2, 0)]));
    let options = ShellOptions {
        sandbox_commands: Some(fake.clone()),
        ..Default::default()
    };
    let shell = open_tabs_shell_with(
        cx,
        options,
        (1200., 800.),
        &[&mercury, &venus],
        &[&mercury, &venus],
    );
    shell.split(cx, &venus, 0, Placement::Right);
    assert_eq!(shell.text(cx), "H([Mercury*] | [Venus*])");
    // Mercury's turn ends, and its read is still running when the link goes away.
    let _unanswered = fake.hold_rows();
    agent_event(cx, &shell.state, update_of(&mercury, AgentState::Done), 2);
    assert_eq!(fake.calls.borrow().len(), 3, "the turn's end is read");
    shell.dispatch(cx, Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(
        fake.calls.borrow().len(),
        3,
        "nothing is read while the link is away"
    );
    fake.queue_rows(Ok(vec![box_row(3, 3, 0)]));
    fake.queue_rows(Ok(vec![box_row(4, 4, 1)]));
    // As the link does: its snapshot, then its word that it is connected.
    shell.dispatch(
        cx,
        Action::Snapshot {
            agents: vec![
                Agent {
                    state: AgentState::Done,
                    ..mercury.clone()
                },
                venus.clone(),
            ],
            repos: vec![],
            latest_seq: 3,
        },
    );
    assert_eq!(
        fake.calls.borrow().len(),
        3,
        "nothing is read before the link says it is connected"
    );
    shell.dispatch(cx, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(
        fake.calls.borrow().len(),
        5,
        "each shown agent is read once when the link returns"
    );
    assert_eq!(
        record_line_in(cx, shell.window, venus.id).as_deref(),
        Some("Strands Box: 3 allowed, 0 denied.")
    );
    assert_eq!(
        record_line_in(cx, shell.window, mercury.id).as_deref(),
        Some("Strands Box: 4 allowed, 1 denied.")
    );
}

#[gpui_kit::test]
fn an_answer_after_its_agent_closed_is_not_kept(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    let held = fake.hold_rows();
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    agent_event(
        cx,
        &state,
        EventKind::AgentClosed {
            agent_id: mercury.id,
        },
        2,
    );
    assert!(
        held.send(Ok(vec![box_row(1, 1, 0)])).is_ok(),
        "the read waits"
    );
    cx.run_until_parked();
    // The same id comes back: what was read of the closed agent is not its record.
    fake.queue_rows(Ok(vec![box_row(2, 5, 1)]));
    agent_event(cx, &state, EventKind::AgentCreated(mercury.clone()), 3);
    open_tab(cx, &state, mercury.id);
    assert_eq!(fake.calls.borrow().len(), 2, "the agent is read again");
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 5 allowed, 1 denied.")
    );
}

#[gpui_kit::test]
fn an_answer_with_no_record_removes_the_line(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    assert!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).is_some());
    // A snapshot makes the agent read again, with no turn ended in between.
    fake.queue_rows(Ok(vec![]));
    dispatch(
        cx,
        &state,
        Action::Snapshot {
            agents: vec![mercury.clone()],
            repos: vec![],
            latest_seq: 2,
        },
    );
    assert_eq!(fake.calls.borrow().len(), 2, "the agent is read again");
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
}

#[gpui_kit::test]
fn a_read_that_fails_shows_no_line(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Err(FakeIntents::api_error(
        500,
        "internal",
        "no records here",
    )));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    assert_eq!(fake.calls.borrow().len(), 1, "the record was asked for");
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
}

#[gpui_kit::test]
fn a_read_in_flight_when_the_turn_ends_is_made_again(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Working);
    let fake = Rc::new(FakeSandboxes::default());
    let held = fake.hold_rows();
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    agent_event(cx, &state, update_of(&mercury, AgentState::Done), 2);
    fake.queue_rows(Ok(vec![box_row(2, 5, 1)]));
    // The read begun before the turn ended answers after it, with the turn's own record: the
    // daemon keeps it before it says the turn ended. Kept as read before the end, it would
    // hide itself as the turn before's.
    assert!(
        held.send(Ok(vec![box_row(2, 5, 1)])).is_ok(),
        "the read waits"
    );
    cx.run_until_parked();
    assert_eq!(
        fake.calls.borrow().len(),
        2,
        "the turn's end is read once the read before it ends"
    );
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 5 allowed, 1 denied.")
    );
}

#[gpui_kit::test]
fn a_turn_whose_start_and_end_come_together_is_read(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(Ok(vec![box_row(2, 5, 1)]));
    agent_events(
        cx,
        &state,
        vec![
            (update_of(&mercury, AgentState::Working), 2),
            (update_of(&mercury, AgentState::Done), 3),
        ],
    );
    assert_eq!(fake.calls.borrow().len(), 2, "the turn's end is read");
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 5 allowed, 1 denied.")
    );
}

#[gpui_kit::test]
fn a_turn_while_the_link_is_away_is_read_when_it_returns(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    assert!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).is_some());
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID),
        None,
        "while the link is away, the last record read may not be the last turn's"
    );
    fake.queue_rows(Ok(vec![box_row(2, 5, 1)]));
    // The turn began and ended while the link was away: the snapshot says only that it is done.
    // As the link does, the snapshot comes before the word that it is connected.
    dispatch(
        cx,
        &state,
        Action::Snapshot {
            agents: vec![Agent {
                state: AgentState::Done,
                ..mercury.clone()
            }],
            repos: vec![],
            latest_seq: 5,
        },
    );
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(fake.calls.borrow().len(), 2, "the snapshot's agent is read");
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(),
        Some("Strands Box: 5 allowed, 1 denied.")
    );
}

#[gpui_kit::test]
fn a_failed_read_after_a_turn_draws_no_line(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Working);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    assert!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).is_some());
    fake.queue_rows(Err(FakeIntents::api_error(
        500,
        "internal",
        "no records here",
    )));
    agent_event(cx, &state, update_of(&mercury, AgentState::Done), 2);
    assert_eq!(fake.calls.borrow().len(), 2, "the turn's end is read");
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID),
        None,
        "the turn before's record is not drawn as the last"
    );
    // A change of the agents that ends no turn makes the failed read again, and it finds the
    // same row: still the turn before's.
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    agent_event(cx, &state, update_of(&mercury, AgentState::Idle), 3);
    assert_eq!(
        fake.calls.borrow().len(),
        3,
        "the failed read is made again"
    );
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORD_LINE_ID),
        None,
        "a failed read keeps the count its row was read at"
    );
}

#[gpui_kit::test]
fn the_same_record_after_a_turn_draws_no_line(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Working);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    assert!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).is_some());
    // The turn kept no record of its own: the newest is still the turn before's.
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    agent_event(cx, &state, update_of(&mercury, AgentState::Done), 2);
    assert_eq!(fake.calls.borrow().len(), 2, "the turn's end is read");
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
}
