//! A publish step (`push-and-open-pr`): the run's branch of one of its
//! working copies pushed to `origin` and a pull request opened, through the
//! same checks and push as a run's pull request. It runs on the run's queue,
//! with no lock held, and answers flow-spec's `{ prUrl, prNumber,
//! branchName }`. A public repository waits on the person's answer.

use helmsmith_flow_spec::{PublishConfig, StepConfig};
use helmsmith_protocol::feedback::FeedbackStep;
use helmsmith_protocol::flow_run::{FlowRun, NeedsYouReason, StepDecision, StepState};
use helmsmith_protocol::ids::FlowRunId;
use serde_json::json;

use super::FlowStepRunner;
use crate::engine::{AttemptStatus, StepEvent, StepExit};
use crate::runs::{CopyDelivery, FlowRunError, FlowRuns};
use crate::FlowsError;

/// A publish step's own settings, read from its config.
struct Publish {
    repo: Option<String>,
    title: Option<String>,
    body: Option<String>,
    base: Option<String>,
    draft: bool,
}

/// The step's error `name` with `message`.
fn failed(name: &str, message: impl Into<String>) -> StepEvent {
    StepEvent::Exited(StepExit::Error {
        name: name.to_owned(),
        message: Some(message.into()),
    })
}

fn pull_request_failed(message: impl Into<String>) -> StepEvent {
    failed("PullRequestFailed", message)
}

/// `prNumber`: the address's last path segment when it is a whole number.
fn pr_number(url: &str) -> Option<u64> {
    url.trim_end_matches('/').rsplit('/').next()?.parse().ok()
}

/// What a delivery's refusal or failure ends the step with: the public
/// question waits on the person; a refused publication or push is
/// `PushRejected`; anything else `PullRequestFailed`, with its sentence.
fn delivery_failed(step: &str, repository: &str, e: FlowRunError) -> StepEvent {
    match e {
        FlowRunError::Flows(FlowsError::PublicNotAcknowledged(sentence)) => StepEvent::NeedsYou {
            reason: NeedsYouReason::PublicRepository,
            message: sentence.to_owned(),
        },
        FlowRunError::Flows(FlowsError::Unpublished(sentence)) => failed("PushRejected", sentence),
        FlowRunError::Flows(FlowsError::Step(failure)) if failure.step == FeedbackStep::Push => {
            failed("PushRejected", failure.message)
        }
        FlowRunError::Flows(FlowsError::Step(failure)) => pull_request_failed(failure.message),
        FlowRunError::InvalidRepository(_) => pull_request_failed(format!(
            "{step} names {repository}, which is not a repository of this run."
        )),
        other => pull_request_failed(other.to_string()),
    }
}

impl FlowStepRunner {
    /// Whether `config` is a publish step this runner runs.
    pub(super) fn publishes(config: &StepConfig) -> bool {
        matches!(
            config,
            StepConfig::Publish(PublishConfig::PushAndOpenPr { .. })
        )
    }

    /// The attempt's publication, then its report: `decision` is the
    /// person's answer to the public question, when asked. Made under the
    /// step's lock, and only while the attempt is still the step's live one
    /// (running, or, for an answer, still asking): a run stopped meanwhile
    /// pushes nothing.
    pub(super) async fn publish_work(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
        decision: Option<StepDecision>,
    ) {
        let lock = self.step_lock(run, step);
        let event = {
            let _held = lock.lock().await;
            let Some(live) = self.live(run, step).await else {
                return;
            };
            let asking = live.row.state == StepState::NeedsYou
                && live
                    .row
                    .needs_you
                    .as_ref()
                    .is_some_and(|n| n.reason == NeedsYouReason::PublicRepository);
            let waits = match decision {
                None => live.row.state == StepState::Running,
                Some(_) => asking,
            };
            if live.row.attempt != attempt || !waits {
                return;
            }
            self.publish_event(run, step, decision).await
        };
        if matches!(event, StepEvent::Exited(StepExit::Success { .. })) {
            tracing::info!(run_id = %run, attempt, "a step's work was published");
        }
        self.report(run, step, attempt, event).await;
    }

    /// What the publication ends with.
    async fn publish_event(
        &self,
        run: FlowRunId,
        step: &str,
        decision: Option<StepDecision>,
    ) -> StepEvent {
        let Some(runs) = self.exits.get().and_then(crate::runs::StepExits::runs) else {
            return pull_request_failed(format!("{step} could not reach its run."));
        };
        let Some(publish) = self.publish_of(run, step).await else {
            return pull_request_failed(format!("{step} could not read its settings."));
        };
        let view = match runs.get(run, false).await {
            Ok(view) => view,
            Err(e) => return pull_request_failed(e.to_string()),
        };
        let repository = match which_repository(&runs, &view, step, publish.repo.clone()).await {
            Ok(name) => name,
            Err(event) => return event,
        };
        if decision == Some(StepDecision::Reject) {
            return failed(
                "PushRejected",
                format!("You chose not to publish {repository}."),
            );
        }
        let delivery = CopyDelivery {
            repository: &repository,
            base: publish.base.as_deref(),
            title: publish.title.clone(),
            body: publish.body.clone(),
            draft: publish.draft,
            public_acknowledged: decision == Some(StepDecision::Approve),
        };
        match runs.deliver_copy(&view, delivery).await {
            Ok(url) => {
                let branch = view
                    .copies
                    .iter()
                    .find(|copy| copy.name == repository)
                    .map(|copy| copy.branch.clone());
                let output = json!({
                    "prUrl": url,
                    "prNumber": pr_number(&url),
                    "branchName": branch,
                });
                StepEvent::Exited(StepExit::Success {
                    output: output.to_string(),
                })
            }
            Err(e) => delivery_failed(step, &repository, e),
        }
    }

    /// A publish step's attempt after a restart: waiting on its public
    /// question, it still waits; else it was cut short and starts again (a
    /// pull request already open for the branch is answered again). `None`
    /// for any other step.
    pub(super) async fn publish_status(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
    ) -> Option<AttemptStatus> {
        let read = self.read_run(run).await?;
        if !Self::publishes(&read.node(step)?.config) {
            return None;
        }
        let row = read.row_of(step, attempt)?;
        Some(match &row.needs_you {
            Some(held) if row.state == StepState::NeedsYou => AttemptStatus::NeedsYou {
                reason: held.reason,
                message: held.message.clone(),
            },
            _ => AttemptStatus::NotStarted,
        })
    }

    /// The step's settings, from the run's flow.
    async fn publish_of(&self, run: FlowRunId, step: &str) -> Option<Publish> {
        let read = self.read_run(run).await?;
        match &read.node(step)?.config {
            StepConfig::Publish(PublishConfig::PushAndOpenPr {
                repo,
                title,
                body,
                base,
                draft,
            }) => Some(Publish {
                repo: repo.clone(),
                title: title.clone(),
                body: body.clone(),
                base: base.clone(),
                draft: draft.unwrap_or(true),
            }),
            _ => None,
        }
    }
}

/// The repository published: the step's `repo`, else the only working copy
/// whose branch has commits past its base.
async fn which_repository(
    runs: &FlowRuns,
    view: &FlowRun,
    step: &str,
    repo: Option<String>,
) -> Result<String, StepEvent> {
    if let Some(repo) = repo {
        return Ok(repo);
    }
    let changed = runs
        .changed_copies(view)
        .await
        .map_err(|e| pull_request_failed(e.to_string()))?;
    match changed.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(pull_request_failed(format!(
            "{step} found no repository of this run with commits to deliver."
        ))),
        many => Err(pull_request_failed(format!(
            "{step} names no repository, and this run changed more than one: {}.",
            many.join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pr_number_is_the_address_s_last_whole_number() {
        assert_eq!(pr_number("https://github.com/o/r/pull/7"), Some(7));
        assert_eq!(pr_number("https://github.com/o/r/pull/7/"), Some(7));
        assert_eq!(pr_number("https://github.com/o/r/pull/x7"), None);
        assert_eq!(pr_number("https://github.com/o/r/pull/-7"), None);
    }
}
