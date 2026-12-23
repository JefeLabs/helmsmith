//! Bringing what an agent's CLI did into its chat, at every end of it.
//!
//! The harness reads the session's log into neutral entries ([`CliEntry`]). Each exchange (a
//! prompt and what follows it up to the next prompt) is folded whole in memory first (a tool
//! call to its last state, the to-do list to its last), then stored in transactions of at most
//! [`CLI_IMPORT_ROWS`] rows; the mark's progress moves only with an exchange's last one. A
//! row's id is made from the agent and the entry, so an import run again, cut or retried
//! after a restart, folds the same rows under the same ids and stores only what is missing.
//!
//! Everything imported is masked before it is stored, published or logged. A log line names
//! the agent, kinds, counts and an error's class: never a prompt, a line of the log, a path or
//! a session's text.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use futures::stream::{self, StreamExt};
use helmsmith_contracts::agent::{
    CliEntry, CliEntryKind, CliLog, CliLogRequest, CliProgress, HarnessEvent, PartEvent,
};
use helmsmith_kernel::mask::{masked_events, Masker};
use helmsmith_limits_service::rows::limits::{RunKind, RunUsageRow};
use helmsmith_protocol::agent::{AgentProgram, Role};
use helmsmith_protocol::cli::{
    divider_title, CliNotice, CLEARED, CLI_SOURCE, COMPACTED, CUT, GAVE_UP, MOVED, REWOUND,
};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, MessageId};
use helmsmith_protocol::limits::TurnUsage;
use helmsmith_protocol::parts::{
    FoldMeta, Notice, NoticeMeta, NoticeSeverity, Part, PartKind, Thought, TodoCounts, TodoList,
    TodoMeta,
};
use uuid::Uuid;

use crate::cli::CliEnd;
use crate::parts::bound::{bound, bound_notice, bounded_thought_text};
use crate::parts::plain_line;
use crate::reservation::Reservation;
use crate::rows::agents::AgentRows;
use crate::rows::cli::{CliClear, CliMark, CliRows};
use crate::rows::messages::NewMessage;
use crate::turn_parts::apply_todo;
use crate::{AgentService, RowChange, ServiceError};

/// The most rows one import's transaction stores.
pub(crate) const CLI_IMPORT_ROWS: usize = 500;
/// The wait before an import's first retry.
pub(crate) const CLI_IMPORT_FIRST_RETRY: Duration = Duration::from_secs(5);
/// The wait before each later retry.
pub(crate) const CLI_IMPORT_RETRY: Duration = Duration::from_secs(60);
/// The most tries of one import, the first included.
pub(crate) const CLI_IMPORT_TRIES: u32 = 10;

/// The id of agent `agent`'s row `key`: the same for the same row whenever it is folded, and
/// never another agent's.
pub(crate) fn row_id(agent: AgentId, key: &str) -> MessageId {
    MessageId(Uuid::new_v5(&agent.0, key.as_bytes()))
}

/// A time as a notice's id writes it.
fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// One exchange of a CLI's log, folded whole: its rows, and the entry it ends on.
pub(crate) struct Exchange {
    pub(crate) rows: Vec<NewMessage>,
    pub(crate) last: CliProgress,
}

impl std::fmt::Debug for Exchange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Exchange")
            .field("rows", &self.rows.len())
            .field("last", &self.last.entry.chars().take(8).collect::<String>())
            .finish()
    }
}

/// A row of an exchange being folded.
enum Folded {
    /// A text: the person's prompt, or a block of the reply.
    Text {
        id: MessageId,
        role: Role,
        text: String,
    },
    /// A tool's line with no part.
    Line { id: MessageId, text: String },
    /// A part: a thought, a tool call, the to-do list, a plan, an artifact or a notice.
    Part { id: MessageId, part: Box<Part> },
}

/// The exchange being folded.
#[derive(Default)]
struct Building {
    rows: Vec<Folded>,
    last: Option<CliProgress>,
    /// Each tool call's row, by its call id.
    calls: HashMap<String, usize>,
    /// Each artifact's row, by its address.
    artifacts: HashMap<String, usize>,
    /// The to-do list's row.
    todo: Option<usize>,
    /// The reply's running text block.
    text: Option<usize>,
    /// The running thought.
    thought: Option<usize>,
}

/// Folds a CLI's entries into exchanges, each whole.
pub(crate) struct ExchangeFold {
    agent: AgentId,
    building: Option<Building>,
    done: Vec<Exchange>,
}

impl ExchangeFold {
    pub(crate) fn new(agent: AgentId) -> Self {
        Self {
            agent,
            building: None,
            done: Vec::new(),
        }
    }

    /// Takes `entry`, and gives each exchange it finished.
    pub(crate) fn push(&mut self, entry: CliEntry) -> Vec<Exchange> {
        let progress = CliProgress {
            session: entry.session.clone(),
            entry: entry.id.clone(),
        };
        let mut rows = RowIds::new(self.agent, &entry.id);
        match entry.kind {
            CliEntryKind::Prompt { text } => {
                self.close();
                let mut building = Building::default();
                building.rows.push(Folded::Text {
                    id: rows.next(),
                    role: Role::User,
                    text,
                });
                building.last = Some(progress);
                self.building = Some(building);
            }
            CliEntryKind::Events(events) => {
                let building = self.building.get_or_insert_with(Building::default);
                for event in events {
                    fold_event(building, &mut rows, event);
                }
                building.last = Some(progress);
            }
            CliEntryKind::Rewound => self.notice(rows.next(), progress, CliNotice::Rewound),
            CliEntryKind::Compacted => self.notice(rows.next(), progress, CliNotice::Compacted),
            CliEntryKind::Cleared => self.notice(rows.next(), progress, CliNotice::Cleared),
            CliEntryKind::Moved => self.notice(rows.next(), progress, CliNotice::Moved),
            CliEntryKind::Cut => self.notice(rows.next(), progress, CliNotice::Cut),
        }
        std::mem::take(&mut self.done)
    }

    /// Gives every exchange not given yet, the last one included.
    pub(crate) fn finish(mut self) -> Vec<Exchange> {
        self.close();
        self.done
    }

    /// A notice of its own, after what came before it.
    fn notice(&mut self, id: MessageId, progress: CliProgress, notice: CliNotice) {
        self.close();
        self.done.push(Exchange {
            rows: vec![notice_row(id, notice, NoticeSeverity::Info)],
            last: progress,
        });
    }

    /// The exchange being folded is done.
    fn close(&mut self) {
        let Some(building) = self.building.take() else {
            return;
        };
        let Some(last) = building.last else {
            return;
        };
        let rows = building.rows.into_iter().filter_map(new_message).collect();
        self.done.push(Exchange { rows, last });
    }
}

/// The ids of the rows one entry makes, in order.
struct RowIds<'a> {
    agent: AgentId,
    entry: &'a str,
    made: usize,
}

impl<'a> RowIds<'a> {
    fn new(agent: AgentId, entry: &'a str) -> Self {
        Self {
            agent,
            entry,
            made: 0,
        }
    }

    fn next(&mut self) -> MessageId {
        let id = row_id(self.agent, &format!("{}#{}", self.entry, self.made));
        self.made += 1;
        id
    }
}

/// Folds one of an exchange's events into `building`. Every event is named, so a new one
/// is folded before this builds.
fn fold_event(building: &mut Building, rows: &mut RowIds<'_>, event: HarnessEvent) {
    match event {
        HarnessEvent::TextBlockStarted => {
            building.text = None;
        }
        HarnessEvent::AssistantText { text } => {
            let at = match building.text {
                Some(at) => at,
                None => {
                    building.rows.push(Folded::Text {
                        id: rows.next(),
                        role: Role::Assistant,
                        text: String::new(),
                    });
                    let at = building.rows.len() - 1;
                    building.text = Some(at);
                    at
                }
            };
            if let Some(Folded::Text { text: kept, .. }) = building.rows.get_mut(at) {
                kept.push_str(&text);
            }
        }
        HarnessEvent::ToolUse { name, summary } => {
            building.text = None;
            let text = if summary.is_empty() {
                name
            } else {
                format!("{name}: {summary}")
            };
            building.rows.push(Folded::Line {
                id: rows.next(),
                text,
            });
        }
        HarnessEvent::Part(part) => fold_part(building, rows, part),
        // The CLI's usage is its log's, counted once at its end.
        HarnessEvent::Usage(_)
        | HarnessEvent::SessionStarted { .. }
        | HarnessEvent::TurnCompleted { .. }
        | HarnessEvent::RateLimit(_)
        | HarnessEvent::SignIn(_)
        | HarnessEvent::Refusal(_)
        | HarnessEvent::Failed { .. }
        | HarnessEvent::Stopped
        | HarnessEvent::OptionRefused
        | HarnessEvent::CallNotShown => {}
    }
}

/// Folds one part event into `building`: each kind named, so a new one is folded before this
/// builds.
fn fold_part(building: &mut Building, rows: &mut RowIds<'_>, event: PartEvent) {
    match event {
        PartEvent::ThoughtStarted => {
            building.text = None;
            start_thought(building, rows);
        }
        PartEvent::ThoughtText { text } => {
            let at = match building.thought {
                Some(at) => at,
                None => start_thought(building, rows),
            };
            if let Some(Part::Thought(thought)) = part_at(building, Some(at)) {
                let mut kept = thought.text.take().unwrap_or_default();
                kept.push_str(&text);
                thought.text = Some(bounded_thought_text(&kept));
            }
        }
        PartEvent::ThinkingTokens { estimated } => {
            if let Some(Part::Thought(thought)) = part_at(building, building.thought) {
                thought.estimated_tokens = Some(estimated);
            }
        }
        PartEvent::ThoughtEnded { duration_ms } => {
            if let Some(Part::Thought(thought)) = part_at(building, building.thought) {
                thought.duration_ms = duration_ms.unwrap_or(0);
            }
            building.thought = None;
        }
        PartEvent::ToolCall(call) => {
            building.text = None;
            building.thought = None;
            let key = call.tool_call_id.clone();
            let part = Part::ToolCall(*call);
            match building.calls.get(&key) {
                Some(&at) => replace_part(building, at, part),
                None => {
                    building.rows.push(Folded::Part {
                        id: rows.next(),
                        part: Box::new(part),
                    });
                    building.calls.insert(key, building.rows.len() - 1);
                }
            }
        }
        PartEvent::Todo(change) => {
            building.text = None;
            building.thought = None;
            let at = match building.todo {
                Some(at) => at,
                None => {
                    building.rows.push(Folded::Part {
                        id: rows.next(),
                        part: Box::new(Part::Todo(empty_todo())),
                    });
                    let at = building.rows.len() - 1;
                    building.todo = Some(at);
                    at
                }
            };
            if let Some(Part::Todo(list)) = part_at(building, Some(at)) {
                apply_todo(&mut list.entries, change);
            }
        }
        PartEvent::Plan(plan) => {
            building.text = None;
            building.thought = None;
            building.rows.push(Folded::Part {
                id: rows.next(),
                part: Box::new(Part::Plan(*plan)),
            });
        }
        PartEvent::Artifact(link) => {
            building.text = None;
            building.thought = None;
            let key = link.uri.clone();
            let part = Part::Artifact(*link);
            match building.artifacts.get(&key) {
                Some(&at) => replace_part(building, at, part),
                None => {
                    building.rows.push(Folded::Part {
                        id: rows.next(),
                        part: Box::new(part),
                    });
                    building.artifacts.insert(key, building.rows.len() - 1);
                }
            }
        }
    }
}

/// A thought begins: its row's place.
fn start_thought(building: &mut Building, rows: &mut RowIds<'_>) -> usize {
    building.rows.push(Folded::Part {
        id: rows.next(),
        part: Box::new(Part::Thought(Thought {
            text: Some(String::new()),
            duration_ms: 0,
            estimated_tokens: None,
            meta: FoldMeta { more: false },
        })),
    });
    let at = building.rows.len() - 1;
    building.thought = Some(at);
    at
}

/// The part of the row at `at` becomes `part`, its last state.
fn replace_part(building: &mut Building, at: usize, part: Part) {
    if let Some(kept) = part_at(building, Some(at)) {
        *kept = part;
    }
}

/// The part of the row at `at`, when that row is a part.
fn part_at(building: &mut Building, at: Option<usize>) -> Option<&mut Part> {
    match building.rows.get_mut(at?)? {
        Folded::Part { part, .. } => Some(part.as_mut()),
        Folded::Text { .. } | Folded::Line { .. } => None,
    }
}

/// An empty to-do list, which an exchange's first change starts from.
fn empty_todo() -> TodoList {
    TodoList {
        entries: Vec::new(),
        meta: TodoMeta {
            session_id: None,
            counts: TodoCounts {
                done: 0,
                in_progress: 0,
                all: 0,
            },
            more: false,
        },
    }
}

/// A folded row as the store takes it; `None` for a part the bound refuses.
fn new_message(row: Folded) -> Option<NewMessage> {
    match row {
        Folded::Text { id, role, text } => Some(NewMessage {
            id,
            role,
            text,
            kind: PartKind::Text,
            part: None,
            open: false,
            from_cli: true,
        }),
        // A bare tool line: a tool row of kind text, which the store keeps with no kind.
        Folded::Line { id, text } => Some(NewMessage {
            id,
            role: Role::Tool,
            text,
            kind: PartKind::Text,
            part: None,
            open: false,
            from_cli: true,
        }),
        Folded::Part { id, part } => part_message(id, *part),
    }
}

/// `part`, bounded, as a closed tool row; `None` when the bound refuses it.
fn part_message(id: MessageId, part: Part) -> Option<NewMessage> {
    let part = bound(part)?;
    let json = part.to_value().ok()?.to_string();
    Some(NewMessage {
        id,
        role: Role::Tool,
        text: plain_line(&part),
        kind: part.kind(),
        part: Some(json),
        open: false,
        from_cli: true,
    })
}

/// A CLI notice's row: the table's sentence, `cli` its kind.
fn notice_row(id: MessageId, notice: CliNotice, severity: NoticeSeverity) -> NewMessage {
    let title = match notice {
        CliNotice::Session {
            opened_at,
            ended_at,
        } => divider_title(opened_at, ended_at),
        CliNotice::Rewound => REWOUND.to_owned(),
        CliNotice::Compacted => COMPACTED.to_owned(),
        CliNotice::Cleared => CLEARED.to_owned(),
        CliNotice::Moved => MOVED.to_owned(),
        CliNotice::Cut => CUT.to_owned(),
        CliNotice::GaveUp => GAVE_UP.to_owned(),
    };
    let part = Part::Notice(bound_notice(Notice {
        title,
        severity,
        meta: NoticeMeta {
            source: CLI_SOURCE.to_owned(),
            more: false,
            cli: Some(notice),
        },
    }));
    // A notice is always within the bound.
    part_message(id, part).unwrap_or(NewMessage {
        id,
        role: Role::Tool,
        text: String::new(),
        kind: PartKind::Notice,
        part: None,
        open: false,
        from_cli: true,
    })
}

/// The divider before what one CLI did.
pub(crate) fn divider(
    agent: AgentId,
    opened_at: DateTime<Utc>,
    ended_at: DateTime<Utc>,
) -> NewMessage {
    notice_row(
        row_id(agent, &format!("cli-divider#{}", stamp(opened_at))),
        CliNotice::Session {
            opened_at,
            ended_at,
        },
        NoticeSeverity::Info,
    )
}

/// The warning of an import given up.
pub(crate) fn gave_up(agent: AgentId, opened_at: DateTime<Utc>) -> NewMessage {
    notice_row(
        row_id(agent, &format!("cli-gave-up#{}", stamp(opened_at))),
        CliNotice::GaveUp,
        NoticeSeverity::Warning,
    )
}

/// What an import brought: the session the CLI ended on, and its usage.
#[derive(Debug, Clone)]
pub(crate) struct ImportDone {
    pub(crate) ended_on: String,
    pub(crate) usage: TurnUsage,
    pub(crate) ended_at: DateTime<Utc>,
}

/// Why an import did not finish.
#[derive(Debug)]
pub(crate) enum ImportCut {
    /// The daemon stops: the mark is left for the next start.
    Stopping,
    /// It failed; a retry may not.
    Failed(ServiceError),
}

impl From<ServiceError> for ImportCut {
    fn from(e: ServiceError) -> Self {
        Self::Failed(e)
    }
}

impl From<helmsmith_kernel::store::StoreError> for ImportCut {
    fn from(e: helmsmith_kernel::store::StoreError) -> Self {
        Self::Failed(e.into())
    }
}

/// The agents whose given-up warning is owed: its write failed, and it is written before
/// anything else of the agent runs.
#[derive(Default)]
pub(crate) struct OwedWarnings(std::sync::Mutex<HashSet<AgentId>>);

impl OwedWarnings {
    fn set(&self) -> std::sync::MutexGuard<'_, HashSet<AgentId>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn contains(&self, id: AgentId) -> bool {
        self.set().contains(&id)
    }

    fn insert(&self, id: AgentId) {
        self.set().insert(id);
    }

    fn remove(&self, id: AgentId) {
        self.set().remove(&id);
    }
}

impl AgentService {
    /// The end of agent `id`'s CLI, held by `reservation`, in the fixed order: the process
    /// has ended; its log is imported; the session, the usage and the clear of the mark are
    /// stored in one transaction; the agent is let go; `agent_updated` is published. A stop of
    /// the daemon stores nothing and leaves the mark for the next start. An import that keeps
    /// failing is given up after [`CLI_IMPORT_TRIES`], with a warning in the chat.
    pub(crate) async fn finish_cli(&self, id: AgentId, end: CliEnd, reservation: Reservation) {
        let waits = (CLI_IMPORT_FIRST_RETRY, CLI_IMPORT_RETRY);
        self.finish_cli_with(id, end, reservation, waits).await;
    }

    /// [`Self::finish_cli`], each retry after `wait`: for a test that cannot wait minutes.
    #[cfg(test)]
    pub(crate) async fn finish_cli_after(
        &self,
        id: AgentId,
        end: CliEnd,
        reservation: Reservation,
        wait: Duration,
    ) {
        self.finish_cli_with(id, end, reservation, (wait, wait))
            .await;
    }

    /// [`Self::finish_cli`], with the first retry after `waits.0` and every later one after
    /// `waits.1`.
    async fn finish_cli_with(
        &self,
        id: AgentId,
        end: CliEnd,
        reservation: Reservation,
        waits: (Duration, Duration),
    ) {
        let (ended_at, by_itself_or_closed) = match end {
            CliEnd::Live(end) => {
                let ended = end.ended().await;
                if ended.cause == helmsmith_terminals_service::EndCause::Shutdown {
                    // Nothing of the agent may start between the terminals' end and the
                    // tasks' cancel.
                    self.inner.tasks.cancelled().await;
                    drop(reservation);
                    return;
                }
                (Some(ended.at), true)
            }
            CliEnd::Restart => (None, false),
        };
        let mut wait = waits.0;
        let mut tries = 0;
        loop {
            tries += 1;
            match self.settle_cli(id, ended_at).await {
                Ok(()) => break,
                Err(ImportCut::Stopping) => {
                    drop(reservation);
                    return;
                }
                Err(ImportCut::Failed(e)) => {
                    let (_, code) = e.status_and_code();
                    tracing::warn!(agent_id = %id, code, tries, "cli_import_waits");
                    if tries >= CLI_IMPORT_TRIES {
                        self.give_up_or_owe(id).await;
                        break;
                    }
                }
            }
            tokio::select! {
                () = self.inner.tasks.cancelled() => {
                    drop(reservation);
                    return;
                }
                () = tokio::time::sleep(wait) => {}
            }
            wait = waits.1;
        }
        match self.inner.store.get_agent(id).await {
            Ok(Some(agent)) => reservation.release_with(EventKind::AgentUpdated(agent)),
            _ => drop(reservation),
        }
        if by_itself_or_closed {
            // A `/login` or `/logout` in CLI changed the sign-in for every agent of it.
            self.check_sign_in_again();
        }
    }

    /// Imports agent `id`'s CLI, then stores its end: the session it ended on, its usage and
    /// the clear of its mark, in one transaction.
    async fn settle_cli(
        &self,
        id: AgentId,
        ended_at: Option<DateTime<Utc>>,
    ) -> Result<(), ImportCut> {
        let Some(mark) = self.inner.store.cli_mark(id).await? else {
            return Ok(());
        };
        let done = self.import_cli(id, &mark, ended_at).await?;
        let agent = self.inner.store.get_agent(id).await?;
        let usage =
            (self.limits().is_some() && done.usage != TurnUsage::default()).then(|| RunUsageRow {
                program: AgentProgram::ClaudeCode,
                kind: RunKind::Turn,
                agent_id: Some(id),
                intent_id: agent.as_ref().and_then(|agent| agent.intent_id),
                ended_at: done.ended_at,
                usage: TurnUsage {
                    cost_usd: None,
                    ..done.usage
                },
            });
        // A log that ended on no session (one made at the open and never written) keeps the
        // agent's own.
        let end = CliClear {
            session: (!done.ended_on.is_empty()).then_some(done.ended_on),
            usage,
            notice: None,
        };
        self.inner.store.clear_cli_mark(id, end).await?;
        Ok(())
    }

    /// Imports what agent `id`'s CLI (its `mark`) did since its open, masked: the divider
    /// first, then each exchange whole, in transactions of at most [`CLI_IMPORT_ROWS`] rows,
    /// the mark's progress moving with each exchange's last. Each transaction's rows are
    /// published under the agent's row lock. It stops between transactions when the daemon
    /// stops. `ended_at`: the terminal's end; after a restart, the last entry's time, or the
    /// open's when there is none.
    pub(crate) async fn import_cli(
        &self,
        id: AgentId,
        mark: &CliMark,
        ended_at: Option<DateTime<Utc>>,
    ) -> Result<ImportDone, ImportCut> {
        let masker = match self.inner.maskers.get(id) {
            Some(kept) => kept,
            None => std::sync::Arc::new(Masker::new(
                &self.agent_env(AgentProgram::ClaudeCode).await?,
            )),
        };
        let session = mark.session.clone().unwrap_or_default();
        // A session that is not the agent's own was made at the open: its log may never have
        // been written.
        let own = self.inner.store.get_agent(id).await?;
        let existed = own.is_some_and(|agent| agent.harness_session_id.as_ref() == Some(&session));
        let request = CliLogRequest {
            program: AgentProgram::ClaudeCode,
            config_dir: mark.config_dir.clone(),
            folder: mark.folder.clone(),
            session,
            existed,
            opened_at: mark.opened_at,
            after: mark.progress.clone(),
        };
        let log = self.inner.harness.cli_log(request).await.map_err(|e| {
            ImportCut::Failed(ServiceError::CliUnavailable(masker.mask(&e.to_string())))
        })?;
        let CliLog {
            entries,
            ended_on,
            usage,
        } = log;
        let ended_at = ended_at
            .or_else(|| entries.last().map(|entry| entry.at))
            .unwrap_or(mark.opened_at);
        self.store_cli_rows(id, vec![divider(id, mark.opened_at, ended_at)], None)
            .await?;
        let mut fold = ExchangeFold::new(id);
        let mut stored = 0_usize;
        for entry in entries {
            let entry = masked_entry(entry, &masker).await;
            for exchange in fold.push(entry) {
                stored += self.store_exchange(id, exchange).await?;
            }
        }
        for exchange in fold.finish() {
            stored += self.store_exchange(id, exchange).await?;
        }
        tracing::info!(agent_id = %id, rows = stored, "a CLI's work was brought into the chat");
        Ok(ImportDone {
            ended_on,
            usage,
            ended_at,
        })
    }

    /// Stores one exchange in transactions of at most [`CLI_IMPORT_ROWS`] rows, its progress
    /// with the last. The number of rows stored now.
    async fn store_exchange(&self, id: AgentId, exchange: Exchange) -> Result<usize, ImportCut> {
        let Exchange { rows, last } = exchange;
        let mut stored = 0;
        if rows.is_empty() {
            return self.store_cli_rows(id, Vec::new(), Some(&last)).await;
        }
        let mut rows = rows.into_iter().peekable();
        while rows.peek().is_some() {
            let chunk: Vec<NewMessage> = rows.by_ref().take(CLI_IMPORT_ROWS).collect();
            let progress = rows.peek().is_none().then_some(&last);
            stored += self.store_cli_rows(id, chunk, progress).await?;
        }
        Ok(stored)
    }

    /// One transaction of an import, under the agent's row lock, its rows published before
    /// the lock is let go. Refused while the daemon stops.
    async fn store_cli_rows(
        &self,
        id: AgentId,
        rows: Vec<NewMessage>,
        progress: Option<&CliProgress>,
    ) -> Result<usize, ImportCut> {
        if self.inner.tasks.is_cancelled() {
            return Err(ImportCut::Stopping);
        }
        let guard = self.row_lock(id).await;
        let stored = self.inner.store.import_cli_rows(id, rows, progress).await?;
        for row in &stored {
            self.publish_row(&guard, None, RowChange::Appended, row);
        }
        Ok(stored.len())
    }

    /// Gives agent `id`'s import up: its warning and the clear of its mark in one transaction.
    /// When that fails, the warning is owed: a task writes it every [`CLI_IMPORT_RETRY`], and a
    /// turn or a CLI of the agent writes it first.
    async fn give_up_or_owe(&self, id: AgentId) {
        if self.give_up_cli(id).await.is_ok() {
            return;
        }
        tracing::warn!(agent_id = %id, "cli_warning_owed");
        self.inner.cli_owed.insert(id);
        let svc = self.clone();
        self.inner.tasks.spawn(async move {
            loop {
                tokio::select! {
                    () = svc.inner.tasks.cancelled() => return,
                    () = tokio::time::sleep(CLI_IMPORT_RETRY) => {}
                }
                if !svc.inner.cli_owed.contains(id) || svc.give_up_cli(id).await.is_ok() {
                    return;
                }
            }
        });
    }

    /// Writes agent `id`'s given-up warning and the clear of its mark in one transaction (the
    /// agent keeps its own session), and publishes the warning; nothing when it has no mark.
    ///
    /// # Errors
    ///
    /// The store's; nothing is written then.
    pub(crate) async fn give_up_cli(&self, id: AgentId) -> Result<(), ServiceError> {
        let Some(mark) = self.inner.store.cli_mark(id).await? else {
            self.inner.cli_owed.remove(id);
            return Ok(());
        };
        let guard = self.row_lock(id).await;
        // The agent keeps its own session: a session made at the open is not known to have
        // been written.
        let end = CliClear {
            session: None,
            usage: None,
            notice: Some(gave_up(id, mark.opened_at)),
        };
        let stored = self.inner.store.clear_cli_mark(id, end).await?;
        if let Some(row) = &stored {
            self.publish_row(&guard, None, RowChange::Appended, row);
        }
        drop(guard);
        self.inner.cli_owed.remove(id);
        tracing::warn!(agent_id = %id, "a CLI's work could not be brought into the chat");
        Ok(())
    }

    /// The CLIs a stopped daemon left open: each agent with a mark is held for its CLI (an
    /// in-place agent's folder too) before this returns, so no turn of it runs first; then,
    /// in a task of its own, the CLI's process is ended when it still runs (by its mark), and
    /// its log is imported, the first retry after [`CLI_IMPORT_FIRST_RETRY`]. Answers how many
    /// were found.
    ///
    /// # Errors
    ///
    /// The store's, reading the marks.
    pub async fn resume_cli_imports(&self) -> Result<usize, ServiceError> {
        let ids = self.inner.store.agents_with_cli_mark().await?;
        let mut held = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(agent) = self.inner.store.get_agent(id).await? else {
                continue;
            };
            let Ok(mut reservation) = self.reserve_cli(id, &agent.name) else {
                continue;
            };
            if agent.works_in_place() && reservation.claim_folder(agent.repo_id).is_err() {
                tracing::warn!(agent_id = %id, "a lost CLI's folder is held by another agent");
            }
            let mark = self.inner.store.cli_mark(id).await?;
            held.push((id, reservation, mark.and_then(|mark| mark.process)));
        }
        let found = held.len();
        for (id, reservation, process) in held {
            let svc = self.clone();
            self.inner.tasks.spawn(async move {
                if let Some(process) = process {
                    helmsmith_kernel::child_env::end_lost_group(&process).await;
                }
                svc.finish_cli(id, CliEnd::Restart, reservation).await;
            });
        }
        tracing::info!(count = found, "CLIs left open by a stopped daemon");
        Ok(found)
    }

    /// Writes agent `id`'s owed warning, if it has one, before anything of it runs.
    ///
    /// # Errors
    ///
    /// The store's, when an owed warning could not be written.
    pub(crate) async fn settle_owed_warning(&self, id: AgentId) -> Result<(), ServiceError> {
        if self.inner.cli_owed.contains(id) {
            self.give_up_cli(id).await?;
        }
        Ok(())
    }
}

/// `entry` with its text masked: a prompt whole, and its events as a turn's stream is.
async fn masked_entry(entry: CliEntry, masker: &std::sync::Arc<Masker>) -> CliEntry {
    let kind = match entry.kind {
        CliEntryKind::Prompt { text } => CliEntryKind::Prompt {
            text: masker.mask(&text),
        },
        CliEntryKind::Events(events) => {
            let events = masked_events(stream::iter(events).boxed(), std::sync::Arc::clone(masker))
                .collect()
                .await;
            CliEntryKind::Events(events)
        }
        other => other,
    };
    CliEntry { kind, ..entry }
}

#[cfg(test)]
mod tests;
