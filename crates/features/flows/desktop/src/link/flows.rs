//! The commands the app sends about a runtime's flows: the list read and
//! fetched, one flow read, saved and deleted, and a flow's pull request.
//!
//! A flow, its id and its description are the person's own, and the
//! daemon's sentences may name them: no log line here holds any of it. A
//! failure is logged by its kind alone ([`LinkError::logged`]).

use std::rc::Rc;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::flow::{FlowList, FlowPullRequestAnswer, FlowRecord, SaveFlowRequest};

use super::{CommandSource, DaemonLink, LinkError};

/// The answer of a flows command.
pub type FlowAnswer<T> = LocalBoxFuture<'static, Result<T, LinkError>>;

/// The flows' commands. [`DaemonLink`] is the production implementation;
/// headless tests give a fake as `Rc<dyn FlowCommands>`. The futures are
/// `'static` and need not be `Send`.
pub trait FlowCommands {
    /// The runtime's flows.
    fn flows(&self) -> FlowAnswer<FlowList>;
    /// META fetched from `origin`, then the list.
    fn fetch_flows(&self) -> FlowAnswer<FlowList>;
    /// One flow, as its file holds it.
    fn flow(&self, id: &str) -> FlowAnswer<FlowRecord>;
    /// The flow saved; the record as saved.
    fn save_flow(&self, id: &str, body: SaveFlowRequest) -> FlowAnswer<FlowRecord>;
    /// The flow deleted, over the revision it was read at.
    fn delete_flow(&self, id: &str, base_revision: Option<String>) -> FlowAnswer<()>;
    /// The flow's pull request opened, once the person confirmed it may be
    /// public.
    fn open_flow_pull_request(
        &self,
        id: &str,
        public_acknowledged: bool,
    ) -> FlowAnswer<FlowPullRequestAnswer>;
}

/// The shell's access to [`FlowCommands`]: the ones the shell was given,
/// else the link's; `None` while there is neither.
pub trait FlowCommandsOf: CommandSource {
    fn flow_commands(&self) -> Option<&dyn FlowCommands> {
        match self.given().get::<Rc<dyn FlowCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn FlowCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> FlowCommandsOf for T {}

/// Each command runs on the link's runtime, so a caller that drops the
/// future does not stop a save or a delete half-way: the daemon runs those
/// to their end in any case.
impl FlowCommands for DaemonLink {
    fn flows(&self) -> FlowAnswer<FlowList> {
        self.runner()
            .run(|c, _| async move { Ok(c.flows().await?) })
            .boxed_local()
    }

    fn fetch_flows(&self) -> FlowAnswer<FlowList> {
        self.runner()
            .run(|c, _| async move { Ok(c.fetch_flows().await?) })
            .boxed_local()
    }

    fn flow(&self, id: &str) -> FlowAnswer<FlowRecord> {
        let id = id.to_owned();
        self.runner()
            .run(|c, _| async move { Ok(c.flow(&id).await?) })
            .boxed_local()
    }

    fn save_flow(&self, id: &str, body: SaveFlowRequest) -> FlowAnswer<FlowRecord> {
        let id = id.to_owned();
        self.runner()
            .run(|c, _| async move { Ok(c.save_flow(&id, &body).await?) })
            .boxed_local()
    }

    fn delete_flow(&self, id: &str, base_revision: Option<String>) -> FlowAnswer<()> {
        let id = id.to_owned();
        self.runner()
            .run(|c, _| async move { Ok(c.delete_flow(&id, base_revision.as_deref()).await?) })
            .boxed_local()
    }

    fn open_flow_pull_request(
        &self,
        id: &str,
        public_acknowledged: bool,
    ) -> FlowAnswer<FlowPullRequestAnswer> {
        let id = id.to_owned();
        self.runner()
            .run(move |c, _| async move {
                Ok(c.open_flow_pull_request(&id, public_acknowledged).await?)
            })
            .boxed_local()
    }
}
