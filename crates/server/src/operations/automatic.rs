//! A monitor's operation run by itself when one of its alerts opens. Under
//! the monitors' evaluation lock, every check that needs no slow work is made
//! here, in a fixed order; the first that refuses writes the alert's
//! automatic call `not_run` with its reason, publishes it and logs it by a
//! fixed code. No log line holds a record's text, a prompt or a label.

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::event::EventKind;
use smithagents_core::ids::OperationCallId;
use smithagents_core::intent::{AgentDefaults, Phase};
use smithagents_core::limits::Hold;
use smithagents_core::monitor::{Alert, Monitor};
use smithagents_core::plugin::RecordRef;
use smithagents_core::prompt_operation::{
    CallStarter, CallState, OnAlert, OperationCall, OperationOutcome, PromptOperation,
    AUTOMATIC_AT_ONCE,
};

use super::rules::{applies_to_monitor, automatic_place, defaults_refuse_automatic_chat};
use super::runner::probing_sentence;
use super::service::OperationService;
use super::OperationError;
use crate::monitors::AlertFollowUps;
use crate::program_hold::hold_sentence;
use crate::service::default_place;
use crate::store::{AutomaticInFlight, StoreError};

const GONE: &str = "the operation this monitor names no longer exists";
const NOT_APPLIES: &str = "the operation no longer applies to what this monitor watches";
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
}

impl AutomaticRuns {
    pub fn new(svc: OperationService) -> AutomaticRuns {
        AutomaticRuns { svc }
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
                    let refused = Refused::new("operation_gone", GONE);
                    return self
                        .not_run(monitor, alert, called, record, refused, now)
                        .await;
                }
                other => other?,
            };
            match self
                .refusal_before_claim(monitor, &op, record.as_ref(), now)
                .await?
            {
                Some(refused) => {
                    self.not_run(monitor, alert, Called::of(&op), record, refused, now)
                        .await
                }
                // Every check passed: nothing is written for it yet.
                None => Ok(()),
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
            return Ok(Some(Refused::new("operation_not_applies", NOT_APPLIES)));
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
        if defaults_refuse_automatic_chat(defaults) {
            return Ok(Some(Refused::new("automatic_place", PLACE)));
        }
        let Some(repo_id) = op.repository else {
            return Ok(None);
        };
        let Some(repo) = self.svc.store.get_repo(repo_id).await? else {
            return Ok(Some(Refused::of(OperationError::RepositoryGone)));
        };
        Ok(match default_place(&repo, defaults) {
            Ok((isolation, sandbox)) if automatic_place(isolation, sandbox) => None,
            Ok(_) => Some(Refused::new("automatic_place", PLACE)),
            Err(refused) => Some(Refused::of(refused)),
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
                let intent = self.svc.store.get_intent(*id).await?;
                if intent.is_some_and(|i| matches!(i.phase, Phase::Polishing { .. })) {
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
        let records: Vec<RecordRef> = record.into_iter().collect();
        let call = OperationCall {
            id: OperationCallId::new(),
            operation_id: called.operation_id,
            label: called.label,
            started_by: CallStarter::Alert {
                alert_id: alert.id,
                monitor_id: monitor.id.clone(),
                automatic: true,
            },
            state: CallState::NotRun,
            outcome: called.outcome,
            agent_id: None,
            intent_id: None,
            record_count: u64::try_from(records.len()).unwrap_or(u64::MAX),
            records,
            left_out: 0,
            reason: Some(format!("not run: {}", refused.sentence)),
            created_at: now,
            updated_at: now,
        };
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
            "a monitor's operation was not run"
        );
        Ok(())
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
