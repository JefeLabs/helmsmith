//! Prompt-based operations, their calls, monitors' follow-ups and the caps'
//! defaults for the tests, built by hand as the daemon serves them. Every
//! value is made up.
//!
//! [`FakeOperations`] stands in for the link's operation commands: it records
//! each call and answers it when the test says so.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use chrono::{DateTime, TimeDelta, Utc};
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_app::link::{LinkError, OperationCommands};
use helmsmith_app::model::{Action, ShellModel};
use helmsmith_app::operations::{OperationsModel, OperationsRead};
use helmsmith_app::plugins_model::PluginsModel;
use helmsmith_client::ClientError;
use helmsmith_protocol::agent::{AgentProgram, Isolation, Repo};
use helmsmith_protocol::ids::{OperationCallId, RepoId};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::monitor::{Alert, AlertRecord, Monitor, MonitorKind, MonitorTarget};
use helmsmith_protocol::plugin::{PluginStatus, RecordRef, ResourceStatus};
use helmsmith_protocol::prompt_operation::{
    CallPreview, CallStarter, CallState, CallTarget, CapSetting, MonitorFollowUp,
    NewPromptOperation, OnAlert, OperationAppliesTo, OperationCall, OperationCallsQuery,
    OperationCaps, OperationOutcome, OperationScope, OperationTarget, PromptOperation,
    PromptOperationOrigin,
};
use uuid::Uuid;

use super::monitors::{alert, alert_id, monitor};
use super::tools::github_status;

/// When call 0 was made; call `n` was made `n` seconds later.
pub const CALL_TIME: &str = "2026-12-13T09:00:00Z";

pub fn call_time() -> DateTime<Utc> {
    CALL_TIME
        .parse()
        .unwrap_or_else(|e| panic!("CALL_TIME is a time: {e}"))
}

/// A person's operation `id` over GitHub's `issue` that opens a chat,
/// labelled `Triage <id>`.
pub fn operation(id: &str, scope: OperationScope) -> PromptOperation {
    PromptOperation {
        id: id.into(),
        origin: PromptOperationOrigin::User,
        label: format!("Triage {id}"),
        applies_to: OperationAppliesTo {
            target: OperationTarget::Resource {
                plugin_id: "github".into(),
                resource: "issue".into(),
            },
            scope,
        },
        prompt: "Triage this issue".into(),
        outcome: OperationOutcome::Chat,
        repository: None,
        program: None,
        model: None,
        effort: None,
        record_cap: CapSetting::Default,
    }
}

/// Plugin `plugin`'s operation `<plugin>:<id>` over its `issue`, otherwise as
/// [`operation`] builds it.
pub fn plugin_operation(plugin: &str, id: &str, scope: OperationScope) -> PromptOperation {
    let mut op = operation(&format!("{plugin}:{id}"), scope);
    op.origin = PromptOperationOrigin::Plugin {
        plugin_id: plugin.into(),
    };
    op.label = format!("Triage {id}");
    op.applies_to.target = OperationTarget::Resource {
        plugin_id: plugin.into(),
        resource: "issue".into(),
    };
    op
}

/// [`operation`] `id`, bound to every resource of `shape` in place of
/// GitHub's `issue`.
pub fn shape_operation(id: &str, scope: OperationScope, shape: &str) -> PromptOperation {
    let mut op = operation(id, scope);
    op.applies_to.target = OperationTarget::Shape {
        shape: shape.into(),
    };
    op
}

/// [`operation`] `id`, over GitHub's `pull_request` in place of its `issue`.
pub fn other_resource_operation(id: &str, scope: OperationScope) -> PromptOperation {
    let mut op = operation(id, scope);
    op.applies_to.target = OperationTarget::Resource {
        plugin_id: "github".into(),
        resource: "pull_request".into(),
    };
    op
}

/// `tools::github_status()`'s `issue`: labelled `Issues`, of shape `ticket`.
pub fn github_issue_resource() -> ResourceStatus {
    github_status()
        .resources
        .into_iter()
        .find(|resource| resource.kind == "issue")
        .unwrap_or_else(|| panic!("github_status() has no issue"))
}

/// A person's monitor `id`, labelled `label`, on and of `kind`, over GitHub's
/// `issue` (as `monitors::monitor` builds one over `pulls`).
pub fn issue_monitor(id: &str, label: &str, kind: MonitorKind) -> Monitor {
    Monitor {
        label: label.into(),
        kind,
        target: MonitorTarget::Resource {
            plugin_id: "github".into(),
            resource: "issue".into(),
        },
        ..monitor(id)
    }
}

/// `monitors::alert` `n` of `monitor_id`, about record `record_id` of
/// GitHub's `issue`.
pub fn issue_alert(n: u32, monitor_id: &str, record_id: &str) -> Alert {
    Alert {
        record: Some(AlertRecord {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: record_id.into(),
            title: format!("Issue {record_id}"),
        }),
        ..alert(n, monitor_id)
    }
}

/// Call `n`'s id: the UUID whose number is `n`.
pub fn call_id(n: u128) -> OperationCallId {
    OperationCallId(Uuid::from_u128(n))
}

/// Call `n` of operation `op1`, labelled `Triage this issue`, made
/// [`CALL_TIME`] plus `n` seconds, on one record: `42` of GitHub's `issue`.
pub fn call(n: u128, state: CallState, started_by: CallStarter) -> OperationCall {
    let seconds = i64::try_from(n).unwrap_or_else(|e| panic!("a call's number: {e}"));
    let at = call_time() + TimeDelta::seconds(seconds);
    OperationCall {
        id: call_id(n),
        operation_id: "op1".into(),
        label: "Triage this issue".into(),
        started_by,
        state,
        outcome: OperationOutcome::Chat,
        agent_id: None,
        intent_id: None,
        records: vec![RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: "42".into(),
        }],
        record_count: 1,
        left_out: 0,
        reason: None,
        created_at: at,
        updated_at: at,
    }
}

fn on_alert(alert: u128, automatic: bool) -> CallStarter {
    let n = u32::try_from(alert).unwrap_or_else(|e| panic!("an alert's number: {e}"));
    CallStarter::Alert {
        alert_id: alert_id(n),
        monitor_id: "m1".into(),
        automatic,
    }
}

/// A call monitor `m1` made by itself when alert `alert` opened.
pub fn automatic(alert: u128) -> CallStarter {
    on_alert(alert, true)
}

/// A call a person made from alert `alert`'s row.
pub fn by_hand_on(alert: u128) -> CallStarter {
    on_alert(alert, false)
}

/// Monitor `monitor`'s follow-up: operation `operation` with the default run
/// cap, no run in the last day and no note.
pub fn follow_up(monitor: &str, operation: &str) -> MonitorFollowUp {
    MonitorFollowUp {
        monitor_id: monitor.into(),
        on_alert: OnAlert {
            operation_id: operation.into(),
            run_cap: CapSetting::Default,
        },
        runs_last_day: 0,
        note: None,
    }
}

/// The caps' defaults; `None` is no limit.
pub fn caps(record: Option<u32>, run: Option<u32>) -> OperationCaps {
    OperationCaps {
        record_cap: record,
        run_cap: run,
    }
}

/// The plugins as a model holds them once `tools::github_status()` is loaded:
/// GitHub's `issue` is labelled `Issues`.
pub fn plugins_with_github() -> PluginsModel {
    plugins_with(vec![github_status()])
}

/// The plugins as a model holds them once `plugins` are loaded, in that order.
pub fn plugins_with(plugins: Vec<PluginStatus>) -> PluginsModel {
    let mut model = ShellModel::new();
    model.apply(Action::PluginsLoaded {
        plugins,
        tools: Vec::new(),
    });
    model.plugins().clone()
}

/// Agent defaults whose new agents use `program`, every other default as it
/// starts.
pub fn defaults_with(program: AgentProgram) -> AgentDefaults {
    AgentDefaults {
        program,
        ..AgentDefaults::default()
    }
}

/// Agent defaults whose new agents are in a container, every other default
/// as it starts.
pub fn container_defaults() -> AgentDefaults {
    let mut defaults = AgentDefaults::default();
    defaults.isolation.default = Isolation::Container;
    defaults
}

/// Repository id `n`.
pub fn repo_id(n: u128) -> RepoId {
    RepoId(Uuid::from_u128(n))
}

/// What a preview of operation `triage` answers: `records` records handed
/// over and `left_out` left out, in a file or in the message, repository
/// [`repo_id`] 1, a chat, and the message `Triage this issue`.
pub fn preview(records: u64, left_out: u64, in_file: bool) -> CallPreview {
    CallPreview {
        operation_id: "triage".into(),
        repository: repo_id(1),
        records,
        left_out,
        records_in_file: in_file,
        outcome: OperationOutcome::Chat,
        message: "Triage this issue".into(),
    }
}

/// Repository `n`, a plain folder at `path`, added at [`CALL_TIME`].
pub fn repo_at(path: &str, n: u128) -> Repo {
    Repo {
        id: repo_id(n),
        path: path.into(),
        source_control: None,
        created_at: call_time(),
    }
}

/// `call`, given the records `ids` of GitHub's `issue`, `count` of them in all.
pub fn with_records(call: OperationCall, ids: &[&str], count: u64) -> OperationCall {
    OperationCall {
        records: ids
            .iter()
            .map(|id| RecordRef {
                plugin_id: "github".into(),
                resource: "issue".into(),
                id: (*id).into(),
            })
            .collect(),
        record_count: count,
        ..call
    }
}

/// `call`, given three records of two resources: issues `1` and `2` and pull request `3`.
pub fn with_mixed_resources(call: OperationCall) -> OperationCall {
    let mut call = with_records(call, &["1", "2"], 3);
    call.records.push(RecordRef {
        plugin_id: "github".into(),
        resource: "pull_request".into(),
        id: "3".into(),
    });
    call
}

/// Read 1 of a connect: two operations (`op1` on a row, `op2` on a
/// selection), no follow-up, the caps 2000 and 5, and no call.
pub fn loaded() -> OperationsRead {
    OperationsRead {
        number: 1,
        operations: Some(vec![
            operation("op1", OperationScope::Row),
            operation("op2", OperationScope::Selection),
        ]),
        follow_ups: Some(Vec::new()),
        caps: Some(caps(Some(2000), Some(5))),
        calls: Some(Vec::new()),
        failure: None,
    }
}

/// A model that loaded `operations` and `caps`, with no follow-up and no
/// call.
pub fn loaded_with(operations: Vec<PromptOperation>, caps: OperationCaps) -> OperationsModel {
    let mut model = OperationsModel::default();
    model.load(OperationsRead {
        number: 1,
        operations: Some(operations),
        follow_ups: Some(Vec::new()),
        caps: Some(caps),
        calls: Some(Vec::new()),
        failure: None,
    });
    model
}

/// One operation command, as the app sent it.
#[derive(Debug, Clone, PartialEq)]
pub enum OpCommand {
    Operations,
    Create(NewPromptOperation),
    Update {
        id: String,
        new: NewPromptOperation,
    },
    Delete(String),
    Preview {
        id: String,
        target: CallTarget,
        repository: Option<RepoId>,
    },
    Start {
        id: String,
        target: CallTarget,
        repository: Option<RepoId>,
    },
    Calls(OperationCallsQuery),
    Caps,
    SetCaps(OperationCaps),
    FollowUps,
    OnAlert(String),
    SetOnAlert {
        monitor: String,
        on_alert: OnAlert,
    },
    RemoveOnAlert(String),
}

/// The answers queued for each kind of command, the commands sent and the
/// commands held back.
#[derive(Default)]
struct Inner {
    sent: RefCell<Vec<OpCommand>>,
    operations: RefCell<VecDeque<Result<Vec<PromptOperation>, LinkError>>>,
    operation: RefCell<VecDeque<Result<PromptOperation, LinkError>>>,
    delete: RefCell<VecDeque<Result<(), LinkError>>>,
    preview: RefCell<VecDeque<Result<CallPreview, LinkError>>>,
    start: RefCell<VecDeque<Result<OperationCall, LinkError>>>,
    calls: RefCell<VecDeque<Result<Vec<OperationCall>, LinkError>>>,
    caps: RefCell<VecDeque<Result<OperationCaps, LinkError>>>,
    follow_ups: RefCell<VecDeque<Result<Vec<MonitorFollowUp>, LinkError>>>,
    on_alert: RefCell<VecDeque<Result<Option<MonitorFollowUp>, LinkError>>>,
    set_on_alert: RefCell<VecDeque<Result<MonitorFollowUp, LinkError>>>,
    remove_on_alert: RefCell<VecDeque<Result<(), LinkError>>>,
    held: Cell<bool>,
    /// Each held command, as what answers it from its queue.
    pending: RefCell<Vec<Box<dyn FnOnce()>>>,
}

/// Which queue answers a command.
type Queue<T> = fn(&Inner) -> &RefCell<VecDeque<Result<T, LinkError>>>;

/// The next answer of `queue`, or the refusal of a command nobody answered.
fn next_answer<T>(inner: &Inner, queue: Queue<T>) -> Result<T, LinkError> {
    queue(inner).borrow_mut().pop_front().unwrap_or_else(|| {
        Err(FakeOperations::api_error(
            500,
            "internal",
            "no answer queued",
        ))
    })
}

/// Records each call and answers it from a queue of answers per command, in
/// order. While the fake holds answers, a call waits; [`release`](Self::release)
/// lets every waiting call take its queued answer, and
/// [`release_last`](Self::release_last) the last one alone. A clone shares the
/// queues and the record.
#[derive(Clone, Default)]
pub struct FakeOperations {
    inner: Rc<Inner>,
}

impl FakeOperations {
    /// The daemon's refusal with this status, code and message (as
    /// `FakeMonitors::api_error`).
    pub fn api_error(status: u16, code: &str, message: &str) -> LinkError {
        LinkError::Client(ClientError::Api {
            status,
            code: code.to_owned(),
            message: message.to_owned(),
        })
    }

    /// The answer of the next read of the operations.
    pub fn answer_operations(&self, result: Result<Vec<PromptOperation>, LinkError>) {
        self.inner.operations.borrow_mut().push_back(result);
    }

    /// The answer of the next create or update.
    pub fn answer_operation(&self, result: Result<PromptOperation, LinkError>) {
        self.inner.operation.borrow_mut().push_back(result);
    }

    /// The answer of the next delete.
    pub fn answer_delete(&self, result: Result<(), LinkError>) {
        self.inner.delete.borrow_mut().push_back(result);
    }

    /// The answer of the next preview.
    pub fn answer_preview(&self, result: Result<CallPreview, LinkError>) {
        self.inner.preview.borrow_mut().push_back(result);
    }

    /// The answer of the next start.
    pub fn answer_start(&self, result: Result<OperationCall, LinkError>) {
        self.inner.start.borrow_mut().push_back(result);
    }

    /// The answer of the next read of the calls.
    pub fn answer_calls(&self, result: Result<Vec<OperationCall>, LinkError>) {
        self.inner.calls.borrow_mut().push_back(result);
    }

    /// The answer of the next read or change of the caps.
    pub fn answer_caps(&self, result: Result<OperationCaps, LinkError>) {
        self.inner.caps.borrow_mut().push_back(result);
    }

    /// The answer of the next read of the follow-ups.
    pub fn answer_follow_ups(&self, result: Result<Vec<MonitorFollowUp>, LinkError>) {
        self.inner.follow_ups.borrow_mut().push_back(result);
    }

    /// The answer of the next read of one monitor's operation.
    pub fn answer_on_alert(&self, result: Result<Option<MonitorFollowUp>, LinkError>) {
        self.inner.on_alert.borrow_mut().push_back(result);
    }

    /// The answer of the next setting of a monitor's operation.
    pub fn answer_set_on_alert(&self, result: Result<MonitorFollowUp, LinkError>) {
        self.inner.set_on_alert.borrow_mut().push_back(result);
    }

    /// The answer of the next taking off of a monitor's operation.
    pub fn answer_remove_on_alert(&self, result: Result<(), LinkError>) {
        self.inner.remove_on_alert.borrow_mut().push_back(result);
    }

    /// Answers the four reads of a connect: `loaded()`'s lists and no call.
    pub fn answer_connect(&self) {
        let read = loaded();
        self.answer_operations(Ok(read.operations.unwrap_or_default()));
        self.answer_follow_ups(Ok(read.follow_ups.unwrap_or_default()));
        self.answer_caps(
            read.caps
                .ok_or_else(|| Self::api_error(500, "internal", "loaded() has no caps")),
        );
        self.answer_calls(Ok(Vec::new()));
    }

    /// From now on a call is held until [`release`](Self::release): it never
    /// completes by itself, so a test of a time-out advances the executor's
    /// clock.
    pub fn hold_answers(&self) {
        self.inner.held.set(true);
    }

    /// Ends the hold: each call held so far takes its answer from its queue,
    /// in the order the calls were made.
    pub fn release(&self) {
        self.inner.held.set(false);
        let waiting = std::mem::take(&mut *self.inner.pending.borrow_mut());
        for answer in waiting {
            answer();
        }
    }

    /// Answers the call held last from its queue and keeps the hold, so held
    /// calls can answer in another order than they were made; nothing when
    /// no call waits.
    pub fn release_last(&self) {
        let last = self.inner.pending.borrow_mut().pop();
        if let Some(answer) = last {
            answer();
        }
    }

    /// The commands sent so far, in order.
    pub fn sent(&self) -> Vec<OpCommand> {
        self.inner.sent.borrow().clone()
    }

    /// Records `command`, then answers it from `queue` at once, or when the
    /// fake is released if it holds answers.
    fn reply<T: 'static>(
        &self,
        command: OpCommand,
        queue: Queue<T>,
    ) -> LocalBoxFuture<'static, Result<T, LinkError>> {
        self.inner.sent.borrow_mut().push(command);
        if !self.inner.held.get() {
            let answer = next_answer(&self.inner, queue);
            return async move { answer }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        self.inner.pending.borrow_mut().push(Box::new(move || {
            let _ = tx.send(next_answer(&inner, queue));
        }));
        async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
    }
}

impl OperationCommands for FakeOperations {
    fn prompt_operations(
        &self,
    ) -> LocalBoxFuture<'static, Result<Vec<PromptOperation>, LinkError>> {
        self.reply(OpCommand::Operations, |i| &i.operations)
    }

    fn create_prompt_operation(
        &self,
        new: NewPromptOperation,
    ) -> LocalBoxFuture<'static, Result<PromptOperation, LinkError>> {
        self.reply(OpCommand::Create(new), |i| &i.operation)
    }

    fn update_prompt_operation(
        &self,
        id: String,
        new: NewPromptOperation,
    ) -> LocalBoxFuture<'static, Result<PromptOperation, LinkError>> {
        self.reply(OpCommand::Update { id, new }, |i| &i.operation)
    }

    fn delete_prompt_operation(
        &self,
        id: String,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.reply(OpCommand::Delete(id), |i| &i.delete)
    }

    fn preview_call(
        &self,
        id: String,
        target: CallTarget,
        repository: Option<RepoId>,
    ) -> LocalBoxFuture<'static, Result<CallPreview, LinkError>> {
        self.reply(
            OpCommand::Preview {
                id,
                target,
                repository,
            },
            |i| &i.preview,
        )
    }

    fn start_call(
        &self,
        id: String,
        target: CallTarget,
        repository: Option<RepoId>,
    ) -> LocalBoxFuture<'static, Result<OperationCall, LinkError>> {
        self.reply(
            OpCommand::Start {
                id,
                target,
                repository,
            },
            |i| &i.start,
        )
    }

    fn operation_calls(
        &self,
        query: OperationCallsQuery,
    ) -> LocalBoxFuture<'static, Result<Vec<OperationCall>, LinkError>> {
        self.reply(OpCommand::Calls(query), |i| &i.calls)
    }

    fn operation_caps(&self) -> LocalBoxFuture<'static, Result<OperationCaps, LinkError>> {
        self.reply(OpCommand::Caps, |i| &i.caps)
    }

    fn set_operation_caps(
        &self,
        caps: OperationCaps,
    ) -> LocalBoxFuture<'static, Result<OperationCaps, LinkError>> {
        self.reply(OpCommand::SetCaps(caps), |i| &i.caps)
    }

    fn monitor_follow_ups(
        &self,
    ) -> LocalBoxFuture<'static, Result<Vec<MonitorFollowUp>, LinkError>> {
        self.reply(OpCommand::FollowUps, |i| &i.follow_ups)
    }

    fn monitor_on_alert(
        &self,
        monitor_id: String,
    ) -> LocalBoxFuture<'static, Result<Option<MonitorFollowUp>, LinkError>> {
        self.reply(OpCommand::OnAlert(monitor_id), |i| &i.on_alert)
    }

    fn set_monitor_on_alert(
        &self,
        monitor_id: String,
        on_alert: OnAlert,
    ) -> LocalBoxFuture<'static, Result<MonitorFollowUp, LinkError>> {
        self.reply(
            OpCommand::SetOnAlert {
                monitor: monitor_id,
                on_alert,
            },
            |i| &i.set_on_alert,
        )
    }

    fn remove_monitor_on_alert(
        &self,
        monitor_id: String,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.reply(OpCommand::RemoveOnAlert(monitor_id), |i| &i.remove_on_alert)
    }
}
