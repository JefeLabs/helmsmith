//! The reads the app sends to the daemon about an agent's sandbox records: the newest of
//! them, and one with its entries. Nothing here logs: a record holds hosts, paths and
//! commands.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::sandbox::{SandboxRecord, SandboxRecordRow};

use super::{DaemonLink, LinkError};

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

impl SandboxCommands for DaemonLink {
    fn sandbox_records(&self, agent: AgentId, limit: u32) -> RecordsAnswer {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.sandbox_records(agent, None, Some(limit)).await?) })
            .boxed_local()
    }

    fn sandbox_record(&self, agent: AgentId, record: i64) -> RecordAnswer {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.sandbox_record(agent, record).await?) })
            .boxed_local()
    }
}
