//! The operations as this daemon's one list: a person's own and the enabled
//! plugins', the calls that change a person's, and the event each change
//! publishes.

use std::sync::Arc;

use chrono::Utc;
use smithagents_core::event::EventKind;
use smithagents_core::prompt_operation::{NewPromptOperation, PromptOperation, MAX_OPERATIONS};

use super::rules::{check_new, declared, user};
use super::OperationError;
use crate::events::EventBus;
use crate::intents::IntentService;
use crate::monitors::MonitorService;
use crate::plugins::PluginManager;
use crate::service::AgentService;
use crate::store::Store;

/// Whether `id` is a plugin's operation (`<plugin id>:<operation id>`).
fn is_plugin_s(id: &str) -> bool {
    id.contains(':')
}

/// The operations: the one list and the calls that change it. Every change
/// runs under one lock, so two never interleave their reads and writes.
#[derive(Clone)]
pub struct OperationService {
    store: Store,
    bus: EventBus,
    plugins: PluginManager,
    /// The services a call is made through; the list and its changes use
    /// none of them.
    #[allow(dead_code)]
    agents: AgentService,
    #[allow(dead_code)]
    intents: IntentService,
    #[allow(dead_code)]
    monitors: Option<MonitorService>,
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
        OperationService {
            store,
            bus,
            plugins,
            agents,
            intents,
            monitors,
            writes: Arc::new(tokio::sync::Mutex::new(())),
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
}
