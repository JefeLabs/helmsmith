//! The work line and how a counted run is opened.

use chrono::{DateTime, Utc};
use helmsmith_protocol::ids::{AgentId, IntentId, RoutineRunId};
use helmsmith_protocol::routine::{RoutineWork, WorkRun};
use helmsmith_routines_model::work_vm::{work_line, work_run_action, WorkAction};

fn run() -> WorkRun {
    WorkRun {
        run: RoutineRunId::new(),
        created_at: "2027-01-10T08:50:00Z"
            .parse::<DateTime<Utc>>()
            .unwrap_or_else(|e| panic!("{e}")),
        intent: IntentId::new(),
        agent: AgentId::new(),
        agent_open: false,
    }
}

fn work(waiting: usize, unread: usize, more: bool) -> RoutineWork {
    RoutineWork {
        waiting: (0..waiting).map(|_| run()).collect(),
        unread: (0..unread).map(|_| run()).collect(),
        looked_at: 50,
        more,
    }
}

#[test]
fn the_line_says_runs_with_work_waiting() {
    assert_eq!(work_line(&work(0, 0, false)), None);
    assert_eq!(
        work_line(&work(1, 0, false)).as_deref(),
        Some("1 run with work waiting")
    );
    assert_eq!(
        work_line(&work(3, 0, false)).as_deref(),
        Some("3 runs with work waiting")
    );
    assert_eq!(
        work_line(&work(3, 1, false)).as_deref(),
        Some("3 runs with work waiting. 1 run could not be read.")
    );
    assert_eq!(
        work_line(&work(50, 0, true)).as_deref(),
        Some("At least 50 runs with work waiting")
    );
    assert_eq!(
        work_line(&work(0, 2, false)).as_deref(),
        Some("2 runs could not be read.")
    );
}

#[test]
fn a_counted_run_opens_its_chat_or_its_worktree() {
    let counted = run();
    assert_eq!(
        work_run_action(&counted, true, true, "Laptop"),
        WorkAction::OpenChat(counted.agent)
    );
    assert_eq!(
        work_run_action(&counted, false, true, "Laptop"),
        WorkAction::ShowWorktree(counted.agent)
    );
    assert_eq!(
        work_run_action(&counted, false, false, "build box"),
        WorkAction::ElsewhereText("Its worktree is on build box.".into())
    );
}
