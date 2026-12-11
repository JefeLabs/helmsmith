//! A turn's parts: each part event its stream gives (masked already) is
//! stored as a `tool` row with its plain line and published; the rows the
//! turn leaves open are closed at its end.
//!
//! Every part made in the turn is bounded once, when it is written; a row
//! read back from the store is never bounded again (its closing changes it
//! by `update_part` alone). The to-do list a turn starts from, read from the
//! store, is the one part bounded a second time: its bound leaves a bounded
//! list as it is. A row's text and part are never logged: a write logs at
//! `debug` its kind, its status and its length.

use smithagents_core::parts::{
    EntryMeta, EntryStatus, FoldMeta, Part, PlanEntry, PlanPart, Priority, ResourceLink, Thought,
    TodoCounts, TodoList, TodoMeta, ToolCall, ToolStatus,
};
use tokio::time::Instant;

use super::*;
use crate::harness::{PartEvent, TodoChange};
use crate::parts::bound::bound;
use crate::parts::{close, open_while_running, plain_line};
use crate::store::NewMessage;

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
}

/// A thought that has begun and not yet been stored.
struct RunningThought {
    /// Made when it began.
    id: MessageId,
    text: String,
    started: Instant,
    /// The program's last estimate.
    tokens: Option<u64>,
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

    fn begin_thought(&mut self) {
        self.thought = Some(RunningThought {
            id: MessageId::new(),
            text: String::new(),
            started: Instant::now(),
            tokens: None,
        });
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
        parts: &mut TurnParts,
        reply: &mut Reply,
        event: PartEvent,
    ) -> Result<(), ServiceError> {
        match event {
            PartEvent::ThoughtStarted => {
                self.store_thought(agent, parts).await?;
                self.save_reply(agent, reply).await?;
                parts.begin_thought();
            }
            PartEvent::ThoughtText { text } => {
                if parts.thought.is_none() {
                    self.save_reply(agent, reply).await?;
                    parts.begin_thought();
                }
                if let Some(thought) = &mut parts.thought {
                    thought.text.push_str(&text);
                }
            }
            PartEvent::ThinkingTokens { estimated } => {
                if let Some(thought) = &mut parts.thought {
                    thought.tokens = Some(estimated);
                }
            }
            PartEvent::ThoughtEnded { duration_ms } => {
                if let Some(thought) = parts.thought.take() {
                    self.write_thought(agent, thought, duration_ms).await?;
                }
            }
            PartEvent::ToolCall(call) => {
                self.before_part(agent, parts, reply).await?;
                self.write_call(agent, parts, *call).await?;
            }
            PartEvent::Todo(change) => {
                self.before_part(agent, parts, reply).await?;
                self.change_todo(agent, parts, change).await?;
            }
            PartEvent::Plan(plan) => {
                self.before_part(agent, parts, reply).await?;
                self.write_plan(agent, parts, *plan).await?;
            }
            PartEvent::Artifact(link) => {
                self.before_part(agent, parts, reply).await?;
                self.write_artifact(agent, parts, *link).await?;
            }
        }
        Ok(())
    }

    /// Before a tool call, a to-do change, a plan or an artifact: the
    /// running thought, then the reply's text so far.
    async fn before_part(
        &self,
        agent: AgentId,
        parts: &mut TurnParts,
        reply: &mut Reply,
    ) -> Result<(), ServiceError> {
        self.store_thought(agent, parts).await?;
        self.save_reply(agent, reply).await
    }

    /// Bounds `part`, then inserts it (`row` `None`, a new id) or changes
    /// that row, and publishes `MessageAppended` or `MessageUpdated` with
    /// the row returned. `Ok(None)`: the bound refused it, or the agent has
    /// no such row.
    ///
    /// # Errors
    /// A store error.
    pub(super) async fn write_part(
        &self,
        agent: AgentId,
        row: Option<MessageId>,
        part: Part,
    ) -> Result<Option<ChatMessage>, ServiceError> {
        let Some(row) = row else {
            return self.insert_part(agent, MessageId::new(), part).await;
        };
        let Some(part) = bound(part) else {
            return Ok(None);
        };
        let (text, json) = row_of(&part)?;
        let changed = self
            .inner
            .store
            .update_part(agent, row, &text, &json, open_while_running(&part))
            .await?;
        if let Some(message) = &changed {
            log_stored(agent, &part, json.len());
            self.inner
                .bus
                .publish(EventKind::MessageUpdated(message.clone()));
        }
        Ok(changed)
    }

    /// Bounds `part` and inserts it as the row `id`, publishing
    /// `MessageAppended`. `Ok(None)`: the bound refused it.
    async fn insert_part(
        &self,
        agent: AgentId,
        id: MessageId,
        part: Part,
    ) -> Result<Option<ChatMessage>, ServiceError> {
        let Some(part) = bound(part) else {
            return Ok(None);
        };
        let (text, json) = row_of(&part)?;
        let len = json.len();
        let new = NewMessage {
            id,
            role: Role::Tool,
            text,
            kind: part.kind(),
            part: Some(json),
            open: open_while_running(&part),
        };
        let message = self.inner.store.insert_message(agent, new).await?;
        log_stored(agent, &part, len);
        self.inner
            .bus
            .publish(EventKind::MessageAppended(message.clone()));
        Ok(Some(message))
    }

    /// Stores the running thought, if any, as it stands, its length read
    /// from the clock.
    ///
    /// # Errors
    /// A store error.
    pub(super) async fn store_thought(
        &self,
        agent: AgentId,
        parts: &mut TurnParts,
    ) -> Result<(), ServiceError> {
        match parts.thought.take() {
            Some(thought) => self.write_thought(agent, thought, None).await,
            None => Ok(()),
        }
    }

    /// Stores `thought` under the id it was given when it began, done: its
    /// length the program's (`duration_ms`) or else the clock's.
    async fn write_thought(
        &self,
        agent: AgentId,
        thought: RunningThought,
        duration_ms: Option<u64>,
    ) -> Result<(), ServiceError> {
        let duration_ms = duration_ms.unwrap_or_else(|| {
            u64::try_from(thought.started.elapsed().as_millis()).unwrap_or(u64::MAX)
        });
        let part = Part::Thought(Thought {
            text: Some(thought.text),
            duration_ms,
            estimated_tokens: thought.tokens,
            meta: FoldMeta { more: false },
        });
        self.insert_part(agent, thought.id, part).await?;
        Ok(())
    }

    /// A tool call, whole: its row changed, or inserted and kept by its id.
    async fn write_call(
        &self,
        agent: AgentId,
        parts: &mut TurnParts,
        call: ToolCall,
    ) -> Result<(), ServiceError> {
        let call_id = call.tool_call_id.clone();
        let row = parts.calls.get(&call_id).copied();
        if let Some(written) = self.write_part(agent, row, Part::ToolCall(call)).await? {
            parts.calls.insert(call_id, written.id);
        }
        Ok(())
    }

    /// A plan: the turn's one plan row, inserted at the first and changed
    /// by each later one.
    async fn write_plan(
        &self,
        agent: AgentId,
        parts: &mut TurnParts,
        plan: PlanPart,
    ) -> Result<(), ServiceError> {
        if let Some(written) = self.write_part(agent, parts.plan, Part::Plan(plan)).await? {
            parts.plan = Some(written.id);
        }
        Ok(())
    }

    /// An artifact: its row changed (a later write, its size), or inserted
    /// and kept by its `uri`.
    async fn write_artifact(
        &self,
        agent: AgentId,
        parts: &mut TurnParts,
        link: ResourceLink,
    ) -> Result<(), ServiceError> {
        let uri = link.uri.clone();
        let row = parts.artifacts.get(&uri).copied();
        if let Some(written) = self.write_part(agent, row, Part::Artifact(link)).await? {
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
        if let Some(written) = self
            .write_part(agent, todo.row, Part::Todo(list.clone()))
            .await?
        {
            todo.row = Some(written.id);
        }
        todo.list = list;
        Ok(())
    }

    /// The newest to-do list of `session`, bounded; empty with no session,
    /// none found, or one that does not read.
    async fn session_todo(
        &self,
        agent: AgentId,
        session: Option<&str>,
    ) -> Result<TodoList, ServiceError> {
        let stored = match session {
            Some(session) => self.inner.store.newest_todo(agent, session).await?,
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

    /// Stores a running thought, then closes the agent's open rows. Never
    /// fails: an error is logged by its class, masked for the log.
    pub(super) async fn end_turn_parts(
        &self,
        agent: AgentId,
        parts: &mut TurnParts,
        masker: &Masker,
    ) {
        self.keep_thought(agent, parts, masker).await;
        if let Err(e) = self.close_open_rows(agent).await {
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
        parts: &mut TurnParts,
        masker: &Masker,
    ) {
        if let Err(e) = self.store_thought(agent, parts).await {
            tracing::error!(
                agent_id = %agent,
                "could not store a turn's thought: {}",
                masker.mask_for_log(&e.logged())
            );
        }
    }

    /// Closes each open row of `agent`: one whose part reads is closed
    /// ([`close`]) with its plain line again, `open` false and `rev` one
    /// more, by `update_part` (never bounded again); one whose part does
    /// not read is closed by SQL alone (`close_row`, whose read logs it by
    /// kind and count). Each is published as `MessageUpdated`. The number
    /// closed.
    ///
    /// # Errors
    /// A store error.
    pub(super) async fn close_open_rows(&self, agent: AgentId) -> Result<usize, ServiceError> {
        let mut closed = 0;
        for row in self.inner.store.open_part_rows(agent).await? {
            let message = match row.part {
                Some(part) => {
                    let part = close(part);
                    let (text, json) = row_of(&part)?;
                    self.inner
                        .store
                        .update_part(agent, row.id, &text, &json, false)
                        .await?
                }
                None => self.inner.store.close_row(agent, row.id).await?,
            };
            if let Some(message) = message {
                self.inner.bus.publish(EventKind::MessageUpdated(message));
                closed += 1;
            }
        }
        Ok(closed)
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

/// Where the entry with `task_id` is in `entries`.
fn held(entries: &[PlanEntry], task_id: &str) -> Option<usize> {
    entries
        .iter()
        .position(|entry| entry.meta.task_id.as_deref() == Some(task_id))
}

/// `change` applied to a list's `entries`, each found by its task id.
fn apply(entries: &mut Vec<PlanEntry>, change: TodoChange) {
    match change {
        TodoChange::Added {
            task_id,
            content,
            active_form,
        } => {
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
            if let Some(at) = held(entries, &task_id) {
                entries[at].status = status;
            }
        }
        TodoChange::Replaced(list) => *entries = list,
        TodoChange::Resync(list) => {
            let synced = list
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

/// The `debug` line of a part's write: its kind, its status and its
/// length, never what it holds.
fn log_stored(agent: AgentId, part: &Part, bytes: usize) {
    let status = match part {
        Part::ToolCall(call) => status_word(call.status),
        _ => "-",
    };
    tracing::debug!(
        agent_id = %agent,
        "part stored kind={} status={status} bytes={bytes}",
        part.kind().as_str()
    );
}

/// A tool call's status as the wire writes it.
fn status_word(status: ToolStatus) -> &'static str {
    match status {
        ToolStatus::Pending => "pending",
        ToolStatus::InProgress => "in_progress",
        ToolStatus::Completed => "completed",
        ToolStatus::Failed => "failed",
    }
}
