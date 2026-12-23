//! Chat message persistence and bounded range queries.
//!
//! A message is a text, or one part of a reply (a thought, a tool call, a
//! plan, the to-do list, an artifact, a notice) kept whole as JSON beside
//! its plain line, with its revision and whether it may still change. A
//! list, and the row a write returns, give a part folded; the read of one
//! message gives it whole. A part this build cannot read is given as its
//! row's plain line alone, and never written over.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::Utc;
use helmsmith_protocol::agent::{ChatMessage, Role, TurnMode};
use helmsmith_protocol::ids::{AgentId, MessageId};
use helmsmith_protocol::parts::{Part, PartKind};
use serde_json::Value;
use sqlx::sqlite::SqliteRow;
use sqlx::{QueryBuilder, Row, Sqlite};

use crate::parts::{fold, FOLDED_MAX};
use helmsmith_kernel::store::{
    corrupt, enum_from_str, enum_to_str, opt_ts, parse_id, parse_ts, ts, Store, StoreError,
};

/// The columns every read of a message names.
macro_rules! columns {
    () => {
        "id, agent_id, seq, role, text, created_at, mode, kind, part, open, rev, updated_at, from_cli"
    };
}

/// The characters of a kind word a log line shows.
const LOGGED_WORD_CHARS: usize = 32;

/// A message to store under an id its caller made.
pub struct NewMessage {
    /// Made by the caller before the part began.
    pub id: MessageId,
    pub role: Role,
    /// The plain line, or the text of a text row.
    pub text: String,
    pub kind: PartKind,
    /// The whole part's JSON, bounded and masked; `None` for text.
    pub part: Option<String>,
    pub open: bool,
    /// Brought in from the agent's CLI.
    pub from_cli: bool,
}

/// An open row as closing reads it: its part decoded on its own, `None`
/// when it does not decode.
pub struct OpenPart {
    pub id: MessageId,
    /// The row's kind word as stored, one this build may not know.
    pub kind: String,
    pub part: Option<Part>,
}

/// A row to store: a [`NewMessage`], or a line `append_message` stores,
/// whose tool row has no kind.
struct RowToStore<'a> {
    id: MessageId,
    role: Role,
    text: &'a str,
    kind: Option<PartKind>,
    part: Option<&'a str>,
    open: bool,
    /// The person's mode, on the person's messages only.
    mode: Option<TurnMode>,
    from_cli: bool,
}

/// How a read gives a message's part.
#[derive(Clone, Copy)]
enum Form {
    /// As stored: the read of one message.
    Whole,
    /// At most [`FOLDED_MAX`] bytes: a list, and the row a write returns.
    Folded,
}

/// The rows a read gave as their plain lines, counted by their kind word.
#[derive(Default)]
struct Unread(BTreeMap<String, usize>);

/// A row's kind word as a log line shows it: its first characters, since
/// a newer build's word is not this build's to trust.
pub(crate) fn logged_word(word: &str) -> String {
    word.chars().take(LOGGED_WORD_CHARS).collect()
}

impl Unread {
    fn count(&mut self, word: &str) {
        *self.0.entry(logged_word(word)).or_default() += 1;
    }

    /// One line per kind word, with its count: never a part, nor why it did
    /// not read.
    fn log(&self) {
        for (word, count) in &self.0 {
            tracing::warn!(
                kind = %word,
                count,
                "stored parts that do not read were served as their lines"
            );
        }
    }
}

/// `rows` as messages, each part in `form`; logs those given as their lines.
fn messages_from_rows(rows: &[SqliteRow], form: Form) -> Result<Vec<ChatMessage>, StoreError> {
    let mut unread = Unread::default();
    let messages = rows
        .iter()
        .map(|row| message_from_row(row, form, &mut unread))
        .collect::<Result<Vec<_>, _>>()?;
    unread.log();
    Ok(messages)
}

/// `row` as a message, its part in `form`; logs it when it is given as its
/// line.
fn message_from(row: &SqliteRow, form: Form) -> Result<ChatMessage, StoreError> {
    let mut unread = Unread::default();
    let message = message_from_row(row, form, &mut unread)?;
    unread.log();
    Ok(message)
}

/// `r` as a message, its part in `form`; a part that does not read leaves
/// the row its plain line alone, and is counted in `unread`.
fn message_from_row(
    r: &SqliteRow,
    form: Form,
    unread: &mut Unread,
) -> Result<ChatMessage, StoreError> {
    let word: Option<String> = r.try_get("kind")?;
    let stored: Option<String> = r.try_get("part")?;
    let (kind, part) = match word.as_deref() {
        // A row stored before parts.
        None => (None, None),
        Some(word) => shown_part(word, stored.as_deref(), form).unwrap_or_else(|| {
            unread.count(word);
            (None, None)
        }),
    };
    Ok(ChatMessage {
        id: parse_id(r.try_get("id")?)?,
        agent_id: parse_id(r.try_get("agent_id")?)?,
        seq: u64::try_from(r.try_get::<i64, _>("seq")?).map_err(corrupt)?,
        role: enum_from_str(r.try_get("role")?)?,
        text: r.try_get("text")?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        // A word this build does not know (a newer build's) reads as none.
        mode: r
            .try_get::<Option<&str>, _>("mode")?
            .and_then(TurnMode::from_word),
        kind,
        part,
        open: r.try_get::<i64, _>("open")? != 0,
        rev: u64::try_from(r.try_get::<i64, _>("rev")?).map_err(corrupt)?,
        updated_at: opt_ts(r, "updated_at")?,
        from_cli: r.try_get::<i64, _>("from_cli")? != 0,
    })
}

/// The kind and part a read gives of a row whose kind word is `word`, its
/// part in `form`; `None` when they do not read: a word this build does not
/// know, or a part that does not decode as its kind. A text has no part.
fn shown_part(
    word: &str,
    stored: Option<&str>,
    form: Form,
) -> Option<(Option<PartKind>, Option<Value>)> {
    let kind = kind_of(word)?;
    if kind == PartKind::Text {
        return Some((Some(kind), None));
    }
    let stored = stored?;
    let value: Value = serde_json::from_str(stored).ok()?;
    let shown = match form {
        Form::Folded if stored.len() > FOLDED_MAX => {
            fold(&Part::from_value(kind, value).ok()?).ok()?
        }
        Form::Whole | Form::Folded => Part::from_value(kind, value.clone()).ok().map(|_| value)?,
    };
    Some((Some(kind), Some(shown)))
}

/// The part stored as `stored` in a row of kind `word`, when it decodes.
fn decoded(word: Option<&str>, stored: Option<&str>) -> Option<Part> {
    let kind = kind_of(word?)?;
    Part::from_value(kind, serde_json::from_str(stored?).ok()?).ok()
}

/// The kind whose word is `word`, when this build knows it.
fn kind_of(word: &str) -> Option<PartKind> {
    PartKind::ALL.into_iter().find(|kind| kind.as_str() == word)
}

/// The store's chat messages.
#[async_trait]
pub trait MessageRows {
    /// Appends a message, assigning the next per-agent `seq` (starting at 1)
    /// inside a `BEGIN IMMEDIATE` transaction so concurrent writers serialize.
    /// A user's or an assistant's is a `text` row; a tool's line has no kind.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn append_message(
        &self,
        agent_id: AgentId,
        role: Role,
        text: &str,
    ) -> Result<ChatMessage, StoreError>;

    /// As `append_message`, with the person's mode; `append_message` is this
    /// with `None`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn append_message_as(
        &self,
        agent_id: AgentId,
        role: Role,
        text: &str,
        mode: Option<TurnMode>,
    ) -> Result<ChatMessage, StoreError>;

    /// Stores `new` under its id at the agent's next `seq`, inside
    /// `BEGIN IMMEDIATE`, as [`Store::append_message`] does. The row returned
    /// carries the folded part.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] (a taken id included) or
    /// [`StoreError::Corrupt`] on failure.
    async fn insert_message(
        &self,
        agent_id: AgentId,
        new: NewMessage,
    ) -> Result<ChatMessage, StoreError>;

    /// Changes a row's part in one statement: `text`, `part`, `open`,
    /// `rev = rev + 1`, `updated_at = now`. `seq` never changes. The row
    /// returned carries the folded part; `None` when the agent has no such
    /// row.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn update_part(
        &self,
        agent_id: AgentId,
        id: MessageId,
        text: &str,
        part: &str,
        open: bool,
    ) -> Result<Option<ChatMessage>, StoreError>;

    /// Closes an open row by SQL alone: `open = 0`, `rev = rev + 1`,
    /// `updated_at = now`; `text` and `part` as stored. For a row whose part
    /// does not decode. `None` when the agent has no such row open: a row
    /// closed already is left as it is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn close_row(
        &self,
        agent_id: AgentId,
        id: MessageId,
    ) -> Result<Option<ChatMessage>, StoreError>;

    /// One row with its whole part; `None` when the agent has no row of
    /// that `seq`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn get_message(
        &self,
        agent_id: AgentId,
        seq: u64,
    ) -> Result<Option<ChatMessage>, StoreError>;

    /// The message `id`, of any agent (the id is the table's one key: its
    /// `agent_id` says whose), with its part folded; `None` when there is none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn message_by_id(&self, id: MessageId) -> Result<Option<ChatMessage>, StoreError>;

    /// The newest assistant text row after the agent's newest user row, with
    /// its part folded; `None` when there is none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn last_reply(&self, agent_id: AgentId) -> Result<Option<ChatMessage>, StoreError>;

    /// Whether a row that ends the turn of the user message `message` (an
    /// assistant row: its reply, or its failure line) follows it, by `seq`,
    /// before the agent's next user row; `false` for a message the agent
    /// does not have.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn turn_end_after(
        &self,
        agent_id: AgentId,
        message: MessageId,
    ) -> Result<bool, StoreError>;

    /// As `append_message_as`, the row stored under `id`, which its caller
    /// chose.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] (a taken id included) or
    /// [`StoreError::Corrupt`] on failure.
    async fn append_message_with_id(
        &self,
        agent_id: AgentId,
        id: MessageId,
        role: Role,
        text: &str,
        mode: Option<TurnMode>,
    ) -> Result<ChatMessage, StoreError>;

    /// The agent's rows with `open = 1`, in `seq` order, each part decoded
    /// on its own, so one that does not decode never fails the rest.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn open_part_rows(&self, agent_id: AgentId) -> Result<Vec<OpenPart>, StoreError>;

    /// Every agent with a row where `open = 1`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn agents_with_open_parts(&self) -> Result<Vec<AgentId>, StoreError>;

    /// The agent's newest `todo` row whose part's `_meta.sessionId` is
    /// `session_id`, whole. A row whose part is not JSON is passed over.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn newest_todo(
        &self,
        agent_id: AgentId,
        session_id: &str,
    ) -> Result<Option<ChatMessage>, StoreError>;

    /// The agent's messages after `after_seq`, at most `limit`, each part
    /// folded.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn list_messages(
        &self,
        agent_id: AgentId,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<ChatMessage>, StoreError>;

    /// Reads messages for `agent_id` in `[from_seq..=to_seq]` (inclusive),
    /// optionally filtered to `roles` and capped by `limit`, ordered by `seq`,
    /// each part folded.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn list_messages_range(
        &self,
        agent_id: AgentId,
        from_seq: Option<u64>,
        to_seq: Option<u64>,
        roles: Option<&[Role]>,
        limit: Option<u32>,
    ) -> Result<Vec<ChatMessage>, StoreError>;
}

#[async_trait]
impl MessageRows for Store {
    async fn append_message(
        &self,
        agent_id: AgentId,
        role: Role,
        text: &str,
    ) -> Result<ChatMessage, StoreError> {
        self.append_message_as(agent_id, role, text, None).await
    }

    async fn append_message_as(
        &self,
        agent_id: AgentId,
        role: Role,
        text: &str,
        mode: Option<TurnMode>,
    ) -> Result<ChatMessage, StoreError> {
        let kind = match role {
            Role::User | Role::Assistant => Some(PartKind::Text),
            Role::Tool => None,
        };
        let row = RowToStore {
            id: MessageId::new(),
            role,
            text,
            kind,
            part: None,
            open: false,
            mode,
            from_cli: false,
        };
        insert_row(self, agent_id, row).await
    }

    async fn insert_message(
        &self,
        agent_id: AgentId,
        new: NewMessage,
    ) -> Result<ChatMessage, StoreError> {
        let row = RowToStore {
            id: new.id,
            role: new.role,
            text: &new.text,
            kind: Some(new.kind),
            part: new.part.as_deref(),
            open: new.open,
            mode: None,
            from_cli: new.from_cli,
        };
        insert_row(self, agent_id, row).await
    }

    async fn update_part(
        &self,
        agent_id: AgentId,
        id: MessageId,
        text: &str,
        part: &str,
        open: bool,
    ) -> Result<Option<ChatMessage>, StoreError> {
        let row = sqlx::query(concat!(
            "UPDATE messages SET text = ?, part = ?, open = ?, rev = rev + 1, updated_at = ? \
             WHERE agent_id = ? AND id = ? RETURNING ",
            columns!()
        ))
        .bind(text)
        .bind(part)
        .bind(open)
        .bind(ts(Utc::now()))
        .bind(agent_id.to_string())
        .bind(id.to_string())
        .fetch_optional(self.writer())
        .await?;
        row.as_ref()
            .map(|row| message_from(row, Form::Folded))
            .transpose()
    }

    async fn close_row(
        &self,
        agent_id: AgentId,
        id: MessageId,
    ) -> Result<Option<ChatMessage>, StoreError> {
        let row = sqlx::query(concat!(
            "UPDATE messages SET open = 0, rev = rev + 1, updated_at = ? \
             WHERE agent_id = ? AND id = ? AND open = 1 RETURNING ",
            columns!()
        ))
        .bind(ts(Utc::now()))
        .bind(agent_id.to_string())
        .bind(id.to_string())
        .fetch_optional(self.writer())
        .await?;
        row.as_ref()
            .map(|row| message_from(row, Form::Folded))
            .transpose()
    }

    async fn get_message(
        &self,
        agent_id: AgentId,
        seq: u64,
    ) -> Result<Option<ChatMessage>, StoreError> {
        // No stored seq is above `i64::MAX`.
        let Ok(seq) = i64::try_from(seq) else {
            return Ok(None);
        };
        let row = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM messages WHERE agent_id = ? AND seq = ?"
        ))
        .bind(agent_id.to_string())
        .bind(seq)
        .fetch_optional(self.reader())
        .await?;
        row.as_ref()
            .map(|row| message_from(row, Form::Whole))
            .transpose()
    }

    async fn message_by_id(&self, id: MessageId) -> Result<Option<ChatMessage>, StoreError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM messages WHERE id = ?"
        ))
        .bind(id.to_string())
        .fetch_optional(self.reader())
        .await?;
        row.as_ref()
            .map(|row| message_from(row, Form::Folded))
            .transpose()
    }

    async fn last_reply(&self, agent_id: AgentId) -> Result<Option<ChatMessage>, StoreError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM messages WHERE agent_id = ?1 AND role = 'assistant' \
             AND (kind = 'text' OR kind IS NULL) \
             AND seq > COALESCE((SELECT MAX(seq) FROM messages \
                 WHERE agent_id = ?1 AND role = 'user'), 0) \
             ORDER BY seq DESC LIMIT 1"
        ))
        .bind(agent_id.to_string())
        .fetch_optional(self.reader())
        .await?;
        row.as_ref()
            .map(|row| message_from(row, Form::Folded))
            .transpose()
    }

    async fn turn_end_after(
        &self,
        agent_id: AgentId,
        message: MessageId,
    ) -> Result<bool, StoreError> {
        let ends: i64 = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM messages AS e, messages AS m \
             WHERE m.id = ?2 AND m.agent_id = ?1 AND e.agent_id = ?1 \
             AND e.role = 'assistant' AND e.seq > m.seq \
             AND e.seq < COALESCE((SELECT MIN(n.seq) FROM messages AS n \
                 WHERE n.agent_id = ?1 AND n.role = 'user' AND n.seq > m.seq), \
                 9223372036854775807))",
        )
        .bind(agent_id.to_string())
        .bind(message.to_string())
        .fetch_one(self.reader())
        .await?;
        Ok(ends != 0)
    }

    async fn append_message_with_id(
        &self,
        agent_id: AgentId,
        id: MessageId,
        role: Role,
        text: &str,
        mode: Option<TurnMode>,
    ) -> Result<ChatMessage, StoreError> {
        let kind = match role {
            Role::User | Role::Assistant => Some(PartKind::Text),
            Role::Tool => None,
        };
        let row = RowToStore {
            id,
            role,
            text,
            kind,
            part: None,
            open: false,
            mode,
            from_cli: false,
        };
        insert_row(self, agent_id, row).await
    }

    async fn open_part_rows(&self, agent_id: AgentId) -> Result<Vec<OpenPart>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, kind, part FROM messages WHERE agent_id = ? AND open = 1 ORDER BY seq",
        )
        .bind(agent_id.to_string())
        .fetch_all(self.reader())
        .await?;
        rows.iter()
            .map(|r| {
                let kind: Option<String> = r.try_get("kind")?;
                let part: Option<String> = r.try_get("part")?;
                Ok(OpenPart {
                    id: parse_id(r.try_get("id")?)?,
                    part: decoded(kind.as_deref(), part.as_deref()),
                    kind: kind.unwrap_or_default(),
                })
            })
            .collect()
    }

    async fn agents_with_open_parts(&self) -> Result<Vec<AgentId>, StoreError> {
        let agents: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT agent_id FROM messages WHERE open = 1")
                .fetch_all(self.reader())
                .await?;
        agents.iter().map(|agent| parse_id(agent)).collect()
    }

    async fn newest_todo(
        &self,
        agent_id: AgentId,
        session_id: &str,
    ) -> Result<Option<ChatMessage>, StoreError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM messages WHERE agent_id = ? AND kind = 'todo' \
             AND CASE WHEN json_valid(part) THEN json_extract(part, '$._meta.sessionId') END = ? \
             ORDER BY seq DESC LIMIT 1"
        ))
        .bind(agent_id.to_string())
        .bind(session_id)
        .fetch_optional(self.reader())
        .await?;
        row.as_ref()
            .map(|row| message_from(row, Form::Whole))
            .transpose()
    }

    async fn list_messages(
        &self,
        agent_id: AgentId,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<ChatMessage>, StoreError> {
        // The number is the client's. No stored seq is above `i64::MAX`, so
        // nothing follows a larger one.
        let after = i64::try_from(after_seq).unwrap_or(i64::MAX);
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM messages WHERE agent_id = ? AND seq > ? ORDER BY seq LIMIT ?"
        ))
        .bind(agent_id.to_string())
        .bind(after)
        .bind(i64::from(limit))
        .fetch_all(self.reader())
        .await?;
        messages_from_rows(&rows, Form::Folded)
    }

    async fn list_messages_range(
        &self,
        agent_id: AgentId,
        from_seq: Option<u64>,
        to_seq: Option<u64>,
        roles: Option<&[Role]>,
        limit: Option<u32>,
    ) -> Result<Vec<ChatMessage>, StoreError> {
        if let (Some(f), Some(t)) = (from_seq, to_seq) {
            if f > t {
                return Ok(Vec::new());
            }
        }
        if roles.is_some_and(<[Role]>::is_empty) || limit == Some(0) {
            return Ok(Vec::new());
        }
        let from_bound = match from_seq {
            Some(f) => match i64::try_from(f) {
                Ok(v) => Some(v),
                Err(_) => return Ok(Vec::new()),
            },
            None => None,
        };
        let to_bound = to_seq.map(|t| i64::try_from(t).unwrap_or(i64::MAX));

        let mut sql = QueryBuilder::<Sqlite>::new(concat!(
            "SELECT ",
            columns!(),
            " FROM messages WHERE agent_id = "
        ));
        sql.push_bind(agent_id.to_string());
        if let Some(f) = from_bound {
            sql.push(" AND seq >= ").push_bind(f);
        }
        if let Some(t) = to_bound {
            sql.push(" AND seq <= ").push_bind(t);
        }
        if let Some(roles) = roles {
            sql.push(" AND role IN (");
            let mut list = sql.separated(", ");
            for role in roles {
                list.push_bind(enum_to_str(role)?);
            }
            list.push_unseparated(")");
        }
        sql.push(" ORDER BY seq");
        if let Some(limit) = limit {
            sql.push(" LIMIT ").push_bind(i64::from(limit));
        }
        let rows = sql
            .build()
            .persistent(false)
            .fetch_all(self.reader())
            .await?;
        messages_from_rows(&rows, Form::Folded)
    }
}

async fn insert_row(
    store: &Store,
    agent_id: AgentId,
    row: RowToStore<'_>,
) -> Result<ChatMessage, StoreError> {
    let mut tx = store.begin_write().await?;
    let stored = insert_row_in(&mut tx, agent_id, &row, false)
        .await?
        .ok_or_else(|| corrupt("a message insert answered no row"))?;
    tx.commit().await?;
    message_from(&stored, Form::Folded)
}

/// Inserts `row` as agent `agent_id`'s next message on `conn`, which is in a transaction.
/// With `skip_taken`, a row whose id is stored already is skipped and answers `None`;
/// without it, it is refused.
async fn insert_row_in(
    conn: &mut sqlx::SqliteConnection,
    agent_id: AgentId,
    row: &RowToStore<'_>,
    skip_taken: bool,
) -> Result<Option<SqliteRow>, StoreError> {
    let seq: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE agent_id = ?")
            .bind(agent_id.to_string())
            .fetch_one(&mut *conn)
            .await?;
    let sql = if skip_taken {
        concat!(
            "INSERT INTO messages \
             (id, agent_id, seq, role, text, created_at, mode, kind, part, open, from_cli) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(id) DO NOTHING RETURNING ",
            columns!()
        )
    } else {
        concat!(
            "INSERT INTO messages \
             (id, agent_id, seq, role, text, created_at, mode, kind, part, open, from_cli) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING ",
            columns!()
        )
    };
    Ok(sqlx::query(sql)
        .bind(row.id.to_string())
        .bind(agent_id.to_string())
        .bind(seq)
        .bind(enum_to_str(&row.role)?)
        .bind(row.text)
        .bind(ts(Utc::now()))
        .bind(row.mode.map(TurnMode::word))
        .bind(row.kind.map(PartKind::as_str))
        .bind(row.part)
        .bind(row.open)
        .bind(row.from_cli)
        .fetch_optional(&mut *conn)
        .await?)
}

/// Stores `new` as agent `agent_id`'s next message on `conn`, which is in a transaction;
/// `None` when its id is stored already, which is skipped.
pub(crate) async fn insert_new_in(
    conn: &mut sqlx::SqliteConnection,
    agent_id: AgentId,
    new: &NewMessage,
) -> Result<Option<ChatMessage>, StoreError> {
    // A tool row of kind text is a bare tool line, which is stored with no kind.
    let line = new.role == Role::Tool && new.kind == PartKind::Text;
    let row = RowToStore {
        id: new.id,
        role: new.role,
        text: &new.text,
        kind: (!line).then_some(new.kind),
        part: new.part.as_deref(),
        open: new.open,
        mode: None,
        from_cli: new.from_cli,
    };
    let stored = insert_row_in(conn, agent_id, &row, true).await?;
    stored
        .as_ref()
        .map(|r| message_from(r, Form::Folded))
        .transpose()
}

/// For a test of a close that fails: the database turns every change of
/// the message `id` down, as it would with a full disk.
#[cfg(test)]
pub(crate) async fn refuse_updates_of(store: &Store, id: MessageId) {
    // `id` is a message id the test made, never outside input.
    let sql = sqlx::AssertSqlSafe(format!(
        "CREATE TRIGGER refuse_message_updates BEFORE UPDATE ON messages WHEN OLD.id = '{id}' \
         BEGIN SELECT RAISE(ABORT, 'refused for a test'); END"
    ));
    sqlx::query(sql).execute(store.writer()).await.unwrap();
}

/// The part the message `id` holds, as stored.
#[cfg(test)]
pub(crate) async fn stored_part_of(store: &Store, id: MessageId) -> Option<String> {
    sqlx::query_scalar("SELECT part FROM messages WHERE id = ?")
        .bind(id.to_string())
        .fetch_one(store.reader())
        .await
        .unwrap()
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::agent::Role;
    use helmsmith_protocol::parts::{
        EntryMeta, EntryStatus, Part, PartKind, PlanEntry, Priority, TodoCounts, TodoList,
        TodoMeta, ToolKind, ToolStatus,
    };
    use serde_json::{json, Value};

    use super::super::agents::seeded;
    use super::*;
    use crate::parts::fixtures::{call, link, text_item};
    use helmsmith_kernel::store::fixtures::repo;
    use helmsmith_kernel::test_log::Log;

    async fn store_with_agents(names: &[&str]) -> (Store, Vec<AgentId>) {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, names).await;
        (store, agents.iter().map(|a| a.id).collect())
    }

    /// A running Bash call whose whole JSON is `size` bytes.
    fn running_call_json(size: usize) -> String {
        let mut call = call("Bash", ToolKind::Execute);
        call.title = "cargo test".into();
        call.status = ToolStatus::InProgress;
        call.content = vec![text_item("")];
        let empty = serde_json::to_string(&call).unwrap().len();
        call.content = vec![text_item(&"o".repeat(size - empty))];
        serde_json::to_string(&call).unwrap()
    }

    /// A to-do list of session `session`: `done` entries completed of `all`.
    fn todo_json(session: &str, done: usize, all: usize) -> String {
        todo_json_saying(session, done, all, "Write the test")
    }

    /// As [`todo_json`], each entry saying `content`.
    fn todo_json_saying(session: &str, done: usize, all: usize, content: &str) -> String {
        let entry = |status| PlanEntry {
            content: content.into(),
            priority: Priority::Medium,
            status,
            meta: EntryMeta {
                active_form: None,
                task_id: None,
            },
        };
        let mut entries = vec![entry(EntryStatus::Completed); done];
        entries.resize(all, entry(EntryStatus::Pending));
        let mut list = TodoList {
            entries,
            meta: TodoMeta {
                session_id: Some(session.into()),
                counts: TodoCounts {
                    done: 0,
                    in_progress: 0,
                    all: 0,
                },
                more: false,
            },
        };
        list.meta.counts = list.counts();
        serde_json::to_string(&list).unwrap()
    }

    fn part_row(kind: PartKind, text: &str, part: String, open: bool) -> NewMessage {
        NewMessage {
            id: MessageId::new(),
            role: Role::Tool,
            text: text.into(),
            kind,
            part: Some(part),
            open,
            from_cli: false,
        }
    }

    fn call_row(status: ToolStatus) -> NewMessage {
        let mut call = call("Bash", ToolKind::Execute);
        call.status = status;
        let part = serde_json::to_string(&call).unwrap();
        part_row(PartKind::ToolCall, "Bash: ls", part, status.is_running())
    }

    fn todo_row(session: &str) -> NewMessage {
        part_row(
            PartKind::Todo,
            "To-do: 0 of 2 done",
            todo_json(session, 0, 2),
            true,
        )
    }

    /// A tool row as a newer build could write it.
    async fn insert_raw(
        store: &Store,
        agent: AgentId,
        seq: i64,
        kind: &str,
        part: &str,
        open: bool,
        text: &str,
    ) {
        sqlx::query(
            "INSERT INTO messages (id, agent_id, seq, role, text, created_at, kind, part, open) \
             VALUES (?, ?, ?, 'tool', ?, ?, ?, ?, ?)",
        )
        .bind(MessageId::new().to_string())
        .bind(agent.to_string())
        .bind(seq)
        .bind(text)
        .bind(ts(Utc::now()))
        .bind(kind)
        .bind(part)
        .bind(open)
        .execute(store.writer())
        .await
        .unwrap();
    }

    /// The part a row holds, as stored.
    async fn raw_part(store: &Store, seq: i64) -> String {
        sqlx::query_scalar("SELECT part FROM messages WHERE seq = ?")
            .bind(seq)
            .fetch_one(store.reader())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_part_row_is_stored_under_its_id_and_read_whole_and_folded() {
        let (store, agents) = store_with_agents(&["Earth"]).await;
        let agent = agents[0];
        store
            .append_message(agent, Role::User, "run the tests")
            .await
            .unwrap();
        // a tool call whose whole JSON is 40,000 bytes
        let whole = running_call_json(40_000);
        assert_eq!(whole.len(), 40_000);
        let id = MessageId::new();
        let row = store
            .insert_message(
                agent,
                NewMessage {
                    id,
                    role: Role::Tool,
                    text: "Bash: cargo test".into(),
                    kind: PartKind::ToolCall,
                    part: Some(whole.clone()),
                    open: true,
                    from_cli: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            (row.id, row.seq, row.rev, row.open, row.kind),
            (id, 2, 0, true, Some(PartKind::ToolCall))
        );
        assert_eq!(row.part.as_ref().unwrap()["_meta"]["more"], json!(true));
        let listed = store.list_messages(agent, 0, 100).await.unwrap();
        assert_eq!(listed[1].part, row.part, "a list carries the folded form");
        let read = store.get_message(agent, 2).await.unwrap().unwrap();
        assert_eq!(
            read.part.unwrap(),
            serde_json::from_str::<Value>(&whole).unwrap(),
            "the route's read is whole"
        );
    }

    #[tokio::test]
    async fn a_taken_id_is_refused() {
        let (store, agents) = store_with_agents(&["Earth"]).await;
        let agent = agents[0];
        let first = call_row(ToolStatus::Completed);
        let id = first.id;
        store.insert_message(agent, first).await.unwrap();
        let mut again = call_row(ToolStatus::InProgress);
        again.id = id;
        let refused = store.insert_message(agent, again).await;
        assert!(matches!(refused, Err(StoreError::Sqlx(_))), "{refused:?}");
        let listed = store.list_messages(agent, 0, 10).await.unwrap();
        assert_eq!(
            listed.iter().map(|m| (m.seq, m.open)).collect::<Vec<_>>(),
            [(1, false)],
            "nothing more is stored"
        );
    }

    #[tokio::test]
    async fn a_change_raises_rev_by_one_and_keeps_its_seq() {
        let (store, agents) = store_with_agents(&["Earth", "Mars"]).await;
        let (agent, other_agent) = (agents[0], agents[1]);
        store
            .append_message(agent, Role::User, "plan it")
            .await
            .unwrap();
        let new = todo_row("s1");
        let id = new.id;
        let row = store.insert_message(agent, new).await.unwrap();
        assert_eq!((row.rev, row.updated_at), (0, None));
        let first = store
            .update_part(
                agent,
                id,
                "To-do: 1 of 2 done",
                &todo_json("s1", 1, 2),
                true,
            )
            .await
            .unwrap()
            .unwrap();
        let second = store
            .update_part(
                agent,
                id,
                "To-do: 2 of 2 done",
                &todo_json("s1", 2, 2),
                false,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!((first.rev, second.rev), (1, 2));
        assert_eq!((first.seq, second.seq), (row.seq, row.seq));
        assert_eq!(
            (second.text.as_str(), second.open),
            ("To-do: 2 of 2 done", false)
        );
        assert_eq!(second.part.unwrap()["_meta"]["counts"]["done"], json!(2));
        assert!(second.updated_at.is_some());
        assert_eq!(
            store
                .update_part(agent, MessageId::new(), "x", "{}", false)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            store
                .update_part(other_agent, id, "x", "{}", false)
                .await
                .unwrap(),
            None
        );
        let kept = store.get_message(agent, row.seq).await.unwrap().unwrap();
        assert_eq!((kept.rev, kept.text.as_str()), (2, "To-do: 2 of 2 done"));
    }

    #[tokio::test]
    async fn text_rows_are_text_and_legacy_tool_rows_have_no_kind() {
        let (store, agents) = store_with_agents(&["Earth"]).await;
        let agent = agents[0];
        let user = store.append_message(agent, Role::User, "hi").await.unwrap();
        let tool = store
            .append_message(agent, Role::Tool, "Bash: ls")
            .await
            .unwrap();
        assert_eq!((user.kind, tool.kind), (Some(PartKind::Text), None));
        let listed = store.list_messages(agent, 0, 10).await.unwrap();
        assert_eq!(
            listed.iter().map(|m| m.kind).collect::<Vec<_>>(),
            [Some(PartKind::Text), None]
        );
    }

    #[tokio::test]
    async fn open_rows_are_read_by_agent_in_seq_order() {
        // agent A: open tool call (seq 1), closed tool call (2), open to-do (3); agent B: open artifact
        let (store, agents) = store_with_agents(&["Earth", "Mars"]).await;
        let (a, b) = (agents[0], agents[1]);
        let mut rows = Vec::new();
        for new in [
            call_row(ToolStatus::InProgress),
            call_row(ToolStatus::Completed),
            todo_row("s1"),
        ] {
            rows.push(store.insert_message(a, new).await.unwrap());
        }
        let artifact = serde_json::to_string(&link()).unwrap();
        let new = part_row(PartKind::Artifact, "Artifact: report.md", artifact, true);
        store.insert_message(b, new).await.unwrap();
        let open = store.open_part_rows(a).await.unwrap();
        let seqs: Vec<Option<u64>> = open
            .iter()
            .map(|o| rows.iter().find(|r| r.id == o.id).map(|r| r.seq))
            .collect();
        assert_eq!(seqs, [Some(1), Some(3)]);
        assert_eq!(
            open.iter()
                .map(|o| (o.kind.as_str(), o.part.as_ref().map(Part::kind)))
                .collect::<Vec<_>>(),
            [
                ("tool_call", Some(PartKind::ToolCall)),
                ("todo", Some(PartKind::Todo))
            ]
        );
        let mut agents = store.agents_with_open_parts().await.unwrap();
        agents.sort();
        let mut both = vec![a, b];
        both.sort();
        assert_eq!(agents, both);
    }

    #[tokio::test]
    async fn the_newest_to_do_of_a_session_is_read() {
        // to-do rows: session s1 (seq 2), s2 (seq 4), s1 again (seq 6), the last of 60 entries
        // of 100 characters, so only a whole read gives it all
        let (store, agents) = store_with_agents(&["Earth"]).await;
        let agent = agents[0];
        let large = todo_json_saying("s1", 0, 60, &"e".repeat(100));
        assert!(large.len() > FOLDED_MAX, "{} bytes", large.len());
        let rows = [
            todo_row("s1"),
            todo_row("s2"),
            part_row(PartKind::Todo, "To-do: 0 of 60 done", large.clone(), true),
        ];
        for row in rows {
            store
                .append_message(agent, Role::User, "go on")
                .await
                .unwrap();
            store.insert_message(agent, row).await.unwrap();
        }
        let newest = store.newest_todo(agent, "s1").await.unwrap().unwrap();
        assert_eq!(newest.seq, 6);
        assert_eq!(
            newest.part.unwrap(),
            serde_json::from_str::<Value>(&large).unwrap(),
            "whole"
        );
        assert_eq!(
            store.newest_todo(agent, "s2").await.unwrap().unwrap().seq,
            4
        );
        assert_eq!(store.newest_todo(agent, "s3").await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_newest_to_do_that_is_not_json_is_passed_over() {
        // a good to-do of session s1 (seq 2), then a newer to-do row whose part is not JSON (seq 3)
        let (store, agents) = store_with_agents(&["Earth"]).await;
        let agent = agents[0];
        store
            .append_message(agent, Role::User, "go on")
            .await
            .unwrap();
        store.insert_message(agent, todo_row("s1")).await.unwrap();
        insert_raw(&store, agent, 3, "todo", "not json", true, "To-do").await;
        let newest = store
            .newest_todo(agent, "s1")
            .await
            .map(|row| row.map(|row| row.seq));
        assert!(
            matches!(newest, Ok(Some(2))),
            "the next good row is read: {newest:?}"
        );
    }

    #[tokio::test]
    async fn a_part_that_does_not_read_is_served_as_its_line_and_kept() {
        let (log, _capturing) = Log::capture();
        let (store, agents) = store_with_agents(&["Earth"]).await;
        let agent = agents[0];
        store.append_message(agent, Role::User, "hi").await.unwrap();
        // written as a newer build could: a tool call whose part this build does not read (open),
        // a kind this build lacks, and a good tool call
        let unread = r#"{"title":"s3cr3t-text"}"#;
        insert_raw(&store, agent, 2, "tool_call", unread, true, "Bash: ls").await;
        let widget = r#"{"title":"s3cr3t-widget"}"#;
        insert_raw(&store, agent, 3, "widget", widget, false, "A widget").await;
        let good = Part::ToolCall(call("Bash", ToolKind::Execute))
            .to_value()
            .unwrap();
        insert_raw(
            &store,
            agent,
            4,
            "tool_call",
            &good.to_string(),
            false,
            "Bash: ls",
        )
        .await;
        let listed = store.list_messages(agent, 0, 10).await.unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|m| (m.seq, m.kind, m.part.is_some()))
                .collect::<Vec<_>>(),
            [
                (1, Some(PartKind::Text), false),
                (2, None, false),
                (3, None, false),
                (4, Some(PartKind::ToolCall), true)
            ]
        );
        assert_eq!(listed[1].text, "Bash: ls", "its plain line");
        assert_eq!(
            store.get_message(agent, 2).await.unwrap().unwrap().part,
            None
        );
        let open = store.open_part_rows(agent).await.unwrap();
        assert_eq!(
            open.iter()
                .map(|o| (o.kind.as_str(), o.part.is_some()))
                .collect::<Vec<_>>(),
            [("tool_call", false)]
        );
        let closed = store.close_row(agent, open[0].id).await.unwrap().unwrap();
        assert_eq!((closed.open, closed.rev), (false, 1));
        assert!(closed.updated_at.is_some());
        assert_eq!(raw_part(&store, 2).await, unread, "never written over");
        assert!(log.lines("s3cr3t").is_empty());
        assert!(!log.lines("kind=tool_call count=1").is_empty());
        assert!(!log.lines("kind=widget count=1").is_empty());
    }

    #[tokio::test]
    async fn closing_a_closed_row_changes_nothing() {
        let (store, agents) = store_with_agents(&["Earth"]).await;
        let agent = agents[0];
        let running = call_row(ToolStatus::InProgress);
        let running_id = running.id;
        store.insert_message(agent, running).await.unwrap();
        let done = call_row(ToolStatus::Completed);
        let done_id = done.id;
        store.insert_message(agent, done).await.unwrap();
        let closed = store.close_row(agent, running_id).await.unwrap().unwrap();
        assert_eq!((closed.open, closed.rev), (false, 1));
        assert_eq!(
            store.close_row(agent, running_id).await.unwrap(),
            None,
            "closed already"
        );
        assert_eq!(
            store.close_row(agent, done_id).await.unwrap(),
            None,
            "never open"
        );
        let listed = store.list_messages(agent, 0, 10).await.unwrap();
        assert_eq!(
            listed.iter().map(|m| (m.open, m.rev)).collect::<Vec<_>>(),
            [(false, 1), (false, 0)]
        );
    }

    #[tokio::test]
    async fn messages_after_a_seq_no_message_can_have_are_none() {
        // A seq is kept as an i64; a client may ask for what follows a
        // larger one. That is an empty page, not a corrupt store.
        let store = Store::open_in_memory().await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0);
        store.append_message(a.id, Role::User, "one").await.unwrap();
        let largest = i64::MAX.unsigned_abs();
        for after in [largest, largest + 1, u64::MAX] {
            let page = store.list_messages(a.id, after, 10).await.unwrap();
            assert!(page.is_empty(), "after {after}: {page:?}");
        }
    }

    #[tokio::test]
    async fn message_seq_is_monotonic_per_agent() {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, &["Earth", "Mars"]).await;
        let (a, b) = (agents[0].id, agents[1].id);
        let mut seqs = (Vec::new(), Vec::new());
        for i in 0..3 {
            seqs.0.push(
                store
                    .append_message(a, Role::User, &format!("a{i}"))
                    .await
                    .unwrap()
                    .seq,
            );
            seqs.1.push(
                store
                    .append_message(b, Role::Assistant, &format!("b{i}"))
                    .await
                    .unwrap()
                    .seq,
            );
        }
        assert_eq!(seqs.0, vec![1, 2, 3]);
        assert_eq!(seqs.1, vec![1, 2, 3]);

        let after = store.list_messages(a, 1, 10).await.unwrap();
        assert_eq!(after.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(after[0].text, "a1");
        assert_eq!(after[0].role, Role::User);
        let limited = store.list_messages(b, 0, 2).await.unwrap();
        assert_eq!(limited.len(), 2);
        assert!(limited.iter().all(|m| m.agent_id == b));
    }

    #[tokio::test]
    async fn concurrent_appends_get_unique_seqs() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("sa.db")).await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0).id;
        let handles: Vec<_> = (0..20)
            .map(|i| {
                let s = store.clone();
                tokio::spawn(async move { s.append_message(a, Role::User, &format!("m{i}")).await })
            })
            .collect();
        let mut seqs = Vec::new();
        for h in handles {
            seqs.push(h.await.unwrap().unwrap().seq);
        }
        seqs.sort_unstable();
        assert_eq!(seqs, (1..=20).collect::<Vec<u64>>());
    }

    #[tokio::test]
    async fn list_messages_range_filters_seq_and_roles() {
        let store = Store::open_in_memory().await.unwrap();
        let _ = repo("/repos/unused");
        let a = seeded(&store, &["Earth"]).await.remove(0).id;
        store.append_message(a, Role::User, "u1").await.unwrap();
        store.append_message(a, Role::Tool, "t2").await.unwrap();
        store
            .append_message(a, Role::Assistant, "a3")
            .await
            .unwrap();
        store.append_message(a, Role::Tool, "t4").await.unwrap();
        store.append_message(a, Role::User, "u5").await.unwrap();

        let filtered = store
            .list_messages_range(
                a,
                Some(2),
                Some(5),
                Some(&[Role::User, Role::Assistant]),
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            filtered
                .iter()
                .map(|m| (m.seq, m.role, m.text.as_str()))
                .collect::<Vec<_>>(),
            vec![(3, Role::Assistant, "a3"), (5, Role::User, "u5")]
        );

        let limited = store
            .list_messages_range(a, None, None, Some(&[Role::User, Role::Assistant]), Some(2))
            .await
            .unwrap();
        assert_eq!(
            limited.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![1, 3]
        );

        assert!(store
            .list_messages_range(a, Some(4), Some(2), None, None)
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .list_messages_range(a, None, None, Some(&[]), None)
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .list_messages_range(a, Some(u64::MAX), None, None, None)
            .await
            .unwrap()
            .is_empty());
    }

    /// The agent's messages from `from` on, read one at a time by their seq.
    async fn one_by_one(
        store: &Store,
        a: AgentId,
        from: u64,
    ) -> Result<Vec<ChatMessage>, StoreError> {
        let mut messages = Vec::new();
        let mut seq = from;
        while let Some(message) = store.get_message(a, seq).await? {
            messages.push(message);
            seq += 1;
        }
        Ok(messages)
    }

    /// Each read of an agent's messages, with the first seq it gives: every
    /// message, the page after a seq, the range from `from` on, with and
    /// without a role filter, and each message from `from` on by its seq.
    async fn every_read(
        store: &Store,
        a: AgentId,
        from: u64,
    ) -> Vec<(&'static str, u64, Result<Vec<ChatMessage>, StoreError>)> {
        let by_role = [Role::User, Role::Assistant];
        vec![
            ("every message", 1, store.list_messages(a, 0, 10).await),
            (
                "one by one from a seq on",
                from,
                one_by_one(store, a, from).await,
            ),
            (
                "after a seq",
                from,
                store.list_messages(a, from - 1, 10).await,
            ),
            (
                "from a seq on",
                from,
                store
                    .list_messages_range(a, Some(from), None, None, None)
                    .await,
            ),
            (
                "from a seq on, by role",
                from,
                store
                    .list_messages_range(a, Some(from), None, Some(&by_role), None)
                    .await,
            ),
        ]
    }

    #[tokio::test]
    async fn a_message_keeps_its_mode() {
        let store = Store::open_in_memory().await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0).id;
        let earlier = store
            .append_message(a, Role::Assistant, "earlier")
            .await
            .unwrap();
        let sent = store
            .append_message_as(a, Role::User, "hi", Some(TurnMode::Plan))
            .await
            .unwrap();
        let reply = store
            .append_message(a, Role::Assistant, "hello")
            .await
            .unwrap();
        assert_eq!(sent.mode, Some(TurnMode::Plan));
        assert_eq!((earlier.mode, reply.mode), (None, None));

        let all = [earlier, sent, reply];
        for (read, first, page) in every_read(&store, a, 2).await {
            let page = page.unwrap_or_else(|e| panic!("{read}: {e}"));
            let want: Vec<_> = all.iter().filter(|m| m.seq >= first).cloned().collect();
            assert_eq!(page, want, "{read}");
        }
    }

    #[tokio::test]
    async fn a_mode_word_this_build_does_not_know_reads_as_none() {
        let store = Store::open_in_memory().await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0).id;
        let before = store
            .append_message_as(a, Role::User, "hi", Some(TurnMode::Plan))
            .await
            .unwrap();
        let newer = store
            .append_message_as(a, Role::User, "from a newer build", Some(TurnMode::Ask))
            .await
            .unwrap();
        let after = store
            .append_message_as(a, Role::User, "and again", Some(TurnMode::Agent))
            .await
            .unwrap();
        // A newer build's word, beside the words this build knows.
        sqlx::query("UPDATE messages SET mode = 'review' WHERE id = ?")
            .bind(newer.id.to_string())
            .execute(store.writer())
            .await
            .unwrap();

        let all = [
            before,
            ChatMessage {
                mode: None,
                ..newer
            },
            after,
        ];
        for (read, first, page) in every_read(&store, a, 2).await {
            let page = page.unwrap_or_else(|e| panic!("{read} failed: {e}"));
            let want: Vec<_> = all.iter().filter(|m| m.seq >= first).cloned().collect();
            assert_eq!(page, want, "{read}");
        }
    }
}
