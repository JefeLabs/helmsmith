//! Words more than one part of the app says: the connection's sentences, a
//! repository's short name, what a failed command or add says, how a plugin's
//! text is cut for display, a repository host's line, the Open Secrets
//! button's label, and the mark before the engine line.

use std::path::Path;

use helmsmith_client::ClientError;
use helmsmith_protocol::hosts::{RepoHost, RepoHostState};
use helmsmith_protocol::text;
use unicode_segmentation::UnicodeSegmentation as _;

use super::link_types::LinkError;

/// A button that copies what it stands beside to the clipboard.
pub const COPY_LABEL: &str = "Copy";

/// The banner's hint when the link stopped because no daemon is installed
/// on the other machine, or the one there cannot be used (W4).
pub const NOT_INSTALLED_HINT: &str =
    "Upgrade… on this runtime's row, on the Workspaces page, puts \
                                      this app's daemon there, after asking.";
/// The banner's hint when the link stopped because the daemon on the other
/// machine is older than this app's (W4).
pub const OLDER_HINT: &str =
    "Upgrade… on this runtime's row, on the Workspaces page, replaces it, after asking.";

/// What the banner and the status bar say when a daemon of another version
/// runs: the link keeps retrying, but only quitting that daemon helps.
pub fn version_mismatch_text(running: &str, expected: &str) -> String {
    format!(
        "A different Helmsmith daemon version is running ({running}; this app needs \
         {expected}). Quit it to continue."
    )
}

/// The banner's button that restarts the local daemon.
pub const RESTART_LABEL_NOW: &str = "Restart";
/// The banner's button that leaves the daemon as it is, for now.
pub const NOT_NOW_LABEL: &str = "Not now";
/// The banner's button that tries a failed restart again.
pub const RETRY_LABEL: &str = "Retry";
/// After Not now: an older build's daemon.
pub const OLDER_DAEMON_BANNER: &str = "This Workspace's daemon is from an older Helmsmith.";
/// After Not now: a daemon of the same version with another schema.
pub const OTHER_BUILD_BANNER: &str = "This Workspace's daemon is another build of Helmsmith.";
/// A newer build's daemon runs: it is never stopped.
pub const NEWER_DAEMON_BANNER: &str =
    "A newer Helmsmith is running this Workspace. Update this app to connect.";
/// A restart left a daemon of another build.
pub const STILL_MISMATCHED_BANNER: &str = "Helmsmith restarted this Workspace's daemon, but it is still another build. Restart it again, or reinstall Helmsmith.";
/// The older daemon did not stop.
pub const RESTART_FAILED_BANNER: &str = "Couldn't restart Helmsmith's background service";

/// The question asked before the local daemon is restarted: agents working
/// first, then other work, then a daemon that does not say, then another
/// build with nothing working.
pub fn restart_question(
    running_agents: usize,
    busy: Option<usize>,
    _order: helmsmith_client::BuildOrder,
) -> String {
    match (running_agents, busy) {
        (1, _) => "Restart the daemon? 1 agent is working in it.".to_owned(),
        (n, _) if n > 1 => format!("Restart the daemon? {n} agents are working in it."),
        (_, Some(b)) if b > 0 => "Restart the daemon? It is still finishing work.".to_owned(),
        (_, None) => "Restart the daemon? It may still be finishing work.".to_owned(),
        _ => "Restart the daemon? It is another build of Helmsmith.".to_owned(),
    }
}

/// A repository's short name: the last component of its path, or the whole
/// path when it has none (such as `/`).
pub fn repo_title(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// What a failed command says when the daemon cannot be reached.
pub const NOT_CONNECTED_TEXT: &str = "Not connected to the daemon";
/// What a failed command says when the daemon link has stopped.
pub const LINK_STOPPED_TEXT: &str = "The daemon link has stopped";
/// What a blank agent name reads as in labels and questions.
pub const UNNAMED_AGENT_TEXT: &str = "Unnamed agent";
/// What the New agent button says when there is no repository.
pub const NEED_REPO_TEXT: &str = "Add a source repository first";

/// What a failed command says when the request never got an answer (the
/// connection failed or broke). The error itself is not shown: it is
/// transport detail.
pub const DAEMON_UNREACHABLE_TEXT: &str = "Could not reach the daemon";

/// What a failed upload says when a local file to send could not be opened
/// (nothing was sent).
pub const FILE_UNREADABLE_TEXT: &str = "A file to upload could not be opened";

/// A failed add, or a failed switch of a repository's source control, as
/// one line under the path field or in the repository's row.
///
/// A daemon answer with a known code reads as our own sentence (the daemon's
/// messages carry its internal `git: ` / `store: ` prefixes, see
/// [`repo_code_text`]). Any other answer shows the daemon's message without
/// that prefix, first letter capitalized, on one line. A connection or
/// transport failure reads as a generic line. Nothing here prints a request
/// (so never a token).
pub fn repo_error_text(error: &LinkError) -> String {
    match error {
        LinkError::NotConnected => NOT_CONNECTED_TEXT.to_owned(),
        LinkError::Stopped => "The daemon link has stopped".to_owned(),
        LinkError::Client(ClientError::Api { code, message, .. }) => match repo_code_text(code) {
            Some(text) => text.to_owned(),
            None => daemon_message_text(message),
        },
        LinkError::Client(
            ClientError::Timeout
            | ClientError::Connect(_)
            | ClientError::Transport(_)
            | ClientError::Decode { .. }
            | ClientError::ResponseTooLarge { .. }
            | ClientError::WebSocket(_)
            | ClientError::EventsHandshakeTooLarge
            | ClientError::InvalidPathSegment,
        ) => DAEMON_UNREACHABLE_TEXT.to_owned(),
        LinkError::Client(ClientError::File { .. }) => FILE_UNREADABLE_TEXT.to_owned(),
    }
}

/// Our sentence for a daemon error code an add, a switch of source control
/// or a choice of the meta repository can answer with. The codes and the
/// messages they replace are the daemon's (its repository routes and
/// service, and the kernel's git and store); the daemon's own sentence is
/// never shown for these:
///
/// | code | daemon message, or what it answers |
/// |---|---|
/// | `path_not_found` | `git: no directory at <path>` |
/// | `not_a_git_repo` | `git: not a git repository` |
/// | `bare_repo` | `git: bare repositories are not supported` |
/// | `no_default_branch` | `git: could not determine the default branch` |
/// | `repo_exists` | `store: a repo with this path already exists` |
/// | `folder_busy` | another agent of the plain folder is in a turn |
/// | `repo_in_use` | the repository is in use by an agent that is not closed or an intent that is not resolved |
/// | `repo_overlaps` | a plain folder would contain or lie in another repository's, or the daemon's home |
/// | `repo_has_feedback_intents` | a Feedback intent of it is not Resolved |
/// | `needs_source_control` | the repository is a plain folder |
/// | `git_not_installed` | git cannot run |
/// | `git_identity_missing` | a new repository's first commit has no author |
/// | `folder_not_empty` | a new repository's folder holds something |
/// | `not_repo_root` | the folder is a subfolder of a git repository |
/// | `sandbox_folder_refused` | an agent in a sandbox works in a folder that holds the repository's git folder (the daemon's own sentence, which says what to close, is shown as it is) |
fn repo_code_text(code: &str) -> Option<&'static str> {
    Some(match code {
        "path_not_found" => "No directory at that path.",
        "not_a_git_repo" => "That directory is not a git repository.",
        "bare_repo" => "Bare repositories are not supported.",
        "no_default_branch" => "Could not determine the repository's default branch.",
        "repo_exists" => "That repository is already added.",
        "folder_busy" => FOLDER_BUSY_TEXT,
        "repo_in_use" => "Close the agents and resolve the intents that use this repository first.",
        "repo_overlaps" => {
            "That folder overlaps another repository of this runtime, or Helmsmith's own folder."
        }
        "repo_has_feedback_intents" => "Resolve this repository's feedback intents first.",
        "needs_source_control" => "That needs a repository with source control.",
        "git_not_installed" => "git is not installed.",
        "git_identity_missing" => {
            "git has no name and email to commit with. Set them, then try again."
        }
        "folder_not_empty" => {
            "A new repository needs a folder that is empty or does not exist yet."
        }
        "not_repo_root" => {
            "That folder is inside a git repository. Add the repository's own folder."
        }
        _ => return None,
    })
}

/// What a message refused with `folder_busy` says: one agent works in a plain
/// folder at a time.
pub const FOLDER_BUSY_TEXT: &str = "Another agent is working in this folder.";

/// What an add without its own sentence says when the daemon's message is
/// blank (or only a prefix).
pub const REPO_ADD_FAILED_TEXT: &str = "The daemon could not add the repository.";

/// The daemon's message for display: one line, without the daemon's
/// internal `git: ` or `store: ` prefix, first letter capitalized.
fn daemon_message_text(message: &str) -> String {
    let message = one_line(message);
    let message = ["git:", "store:"]
        .iter()
        .find_map(|prefix| message.strip_prefix(prefix))
        .map_or(message.as_str(), str::trim_start);
    if message.is_empty() {
        REPO_ADD_FAILED_TEXT.to_owned()
    } else {
        capitalized(message)
    }
}

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The most characters of a tool's label or a plugin's name shown: the
/// daemon's own limit on a manifest's labels.
pub const MAX_SHOWN_LABEL_CHARS: usize = 128;
/// The most characters of a plugin's message or a resource's last error
/// shown.
pub const MAX_SHOWN_MESSAGE_CHARS: usize = 1024;

/// `text` as the app shows what a plugin says: the plugin contract's
/// [`line`](helmsmith_protocol::text::line), with each
/// [`hidden`](helmsmith_protocol::text::hidden) character a space, the spaces
/// of each run made one, trimmed, and cut to `max` characters, the last of
/// them an ellipsis when cut. It reads no further into `text` than it keeps.
pub fn shown_text(text: &str, max: usize) -> String {
    text::line(text, max)
}

/// `Also given to git for <hosts>.` (joined with `, `), or `None` for none.
#[must_use]
pub fn git_hosts_line(hosts: &[String]) -> Option<String> {
    let shown: Vec<String> = hosts
        .iter()
        .map(|host| shown_text(host, MAX_SHOWN_LABEL_CHARS))
        .filter(|host| !host.is_empty())
        .collect();
    (!shown.is_empty()).then(|| format!("Also given to git for {}.", shown.join(", ")))
}

/// How many characters of a daemon's message a line shows.
const MESSAGE_CHARS: usize = 300;
/// What a failed command says when the daemon's answer has no sentence to
/// show.
const COULD_NOT_TEXT: &str = "The daemon could not do that.";

/// What a failed intent command says, as one line: our sentence for a known
/// code, else the daemon's message (cleaned onto one line as an intent's
/// start error is, first letter capitalized, at most 300 characters, "…" when
/// cut). An answer that
/// was not the daemon's JSON (`http_<status>`: a proxy's page, a plain-text
/// rejection) shows none of its body.
pub fn intent_error_text(error: &LinkError) -> String {
    match error {
        LinkError::Client(ClientError::Api { code, .. }) => match intent_code_text(code) {
            Some(text) => text.to_owned(),
            None => daemon_text(error),
        },
        _ => daemon_text(error),
    }
}

/// The daemon's message of `error` by [`intent_error_text`]'s rules, or our
/// sentence for a failure that has none.
pub fn daemon_text(error: &LinkError) -> String {
    match error {
        LinkError::NotConnected => NOT_CONNECTED_TEXT.to_owned(),
        LinkError::Stopped => "The daemon link has stopped".to_owned(),
        LinkError::Client(
            ClientError::Timeout
            | ClientError::Connect(_)
            | ClientError::Transport(_)
            | ClientError::Decode { .. }
            | ClientError::ResponseTooLarge { .. }
            | ClientError::WebSocket(_)
            | ClientError::EventsHandshakeTooLarge
            | ClientError::InvalidPathSegment,
        ) => DAEMON_UNREACHABLE_TEXT.to_owned(),
        LinkError::Client(ClientError::File { .. }) => FILE_UNREADABLE_TEXT.to_owned(),
        LinkError::Client(ClientError::Api { code, message, .. }) => {
            let line = text::line(message, MAX_SHOWN_MESSAGE_CHARS);
            if code.starts_with("http_") || line.is_empty() {
                return COULD_NOT_TEXT.to_owned();
            }
            let mut kept: String = line.chars().take(MESSAGE_CHARS).collect();
            if kept.len() < line.len() {
                kept.push('…');
            }
            capitalized(&kept)
        }
    }
}

/// Our sentence for a daemon error code an intent command can answer with.
fn intent_code_text(code: &str) -> Option<&'static str> {
    Some(match code {
        "polishing" => "The intent is still being polished.",
        "invalid_state" => "The intent changed, so this is no longer possible.",
        "already_answered" => "That question is already answered.",
        "dependency_cycle" => "Those intents would depend on each other.",
        "dependency_cross_repo" => "A dependency must be in the same repository.",
        "intent_not_found" => "That intent no longer exists.",
        "repo_not_found" => "That repository no longer exists.",
        "folder_busy" => FOLDER_BUSY_TEXT,
        _ => return None,
    })
}

/// The first grapheme of `name` (after leading blanks), uppercased: "Mercury"
/// and "mars" both give "M", an emoji stays whole. A blank name gives "?".
pub fn agent_initial(name: &str) -> String {
    name.trim_start()
        .graphemes(true)
        .next()
        .map_or_else(|| "?".to_owned(), str::to_uppercase)
}

/// `<plugin name> · <identity>` when ready; else the identity, when there is one, then ` · `
/// and the message; the daemon's words through `shown_text`. Empty when the daemon said
/// nothing to show.
#[must_use]
pub fn repo_host_line(host: &RepoHost) -> String {
    let shown =
        |text: &str| Some(shown_text(text, MAX_SHOWN_MESSAGE_CHARS)).filter(|s| !s.is_empty());
    let identity = host.identity.as_deref().and_then(shown);
    let message = host.message.as_deref().and_then(shown);
    if host.state == RepoHostState::Ready {
        let name = host.plugin_name.as_deref().and_then(shown);
        if let (Some(name), Some(identity)) = (name, &identity) {
            return format!("{name} · {identity}");
        }
    }
    match (identity, message) {
        (Some(identity), Some(message)) => format!("{identity} · {message}"),
        (Some(text), None) | (None, Some(text)) => text,
        (None, None) => String::new(),
    }
}

/// The button beside a refusal for the agent's environment, and under a
/// tool whose plugin waits for a secret, that opens this section.
pub const OPEN_SECRETS_LABEL: &str = "Open Settings, Secrets";

/// The mark before the engine line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineMark {
    /// The engine runs.
    Ready,
    /// It cannot be used; the line says why.
    Warning,
    /// Nothing is known of it.
    Unknown,
}

/// What a list, a table or a form's choices say while they are read.
pub const LOADING_TEXT: &str = "Loading…";
/// The button that reads again what failed to read.
pub const TRY_AGAIN_LABEL: &str = "Try again";
