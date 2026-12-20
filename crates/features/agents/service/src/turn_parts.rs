//! A turn's parts: each part event its stream gives (masked already) is
//! stored as a `tool` row with its plain line and published; the rows the
//! turn leaves open are closed at its end.
//!
//! The turn's delta hub carries them too, under the turn's fence: a
//! thought as it begins, its texts up to where its stored row is cut, its
//! count at most once in [`UPDATE_EVERY`] (the first at once), and once
//! stored the cut's mark (when it was cut) and its end, so what streamed of
//! it joins to its row; each part row as it is inserted, changed or closed,
//! its part folded.
//!
//! A row is written at most once in [`UPDATE_EVERY`]: a change that comes
//! sooner is held, a newer one taking its place, and written when that time
//! has passed (the turn's timer, [`AgentService::flush_due`]) or at the
//! turn's end, before its rows are closed. Its first write is never held.
//!
//! Every part made in the turn is bounded once, when it is written; a row
//! read back from the store is never bounded again (its closing changes it
//! by `update_part` alone), and a change held is bounded before it is held.
//! The to-do list a turn starts from, read from the store, is the one part
//! bounded a second time: its bound leaves a bounded list as it is. A row's
//! text and part are never logged: a write logs at `debug` its kind, its
//! status and its length.

use helmsmith_protocol::parts::{
    EntryMeta, EntryStatus, FoldMeta, Notice, NoticeMeta, NoticeSeverity, Part, PartKind,
    PlanEntry, PlanPart, Priority, ResourceLink, Thought, TodoCounts, TodoList, TodoMeta, ToolCall,
};
use tokio::time::Instant;

use super::*;
use crate::parts::bound::{
    bound, bound_notice, bounded_session_id, bounded_task_id, bounded_thought_text, thought_kept,
    written_len,
};
use crate::parts::{close_open, open_while_running, plain_line, UPDATE_EVERY};
use crate::rows::messages::{MessageRows, NewMessage};
use helmsmith_contracts::agent::{PartEvent, TodoChange};
use helmsmith_kernel::events::DeltaItem;

/// What a turn has written of its parts, so a later change of a part
/// changes its row.
#[derive(Default)]
pub(super) struct TurnParts {
    /// The program's session, which the to-do list belongs to.
    session: Option<String>,
    /// The thought being written, stored when it ends.
    thought: Option<RunningThought>,
    /// Each tool call's row, by its `toolCallId`.
    calls: HashMap<String, MessageId>,
    /// The turn's to-do list, from its first change.
    todo: Option<TurnTodo>,
    /// The turn's plan row.
    plan: Option<MessageId>,
    /// Each artifact's row, by its `uri`.
    artifacts: HashMap<String, MessageId>,
    /// The writes of each row a change can come to, by its id.
    writes: HashMap<MessageId, RowWrites>,
}

/// A row's writes in a turn: when it was last written, and the newest change
/// that waits for [`UPDATE_EVERY`] to pass since then. The part held is
/// bounded already.
#[derive(Default)]
struct RowWrites {
    last_write: Option<Instant>,
    held: Option<Part>,
}

impl RowWrites {
    /// `part` to write now (the row's first write, or a change
    /// [`UPDATE_EVERY`] or more after its last), or `None`: it is held, in
    /// place of any change held before it.
    fn offer(&mut self, part: Part, now: Instant) -> Option<Part> {
        match self.last_write {
            Some(last) if now < last + UPDATE_EVERY => {
                self.held = Some(part);
                None
            }
            _ => {
                self.held = None;
                Some(part)
            }
        }
    }

    /// When the held change is due: [`UPDATE_EVERY`] after the last write.
    fn due(&self) -> Option<Instant> {
        let last = self.held.as_ref().and(self.last_write)?;
        Some(last + UPDATE_EVERY)
    }

    /// The held change, once `now` is its time.
    fn take_due(&mut self, now: Instant) -> Option<Part> {
        if self.due().is_some_and(|due| due <= now) {
            self.held.take()
        } else {
            None
        }
    }

    /// The held change, whatever the time: at the turn's end.
    fn take_held(&mut self) -> Option<Part> {
        self.held.take()
    }

    /// The row was written at `now`.
    fn wrote(&mut self, now: Instant) {
        self.last_write = Some(now);
    }
}

/// A thought that has begun and not yet been stored.
struct RunningThought {
    /// Made when it began.
    id: MessageId,
    text: String,
    /// The bytes of `text` on the stream: all of it until it passes the
    /// bound its stored row is cut at. The stored text's mark follows once
    /// it is stored.
    sent: usize,
    /// The bytes JSON writes of what is on the stream.
    sent_written: usize,
    /// The text passed that bound: no more of it streams.
    cut: bool,
    started: Instant,
    /// The program's last estimate.
    tokens: Option<u64>,
    /// When an estimate was last put on the stream.
    tokens_sent: Option<Instant>,
}

impl RunningThought {
    /// Adds `piece` to the text: the bytes of it that go on the stream, all
    /// of them until the text passes the bound its stored row is cut at.
    fn push(&mut self, piece: &str) -> usize {
        self.text.push_str(piece);
        if self.cut {
            return 0;
        }
        let kept = thought_kept(self.sent_written, piece);
        let streamed = &piece[..kept];
        self.sent += streamed.len();
        self.sent_written += written_len(streamed);
        self.cut = kept < piece.len();
        kept
    }

    /// Whether an estimate taken at `now` goes on the stream: the first at
    /// once, then at most one in [`UPDATE_EVERY`].
    fn send_tokens(&mut self, now: Instant) -> bool {
        let due = self
            .tokens_sent
            .is_none_or(|sent| now >= sent + UPDATE_EVERY);
        if due {
            self.tokens_sent = Some(now);
        }
        due
    }
}

/// The turn's to-do list.
struct TurnTodo {
    /// Its row, from the first change that changed it.
    row: Option<MessageId>,
    /// The list as last written, or as the session's newest row left it:
    /// bounded.
    list: TodoList,
}

impl TurnParts {
    pub(super) fn new() -> TurnParts {
        TurnParts::default()
    }

    pub(super) fn set_session(&mut self, session: Option<String>) {
        self.session = session;
    }

    /// When the first change held is due, if one is held.
    pub(super) fn next_due(&self) -> Option<Instant> {
        self.writes.values().filter_map(RowWrites::due).min()
    }

    /// A thought begins: its id.
    fn begin_thought(&mut self) -> MessageId {
        let id = MessageId::new();
        self.thought = Some(RunningThought {
            id,
            text: String::new(),
            sent: 0,
            sent_written: 0,
            cut: false,
            started: Instant::now(),
            tokens: None,
            tokens_sent: None,
        });
        id
    }
}

impl AgentService {
    /// Takes one part event of the turn: the reply's text before it and a
    /// thought it follows are stored first, so the rows keep the order in
    /// which things happened.
    ///
    /// # Errors
    /// A store error.
    pub(super) async fn take_part(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        reply: &mut Reply,
        event: PartEvent,
    ) -> Result<(), ServiceError> {
        match event {
            PartEvent::ThoughtStarted => {
                self.store_thought(agent, fence, parts).await?;
                self.save_reply(agent, fence, reply).await?;
                self.begin_thought(agent, fence, parts);
            }
            PartEvent::ThoughtText { mut text } => {
                if parts.thought.is_none() {
                    self.save_reply(agent, fence, reply).await?;
                    self.begin_thought(agent, fence, parts);
                }
                if let Some(thought) = &mut parts.thought {
                    text.truncate(thought.push(&text));
                    if !text.is_empty() {
                        let item = DeltaItem::Thought {
                            id: thought.id,
                            text,
                        };
                        self.inner.deltas.publish(agent, fence, item);
                    }
                }
            }
            PartEvent::ThinkingTokens { estimated } => {
                if let Some(thought) = &mut parts.thought {
                    thought.tokens = Some(estimated);
                    if thought.send_tokens(Instant::now()) {
                        let item = DeltaItem::ThoughtTokens {
                            id: thought.id,
                            estimated,
                        };
                        self.inner.deltas.publish(agent, fence, item);
                    }
                }
            }
            PartEvent::ThoughtEnded { duration_ms } => {
                if let Some(thought) = parts.thought.take() {
                    self.write_thought(agent, fence, thought, duration_ms)
                        .await?;
                }
            }
            PartEvent::ToolCall(call) => {
                self.before_part(agent, fence, parts, reply).await?;
                self.write_call(agent, fence, parts, *call).await?;
            }
            PartEvent::Todo(change) => {
                self.before_part(agent, fence, parts, reply).await?;
                self.change_todo(agent, fence, parts, change).await?;
            }
            PartEvent::Plan(plan) => {
                self.before_part(agent, fence, parts, reply).await?;
                self.write_plan(agent, fence, parts, *plan).await?;
            }
            PartEvent::Artifact(link) => {
                self.before_part(agent, fence, parts, reply).await?;
                self.write_artifact(agent, fence, parts, *link).await?;
            }
        }
        Ok(())
    }

    /// A thought begins, and goes on the stream.
    fn begin_thought(&self, agent: AgentId, fence: MessageId, parts: &mut TurnParts) {
        let id = parts.begin_thought();
        self.inner
            .deltas
            .publish(agent, fence, DeltaItem::ThoughtStarted { id });
    }

    /// Before a tool call, a to-do change, a plan or an artifact: the
    /// running thought, then the reply's text so far.
    async fn before_part(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        reply: &mut Reply,
    ) -> Result<(), ServiceError> {
        self.store_thought(agent, fence, parts).await?;
        self.save_reply(agent, fence, reply).await
    }

    /// Puts the part row `row`, as the store gave it back (its part
    /// folded), on the turn's stream: every kind but a text and a thought,
    /// which stream as their own items, and never a row with no part.
    fn stream_part(&self, agent: AgentId, fence: MessageId, row: &ChatMessage) {
        let structured = row
            .kind
            .is_some_and(|kind| !matches!(kind, PartKind::Text | PartKind::Thought));
        if structured && row.part.is_some() {
            let item = DeltaItem::Part(Box::new(row.clone()));
            self.inner.deltas.publish(agent, fence, item);
        }
    }

    /// Bounds `part`, then inserts it (`row` `None`, a new id) or changes
    /// that row, through the row's [`RowWrites`] in `writes`: a change that
    /// comes sooner than [`UPDATE_EVERY`] after the row's last write is held
    /// instead. The row written; `Ok(None)`: the bound refused the part, the
    /// change is held, or the agent has no such row.
    ///
    /// # Errors
    /// A store error.
    async fn write_part(
        &self,
        agent: AgentId,
        fence: MessageId,
        writes: &mut HashMap<MessageId, RowWrites>,
        row: Option<MessageId>,
        part: Part,
    ) -> Result<Option<ChatMessage>, ServiceError> {
        let Some(part) = bound(part) else {
            return Ok(None);
        };
        let now = Instant::now();
        // With no row, a new id (a `MessageId`'s default).
        let id = row.unwrap_or_default();
        let row_writes = writes.entry(id).or_default();
        let Some(part) = row_writes.offer(part, now) else {
            return Ok(None);
        };
        let written = match row {
            Some(_) => self.put_part(agent, fence, id, &part).await?,
            None => Some(self.insert_bounded(agent, fence, id, &part).await?),
        };
        // Once the write returned: the next is at least `UPDATE_EVERY` after it.
        row_writes.wrote(Instant::now());
        Ok(written)
    }

    /// Writes `part`, bounded already, to the row `row` as it is (a stored
    /// part is never bounded again), and publishes `MessageUpdated` with the
    /// row returned, and the row on the turn's stream. `Ok(None)`: the agent
    /// has no such row.
    async fn put_part(
        &self,
        agent: AgentId,
        fence: MessageId,
        row: MessageId,
        part: &Part,
    ) -> Result<Option<ChatMessage>, ServiceError> {
        let (text, json) = row_of(part)?;
        let changed = self
            .inner
            .store
            .update_part(agent, row, &text, &json, open_while_running(part))
            .await?;
        if let Some(message) = &changed {
            log_stored(agent, part, json.len());
            self.inner
                .bus
                .publish(EventKind::MessageUpdated(message.clone()));
            self.stream_part(agent, fence, message);
        }
        Ok(changed)
    }

    /// Writes every held change whose time has come.
    ///
    /// # Errors
    /// A store error.
    pub(super) async fn flush_due(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
    ) -> Result<(), ServiceError> {
        let now = Instant::now();
        for (&row, writes) in &mut parts.writes {
            if let Some(part) = writes.take_due(now) {
                self.put_part(agent, fence, row, &part).await?;
                // Each row once its own write returned.
                writes.wrote(Instant::now());
            }
        }
        Ok(())
    }

    /// Writes every change still held, whatever its time: at the turn's
    /// end, before its rows are closed. A change whose write fails is left
    /// out and the rest are still written; the failures are logged as one
    /// line, by their count and the last error's class, masked for the log.
    async fn write_held(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        masker: &Masker,
    ) {
        let mut failed = 0_usize;
        let mut last_error = None;
        for (&row, writes) in &mut parts.writes {
            let Some(part) = writes.take_held() else {
                continue;
            };
            if let Err(e) = self.put_part(agent, fence, row, &part).await {
                failed += 1;
                last_error = Some(e);
            }
        }
        if let Some(e) = last_error {
            tracing::error!(
                agent_id = %agent,
                count = failed,
                "could not store a turn's held changes: {}",
                masker.mask_for_log(&e.logged())
            );
        }
    }

    /// The daemon's own sentence, masked already, as a `notice` row: a
    /// [`Notice`] of `sentence`, of `severity`, from `source` (`sandbox` or
    /// `sign_in`), bounded and never open. Published as `MessageAppended`,
    /// and on the stream of the turn fenced by `fence`.
    ///
    /// # Errors
    /// A store error.
    pub(super) async fn append_notice(
        &self,
        agent: AgentId,
        fence: MessageId,
        sentence: &str,
        severity: NoticeSeverity,
        source: &str,
    ) -> Result<ChatMessage, ServiceError> {
        let notice = bound_notice(Notice {
            title: sentence.to_owned(),
            severity,
            meta: NoticeMeta {
                source: source.to_owned(),
                more: false,
            },
        });
        let part = Part::Notice(notice);
        self.insert_bounded(agent, fence, MessageId::new(), &part)
            .await
    }

    /// Inserts `part`, bounded already, as the row `id`, publishing
    /// `MessageAppended`, and the row on the turn's stream.
    async fn insert_bounded(
        &self,
        agent: AgentId,
        fence: MessageId,
        id: MessageId,
        part: &Part,
    ) -> Result<ChatMessage, ServiceError> {
        let (text, json) = row_of(part)?;
        let len = json.len();
        let new = NewMessage {
            id,
            role: Role::Tool,
            text,
            kind: part.kind(),
            part: Some(json),
            open: open_while_running(part),
        };
        let message = self.inner.store.insert_message(agent, new).await?;
        log_stored(agent, part, len);
        self.inner
            .bus
            .publish(EventKind::MessageAppended(message.clone()));
        self.stream_part(agent, fence, &message);
        Ok(message)
    }

    /// Stores the running thought, if any, as it stands, its length read
    /// from the clock.
    ///
    /// # Errors
    /// A store error.
    pub(super) async fn store_thought(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
    ) -> Result<(), ServiceError> {
        match parts.thought.take() {
            Some(thought) => self.write_thought(agent, fence, thought, None).await,
            None => Ok(()),
        }
    }

    /// Stores `thought` under the id it was given when it began, done: its
    /// length the program's (`duration_ms`) or else the clock's. The stored
    /// text past what streamed of it (the cut's mark, when it was cut) then
    /// goes on the stream, and its end, so its deltas join to its row.
    async fn write_thought(
        &self,
        agent: AgentId,
        fence: MessageId,
        thought: RunningThought,
        duration_ms: Option<u64>,
    ) -> Result<(), ServiceError> {
        let duration_ms = duration_ms.unwrap_or_else(|| {
            u64::try_from(thought.started.elapsed().as_millis()).unwrap_or(u64::MAX)
        });
        // A thought's text is all its bound cuts, so the part is bounded.
        let stored = bounded_thought_text(&thought.text);
        let rest = stored.get(thought.sent..).unwrap_or_default().to_owned();
        let part = Part::Thought(Thought {
            text: Some(stored),
            duration_ms,
            estimated_tokens: thought.tokens,
            meta: FoldMeta { more: false },
        });
        self.insert_bounded(agent, fence, thought.id, &part).await?;
        if !rest.is_empty() {
            let item = DeltaItem::Thought {
                id: thought.id,
                text: rest,
            };
            self.inner.deltas.publish(agent, fence, item);
        }
        self.inner
            .deltas
            .publish(agent, fence, DeltaItem::Ended { id: thought.id });
        Ok(())
    }

    /// A tool call, whole: its row changed, or inserted and kept by its id.
    async fn write_call(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        call: ToolCall,
    ) -> Result<(), ServiceError> {
        let call_id = call.tool_call_id.clone();
        let row = parts.calls.get(&call_id).copied();
        let part = Part::ToolCall(call);
        if let Some(written) = self
            .write_part(agent, fence, &mut parts.writes, row, part)
            .await?
        {
            parts.calls.insert(call_id, written.id);
        }
        Ok(())
    }

    /// A plan: the turn's one plan row, inserted at the first and changed
    /// by each later one.
    async fn write_plan(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        plan: PlanPart,
    ) -> Result<(), ServiceError> {
        let part = Part::Plan(plan);
        if let Some(written) = self
            .write_part(agent, fence, &mut parts.writes, parts.plan, part)
            .await?
        {
            parts.plan = Some(written.id);
        }
        Ok(())
    }

    /// An artifact: its row changed (a later write, its size), or inserted
    /// and kept by its `uri`.
    async fn write_artifact(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        link: ResourceLink,
    ) -> Result<(), ServiceError> {
        let uri = link.uri.clone();
        let row = parts.artifacts.get(&uri).copied();
        let part = Part::Artifact(link);
        if let Some(written) = self
            .write_part(agent, fence, &mut parts.writes, row, part)
            .await?
        {
            parts.artifacts.insert(uri, written.id);
        }
        Ok(())
    }

    /// A change of the turn's to-do list. At its first change the list
    /// starts from the newest list of the same session; a change that
    /// leaves the list as it was writes nothing (no row is started).
    async fn change_todo(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        change: TodoChange,
    ) -> Result<(), ServiceError> {
        if parts.todo.is_none() {
            let list = self.session_todo(agent, parts.session.as_deref()).await?;
            parts.todo = Some(TurnTodo { row: None, list });
        }
        let Some(todo) = parts.todo.as_mut() else {
            return Ok(());
        };
        let mut list = todo.list.clone();
        apply(&mut list.entries, change);
        list.meta.session_id.clone_from(&parts.session);
        let Some(list) = bounded_todo(list) else {
            return Ok(());
        };
        if list == todo.list {
            return Ok(());
        }
        let part = Part::Todo(list.clone());
        if let Some(written) = self
            .write_part(agent, fence, &mut parts.writes, todo.row, part)
            .await?
        {
            todo.row = Some(written.id);
        }
        // The list as last written or held: the next change starts from it.
        todo.list = list;
        Ok(())
    }

    /// The newest to-do list of `session`, bounded; empty with no session,
    /// none found, or one that does not read. The session is looked for in
    /// the bounded form a stored list holds it in.
    async fn session_todo(
        &self,
        agent: AgentId,
        session: Option<&str>,
    ) -> Result<TodoList, ServiceError> {
        let stored = match session {
            Some(session) => {
                let session = bounded_session_id(session);
                self.inner.store.newest_todo(agent, &session).await?
            }
            None => None,
        };
        let list = match stored.and_then(|row| row.decoded_part()) {
            Some(Ok(Part::Todo(list))) => list,
            _ => TodoList {
                entries: Vec::new(),
                meta: TodoMeta {
                    session_id: session.map(str::to_owned),
                    counts: TodoCounts {
                        done: 0,
                        in_progress: 0,
                        all: 0,
                    },
                    more: false,
                },
            },
        };
        Ok(bounded_todo(list.clone()).unwrap_or(list))
    }

    /// Stores a running thought and every change still held, then closes
    /// the agent's open rows. Never fails: an error is logged by its class,
    /// masked for the log.
    pub(super) async fn end_turn_parts(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        masker: &Masker,
    ) {
        self.keep_thought(agent, fence, parts, masker).await;
        self.write_held(agent, fence, parts, masker).await;
        if let Err(e) = self.close_open_rows(agent, fence).await {
            tracing::error!(
                agent_id = %agent,
                "could not close a turn's parts: {}",
                masker.mask_for_log(&e.logged())
            );
        }
    }

    /// Stores the running thought, if any, as it stands. Never fails: an
    /// error is logged by its class, masked for the log.
    pub(super) async fn keep_thought(
        &self,
        agent: AgentId,
        fence: MessageId,
        parts: &mut TurnParts,
        masker: &Masker,
    ) {
        if let Err(e) = self.store_thought(agent, fence, parts).await {
            tracing::error!(
                agent_id = %agent,
                "could not store a turn's thought: {}",
                masker.mask_for_log(&e.logged())
            );
        }
    }

    /// Closes each open row of `agent` as [`close_open`] does (a row whose
    /// close fails is left, counted in the log, and the rest are still
    /// closed), and publishes each row closed as `MessageUpdated` and on
    /// the stream of the turn fenced by `fence`. The number closed.
    ///
    /// # Errors
    /// A store error reading the open rows.
    pub(super) async fn close_open_rows(
        &self,
        agent: AgentId,
        fence: MessageId,
    ) -> Result<usize, ServiceError> {
        let closed = close_open(&self.inner.store, agent).await?;
        let count = closed.rows.len();
        for message in closed.rows {
            self.stream_part(agent, fence, &message);
            self.inner.bus.publish(EventKind::MessageUpdated(message));
        }
        Ok(count)
    }
}

/// A part's row: its plain line and its JSON.
fn row_of(part: &Part) -> Result<(String, String), ServiceError> {
    let value = part
        .to_value()
        .map_err(|e| ServiceError::Store(StoreError::Corrupt(e.to_string())))?;
    Ok((plain_line(part), value.to_string()))
}

/// The to-do list as the store keeps it; `None` never happens, as the
/// bound keeps every list.
fn bounded_todo(list: TodoList) -> Option<TodoList> {
    match bound(Part::Todo(list)) {
        Some(Part::Todo(list)) => Some(list),
        _ => None,
    }
}

/// Where the entry with `task_id` (bounded, as the list holds it) is in
/// `entries`.
fn held(entries: &[PlanEntry], task_id: &str) -> Option<usize> {
    entries
        .iter()
        .position(|entry| entry.meta.task_id.as_deref() == Some(task_id))
}

/// `entries` with each task id bounded, as a stored list holds it.
fn with_bounded_ids(mut entries: Vec<PlanEntry>) -> Vec<PlanEntry> {
    for entry in &mut entries {
        if let Some(task_id) = &mut entry.meta.task_id {
            *task_id = bounded_task_id(task_id);
        }
    }
    entries
}

/// `change` applied to a list's `entries`, each found by its task id. Every
/// id the change gives is bounded first, as the list holds its own (and as
/// the list the session's newest row left holds them).
fn apply(entries: &mut Vec<PlanEntry>, change: TodoChange) {
    match change {
        TodoChange::Added {
            task_id,
            content,
            active_form,
        } => {
            let task_id = bounded_task_id(&task_id);
            let at = held(entries, &task_id);
            let entry = PlanEntry {
                content,
                priority: Priority::Medium,
                status: EntryStatus::Pending,
                meta: EntryMeta {
                    active_form,
                    task_id: Some(task_id),
                },
            };
            match at {
                Some(at) => entries[at] = entry,
                None => entries.push(entry),
            }
        }
        TodoChange::Status { task_id, status } => {
            if let Some(at) = held(entries, &bounded_task_id(&task_id)) {
                entries[at].status = status;
            }
        }
        TodoChange::Replaced(list) => *entries = with_bounded_ids(list),
        TodoChange::Resync(list) => {
            let synced = with_bounded_ids(list)
                .into_iter()
                .map(|mut entry| {
                    let kept = entry
                        .meta
                        .task_id
                        .as_deref()
                        .and_then(|task_id| held(entries, task_id));
                    if let Some(kept) = kept {
                        entry
                            .meta
                            .active_form
                            .clone_from(&entries[kept].meta.active_form);
                        entry.priority = entries[kept].priority;
                    }
                    entry
                })
                .collect();
            *entries = synced;
        }
    }
}

/// The line a part's write logs: its kind, its status and its length,
/// never what it holds.
fn stored_line(part: &Part, bytes: usize) -> String {
    let status = match part {
        Part::ToolCall(call) => call.status.word(),
        _ => "-",
    };
    format!(
        "part stored kind={} status={status} bytes={bytes}",
        part.kind().as_str()
    )
}

/// Logs a part's write at `debug` ([`stored_line`]).
fn log_stored(agent: AgentId, part: &Part, bytes: usize) {
    tracing::debug!(agent_id = %agent, "{}", stored_line(part, bytes));
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::parts::{PlanForm, ToolKind, ToolStatus};
    use serde_json::json;

    use super::*;
    use crate::parts::fixtures;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// A `Bash` call in `status`.
    fn call(status: ToolStatus) -> Part {
        let mut call = fixtures::call("Bash", ToolKind::Execute);
        call.status = status;
        Part::ToolCall(call)
    }

    #[test]
    fn a_change_within_500_ms_of_the_last_write_waits_and_the_newest_is_written() {
        use ToolStatus::{Completed, Failed, InProgress, Pending};
        let t0 = Instant::now();
        let mut row = RowWrites::default();
        assert_eq!(row.offer(call(Pending), t0), Some(call(Pending)));
        row.wrote(t0);
        assert_eq!(row.offer(call(InProgress), t0 + ms(100)), None);
        assert_eq!(row.offer(call(Completed), t0 + ms(200)), None);
        assert_eq!(row.due(), Some(t0 + ms(500)));
        assert_eq!(row.take_due(t0 + ms(499)), None);
        assert_eq!(row.take_due(t0 + ms(500)), Some(call(Completed)));
        row.wrote(t0 + ms(500));
        assert_eq!(row.due(), None, "nothing is held after the write");
        assert_eq!(
            row.offer(call(Failed), t0 + ms(1_000)),
            Some(call(Failed)),
            "500 ms after: at once"
        );
        row.wrote(t0 + ms(1_000));
        assert_eq!(row.offer(call(Completed), t0 + ms(1_100)), None);
        assert_eq!(row.take_held(), Some(call(Completed)), "at the turn's end");
        assert_eq!(row.take_held(), None);
    }

    /// One part of each kind a turn writes, every string of it `s3cr3t-…`.
    fn parts_of_secrets() -> Vec<Part> {
        let mut call = fixtures::call("s3cr3t-tool", ToolKind::Execute);
        call.tool_call_id = "s3cr3t-id".into();
        call.title = "s3cr3t-title".into();
        call.status = ToolStatus::Pending;
        call.raw_input = Some(json!({"command": "s3cr3t-command"}));
        call.content = vec![fixtures::text_item("s3cr3t-output")];
        let mut link = fixtures::link();
        link.uri = "file:///work/s3cr3t.md".into();
        link.name = "s3cr3t.md".into();
        let entry = PlanEntry {
            content: "s3cr3t-entry".into(),
            priority: Priority::High,
            status: EntryStatus::Pending,
            meta: EntryMeta {
                active_form: Some("s3cr3t-doing".into()),
                task_id: Some("s3cr3t-task".into()),
            },
        };
        vec![
            Part::ToolCall(call),
            Part::Thought(Thought {
                text: Some("s3cr3t-thought".into()),
                duration_ms: 1,
                estimated_tokens: None,
                meta: FoldMeta { more: false },
            }),
            Part::Plan(PlanPart {
                form: PlanForm::Markdown,
                plan_id: "s3cr3t-plan-id".into(),
                content: "# s3cr3t-plan".into(),
                path: Some("/work/s3cr3t.md".into()),
                meta: FoldMeta { more: false },
            }),
            Part::Todo(TodoList {
                entries: vec![entry],
                meta: TodoMeta {
                    session_id: Some("s3cr3t-session".into()),
                    counts: TodoCounts {
                        done: 0,
                        in_progress: 0,
                        all: 1,
                    },
                    more: false,
                },
            }),
            Part::Artifact(link),
        ]
    }

    #[test]
    fn the_stored_line_names_a_part_s_kind_status_and_length_alone() {
        let parts = parts_of_secrets();
        assert_eq!(
            stored_line(&parts[0], 42),
            "part stored kind=tool_call status=pending bytes=42"
        );
        assert_eq!(
            stored_line(&parts[3], 7),
            "part stored kind=todo status=- bytes=7"
        );
        for part in &parts {
            assert!(
                !stored_line(part, 1).contains("s3cr3t"),
                "the line of a {} part holds its text",
                part.kind().as_str()
            );
        }
    }
}
