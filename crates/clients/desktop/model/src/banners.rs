//! The connection banner, and the kinds and dots an agent's state is drawn
//! with.

use super::connection::Connection;
use super::link_types::{LinkErrorKind, LinkFailure};
use super::words::{
    restart_question, version_mismatch_text, NOT_INSTALLED_HINT, OLDER_DAEMON_BANNER, OLDER_HINT,
    OTHER_BUILD_BANNER, RESTART_FAILED_BANNER, STILL_MISMATCHED_BANNER,
};
use helmsmith_client::BuildOrder;

/// How the connection banner is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerSeverity {
    /// Connecting or reconnecting: the link keeps trying by itself.
    Warning,
    /// Something the user must act on (another daemon version runs).
    Error,
}

/// The connection banner above the center.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerVm {
    /// The headline, then any detail lines.
    pub text: String,
    pub severity: BannerSeverity,
    /// Under the text, until the next plan's buttons (W4): where the way
    /// out is.
    pub hint: Option<&'static str>,
    /// Its buttons, in order: none but for a restart of the local daemon.
    pub actions: Vec<BannerAction>,
}

/// A button of the connection banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerAction {
    /// Restart the local daemon (one stop, the person's own).
    RestartDaemon,
    /// Leave it for now: the banner keeps Restart alone.
    NotNow,
    /// Try a failed restart again.
    RetryRestart,
}

/// The banner of a restart question: the question with Restart and Not now,
/// or after Not now, the older (or other) build's sentence with Restart
/// alone.
pub fn restart_banner(
    running_agents: usize,
    busy: Option<usize>,
    order: BuildOrder,
    not_now: bool,
) -> BannerVm {
    if not_now {
        let text = match order {
            BuildOrder::Unknown => OTHER_BUILD_BANNER,
            BuildOrder::Older | BuildOrder::Newer => OLDER_DAEMON_BANNER,
        };
        return BannerVm {
            text: text.to_owned(),
            severity: BannerSeverity::Error,
            hint: None,
            actions: vec![BannerAction::RestartDaemon],
        };
    }
    BannerVm {
        text: restart_question(running_agents, busy, order),
        severity: BannerSeverity::Error,
        hint: None,
        actions: vec![BannerAction::RestartDaemon, BannerAction::NotNow],
    }
}

/// A mismatch left after a restart: Restart again.
pub fn still_mismatched_banner() -> BannerVm {
    BannerVm {
        text: STILL_MISMATCHED_BANNER.to_owned(),
        severity: BannerSeverity::Error,
        hint: None,
        actions: vec![BannerAction::RestartDaemon],
    }
}

/// A stop that failed: its cause under the headline, and Retry.
pub fn restart_failed_banner(cause: &str) -> BannerVm {
    let cause = cause.trim();
    let text = if cause.is_empty() {
        RESTART_FAILED_BANNER.to_owned()
    } else {
        format!("{RESTART_FAILED_BANNER}\n{cause}")
    };
    BannerVm {
        text,
        severity: BannerSeverity::Error,
        hint: None,
        actions: vec![BannerAction::RetryRestart],
    }
}

/// The connection banner of the link to the runtime named `runtime` (its
/// name in a sentence at the link's start), or `None` when connected.
///
/// A version mismatch reads as its own error sentence
/// ([`version_mismatch_text`]), not as a reconnect, and a failure the link
/// does not retry ([`LinkFailure::Stopped`]) as its own sentence, an error
/// whose first line is the headline. Otherwise the first line
/// says what the link is doing, naming the daemon on the runtime; a
/// non-blank failure (the link's last connect error) follows, trimmed, on a
/// second line, as a warning.
///
/// A link stopped because the daemon on the other machine is not installed
/// or cannot be used ([`LinkErrorKind::NotInstalled`]), or is older
/// ([`LinkErrorKind::Older`]), also has a hint ([`BannerVm::hint`]): where
/// the way out is. No other banner has one.
pub fn connection_banner(
    runtime: &str,
    connection: &Connection,
    failure: Option<&LinkFailure>,
) -> Option<BannerVm> {
    let headline = match connection {
        Connection::Connected => return None,
        Connection::Connecting => format!("Connecting to the daemon on {runtime}…"),
        Connection::Reconnecting => format!("Reconnecting to the daemon on {runtime}…"),
    };
    if let Some(LinkFailure::VersionMismatch { running, expected }) = failure {
        return Some(BannerVm {
            text: version_mismatch_text(running, expected),
            severity: BannerSeverity::Error,
            hint: None,
            actions: Vec::new(),
        });
    }
    if let Some(LinkFailure::RestartAsked {
        running_agents,
        busy,
        order,
    }) = failure
    {
        return Some(restart_banner(*running_agents, *busy, *order, false));
    }
    if let Some(LinkFailure::Stopped { message, kind }) = failure {
        match kind {
            LinkErrorKind::StillMismatched => return Some(still_mismatched_banner()),
            LinkErrorKind::RestartFailed => {
                let cause = message
                    .strip_prefix(RESTART_FAILED_BANNER)
                    .map_or(message.as_str(), |rest| rest.trim_start_matches(':'));
                return Some(restart_failed_banner(cause));
            }
            _ => {}
        }
        return Some(BannerVm {
            text: message.clone(),
            severity: BannerSeverity::Error,
            hint: match kind {
                LinkErrorKind::NotInstalled => Some(NOT_INSTALLED_HINT),
                LinkErrorKind::Older => Some(OLDER_HINT),
                _ => None,
            },
            actions: Vec::new(),
        });
    }
    let error = failure.map(LinkFailure::message);
    let text = match error.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        Some(error) => format!("{headline}\n{error}"),
        None => headline,
    };
    Some(BannerVm {
        text,
        severity: BannerSeverity::Warning,
        hint: None,
        actions: Vec::new(),
    })
}

/// What the agents pane shows of an agent's activity. Each kind has one label
/// and one status token, so a state never reads as an agent color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateKind {
    Idle,
    Working,
    Quiet,
    Done,
    /// The process died; the next message resumes the session.
    Dead,
}

/// The pane's kind for a daemon state. The chat-only daemon never sets
/// `Blocked`, `Waiting` or `Stopped` (they arrive with Plan 2's queue); until
/// they get kinds of their own they read as idle. `Done` is the agent that
/// waits for the person's next message.
pub fn state_kind(state: helmsmith_protocol::agent::AgentState) -> StateKind {
    use helmsmith_protocol::agent::AgentState;
    match state {
        AgentState::Idle | AgentState::Blocked | AgentState::Waiting | AgentState::Stopped => {
            StateKind::Idle
        }
        AgentState::Working => StateKind::Working,
        AgentState::Quiet => StateKind::Quiet,
        AgentState::Done => StateKind::Done,
        AgentState::Dead => StateKind::Dead,
    }
}

/// How a state's status dot is drawn. The fill is a second cue next to the
/// color, so no state is told apart by color alone: green, yellow and red
/// differ only in hue, which not everyone sees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DotStyle {
    /// The theme token the dot (or its ring) paints with.
    pub token: &'static str,
    /// How much of the dot is painted.
    pub fill: DotFill,
    /// Drawn at reduced opacity.
    pub dimmed: bool,
}

/// How much of a status dot's outline is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DotFill {
    /// All of it.
    Solid,
    /// The outline with a hole at half its size, about the box's centre.
    Ring,
    /// Solid below the box's centre, the ring above it.
    Half,
    /// Solid, but for an unpainted band [`SPLIT_BAND`] of the box tall
    /// across the middle of the outline's height.
    Split,
}

impl DotFill {
    /// Its text, as in a dot's id: "solid", "ring", "half" or "split".
    pub fn as_str(self) -> &'static str {
        match self {
            DotFill::Solid => "solid",
            DotFill::Ring => "ring",
            DotFill::Half => "half",
            DotFill::Split => "split",
        }
    }
}

/// Split's unpainted band, as a share of the dot's box.
pub const SPLIT_BAND: f32 = 0.25;
