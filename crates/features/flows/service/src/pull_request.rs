//! A flow's pull request: its branch `flows/<id>` pushed to META's `origin`
//! and a draft opened with `gh`, through feedback's GitHub pieces. Every
//! refusal comes before anything is pushed, and nothing but the flow's own
//! commits is ever published.

use helmsmith_feedback_service::github::{
    create_pull_request, find_pull_request, gh_readiness, is_public, not_ready_sentence,
    DraftPullRequest, Gh, GithubRepo, PullRequestSearch,
};
use helmsmith_feedback_service::issue::{no_mentions_in_body, no_mentions_in_title};
use helmsmith_feedback_service::repo::{push_failure, PUSH_TIMEOUT};
use helmsmith_feedback_service::FeedbackService;
use helmsmith_kernel::git::{self, Changes, Publication};
use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::feedback::{FeedbackFailure, FeedbackStep};
use serde_json::Value;

use crate::error::{
    BranchBlock, FlowsError, HEAD_MOVED_SENTENCE, MAYBE_PUBLIC_SENTENCE, NEVER_FETCHED_SENTENCE,
    PUBLIC_SENTENCE, READ_META, UNPUSHED_SENTENCE,
};
use crate::id::{FlowId, MAX_FILE_BYTES};
use crate::meta::{self, BranchOf, BranchState, SCOPE_COMMITS};
use crate::plumbing::MetaGit;
use crate::save::IndexDir;
use crate::{default_of, FlowsService};

/// The pull request's body file, in its scratch folder.
const BODY_FILE: &str = "body.md";

impl FlowsService {
    /// Pushes the flow's branch `flows/<id>` to META's `origin` and opens a
    /// draft pull request for it into META's default branch, or answers the
    /// one already open for that commit. A repository that is (or may be)
    /// public needs `public_acknowledged`, asked on every press.
    ///
    /// # Errors
    ///
    /// `Unavailable` (no feedback service), `OutOfScope`,
    /// `PushAtCommitLimit`, `BranchBlocked` (a link), `NotOnABranch`,
    /// `NoGithubRemote`, `GhNotReady`, `PublicNotAcknowledged`,
    /// `Unpublished`, `Step` (a push or `gh` failure, with its own code and
    /// sentence), `Git`, `Io`.
    pub async fn open_pull_request(
        &self,
        id: &FlowId,
        public_acknowledged: bool,
    ) -> Result<String, FlowsError> {
        let feedback = self
            .parts
            .feedback
            .as_ref()
            .ok_or(FlowsError::Unavailable)?;
        let Some(repo) = self.meta().await? else {
            return Err(FlowsError::NotOnABranch);
        };
        let _writing = self.lock(id).await;
        let default = default_of(&repo);
        let git = MetaGit::open(&repo.path).await?;
        let (tip, d) = to_push(&git, default, id).await?;
        let github = github_of(feedback, &repo).await?;
        let gh = feedback.gh();
        may_publish(&gh, &github, public_acknowledged).await?;
        let base = in_scope(&git, id, &tip, &d).await?;
        published(&git, &base).await?;
        let head = id.branch();
        push(&git, &tip, &head).await?;
        if let Some(url) = already_open(&gh, &github, id, &tip).await? {
            return Ok(url);
        }
        let (title, body) = text_of(&git, id, &tip).await?;
        let draft = Draft {
            base: default,
            head: &head,
            title: &title,
            body: &body,
        };
        let url = self.create_draft(&gh, &github, &draft).await?;
        tracing::info!(
            step = "open_pull_request",
            "a flow's pull request was opened"
        );
        Ok(url)
    }
}

/// A draft pull request to open: its branches, title and body.
struct Draft<'a> {
    base: &'a str,
    head: &'a str,
    title: &'a str,
    body: &'a str,
}

impl FlowsService {
    /// Opens `draft` with `gh`, its body written to a scratch file under the
    /// runtime's `flows-tmp` folder that is removed afterwards.
    async fn create_draft(
        &self,
        gh: &Gh<'_>,
        github: &GithubRepo,
        draft: &Draft<'_>,
    ) -> Result<String, FlowsError> {
        let scratch = IndexDir::make(&self.tmp())?;
        let body_file = scratch.path().join(BODY_FILE);
        let opened = match tokio::fs::write(&body_file, draft.body).await {
            Ok(()) => {
                let pr = DraftPullRequest {
                    base: draft.base,
                    head: draft.head,
                    title: draft.title,
                    body_file: &body_file,
                };
                create_pull_request(gh, github, &pr)
                    .await
                    .map_err(|not| FlowsError::Step(not.failure))
            }
            Err(source) => Err(FlowsError::Io {
                what: "write the pull request's body",
                source,
            }),
        };
        scratch.remove().await;
        opened
    }
}

/// The github.com repository META's `origin` names.
async fn github_of(feedback: &FeedbackService, repo: &Repo) -> Result<GithubRepo, FlowsError> {
    feedback
        .github_of(repo)
        .await
        .map_err(|_| FlowsError::git(READ_META, None))?
        .ok_or(FlowsError::NoGithubRemote)
}

/// `tip` pushed to `origin`'s `head`, never forced.
async fn push(git: &MetaGit, tip: &str, head: &str) -> Result<(), FlowsError> {
    git::push_commit(git.root(), tip, head, PUSH_TIMEOUT)
        .await
        .map_err(|e| FlowsError::Step(push_failure(e)))?;
    tracing::info!(step = "push", "a flow's branch was pushed");
    Ok(())
}

/// `gh` ready and signed in, and the repository private or the person's
/// confirmation given; asked on every press.
async fn may_publish(
    gh: &Gh<'_>,
    github: &GithubRepo,
    acknowledged: bool,
) -> Result<(), FlowsError> {
    if let Some(reason) = gh_readiness(gh).await.reason {
        return Err(FlowsError::GhNotReady(not_ready_sentence(&reason)));
    }
    if acknowledged {
        return Ok(());
    }
    match is_public(gh, github).await {
        Some(false) => Ok(()),
        Some(true) => Err(FlowsError::PublicNotAcknowledged(PUBLIC_SENTENCE)),
        None => Err(FlowsError::PublicNotAcknowledged(MAYBE_PUBLIC_SENTENCE)),
    }
}

/// `Ok` when `base`, with its history, is on `origin`: the push then
/// publishes the flow's commits alone.
async fn published(git: &MetaGit, base: &str) -> Result<(), FlowsError> {
    match git::publication(git.root(), &[base]).await {
        Ok(Publication::Published) => Ok(()),
        Ok(Publication::Unpushed) => Err(FlowsError::Unpublished(UNPUSHED_SENTENCE)),
        Ok(Publication::NeverFetched) => Err(FlowsError::Unpublished(NEVER_FETCHED_SENTENCE)),
        Err(_) => Err(FlowsError::git(READ_META, None)),
    }
}

/// The pull request of `flows/<id>` whose head is `tip`, when there is one;
/// an open one with another head refuses (the branch changed on GitHub).
async fn already_open(
    gh: &Gh<'_>,
    github: &GithubRepo,
    id: &FlowId,
    tip: &str,
) -> Result<Option<String>, FlowsError> {
    match find_pull_request(gh, github, &id.branch(), tip)
        .await
        .map_err(FlowsError::Step)?
    {
        PullRequestSearch::Found(url) => Ok(Some(url)),
        PullRequestSearch::HeadMoved => Err(FlowsError::Step(FeedbackFailure {
            step: FeedbackStep::OpenPullRequest,
            code: "pr_head_moved".to_owned(),
            message: HEAD_MOVED_SENTENCE.replace("{id}", id.as_str()),
        })),
        PullRequestSearch::NotFound => Ok(None),
    }
}

/// The tip of `flows/<id>` to push and D's commit, from META read once.
async fn to_push(
    git: &MetaGit,
    default: &str,
    id: &FlowId,
) -> Result<(String, String), FlowsError> {
    let read = meta::read(git, default, Some(id)).await?;
    let tip = own_tip(read.branches.get(id.as_str()), id)?;
    let d = read.d.ok_or(FlowsError::NotOnABranch)?;
    Ok((tip, d.commit))
}

/// The tip of `flows/<id>` when it is the flow's own branch, not merged;
/// else why there is no pull request to open.
fn own_tip(branch: Option<&BranchOf>, id: &FlowId) -> Result<String, FlowsError> {
    match branch.map(|b| (&b.state, &b.tip)) {
        Some((BranchState::OutOfScope, _)) => Err(FlowsError::OutOfScope(id.to_string())),
        Some((BranchState::AtCommitLimit, _)) => Err(FlowsError::PushAtCommitLimit(id.to_string())),
        Some((BranchState::Link, _)) => Err(FlowsError::BranchBlocked(BranchBlock::Link)),
        Some((BranchState::Unmerged, tip)) => Ok(tip.clone()),
        Some((BranchState::Merged, _)) | None => Err(FlowsError::NotOnABranch),
    }
}

/// The merge base of `tip` and D, when every commit from it to `tip`
/// changes nothing but the flow's file: read again at the press, so a
/// branch that moved since the list is still checked.
async fn in_scope(git: &MetaGit, id: &FlowId, tip: &str, d: &str) -> Result<String, FlowsError> {
    let out_of_scope = || FlowsError::OutOfScope(id.to_string());
    let base = git.merge_base(tip, d).await?.ok_or_else(out_of_scope)?;
    let path = id.path();
    match git::changes_since(git.root(), &base, tip, SCOPE_COMMITS).await {
        Ok(Changes::Paths(paths)) if paths.iter().all(|p| *p == path) => Ok(base),
        Ok(Changes::TooMany) => Err(FlowsError::PushAtCommitLimit(id.to_string())),
        Ok(Changes::Paths(_) | Changes::NotOnBase) => Err(out_of_scope()),
        Err(_) => Err(FlowsError::git(READ_META, None)),
    }
}

/// The pull request's title and body, from the flow's file at `tip` (or its
/// absence there), with no mention that would notify anyone.
async fn text_of(git: &MetaGit, id: &FlowId, tip: &str) -> Result<(String, String), FlowsError> {
    let Some(object) = git.blob_at(tip, &id.path()).await? else {
        return Ok((
            no_mentions_in_title(&format!("Delete the flow {id}")),
            no_mentions_in_body(&format!(
                "This removes the flow {id}, deleted in Helmsmith on {}.",
                id.branch()
            )),
        ));
    };
    let bytes = git.read_blob(&object, MAX_FILE_BYTES).await?;
    let description = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|flow| {
            flow.get("description")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "It has no description.".to_owned());
    Ok((
        no_mentions_in_title(&format!("Flow {id}")),
        no_mentions_in_body(&format!(
            "The flow {id}, saved in Helmsmith on {}.\n\n{description}",
            id.branch()
        )),
    ))
}
