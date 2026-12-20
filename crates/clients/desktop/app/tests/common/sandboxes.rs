//! [`FakeSandboxes`], the sandbox record commands' stand-in, and the statuses, routes, agents
//! and rows the sandbox tests build. Every value is made up.

use std::cell::RefCell;
use std::collections::VecDeque;

use chrono::{DateTime, TimeDelta, Utc};
use futures::channel::oneshot;
use futures::FutureExt as _;
use helmsmith_desktop_app::app::link::{LinkError, RecordAnswer, RecordsAnswer, SandboxCommands};
use helmsmith_protocol::agent::{Agent, AgentState};
use helmsmith_protocol::ids::{AgentId, MessageId};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::program::{EngineState, ProgramsStatus};
use helmsmith_protocol::sandbox::{
    AgentSandbox, BoxPolicy, RecordState, RouteHeader, RouteKind, SandboxKind, SandboxRecord,
    SandboxRecordRow, SandboxState, SandboxStatus, SecretRoute,
};

use super::programs::programs_status;
use super::ui::agent;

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
    rows: RefCell<VecDeque<RecordsAnswer>>,
    records: RefCell<VecDeque<RecordAnswer>>,
}

/// The answer a held read of an agent's records gets once the test sends it.
pub type HeldRows = oneshot::Sender<Result<Vec<SandboxRecordRow>, LinkError>>;

/// The answer a held read of one record gets once the test sends it.
pub type HeldRecord = oneshot::Sender<Result<SandboxRecord, LinkError>>;

impl FakeSandboxes {
    /// Queues the answer of the next read of an agent's records.
    pub fn queue_rows(&self, answer: Result<Vec<SandboxRecordRow>, LinkError>) {
        self.rows
            .borrow_mut()
            .push_back(async move { answer }.boxed_local());
    }

    /// Queues, for the next read of an agent's records, an answer the test sends later
    /// through the sender returned: the read waits until then, and fails as a stopped link
    /// if the sender is dropped unsent.
    pub fn hold_rows(&self) -> HeldRows {
        let (sender, held) = oneshot::channel();
        self.rows
            .borrow_mut()
            .push_back(async move { held.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local());
        sender
    }

    /// Queues the answer of the next read of one record.
    pub fn queue_record(&self, answer: Result<SandboxRecord, LinkError>) {
        self.records
            .borrow_mut()
            .push_back(async move { answer }.boxed_local());
    }

    /// Queues, for the next read of one record, an answer the test sends later through the
    /// sender returned: the read waits until then, and fails as a stopped link if the sender is
    /// dropped unsent.
    pub fn hold_record(&self) -> HeldRecord {
        let (sender, held) = oneshot::channel();
        self.records
            .borrow_mut()
            .push_back(async move { held.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local());
        sender
    }
}

impl SandboxCommands for FakeSandboxes {
    fn sandbox_records(&self, agent: AgentId, limit: u32) -> RecordsAnswer {
        self.calls
            .borrow_mut()
            .push(SandboxCall::Records { agent, limit });
        match self.rows.borrow_mut().pop_front() {
            Some(answer) => answer,
            None => futures::future::pending().boxed_local(),
        }
    }

    fn sandbox_record(&self, agent: AgentId, record: i64) -> RecordAnswer {
        self.calls
            .borrow_mut()
            .push(SandboxCall::Record { agent, record });
        match self.records.borrow_mut().pop_front() {
            Some(answer) => answer,
            None => futures::future::pending().boxed_local(),
        }
    }
}

/// `kind`'s status in `state`, with this version, sentence and warnings.
pub fn tool_status(
    kind: SandboxKind,
    state: SandboxState,
    version: Option<&str>,
    sentence: Option<&str>,
    warnings: &[&str],
) -> SandboxStatus {
    SandboxStatus {
        provider: kind,
        state,
        version: version.map(Into::into),
        path: None,
        sentence: sentence.map(Into::into),
        warnings: warnings
            .iter()
            .map(|warning| (*warning).to_owned())
            .collect(),
    }
}

/// `programs_status(EngineState::Unknown)` with these tools' statuses.
pub fn with_tools(tools: Vec<SandboxStatus>) -> ProgramsStatus {
    let mut status = programs_status(EngineState::Unknown);
    status.sandboxes = tools;
    status
}

/// A status, no tools, whose agy row has an agent provider that declares
/// `variables` and `folder`; empty and `None` are a status that lists no
/// rule, as an older daemon's.
pub fn with_agy_rule(variables: &[&str], folder: Option<&str>) -> ProgramsStatus {
    let mut status = with_tools(Vec::new());
    let row = serde_json::json!({
        "program": "agy", "plugin_id": "agy", "name": "agy", "command": "agy",
        "state": "unsupported", "path": null, "version": null, "minimum": null,
        "installable": false, "install_url": null, "message": null, "checked_at": null,
        "sign_in_variables": variables, "sign_in_folder": folder,
    });
    status
        .programs
        .push(serde_json::from_value(row).unwrap_or_else(|e| panic!("a program's row: {e}")));
    status
}

/// The agent defaults with this default sandbox and Strands Box's tools `git`, and nothing
/// else set.
pub fn sandbox_default(default: Option<SandboxKind>) -> AgentDefaults {
    let mut defaults = AgentDefaults::default();
    defaults.isolation.sandbox.default = default;
    defaults.isolation.sandbox.strands_box.tools = vec!["git".to_owned()];
    defaults
}

/// A plain route on `variable`.
pub fn plain_route(variable: &str) -> SecretRoute {
    SecretRoute {
        variable: variable.to_owned(),
        kind: RouteKind::Plain,
        hosts: Vec::new(),
        header: None,
    }
}

/// An inject route on `variable` to `hosts` with `header`.
pub fn inject(variable: &str, hosts: &[&str], header: RouteHeader) -> SecretRoute {
    SecretRoute {
        variable: variable.to_owned(),
        kind: RouteKind::Inject,
        hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
        header: Some(header),
    }
}

/// `common::ui::agent(name)` in `state`, in `kind`'s sandbox (Strands Box's with the scoped
/// policy).
pub fn in_sandbox(name: &str, kind: SandboxKind, state: AgentState) -> Agent {
    let policy = (kind == SandboxKind::StrandsBox).then_some(BoxPolicy::Scoped);
    Agent {
        state,
        sandbox: Some(AgentSandbox {
            provider: kind,
            policy,
        }),
        ..agent(name)
    }
}

/// Record `id` of `kind`, kept in `state` for a turn that ended at 10:00 UTC on 2026-12-09,
/// its summary read from `summary`.
pub fn row(
    id: i64,
    kind: SandboxKind,
    state: RecordState,
    summary: serde_json::Value,
) -> SandboxRecordRow {
    let ended_at: DateTime<Utc> = "2026-12-09T10:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("the turn's end: {e}"));
    SandboxRecordRow {
        id,
        message_id: MessageId::new(),
        provider: kind,
        started_at: ended_at - TimeDelta::minutes(1),
        ended_at,
        state,
        summary: serde_json::from_value(summary)
            .unwrap_or_else(|e| panic!("a record's summary: {e}")),
    }
}

/// A Strands Box row of a read record: `permit` allowed, `deny` denied.
pub fn box_row(id: i64, permit: u64, deny: u64) -> SandboxRecordRow {
    let counts = serde_json::json!({"result": {"permit": permit, "deny": deny}});
    row(
        id,
        SandboxKind::StrandsBox,
        RecordState::Read,
        serde_json::json!({ "counts": counts }),
    )
}

/// A Docker Sandboxes row of a read record: `allowed` hosts allowed, `blocked` blocked.
pub fn docker_row(id: i64, allowed: u64, blocked: u64) -> SandboxRecordRow {
    let counts = serde_json::json!({"hosts": {"allowed": allowed, "blocked": blocked}});
    row(
        id,
        SandboxKind::DockerSandboxes,
        RecordState::Read,
        serde_json::json!({ "counts": counts }),
    )
}

/// The record of `row`, with these entries.
pub fn record_of(row: SandboxRecordRow, entries: Vec<serde_json::Value>) -> SandboxRecord {
    SandboxRecord {
        id: row.id,
        message_id: row.message_id,
        provider: row.provider,
        started_at: row.started_at,
        ended_at: row.ended_at,
        state: row.state,
        summary: row.summary,
        entries,
    }
}
