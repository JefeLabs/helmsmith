//! A run's pull request: the branch of one of the run's working copies
//! pushed from its repository to `origin`, and a draft opened into the
//! copy's base, through the delivery a flow's pull request uses. Every
//! refusal comes before anything is pushed.

use helmsmith_feedback_service::issue::{no_mentions_in_body, no_mentions_in_title};
use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_intents_service::UnitCopy;
use helmsmith_kernel::git;
use helmsmith_protocol::flow_run::{FlowRun, RunPullRequest, RunPullRequestAnswer, RunState};
use helmsmith_protocol::ids::FlowRunId;
use helmsmith_repositories_service::rows::repos::RepoRows;

use crate::deliver::{publisher, require_published, Delivery, DeliverySentences};
use crate::error::READ_REPOSITORY;
use crate::plumbing::MetaGit;
use crate::FlowsError;

use super::{FlowRunError, FlowRuns};

/// What a press on a live run answers.
pub const STILL_GOING: &str = "This run is still going, so its work cannot be delivered yet.";
/// `public_not_acknowledged` for a run's public repository.
const RUN_PUBLIC: &str = "This repository is public. The run's work will be visible to anyone. Confirm that before opening the pull request.";
/// The same, for a repository `gh` could not tell the visibility of.
const RUN_MAY_BE_PUBLIC: &str = "This repository may be public. The run's work will be visible to anyone. Confirm that before opening the pull request.";

/// What [`FlowRuns::deliver_copy`] delivers: the run's working copy
/// `repository`, into `base` (else the copy's base), with the pull request's
/// `title` and `body` (else the run's own), opened as a draft or not.
pub(crate) struct CopyDelivery<'a> {
    pub repository: &'a str,
    pub base: Option<&'a str>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub draft: bool,
    pub public_acknowledged: bool,
}

impl FlowRuns {
    /// Pushes the run's branch in its working copy `request.repository` to
    /// that repository's `origin` and opens a draft pull request into the
    /// copy's base, or answers the one already open for that commit. Only a
    /// run that has ended (done, failed or stopped) is delivered.
    ///
    /// # Errors
    ///
    /// `RunNotFound`; `WrongState` (a live run); `InvalidRepository`;
    /// `NothingToDeliver`; `Flows` (`Unavailable` without feedback,
    /// `NoGithubRemote`, `GhNotReady`, `PublicNotAcknowledged`,
    /// `Unpublished`, `Step`, `Git` naming `read the repository`, `Io`);
    /// `Intent`; `Store`.
    pub async fn open_pull_request(
        &self,
        id: FlowRunId,
        request: RunPullRequest,
    ) -> Result<RunPullRequestAnswer, FlowRunError> {
        let run = self.get(id, false).await?;
        if matches!(run.state, RunState::Running | RunState::NeedsYou) {
            return Err(FlowRunError::WrongState(STILL_GOING.to_owned()));
        }
        let delivery = CopyDelivery {
            repository: &request.repository,
            base: None,
            title: None,
            body: None,
            draft: true,
            public_acknowledged: request.public_acknowledged,
        };
        let url = self.deliver_copy(&run, delivery).await?;
        tracing::info!(
            run = %id,
            step = "open_pull_request",
            "a run's pull request was opened"
        );
        Ok(RunPullRequestAnswer { url })
    }

    /// The checks and the push of a run's pull request, on a run in any
    /// state (the caller checks it): the branch of the working copy
    /// `d.repository` pushed to `origin`, then the pull request open for
    /// that commit answered, or one opened. Every refusal comes before
    /// anything is pushed. Answers the pull request's address.
    ///
    /// # Errors
    ///
    /// As [`Self::open_pull_request`], but for `WrongState`.
    pub(crate) async fn deliver_copy(
        &self,
        run: &FlowRun,
        d: CopyDelivery<'_>,
    ) -> Result<String, FlowRunError> {
        let flows = self
            .parts()
            .flows
            .as_ref()
            .ok_or(FlowRunError::Unavailable)?;
        let feedback = flows
            .parts
            .feedback
            .as_ref()
            .ok_or(FlowsError::Unavailable)?;
        let intents = self
            .parts()
            .intents
            .as_ref()
            .ok_or(FlowRunError::Unavailable)?;
        let invalid = || FlowRunError::InvalidRepository(d.repository.to_owned());
        let rows = intents.unit_copies(run.intent_id).await?;
        let (copy, starts) = copy_named(&rows, d.repository).ok_or_else(invalid)?;
        let repo = self
            .parts()
            .store
            .get_repo(copy.repo_id)
            .await?
            .ok_or_else(invalid)?;
        let git = MetaGit::open_reading(&repo.path, READ_REPOSITORY).await?;
        let sentences = run_sentences(&copy.name, &copy.base);
        let own = own_branches(intents, run.id, run.intent_id, &copy).await?;
        let (tip, base) = to_deliver(&git, &copy, starts.as_deref(), &sentences, &own).await?;
        let publisher = publisher(feedback, &repo, &git, d.public_acknowledged, &sentences).await?;
        let delivery = Delivery {
            tip: &tip,
            head: &copy.branch,
            into: d.base.unwrap_or(&copy.base),
            published_base: &base,
            draft: d.draft,
        };
        let intent_title = self
            .parts()
            .store
            .get_intent(run.intent_id)
            .await?
            .map(|intent| intent.content.title)
            .unwrap_or_default();
        let title = d.title.unwrap_or_else(|| intent_title.clone());
        let body = d.body.unwrap_or_else(|| {
            format!(
                "The work of the intent \"{intent_title}\", made by the flow {} in Helmsmith on {}.",
                run.flow_id, copy.branch
            )
        });
        let text = async { Ok((no_mentions_in_title(&title), no_mentions_in_body(&body))) };
        Ok(publisher.deliver(&flows.tmp(), delivery, text).await?)
    }

    /// The names of the run's live working copies whose branch has commits
    /// past its base, in the run's order.
    ///
    /// # Errors
    ///
    /// `Unavailable`; `Flows` (`Git` naming `read the repository`); `Intent`;
    /// `Store`.
    pub(crate) async fn changed_copies(&self, run: &FlowRun) -> Result<Vec<String>, FlowRunError> {
        let intents = self
            .parts()
            .intents
            .as_ref()
            .ok_or(FlowRunError::Unavailable)?;
        let mut changed = Vec::new();
        for copy in intents.unit_copies(run.intent_id).await? {
            if copy.removed || changed.contains(&copy.name) {
                continue;
            }
            let Some(repo) = self.parts().store.get_repo(copy.repo_id).await? else {
                continue;
            };
            let git = MetaGit::open_reading(&repo.path, READ_REPOSITORY).await?;
            let tip = git
                .commit_of(&format!("refs/heads/{}", copy.branch))
                .await?;
            let base = git.commit_of(&format!("refs/heads/{}", copy.base)).await?;
            let (Some(tip), Some(base)) = (tip, base) else {
                continue;
            };
            if git.merge_base(&tip, &base).await?.as_deref() != Some(tip.as_str()) {
                changed.push(copy.name);
            }
        }
        Ok(changed)
    }
}

/// The copy named `name` among the unit's rows: the live one, else the most
/// recent; with every start commit recorded by a row of its repository and
/// branch, so a copy made again from elsewhere is held to each. The starts
/// are none when the newest of those rows records none.
fn copy_named(rows: &[UnitCopy], name: &str) -> Option<(UnitCopy, Option<Vec<String>>)> {
    let named = rows.iter().filter(|copy| copy.name == name);
    let copy = named
        .clone()
        .find(|copy| !copy.removed)
        .or_else(|| named.max_by_key(|copy| copy.created_at))?
        .clone();
    let branch = rows
        .iter()
        .filter(|row| row.repo_id == copy.repo_id && row.branch == copy.branch);
    let newest_has_one = branch
        .clone()
        .max_by_key(|row| row.created_at)
        .is_some_and(|row| row.start_commit.is_some());
    let starts = branch.filter_map(|row| row.start_commit.clone()).collect();
    Some((copy, newest_has_one.then_some(starts)))
}

/// The tip of `copy`'s branch and its merge base with the copy's base, once
/// the local checks pass: the branch has commits past its base, every
/// commit a copy of it was cut from (`starts`) is on `origin` already,
/// whatever its base branch says now (`copy` and the newest row of its
/// branch each record one; `starts` is none otherwise), and none of the
/// branch's commits `origin` has not got is on another local branch.
async fn to_deliver(
    git: &MetaGit,
    copy: &UnitCopy,
    starts: Option<&[String]>,
    sentences: &DeliverySentences,
    own: &OwnRefs,
) -> Result<(String, String), FlowRunError> {
    let nothing = || FlowRunError::NothingToDeliver {
        name: copy.name.clone(),
        branch: copy.branch.clone(),
    };
    let tip = git
        .commit_of(&format!("refs/heads/{}", copy.branch))
        .await?
        .ok_or_else(nothing)?;
    let base_tip = git
        .commit_of(&format!("refs/heads/{}", copy.base))
        .await?
        .ok_or(FlowsError::git(READ_REPOSITORY, None))?;
    let base = git
        .merge_base(&tip, &base_tip)
        .await?
        .ok_or(FlowsError::git(READ_REPOSITORY, None))?;
    if base == tip {
        return Err(nothing());
    }
    // What the copy was cut from must be on `origin` already, whatever
    // its base branch says now.
    let Some(starts) = starts.filter(|_| copy.start_commit.is_some()) else {
        return Err(FlowsError::Unpublished(no_start(&copy.name)).into());
    };
    for start in starts {
        require_published(
            git,
            start,
            &cut_from_unpushed(&copy.name, &copy.base),
            &sentences.never_fetched,
        )
        .await?;
    }
    // Nor does the push take another ref's work along: another local branch,
    // a tag, the stash, another remote's branch, or a reflog's entry.
    let shared = own
        .unpublished(git.root(), &tip, None)
        .await
        .map_err(|_| FlowsError::git(READ_REPOSITORY, None))?;
    if shared {
        return Err(FlowsError::Unpublished(another_branch_s(&copy.name, &copy.branch)).into());
    }
    Ok((tip, base))
}

/// What is the run's own in a repository: its branches, and its live copies
/// there, each by its git entry and folder as recorded. Shared by the run's
/// pull request and publish, the flows' merge and "I merged it".
#[derive(Debug, Default)]
pub(crate) struct OwnRefs {
    /// The run's branch, and the branch of each copy of the run's step
    /// intents there, removed ones too.
    pub(crate) branches: Vec<String>,
    /// The git entry and folder of each copy still live: a removed copy's
    /// entry may since name another worktree.
    pub(crate) copies: Vec<(String, std::path::PathBuf)>,
}

impl OwnRefs {
    /// Adds a copy of the run's: its `branch` always; its `entry` and
    /// `folder` only while it is live (`removed` false) and has both.
    pub(crate) fn add(
        &mut self,
        branch: &str,
        entry: Option<&String>,
        folder: Option<&std::path::PathBuf>,
        removed: bool,
    ) {
        if !self.branches.iter().any(|own| own == branch) {
            self.branches.push(branch.to_owned());
        }
        if let (false, Some(entry), Some(folder)) = (removed, entry, folder) {
            self.copies.push((entry.clone(), folder.clone()));
        }
    }

    /// `unpublished_not_own(root, tip, since, …)` with what is the run's own.
    ///
    /// # Errors
    ///
    /// git's, as `unpublished_not_own` gives them.
    pub(crate) async fn unpublished(
        &self,
        root: &std::path::Path,
        tip: &str,
        since: Option<&str>,
    ) -> Result<bool, helmsmith_kernel::git::GitError> {
        let branches: Vec<&str> = self.branches.iter().map(String::as_str).collect();
        let copies: Vec<(&str, &std::path::Path)> = self
            .copies
            .iter()
            .map(|(entry, folder)| (entry.as_str(), folder.as_path()))
            .collect();
        git::unpublished_not_own(root, tip, since, &branches, &copies).await
    }
}

/// The run's own branches and live copies in `copy`'s repository ([`OwnRefs`]).
pub(crate) async fn own_branches(
    intents: &helmsmith_intents_service::IntentService,
    run: FlowRunId,
    intent: helmsmith_protocol::ids::IntentId,
    copy: &UnitCopy,
) -> Result<OwnRefs, FlowRunError> {
    let mut own = OwnRefs::default();
    own.add(
        &copy.branch,
        copy.git_entry.as_ref(),
        copy.path.as_ref(),
        copy.removed,
    );
    for step in intents.step_intents(intent).await? {
        if step
            .flow_step_origin()
            .is_none_or(|origin| origin.run_id != run)
        {
            continue;
        }
        for row in intents.unit_copies(step.id).await? {
            if row.repo_id == copy.repo_id {
                own.add(
                    &row.branch,
                    row.git_entry.as_ref(),
                    row.path.as_ref(),
                    row.removed,
                );
            }
        }
    }
    Ok(own)
}

/// `unpushed_commits` for a branch that holds commits `origin` has not got
/// that are not the run's own (another branch's, a tag's, the stash's, a
/// reflog's).
fn another_branch_s(name: &str, branch: &str) -> String {
    format!(
        "{name}'s branch {branch} holds commits that are not on origin and are not this run's own (on another branch, a tag, the stash or a reflog). Publish them first, so they are not published with the run's work."
    )
}

/// `unpushed_commits` for a copy cut from commits `origin` has not got.
fn cut_from_unpushed(name: &str, base: &str) -> String {
    format!(
        "{name}'s copy was cut from commits that are not on origin. Push {base} first, so they are not published with the run's work."
    )
}

/// `unpushed_commits` for a copy with no record of what it was cut from.
fn no_start(name: &str) -> String {
    format!(
        "{name}'s copy has no record of the commit it was cut from, so its work is not delivered from here."
    )
}

/// A run's pull request's sentences, about the copy `name`'s repository and
/// its base branch `base`.
fn run_sentences(name: &str, base: &str) -> DeliverySentences {
    DeliverySentences {
        public: RUN_PUBLIC,
        may_be_public: RUN_MAY_BE_PUBLIC,
        unpushed: format!(
            "{name}'s branch {base} has commits that are not on origin. Push them first, so they are not published with the run's work."
        ),
        never_fetched: format!(
            "{name} has never been fetched from origin, so it is not known what is already published. Fetch first."
        ),
        whose: "a run",
    }
}
