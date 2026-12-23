//! The Solo carrier of a `starting` run, after its row's commit and off every
//! lock: it frees a plain folder's idle last run, composes the message, makes
//! and sends the run's intent, and tidies the routine's runs past
//! `keep_runs`. Each change of the run's row is written only while the row is
//! still in the state the carrier read, then published. No log line holds a
//! label, a prompt, the message or a sentence: ids, states and fixed codes.

use helmsmith_intents_service::NewRoutineIntent;
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{IntentId, RoutineId};
use helmsmith_protocol::intent::RoutineRunOrigin;
use helmsmith_protocol::routine::{RoutineRun, RunReason, RunState};
use helmsmith_repositories_service::rows::repos::RepoRows;

use super::compose::{compose_message, run_slug, run_title};
use super::ports::{FolderHolder, RunParts, SoloStart};
use crate::error::RoutineError;
use crate::rows::{
    update_run_ended_unstarted_in, update_run_failed_after_started_in, update_run_from_in,
    RoutineRows, StoredRoutine,
};
use crate::service::RoutineService;
use crate::tick::NEWEST_INTENT_NAMING_RUN;

/// A run whose carrier failed on the store: a fixed sentence, never the
/// cause's detail.
pub(crate) const CARRIER_FAILED: &str =
    "couldn't start: the daemon could not read or write what it needed";
/// A run whose carrier stopped part way (a panic).
pub(crate) const CARRIER_STOPPED: &str = "couldn't start: its start stopped part way";
/// A run the watchdog ended: still `starting` after [`STARTING_AT_MOST`].
pub(crate) const STILL_STARTING: &str = "couldn't start: it was still starting after 10 minutes";
/// How long a run may stay `starting` before the watchdog ends it.
pub(crate) const STARTING_AT_MOST: chrono::TimeDelta = chrono::TimeDelta::minutes(10);

/// Writes `run` while its stored row is still in `from`, and publishes it;
/// the row as it now is (unchanged when the write lost to another).
pub(crate) async fn write_run(
    svc: &RoutineService,
    run: RoutineRun,
    from: RunState,
) -> Result<Option<RoutineRun>, StoreError> {
    let mut tx = svc.store().begin_write().await?;
    let written = update_run_from_in(&mut tx, &run, from).await?;
    tx.commit().await?;
    if !written {
        return Ok(None);
    }
    Ok(Some(changed(svc, run)))
}

/// A run's row written: logged by its ids, state and code, and published.
fn changed(svc: &RoutineService, run: RoutineRun) -> RoutineRun {
    tracing::info!(
        routine = %run.routine_id,
        run = %run.id,
        flow_type = ?run.flow_type,
        state = ?run.state,
        reason = run.reason_code.map_or("none", RunReason::as_str),
        "a routine's run changed"
    );
    svc.bus()
        .publish(EventKind::RoutineRunUpdated(Box::new(run.clone())));
    run
}

/// Ends `run`, still `starting`, whose carrier failed or never finished, in
/// one transaction of its own, which frees its slot: `started` with an
/// intent that names it already (as the settle at start does), else
/// `not_run` for `could_not_start` with `sentence`. Published; `None` when
/// the row was no longer `starting`.
pub(crate) async fn end_unstarted(
    svc: &RoutineService,
    run: &RoutineRun,
    sentence: &'static str,
) -> Result<Option<RoutineRun>, StoreError> {
    let mut tx = svc.store().begin_write().await?;
    let named: Option<String> = sqlx::query_scalar(NEWEST_INTENT_NAMING_RUN)
        .bind(run.id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
    let row = match named.and_then(|id| id.parse().ok()) {
        Some(intent) => RoutineRun {
            state: RunState::Started,
            intent_id: Some(intent),
            updated_at: svc.now(),
            ..run.clone()
        },
        None => RoutineRun {
            reason: Some(sentence.to_owned()),
            ..ended(run, RunState::NotRun, RunReason::CouldNotStart, svc)
        },
    };
    let written = update_run_from_in(&mut tx, &row, RunState::Starting).await?;
    tx.commit().await?;
    Ok(written.then(|| changed(svc, row)))
}

/// [`end_unstarted`], its failure logged by its class (the watchdog ends the
/// run then); the row as it now is.
async fn ended_unstarted(
    svc: &RoutineService,
    run: &RoutineRun,
    sentence: &'static str,
) -> RoutineRun {
    match end_unstarted(svc, run, sentence).await {
        Ok(row) => row.unwrap_or_else(|| run.clone()),
        Err(e) => {
            tracing::warn!(
                run = %run.id,
                class = e.class(),
                "a run that could not start could not be ended; the watchdog ends it"
            );
            run.clone()
        }
    }
}

/// `run` ended in `state` for `reason`, its sentence the reason's own.
fn ended(run: &RoutineRun, state: RunState, reason: RunReason, svc: &RoutineService) -> RoutineRun {
    RoutineRun {
        state,
        reason_code: Some(reason),
        reason: Some(reason.sentence().to_owned()),
        updated_at: svc.now(),
        ..run.clone()
    }
}

/// A `starting` run's carrier. `freeing` is its decision's: the idle run on
/// its plain folder to resolve first. Writes and publishes each change; the
/// row as it ends.
async fn carry(
    svc: &RoutineService,
    parts: &RunParts,
    run: RoutineRun,
    freeing: Option<IntentId>,
) -> RoutineRun {
    let id = run.id;
    let carried = carried(svc, parts, run.clone(), freeing).await;
    let row = match carried {
        Ok(row) => row,
        Err(e) => {
            tracing::warn!(
                run = %id,
                class = e.class(),
                "a routine's run could not be carried"
            );
            ended_unstarted(svc, &run, CARRIER_FAILED).await
        }
    };
    svc.bus().publish(EventKind::RoutinesChanged {});
    svc.recount().await;
    row
}

/// [`carry`] in a task of its own, watched: a carrier that panics ends its
/// run as [`end_unstarted`] does, at once. A carrier cancelled with the
/// daemon's tasks leaves its run to the settle at the next start.
pub(crate) async fn carry_watched(
    svc: &RoutineService,
    parts: &RunParts,
    run: RoutineRun,
    freeing: Option<IntentId>,
) -> RoutineRun {
    let (svc_c, parts_c, run_c) = (svc.clone(), parts.clone(), run.clone());
    let joined = parts
        .tasks
        .spawn(async move { carry(&svc_c, &parts_c, run_c, freeing).await })
        .await;
    match joined {
        Ok(row) => row,
        Err(e) if e.is_panic() => {
            // Never the panic's words: only that it panicked.
            tracing::warn!(run = %run.id, "a routine's run's carrier panicked");
            let row = ended_unstarted(svc, &run, CARRIER_STOPPED).await;
            svc.bus().publish(EventKind::RoutinesChanged {});
            svc.recount().await;
            row
        }
        Err(_) => {
            tracing::info!(
                run = %run.id,
                "a routine's run's carrier was cancelled; it is settled at the next start"
            );
            run
        }
    }
}

async fn carried(
    svc: &RoutineService,
    parts: &RunParts,
    run: RoutineRun,
    freeing: Option<IntentId>,
) -> Result<RoutineRun, StoreError> {
    let Some(routine) = svc.store().routine(run.routine_id).await? else {
        let gone = ended(&run, RunState::Failed, RunReason::RoutineDeleted, svc);
        return Ok(write_run(svc, gone, RunState::Starting)
            .await?
            .unwrap_or(run));
    };
    let repo = match routine.spec.repository {
        Some(repo) => svc.store().get_repo(repo).await?,
        None => None,
    };
    if let Some(refused) = document_kind(svc, &routine, &run).await? {
        return Ok(refused);
    }
    let plain = repo.as_ref().is_some_and(|r| r.is_plain());
    // 1. The plain folder's idle last run is resolved and its agent closed.
    if let (true, Some(freed), Some(repo)) = (plain, freeing, repo.as_ref()) {
        if let Some(stopped) = free_folder(svc, parts, &routine, &run, freed, repo.id).await? {
            return Ok(stopped);
        }
    }
    // 2. The message, by substitution.
    let schedule = routine.schedule();
    let now = svc.now();
    let last = svc
        .store()
        .last_started_at(routine.id, Some(run.id))
        .await?;
    let message = compose_message(&routine.spec.prompt, now, last, schedule.as_ref());
    // 3. The intent, made and sent.
    let Some(repo) = repo else {
        let gone = ended(&run, RunState::NotRun, RunReason::RepositoryGone, svc);
        return Ok(write_run(svc, gone, RunState::Starting)
            .await?
            .unwrap_or(run));
    };
    let new = NewRoutineIntent {
        origin: RoutineRunOrigin {
            run_id: run.id,
            routine_id: routine.id,
            label: routine.spec.label.clone(),
            automatic: run.automatic,
            records: vec![],
            record_count: 0,
            model: routine.spec.model.clone(),
            effort: routine.spec.effort,
        },
        title: run_title(&routine.spec.label, now, schedule.as_ref()),
        slug: run_slug(now, schedule.as_ref(), run.id),
        message,
        kind: routine.spec.kind,
        repo: repo.id,
        more_repos: routine.spec.more_repositories.clone(),
        program: routine.spec.program,
    };
    // 4. The run, by the answer.
    let next = answered(svc, parts, &run, parts.solo.make_and_send(new).await).await;
    let Some(written) = write_run(svc, next.clone(), RunState::Starting).await? else {
        return late(svc, run, next).await;
    };
    // 5. Elsewhere than a plain folder, the runs past `keep_runs` are tidied.
    // The run started whatever the tidy comes to: a tidy that fails is
    // logged and left for the next run's.
    if written.state == RunState::Started && !plain {
        if let Err(e) = tidy(svc, parts, &routine, written.id).await {
            tracing::warn!(
                run = %written.id,
                class = e.class(),
                "a routine's old runs could not be tidied"
            );
        }
    }
    Ok(written)
}

/// The run as its make-and-send `start` answered: `started` with its
/// intent, or `failed`. A refused intent (made, never started) is resolved
/// and keeps its own start error.
async fn answered(
    svc: &RoutineService,
    parts: &RunParts,
    run: &RoutineRun,
    start: SoloStart,
) -> RoutineRun {
    match start {
        SoloStart::Sent(intent) | SoloStart::Queued(intent) => RoutineRun {
            state: RunState::Started,
            intent_id: Some(intent.id),
            updated_at: svc.now(),
            ..run.clone()
        },
        SoloStart::NotMade => ended(run, RunState::Failed, RunReason::IntentNotMade, svc),
        SoloStart::Refused(intent) => {
            if let Err(e) = parts.solo.resolve_made(intent.id).await {
                tracing::warn!(run = %run.id, class = e.class(), "a refused run's intent could not be resolved");
            }
            RoutineRun {
                intent_id: Some(intent.id),
                ..ended(run, RunState::Failed, RunReason::SendRefused, svc)
            }
        }
    }
}

/// A routine of a document kind (saved before the save refused it) makes no
/// intent: its run fails at once, holding nothing. The row as it now is.
async fn document_kind(
    svc: &RoutineService,
    routine: &StoredRoutine,
    run: &RoutineRun,
) -> Result<Option<RoutineRun>, StoreError> {
    if !routine.spec.kind.is_document() {
        return Ok(None);
    }
    tracing::info!(run = %run.id, "a routine of a document kind runs no intent");
    let refused = ended(run, RunState::Failed, RunReason::IntentNotMade, svc);
    Ok(Some(
        write_run(svc, refused, RunState::Starting)
            .await?
            .unwrap_or_else(|| run.clone()),
    ))
}

/// The carrier's answer `next` lost to another write: when the watchdog
/// ended the run meanwhile and the carrier made its intent all the same,
/// the run is `started` with it, late, so no intent goes on unsaid. When the
/// watchdog found the intent made and wrote the run `started` with it, and
/// the carrier's Send then refused it, the run ends `failed` (a late
/// refusal). The row as it now is.
async fn late(
    svc: &RoutineService,
    run: RoutineRun,
    next: RoutineRun,
) -> Result<RoutineRun, StoreError> {
    if next.state == RunState::Failed {
        let mut tx = svc.store().begin_write().await?;
        let written = update_run_failed_after_started_in(&mut tx, &next).await?;
        tx.commit().await?;
        if !written {
            return Ok(run);
        }
        tracing::info!(run = %next.id, "a run the watchdog marked started was refused late");
        return Ok(changed(svc, next));
    }
    if next.state != RunState::Started {
        return Ok(run);
    }
    let mut tx = svc.store().begin_write().await?;
    let written = update_run_ended_unstarted_in(&mut tx, &next).await?;
    tx.commit().await?;
    if !written {
        return Ok(run);
    }
    tracing::info!(run = %next.id, "a run the watchdog ended started late");
    Ok(changed(svc, next))
}

/// Frees the plain folder of the idle run `freed` decided on: its agent began
/// a turn since, so this run waits (this routine's) or is not run (another
/// routine's); or it is resolved and its agent closed. `Some` when the run
/// ended here.
async fn free_folder(
    svc: &RoutineService,
    parts: &RunParts,
    routine: &StoredRoutine,
    run: &RoutineRun,
    freed: IntentId,
    repo: helmsmith_protocol::ids::RepoId,
) -> Result<Option<RoutineRun>, StoreError> {
    let solo = &parts.solo;
    let Some(FolderHolder::Routine {
        routine: holder,
        intent,
        agent,
    }) = solo.folder_holder(repo).await?
    else {
        return Ok(None);
    };
    if intent != freed {
        return Ok(None);
    }
    let stopped = if agent.is_some_and(|a| solo.turn_in_flight(a) || solo.waits_for_person(a)) {
        Some(busy_folder(run, holder, routine.id, svc))
    } else if let Err(code) = solo.resolve_and_close(freed, agent).await {
        tracing::info!(run = %run.id, reason = code, "the last run on the folder could not be resolved");
        Some(ended(
            run,
            RunState::Failed,
            RunReason::LastRunNotResolved,
            svc,
        ))
    } else {
        None
    };
    match stopped {
        Some(row) => Ok(Some(
            write_run(svc, row, RunState::Starting)
                .await?
                .unwrap_or_else(|| run.clone()),
        )),
        None => Ok(None),
    }
}

/// The run ends because the folder's holder began a turn after the decision.
fn busy_folder(
    run: &RoutineRun,
    holder: RoutineId,
    own: RoutineId,
    svc: &RoutineService,
) -> RoutineRun {
    if holder == own {
        ended(run, RunState::Skipped, RunReason::LastRunWorking, svc)
    } else {
        ended(run, RunState::NotRun, RunReason::FolderRoutine, svc)
    }
}

/// The routine's runs past its newest `keep_runs` started ones, whose agent
/// is idle (no turn in flight, not waiting for the person), are resolved and
/// their agents closed, keeping their worktrees. A refusal leaves the run for
/// the next tidy, logged by its code and the run's id.
async fn tidy(
    svc: &RoutineService,
    parts: &RunParts,
    routine: &StoredRoutine,
    started: helmsmith_protocol::ids::RoutineRunId,
) -> Result<(), StoreError> {
    let solo = &parts.solo;
    let past = svc
        .store()
        .runs_past(routine.id, routine.spec.keep_runs, started)
        .await?;
    for old in past {
        let Some(intent) = old.intent_id else {
            continue;
        };
        let agent = solo.intent_of(intent).await?.and_then(|read| read.agent);
        if agent.is_some_and(|a| solo.turn_in_flight(a) || solo.waits_for_person(a)) {
            continue;
        }
        if let Err(code) = solo.resolve_and_close(intent, agent).await {
            tracing::info!(run = %old.id, reason = code, "an old run was left open");
        }
    }
    Ok(())
}

impl RoutineService {
    /// Runs `started` whose intent is `Complete` (made, never sent: the
    /// daemon stopped between) are resolved, and `failed`, "the daemon
    /// stopped while this run was starting". Runs after 1a's settle, with the
    /// runs wired. Answers the rows changed, each published.
    ///
    /// # Errors
    ///
    /// [`RoutineError::Store`] on a store failure.
    pub async fn settle_runs_at_start(&self) -> Result<Vec<RoutineRun>, RoutineError> {
        let Some(parts) = self.run_parts() else {
            return Ok(Vec::new());
        };
        let mut changed = Vec::new();
        for run in self.store().started_and_unsent().await? {
            let Some(intent) = run.intent_id else {
                continue;
            };
            if let Err(e) = parts.solo.resolve_made(intent).await {
                tracing::warn!(run = %run.id, class = e.class(), "a run's unsent intent could not be resolved");
                continue;
            }
            let failed = ended(
                &run,
                RunState::Failed,
                RunReason::StoppedWhileStarting,
                self,
            );
            if let Some(row) = write_run(self, failed, RunState::Started).await? {
                changed.push(row);
            }
        }
        if !changed.is_empty() {
            tracing::info!(
                failed = changed.len(),
                "settled the routines' runs whose intent was never sent"
            );
            self.bus().publish(EventKind::RoutinesChanged {});
            self.recount().await;
        }
        Ok(changed)
    }
}
