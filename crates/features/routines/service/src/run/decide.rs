//! Whether a routine's run starts now: the shared gate's checks, in the
//! design's order, the first refusal winning. Every check reads; the caller
//! holds the starts lock across the decision and its claim, and nothing here
//! takes it or writes an intent.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_kernel::store::StoreError;
use helmsmith_operations_service::GateRefusal;
use helmsmith_protocol::ids::{IntentId, RoutineId, RoutineRunId};
use helmsmith_protocol::intent::{FlowType, IntentState};
use helmsmith_protocol::prompt_operation::CapSetting;
use helmsmith_protocol::routine::{RoutineRun, RunReason, RunState, StartedBy, DEFAULT_RUNS_A_DAY};
use helmsmith_repositories_service::rows::repos::RepoRows;

use super::carry::carry_watched;
use super::ports::{FolderHolder, RunParts};
use crate::rows::{RoutineRows, StoredRoutine};
use crate::service::RoutineService;
use crate::tick::{Decision, DueRuns, DueStart, NotBuiltYet};

/// Who starts a run, which decides the checks it passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Starter {
    /// A due time found on time: every check.
    Schedule,
    /// A missed due time's catch-up: held at once, for a release.
    CatchUp,
    /// A held run's release: every check, its own row left out of overlap.
    Release,
    /// A person's Run now: the run can run, overlap, the caps and another
    /// routine on its folder only.
    Person,
}

/// A decision, the intent the run resolves first (an idle last run on its
/// plain folder), and whether its refusal holds every start alike.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Verdict {
    pub decision: Decision,
    pub freeing: Option<IntentId>,
    pub daemon_wide: bool,
}

impl Verdict {
    fn of(state: RunState, reason: RunReason, sentence: Option<String>) -> Verdict {
        Verdict {
            decision: Decision {
                state,
                reason: Some(reason),
                sentence,
            },
            freeing: None,
            daemon_wide: false,
        }
    }

    fn starting(freeing: Option<IntentId>) -> Verdict {
        Verdict {
            decision: Decision {
                state: RunState::Starting,
                reason: None,
                sentence: None,
            },
            freeing,
            daemon_wide: false,
        }
    }

    /// A gate's refusal as a run's row: held by `reason`, with the gate's own
    /// words.
    fn held_by(reason: RunReason, refused: GateRefusal) -> Verdict {
        Verdict {
            daemon_wide: refused.daemon_wide,
            ..Verdict::of(RunState::Held, reason, Some(refused.sentence))
        }
    }
}

/// The run's reason for a slot refusal's code.
fn slot_reason(code: &str) -> RunReason {
    match code {
        "alert_waits" => RunReason::AlertWaits,
        "queue_limit" => RunReason::QueueLimit,
        _ => RunReason::AtOnce,
    }
}

/// Steps 1 to 9 of the check order for `routine`, under the starts lock the
/// caller holds. `except` is a held run this decision is about (a release),
/// left out of overlap.
///
/// # Errors
///
/// The store's.
pub(crate) async fn decide(
    svc: &RoutineService,
    parts: &RunParts,
    routine: &StoredRoutine,
    starter: Starter,
    now: DateTime<Utc>,
    except: Option<RoutineRunId>,
) -> Result<Verdict, StoreError> {
    // A flow type this build does not run (only a later build's database
    // holds one: saving it is refused) never starts as Solo.
    if routine.spec.flow_type != FlowType::Solo {
        return Ok(Verdict::of(
            RunState::NotRun,
            RunReason::RoutineChanged,
            None,
        ));
    }
    if starter == Starter::CatchUp {
        return Ok(Verdict::of(RunState::Held, RunReason::CatchingUp, None));
    }
    if starter == Starter::Release {
        if !routine.enabled {
            return Ok(Verdict::of(
                RunState::NotRun,
                RunReason::RoutinePaused,
                None,
            ));
        }
        if !routine.is_kept_by_the_clock() {
            return Ok(Verdict::of(
                RunState::NotRun,
                RunReason::RoutineChanged,
                None,
            ));
        }
    }
    let gate = &parts.gate;
    let solo = &parts.solo;
    // 1. It can run at all: its repository is there, and on a plain folder no
    // intent of the person's own holds it.
    let repo = match routine.spec.repository {
        Some(id) => svc.store().get_repo(id).await?,
        None => None,
    };
    let Some(repo) = repo else {
        return Ok(Verdict::of(
            RunState::NotRun,
            RunReason::RepositoryGone,
            None,
        ));
    };
    let plain = repo.is_plain();
    let holder = if plain {
        solo.folder_holder(repo.id).await?
    } else {
        None
    };
    if holder == Some(FolderHolder::Person) {
        return Ok(Verdict::of(RunState::NotRun, RunReason::FolderYours, None));
    }
    // The idle run of a routine on this plain folder is resolved first.
    let freeing = match holder {
        Some(FolderHolder::Routine {
            intent,
            agent: idle,
            ..
        }) if !idle.is_some_and(|a| solo.turn_in_flight(a) || solo.waits_for_person(a)) => {
            Some(intent)
        }
        _ => None,
    };
    // 2. Overlap.
    if let Some(skipped) = overlap(svc, parts, routine, plain, except).await? {
        return Ok(skipped);
    }
    // 4. The routine's cap, then the day's 50.
    if let Some(refused) = caps(svc, parts, routine, now).await? {
        return Ok(refused);
    }
    if starter == Starter::Person {
        if let Some(busy) = another_routine_holds(svc, parts, routine, plain, holder).await? {
            return Ok(busy);
        }
        return Ok(Verdict::starting(freeing));
    }
    let program = match routine.spec.program {
        Some(program) => program,
        None => gate.default_program().await?,
    };
    // 5. The program's hold, a probing one included.
    if let Some(refused) = gate.program_refusal(program) {
        return Ok(Verdict::held_by(RunReason::ProgramHeld, refused));
    }
    // 6. The limits.
    if let Some(refused) = gate.limits_refusal(program, repo.id).await? {
        return Ok(Verdict::held_by(RunReason::LimitsHold, refused));
    }
    // 7. The slot.
    if let Some(refused) = gate.slot_refusal(now).await? {
        return Ok(Verdict::held_by(slot_reason(refused.code), refused));
    }
    // 8. Another routine's run on this plain folder: working, waiting for
    // the person, starting, or its intent queued.
    if let Some(busy) = another_routine_holds(svc, parts, routine, plain, holder).await? {
        return Ok(busy);
    }
    // 9. The queue's own start check, for the intent the run would make.
    if let Some(refused) = solo.queue_refusal(routine, freeing).await? {
        return Ok(Verdict::held_by(RunReason::QueueWaits, refused));
    }
    Ok(Verdict::starting(freeing))
}

/// Step 2: the newest live run starting or held, or started with its intent
/// queued or its agent's turn in flight; on a plain folder, the last run's
/// agent waiting for the person.
async fn overlap(
    svc: &RoutineService,
    parts: &RunParts,
    routine: &StoredRoutine,
    plain: bool,
    except: Option<RoutineRunId>,
) -> Result<Option<Verdict>, StoreError> {
    let solo = &parts.solo;
    let live = svc.store().live_runs(routine.id, except).await?;
    let skipped = |reason| Some(Verdict::of(RunState::Skipped, reason, None));
    if let Some(newest) = &live.newest {
        match newest.state {
            RunState::Starting | RunState::Held => return Ok(skipped(RunReason::LastRunWorking)),
            _ => {
                if let Some(intent) = newest.intent_id {
                    if let Some(read) = solo.intent_of(intent).await? {
                        if read.agent.is_some_and(|a| solo.turn_in_flight(a)) {
                            return Ok(skipped(RunReason::LastRunWorking));
                        }
                        if read.state == IntentState::Queued {
                            return Ok(skipped(RunReason::LastRunQueued));
                        }
                    }
                }
            }
        }
    }
    if plain {
        if let Some(intent) = live.last_started.and_then(|r| r.intent_id) {
            let waits = solo
                .intent_of(intent)
                .await?
                .filter(|read| read.agent_open)
                .and_then(|read| read.agent)
                .is_some_and(|a| solo.waits_for_person(a));
            if waits {
                return Ok(skipped(RunReason::LastRunWaiting));
            }
        }
    }
    Ok(None)
}

/// Step 4: the routine's own cap over the last 24 hours, then the day's 50.
async fn caps(
    svc: &RoutineService,
    parts: &RunParts,
    routine: &StoredRoutine,
    now: DateTime<Utc>,
) -> Result<Option<Verdict>, StoreError> {
    let cap = match routine.spec.runs_a_day {
        CapSetting::Default => Some(DEFAULT_RUNS_A_DAY),
        CapSetting::Limit(n) => Some(n),
        CapSetting::NoLimit => None,
    };
    if let Some(cap) = cap {
        let ran = svc
            .store()
            .started_since(Some(routine.id), now - TimeDelta::hours(24))
            .await?;
        if ran >= cap {
            let sentence =
                format!("this routine has run {cap} times in the last 24 hours, its cap");
            return Ok(Some(Verdict::of(
                RunState::NotRun,
                RunReason::RoutineCap,
                Some(sentence),
            )));
        }
    }
    if parts.gate.day_refusal(now).await?.is_some() {
        return Ok(Some(Verdict {
            daemon_wide: true,
            ..Verdict::of(RunState::NotRun, RunReason::DaemonCeiling, None)
        }));
    }
    Ok(None)
}

/// Step 8: another routine's run holds this plain folder, so this run is
/// held by the folder, a cause of its own (the release walk goes on past
/// it): the run whose intent is sent there works or waits for the person;
/// or a run of another routine on the folder is `starting` (its carrier
/// has not sent its intent yet), or its intent waits `Queued`. One plain
/// folder runs one routine's run at a time, decided here, never by a
/// queued intent holding a slot.
async fn another_routine_holds(
    svc: &RoutineService,
    parts: &RunParts,
    routine: &StoredRoutine,
    plain: bool,
    holder: Option<FolderHolder>,
) -> Result<Option<Verdict>, StoreError> {
    if !plain {
        return Ok(None);
    }
    if let Some(busy) = another_routine_works(parts, routine, holder) {
        return Ok(Some(busy));
    }
    let store = svc.store();
    let held = || Some(Verdict::of(RunState::Held, RunReason::FolderRoutine, None));
    for other in store.routines().await? {
        if other.id == routine.id || other.spec.repository != routine.spec.repository {
            continue;
        }
        if store.has_starting(other.id).await? {
            return Ok(held());
        }
        let last = store.live_runs(other.id, None).await?.last_started;
        if let Some(intent) = last.and_then(|r| r.intent_id) {
            let queued = parts
                .solo
                .intent_of(intent)
                .await?
                .is_some_and(|i| i.state == IntentState::Queued);
            if queued {
                return Ok(held());
            }
        }
    }
    Ok(None)
}

/// Another routine's run whose intent is sent on this plain folder works,
/// or waits for the person.
fn another_routine_works(
    parts: &RunParts,
    routine: &StoredRoutine,
    holder: Option<FolderHolder>,
) -> Option<Verdict> {
    let Some(FolderHolder::Routine {
        routine: other,
        agent: Some(agent),
        ..
    }) = holder
    else {
        return None;
    };
    let busy = parts.solo.turn_in_flight(agent) || parts.solo.waits_for_person(agent);
    (other != routine.id && busy)
        .then(|| Verdict::of(RunState::Held, RunReason::FolderRoutine, None))
}

/// The clock's due runs: each due time passes the shared gate. A catch-up is
/// held at once, for the release pass to start.
pub struct RoutineRuns {
    service: RoutineService,
    /// Each starting verdict's intent to free, by routine, from its decision
    /// to its commit.
    freeing: Mutex<HashMap<RoutineId, Option<IntentId>>>,
    /// The monotonic time of the last release.
    last_release: Mutex<Option<std::time::Duration>>,
    /// Whether a held row was left after the last pass that read them.
    pub(crate) held_left: AtomicBool,
}

impl RoutineRuns {
    pub fn new(service: RoutineService) -> RoutineRuns {
        RoutineRuns {
            service,
            freeing: Mutex::new(HashMap::new()),
            last_release: Mutex::new(None),
            held_left: AtomicBool::new(false),
        }
    }

    pub(crate) fn service(&self) -> &RoutineService {
        &self.service
    }

    pub(crate) fn last_release(&self) -> Option<std::time::Duration> {
        *self
            .last_release
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn set_last_release(&self, mono: std::time::Duration) {
        *self
            .last_release
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(mono);
    }

    /// The intent to free that `routine`'s starting verdict carried, taken.
    pub(crate) fn take_freeing(&self, routine: RoutineId) -> Option<IntentId> {
        self.freeing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&routine)
            .flatten()
    }
}

#[async_trait]
impl DueRuns for RoutineRuns {
    async fn prepare(
        &self,
        routine: &StoredRoutine,
        due: DueStart,
    ) -> Result<Decision, StoreError> {
        let Some(parts) = self.service.run_parts() else {
            return NotBuiltYet.prepare(routine, due).await;
        };
        let starter = match due.started_by {
            StartedBy::CatchUp => Starter::CatchUp,
            StartedBy::Schedule | StartedBy::Person => Starter::Schedule,
        };
        let verdict = decide(&self.service, parts, routine, starter, due.now, None).await?;
        if verdict.decision.state == RunState::Starting {
            self.freeing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(routine.id, verdict.freeing);
        }
        Ok(verdict.decision)
    }

    /// Each `starting` row's carrier goes on in the daemon's task scope,
    /// never awaited here: one slow start never stalls the clock.
    async fn committed(&self, runs: &[RoutineRun]) {
        if runs.iter().any(|r| r.state == RunState::Held) {
            self.held_left.store(true, Ordering::Relaxed);
        }
        let Some(parts) = self.service.run_parts() else {
            return;
        };
        for run in runs.iter().filter(|r| r.state == RunState::Starting) {
            let freeing = self.take_freeing(run.routine_id);
            let (svc, parts, run) = (self.service.clone(), parts.clone(), run.clone());
            parts.tasks.clone().spawn(async move {
                carry_watched(&svc, &parts, run, freeing).await;
            });
        }
    }

    async fn before_turns(&self, now: DateTime<Utc>) {
        self.bounds(now).await;
    }

    async fn release(&self, now: DateTime<Utc>, mono: std::time::Duration) {
        self.release_one(now, mono).await;
    }

    fn next_release(&self) -> Option<std::time::Duration> {
        let held = self.held_left.load(Ordering::Relaxed);
        self.last_release()
            .filter(|_| held)
            .map(|last| last + super::held::RELEASE_SPACING)
    }
}
