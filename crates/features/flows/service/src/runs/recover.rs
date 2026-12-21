//! Runs taken up after the daemon starts again: every stop still owed sent
//! first, then every live run asked of its runner, each attempt as the
//! runner says, and what each run had made ready run; then whatever came
//! due while the daemon was down.

use helmsmith_protocol::flow_run::StepState;
use helmsmith_protocol::ids::FlowRunId;

use super::{FlowRunError, FlowRuns};
use crate::engine::{wake_of, Event};
use crate::rows::runs::FlowRunRows;

/// What a recovery did: the live runs it took up, the live runs this build
/// cannot read or could not take up (left as stored), and the stops it
/// sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recovered {
    pub runs: u32,
    pub unreadable: u32,
    pub stops_sent: u32,
}

/// What became of one live run.
enum TakenUp {
    Taken,
    Unreadable,
    /// It went between the listing and its reading.
    Gone,
}

impl FlowRuns {
    /// First sends every stop still owed (in live and ended runs alike,
    /// readable or not), clearing each once the runner's `stop` returns.
    /// Then takes up every live run: a run this build cannot read, or whose
    /// taking up fails, is left as it is stored (warned about, and counted
    /// apart), and the runs after it are still taken up; for every
    /// attempt that is `running` or `needs_you`, the runner's status
    /// decides, applied as one event; the steps the run had made ready run.
    /// Each run's wake comes from its stored deadlines and retries; then
    /// whatever is due by now is applied.
    ///
    /// # Errors
    ///
    /// `Store` when the stops owed or the live runs cannot be listed, or a
    /// stop sent cannot be marked.
    pub async fn recover(&self) -> Result<Recovered, FlowRunError> {
        let mut recovered = Recovered::default();
        let store = &self.parts().store;
        for (id, step, attempt) in store.owed_stops().await? {
            self.parts().runner.stop(id, &step, attempt).await;
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            store.clear_stop_owed(id, &step, attempt).await?;
            recovered.stops_sent = recovered.stops_sent.saturating_add(1);
        }
        for id in store.live_run_ids().await? {
            match self.take_up(id).await {
                Ok(TakenUp::Taken) => recovered.runs = recovered.runs.saturating_add(1),
                Ok(TakenUp::Unreadable) => {
                    recovered.unreadable = recovered.unreadable.saturating_add(1);
                }
                Ok(TakenUp::Gone) => {}
                // One run that fails is left as stored; the runs after it
                // are still taken up.
                Err(e) => {
                    tracing::warn!(run_id = %id, code = e.code(), "a live flow run could not be taken up");
                    recovered.unreadable = recovered.unreadable.saturating_add(1);
                }
            }
        }
        self.fire_due().await;
        Ok(recovered)
    }

    /// Takes up the live run `id`: its live attempts read under its lock,
    /// the runner asked of each with the lock released, then, under the
    /// lock again, each answer applied only to an attempt whose row is as it
    /// was read (an exit reported meanwhile wins).
    async fn take_up(&self, id: FlowRunId) -> Result<TakenUp, FlowRunError> {
        let asked: Vec<(String, u32, u64)> = {
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            match self.load(id).await {
                Ok(run) => run
                    .steps
                    .iter()
                    .filter(|r| matches!(r.state, StepState::Running | StepState::NeedsYou))
                    // An approval is the engine's own hold: the runner is not asked.
                    .filter(|r| !crate::engine::held_on_approval(r))
                    .map(|r| (r.step_id.clone(), r.attempt, r.version))
                    .collect(),
                Err(FlowRunError::RunUnreadable) => return Ok(TakenUp::Unreadable),
                Err(FlowRunError::RunNotFound(_)) => return Ok(TakenUp::Gone),
                Err(e) => return Err(e),
            }
        };
        let mut answers = Vec::with_capacity(asked.len());
        for (step, attempt, version) in asked {
            let status = self.parts().runner.status(id, &step, attempt).await;
            answers.push((step, attempt, version, status));
        }
        {
            let lock = self.lock_of(id);
            let _held = lock.lock().await;
            let run = match self.load(id).await {
                Ok(run) => run,
                Err(FlowRunError::RunUnreadable) => return Ok(TakenUp::Unreadable),
                Err(FlowRunError::RunNotFound(_)) => return Ok(TakenUp::Gone),
                Err(e) => return Err(e),
            };
            let statuses = answers
                .into_iter()
                .filter(|(step, attempt, version, _)| {
                    run.row_of(step, *attempt).map(|r| r.version) == Some(*version)
                })
                .map(|(step, attempt, _, status)| (step, attempt, status))
                .collect();
            self.set_wake(id, wake_of(&run));
            self.commit(run, Event::Recover(statuses)).await?;
        }
        self.deliver(id).await;
        Ok(TakenUp::Taken)
    }
}
