//! A monitor's operation run by itself when one of its alerts opens. Under
//! the monitors' evaluation lock, every check that needs no slow work is made
//! here, in a fixed order; the first that refuses writes the alert's
//! automatic call `not_run` with its reason, publishes it and logs it by a
//! fixed code. When none refuses, the call is claimed `starting` and its run
//! goes on in the daemon's task scope: the records, the repository, the
//! place and the agent or the intent, each refusal there written `not_run`
//! too, a failure once something is made `failed`. No log line holds a
//! record's text, a prompt or a label.

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::event::EventKind;
use smithagents_core::ids::{OperationCallId, RepoId};
use smithagents_core::intent::{AgentDefaults, Phase};
use smithagents_core::limits::Hold;
use smithagents_core::monitor::{Alert, Monitor};
use smithagents_core::plugin::RecordRef;
use smithagents_core::prompt_operation::{
    CallStarter, CallState, CapSetting, OnAlert, OperationCall, OperationOutcome, PromptOperation,
    AUTOMATIC_AT_ONCE, AUTOMATIC_RUNS_A_DAY, MAX_CALL_RECORDS_SHOWN,
};

use super::compose::handed_refs;
use super::records::{gather_for_alert, Gather};
use super::rules::{applies_to_monitor, automatic_place, NO_LONGER_APPLIES, OPERATION_GONE};
use super::runner::{self, probing_sentence, Found, Prepared};
use super::service::{ChatPlace, OperationService};
use super::OperationError;
use crate::monitors::AlertFollowUps;
use crate::program_hold::hold_sentence;
use crate::store::{AutomaticInFlight, StoreError};
use crate::tasks::TaskScope;

const NO_INTENTS: &str = "an automatic run of this operation makes no intent on this daemon; \
                          run it by hand from the alert's row";
const RAN_TODAY: &str =
    "this record already had an automatic run of this operation in the last 24 hours";
const PLACE: &str = "an automatic run starts an agent only in a container, or in a sandbox as a \
                     worktree agent; this daemon's new agents of this repository work in a \
                     folder of this computer";
const STILL_STARTING: &str = "another automatic run is still starting its agent";
const REPO_DISK: &str = "the free disk space of this repository's folder is under the limit";
const POLISHING: &str = "intents made by automatic runs are already being polished on this \
                         daemon, the most it polishes at once";
const AT_ONCE: &str =
    "automatic runs are already starting or working on this daemon, the most it runs at once";

/// The automatic runs of the monitors' operations.
#[derive(Clone)]
pub struct AutomaticRuns {
    svc: OperationService,
    /// Where each claimed run goes on, off the evaluation lock.
    tasks: TaskScope,
}

impl AutomaticRuns {
    /// The daemon's task scope is where each claimed run goes on.
    pub fn new(svc: OperationService, tasks: TaskScope) -> AutomaticRuns {
        AutomaticRuns { svc, tasks }
    }
}

/// Why an automatic run is not run: a fixed code for the log, and what its
/// call's reason says after `not run: `.
struct Refused {
    code: &'static str,
    sentence: String,
}

impl Refused {
    fn new(code: &'static str, sentence: impl Into<String>) -> Refused {
        Refused {
            code,
            sentence: sentence.into(),
        }
    }

    /// Held by one of this daemon's limits: `what` says which.
    fn by_limits(what: &str) -> Refused {
        Refused::new(
            "limits_hold",
            format!("this daemon's limits hold new agents now: {what}"),
        )
    }

    /// A refusal of the agent service or of the operations, by its own code
    /// and sentence.
    fn of(e: impl Into<OperationError>) -> Refused {
        let e = e.into();
        Refused::new(e.reason(), e.message())
    }
}

/// What a call records of its operation.
struct Called {
    operation_id: String,
    label: String,
    outcome: OperationOutcome,
}

impl Called {
    fn of(op: &PromptOperation) -> Called {
        Called {
            operation_id: op.id.clone(),
            label: op.label.clone(),
            outcome: op.outcome,
        }
    }

    /// An operation no longer there: its id stands for its label, and its
    /// outcome is not known (`chat`, the default).
    fn gone(operation_id: &str) -> Called {
        Called {
            operation_id: operation_id.to_owned(),
            label: operation_id.to_owned(),
            outcome: OperationOutcome::Chat,
        }
    }
}

#[async_trait]
impl AlertFollowUps for AutomaticRuns {
    async fn opened(&self, monitor: &Monitor, alert: &Alert, now: DateTime<Utc>) {
        let checked: Result<(), OperationError> = async {
            let Some(on_alert) = self.follow_up_of(monitor).await? else {
                return Ok(());
            };
            // An `each` monitor's alert names its record; a `count` one's none.
            let record = alert.record.as_ref().map(|r| RecordRef {
                plugin_id: r.plugin_id.clone(),
                resource: r.resource.clone(),
                id: r.id.clone(),
            });
            let op = match self.svc.get(&on_alert.operation_id).await {
                Err(OperationError::NotFound) => {
                    let called = Called::gone(&on_alert.operation_id);
                    let refused = Refused::new("operation_gone", OPERATION_GONE);
                    return self
                        .not_run(monitor, alert, called, record, refused, now)
                        .await;
                }
                other => other?,
            };
            let refused = match self
                .refusal_before_claim(monitor, &op, record.as_ref(), now)
                .await?
            {
                Some(refused) => Some(refused),
                None => self.cap_refusal(monitor, &on_alert, now).await?,
            };
            match refused {
                Some(refused) => {
                    self.not_run(monitor, alert, Called::of(&op), record, refused, now)
                        .await
                }
                None => self.claim(monitor, alert, op, record, now).await,
            }
        }
        .await;
        if let Err(e) = checked {
            tracing::warn!(
                monitor = %monitor.id,
                alert = %alert.id,
                reason = e.reason(),
                "a monitor's operation could not be recorded"
            );
        }
    }
}

impl AutomaticRuns {
    /// The monitor's follow-up; none when it has none, or when its row
    /// cannot be read (warned by the monitor's id, once while the store is
    /// open).
    async fn follow_up_of(&self, monitor: &Monitor) -> Result<Option<OnAlert>, OperationError> {
        match self.svc.store.follow_up(&monitor.id).await {
            Ok(on_alert) => Ok(on_alert),
            Err(StoreError::Corrupt(_)) => {
                self.svc.store.warn_unreadable_follow_up(&monitor.id);
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The first check that refuses an automatic run of `op` on `monitor`'s
    /// alert, which names `record` when the monitor is an `each` one: the
    /// operation's fit, automatic intents, the record's run of the day, the
    /// place, the program's hold, the limits, then the slot.
    async fn refusal_before_claim(
        &self,
        monitor: &Monitor,
        op: &PromptOperation,
        record: Option<&RecordRef>,
        now: DateTime<Utc>,
    ) -> Result<Option<Refused>, OperationError> {
        let day_ago = now - TimeDelta::hours(24);
        let watched = self.svc.plugins.monitor_inputs().0;
        if applies_to_monitor(op, monitor, &watched).is_err() {
            return Ok(Some(Refused::new(
                "operation_not_applies",
                NO_LONGER_APPLIES,
            )));
        }
        if op.outcome == OperationOutcome::Intent && !self.svc.automatic_intents() {
            return Ok(Some(Refused::new("automatic_intents_off", NO_INTENTS)));
        }
        if let Some(record) = record {
            if self
                .svc
                .store
                .automatic_run_on_record(&op.id, record, day_ago)
                .await?
            {
                return Ok(Some(Refused::new("record_ran_today", RAN_TODAY)));
            }
        }
        let defaults = self.svc.store.agent_defaults().await?;
        if op.outcome == OperationOutcome::Chat {
            if let Some(refused) = self.place_refusal(op, &defaults).await? {
                return Ok(Some(refused));
            }
        }
        // An intent's polish passes run on the default program.
        let program = match op.outcome {
            OperationOutcome::Chat => op.program.unwrap_or(defaults.program),
            OperationOutcome::Intent => defaults.program,
        };
        if let Some(refused) = self.program_refusal(program) {
            return Ok(Some(refused));
        }
        let inflight = self.svc.store.automatic_in_flight(day_ago).await?;
        if let Some(refused) = self
            .limits_refusal(op, program, &defaults, &inflight)
            .await?
        {
            return Ok(Some(refused));
        }
        self.slot_refusal(op, &defaults, &inflight).await
    }

    /// A `chat` run's place, when it is known without the records: the
    /// defaults' alone, or those of a new agent of the operation's own
    /// repository, under the same `defaults`.
    async fn place_refusal(
        &self,
        op: &PromptOperation,
        defaults: &AgentDefaults,
    ) -> Result<Option<Refused>, OperationError> {
        Ok(match self.svc.chat_place(op, defaults).await? {
            ChatPlace::Allowed => None,
            ChatPlace::OnThisComputer => Some(Refused::new("automatic_place", PLACE)),
            ChatPlace::RepositoryGone => Some(Refused::of(OperationError::RepositoryGone)),
            ChatPlace::Refused(refused) => Some(Refused::of(refused)),
        })
    }

    /// Any hold on `program`: an automatic run never probes one.
    fn program_refusal(&self, program: AgentProgram) -> Option<Refused> {
        let hold = self.svc.agents.programs()?.hold_record(program)?;
        let sentence = if hold.probing {
            probing_sentence(program)
        } else {
            hold_sentence(program, hold.reason, hold.owned())
        };
        Some(Refused::new("program_held", sentence))
    }

    /// The limits as last sampled: a hold on every start, `program`'s plan,
    /// the disk of the operation's own repository; then, for `chat` while
    /// this daemon's limits space starts, another automatic run still
    /// starting its agent.
    async fn limits_refusal(
        &self,
        op: &PromptOperation,
        program: AgentProgram,
        defaults: &AgentDefaults,
        inflight: &AutomaticInFlight,
    ) -> Result<Option<Refused>, OperationError> {
        if let Some(limits) = self.svc.agents.limits() {
            let gate = limits.gate().await?;
            if let Some(hold) = gate.all.first() {
                return Ok(Some(Refused::by_limits(&limit_words(hold))));
            }
            if gate.programs.contains(&program) {
                return Ok(Some(Refused::by_limits(&plan_words(program))));
            }
            if op.repository.is_some_and(|repo| gate.repos.contains(&repo)) {
                return Ok(Some(Refused::by_limits(REPO_DISK)));
            }
        }
        let spaced = defaults.limits.spaces_starts() && inflight.starting_chat > 0;
        Ok((op.outcome == OperationOutcome::Chat && spaced)
            .then(|| Refused::by_limits(STILL_STARTING)))
    }

    /// The slot: for `chat`, the automatic runs starting or working against
    /// [`AUTOMATIC_AT_ONCE`], then this daemon's limit on agents working at
    /// once; for `intent`, the automatic runs' intents starting or being
    /// polished against [`AUTOMATIC_AT_ONCE`].
    async fn slot_refusal(
        &self,
        op: &PromptOperation,
        defaults: &AgentDefaults,
        inflight: &AutomaticInFlight,
    ) -> Result<Option<Refused>, OperationError> {
        let at_once = count(AUTOMATIC_AT_ONCE);
        if op.outcome == OperationOutcome::Intent {
            let mut polishing = count(inflight.starting_intent);
            for id in &inflight.intents {
                if polishing >= at_once {
                    break;
                }
                let holds = match self.svc.store.get_intent(*id).await {
                    Ok(intent) => {
                        intent.is_some_and(|i| matches!(i.phase, Phase::Polishing { .. }))
                    }
                    // One that cannot be read holds its place, as a call
                    // whose intent's id cannot be read does.
                    Err(StoreError::Corrupt(_)) => true,
                    Err(e) => return Err(e.into()),
                };
                if holds {
                    polishing += 1;
                }
            }
            return Ok((polishing >= at_once).then(|| {
                Refused::new(
                    "polishing_at_once",
                    format!("{AUTOMATIC_AT_ONCE} {POLISHING}"),
                )
            }));
        }
        let starting = count(inflight.starting_chat);
        let working = inflight
            .chat_agents
            .iter()
            .filter(|id| self.svc.agents.turn_in_flight(**id))
            .count();
        if starting.saturating_add(working) >= at_once {
            let sentence = format!("{AUTOMATIC_AT_ONCE} {AT_ONCE}");
            return Ok(Some(Refused::new("automatic_at_once", sentence)));
        }
        let Some(limit) = defaults.queue_limit.filter(|n| *n > 0) else {
            return Ok(None);
        };
        // The agents working, never the limit: with agents a person started,
        // it can be past it.
        let busy = self
            .svc
            .agents
            .running_agent_count()
            .saturating_add(starting);
        Ok((busy >= count(limit)).then(|| {
            Refused::new(
                "queue_limit",
                format!(
                    "this daemon already has {busy} agents working, its limit on agents working \
                     at once"
                ),
            )
        }))
    }

    /// The monitor's run cap, then this daemon's ceiling, each over the 24
    /// hours before `now`: every automatic run counts, one still `starting`
    /// or `failed` too, never one `not_run`.
    async fn cap_refusal(
        &self,
        monitor: &Monitor,
        on_alert: &OnAlert,
        now: DateTime<Utc>,
    ) -> Result<Option<Refused>, OperationError> {
        let day_ago = now - TimeDelta::hours(24);
        let cap = match on_alert.run_cap {
            CapSetting::Default => self.svc.store.operation_caps().await?.run_cap,
            CapSetting::NoLimit => None,
            CapSetting::Limit(n) => Some(n),
        };
        if let Some(cap) = cap {
            let runs = self
                .svc
                .store
                .automatic_runs_since(Some(&monitor.id), day_ago)
                .await?;
            if runs >= cap {
                let sentence = format!(
                    "this monitor's operation reached its run cap of {cap} in the last 24 hours"
                );
                return Ok(Some(Refused::new("run_cap", sentence)));
            }
        }
        let runs = self.svc.store.automatic_runs_since(None, day_ago).await?;
        Ok((runs >= AUTOMATIC_RUNS_A_DAY).then(|| {
            Refused::new(
                "automatic_ceiling",
                format!(
                    "this daemon already started {AUTOMATIC_RUNS_A_DAY} automatic runs in the \
                     last 24 hours, the most it starts"
                ),
            )
        }))
    }

    /// Writes the alert's automatic call `not_run` with `refused`'s reason,
    /// `record` its one record when there is one, then publishes and logs
    /// it. An automatic call of the alert stored already is left as it is.
    async fn not_run(
        &self,
        monitor: &Monitor,
        alert: &Alert,
        called: Called,
        record: Option<RecordRef>,
        refused: Refused,
        now: DateTime<Utc>,
    ) -> Result<(), OperationError> {
        let mut call = automatic_call(monitor, alert, called, record, now);
        call.state = CallState::NotRun;
        call.reason = Some(format!("not run: {}", refused.sentence));
        if !self
            .svc
            .store
            .insert_call(&call, &call.records, true)
            .await?
        {
            return Ok(());
        }
        let id = call.id;
        self.svc.bus.publish(EventKind::OperationCallUpdated(call));
        logged_not_run(monitor, alert, id, refused.code);
        Ok(())
    }

    /// Claims the alert's run: its call written `starting`, with the record
    /// that alerted (none for a `count` monitor), holds its slot and counts
    /// in the caps until it settles; then the run goes on in the daemon's
    /// task scope, off the evaluation lock. An alert that has its call
    /// already claims nothing.
    async fn claim(
        &self,
        monitor: &Monitor,
        alert: &Alert,
        op: PromptOperation,
        record: Option<RecordRef>,
        now: DateTime<Utc>,
    ) -> Result<(), OperationError> {
        let call = automatic_call(monitor, alert, Called::of(&op), record, now);
        if !self
            .svc
            .store
            .insert_call(&call, &call.records, true)
            .await?
        {
            return Ok(());
        }
        self.svc
            .bus
            .publish(EventKind::OperationCallUpdated(call.clone()));
        tracing::info!(
            monitor = %monitor.id,
            alert = %alert.id,
            call = %call.id,
            "a monitor's operation started"
        );
        let claimed = Claimed {
            monitor: monitor.clone(),
            alert: alert.clone(),
            op,
            now,
        };
        self.tasks.spawn(self.clone().run(claimed, call));
        Ok(())
    }

    /// The run of a claimed `call`. Every way it ends writes the call:
    /// `started`, or `failed` by the runner once an agent or an intent is
    /// made, else `not_run` with the refusal's sentence. Nothing is queued
    /// or tried again.
    async fn run(self, claimed: Claimed, mut call: OperationCall) {
        let ran = match claimed.op.outcome {
            OperationOutcome::Chat => self.run_chat(&claimed, &mut call).await,
            OperationOutcome::Intent => self.run_intent(&claimed, &mut call).await,
        };
        let Err(refused) = ran else {
            return;
        };
        if let Err(e) = self.settle_not_run(&claimed, call, refused).await {
            tracing::warn!(
                monitor = %claimed.monitor.id,
                alert = %claimed.alert.id,
                reason = e.reason(),
                "a monitor's operation could not be recorded"
            );
        }
    }

    /// A claimed `chat` run: its records and repository, a new agent's place
    /// in it, the repository's disk, the message, the program's checks,
    /// then the agent. A refusal before the agent is made comes back; the
    /// runner writes any failure after.
    async fn run_chat(&self, claimed: &Claimed, call: &mut OperationCall) -> Result<(), Refused> {
        let found = self.found(claimed, call).await.map_err(Refused::of)?;
        let (isolation, sandbox) = found.place;
        if !automatic_place(isolation, sandbox) {
            return Err(Refused::new("automatic_place", PLACE));
        }
        self.repo_disk(found.repo.id).await?;
        let prepared = self.composed(call, found).await?;
        let admitted = runner::admit(&self.svc, prepared.program, prepared.host_program(), true)
            .await
            .map_err(Refused::of)?;
        match runner::start_chat(&self.svc, prepared, admitted, true).await {
            // Written `started`, or `failed` by the runner; logged either way.
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// A claimed `intent` run: its records and repository, the
    /// repository's disk (its polish passes read that folder), the polish
    /// program's checks, the message, then the intent. A refusal before the
    /// intent is made comes back; the runner writes any failure after.
    async fn run_intent(&self, claimed: &Claimed, call: &mut OperationCall) -> Result<(), Refused> {
        let found = self.found(claimed, call).await.map_err(Refused::of)?;
        self.repo_disk(found.repo.id).await?;
        // Its polish passes run on this daemon's default program.
        let defaults = self.svc.store.agent_defaults().await.map_err(Refused::of)?;
        runner::admit_polish(&self.svc, defaults.program)
            .await
            .map_err(Refused::of)?;
        let prepared = self.composed(call, found).await?;
        match runner::start_intent(&self.svc, prepared).await {
            // Written `started`, or `failed` by the runner; logged either way.
            Ok(_) | Err(_) => Ok(()),
        }
    }

    /// What the claimed run works with: the records its alert hands, read
    /// at the evaluation's time (a call claimed with none, a `count`
    /// monitor's, is given them and their counts), the repository (the
    /// operation's own, the records', then the one used last), its program
    /// and a new agent's place in that repository.
    async fn found(
        &self,
        claimed: &Claimed,
        call: &mut OperationCall,
    ) -> Result<Found, OperationError> {
        let op = claimed.op.clone();
        let cap = runner::record_cap(&self.svc, &op).await?;
        let g = Gather {
            store: &self.svc.store,
            plugins: &self.svc.plugins,
            monitors: None,
            now: claimed.now,
        };
        let gathered = gather_for_alert(&g, &op, &claimed.monitor, &claimed.alert, cap).await?;
        if call.records.is_empty() {
            let records = handed_refs(&gathered, gathered.records.len());
            self.svc.store.set_call_records(call.id, &records).await?;
            call.record_count = u64::try_from(records.len()).unwrap_or(u64::MAX);
            call.records = records.into_iter().take(MAX_CALL_RECORDS_SHOWN).collect();
            call.left_out = gathered
                .past_cap
                .saturating_add(gathered.past_size)
                .saturating_add(gathered.missing);
            call.updated_at = Utc::now();
            self.svc.store.update_call(call).await?;
        }
        let repo = runner::repository_of(&self.svc, &op, None, &gathered).await?;
        let program = runner::program_of(&self.svc, &op).await?;
        let place = self.svc.agents.new_agent_place(&repo).await?;
        Ok(Found {
            op,
            repo,
            program,
            place,
            gathered,
            cap,
        })
    }

    /// The disk of the run's repository, in this daemon's limits as last
    /// sampled.
    async fn repo_disk(&self, repo: RepoId) -> Result<(), Refused> {
        let Some(limits) = self.svc.agents.limits() else {
            return Ok(());
        };
        let gate = limits.gate().await.map_err(Refused::of)?;
        if gate.repos.contains(&repo) {
            return Err(Refused::by_limits(REPO_DISK));
        }
        Ok(())
    }

    /// `found`'s message composed for `call`, whose records and counts are
    /// then written from it.
    async fn composed(&self, call: &mut OperationCall, found: Found) -> Result<Prepared, Refused> {
        let prepared = runner::composed(&self.svc, call.clone(), found).map_err(Refused::of)?;
        self.svc
            .store
            .update_call_with_records(&prepared.call, &prepared.composed.handed)
            .await
            .map_err(Refused::of)?;
        call.clone_from(&prepared.call);
        Ok(prepared)
    }

    /// Writes the claimed `call` `not_run` with `refused`'s reason, then
    /// publishes and logs it.
    async fn settle_not_run(
        &self,
        claimed: &Claimed,
        mut call: OperationCall,
        refused: Refused,
    ) -> Result<(), OperationError> {
        call.state = CallState::NotRun;
        call.reason = Some(format!("not run: {}", refused.sentence));
        call.updated_at = Utc::now();
        self.svc.store.update_call(&call).await?;
        let id = call.id;
        self.svc.bus.publish(EventKind::OperationCallUpdated(call));
        logged_not_run(&claimed.monitor, &claimed.alert, id, refused.code);
        Ok(())
    }
}

/// What a claimed run goes on from, off the evaluation lock.
struct Claimed {
    monitor: Monitor,
    alert: Alert,
    op: PromptOperation,
    /// The evaluation's time: the records are read at it.
    now: DateTime<Utc>,
}

/// The alert's automatic call of `called`, `starting`, made at `now`, its
/// one record `record` when there is one.
fn automatic_call(
    monitor: &Monitor,
    alert: &Alert,
    called: Called,
    record: Option<RecordRef>,
    now: DateTime<Utc>,
) -> OperationCall {
    let records: Vec<RecordRef> = record.into_iter().collect();
    OperationCall {
        id: OperationCallId::new(),
        operation_id: called.operation_id,
        label: called.label,
        started_by: CallStarter::Alert {
            alert_id: alert.id,
            monitor_id: monitor.id.clone(),
            automatic: true,
        },
        state: CallState::Starting,
        outcome: called.outcome,
        agent_id: None,
        intent_id: None,
        record_count: u64::try_from(records.len()).unwrap_or(u64::MAX),
        records,
        left_out: 0,
        reason: None,
        created_at: now,
        updated_at: now,
    }
}

/// Logs that the alert's call `call` was not run, by `code`.
fn logged_not_run(monitor: &Monitor, alert: &Alert, call: OperationCallId, code: &'static str) {
    tracing::info!(
        monitor = %monitor.id,
        alert = %alert.id,
        call = %call,
        reason = code,
        "a monitor's operation was not run"
    );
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
