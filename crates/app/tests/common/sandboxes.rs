//! [`FakeSandboxes`], the sandbox record commands' stand-in, and the statuses, routes, agents
//! and rows the sandbox tests build. Every value is made up.

use std::cell::RefCell;
use std::collections::VecDeque;

use futures::FutureExt as _;
use smithagents_app::link::{LinkError, RecordAnswer, RecordsAnswer, SandboxCommands};
use smithagents_core::ids::AgentId;
use smithagents_core::sandbox::{SandboxRecord, SandboxRecordRow};

/// One read of an agent's sandbox records, as a view sent it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxCall {
    Records { agent: AgentId, limit: u32 },
    Record { agent: AgentId, record: i64 },
}

/// Stands in for the link's record reads: each call is recorded, then answered with the next
/// answer queued for its kind, else never.
#[derive(Default)]
pub struct FakeSandboxes {
    pub calls: RefCell<Vec<SandboxCall>>,
    rows: RefCell<VecDeque<Result<Vec<SandboxRecordRow>, LinkError>>>,
    records: RefCell<VecDeque<Result<SandboxRecord, LinkError>>>,
}

impl SandboxCommands for FakeSandboxes {
    fn sandbox_records(&self, agent: AgentId, limit: u32) -> RecordsAnswer {
        self.calls
            .borrow_mut()
            .push(SandboxCall::Records { agent, limit });
        match self.rows.borrow_mut().pop_front() {
            Some(answer) => async move { answer }.boxed_local(),
            None => futures::future::pending().boxed_local(),
        }
    }

    fn sandbox_record(&self, agent: AgentId, record: i64) -> RecordAnswer {
        self.calls
            .borrow_mut()
            .push(SandboxCall::Record { agent, record });
        match self.records.borrow_mut().pop_front() {
            Some(answer) => async move { answer }.boxed_local(),
            None => futures::future::pending().boxed_local(),
        }
    }
}
