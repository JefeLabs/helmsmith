//! What the repositories' own work (a registration, a clone, a pull request)
//! fails or is refused with. The agents service takes each into its own
//! error, which reads and answers as before.

use std::borrow::Cow;

use axum::http::StatusCode;

use crate::{CloneRefusal, HostRefusal};
use helmsmith_isolation_service::routes::container_image::status_of;
use helmsmith_isolation_service::sandbox::SandboxRefusal;
use helmsmith_kernel::git::GitError;
use helmsmith_kernel::http::ApiError;
use helmsmith_kernel::store::StoreError;

#[derive(Debug, thiserror::Error)]
pub enum RepositoryError {
    #[error("repo not found")]
    RepoNotFound,
    #[error("agent not found")]
    AgentNotFound,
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
    /// An agent's pull request is refused: the sentence of the design, logged by its code
    /// only since it may name a repository or a plugin's words.
    #[error("{}", .0.sentence)]
    Host(HostRefusal),
    /// A clone is refused: the sentence of the design, logged by its code only
    /// since it may name a host or a repository.
    #[error("{}", .0.sentence)]
    Clone(CloneRefusal),
    /// A folder is refused for an agent in a sandbox: the sentence of the
    /// design, logged by its code only since it may name a file.
    #[error("{}", .0.sentence)]
    Sandbox(SandboxRefusal),
}

impl RepositoryError {
    /// The code the daemon answers this error with, which a log line may
    /// give: the agents service's code for its variant of the same name.
    #[must_use]
    pub fn code(&self) -> &'static str {
        self.status_and_code().1
    }

    /// The HTTP status and the code the daemon answers this error with: the
    /// agents service's for its variant of the same name.
    fn status_and_code(&self) -> (StatusCode, &'static str) {
        use StatusCode as S;
        match self {
            Self::RepoNotFound => (S::NOT_FOUND, "repo_not_found"),
            Self::AgentNotFound => (S::NOT_FOUND, "agent_not_found"),
            Self::RepoInUse => (S::CONFLICT, "repo_in_use"),
            Self::RepoOverlaps => (S::CONFLICT, "repo_overlaps"),
            Self::FeedbackIntentsOpen => (S::CONFLICT, "repo_has_feedback_intents"),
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
            Self::Host(r) => (r.code.status(), r.code.code()),
            Self::Clone(r) => (r.code.status(), r.code.code()),
            Self::Sandbox(r) => (status_of(r.code.status()), r.code.code()),
        }
    }

    /// The error as the daemon's log gives it: a refusal by its code only,
    /// a git error as `git failed: ` and its code (git's words can quote a
    /// branch or a folder), and every other its message.
    fn logged(&self) -> Cow<'_, str> {
        match self {
            Self::Host(r) => Cow::Owned(format!("refused: {}", r.code.code())),
            Self::Clone(r) => Cow::Owned(format!("refused: {}", r.code.code())),
            Self::Sandbox(r) => Cow::Owned(format!("refused: {}", r.code.code())),
            Self::Git(_) => Cow::Owned(format!("git failed: {}", self.code())),
            Self::RepoNotFound
            | Self::AgentNotFound
            | Self::RepoInUse
            | Self::RepoOverlaps
            | Self::FeedbackIntentsOpen
            | Self::Store(_) => Cow::Owned(self.to_string()),
        }
    }
}

/// A repository's error answered as the agents service's variant of the
/// same name is: its status, its code and its message, and a 5xx logged as
/// `request failed: ` and what [`RepositoryError::logged`] gives.
impl From<RepositoryError> for ApiError {
    fn from(e: RepositoryError) -> Self {
        let (status, code) = e.status_and_code();
        if status.is_server_error() {
            tracing::error!("request failed: {}", e.logged());
        }
        Self::new(status, code, e.to_string())
    }
}
