//! The reads the app sends to the daemon about an agent's sandbox records: the newest of
//! them, and one with its entries. Nothing here logs: a record holds hosts, paths and
//! commands.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::sandbox::{SandboxRecord, SandboxRecordRow};
use std::rc::Rc;

use super::{CommandSource, DaemonLink, LinkError};

/// The answer of [`SandboxCommands::sandbox_records`].
pub type RecordsAnswer = LocalBoxFuture<'static, Result<Vec<SandboxRecordRow>, LinkError>>;
/// The answer of [`SandboxCommands::sandbox_record`].
pub type RecordAnswer = LocalBoxFuture<'static, Result<SandboxRecord, LinkError>>;

/// The reads of an agent's sandbox records. [`DaemonLink`] is the production implementation;
/// headless tests inject a fake through `ShellOptions::sandbox_commands`. The futures are
/// `'static` and need not be `Send`, as for [`HostCommands`](super::HostCommands).
pub trait SandboxCommands {
    /// The agent's records, newest first, at most `limit`.
    fn sandbox_records(&self, agent: AgentId, limit: u32) -> RecordsAnswer;
    /// One record, with its entries.
    fn sandbox_record(&self, agent: AgentId, record: i64) -> RecordAnswer;
}

/// The shell's access to [`SandboxCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait SandboxCommandsOf: CommandSource {
    /// The reads of an agent's sandbox records: the ones the shell was given,
    /// else the link's; `None` while there is neither.
    fn sandbox_commands(&self) -> Option<&dyn SandboxCommands> {
        match self.given().get::<Rc<dyn SandboxCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn SandboxCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> SandboxCommandsOf for T {}

impl SandboxCommands for DaemonLink {
    fn sandbox_records(&self, agent: AgentId, limit: u32) -> RecordsAnswer {
        self.runner()
            .run(move |c, _| async move { Ok(c.sandbox_records(agent, None, Some(limit)).await?) })
            .boxed_local()
    }

    fn sandbox_record(&self, agent: AgentId, record: i64) -> RecordAnswer {
        self.runner()
            .run(move |c, _| async move { Ok(c.sandbox_record(agent, record).await?) })
            .boxed_local()
    }
}
