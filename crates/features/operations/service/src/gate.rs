//! The gate every automatic start on this daemon passes: a monitor's operation run by its
//! alert, and a routine's run. Its checks read only, and take no lock: the caller holds
//! [`AutomaticStarts`] across a check and its claim, so nothing else claims in between.
//! Another feature's starts count in the same slot of [`AUTOMATIC_AT_ONCE`] and the same
//! day of [`AUTOMATIC_RUNS_A_DAY`], through [`OtherAutomatic`].

use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_limits_service::program_hold::hold_sentence;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::limits::Hold;
use helmsmith_protocol::prompt_operation::{AUTOMATIC_AT_ONCE, AUTOMATIC_RUNS_A_DAY};

use super::runner::probing_sentence;
use super::service::OperationService;
use crate::rows::operations::OperationRows;

/// What a disk hold on one repository says it holds.
pub(crate) const REPO_DISK: &str =
    "the free disk space of this repository's folder is under the limit";
const AT_ONCE: &str =
    "automatic runs are already starting or working on this daemon, the most it runs at once";
const ALERT_WAITS: &str =
    "an alert's operation waits for the next free slot of the 3 automatic runs at once";

/// The lock every automatic start and every routine run checks and claims under: one per
/// open store, shared by its clones, whichever service takes it.
#[derive(Clone)]
pub struct AutomaticStarts(Arc<tokio::sync::Mutex<()>>);

impl AutomaticStarts {
    pub fn of(store: &Store) -> AutomaticStarts {
        AutomaticStarts(store.automatic_starts())
    }

    pub fn mutex(&self) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(&self.0)
    }
}

/// Another feature's starts, counted in this gate. Its counts take no lock.
#[async_trait]
pub trait OtherAutomatic: Send + Sync {
    /// Its automatic starts holding the slot now: starting, started with its intent still
    /// queued (the queue will start it without asking), or with a turn in flight.
    async fn in_slot(&self) -> Result<u32, StoreError>;
    /// Its starts still starting, by hand included: for "Agents working at once" and the
    /// spacing check, whose working agents the agents' own count already holds.
    async fn starting(&self) -> Result<u32, StoreError>;
    /// Its starts in [since, now], by hand included, in a counted state.
    async fn started_since(&self, since: DateTime<Utc>) -> Result<u32, StoreError>;
}

/// Why the gate refuses a start: a fixed code, the sentence a row says, and whether every
/// start is refused alike (the slot, the day, a hold on every start, an alert waiting,
/// older queued intents), so a caller walking several candidates stops at it. False for a
/// program's hold, its plan, a disk or a busy folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateRefusal {
    pub code: &'static str,
    pub sentence: String,
    pub daemon_wide: bool,
}

impl GateRefusal {
    fn new(code: &'static str, sentence: impl Into<String>, daemon_wide: bool) -> GateRefusal {
        GateRefusal {
            code,
            sentence: sentence.into(),
            daemon_wide,
        }
    }

    /// Held by one of this daemon's limits: `what` says which.
    pub(crate) fn by_limits(what: &str, daemon_wide: bool) -> GateRefusal {
        GateRefusal::new(
            "limits_hold",
            format!("this daemon's limits hold new agents now: {what}"),
            daemon_wide,
        )
    }
}

/// Whose start the slot is checked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotUser {
    /// An alert's operation: it may fill all 3.
    Alert,
    /// A routine's run: while an alert's call waits, it never takes the last free slot.
    Routine,
}

/// The shared gate's checks over the operations' rows and this daemon's agents.
#[derive(Clone)]
pub struct AutomaticGate {
    svc: OperationService,
    starts: AutomaticStarts,
    other: Arc<OnceLock<Arc<dyn OtherAutomatic>>>,
}

impl AutomaticGate {
    pub fn new(svc: OperationService) -> AutomaticGate {
        let starts = AutomaticStarts::of(&svc.store);
        AutomaticGate {
            svc,
            starts,
            other: Arc::new(OnceLock::new()),
        }
    }

    /// Sets the other feature's counts, once at wiring; a second call is ignored.
    pub fn set_other(&self, other: Arc<dyn OtherAutomatic>) {
        let _ = self.other.set(other);
    }

    pub fn starts(&self) -> &AutomaticStarts {
        &self.starts
    }

    pub(crate) fn service(&self) -> &OperationService {
        &self.svc
    }

    fn other(&self) -> Option<&Arc<dyn OtherAutomatic>> {
        self.other.get()
    }

    /// The other feature's starts still starting; none with no other feature set.
    pub(crate) async fn other_starting(&self) -> Result<u32, StoreError> {
        match self.other() {
            Some(other) => other.starting().await,
            None => Ok(0),
        }
    }

    /// This daemon's default program.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn default_program(&self) -> Result<AgentProgram, StoreError> {
        Ok(self.svc.store.agent_defaults().await?.program)
    }

    /// Any hold on `program`, a probing one included: an automatic start never probes.
    pub fn program_refusal(&self, program: AgentProgram) -> Option<GateRefusal> {
        let hold = self.svc.agents.programs()?.hold_record(program)?;
        let sentence = if hold.probing {
            probing_sentence(program)
        } else {
            hold_sentence(program, hold.reason, hold.owned())
        };
        Some(GateRefusal::new("program_held", sentence, false))
    }

    /// The limits as last sampled: a hold on every start, `program`'s plan, then `repo`'s
    /// disk.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn limits_refusal(
        &self,
        program: AgentProgram,
        repo: Option<RepoId>,
    ) -> Result<Option<GateRefusal>, StoreError> {
        let Some(limits) = self.svc.agents.limits() else {
            return Ok(None);
        };
        let gate = limits.gate().await?;
        if let Some(hold) = gate.all.first() {
            return Ok(Some(GateRefusal::by_limits(&limit_words(hold), true)));
        }
        if gate.programs.contains(&program) {
            return Ok(Some(GateRefusal::by_limits(&plan_words(program), false)));
        }
        if repo.is_some_and(|repo| gate.repos.contains(&repo)) {
            return Ok(Some(GateRefusal::by_limits(REPO_DISK, false)));
        }
        Ok(None)
    }

    /// The slot: operations' automatic chat calls starting or working, plus the other
    /// feature's, against [`AUTOMATIC_AT_ONCE`] ("automatic_at_once"). For a routine's
    /// run, while an alert's call waits, a start that would take the last free slot too
    /// ("alert_waits"). Then this daemon's limit on agents working at once
    /// ("queue_limit"), over the agents working, operations' calls starting and the other
    /// feature's starts starting.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn slot_refusal(
        &self,
        now: DateTime<Utc>,
        user: SlotUser,
    ) -> Result<Option<GateRefusal>, StoreError> {
        let store = &self.svc.store;
        let inflight = store
            .automatic_in_flight(now - TimeDelta::hours(24))
            .await?;
        let other_slot = match self.other() {
            Some(other) => count(other.in_slot().await?),
            None => 0,
        };
        let at_once = count(AUTOMATIC_AT_ONCE);
        let starting = count(inflight.starting_chat);
        let working = inflight
            .chat_agents
            .iter()
            .filter(|id| self.svc.agents.turn_in_flight(**id))
            .count();
        let used = starting.saturating_add(working).saturating_add(other_slot);
        if used >= at_once {
            let sentence = format!("{AUTOMATIC_AT_ONCE} {AT_ONCE}");
            return Ok(Some(GateRefusal::new("automatic_at_once", sentence, true)));
        }
        if user == SlotUser::Routine
            && used.saturating_add(1) >= at_once
            && self.alert_waiting().await?
        {
            return Ok(Some(GateRefusal::new("alert_waits", ALERT_WAITS, true)));
        }
        let Some(limit) = store.agent_defaults().await?.queue_limit.filter(|n| *n > 0) else {
            return Ok(None);
        };
        // The agents working, never the limit: with agents a person started, it can be
        // past it.
        let busy = self
            .svc
            .agents
            .running_agent_count()
            .saturating_add(starting)
            .saturating_add(count(self.other_starting().await?));
        Ok((busy >= count(limit)).then(|| {
            GateRefusal::new(
                "queue_limit",
                format!(
                    "this daemon already has {busy} agents working, its limit on agents working \
                     at once"
                ),
                true,
            )
        }))
    }

    /// Whether an alert's automatic call waits for a slot. Read only.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn alert_waiting(&self) -> Result<bool, StoreError> {
        self.svc.store.any_call_waiting().await
    }

    /// Operations' automatic calls of the 24 hours before `now`, plus the other feature's
    /// starts since then, against [`AUTOMATIC_RUNS_A_DAY`] ("automatic_ceiling").
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn day_refusal(&self, now: DateTime<Utc>) -> Result<Option<GateRefusal>, StoreError> {
        let since = now - TimeDelta::hours(24);
        let own = self.svc.store.automatic_runs_since(None, since).await?;
        let other = match self.other() {
            Some(other) => other.started_since(since).await?,
            None => 0,
        };
        Ok(
            (own.saturating_add(other) >= AUTOMATIC_RUNS_A_DAY).then(|| {
                GateRefusal::new(
                    "automatic_ceiling",
                    format!(
                        "this daemon already started {AUTOMATIC_RUNS_A_DAY} automatic runs in the \
                     last 24 hours, the most it starts"
                    ),
                    true,
                )
            }),
        )
    }
}

/// A count of the store's as one to compare with.
fn count(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// What a limits hold on every start says it holds.
fn limit_words(hold: &Hold) -> String {
    match hold {
        Hold::TokensDay { .. } => "today's token budget is used".to_owned(),
        Hold::TokensWeek { .. } => "this week's token budget is used".to_owned(),
        Hold::Disk { repo_id: None, .. } => "the free disk space is under the limit".to_owned(),
        Hold::Disk {
            repo_id: Some(_), ..
        } => REPO_DISK.to_owned(),
        Hold::Memory { .. } => "the free memory is under the limit".to_owned(),
        Hold::Cpu { .. } => "CPU use is over the limit".to_owned(),
        Hold::Spacing { .. } => "an agent started less than a minute ago".to_owned(),
        Hold::Plan { program, .. } => plan_words(*program),
    }
}

fn plan_words(program: AgentProgram) -> String {
    format!("{}'s plan limit is reached", program.name())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use helmsmith_protocol::ids::{AlertId, OperationCallId};
    use helmsmith_protocol::intent::AgentDefaults;
    use helmsmith_protocol::prompt_operation::{
        CallStarter, CallState, OperationCall, OperationOutcome,
    };

    use super::*;
    use helmsmith_kernel::store::AGENT_DEFAULTS_KEY;

    /// Another feature's counts, set by the test.
    #[derive(Default)]
    pub(crate) struct FakeOther {
        pub in_slot: AtomicU32,
        pub starting: AtomicU32,
        pub started: AtomicU32,
    }

    #[async_trait]
    impl OtherAutomatic for FakeOther {
        async fn in_slot(&self) -> Result<u32, StoreError> {
            Ok(self.in_slot.load(Ordering::SeqCst))
        }

        async fn starting(&self) -> Result<u32, StoreError> {
            Ok(self.starting.load(Ordering::SeqCst))
        }

        async fn started_since(&self, _since: DateTime<Utc>) -> Result<u32, StoreError> {
            Ok(self.started.load(Ordering::SeqCst))
        }
    }

    /// The gate over the automatic runs' fixture, with a fake other feature set.
    pub(crate) async fn gate() -> (tempfile::TempDir, AutomaticGate, Arc<FakeOther>) {
        let (tmp, svc) = crate::automatic::tests::service().await;
        let gate = AutomaticGate::new(svc);
        let other = Arc::new(FakeOther::default());
        gate.set_other(other.clone());
        (tmp, gate, other)
    }

    /// `n` automatic chat calls of a monitor, in `state`, made now.
    pub(crate) async fn calls(gate: &AutomaticGate, n: usize, state: CallState) {
        for _ in 0..n {
            let now = Utc::now();
            let call = OperationCall {
                id: OperationCallId::new(),
                operation_id: "made-up:op".to_owned(),
                label: "Triage".to_owned(),
                started_by: CallStarter::Alert {
                    alert_id: AlertId::new(),
                    monitor_id: "m1".to_owned(),
                    automatic: true,
                },
                state,
                outcome: OperationOutcome::Chat,
                agent_id: None,
                intent_id: None,
                records: Vec::new(),
                record_count: 0,
                left_out: 0,
                reason: None,
                created_at: now,
                updated_at: now,
            };
            let written = gate.svc.store.insert_call(&call, &[], true).await;
            assert!(written.unwrap_or_else(|e| panic!("the call was not written: {e}")));
        }
    }

    async fn queue_limit(gate: &AutomaticGate, n: u32) {
        let defaults = AgentDefaults {
            queue_limit: Some(n),
            ..AgentDefaults::default()
        };
        gate.svc
            .store
            .set_setting(AGENT_DEFAULTS_KEY, &defaults)
            .await
            .unwrap_or_else(|e| panic!("the defaults were not written: {e}"));
    }

    fn code(refused: Result<Option<GateRefusal>, StoreError>) -> Option<&'static str> {
        refused
            .unwrap_or_else(|e| panic!("the gate did not read: {e}"))
            .map(|r| r.code)
    }

    #[tokio::test]
    async fn another_feature_s_starts_fill_the_slot() {
        let (_tmp, gate, other) = gate().await;
        calls(&gate, 2, CallState::Starting).await;
        other.in_slot.store(1, Ordering::SeqCst);
        let refused = gate.slot_refusal(Utc::now(), SlotUser::Alert).await;
        let refused = refused
            .unwrap_or_else(|e| panic!("the gate did not read: {e}"))
            .unwrap_or_else(|| panic!("the slot is full"));
        assert_eq!(
            (refused.code, refused.sentence.as_str(), refused.daemon_wide),
            (
                "automatic_at_once",
                "3 automatic runs are already starting or working on this daemon, the most it \
                 runs at once",
                true
            )
        );
        other.in_slot.store(0, Ordering::SeqCst);
        assert_eq!(
            code(gate.slot_refusal(Utc::now(), SlotUser::Alert).await),
            None
        );
    }

    #[tokio::test]
    async fn another_feature_s_starting_runs_count_in_the_queue_limit() {
        let (_tmp, gate, other) = gate().await;
        queue_limit(&gate, 2).await;
        calls(&gate, 1, CallState::Starting).await;
        assert_eq!(
            code(gate.slot_refusal(Utc::now(), SlotUser::Alert).await),
            None
        );
        other.starting.store(1, Ordering::SeqCst);
        assert_eq!(
            code(gate.slot_refusal(Utc::now(), SlotUser::Alert).await),
            Some("queue_limit")
        );
    }

    #[tokio::test]
    async fn another_feature_s_starts_count_in_the_day() {
        let (_tmp, gate, other) = gate().await;
        calls(&gate, 48, CallState::Started).await;
        other.started.store(2, Ordering::SeqCst);
        assert_eq!(
            code(gate.day_refusal(Utc::now()).await),
            Some("automatic_ceiling")
        );
        other.started.store(1, Ordering::SeqCst);
        assert_eq!(code(gate.day_refusal(Utc::now()).await), None);
    }

    #[tokio::test]
    async fn a_routine_never_takes_the_last_slot_while_an_alert_waits() {
        let (_tmp, gate, other) = gate().await;
        calls(&gate, 1, CallState::Waiting).await;
        calls(&gate, 1, CallState::Starting).await;
        other.in_slot.store(1, Ordering::SeqCst);
        let refused = gate
            .slot_refusal(Utc::now(), SlotUser::Routine)
            .await
            .unwrap_or_else(|e| panic!("the gate did not read: {e}"))
            .unwrap_or_else(|| panic!("the last slot is the alert's"));
        assert_eq!(
            (refused.code, refused.sentence.as_str(), refused.daemon_wide),
            (
                "alert_waits",
                "an alert's operation waits for the next free slot of the 3 automatic runs at \
                 once",
                true
            )
        );
        assert_eq!(
            code(gate.slot_refusal(Utc::now(), SlotUser::Alert).await),
            None,
            "an alert may take it"
        );
    }

    #[tokio::test]
    async fn routines_may_fill_all_three_when_no_alert_waits() {
        let (_tmp, gate, other) = gate().await;
        other.in_slot.store(2, Ordering::SeqCst);
        assert_eq!(
            code(gate.slot_refusal(Utc::now(), SlotUser::Routine).await),
            None
        );
    }

    #[tokio::test]
    async fn with_no_other_feature_the_gate_counts_operations_alone() {
        let (_tmp, svc) = crate::automatic::tests::service().await;
        let gate = AutomaticGate::new(svc);
        calls(&gate, 2, CallState::Starting).await;
        assert_eq!(
            code(gate.slot_refusal(Utc::now(), SlotUser::Alert).await),
            None
        );
        calls(&gate, 1, CallState::Starting).await;
        assert_eq!(
            code(gate.slot_refusal(Utc::now(), SlotUser::Alert).await),
            Some("automatic_at_once")
        );
    }
}
