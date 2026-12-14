//! The operations as this daemon's one list: a person's own and the enabled
//! plugins', the calls that change a person's, and the event each change
//! publishes; a call of one by hand (`call`, run by `runner`), and the
//! removal of its records folder once its agent is closed.

use std::fmt;
use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Utc};
use smithagents_core::agent::AgentProgram;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::intent::AgentDefaults;
use smithagents_core::monitor::Monitor;
use smithagents_core::prompt_operation::{
    CallPreview, CallStarter, CallTarget, CapSetting, MonitorFollowUp, NewPromptOperation, OnAlert,
    OperationCall, OperationCallRequest, OperationCallsQuery, OperationOutcome, PromptOperation,
    MAX_OPERATIONS, MAX_RUN_CAP,
};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio_util::sync::CancellationToken;

use super::files::{remove_call_dir, sweep_call_dirs};
use super::rules::{
    applies_to_monitor, automatic_place, cap_range, check_new, declared,
    defaults_refuse_automatic_chat, user, AUTOMATIC_INTENTS, NO_LONGER_APPLIES, OPERATION_GONE,
};
use super::{
    automatic, runner, OperationError, NOT_FOUND, STOPPED_BEFORE_INTENT, STOPPED_BEFORE_START,
};
use crate::events::EventBus;
use crate::harness::claude::MIN_UNATTENDED_POLISH_VERSION;
use crate::intents::IntentService;
use crate::monitors::{Declared, MonitorError, MonitorService, Watched};
use crate::paths::Paths;
use crate::plugins::PluginManager;
use crate::programs::{not_shown_to_polish, polishes};
use crate::service::{default_place, AgentService, ServiceError};
use crate::store::{Store, StoreError};
use crate::tasks::TaskScope;

const NOTE_PLACE: &str = "an automatic run of this operation will not run: it starts an agent \
                          only in a container, or in a sandbox as a worktree agent";
const NOTE_NO_INTENTS: &str = "an automatic run of this operation will not run: on this daemon \
                               it makes no intent by itself; run it by hand from the alert's row";
/// The store's error for the repository an operation names, when its row
/// cannot be read while a note is worked out.
const UNREADABLE_REPOSITORY: &str = "the repository an operation names cannot be read";

/// Whether `id` is a plugin's operation (`<plugin id>:<operation id>`).
fn is_plugin_s(id: &str) -> bool {
    id.contains(':')
}

/// Where an automatic `chat` run would start its agent, as far as it is
/// known without the records ([`OperationService::chat_place`]): what a
/// follow-up's note and the check of an alert that opens both read.
pub(super) enum ChatPlace {
    /// In a container or a sandbox as a worktree agent, or not known until
    /// the run's repository is.
    Allowed,
    /// In a folder of this computer: the defaults alone, or a new agent of
    /// the operation's repository.
    OnThisComputer,
    /// The repository the operation names is no longer added.
    RepositoryGone,
    /// A new agent of the operation's repository is refused its place.
    Refused(ServiceError),
}

/// What a follow-up's note is read against, read once for a request.
struct Seen {
    watched: Vec<Watched>,
    defaults: AgentDefaults,
    /// The monitors' time: their alerts open on it, so the automatic runs
    /// those alerts make are counted on it too.
    now: DateTime<Utc>,
}

impl Seen {
    async fn now(
        ops: &OperationService,
        monitors: &MonitorService,
    ) -> Result<Seen, OperationError> {
        Ok(Seen {
            watched: ops.plugins.monitor_inputs().0,
            defaults: ops.store.agent_defaults().await?,
            now: monitors.now(),
        })
    }
}

/// The operations: the one list and the calls that change it. Every change
/// runs under one lock, the store's, so two never interleave their reads and
/// writes, whichever service over that store makes them.
#[derive(Clone)]
pub struct OperationService {
    pub(super) store: Store,
    pub(super) bus: EventBus,
    pub(super) plugins: PluginManager,
    /// The services a call is made through; the list and its changes use
    /// none of them.
    pub(super) agents: AgentService,
    pub(super) intents: IntentService,
    pub(super) monitors: Option<MonitorService>,
    writes: Arc<tokio::sync::Mutex<()>>,
    /// Whether an automatic run may make an intent.
    automatic_intents: bool,
}

impl OperationService {
    pub fn new(
        store: Store,
        bus: EventBus,
        plugins: PluginManager,
        agents: AgentService,
        intents: IntentService,
        monitors: Option<MonitorService>,
    ) -> OperationService {
        // The store's: a route makes a service for each request, and every
        // service over one store must take the same lock.
        let writes = store.operation_writes();
        OperationService {
            store,
            bus,
            plugins,
            agents,
            intents,
            monitors,
            writes,
            automatic_intents: AUTOMATIC_INTENTS,
        }
    }

    /// A person's own by label (case ignored), then each enabled plugin's in
    /// plugin order and manifest order.
    ///
    /// # Errors
    ///
    /// [`OperationError::Store`] on a database failure.
    pub async fn list(&self) -> Result<Vec<PromptOperation>, OperationError> {
        let mut own: Vec<PromptOperation> = self
            .store
            .user_operations()
            .await?
            .iter()
            .map(|stored| user(&stored.id, &stored.new))
            .collect();
        own.sort_by_cached_key(|op| (op.label.to_lowercase(), op.id.clone()));
        own.extend(self.plugins.operation_inputs().0.iter().map(declared));
        Ok(own)
    }

    /// The operation `id`: a plugin's while the plugin is enabled and loaded,
    /// else a person's.
    ///
    /// # Errors
    ///
    /// [`OperationError::NotFound`] when there is none,
    /// [`OperationError::Store`] when the row cannot be read.
    pub async fn get(&self, id: &str) -> Result<PromptOperation, OperationError> {
        if is_plugin_s(id) {
            return self
                .plugins
                .operation_inputs()
                .0
                .iter()
                .map(declared)
                .find(|op| op.id == id)
                .ok_or(OperationError::NotFound);
        }
        let stored = self
            .store
            .user_operation(id)
            .await?
            .ok_or(OperationError::NotFound)?;
        Ok(user(&stored.id, &stored.new))
    }

    /// Makes a person's operation, with a new id.
    ///
    /// # Errors
    ///
    /// [`OperationError::TooMany`] at 200 of a person's own,
    /// [`OperationError::Invalid`] with the rule broken,
    /// [`OperationError::Store`] on a database failure.
    pub async fn create(&self, new: NewPromptOperation) -> Result<PromptOperation, OperationError> {
        let _writing = self.writes.lock().await;
        if self.store.user_operation_count().await? >= MAX_OPERATIONS {
            return Err(OperationError::TooMany);
        }
        check_new(&self.store, &self.plugins.monitor_inputs().0, &new).await?;
        let id = uuid::Uuid::new_v4().to_string();
        self.store
            .insert_user_operation(&id, &new, Utc::now())
            .await?;
        self.bus.publish(EventKind::PromptOperationsUpdated {});
        Ok(user(&id, &new))
    }

    /// Replaces a person's operation.
    ///
    /// # Errors
    ///
    /// [`OperationError::NotEditable`] for a plugin's,
    /// [`OperationError::NotFound`] when there is none,
    /// [`OperationError::InUse`] when a monitor runs it and what it applies to
    /// changes, [`OperationError::Invalid`] with the rule broken,
    /// [`OperationError::Store`] on a database failure or a row that cannot be
    /// read (which is never written over).
    pub async fn update(
        &self,
        id: &str,
        new: NewPromptOperation,
    ) -> Result<PromptOperation, OperationError> {
        if is_plugin_s(id) {
            return Err(OperationError::NotEditable);
        }
        let _writing = self.writes.lock().await;
        let stored = self
            .store
            .user_operation(id)
            .await?
            .ok_or(OperationError::NotFound)?;
        if stored.new.applies_to != new.applies_to && self.monitors_running(id).await? > 0 {
            return Err(OperationError::InUse);
        }
        check_new(&self.store, &self.plugins.monitor_inputs().0, &new).await?;
        if !self
            .store
            .update_user_operation(id, &new, Utc::now())
            .await?
        {
            return Err(OperationError::NotFound);
        }
        self.bus.publish(EventKind::PromptOperationsUpdated {});
        Ok(user(id, &new))
    }

    /// Deletes a person's operation, readable or not.
    ///
    /// # Errors
    ///
    /// [`OperationError::NotEditable`] for a plugin's,
    /// [`OperationError::InUse`] when a monitor runs it,
    /// [`OperationError::NotFound`] when there is none,
    /// [`OperationError::Store`] on a database failure.
    pub async fn delete(&self, id: &str) -> Result<(), OperationError> {
        if is_plugin_s(id) {
            return Err(OperationError::NotEditable);
        }
        let _writing = self.writes.lock().await;
        if self.monitors_running(id).await? > 0 {
            return Err(OperationError::InUse);
        }
        if !self.store.delete_user_operation(id).await? {
            return Err(OperationError::NotFound);
        }
        self.bus.publish(EventKind::PromptOperationsUpdated {});
        Ok(())
    }

    /// How many monitors run operation `id`: a person's, readable or not, and
    /// a plugin's its manifest still declares. One of a plugin's no longer
    /// declared holds nothing; the monitors' purge takes its follow-up.
    async fn monitors_running(&self, id: &str) -> Result<u64, StoreError> {
        let declared: Vec<String> = self
            .plugins
            .monitor_inputs()
            .1
            .iter()
            .map(Declared::monitor_id)
            .collect();
        self.store.monitors_running(id, &declared).await
    }

    /// Calls operation `id` as `req` says: its records, its repository, its
    /// program and place, then, by its outcome, one new agent with the
    /// message or one new intent seeded with it. With `preview`, the message
    /// is answered and nothing is started.
    ///
    /// # Errors
    ///
    /// [`OperationError`]: the call's, the repository's, and the agent or
    /// intent service's refusals.
    pub async fn call(
        &self,
        id: &str,
        req: OperationCallRequest,
    ) -> Result<CallAnswer, OperationError> {
        let op = self.get(id).await?;
        let starter = self.starter(&req.target).await?;
        let prepared = runner::prepare(self, op, &req.target, req.repository, starter).await?;
        if req.preview {
            return Ok(CallAnswer::Preview(prepared.preview()));
        }
        // A call by hand is never an alert's automatic one, whose second
        // row alone is not written.
        let call = match prepared.op.outcome {
            OperationOutcome::Chat => {
                let admitted =
                    runner::admit(self, prepared.program, prepared.host_program(), false).await?;
                runner::record(self, &prepared).await?;
                runner::start_chat(self, prepared, admitted, false).await?
            }
            // Nothing of the program is asked: the intent's polish and its
            // start ask, as for every intent.
            OperationOutcome::Intent => {
                runner::record(self, &prepared).await?;
                runner::start_intent(self, prepared).await?
            }
        };
        Ok(CallAnswer::Started(call))
    }

    /// The service with automatic `intent` runs allowed or not; `new` takes
    /// [`AUTOMATIC_INTENTS`].
    #[must_use]
    pub fn with_automatic_intents(mut self, allowed: bool) -> OperationService {
        self.automatic_intents = allowed;
        self
    }

    /// Whether an automatic run may make an intent.
    pub(super) fn automatic_intents(&self) -> bool {
        self.automatic_intents
    }

    /// The monitor service; on a daemon that runs none, no monitor is there.
    fn monitor_service(&self) -> Result<&MonitorService, OperationError> {
        self.monitors
            .as_ref()
            .ok_or(OperationError::Monitor(MonitorError::NotFound))
    }

    /// Monitor `monitor_id`'s operation, its runs in the last 24 hours and a
    /// note; `None` when it has none.
    ///
    /// # Errors
    ///
    /// [`OperationError::Monitor`] for a monitor there is not (or that cannot
    /// be read), [`OperationError::Store`] when the follow-up or its
    /// operation cannot be read.
    pub async fn follow_up(
        &self,
        monitor_id: &str,
    ) -> Result<Option<MonitorFollowUp>, OperationError> {
        let monitors = self.monitor_service()?;
        let monitor = monitors.get(monitor_id).await?;
        let Some(on_alert) = self.store.follow_up(monitor_id).await? else {
            return Ok(None);
        };
        let seen = Seen::now(self, monitors).await?;
        Ok(Some(self.shown(&monitor, on_alert, &seen).await?))
    }

    /// Every monitor's that has one, in the order of the monitors' ids. One
    /// that cannot be read, or whose monitor is not listed, is left out.
    ///
    /// # Errors
    ///
    /// [`OperationError::Monitor`] when the monitors cannot be listed,
    /// [`OperationError::Store`] on a database failure.
    pub async fn follow_ups(&self) -> Result<Vec<MonitorFollowUp>, OperationError> {
        let service = self.monitor_service()?;
        let monitors = service.list(None).await?;
        let stored = self.store.follow_ups().await?;
        let seen = Seen::now(self, service).await?;
        let mut shown = Vec::new();
        for (monitor_id, on_alert) in stored {
            let Some(monitor) = monitors.iter().find(|m| m.id == monitor_id) else {
                continue;
            };
            match self.shown(monitor, on_alert, &seen).await {
                Ok(follow_up) => shown.push(follow_up),
                Err(OperationError::Store(StoreError::Corrupt(what))) => {
                    if !self.store.first_left_out_follow_up(&monitor_id) {
                        continue;
                    }
                    if what == UNREADABLE_REPOSITORY {
                        tracing::warn!(
                            monitor = %monitor_id,
                            "the repository a monitor's operation names cannot be read, so its \
                             follow-up is left out"
                        );
                    } else {
                        tracing::warn!(
                            monitor = %monitor_id,
                            "a monitor's operation cannot be read, so its follow-up is left out"
                        );
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(shown)
    }

    /// Sets monitor `monitor_id`'s operation and run cap, then publishes
    /// `monitor_updated` with the monitor. A follow-up whose note says it
    /// will not run is not refused.
    ///
    /// # Errors
    ///
    /// [`OperationError::Monitor`] for a monitor there is not (or that cannot
    /// be read: nothing is written), [`OperationError::InvalidOnAlert`] for a
    /// run cap past its bounds, an operation there is not or one that does
    /// not apply to what the monitor watches, [`OperationError::Store`] on a
    /// database failure or a stored follow-up that cannot be read (which is
    /// never written over).
    pub async fn set_follow_up(
        &self,
        monitor_id: &str,
        on_alert: OnAlert,
    ) -> Result<MonitorFollowUp, OperationError> {
        let monitors = self.monitor_service()?;
        let monitor = monitors.get(monitor_id).await?;
        if matches!(on_alert.run_cap, CapSetting::Limit(n) if !(1..=MAX_RUN_CAP).contains(&n)) {
            return Err(OperationError::InvalidOnAlert(cap_range(
                "run",
                MAX_RUN_CAP,
            )));
        }
        let seen = Seen::now(self, monitors).await?;
        {
            // The operation is not deleted or changed between its check and
            // the write.
            let _writing = self.writes.lock().await;
            let op = match self.get(&on_alert.operation_id).await {
                Err(OperationError::NotFound) => {
                    return Err(OperationError::InvalidOnAlert(NOT_FOUND.to_owned()))
                }
                other => other?,
            };
            applies_to_monitor(&op, &monitor, &seen.watched)
                .map_err(|why| OperationError::InvalidOnAlert(why.to_owned()))?;
            // Read, not used: a stored follow-up that cannot be read fails
            // here, so it is never written over.
            self.store.follow_up(monitor_id).await?;
            self.store
                .set_follow_up(monitor_id, &on_alert, Utc::now())
                .await?;
        }
        // A monitor deleted meanwhile took its follow-up with it, unless the
        // write came after: then it is taken off here.
        let monitor = match monitors.get(monitor_id).await {
            Err(MonitorError::NotFound) => {
                self.store.remove_follow_up(monitor_id).await?;
                return Err(MonitorError::NotFound.into());
            }
            other => other?,
        };
        let shown = self.shown(&monitor, on_alert, &seen).await?;
        self.bus.publish(EventKind::MonitorUpdated(monitor));
        Ok(shown)
    }

    /// Takes monitor `monitor_id`'s operation off (none set is not an error),
    /// then publishes `monitor_updated` with the monitor.
    ///
    /// # Errors
    ///
    /// [`OperationError::Monitor`] for a monitor there is not (or that cannot
    /// be read), [`OperationError::Store`] on a database failure.
    pub async fn remove_follow_up(&self, monitor_id: &str) -> Result<(), OperationError> {
        let monitors = self.monitor_service()?;
        monitors.get(monitor_id).await?;
        {
            let _writing = self.writes.lock().await;
            self.store.remove_follow_up(monitor_id).await?;
        }
        // The follow-up is gone either way; a monitor not read again is only
        // not sent, and said by its error's class. One deleted meanwhile is
        // no fault.
        match monitors.get(monitor_id).await {
            Ok(monitor) => {
                self.bus.publish(EventKind::MonitorUpdated(monitor));
            }
            Err(e @ MonitorError::NotFound) => tracing::debug!(
                monitor = %monitor_id,
                reason = e.reason(),
                "a monitor whose operation was taken off could not be read again, so no update \
                 of it was sent"
            ),
            Err(e) => tracing::warn!(
                monitor = %monitor_id,
                reason = e.reason(),
                "a monitor whose operation was taken off could not be read again, so no update \
                 of it was sent"
            ),
        }
        Ok(())
    }

    /// `on_alert` of `monitor` with its runs in the last 24 hours and its
    /// note.
    async fn shown(
        &self,
        monitor: &Monitor,
        on_alert: OnAlert,
        seen: &Seen,
    ) -> Result<MonitorFollowUp, OperationError> {
        let runs_last_day = self
            .store
            .automatic_runs_since(Some(&monitor.id), seen.now - TimeDelta::hours(24))
            .await?;
        let note = self.note(monitor, &on_alert.operation_id, seen).await?;
        Ok(MonitorFollowUp {
            monitor_id: monitor.id.clone(),
            on_alert,
            runs_last_day,
            note,
        })
    }

    /// Why an automatic run of operation `op_id` on `monitor` would not run
    /// now, the first that holds; `None` when it would.
    async fn note(
        &self,
        monitor: &Monitor,
        op_id: &str,
        seen: &Seen,
    ) -> Result<Option<String>, OperationError> {
        let op = match self.get(op_id).await {
            Err(OperationError::NotFound) => return Ok(Some(OPERATION_GONE.to_owned())),
            other => other?,
        };
        if applies_to_monitor(&op, monitor, &seen.watched).is_err() {
            return Ok(Some(NO_LONGER_APPLIES.to_owned()));
        }
        Ok(match op.outcome {
            OperationOutcome::Chat => (!self.chat_runs_unattended(&op, &seen.defaults).await?)
                .then(|| NOTE_PLACE.to_owned()),
            OperationOutcome::Intent if !self.automatic_intents => Some(NOTE_NO_INTENTS.to_owned()),
            // Its polish passes run under the default program.
            OperationOutcome::Intent => self.polish_note(seen.defaults.program).await,
        })
    }

    /// Why an automatic `intent` run whose polish runs under `program` would
    /// not run, in the order of the call's checks: a program that does not
    /// polish, then, with a program status connected and `program`
    /// runnable, a version under the floor
    /// ([`automatic::polish_version_refusal`]).
    async fn polish_note(&self, program: AgentProgram) -> Option<String> {
        if !polishes(program) {
            return Some(not_shown_to_polish(program));
        }
        let run = self.agents.programs()?.runnable(program).await.ok()?;
        let version = run.version.as_ref();
        automatic::polish_version_refusal(version).map(|_| {
            format!(
                "an automatic run of this operation will not run: it makes an intent only with \
                 Claude Code {MIN_UNATTENDED_POLISH_VERSION} or later, and {}; run it by hand \
                 from the alert's row",
                automatic::runtime_s_version(version)
            )
        })
    }

    /// Whether an automatic run of `op` would start its agent where one may
    /// be started unattended ([`Self::chat_place`]). A repository gone has
    /// its own refusal at the run; a place refused is no place an automatic
    /// run may use.
    async fn chat_runs_unattended(
        &self,
        op: &PromptOperation,
        defaults: &AgentDefaults,
    ) -> Result<bool, OperationError> {
        Ok(match self.chat_place(op, defaults).await? {
            ChatPlace::Allowed | ChatPlace::RepositoryGone => true,
            ChatPlace::OnThisComputer | ChatPlace::Refused(_) => false,
        })
    }

    /// Where an automatic `chat` run of `op` would start its agent, as far
    /// as it is known without the records: `defaults` alone, then, when the
    /// operation names its repository, a new agent of it under the same
    /// `defaults`, never read again.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the repository cannot be read; one whose row
    /// cannot be read is [`UNREADABLE_REPOSITORY`].
    pub(super) async fn chat_place(
        &self,
        op: &PromptOperation,
        defaults: &AgentDefaults,
    ) -> Result<ChatPlace, StoreError> {
        if defaults_refuse_automatic_chat(defaults) {
            return Ok(ChatPlace::OnThisComputer);
        }
        let Some(repo_id) = op.repository else {
            return Ok(ChatPlace::Allowed);
        };
        let read = self.store.get_repo(repo_id).await.map_err(|e| match e {
            // Told from the operation's own row, by a fixed sentence: the
            // parser's words could hold the row's text.
            StoreError::Corrupt(_) => StoreError::Corrupt(UNREADABLE_REPOSITORY.to_owned()),
            other => other,
        });
        let Some(repo) = read? else {
            return Ok(ChatPlace::RepositoryGone);
        };
        Ok(match default_place(&repo, defaults) {
            Ok((isolation, sandbox)) if automatic_place(isolation, sandbox) => ChatPlace::Allowed,
            Ok(_) => ChatPlace::OnThisComputer,
            Err(refused) => ChatPlace::Refused(refused),
        })
    }

    /// Who makes a call on `target` by hand: a person, or an alert from its
    /// row.
    async fn starter(&self, target: &CallTarget) -> Result<CallStarter, OperationError> {
        let CallTarget::Alert { alert_id } = target else {
            return Ok(CallStarter::Person);
        };
        let stored = self
            .store
            .alert(*alert_id)
            .await?
            .ok_or(OperationError::AlertNotFound)?;
        Ok(CallStarter::Alert {
            alert_id: *alert_id,
            monitor_id: stored.alert.monitor_id,
            automatic: false,
        })
    }

    /// At a start, before [`Self::start_housekeeping`]: settles the calls the
    /// last daemon left `starting`. One whose agent's message was recorded
    /// is `started` and keeps its agent; an `intent` call whose intent was
    /// made is `started` and names it; one whose agent was never sent its
    /// message is `failed` ([`STOPPED_BEFORE_START`]) and its agent closed,
    /// on `tasks`, after this returns; one with no agent is `failed` by its
    /// outcome ([`STOPPED_BEFORE_START`] or [`STOPPED_BEFORE_INTENT`]). An
    /// agent that cannot be closed is logged and fails nothing; one an
    /// earlier start's close left open, never messaged since, is closed
    /// again.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the calls cannot be read or written: the start
    /// fails, as when the store cannot be opened.
    pub async fn recover(&self, tasks: &TaskScope) -> Result<(), StoreError> {
        let settled = self
            .store
            .settle_starting_calls(STOPPED_BEFORE_START, STOPPED_BEFORE_INTENT, Utc::now())
            .await?;
        if !settled.unsent.is_empty() {
            // A container agent's close runs the engine, which can take
            // minutes: the daemon listens meanwhile.
            let intents = self.intents.clone();
            tasks.spawn(async move {
                for agent in settled.unsent {
                    intents.discard_agent(agent).await;
                }
            });
        }
        if settled.started > 0 {
            tracing::info!(
                count = settled.started,
                "calls of prompt-based operations left starting whose agent was sent its message or whose intent was made were marked started"
            );
        }
        if settled.failed > 0 {
            tracing::info!(
                count = settled.failed,
                "calls of prompt-based operations left starting were marked failed"
            );
        }
        Ok(())
    }

    /// At a start: removes finished calls' folders and calls kept past 30
    /// days, then, on `tasks`, removes a call's folder when its agent is
    /// closed (`agent_closed`).
    pub async fn start_housekeeping(&self, tasks: &TaskScope) {
        // Subscribed before the sweep, so a close during it is not missed.
        let live = self.bus.subscribe(None).map(|s| s.live);
        let paths = self.intents.paths().clone();
        self.sweep_at_start(&paths).await;
        match live {
            Ok(live) => {
                // Not one of the scope's tracked tasks, which would keep an
                // idle daemon from exiting: stopped by its token.
                let cancel = tasks.child_token();
                let store = self.store.clone();
                tokio::spawn(follow_closes(store, paths, live, cancel));
            }
            Err(e) => tracing::error!(
                "records folders of calls cannot follow closed agents, so they are removed at the next start: {e}"
            ),
        }
    }

    /// Removes the folders of finished calls, then the calls kept past 30
    /// days.
    async fn sweep_at_start(&self, paths: &Paths) {
        let removed = sweep(&self.store, paths).await;
        if removed > 0 {
            tracing::info!(
                count = removed,
                "records folders of finished calls were removed"
            );
        }
        let before = Utc::now() - TimeDelta::days(KEPT_DAYS);
        if let Err(e) = self.store.purge_operation_calls(before).await {
            not_swept(None, e.class());
        }
    }
}

/// Logs that finished calls could not be swept, by the store error's class,
/// and the agent whose close it followed.
fn not_swept(agent: Option<AgentId>, reason: &'static str) {
    let agent = agent.map(|id| id.to_string());
    tracing::warn!(
        agent_id = agent.as_deref(),
        reason,
        "finished calls of prompt-based operations could not be swept"
    );
}

/// How many days a finished call is kept.
const KEPT_DAYS: i64 = 30;

/// Removes the folders of finished calls and those that name no call; how
/// many. Each that could not be removed is logged by its call.
async fn sweep(store: &Store, paths: &Paths) -> u64 {
    match sweep_call_dirs(store, paths).await {
        Ok(swept) => {
            for (call, kind) in swept.failed {
                runner::not_removed(call, kind);
            }
            swept.removed
        }
        Err(e) => {
            not_swept(None, e.class());
            0
        }
    }
}

/// Removes the folder of each call of an agent once it is closed, until
/// `cancel`; on a lag, sweeps every finished call's.
async fn follow_closes(
    store: Store,
    paths: Paths,
    mut live: broadcast::Receiver<Event>,
    cancel: CancellationToken,
) {
    loop {
        let event = tokio::select! {
            () = cancel.cancelled() => return,
            event = live.recv() => event,
        };
        match event {
            Ok(Event {
                kind: EventKind::AgentClosed { agent_id },
                ..
            }) => remove_folders_of(&store, &paths, agent_id).await,
            Ok(_) => {}
            Err(RecvError::Lagged(_)) => {
                sweep(&store, &paths).await;
            }
            Err(RecvError::Closed) => return,
        }
    }
}

/// Removes the folders of `agent`'s calls.
async fn remove_folders_of(store: &Store, paths: &Paths, agent: AgentId) {
    let query = OperationCallsQuery {
        agent: Some(agent),
        limit: Some(MAX_CALLS_LISTED),
        ..OperationCallsQuery::default()
    };
    match store.calls(&query).await {
        Ok(calls) => {
            for call in calls {
                if let Err(e) = remove_call_dir(&paths.operation_call_dir(call.id)) {
                    runner::not_removed(Some(call.id), e.kind());
                }
            }
        }
        Err(e) => not_swept(Some(agent), e.class()),
    }
}

/// The most calls one listing gives.
const MAX_CALLS_LISTED: u32 = 200;

/// What a call answers.
pub enum CallAnswer {
    /// `preview: true`: the message, and nothing started.
    Preview(CallPreview),
    /// The call, `started`, with its agent.
    Started(OperationCall),
}

/// Ids and counts only: a message holds records' text, and a call the
/// label a person typed.
impl fmt::Debug for CallAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallAnswer::Preview(p) => f
                .debug_struct("Preview")
                .field("operation_id", &p.operation_id)
                .field("repository", &p.repository)
                .field("records", &p.records)
                .field("left_out", &p.left_out)
                .field("records_in_file", &p.records_in_file)
                .field("message", &p.message.len())
                .finish_non_exhaustive(),
            CallAnswer::Started(c) => f
                .debug_struct("Started")
                .field("id", &c.id)
                .field("operation_id", &c.operation_id)
                .field("state", &c.state)
                .field("agent_id", &c.agent_id)
                .field("record_count", &c.record_count)
                .field("left_out", &c.left_out)
                .finish_non_exhaustive(),
        }
    }
}
