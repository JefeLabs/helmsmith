mod common;

use chrono::{DateTime, Duration, Utc};
use common::intents::intent;
use common::sandboxes::{in_sandbox, sandbox_default, tool_status};
use helmsmith_center_host::HostError;
use helmsmith_client::{ClientError, LONG_OP_TOTAL_TIMEOUT};
use helmsmith_desktop_app::app::agent_rows_vm::{
    agent_dot, agent_marks, agent_rows, agent_rows_from, agent_rows_with, isolation_offer,
    new_agent_click, new_agent_entries, new_agent_entries_with, new_agent_plan,
    new_agent_plan_offering, new_agent_plan_with, new_agent_repo, repo_choices, sandbox_offer,
    state_dot, state_kind, state_label, state_token, AgentMark, NewAgentClick, NewAgentPlan,
};
use helmsmith_desktop_app::app::link::{LinkError, LinkErrorKind, LinkFailure};
use helmsmith_desktop_app::app::model::{Action, Connection, ShellModel};
use helmsmith_desktop_app::app::programs_vm::{ProgramWarning, RowProgramVm, RowPrograms};
use helmsmith_desktop_app::app::record_vm::place_line;
use helmsmith_desktop_app::app::tabs::TabError;
use helmsmith_desktop_app::app::view_models::{
    agent_initial, banner_text, center_rect, close_description, command_error_text,
    connection_banner, create_wait, create_wait_placed, discard_title, is_undelivered_work,
    new_set_copies, repo_title, restart_banner, restart_failed_banner, restart_question,
    status_to_show, still_mismatched_banner, tab_error_text, tab_title, BannerAction,
    BannerSeverity, DotFill, DotStyle, LeftPaneMode, StateKind, StatusMessage,
    CLOSE_AND_DISCARD_LABEL, CLOSE_BOX_SET_TEXT, CLOSE_BOX_WORKTREE_TEXT, CLOSE_CONTAINER_TEXT,
    CLOSE_IN_PLACE_TEXT, CLOSE_SANDBOX_SET_TEXT, CLOSE_SANDBOX_WORKTREE_TEXT, CLOSE_SET_TEXT,
    CLOSE_WORKTREE_TEXT, CONTAINER_COMMAND_TIMEOUT, DAEMON_SILENT_TEXT, MAKING_COPIES_TEXT,
    NEED_REPO_TEXT, NEWER_DAEMON_BANNER, NOT_CONNECTED_TEXT, OLDER_DAEMON_BANNER, OPEN_CHAT_FAILED,
    OTHER_BUILD_BANNER, RESTART_FAILED_BANNER, SANDBOX_CREATE_TIMEOUT, SET_COPY_TIMEOUT,
    STILL_MISMATCHED_BANNER,
};
use helmsmith_desktop_app::app::working_copies_vm::{
    gets_a_set, new_agents_get_a_set, META_HOLDS_A_COPY,
};
use helmsmith_desktop_app::app::workspaces::RuntimeShape::{Circle, Triangle};
use helmsmith_protocol::agent::{
    Agent, AgentCopy, AgentProgram, AgentState, Isolation, Repo, SourceControl,
    CONTAINER_CLONE_TIMEOUT, MAX_SET_COPIES,
};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::intent::{AgentDefaults, IntentState, IsolationSettings, Phase};
use helmsmith_protocol::palette::AgentColor;
use helmsmith_protocol::program::{ContainerEngineStatus, EngineState};
use helmsmith_protocol::sandbox::{
    AgentSandbox, SandboxChoice, SandboxKind, SandboxState, SandboxStatus,
};

fn agent(name: &str) -> Agent {
    let at: DateTime<Utc> = "2026-11-24T09:00:00Z".parse().unwrap();
    Agent {
        id: AgentId::new(),
        name: name.into(),
        color: AgentColor {
            l: 0.5,
            c: 0.2,
            h: 100.0,
        },
        repo_id: RepoId::new(),
        worktree_path: "/tmp/wt".into(),
        branch: Some(format!("agent/{name}")),
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: at,
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
        delivery: None,
        sandbox: None,
        model: None,
        effort: None,
        work_session_id: None,
        working_copies: Vec::new(),
        has_set: false,
        in_cli: None,
        role: None,
    }
}

/// A link failure other than a version mismatch.
fn failed(message: &str) -> LinkFailure {
    LinkFailure::Other {
        message: message.into(),
        kind: LinkErrorKind::Unreachable,
    }
}

#[test]
fn no_banner_while_connected() {
    assert_eq!(banner_text("Local", &Connection::Connected, None), None);
    assert_eq!(
        banner_text(
            "Local",
            &Connection::Connected,
            Some(&failed("stale error"))
        ),
        None,
        "a leftover error never shows once connected"
    );
}

#[test]
fn connecting_banner_without_an_error() {
    assert_eq!(
        banner_text("Local", &Connection::Connecting, None).as_deref(),
        Some("Connecting to the daemon on Local…")
    );
}

#[test]
fn reconnecting_banner_without_an_error() {
    assert_eq!(
        banner_text("Local", &Connection::Reconnecting, None).as_deref(),
        Some("Reconnecting to the daemon on Local…")
    );
}

#[test]
fn the_error_goes_on_a_second_line() {
    assert_eq!(
        banner_text(
            "Local",
            &Connection::Reconnecting,
            Some(&failed("could not start /x/helmsmithd: not found"))
        )
        .as_deref(),
        Some("Reconnecting to the daemon on Local…\ncould not start /x/helmsmithd: not found")
    );
    assert_eq!(
        banner_text("Local", &Connection::Connecting, Some(&failed("refused"))).as_deref(),
        Some("Connecting to the daemon on Local…\nrefused")
    );
}

#[test]
fn the_banner_names_the_daemon_on_the_runtime() {
    assert_eq!(
        banner_text("this computer", &Connection::Connecting, None).as_deref(),
        Some("Connecting to the daemon on this computer…")
    );
    assert_eq!(
        banner_text(
            "build box",
            &Connection::Reconnecting,
            Some(&failed("no answer"))
        )
        .as_deref(),
        Some("Reconnecting to the daemon on build box…\nno answer")
    );
    assert_eq!(
        banner_text("build box", &Connection::Connecting, None).as_deref(),
        Some("Connecting to the daemon on build box…")
    );
    assert_eq!(
        banner_text(
            "build box",
            &Connection::Reconnecting,
            Some(&failed("refused"))
        )
        .as_deref(),
        Some("Reconnecting to the daemon on build box…\nrefused")
    );
    assert_eq!(
        status_to_show(
            "Local",
            &Connection::Reconnecting,
            Some(&failed("refused")),
            None
        ),
        Some(StatusMessage::info(
            "Reconnecting to the daemon on Local…: refused"
        ))
    );
    // The version mismatch sentence does not change.
    let mismatch = LinkFailure::VersionMismatch {
        running: "0.0.9".into(),
        expected: "0.1.0".into(),
    };
    assert_eq!(
        banner_text("build box", &Connection::Reconnecting, Some(&mismatch)).as_deref(),
        Some(
            "A different Helmsmith daemon version is running (0.0.9; this app needs \
             0.1.0). Quit it to continue."
        )
    );
}

#[test]
fn the_restart_question_counts_agents_and_work() {
    use helmsmith_client::BuildOrder::{Older, Unknown};
    assert_eq!(
        restart_question(1, Some(0), Older),
        "Restart the daemon? 1 agent is working in it."
    );
    assert_eq!(
        restart_question(2, None, Older),
        "Restart the daemon? 2 agents are working in it."
    );
    assert_eq!(
        restart_question(0, Some(1), Older),
        "Restart the daemon? It is still finishing work."
    );
    assert_eq!(
        restart_question(0, None, Older),
        "Restart the daemon? It may still be finishing work."
    );
    assert_eq!(
        restart_question(0, Some(0), Unknown),
        "Restart the daemon? It is another build of Helmsmith."
    );
}

#[test]
fn the_question_has_restart_and_not_now() {
    let banner = restart_banner(2, Some(0), helmsmith_client::BuildOrder::Older, false);
    assert_eq!(banner.severity, BannerSeverity::Error);
    assert_eq!(
        banner.text,
        "Restart the daemon? 2 agents are working in it."
    );
    assert_eq!(
        banner.actions,
        vec![BannerAction::RestartDaemon, BannerAction::NotNow]
    );
    // The link's question reads the same.
    let asked = LinkFailure::RestartAsked {
        running_agents: 2,
        busy: Some(0),
        order: helmsmith_client::BuildOrder::Older,
    };
    assert_eq!(
        connection_banner("Local", &Connection::Reconnecting, Some(&asked)),
        Some(banner)
    );
}

#[test]
fn not_now_leaves_a_restart_banner() {
    use helmsmith_client::BuildOrder::{Older, Unknown};
    let older = restart_banner(2, Some(0), Older, true);
    assert_eq!(older.text, OLDER_DAEMON_BANNER);
    assert_eq!(older.actions, vec![BannerAction::RestartDaemon]);
    let other = restart_banner(0, Some(0), Unknown, true);
    assert_eq!(other.text, OTHER_BUILD_BANNER);
    assert_eq!(other.actions, vec![BannerAction::RestartDaemon]);
}

#[test]
fn a_mismatch_left_after_a_restart_has_restart() {
    let banner = still_mismatched_banner();
    assert_eq!(banner.text, STILL_MISMATCHED_BANNER);
    assert_eq!(banner.actions, vec![BannerAction::RestartDaemon]);
    assert!(!banner.text.contains("Quit it"));
    let failure = LinkFailure::Stopped {
        message: STILL_MISMATCHED_BANNER.into(),
        kind: LinkErrorKind::StillMismatched,
    };
    assert_eq!(
        connection_banner("Local", &Connection::Reconnecting, Some(&failure)),
        Some(banner)
    );
}

#[test]
fn a_failed_stop_has_retry() {
    let banner = restart_failed_banner("the daemon on this home did not stop");
    assert!(
        banner.text.starts_with(RESTART_FAILED_BANNER),
        "{}",
        banner.text
    );
    assert!(banner.text.contains("did not stop"), "{}", banner.text);
    assert!(!banner.text.contains("Quit it"));
    assert_eq!(banner.actions, vec![BannerAction::RetryRestart]);
}

#[test]
fn a_newer_daemon_s_banner_has_no_restart() {
    let failure = LinkFailure::Stopped {
        message: NEWER_DAEMON_BANNER.into(),
        kind: LinkErrorKind::Newer,
    };
    let banner = connection_banner("Local", &Connection::Reconnecting, Some(&failure)).unwrap();
    assert_eq!(banner.text, NEWER_DAEMON_BANNER);
    assert_eq!(banner.severity, BannerSeverity::Error);
    assert!(banner.actions.is_empty());
}

#[test]
fn every_other_banner_has_no_action() {
    let mut failures = vec![
        LinkFailure::VersionMismatch {
            running: "0.0.9".into(),
            expected: "0.1.0".into(),
        },
        LinkFailure::protocol_mismatch("0.1.0", 0, 1),
    ];
    for kind in [
        LinkErrorKind::VersionMismatch,
        LinkErrorKind::StartFailed,
        LinkErrorKind::Unreachable,
        LinkErrorKind::Other,
        LinkErrorKind::NotInstalled,
        LinkErrorKind::Older,
        LinkErrorKind::Newer,
    ] {
        failures.push(LinkFailure::Stopped {
            message: "x".into(),
            kind,
        });
        failures.push(LinkFailure::Other {
            message: "x".into(),
            kind,
        });
    }
    for connection in [Connection::Connecting, Connection::Reconnecting] {
        let none = connection_banner("Local", &connection, None).unwrap();
        assert!(none.actions.is_empty());
        for failure in &failures {
            let banner = connection_banner("Local", &connection, Some(failure)).unwrap();
            assert!(banner.actions.is_empty(), "{failure:?}");
        }
    }
}

#[test]
fn until_the_banners_buttons_the_banner_points_at_the_row() {
    let stopped = |kind| LinkFailure::Stopped {
        message: "x".into(),
        kind,
    };
    let hint = |kind| {
        connection_banner("build box", &Connection::Reconnecting, Some(&stopped(kind)))
            .unwrap()
            .hint
    };
    assert_eq!(
        hint(LinkErrorKind::NotInstalled),
        Some(
            "Upgrade… on this runtime's row, on the Workspaces page, puts this app's daemon \
             there, after asking."
        )
    );
    assert_eq!(
        hint(LinkErrorKind::Older),
        Some("Upgrade… on this runtime's row, on the Workspaces page, replaces it, after asking.")
    );
    for kind in [
        LinkErrorKind::Newer,
        LinkErrorKind::StartFailed,
        LinkErrorKind::Unreachable,
        LinkErrorKind::VersionMismatch,
        LinkErrorKind::Other,
    ] {
        assert_eq!(hint(kind), None, "{kind:?}");
    }
    // A failure the link retries has none, whatever its kind, nor has a
    // banner that only says what the link is doing.
    let retried = LinkFailure::Other {
        message: "x".into(),
        kind: LinkErrorKind::NotInstalled,
    };
    for failure in [Some(&retried), None] {
        let banner = connection_banner("build box", &Connection::Connecting, failure).unwrap();
        assert_eq!(banner.hint, None);
    }

    // The banner's text is as built, and the status bar never shows the
    // hint.
    let not_installed = LinkFailure::Stopped {
        message: "Helmsmith is not installed on build box.".into(),
        kind: LinkErrorKind::NotInstalled,
    };
    let banner =
        connection_banner("build box", &Connection::Connecting, Some(&not_installed)).unwrap();
    assert_eq!(banner.text, "Helmsmith is not installed on build box.");
    assert_eq!(
        status_to_show(
            "build box",
            &Connection::Connecting,
            Some(&not_installed),
            None
        ),
        Some(StatusMessage::error(
            "Helmsmith is not installed on build box."
        ))
    );
}

#[test]
fn a_stopped_link_is_an_error_banner_with_its_sentence() {
    let stopped = LinkFailure::Stopped {
        message: "Helmsmith is not installed on build box.".into(),
        kind: LinkErrorKind::NotInstalled,
    };
    let banner = connection_banner("build box", &Connection::Connecting, Some(&stopped)).unwrap();
    assert_eq!(
        (banner.text.as_str(), banner.severity),
        (
            "Helmsmith is not installed on build box.",
            BannerSeverity::Error
        )
    );
    assert_eq!(stopped.kind(), LinkErrorKind::NotInstalled);
    assert_eq!(
        stopped.message(),
        "Helmsmith is not installed on build box."
    );
    // Whatever the connection's state, while not connected; its first line is
    // the headline.
    let two_lines = LinkFailure::Stopped {
        message: "The daemon did not start on build box.\nboom: no database".into(),
        kind: LinkErrorKind::StartFailed,
    };
    let banner =
        connection_banner("build box", &Connection::Reconnecting, Some(&two_lines)).unwrap();
    assert_eq!(
        (banner.text.as_str(), banner.severity),
        (
            "The daemon did not start on build box.\nboom: no database",
            BannerSeverity::Error
        )
    );
    assert_eq!(
        connection_banner("build box", &Connection::Connected, Some(&stopped)),
        None
    );
    // The status bar shows an error's lines joined by one space.
    assert_eq!(
        status_to_show(
            "build box",
            &Connection::Reconnecting,
            Some(&two_lines),
            None
        ),
        Some(StatusMessage::error(
            "The daemon did not start on build box. boom: no database"
        ))
    );
    assert_eq!(
        status_to_show("build box", &Connection::Connecting, Some(&stopped), None),
        Some(StatusMessage::error(
            "Helmsmith is not installed on build box."
        ))
    );
}

#[test]
fn a_blank_error_adds_no_line_and_the_error_is_trimmed() {
    assert_eq!(
        banner_text("Local", &Connection::Reconnecting, Some(&failed("  \n "))).as_deref(),
        Some("Reconnecting to the daemon on Local…")
    );
    assert_eq!(
        banner_text(
            "Local",
            &Connection::Connecting,
            Some(&failed("  refused\n"))
        )
        .as_deref(),
        Some("Connecting to the daemon on Local…\nrefused")
    );
}

#[test]
fn a_protocol_mismatch_reads_as_a_version_mismatch_that_names_both_protocols() {
    // Builds share a version; what differs between them is the protocol.
    let failure = LinkFailure::protocol_mismatch("0.1.0", 0, 1);
    assert_eq!(failure.kind(), LinkErrorKind::VersionMismatch);
    let banner = connection_banner("Local", &Connection::Reconnecting, Some(&failure)).unwrap();
    assert_eq!(
        banner.text,
        "A different Helmsmith daemon version is running (0.1.0, protocol 0; this app \
         needs 0.1.0, protocol 1). Quit it to continue."
    );
    assert_eq!(banner.severity, BannerSeverity::Error);
}

#[test]
fn a_version_mismatch_names_both_versions_and_is_an_error_not_a_reconnect() {
    let failure = LinkFailure::VersionMismatch {
        running: "0.0.9".into(),
        expected: "0.1.0".into(),
    };
    assert_eq!(failure.kind(), LinkErrorKind::VersionMismatch);
    let wording = "A different Helmsmith daemon version is running (0.0.9; this app \
                   needs 0.1.0). Quit it to continue.";
    for connection in [Connection::Connecting, Connection::Reconnecting] {
        let banner = connection_banner("Local", &connection, Some(&failure)).unwrap();
        assert_eq!(banner.text, wording, "{connection:?}");
        assert_eq!(banner.severity, BannerSeverity::Error);
        assert!(!banner.text.contains("onnecting"), "{}", banner.text);
    }
    assert_eq!(
        connection_banner("Local", &Connection::Connected, Some(&failure)),
        None
    );
    // Any other failure is a warning under the connection's own line.
    let other =
        connection_banner("Local", &Connection::Reconnecting, Some(&failed("refused"))).unwrap();
    assert_eq!(other.severity, BannerSeverity::Warning);
    assert_eq!(other.text, "Reconnecting to the daemon on Local…\nrefused");
    assert_eq!(
        connection_banner("Local", &Connection::Connecting, None)
            .unwrap()
            .severity,
        BannerSeverity::Warning
    );
}

#[test]
fn tab_title_is_the_agent_name() {
    assert_eq!(tab_title(&agent("Mercury")), "Mercury");
    assert_eq!(tab_title(&agent("Venus 2")), "Venus 2");
}

#[test]
fn center_rect_multiplies_by_the_scale() {
    let rect = center_rect(240.0, 64.5, 700.0, 500.25, 2.0);
    assert_eq!(rect.x, 480.0);
    assert_eq!(rect.y, 129.0);
    assert_eq!(rect.w, 1400.0);
    assert_eq!(rect.h, 1000.5);
    assert_eq!(rect.scale, 2.0);
}

#[test]
fn center_rect_at_scale_one_is_unchanged() {
    let rect = center_rect(10.0, 20.0, 30.0, 40.0, 1.0);
    assert_eq!(
        (rect.x, rect.y, rect.w, rect.h, rect.scale),
        (10.0, 20.0, 30.0, 40.0, 1.0)
    );
}

#[test]
fn center_rect_keeps_fractional_scales_exact_enough() {
    let rect = center_rect(100.0, 0.0, 200.0, 100.0, 1.5);
    assert_eq!(
        (rect.x, rect.w, rect.h, rect.scale),
        (150.0, 300.0, 150.0, 1.5)
    );
}

#[test]
fn center_rect_never_reports_a_negative_size_or_a_bad_scale() {
    let rect = center_rect(5.0, 5.0, -10.0, -1.0, 2.0);
    assert_eq!((rect.w, rect.h), (0.0, 0.0));

    for scale in [0.0, -2.0, f32::NAN, f32::INFINITY] {
        let rect = center_rect(1.0, 2.0, 3.0, 4.0, scale);
        assert_eq!(
            (rect.x, rect.y, rect.w, rect.h, rect.scale),
            (1.0, 2.0, 3.0, 4.0, 1.0),
            "scale {scale} falls back to 1"
        );
    }

    let rect = center_rect(f32::NAN, f32::INFINITY, f32::NAN, f32::NEG_INFINITY, 2.0);
    assert_eq!(
        (rect.x, rect.y, rect.w, rect.h),
        (0.0, 0.0, 0.0, 0.0),
        "non-finite input becomes 0"
    );
}

#[test]
fn the_left_pane_starts_expanded_and_toggles_between_two_modes() {
    assert_eq!(LeftPaneMode::default(), LeftPaneMode::Expanded);
    assert_eq!(LeftPaneMode::Expanded.toggled(), LeftPaneMode::Compact);
    assert_eq!(LeftPaneMode::Compact.toggled(), LeftPaneMode::Expanded);
}

// ---- Agents pane -------------------------------------------------------------

/// An agent created `minutes` after a fixed start, with `hue` and `state`.
fn agent_at(name: &str, minutes: i64, hue: f32, state: AgentState) -> Agent {
    let start: DateTime<Utc> = "2026-11-24T09:00:00Z".parse().unwrap();
    Agent {
        created_at: start + Duration::minutes(minutes),
        color: AgentColor {
            l: 0.5,
            c: 0.2,
            h: hue,
        },
        state,
        ..agent(name)
    }
}

fn model_with(agents: Vec<Agent>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents,
        repos: vec![],
        latest_seq: 1,
    });
    model
}

#[test]
fn an_empty_model_has_no_rows() {
    assert!(agent_rows(&ShellModel::new()).is_empty());
}

#[test]
fn rows_follow_the_models_order_oldest_first() {
    // Given out of order; the model sorts by creation.
    let venus = agent_at("Venus", 5, 200.0, AgentState::Idle);
    let mercury = agent_at("Mercury", 1, 260.0, AgentState::Idle);
    let earth = agent_at("Earth", 9, 300.0, AgentState::Idle);
    let model = model_with(vec![venus.clone(), earth.clone(), mercury.clone()]);
    let rows = agent_rows(&model);
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Mercury", "Venus", "Earth"]);
    let ids: Vec<AgentId> = rows.iter().map(|r| r.id).collect();
    let model_ids: Vec<AgentId> = model.agents().iter().map(|a| a.id).collect();
    assert_eq!(ids, model_ids, "exactly the model's order");
    assert_eq!(rows[0].id, mercury.id);
}

#[test]
fn the_accent_hue_passes_through_unchanged() {
    let odd = agent_at("Mercury", 0, 287.125, AgentState::Idle);
    let rows = agent_rows(&model_with(vec![odd]));
    assert_eq!(rows[0].accent_hue, 287.125);
}

#[test]
fn selected_and_open_tab_follow_the_model() {
    let mercury = agent_at("Mercury", 0, 200.0, AgentState::Idle);
    let venus = agent_at("Venus", 1, 260.0, AgentState::Idle);
    let mut model = model_with(vec![mercury.clone(), venus.clone()]);
    let flags = |model: &ShellModel| -> Vec<(bool, bool)> {
        agent_rows(model)
            .iter()
            .map(|r| (r.selected, r.has_open_tab))
            .collect()
    };
    assert_eq!(flags(&model), [(false, false), (false, false)]);

    model.apply(Action::SelectAgent(venus.id));
    assert_eq!(flags(&model), [(false, false), (true, false)]);

    // Opening a tab also selects.
    model.apply(Action::OpenTab(mercury.id));
    assert_eq!(flags(&model), [(true, true), (false, false)]);

    model.apply(Action::SelectAgent(venus.id));
    assert_eq!(flags(&model), [(false, true), (true, false)]);
}

#[test]
fn state_labels_and_kinds() {
    assert_eq!(state_label(StateKind::Idle), "idle");
    assert_eq!(state_label(StateKind::Working), "working");
    assert_eq!(state_label(StateKind::Quiet), "quiet");
    assert_eq!(state_label(StateKind::Done), "done");
    assert_eq!(state_label(StateKind::Dead), "stopped unexpectedly");

    assert_eq!(state_kind(AgentState::Idle), StateKind::Idle);
    assert_eq!(state_kind(AgentState::Working), StateKind::Working);
    assert_eq!(state_kind(AgentState::Quiet), StateKind::Quiet);
    assert_eq!(state_kind(AgentState::Done), StateKind::Done);
    assert_eq!(state_kind(AgentState::Dead), StateKind::Dead);
    // Plan 2's queue states have no kind of their own in the chat-only shell.
    for state in [
        AgentState::Blocked,
        AgentState::Waiting,
        AgentState::Stopped,
    ] {
        assert_eq!(state_kind(state), StateKind::Idle, "{state:?}");
    }
}

#[test]
fn a_dead_agent_shows_stopped_unexpectedly() {
    let dead = agent_at("Mars", 0, 200.0, AgentState::Dead);
    let row = agent_rows(&model_with(vec![dead])).remove(0);
    assert_eq!(row.state_kind, StateKind::Dead);
    assert_eq!(row.state_label, "stopped unexpectedly");
    assert_eq!(row.a11y_label, "Mars, Claude Code, stopped unexpectedly");
}

#[test]
fn the_accessibility_label_is_name_program_and_state() {
    let working = agent_at("Mercury", 0, 200.0, AgentState::Working);
    let quiet = agent_at("Venus 2", 1, 260.0, AgentState::Quiet);
    let rows = agent_rows(&model_with(vec![working, quiet]));
    assert_eq!(rows[0].a11y_label, "Mercury, Claude Code, working");
    assert_eq!(rows[1].a11y_label, "Venus 2, Claude Code, quiet");
}

/// The five kinds of agent state, in the fills table's order.
const KINDS: [StateKind; 5] = [
    StateKind::Idle,
    StateKind::Working,
    StateKind::Quiet,
    StateKind::Done,
    StateKind::Dead,
];

#[test]
fn each_state_uses_its_status_token() {
    // Green while it works, yellow while it waits for the person, red when
    // it stopped unexpectedly, clear while idle.
    assert_eq!(state_token(StateKind::Working), "status-ok");
    assert_eq!(
        state_token(StateKind::Quiet),
        "status-ok",
        "a turn is running"
    );
    assert_eq!(state_token(StateKind::Done), "status-warn");
    assert_eq!(state_token(StateKind::Dead), "status-error");
    assert_eq!(state_token(StateKind::Idle), "muted-foreground");
    for kind in KINDS {
        assert_eq!(state_token(kind), state_dot(kind).token, "{kind:?}");
    }
}

#[test]
fn each_state_has_its_fill() {
    let dot = |token, fill, dimmed| DotStyle {
        token,
        fill,
        dimmed,
    };
    assert_eq!(
        state_dot(StateKind::Idle),
        dot("muted-foreground", DotFill::Ring, false),
        "idle: clear, a ring"
    );
    assert_eq!(
        state_dot(StateKind::Working),
        dot("status-ok", DotFill::Solid, false)
    );
    assert_eq!(
        state_dot(StateKind::Quiet),
        dot("status-ok", DotFill::Solid, true),
        "quiet: running but silent, the working dot dimmed"
    );
    assert_eq!(
        state_dot(StateKind::Done),
        dot("status-warn", DotFill::Half, false),
        "done: waiting for the person, filled below the centre"
    );
    assert_eq!(
        state_dot(StateKind::Dead),
        dot("status-error", DotFill::Split, false),
        "stopped: cut across by a band"
    );
    assert_eq!(
        [DotFill::Solid, DotFill::Ring, DotFill::Half, DotFill::Split].map(DotFill::as_str),
        ["solid", "ring", "half", "split"]
    );
}

#[test]
fn no_two_states_share_a_fill_and_dimming() {
    for (n, kind) in KINDS.iter().enumerate() {
        for other in &KINDS[n + 1..] {
            let (one, two) = (state_dot(*kind), state_dot(*other));
            assert_ne!(
                (one.fill, one.dimmed),
                (two.fill, two.dimmed),
                "{kind:?} and {other:?} differ by more than colour"
            );
        }
    }
}

#[test]
fn a_blocked_agent_is_red_and_split_while_not_working() {
    let blocked = DotStyle {
        token: "status-error",
        fill: DotFill::Split,
        dimmed: false,
    };
    assert_eq!(
        blocked,
        state_dot(StateKind::Dead),
        "the stopped agent's dot"
    );
    let warnings = [
        None,
        Some(ProgramWarning::Held),
        Some(ProgramWarning::CannotRun),
    ];
    for kind in KINDS {
        for warning in warnings {
            // Idle or done while its program is held or cannot run: blocked.
            // Working and quiet stay green, and stopped stays stopped.
            let want = match (kind, warning) {
                (StateKind::Idle | StateKind::Done, Some(_)) => blocked,
                _ => state_dot(kind),
            };
            assert_eq!(agent_dot(kind, warning), want, "{kind:?}, {warning:?}");
        }
    }
}

#[test]
fn a_silent_daemon_has_its_own_words() {
    assert_eq!(DAEMON_SILENT_TEXT, "The daemon did not answer");
}

#[test]
fn the_initial_is_the_first_grapheme_uppercased() {
    assert_eq!(agent_initial("Mercury"), "M");
    assert_eq!(agent_initial("mars"), "M");
    assert_eq!(agent_initial("  venus"), "V", "leading blanks are skipped");
    assert_eq!(agent_initial("éarth"), "É");
    // A decomposed accent stays with its letter.
    assert_eq!(agent_initial("e\u{301}arth"), "E\u{301}");
    assert_eq!(agent_initial("🚀 Rocket"), "🚀");
    // A ZWJ sequence is one grapheme.
    assert_eq!(agent_initial("👩‍🚀 Astronaut"), "👩‍🚀");
    assert_eq!(agent_initial(""), "?");
    assert_eq!(agent_initial("   "), "?");
}

#[test]
fn colliding_initials_are_told_apart_by_the_label() {
    let mercury = agent_at("Mercury", 0, 200.0, AgentState::Idle);
    let mars = agent_at("Mars", 1, 260.0, AgentState::Working);
    let rows = agent_rows(&model_with(vec![mercury, mars]));
    assert_eq!(rows[0].initial, rows[1].initial);
    assert_ne!(rows[0].a11y_label, rows[1].a11y_label);
}

#[test]
fn an_unnamed_agent_still_has_a_label() {
    let blank = agent_at("", 0, 200.0, AgentState::Idle);
    let row = agent_rows(&model_with(vec![blank])).remove(0);
    assert_eq!(row.initial, "?");
    assert_eq!(row.a11y_label, "Unnamed agent, Claude Code, idle");
}

/// `agent("Mercury")` started for an invented intent, and that intent's id.
fn mercury_with_an_intent() -> (Agent, IntentId) {
    let id = IntentId::new();
    let mercury = Agent {
        intent_id: Some(id),
        ..agent("Mercury")
    };
    (mercury, id)
}

#[test]
fn a_row_s_second_line_is_its_intent_s_title() {
    let (mercury, id) = mercury_with_an_intent();
    let row = agent_rows_from([&mercury], None, &[], |asked| {
        (asked == id).then(|| "Fix the login timeout".to_owned())
    })
    .remove(0);
    assert_eq!(row.intent_title.as_deref(), Some("Fix the login timeout"));
    assert_eq!(
        row.a11y_label,
        format!(
            "Mercury, Claude Code, {}, Fix the login timeout",
            row.state_label
        )
    );
}

#[test]
fn a_row_without_an_intent_or_with_one_the_app_lacks_has_no_title() {
    // No intent: even a lookup that answers for any id gives no title.
    let mercury = agent("Mercury");
    let row = agent_rows_from([&mercury], None, &[], |_| Some("Fix it".to_owned())).remove(0);
    assert_eq!(row.intent_title, None, "an agent without an intent");
    assert_eq!(
        row.a11y_label,
        format!("Mercury, Claude Code, {}", row.state_label)
    );

    // An intent the app does not have (not loaded yet, or gone).
    let (mercury, _) = mercury_with_an_intent();
    let row = agent_rows_from([&mercury], None, &[], |_| None).remove(0);
    assert_eq!(row.intent_title, None, "an intent the app lacks");
    assert_eq!(
        row.a11y_label,
        format!("Mercury, Claude Code, {}", row.state_label)
    );
}

#[test]
fn a_title_is_one_clean_line_and_a_blank_one_is_none() {
    let (mercury, _) = mercury_with_an_intent();
    let row_of =
        |title: &str| agent_rows_from([&mercury], None, &[], |_| Some(title.to_owned())).remove(0);
    let title_of = |title: &str| row_of(title).intent_title;
    assert_eq!(
        title_of("Fix\nthe\tlogin").as_deref(),
        Some("Fix the login"),
        "a line break and a tab"
    );
    assert_eq!(
        title_of("Fix\u{202E}it").as_deref(),
        Some("Fix it"),
        "a right-to-left override"
    );
    assert_eq!(
        title_of("Fix\u{200B}it").as_deref(),
        Some("Fix it"),
        "a zero-width space"
    );
    assert_eq!(title_of("  \n\t "), None, "a title blank once cleaned");

    // The label carries the cleaned title, never the raw one.
    let row = row_of("Fix\u{202E}it");
    assert_eq!(
        row.a11y_label,
        format!("Mercury, Claude Code, {}, Fix it", row.state_label),
        "the label's title is cleaned"
    );
    let row = row_of("  \n\t ");
    assert_eq!(
        row.a11y_label,
        format!("Mercury, Claude Code, {}", row.state_label),
        "a blank title adds nothing to the label"
    );
}

#[test]
fn the_title_comes_after_the_marks_in_the_label() {
    let (mercury, _) = mercury_with_an_intent();
    let container = Agent {
        isolation: Isolation::Container,
        ..mercury
    };
    let row = agent_rows_from([&container], None, &[], |_| Some("Fix it".to_owned())).remove(0);
    assert_eq!(
        row.a11y_label,
        format!(
            "Mercury, Claude Code, {}, Container, Fix it",
            row.state_label
        )
    );
}

fn agent_named(name: &str, program: AgentProgram, state: AgentState) -> Agent {
    let mut agent = agent(name);
    agent.program = program;
    agent.state = state;
    agent
}

#[test]
fn a_row_names_its_program_in_its_label() {
    let codex = agent_named("Mercury", AgentProgram::Codex, AgentState::Working);
    let none = RowPrograms::default();
    let row = agent_rows_with([&codex], None, &[], |_| None, &none, Circle, None).remove(0);
    assert_eq!(row.a11y_label, "Mercury, Codex, working");
    let claude = agent_named("Venus", AgentProgram::ClaudeCode, AgentState::Idle);
    let row = agent_rows_with([&claude], None, &[], |_| None, &none, Circle, None).remove(0);
    assert_eq!(row.a11y_label, "Venus, Claude Code, idle");
}

#[test]
fn a_row_carries_the_shape_it_is_given() {
    let mercury = agent_named("Mercury", AgentProgram::ClaudeCode, AgentState::Working);
    let venus = agent_named("Venus", AgentProgram::Codex, AgentState::Idle);
    let rows = agent_rows_with(
        [&mercury, &venus],
        None,
        &[],
        |_| None,
        &RowPrograms::default(),
        Triangle,
        None,
    );
    let shapes: Vec<_> = rows.iter().map(|row| row.shape).collect();
    assert_eq!(shapes, [Triangle, Triangle]);
    // Rows made with nothing known of the runtimes are circles.
    let rows = agent_rows_from([&mercury], None, &[], |_| None);
    assert_eq!(rows[0].shape, Circle);
}

#[test]
fn a_rows_program_name_is_warned_muted_or_left_out() {
    let agy = agent_named("Mercury", AgentProgram::Agy, AgentState::Working);
    let row = |programs: &RowPrograms| {
        agent_rows_with([&agy], None, &[], |_| None, programs, Circle, None).remove(0)
    };
    let held = vec![(
        AgentProgram::Agy,
        ProgramWarning::Held,
        "agy is held: it refused its sign-in.".to_owned(),
    )];
    let warned = Some(RowProgramVm {
        name: "agy",
        token: "status-warn",
        warning: Some(ProgramWarning::Held),
    });
    // Held or not usable: warned, the default or not, the defaults read or not.
    for default in [
        Some(AgentProgram::Agy),
        Some(AgentProgram::ClaudeCode),
        None,
    ] {
        let programs = RowPrograms {
            default,
            warnings: held.clone(),
            notes: vec![],
        };
        assert_eq!(row(&programs).program, warned, "{default:?}");
    }
    // It runs: muted when it is not the default.
    let other = RowPrograms {
        default: Some(AgentProgram::ClaudeCode),
        ..RowPrograms::default()
    };
    assert_eq!(
        row(&other).program,
        Some(RowProgramVm {
            name: "agy",
            token: "muted-foreground",
            warning: None,
        })
    );
    // The default, or the defaults not read: not drawn.
    assert_eq!(
        row(&RowPrograms {
            default: Some(AgentProgram::Agy),
            ..RowPrograms::default()
        })
        .program,
        None
    );
    assert_eq!(row(&RowPrograms::default()).program, None);
    // An unknown version is a note: no tone, no warning.
    let noted = RowPrograms {
        default: Some(AgentProgram::Agy),
        notes: vec![(
            AgentProgram::Agy,
            "agy did not say its version; Helmsmith runs it anyway.".into(),
        )],
        ..RowPrograms::default()
    };
    let noted_row = row(&noted);
    assert_eq!(noted_row.program, None);
    assert_eq!(noted.warning_of(AgentProgram::Agy), None);
    assert_eq!(noted.warning_kind_of(AgentProgram::Agy), None);
    assert_eq!(
        noted.note_of(AgentProgram::Agy),
        Some("agy did not say its version; Helmsmith runs it anyway.")
    );
}

#[test]
fn a_row_of_a_program_that_cannot_run_carries_its_line() {
    let codex = agent_named("Mercury", AgentProgram::Codex, AgentState::Idle);
    let programs = RowPrograms {
        default: Some(AgentProgram::ClaudeCode),
        warnings: vec![(
            AgentProgram::Codex,
            ProgramWarning::CannotRun,
            "This daemon cannot run Codex yet.".into(),
        )],
        notes: vec![],
    };
    let row = agent_rows_with([&codex], None, &[], |_| None, &programs, Circle, None).remove(0);
    assert_eq!(
        programs.warning_of(AgentProgram::Codex),
        Some("This daemon cannot run Codex yet.")
    );
    assert_eq!(
        programs.warning_kind_of(AgentProgram::Codex),
        Some(ProgramWarning::CannotRun)
    );
    let printed = format!("{row:?} {programs:?}");
    assert!(!printed.contains("cannot run"), "{printed}");
}

#[test]
fn a_blocked_row_keeps_its_state_s_words() {
    let held = RowPrograms {
        warnings: vec![(
            AgentProgram::ClaudeCode,
            ProgramWarning::Held,
            "Claude Code is held: it refused its sign-in.".into(),
        )],
        ..RowPrograms::default()
    };
    let row_of = |state: AgentState, programs: &RowPrograms| {
        let mercury = agent_named("Mercury", AgentProgram::ClaudeCode, state);
        agent_rows_with([&mercury], None, &[], |_| None, programs, Circle, None).remove(0)
    };
    // Done while its program is held: the dot says blocked, the words say done.
    let done = row_of(AgentState::Done, &held);
    assert_eq!(done.dot, state_dot(StateKind::Dead), "blocked");
    assert_eq!(done.state_kind, StateKind::Done);
    assert_eq!(done.state_label, "done");
    assert_eq!(done.a11y_label, "Mercury, Claude Code is held, done");
    // Working stays green.
    assert_eq!(
        row_of(AgentState::Working, &held).dot,
        state_dot(StateKind::Working)
    );
    // Nothing is blocked before the programs status is read.
    assert_eq!(
        row_of(AgentState::Done, &RowPrograms::default()).dot,
        state_dot(StateKind::Done)
    );
}

#[test]
fn a_warned_program_s_line_1_text_says_why() {
    let programs = RowPrograms {
        default: Some(AgentProgram::ClaudeCode),
        warnings: vec![
            (
                AgentProgram::ClaudeCode,
                ProgramWarning::Held,
                "Claude Code is held: it refused its sign-in.".into(),
            ),
            (
                AgentProgram::Codex,
                ProgramWarning::CannotRun,
                "This daemon cannot run Codex yet.".into(),
            ),
        ],
        ..RowPrograms::default()
    };
    let program_of = |program: AgentProgram, state: AgentState| {
        let agent = agent_named("Mercury", program, state);
        agent_rows_with([&agent], None, &[], |_| None, &programs, Circle, None)
            .remove(0)
            .program
            .unwrap_or_else(|| panic!("{program:?} is drawn on line 1"))
    };
    // Whatever the agent's state.
    for state in [AgentState::Working, AgentState::Done] {
        let claude = program_of(AgentProgram::ClaudeCode, state);
        assert_eq!(claude.text(), "Claude Code (held)", "{state:?}");
        assert_eq!(claude.warning, Some(ProgramWarning::Held));
        let codex = program_of(AgentProgram::Codex, state);
        assert_eq!(codex.text(), "Codex (cannot run)", "{state:?}");
        assert_eq!(codex.warning, Some(ProgramWarning::CannotRun));
        // Fine and not the default: its name alone.
        let agy = program_of(AgentProgram::Agy, state);
        assert_eq!(agy.text(), "agy", "{state:?}");
        assert_eq!(agy.warning, None);
    }
    assert_eq!(ProgramWarning::Held.word(), "held");
    assert_eq!(ProgramWarning::CannotRun.word(), "cannot run");
}

#[test]
fn a_warned_programs_label_says_it_is_held_or_cannot_run() {
    let warned = |program: AgentProgram, kind: ProgramWarning, line: &str| RowPrograms {
        default: Some(AgentProgram::Agy),
        warnings: vec![(program, kind, line.to_owned())],
        notes: vec![],
    };
    let claude = agent_named("Mercury", AgentProgram::ClaudeCode, AgentState::Working);
    let held = warned(
        AgentProgram::ClaudeCode,
        ProgramWarning::Held,
        "Claude Code is held: it refused its sign-in.",
    );
    let row = agent_rows_with([&claude], None, &[], |_| None, &held, Circle, None).remove(0);
    assert_eq!(row.a11y_label, "Mercury, Claude Code is held, working");
    // The marks keep their place after the state.
    let in_a_container = Agent {
        isolation: Isolation::Container,
        ..claude.clone()
    };
    let row =
        agent_rows_with([&in_a_container], None, &[], |_| None, &held, Circle, None).remove(0);
    assert_eq!(
        row.a11y_label,
        "Mercury, Claude Code is held, working, Container"
    );

    let id = IntentId::new();
    let codex = Agent {
        intent_id: Some(id),
        ..agent_named("Mercury", AgentProgram::Codex, AgentState::Working)
    };
    let title = |asked: IntentId| (asked == id).then(|| "Fix the zoom".to_owned());
    let cannot_run = warned(
        AgentProgram::Codex,
        ProgramWarning::CannotRun,
        "This daemon cannot run Codex yet.",
    );
    let row = agent_rows_with([&codex], None, &[], title, &cannot_run, Circle, None).remove(0);
    assert_eq!(
        row.a11y_label,
        "Mercury, Codex cannot run, working, Fix the zoom"
    );

    // Another program's warning, or a note, leaves the label as it is.
    let codex = agent_named("Mercury", AgentProgram::Codex, AgentState::Working);
    let row = agent_rows_with([&codex], None, &[], |_| None, &held, Circle, None).remove(0);
    assert_eq!(row.a11y_label, "Mercury, Codex, working");
    let noted = RowPrograms {
        notes: vec![(
            AgentProgram::Codex,
            "Codex did not say its version; Helmsmith runs it anyway.".into(),
        )],
        ..RowPrograms::default()
    };
    let row = agent_rows_with([&codex], None, &[], |_| None, &noted, Circle, None).remove(0);
    assert_eq!(row.a11y_label, "Mercury, Codex, working");
}

#[test]
fn the_runtime_follows_the_state_in_a_row_s_label() {
    let id = IntentId::new();
    let mercury = Agent {
        intent_id: Some(id),
        ..agent_named("Mercury", AgentProgram::ClaudeCode, AgentState::Working)
    };
    let title = |asked: IntentId| (asked == id).then(|| "Fix the zoom".to_owned());
    let label = |agent: &Agent, programs: &RowPrograms, runtime: Option<&str>| {
        agent_rows_with([agent], None, &[], title, programs, Circle, runtime)
            .remove(0)
            .a11y_label
    };
    let none = RowPrograms::default();
    assert_eq!(
        label(&mercury, &none, Some("build box")),
        "Mercury, Claude Code, working, on build box, Fix the zoom"
    );
    assert_eq!(
        label(&mercury, &none, None),
        "Mercury, Claude Code, working, Fix the zoom",
        "no runtime: the label as it was"
    );
    // The program's part is unchanged.
    let held = RowPrograms {
        warnings: vec![(
            AgentProgram::ClaudeCode,
            ProgramWarning::Held,
            "Claude Code is held: it refused its sign-in.".into(),
        )],
        ..RowPrograms::default()
    };
    assert_eq!(
        label(&mercury, &held, Some("build box")),
        "Mercury, Claude Code is held, working, on build box, Fix the zoom"
    );
    // The marks follow the runtime.
    let in_a_container = Agent {
        isolation: Isolation::Container,
        ..mercury.clone()
    };
    assert_eq!(
        label(&in_a_container, &none, Some("build box")),
        "Mercury, Claude Code, working, on build box, Container, Fix the zoom"
    );
}

#[test]
fn a_row_s_debug_line_holds_no_runtime_name() {
    let mercury = agent_named("Mercury", AgentProgram::ClaudeCode, AgentState::Working);
    let row = agent_rows_with(
        [&mercury],
        None,
        &[],
        |_| None,
        &RowPrograms::default(),
        Triangle,
        Some("build box"),
    )
    .remove(0);
    assert!(row.a11y_label.contains("build box"), "the label names it");
    let printed = format!("{row:?}");
    assert!(!printed.contains("build box"), "{printed}");
}

#[test]
fn a_row_s_debug_never_prints_its_intent_s_title() {
    let (mercury, _) = mercury_with_an_intent();
    let row = agent_rows_from([&mercury], None, &[], |_| {
        Some("Fix the login timeout".to_owned())
    })
    .remove(0);
    let shown = format!("{row:?}");
    for word in ["login", "timeout"] {
        assert!(!shown.contains(word), "{shown}");
    }
    assert!(
        shown.contains("Mercury"),
        "the name is still shown: {shown}"
    );
}

#[test]
fn agent_rows_takes_each_agent_s_title_from_the_model_s_intents() {
    let zoom = intent("fix-zoom", IntentState::Sent, Phase::Review);
    let tabs = intent("tidy-tabs", IntentState::Sent, Phase::Review);
    let mercury = Agent {
        intent_id: Some(zoom.id),
        ..agent_at("Mercury", 0, 200.0, AgentState::Working)
    };
    let venus = Agent {
        intent_id: Some(tabs.id),
        ..agent_at("Venus", 1, 260.0, AgentState::Working)
    };
    let mut model = model_with(vec![mercury, venus]);
    model.apply(Action::IntentsLoaded(vec![zoom, tabs]));
    let rows = agent_rows(&model);
    let titles: Vec<Option<&str>> = rows.iter().map(|row| row.intent_title.as_deref()).collect();
    assert_eq!(
        titles,
        [Some("Fix zoom"), Some("Tidy tabs")],
        "each its own"
    );
}

fn repo(path: &str, minutes: i64) -> Repo {
    let start: DateTime<Utc> = "2026-11-20T09:00:00Z".parse().unwrap();
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: start + Duration::minutes(minutes),
    }
}

#[test]
fn no_repository_needs_one_first() {
    assert_eq!(new_agent_plan(&[], None), NewAgentPlan::NeedRepo);
    assert_eq!(
        new_agent_plan(&[], Some(RepoId::new())),
        NewAgentPlan::NeedRepo
    );
}

#[test]
fn one_repository_creates_right_away() {
    let only = repo("/src/app", 0);
    assert_eq!(
        new_agent_plan(std::slice::from_ref(&only), None),
        NewAgentPlan::Create(only.id)
    );
    assert_eq!(
        new_agent_plan(std::slice::from_ref(&only), Some(RepoId::new())),
        NewAgentPlan::Create(only.id),
        "a stale last-used id does not matter"
    );
}

#[test]
fn several_repositories_preselect_the_last_used_one() {
    let (older, newer) = (repo("/src/old", 0), repo("/src/new", 10));
    let repos = [older.clone(), newer.clone()];
    assert_eq!(
        new_agent_plan(&repos, Some(older.id)),
        NewAgentPlan::Pick {
            repos: vec![older.id, newer.id],
        }
    );
}

#[test]
fn without_a_last_used_one_new_agent_s_repository_comes_first() {
    let (older, newer) = (repo("/src/old", 0), repo("/src/new", 10));
    // The model's order is not the creation order.
    let repos = [newer.clone(), older.clone()];
    assert_eq!(
        new_agent_plan(&repos, None),
        NewAgentPlan::Pick {
            repos: vec![older.id, newer.id],
        }
    );
}

#[test]
fn a_last_used_repository_that_is_gone_falls_back_to_new_agent_s() {
    let (a, b, c) = (repo("/a", 0), repo("/b", 30), repo("/c", 20));
    let repos = [a.clone(), b.clone(), c.clone()];
    assert_eq!(
        new_agent_plan(&repos, Some(RepoId::new())),
        NewAgentPlan::Pick {
            // New agent's repository first (the oldest), then the rest newest first.
            repos: vec![a.id, b.id, c.id],
        }
    );
}

#[test]
fn repositories_added_at_the_same_time_prefer_the_earlier_one() {
    let (first, second) = (repo("/a", 7), repo("/b", 7));
    let NewAgentPlan::Pick { repos } = new_agent_plan(&[first.clone(), second.clone()], None)
    else {
        panic!("two repositories pick");
    };
    assert_eq!(repos.first(), Some(&first.id));
}

#[test]
fn new_agent_makes_its_agent_in_the_last_chosen_else_the_oldest_with_source_control() {
    let (web, api) = (repo("/path/to/shop-web", 10), repo("/path/to/shop-api", 0));
    let notes = Repo {
        source_control: None,
        ..repo("/path/to/notes", -10)
    };
    let repos = [web.clone(), notes.clone(), api.clone()];
    assert_eq!(new_agent_repo(&repos, Some(web.id)), Some(web.id));
    assert_eq!(
        new_agent_repo(&repos, Some(notes.id)),
        Some(notes.id),
        "the last chosen, a plain folder too"
    );
    assert_eq!(
        new_agent_repo(&repos, None),
        Some(api.id),
        "the oldest with source control"
    );
    assert_eq!(
        new_agent_repo(&repos, Some(RepoId::new())),
        Some(api.id),
        "a last chosen one gone"
    );
    assert_eq!(
        new_agent_repo(std::slice::from_ref(&notes), None),
        Some(notes.id),
        "plain folders only"
    );
    let (first, second) = (repo("/path/to/shop-a", 7), repo("/path/to/shop-b", 7));
    assert_eq!(
        new_agent_repo(&[first.clone(), second], None),
        Some(first.id),
        "a tie: the earlier listed"
    );
    assert_eq!(new_agent_repo(&[], Some(web.id)), None);
}

#[test]
fn new_agent_says_why_it_cannot_make_an_agent_and_is_disabled_only_when_expanded() {
    let web = repo("/path/to/shop-web", 0);
    let one = std::slice::from_ref(&web);
    assert_eq!(
        new_agent_click(false, one, None),
        NewAgentClick::NotConnected
    );
    assert_eq!(
        new_agent_click(false, &[], None),
        NewAgentClick::NotConnected,
        "the connection first"
    );
    assert_eq!(new_agent_click(true, &[], None), NewAgentClick::NeedRepo);
    assert_eq!(
        new_agent_click(true, one, None),
        NewAgentClick::Create(web.id)
    );
    assert_eq!(
        NewAgentClick::NotConnected.why_not(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert_eq!(NewAgentClick::NeedRepo.why_not(), Some(NEED_REPO_TEXT));
    assert_eq!(NewAgentClick::Create(web.id).why_not(), None);
    for click in [NewAgentClick::NotConnected, NewAgentClick::NeedRepo] {
        assert!(
            click.button_disabled(false),
            "{click:?}: expanded, disabled"
        );
        assert!(
            !click.button_disabled(true),
            "{click:?}: compact, its click says why"
        );
    }
    assert!(!NewAgentClick::Create(web.id).button_disabled(false));
    assert!(!NewAgentClick::Create(web.id).button_disabled(true));
}

#[test]
fn a_new_set_counts_the_repositories_with_source_control_from_one_to_thirty_two() {
    let notes = Repo {
        source_control: None,
        ..repo("/path/to/notes", 0)
    };
    let (web, api) = (repo("/path/to/shop-web", 1), repo("/path/to/shop-api", 2));
    assert_eq!(new_set_copies(&[]), 1, "at least one");
    assert_eq!(
        new_set_copies(std::slice::from_ref(&notes)),
        1,
        "plain folders only"
    );
    assert_eq!(
        new_set_copies(&[web, notes, api]),
        2,
        "a plain folder has no copy"
    );
    let thirty_three: Vec<Repo> = (0..33)
        .map(|i| repo(&format!("/path/to/shop-{i}"), i))
        .collect();
    assert_eq!(
        new_set_copies(&thirty_three),
        32,
        "at most a set's 32 ({MAX_SET_COPIES})"
    );
    assert_eq!(
        MAKING_COPIES_TEXT,
        "Making a working copy of each repository\u{2026}"
    );
}

#[test]
fn the_picker_shows_the_folder_name_and_the_full_path() {
    assert_eq!(
        repo_title("/Users/me/src/smithagents-rs".as_ref()),
        "smithagents-rs"
    );
    assert_eq!(repo_title("/Users/me/src/app/".as_ref()), "app");
    assert_eq!(repo_title("/".as_ref()), "/");
    assert_eq!(repo_title("".as_ref()), "");

    let (a, b) = (repo("/src/first", 0), repo("/src/second", 5));
    let repos = [a.clone(), b.clone()];
    let NewAgentPlan::Pick { repos: order } = new_agent_plan(&repos, Some(a.id)) else {
        panic!("two repositories pick");
    };
    let choices = repo_choices(&repos, &order, order[0]);
    let shown: Vec<(&str, &str, bool)> = choices
        .iter()
        .map(|c| (c.title.as_str(), c.path.as_str(), c.preselected))
        .collect();
    assert_eq!(
        shown,
        [
            ("first", "/src/first", true),
            ("second", "/src/second", false)
        ]
    );
    assert_eq!(choices[0].id, a.id);
}

#[test]
fn command_errors_read_as_the_daemons_message() {
    assert_eq!(
        command_error_text(&LinkError::NotConnected),
        NOT_CONNECTED_TEXT
    );
    assert_eq!(NOT_CONNECTED_TEXT, "Not connected to the daemon");
    let api = LinkError::Client(ClientError::Api {
        status: 409,
        code: "worktree_failed".into(),
        message: "cannot create the worktree: branch exists".into(),
    });
    assert_eq!(
        command_error_text(&api),
        "cannot create the worktree: branch exists"
    );
    // A blank daemon message falls back to the whole error.
    let blank = LinkError::Client(ClientError::Api {
        status: 500,
        code: "http_500".into(),
        message: "  ".into(),
    });
    assert_eq!(command_error_text(&blank), blank.to_string());
    assert_eq!(
        command_error_text(&LinkError::Stopped),
        "The daemon link has stopped"
    );
}

// ---- Status bar --------------------------------------------------------------

mod status_bar {
    use helmsmith_desktop_app::app::model::Connection;
    use helmsmith_desktop_app::app::update::UpdateState;
    use helmsmith_desktop_app::app::view_models::{
        repository_added_text, status_to_show, update_button, version_text, StatusKind,
        StatusMessage, UpdateButtonVm,
    };

    fn info(text: &str) -> StatusMessage {
        StatusMessage {
            text: text.into(),
            kind: StatusKind::Info,
        }
    }

    fn error(text: &str) -> StatusMessage {
        StatusMessage {
            text: text.into(),
            kind: StatusKind::Error,
        }
    }

    #[test]
    fn nothing_shows_when_connected_and_idle() {
        assert_eq!(
            status_to_show("Local", &Connection::Connected, None, None),
            None
        );
        // A stale link error never shows while connected.
        assert_eq!(
            status_to_show(
                "Local",
                &Connection::Connected,
                Some(&super::failed("refused")),
                None
            ),
            None
        );
    }

    #[test]
    fn the_transient_message_shows_while_connected() {
        let msg = info("Agent Mercury created");
        assert_eq!(
            status_to_show("Local", &Connection::Connected, None, Some(&msg)),
            Some(msg.clone())
        );
        let msg = error("boom");
        assert_eq!(
            status_to_show("Local", &Connection::Connected, None, Some(&msg)),
            Some(msg.clone())
        );
    }

    #[test]
    fn the_connection_wins_over_a_transient_message() {
        let msg = error("boom");
        assert_eq!(
            status_to_show("Local", &Connection::Connecting, None, Some(&msg)),
            Some(info("Connecting to the daemon on Local…"))
        );
        assert_eq!(
            status_to_show("Local", &Connection::Reconnecting, None, Some(&msg)),
            Some(info("Reconnecting to the daemon on Local…"))
        );
    }

    #[test]
    fn the_connection_text_carries_the_link_error_on_one_line() {
        let shown = status_to_show(
            "Local",
            &Connection::Reconnecting,
            Some(&super::failed("  refused \n")),
            None,
        )
        .unwrap();
        assert_eq!(shown.kind, StatusKind::Info);
        assert_eq!(shown.text, "Reconnecting to the daemon on Local…: refused");
        assert!(!shown.text.contains('\n'));
        // A blank error adds nothing.
        assert_eq!(
            status_to_show(
                "Local",
                &Connection::Connecting,
                Some(&super::failed("  ")),
                None
            )
            .unwrap()
            .text,
            "Connecting to the daemon on Local…"
        );
    }

    #[test]
    fn a_version_mismatch_is_an_error_in_the_status_bar() {
        let failure = helmsmith_desktop_app::app::link::LinkFailure::VersionMismatch {
            running: "0.0.9".into(),
            expected: "0.1.0".into(),
        };
        for connection in [Connection::Connecting, Connection::Reconnecting] {
            let shown =
                status_to_show("Local", &connection, Some(&failure), Some(&info("hi"))).unwrap();
            assert_eq!(shown.kind, StatusKind::Error);
            assert_eq!(
                shown.text,
                "A different Helmsmith daemon version is running (0.0.9; this app needs \
                 0.1.0). Quit it to continue."
            );
        }
    }

    #[test]
    fn a_message_is_one_line_whatever_the_whitespace() {
        assert_eq!(StatusMessage::error("a\nb\r\n\n  c\t d ").text, "a b c d");
        assert_eq!(StatusMessage::info("  one\ntwo ").text, "one two");
    }

    #[test]
    fn the_version_text_has_a_v_prefix() {
        assert_eq!(version_text("0.1.0"), "v0.1.0");
    }

    #[test]
    fn no_update_button_unless_one_is_available() {
        assert_eq!(update_button(&UpdateState::UpToDate), None);
    }

    #[test]
    fn the_update_button_follows_the_update_state() {
        let v = || "1.2.3".to_owned();
        assert_eq!(
            update_button(&UpdateState::Available { version: v() }),
            Some(UpdateButtonVm {
                label: "Update available".into(),
                enabled: true,
                a11y_label: "Update available: v1.2.3".into(),
            })
        );
        let installing = update_button(&UpdateState::Installing { version: v() }).unwrap();
        assert_eq!(installing.label, "Installing…");
        assert!(!installing.enabled);
        assert!(installing.a11y_label.contains("v1.2.3"));
        let failed = update_button(&UpdateState::Failed {
            version: v(),
            message: "boom".into(),
        })
        .unwrap();
        assert_eq!(failed.label, "Update failed, retry");
        assert!(failed.enabled);
        assert!(failed.a11y_label.contains("v1.2.3"));
        let restart = update_button(&UpdateState::RestartRequired { version: v() }).unwrap();
        assert_eq!(restart.label, "Restart to update");
        assert_eq!(restart.a11y_label, "Restart to update: v1.2.3");
    }

    #[test]
    fn repository_added_names_the_last_path_component() {
        assert_eq!(
            repository_added_text(std::path::Path::new("/src/my-app")),
            "Repository added: my-app"
        );
        assert_eq!(
            repository_added_text(std::path::Path::new("/src/my-app/")),
            "Repository added: my-app"
        );
        assert_eq!(
            repository_added_text(std::path::Path::new("/")),
            "Repository added: /"
        );
    }
}

// ---- Settings pane -----------------------------------------------------------

mod settings_pane {
    use std::path::{Path, PathBuf};

    use crate::common::hosts::{git_repo, ready_host};
    use chrono::{DateTime, Utc};
    use helmsmith_client::ClientError;
    use helmsmith_desktop_app::app::link::LinkError;
    use helmsmith_desktop_app::app::view_models::{
        built_in_themes, default_text_scale, font_options, missing_picture_colours, nearest_step,
        repo_error_text, repo_matches_sent_path, repo_rows, stepped_text_scale, text_scale_label,
        text_scale_steps, text_size_presets, theme_gallery, validate_repo_path_input_in, CardKind,
        FontOptionVm, GalleryTheme, PictureVm, RepoRowVm, SettingsSection, ThemeCardVm,
        ABSOLUTE_PATH_TEXT, CLONE_UNSUPPORTED_TEXT, DAEMON_UNREACHABLE_TEXT, ENTER_A_PATH_TEXT,
        NOT_CONNECTED_TEXT, REPO_ADD_FAILED_TEXT, SYSTEM_THEME_LABEL, TEXT_SIZE_PRESETS,
    };
    use helmsmith_protocol::agent::{Repo, SourceControl};
    use helmsmith_protocol::ids::RepoId;
    use helmsmith_theme::regions::RegionColors;
    use helmsmith_theme::state::ThemeChoice;
    use helmsmith_theme::tokens::{Appearance, TextScale, ThemeSet};

    fn set() -> &'static ThemeSet {
        ThemeSet::embedded()
    }

    /// The colours of the window's parts in the built-in theme `id`.
    fn regions(id: &str) -> RegionColors {
        let Ok(Some(native)) = set().native(id) else {
            panic!("{id} is a built-in theme");
        };
        native.regions
    }

    /// The gallery of the built-in themes with `current` chosen.
    fn gallery(current: &ThemeChoice) -> Vec<ThemeCardVm> {
        theme_gallery(&set().base.system_pair, &built_in_themes(set()), current)
    }

    /// Each card's name, kind and whether it is the chosen one.
    fn shown(cards: &[ThemeCardVm]) -> Vec<(&str, CardKind, bool)> {
        cards
            .iter()
            .map(|card| (card.label.as_str(), card.kind, card.selected))
            .collect()
    }

    #[test]
    fn the_gallery_lists_system_then_light_then_dark() {
        let themes = built_in_themes(set());
        let built_in: Vec<(&str, CardKind, Appearance)> = themes
            .iter()
            .map(|theme| (theme.id.as_str(), theme.kind, theme.appearance))
            .collect();
        assert_eq!(
            built_in,
            [
                ("smith-dark", CardKind::BuiltIn, Appearance::Dark),
                ("smith-light", CardKind::BuiltIn, Appearance::Light),
            ],
            "the set's themes, in the set's order"
        );

        let cards = gallery(&ThemeChoice::System);
        assert_eq!(SYSTEM_THEME_LABEL, "System");
        assert_eq!(
            shown(&cards),
            [
                ("System", CardKind::System, true),
                ("Smith Light", CardKind::BuiltIn, false),
                ("Smith Dark", CardKind::BuiltIn, false),
            ]
        );
        let choices: Vec<&ThemeChoice> = cards.iter().map(|card| &card.choice).collect();
        assert_eq!(
            choices,
            [
                &ThemeChoice::System,
                &ThemeChoice::Id("smith-light".into()),
                &ThemeChoice::Id("smith-dark".into()),
            ]
        );
        assert_eq!(cards[1].picture, PictureVm::Whole(regions("smith-light")));
        assert_eq!(cards[2].picture, PictureVm::Whole(regions("smith-dark")));

        let light = gallery(&ThemeChoice::Id("smith-light".into()));
        let selected: Vec<bool> = light.iter().map(|card| card.selected).collect();
        assert_eq!(selected, [false, true, false]);
    }

    #[test]
    fn the_system_card_pictures_both_halves() {
        let cards = gallery(&ThemeChoice::System);
        let system = cards.first().map(|card| (card.kind, &card.picture));
        let halves = PictureVm::Halves {
            light: regions("smith-light"),
            dark: regions("smith-dark"),
        };
        assert_eq!(system, Some((CardKind::System, &halves)));
    }

    #[test]
    fn a_stale_saved_theme_chooses_the_system_card() {
        let cards = gallery(&ThemeChoice::Id("retired-theme".into()));
        let chosen: Vec<&str> = cards
            .iter()
            .filter(|card| card.selected)
            .map(|card| card.label.as_str())
            .collect();
        assert_eq!(chosen, ["System"]);
    }

    #[test]
    fn own_themes_follow_the_built_ins_by_name() {
        let own = |id: &str, name: &str, appearance: Appearance| GalleryTheme {
            id: id.into(),
            name: name.into(),
            kind: CardKind::Own,
            appearance,
            regions: regions("smith-dark"),
        };
        let mut themes = built_in_themes(set());
        // A light own theme still goes by its name, after the built-ins.
        themes.push(own("zeta", "Zeta", Appearance::Light));
        themes.push(own("alpha", "alpha", Appearance::Dark));
        let cards = theme_gallery(
            &set().base.system_pair,
            &themes,
            &ThemeChoice::Id("zeta".into()),
        );
        assert_eq!(
            shown(&cards),
            [
                ("System", CardKind::System, false),
                ("Smith Light", CardKind::BuiltIn, false),
                ("Smith Dark", CardKind::BuiltIn, false),
                ("alpha", CardKind::Own, false),
                ("Zeta", CardKind::Own, true),
            ]
        );
        assert_eq!(cards[4].choice, ThemeChoice::Id("zeta".into()));
    }

    #[test]
    fn pictures_without_colours_are_counted() {
        let pair = &set().base.system_pair;
        let mut themes = built_in_themes(set());
        assert_eq!(missing_picture_colours(pair, &themes), 0, "the built-ins");
        // A theme whose colours did not convert pictures nothing.
        themes.push(GalleryTheme {
            id: "blank".into(),
            name: "Blank".into(),
            kind: CardKind::Own,
            appearance: Appearance::Dark,
            regions: RegionColors::default(),
        });
        assert_eq!(missing_picture_colours(pair, &themes), 1, "a blank theme");
        // System's pair names a theme the gallery does not have.
        themes.retain(|theme| theme.id != pair.light);
        assert_eq!(
            missing_picture_colours(pair, &themes),
            2,
            "and a missing half"
        );
    }

    fn scale(min: f64, max: f64, default: f64) -> TextScale {
        TextScale { min, max, default }
    }

    #[test]
    fn text_steps_run_from_min_to_max_by_five_hundredths() {
        let steps = text_scale_steps(&set().base.text_scale);
        assert_eq!(
            steps,
            [0.85, 0.9, 0.95, 1.0, 1.05, 1.1, 1.15, 1.2, 1.25, 1.3, 1.35, 1.4, 1.45, 1.5]
        );
    }

    #[test]
    fn text_steps_stay_in_bounds_and_always_hold_the_default() {
        for bounds in [
            scale(0.85, 1.5, 1.0),
            scale(0.8, 1.23, 1.13),
            scale(0.9, 0.9, 0.9),
            scale(0.71, 1.0, 0.71),
        ] {
            let steps = text_scale_steps(&bounds);
            assert!(!steps.is_empty(), "{bounds:?}");
            assert!(
                steps
                    .iter()
                    .all(|s| *s >= bounds.min - 1e-9 && *s <= bounds.max + 1e-9),
                "{bounds:?}: {steps:?}"
            );
            assert!(steps.contains(&bounds.default), "{bounds:?}: {steps:?}");
            assert!(steps.windows(2).all(|w| w[0] < w[1]), "sorted, no repeats");
            for s in &steps {
                assert_eq!(*s, (s * 100.0).round() / 100.0, "two decimals: {s}");
            }
        }
        let odd = text_scale_steps(&scale(0.8, 1.23, 1.13));
        assert_eq!(odd.first(), Some(&0.8));
        assert_eq!(odd.last(), Some(&1.23), "the max is reachable");
    }

    #[test]
    fn broken_text_bounds_give_only_the_default() {
        assert_eq!(text_scale_steps(&scale(1.5, 0.85, 1.0)), [1.0]);
        assert_eq!(text_scale_steps(&scale(f64::NAN, 1.5, 1.0)), [1.0]);
        assert_eq!(text_scale_steps(&scale(0.85, 1.5, f64::NAN)).len(), 14);
    }

    #[test]
    fn the_default_text_size_is_the_step_the_steps_hold() {
        // Off the grid: rounded to hundredths, as the steps round it.
        let off_grid = scale(0.85, 1.5, 1.013);
        assert_eq!(default_text_scale(&off_grid), 1.01);
        assert!(text_scale_steps(&off_grid).contains(&default_text_scale(&off_grid)));
        // Clamped into the bounds.
        assert_eq!(default_text_scale(&scale(0.85, 1.5, 2.0)), 1.5);
        assert_eq!(default_text_scale(&scale(0.85, 1.5, 0.5)), 0.85);
        // Not a number: 1.0. Broken bounds: the default alone, the one step.
        assert_eq!(default_text_scale(&scale(0.85, 1.5, f64::NAN)), 1.0);
        assert_eq!(default_text_scale(&scale(1.5, 0.85, 1.013)), 1.01);
        assert_eq!(text_scale_steps(&scale(1.5, 0.85, 1.013)), [1.01]);
        assert_eq!(default_text_scale(&set().base.text_scale), 1.0);
    }

    #[test]
    fn the_nearest_step_falls_back_to_the_default() {
        let steps = text_scale_steps(&set().base.text_scale);
        assert_eq!(nearest_step(&steps, 1.0, 1.0), 1.0);
        assert_eq!(nearest_step(&steps, 1.02, 1.0), 1.0);
        assert_eq!(nearest_step(&steps, 1.03, 1.0), 1.05);
        assert_eq!(nearest_step(&steps, 0.85, 1.0), 0.85);
        assert_eq!(nearest_step(&steps, 1.5, 1.0), 1.5);
        assert_eq!(nearest_step(&steps, f64::NAN, 1.0), 1.0, "NaN");
        assert_eq!(nearest_step(&steps, f64::INFINITY, 1.0), 1.0);
        assert_eq!(nearest_step(&steps, 0.5, 1.0), 1.0, "below min");
        assert_eq!(nearest_step(&steps, 2.0, 1.0), 1.0, "above max");
        assert_eq!(nearest_step(&[], 1.2, 1.0), 1.0);
    }

    #[test]
    fn a_step_up_or_down_stops_at_the_ends() {
        let steps = text_scale_steps(&set().base.text_scale);
        assert_eq!(stepped_text_scale(&steps, 1.0, true), Some(1.05));
        assert_eq!(stepped_text_scale(&steps, 1.0, false), Some(0.95));
        assert_eq!(stepped_text_scale(&steps, 1.5, true), None);
        assert_eq!(stepped_text_scale(&steps, 0.85, false), None);
        // From between two steps, the nearest one counts as the current one.
        assert_eq!(stepped_text_scale(&steps, 1.04, true), Some(1.1));
        assert_eq!(stepped_text_scale(&[], 1.0, true), None);
    }

    #[test]
    fn the_text_size_reads_as_a_percentage() {
        assert_eq!(text_scale_label(1.0), "100%");
        assert_eq!(text_scale_label(0.85), "85%");
        assert_eq!(text_scale_label(1.15), "115%");
        assert_eq!(text_scale_label(1.5), "150%");
    }

    #[test]
    fn the_presets_are_four_sizes_on_the_keys_steps() {
        let labels: Vec<&str> = TEXT_SIZE_PRESETS.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels, ["Small", "Default", "Large", "Larger"]);
        let scales: Vec<f64> = TEXT_SIZE_PRESETS.iter().map(|(_, scale)| *scale).collect();
        assert_eq!(scales, [0.90, 1.00, 1.15, 1.30]);
        let bounds = &set().base.text_scale;
        assert_eq!((bounds.min, bounds.max), (0.85, 1.5));
        let steps = text_scale_steps(bounds);
        for (label, scale) in TEXT_SIZE_PRESETS {
            assert!(
                (bounds.min..=bounds.max).contains(&scale),
                "{label} in bounds"
            );
            assert_eq!(
                (scale * 100.0).round() % 5.0,
                0.0,
                "{label}: whole 5% steps"
            );
            // So the keys move on from a preset in 5% steps.
            assert!(steps.contains(&scale), "{label} is one of the keys' steps");
        }
    }

    #[test]
    fn only_an_exact_size_checks_a_preset() {
        let checked = |current: f64| -> Vec<&'static str> {
            text_size_presets(current)
                .into_iter()
                .filter(|preset| preset.selected)
                .map(|preset| preset.label)
                .collect()
        };
        let none: [&str; 0] = [];
        assert_eq!(checked(1.0), ["Default"]);
        assert_eq!(checked(1.05), none, "between two presets");
        assert_eq!(checked(1.149), ["Large"], "equal at two decimals");
        assert_eq!(checked(1.3), ["Larger"]);
        assert_eq!(checked(f64::NAN), none, "not a number");
        assert_eq!(checked(f64::INFINITY), none);
        let shown: Vec<(&str, f64)> = text_size_presets(1.0)
            .into_iter()
            .map(|preset| (preset.label, preset.scale))
            .collect();
        assert_eq!(shown, TEXT_SIZE_PRESETS, "each preset in order");
    }

    #[test]
    fn font_options_follow_the_set_and_an_unknown_font_selects_the_first() {
        let shown = |current: &str| -> Vec<FontOptionVm> { font_options(set(), current) };
        assert_eq!(
            shown("mono"),
            [
                FontOptionVm {
                    id: "system".into(),
                    label: "System".into(),
                    selected: false,
                },
                FontOptionVm {
                    id: "mono".into(),
                    label: "Monospace".into(),
                    selected: true,
                },
            ]
        );
        let unknown = shown("comic-sans");
        assert!(unknown[0].selected);
        assert!(!unknown[1].selected);
        let mut empty = set().clone();
        empty.base.fonts.clear();
        assert!(font_options(&empty, "system").is_empty());
    }

    fn repo(path: &str, branch: &str) -> Repo {
        let at: DateTime<Utc> = "2026-11-20T09:00:00Z".parse().unwrap();
        Repo {
            id: RepoId::new(),
            path: path.into(),
            source_control: Some(SourceControl::Git {
                default_branch: branch.into(),
            }),
            created_at: at,
        }
    }

    #[test]
    fn repo_rows_are_sorted_by_name_then_path_and_keep_unicode_and_spaces() {
        let repos = vec![
            repo("/src/Zeta", "main"),
            repo("/src/ünïcode répo", "trunk"),
            repo("/src/alpha", "main"),
            repo("/work/My Project/", "develop"),
            repo("/other/alpha", "main"),
        ];
        let rows = repo_rows(&repos, None, None);
        let shown: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.path.as_str(), r.source_control.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "alpha",
                    "/other/alpha",
                    "Source control: Git, default branch main"
                ),
                (
                    "alpha",
                    "/src/alpha",
                    "Source control: Git, default branch main"
                ),
                (
                    "My Project",
                    "/work/My Project/",
                    "Source control: Git, default branch develop"
                ),
                (
                    "Zeta",
                    "/src/Zeta",
                    "Source control: Git, default branch main"
                ),
                (
                    "ünïcode répo",
                    "/src/ünïcode répo",
                    "Source control: Git, default branch trunk"
                ),
            ]
        );
        assert_eq!(rows[4].id, repos[1].id);
        let root = repo("/", "main");
        assert_eq!(
            repo_rows(std::slice::from_ref(&root), None, None),
            [RepoRowVm {
                id: root.id,
                name: "/".into(),
                path: "/".into(),
                source_control: "Source control: Git, default branch main".into(),
                has_source_control: true,
                is_meta: true,
                can_set_meta: false,
                host: None,
            }]
        );
    }

    fn plain(path: &str) -> Repo {
        Repo {
            source_control: None,
            ..repo(path, "main")
        }
    }

    #[test]
    fn a_repository_row_carries_its_host_line() {
        let git = git_repo(RepoId::new(), "/path/to/alpha");
        let plain = Repo {
            source_control: None,
            ..git_repo(RepoId::new(), "/path/to/notes")
        };
        let hosts = vec![ready_host(git.id, "git.example.com/octo/alpha")];
        let rows = repo_rows(&[git.clone(), plain.clone()], None, Some(&hosts));
        let line = |id| {
            rows.iter()
                .find(|r| r.id == id)
                .and_then(|r| r.host.clone())
        };
        assert_eq!(
            line(git.id).as_deref(),
            Some("Host Plug · git.example.com/octo/alpha")
        );
        assert_eq!(line(plain.id), None);
        assert!(repo_rows(&[git], None, None)
            .iter()
            .all(|r| r.host.is_none()));
    }

    #[test]
    fn a_repository_row_says_its_source_control() {
        let (folder, git_main, git_trunk) = (
            plain("/src/a-folder"),
            repo("/src/b-main", "main"),
            repo("/src/c-trunk", "trunk"),
        );
        let repos = vec![folder.clone(), git_main.clone(), git_trunk.clone()];
        let settings = helmsmith_protocol::feedback::FeedbackSettings {
            meta_repo_id: Some(git_main.id),
        };
        let rows = repo_rows(&repos, Some(&settings), None);
        let row = |repo: &Repo| rows.iter().find(|r| r.id == repo.id).unwrap().clone();
        assert_eq!(row(&folder).source_control, "Source control: None");
        assert_eq!(
            row(&git_main).source_control,
            "Source control: Git, default branch main"
        );
        assert_eq!(
            row(&git_trunk).source_control,
            "Source control: Git, default branch trunk"
        );
        let folder_row = row(&folder);
        assert!(!folder_row.can_set_meta && !folder_row.is_meta && !folder_row.has_source_control);
        assert!(row(&git_main).is_meta && row(&git_main).has_source_control);
        assert!(row(&git_trunk).can_set_meta && row(&git_trunk).has_source_control);

        // With one repository under source control there is nothing to
        // choose: it is the meta repository, and the folder never is.
        let repos = vec![folder.clone(), git_main.clone()];
        for settings in [None, Some(Default::default()), Some(settings.clone())] {
            let rows = repo_rows(&repos, settings.as_ref(), None);
            let flags: Vec<_> = rows
                .iter()
                .map(|r| (r.id, r.is_meta, r.can_set_meta))
                .collect();
            assert_eq!(
                flags,
                [(folder.id, false, false), (git_main.id, true, false)],
                "{settings:?}"
            );
        }
        // A stored id that names the folder counts as nothing stored.
        let on_folder = helmsmith_protocol::feedback::FeedbackSettings {
            meta_repo_id: Some(folder.id),
        };
        let rows = repo_rows(std::slice::from_ref(&folder), Some(&on_folder), None);
        assert!(!rows[0].is_meta && !rows[0].can_set_meta);
    }

    #[test]
    fn repo_rows_mark_the_meta_repository_and_what_can_be_chosen() {
        let repos = vec![repo("/src/a", "main"), repo("/src/b", "main")];
        let flags = |settings: Option<&helmsmith_protocol::feedback::FeedbackSettings>| {
            repo_rows(&repos, settings, None)
                .iter()
                .map(|r| (r.is_meta, r.can_set_meta))
                .collect::<Vec<_>>()
        };
        let stored = |id| helmsmith_protocol::feedback::FeedbackSettings {
            meta_repo_id: Some(id),
        };
        assert_eq!(flags(None), [(false, false), (false, false)]);
        assert_eq!(
            flags(Some(&Default::default())),
            [(false, true), (false, true)]
        );
        assert_eq!(
            flags(Some(&stored(repos[1].id))),
            [(false, true), (true, false)]
        );
        // A stored id whose repository is gone is nothing stored.
        let gone = stored(helmsmith_protocol::ids::RepoId::new());
        assert_eq!(flags(Some(&gone)), [(false, true), (false, true)]);
        let one = &repos[..1];
        assert_eq!(
            repo_rows(one, Some(&Default::default()), None)
                .iter()
                .map(|r| (r.is_meta, r.can_set_meta))
                .collect::<Vec<_>>(),
            [(true, false)]
        );
    }

    fn api(status: u16, code: &str, message: &str) -> LinkError {
        LinkError::Client(ClientError::Api {
            status,
            code: code.into(),
            message: message.into(),
        })
    }

    /// The daemon's real answers to an add: its codes (`api.rs`) and its
    /// messages, which carry the `ServiceError` prefix (`service.rs`:
    /// `"git: {0}"`, `"store: {0}"`) before the `GitError` / `StoreError`
    /// text (`git.rs`, `store.rs`).
    const DAEMON_ANSWERS: [(u16, &str, &str, &str); 5] = [
        (
            400,
            "path_not_found",
            "git: no directory at /tmp/missing dir",
            "No directory at that path.",
        ),
        (
            400,
            "not_a_git_repo",
            "git: not a git repository",
            "That directory is not a git repository.",
        ),
        (
            400,
            "bare_repo",
            "git: bare repositories are not supported",
            "Bare repositories are not supported.",
        ),
        (
            400,
            "no_default_branch",
            "git: could not determine the default branch",
            "Could not determine the repository's default branch.",
        ),
        (
            409,
            "repo_exists",
            "store: a repo with this path already exists",
            "That repository is already added.",
        ),
    ];

    #[test]
    fn a_known_daemon_code_reads_as_our_own_sentence() {
        for (status, code, message, want) in DAEMON_ANSWERS {
            let text = repo_error_text(&api(status, code, message));
            assert_eq!(text, want, "{code}");
            assert!(!text.contains("git:") && !text.contains("store:"), "{text}");
        }
        // The sentence does not depend on the message.
        assert_eq!(
            repo_error_text(&api(400, "not_a_git_repo", " ")),
            "That directory is not a git repository."
        );
    }

    #[test]
    fn each_new_refusal_has_its_sentence() {
        // The codes of a plain folder and of turning source control on or
        // off, at the status the daemon answers each with
        // (`ServiceError::status_and_code`).
        for (status, code, want) in [
            (
                409,
                "folder_busy",
                "Another agent is working in this folder.",
            ),
            (
                409,
                "repo_in_use",
                "Close the agents and resolve the intents that use this repository first.",
            ),
            (
                409,
                "repo_overlaps",
                "That folder overlaps another repository of this runtime, or Helmsmith's own folder.",
            ),
            (
                409,
                "repo_has_feedback_intents",
                "Resolve this repository's feedback intents first.",
            ),
            (
                409,
                "needs_source_control",
                "That needs a repository with source control.",
            ),
            (400, "git_not_installed", "git is not installed."),
            (
                400,
                "git_identity_missing",
                "git has no name and email to commit with. Set them, then try again.",
            ),
            (
                409,
                "folder_not_empty",
                "A new repository needs a folder that is empty or does not exist yet.",
            ),
            (
                400,
                "not_repo_root",
                "That folder is inside a git repository. Add the repository's own folder.",
            ),
        ] {
            assert_eq!(repo_error_text(&api(status, code, "x")), want, "{code}");
        }
    }

    #[test]
    fn another_daemon_error_shows_its_message_without_the_internal_prefix() {
        for (code, message, want) in [
            (
                "git_error",
                "git: git command failed: fatal: bad object HEAD",
                "Git command failed: fatal: bad object HEAD",
            ),
            (
                "store_error",
                "store: database error: disk I/O error",
                "Database error: disk I/O error",
            ),
            (
                "invalid",
                "invalid JSON: EOF while parsing",
                "Invalid JSON: EOF while parsing",
            ),
            ("internal", "internal error", "Internal error"),
            // Whitespace never makes a second line.
            (
                "git_error",
                "  git:  git command\nfailed \n",
                "Git command failed",
            ),
        ] {
            assert_eq!(
                repo_error_text(&api(500, code, message)),
                want,
                "{message:?}"
            );
        }
    }

    #[test]
    fn a_blank_daemon_message_without_a_sentence_reads_as_a_generic_line() {
        assert_eq!(
            REPO_ADD_FAILED_TEXT,
            "The daemon could not add the repository."
        );
        for message in ["", "  ", "git: ", "store:"] {
            assert_eq!(
                repo_error_text(&api(500, "http_502", message)),
                REPO_ADD_FAILED_TEXT,
                "{message:?}"
            );
        }
    }

    #[test]
    fn a_late_added_repo_matches_the_path_sent() {
        let sent = Path::new("/tmp/My Repo/sub");
        let canonical = Path::new("/private/tmp/My Repo/sub");
        // The same path.
        assert!(repo_matches_sent_path(sent, None, sent));
        // The daemon records the git top level of the canonical path.
        assert!(repo_matches_sent_path(
            sent,
            Some(canonical),
            Path::new("/private/tmp/My Repo")
        ));
        assert!(repo_matches_sent_path(sent, Some(canonical), canonical));
        // Another repository does not match.
        assert!(!repo_matches_sent_path(
            sent,
            Some(canonical),
            Path::new("/private/tmp/My Repo 2")
        ));
        assert!(!repo_matches_sent_path(
            sent,
            None,
            Path::new("/tmp/My Repo")
        ));
    }

    #[test]
    fn connection_and_transport_errors_read_as_generic_lines() {
        assert_eq!(
            repo_error_text(&LinkError::NotConnected),
            NOT_CONNECTED_TEXT
        );
        assert_eq!(
            repo_error_text(&LinkError::Stopped),
            "The daemon link has stopped"
        );
        assert_eq!(DAEMON_UNREACHABLE_TEXT, "Could not reach the daemon");
        // A transport error (an HTTP request that failed before an answer).
        let http = LinkError::Client(ClientError::Transport(
            "http://127.0.0.1:1/v1/repos".to_owned(),
        ));
        assert_eq!(repo_error_text(&http), DAEMON_UNREACHABLE_TEXT);
        assert!(!repo_error_text(&http).contains(&http.to_string()));
        let ws = LinkError::Client(ClientError::WebSocket("connection closed".to_owned()));
        assert_eq!(repo_error_text(&ws), DAEMON_UNREACHABLE_TEXT);
    }

    #[test]
    fn an_unauthorized_answer_never_shows_a_token() {
        // The daemon's 401 message names no token; the text is its message.
        let text = repo_error_text(&api(401, "unauthorized", "missing or invalid bearer token"));
        assert_eq!(text, "Missing or invalid bearer token");
    }

    fn validate(raw: &str) -> Result<PathBuf, &'static str> {
        validate_repo_path_input_in(raw, Some(Path::new("/Users/me")))
    }

    #[test]
    fn a_path_is_trimmed_and_must_not_be_empty() {
        assert_eq!(ENTER_A_PATH_TEXT, "Enter a path");
        assert_eq!(validate(""), Err(ENTER_A_PATH_TEXT));
        assert_eq!(validate("  \t "), Err(ENTER_A_PATH_TEXT));
        assert_eq!(validate("  /src/app  "), Ok(PathBuf::from("/src/app")));
        assert_eq!(
            validate("/tmp/ünïcode répo"),
            Ok(PathBuf::from("/tmp/ünïcode répo"))
        );
    }

    #[test]
    fn a_leading_tilde_is_the_home_directory() {
        assert_eq!(
            validate("~/code/my repo"),
            Ok(PathBuf::from("/Users/me/code/my repo"))
        );
        assert_eq!(validate("~"), Ok(PathBuf::from("/Users/me")));
        assert_eq!(validate("~/"), Ok(PathBuf::from("/Users/me")));
        // Another user's home is not expanded.
        assert_eq!(validate("~other/app"), Err(ABSOLUTE_PATH_TEXT));
        // Without a known home, a tilde path cannot be made absolute.
        assert_eq!(
            validate_repo_path_input_in("~/app", None),
            Err(ABSOLUTE_PATH_TEXT)
        );
    }

    #[test]
    fn a_relative_path_asks_for_an_absolute_one() {
        assert_eq!(ABSOLUTE_PATH_TEXT, "Enter an absolute path");
        for raw in ["src/app", "./app", "../app", "app"] {
            assert_eq!(validate(raw), Err(ABSOLUTE_PATH_TEXT), "{raw}");
        }
    }

    #[test]
    fn a_url_in_the_path_field_points_to_the_clone_choice() {
        assert_eq!(
            CLONE_UNSUPPORTED_TEXT,
            "Enter a local folder here. To clone from an address, choose A clone of a hosted repository."
        );
        for raw in [
            "https://github.com/acme/app.git",
            "http://example.com/app",
            "git@github.com:acme/app.git",
            "  ssh://git@host/app ",
            "git://host/app",
            "HTTPS://GITHUB.COM/acme/app",
        ] {
            assert_eq!(validate(raw), Err(CLONE_UNSUPPORTED_TEXT), "{raw}");
        }
    }

    #[test]
    fn settings_sections_round_trip_their_persisted_names() {
        for section in SettingsSection::ALL {
            assert_eq!(SettingsSection::parse(section.as_str()), Some(section));
        }
        assert_eq!(SettingsSection::Appearance.as_str(), "appearance");
        assert_eq!(SettingsSection::AgentDefaults.as_str(), "agent_defaults");
        assert_eq!(SettingsSection::SignIns.as_str(), "sign_ins");
        assert_eq!(SettingsSection::Secrets.as_str(), "secrets");
        assert_eq!(SettingsSection::Repositories.as_str(), "repositories");
        assert_eq!(SettingsSection::Limits.as_str(), "limits");
        assert_eq!(SettingsSection::Appearance.title(), "Appearance");
        assert_eq!(SettingsSection::AgentDefaults.title(), "Agent defaults");
        assert_eq!(SettingsSection::SignIns.title(), "Sign-ins");
        assert_eq!(SettingsSection::Secrets.title(), "Secrets");
        assert_eq!(SettingsSection::Repositories.title(), "Source repositories");
        assert_eq!(SettingsSection::Limits.title(), "Limits");
        assert_eq!(SettingsSection::parse("agent-defaults"), None);
        assert_eq!(
            SettingsSection::ALL,
            [
                SettingsSection::Appearance,
                SettingsSection::AgentDefaults,
                SettingsSection::SkillPacks,
                SettingsSection::SignIns,
                SettingsSection::Secrets,
                SettingsSection::Repositories,
                SettingsSection::Limits,
                SettingsSection::PromptOperations
            ]
        );
        assert_eq!(SettingsSection::SkillPacks.index(), 2);
        assert_eq!(SettingsSection::SignIns.index(), 3);
        assert_eq!(SettingsSection::Secrets.index(), 4);
        assert_eq!(SettingsSection::Repositories.index(), 5);
        assert_eq!(SettingsSection::Limits.index(), 6);
        assert_eq!(
            SettingsSection::parse("sign_ins"),
            Some(SettingsSection::SignIns)
        );
        // The scroll index is the position in `ALL`, the pane's order.
        for (ix, section) in SettingsSection::ALL.into_iter().enumerate() {
            assert_eq!(section.index(), ix);
        }
    }

    #[test]
    fn the_skill_packs_section_has_its_title_and_name() {
        assert_eq!(SettingsSection::SkillPacks.title(), "Skill packs");
        assert_eq!(SettingsSection::SkillPacks.as_str(), "skill_packs");
    }

    #[test]
    fn the_prompt_based_operations_section_is_the_last() {
        let section = SettingsSection::PromptOperations;
        assert_eq!(section.as_str(), "prompt_operations");
        assert_eq!(section.title(), "Prompt-based operations");
        assert_eq!(section.index(), 7);
        assert_eq!(SettingsSection::ALL.last(), Some(&section));
    }
}

#[test]
fn a_tab_that_did_not_open_reads_as_a_sentence() {
    assert_eq!(OPEN_CHAT_FAILED, "Cannot open the chat");
    assert_eq!(tab_error_text(&TabError::NotConnected), NOT_CONNECTED_TEXT);
    assert_eq!(tab_error_text(&TabError::UnknownAgent), "The agent is gone");
    assert_eq!(
        tab_error_text(&TabError::Host(HostError::Engine(
            "the engine is down".into()
        ))),
        "Web engine error: the engine is down"
    );
    assert!(tab_error_text(&TabError::Host(HostError::InvalidOrigin))
        .starts_with("Page origin must be helmsmith://app"));
    // The status line keeps the error's own words after the title.
    assert_eq!(
        format!("{OPEN_CHAT_FAILED}: {}", TabError::NotConnected),
        "Cannot open the chat: not connected to the daemon"
    );
}

/// The agent defaults with `isolation` the default and nothing else changed.
fn defaults_with(isolation: Isolation) -> AgentDefaults {
    AgentDefaults {
        isolation: IsolationSettings {
            default: isolation,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    }
}

/// A repository with source control.
fn repo_with_git(path: &str) -> Repo {
    repo(path, 0)
}

/// A plain folder: no source control.
fn plain_repo(path: &str) -> Repo {
    Repo {
        source_control: None,
        ..repo(path, 0)
    }
}

/// The container engine's status in `state`, nothing else known.
fn engine_in(state: EngineState) -> ContainerEngineStatus {
    ContainerEngineStatus {
        state,
        ..ContainerEngineStatus::default()
    }
}

#[test]
fn the_other_isolation_is_offered_as_the_design_s_rule_says() {
    let worktree = defaults_with(Isolation::Worktree);
    let container = defaults_with(Isolation::Container);
    let unknown = engine_in(EngineState::Unknown);
    let ready = engine_in(EngineState::Ready);
    assert_eq!(isolation_offer(Some(&worktree), Some(&unknown), true), None);
    assert_eq!(isolation_offer(Some(&worktree), None, true), None);
    assert_eq!(
        isolation_offer(Some(&worktree), Some(&ready), true),
        Some(Isolation::Container)
    );
    let not_running = engine_in(EngineState::NotRunning);
    assert_eq!(
        isolation_offer(Some(&worktree), Some(&not_running), true),
        Some(Isolation::Container),
        "a choice the engine cannot meet is still offered"
    );
    // The default Container offers the worktree whatever is open or known.
    for open in [false, true] {
        assert_eq!(
            isolation_offer(Some(&container), Some(&unknown), open),
            Some(Isolation::Worktree)
        );
    }
    assert_eq!(isolation_offer(None, None, false), None);
    // A stored `folder` is the worktree side: only `container` is the other one.
    let folder = defaults_with(Isolation::Folder);
    assert_eq!(isolation_offer(Some(&folder), Some(&unknown), true), None);
    assert_eq!(
        isolation_offer(Some(&folder), Some(&ready), true),
        Some(Isolation::Container)
    );
}

/// Under a default other than Container the engine is wanted only while a
/// container agent is open, so a held `ready` with none open offers nothing.
#[test]
fn a_stale_ready_engine_offers_a_container_only_while_a_container_agent_is_open() {
    let worktree = defaults_with(Isolation::Worktree);
    let ready = engine_in(EngineState::Ready);
    assert_eq!(isolation_offer(Some(&worktree), Some(&ready), false), None);
    assert_eq!(
        isolation_offer(Some(&worktree), Some(&ready), true),
        Some(Isolation::Container)
    );
    let folder = defaults_with(Isolation::Folder);
    assert_eq!(isolation_offer(Some(&folder), Some(&ready), false), None);
}

#[test]
fn a_container_agent_is_marked_and_its_row_says_so() {
    let container = Agent {
        isolation: Isolation::Container,
        ..agent("Mercury")
    };
    let worktree = Agent {
        isolation: Isolation::Worktree,
        ..agent("Venus")
    };
    let folder = Agent {
        isolation: Isolation::Folder,
        ..agent("Mars")
    };
    assert_eq!(agent_marks(&container), [AgentMark::Container]);
    assert!(agent_marks(&worktree).is_empty());
    assert!(agent_marks(&folder).is_empty());
    assert_eq!(AgentMark::Container.label(), "Container");
    assert_eq!(AgentMark::Container.word(), "container");
    let rows = agent_rows_from([&container, &worktree], None, &[], |_| None);
    assert_eq!(rows[0].marks, [AgentMark::Container]);
    assert!(rows[1].marks.is_empty());
    assert_eq!(
        rows[0].a11y_label,
        format!("Mercury, Claude Code, {}, Container", rows[0].state_label)
    );
    assert_eq!(
        rows[1].a11y_label,
        format!("Venus, Claude Code, {}", rows[1].state_label)
    );
}

#[test]
fn an_entry_s_debug_never_prints_its_repository_s_path() {
    let git = repo_with_git("/path/to/alpha");
    let entries = new_agent_entries(
        std::slice::from_ref(&git),
        &[git.id],
        Some(Isolation::Container),
    );
    assert_eq!(entries.len(), 2);
    for entry in &entries {
        let shown = format!("{entry:?}");
        assert!(!shown.contains("/path/to"), "{shown}");
        assert!(shown.contains("alpha"), "the title is still shown: {shown}");
    }
}

#[test]
fn a_repository_with_source_control_gets_its_second_entry() {
    let (git, plain) = (
        repo_with_git("/path/to/alpha"),
        plain_repo("/path/to/notes"),
    );
    let entries = new_agent_entries(
        &[git.clone(), plain.clone()],
        &[git.id, plain.id],
        Some(Isolation::Container),
    );
    let shown: Vec<(&str, Option<Isolation>)> = entries
        .iter()
        .map(|e| (e.title.as_str(), e.isolation))
        .collect();
    assert_eq!(
        shown,
        [
            ("alpha", None),
            ("alpha in a container", Some(Isolation::Container)),
            ("notes", None)
        ]
    );
    let under_container = new_agent_entries(
        std::slice::from_ref(&git),
        &[git.id],
        Some(Isolation::Worktree),
    );
    assert_eq!(under_container[1].title, "alpha in a worktree");
}

#[test]
fn one_repository_with_an_offer_is_picked_not_created_at_once() {
    let git = repo_with_git("/path/to/alpha");
    assert_eq!(
        new_agent_plan_offering(std::slice::from_ref(&git), None, None),
        NewAgentPlan::Create(git.id)
    );
    assert_eq!(
        new_agent_plan_offering(std::slice::from_ref(&git), None, Some(Isolation::Container)),
        NewAgentPlan::Pick {
            repos: vec![git.id]
        }
    );
    let plain = plain_repo("/path/to/notes");
    assert_eq!(
        new_agent_plan_offering(
            std::slice::from_ref(&plain),
            None,
            Some(Isolation::Container)
        ),
        NewAgentPlan::Create(plain.id),
        "a plain repository has its one entry"
    );
}

#[test]
fn a_create_of_a_container_agent_waits_the_container_timeout() {
    use std::time::Duration;

    assert_eq!(
        CONTAINER_COMMAND_TIMEOUT,
        CONTAINER_CLONE_TIMEOUT + Duration::from_secs(60)
    );
    assert_eq!(CONTAINER_COMMAND_TIMEOUT, Duration::from_secs(11 * 60));
    let short = Duration::from_secs(60);
    let container = defaults_with(Isolation::Container);
    let worktree = defaults_with(Isolation::Worktree);
    assert_eq!(
        create_wait(Some(Isolation::Container), true, None, short),
        CONTAINER_COMMAND_TIMEOUT
    );
    assert_eq!(
        create_wait(None, true, Some(&container), short),
        CONTAINER_COMMAND_TIMEOUT
    );
    // A worktree agent of a repository with source control works in a set, made as long.
    assert_eq!(
        create_wait(None, true, Some(&worktree), short),
        CONTAINER_COMMAND_TIMEOUT
    );
    assert_eq!(
        create_wait(Some(Isolation::Worktree), true, Some(&container), short),
        CONTAINER_COMMAND_TIMEOUT
    );
    assert_eq!(
        create_wait(None, false, Some(&container), short),
        short,
        "a repository without source control: its agent works in its folder under any default"
    );
    assert_eq!(
        create_wait_placed(
            Some(Isolation::Container),
            None,
            true,
            2,
            Some(&worktree),
            short
        ),
        CONTAINER_COMMAND_TIMEOUT,
        "a container's wait does not follow the count"
    );
}

#[test]
fn a_worktree_agent_waits_as_long_as_a_container() {
    use std::time::Duration;
    let worktree = defaults_with(Isolation::Worktree);
    let t = Duration::from_secs(30);
    assert_eq!(
        create_wait_placed(None, None, true, 1, Some(&worktree), t),
        CONTAINER_COMMAND_TIMEOUT
    );
    assert_eq!(
        create_wait_placed(None, None, false, 1, Some(&worktree), t),
        t
    );
    assert_eq!(
        create_wait_placed(None, None, true, 1, None, t),
        CONTAINER_COMMAND_TIMEOUT,
        "no defaults loaded: as for a set, which the daemon may make"
    );
    // A stored `folder` default reads as a worktree, as the daemon reads it.
    assert_eq!(
        create_wait_placed(
            None,
            None,
            true,
            1,
            Some(&defaults_with(Isolation::Folder)),
            t
        ),
        CONTAINER_COMMAND_TIMEOUT
    );
    assert_eq!(SET_COPY_TIMEOUT, Duration::from_secs(600));
    assert_eq!(
        create_wait_placed(None, None, true, 2, Some(&worktree), t),
        Duration::from_secs(1260),
        "two copies, one after the other"
    );
    let thirty_three: Vec<Repo> = (0..33)
        .map(|i| repo(&format!("/path/to/shop-{i}"), i))
        .collect();
    assert_eq!(
        create_wait_placed(
            None,
            None,
            true,
            new_set_copies(&thirty_three),
            Some(&worktree),
            t
        ),
        LONG_OP_TOTAL_TIMEOUT,
        "32 copies, and never past the client's bound"
    );
    assert_eq!(
        create_wait_placed(None, None, true, 3, Some(&worktree), t),
        LONG_OP_TOTAL_TIMEOUT,
        "the bound already holds at three"
    );
    assert_eq!(
        create_wait_placed(None, None, true, 0, Some(&worktree), t),
        CONTAINER_COMMAND_TIMEOUT,
        "at least one copy"
    );
    assert_eq!(
        create_wait_placed(
            None,
            None,
            true,
            2,
            Some(&worktree),
            Duration::from_secs(2000)
        ),
        Duration::from_secs(2000),
        "never less than the command's own timeout"
    );
}

/// Before the defaults load, a create of a repository with source control waits as for a set
/// unless what it chose rules one out: the daemon may make one under its own worktree default,
/// and a wait is only a ceiling. A chosen container or folder rules one out; a sandbox does not.
/// What says that new agents get a set, or that one is being made, still waits for the
/// defaults.
#[test]
fn before_the_defaults_load_a_create_waits_as_for_a_set_unless_its_choice_rules_one_out() {
    use std::time::Duration;
    let t = Duration::from_secs(30);
    for (copies, wait) in [
        (1, Duration::from_secs(660)),
        (2, Duration::from_secs(1260)),
        (3, LONG_OP_TOTAL_TIMEOUT),
    ] {
        assert_eq!(
            create_wait_placed(None, None, true, copies, None, t),
            wait,
            "{copies} copies, nothing chosen"
        );
    }
    assert_eq!(
        create_wait_placed(
            Some(Isolation::Worktree),
            Some(SandboxChoice::None),
            true,
            2,
            None,
            t
        ),
        Duration::from_secs(1260),
        "a worktree chosen, without a sandbox"
    );
    assert_eq!(
        create_wait_placed(None, None, true, 2, None, Duration::from_secs(2000)),
        Duration::from_secs(2000),
        "never less than the command's own timeout"
    );
    assert_eq!(
        create_wait_placed(None, None, false, 2, None, t),
        t,
        "no source control"
    );
    assert_eq!(
        create_wait_placed(Some(Isolation::Folder), None, true, 2, None, t),
        t,
        "a folder chosen"
    );
    assert_eq!(
        create_wait_placed(Some(Isolation::Container), None, true, 2, None, t),
        CONTAINER_COMMAND_TIMEOUT,
        "a container chosen"
    );
    assert_eq!(
        create_wait_placed(None, Some(SandboxChoice::StrandsBox), true, 2, None, t),
        Duration::from_secs(1260),
        "Strands Box chosen"
    );
    assert_eq!(
        create_wait_placed(None, Some(SandboxChoice::DockerSandboxes), true, 2, None, t),
        Duration::from_secs(1260),
        "Docker Sandboxes chosen"
    );
    assert_eq!(
        create_wait_placed(
            None,
            Some(SandboxChoice::DockerSandboxes),
            false,
            2,
            None,
            t
        ),
        SANDBOX_CREATE_TIMEOUT,
        "Docker Sandboxes chosen, no source control"
    );
    assert!(!gets_a_set(None, true, None));
    assert!(!new_agents_get_a_set(None));
}

fn status_of(kind: SandboxKind, state: SandboxState) -> SandboxStatus {
    tool_status(kind, state, None, None, &[])
}

#[test]
fn no_sandbox_entry_under_a_container_default() {
    let mut defaults = sandbox_default(Some(SandboxKind::StrandsBox));
    defaults.isolation.default = Isolation::Container;
    let ready = [
        status_of(SandboxKind::StrandsBox, SandboxState::Ready),
        status_of(SandboxKind::DockerSandboxes, SandboxState::Ready),
    ];
    assert!(sandbox_offer(Some(&defaults), &ready).is_empty());
}

#[test]
fn a_ready_tool_is_offered_and_one_never_checked_is_not() {
    let defaults = sandbox_default(None);
    let statuses = [
        status_of(SandboxKind::StrandsBox, SandboxState::Ready),
        status_of(SandboxKind::DockerSandboxes, SandboxState::Unknown),
    ];
    assert_eq!(
        sandbox_offer(Some(&defaults), &statuses),
        [SandboxChoice::StrandsBox]
    );
    let missing = [status_of(
        SandboxKind::StrandsBox,
        SandboxState::NotInstalled,
    )];
    assert!(
        sandbox_offer(Some(&defaults), &missing).is_empty(),
        "only a ready tool is offered"
    );
    assert!(
        sandbox_offer(Some(&defaults), &[]).is_empty(),
        "a daemon that says nothing of its tools"
    );
    let restarted = [
        status_of(SandboxKind::StrandsBox, SandboxState::Unknown),
        status_of(SandboxKind::DockerSandboxes, SandboxState::Unknown),
    ];
    assert!(
        sandbox_offer(Some(&defaults), &restarted).is_empty(),
        "after a restart no tool is offered until it is checked again"
    );
    assert_eq!(
        sandbox_offer(None, &statuses),
        [SandboxChoice::StrandsBox],
        "defaults not loaded read as no default"
    );
}

#[test]
fn under_a_sandbox_default_its_own_entry_is_the_plain_one_and_without_a_sandbox_is_offered() {
    let defaults = sandbox_default(Some(SandboxKind::StrandsBox));
    let ready = [
        status_of(SandboxKind::StrandsBox, SandboxState::Ready),
        status_of(SandboxKind::DockerSandboxes, SandboxState::Ready),
    ];
    assert_eq!(
        sandbox_offer(Some(&defaults), &ready),
        [SandboxChoice::DockerSandboxes, SandboxChoice::None]
    );
    let not_installed = [
        status_of(SandboxKind::StrandsBox, SandboxState::Ready),
        status_of(SandboxKind::DockerSandboxes, SandboxState::NotInstalled),
    ];
    assert_eq!(
        sandbox_offer(Some(&defaults), &not_installed),
        [SandboxChoice::None]
    );
}

#[test]
fn the_sandbox_entries_follow_each_repository_s_own() {
    let (git, plain) = (
        repo_with_git("/path/to/alpha"),
        plain_repo("/path/to/notes"),
    );
    let entries = new_agent_entries_with(
        &[git.clone(), plain.clone()],
        &[git.id, plain.id],
        Some(Isolation::Container),
        &[SandboxChoice::DockerSandboxes, SandboxChoice::None],
    );
    let seen: Vec<(&str, Option<Isolation>, Option<SandboxChoice>)> = entries
        .iter()
        .map(|e| (e.title.as_str(), e.isolation, e.sandbox))
        .collect();
    assert_eq!(
        seen,
        [
            ("alpha", None, None),
            ("alpha in a container", Some(Isolation::Container), None),
            (
                "alpha in Docker Sandboxes",
                None,
                Some(SandboxChoice::DockerSandboxes)
            ),
            ("alpha without a sandbox", None, Some(SandboxChoice::None)),
            ("notes", None, None),
            (
                "notes in Docker Sandboxes",
                None,
                Some(SandboxChoice::DockerSandboxes)
            ),
            ("notes without a sandbox", None, Some(SandboxChoice::None)),
        ]
    );
    assert!(matches!(
        new_agent_plan_with(
            std::slice::from_ref(&git),
            None,
            None,
            &[SandboxChoice::None]
        ),
        NewAgentPlan::Pick { .. }
    ));
    assert!(
        !matches!(
            new_agent_plan_with(&[git], None, None, &[]),
            NewAgentPlan::Pick { .. }
        ),
        "one entry creates at once"
    );
}

#[test]
fn a_docker_sandboxes_create_waits_ten_minutes() {
    use std::time::Duration;

    let wait = |isolation, sandbox, scm, d: &AgentDefaults| {
        create_wait_placed(isolation, sandbox, scm, 1, Some(d), Duration::from_secs(60))
    };
    let none = sandbox_default(None);
    assert_eq!(
        wait(None, Some(SandboxChoice::DockerSandboxes), false, &none),
        SANDBOX_CREATE_TIMEOUT
    );
    // A sandboxed worktree agent gets the set, and waits as one with no sandbox does.
    assert_eq!(
        wait(None, Some(SandboxChoice::StrandsBox), true, &none),
        CONTAINER_COMMAND_TIMEOUT
    );
    let docker = sandbox_default(Some(SandboxKind::DockerSandboxes));
    assert_eq!(wait(None, None, true, &docker), CONTAINER_COMMAND_TIMEOUT);
    // No sandbox chosen over the default: a worktree agent in a set.
    assert_eq!(
        wait(None, Some(SandboxChoice::None), true, &docker),
        CONTAINER_COMMAND_TIMEOUT
    );
    assert_eq!(
        wait(Some(Isolation::Container), None, true, &docker),
        CONTAINER_COMMAND_TIMEOUT
    );
    assert_eq!(SANDBOX_CREATE_TIMEOUT, Duration::from_secs(600));
    assert_eq!(
        create_wait_placed(
            None,
            Some(SandboxChoice::DockerSandboxes),
            true,
            1,
            None,
            Duration::from_secs(900)
        ),
        Duration::from_secs(900),
        "never less than the command's own timeout"
    );
}

/// A sandboxed worktree agent's create makes every copy before the daemon answers: Strands
/// Box's on this computer, Docker Sandboxes' inside its sandbox. It waits each copy's
/// allowance and a minute more, as a set with no sandbox does, and a Docker Sandboxes create
/// never less than its own ten minutes.
#[test]
fn a_sandboxed_set_create_waits_for_every_copy() {
    use std::time::Duration;

    let t = Duration::from_secs(60);
    for kind in [SandboxKind::StrandsBox, SandboxKind::DockerSandboxes] {
        let d = sandbox_default(Some(kind));
        for (copies, wait) in [
            (2, Duration::from_secs(1260)),
            (3, LONG_OP_TOTAL_TIMEOUT),
            (32, LONG_OP_TOTAL_TIMEOUT),
        ] {
            assert_eq!(
                create_wait_placed(None, None, true, copies, Some(&d), t),
                wait,
                "{kind:?}, {copies} copies"
            );
        }
    }
    let docker = sandbox_default(Some(SandboxKind::DockerSandboxes));
    assert!(
        create_wait_placed(None, None, true, 1, Some(&docker), t) >= SANDBOX_CREATE_TIMEOUT,
        "a Docker Sandboxes create waits at least its own ten minutes"
    );
}

#[test]
fn the_place_line_is_a_docker_sandboxes_worktree_agent_s_only() {
    let alpha = repo_with_git("/path/to/alpha");
    let in_sbx = Agent {
        repo_id: alpha.id,
        ..in_sandbox("Mercury", SandboxKind::DockerSandboxes, AgentState::Idle)
    };
    assert_eq!(
        place_line(&in_sbx, Some(&alpha)).as_deref(),
        Some("agent/Mercury in /path/to/alpha (in its sandbox)")
    );
    assert_eq!(
        place_line(
            &Agent {
                branch: None,
                ..in_sbx.clone()
            },
            Some(&alpha)
        ),
        None
    );
    let boxed = Agent {
        repo_id: alpha.id,
        ..in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Idle)
    };
    assert_eq!(place_line(&boxed, Some(&alpha)), None);
    assert_eq!(place_line(&in_sbx, None), None);
}

#[test]
fn a_sandboxed_agent_s_mark_and_close_text() {
    let boxed = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
    assert_eq!(agent_marks(&boxed), [AgentMark::StrandsBox]);
    assert_eq!(
        (AgentMark::StrandsBox.label(), AgentMark::StrandsBox.word()),
        ("Strands Box", "strands-box")
    );
    assert_eq!(
        (
            AgentMark::DockerSandboxes.label(),
            AgentMark::DockerSandboxes.word()
        ),
        ("Docker Sandboxes", "docker-sandboxes")
    );
    assert_eq!(close_description(&boxed), "Its chat tab closes and it leaves the list. Its worktree stays on disk. Its Strands Box profile is removed; Helmsmith keeps the records.");
    let boxed_here = Agent {
        isolation: Isolation::Folder,
        branch: None,
        ..boxed.clone()
    };
    assert_eq!(close_description(&boxed_here), "Its chat tab closes and it leaves the list. The folder is not touched. Its Strands Box profile is removed; Helmsmith keeps the records.");
    let in_sbx = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
    assert_eq!(close_description(&in_sbx), "Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branch stays on this computer.");
    let in_sbx_here = Agent {
        isolation: Isolation::Folder,
        branch: None,
        ..in_sbx.clone()
    };
    assert_eq!(
        close_description(&in_sbx_here),
        "Its chat tab closes and it leaves the list. The folder is not touched. Its sandbox is removed."
    );
    let rows = agent_rows_from([&in_sbx], None, &[], |_| None);
    assert_eq!(
        rows[0].a11y_label,
        format!(
            "Venus, Claude Code, {}, Docker Sandboxes",
            rows[0].state_label
        )
    );
}

fn container_agent(state: AgentState) -> Agent {
    Agent {
        isolation: Isolation::Container,
        state,
        ..agent("Mercury")
    }
}

fn worktree_agent(state: AgentState) -> Agent {
    Agent {
        isolation: Isolation::Worktree,
        state,
        ..agent("Venus")
    }
}

fn folder_agent() -> Agent {
    Agent {
        branch: None,
        ..agent("Mars")
    }
}

/// A working copy named `name`, on a branch of its own against `main`.
fn copy_named(name: &str) -> AgentCopy {
    AgentCopy {
        repo_id: RepoId::new(),
        name: name.into(),
        branch: Some(format!("agent/venus-{name}")),
        base: Some("main".into()),
    }
}

#[test]
fn the_close_question_says_what_closing_does_to_each_agent() {
    assert_eq!(
        close_description(&container_agent(AgentState::Idle)),
        CLOSE_CONTAINER_TEXT
    );
    assert_eq!(
        close_description(&worktree_agent(AgentState::Idle)),
        CLOSE_WORKTREE_TEXT
    );
    assert_eq!(close_description(&folder_agent()), CLOSE_IN_PLACE_TEXT);
    let set = Agent {
        has_set: true,
        working_copies: vec![copy_named("shop-web"), copy_named("shop-api")],
        ..worktree_agent(AgentState::Idle)
    };
    assert_eq!(close_description(&set), CLOSE_SET_TEXT);
    assert_eq!(
        close_description(&Agent {
            branch: None,
            ..set.clone()
        }),
        CLOSE_SET_TEXT,
        "on no branch of its own too"
    );
    // One working copy is one worktree.
    let one = Agent {
        working_copies: vec![copy_named("shop-web")],
        ..set.clone()
    };
    assert_eq!(close_description(&one), CLOSE_WORKTREE_TEXT, "a set of one");
    assert_eq!(
        close_description(&Agent {
            branch: None,
            ..one
        }),
        CLOSE_WORKTREE_TEXT,
        "a set of one on no branch of its own"
    );
    assert_eq!(
        close_description(&Agent {
            working_copies: Vec::new(),
            ..set.clone()
        }),
        CLOSE_WORKTREE_TEXT,
        "a set with no live working copy"
    );
    assert_eq!(
        CLOSE_SET_TEXT,
        "Its chat tab closes and it leaves the list. Its working copies stay on disk."
    );
    assert_eq!(
        META_HOLDS_A_COPY,
        "Every agent's folder holds a working copy of it."
    );
    assert_eq!(
        CLOSE_CONTAINER_TEXT,
        "Its chat tab closes and it leaves the list. Its container's work is removed after it is \
         closed. Deliver it first if you want to keep it."
    );
    assert_eq!(CLOSE_AND_DISCARD_LABEL, "Close and discard");
}

#[test]
fn a_docker_sandboxes_agent_with_two_copies_closes_with_the_set_sentence() {
    let docker = Some(AgentSandbox {
        provider: SandboxKind::DockerSandboxes,
        policy: None,
    });
    let set = Agent {
        has_set: true,
        sandbox: docker,
        working_copies: vec![copy_named("shop-web"), copy_named("shop-api")],
        ..worktree_agent(AgentState::Idle)
    };
    assert_eq!(close_description(&set), CLOSE_SANDBOX_SET_TEXT);
    let one = Agent {
        working_copies: vec![copy_named("shop-web")],
        ..set.clone()
    };
    assert_eq!(close_description(&one), CLOSE_SANDBOX_WORKTREE_TEXT);
    let none = Agent {
        has_set: false,
        working_copies: Vec::new(),
        ..set
    };
    assert_eq!(close_description(&none), CLOSE_SANDBOX_WORKTREE_TEXT);
    assert_eq!(
        CLOSE_SANDBOX_SET_TEXT,
        "Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it \
         did not commit. Its branches stay on this computer."
    );
}

#[test]
fn a_strands_box_agent_with_a_set_closes_with_its_working_copies_sentence() {
    let boxed = in_sandbox("Mars", SandboxKind::StrandsBox, AgentState::Idle);
    for copies in [
        vec![copy_named("shop-web")],
        vec![copy_named("shop-web"), copy_named("shop-api")],
    ] {
        let count = copies.len();
        let set = Agent {
            has_set: true,
            working_copies: copies,
            ..boxed.clone()
        };
        assert_eq!(
            close_description(&set),
            CLOSE_BOX_SET_TEXT,
            "{count} copies"
        );
    }
    // A Strands Box agent with no set, and a worktree agent with no sandbox, keep theirs.
    assert_eq!(close_description(&boxed), CLOSE_BOX_WORKTREE_TEXT);
    assert_eq!(
        close_description(&worktree_agent(AgentState::Idle)),
        CLOSE_WORKTREE_TEXT
    );
    assert_eq!(
        CLOSE_BOX_SET_TEXT,
        "Its chat tab closes and it leaves the list. Its working copies stay on disk. Its \
         Strands Box profile is removed, so the box can no longer write to them."
    );
}

/// A container's close question and a sandbox's come before a set's, of one copy or of two,
/// but for a Docker Sandboxes agent with two or more copies and a Strands Box agent with a
/// set, whose sentences are their own.
#[test]
fn a_container_s_or_a_sandbox_s_close_question_comes_before_a_set_s() {
    for copies in [
        vec![copy_named("shop-web")],
        vec![copy_named("shop-web"), copy_named("shop-api")],
    ] {
        let count = copies.len();
        assert_eq!(
            close_description(&Agent {
                has_set: true,
                working_copies: copies.clone(),
                ..container_agent(AgentState::Idle)
            }),
            CLOSE_CONTAINER_TEXT,
            "a container, {count} copies"
        );
        for kind in [SandboxKind::StrandsBox, SandboxKind::DockerSandboxes] {
            let sandboxed = in_sandbox("Mars", kind, AgentState::Idle);
            let expected = match kind {
                SandboxKind::DockerSandboxes if count >= 2 => CLOSE_SANDBOX_SET_TEXT,
                SandboxKind::StrandsBox => CLOSE_BOX_SET_TEXT,
                _ => close_description(&sandboxed),
            };
            assert_eq!(
                close_description(&Agent {
                    has_set: true,
                    working_copies: copies.clone(),
                    ..sandboxed.clone()
                }),
                expected,
                "{kind:?}, {count} copies"
            );
        }
    }
}

#[test]
fn only_undelivered_work_is_answered_by_a_discard() {
    let api = |code: &str| {
        LinkError::Client(ClientError::Api {
            status: 409,
            code: code.into(),
            message: "m".into(),
        })
    };
    assert!(is_undelivered_work(&api("undelivered_work")));
    for other in ["agent_closed", "turn_in_progress", "container_unavailable"] {
        assert!(!is_undelivered_work(&api(other)), "{other}");
    }
    assert!(!is_undelivered_work(&LinkError::NotConnected));
    assert_eq!(
        discard_title(Some("Mercury")),
        "Discard the work of Mercury?"
    );
    assert_eq!(discard_title(None), "Discard the work of Unnamed agent?");
    assert_eq!(
        discard_title(Some("  ")),
        "Discard the work of Unnamed agent?"
    );
}
