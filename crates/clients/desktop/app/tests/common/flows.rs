//! [`FakeFlows`] stands in for the link's flows commands: it records each
//! call, and answers it with the next reply queued, or when the test says
//! so, in any order. Flows and lists are made up: the flow
//! `review-and-ship`, the repository `octo/alpha`.

use std::cell::RefCell;
use std::collections::VecDeque;

use futures::channel::oneshot;
use futures::FutureExt as _;
use helmsmith_client::ClientError;
use helmsmith_desktop_app::app::link::{FlowAnswer, FlowCommands, LinkError};
use helmsmith_protocol::flow::{
    FlowList, FlowPlace, FlowPullRequestAnswer, FlowRecord, FlowSummary, FlowsKept, SaveFlowRequest,
};
use serde_json::{json, Value};

/// One flows command, as it was sent.
#[derive(Debug, Clone, PartialEq)]
pub enum FlowCall {
    List,
    Fetch,
    Read(String),
    Save(String, SaveFlowRequest),
    Delete(String, Option<String>),
    PullRequest(String, bool),
}

/// The daemon's answer to a flows command, or a failure.
pub enum FlowReply {
    List(FlowList),
    Record(FlowRecord),
    Deleted,
    PullRequest(FlowPullRequestAnswer),
    Failed(LinkError),
}

impl FlowReply {
    /// A refusal of the daemon's, with its code and sentence.
    pub fn refused(status: u16, code: &str, message: &str) -> Self {
        FlowReply::Failed(LinkError::Client(ClientError::Api {
            status,
            code: code.into(),
            message: message.into(),
        }))
    }

    fn kind(&self) -> &'static str {
        match self {
            FlowReply::List(_) => "a list",
            FlowReply::Record(_) => "a record",
            FlowReply::Deleted => "a deletion",
            FlowReply::PullRequest(_) => "a pull request",
            FlowReply::Failed(_) => "a failure",
        }
    }
}

fn list_of(reply: FlowReply) -> Result<FlowList, LinkError> {
    match reply {
        FlowReply::List(list) => Ok(list),
        FlowReply::Failed(e) => Err(e),
        other => panic!("a list was answered with {}", other.kind()),
    }
}

fn record_of(reply: FlowReply) -> Result<FlowRecord, LinkError> {
    match reply {
        FlowReply::Record(record) => Ok(record),
        FlowReply::Failed(e) => Err(e),
        other => panic!("a record was answered with {}", other.kind()),
    }
}

fn deleted_of(reply: FlowReply) -> Result<(), LinkError> {
    match reply {
        FlowReply::Deleted => Ok(()),
        FlowReply::Failed(e) => Err(e),
        other => panic!("a deletion was answered with {}", other.kind()),
    }
}

fn pull_request_of(reply: FlowReply) -> Result<FlowPullRequestAnswer, LinkError> {
    match reply {
        FlowReply::PullRequest(answer) => Ok(answer),
        FlowReply::Failed(e) => Err(e),
        other => panic!("a pull request was answered with {}", other.kind()),
    }
}

/// Flows commands that record each call in `calls`, then answer it with the
/// next reply [`FakeFlows::queue`]d, or else wait until the test answers
/// it ([`FakeFlows::answer`], [`FakeFlows::answer_at`]).
#[derive(Default)]
pub struct FakeFlows {
    pub calls: RefCell<Vec<FlowCall>>,
    replies: RefCell<VecDeque<FlowReply>>,
    /// The answers of the list's reads, apart: a view reads the list by itself, and never
    /// takes an answer queued for another call.
    lists: RefCell<VecDeque<FlowReply>>,
    pending: RefCell<Vec<(FlowCall, oneshot::Sender<FlowReply>)>>,
}

impl FakeFlows {
    /// The answer of the next call.
    pub fn queue(&self, reply: FlowReply) {
        self.replies.borrow_mut().push_back(reply);
    }

    /// The answer of the next read of the list. A read with none queued here takes the next
    /// queued answer only when it is a list's.
    pub fn queue_list(&self, reply: FlowReply) {
        self.lists.borrow_mut().push_back(reply);
    }

    /// The calls made so far.
    pub fn calls(&self) -> Vec<FlowCall> {
        self.calls.borrow().clone()
    }

    /// How many calls wait for an answer.
    pub fn waiting(&self) -> usize {
        self.pending.borrow().len()
    }

    /// Answers the oldest call still waiting.
    pub fn answer(&self, reply: FlowReply) {
        self.answer_at(0, reply);
    }

    /// Answers the call waiting at `index`, oldest first.
    pub fn answer_at(&self, index: usize, reply: FlowReply) {
        let (_, sender) = self.pending.borrow_mut().remove(index);
        let _ = sender.send(reply);
    }

    fn reply<T: 'static>(
        &self,
        call: FlowCall,
        take: fn(FlowReply) -> Result<T, LinkError>,
    ) -> FlowAnswer<T> {
        self.calls.borrow_mut().push(call.clone());
        let reply = if call == FlowCall::List {
            let own = self.lists.borrow_mut().pop_front();
            own.or_else(|| {
                let mut replies = self.replies.borrow_mut();
                matches!(replies.front(), Some(FlowReply::List(_)))
                    .then(|| replies.pop_front())
                    .flatten()
            })
        } else {
            self.replies.borrow_mut().pop_front()
        };
        if let Some(reply) = reply {
            let answer = take(reply);
            return async move { answer }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        self.pending.borrow_mut().push((call, tx));
        async move {
            match rx.await {
                Ok(reply) => take(reply),
                Err(_) => Err(LinkError::Stopped),
            }
        }
        .boxed_local()
    }
}

impl FlowCommands for FakeFlows {
    fn flows(&self) -> FlowAnswer<FlowList> {
        self.reply(FlowCall::List, list_of)
    }

    fn fetch_flows(&self) -> FlowAnswer<FlowList> {
        self.reply(FlowCall::Fetch, list_of)
    }

    fn flow(&self, id: &str) -> FlowAnswer<FlowRecord> {
        self.reply(FlowCall::Read(id.into()), record_of)
    }

    fn save_flow(&self, id: &str, body: SaveFlowRequest) -> FlowAnswer<FlowRecord> {
        self.reply(FlowCall::Save(id.into(), body), record_of)
    }

    fn delete_flow(&self, id: &str, base_revision: Option<String>) -> FlowAnswer<()> {
        self.reply(FlowCall::Delete(id.into(), base_revision), deleted_of)
    }

    fn open_flow_pull_request(
        &self,
        id: &str,
        public_acknowledged: bool,
    ) -> FlowAnswer<FlowPullRequestAnswer> {
        self.reply(
            FlowCall::PullRequest(id.into(), public_acknowledged),
            pull_request_of,
        )
    }
}

/// A flow `id` with one step.
pub fn flow(id: &str) -> Value {
    json!({
        "id": id,
        "nodes": [{ "id": "start", "kind": "trigger", "config": { "kind": "manual" } }],
        "edges": []
    })
}

/// A valid flow `id` on META's main branch, at `revision`, listed with
/// [`flow`]'s one step.
pub fn summary(id: &str, revision: &str) -> FlowSummary {
    FlowSummary {
        id: id.into(),
        description: None,
        place: FlowPlace::Main,
        branch: None,
        revision: revision.into(),
        valid: true,
        problem: None,
        not_run: 0,
        deleted: false,
        read_only: false,
        steps: vec!["start".into()],
        step_count: 1,
    }
}

/// A list of `flows`, kept in META.
pub fn list(flows: Vec<FlowSummary>) -> FlowList {
    FlowList {
        flows,
        left_out: 0,
        unreadable: Vec::new(),
        kept: FlowsKept::Meta,
    }
}
