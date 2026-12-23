//! What the link's failures are, as the app's model and its log see them.

use helmsmith_client::ClientError;

/// The most characters of a daemon's error code a log line holds.
const MAX_LOGGED_CODE_CHARS: usize = 64;

/// Why a command did not run or failed.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("not connected to the daemon")]
    NotConnected,
    #[error("the daemon link has stopped")]
    Stopped,
    #[error(transparent)]
    Client(#[from] ClientError),
}

impl LinkError {
    /// The failure as the app's log gives it: "not connected", "the link has
    /// stopped", or [`logged_client_error`]'s line. Never a daemon's message
    /// or a request's address: its `Display` holds both.
    pub fn logged(&self) -> String {
        match self {
            LinkError::NotConnected => "not connected".to_owned(),
            LinkError::Stopped => "the link has stopped".to_owned(),
            LinkError::Client(error) => logged_client_error(error),
        }
    }
}

/// A client's failure as the app's log gives it: "daemon answered STATUS
/// CODE" (the code cleaned, at most 64 characters) for an answer; "the
/// request timed out", "the connection could not be made" or "the request
/// failed" for a transport failure; "the event stream failed"; "a file could
/// not be opened". Never the daemon's message, which can name a variable or
/// a reference, nor the request's address, which can hold a variable's name.
pub fn logged_client_error(error: &ClientError) -> String {
    match error {
        ClientError::Api { status, code, .. } => format!(
            "daemon answered {status} {}",
            helmsmith_protocol::text::line(code, MAX_LOGGED_CODE_CHARS)
        ),
        ClientError::Timeout => "the request timed out".to_owned(),
        ClientError::Connect(_) => "the connection could not be made".to_owned(),
        ClientError::Transport(_)
        | ClientError::Decode { .. }
        | ClientError::ResponseTooLarge { .. }
        | ClientError::InvalidPathSegment => "the request failed".to_owned(),
        ClientError::WebSocket(_) | ClientError::EventsHandshakeTooLarge => {
            "the event stream failed".to_owned()
        }
        ClientError::File { .. } => "a file could not be opened".to_owned(),
    }
}

/// What kind of failure `last_error` describes, so the UI can react (for
/// example offer a restart on a version mismatch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkErrorKind {
    /// A daemon of another version is running; it was left alone.
    VersionMismatch,
    /// The daemon could not be started.
    StartFailed,
    /// The daemon did not answer, or answered with an error.
    Unreachable,
    Other,
    /// No daemon on the other machine, or one this app cannot use there.
    NotInstalled,
    /// The daemon on the other machine is older than this app's.
    Older,
    /// The daemon on the other machine is newer than this app's.
    Newer,
    /// This app restarted its local daemon, and it is still another build:
    /// the banner offers Restart.
    StillMismatched,
    /// This app could not stop its older local daemon: the banner offers
    /// Retry.
    RestartFailed,
}

/// The link's last connect error, as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkFailure {
    /// A daemon of another version runs; it was left alone. A local daemon
    /// is restarted, or asked about, instead ([`LinkFailure::RestartAsked`]):
    /// this is a daemon on another machine, or one whose build could not be
    /// told. `running` is its version, `expected` the one this app needs. For a daemon of the same version that speaks another wire
    /// protocol, both also name the protocol (see
    /// [`LinkFailure::protocol_mismatch`]).
    VersionMismatch { running: String, expected: String },
    /// Any other failure: its text and kind.
    Other {
        message: String,
        kind: LinkErrorKind,
    },
    /// A failure the link does not retry: it waits until the Workspace is
    /// opened again. Its text is the whole sentence, its first line the
    /// headline.
    Stopped {
        message: String,
        kind: LinkErrorKind,
    },
    /// An older (or other) build's local daemon runs and may be working:
    /// the person is asked before it is restarted. The link waits for the
    /// answer.
    RestartAsked {
        running_agents: usize,
        busy: Option<usize>,
        order: helmsmith_client::BuildOrder,
    },
}

impl LinkFailure {
    /// A daemon of this app's `version` runs, but speaks wire protocol
    /// `running` where this app needs `expected`. To the user it is a daemon
    /// of another version: both are named with their protocol.
    pub fn protocol_mismatch(version: &str, running: u32, expected: u32) -> Self {
        LinkFailure::VersionMismatch {
            running: format!("{version}, protocol {running}"),
            expected: format!("{version}, protocol {expected}"),
        }
    }

    /// The failure as one line of text (also what `DaemonLink::last_error`
    /// returns).
    pub fn message(&self) -> String {
        match self {
            LinkFailure::VersionMismatch { running, expected } => {
                format!("helmsmithd {running} is running, but {expected} is expected")
            }
            LinkFailure::RestartAsked {
                running_agents,
                busy,
                order,
            } => crate::words::restart_question(*running_agents, *busy, *order),
            LinkFailure::Other { message, .. } | LinkFailure::Stopped { message, .. } => {
                message.clone()
            }
        }
    }

    pub fn kind(&self) -> LinkErrorKind {
        match self {
            LinkFailure::VersionMismatch { .. } | LinkFailure::RestartAsked { .. } => {
                LinkErrorKind::VersionMismatch
            }
            LinkFailure::Other { kind, .. } | LinkFailure::Stopped { kind, .. } => *kind,
        }
    }
}

/// How a list of skill packs sent to a runtime that is not shown ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SideOutcome {
    /// The daemon took it.
    Sent,
    /// No daemon runs there; none was started.
    NotRunning,
    /// No answer, an `ssh` failure, or the bound.
    NotReached,
    /// A daemon of another version or protocol, or one without skill packs.
    Older,
    /// The daemon refused the list, with its sentence (at most 200 characters).
    Refused(String),
}

impl SideOutcome {
    /// A fixed word for the log: never the daemon's sentence.
    pub fn name(&self) -> &'static str {
        match self {
            SideOutcome::Sent => "sent",
            SideOutcome::NotRunning => "not running",
            SideOutcome::NotReached => "not reached",
            SideOutcome::Older => "older",
            SideOutcome::Refused(_) => "refused",
        }
    }
}
