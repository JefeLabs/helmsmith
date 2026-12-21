//! A flow's pull request: its branch `flows/<id>` pushed to META's `origin`
//! and a draft opened with `gh`, through feedback's GitHub pieces. Every
//! refusal comes before anything is pushed, and nothing but the flow's own
//! commits is ever published.

use helmsmith_feedback_service::issue::{no_mentions_in_body, no_mentions_in_title};
use helmsmith_kernel::git::{self, Changes};
use serde_json::Value;

use crate::deliver::{publisher, Delivery, DeliverySentences};
use crate::error::{
    BranchBlock, FlowsError, MAYBE_PUBLIC_SENTENCE, NEVER_FETCHED_SENTENCE, PUBLIC_SENTENCE,
    READ_META, UNPUSHED_SENTENCE,
};
use crate::id::{FlowId, MAX_FILE_BYTES};
use crate::meta::{self, BranchOf, BranchState, SCOPE_COMMITS};
use crate::plumbing::MetaGit;
use crate::{default_of, FlowsService};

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
        let sentences = meta_sentences();
        let publisher = publisher(feedback, &repo, &git, public_acknowledged, &sentences).await?;
        let base = in_scope(&git, id, &tip, &d).await?;
        let head = id.branch();
        let delivery = Delivery {
            tip: &tip,
            head: &head,
            into: default,
            published_base: &base,
            draft: true,
        };
        let url = publisher
            .deliver(&self.tmp(), delivery, text_of(&git, id, &tip))
            .await?;
        tracing::info!(
            step = "open_pull_request",
            "a flow's pull request was opened"
        );
        Ok(url)
    }
}

/// A flow's pull request's sentences, about META.
fn meta_sentences() -> DeliverySentences {
    DeliverySentences {
        public: PUBLIC_SENTENCE,
        may_be_public: MAYBE_PUBLIC_SENTENCE,
        unpushed: UNPUSHED_SENTENCE.to_owned(),
        never_fetched: NEVER_FETCHED_SENTENCE.to_owned(),
        whose: "a flow",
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
