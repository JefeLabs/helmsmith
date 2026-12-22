//! The chats domain: one chat for each open agent tab.
//!
//! [`ChatsState`] keeps a session for each agent whose tab is open: its
//! [`Transcript`], the reads it owes and makes, the reply it streams, and the
//! sentence it shows under the chat. It takes the stored messages the agents
//! domain's events bring. It also keeps, by agent and for the app's run, the
//! text a closed tab leaves behind, for that agent's next tab, the mode the
//! person chose in the agent's composer, and the model and thinking choices
//! made in it (how many of each, those not yet answered, and those waiting
//! for the one in flight); all three are dropped with an agent the agents
//! domain no longer holds.
//!
//! **One rule for reads.**
//! - A read is owed when the session is made, at each `Connected`, when the
//!   reply's stream ends, when a send gets no answer, and after a failed read.
//! - It is tried only while connected and while no read of the session runs:
//!   when it becomes owed (but not after a failure), at each `Connected`, and
//!   when the session's tab is shown again. A read owed while one runs is
//!   made at once after it.
//! - It asks for the messages after [`Transcript::whole_through`], as that
//!   stands when the read is tried.
//! - A turn is settled only by a read begun after the turn began settling.
//!
//! Nothing here logs a message, a chunk, an error chunk's text, an agent's
//! name or a daemon's sentence: a line holds the agent's id, a kind, and a
//! failure's [`LinkError::logged`] line. Drafts are never written anywhere.

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use futures::future::LocalBoxFuture;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, Subscription, Task, WeakEntity,
};
use helmsmith_client::{ClientError, ReplyChunk};
use helmsmith_protocol::agent::{
    Agent, AgentPatch, AgentState, ChatMessage, Effort, Role, TurnMode,
};
use helmsmith_protocol::ids::AgentId;

use super::agents::{WorkspaceAgentsEvent, WorkspaceAgentsState};
use super::domains::{ConnectionEvent, ConnectionState};
use super::tabs::TabsState;
use super::{ShellServices, StateParts};
use crate::chat_vm::{
    given_back, opening_mode, send_allowed, Settled, Transcript, GO_AHEAD_TEXT, LOST, NO_ANSWER,
    STILL_WORKING,
};
use crate::link::chat::ChatCommandsOf;
use crate::link::{ChatCommands, LinkError, ReplyChunks};
use crate::model::{CenterTab, Connection};
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::command_error_text;

/// How many messages the read of a transcript too large to read whole keeps.
const TAIL_KEEP: usize = 1000;

/// The chats of the open agent tabs, the drafts closed tabs left, and the
/// modes, models and thinking levels the person chose.
pub struct ChatsState {
    connection: WeakEntity<ConnectionState>,
    agents: WeakEntity<WorkspaceAgentsState>,
    tabs: WeakEntity<TabsState>,
    sessions: HashMap<AgentId, Session>,
    drafts: HashMap<AgentId, String>,
    /// The mode the person chose in each agent's composer.
    modes: HashMap<AgentId, TurnMode>,
    /// The model and thinking choices made for each agent.
    choices: HashMap<AgentId, Choices>,
    /// The tab the agents domain showed when it was last seen.
    shown: Option<AgentId>,
    _subscriptions: Vec<Subscription>,
}

/// What a chat tells its view. It carries text, so it is never logged.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatsEvent {
    /// A send began; the pending text is the transcript's `pending_text()`.
    TurnBegan { agent: AgentId },
    /// The chunks of the reply that came together, joined.
    Text { agent: AgentId, text: String },
    /// Stored messages new to the transcript.
    Taken { agent: AgentId, seqs: Vec<u64> },
    /// The stored user message took the pending one's place.
    Claimed { agent: AgentId, seq: u64 },
    /// The turn ended; its reply rows are those with `seq > after`.
    TurnEnded { agent: AgentId, after: u64 },
    /// The daemon did not take the sent text: it goes back to the box.
    GaveBack { agent: AgentId, text: String },
    /// The daemon did not take a text the person did not type (a go-ahead):
    /// the turn leaves no trace, and the box is left as it is.
    Dropped { agent: AgentId },
}

/// One value for each member of an agent a choice may name: its model and
/// its thinking level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Members<T> {
    model: T,
    effort: T,
}

impl Members<bool> {
    /// Whether one of the members is on.
    fn any(self) -> bool {
        self.model || self.effort
    }

    /// The members on here and not in `other`.
    fn without(self, other: Self) -> Self {
        Self {
            model: self.model && !other.model,
            effort: self.effort && !other.effort,
        }
    }
}

/// The choices made for one member of one agent.
#[derive(Default)]
struct Member<T> {
    /// How many named it: an answer settles it only for the last.
    made: u64,
    /// The last one's value until it is answered: what the composer's row
    /// shows for the member over the agent.
    shown: Option<T>,
}

impl<T> Member<T> {
    /// A choice that names the member as `value`, or not (`None`): its
    /// number for the member, when it names it.
    fn number(&mut self, value: Option<T>) -> Option<u64> {
        let value = value?;
        self.made += 1;
        self.shown = Some(value);
        Some(self.made)
    }

    /// The answer to the choice numbered `number` for the member: whether it
    /// settles the member (it was the last to name it). The row then shows
    /// the agent's own again.
    fn settle(&mut self, number: Option<u64>) -> bool {
        let last = number == Some(self.made);
        if last {
            self.shown = None;
        }
        last
    }
}

/// What a taken choice's agent is given to.
type Answered = Box<dyn FnOnce(Agent, &mut App)>;

/// A choice of one agent's model or thinking level, or both: its patch, its
/// number for each member it names, and what its taken agent is given to.
struct Choice {
    patch: AgentPatch,
    numbers: Members<Option<u64>>,
    answered: Answered,
}

impl Choice {
    /// `later` laid over this one, member by member: a member `later` names
    /// takes its value and its number, and one it does not name keeps this
    /// one's. `later`'s `answered` is kept (a composer gives each choice the
    /// same).
    fn merged(self, later: Choice) -> Choice {
        Choice {
            patch: AgentPatch {
                model: later.patch.model.or(self.patch.model),
                effort: later.patch.effort.or(self.patch.effort),
            },
            numbers: Members {
                model: later.numbers.model.or(self.numbers.model),
                effort: later.numbers.effort.or(self.numbers.effort),
            },
            answered: later.answered,
        }
    }
}

/// The model and thinking choices made for one agent, counted per member:
/// a choice of the thinking level never supersedes one of the model. One at
/// a time is in flight, so the daemon writes them in the order made: those
/// made meanwhile wait, merged into one, and go when it answers.
#[derive(Default)]
struct Choices {
    model: Member<Option<String>>,
    effort: Member<Option<Effort>>,
    /// A choice was sent and is not yet answered.
    in_flight: bool,
    /// The choices made while one was in flight, merged.
    waiting: Option<Choice>,
}

impl Choices {
    /// Whether a choice is in flight or waits: the agent's row shows a
    /// choice the daemon has not yet answered.
    fn settling(&self) -> bool {
        self.in_flight || self.waiting.is_some()
    }
}

/// The sentence under a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatNotice {
    /// A message was sent while the agent's last turn still ran.
    StillWorking,
    /// There was no connection to the daemon, or it was lost.
    Lost,
    /// The daemon did not answer a send in time.
    NoAnswer,
    /// The daemon's own sentence, as shown.
    Daemon(String),
}

impl ChatNotice {
    /// The sentence to show.
    pub fn text(&self) -> String {
        match self {
            ChatNotice::StillWorking => STILL_WORKING.to_owned(),
            ChatNotice::Lost => LOST.to_owned(),
            ChatNotice::NoAnswer => NO_ANSWER.to_owned(),
            ChatNotice::Daemon(text) => text.clone(),
        }
    }
}

/// Where the shown notice came from: a read's failure gives way to the
/// send's, a refused turn's, the stream's and a choice's, a read's answer
/// clears only its own and a refused turn's that it brings another turn's
/// rows to, and a choice's answer takes the members it settles out of a
/// choice's refusal, which is cleared when none is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeFrom {
    Send,
    /// A send refused for a turn in progress while the agent was not seen
    /// working, said in the daemon's own words once this many reads had
    /// started: kept until the next send, unless a later turn is seen: a row
    /// of a turn (not a tool row) that an event or a read started after it
    /// brings, which another client's turn wrote, or the agent seen working
    /// and then not.
    Refused(u64),
    Stream,
    Read,
    /// A choice of the agent's model or thinking level, refused for the
    /// members on that no later choice has settled.
    Choice(Members<bool>),
}

/// One open tab's chat.
#[derive(Default)]
struct Session {
    transcript: Transcript,
    notice: Option<(ChatNotice, NoticeFrom)>,
    /// The first read has answered.
    ready: bool,
    owed: bool,
    /// A read of the session runs, the tail read included.
    reading: bool,
    /// A read became owed while one ran: it is made when that one ends.
    read_again: bool,
    /// The transcript and its tail were both too large to read: nothing is
    /// read again until the tab is opened again.
    gave_up: bool,
    /// How many reads the session started.
    reads_started: u64,
    /// `reads_started` when the turn began settling: only a read started
    /// after it settles the turn.
    settle_after: Option<u64>,
    /// The turn is a go-ahead: the choice becomes Agent once the daemon takes
    /// it, and stays as it was otherwise, or when the person chooses a mode
    /// before then.
    go_ahead: bool,
    /// The agents domain showed the agent working since the last send: a
    /// refusal for a turn in progress is then that turn's, and a refused
    /// turn's notice goes once it shows the agent not working.
    saw_working: bool,
    read: Option<Task<()>>,
    stream: Option<Task<()>>,
}

impl Session {
    fn new() -> Self {
        Self {
            owed: true,
            ..Self::default()
        }
    }

    fn say(&mut self, notice: ChatNotice, from: NoticeFrom) {
        self.notice = Some((notice, from));
    }

    /// Whether the shown notice is one a read's failure gives way to: the
    /// send's, a refused turn's, the stream's or a choice's.
    fn says_over_reads(&self) -> bool {
        matches!(
            self.notice,
            Some((
                _,
                NoticeFrom::Send
                    | NoticeFrom::Refused(_)
                    | NoticeFrom::Stream
                    | NoticeFrom::Choice(_)
            ))
        )
    }

    /// The read numbered `number` took `seqs`, of which `turns` are rows of
    /// a turn: when it started after a refused turn's notice, it is
    /// [`Session::rows_taken`].
    fn rows_read(&mut self, number: u64, seqs: &[u64], turns: &[u64]) {
        if matches!(self.notice, Some((_, NoticeFrom::Refused(before))) if number > before) {
            self.rows_taken(seqs, turns);
        }
    }

    /// The transcript took `seqs` new, of which `turns` are rows of a turn:
    /// one of them means another client's turn ran, and a refused turn's
    /// notice goes.
    fn rows_taken(&mut self, seqs: &[u64], turns: &[u64]) {
        let refused = matches!(self.notice, Some((_, NoticeFrom::Refused(_))));
        if refused && seqs.iter().any(|seq| turns.contains(seq)) {
            self.notice = None;
        }
    }

    /// The agents domain shows the agent `working` or not. A refused turn's
    /// notice goes once the agent was seen working since the send and is no
    /// longer: since it shows only when the agent was not seen working at
    /// the refusal, that turn came after it. Whether the notice went.
    fn see_state(&mut self, working: bool) -> bool {
        if working {
            self.saw_working = true;
            return false;
        }
        let refused = matches!(self.notice, Some((_, NoticeFrom::Refused(_))));
        if refused && self.saw_working {
            self.notice = None;
            return true;
        }
        false
    }

    /// A choice's answer settled the members on in `settled`: they are taken
    /// out of a choice's refusal, which is cleared when none is left.
    fn clear_choice_notice(&mut self, settled: Members<bool>) {
        let Some((_, NoticeFrom::Choice(refused))) = &mut self.notice else {
            return;
        };
        *refused = refused.without(settled);
        if !refused.any() {
            self.notice = None;
        }
    }

    /// One wake's items of the reply: their text joined, and how the reply
    /// ended, if it did. An error chunk is said at once.
    fn take_items(&mut self, items: Vec<ReplyItem>) -> (String, Option<StreamEnd>) {
        let mut text = String::new();
        for item in items {
            let end = match item {
                Some(Ok(ReplyChunk::Text(chunk))) => {
                    text.push_str(&chunk);
                    continue;
                }
                Some(Ok(ReplyChunk::Error(said))) => {
                    self.say(
                        ChatNotice::Daemon(shown_text(&said, MAX_SHOWN_MESSAGE_CHARS)),
                        NoticeFrom::Stream,
                    );
                    continue;
                }
                Some(Ok(ReplyChunk::Finish)) => StreamEnd::Finished,
                Some(Err(error)) => StreamEnd::Failed(error),
                None => StreamEnd::Cut,
            };
            return (text, Some(end));
        }
        (text, None)
    }

    /// Logs how `agent`'s reply ended, and says a reply cut or failed.
    fn stream_ended(&mut self, agent: AgentId, end: &StreamEnd) {
        match end {
            StreamEnd::Finished => {
                tracing::debug!(agent = %agent, kind = "ended", "a chat's reply");
            }
            StreamEnd::Cut => {
                tracing::debug!(agent = %agent, kind = "ended", "a chat's reply");
                self.say(ChatNotice::Lost, NoticeFrom::Stream);
            }
            StreamEnd::Failed(error) => {
                tracing::debug!(agent = %agent, kind = "ended", error = %error.logged(), "a chat's reply");
                self.say(failure_notice(error), NoticeFrom::Stream);
            }
        }
    }
}

/// One wake's item of a reply: `None` is the reply's end.
type ReplyItem = Option<Result<ReplyChunk, LinkError>>;

/// How a reply's stream ended.
enum StreamEnd {
    /// Its `Finish` came.
    Finished,
    /// It ended with no `Finish`.
    Cut,
    Failed(LinkError),
}

impl EventEmitter<ChatsEvent> for ChatsState {}

impl ChatsState {
    pub(crate) fn new(
        connection: &Entity<ConnectionState>,
        agents: &Entity<WorkspaceAgentsState>,
        tabs: &Entity<TabsState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(agents, |this, _, cx| {
                this.see_working(cx);
                this.follow_tabs(cx);
            }),
            // The sessions open and close with the tabs, and follow the one shown.
            cx.observe(tabs, |this, _, cx| this.follow_tabs(cx)),
            cx.subscribe(agents, |this, _, event: &WorkspaceAgentsEvent, cx| {
                if let WorkspaceAgentsEvent::MessageAppended(message) = event {
                    this.take_event(message.clone(), cx);
                }
            }),
            cx.subscribe(connection, |this, _, event: &ConnectionEvent, cx| {
                if *event == ConnectionEvent::Connected {
                    this.on_connected(cx);
                }
            }),
        ];
        let (open, shown) = {
            let tabs = tabs.read(cx);
            (open_chats(tabs.tabs()), shown_chat(tabs.active_tab()))
        };
        // The shell hands the connection its commands after the domains are
        // made, so the tabs it opens with read once that is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| this.try_every_read(cx));
        });
        Self {
            connection: connection.downgrade(),
            agents: agents.downgrade(),
            tabs: tabs.downgrade(),
            sessions: open.into_iter().map(|id| (id, Session::new())).collect(),
            drafts: HashMap::new(),
            modes: HashMap::new(),
            choices: HashMap::new(),
            shown,
            _subscriptions: subscriptions,
        }
    }

    pub fn transcript(&self, agent: AgentId) -> Option<&Transcript> {
        self.sessions.get(&agent).map(|session| &session.transcript)
    }

    pub fn notice(&self, agent: AgentId) -> Option<&ChatNotice> {
        self.sessions
            .get(&agent)
            .and_then(|session| session.notice.as_ref())
            .map(|(notice, _)| notice)
    }

    /// The first read of `agent`'s transcript has answered.
    pub fn ready(&self, agent: AgentId) -> bool {
        self.sessions
            .get(&agent)
            .is_some_and(|session| session.ready)
    }

    /// Whether a read of `agent` is owed.
    pub fn owes_read(&self, agent: AgentId) -> bool {
        self.sessions
            .get(&agent)
            .is_some_and(|session| session.owed)
    }

    /// Sends `text`, its turn in Agent mode ([`Self::send_as`]).
    pub fn send(&mut self, agent: AgentId, text: String, cx: &mut Context<Self>) -> bool {
        self.send_as(agent, text, TurnMode::Agent, cx)
    }

    /// Sends `text`, its turn in `mode`, when `ready`, no turn runs, no choice is in flight or waits, and
    /// `send_allowed`; false (nothing sent) otherwise.
    pub fn send_as(
        &mut self,
        agent: AgentId,
        text: String,
        mode: TurnMode,
        cx: &mut Context<Self>,
    ) -> bool {
        self.send_turn(agent, text, mode, true, cx)
    }

    /// As [`Self::send_as`]; a text the person did not type (`typed` false)
    /// is a go-ahead, and never goes back to the box.
    fn send_turn(
        &mut self,
        agent: AgentId,
        text: String,
        mode: TurnMode,
        typed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.may_send(agent, &text, cx) {
            return false;
        }
        let opening = with_commands(&self.connection, cx, |c| c.chat(agent, text.clone(), mode));
        let (Some(opening), Some(session)) = (opening, self.sessions.get_mut(&agent)) else {
            return false;
        };
        if typed {
            session.transcript.begin_turn(text);
        } else {
            session.transcript.begin_untyped_turn(text);
        }
        session.go_ahead = !typed;
        session.notice = None;
        session.saw_working = false;
        cx.emit(ChatsEvent::TurnBegan { agent });
        session.stream = Some(stream_reply(agent, opening, cx));
        tracing::debug!(agent = %agent, kind = "sent", "a chat's message");
        cx.notify();
        true
    }

    /// Sends [`GO_AHEAD_TEXT`] as Agent, then, once the daemon takes it, sets
    /// Agent as the person's choice, unless the person chose a mode while it
    /// waited. The box's text is left as it is: a go-ahead the daemon does
    /// not take never goes back to it, and leaves the choice as it was. A
    /// send not made ([`Self::send_as`] false) changes nothing.
    pub fn go_ahead(&mut self, agent: AgentId, cx: &mut Context<Self>) -> bool {
        self.send_turn(agent, GO_AHEAD_TEXT.to_owned(), TurnMode::Agent, false, cx)
    }

    /// The daemon took `agent`'s turn: a go-ahead sets Agent as the choice.
    fn taken(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        let go_ahead = self
            .sessions
            .get_mut(&agent)
            .is_some_and(|session| std::mem::take(&mut session.go_ahead));
        if go_ahead {
            self.set_mode(agent, TurnMode::Agent, cx);
        }
    }

    /// Keeps `mode` as the person's choice for `agent`'s composer; nothing for an agent the agents domain does
    /// not hold. A go-ahead that waits for the daemon no longer sets Agent: the choice made since stays.
    pub fn set_mode(&mut self, agent: AgentId, mode: TurnMode, cx: &mut Context<Self>) {
        if !self.holds(agent, cx) {
            return;
        }
        self.modes.insert(agent, mode);
        if let Some(session) = self.sessions.get_mut(&agent) {
            session.go_ahead = false;
        }
        cx.notify();
    }

    /// Sends the patch and gives the answered agent to `answered`, so the row follows even when the event is
    /// late; a refusal is said as the chat's notice (`ChatNotice::Daemon`).
    ///
    /// From the call until its answer the row shows the choice ([`Self::shown_agent`]). One choice of an agent
    /// is in flight at a time: one made meanwhile waits, merged member by member with any other waiting (a later
    /// value of a member wins, and a member it does not name keeps the waiting value), and is sent when the one
    /// in flight answers, taken or refused. Choices are counted per agent and per member (the model, the
    /// thinking level): an answer settles only the members its patch named and for which it is still the last
    /// choice, and is dropped when it settles none. The agent given to `answered` is the one held with only the
    /// settled members taken from the answer. A refusal puts back only the members it settles, and is said.
    /// With no connection the chat says so and nothing is sent.
    pub fn choose(
        &mut self,
        agent: AgentId,
        patch: AgentPatch,
        answered: impl FnOnce(Agent, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        if with_commands(&self.connection, cx, |_| ()).is_none() {
            let named = Members {
                model: patch.model.is_some(),
                effort: patch.effort.is_some(),
            };
            self.choice_refused(agent, &LinkError::NotConnected, named, cx);
            return;
        }
        let choices = self.choices.entry(agent).or_default();
        let numbers = Members {
            model: choices.model.number(patch.model.clone()),
            effort: choices.effort.number(patch.effort),
        };
        let choice = Choice {
            patch,
            numbers,
            answered: Box::new(answered),
        };
        cx.notify();
        if choices.in_flight {
            choices.waiting = Some(match choices.waiting.take() {
                Some(waiting) => waiting.merged(choice),
                None => choice,
            });
            tracing::debug!(agent = %agent, kind = "waits", "a chat's choice");
            return;
        }
        self.send_choice(agent, choice, cx);
    }

    /// Sends `choice` for `agent`. Its answer settles it, then the choice waiting, if one does, is sent; with no
    /// connection now, it is answered as refused for that.
    fn send_choice(&mut self, agent: AgentId, choice: Choice, cx: &mut Context<Self>) {
        let Choice {
            patch,
            numbers,
            answered,
        } = choice;
        let Some(answer) = with_commands(&self.connection, cx, |c| c.choose(agent, patch)) else {
            self.choice_answered(agent, numbers, Err(LinkError::NotConnected), cx);
            return;
        };
        if let Some(choices) = self.choices.get_mut(&agent) {
            choices.in_flight = true;
        }
        tracing::debug!(agent = %agent, kind = "chose", "a chat's choice");
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let taken = this.update(cx, |this, cx| {
                let taken = this.choice_answered(agent, numbers, answer, cx);
                this.send_waiting(agent, cx);
                taken
            });
            if let Ok(Some(taken)) = taken {
                cx.update(|cx| answered(taken, cx));
            }
        })
        .detach();
    }

    /// `agent`'s choice in flight answered: the choice waiting, if one does, is sent; else the agent may be sent
    /// to again ([`Self::may_send`]).
    fn send_waiting(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        let Some(choices) = self.choices.get_mut(&agent) else {
            return;
        };
        choices.in_flight = false;
        match choices.waiting.take() {
            Some(waiting) => self.send_choice(agent, waiting, cx),
            None => cx.notify(),
        }
    }

    /// `agent` as its composer's row shows it: the choices sent for it and
    /// not yet answered laid over what it holds, member by member.
    pub fn shown_agent(&self, agent: &Agent) -> Agent {
        let mut shown = agent.clone();
        if let Some(choices) = self.choices.get(&agent.id) {
            if let Some(model) = &choices.model.shown {
                shown.model.clone_from(model);
            }
            if let Some(effort) = choices.effort.shown {
                shown.effort = effort;
            }
        }
        shown
    }

    /// The answer to `agent`'s choice, numbered for each member it named (`numbers`). It settles the members it
    /// is still the last choice of, and is dropped, refusal or agent, when it settles none. Taken, it clears a
    /// choice's refusal of those members, and gives back for `answered` the agent held with those members taken
    /// from the answer; refused, it is said for them.
    fn choice_answered(
        &mut self,
        agent: AgentId,
        numbers: Members<Option<u64>>,
        answer: Result<Agent, LinkError>,
        cx: &mut Context<Self>,
    ) -> Option<Agent> {
        let choices = self.choices.get_mut(&agent)?;
        let settled = Members {
            model: choices.model.settle(numbers.model),
            effort: choices.effort.settle(numbers.effort),
        };
        if !settled.any() {
            tracing::debug!(agent = %agent, kind = "superseded", "a chat's choice");
            return None;
        }
        cx.notify();
        let taken = match answer {
            Ok(taken) => taken,
            Err(error) => {
                self.choice_refused(agent, &error, settled, cx);
                return None;
            }
        };
        tracing::debug!(agent = %agent, kind = "answered", "a chat's choice");
        if let Some(session) = self.sessions.get_mut(&agent) {
            session.clear_choice_notice(settled);
        }
        let mut given = self.agents.upgrade()?.read(cx).agent(agent)?.clone();
        if settled.model {
            given.model = taken.model;
        }
        if settled.effort {
            given.effort = taken.effort;
        }
        Some(given)
    }

    /// The daemon did not take a choice of `refused` members for `agent`: the chat says why.
    fn choice_refused(
        &mut self,
        agent: AgentId,
        error: &LinkError,
        refused: Members<bool>,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(agent = %agent, kind = "refused", error = %error.logged(), "a chat's choice");
        if let Some(session) = self.sessions.get_mut(&agent) {
            session.say(failure_notice(error), NoticeFrom::Choice(refused));
            cx.notify();
        }
    }

    /// The mode `agent`'s composer shows: the person's choice when it is
    /// one of `offered`, else [`opening_mode`] over the chat's transcript.
    pub fn mode(&self, agent: &Agent, offered: &[TurnMode]) -> TurnMode {
        if let Some(chosen) = self
            .modes
            .get(&agent.id)
            .filter(|chosen| offered.contains(chosen))
        {
            return *chosen;
        }
        let last_used = self
            .transcript(agent.id)
            .and_then(Transcript::last_user_mode);
        opening_mode(agent, last_used, offered)
    }

    /// Adds a non-empty `text` to the agent's draft (`given_back`); nothing for an agent the agents domain
    /// does not hold.
    pub fn keep_draft(&mut self, agent: AgentId, text: String, cx: &App) {
        if text.is_empty() || !self.holds(agent, cx) {
            return;
        }
        let draft = self.drafts.entry(agent).or_default();
        *draft = given_back(draft, &text);
    }

    /// Whether the agents domain holds `agent`.
    fn holds(&self, agent: AgentId, cx: &App) -> bool {
        self.agents
            .upgrade()
            .is_some_and(|agents| agents.read(cx).has_agent(agent))
    }

    pub fn take_draft(&mut self, agent: AgentId) -> Option<String> {
        self.drafts.remove(&agent)
    }

    /// The center's call when a tab closes: closes the session if it is still open (keeping its unsettled text),
    /// then keeps `box_text`. So the sent text comes first in the draft whichever observer ran first.
    pub fn close_tab(&mut self, agent: AgentId, box_text: String, cx: &mut Context<Self>) {
        if self.close_session(agent, cx) {
            cx.notify();
        }
        self.keep_draft(agent, box_text, cx);
    }

    /// Whether `text` may be sent to `agent` now: the one rule both
    /// [`Self::send`] and the send button follow. Not while a choice of the
    /// agent's model or thinking level is in flight or waits, so a turn runs
    /// on the choice the row shows.
    pub fn may_send(&self, agent: AgentId, text: &str, cx: &App) -> bool {
        let Some(session) = self.sessions.get(&agent) else {
            return false;
        };
        if self.choices.get(&agent).is_some_and(Choices::settling) {
            return false;
        }
        let state = self
            .agents
            .upgrade()
            .and_then(|agents| agents.read(cx).agent(agent).map(|held| held.state));
        let Some(state) = state else {
            return false;
        };
        let busy = session.transcript.live_text().is_some();
        session.ready
            && !session.gave_up
            && send_allowed(text, busy, state, self.is_connected(cx))
            && with_commands(&self.connection, cx, |_| ()).is_some()
    }

    fn is_connected(&self, cx: &App) -> bool {
        self.connection
            .upgrade()
            .is_some_and(|connection| connection.read(cx).connection() == Connection::Connected)
    }

    /// Whether the agents domain shows `agent` working.
    fn agent_working(&self, agent: AgentId, cx: &App) -> bool {
        self.agents.upgrade().is_some_and(|agents| {
            agents
                .read(cx)
                .agent(agent)
                .is_some_and(|held| working(held.state))
        })
    }

    /// Shows each chat whether the agents domain shows its agent working
    /// ([`Session::see_state`]), and redraws when a notice went.
    fn see_working(&mut self, cx: &mut Context<Self>) {
        let Some(agents) = self.agents.upgrade() else {
            return;
        };
        let agents = agents.read(cx);
        let mut went = false;
        for (agent, session) in &mut self.sessions {
            let working = agents.agent(*agent).is_some_and(|held| working(held.state));
            went |= session.see_state(working);
        }
        if went {
            cx.notify();
        }
    }

    /// Keeps one session for each open tab, drops the drafts and the chosen
    /// modes of agents the agents domain no longer holds, and tries a read
    /// when a tab is shown.
    fn follow_tabs(&mut self, cx: &mut Context<Self>) {
        let (Some(agents), Some(open)) = (self.agents.upgrade(), self.tabs.upgrade()) else {
            return;
        };
        let (tabs, shown) = {
            let agents = agents.read(cx);
            self.drafts.retain(|id, _| agents.has_agent(*id));
            self.modes.retain(|id, _| agents.has_agent(*id));
            self.choices.retain(|id, _| agents.has_agent(*id));
            let open = open.read(cx);
            (open_chats(open.tabs()), shown_chat(open.active_tab()))
        };
        let closed: Vec<AgentId> = self
            .sessions
            .keys()
            .filter(|id| !tabs.contains(id))
            .copied()
            .collect();
        let mut changed = false;
        for agent in closed {
            changed |= self.close_session(agent, cx);
        }
        for agent in tabs {
            if let Entry::Vacant(entry) = self.sessions.entry(agent) {
                entry.insert(Session::new());
                changed = true;
                self.try_read(agent, cx);
            }
        }
        if shown != self.shown {
            self.shown = shown;
            if let Some(agent) = shown {
                self.try_read(agent, cx);
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Drops `agent`'s session, its reader and its read with it (the turn
    /// goes on in the daemon), keeping the text of a send the daemon may not
    /// have taken. Whether it had one.
    fn close_session(&mut self, agent: AgentId, cx: &App) -> bool {
        let Some(session) = self.sessions.remove(&agent) else {
            return false;
        };
        if let Some(text) = session.transcript.unsettled_text() {
            self.keep_draft(agent, text.to_owned(), cx);
        }
        true
    }

    /// A stored message an event brought.
    fn take_event(&mut self, message: ChatMessage, cx: &mut Context<Self>) {
        let agent = message.agent_id;
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        let before = session.transcript.claimed();
        let turns = rows_of_turns(std::slice::from_ref(&message));
        let seqs = session.transcript.take(vec![message]);
        session.rows_taken(&seqs, &turns);
        let claimed = session.transcript.claimed().filter(|_| before.is_none());
        if seqs.is_empty() && claimed.is_none() {
            return;
        }
        announce(agent, seqs, claimed, cx);
        cx.notify();
    }

    fn on_connected(&mut self, cx: &mut Context<Self>) {
        let agents: Vec<AgentId> = self.sessions.keys().copied().collect();
        for agent in agents {
            self.owe(agent, cx);
        }
    }

    fn try_every_read(&mut self, cx: &mut Context<Self>) {
        let agents: Vec<AgentId> = self.sessions.keys().copied().collect();
        for agent in agents {
            self.try_read(agent, cx);
        }
    }

    /// A read of `agent` is owed: it is tried now, or made once the running
    /// one ends.
    fn owe(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        if session.gave_up {
            return;
        }
        if session.reading {
            session.read_again = true;
            return;
        }
        session.owed = true;
        self.try_read(agent, cx);
    }

    /// Reads `agent`'s messages after what it holds whole, when a read is
    /// owed, none runs and the connection is up.
    fn try_read(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        if !self.is_connected(cx) {
            return;
        }
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        if !session.owed || session.reading || session.gave_up {
            return;
        }
        let after = session.transcript.whole_through();
        let Some(read) = with_commands(&self.connection, cx, |c| c.messages(agent, after)) else {
            return;
        };
        session.reading = true;
        session.reads_started += 1;
        let number = session.reads_started;
        // Events may have raised `after` before the first read answers.
        let first = !session.ready;
        session.read = Some(cx.spawn(async move |this, cx| {
            let answer = read.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(messages) => this.take_answer(agent, number, Some(after), messages, cx),
                Err(error) if first && too_large(&error) => this.read_tail(agent, number, cx),
                Err(error) => this.read_failed(agent, &error, false, cx),
            });
        }));
    }

    /// Reads the last messages of a transcript too large to read whole.
    fn read_tail(&mut self, agent: AgentId, number: u64, cx: &mut Context<Self>) {
        let read = with_commands(&self.connection, cx, |c| c.last_messages(agent, TAIL_KEEP));
        let Some(read) = read else {
            self.read_failed(agent, &LinkError::NotConnected, false, cx);
            return;
        };
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        session.read = Some(cx.spawn(async move |this, cx| {
            let answer = read.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(messages) => this.take_answer(agent, number, None, messages, cx),
                Err(error) => this.read_failed(agent, &error, too_large(&error), cx),
            });
        }));
    }

    /// A read's answer: for `after`, or the tail's (`None`).
    fn take_answer(
        &mut self,
        agent: AgentId,
        number: u64,
        after: Option<u64>,
        messages: Vec<ChatMessage>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        let before = session.transcript.claimed();
        let turns = rows_of_turns(&messages);
        let seqs = match after {
            Some(after) => session.transcript.take_read(after, messages),
            None => session.transcript.take_tail(messages),
        };
        session.rows_read(number, &seqs, &turns);
        let claimed = session.transcript.claimed().filter(|_| before.is_none());
        session.ready = true;
        session.reading = false;
        session.owed = std::mem::take(&mut session.read_again);
        if matches!(session.notice, Some((_, NoticeFrom::Read))) {
            session.notice = None;
        }
        let settles = session.transcript.is_settling()
            && session.settle_after.is_some_and(|began| number > began);
        let settled = settles.then(|| {
            session.settle_after = None;
            let after = session.transcript.turn_after().unwrap_or_default();
            (after, session.transcript.settle())
        });
        let again = session.owed;
        announce(agent, seqs, claimed, cx);
        match settled {
            Some((after, Settled::Ended)) => {
                self.taken(agent, cx);
                cx.emit(ChatsEvent::TurnEnded { agent, after });
            }
            Some((_, not_taken)) => {
                if let Some(session) = self.sessions.get_mut(&agent) {
                    session.go_ahead = false;
                }
                let kind = match not_taken {
                    Settled::Dropped => "dropped",
                    _ => "gave_back",
                };
                tracing::debug!(agent = %agent, kind, "a chat's turn");
                not_taken_back(agent, not_taken, cx);
            }
            None => {}
        }
        cx.notify();
        if again {
            self.try_read(agent, cx);
        }
    }

    /// A read failed: it stays owed and waits for the next `Connected` or the
    /// tab shown again, unless another became owed while it ran. Nothing
    /// drawn is cleared. `give_up` ends the session's reads.
    fn read_failed(
        &mut self,
        agent: AgentId,
        error: &LinkError,
        give_up: bool,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(agent = %agent, kind = "read_failed", error = %error.logged(), "a chat's read");
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        session.reading = false;
        session.owed = true;
        session.gave_up |= give_up;
        if !session.says_over_reads() {
            session.say(failure_notice(error), NoticeFrom::Read);
        }
        let again = std::mem::take(&mut session.read_again) && !session.gave_up;
        cx.notify();
        if again {
            self.try_read(agent, cx);
        }
    }

    /// The daemon took the message: its reply's stream opened.
    fn stream_opened(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        if let Some(session) = self.sessions.get_mut(&agent) {
            session.transcript.stream_opened();
            cx.notify();
        }
        self.taken(agent, cx);
    }

    /// The send did not open a stream: a refusal gives the text back; any
    /// other failure leaves the turn for a read to settle.
    fn send_failed(&mut self, agent: AgentId, error: &LinkError, cx: &mut Context<Self>) {
        let working_now = self.agent_working(agent, cx);
        let Some(session) = self.sessions.get_mut(&agent) else {
            return;
        };
        if refused(error) {
            tracing::debug!(agent = %agent, kind = "refused", error = %error.logged(), "a chat's message");
            session.go_ahead = false;
            let working = working_now || session.saw_working;
            let (notice, from) = refusal_notice(error, working, session.reads_started);
            session.say(notice, from);
            if let Some(not_taken) = session.transcript.refuse_turn() {
                not_taken_back(agent, not_taken, cx);
            }
            cx.notify();
            return;
        }
        tracing::debug!(agent = %agent, kind = "unanswered", error = %error.logged(), "a chat's message");
        let notice = match error {
            LinkError::Client(ClientError::Timeout) => ChatNotice::NoAnswer,
            _ => ChatNotice::Lost,
        };
        session.say(notice, NoticeFrom::Send);
        cx.notify();
        self.turn_waits(agent, cx);
    }

    /// The chunks of the reply that came together. Whether the stream ended.
    fn take_chunks(
        &mut self,
        agent: AgentId,
        items: Vec<ReplyItem>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.sessions.get_mut(&agent) else {
            return true;
        };
        let (text, end) = session.take_items(items);
        if !text.is_empty() {
            session.transcript.push_text(&text);
            cx.emit(ChatsEvent::Text { agent, text });
        }
        let Some(end) = end else {
            cx.notify();
            return false;
        };
        session.stream_ended(agent, &end);
        cx.notify();
        self.turn_waits(agent, cx);
        true
    }

    /// The stream ended, or the send got no answer: the turn waits for a
    /// read begun from now on, which is owed.
    fn turn_waits(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        if let Some(session) = self.sessions.get_mut(&agent) {
            session.transcript.stream_ended();
            session.settle_after = Some(session.reads_started);
        }
        self.owe(agent, cx);
    }
}

/// What `ask` answers of the connection's chat commands; `None` when there
/// are none.
/// The agents of the open chat tabs, in order.
fn open_chats(tabs: &[CenterTab]) -> Vec<AgentId> {
    tabs.iter()
        .filter_map(|tab| match tab {
            CenterTab::Chat(agent) => Some(*agent),
            CenterTab::Document { .. } | CenterTab::Terminal { .. } => None,
        })
        .collect()
}

/// The agent of `active`, when it is a chat: the chat shown.
fn shown_chat(active: Option<CenterTab>) -> Option<AgentId> {
    match active? {
        CenterTab::Chat(agent) => Some(agent),
        CenterTab::Document { .. } | CenterTab::Terminal { .. } => None,
    }
}

fn with_commands<R>(
    connection: &WeakEntity<ConnectionState>,
    cx: &App,
    ask: impl FnOnce(&dyn ChatCommands) -> R,
) -> Option<R> {
    let connection = connection.upgrade()?;
    connection.read(cx).chat_commands().map(ask)
}

/// Tells the view of the stored messages new to `agent`'s transcript, and of
/// the one that took the pending message's place.
fn announce(agent: AgentId, seqs: Vec<u64>, claimed: Option<u64>, cx: &mut Context<ChatsState>) {
    if !seqs.is_empty() {
        cx.emit(ChatsEvent::Taken { agent, seqs });
    }
    if let Some(seq) = claimed {
        cx.emit(ChatsEvent::Claimed { agent, seq });
    }
}

/// Tells the view of a turn whose text the daemon did not take: the text back
/// to the box (`GaveBack`), or nothing back (`Dropped`).
fn not_taken_back(agent: AgentId, not_taken: Settled, cx: &mut Context<ChatsState>) {
    match not_taken {
        Settled::GaveBack(text) => cx.emit(ChatsEvent::GaveBack { agent, text }),
        Settled::Dropped => cx.emit(ChatsEvent::Dropped { agent }),
        Settled::Ended => {}
    }
}

/// Awaits the send's answer, then reads the reply, one wake's ready chunks
/// at a time, until it ends. Dropped with its session, it stops reading at
/// once.
fn stream_reply(
    agent: AgentId,
    opening: LocalBoxFuture<'static, Result<ReplyChunks, LinkError>>,
    cx: &mut Context<ChatsState>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let mut chunks = match opening.await {
            Ok(chunks) => chunks,
            Err(error) => {
                let _ = this.update(cx, |this, cx| this.send_failed(agent, &error, cx));
                return;
            }
        };
        if this
            .update(cx, |this, cx| this.stream_opened(agent, cx))
            .is_err()
        {
            return;
        }
        loop {
            let first = chunks.next().await;
            let items = ready_items(first, &mut chunks);
            if !matches!(
                this.update(cx, |this, cx| this.take_chunks(agent, items, cx)),
                Ok(false)
            ) {
                return;
            }
        }
    })
}

/// `first`, then every item of `chunks` ready now, up to the reply's end.
fn ready_items(first: ReplyItem, chunks: &mut ReplyChunks) -> Vec<ReplyItem> {
    let mut items = vec![first];
    while items
        .last()
        .is_some_and(|item| matches!(item, Some(Ok(ReplyChunk::Text(_) | ReplyChunk::Error(_)))))
    {
        match chunks.next().now_or_never() {
            Some(item) => items.push(item),
            None => break,
        }
    }
    items
}

fn too_large(error: &LinkError) -> bool {
    matches!(
        error,
        LinkError::Client(ClientError::ResponseTooLarge { .. })
    )
}

/// A send the daemon refused, or one made with no connection: either way
/// the daemon did not take it.
fn refused(error: &LinkError) -> bool {
    matches!(
        error,
        LinkError::NotConnected | LinkError::Client(ClientError::Api { .. })
    )
}

/// A refused send's notice, and where it came from. A refusal for a turn in
/// progress says the agent is still working while it is seen working
/// (`working`), or when the daemon gave no sentence; else it is the daemon's
/// own sentence, said once `reads` reads had started.
fn refusal_notice(error: &LinkError, working: bool, reads: u64) -> (ChatNotice, NoticeFrom) {
    match error {
        LinkError::Client(ClientError::Api {
            status: 409,
            code,
            message,
        }) if code == "turn_in_progress" => {
            if working || message.trim().is_empty() {
                (ChatNotice::StillWorking, NoticeFrom::Send)
            } else {
                let said = ChatNotice::Daemon(command_error_text(error));
                (said, NoticeFrom::Refused(reads))
            }
        }
        LinkError::NotConnected => (ChatNotice::Lost, NoticeFrom::Send),
        _ => (
            ChatNotice::Daemon(command_error_text(error)),
            NoticeFrom::Send,
        ),
    }
}

/// Whether an agent in `state` is working.
fn working(state: AgentState) -> bool {
    matches!(state, AgentState::Working | AgentState::Quiet)
}

/// The `seq`s of `messages` that are rows of a turn: every row but a tool's.
fn rows_of_turns(messages: &[ChatMessage]) -> Vec<u64> {
    messages
        .iter()
        .filter(|message| message.role != Role::Tool)
        .map(|message| message.seq)
        .collect()
}

/// A failed read's or stream's notice: a lost connection is said as one;
/// anything else in the failure's own words.
fn failure_notice(error: &LinkError) -> ChatNotice {
    let lost = match error {
        LinkError::NotConnected => true,
        LinkError::Client(error) => error.is_connection_lost(),
        LinkError::Stopped => false,
    };
    if lost {
        ChatNotice::Lost
    } else {
        ChatNotice::Daemon(command_error_text(error))
    }
}

/// The chats, one for each open agent tab, as a shell's services hold them.
pub trait ChatsOf {
    /// The state.
    fn chats(&self) -> Entity<ChatsState>;
}

impl ChatsOf for ShellServices {
    fn chats(&self) -> Entity<ChatsState> {
        self.state::<ChatsState>()
    }
}

/// Makes the chats' state of a shell's state, which follows the connection
/// and the agents (provided before it), and provides it.
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let Some(agents) = parts.parts().expect::<Entity<WorkspaceAgentsState>>() else {
        return;
    };
    let chats = cx.new(|cx| ChatsState::new(parts.connection(), &agents, parts.tabs(), cx));
    parts.parts().provide(chats);
}
