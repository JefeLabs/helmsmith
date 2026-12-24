use helmsmith_protocol::agent::{
    ContainerRefusal, EFFORT_UNSUPPORTED, INVALID_MODEL, MODE_UNAVAILABLE, MODE_UNSUPPORTED,
};
use helmsmith_protocol::cli::{in_cli_sentence, CLI_UNAVAILABLE, CLOSE_IN_CLI};
use helmsmith_protocol::program::HoldReason;

use super::*;
use crate::agent_files::FilesRefusal;
use crate::working_copies::SetRefusal;
use helmsmith_kernel::http::{status_of, ApiError};
use helmsmith_limits_service::program_hold::hold_sentence;
use helmsmith_programs_service::NotAdmitted;
use helmsmith_repositories_service::{CloneRefusal, HostRefusal, RepositoryError};
use helmsmith_secrets_service::PUSH_CREDENTIAL_COULD_NOT;
use helmsmith_terminals_service::TerminalError;

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("repo not found")]
    RepoNotFound,
    #[error("agent not found")]
    AgentNotFound,
    #[error("agent is closed")]
    AgentClosed,
    #[error("a turn is already in progress for this agent")]
    TurnInProgress,
    /// The agent's work is being delivered (a push is running): answered as
    /// [`Self::TurnInProgress`] is (409 `turn_in_progress`, the app reads
    /// the code) with a sentence that is true of a delivery.
    #[error("This agent's work is being delivered.")]
    DeliveryInProgress,
    /// A sandbox is being cleared up after the agent's last turn: answered
    /// as [`Self::TurnInProgress`] is (409 `turn_in_progress`) with a
    /// sentence that is true of the clearing up. A message or a close is
    /// tried again in a moment.
    #[error(
        "This agent's sandbox is being cleared up after its last turn; try again in a moment."
    )]
    SandboxCleaning,
    #[error("this repository has no source control")]
    NeedsSourceControl,
    /// A turn of another agent that works in the same plain folder is in
    /// flight: one agent works in a folder at a time.
    #[error("Another agent is working in this folder.")]
    FolderBusy,
    /// A message sent once under an id its caller chose
    /// ([`AgentService::send_message_once`]), whose id another agent's
    /// message has (a message's id is the table's one key).
    #[error("That message id belongs to another agent.")]
    MessageIdTaken,
    /// Source control cannot be switched while the repository is in use: an
    /// agent of it is not closed, an agent that is not closed works in a
    /// copy of it, or an intent that is not resolved names it among its
    /// other repositories.
    #[error(
        "this repository is in use by an agent that is not closed or an intent that is not resolved"
    )]
    RepoInUse,
    /// A plain folder would contain, or lie inside, another repository's
    /// folder or the daemon's home.
    #[error("the folder overlaps another repository of this daemon, or the daemon's home")]
    RepoOverlaps,
    /// Source control cannot be turned off while an intent Feedback made for
    /// the repository is not Resolved: it starts from a branch.
    #[error("this repository has feedback intents that are not resolved")]
    FeedbackIntentsOpen,
    #[error("git: {0}")]
    Git(#[from] GitError),
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// A branch to start from is not a name a local branch can have.
    #[error("that is not a valid branch name")]
    InvalidBranch,
    /// The repository has no local branch of the name to start from.
    #[error("the repository has no local branch of that name")]
    BranchNotFound,
    /// The branch to start from is in a partial clone that lacks some of
    /// its files, and they are not fetched for it.
    #[error(
        "some of the branch's files are not in the repository (a partial clone), and nothing is downloaded for a start"
    )]
    BranchNotFetched,
    /// The git in use could run a hook on the files of the branch to start
    /// from, or could not be asked whether it would.
    #[error(
        "the daemon could not make sure that no git hook would run on that branch's files, so nothing was checked out"
    )]
    CheckoutNotSafe,
    /// A variable of the agent environment does not resolve: the message is
    /// not kept. The source's sentence, unchanged: it names the variables of
    /// `[agent_env]`, keys of `secrets.toml`, so it is never logged
    /// ([`ServiceError::logged`]).
    #[error("{0}")]
    AgentEnvUnresolved(String),
    /// The agent's program cannot run on this runtime: nothing is kept (a
    /// message), nothing is made (New agent). The program's own sentence,
    /// unchanged: it can name the file a flag gave, so it is never logged
    /// ([`ServiceError::logged`]).
    #[error("{0}")]
    ProgramUnavailable(String),
    /// The agent's program is held on this runtime: the message is not kept.
    /// The hold's sentence, unchanged: it holds the program's name and the
    /// hold's kind only, and a refusal is logged by its class
    /// ([`ServiceError::logged`]), never by a sentence.
    #[error("{0}")]
    ProgramHeld(String),
    /// A container agent is refused: the sentence of the design, logged by
    /// its code only ([`ServiceError::logged`]) since it may name a
    /// variable, an image or a file.
    #[error("{}", .0.sentence)]
    Container(ContainerRefusal),
    /// An agent's pull request is refused: the sentence of the design, logged by its code
    /// only ([`ServiceError::logged`]) since it may name a repository or a plugin's words.
    #[error("{}", .0.sentence)]
    Host(HostRefusal),
    /// A clone is refused: the sentence of the design, logged by its code only
    /// ([`ServiceError::logged`]) since it may name a host or a repository.
    #[error("{}", .0.sentence)]
    Clone(CloneRefusal),
    /// A set of working copies is refused: the sentence of the design,
    /// logged by its code only ([`ServiceError::logged`]) since it names a
    /// repository's folder, a branch or a place under the daemon's home.
    #[error("{}", .0.sentence)]
    Set(SetRefusal),
    /// `[container_git]`'s token does not resolve: nothing is made, nothing
    /// pushed. Its sentence is the resolver's (it can name a command), so it
    /// is never logged: its class is [`PUSH_CREDENTIAL_COULD_NOT`]. The code
    /// is `agent_env_unresolved`, as a variable's.
    #[error("{0}")]
    PushCredentialUnresolved(String),
    /// A new agent asked for a `folder` on a repository with source control
    /// (HTTP 400). A fixed sentence, logged as it is.
    #[error("{INVALID_ISOLATION}")]
    InvalidIsolation,
    /// A sandbox is refused: the sentence of the design, logged by its code
    /// only ([`ServiceError::logged`]) since it may name a file.
    #[error("{}", .0.sentence)]
    Sandbox(SandboxRefusal),
    /// The agent's folder is not read: a fixed sentence, logged by its code only
    /// ([`ServiceError::logged`]), as the request's path is the person's own.
    #[error("{0}")]
    AgentFiles(FilesRefusal),
    /// A terminal is refused: a fixed sentence, logged by its code only
    /// ([`ServiceError::logged`]).
    #[error("{0}")]
    Terminal(#[from] TerminalRefusal),
    /// An intent's References could not be copied into its unit while its
    /// set was made (HTTP 409): nothing was saved, and what the start made
    /// was taken back. A fixed sentence, logged by its code and the I/O
    /// error's kind only.
    #[error("The references could not be copied into the agent's folder, so the agent was not made. The next start tries again.")]
    ReferencesNotCopied(std::io::ErrorKind),
    /// A message's mode is not one its agent's program offers (HTTP 400):
    /// nothing is kept. A fixed sentence, logged by its code only
    /// ([`ServiceError::logged`]).
    #[error("{MODE_UNSUPPORTED}")]
    ModeUnsupported,
    /// Ask or Plan for an agent in a Strands Box (HTTP 409): nothing is kept.
    /// A fixed sentence, logged by its code only ([`ServiceError::logged`]).
    #[error("{MODE_UNAVAILABLE}")]
    ModeUnavailable,
    /// An agent's own model that is not a model name (HTTP 400): nothing is
    /// kept. A fixed sentence, logged by its code only
    /// ([`ServiceError::logged`]).
    #[error("{INVALID_MODEL}")]
    InvalidModel,
    /// A thinking level for an agent whose program lists none (HTTP 400):
    /// nothing is kept. A fixed sentence, logged by its code only
    /// ([`ServiceError::logged`]).
    #[error("{EFFORT_UNSUPPORTED}")]
    EffortUnsupported,
    /// The agent is in CLI mode: a message, a merge ask, a flow step's or an operation's
    /// send, and a change of its program's sign-in folder are refused as for a turn in
    /// flight (409 `turn_in_progress`), with a sentence that names the agent. Logged by
    /// its fixed text.
    #[error("{}", in_cli_sentence(name))]
    InCli { name: String },
    /// A close while the agent is in CLI mode (409 `turn_in_progress`): CLI's end comes
    /// first, and brings its work into the chat. Logged by its fixed text.
    #[error("{CLOSE_IN_CLI}")]
    CloseInCli,
    /// CLI does not open (409 `cli_unavailable`), with a sentence that says why. Logged by
    /// its code only: the sentence may be a hold's or a sign-in's.
    #[error("{0}")]
    CliUnavailable(String),
}

/// Why an agent has no terminal, or not the one asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TerminalRefusal {
    #[error("an agent in a container or a sandbox has no terminal")]
    Unavailable,
    /// The flows engine closes such an agent, and refuses to publish a commit
    /// made outside its run.
    #[error("a flow run's step agent has no terminal")]
    FlowStep,
    #[error("this daemon runs no terminals")]
    NoService,
    #[error("{0}")]
    Service(#[from] TerminalError),
}

impl TerminalRefusal {
    fn status_and_code(self) -> (StatusCode, &'static str) {
        use StatusCode as S;
        match self {
            Self::Unavailable => (S::CONFLICT, "terminal_unavailable"),
            Self::FlowStep => (S::CONFLICT, "terminal_flow_step"),
            Self::NoService => (S::SERVICE_UNAVAILABLE, "terminals_unavailable"),
            Self::Service(e) => {
                let status = match e {
                    TerminalError::NotFound => S::NOT_FOUND,
                    TerminalError::InvalidSize => S::BAD_REQUEST,
                    TerminalError::AgentLimit
                    | TerminalError::Limit
                    | TerminalError::FolderGone
                    | TerminalError::InputFull
                    | TerminalError::TakenOver
                    | TerminalError::SidekickUnavailable
                    | TerminalError::SidekickInFolder
                    | TerminalError::FolderInCli => S::CONFLICT,
                    TerminalError::NotStarted(_) => S::INTERNAL_SERVER_ERROR,
                    TerminalError::Stopping => S::SERVICE_UNAVAILABLE,
                };
                (status, e.code())
            }
        }
    }
}

/// What the log says of a refusal for a program that is not usable: never
/// its sentence.
pub const PROGRAM_UNAVAILABLE_CLASS: &str = "the program cannot run here";

/// What the log says of a refusal for a program that is held: never its
/// sentence (which holds the program's name and the hold's kind only).
pub const PROGRAM_HELD_CLASS: &str = "the program is held";

/// The sentence a message or a polish pass is refused with when the hold
/// does not let it through: `Held`'s own. A probe's start in flight
/// (`ProbeBusy`) is for a start only and cannot meet a message or a pass; the
/// arm keeps the match total with the sentence of a hold whose reason is not
/// known.
pub fn refusal_sentence(program: AgentProgram, refused: NotAdmitted) -> String {
    match refused {
        NotAdmitted::Held { sentence, .. } => sentence,
        NotAdmitted::ProbeBusy => hold_sentence(program, HoldReason::Unrecognised, false),
    }
}

impl ServiceError {
    /// The error as the daemon's log gives it: its message, but for
    /// `AgentEnvUnresolved` only its class, `the agent's environment could
    /// not be put together`, which names no variable; and for a git error
    /// `git failed: ` and its code, since git's words quote a branch or a
    /// folder named after an intent's slug, which a model's title made; and
    /// for a mode's, a model's or a thinking level's refusal `refused: ` and
    /// its code.
    pub fn logged(&self) -> Cow<'_, str> {
        match self {
            Self::AgentEnvUnresolved(_) => Cow::Borrowed(AGENT_ENV_CLASS),
            Self::ProgramUnavailable(_) => Cow::Borrowed(PROGRAM_UNAVAILABLE_CLASS),
            Self::ProgramHeld(_) => Cow::Borrowed(PROGRAM_HELD_CLASS),
            Self::Container(r) => Cow::Owned(format!("refused: {}", r.code.code())),
            Self::Sandbox(r) => Cow::Owned(format!("refused: {}", r.code.code())),
            Self::Host(r) => Cow::Owned(format!("refused: {}", r.code.code())),
            Self::Clone(r) => Cow::Owned(format!("refused: {}", r.code.code())),
            Self::Set(r) => Cow::Owned(format!("refused: {}", r.code.code())),
            Self::AgentFiles(r) => Cow::Owned(format!("refused: {}", r.code())),
            Self::Terminal(r) => Cow::Owned(format!("refused: {}", r.status_and_code().1)),
            Self::ReferencesNotCopied(kind) => {
                Cow::Owned(format!("refused: references_not_copied ({kind:?})"))
            }
            Self::ModeUnsupported
            | Self::ModeUnavailable
            | Self::InvalidModel
            | Self::EffortUnsupported => {
                Cow::Owned(format!("refused: {}", self.status_and_code().1))
            }
            Self::PushCredentialUnresolved(_) => Cow::Borrowed(PUSH_CREDENTIAL_COULD_NOT),
            Self::InCli { .. } => Cow::Borrowed("the agent is in CLI mode"),
            Self::CloseInCli => Cow::Borrowed("a close was refused: the agent is in CLI mode"),
            Self::CliUnavailable(_) => Cow::Borrowed("refused: cli_unavailable"),
            Self::Git(_) => Cow::Owned(format!("git failed: {}", self.status_and_code().1)),
            // Every other variant by name, so that a new one is logged only
            // once someone decides how: these are fixed texts, and the
            // store's error.
            Self::RepoNotFound
            | Self::AgentNotFound
            | Self::AgentClosed
            | Self::TurnInProgress
            | Self::DeliveryInProgress
            | Self::SandboxCleaning
            | Self::NeedsSourceControl
            | Self::FolderBusy
            | Self::MessageIdTaken
            | Self::RepoInUse
            | Self::RepoOverlaps
            | Self::FeedbackIntentsOpen
            | Self::InvalidBranch
            | Self::BranchNotFound
            | Self::BranchNotFetched
            | Self::CheckoutNotSafe
            | Self::InvalidIsolation
            | Self::Store(_) => Cow::Owned(self.to_string()),
        }
    }

    /// The HTTP status and the stable code this error is answered with.
    pub fn status_and_code(&self) -> (StatusCode, &'static str) {
        use StatusCode as S;
        match self {
            Self::RepoNotFound => (S::NOT_FOUND, "repo_not_found"),
            Self::AgentNotFound => (S::NOT_FOUND, "agent_not_found"),
            Self::AgentClosed => (S::CONFLICT, "agent_closed"),
            Self::TurnInProgress
            | Self::DeliveryInProgress
            | Self::SandboxCleaning
            | Self::InCli { .. }
            | Self::CloseInCli => (S::CONFLICT, "turn_in_progress"),
            Self::CliUnavailable(_) => (S::CONFLICT, CLI_UNAVAILABLE),
            Self::NeedsSourceControl => (S::CONFLICT, "needs_source_control"),
            Self::FolderBusy => (S::CONFLICT, "folder_busy"),
            Self::MessageIdTaken => (S::CONFLICT, "message_id_taken"),
            Self::RepoInUse => (S::CONFLICT, "repo_in_use"),
            Self::RepoOverlaps => (S::CONFLICT, "repo_overlaps"),
            Self::FeedbackIntentsOpen => (S::CONFLICT, "repo_has_feedback_intents"),
            Self::AgentEnvUnresolved(_) | Self::PushCredentialUnresolved(_) => {
                (S::CONFLICT, "agent_env_unresolved")
            }
            Self::ProgramUnavailable(_) => (S::CONFLICT, "program_unavailable"),
            Self::ProgramHeld(_) => (S::CONFLICT, "program_held"),
            Self::Container(r) => (status_of(r.code.status()), r.code.code()),
            Self::Sandbox(r) => (status_of(r.code.status()), r.code.code()),
            Self::Host(r) => (r.code.status(), r.code.code()),
            Self::Clone(r) => (r.code.status(), r.code.code()),
            Self::Set(r) => (r.code.status(), r.code.code()),
            Self::AgentFiles(r) => {
                let status = match r {
                    FilesRefusal::InvalidPath => S::BAD_REQUEST,
                    FilesRefusal::Unavailable | FilesRefusal::ConditionalSettings => S::CONFLICT,
                    FilesRefusal::TimedOut => S::GATEWAY_TIMEOUT,
                };
                (status, r.code())
            }
            Self::Terminal(r) => r.status_and_code(),
            Self::ReferencesNotCopied(_) => (S::CONFLICT, "references_not_copied"),
            Self::Git(GitError::NotInstalled) => (S::BAD_REQUEST, "git_not_installed"),
            Self::Git(GitError::IdentityMissing) => (S::BAD_REQUEST, "git_identity_missing"),
            Self::Git(GitError::FolderNotEmpty(_)) => (S::CONFLICT, "folder_not_empty"),
            Self::Git(GitError::NotRepoRoot) => (S::BAD_REQUEST, "not_repo_root"),
            Self::Git(GitError::PathNotFound(_)) => (S::BAD_REQUEST, "path_not_found"),
            Self::Git(GitError::NotAGitRepo) => (S::BAD_REQUEST, "not_a_git_repo"),
            Self::Git(GitError::BareRepo) => (S::BAD_REQUEST, "bare_repo"),
            Self::Git(GitError::NoDefaultBranch) => (S::BAD_REQUEST, "no_default_branch"),
            Self::Git(GitError::BranchExists(_)) => (S::CONFLICT, "branch_exists"),
            Self::Git(GitError::WorktreeExists(_)) => (S::CONFLICT, "worktree_exists"),
            Self::Git(_) => (S::INTERNAL_SERVER_ERROR, "git_error"),
            Self::Store(StoreError::DuplicateRepoPath) => (S::CONFLICT, "repo_exists"),
            Self::Store(_) => (S::INTERNAL_SERVER_ERROR, "store_error"),
            Self::InvalidBranch => (S::BAD_REQUEST, "invalid_branch"),
            Self::BranchNotFound => (S::CONFLICT, "branch_not_found"),
            Self::BranchNotFetched => (S::CONFLICT, "branch_not_fetched"),
            Self::CheckoutNotSafe => (S::CONFLICT, "checkout_not_safe"),
            Self::InvalidIsolation => (S::BAD_REQUEST, "invalid_isolation"),
            Self::ModeUnsupported => (S::BAD_REQUEST, "mode_unsupported"),
            Self::ModeUnavailable => (S::CONFLICT, "mode_unavailable"),
            Self::InvalidModel => (S::BAD_REQUEST, "invalid_model"),
            Self::EffortUnsupported => (S::BAD_REQUEST, "effort_unsupported"),
        }
    }
}

/// A repository's error as the variant of the same name: the same text, status
/// and code.
impl From<RepositoryError> for ServiceError {
    fn from(e: RepositoryError) -> Self {
        match e {
            RepositoryError::RepoNotFound => Self::RepoNotFound,
            RepositoryError::AgentNotFound => Self::AgentNotFound,
            RepositoryError::RepoInUse => Self::RepoInUse,
            RepositoryError::RepoOverlaps => Self::RepoOverlaps,
            RepositoryError::FeedbackIntentsOpen => Self::FeedbackIntentsOpen,
            RepositoryError::Git(e) => Self::Git(e),
            RepositoryError::Store(e) => Self::Store(e),
            RepositoryError::Host(r) => Self::Host(r),
            RepositoryError::Clone(r) => Self::Clone(r),
            RepositoryError::Sandbox(r) => Self::Sandbox(r),
        }
    }
}

impl From<ServiceError> for ApiError {
    fn from(e: ServiceError) -> Self {
        let (status, code) = e.status_and_code();
        if status.is_server_error() {
            tracing::error!("request failed: {}", e.logged());
        }
        Self::new(status, code, e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_repositories_service::{CloneCode, HostCode};

    #[test]
    fn a_repository_error_reads_as_before() {
        let refused = |sentence: &str| SandboxRefusal {
            code: SandboxCode::FolderRefused,
            sentence: sentence.to_owned(),
        };
        use StatusCode as S;
        let cases = [
            (
                RepositoryError::RepoNotFound,
                "repo not found",
                (S::NOT_FOUND, "repo_not_found"),
            ),
            (
                RepositoryError::AgentNotFound,
                "agent not found",
                (S::NOT_FOUND, "agent_not_found"),
            ),
            (
                RepositoryError::RepoInUse,
                "this repository is in use by an agent that is not closed or an intent that is not resolved",
                (S::CONFLICT, "repo_in_use"),
            ),
            (
                RepositoryError::RepoOverlaps,
                "the folder overlaps another repository of this daemon, or the daemon's home",
                (S::CONFLICT, "repo_overlaps"),
            ),
            (
                RepositoryError::FeedbackIntentsOpen,
                "this repository has feedback intents that are not resolved",
                (S::CONFLICT, "repo_has_feedback_intents"),
            ),
            (
                RepositoryError::Git(GitError::NotAGitRepo),
                "git: not a git repository",
                (S::BAD_REQUEST, "not_a_git_repo"),
            ),
            (
                RepositoryError::Store(StoreError::DuplicateRepoPath),
                "store: a repo with this path already exists",
                (S::CONFLICT, "repo_exists"),
            ),
            (
                RepositoryError::Host(HostRefusal::new(HostCode::NoBranch, "No branch.")),
                "No branch.",
                (S::CONFLICT, "no_branch"),
            ),
            (
                RepositoryError::Clone(CloneRefusal::new(
                    CloneCode::CloneInProgress,
                    "A clone is running.",
                )),
                "A clone is running.",
                (S::CONFLICT, "clone_in_progress"),
            ),
            (
                RepositoryError::Sandbox(refused("Choose another folder.")),
                "Choose another folder.",
                (S::CONFLICT, "sandbox_folder_refused"),
            ),
        ];
        for (repository, text, answer) in cases {
            assert_eq!(repository.code(), answer.1, "{text}");
            let error = ServiceError::from(repository);
            assert_eq!(error.to_string(), text);
            assert_eq!(error.status_and_code(), answer, "{text}");
        }
    }

    #[test]
    fn a_pull_request_refusal_is_logged_by_its_code() {
        let refusal = HostRefusal::new(HostCode::NoBranch, "names git.example.com/octo/alpha");
        assert_eq!(ServiceError::Host(refusal).logged(), "refused: no_branch");
    }

    /// The answer `error` is given as (status, code, message) and the
    /// `request failed: ` lines it logs (see [`request_failed_lines`]).
    fn answered(error: impl Into<ApiError>) -> ((StatusCode, String, String), Vec<String>) {
        let (log, capturing) = helmsmith_kernel::test_log::Log::capture();
        let answer: ApiError = error.into();
        drop(capturing);
        let lines = request_failed_lines(&log.lines("request failed: "));
        (
            (answer.status, answer.code.into_owned(), answer.message),
            lines,
        )
    }

    /// Each `request failed: ` line of `lines`, from that text on, so that
    /// the module that logs it does not count. Every one is kept whatever
    /// its level, so what it says is compared; and each must be logged at
    /// `ERROR`, so a line at another level fails here. The level is the
    /// layout's word after the timestamp, so a target or a message that says
    /// `ERROR` does not pass for it.
    fn request_failed_lines(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .filter_map(|line| line.split_once("request failed: "))
            .map(|(before, logged)| {
                assert!(
                    before.split_whitespace().nth(1) == Some("ERROR"),
                    "a `request failed: ` line is logged at another level than ERROR"
                );
                logged.to_owned()
            })
            .collect()
    }

    #[test]
    #[should_panic(expected = "a `request failed: ` line is logged at another level than ERROR")]
    fn a_request_failed_line_at_another_level_fails_the_pins() {
        let warned = "2026-01-01T00:00:00.000000Z  WARN helmsmith_agents_service::error: \
                      request failed: git: no directory at /path/to/a"
            .to_owned();
        request_failed_lines(&[warned]);
    }

    #[test]
    #[should_panic(expected = "a `request failed: ` line is logged at another level than ERROR")]
    fn a_warning_whose_target_or_message_says_error_fails_the_pins() {
        let warned = "2026-01-01T00:00:00.000000Z  WARN helmsmith_agents_service::error: \
                      ERROR request failed: git: no directory at /path/to/a"
            .to_owned();
        request_failed_lines(&[warned]);
    }

    #[test]
    fn an_isolation_error_is_answered_as_the_agents_service_s() {
        use helmsmith_isolation_service::routes::container_image::IsolationError;
        use helmsmith_protocol::agent::ContainerCode;

        let refused = |code| ContainerRefusal::new(code, "names /path/to/a and helmsmith-agent:1");
        let pairs = std::iter::once((IsolationError::AgentNotFound, ServiceError::AgentNotFound))
            .chain(ContainerCode::ALL.into_iter().map(|code| {
                (
                    IsolationError::Container(refused(code)),
                    ServiceError::Container(refused(code)),
                )
            }));
        let mut logged = 0;
        let mut lines = Vec::new();
        for (isolation, service) in pairs {
            let name = format!("{service:?}");
            let service = answered(service);
            logged += service.1.len();
            assert_eq!(answered(isolation), service, "{name}");
            lines.push(answer_line(service));
        }
        // The codes answered 502 are logged: the lines were compared too.
        assert_eq!(logged, 2);
        assert_eq!(lines, ISOLATION_ANSWERS);
    }

    /// What the isolation's routes answer an unknown agent and a refusal of
    /// every container code with, in `ContainerCode::ALL`'s order.
    const ISOLATION_ANSWERS: [&str; 17] = [
        "404 agent_not_found | agent not found",
        "409 container_unavailable | names /path/to/a and helmsmith-agent:1",
        "409 container_image_missing | names /path/to/a and helmsmith-agent:1",
        "409 container_from_branch | names /path/to/a and helmsmith-agent:1",
        "409 container_program_unsupported | names /path/to/a and helmsmith-agent:1",
        "409 container_sign_in_needs_token | names /path/to/a and helmsmith-agent:1",
        "409 container_env_collision | names /path/to/a and helmsmith-agent:1",
        "409 container_work_missing | names /path/to/a and helmsmith-agent:1",
        "502 container_clone_failed | names /path/to/a and helmsmith-agent:1 | logged: refused: container_clone_failed",
        "409 needs_remote | names /path/to/a and helmsmith-agent:1",
        "409 remote_not_https | names /path/to/a and helmsmith-agent:1",
        "409 undelivered_work | names /path/to/a and helmsmith-agent:1",
        "409 needs_container | names /path/to/a and helmsmith-agent:1",
        "409 nothing_to_deliver | names /path/to/a and helmsmith-agent:1",
        "409 delivery_credential_missing | names /path/to/a and helmsmith-agent:1",
        "502 delivery_failed | names /path/to/a and helmsmith-agent:1 | logged: refused: delivery_failed",
        "409 image_building | names /path/to/a and helmsmith-agent:1",
    ];

    /// One repository error of every kind: each fixed one, every git error,
    /// a duplicate path and a store failure, and a refusal of every code.
    fn every_repository_error() -> Vec<RepositoryError> {
        let fixed = [
            RepositoryError::RepoNotFound,
            RepositoryError::AgentNotFound,
            RepositoryError::RepoInUse,
            RepositoryError::RepoOverlaps,
            RepositoryError::FeedbackIntentsOpen,
            RepositoryError::Store(StoreError::DuplicateRepoPath),
            RepositoryError::Store(StoreError::Corrupt("made up".to_owned())),
        ];
        let words = "names git.example.com/octo/alpha and /path/to/a";
        let hosts = HostCode::ALL.map(|code| RepositoryError::Host(HostRefusal::new(code, words)));
        let clones =
            CloneCode::ALL.map(|code| RepositoryError::Clone(CloneRefusal::new(code, words)));
        let sandboxes = SandboxCode::ALL.map(|code| {
            RepositoryError::Sandbox(SandboxRefusal {
                code,
                sentence: words.to_owned(),
            })
        });
        let gits = every_git_error().into_iter().map(RepositoryError::Git);
        fixed
            .into_iter()
            .chain(hosts)
            .chain(clones)
            .chain(sandboxes)
            .chain(gits)
            .collect()
    }

    /// An answer as one line: its status, its code, its message and each
    /// `request failed: ` line logged.
    type Answered = ((StatusCode, String, String), Vec<String>);
    fn answer_line(((status, code, message), logged): Answered) -> String {
        let mut line = format!("{} {code} | {message}", status.as_u16());
        for logged in logged {
            line.push_str(" | logged: ");
            line.push_str(&logged);
        }
        line
    }

    /// What the repositories' routes answer each of
    /// [`every_repository_error`] with, in that order.
    const REPOSITORY_ANSWERS: [&str; 52] = [
        "404 repo_not_found | repo not found",
        "404 agent_not_found | agent not found",
        "409 repo_in_use | this repository is in use by an agent that is not closed or an intent that is not resolved",
        "409 repo_overlaps | the folder overlaps another repository of this daemon, or the daemon's home",
        "409 repo_has_feedback_intents | this repository has feedback intents that are not resolved",
        "409 repo_exists | store: a repo with this path already exists",
        "500 store_error | store: corrupt stored value: made up | logged: store: corrupt stored value: made up",
        "409 no_branch | names git.example.com/octo/alpha and /path/to/a",
        "409 idea_pull_request | names git.example.com/octo/alpha and /path/to/a",
        "409 not_delivered | names git.example.com/octo/alpha and /path/to/a",
        "409 no_remote | names git.example.com/octo/alpha and /path/to/a",
        "409 remote_unreadable | names git.example.com/octo/alpha and /path/to/a",
        "409 no_host_plugin | names git.example.com/octo/alpha and /path/to/a",
        "409 host_plugin_off | names git.example.com/octo/alpha and /path/to/a",
        "409 host_unavailable | names git.example.com/octo/alpha and /path/to/a",
        "409 host_opens_no_pull_requests | names git.example.com/octo/alpha and /path/to/a",
        "409 host_signed_out | names git.example.com/octo/alpha and /path/to/a",
        "409 repository_not_listed | names git.example.com/octo/alpha and /path/to/a",
        "409 pull_request_waiting | names git.example.com/octo/alpha and /path/to/a",
        "400 invalid_pull_request | names git.example.com/octo/alpha and /path/to/a",
        "400 clone_not_https | names git.example.com/octo/alpha and /path/to/a",
        "400 invalid_clone_source | names git.example.com/octo/alpha and /path/to/a",
        "409 clone_in_progress | names git.example.com/octo/alpha and /path/to/a",
        "409 clone_hooks_would_run | names git.example.com/octo/alpha and /path/to/a",
        "502 clone_refused | names git.example.com/octo/alpha and /path/to/a | logged: refused: clone_refused",
        "502 clone_failed | names git.example.com/octo/alpha and /path/to/a | logged: refused: clone_failed",
        "409 sandbox_unavailable | names git.example.com/octo/alpha and /path/to/a",
        "400 sandbox_not_for_container | names git.example.com/octo/alpha and /path/to/a",
        "409 sandbox_program_unsupported | names git.example.com/octo/alpha and /path/to/a",
        "409 sandbox_program_unusable | names git.example.com/octo/alpha and /path/to/a",
        "409 sandbox_sign_in_needs_variable | names git.example.com/octo/alpha and /path/to/a",
        "409 sandbox_folder_refused | names git.example.com/octo/alpha and /path/to/a",
        "502 sandbox_setup_failed | names git.example.com/octo/alpha and /path/to/a | logged: refused: sandbox_setup_failed",
        "400 path_not_found | git: no directory at /path/to/a",
        "400 not_a_git_repo | git: not a git repository",
        "400 bare_repo | git: bare repositories are not supported",
        "400 no_default_branch | git: could not determine the default branch",
        "409 branch_exists | git: branch already exists: intent/a",
        "500 git_error | git: no local branch of that name | logged: git failed: git_error",
        "409 worktree_exists | git: the worktree folder /path/to/a is already in use",
        "500 git_error | git: git command failed: made up | logged: git failed: git_error",
        "500 git_error | git: git failed (exit status 1) | logged: git failed: git_error",
        "500 git_error | git: a name passed to git must not start with - | logged: git failed: git_error",
        "500 git_error | git: git did not finish in time | logged: git failed: git_error",
        "400 git_not_installed | git: not installed (the git program could not be started)",
        "400 git_identity_missing | git: no name and email to commit with: set user.name and user.email",
        "409 folder_not_empty | git: a new repository needs an empty folder, and /path/to/a is not one",
        "400 not_repo_root | git: the folder is inside a git repository, not its root",
        "500 git_error | git: made up | logged: git failed: git_error",
        "500 git_error | git: the commit's files are not all in the repository, and none may be fetched | logged: git failed: git_error",
        "500 git_error | git: git could run a hook on the files of the checkout | logged: git failed: git_error",
        "500 git_error | git: the repository's git settings include other settings by condition | logged: git failed: git_error",
    ];

    #[test]
    fn a_repository_error_is_answered_as_before() {
        // As the routes answer it, and as the agents service still does.
        let routes: Vec<String> = every_repository_error()
            .into_iter()
            .map(|error| answer_line(answered(error)))
            .collect();
        let service: Vec<String> = every_repository_error()
            .into_iter()
            .map(|error| answer_line(answered(ServiceError::from(error))))
            .collect();
        assert_eq!(routes, REPOSITORY_ANSWERS);
        assert_eq!(service, REPOSITORY_ANSWERS);
    }

    /// How many variants `GitError` has; [`git_ordinal`] numbers them.
    const GIT_ERRORS: usize = 19;

    /// A number of its own for each `GitError` variant. The match has no
    /// wildcard, so a new variant does not build until it is numbered here,
    /// [`GIT_ERRORS`] is raised, and [`every_git_error`] makes one.
    fn git_ordinal(error: &GitError) -> usize {
        match error {
            GitError::PathNotFound(_) => 0,
            GitError::NotAGitRepo => 1,
            GitError::BareRepo => 2,
            GitError::NoDefaultBranch => 3,
            GitError::BranchExists(_) => 4,
            GitError::BranchMissing => 5,
            GitError::WorktreeExists(_) => 6,
            GitError::Command { .. } => 7,
            GitError::Failed { .. } => 8,
            GitError::UnsafeArgument => 9,
            GitError::TimedOut => 10,
            GitError::NotInstalled => 11,
            GitError::IdentityMissing => 12,
            GitError::FolderNotEmpty(_) => 13,
            GitError::NotRepoRoot => 14,
            GitError::Io(_) => 15,
            GitError::NotFetched => 16,
            GitError::NotSafe => 17,
            GitError::ConditionalSettings => 18,
        }
    }

    /// One `GitError` of every variant.
    fn every_git_error() -> Vec<GitError> {
        use std::path::PathBuf;
        vec![
            GitError::PathNotFound(PathBuf::from("/path/to/a")),
            GitError::NotAGitRepo,
            GitError::BareRepo,
            GitError::NoDefaultBranch,
            GitError::BranchExists("intent/a".to_owned()),
            GitError::BranchMissing,
            GitError::WorktreeExists(PathBuf::from("/path/to/a")),
            GitError::Command {
                stderr: "made up".to_owned(),
            },
            GitError::Failed { status: Some(1) },
            GitError::UnsafeArgument,
            GitError::TimedOut,
            GitError::NotInstalled,
            GitError::IdentityMissing,
            GitError::FolderNotEmpty(PathBuf::from("/path/to/a")),
            GitError::NotRepoRoot,
            GitError::Io(std::io::Error::other("made up")),
            GitError::NotFetched,
            GitError::NotSafe,
            GitError::ConditionalSettings,
        ]
    }

    #[test]
    fn every_git_error_is_made_once() {
        let mut ordinals: Vec<usize> = every_git_error().iter().map(git_ordinal).collect();
        ordinals.sort_unstable();
        assert_eq!(ordinals, (0..GIT_ERRORS).collect::<Vec<_>>());
    }

    #[test]
    fn a_repository_errors_code_is_the_one_it_is_answered_with() {
        let stores: [fn() -> StoreError; 2] = [
            || StoreError::DuplicateRepoPath,
            || StoreError::Corrupt("made up".to_owned()),
        ];
        let errors = every_git_error()
            .into_iter()
            .map(RepositoryError::Git)
            .chain(stores.iter().map(|store| RepositoryError::Store(store())));
        for error in errors {
            let code = error.code();
            assert_eq!(ServiceError::from(error).status_and_code().1, code);
        }
    }

    #[test]
    fn a_status_number_is_its_status_and_one_that_is_not_a_status_is_500() {
        assert_eq!(status_of(409), StatusCode::CONFLICT);
        assert_eq!(status_of(502), StatusCode::BAD_GATEWAY);
        assert_eq!(status_of(400), StatusCode::BAD_REQUEST);
        for not_a_status in [0, 99, 1000, u16::MAX] {
            assert_eq!(
                status_of(not_a_status),
                StatusCode::INTERNAL_SERVER_ERROR,
                "{not_a_status}"
            );
        }
    }
}
