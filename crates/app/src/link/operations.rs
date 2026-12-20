//! The commands the app sends to the daemon about its prompt-based
//! operations: the operations read, made, edited and deleted; a call's
//! preview and its start; the calls read; the caps' defaults read and set;
//! and each monitor's operation read, set and taken off.
//!
//! The commands tell the model nothing: the caller dispatches the answer it
//! wants kept, and the daemon's `prompt_operations_updated`,
//! `operation_call_updated` and `monitor_updated` events carry every change
//! after it. Nothing here logs: an operation's label and prompt, a call's
//! message and reason and a follow-up's note are text the app does not
//! control.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::prompt_operation::{
    CallPreview, CallTarget, MonitorFollowUp, NewPromptOperation, OnAlert, OperationCall,
    OperationCallsQuery, OperationCaps, PromptOperation,
};
use std::rc::Rc;

use super::{CommandSource, DaemonLink, LinkError};

/// The commands about prompt-based operations. [`DaemonLink`] is the
/// production implementation; headless tests inject a fake through
/// `ShellOptions::operation_commands`. The futures are `'static` and need not
/// be `Send`, as for [`AgentCommands`](super::AgentCommands).
pub trait OperationCommands {
    /// Every operation the daemon lists: a person's own by label, then each
    /// plugin's.
    fn prompt_operations(&self)
        -> LocalBoxFuture<'static, Result<Vec<PromptOperation>, LinkError>>;
    /// Makes a person's operation.
    fn create_prompt_operation(
        &self,
        new: NewPromptOperation,
    ) -> LocalBoxFuture<'static, Result<PromptOperation, LinkError>>;
    /// Replaces a person's operation `id`.
    fn update_prompt_operation(
        &self,
        id: String,
        new: NewPromptOperation,
    ) -> LocalBoxFuture<'static, Result<PromptOperation, LinkError>>;
    /// Removes a person's operation `id`.
    fn delete_prompt_operation(&self, id: String)
        -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// `preview: true`: the message and the counts; nothing is started.
    fn preview_call(
        &self,
        id: String,
        target: CallTarget,
        repository: Option<RepoId>,
    ) -> LocalBoxFuture<'static, Result<CallPreview, LinkError>>;
    /// Starts the call. Only the call sheet's Start calls it.
    fn start_call(
        &self,
        id: String,
        target: CallTarget,
        repository: Option<RepoId>,
    ) -> LocalBoxFuture<'static, Result<OperationCall, LinkError>>;
    /// The calls `query` asks for, newest first.
    fn operation_calls(
        &self,
        query: OperationCallsQuery,
    ) -> LocalBoxFuture<'static, Result<Vec<OperationCall>, LinkError>>;
    /// The caps' defaults.
    fn operation_caps(&self) -> LocalBoxFuture<'static, Result<OperationCaps, LinkError>>;
    /// Sets both caps' defaults.
    fn set_operation_caps(
        &self,
        caps: OperationCaps,
    ) -> LocalBoxFuture<'static, Result<OperationCaps, LinkError>>;
    /// Every monitor's operation, of each monitor that runs one.
    fn monitor_follow_ups(
        &self,
    ) -> LocalBoxFuture<'static, Result<Vec<MonitorFollowUp>, LinkError>>;
    /// Monitor `monitor_id`'s operation; `None` when it runs none.
    fn monitor_on_alert(
        &self,
        monitor_id: String,
    ) -> LocalBoxFuture<'static, Result<Option<MonitorFollowUp>, LinkError>>;
    /// Sets the operation monitor `monitor_id` runs when it alerts, and its run cap.
    fn set_monitor_on_alert(
        &self,
        monitor_id: String,
        on_alert: OnAlert,
    ) -> LocalBoxFuture<'static, Result<MonitorFollowUp, LinkError>>;
    /// Takes monitor `monitor_id`'s operation off.
    fn remove_monitor_on_alert(
        &self,
        monitor_id: String,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>>;
}

/// The shell's access to [`OperationCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait OperationCommandsOf: CommandSource {
    /// The commands about prompt-based operations: the ones the shell was given,
    /// else the link's; `None` while there is neither.
    fn operation_commands(&self) -> Option<&dyn OperationCommands> {
        match self.given().get::<Rc<dyn OperationCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self
                .daemon_link()
                .map(|link| link as &dyn OperationCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> OperationCommandsOf for T {}

/// Each command is the client's call with its owned arguments, sent on the
/// link's runtime as the monitors' commands are. How long a start is waited
/// for is its caller's timer.
impl OperationCommands for DaemonLink {
    fn prompt_operations(
        &self,
    ) -> LocalBoxFuture<'static, Result<Vec<PromptOperation>, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.prompt_operations().await?) })
            .boxed_local()
    }

    fn create_prompt_operation(
        &self,
        new: NewPromptOperation,
    ) -> LocalBoxFuture<'static, Result<PromptOperation, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.create_prompt_operation(&new).await?) })
            .boxed_local()
    }

    fn update_prompt_operation(
        &self,
        id: String,
        new: NewPromptOperation,
    ) -> LocalBoxFuture<'static, Result<PromptOperation, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.update_prompt_operation(&id, &new).await?) })
            .boxed_local()
    }

    fn delete_prompt_operation(
        &self,
        id: String,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.delete_prompt_operation(&id).await?) })
            .boxed_local()
    }

    fn preview_call(
        &self,
        id: String,
        target: CallTarget,
        repository: Option<RepoId>,
    ) -> LocalBoxFuture<'static, Result<CallPreview, LinkError>> {
        self.runner()
            .run(move |c, _| async move {
                Ok(c.preview_prompt_operation(&id, &target, repository).await?)
            })
            .boxed_local()
    }

    fn start_call(
        &self,
        id: String,
        target: CallTarget,
        repository: Option<RepoId>,
    ) -> LocalBoxFuture<'static, Result<OperationCall, LinkError>> {
        self.runner().run(move |c, _| async move {
                Ok(c.call_prompt_operation(&id, &target, repository).await?)
            })
            .boxed_local()
    }

    fn operation_calls(
        &self,
        query: OperationCallsQuery,
    ) -> LocalBoxFuture<'static, Result<Vec<OperationCall>, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.operation_calls(&query).await?) })
            .boxed_local()
    }

    fn operation_caps(&self) -> LocalBoxFuture<'static, Result<OperationCaps, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.operation_caps().await?) })
            .boxed_local()
    }

    fn set_operation_caps(
        &self,
        caps: OperationCaps,
    ) -> LocalBoxFuture<'static, Result<OperationCaps, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.set_operation_caps(&caps).await?) })
            .boxed_local()
    }

    fn monitor_follow_ups(
        &self,
    ) -> LocalBoxFuture<'static, Result<Vec<MonitorFollowUp>, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.monitor_follow_ups().await?) })
            .boxed_local()
    }

    fn monitor_on_alert(
        &self,
        monitor_id: String,
    ) -> LocalBoxFuture<'static, Result<Option<MonitorFollowUp>, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.monitor_on_alert(&monitor_id).await?) })
            .boxed_local()
    }

    fn set_monitor_on_alert(
        &self,
        monitor_id: String,
        on_alert: OnAlert,
    ) -> LocalBoxFuture<'static, Result<MonitorFollowUp, LinkError>> {
        self.runner().run(move |c, _| async move { Ok(c.set_monitor_on_alert(&monitor_id, &on_alert).await?) })
            .boxed_local()
    }

    fn remove_monitor_on_alert(
        &self,
        monitor_id: String,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.remove_monitor_on_alert(&monitor_id).await?) })
            .boxed_local()
    }
}
