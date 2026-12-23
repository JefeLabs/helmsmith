//! Held runs wait in the routine clock: each tick that is not a wake first
//! ends the held runs past their bound (and the queued runs past theirs),
//! then releases at most one held run, oldest first, at most one every
//! [`RELEASE_SPACING`] of monotonic time. Neither pass hands a row back to
//! the tick: each writes, publishes and counts its own. No intents lock is
//! ever taken while the starts lock is held: what needs both reads under
//! the starts lock, lets it go, then writes each run with a conditional
//! update.

use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_intents_service::Withdrawn;
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_protocol::routine::{RoutineRun, RunReason, RunState};

use super::carry::{carry_watched, end_unstarted, write_run, STARTING_AT_MOST, STILL_STARTING};
use super::decide::{decide, RoutineRuns, Starter};
use super::ports::RunParts;
use crate::error::RoutineError;
use crate::rows::{claim_held_in, RoutineRows};
use crate::service::RoutineService;
use crate::tick::held_bound;

/// At most one held run is released daemon-wide in this much monotonic time.
pub const RELEASE_SPACING: Duration = Duration::from_secs(30);

/// `run` ended `state` for `reason` at `now`; its sentence `sentence`, else
/// the reason's own.
fn ending(
    run: &RoutineRun,
    state: RunState,
    reason: RunReason,
    sentence: Option<String>,
    now: DateTime<Utc>,
) -> RoutineRun {
    RoutineRun {
        state,
        reason_code: Some(reason),
        reason: sentence.or_else(|| Some(reason.sentence().to_owned())),
        updated_at: now,
        ..run.clone()
    }
}

/// What a queued run past its bound comes to, once withdrawn.
enum QueuedEnd {
    Ended,
    Gone,
}

impl RoutineRuns {
    /// The bounds: under the starts lock, every held row whose routine is
    /// gone, paused, changed or past the held row's bound ends `not_run`;
    /// every run still `starting` after [`STARTING_AT_MOST`] is ended as a
    /// carrier that failed is (the watchdog); the
    /// queued runs past their bound and the runs whose queued intent a
    /// person resolved are read. Then, with no lock of the routines, each
    /// queued one is withdrawn and resolved in one step, and each run is
    /// written only while it is still `started`.
    pub(crate) async fn bounds(&self, now: DateTime<Utc>) {
        let svc = self.service();
        let Some(parts) = svc.run_parts() else {
            return;
        };
        let read = {
            let starts = parts.gate.starts();
            let _held = starts.lock().await;
            self.end_held(svc, now).await
        };
        let (mut written, queued, dropped) = match read {
            Ok(read) => read,
            Err(e) => {
                tracing::warn!(class = e.class(), "the held runs' bounds could not be read");
                return;
            }
        };
        for (run, ended) in self.withdraw_past(parts, queued).await {
            let row = match ended {
                QueuedEnd::Ended => {
                    ending(&run, RunState::NotRun, RunReason::QueuedTooLong, None, now)
                }
                QueuedEnd::Gone => ending(
                    &run,
                    RunState::Failed,
                    RunReason::StoppedWhileStarting,
                    None,
                    now,
                ),
            };
            written.extend(write_logged(svc, row, RunState::Started).await);
        }
        for run in dropped {
            let row = ending(&run, RunState::NotRun, RunReason::Cancelled, None, now);
            written.extend(write_logged(svc, row, RunState::Started).await);
        }
        self.after_pass(svc, &written).await;
    }

    /// Under the starts lock: the held rows that end now, written; the
    /// automatic queued runs past their bound; the runs a person dropped.
    async fn end_held(
        &self,
        svc: &RoutineService,
        now: DateTime<Utc>,
    ) -> Result<(Vec<RoutineRun>, Vec<RoutineRun>, Vec<RoutineRun>), StoreError> {
        let store = svc.store();
        let mut written = Vec::new();
        for run in store.held_runs().await? {
            let routine = store.routine(run.routine_id).await?;
            let row = match &routine {
                None => Some(ending(
                    &run,
                    RunState::NotRun,
                    RunReason::RoutineDeleted,
                    None,
                    now,
                )),
                Some(r) if !r.enabled => Some(ending(
                    &run,
                    RunState::NotRun,
                    RunReason::RoutinePaused,
                    None,
                    now,
                )),
                Some(r) if !r.is_kept_by_the_clock() => Some(ending(
                    &run,
                    RunState::NotRun,
                    RunReason::RoutineChanged,
                    None,
                    now,
                )),
                Some(r) => run
                    .due_at
                    .filter(|due| held_bound(r.schedule().as_ref(), *due) <= now)
                    .map(|_| {
                        let kept = run.reason.clone();
                        ending(&run, RunState::NotRun, RunReason::HeldTooLong, kept, now)
                    }),
            };
            if let Some(row) = row {
                written.extend(write_run(svc, row, RunState::Held).await?);
            }
        }
        // The watchdog: a run still `starting` this long never waits for a
        // daemon restart to give its slot back.
        for run in store.starting_since(now - STARTING_AT_MOST).await? {
            tracing::warn!(run = %run.id, "a routine's run was still starting; the watchdog ends it");
            written.extend(end_unstarted(svc, &run, STILL_STARTING).await?);
        }
        let mut queued = Vec::new();
        for run in store.started_and_queued(true).await? {
            let Some(due) = run.due_at else {
                continue;
            };
            let schedule = store
                .routine(run.routine_id)
                .await?
                .and_then(|r| r.schedule());
            if held_bound(schedule.as_ref(), due) <= now {
                queued.push(run);
            }
        }
        let dropped = store.started_and_dropped().await?;
        self.held_left
            .store(!store.held_runs().await?.is_empty(), Ordering::Relaxed);
        Ok((written, queued, dropped))
    }

    /// Each queued run's intent withdrawn and resolved, off the starts lock.
    /// A run whose intent started first (or was resolved) is left out.
    async fn withdraw_past(
        &self,
        parts: &RunParts,
        queued: Vec<RoutineRun>,
    ) -> Vec<(RoutineRun, QueuedEnd)> {
        let mut ended = Vec::new();
        for run in queued {
            let Some(intent) = run.intent_id else {
                continue;
            };
            match parts.solo.withdraw_and_resolve(intent).await {
                Ok(Withdrawn::Ended(_)) => ended.push((run, QueuedEnd::Ended)),
                Ok(Withdrawn::Gone) => ended.push((run, QueuedEnd::Gone)),
                Ok(Withdrawn::NotWaiting(_)) => {}
                Err(e) => {
                    tracing::warn!(run = %run.id, class = e.class(), "a queued run's intent could not be withdrawn");
                }
            }
        }
        ended
    }

    /// One release at most: under the starts lock, the held rows oldest
    /// first, each decided again; the first that may start is claimed, its
    /// carrier spawned off the lock, and the walk stops. A refusal that holds
    /// every start stops the walk; one of the row's own goes on to the next.
    pub(crate) async fn release_one(&self, now: DateTime<Utc>, mono: Duration) {
        let svc = self.service();
        let Some(parts) = svc.run_parts() else {
            return;
        };
        let spaced = self
            .last_release()
            .is_some_and(|last| mono.saturating_sub(last) < RELEASE_SPACING);
        if spaced {
            return;
        }
        let walked = {
            let starts = parts.gate.starts();
            let _held = starts.lock().await;
            self.walk(svc, parts, now).await
        };
        match walked {
            Ok((written, claimed)) => {
                if let Some((run, freeing)) = claimed {
                    self.set_last_release(mono);
                    let (svc_c, parts_c) = (svc.clone(), parts.clone());
                    parts.tasks.spawn(async move {
                        carry_watched(&svc_c, &parts_c, run, freeing).await;
                    });
                }
                self.after_pass(svc, &written).await;
            }
            Err(e) => tracing::warn!(class = e.class(), "the held runs could not be released"),
        }
    }

    /// The release's walk, under the starts lock: the rows it wrote, and the
    /// run it claimed with the intent its carrier frees first.
    async fn walk(
        &self,
        svc: &RoutineService,
        parts: &RunParts,
        now: DateTime<Utc>,
    ) -> Result<
        (
            Vec<RoutineRun>,
            Option<(RoutineRun, Option<helmsmith_protocol::ids::IntentId>)>,
        ),
        StoreError,
    > {
        let store = svc.store();
        let mut written = Vec::new();
        let held = store.held_runs().await?;
        let mut left = held.len();
        for run in held {
            let Some(routine) = store.routine(run.routine_id).await? else {
                // Gone: the bounds end it.
                continue;
            };
            let verdict = decide(svc, parts, &routine, Starter::Release, now, Some(run.id)).await?;
            let decision = verdict.decision;
            match decision.state {
                RunState::Starting => {
                    if let Some(claimed) = claim(svc, &run, now).await? {
                        left -= 1;
                        written.push(claimed.clone());
                        self.held_left.store(left > 0, Ordering::Relaxed);
                        return Ok((written, Some((claimed, verdict.freeing))));
                    }
                }
                RunState::Held => {
                    let sentence = decision
                        .sentence
                        .clone()
                        .or_else(|| decision.reason.map(|r| r.sentence().to_owned()));
                    if run.reason_code != decision.reason || run.reason != sentence {
                        let row = RoutineRun {
                            reason_code: decision.reason,
                            reason: sentence,
                            updated_at: now,
                            ..run.clone()
                        };
                        written.extend(write_run(svc, row, RunState::Held).await?);
                    }
                    if verdict.daemon_wide {
                        break;
                    }
                }
                state => {
                    let reason = decision.reason.unwrap_or(RunReason::HeldTooLong);
                    let row = ending(&run, state, reason, decision.sentence.clone(), now);
                    if write_run(svc, row.clone(), RunState::Held).await?.is_some() {
                        left -= 1;
                        written.push(row);
                    }
                    if reason == RunReason::DaemonCeiling {
                        break;
                    }
                }
            }
        }
        self.held_left.store(left > 0, Ordering::Relaxed);
        Ok((written, None))
    }

    /// After a pass: one `routines_changed` when it wrote, and the count.
    async fn after_pass(&self, svc: &RoutineService, written: &[RoutineRun]) {
        if !written.is_empty() {
            svc.bus().publish(EventKind::RoutinesChanged {});
        }
        svc.recount().await;
    }
}

/// The held `run` claimed `starting` from `now`, in one transaction, while
/// it is held and its routine is enabled and read here; published.
async fn claim(
    svc: &RoutineService,
    run: &RoutineRun,
    now: DateTime<Utc>,
) -> Result<Option<RoutineRun>, StoreError> {
    let mut tx = svc.store().begin_write().await?;
    let claimed = claim_held_in(&mut tx, run.id, now).await?;
    tx.commit().await?;
    if !claimed {
        return Ok(None);
    }
    let row = RoutineRun {
        state: RunState::Starting,
        started_at: Some(now),
        updated_at: now,
        ..run.clone()
    };
    tracing::info!(
        routine = %row.routine_id,
        run = %row.id,
        flow_type = ?row.flow_type,
        "a held routine run was released"
    );
    svc.bus()
        .publish(EventKind::RoutineRunUpdated(Box::new(row.clone())));
    Ok(Some(row))
}

/// [`write_run`], a failure logged by its class.
async fn write_logged(svc: &RoutineService, row: RoutineRun, from: RunState) -> Option<RoutineRun> {
    let id = row.id;
    match write_run(svc, row, from).await {
        Ok(written) => written,
        Err(e) => {
            tracing::warn!(run = %id, class = e.class(), "a run's end could not be written");
            None
        }
    }
}

impl RoutineService {
    /// Ends a run waiting to start: a `held` one, or a `started` one whose
    /// intent is still `Queued` (a Run now's or an automatic one's), which is
    /// withdrawn and resolved in one step. It becomes `not_run`, "cancelled
    /// by you". Takes no starts lock.
    ///
    /// # Errors
    ///
    /// [`RoutineError::RunNotFound`] for no such run of the routine;
    /// [`RoutineError::RunNotHeld`] for a run not waiting to start, or one
    /// whose intent started first; [`RoutineError::RunsUnavailable`] with no
    /// runs wired; [`RoutineError::Store`] on a store failure.
    pub async fn cancel_run(
        &self,
        routine: RoutineId,
        run: RoutineRunId,
    ) -> Result<RoutineRun, RoutineError> {
        let parts = self.run_parts().ok_or(RoutineError::RunsUnavailable)?;
        let row = self
            .store()
            .run(routine, run)
            .await?
            .ok_or(RoutineError::RunNotFound)?;
        let now = self.now();
        let cancelled =
            |row: &RoutineRun| ending(row, RunState::NotRun, RunReason::Cancelled, None, now);
        let written = match row.state {
            RunState::Held => write_run(self, cancelled(&row), RunState::Held).await?,
            RunState::Started => {
                let Some(intent) = row.intent_id else {
                    return Err(RoutineError::RunNotHeld);
                };
                let queued = parts
                    .solo
                    .intent_of(intent)
                    .await?
                    .is_some_and(|i| i.state == IntentState::Queued);
                if !queued {
                    return Err(RoutineError::RunNotHeld);
                }
                match parts.solo.withdraw_and_resolve(intent).await? {
                    Withdrawn::Ended(_) => {
                        write_run(self, cancelled(&row), RunState::Started).await?
                    }
                    Withdrawn::NotWaiting(_) | Withdrawn::Gone => None,
                }
            }
            _ => None,
        };
        let written = written.ok_or(RoutineError::RunNotHeld)?;
        self.bus().publish(EventKind::RoutinesChanged {});
        self.recount().await;
        Ok(written)
    }
}
