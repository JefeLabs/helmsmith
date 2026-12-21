//! A step's work merged into the run's branch, on the run's queue: each
//! repository where the step's branch has commits the run's branch lacks,
//! in the set's order, through the agents' guarded merge under the
//! repository's git lock. And the person's two ways on past a conflict.

use helmsmith_agents_service::rows::working_copies::{CopyRow, WorkingCopyRows};
use helmsmith_agents_service::{MergeAnswer, ServiceError};
use helmsmith_kernel::git::{self, CopyRecord};
use helmsmith_kernel::paths::UnitKey;
use helmsmith_protocol::flow_run::{MergeHow, NeedsYouReason};
use helmsmith_protocol::ids::FlowRunId;
use helmsmith_protocol::intent::Intent;
use helmsmith_repositories_service::rows::repos::RepoRows;

use super::needs_you::needs_you_line;
use super::queue::QueueItem;
use super::texts::merge_request;
use super::{refused, FlowStepRunner};
use crate::engine::{Refused, StepEvent, StepExit};

/// One repository of a step's work: the step's copy there, and the run's.
struct Pair {
    step: CopyRow,
    run: CopyRow,
}

/// The error the merge owed ends with when it may not be made.
fn merge_refused(message: String) -> StepEvent {
    StepEvent::Exited(StepExit::Error {
        name: "MergeRefused".to_owned(),
        message: Some(message),
    })
}

impl FlowStepRunner {
    /// The step intent of `run`'s `step` and the run's intent's id.
    async fn step_of(&self, run: FlowRunId, step: &str) -> Option<(Intent, crate::engine::Run)> {
        let read = self.read_run(run).await?;
        let intent = self
            .parts
            .intents
            .step_intent(read.row.intent_id, run, step)
            .await
            .ok()??;
        Some((intent, read))
    }

    /// The step's copies, each with the run's copy of its repository, in the
    /// set's order.
    async fn pairs(
        &self,
        intent: &Intent,
        run_intent: helmsmith_protocol::ids::IntentId,
    ) -> Vec<Pair> {
        let store = &self.parts.store;
        let steps = store
            .live_copies(UnitKey::Intent(intent.id))
            .await
            .unwrap_or_default();
        let runs = store
            .live_copies(UnitKey::Intent(run_intent))
            .await
            .unwrap_or_default();
        steps
            .into_iter()
            .filter_map(|step| {
                let run = runs.iter().find(|r| r.repo_id == step.repo_id)?.clone();
                Some(Pair { step, run })
            })
            .collect()
    }

    /// The run's own branches in `repo`: its branch, and each of its step
    /// intents' branches there.
    async fn own_branches(
        &self,
        run: FlowRunId,
        run_intent: helmsmith_protocol::ids::IntentId,
        pair: &Pair,
    ) -> Vec<String> {
        let mut own = vec![pair.run.branch.clone()];
        let steps = self
            .parts
            .intents
            .step_intents(run_intent)
            .await
            .unwrap_or_default();
        for step in steps {
            if step.flow_step_origin().is_none_or(|o| o.run_id != run) {
                continue;
            }
            let copies = self
                .parts
                .store
                .copies_of_unit(UnitKey::Intent(step.id))
                .await
                .unwrap_or_default();
            for copy in copies {
                if copy.repo_id == pair.step.repo_id && !own.contains(&copy.branch) {
                    own.push(copy.branch);
                }
            }
        }
        own
    }

    /// The merge owed of `step`'s `attempt`, made on the run's queue under the
    /// step's lock, then reported with none held.
    pub(crate) async fn merge_work(&self, run: FlowRunId, step: &str, attempt: u32) {
        let lock = self.step_lock(run, step);
        let event = {
            let _held = lock.lock().await;
            let Some(live) = self.live(run, step).await else {
                return;
            };
            let holds = live.row.output_text.is_some() || live.row.output_json.is_some();
            if live.row.attempt != attempt || !holds {
                return;
            }
            self.merge_now(run, step).await
        };
        self.report(run, step, attempt, event).await;
    }

    /// Merges the step's branch into the run's branch in each repository it
    /// has commits in: `Release` once every one is merged; `Conflict` (a
    /// conflict, a copy with changes, a merge left unfinished) stops there,
    /// the repositories merged before staying merged; the error `MergeRefused`
    /// for commits not the run's own, a guard that refuses, or no identity.
    pub(crate) async fn merge_now(&self, run: FlowRunId, step: &str) -> StepEvent {
        let Some((intent, read)) = self.step_of(run, step).await else {
            return StepEvent::Release;
        };
        let message = format!("flow {}: merge step {step}", read.row.flow_id);
        let mut merged = 0_u32;
        for pair in self.pairs(&intent, read.row.intent_id).await {
            let Ok(Some(repo)) = self.parts.store.get_repo(pair.step.repo_id).await else {
                continue;
            };
            let root = repo.path.as_path();
            let Ok(Some(from)) = git::branch_tip(root, &pair.step.branch).await else {
                continue;
            };
            if git::is_merged_into(root, &from, &pair.run.branch)
                .await
                .unwrap_or(false)
            {
                continue;
            }
            let own = self.own_branches(run, read.row.intent_id, &pair).await;
            let answer = self
                .parts
                .agents
                .merge_step_branch(
                    UnitKey::Intent(read.row.intent_id),
                    pair.step.repo_id,
                    &from,
                    &message,
                    &own,
                )
                .await;
            let (name, branch) = (pair.run.name.as_str(), pair.run.branch.as_str());
            match answer {
                Ok(MergeAnswer::Merged) => merged = merged.saturating_add(1),
                Ok(MergeAnswer::Nothing) => {}
                Ok(MergeAnswer::Conflict) => {
                    return StepEvent::Conflict {
                        message: format!("{step} could not be merged into {branch} in {name}: the same lines changed in another step."),
                    };
                }
                Ok(MergeAnswer::NotClean) => {
                    return StepEvent::Conflict {
                        message: format!("{step} could not be merged into {branch} in {name}: its integration copy has changes that are not committed."),
                    };
                }
                Ok(MergeAnswer::Unfinished) => {
                    return StepEvent::Conflict {
                        message: format!("{step} could not be merged into {branch} in {name}: a merge there was left unfinished."),
                    };
                }
                Ok(MergeAnswer::NotOwn) => {
                    return merge_refused(format!("{step}'s branch in {name} holds commits that are not on origin and are not this run's own, so it was not merged."));
                }
                Ok(MergeAnswer::NoIdentity) => {
                    return merge_refused(format!(
                        "{name} has no git identity for the merge, so {step} was not merged."
                    ));
                }
                Ok(MergeAnswer::NotGuarded) => return merge_refused(not_guarded(name, step)),
                Err(e) => {
                    let logged = e.logged().into_owned();
                    tracing::warn!(run_id = %run, "a step's merge failed: {logged}");
                    return merge_refused(not_guarded(name, step));
                }
            }
        }
        tracing::info!(run_id = %run, merged, "a step's work went into the run's branch");
        StepEvent::Release
    }

    /// A turn of the step's agent ended while its attempt waits on a merge
    /// conflict: the merge is tried again. A `NEEDS YOU:` line in that turn's
    /// reply is shown as the conflict's message, the output still held.
    pub(crate) async fn merge_turn_ended(
        &self,
        run: FlowRunId,
        step: &str,
        reply: &str,
    ) -> StepEvent {
        if let Some(question) = needs_you_line(reply).filter(|q| !q.is_empty()) {
            return StepEvent::Conflict { message: question };
        }
        self.merge_now(run, step).await
    }

    /// The person's way on past a conflict: their agent asked to merge the
    /// run's branch into its own (refused while it works), or the person's
    /// own merge checked (every repository's step tip in the run's branch,
    /// the run's copy clean, no nested repository, no commit that is not the
    /// run's own) and the work let go on.
    pub(crate) async fn person_merges(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
        how: MergeHow,
    ) -> Result<(), Refused> {
        let lock = self.step_lock(run, step);
        let _held = lock.lock().await;
        let Some((intent, read)) = self.step_of(run, step).await else {
            return refused(format!("{step} has not started yet."));
        };
        let held_on_conflict = read
            .row_of(step, attempt)
            .and_then(|row| row.needs_you.as_ref())
            .is_some_and(|n| n.reason == NeedsYouReason::MergeConflict);
        if !held_on_conflict {
            return refused(format!("{step} {}", crate::runs::NOT_WAITING_ON_A_MERGE));
        }
        let pairs = self.pairs(&intent, read.row.intent_id).await;
        match how {
            MergeHow::AskAgent => self.ask_agent(step, &intent, &pairs).await,
            MergeHow::MergedByMe => {
                self.merged_by_me(run, step, read.row.intent_id, &pairs)
                    .await?;
                self.push(
                    run,
                    QueueItem::Report {
                        step: step.to_owned(),
                        attempt,
                        event: StepEvent::Release,
                    },
                );
                Ok(())
            }
        }
    }

    /// Asks the step's agent to merge the run's branch into its own in the
    /// first repository whose step branch is not merged.
    async fn ask_agent(&self, step: &str, intent: &Intent, pairs: &[Pair]) -> Result<(), Refused> {
        let Some(agent) = intent.agent_id else {
            return refused(format!("{step} has not started yet."));
        };
        if self.parts.agents.turn_in_flight(agent) {
            return refused(still_working(step));
        }
        let mut target = pairs.first();
        for pair in pairs {
            let Ok(Some(repo)) = self.parts.store.get_repo(pair.step.repo_id).await else {
                continue;
            };
            let Ok(Some(tip)) = git::branch_tip(&repo.path, &pair.step.branch).await else {
                continue;
            };
            if !git::is_merged_into(&repo.path, &tip, &pair.run.branch)
                .await
                .unwrap_or(false)
            {
                target = Some(pair);
                break;
            }
        }
        let Some(pair) = target else {
            return refused(format!("{step} has not started yet."));
        };
        let text = merge_request(&pair.run.branch, &pair.run.name);
        match self.parts.agents.send_message(agent, text).await {
            Ok(_) => Ok(()),
            Err(ServiceError::TurnInProgress | ServiceError::FolderBusy) => {
                refused(still_working(step))
            }
            Err(e) => refused(e.to_string()),
        }
    }

    /// The person's merge checked, repository by repository.
    async fn merged_by_me(
        &self,
        run: FlowRunId,
        step: &str,
        run_intent: helmsmith_protocol::ids::IntentId,
        pairs: &[Pair],
    ) -> Result<(), Refused> {
        for pair in pairs {
            let (name, branch) = (pair.run.name.as_str(), pair.run.branch.as_str());
            let not_merged = || {
                refused(format!(
                    "{step}'s branch is not merged into {branch} in {name} yet."
                ))
            };
            let Ok(Some(repo)) = self.parts.store.get_repo(pair.step.repo_id).await else {
                return not_merged();
            };
            let root = repo.path.as_path();
            let Ok(Some(tip)) = git::branch_tip(root, &pair.step.branch).await else {
                continue;
            };
            if !git::is_merged_into(root, &tip, branch)
                .await
                .unwrap_or(false)
            {
                return not_merged();
            }
            let record = CopyRecord {
                repository: Some(repo.path.clone()),
                entry: pair.run.git_entry.clone(),
                work_tree: pair.run.path.clone().unwrap_or_default(),
            };
            if git::has_gitlinks(&record).await.unwrap_or(true) {
                return refused(format!("{branch} in {name} now holds a nested repository, so the run cannot go on with it."));
            }
            let Ok(Some(run_tip)) = git::branch_tip(root, branch).await else {
                return not_merged();
            };
            let own = self.own_branches(run, run_intent, pair).await;
            let own: Vec<&str> = own.iter().map(String::as_str).collect();
            // What the run's copy was cut from is the person's base, not what
            // their merge brought in.
            let since = pair.run.start_commit.as_deref();
            if git::unpublished_not_own(root, &run_tip, since, &own)
                .await
                .unwrap_or(true)
            {
                return refused(format!("{branch} in {name} now holds commits that are not on origin and are not this run's own, so the run cannot go on with it."));
            }
            // The copy clean, and nothing left half merged in it.
            if !git::copy_settled(&record).await.unwrap_or(false) {
                return not_merged();
            }
        }
        Ok(())
    }
}

/// `MergeRefused`'s sentence for a repository the guard would not merge.
fn not_guarded(name: &str, step: &str) -> String {
    format!(
        "{name} could not be merged without running its own programs, so {step} was not merged."
    )
}

/// The refusal of an action while the step's agent works.
fn still_working(step: &str) -> String {
    format!("{step}'s agent is still working. Wait for its turn to end, or run the step again.")
}
