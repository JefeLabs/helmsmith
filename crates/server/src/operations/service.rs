//! The operations as this daemon's one list: a person's own and the enabled
//! plugins', the calls that change a person's, and the event each change
//! publishes; a call of one by hand (`call`, run by `runner`), and the
//! removal of its records folder once its agent is closed.

use std::fmt;
use std::sync::Arc;

use chrono::{TimeDelta, Utc};
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::AgentId;
use smithagents_core::prompt_operation::{
    CallPreview, CallStarter, CallTarget, NewPromptOperation, OperationCall, OperationCallRequest,
    OperationCallsQuery, OperationOutcome, PromptOperation, MAX_OPERATIONS,
};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio_util::sync::CancellationToken;

use super::files::{remove_call_dir, sweep_call_dirs};
use super::rules::{check_new, declared, user};
use super::{runner, OperationError, STOPPED_BEFORE_INTENT, STOPPED_BEFORE_START};
use crate::events::EventBus;
use crate::intents::IntentService;
use crate::monitors::MonitorService;
use crate::paths::Paths;
use crate::plugins::PluginManager;
use crate::service::AgentService;
use crate::store::{Store, StoreError};
use crate::tasks::TaskScope;

/// Whether `id` is a plugin's operation (`<plugin id>:<operation id>`).
fn is_plugin_s(id: &str) -> bool {
    id.contains(':')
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
        if stored.new.applies_to != new.applies_to && self.store.monitors_running(id).await? > 0 {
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
        if self.store.monitors_running(id).await? > 0 {
            return Err(OperationError::InUse);
        }
        if !self.store.delete_user_operation(id).await? {
            return Err(OperationError::NotFound);
        }
        self.bus.publish(EventKind::PromptOperationsUpdated {});
        Ok(())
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
                runner::start_chat(self, prepared, admitted).await?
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
    /// agent that cannot be closed is logged and fails nothing.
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
                "calls of prompt-based operations left starting whose message was sent were marked started"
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
