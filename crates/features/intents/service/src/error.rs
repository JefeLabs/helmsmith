use super::*;
use helmsmith_agents_service::read_named_repo;
use helmsmith_kernel::http::ApiError;
use helmsmith_protocol::intent::MAX_MORE_REPOS;

#[derive(Debug, thiserror::Error)]
pub enum IntentError {
    #[error("intent not found")]
    NotFound,
    #[error("repo not found")]
    RepoNotFound,
    #[error("agent not found")]
    AgentNotFound,
    /// Wrong state, or (`phase` set) a draft in the wrong phase.
    #[error("intent is {}, expected {expected}", state_text(.actual, .phase))]
    InvalidState {
        expected: &'static str,
        actual: IntentState,
        phase: Option<Phase>,
    },
    #[error("intent is being polished")]
    Polishing,
    /// The question was answered or skipped before (HTTP 409).
    #[error("question already answered")]
    AlreadyAnswered,
    #[error("{0}")]
    Invalid(String),
    /// A model of the agent defaults is not a model name (HTTP 400).
    #[error("{INVALID_MODEL}")]
    InvalidModel,
    /// The default isolation of the agent defaults is `folder` (HTTP 400).
    #[error("{INVALID_ISOLATION}")]
    InvalidIsolation,
    /// The container settings of the agent defaults are not valid (HTTP 400).
    #[error("{INVALID_ISOLATION_SETTINGS}")]
    InvalidIsolationSettings,
    /// The sandbox settings of the agent defaults break a rule (HTTP 400);
    /// the sentence names the rule, never what was typed. It is logged as
    /// that sentence: the rule is a constant that holds nothing typed.
    #[error("{INVALID_SANDBOX_SETTINGS}: {0}.")]
    InvalidSandboxSettings(&'static str),
    /// The repositories an intent names beside its own are not all
    /// repositories of this runtime with source control other than its own,
    /// each named once, at most [`MAX_MORE_REPOS`] (HTTP 400). The sentence
    /// names none of them.
    #[error(
        "The other repositories of an intent must be repositories of this runtime with source control, other than its own, each named once, at most {MAX_MORE_REPOS}."
    )]
    InvalidRepositories,
    #[error("dependency would create a cycle")]
    DependencyCycle,
    #[error("dependency is in a different repository")]
    DependencyCrossRepo,
    /// The intent has a feedback origin: the files it was made from are on
    /// a branch of its repository, so it cannot move to another one (HTTP
    /// 409).
    #[error("This intent's evidence is in its repository, so the repository cannot be changed.")]
    EvidenceInRepo,
    /// The intent has a fixed dependency, which must stay in its repository
    /// (HTTP 409).
    #[error(
        "This intent depends on another intent in its repository, so the repository cannot be changed."
    )]
    FixedDependency,
    /// The agent's worktree could not be made from the intent's base branch
    /// (HTTP 409); what git said is not kept.
    #[error("The intent's base branch could not be checked out.")]
    BaseBranchFailed,
    /// The intent names a branch to start from, or files on one, and its
    /// repository has no source control (HTTP 409).
    #[error("This intent needs a repository with source control.")]
    NeedsSourceControl,
    /// The intent's program cannot run on this runtime (HTTP 409); the
    /// message is the program's sentence for a start. Nothing is made.
    #[error("{0}")]
    ProgramUnavailable(String),
    /// The intent's program is held on this runtime (HTTP 409); the message
    /// is the hold's sentence. Nothing is made.
    #[error("{0}")]
    ProgramHeld(String),
    /// A flow's start, on an intent whose accepted dependencies are not all
    /// resolved (HTTP 409).
    #[error(
        "This intent depends on intents that are not resolved yet. Start its flow once they are."
    )]
    DependenciesUnresolved,
    /// A flow's start, on an intent one of whose repositories, named, has
    /// no source control (HTTP 409).
    #[error("A flow runs on repositories with source control. {0} has none.")]
    FlowNeedsSourceControl(String),
    /// A flow's start, while the runtime's agents run in a sandbox, named
    /// (HTTP 409): a flow's steps run as worktree agents, without one.
    #[error("Flow steps run as worktree agents for now, without a sandbox. This runtime's agents run in {0}. Change the default, or send this intent without a flow.")]
    FlowIsolation(&'static str),
    /// A flow's start, on an intent whose result is a document (a design or
    /// a plan), which one agent writes (HTTP 409).
    #[error("A design or a plan is written by one agent: send it without a flow.")]
    FlowDocumentKind,
    /// The start of an intent whose result is a document, where it could not
    /// be filed: on a repository with no source control, or where the
    /// runtime's agents run in a container or a sandbox (HTTP 409). Nothing
    /// is made, and no other place is tried.
    #[error("This intent's result is a document, which is kept only from a worktree on this computer with no sandbox. Choose a repository with source control, or run this runtime's agents with no sandbox.")]
    DocumentPlace,
    /// A resolve of an intent whose flow run is live (HTTP 409): the
    /// sentence the run's guard gives.
    #[error("{0}")]
    FlowRunning(String),
    /// A person's change of an intent a flow made (HTTP 409): its flow is
    /// changed instead. `flow` is the id of the flow of its run, `None` when
    /// that run's row could not be read.
    #[error("{}", made_by_flow(.flow.as_deref()))]
    MadeByFlow { flow: Option<String> },
    /// A person's start or change of an intent a routine's run made (HTTP 409): the
    /// routine starts it. Resolving it is not refused.
    #[error("This intent was made by a routine and is started by it.")]
    MadeByRoutine,
    #[error(transparent)]
    Service(ServiceError),
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A detached intent operation panicked or was cancelled.
    #[error("internal error")]
    Panicked,
}

/// [`IntentError::MadeByFlow`]'s sentence: with the flow's id when it is
/// known.
fn made_by_flow(flow: Option<&str>) -> String {
    match flow {
        Some(id) => format!("Made by the flow {id}. Change the flow, not this intent."),
        None => "This intent was made by a flow. Change the flow, not this intent.".to_owned(),
    }
}

impl From<ServiceError> for IntentError {
    fn from(e: ServiceError) -> Self {
        match e {
            ServiceError::RepoNotFound => IntentError::RepoNotFound,
            ServiceError::AgentNotFound => IntentError::AgentNotFound,
            ServiceError::Store(s) => IntentError::Store(s),
            other => IntentError::Service(other),
        }
    }
}

impl IntentError {
    /// Stable machine code for the API.
    pub fn code(&self) -> &'static str {
        match self {
            IntentError::NotFound => "intent_not_found",
            IntentError::RepoNotFound => "repo_not_found",
            IntentError::AgentNotFound => "agent_not_found",
            IntentError::InvalidState { .. } => "invalid_state",
            IntentError::Polishing => "polishing",
            IntentError::AlreadyAnswered => "already_answered",
            IntentError::Invalid(_) => "invalid",
            IntentError::InvalidModel => "invalid_model",
            IntentError::InvalidIsolation => "invalid_isolation",
            IntentError::InvalidIsolationSettings => "invalid_isolation_settings",
            IntentError::InvalidSandboxSettings(_) => "invalid_sandbox_settings",
            IntentError::InvalidRepositories => "invalid_repositories",
            IntentError::DependencyCycle => "dependency_cycle",
            IntentError::DependencyCrossRepo => "dependency_cross_repo",
            IntentError::EvidenceInRepo => "evidence_in_repo",
            IntentError::FixedDependency => "fixed_dependency",
            IntentError::BaseBranchFailed => "base_branch_failed",
            IntentError::NeedsSourceControl => "needs_source_control",
            IntentError::ProgramUnavailable(_) => "program_unavailable",
            IntentError::ProgramHeld(_) => "program_held",
            IntentError::DependenciesUnresolved => "dependencies_unresolved",
            IntentError::FlowNeedsSourceControl(_) => "needs_source_control",
            IntentError::FlowIsolation(_) => "flow_isolation",
            IntentError::FlowDocumentKind => "flow_document_kind",
            IntentError::DocumentPlace => "document_place",
            IntentError::FlowRunning(_) => "flow_running",
            IntentError::MadeByFlow { .. } => "made_by_flow",
            IntentError::MadeByRoutine => "made_by_routine",
            IntentError::Service(_) => "service_error",
            IntentError::Store(_) => "store_error",
            IntentError::Panicked => "internal",
        }
    }

    /// The error as the daemon's log gives it: its message, but for a
    /// wrapped agent-service error what [`ServiceError::logged`] gives (the
    /// class only of an agent environment that did not resolve, whose
    /// sentence names variables of `secrets.toml`).
    pub fn logged(&self) -> Cow<'_, str> {
        match self {
            IntentError::Service(inner) => inner.logged(),
            // Its sentence can name a file a flag gave: the class only.
            IntentError::ProgramUnavailable(_) => Cow::Borrowed(PROGRAM_UNAVAILABLE_CLASS),
            // Its sentence holds the program's name and the hold's kind
            // only; the log says the class, as for every refusal.
            IntentError::ProgramHeld(_) => Cow::Borrowed(PROGRAM_HELD_CLASS),
            IntentError::Panicked => Cow::Borrowed("service task failed"),
            // Its code: nothing the request named.
            IntentError::InvalidRepositories => Cow::Borrowed(self.code()),
            // Every other variant by name, so that a new one is logged only
            // once someone decides how.
            IntentError::NotFound
            | IntentError::RepoNotFound
            | IntentError::AgentNotFound
            | IntentError::InvalidState { .. }
            | IntentError::Polishing
            | IntentError::AlreadyAnswered
            | IntentError::Invalid(_)
            | IntentError::InvalidModel
            | IntentError::InvalidIsolation
            | IntentError::InvalidIsolationSettings
            | IntentError::InvalidSandboxSettings(_)
            | IntentError::DependencyCycle
            | IntentError::DependencyCrossRepo
            | IntentError::EvidenceInRepo
            | IntentError::FixedDependency
            | IntentError::BaseBranchFailed
            | IntentError::NeedsSourceControl
            | IntentError::DependenciesUnresolved
            | IntentError::FlowIsolation(_)
            | IntentError::FlowDocumentKind
            | IntentError::FlowRunning(_)
            | IntentError::MadeByFlow { .. }
            | IntentError::MadeByRoutine
            | IntentError::Store(_) => Cow::Owned(self.to_string()),
            // By its code, as the start's refusals for a place are.
            IntentError::DocumentPlace => Cow::Borrowed(self.code()),
            // Its sentence names a repository's folder: the code only.
            IntentError::FlowNeedsSourceControl(_) => Cow::Borrowed(self.code()),
        }
    }

    /// The HTTP status and the code this error is answered with, wherever it
    /// is answered: a wrapped agent-service error keeps that error's own.
    pub fn status_and_code(&self) -> (StatusCode, &'static str) {
        use StatusCode as S;
        let status = match self {
            IntentError::Service(inner) => return inner.status_and_code(),
            IntentError::NotFound | IntentError::RepoNotFound | IntentError::AgentNotFound => {
                S::NOT_FOUND
            }
            IntentError::InvalidState { .. }
            | IntentError::Polishing
            | IntentError::AlreadyAnswered
            | IntentError::DependencyCycle
            | IntentError::DependencyCrossRepo
            | IntentError::EvidenceInRepo
            | IntentError::FixedDependency
            | IntentError::BaseBranchFailed
            | IntentError::NeedsSourceControl
            | IntentError::ProgramUnavailable(_)
            | IntentError::ProgramHeld(_)
            | IntentError::DependenciesUnresolved
            | IntentError::FlowNeedsSourceControl(_)
            | IntentError::FlowIsolation(_)
            | IntentError::FlowDocumentKind
            | IntentError::DocumentPlace
            | IntentError::FlowRunning(_)
            | IntentError::MadeByFlow { .. }
            | IntentError::MadeByRoutine => S::CONFLICT,
            IntentError::Invalid(_)
            | IntentError::InvalidModel
            | IntentError::InvalidIsolation
            | IntentError::InvalidIsolationSettings
            | IntentError::InvalidSandboxSettings(_)
            | IntentError::InvalidRepositories => S::BAD_REQUEST,
            IntentError::Store(_) | IntentError::Panicked => S::INTERNAL_SERVER_ERROR,
        };
        (status, self.code())
    }
}

impl From<IntentError> for ApiError {
    fn from(e: IntentError) -> Self {
        let (status, code) = e.status_and_code();
        if status.is_server_error() {
            tracing::error!("request failed: {}", e.logged());
        }
        Self::new(status, code, e.to_string())
    }
}

/// `ids`, the repositories an intent works in beside `primary`, when each is
/// a repository of this runtime with source control other than `primary`,
/// each is named once and there are at most [`MAX_MORE_REPOS`]; else
/// [`IntentError::InvalidRepositories`].
pub(super) async fn checked_more_repos(
    store: &Store,
    primary: RepoId,
    ids: &[RepoId],
) -> Result<Vec<RepoId>, IntentError> {
    let mut named = HashSet::with_capacity(ids.len());
    if ids.len() > MAX_MORE_REPOS || ids.iter().any(|id| *id == primary || !named.insert(*id)) {
        return Err(IntentError::InvalidRepositories);
    }
    for id in ids {
        let usable = named_repo(store, *id)
            .await?
            .is_some_and(|repo| !repo.is_plain());
        if !usable {
            return Err(IntentError::InvalidRepositories);
        }
    }
    Ok(ids.to_vec())
}

/// The repository `id` an intent names, or `None` when this runtime has none. A row that
/// cannot be read is logged by its id and class and answered with a fixed sentence
/// ([`read_named_repo`]).
///
/// # Errors
///
/// [`StoreError::Corrupt`] with that sentence, or the store's own error.
pub(crate) async fn named_repo(store: &Store, id: RepoId) -> Result<Option<Repo>, StoreError> {
    read_named_repo(store, id, false).await
}
