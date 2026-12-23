//! Fakes of a run's ports, for the routines' own tests and the daemon's route
//! tests: a gate whose refusals the test sets and whose slot counts the
//! store's runs, and Solo runs whose intents and agents live in maps.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_intents_service::{NewRoutineIntent, Withdrawn};
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_operations_service::GateRefusal;
use helmsmith_protocol::agent::{AgentProgram, Isolation};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId, RoutineId};
use helmsmith_protocol::intent::{
    Content, Intent, IntentOrigin, IntentState, Phase, RoutineRunOrigin, Seed, SeedSource,
};
use helmsmith_protocol::prompt_operation::AUTOMATIC_AT_ONCE;
use tokio::sync::Semaphore;

use super::ports::{FolderHolder, RunGate, RunIntent, SoloRuns, SoloStart};
use crate::rows::{RoutineRows, StoredRoutine};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A refusal of the gate's, by its real code.
pub fn refusal(code: &'static str, sentence: &str, daemon_wide: bool) -> GateRefusal {
    GateRefusal {
        code,
        sentence: sentence.to_owned(),
        daemon_wide,
    }
}

/// The gate, with refusals the test sets. Its slot counts the store's
/// automatic runs as the daemon's does (starting, started with a queued
/// intent, started with a turn in flight), plus `operations` of the
/// operations' own, against 3; while `alert_waits`, a routine's run never
/// takes the last free slot. Its day counts the store's runs, by hand
/// included, against 50.
pub struct FakeGate {
    starts: Arc<tokio::sync::Mutex<()>>,
    pub program: Mutex<Option<GateRefusal>>,
    /// A hold of one program only.
    pub program_only: Mutex<Option<(AgentProgram, GateRefusal)>>,
    pub limits: Mutex<Option<GateRefusal>>,
    pub slot: Mutex<Option<GateRefusal>>,
    pub day: Mutex<Option<GateRefusal>>,
    pub operations: AtomicU32,
    pub alert_waits: AtomicBool,
    counted: Mutex<Option<(Store, Arc<FakeSolo>)>>,
    calls: AtomicUsize,
}

impl FakeGate {
    pub fn new() -> Arc<FakeGate> {
        Arc::new(FakeGate {
            starts: Arc::new(tokio::sync::Mutex::new(())),
            program: Mutex::new(None),
            program_only: Mutex::new(None),
            limits: Mutex::new(None),
            slot: Mutex::new(None),
            day: Mutex::new(None),
            operations: AtomicU32::new(0),
            alert_waits: AtomicBool::new(false),
            counted: Mutex::new(None),
            calls: AtomicUsize::new(0),
        })
    }

    /// The starts lock, as the clock and Run now take it.
    pub fn starts_lock(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.starts)
    }

    /// The slot and the day are counted from `store`'s runs, the turns in
    /// flight from `solo`.
    pub fn count_from(&self, store: Store, solo: Arc<FakeSolo>) {
        *lock(&self.counted) = Some((store, solo));
    }

    /// How many of its checks were asked.
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    pub fn set(&self, which: &Mutex<Option<GateRefusal>>, refused: Option<GateRefusal>) {
        *lock(which) = refused;
    }

    fn asked(&self) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }

    fn counted(&self) -> Option<(Store, Arc<FakeSolo>)> {
        lock(&self.counted).clone()
    }
}

/// The automatic runs holding the slot: starting, started with a queued
/// intent, or started in the last 24 hours with a turn in flight.
async fn in_slot(store: &Store, solo: &FakeSolo, now: DateTime<Utc>) -> Result<u32, StoreError> {
    let starting = store.automatic_starting().await?;
    let queued = u32::try_from(store.started_and_queued(true).await?.len()).unwrap_or(u32::MAX);
    let mut working = 0u32;
    for intent in store
        .automatic_started_intents(now - TimeDelta::hours(24))
        .await?
    {
        let read = solo.intent_of(intent).await?;
        if read
            .and_then(|i| i.agent)
            .is_some_and(|a| solo.turn_in_flight(a))
        {
            working += 1;
        }
    }
    Ok(starting.saturating_add(queued).saturating_add(working))
}

#[async_trait]
impl RunGate for FakeGate {
    fn starts(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.starts)
    }

    async fn default_program(&self) -> Result<AgentProgram, StoreError> {
        self.asked();
        Ok(AgentProgram::ClaudeCode)
    }

    fn program_refusal(&self, program: AgentProgram) -> Option<GateRefusal> {
        self.asked();
        let only = lock(&self.program_only)
            .clone()
            .filter(|(held, _)| *held == program)
            .map(|(_, refused)| refused);
        only.or_else(|| lock(&self.program).clone())
    }

    async fn limits_refusal(
        &self,
        _program: AgentProgram,
        _repo: RepoId,
    ) -> Result<Option<GateRefusal>, StoreError> {
        self.asked();
        Ok(lock(&self.limits).clone())
    }

    async fn slot_refusal(&self, now: DateTime<Utc>) -> Result<Option<GateRefusal>, StoreError> {
        self.asked();
        if let Some(refused) = lock(&self.slot).clone() {
            return Ok(Some(refused));
        }
        let Some((store, solo)) = self.counted() else {
            return Ok(None);
        };
        let used = in_slot(&store, &solo, now)
            .await?
            .saturating_add(self.operations.load(Ordering::SeqCst));
        if used >= AUTOMATIC_AT_ONCE {
            return Ok(Some(refusal(
                "automatic_at_once",
                "3 automatic runs are already starting or working on this daemon, the most it \
                 runs at once",
                true,
            )));
        }
        if self.alert_waits.load(Ordering::SeqCst) && used.saturating_add(1) >= AUTOMATIC_AT_ONCE {
            return Ok(Some(refusal(
                "alert_waits",
                "an alert's operation waits for the next free slot of the 3 automatic runs at \
                 once",
                true,
            )));
        }
        Ok(None)
    }

    async fn day_refusal(&self, now: DateTime<Utc>) -> Result<Option<GateRefusal>, StoreError> {
        self.asked();
        if let Some(refused) = lock(&self.day).clone() {
            return Ok(Some(refused));
        }
        let Some((store, _)) = self.counted() else {
            return Ok(None);
        };
        let started = store
            .started_since(None, now - TimeDelta::hours(24))
            .await?;
        Ok((started >= 50).then(|| {
            refusal(
                "automatic_ceiling",
                "this daemon already started 50 automatic runs in the last 24 hours, the most it \
                 starts",
                true,
            )
        }))
    }
}

/// What a Solo port was asked to do.
#[derive(Debug, Clone, PartialEq)]
pub enum SoloCall {
    MakeAndSend {
        origin: RoutineRunOrigin,
        title: String,
        slug: String,
        message: String,
        repo: RepoId,
    },
    WithdrawAndResolve(IntentId),
    ResolveMade(IntentId),
    ResolveAndClose(IntentId, Option<AgentId>),
}

/// How the fake answers a make-and-send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendAnswer {
    Sent,
    Queued,
    NotMade,
    Refused,
}

/// Solo runs over intents and agents kept in maps. Every call that writes an
/// intent checks that the starts lock it is given is free: nothing under
/// that lock ever writes an intent.
pub struct FakeSolo {
    starts: Mutex<Option<Arc<tokio::sync::Mutex<()>>>>,
    intents: Mutex<HashMap<IntentId, Intent>>,
    closed: Mutex<HashSet<AgentId>>,
    turns: Mutex<HashSet<AgentId>>,
    waiting: Mutex<HashSet<AgentId>>,
    holders: Mutex<HashMap<RepoId, FolderHolder>>,
    pub queue: Mutex<Option<GateRefusal>>,
    pub answer: Mutex<SendAnswer>,
    pub withdraw_answer: Mutex<Option<WithdrawAnswer>>,
    pub close_refusal: Mutex<Option<&'static str>>,
    /// While set, a make-and-send waits for one of its permits.
    make_gate: Mutex<Option<Arc<Semaphore>>>,
    /// While set, a withdraw waits for one of its permits.
    withdraw_gate: Mutex<Option<Arc<Semaphore>>>,
    calls: Mutex<Vec<SoloCall>>,
    lock_breaches: AtomicUsize,
    /// When set, a sent intent and its agent are written here too, so the
    /// store's joins see them.
    store: Mutex<Option<Store>>,
    /// While set, a sent intent's agent has a turn in flight from the start.
    pub new_turns: AtomicBool,
    /// Run once in the next queue check, between a release's decision and its
    /// claim: a statement on the store.
    on_queue: Mutex<Option<(Store, &'static str)>>,
    /// While set, the next folder read made off the starts lock (a
    /// carrier's) fails, once.
    pub fail_holder_off_lock: AtomicBool,
    /// While set, the next intent read made off the starts lock (a
    /// carrier's tidy) fails, once.
    pub fail_intent_of_off_lock: AtomicBool,
    /// While set, a make-and-send panics.
    pub panic_make: AtomicBool,
    /// The id the next make-and-send gives its intent.
    next_id: Mutex<Option<IntentId>>,
    /// How long each intent read takes, while set.
    pub intent_of_delay: Mutex<Option<std::time::Duration>>,
    /// How many intents were read.
    pub intent_reads: AtomicUsize,
}

/// An answer a withdraw gives whatever the intent is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WithdrawAnswer {
    NotWaiting,
    Gone,
}

impl FakeSolo {
    pub fn new() -> Arc<FakeSolo> {
        Arc::new(FakeSolo {
            starts: Mutex::new(None),
            intents: Mutex::new(HashMap::new()),
            closed: Mutex::new(HashSet::new()),
            turns: Mutex::new(HashSet::new()),
            waiting: Mutex::new(HashSet::new()),
            holders: Mutex::new(HashMap::new()),
            queue: Mutex::new(None),
            answer: Mutex::new(SendAnswer::Sent),
            withdraw_answer: Mutex::new(None),
            close_refusal: Mutex::new(None),
            make_gate: Mutex::new(None),
            withdraw_gate: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            lock_breaches: AtomicUsize::new(0),
            store: Mutex::new(None),
            new_turns: AtomicBool::new(false),
            on_queue: Mutex::new(None),
            fail_holder_off_lock: AtomicBool::new(false),
            fail_intent_of_off_lock: AtomicBool::new(false),
            panic_make: AtomicBool::new(false),
            next_id: Mutex::new(None),
            intent_of_delay: Mutex::new(None),
            intent_reads: AtomicUsize::new(0),
        })
    }

    /// The next make-and-send makes its intent with the id `id`.
    pub fn make_as(&self, id: IntentId) {
        *lock(&self.next_id) = Some(id);
    }

    /// Sent intents and their agents are written to `store` too.
    pub fn write_to(&self, store: Store) {
        *lock(&self.store) = Some(store);
    }

    /// Runs `sql` on `store` once, in the next queue check.
    pub fn on_next_queue_check(&self, store: Store, sql: &'static str) {
        *lock(&self.on_queue) = Some((store, sql));
    }

    /// Keeps `intent`, made elsewhere (in a store), as its own.
    pub fn adopt(&self, intent: Intent) {
        lock(&self.intents).insert(intent.id, intent);
    }

    /// The starts lock that must be free in every call that writes an intent.
    pub fn watch_starts(&self, starts: Arc<tokio::sync::Mutex<()>>) {
        *lock(&self.starts) = Some(starts);
    }

    /// How many writing calls found the starts lock held.
    pub fn lock_breaches(&self) -> usize {
        self.lock_breaches.load(Ordering::SeqCst)
    }

    fn check_starts_free(&self) {
        if !self.starts_free() {
            self.lock_breaches.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Whether the watched starts lock is free now (true with none watched).
    fn starts_free(&self) -> bool {
        let starts = lock(&self.starts).clone();
        starts.is_none_or(|starts| starts.try_lock().is_ok())
    }

    pub fn calls(&self) -> Vec<SoloCall> {
        lock(&self.calls).clone()
    }

    pub fn made(&self) -> usize {
        self.calls()
            .iter()
            .filter(|c| matches!(c, SoloCall::MakeAndSend { .. }))
            .count()
    }

    fn record(&self, call: SoloCall) {
        lock(&self.calls).push(call);
    }

    /// Make-and-sends wait from now until [`FakeSolo::let_make`].
    pub fn hold_make(&self) -> Arc<Semaphore> {
        let gate = Arc::new(Semaphore::new(0));
        *lock(&self.make_gate) = Some(Arc::clone(&gate));
        gate
    }

    /// Withdraws wait from now for the gate's permits.
    pub fn hold_withdraw(&self) -> Arc<Semaphore> {
        let gate = Arc::new(Semaphore::new(0));
        *lock(&self.withdraw_gate) = Some(Arc::clone(&gate));
        gate
    }

    /// An intent of `routine`'s run (`None`: a person's) on `repo` in
    /// `state`, with an open agent when `agent`.
    pub fn add_intent(
        &self,
        routine: Option<RoutineId>,
        repo: RepoId,
        state: IntentState,
        agent: bool,
    ) -> (IntentId, Option<AgentId>) {
        let id = IntentId::new();
        let agent = agent.then(AgentId::new);
        let origin = routine.map(|routine_id| {
            IntentOrigin::Routine(RoutineRunOrigin {
                run_id: helmsmith_protocol::ids::RoutineRunId::new(),
                routine_id,
                label: "Start of day".into(),
                automatic: true,
                records: vec![],
                record_count: 0,
                model: None,
                effort: None,
            })
        });
        let intent = fake_intent(id, repo, state, agent, origin, "made by the test", "t");
        lock(&self.intents).insert(id, intent);
        (id, agent)
    }

    /// The intent `id` as the fake keeps it.
    pub fn intent(&self, id: IntentId) -> Option<Intent> {
        lock(&self.intents).get(&id).cloned()
    }

    /// Sets intent `id`'s state.
    pub fn set_state(&self, id: IntentId, state: IntentState) {
        if let Some(intent) = lock(&self.intents).get_mut(&id) {
            intent.state = state;
        }
    }

    pub fn set_turn(&self, agent: AgentId, in_flight: bool) {
        let mut turns = lock(&self.turns);
        if in_flight {
            turns.insert(agent);
        } else {
            turns.remove(&agent);
        }
    }

    pub fn set_waiting(&self, agent: AgentId, waits: bool) {
        let mut waiting = lock(&self.waiting);
        if waits {
            waiting.insert(agent);
        } else {
            waiting.remove(&agent);
        }
    }

    pub fn set_holder(&self, repo: RepoId, holder: Option<FolderHolder>) {
        let mut holders = lock(&self.holders);
        match holder {
            Some(holder) => holders.insert(repo, holder),
            None => holders.remove(&repo),
        };
    }

    pub fn is_closed(&self, agent: AgentId) -> bool {
        lock(&self.closed).contains(&agent)
    }

    fn gate_of(which: &Mutex<Option<Arc<Semaphore>>>) -> Option<Arc<Semaphore>> {
        lock(which).clone()
    }
}

/// Writes a sent `intent` and its open agent to `store`.
async fn write_sent(store: &Store, intent: &Intent, agent: AgentId) {
    use helmsmith_agents_service::fixtures::agent_with_no_set;
    use helmsmith_agents_service::rows::agents::AgentRows;
    use helmsmith_intents_service::rows::intents::IntentRows;
    use helmsmith_protocol::intent::{IntentVersion, VersionAuthor};
    use helmsmith_repositories_service::rows::repos::RepoRows;
    let Ok(Some(repo)) = store.get_repo(intent.repo_id).await else {
        return;
    };
    let mut row = agent_with_no_set(&repo, std::path::PathBuf::from("/wt/run"));
    row.id = agent;
    row.intent_id = Some(intent.id);
    let version = IntentVersion {
        intent_id: intent.id,
        version: 1,
        author: VersionAuthor::Seed,
        content: intent.content.clone(),
        at: intent.created_at,
    };
    let written = match store.insert_agent(&row).await {
        Ok(()) => store.insert_intent(intent, &version).await,
        Err(e) => Err(e),
    };
    if let Err(e) = written {
        panic!("the fake could not write the sent intent: {e}");
    }
}

/// An intent the fake keeps.
fn fake_intent(
    id: IntentId,
    repo: RepoId,
    state: IntentState,
    agent: Option<AgentId>,
    origin: Option<IntentOrigin>,
    message: &str,
    title: &str,
) -> Intent {
    let at = Utc::now();
    Intent {
        id,
        repo_id: repo,
        more_repo_ids: vec![],
        slug: format!("routine-{id}"),
        state,
        phase: Phase::Review,
        seed: Seed {
            source: SeedSource::Text,
            text: message.into(),
            kind: None,
        },
        content: Content {
            title: title.into(),
            kind: helmsmith_protocol::intent::IntentKind::Task,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        },
        agent_id: agent,
        created_at: at,
        updated_at: at,
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: None,
        origin,
        program: None,
        flow_run_id: None,
        parent_intent_id: None,
        group_id: None,
        role: None,
        references: vec![],
        skills: vec![],
    }
}

#[async_trait]
impl SoloRuns for FakeSolo {
    async fn intent_of(&self, id: IntentId) -> Result<Option<RunIntent>, StoreError> {
        self.intent_reads.fetch_add(1, Ordering::SeqCst);
        let delay = *lock(&self.intent_of_delay);
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        if self.starts_free() && self.fail_intent_of_off_lock.swap(false, Ordering::SeqCst) {
            return Err(StoreError::Corrupt("a made-up fault".into()));
        }
        let closed = lock(&self.closed).clone();
        Ok(lock(&self.intents).get(&id).map(|i| RunIntent {
            state: i.state,
            agent: i.agent_id,
            agent_open: i.agent_id.is_some_and(|a| !closed.contains(&a)),
        }))
    }

    fn turn_in_flight(&self, agent: AgentId) -> bool {
        lock(&self.turns).contains(&agent)
    }

    fn waits_for_person(&self, agent: AgentId) -> bool {
        lock(&self.waiting).contains(&agent)
    }

    async fn folder_holder(&self, repo: RepoId) -> Result<Option<FolderHolder>, StoreError> {
        if self.starts_free() && self.fail_holder_off_lock.swap(false, Ordering::SeqCst) {
            return Err(StoreError::Corrupt("a made-up fault".into()));
        }
        Ok(lock(&self.holders).get(&repo).copied())
    }

    async fn queue_refusal(
        &self,
        _routine: &StoredRoutine,
        _freeing: Option<IntentId>,
    ) -> Result<Option<GateRefusal>, StoreError> {
        let hook = lock(&self.on_queue).take();
        if let Some((store, sql)) = hook {
            sqlx::query(sql).execute(store.writer()).await?;
        }
        Ok(lock(&self.queue).clone())
    }

    async fn make_and_send(&self, new: NewRoutineIntent) -> SoloStart {
        self.check_starts_free();
        self.record(SoloCall::MakeAndSend {
            origin: new.origin.clone(),
            title: new.title.clone(),
            slug: new.slug.clone(),
            message: new.message.clone(),
            repo: new.repo,
        });
        if let Some(gate) = Self::gate_of(&self.make_gate) {
            if let Ok(permit) = gate.acquire().await {
                permit.forget();
            }
        }
        self.check_starts_free();
        assert!(
            !self.panic_make.load(Ordering::SeqCst),
            "a made-up panic in a make-and-send"
        );
        let answer = *lock(&self.answer);
        let id = lock(&self.next_id).take().unwrap_or_default();
        let (state, agent) = match answer {
            SendAnswer::NotMade => return SoloStart::NotMade,
            SendAnswer::Sent => (IntentState::Sent, Some(AgentId::new())),
            SendAnswer::Queued => (IntentState::Queued, None),
            SendAnswer::Refused => (IntentState::Complete, None),
        };
        let mut intent = fake_intent(
            id,
            new.repo,
            state,
            agent,
            Some(IntentOrigin::Routine(new.origin)),
            &new.message,
            &new.title,
        );
        if answer == SendAnswer::Refused {
            // What Send said is the intent's own, never the run's.
            intent.last_start_error = Some("POISON: a made-up refusal".into());
        }
        lock(&self.intents).insert(id, intent.clone());
        if let (true, Some(agent)) = (self.new_turns.load(Ordering::SeqCst), agent) {
            lock(&self.turns).insert(agent);
        }
        let store = lock(&self.store).clone();
        if let (Some(store), Some(agent)) = (store, agent) {
            write_sent(&store, &intent, agent).await;
        }
        match answer {
            SendAnswer::Sent => SoloStart::Sent(intent),
            SendAnswer::Queued => SoloStart::Queued(intent),
            SendAnswer::Refused | SendAnswer::NotMade => SoloStart::Refused(intent),
        }
    }

    async fn withdraw_and_resolve(&self, id: IntentId) -> Result<Withdrawn, StoreError> {
        self.check_starts_free();
        self.record(SoloCall::WithdrawAndResolve(id));
        if let Some(gate) = Self::gate_of(&self.withdraw_gate) {
            if let Ok(permit) = gate.acquire().await {
                permit.forget();
            }
        }
        let forced = *lock(&self.withdraw_answer);
        let mut intents = lock(&self.intents);
        let Some(intent) = intents.get_mut(&id) else {
            return Ok(Withdrawn::Gone);
        };
        match forced {
            Some(WithdrawAnswer::Gone) => return Ok(Withdrawn::Gone),
            Some(WithdrawAnswer::NotWaiting) => return Ok(Withdrawn::NotWaiting(intent.clone())),
            None => {}
        }
        if matches!(intent.state, IntentState::Queued | IntentState::Complete) {
            intent.state = IntentState::Resolved;
            Ok(Withdrawn::Ended(intent.clone()))
        } else {
            Ok(Withdrawn::NotWaiting(intent.clone()))
        }
    }

    async fn resolve_made(&self, id: IntentId) -> Result<(), StoreError> {
        self.check_starts_free();
        self.record(SoloCall::ResolveMade(id));
        if let Some(intent) = lock(&self.intents).get_mut(&id) {
            intent.state = IntentState::Resolved;
        }
        Ok(())
    }

    async fn resolve_and_close(
        &self,
        id: IntentId,
        agent: Option<AgentId>,
    ) -> Result<(), &'static str> {
        self.check_starts_free();
        self.record(SoloCall::ResolveAndClose(id, agent));
        if let Some(code) = *lock(&self.close_refusal) {
            return Err(code);
        }
        if let Some(intent) = lock(&self.intents).get_mut(&id) {
            intent.state = IntentState::Resolved;
        }
        if let Some(agent) = agent {
            lock(&self.closed).insert(agent);
            lock(&self.turns).remove(&agent);
        }
        Ok(())
    }

    async fn place_of(&self, _routine: &StoredRoutine) -> Result<Isolation, StoreError> {
        Ok(Isolation::Worktree)
    }
}

/// A work read's port that answers each agent as the test sets it (`Clean`
/// by default), never answers for the agents it holds back, and counts its
/// calls.
#[derive(Default)]
pub struct FakeWork {
    seen: Mutex<HashMap<AgentId, super::ports::WorkSeen>>,
    held: Mutex<HashSet<AgentId>>,
    calls: AtomicUsize,
}

impl FakeWork {
    pub fn new() -> Arc<FakeWork> {
        Arc::new(FakeWork::default())
    }

    /// What `agent`'s copies hold.
    pub fn set(&self, agent: AgentId, seen: super::ports::WorkSeen) {
        lock(&self.seen).insert(agent, seen);
    }

    /// `agent` is never answered.
    pub fn hold(&self, agent: AgentId) {
        lock(&self.held).insert(agent);
    }

    /// How many agents were read.
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl super::ports::WorkReads for FakeWork {
    async fn work_of(&self, agent: AgentId) -> super::ports::WorkSeen {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if lock(&self.held).contains(&agent) {
            futures::future::pending::<()>().await;
        }
        // Each read yields once, so two callers can meet on the same read.
        tokio::task::yield_now().await;
        lock(&self.seen)
            .get(&agent)
            .copied()
            .unwrap_or(super::ports::WorkSeen::Clean)
    }
}

/// Writes to `store` an intent `id` that run `run` of routine `routine`
/// made on `repo`, `Complete` (made, not sent yet): what the watchdog finds
/// naming the run.
pub async fn write_made_intent(
    store: &Store,
    id: IntentId,
    repo: RepoId,
    routine: RoutineId,
    run: helmsmith_protocol::ids::RoutineRunId,
) {
    use helmsmith_intents_service::rows::intents::IntentRows;
    use helmsmith_protocol::intent::{IntentVersion, VersionAuthor};
    let origin = IntentOrigin::Routine(RoutineRunOrigin {
        run_id: run,
        routine_id: routine,
        label: "Start of day".into(),
        automatic: true,
        records: vec![],
        record_count: 0,
        model: None,
        effort: None,
    });
    let intent = fake_intent(
        id,
        repo,
        IntentState::Complete,
        None,
        Some(origin),
        "made",
        "t",
    );
    let version = IntentVersion {
        intent_id: id,
        version: 1,
        author: VersionAuthor::Seed,
        content: intent.content.clone(),
        at: intent.created_at,
    };
    if let Err(e) = store.insert_intent(&intent, &version).await {
        panic!("the made intent was not written: {e}");
    }
}
