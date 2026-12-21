//! What a flow's pull request and a run's share: `gh` ready and the
//! repository private (or the person's confirmation given), the branch's
//! base already on `origin`, the branch pushed (never forced), then the pull
//! request already open for that commit answered, or a draft opened.
//!
//! The only push of the flows' service is made here. Every git command runs
//! through [`MetaGit`], so hooks, filters and attributes stay off, and every
//! failure to read the repository names its own step.

use std::future::Future;
use std::path::Path;

use helmsmith_feedback_service::github::{
    create_pull_request, find_pull_request, gh_readiness, is_public, not_ready_sentence,
    DraftPullRequest, Gh, GithubRepo, PullRequestSearch,
};
use helmsmith_feedback_service::repo::{push_failure, PUSH_TIMEOUT};
use helmsmith_feedback_service::FeedbackService;
use helmsmith_kernel::git::{self, Publication};
use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::feedback::{FeedbackFailure, FeedbackStep};

use crate::error::{FlowsError, HEAD_MOVED_SENTENCE};
use crate::plumbing::MetaGit;
use crate::save::IndexDir;

/// The pull request's body file, in its scratch folder.
const BODY_FILE: &str = "body.md";

/// The sentences of one kind of pull request: a flow's (about META) or a
/// run's (about the run's repository).
pub(crate) struct DeliverySentences {
    /// `public_not_acknowledged` for a public repository.
    pub public: &'static str,
    /// The same, for a repository `gh` could not tell the visibility of.
    pub may_be_public: &'static str,
    /// `unpushed_commits` when the base has commits `origin` has not got.
    pub unpushed: String,
    /// The same, when nothing of `origin` is known.
    pub never_fetched: String,
    /// Whose branch the push log line names: `a flow`, `a run`.
    pub whose: &'static str,
}

/// The repository's GitHub side: `gh`, ready, and the repository its
/// `origin` names, checked for publication.
pub(crate) struct Publisher<'a> {
    gh: Gh<'a>,
    github: GithubRepo,
    git: &'a MetaGit,
    sentences: &'a DeliverySentences,
}

/// A branch to deliver: its tip, its name, the branch the pull request goes
/// into, and the commit that must already be on `origin`.
pub(crate) struct Delivery<'a> {
    pub tip: &'a str,
    pub head: &'a str,
    pub into: &'a str,
    pub published_base: &'a str,
    /// The pull request opened as a draft.
    pub draft: bool,
}

/// A pull request to open: from `head` into `base`, with its title and body.
struct Opened<'a> {
    base: &'a str,
    head: &'a str,
    title: &'a str,
    body: &'a str,
    draft: bool,
}

/// The publication gate both pull requests use: `Ok` when `rev` (a full
/// commit id), with its history, is on `origin` as far as the repository
/// knows; else `Unpublished` with `unpushed`, or `never_fetched` when nothing
/// of `origin` is known.
///
/// # Errors
///
/// `Unpublished`; `Git` (the repository's own read step).
pub(crate) async fn require_published(
    git: &MetaGit,
    rev: &str,
    unpushed: &str,
    never_fetched: &str,
) -> Result<(), FlowsError> {
    match git::publication(git.root(), &[rev]).await {
        Ok(Publication::Published) => Ok(()),
        Ok(Publication::Unpushed) => Err(FlowsError::Unpublished(unpushed.to_owned())),
        Ok(Publication::NeverFetched) => Err(FlowsError::Unpublished(never_fetched.to_owned())),
        Err(_) => Err(FlowsError::git(git.read_step(), None)),
    }
}

/// The repository `repo` (read through `git`) on GitHub, with `gh` ready
/// and the repository private or `acknowledged` (asked on every press).
///
/// # Errors
///
/// `Git` (the repository's own read step), `NoGithubRemote`, `GhNotReady`,
/// `PublicNotAcknowledged`.
pub(crate) async fn publisher<'a>(
    feedback: &'a FeedbackService,
    repo: &Repo,
    git: &'a MetaGit,
    acknowledged: bool,
    sentences: &'a DeliverySentences,
) -> Result<Publisher<'a>, FlowsError> {
    let github = feedback
        .github_of(repo)
        .await
        .map_err(|_| FlowsError::git(git.read_step(), None))?
        .ok_or(FlowsError::NoGithubRemote)?;
    let gh = feedback.gh();
    if let Some(reason) = gh_readiness(&gh).await.reason {
        return Err(FlowsError::GhNotReady(not_ready_sentence(&reason)));
    }
    if !acknowledged {
        match is_public(&gh, &github).await {
            Some(false) => {}
            Some(true) => return Err(FlowsError::PublicNotAcknowledged(sentences.public)),
            None => return Err(FlowsError::PublicNotAcknowledged(sentences.may_be_public)),
        }
    }
    Ok(Publisher {
        gh,
        github,
        git,
        sentences,
    })
}

impl Publisher<'_> {
    /// Delivers `d`: its base checked on `origin`, its tip pushed to
    /// `origin`'s `head`, then the pull request open for that commit
    /// answered, or a draft opened with the title and body `text` answers
    /// (asked only then), its body file in a scratch folder under `tmp`.
    ///
    /// # Errors
    ///
    /// `Unpublished`; `Step` (a push or `gh` failure, with its own code and
    /// sentence); `Git`; `Io`; any error of `text`.
    pub(crate) async fn deliver<T>(
        &self,
        tmp: &Path,
        d: Delivery<'_>,
        text: T,
    ) -> Result<String, FlowsError>
    where
        T: Future<Output = Result<(String, String), FlowsError>>,
    {
        self.published(d.published_base).await?;
        git::push_commit(self.git.root(), d.tip, d.head, PUSH_TIMEOUT)
            .await
            .map_err(|e| FlowsError::Step(push_failure(e)))?;
        tracing::info!(
            step = "push",
            "{}'s branch was pushed",
            self.sentences.whose
        );
        if let Some(url) = self.already_open(d.head, d.tip).await? {
            return Ok(url);
        }
        let (title, body) = text.await?;
        let pr = Opened {
            base: d.into,
            head: d.head,
            title: &title,
            body: &body,
            draft: d.draft,
        };
        self.create(tmp, &pr).await
    }

    /// `Ok` when `base`, with its history, is on `origin`: the push then
    /// publishes the branch's own commits alone.
    async fn published(&self, base: &str) -> Result<(), FlowsError> {
        require_published(
            self.git,
            base,
            &self.sentences.unpushed,
            &self.sentences.never_fetched,
        )
        .await
    }

    /// The pull request of `head` whose head is `tip`, when there is one;
    /// an open one with another head refuses (the branch changed on GitHub).
    async fn already_open(&self, head: &str, tip: &str) -> Result<Option<String>, FlowsError> {
        match find_pull_request(&self.gh, &self.github, head, tip)
            .await
            .map_err(FlowsError::Step)?
        {
            PullRequestSearch::Found(url) => Ok(Some(url)),
            PullRequestSearch::HeadMoved => Err(FlowsError::Step(FeedbackFailure {
                step: FeedbackStep::OpenPullRequest,
                code: "pr_head_moved".to_owned(),
                message: HEAD_MOVED_SENTENCE.replace("{branch}", head),
            })),
            PullRequestSearch::NotFound => Ok(None),
        }
    }

    /// Opens `pr` with `gh`, its body written to a scratch file under `tmp`
    /// that is removed afterwards.
    async fn create(&self, tmp: &Path, pr: &Opened<'_>) -> Result<String, FlowsError> {
        let scratch = IndexDir::make(tmp)?;
        let body_file = scratch.path().join(BODY_FILE);
        let opened = match tokio::fs::write(&body_file, pr.body).await {
            Ok(()) => {
                let pr = DraftPullRequest {
                    base: pr.base,
                    head: pr.head,
                    title: pr.title,
                    body_file: &body_file,
                    draft: pr.draft,
                };
                create_pull_request(&self.gh, &self.github, &pr)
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
