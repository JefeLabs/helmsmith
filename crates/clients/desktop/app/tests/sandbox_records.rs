//! Headless checks of the bar's record line and the record sheet, through gpui-kit's
//! `test-support`. The reads of an agent's sandbox records are answered by `FakeSandboxes`,
//! so no daemon runs.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::fs;
use std::rc::Rc;
use std::time::Duration;

use common::bar::{agent_event, label_of, open_tab, texts_within};
use common::hosts::git_repo;
use common::intents::FakeIntents;
use common::sandboxes::{
    box_row, docker_row, in_sandbox, record_of, row, FakeSandboxes, SandboxCall,
};
use common::steps::{click, drawn, with_window};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::ui::{dark_native, fake_connection, open_shell_options, quad_at};
use gpui_kit::base::{test_support, Placement, Root};
use gpui_kit::component::dock::{PanelInfo, PanelState};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, AppContext as _, Axis, Bounds, ElementId, Entity, Hsla, Pixels, Role, ScrollDelta,
    TestAppContext, WindowHandle,
};
use helmsmith_client::ClientError;
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::link::LinkError;
use helmsmith_desktop_app::app::link::SandboxCommandsOf;
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::record_vm::{
    BLOCKED_TEXT, COLUMNS, ENTRIES_LABEL, NO_RECORDS_TEXT, SHEET_TITLE, TRUNCATED_TEXT,
};
use helmsmith_desktop_app::app::sandbox_vm::records_text;
use helmsmith_desktop_app::app::shell_state::{ShellState, DEFAULT_COMMAND_TIMEOUT};
use helmsmith_desktop_app::app::theme_adapter::srgb_to_hsla;
use helmsmith_desktop_app::app::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use helmsmith_desktop_app::app::views::agent_bar::{
    agent_bar_unplaced_id, AGENT_BAR_HELD_BACK_ID, AGENT_BAR_PLACE_ID, AGENT_BAR_RECORDS_ID,
    AGENT_BAR_RECORD_LINE_ID, AGENT_BAR_RECORD_SAID_ID,
};
use helmsmith_desktop_app::app::views::chat_panel::chat_panel_id;
use helmsmith_desktop_app::app::views::record_sheet::{
    entry_builds, record_blocked_copy_id, record_blocked_id, record_entry_id, record_row_id,
    record_unplaced_id, DENIED_ONLY_ID, RECORD_SHEET_CLOSE_ID, RECORD_SHEET_EMPTY_ID,
    RECORD_SHEET_ENTRIES_ID, RECORD_SHEET_ERROR_ID, RECORD_SHEET_HELD_BACK_ID, RECORD_SHEET_ID,
    RECORD_SHEET_NOTE_ID, RECORD_SHEET_OFFLINE_ID, RECORD_SHEET_RECORDS_ID, RECORD_SHEET_SAID_ID,
    RECORD_SHEET_TITLE_ID, RECORD_SHEET_TRUNCATED_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{Agent, AgentState, Repo};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::sandbox::{RecordState, SandboxKind, SandboxRecord, SandboxRecordRow};
use serde_json::{json, Value};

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
    open_bar_sized(cx, options, (1200., 800.))
}

/// [`open_bar`] in a window `size` large.
fn open_bar_sized(
    cx: &mut TestAppContext,
    options: ShellOptions,
    size: (f32, f32),
) -> (WindowHandle<Root>, Entity<ShellState>) {
    // A dialog closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, shell) = open_shell_options(cx, options, size);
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

/// The record line drawn in `agent`'s chat panel in a fresh frame: the name of its button.
fn record_line_in(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    agent: AgentId,
) -> Option<String> {
    with_window(cx, window, |window, _| {
        window
            .within(chat_panel_id(agent))
            .try_find(AGENT_BAR_RECORD_LINE_ID)
            .and_then(|line| line.label().map(str::to_owned))
    })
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

/// The top of the element `id` in a fresh frame; it is drawn.
fn top_of(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) -> Pixels {
    let top = with_window(cx, window, |window, _| {
        window.try_find(id).map(|line| line.bounds().origin.y)
    });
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
fn the_record_line_lines_up_with_the_lines_under_it_and_stays_in_its_panel(
    cx: &mut TestAppContext,
) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let sentence = "Strands Box's record of this turn could not be read: ".repeat(8);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![row(
        9,
        SandboxKind::StrandsBox,
        RecordState::Unreadable,
        json!({"sentence": sentence, "said": "Its work is on this computer."}),
    )]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    let (line, said, panel) = with_window(cx, window, |window, _| {
        let start = |prefix: &str| {
            test_support::texts(window)
                .into_iter()
                .find(|text| text.text().starts_with(prefix))
                .map(|text| text.bounds())
        };
        (
            start("Strands Box's record"),
            start("Its work is"),
            window
                .try_find(chat_panel_id(mercury.id))
                .map(|panel| panel.bounds()),
        )
    });
    let found = (line.is_some(), said.is_some(), panel.is_some());
    let (Some(line), Some(said), Some(panel)) = (line, said, panel) else {
        panic!("the record line, the line under it and the panel are drawn: {found:?}");
    };
    assert_eq!(
        line.origin.x, said.origin.x,
        "the record line starts where the line under it does"
    );
    let button = with_window(cx, window, |window, _| {
        window
            .try_find(AGENT_BAR_RECORD_LINE_ID)
            .map(|button| button.bounds())
    });
    let Some(button) = button else {
        panic!("the record line is drawn");
    };
    assert!(
        button.right() <= panel.right(),
        "the record line stays in its panel: {button:?} in {panel:?}"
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

#[gpui_kit::test]
fn a_record_the_bar_holds_but_draws_no_line_for_still_opens_the_sheet(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Working);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    assert!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).is_some());
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORDS_ID),
        None,
        "the line opens the sheet"
    );
    // The turn kept no record of its own: no line, but the turn before's is still there.
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    agent_event(cx, &state, update_of(&mercury, AgentState::Done), 2);
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORDS_ID).as_deref(),
        Some(SHEET_TITLE),
        "a button in the line's place"
    );
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    fake.queue_record(Ok(record_of(box_row(1, 1, 0), box_entries())));
    click(cx, window, AGENT_BAR_RECORDS_ID);
    assert!(drawn(cx, window, RECORD_SHEET_ID), "the sheet opens");
    assert_eq!(
        fake.calls.borrow().last(),
        Some(&SandboxCall::Record {
            agent: mercury.id,
            record: 1
        }),
        "the sheet reads Mercury's records"
    );
}

#[gpui_kit::test]
fn the_button_for_the_sheet_waits_for_the_read_a_turns_end_asks_for(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Working);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    assert!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).is_some());
    let held = fake.hold_rows();
    agent_event(cx, &state, update_of(&mercury, AgentState::Done), 2);
    assert_eq!(fake.calls.borrow().len(), 2, "the turn's end is read");
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORDS_ID),
        None,
        "no button while the read is not answered"
    );
    // The turn kept no record of its own: the newest is still the turn before's.
    held.send(Ok(vec![box_row(1, 1, 0)]))
        .unwrap_or_else(|_| panic!("the bar gave up its read"));
    cx.run_until_parked();
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORDS_ID).as_deref(),
        Some(SHEET_TITLE),
        "the button once the read is answered"
    );
}

#[gpui_kit::test]
fn a_failed_read_after_a_turn_still_offers_the_sheet(cx: &mut TestAppContext) {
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
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
    assert_eq!(
        label_of(cx, window, AGENT_BAR_RECORDS_ID).as_deref(),
        Some(SHEET_TITLE),
        "the button after a failed read"
    );
}

#[gpui_kit::test]
fn an_agent_with_no_record_has_no_button_for_the_sheet(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    assert_eq!(fake.calls.borrow().len(), 1, "the bar read its records");
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
    assert_eq!(label_of(cx, window, AGENT_BAR_RECORDS_ID), None);
}

/// Opens `agent`'s tab (its bar reading `first`), then its sheet, whose list reads `rows` and
/// whose newest record reads `record`.
fn open_sheet(
    cx: &mut TestAppContext,
    agent: &Agent,
    first: SandboxRecordRow,
    rows: Vec<SandboxRecordRow>,
    record: Result<SandboxRecord, LinkError>,
) -> (WindowHandle<Root>, Rc<FakeSandboxes>) {
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![first]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![agent.clone()], vec![], &fake));
    open_tab(cx, &state, agent.id);
    fake.queue_rows(Ok(rows));
    fake.queue_record(record);
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    (window, fake)
}

fn box_entries() -> Vec<Value> {
    vec![
        json!({"time": "2026-12-09T10:00:01Z", "result": "deny", "action": "net:connect", "resource": "blocked.example.com:443"}),
        json!({"time": "2026-12-09T10:00:00Z", "result": "permit", "action": "shell:exec", "resource": "git status"}),
    ]
}

/// A blocked Docker Sandboxes entry whose host and sandbox's name are plain.
fn blocked_entry() -> Value {
    json!({"host": "telemetry.example.com", "count": 3, "result": "blocked", "proxy_type": "forward",
           "rule": "default", "reason": "not allowed", "sandbox": "sa-000000-000000000000"})
}

/// Whether some text painted in a fresh frame is `text`.
fn painted(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) -> bool {
    with_window(cx, window, |window, _| {
        test_support::texts(window)
            .iter()
            .any(|painted| painted.text() == text)
    })
}

/// Where `id` is laid out in a fresh frame; it is drawn.
fn bounds_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    let bounds = with_window(cx, window, |window, _| {
        window.try_find(id).map(|found| found.bounds())
    });
    bounds.unwrap_or_else(|| panic!("a part the test reads is not drawn"))
}

/// The entries' box's height in the bar's 800 px window: 45% of it.
const ENTRIES_HEIGHT: f32 = 360.;

#[gpui_kit::test]
fn the_entries_box_holds_a_wrapped_entry_whole(cx: &mut TestAppContext) {
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let (window, _fake) = open_sheet(
        cx,
        &venus,
        docker_row(5, 1, 1),
        vec![docker_row(5, 1, 1)],
        Ok(record_of(docker_row(5, 1, 1), vec![blocked_entry()])),
    );
    let entries = bounds_of(cx, window, RECORD_SHEET_ENTRIES_ID);
    let sentence = bounds_of(cx, window, record_blocked_id(0));
    assert!(
        sentence.size.height > px(20.),
        "the blocked sentence wraps at the sheet's width: {sentence:?}"
    );
    for part in [
        bounds_of(cx, window, record_entry_id(0)),
        sentence,
        bounds_of(cx, window, record_blocked_copy_id(0)),
    ] {
        assert!(
            part.top() >= entries.top() && part.bottom() <= entries.bottom(),
            "the entry is whole in its box: {part:?} in {entries:?}"
        );
    }
    assert_eq!(entries.size.height, px(ENTRIES_HEIGHT));
    click(cx, window, DENIED_ONLY_ID);
    click(cx, window, DENIED_ONLY_ID);
    assert_eq!(
        bounds_of(cx, window, RECORD_SHEET_ENTRIES_ID).size.height,
        px(ENTRIES_HEIGHT),
        "the box keeps its height when the filter changes"
    );
}

#[gpui_kit::test]
fn in_a_tall_window_the_entries_box_keeps_its_height_when_the_filter_changes(
    cx: &mut TestAppContext,
) {
    // 45% of a 1,600 px window: more than the list lays out past its view after a reset.
    let tall = px(720.);
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let allowed = json!({"host": "registry.example.com", "count": 1, "result": "allowed"});
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![docker_row(5, 5_000, 0)]));
    let (window, state) = open_bar_sized(
        cx,
        with_sandboxes(vec![venus.clone()], vec![], &fake),
        (1200., 1600.),
    );
    open_tab(cx, &state, venus.id);
    fake.queue_rows(Ok(vec![docker_row(5, 5_000, 0)]));
    fake.queue_record(Ok(record_of(docker_row(5, 5_000, 0), vec![allowed; 5_000])));
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    assert_eq!(
        bounds_of(cx, window, RECORD_SHEET_ENTRIES_ID).size.height,
        tall
    );
    click(cx, window, DENIED_ONLY_ID);
    assert_eq!(
        bounds_of(cx, window, RECORD_SHEET_ENTRIES_ID).size.height,
        tall,
        "no denied entry: the box keeps its height"
    );
    // Every entry again, read in the first frame drawn after.
    with_window(cx, window, |window, cx| window.click(DENIED_ONLY_ID, cx));
    cx.run_until_parked();
    assert_eq!(
        bounds_of(cx, window, RECORD_SHEET_ENTRIES_ID).size.height,
        tall,
        "every entry again, from the first frame"
    );
}

#[gpui_kit::test]
fn a_full_sheet_keeps_close_in_the_dialog(cx: &mut TestAppContext) {
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let head = row(
        12,
        SandboxKind::DockerSandboxes,
        RecordState::Read,
        json!({
            "counts": {"hosts": {"allowed": 0, "blocked": 50}},
            "held_back": ["LOG_LEVEL"],
            "said": "Its branch agent/Venus is on this computer.",
            "unplaced": [{"variable": "NPM_TOKEN", "reason": "header"}],
            "truncated": true,
            "note": "A note of the tool's.",
        }),
    );
    let mut rows = vec![head.clone()];
    rows.extend((1..12).rev().map(|id| docker_row(id, 1, 0)));
    let (window, _fake) = open_sheet(
        cx,
        &venus,
        head.clone(),
        rows,
        Ok(record_of(head, vec![blocked_entry(); 50])),
    );
    let surface = bounds_of(cx, window, "surface");
    let close = bounds_of(cx, window, RECORD_SHEET_CLOSE_ID);
    assert!(
        close.bottom() <= surface.bottom(),
        "Close is in the dialog: {close:?} in {surface:?}"
    );
    let entries = bounds_of(cx, window, RECORD_SHEET_ENTRIES_ID);
    assert!(
        entries.size.height > px(0.) && entries.size.height < px(ENTRIES_HEIGHT),
        "the entries' box gives way, and fills what the dialog leaves: {entries:?}"
    );
    assert!(
        entries.bottom() <= close.top(),
        "the entries end above Close: {entries:?}, {close:?}"
    );
    let first_row = bounds_of(cx, window, record_row_id(12));
    let head_line = bounds_of(cx, window, RECORD_SHEET_RECORDS_ID);
    assert!(
        head_line.top() - first_row.top() >= px(160.),
        "the rows keep their height: {first_row:?}, then {head_line:?}"
    );
}

#[gpui_kit::test]
fn the_entries_of_a_record_at_the_cap_are_each_drawn_whole(cx: &mut TestAppContext) {
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let (window, _fake) = open_sheet(
        cx,
        &venus,
        docker_row(5, 0, 5_000),
        vec![docker_row(5, 0, 5_000)],
        Ok(record_of(
            docker_row(5, 0, 5_000),
            vec![blocked_entry(); 5_000],
        )),
    );
    let entries = bounds_of(cx, window, RECORD_SHEET_ENTRIES_ID);
    assert_eq!(entries.size.height, px(ENTRIES_HEIGHT));
    let drawn_rows: Vec<usize> = (0..50)
        .filter(|&n| drawn(cx, window, record_entry_id(n)))
        .collect();
    assert!(drawn_rows.len() >= 2, "rows are drawn: {drawn_rows:?}");
    for pair in drawn_rows.windows(2) {
        let sentence = bounds_of(cx, window, record_blocked_id(pair[0]));
        let next = bounds_of(cx, window, record_entry_id(pair[1]));
        assert!(
            sentence.bottom() <= next.top(),
            "entry {} is whole above entry {}: {sentence:?}, {next:?}",
            pair[0],
            pair[1]
        );
    }
}

#[gpui_kit::test]
fn the_line_opens_the_sheet_with_every_record_and_the_newest_read_whole(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let (window, fake) = open_sheet(
        cx,
        &mercury,
        box_row(9, 1, 1),
        vec![box_row(9, 1, 1), box_row(8, 4, 0)],
        Ok(record_of(box_row(9, 1, 1), box_entries())),
    );
    assert_eq!(
        fake.calls.borrow()[1..],
        [
            SandboxCall::Records {
                agent: mercury.id,
                limit: 100
            },
            SandboxCall::Record {
                agent: mercury.id,
                record: 9
            }
        ]
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_TITLE_ID).as_deref(),
        Some(SHEET_TITLE)
    );
    assert!(label_of(cx, window, record_row_id(9))
        .unwrap_or_default()
        .ends_with("Strands Box: 1 allowed, 1 denied."));
    assert!(label_of(cx, window, record_row_id(8)).is_some());
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_RECORDS_ID).as_deref(),
        Some(records_text(SandboxKind::StrandsBox))
    );
    for caption in COLUMNS {
        assert!(painted(cx, window, caption), "the column {caption}");
    }
    assert!(label_of(cx, window, record_entry_id(1)).is_some());
    click(cx, window, DENIED_ONLY_ID);
    assert!(label_of(cx, window, record_entry_id(0)).is_some());
    assert_eq!(
        label_of(cx, window, record_entry_id(1)),
        None,
        "the allowed entry is hidden"
    );
}

#[gpui_kit::test]
fn another_row_is_read_when_chosen(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let (window, fake) = open_sheet(
        cx,
        &mercury,
        box_row(9, 1, 1),
        vec![box_row(9, 1, 1), box_row(8, 4, 0)],
        Ok(record_of(box_row(9, 1, 1), box_entries())),
    );
    fake.queue_record(Ok(record_of(box_row(8, 4, 0), vec![])));
    click(cx, window, record_row_id(8));
    assert_eq!(
        fake.calls.borrow().last(),
        Some(&SandboxCall::Record {
            agent: mercury.id,
            record: 8
        })
    );
    assert_eq!(label_of(cx, window, record_entry_id(0)), None);
}

#[gpui_kit::test]
fn an_answer_for_a_row_no_longer_chosen_is_never_drawn(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(9, 1, 1)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(Ok(vec![box_row(9, 1, 1), box_row(8, 4, 0)]));
    let ninth = fake.hold_record();
    let eighth = fake.hold_record();
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    click(cx, window, record_row_id(8));
    assert_eq!(
        fake.calls.borrow().last(),
        Some(&SandboxCall::Record {
            agent: mercury.id,
            record: 8
        })
    );
    // Row 9's answer comes once row 8 is chosen. Its read may have been given up: whether it
    // still listens is not what this test is about.
    let _ = ninth.send(Ok(record_of(box_row(9, 1, 1), box_entries())));
    cx.run_until_parked();
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_RECORDS_ID),
        None,
        "row 9's record is not drawn as row 8's"
    );
    assert_eq!(label_of(cx, window, record_entry_id(0)), None);
    let own = json!({"time": "2026-12-08T09:00:00Z", "result": "permit", "action": "shell:exec", "resource": "cargo build"});
    assert!(
        eighth
            .send(Ok(record_of(box_row(8, 4, 0), vec![own])))
            .is_ok(),
        "row 8's read waits"
    );
    cx.run_until_parked();
    assert_eq!(
        label_of(cx, window, record_entry_id(0)).as_deref(),
        Some("2026-12-08T09:00:00Z"),
        "row 8's own record is drawn"
    );
    assert_eq!(label_of(cx, window, record_entry_id(1)), None);
}

#[gpui_kit::test]
fn a_record_of_five_thousand_entries_is_built_once_and_drawn_in_part(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let entries: Vec<Value> = (0..5_000)
        .map(|n| {
            let result = if n % 2 == 0 { "deny" } else { "permit" };
            json!({"time": format!("2026-12-09T10:00:00.{n:04}Z"), "result": result,
                   "action": "shell:exec", "resource": "git status"})
        })
        .collect();
    let before = entry_builds();
    let (window, _fake) = open_sheet(
        cx,
        &mercury,
        box_row(9, 1, 1),
        vec![box_row(9, 1, 1)],
        Ok(record_of(box_row(9, 1, 1), entries)),
    );
    for _ in 0..3 {
        with_window(cx, window, |_, _| ());
    }
    click(cx, window, DENIED_ONLY_ID);
    assert_eq!(
        label_of(cx, window, record_entry_id(1)).as_deref(),
        Some("2026-12-09T10:00:00.0002Z"),
        "Denied only shows the denied entries"
    );
    click(cx, window, DENIED_ONLY_ID);
    assert_eq!(
        label_of(cx, window, record_entry_id(1)).as_deref(),
        Some("2026-12-09T10:00:00.0001Z")
    );
    assert_eq!(
        entry_builds() - before,
        1,
        "the entries are built once, when the answer comes"
    );
    assert!(drawn(cx, window, record_entry_id(0)));
    assert!(
        !drawn(cx, window, record_entry_id(4_999)),
        "only the entries in view are drawn"
    );
}

/// A record of row 8's own, one entry at `OWN_TIME`.
const OWN_TIME: &str = "2026-12-08T09:00:00Z";

fn row_8_s_own() -> SandboxRecord {
    let own = json!({"time": OWN_TIME, "result": "permit", "action": "shell:exec", "resource": "cargo build"});
    record_of(box_row(8, 4, 0), vec![own])
}

#[gpui_kit::test]
fn a_record_drawn_is_hidden_once_another_row_is_chosen(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let (window, fake) = open_sheet(
        cx,
        &mercury,
        box_row(9, 1, 1),
        vec![box_row(9, 1, 1), box_row(8, 4, 0)],
        Ok(record_of(box_row(9, 1, 1), box_entries())),
    );
    assert!(label_of(cx, window, record_entry_id(0)).is_some());
    let _eighth = fake.hold_record();
    click(cx, window, record_row_id(8));
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_RECORDS_ID),
        None,
        "row 9's record is not drawn while row 8's is read"
    );
    assert_eq!(label_of(cx, window, record_entry_id(0)), None);
}

#[gpui_kit::test]
fn a_late_answer_for_a_row_no_longer_chosen_leaves_the_chosen_one_drawn(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(9, 1, 1)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(Ok(vec![box_row(9, 1, 1), box_row(8, 4, 0)]));
    let ninth = fake.hold_record();
    let eighth = fake.hold_record();
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    click(cx, window, record_row_id(8));
    assert!(eighth.send(Ok(row_8_s_own())).is_ok(), "row 8's read waits");
    cx.run_until_parked();
    assert_eq!(
        label_of(cx, window, record_entry_id(0)).as_deref(),
        Some(OWN_TIME)
    );
    // Row 9's read may have been given up: whether it still listens is not what this test is
    // about.
    let _ = ninth.send(Ok(record_of(box_row(9, 1, 1), box_entries())));
    cx.run_until_parked();
    assert_eq!(
        label_of(cx, window, record_entry_id(0)).as_deref(),
        Some(OWN_TIME),
        "row 8 stays drawn after row 9's late answer"
    );
    assert!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).is_some());
}

#[gpui_kit::test]
fn a_sheet_opened_again_draws_only_its_own_answers(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(9, 1, 1)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(Ok(vec![box_row(9, 1, 1)]));
    let first = fake.hold_record();
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    click(cx, window, RECORD_SHEET_CLOSE_ID);
    fake.queue_rows(Ok(vec![box_row(9, 1, 1)]));
    let second = fake.hold_record();
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    assert_eq!(
        fake.calls.borrow().len(),
        5,
        "the sheet read its list and record again"
    );
    let _ = first.send(Ok(record_of(box_row(9, 1, 1), box_entries())));
    cx.run_until_parked();
    assert_eq!(
        label_of(cx, window, record_entry_id(0)),
        None,
        "the first sheet's answer is not the second's"
    );
    assert!(
        second.send(Ok(record_of(box_row(9, 1, 1), vec![]))).is_ok(),
        "the second sheet's read waits"
    );
    cx.run_until_parked();
    assert!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).is_some());
    assert_eq!(label_of(cx, window, record_entry_id(0)), None);
}

/// Mercury's and Venus's tabs side by side, Venus's group used last and each bar's record line
/// drawn; the reads of a sheet of Mercury's are queued.
fn side_by_side(cx: &mut TestAppContext) -> (TabsShell, Rc<FakeSandboxes>, AgentId, AgentId) {
    let (shell, fake, mercury, venus) = side_by_side_agents(cx);
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    fake.queue_record(Ok(record_of(box_row(1, 1, 0), vec![])));
    (shell, fake, mercury.id, venus.id)
}

/// [`side_by_side`]'s two agents, nothing queued for a sheet.
fn side_by_side_agents(cx: &mut TestAppContext) -> (TabsShell, Rc<FakeSandboxes>, Agent, Agent) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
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
    assert_eq!(
        shell.active(cx),
        Some(venus.id),
        "Venus's group was used last"
    );
    assert!(record_line_in(cx, shell.window, mercury.id).is_some());
    (shell, fake, mercury, venus)
}

/// The reads of a sheet of `agent`'s, after the bars' own two.
fn sheet_reads_of(agent: AgentId) -> [SandboxCall; 2] {
    [
        SandboxCall::Records { agent, limit: 100 },
        SandboxCall::Record { agent, record: 1 },
    ]
}

#[gpui_kit::test]
fn the_line_opens_the_sheet_of_its_own_bar_s_agent(cx: &mut TestAppContext) {
    let (shell, fake, mercury, _) = side_by_side(cx);
    with_window(cx, shell.window, |window, cx| {
        window
            .within(chat_panel_id(mercury))
            .click(AGENT_BAR_RECORD_LINE_ID, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        fake.calls.borrow()[2..],
        sheet_reads_of(mercury),
        "the sheet is of the agent whose bar was pressed"
    );
}

#[gpui_kit::test]
fn the_sheet_s_title_in_the_line_s_place_opens_the_sheet_of_its_own_bar_s_agent(
    cx: &mut TestAppContext,
) {
    let (shell, fake, mercury, venus) = side_by_side_agents(cx);
    // Mercury's turn kept no record of its own: the newest is still the turn before's.
    let state = &shell.state;
    agent_event(cx, state, update_of(&mercury, AgentState::Working), 2);
    assert_eq!(fake.calls.borrow().len(), 2, "a turn's start reads nothing");
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    agent_event(cx, state, update_of(&mercury, AgentState::Done), 3);
    assert_eq!(fake.calls.borrow().len(), 3, "Mercury's turn's end is read");
    assert_eq!(record_line_in(cx, shell.window, mercury.id), None);
    assert_eq!(
        shell.active(cx),
        Some(venus.id),
        "Venus's group is still the one used last"
    );
    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    fake.queue_record(Ok(record_of(box_row(1, 1, 0), vec![])));
    // From the keyboard: a pointer press in Mercury's group makes Mercury the active agent
    // before the click, so only the keyboard can tell the bar's own agent from the active one.
    assert!(
        tab_to_in_panel(cx, shell.window, mercury.id, AGENT_BAR_RECORDS_ID),
        "Mercury's button takes the keyboard"
    );
    assert_eq!(
        shell.active(cx),
        Some(venus.id),
        "the keyboard alone leaves Venus the active agent"
    );
    with_window(cx, shell.window, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(
        fake.calls.borrow()[3..],
        sheet_reads_of(mercury.id),
        "the sheet is of the agent whose bar was pressed, not the active one"
    );
}

/// Presses Tab until `id` within `agent`'s chat panel has the keyboard, at most 64 times;
/// whether it has it.
fn tab_to_in_panel(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    agent: AgentId,
    id: &'static str,
) -> bool {
    for _ in 0..64 {
        let focused = with_window(cx, window, |window, cx| {
            let focused = window
                .within(chat_panel_id(agent))
                .try_find(id)
                .and_then(|element| element.focused())
                == Some(true);
            if !focused {
                window.press("tab", cx);
            }
            focused
        });
        if focused {
            return true;
        }
    }
    false
}

#[gpui_kit::test]
fn the_line_pressed_from_the_keyboard_opens_the_sheet_of_its_own_bar_s_agent(
    cx: &mut TestAppContext,
) {
    let (shell, fake, mercury, venus) = side_by_side(cx);
    assert!(
        tab_to_in_panel(cx, shell.window, mercury, AGENT_BAR_RECORD_LINE_ID),
        "Mercury's record line takes the keyboard"
    );
    assert_eq!(
        shell.active(cx),
        Some(venus),
        "the keyboard alone leaves Venus the active agent"
    );
    with_window(cx, shell.window, |window, cx| window.press("enter", cx));
    cx.run_until_parked();
    assert_eq!(
        fake.calls.borrow()[2..],
        sheet_reads_of(mercury),
        "the sheet is of the agent whose bar was pressed, not the active one"
    );
}

#[gpui_kit::test]
fn the_chosen_record_s_head(cx: &mut TestAppContext) {
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let head = row(
        5,
        SandboxKind::DockerSandboxes,
        RecordState::Read,
        json!({
            "counts": {"hosts": {"allowed": 1, "blocked": 0}},
            "held_back": ["LOG_LEVEL"],
            "said": "Its branch agent/Venus is on this computer.",
            "unplaced": [{"variable": "NPM_TOKEN", "reason": "header"}],
            "truncated": true,
            "note": "A note of the tool's.",
        }),
    );
    let (window, _fake) = open_sheet(
        cx,
        &venus,
        docker_row(5, 1, 0),
        vec![head.clone()],
        Ok(record_of(head, vec![])),
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_RECORDS_ID).as_deref(),
        Some(records_text(SandboxKind::DockerSandboxes))
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_SAID_ID).as_deref(),
        Some("Its branch agent/Venus is on this computer.")
    );
    assert_eq!(label_of(cx, window, RECORD_SHEET_HELD_BACK_ID).as_deref(),
               Some("Not given to this sandboxed agent: LOG_LEVEL. Give each a route in Settings to pass it."));
    assert_eq!(label_of(cx, window, record_unplaced_id(0)).as_deref(),
               Some("Docker Sandboxes cannot place the header of NPM_TOKEN: change each route's header to bearer, token or a named header."));
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_TRUNCATED_ID).as_deref(),
        Some(TRUNCATED_TEXT)
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_NOTE_ID).as_deref(),
        Some("A note of the tool's.")
    );
}

#[gpui_kit::test]
fn a_blocked_docker_host_shows_the_command_that_allows_it(cx: &mut TestAppContext) {
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let (window, _fake) = open_sheet(
        cx,
        &venus,
        docker_row(5, 1, 1),
        vec![docker_row(5, 1, 1)],
        Ok(record_of(docker_row(5, 1, 1), vec![blocked_entry()])),
    );
    assert_eq!(label_of(cx, window, record_blocked_id(0)).as_deref(),
               Some("Blocked: no rule allows it. To allow it for this agent, run in a terminal: sbx policy allow network --sandbox sa-000000-000000000000 telemetry.example.com."));
}

#[gpui_kit::test]
fn copy_puts_the_command_without_the_full_stop_on_the_clipboard(cx: &mut TestAppContext) {
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let unnamed = json!({"host": "old.example.com", "count": 1, "result": "blocked"});
    let (window, _fake) = open_sheet(
        cx,
        &venus,
        docker_row(5, 0, 2),
        vec![docker_row(5, 0, 2)],
        Ok(record_of(
            docker_row(5, 0, 2),
            vec![blocked_entry(), unnamed],
        )),
    );
    click(cx, window, record_blocked_copy_id(0));
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("sbx policy allow network --sandbox sa-000000-000000000000 telemetry.example.com")
    );
    assert_eq!(
        label_of(cx, window, record_blocked_id(1)).as_deref(),
        Some(BLOCKED_TEXT)
    );
    assert!(
        !drawn(cx, window, record_blocked_copy_id(1)),
        "an entry with no command offers nothing to copy"
    );
}

#[gpui_kit::test]
fn an_empty_list_says_so(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let (window, fake) = open_sheet(
        cx,
        &mercury,
        box_row(9, 1, 1),
        vec![],
        Ok(record_of(box_row(9, 1, 1), vec![])),
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_EMPTY_ID).as_deref(),
        Some(NO_RECORDS_TEXT)
    );
    assert_eq!(
        fake.calls.borrow().len(),
        2,
        "no record is read from an empty list"
    );
}

#[gpui_kit::test]
fn an_entry_s_values_are_drawn_under_their_columns(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let entry = json!({"time": "2026-12-09T10:00:01Z", "result": "deny", "action": "net:connect",
                       "resource": "blocked.example.com:443", "rule": "no-egress",
                       "reason": "not on the list"});
    let (window, _fake) = open_sheet(
        cx,
        &mercury,
        box_row(9, 0, 1),
        vec![box_row(9, 0, 1)],
        Ok(record_of(box_row(9, 0, 1), vec![entry])),
    );
    let (values, captions) = with_window(cx, window, |window, _| {
        let values = texts_within(window, &record_entry_id(0));
        let sheet = texts_within(window, &ElementId::from(RECORD_SHEET_ID));
        let captions: Vec<_> = COLUMNS
            .iter()
            .map(|caption| {
                sheet
                    .iter()
                    .find(|(text, _)| text == caption)
                    .map(|(_, bounds)| bounds.origin.x)
            })
            .collect();
        (values, captions)
    });
    let texts: Vec<&str> = values.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "2026-12-09T10:00:01Z",
            "deny",
            "net:connect",
            "blocked.example.com:443",
            "no-egress",
            "not on the list"
        ]
    );
    let lefts: Vec<_> = values
        .iter()
        .map(|(_, bounds)| Some(bounds.origin.x))
        .collect();
    assert_eq!(
        lefts, captions,
        "each value starts under its column's caption"
    );
}

#[gpui_kit::test]
fn a_failed_read_says_the_daemon_s_sentence(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let (window, _fake) = open_sheet(
        cx,
        &mercury,
        box_row(4, 1, 0),
        vec![box_row(4, 1, 0)],
        Err(FakeIntents::api_error(
            404,
            "not_found",
            "the record was not found",
        )),
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_ERROR_ID).as_deref(),
        Some("the record was not found")
    );
}

#[gpui_kit::test]
fn a_failed_list_read_says_the_daemon_s_sentence(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(Err(FakeIntents::api_error(
        500,
        "internal",
        "the records could not be listed",
    )));
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_ERROR_ID).as_deref(),
        Some("the records could not be listed")
    );
    assert_eq!(
        fake.calls.borrow().len(),
        2,
        "no record is read without a list"
    );
}

#[gpui_kit::test]
fn a_read_with_no_answer_in_time_says_so(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    // No answer is queued for the record: it never comes.
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID), None);
    cx.executor()
        .advance_clock(DEFAULT_COMMAND_TIMEOUT + Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
}

/// How many reads of one record the sheet made.
fn record_reads(fake: &FakeSandboxes) -> usize {
    fake.calls
        .borrow()
        .iter()
        .filter(|call| matches!(call, SandboxCall::Record { .. }))
        .count()
}

#[gpui_kit::test]
fn a_read_given_up_when_the_link_goes_away_is_made_again_when_it_returns(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    let _unanswered = fake.hold_record();
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_OFFLINE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID), None);
    // The bar reads its agent again too, and may take either list answer.
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    fake.queue_record(Ok(record_of(box_row(4, 1, 0), box_entries())));
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_OFFLINE_ID),
        None,
        "the offline line follows the link"
    );
    assert_eq!(record_reads(&fake), 2, "the record is read again");
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_RECORDS_ID).as_deref(),
        Some(records_text(SandboxKind::StrandsBox))
    );
}

#[gpui_kit::test]
fn a_list_read_given_up_when_the_link_goes_away_is_made_again_when_it_returns(
    cx: &mut TestAppContext,
) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    let _unanswered = fake.hold_rows();
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_OFFLINE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    // The bar reads its agent again too, and may take either list answer.
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    fake.queue_record(Ok(record_of(box_row(4, 1, 0), box_entries())));
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert!(
        label_of(cx, window, record_row_id(4)).is_some(),
        "the list is read again"
    );
    assert_eq!(record_reads(&fake), 1);
    assert!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).is_some());
}

/// Opens Mercury's sheet, its list answering `rows` and its record 4 `record` (or never), with
/// the shell's state, to move the link.
fn open_sheet_moved(
    cx: &mut TestAppContext,
    rows: Result<Vec<SandboxRecordRow>, LinkError>,
    record: Option<Result<SandboxRecord, LinkError>>,
) -> (WindowHandle<Root>, Entity<ShellState>, Rc<FakeSandboxes>) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
    open_tab(cx, &state, mercury.id);
    fake.queue_rows(rows);
    if let Some(record) = record {
        fake.queue_record(record);
    }
    click(cx, window, AGENT_BAR_RECORD_LINE_ID);
    (window, state, fake)
}

/// How many times the sheet read the list; the bar's own reads ask for one row.
fn sheet_list_reads(fake: &FakeSandboxes) -> usize {
    fake.calls
        .borrow()
        .iter()
        .filter(|call| matches!(call, SandboxCall::Records { limit, .. } if *limit > 1))
        .count()
}

/// A request that ended before its whole answer came: its connection was lost.
fn connection_lost() -> LinkError {
    LinkError::Client(ClientError::Transport(
        "the connection was reset".to_owned(),
    ))
}

/// The link goes away and comes back; the bar's read of its agent then has an answer.
fn link_away_and_back(cx: &mut TestAppContext, state: &Entity<ShellState>, fake: &FakeSandboxes) {
    dispatch(
        cx,
        state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    dispatch(cx, state, Action::ConnectionChanged(Connection::Connected));
}

#[gpui_kit::test]
fn a_record_read_that_finds_the_link_lost_is_read_again_when_it_returns(cx: &mut TestAppContext) {
    let (window, state, fake) =
        open_sheet_moved(cx, Ok(vec![box_row(4, 1, 0)]), Some(Err(connection_lost())));
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_ERROR_ID),
        None,
        "a lost link is not a sentence"
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_OFFLINE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT),
        "the sheet says the link is away before the link does"
    );
    // On a remote link, the request that found the loss makes the link connect again.
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    fake.queue_rows(Ok(vec![box_row(4, 1, 0)]));
    let again = fake.hold_record();
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(record_reads(&fake), 2, "the record is read again");
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_OFFLINE_ID),
        None,
        "a read made again is no longer the link's absence"
    );
    let _ = again.send(Ok(record_of(box_row(4, 1, 0), box_entries())));
    cx.run_until_parked();
    assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID), None);
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_RECORDS_ID).as_deref(),
        Some(records_text(SandboxKind::StrandsBox))
    );
}

#[gpui_kit::test]
fn a_list_read_that_finds_the_link_lost_is_read_again_when_it_returns(cx: &mut TestAppContext) {
    let (window, state, fake) = open_sheet_moved(
        cx,
        Err(LinkError::Client(ClientError::Connect(
            "the connection was refused".to_owned(),
        ))),
        None,
    );
    assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID), None);
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_OFFLINE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    dispatch(
        cx,
        &state,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    // The bar reads its agent again too, and may take either list answer.
    let held = [fake.hold_rows(), fake.hold_rows()];
    fake.queue_record(Ok(record_of(box_row(4, 1, 0), box_entries())));
    dispatch(cx, &state, Action::ConnectionChanged(Connection::Connected));
    assert_eq!(sheet_list_reads(&fake), 2, "the list is read again");
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_OFFLINE_ID),
        None,
        "a read made again is no longer the link's absence"
    );
    for answer in held {
        let _ = answer.send(Ok(vec![box_row(4, 1, 0)]));
    }
    cx.run_until_parked();
    assert!(label_of(cx, window, record_row_id(4)).is_some());
    assert!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).is_some());
}

#[gpui_kit::test]
fn a_record_read_the_link_had_no_connection_for_says_so_and_its_row_reads_it_again(
    cx: &mut TestAppContext,
) {
    let (window, _state, fake) = open_sheet_moved(
        cx,
        Ok(vec![box_row(4, 1, 0)]),
        Some(Err(LinkError::NotConnected)),
    );
    assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID), None);
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_OFFLINE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT),
        "no event follows, and the sheet still says the link is away"
    );
    fake.queue_record(Ok(record_of(box_row(4, 1, 0), box_entries())));
    click(cx, window, record_row_id(4));
    assert_eq!(record_reads(&fake), 2);
    assert_eq!(label_of(cx, window, RECORD_SHEET_OFFLINE_ID), None);
    assert!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).is_some());
}

#[gpui_kit::test]
fn a_list_read_of_a_stopped_link_says_the_link_is_away(cx: &mut TestAppContext) {
    let (window, _state, _fake) = open_sheet_moved(cx, Err(LinkError::Stopped), None);
    assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID), None);
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_OFFLINE_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
}

#[gpui_kit::test]
fn a_record_the_client_timed_out_is_not_read_again_when_the_link_returns(cx: &mut TestAppContext) {
    let (window, state, fake) = open_sheet_moved(
        cx,
        Ok(vec![box_row(4, 1, 0)]),
        Some(Err(LinkError::Client(ClientError::Timeout))),
    );
    let said = label_of(cx, window, RECORD_SHEET_ERROR_ID);
    assert!(said.is_some(), "a timeout is said");
    link_away_and_back(cx, &state, &fake);
    assert_eq!(
        record_reads(&fake),
        1,
        "only what the link lost is read again"
    );
    assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID), said);
}

#[gpui_kit::test]
fn a_list_the_daemon_refused_is_not_read_again_when_the_link_returns(cx: &mut TestAppContext) {
    let (window, state, fake) = open_sheet_moved(
        cx,
        Err(FakeIntents::api_error(
            500,
            "internal",
            "the records could not be listed",
        )),
        None,
    );
    link_away_and_back(cx, &state, &fake);
    assert_eq!(
        sheet_list_reads(&fake),
        1,
        "only what the link lost is read again"
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_ERROR_ID).as_deref(),
        Some("the records could not be listed")
    );
}

#[gpui_kit::test]
fn a_record_read_whole_is_not_read_again_when_the_link_returns(cx: &mut TestAppContext) {
    let (window, state, fake) = open_sheet_moved(
        cx,
        Ok(vec![box_row(4, 1, 0)]),
        Some(Ok(record_of(box_row(4, 1, 0), box_entries()))),
    );
    assert!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).is_some());
    link_away_and_back(cx, &state, &fake);
    assert_eq!(
        record_reads(&fake),
        1,
        "only what the link lost is read again"
    );
    assert!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).is_some());
}

#[gpui_kit::test]
fn a_failed_row_pressed_again_while_it_is_read_again_is_not_read_twice(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let (window, fake) = open_sheet(
        cx,
        &mercury,
        box_row(4, 1, 0),
        vec![box_row(4, 1, 0), box_row(3, 1, 0)],
        Err(FakeIntents::api_error(
            500,
            "internal",
            "the record could not be read",
        )),
    );
    let _third = fake.hold_record();
    let fourth = fake.hold_record();
    click(cx, window, record_row_id(3));
    // Back to the failed row: its failure is kept while it is read again.
    click(cx, window, record_row_id(4));
    assert_eq!(record_reads(&fake), 3);
    click(cx, window, record_row_id(4));
    assert_eq!(
        record_reads(&fake),
        3,
        "the read already out is not made again"
    );
    let _ = fourth.send(Ok(record_of(box_row(4, 1, 0), box_entries())));
    cx.run_until_parked();
    assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID), None);
    assert!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).is_some());
}

#[gpui_kit::test]
fn a_failed_record_is_read_again_when_its_row_is_pressed(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let (window, fake) = open_sheet(
        cx,
        &mercury,
        box_row(4, 1, 0),
        vec![box_row(4, 1, 0)],
        Err(FakeIntents::api_error(
            500,
            "internal",
            "the record could not be read",
        )),
    );
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_ERROR_ID).as_deref(),
        Some("the record could not be read")
    );
    fake.queue_record(Ok(record_of(box_row(4, 1, 0), box_entries())));
    click(cx, window, record_row_id(4));
    assert_eq!(record_reads(&fake), 2, "the failed row is read again");
    assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID), None);
    assert!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).is_some());
    click(cx, window, record_row_id(4));
    assert_eq!(record_reads(&fake), 2, "a row read whole is not read again");
}

#[gpui_kit::test]
fn the_sheet_closes(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let (window, _fake) = open_sheet(
        cx,
        &mercury,
        box_row(9, 1, 1),
        vec![box_row(9, 1, 1)],
        Ok(record_of(box_row(9, 1, 1), vec![])),
    );
    click(cx, window, RECORD_SHEET_CLOSE_ID);
    assert_eq!(label_of(cx, window, RECORD_SHEET_TITLE_ID), None);
}

/// Presses Tab until `id` has the keyboard, at most 64 times; whether it took it.
fn tab_to(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    (0..64).any(|_| {
        with_window(cx, window, |window, cx| {
            let focused = window
                .try_find(id.clone())
                .and_then(|found| found.focused())
                == Some(true);
            if !focused {
                window.press("tab", cx);
            }
            focused
        })
    })
}

/// Opens Venus's sheet on a Docker Sandboxes record of forty blocked hosts, each with `Copy`.
fn open_forty_blocked(cx: &mut TestAppContext) -> WindowHandle<Root> {
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let (window, _fake) = open_sheet(
        cx,
        &venus,
        docker_row(5, 0, 40),
        vec![docker_row(5, 0, 40)],
        Ok(record_of(docker_row(5, 0, 40), vec![blocked_entry(); 40])),
    );
    window
}

#[gpui_kit::test]
fn an_entry_out_of_view_is_reached_from_the_keyboard(cx: &mut TestAppContext) {
    let window = open_forty_blocked(cx);
    let last = record_blocked_copy_id(39);
    assert!(
        !drawn(cx, window, last.clone()),
        "the last entry is out of view"
    );
    assert!(
        tab_to(cx, window, RECORD_SHEET_ENTRIES_ID),
        "the entries take the keyboard"
    );
    with_window(cx, window, |window, cx| window.press("end", cx));
    cx.run_until_parked();
    assert!(drawn(cx, window, last.clone()), "End shows the last entry");
    assert!(tab_to(cx, window, last), "Tab reaches its Copy");
}

#[gpui_kit::test]
fn a_scroll_key_on_a_focused_copy_never_strands_the_keyboard(cx: &mut TestAppContext) {
    let window = open_forty_blocked(cx);
    let last = record_blocked_copy_id(39);
    assert!(tab_to(cx, window, RECORD_SHEET_ENTRIES_ID));
    with_window(cx, window, |window, cx| window.press("end", cx));
    cx.run_until_parked();
    assert!(
        tab_to(cx, window, last.clone()),
        "Tab reaches the last Copy"
    );
    // Home on the Copy scrolls it out of view.
    with_window(cx, window, |window, cx| window.press("home", cx));
    cx.run_until_parked();
    assert!(drawn(cx, window, record_blocked_copy_id(0)));
    assert!(!drawn(cx, window, last.clone()));
    with_window(cx, window, |window, cx| window.press("end", cx));
    cx.run_until_parked();
    assert!(drawn(cx, window, last), "the keys still scroll the entries");
    with_window(cx, window, |window, cx| window.press("escape", cx));
    cx.run_until_parked();
    assert_eq!(
        label_of(cx, window, RECORD_SHEET_TITLE_ID),
        None,
        "Escape still closes the sheet"
    );
}

#[gpui_kit::test]
fn escape_closes_the_sheet_from_its_entries(cx: &mut TestAppContext) {
    let window = open_forty_blocked(cx);
    assert!(tab_to(cx, window, RECORD_SHEET_ENTRIES_ID));
    with_window(cx, window, |window, cx| window.press("escape", cx));
    cx.run_until_parked();
    assert_eq!(label_of(cx, window, RECORD_SHEET_TITLE_ID), None);
}

/// Presses `key` where the keyboard is, then lets what it started run.
fn press_key(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    cx.run_until_parked();
}

/// Presses Escape; whether the sheet closed.
fn escape_closes(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    press_key(cx, window, "escape");
    label_of(cx, window, RECORD_SHEET_TITLE_ID).is_none()
}

/// Opens Venus's sheet on rows 5 and 4, record 5 of forty blocked hosts drawn; the box has
/// the keyboard, or with `on_last_copy` the last entry's `Copy` has it.
fn open_two_rows_with_the_keyboard_in_the_entries(
    cx: &mut TestAppContext,
    on_last_copy: bool,
) -> (WindowHandle<Root>, Rc<FakeSandboxes>) {
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let (window, fake) = open_sheet(
        cx,
        &venus,
        docker_row(5, 0, 40),
        vec![docker_row(5, 0, 40), docker_row(4, 0, 40)],
        Ok(record_of(docker_row(5, 0, 40), vec![blocked_entry(); 40])),
    );
    assert!(tab_to(cx, window, RECORD_SHEET_ENTRIES_ID));
    if on_last_copy {
        press_key(cx, window, "end");
        assert!(tab_to(cx, window, record_blocked_copy_id(39)));
    }
    (window, fake)
}

#[gpui_kit::test]
fn a_row_pressed_while_the_entries_have_the_keyboard_leaves_escape_working(
    cx: &mut TestAppContext,
) {
    let (window, fake) = open_two_rows_with_the_keyboard_in_the_entries(cx, false);
    let _fourth = fake.hold_record();
    click(cx, window, record_row_id(4));
    assert!(
        !drawn(cx, window, RECORD_SHEET_ENTRIES_ID),
        "no box while row 4 is read"
    );
    assert!(escape_closes(cx, window), "Escape still closes the sheet");
}

/// Whether `id` has the keyboard.
fn has_keyboard(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) -> bool {
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|found| found.focused()) == Some(true)
    })
}

#[gpui_kit::test]
fn a_row_pressed_while_the_entries_have_the_keyboard_leaves_tab_in_the_sheet(
    cx: &mut TestAppContext,
) {
    let (window, fake) = open_two_rows_with_the_keyboard_in_the_entries(cx, false);
    let _fourth = fake.hold_record();
    click(cx, window, record_row_id(4));
    press_key(cx, window, "tab");
    assert!(
        has_keyboard(cx, window, record_row_id(5)),
        "Tab goes on from the sheet, to its first row"
    );
}

#[gpui_kit::test]
fn a_filter_change_while_a_copy_has_the_keyboard_leaves_escape_working(cx: &mut TestAppContext) {
    let (window, _fake) = open_two_rows_with_the_keyboard_in_the_entries(cx, true);
    click(cx, window, DENIED_ONLY_ID);
    assert!(
        !drawn(cx, window, record_blocked_copy_id(39)),
        "the list starts again at its top"
    );
    assert!(escape_closes(cx, window), "Escape still closes the sheet");
}

#[gpui_kit::test]
fn a_new_answer_while_a_copy_has_the_keyboard_leaves_escape_working(cx: &mut TestAppContext) {
    let (window, fake) = open_two_rows_with_the_keyboard_in_the_entries(cx, true);
    let fourth = fake.hold_record();
    click(cx, window, record_row_id(4));
    let _ = fourth.send(Ok(record_of(
        docker_row(4, 0, 40),
        vec![blocked_entry(); 40],
    )));
    cx.run_until_parked();
    assert!(drawn(cx, window, RECORD_SHEET_ENTRIES_ID));
    assert!(escape_closes(cx, window), "Escape still closes the sheet");
}

#[gpui_kit::test]
fn a_failed_read_while_a_copy_has_the_keyboard_leaves_escape_working(cx: &mut TestAppContext) {
    let (window, fake) = open_two_rows_with_the_keyboard_in_the_entries(cx, true);
    let fourth = fake.hold_record();
    click(cx, window, record_row_id(4));
    let _ = fourth.send(Err(FakeIntents::api_error(
        500,
        "internal",
        "the record could not be read",
    )));
    cx.run_until_parked();
    assert!(label_of(cx, window, RECORD_SHEET_ERROR_ID).is_some());
    assert!(escape_closes(cx, window), "Escape still closes the sheet");
}

#[gpui_kit::test]
fn the_wheel_scrolling_a_focused_copy_away_leaves_the_keys_in_the_entries(cx: &mut TestAppContext) {
    let (window, _fake) = open_two_rows_with_the_keyboard_in_the_entries(cx, true);
    with_window(cx, window, |window, cx| {
        window.within(RECORD_SHEET_ID).scroll(
            RECORD_SHEET_ENTRIES_ID,
            ScrollDelta::Pixels(point(px(0.), px(100_000.))),
            cx,
        );
    });
    cx.run_until_parked();
    assert!(drawn(cx, window, record_blocked_copy_id(0)));
    assert!(!drawn(cx, window, record_blocked_copy_id(39)));
    press_key(cx, window, "end");
    assert!(
        drawn(cx, window, record_blocked_copy_id(39)),
        "the keys still scroll the entries"
    );
    assert!(escape_closes(cx, window), "Escape still closes the sheet");
}

/// Scrolls the entries' `Copy` that has the keyboard away with the wheel, as a person does.
fn wheel_the_focused_copy_away(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    with_window(cx, window, |window, cx| {
        window.within(RECORD_SHEET_ID).scroll(
            RECORD_SHEET_ENTRIES_ID,
            ScrollDelta::Pixels(point(px(0.), px(100_000.))),
            cx,
        );
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_entries_given_the_keyboard_back_are_ringed_by_the_next_frame_the_app_draws(
    cx: &mut TestAppContext,
) {
    let (window, _fake) = open_two_rows_with_the_keyboard_in_the_entries(cx, true);
    let entries = bounds_of(cx, window, RECORD_SHEET_ENTRIES_ID);
    let edge = point(entries.left() + px(0.5), entries.center().y);
    wheel_the_focused_copy_away(cx, window);
    // No frame is drawn here: the last one is the one the app drew by itself.
    let mut color = None;
    cx.update_window(window.into(), |_, window, _| {
        color = Some(quad_at(window, edge).border_color);
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    assert_eq!(color, Some(token("ring")), "the box is ringed at once");
}

#[gpui_kit::test]
fn a_focus_lost_listener_heard_after_the_sheets_does_not_take_the_keys_out_of_it(
    cx: &mut TestAppContext,
) {
    let (window, _fake) = open_two_rows_with_the_keyboard_in_the_entries(cx, true);
    // Made after the sheet, so heard after its own: it moves the keyboard to a node not drawn,
    // as a fallback outside the dialog would.
    let elsewhere = cx.new(|cx| cx.focus_handle());
    cx.update_window(window.into(), |_, window, cx| {
        elsewhere.update(cx, |_, cx| {
            cx.on_focus_lost(window, |elsewhere, window, cx| {
                elsewhere.focus(window, cx);
            })
            .detach();
        });
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    wheel_the_focused_copy_away(cx, window);
    assert!(
        has_keyboard(cx, window, RECORD_SHEET_ENTRIES_ID.into()),
        "the entries have the keyboard back"
    );
    press_key(cx, window, "end");
    assert!(
        drawn(cx, window, record_blocked_copy_id(39)),
        "the keys still scroll the entries"
    );
    assert!(escape_closes(cx, window), "Escape still closes the sheet");
}

#[gpui_kit::test]
fn the_sheet_the_keyboard_can_land_on_is_a_named_group(cx: &mut TestAppContext) {
    let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    let (window, _fake) = open_sheet(
        cx,
        &venus,
        docker_row(5, 0, 1),
        vec![docker_row(5, 0, 1)],
        Ok(record_of(docker_row(5, 0, 1), vec![blocked_entry()])),
    );
    let (role, label) = with_window(cx, window, |window, _| {
        window
            .try_find(RECORD_SHEET_ID)
            .map(|sheet| (sheet.role(), sheet.label().map(str::to_owned)))
            .unwrap_or_else(|| panic!("the sheet is drawn"))
    });
    assert_eq!(role, Some(Role::Group), "the sheet is a group");
    assert_eq!(label.as_deref(), Some(SHEET_TITLE), "the sheet is named");
}

/// Where the first entry's `Copy` stands, if it is drawn.
fn first_copy_top(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Option<Pixels> {
    with_window(cx, window, |window, _| {
        window
            .try_find(record_blocked_copy_id(0))
            .map(|found| found.bounds().top())
    })
}

#[gpui_kit::test]
fn down_and_up_scroll_the_entries_a_step(cx: &mut TestAppContext) {
    let window = open_forty_blocked(cx);
    assert!(tab_to(cx, window, RECORD_SHEET_ENTRIES_ID));
    let top = first_copy_top(cx, window).unwrap_or_else(|| panic!("the first entry is drawn"));
    press_key(cx, window, "down");
    assert_eq!(
        first_copy_top(cx, window),
        Some(top - px(20.)),
        "Down scrolls 20 px"
    );
    press_key(cx, window, "up");
    assert_eq!(first_copy_top(cx, window), Some(top), "Up scrolls back");
}

#[gpui_kit::test]
fn tab_goes_round_the_sheets_own_controls_only(cx: &mut TestAppContext) {
    let window = open_forty_blocked(cx);
    let controls = [
        record_row_id(5),
        DENIED_ONLY_ID.into(),
        RECORD_SHEET_ENTRIES_ID.into(),
    ]
    .into_iter()
    .chain((0..40).map(record_blocked_copy_id))
    .collect::<Vec<ElementId>>();
    assert!(has_keyboard(cx, window, RECORD_SHEET_CLOSE_ID.into()));
    let mut presses = 0;
    loop {
        press_key(cx, window, "tab");
        presses += 1;
        if has_keyboard(cx, window, RECORD_SHEET_CLOSE_ID.into()) {
            break;
        }
        assert!(
            controls
                .iter()
                .any(|control| has_keyboard(cx, window, control.clone())),
            "Tab press {presses} lands on one of the sheet's controls"
        );
        assert!(presses < 64, "Tab comes back to Close");
    }
}

#[gpui_kit::test]
fn page_down_and_page_up_scroll_the_entries_a_page(cx: &mut TestAppContext) {
    let window = open_forty_blocked(cx);
    assert!(tab_to(cx, window, RECORD_SHEET_ENTRIES_ID));
    let top = first_copy_top(cx, window).unwrap_or_else(|| panic!("the first entry is drawn"));
    press_key(cx, window, "pagedown");
    assert!(
        first_copy_top(cx, window).is_none_or(|paged| paged < top - px(60.)),
        "Page Down scrolls further than a few steps"
    );
    press_key(cx, window, "pageup");
    assert_eq!(
        first_copy_top(cx, window),
        Some(top),
        "Page Up scrolls back"
    );
}

/// The color of the entries' box's left edge, in the last frame.
fn entries_edge(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Hsla {
    let entries = bounds_of(cx, window, RECORD_SHEET_ENTRIES_ID);
    with_window(cx, window, |window, _| {
        quad_at(window, point(entries.left() + px(0.5), entries.center().y)).border_color
    })
}

/// A token's color in the dark theme the tests open the shell in.
fn token(name: &str) -> Hsla {
    srgb_to_hsla(dark_native().colors[name])
}

#[gpui_kit::test]
fn the_entries_box_is_a_named_list_ringed_while_it_has_the_keyboard(cx: &mut TestAppContext) {
    let window = open_forty_blocked(cx);
    let (role, label) = with_window(cx, window, |window, _| {
        window
            .try_find(RECORD_SHEET_ENTRIES_ID)
            .map(|entries| (entries.role(), entries.label().map(str::to_owned)))
            .unwrap_or_else(|| panic!("the entries' box is drawn"))
    });
    assert_eq!(role, Some(Role::List), "the box is a list");
    assert_eq!(label.as_deref(), Some(ENTRIES_LABEL), "the box is named");
    assert_eq!(
        entries_edge(cx, window),
        token("border"),
        "no ring without the keyboard"
    );
    assert!(tab_to(cx, window, RECORD_SHEET_ENTRIES_ID));
    assert_eq!(
        entries_edge(cx, window),
        token("ring"),
        "ringed with the keyboard"
    );
}

#[gpui_kit::test]
fn close_has_the_focus_and_escape_closes_the_sheet(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let (window, _fake) = open_sheet(
        cx,
        &mercury,
        box_row(9, 1, 1),
        vec![box_row(9, 1, 1)],
        Ok(record_of(box_row(9, 1, 1), vec![])),
    );
    let focused = with_window(cx, window, |window, _| {
        window
            .try_find(RECORD_SHEET_CLOSE_ID)
            .and_then(|close| close.focused())
    });
    assert_eq!(focused, Some(true), "Close has the focus");
    with_window(cx, window, |window, cx| window.press("escape", cx));
    cx.run_until_parked();
    assert_eq!(label_of(cx, window, RECORD_SHEET_TITLE_ID), None);
}

/// A record read that failed is made again when the selection changes, a
/// change of the shell's tabs alone: the bar follows the tabs.
#[gpui_kit::test]
fn a_failed_record_read_is_retried_when_the_selection_changes(cx: &mut TestAppContext) {
    let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    let venus = in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Idle);
    let fake = Rc::new(FakeSandboxes::default());
    fake.queue_rows(Err(FakeIntents::api_error(
        500,
        "internal",
        "no records here",
    )));
    let (_window, state) = open_bar(
        cx,
        with_sandboxes(vec![mercury.clone(), venus.clone()], vec![], &fake),
    );
    open_tab(cx, &state, mercury.id);
    assert_eq!(fake.calls.borrow().len(), 1, "the record was asked for");

    fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
    state.update(cx, |state, cx| {
        state.dispatch(Action::SelectAgent(venus.id), cx)
    });
    cx.run_until_parked();
    let calls = fake.calls.borrow();
    assert_eq!(calls.len(), 2, "the failed read was made again");
    assert!(
        matches!(calls[1], SandboxCall::Records { agent, .. } if agent == mercury.id),
        "the read made again is the failed one, of the active tab's agent: {:?}",
        calls[1]
    );
}
