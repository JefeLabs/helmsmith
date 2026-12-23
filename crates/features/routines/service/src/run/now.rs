//! Run now and its preview. A person's run passes the first checks, overlap,
//! the routine's own cap and the day's 50, and another routine's run on its
//! folder, under the starts lock; it is never held and never counts in the
//! slot of 3. Its row is written `starting` under the lock, then the lock is
//! let go and its carrier runs, watched and awaited. A refusal writes no row.

use chrono::Utc;
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::intent::{FlowType, FlowTypeName};
use helmsmith_protocol::prompt_operation::CapSetting;
use helmsmith_protocol::routine::{
    RoutineField, RoutineRun, RunPreview, RunReason, RunState, StartedBy, DEFAULT_RUNS_A_DAY,
};

use super::carry::carry_watched;
use super::compose::compose_message;
use super::decide::{decide, Starter, Verdict};
use crate::error::RoutineError;
use crate::rows::{insert_run_in, RoutineRows, StoredRoutine};
use crate::rules::SOLO_ONLY;
use crate::service::RoutineService;

const REPOSITORY_GONE: &str = "This repository is not added to this runtime.";
const HELD: &str = "A run is waiting to start. Cancel it, or wait.";
const WORKING: &str = "The last run is still working.";
const QUEUED: &str = "The last run is waiting to start. Cancel it, or wait.";
const WAITING: &str = "The last run is waiting for your answer.";
const YOURS: &str = "Your own intent on this folder is not resolved yet.";
const ANOTHER: &str = "Another routine's run is using this folder.";
const CEILING: &str = "This daemon has started 50 routine runs and automatic operations in the \
                       last 24 hours, its ceiling.";

impl RoutineService {
    /// The routine `id` as stored, read here (not newer), and run Solo.
    async fn runnable(&self, id: RoutineId) -> Result<StoredRoutine, RoutineError> {
        let routine = self
            .store()
            .routine(id)
            .await?
            .ok_or(RoutineError::NotFound)?;
        if routine.newer {
            return Err(RoutineError::Newer);
        }
        if routine.spec.flow_type != FlowType::Solo {
            return Err(RoutineError::bad(RoutineField::FlowType, SOLO_ONLY));
        }
        Ok(routine)
    }

    /// What a run of `id` would be given now: its message, its repositories,
    /// where its agent would work, and its records. Takes no lock and writes
    /// nothing.
    ///
    /// # Errors
    ///
    /// `NotFound`, `Newer`, `RunsUnavailable`, a repository gone (`Bad`), or
    /// the store's.
    pub async fn preview_run(&self, id: RoutineId) -> Result<RunPreview, RoutineError> {
        let parts = self.run_parts().ok_or(RoutineError::RunsUnavailable)?;
        let routine = self.runnable(id).await?;
        let repository = routine
            .spec
            .repository
            .ok_or_else(|| RoutineError::bad(RoutineField::Repository, REPOSITORY_GONE))?;
        let last = self.store().last_started_at(routine.id, None).await?;
        let schedule = routine.schedule();
        Ok(RunPreview {
            message: compose_message(&routine.spec.prompt, self.now(), last, schedule.as_ref()),
            repository,
            more_repositories: routine.spec.more_repositories.clone(),
            place: parts.solo.place_of(&routine).await?,
            records: 0,
            left_out: 0,
        })
    }

    /// Runs `id` now, for a person: the checks and the `starting` row under
    /// the starts lock, then the carrier off it, awaited. Allowed on a paused
    /// routine.
    ///
    /// # Errors
    ///
    /// `NotFound`, `Newer`, `RunsUnavailable`; `Bad` (its repository gone),
    /// `Working` (a run waiting or working, or the folder held), `Cap` (its
    /// own cap, or the day's 50); the store's.
    pub async fn run_now(&self, id: RoutineId) -> Result<RoutineRun, RoutineError> {
        let parts = self.run_parts().ok_or(RoutineError::RunsUnavailable)?;
        let routine = self.runnable(id).await?;
        let (row, freeing) = {
            let starts = parts.gate.starts();
            let _held = starts.lock().await;
            let now = self.now();
            let verdict = decide(self, parts, &routine, Starter::Person, now, None).await?;
            if verdict.decision.state != RunState::Starting {
                return Err(self.refusal_of(&routine, &verdict).await?);
            }
            let row = person_row(&routine, now);
            let mut tx = self.store().begin_write().await?;
            insert_run_in(&mut tx, &row).await?;
            tx.commit().await.map_err(StoreError::from)?;
            tracing::info!(
                routine = %row.routine_id,
                run = %row.id,
                flow_type = ?row.flow_type,
                "a routine was run by hand"
            );
            self.bus()
                .publish(EventKind::RoutineRunUpdated(Box::new(row.clone())));
            (row, verdict.freeing)
        };
        Ok(carry_watched(self, parts, row, freeing).await)
    }

    /// A person's refusal for a decision that does not start.
    async fn refusal_of(
        &self,
        routine: &StoredRoutine,
        verdict: &Verdict,
    ) -> Result<RoutineError, StoreError> {
        let working = |sentence: &str| RoutineError::Working(sentence.to_owned());
        Ok(match verdict.decision.reason {
            Some(RunReason::RepositoryGone) => {
                RoutineError::bad(RoutineField::Repository, REPOSITORY_GONE)
            }
            Some(RunReason::FolderYours) => working(YOURS),
            Some(RunReason::FolderRoutine) => working(ANOTHER),
            Some(RunReason::LastRunQueued) => working(QUEUED),
            Some(RunReason::LastRunWaiting) => working(WAITING),
            Some(RunReason::LastRunWorking) => {
                let newest = self.store().live_runs(routine.id, None).await?.newest;
                if newest.is_some_and(|r| r.state == RunState::Held) {
                    working(HELD)
                } else {
                    working(WORKING)
                }
            }
            Some(RunReason::RoutineCap) => {
                let cap = match routine.spec.runs_a_day {
                    CapSetting::Limit(n) => n,
                    CapSetting::Default | CapSetting::NoLimit => DEFAULT_RUNS_A_DAY,
                };
                RoutineError::Cap {
                    message: format!("{} has run {cap} times today, its cap.", routine.spec.label),
                    own: true,
                }
            }
            Some(RunReason::DaemonCeiling) => RoutineError::Cap {
                message: CEILING.to_owned(),
                own: false,
            },
            _ => working(WORKING),
        })
    }
}

/// A person's run of `routine`, `starting` from `now`.
fn person_row(routine: &StoredRoutine, now: chrono::DateTime<Utc>) -> RoutineRun {
    RoutineRun {
        id: RoutineRunId::new(),
        routine_id: routine.id,
        label: routine.spec.label.clone(),
        flow_type: routine.spec.flow_type.name().unwrap_or(FlowTypeName::Solo),
        started_by: StartedBy::Person,
        automatic: false,
        state: RunState::Starting,
        due_at: None,
        started_at: Some(now),
        first_missed: None,
        missed_count: 0,
        intent_id: None,
        flow_run_id: None,
        flow_revision: None,
        goal_id: None,
        message_id: None,
        record_count: 0,
        left_out: 0,
        reason_code: None,
        reason: None,
        created_at: now,
        updated_at: now,
    }
}
