//! The chat commands for the tests: [`FakeChat`] stands in for the link's
//! [`ChatCommands`]. It keeps the messages a test stores and answers the reads
//! from them, records each call, opens a chat when the test says so, and
//! answers a choice with the agent it holds, changed, at once or when the
//! test releases the answer. Every value is made up
//! but [`turn_in_progress`]'s sentence, which is the daemon's.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use chrono::Utc;
use futures::channel::{mpsc, oneshot};
use futures::future::LocalBoxFuture;
use futures::{FutureExt as _, StreamExt as _};
use helmsmith_client::{ClientError, ReplyChunk, MAX_ANSWER_BYTES};
use helmsmith_desktop_app::app::link::{ChatCommands, LinkError, ReplyChunks};
use helmsmith_protocol::agent::{Agent, AgentPatch, ChatMessage, Role, TurnMode};
use helmsmith_protocol::ids::{AgentId, MessageId};
use helmsmith_protocol::parts::{
    Notice, NoticeMeta, NoticeSeverity, Part, ToolCall, ToolCallMeta, ToolKind, ToolStatus,
};

/// How the next chat is answered.
enum Opening {
    /// Opens at once, with the chunks the test sends.
    Reply(mpsc::UnboundedReceiver<Result<ReplyChunk, LinkError>>),
    /// Answers the error.
    Refuse(LinkError),
    /// Answers what the test sends, when it sends it.
    Later(oneshot::Receiver<Result<ReplyChunks, LinkError>>),
}

/// An error again: [`LinkError`] is not `Clone`, and the fake answers a
/// stored one on every read.
fn again(error: &LinkError) -> LinkError {
    match error {
        LinkError::NotConnected => LinkError::NotConnected,
        LinkError::Stopped => LinkError::Stopped,
        LinkError::Client(ClientError::Timeout) => LinkError::Client(ClientError::Timeout),
        LinkError::Client(ClientError::Connect(text)) => {
            LinkError::Client(ClientError::Connect(text.clone()))
        }
        LinkError::Client(ClientError::Transport(text)) => {
            LinkError::Client(ClientError::Transport(text.clone()))
        }
        LinkError::Client(ClientError::ResponseTooLarge { limit_bytes }) => {
            LinkError::Client(ClientError::ResponseTooLarge {
                limit_bytes: *limit_bytes,
            })
        }
        LinkError::Client(ClientError::Api {
            status,
            code,
            message,
        }) => LinkError::Client(ClientError::Api {
            status: *status,
            code: code.clone(),
            message: message.clone(),
        }),
        LinkError::Client(ClientError::Decode { path, message }) => {
            LinkError::Client(ClientError::Decode {
                path: path.clone(),
                message: message.clone(),
            })
        }
        LinkError::Client(ClientError::WebSocket(text)) => {
            LinkError::Client(ClientError::WebSocket(text.clone()))
        }
        LinkError::Client(ClientError::EventsHandshakeTooLarge) => {
            LinkError::Client(ClientError::EventsHandshakeTooLarge)
        }
        LinkError::Client(ClientError::InvalidPathSegment) => {
            LinkError::Client(ClientError::InvalidPathSegment)
        }
        LinkError::Client(_) => panic!("the fake chat cannot repeat a file's error"),
    }
}

/// Stands in for the daemon's chat: what a test stores is what the reads
/// answer, and a chat answers in the order the test queued.
#[derive(Default)]
pub struct FakeChat {
    stored: RefCell<HashMap<AgentId, Vec<ChatMessage>>>,
    openings: RefCell<VecDeque<Opening>>,
    paused: Cell<bool>,
    waiting: RefCell<Vec<oneshot::Sender<()>>>,
    failing: RefCell<Option<LinkError>>,
    too_large: RefCell<HashSet<AgentId>>,
    tail_too_large: RefCell<HashSet<AgentId>>,
    sent: RefCell<Vec<(AgentId, String)>>,
    sent_modes: RefCell<Vec<TurnMode>>,
    reads: RefCell<Vec<(AgentId, u64)>>,
    tail_reads: RefCell<Vec<(AgentId, usize)>>,
    held: RefCell<HashMap<AgentId, Agent>>,
    chosen: RefCell<Vec<(AgentId, AgentPatch)>>,
    choice_refusals: RefCell<VecDeque<LinkError>>,
    choice_releases: RefCell<VecDeque<oneshot::Receiver<()>>>,
}

impl FakeChat {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// What the reads answer for `agent`: its messages with `seq > after`.
    pub fn store(&self, agent: AgentId, messages: Vec<ChatMessage>) {
        self.stored.borrow_mut().insert(agent, messages);
    }

    /// The next chat opens at once; the chunks are what the test sends.
    pub fn reply(&self) -> mpsc::UnboundedSender<Result<ReplyChunk, LinkError>> {
        let (tx, rx) = mpsc::unbounded();
        self.openings.borrow_mut().push_back(Opening::Reply(rx));
        tx
    }

    /// The next chat answers `error`.
    pub fn refuse(&self, error: LinkError) {
        self.openings.borrow_mut().push_back(Opening::Refuse(error));
    }

    /// The next chat waits for the test to answer it.
    pub fn later(&self) -> oneshot::Sender<Result<ReplyChunks, LinkError>> {
        let (tx, rx) = oneshot::channel();
        self.openings.borrow_mut().push_back(Opening::Later(rx));
        tx
    }

    /// Reads wait from now on.
    pub fn pause_reads(&self) {
        self.paused.set(true);
    }

    /// The reads that waited answer what was stored when they were called.
    pub fn release_reads(&self) {
        self.paused.set(false);
        for waiting in self.waiting.borrow_mut().drain(..) {
            let _ = waiting.send(());
        }
    }

    /// Reads called while this is set answer `error`.
    pub fn fail_reads(&self, error: Option<LinkError>) {
        *self.failing.borrow_mut() = error;
    }

    /// `messages(agent, _)` answers `ResponseTooLarge`.
    pub fn too_large(&self, agent: AgentId) {
        self.too_large.borrow_mut().insert(agent);
    }

    /// `messages(agent, _)` answers what is stored again.
    pub fn fits_again(&self, agent: AgentId) {
        self.too_large.borrow_mut().remove(&agent);
    }

    /// `last_messages(agent, _)` answers `ResponseTooLarge`.
    pub fn tail_too_large(&self, agent: AgentId) {
        self.tail_too_large.borrow_mut().insert(agent);
    }

    /// Every message sent, in order.
    pub fn sent(&self) -> Vec<(AgentId, String)> {
        self.sent.borrow().clone()
    }

    /// The mode of every message sent, in the order of [`FakeChat::sent`].
    pub fn sent_modes(&self) -> Vec<TurnMode> {
        self.sent_modes.borrow().clone()
    }

    /// The agent and `after_seq` of every `messages` call, in order.
    pub fn reads(&self) -> Vec<(AgentId, u64)> {
        self.reads.borrow().clone()
    }

    /// The agent and `keep` of every `last_messages` call, in order.
    pub fn tail_reads(&self) -> Vec<(AgentId, usize)> {
        self.tail_reads.borrow().clone()
    }

    /// The agent a choice for `agent.id` changes and answers with.
    pub fn hold(&self, agent: Agent) {
        self.held.borrow_mut().insert(agent.id, agent);
    }

    /// The next choice answers `error` and changes nothing.
    pub fn refuse_choice(&self, error: LinkError) {
        self.choice_refusals.borrow_mut().push_back(error);
    }

    /// The next choice's answer waits until the test sends on the sender
    /// given back. The answer is decided at the call, as the daemon's write
    /// is: the held copy changes then, and the answer is that copy as it was
    /// then (or the queued refusal). A sender dropped unsent answers
    /// `LinkError::Stopped`.
    pub fn later_choice(&self) -> oneshot::Sender<()> {
        let (tx, rx) = oneshot::channel();
        self.choice_releases.borrow_mut().push_back(rx);
        tx
    }

    /// The agent and patch of every choice, in order, refused ones too.
    pub fn chosen(&self) -> Vec<(AgentId, AgentPatch)> {
        self.chosen.borrow().clone()
    }

    /// A read's answer, decided now, given when reads are not paused.
    fn answered_read(
        &self,
        answer: Result<Vec<ChatMessage>, LinkError>,
    ) -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>> {
        let release = self.paused.get().then(|| {
            let (tx, rx) = oneshot::channel();
            self.waiting.borrow_mut().push(tx);
            rx
        });
        async move {
            if let Some(release) = release {
                let _ = release.await;
            }
            answer
        }
        .boxed_local()
    }

    /// The error reads answer now, if one is set.
    fn failing_now(&self) -> Option<LinkError> {
        self.failing.borrow().as_ref().map(again)
    }
}

impl ChatCommands for FakeChat {
    fn messages(
        &self,
        agent: AgentId,
        after_seq: u64,
    ) -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>> {
        self.reads.borrow_mut().push((agent, after_seq));
        let answer = if let Some(error) = self.failing_now() {
            Err(error)
        } else if self.too_large.borrow().contains(&agent) {
            Err(LinkError::Client(ClientError::ResponseTooLarge {
                limit_bytes: MAX_ANSWER_BYTES,
            }))
        } else {
            let stored = self.stored.borrow();
            Ok(stored
                .get(&agent)
                .map(|all| all.iter().filter(|m| m.seq > after_seq).cloned().collect())
                .unwrap_or_default())
        };
        self.answered_read(answer)
    }

    fn last_messages(
        &self,
        agent: AgentId,
        keep: usize,
    ) -> LocalBoxFuture<'static, Result<Vec<ChatMessage>, LinkError>> {
        self.tail_reads.borrow_mut().push((agent, keep));
        let answer = if let Some(error) = self.failing_now() {
            Err(error)
        } else if self.tail_too_large.borrow().contains(&agent) {
            Err(LinkError::Client(ClientError::ResponseTooLarge {
                limit_bytes: MAX_ANSWER_BYTES,
            }))
        } else {
            let stored = self.stored.borrow();
            let all = stored.get(&agent).map(Vec::as_slice).unwrap_or_default();
            Ok(all[all.len().saturating_sub(keep)..].to_vec())
        };
        self.answered_read(answer)
    }

    fn chat(
        &self,
        agent: AgentId,
        text: String,
        mode: TurnMode,
    ) -> LocalBoxFuture<'static, Result<ReplyChunks, LinkError>> {
        self.sent.borrow_mut().push((agent, text));
        self.sent_modes.borrow_mut().push(mode);
        let Some(opening) = self.openings.borrow_mut().pop_front() else {
            panic!("a chat to agent {agent} was sent and no answer was queued");
        };
        async move {
            match opening {
                Opening::Reply(rx) => Ok(rx.boxed_local()),
                Opening::Refuse(error) => Err(error),
                Opening::Later(rx) => rx.await.unwrap_or(Err(LinkError::Stopped)),
            }
        }
        .boxed_local()
    }

    fn choose(
        &self,
        agent: AgentId,
        patch: AgentPatch,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        self.chosen.borrow_mut().push((agent, patch.clone()));
        let answer = match self.choice_refusals.borrow_mut().pop_front() {
            Some(error) => Err(error),
            None => {
                let mut held = self.held.borrow_mut();
                let Some(changed) = held.get_mut(&agent) else {
                    panic!("a choice for agent {agent} was made and the fake holds no such agent");
                };
                if let Some(model) = patch.model {
                    changed.model = model;
                }
                if let Some(effort) = patch.effort {
                    changed.effort = effort;
                }
                Ok(changed.clone())
            }
        };
        let release = self.choice_releases.borrow_mut().pop_front();
        async move {
            if let Some(release) = release {
                if release.await.is_err() {
                    return Err(LinkError::Stopped);
                }
            }
            answer
        }
        .boxed_local()
    }
}

/// A stored message of `agent`, made up.
pub fn message(agent: AgentId, seq: u64, role: Role, text: &str) -> ChatMessage {
    ChatMessage {
        id: MessageId::new(),
        agent_id: agent,
        seq,
        role,
        text: text.to_owned(),
        created_at: Utc::now(),
        mode: None,
        kind: None,
        part: None,
        open: false,
        rev: 0,
        updated_at: None,
        from_cli: false,
    }
}

/// A stored message of the person's to `agent`, sent in `mode`, made up.
pub fn message_as(agent: AgentId, seq: u64, text: &str, mode: TurnMode) -> ChatMessage {
    ChatMessage {
        mode: Some(mode),
        ..message(agent, seq, Role::User, text)
    }
}

/// A stored part of `agent`'s chat, made up: a tool message of the part's
/// kind, its text `text`, the part written as the daemon writes it.
pub fn part_message(agent: AgentId, seq: u64, text: &str, part: &Part) -> ChatMessage {
    let value = part
        .to_value()
        .unwrap_or_else(|e| panic!("the part did not write: {e}"));
    ChatMessage {
        kind: Some(part.kind()),
        part: Some(value),
        ..message(agent, seq, Role::Tool, text)
    }
}

/// A stored notice of the daemon's own in `agent`'s chat, made up: its
/// sentence `title`, of `severity`, from the sign-in.
pub fn notice(agent: AgentId, seq: u64, title: &str, severity: NoticeSeverity) -> ChatMessage {
    let part = Part::Notice(Notice {
        title: title.to_owned(),
        severity,
        meta: NoticeMeta {
            source: "sign_in".to_owned(),
            more: false,
            cli: None,
        },
    });
    part_message(agent, seq, title, &part)
}

/// A stored tool call in `agent`'s chat, made up: a finished read of a file.
pub fn tool_call(agent: AgentId, seq: u64) -> ChatMessage {
    let part = Part::ToolCall(ToolCall {
        tool_call_id: "toolu_01".to_owned(),
        title: "Read src/lib.rs".to_owned(),
        kind: ToolKind::Read,
        status: ToolStatus::Completed,
        raw_input: None,
        raw_output: None,
        content: Vec::new(),
        locations: Vec::new(),
        meta: ToolCallMeta {
            tool: "Read".to_owned(),
            more: false,
            ended_with_turn: false,
            diffs: Vec::new(),
            more_files: None,
            diffs_folded: None,
            sub_agent: None,
        },
    });
    part_message(agent, seq, "Read src/lib.rs", &part)
}

/// The daemon's own sentence for a message sent while the agent's turn runs.
pub const TURN_IN_PROGRESS: &str = "a turn is already in progress for this agent";

/// What the daemon answers a message sent while the agent's turn runs, with
/// the daemon's own sentence.
pub fn turn_in_progress() -> LinkError {
    turn_refused(TURN_IN_PROGRESS)
}

/// What the daemon answers a message it refuses for a turn in progress
/// (409 `turn_in_progress`), with `sentence` as its own.
pub fn turn_refused(sentence: &str) -> LinkError {
    LinkError::Client(ClientError::Api {
        status: 409,
        code: "turn_in_progress".to_owned(),
        message: sentence.to_owned(),
    })
}
