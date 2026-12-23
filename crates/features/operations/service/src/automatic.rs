//! A monitor's operation run by itself when one of its alerts opens. Under
//! the monitors' evaluation lock, every check that needs no slow work is made
//! here, in a fixed order; the first that refuses writes the alert's
//! automatic call `not_run` with its reason, publishes it and logs it by a
//! fixed code. When none refuses, the call is claimed `starting` and its run
//! goes on in the daemon's task scope: the records, the repository, the
//! place and the agent or the intent, each refusal there written `not_run`
//! too, a failure once something is made `failed`. No log line holds a
//! record's text, a prompt or a label.

use std::convert::Infallible;
use std::future::Future;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AlertId, OperationCallId, RepoId};
use helmsmith_protocol::intent::{AgentDefaults, Phase};
use helmsmith_protocol::monitor::{Alert, Monitor};
use helmsmith_protocol::plugin::RecordRef;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, CapSetting, OnAlert, OperationCall, OperationOutcome, PromptOperation,
    AUTOMATIC_AT_ONCE, MAX_CALL_RECORDS_SHOWN,
};

#[path = "waiting.rs"]
pub(crate) mod waiting;

use super::compose::handed_refs;
use super::gate::{AutomaticGate, GateRefusal, SlotUser, REPO_DISK};
use super::records::{gather_for_alert, Gather};
use super::rules::{
    applies_to_monitor, automatic_place, check_call_prompt, NO_LONGER_APPLIES, OPERATION_GONE,
};
use super::runner::{self, Found, Prepared};
use super::service::{ChatPlace, OperationService};
use super::OperationError;
use crate::rows::operations::{AutomaticInFlight, OperationRows};
use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_kernel::store::StoreError;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_monitors_service::AlertFollowUps;

const NO_INTENTS: &str = "an automatic run of this operation makes no intent on this daemon; \
                          run it by hand from the alert's row";
const RAN_TODAY: &str =
    "this record already had an automatic run of this operation in the last 24 hours";
const PLACE: &str = "an automatic run starts an agent only in a container, or in a sandbox as a \
                     worktree agent; this daemon's new agents of this repository work in a \
                     folder of this computer";
const STILL_STARTING: &str = "another automatic run is still starting its agent";
const POLISHING: &str = "intents made by automatic runs are already being polished on this \
                         daemon, the most it polishes at once";

/// The automatic runs of the monitors' operations.
#[derive(Clone)]
pub struct AutomaticRuns {
    svc: OperationService,
    /// The shared gate: its lock, the slot, the day and the holds every
    /// automatic start on this daemon passes.
    gate: AutomaticGate,
    /// Where each claimed run goes on, off the evaluation lock.
    tasks: TaskScope,
}

impl AutomaticRuns {
    /// The daemon's task scope is where each claimed run goes on.
    pub fn new(gate: AutomaticGate, tasks: TaskScope) -> AutomaticRuns {
        AutomaticRuns {
            svc: gate.service().clone(),
            gate,
            tasks,
        }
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

    /// The slot's refusal of a `chat` run: the call waits for a free slot
    /// rather than ending `not_run`.
    fn waits(&self) -> bool {
        matches!(self.code, "automatic_at_once" | "queue_limit")
    }

    /// The shared gate's refusal, by its own code and sentence.
    fn gate(refused: GateRefusal) -> Refused {
        Refused::new(refused.code, refused.sentence)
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
        // Taken under the monitors' lock, never the other way: the checks and
        // the claim (or the `not_run` write) are one step for every automatic
        // start on this daemon.
        let starts = self.gate.starts().mutex().lock_owned().await;
        let checked: Result<(), OperationError> = async move {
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
            let refused = self
                .first_refusal(monitor, &on_alert, &op, record.as_ref(), now, None)
                .await?;
            match refused {
                // Refused by the slot alone: it waits, tried again each minute.
                Some(refused) if op.outcome == OperationOutcome::Chat && refused.waits() => {
                    self.waiting(monitor, alert, Called::of(&op), record, refused, now)
                        .await
                }
                Some(refused) => {
                    self.not_run(monitor, alert, Called::of(&op), record, refused, now)
                        .await
                }
                None => self.claim(monitor, alert, op, record, now, starts).await,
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

    async fn minute(&self, open: &[(Monitor, Alert)], now: DateTime<Utc>) {
        self.retry_waiting(open, now).await;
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

    /// The first refusal of an automatic run of `op`: every check before the
    /// claim, then the run cap and the day's 50. A slot refusal the caps
    /// would refuse as well is the caps': a call that could not start with a
    /// free slot never waits for one.
    async fn first_refusal(
        &self,
        monitor: &Monitor,
        on_alert: &OnAlert,
        op: &PromptOperation,
        record: Option<&RecordRef>,
        now: DateTime<Utc>,
        except: Option<OperationCallId>,
    ) -> Result<Option<Refused>, OperationError> {
        match self
            .refusal_before_claim(monitor, op, record, now, except)
            .await?
        {
            Some(slot) if slot.waits() => Ok(Some(
                self.cap_refusal(monitor, on_alert, now)
                    .await?
                    .unwrap_or(slot),
            )),
            Some(refused) => Ok(Some(refused)),
            None => self.cap_refusal(monitor, on_alert, now).await,
        }
    }

    /// The first check that refuses an automatic run of `op` on `monitor`'s
    /// alert, which names `record` when the monitor is an `each` one: the
    /// operation's fit, automatic intents, the record's run of the day, the
    /// place, for an intent whether its program polishes, the program's
    /// hold, the limits, then the slot.
    ///
    /// `except` is a waiting call tried again: its own row is not the
    /// record's run of the day.
    async fn refusal_before_claim(
        &self,
        monitor: &Monitor,
        op: &PromptOperation,
        record: Option<&RecordRef>,
        now: DateTime<Utc>,
        except: Option<OperationCallId>,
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
                .automatic_run_on_record(&op.id, record, day_ago, except)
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
        if op.outcome == OperationOutcome::Intent {
            if let Err(e) = runner::polishes_under(program) {
                return Ok(Some(Refused::of(e)));
            }
        }
        if let Some(refused) = self.gate.program_refusal(program) {
            return Ok(Some(Refused::gate(refused)));
        }
        let inflight = self.svc.store.automatic_in_flight(day_ago).await?;
        if let Some(refused) = self.gate.limits_refusal(program, op.repository).await? {
            return Ok(Some(Refused::gate(refused)));
        }
        if let Some(refused) = self
            .spacing_refusal(op.outcome, &defaults, &inflight)
            .await?
        {
            return Ok(Some(refused));
        }
        match op.outcome {
            OperationOutcome::Intent => self.polishing_refusal(&inflight).await,
            OperationOutcome::Chat => Ok(self
                .gate
                .slot_refusal(now, SlotUser::Alert)
                .await?
                .map(Refused::gate)),
        }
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

    /// For `chat` while this daemon's limits space starts: another automatic
    /// run still starting its agent, an operation's or another feature's.
    async fn spacing_refusal(
        &self,
        outcome: OperationOutcome,
        defaults: &AgentDefaults,
        inflight: &AutomaticInFlight,
    ) -> Result<Option<Refused>, OperationError> {
        if outcome != OperationOutcome::Chat || !defaults.limits.spaces_starts() {
            return Ok(None);
        }
        let starting = inflight
            .starting_chat
            .saturating_add(self.gate.other_starting().await?);
        Ok((starting > 0).then(|| Refused::gate(GateRefusal::by_limits(STILL_STARTING, true))))
    }

    /// The `intent` outcome's own slot: the automatic runs' intents starting
    /// or being polished against [`AUTOMATIC_AT_ONCE`]. Another feature's
    /// starts never count in it.
    async fn polishing_refusal(
        &self,
        inflight: &AutomaticInFlight,
    ) -> Result<Option<Refused>, OperationError> {
        let at_once = count(AUTOMATIC_AT_ONCE);
        let mut polishing = count(inflight.starting_intent);
        for id in &inflight.intents {
            if polishing >= at_once {
                break;
            }
            let holds = match self.svc.store.get_intent(*id).await {
                Ok(intent) => intent.is_some_and(|i| matches!(i.phase, Phase::Polishing { .. })),
                // One that cannot be read holds its place, as a call
                // whose intent's id cannot be read does.
                Err(StoreError::Corrupt(_)) => true,
                Err(e) => return Err(e.into()),
            };
            if holds {
                polishing += 1;
            }
        }
        Ok((polishing >= at_once).then(|| {
            Refused::new(
                "polishing_at_once",
                format!("{AUTOMATIC_AT_ONCE} {POLISHING}"),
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
        Ok(self.gate.day_refusal(now).await?.map(Refused::gate))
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
        logged_not_run(&monitor.id, alert.id, id, refused.code);
        Ok(())
    }

    /// Writes the alert's automatic call `waiting` for a free slot, with
    /// `refused`'s sentence after "waits for a free slot: ", then publishes
    /// and logs it. It counts in no cap, day or slot while it waits, and only
    /// the monitors' minute ends it. An automatic call of the alert stored
    /// already is left as it is.
    async fn waiting(
        &self,
        monitor: &Monitor,
        alert: &Alert,
        called: Called,
        record: Option<RecordRef>,
        refused: Refused,
        now: DateTime<Utc>,
    ) -> Result<(), OperationError> {
        let mut call = automatic_call(monitor, alert, called, record, now);
        call.state = CallState::Waiting;
        call.reason = Some(format!("waits for a free slot: {}", refused.sentence));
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
        tracing::info!(
            monitor = %monitor.id,
            alert = %alert.id,
            call = %id,
            reason = refused.code,
            "a monitor's operation waits for a free slot"
        );
        Ok(())
    }

    /// Claims the alert's run: its call written `starting`, with the record
    /// that alerted (none for a `count` monitor), holds its slot and counts
    /// in the caps until it settles; then the run goes on in the daemon's
    /// task scope, off the evaluation lock and with `starts` given back. An
    /// alert that has its call already claims nothing.
    async fn claim(
        &self,
        monitor: &Monitor,
        alert: &Alert,
        op: PromptOperation,
        record: Option<RecordRef>,
        now: DateTime<Utc>,
        starts: tokio::sync::OwnedMutexGuard<()>,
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
        drop(starts);
        self.go_on(claimed, call);
        Ok(())
    }

    /// The claimed `call`'s run goes on in the daemon's task scope, off the
    /// evaluation lock, supervised.
    fn go_on(&self, claimed: Claimed, call: OperationCall) {
        let (monitor_id, alert_id, id) = (claimed.monitor.id.clone(), claimed.alert.id, call.id);
        let run = self.clone().run(claimed, call);
        self.tasks
            .spawn(self.clone().supervise(monitor_id, alert_id, id, run));
    }

    /// Runs the claimed call `call`'s `run` in the daemon's task scope and
    /// waits for it. However it ended, by a panic or by a return that left
    /// its call `starting` (a write of its outcome that failed), a call
    /// still `starting` is then settled, so its slot is free again: an
    /// `intent` call whose intent was made is `started` and names it; any
    /// other is written failed with [`RUN_UNRECORDED`], any agent it names
    /// closed. A call that cannot be read back or settled is warned by its
    /// monitor's and alert's ids, and left for the next start.
    async fn supervise<F>(self, monitor: String, alert: AlertId, call: OperationCallId, run: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let ended = self
            .tasks
            .run_detached(async move {
                run.await;
                Ok::<(), Infallible>(())
            })
            .await;
        // A panic is logged there, never its payload; the call says the rest.
        let _ = ended;
        let settled = match self.svc.store.call(call).await {
            Ok(Some(left)) if left.state == CallState::Starting => {
                runner::settle_unrecorded(&self.svc, left).await
            }
            Ok(_) => Ok(()),
            Err(e) => Err(OperationError::Store(e)),
        };
        if let Err(e) = settled {
            tracing::warn!(
                monitor = %monitor,
                alert = %alert,
                reason = e.reason(),
                "a monitor's operation could not be recorded"
            );
        }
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
    /// monitor's, is given them and their counts), the prompt's
    /// placeholders checked again against the records' resources, or the
    /// shape's, the repository (the operation's own, the records', then the
    /// one used last), its program and a new agent's place in that
    /// repository.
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
        check_call_prompt(&op, &gathered.sources, &self.svc.plugins.monitor_inputs().0)?;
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
        logged_not_run(&claimed.monitor.id, claimed.alert.id, id, refused.code);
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
fn logged_not_run(monitor: &str, alert: AlertId, call: OperationCallId, code: &'static str) {
    tracing::info!(
        monitor = %monitor,
        alert = %alert,
        call = %call,
        reason = code,
        "a monitor's operation was not run"
    );
}

/// A count of the store's as one to compare with.
fn count(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use helmsmith_plugin_host::StaticSecrets;
    use helmsmith_protocol::agent::{AddSourceControl, Repo};
    use helmsmith_protocol::ids::AgentId;
    use helmsmith_protocol::intent::{
        CreateIntentRequest, IntentOrigin, OperationCallOrigin, SeedInput,
    };
    use tempfile::TempDir;

    use super::*;
    use helmsmith_agent_run::fake::FakeHarness;
    use helmsmith_agents_service::rows::agents::AgentRows;
    use helmsmith_agents_service::{AgentService, AgentServiceConfig};
    use helmsmith_intents_service::rows::intents::repository_users;
    use helmsmith_intents_service::{CreateExtras, IntentService, IntentServiceConfig};
    use helmsmith_kernel::events::{DeltaHub, EventBus};
    use helmsmith_kernel::paths::Paths;
    use helmsmith_kernel::store::Store;
    use helmsmith_plugins_service::{ManagerConfig, PluginManager};
    use helmsmith_repositories_service::repo_coord::RepoCoordinator;

    const UNRECORDED: &str = "the operation's run ended without recording its outcome";

    /// The operations over a store in memory, with no plugin, no program
    /// status and no limits.
    pub(crate) async fn service() -> (TempDir, OperationService) {
        let (tmp, svc, _tasks, _repo) = parts().await;
        (tmp, svc)
    }

    /// Automatic runs over [`service`]'s, and a repository with no source
    /// control in the test's folder, whose new agents work in a folder of it.
    async fn runs() -> (TempDir, AutomaticRuns, Repo) {
        let (tmp, svc, tasks, repo) = parts().await;
        (
            tmp,
            AutomaticRuns::new(AutomaticGate::new(svc), tasks),
            repo,
        )
    }

    async fn parts() -> (TempDir, OperationService, TaskScope, Repo) {
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("no folder: {e}"));
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("the store did not open: {e}"));
        let bus = EventBus::new(64);
        let tasks = TaskScope::new();
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        let harness = Arc::new(FakeHarness::scripted(Vec::new()));
        let agents = AgentService::new(AgentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            deltas: DeltaHub::new(),
            harness: harness.clone(),
            paths: paths.clone(),
            quiet_after: Duration::from_secs(60),
            tasks: tasks.clone(),
            repo_coord: RepoCoordinator::new(
                store.clone(),
                paths.clone(),
                repository_users(&store),
            ),
            limits: None,
            programs: None,
            agent_env: None,
        });
        let intents = IntentService::new(IntentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            harness,
            agents: agents.clone(),
            paths,
            kicker: None,
            tasks: tasks.clone(),
        });
        let plugins = PluginManager::start(
            store.clone(),
            bus.clone(),
            Arc::new(StaticSecrets(Default::default())),
            Vec::new(),
            ManagerConfig::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("the manager did not start: {e}"));
        let dir = tmp.path().join("notes");
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("no repository folder: {e}"));
        let repo = agents
            .add_repo(&dir, AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("the repository was not added: {e}"));
        let svc = OperationService::new(store, bus, plugins, agents, intents, None);
        (tmp, svc, tasks, repo)
    }

    /// An automatic call of monitor `m1` with `outcome`, claimed `starting`,
    /// naming `agent` when one is given.
    async fn claimed(
        runs: &AutomaticRuns,
        agent: Option<AgentId>,
        outcome: OperationOutcome,
    ) -> OperationCall {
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
            state: CallState::Starting,
            outcome,
            agent_id: agent,
            intent_id: None,
            records: Vec::new(),
            record_count: 0,
            left_out: 0,
            reason: None,
            created_at: now,
            updated_at: now,
        };
        let inserted = runs
            .svc
            .store
            .insert_call(&call, &[], true)
            .await
            .unwrap_or_else(|e| panic!("the call was not written: {e}"));
        assert!(inserted);
        call
    }

    async fn call_of(runs: &AutomaticRuns, id: OperationCallId) -> OperationCall {
        runs.svc
            .store
            .call(id)
            .await
            .unwrap_or_else(|e| panic!("the call did not read: {e}"))
            .unwrap_or_else(|| panic!("no call {id}"))
    }

    /// The automatic `chat` calls holding a slot.
    async fn starting(runs: &AutomaticRuns) -> u32 {
        runs.svc
            .store
            .automatic_in_flight(Utc::now() - TimeDelta::hours(24))
            .await
            .unwrap_or_else(|e| panic!("the slots did not read: {e}"))
            .starting_chat
    }

    fn supervised(
        runs: &AutomaticRuns,
        call: &OperationCall,
        run: impl Future<Output = ()> + Send + 'static,
    ) -> impl Future<Output = ()> {
        runs.clone()
            .supervise("m1".to_owned(), AlertId::new(), call.id, run)
    }

    #[tokio::test]
    async fn a_run_that_panics_ends_its_call_failed_its_agent_closed_and_its_slot_free() {
        let (_tmp, runs, repo) = runs().await;
        let agent = runs
            .svc
            .agents
            .create_agent(repo.id)
            .await
            .unwrap_or_else(|e| panic!("no agent: {e}"));
        let call = claimed(&runs, Some(agent.id), OperationOutcome::Chat).await;
        let dir = runs.svc.intents.paths().operation_call_dir(call.id);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no records folder: {e}"));
        assert_eq!(starting(&runs).await, 1);
        supervised(&runs, &call, async {
            panic!("a made-up failure of the run")
        })
        .await;
        let settled = call_of(&runs, call.id).await;
        assert_eq!(
            (settled.state, settled.reason.as_deref()),
            (CallState::Failed, Some(UNRECORDED))
        );
        assert_eq!(starting(&runs).await, 0);
        let closed = runs
            .svc
            .store
            .get_agent(agent.id)
            .await
            .unwrap_or_else(|e| panic!("the agent did not read: {e}"))
            .and_then(|a| a.closed_at);
        assert!(closed.is_some(), "the run's agent is closed");
        assert!(!dir.exists(), "the call's records folder is removed");
    }

    #[tokio::test]
    async fn a_run_that_returns_leaving_its_call_starting_ends_it_failed() {
        let (_tmp, runs, _repo) = runs().await;
        let call = claimed(&runs, None, OperationOutcome::Chat).await;
        supervised(&runs, &call, async {}).await;
        let settled = call_of(&runs, call.id).await;
        assert_eq!(
            (settled.state, settled.reason.as_deref()),
            (CallState::Failed, Some(UNRECORDED))
        );
        assert_eq!(starting(&runs).await, 0);
    }

    #[tokio::test]
    async fn a_run_that_wrote_its_call_is_left_as_it_wrote_it() {
        let (_tmp, runs, _repo) = runs().await;
        let call = claimed(&runs, None, OperationOutcome::Chat).await;
        let store = runs.svc.store.clone();
        let mut written = call.clone();
        written.state = CallState::NotRun;
        written.reason = Some("not run: a made-up refusal".to_owned());
        supervised(&runs, &call, async move {
            store
                .update_call(&written)
                .await
                .unwrap_or_else(|e| panic!("the call was not written: {e}"));
        })
        .await;
        let settled = call_of(&runs, call.id).await;
        assert_eq!(
            (settled.state, settled.reason.as_deref()),
            (CallState::NotRun, Some("not run: a made-up refusal"))
        );
    }

    /// An intent in `repo` whose stored origin names the call `call`.
    async fn intent_naming(
        runs: &AutomaticRuns,
        repo: &Repo,
        call: OperationCallId,
    ) -> helmsmith_protocol::intent::Intent {
        let req = CreateIntentRequest {
            repo_id: Some(repo.id),
            kind: None,
            seed: SeedInput::Text("Sort the tickets.".to_owned()),
            more_repo_ids: Vec::new(),
            references: vec![],
        };
        let extras = CreateExtras {
            origin: Some(IntentOrigin::Operation(OperationCallOrigin {
                call_id: call,
                operation_id: "made-up:op".to_owned(),
                label: "Triage".to_owned(),
                records: Vec::new(),
                record_count: 0,
            })),
            ..CreateExtras::default()
        };
        runs.svc
            .intents
            .create_with(req, extras)
            .await
            .unwrap_or_else(|e| panic!("no intent: {e}"))
    }

    #[tokio::test]
    async fn an_intent_run_whose_intent_was_made_ends_started_naming_it() {
        // The run made its intent, then both writes of its outcome failed:
        // the stored call is still `starting` and names no intent; only the
        // intent's stored origin names the call.
        let (_tmp, runs, repo) = runs().await;
        let call = claimed(&runs, None, OperationOutcome::Intent).await;
        let intent = intent_naming(&runs, &repo, call.id).await;
        supervised(&runs, &call, async {}).await;
        let settled = call_of(&runs, call.id).await;
        assert_eq!(
            (settled.state, settled.intent_id, settled.reason.as_deref()),
            (CallState::Started, Some(intent.id), None)
        );
    }

    #[tokio::test]
    async fn an_intent_run_that_made_no_intent_of_its_own_ends_failed() {
        // Another call's intent is not this call's.
        let (_tmp, runs, repo) = runs().await;
        let call = claimed(&runs, None, OperationOutcome::Intent).await;
        intent_naming(&runs, &repo, OperationCallId::new()).await;
        supervised(&runs, &call, async {}).await;
        let settled = call_of(&runs, call.id).await;
        assert_eq!(
            (settled.state, settled.intent_id, settled.reason.as_deref()),
            (CallState::Failed, None, Some(UNRECORDED))
        );
    }

    /// Automatic runs whose gate counts a fake other feature's starts.
    async fn runs_with_other() -> (TempDir, AutomaticRuns, Arc<crate::gate::tests::FakeOther>) {
        let (tmp, svc, tasks, _repo) = parts().await;
        let gate = AutomaticGate::new(svc);
        let other = Arc::new(crate::gate::tests::FakeOther::default());
        gate.set_other(other.clone());
        (tmp, AutomaticRuns::new(gate, tasks), other)
    }

    #[tokio::test]
    async fn another_feature_s_starting_runs_space_an_alert_s_chat_run() {
        use std::sync::atomic::Ordering;
        let (_tmp, runs, other) = runs_with_other().await;
        let spaced = AgentDefaults {
            limits: helmsmith_protocol::limits::Limits {
                memory_min_free_gb: Some(4),
                ..helmsmith_protocol::limits::Limits::default()
            },
            ..AgentDefaults::default()
        };
        let none = AutomaticInFlight::default();
        let refused = |r: Result<Option<Refused>, OperationError>| {
            r.unwrap_or_else(|e| panic!("the check did not read: {e:?}"))
                .map(|r| (r.code, r.sentence))
        };
        assert_eq!(
            refused(
                runs.spacing_refusal(OperationOutcome::Chat, &spaced, &none)
                    .await
            ),
            None
        );
        other.starting.store(1, Ordering::SeqCst);
        assert_eq!(
            refused(
                runs.spacing_refusal(OperationOutcome::Chat, &spaced, &none)
                    .await
            ),
            Some((
                "limits_hold",
                format!("this daemon's limits hold new agents now: {STILL_STARTING}")
            ))
        );
        // With no spacing, a start still starting spaces nothing.
        let unspaced = AgentDefaults::default();
        assert_eq!(
            refused(
                runs.spacing_refusal(OperationOutcome::Chat, &unspaced, &none)
                    .await
            ),
            None
        );
    }

    #[tokio::test]
    async fn the_polishing_slot_ignores_other_starts() {
        use std::sync::atomic::Ordering;
        let (_tmp, runs, other) = runs_with_other().await;
        other.in_slot.store(3, Ordering::SeqCst);
        other.starting.store(3, Ordering::SeqCst);
        let refused = runs
            .polishing_refusal(&AutomaticInFlight::default())
            .await
            .unwrap_or_else(|e| panic!("the slot did not read: {e:?}"));
        assert!(refused.is_none(), "nothing is polishing");
    }

    /// A log written into memory.
    #[derive(Clone, Default)]
    struct Captured(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(|e| panic!("the log is poisoned: {e}"))
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn an_agent_the_run_closed_already_is_not_closed_again() {
        // The run's own failure closed its agent, then its write of the call
        // failed: the call names the agent, which is closed.
        let (_tmp, runs, repo) = runs().await;
        let agent = runs
            .svc
            .agents
            .create_agent(repo.id)
            .await
            .unwrap_or_else(|e| panic!("no agent: {e}"));
        runs.svc
            .agents
            .close_agent(agent.id)
            .await
            .unwrap_or_else(|e| panic!("the agent did not close: {e}"));
        let call = claimed(&runs, Some(agent.id), OperationOutcome::Chat).await;
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        // With a second dispatcher alive, `tracing` asks every dispatcher
        // about each line, the capture among them, whatever ran beside it.
        let second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::new());
        let logging = tracing::subscriber::set_default(subscriber);
        supervised(&runs, &call, async {}).await;
        drop(logging);
        drop(second);
        let settled = call_of(&runs, call.id).await;
        assert_eq!(
            (settled.state, settled.agent_id, settled.reason.as_deref()),
            (CallState::Failed, Some(agent.id), Some(UNRECORDED))
        );
        let logs = String::from_utf8(
            captured
                .0
                .lock()
                .unwrap_or_else(|e| panic!("the log is poisoned: {e}"))
                .clone(),
        )
        .unwrap_or_else(|e| panic!("the log is not UTF-8: {e}"));
        let id = call.id.to_string();
        assert!(
            logs.lines()
                .any(|l| l.contains(&id) && l.contains("run_unrecorded")),
            "the failure is logged: {logs}"
        );
        assert!(
            !logs.contains("could not close the agent"),
            "the closed agent is not closed again: {logs}"
        );
    }
}
