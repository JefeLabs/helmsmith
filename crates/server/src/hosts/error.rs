//! What the repositories' own work (a registration, a clone, a pull request)
//! fails or is refused with. The agents service takes each into its own
//! error, which reads and answers as before.

use crate::git::GitError;
use crate::hosts::{CloneRefusal, HostRefusal};
use crate::sandbox::SandboxRefusal;
use crate::store::StoreError;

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
        match self {
            Self::RepoNotFound => "repo_not_found",
            Self::AgentNotFound => "agent_not_found",
            Self::RepoInUse => "repo_in_use",
            Self::RepoOverlaps => "repo_overlaps",
            Self::FeedbackIntentsOpen => "repo_has_feedback_intents",
            Self::Git(GitError::NotInstalled) => "git_not_installed",
            Self::Git(GitError::IdentityMissing) => "git_identity_missing",
            Self::Git(GitError::FolderNotEmpty(_)) => "folder_not_empty",
            Self::Git(GitError::NotRepoRoot) => "not_repo_root",
            Self::Git(GitError::PathNotFound(_)) => "path_not_found",
            Self::Git(GitError::NotAGitRepo) => "not_a_git_repo",
            Self::Git(GitError::BareRepo) => "bare_repo",
            Self::Git(GitError::NoDefaultBranch) => "no_default_branch",
            Self::Git(GitError::BranchExists(_)) => "branch_exists",
            Self::Git(GitError::WorktreeExists(_)) => "worktree_exists",
            Self::Git(_) => "git_error",
            Self::Store(StoreError::DuplicateRepoPath) => "repo_exists",
            Self::Store(_) => "store_error",
            Self::Host(r) => r.code.code(),
            Self::Clone(r) => r.code.code(),
            Self::Sandbox(r) => r.code.code(),
        }
    }
}
