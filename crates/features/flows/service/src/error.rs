//! Every refusal and failure of the flows' service, each with its code, its
//! status and its sentence. No sentence holds anything git or the system
//! printed, nor a path.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use helmsmith_kernel::git::exit_status_text;
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::feedback::FeedbackFailure;
use helmsmith_protocol::flow::{FlowErrorBody, FlowProblem};

/// The id rule's sentence.
pub const ID_SENTENCE: &str = "A flow's id is lowercase letters, digits and hyphens, at most 63.";
/// Why a `flows/<id>` that is a link to another branch is left alone.
pub const LINK_SENTENCE: &str =
    "This branch is a link to another branch, so Helmsmith leaves it alone.";
/// Why a branch named `flows` blocks every flow's branch.
pub const NAMED_FLOWS_SENTENCE: &str =
    "A branch named flows exists in META, so no branch can be made under flows/.";

/// Which `branch_blocked` sentence: a branch named `flows`, one below
/// `flows/<id>/`, or a symbolic `flows/<id>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchBlock {
    NamedFlows,
    /// A branch below `flows/<id>/`, with the id.
    Below(String),
    Link,
}

impl std::fmt::Display for BranchBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BranchBlock::NamedFlows => f.write_str(NAMED_FLOWS_SENTENCE),
            BranchBlock::Below(id) => write!(
                f,
                "A branch named flows/{id}/… exists in META, so the branch flows/{id} cannot be made."
            ),
            BranchBlock::Link => f.write_str(LINK_SENTENCE),
        }
    }
}

/// Why a flows request was refused or failed. `Display` is the sentence a
/// person reads.
#[derive(Debug, thiserror::Error)]
pub enum FlowsError {
    #[error("{ID_SENTENCE}")]
    InvalidFlowId,
    #[error("{}", .0.message)]
    InvalidFlow(FlowProblem),
    #[error("A flow's file is at most 512 KB.")]
    FlowTooLarge,
    #[error("No flow {0} is kept here.")]
    FlowNotFound(String),
    #[error("This flow changed since it was read.")]
    FlowChanged,
    #[error("git has no user.name and user.email set for this repository")]
    GitIdentityMissing,
    #[error("{0}")]
    BranchBlocked(BranchBlock),
    #[error("flows is a file on META's {0} branch, so no flow can be kept there.")]
    FolderBlocked(String),
    #[error("META's default branch {0} does not exist on this computer.")]
    DefaultBranchMissing(String),
    #[error("The branch flows/{0} is checked out, so Helmsmith does not move it. Switch to another branch first.")]
    FlowBranchCheckedOut(String),
    #[error("The branch flows/{0} changes more than this flow, so Helmsmith does not move it.")]
    BranchOutOfScope(String),
    #[error("The branch flows/{0} has reached its commit limit of 200 commits, so Helmsmith does not move it. Merge or delete it first.")]
    BranchAtCommitLimit(String),
    #[error("This Helmsmith does not understand part of this flow (it may be from a newer one), so it does not change it.")]
    MadeByNewerHelmsmith,
    #[error("The saved version of this flow is not a valid flow, so saving replaces it. Confirm to replace it.")]
    ReplaceNeeded,
    #[error("{0}")]
    NoRemote(&'static str),
    #[error("git could not fetch from origin: {0}")]
    FetchFailed(String),
    #[error("This flow has no changes on a branch of its own.")]
    NotOnABranch,
    #[error("Flows are not available on this runtime.")]
    Unavailable,
    /// META's `origin` is not on github.com: feedback's sentence.
    #[error("the repository's origin is not a GitHub repository")]
    NoGithubRemote,
    /// `gh` is not ready: one of feedback's sentences for it.
    #[error("{0}")]
    GhNotReady(String),
    /// A repository that is (or may be) public, without the person's
    /// confirmation.
    #[error("{0}")]
    PublicNotAcknowledged(&'static str),
    /// The branch holds more than the flow, so it is not pushed.
    #[error("The branch flows/{0} changes more than this flow, so it is not pushed.")]
    OutOfScope(String),
    /// The branch is past the commits read, so it is not pushed.
    #[error(
        "The branch flows/{0} has reached its commit limit of 200 commits, so it is not pushed."
    )]
    PushAtCommitLimit(String),
    /// A push would publish the base branch's own commits, or nothing is
    /// known of `origin`.
    #[error("{0}")]
    Unpublished(String),
    /// A push or a `gh` step failed: its own code and sentence.
    #[error("{}", .0.message)]
    Step(FeedbackFailure),
    /// A hook in META's configuration has a name git cannot be told to
    /// switch off, so no git runs on META.
    #[error("{META_HOOK_SENTENCE}")]
    MetaHookNotSwitchable,
    #[error("git could not {step} ({})", exit_status_text(.status))]
    Git {
        step: &'static str,
        status: Option<i32>,
    },
    #[error("could not {what}")]
    Io {
        what: &'static str,
        source: std::io::Error,
    },
    #[error("internal error")]
    Store(#[from] StoreError),
    #[error("internal error")]
    Panicked,
}

/// `public_not_acknowledged`'s sentence for a public repository.
pub const PUBLIC_SENTENCE: &str = "This repository is public. The flow will be visible to anyone. Confirm that before opening the pull request.";
/// The same, for a repository `gh` could not tell the visibility of.
pub const MAYBE_PUBLIC_SENTENCE: &str = "This repository may be public. The flow will be visible to anyone. Confirm that before opening the pull request.";
/// `unpushed_commits`' sentence when META's default branch has commits
/// `origin` has not got.
pub const UNPUSHED_SENTENCE: &str = "META's default branch has commits that are not on origin. Push them first, so they are not published with this flow.";
/// The same, when nothing of `origin` is known.
pub const NEVER_FETCHED_SENTENCE: &str = "META has never been fetched from origin, so it is not known what is already published. Fetch first.";
/// What a pull request whose branch changed on GitHub answers.
pub const HEAD_MOVED_SENTENCE: &str =
    "The branch {branch} changed on GitHub since it was pushed. Look at its pull request there.";

/// `meta_hook_not_switchable`'s sentence, and the list's `META` line for it.
pub const META_HOOK_SENTENCE: &str = "A hook in META's git configuration has a name Helmsmith cannot switch off, so META is not read. Rename the hook to letters, digits, '.', '_' and '-'.";
/// `no_remote`'s sentence for META.
pub const NO_ORIGIN: &str = "META has no remote named origin.";
/// `no_remote`'s sentence without META.
pub const NOTHING_TO_FETCH: &str =
    "Flows are kept on this runtime only, so there is nothing to fetch.";

/// The four things git is run for, as a `Git` failure names them.
pub const READ_META: &str = "read META";
/// The step a failure to read a run's repository names.
pub const READ_REPOSITORY: &str = "read the repository";
pub const WRITE_COMMIT: &str = "write the flow's commit";
pub const MOVE_BRANCH: &str = "move the flow's branch";
pub const FETCH_ORIGIN: &str = "fetch from origin";

impl FlowsError {
    /// The code on the wire.
    pub fn code(&self) -> &str {
        match self {
            FlowsError::InvalidFlowId => "invalid_flow_id",
            FlowsError::InvalidFlow(_) => "invalid_flow",
            FlowsError::FlowTooLarge => "flow_too_large",
            FlowsError::FlowNotFound(_) => "flow_not_found",
            FlowsError::FlowChanged => "flow_changed",
            FlowsError::GitIdentityMissing => "git_identity_missing",
            FlowsError::BranchBlocked(_) => "branch_blocked",
            FlowsError::FolderBlocked(_) => "folder_blocked",
            FlowsError::DefaultBranchMissing(_) => "default_branch_missing",
            FlowsError::FlowBranchCheckedOut(_) => "flow_branch_checked_out",
            FlowsError::BranchOutOfScope(_) => "flow_branch_out_of_scope",
            FlowsError::BranchAtCommitLimit(_) => "flow_branch_at_commit_limit",
            FlowsError::MadeByNewerHelmsmith => "flow_made_by_newer_helmsmith",
            FlowsError::ReplaceNeeded => "flow_replace_needed",
            FlowsError::NoRemote(_) => "no_remote",
            FlowsError::FetchFailed(_) => "fetch_failed",
            FlowsError::NotOnABranch => "not_on_a_branch",
            FlowsError::Unavailable => "flows_unavailable",
            FlowsError::NoGithubRemote => "no_github_remote",
            FlowsError::GhNotReady(_) => "gh_not_ready",
            FlowsError::PublicNotAcknowledged(_) => "public_not_acknowledged",
            FlowsError::OutOfScope(_) => "flow_branch_out_of_scope",
            FlowsError::PushAtCommitLimit(_) => "flow_branch_at_commit_limit",
            FlowsError::Unpublished(_) => "unpushed_commits",
            FlowsError::Step(failure) => &failure.code,
            FlowsError::MetaHookNotSwitchable => "meta_hook_not_switchable",
            FlowsError::Git { .. } => "git_failed",
            FlowsError::Io { .. } | FlowsError::Store(_) | FlowsError::Panicked => "internal",
        }
    }

    /// The HTTP status it answers with.
    pub fn status(&self) -> StatusCode {
        match self {
            FlowsError::InvalidFlowId | FlowsError::InvalidFlow(_) | FlowsError::FlowTooLarge => {
                StatusCode::BAD_REQUEST
            }
            FlowsError::FlowNotFound(_) => StatusCode::NOT_FOUND,
            FlowsError::FlowChanged
            | FlowsError::GitIdentityMissing
            | FlowsError::BranchBlocked(_)
            | FlowsError::FolderBlocked(_)
            | FlowsError::DefaultBranchMissing(_)
            | FlowsError::FlowBranchCheckedOut(_)
            | FlowsError::BranchOutOfScope(_)
            | FlowsError::BranchAtCommitLimit(_)
            | FlowsError::MadeByNewerHelmsmith
            | FlowsError::ReplaceNeeded
            | FlowsError::NoRemote(_)
            | FlowsError::NotOnABranch
            | FlowsError::NoGithubRemote
            | FlowsError::GhNotReady(_)
            | FlowsError::PublicNotAcknowledged(_)
            | FlowsError::OutOfScope(_)
            | FlowsError::PushAtCommitLimit(_)
            | FlowsError::Unpublished(_)
            | FlowsError::MetaHookNotSwitchable => StatusCode::CONFLICT,
            FlowsError::FetchFailed(_) | FlowsError::Step(_) => StatusCode::BAD_GATEWAY,
            FlowsError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            FlowsError::Git { .. }
            | FlowsError::Io { .. }
            | FlowsError::Store(_)
            | FlowsError::Panicked => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// git, run for `step`, did not succeed: `status` is its exit code, or
    /// `None` when it never started, was stopped or did not finish.
    pub(crate) fn git(step: &'static str, status: Option<i32>) -> FlowsError {
        FlowsError::Git { step, status }
    }
}

/// The refusal's status and `FlowErrorBody`; a failure of the daemon's own
/// (500) is logged at `ERROR` as `request failed: ` and its fixed sentence,
/// with nothing git or the system printed.
impl IntoResponse for FlowsError {
    fn into_response(self) -> Response {
        let status = self.status();
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!("request failed: {self}");
        }
        let body = FlowErrorBody {
            error: self.code().to_owned(),
            message: self.to_string(),
            problem: match self {
                FlowsError::InvalidFlow(problem) => Some(problem),
                _ => None,
            },
            not_run: None,
        };
        (status, Json(body)).into_response()
    }
}
