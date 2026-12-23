//! What the detail says of a routine's runs with work not yet pushed or
//! merged, and how each counted run is opened.

use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::routine::{RoutineWork, WorkRun};

/// A closed run's worktree on this computer is shown in the Finder.
pub const SHOW_WORKTREE_LABEL: &str = "Show worktree";

/// "Its worktree is on {runtime}.".
pub fn elsewhere_text(runtime: &str) -> String {
    format!("Its worktree is on {runtime}.")
}

/// The work line: the waiting sentence (`At least …` when more runs were
/// left past the read), then the unread sentence, or the unread sentence
/// alone; `None` with nothing waiting and nothing unread.
pub fn work_line(work: &RoutineWork) -> Option<String> {
    let waiting = match (work.waiting.len(), work.more) {
        (0, _) => None,
        (1, false) => Some("1 run with work waiting".to_owned()),
        (n, false) => Some(format!("{n} runs with work waiting")),
        (1, true) => Some("At least 1 run with work waiting".to_owned()),
        (n, true) => Some(format!("At least {n} runs with work waiting")),
    };
    let unread = match work.unread.len() {
        0 => None,
        1 => Some("1 run could not be read.".to_owned()),
        n => Some(format!("{n} runs could not be read.")),
    };
    match (waiting, unread) {
        (None, None) => None,
        (Some(waiting), None) => Some(waiting),
        (None, Some(unread)) => Some(unread),
        (Some(waiting), Some(unread)) => Some(format!("{waiting}. {unread}")),
    }
}

/// How a counted run is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkAction {
    /// Its agent is open: its chat.
    OpenChat(AgentId),
    /// Its agent is closed, on this computer: its worktree.
    ShowWorktree(AgentId),
    /// Its agent is closed on another machine: where its worktree is.
    ElsewhereText(String),
}

/// `run`'s action: its chat while its agent is open in the app
/// (`open_agent`), else its worktree on this computer, else where it is.
pub fn work_run_action(
    run: &WorkRun,
    open_agent: bool,
    this_computer: bool,
    runtime: &str,
) -> WorkAction {
    if open_agent {
        WorkAction::OpenChat(run.agent)
    } else if this_computer {
        WorkAction::ShowWorktree(run.agent)
    } else {
        WorkAction::ElsewhereText(elsewhere_text(runtime))
    }
}
