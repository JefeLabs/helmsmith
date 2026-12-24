//! An agent's CLI mark: set while its CLI is open and until what CLI did is in the chat. It
//! holds the terminal, the session, how far the import has come, and the CLI's process, so a
//! restart can end the process and import the rest.

use std::fmt;
use std::path::PathBuf;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_contracts::agent::CliProgress;
use helmsmith_kernel::child_env::ProcessMark;
use helmsmith_kernel::store::{corrupt, parse_id, parse_ts, ts, Store, StoreError};
use helmsmith_limits_service::rows::limits::{insert_run_usage_in, RunUsageRow};
use helmsmith_protocol::agent::ChatMessage;
use helmsmith_protocol::ids::{AgentId, TerminalId};
use sqlx::Row;

use super::messages::{insert_new_in, NewMessage};

/// An open CLI of an agent, as the store keeps it.
#[derive(Clone, PartialEq, Eq)]
pub struct CliMark {
    pub terminal: TerminalId,
    /// The session CLI resumed.
    pub session: Option<String>,
    /// The last entry stored, with its session; `None` before the first.
    pub progress: Option<CliProgress>,
    pub opened_at: DateTime<Utc>,
    /// The folder CLI ran in.
    pub folder: PathBuf,
    /// Claude Code's configuration folder, where the session's log is.
    pub config_dir: Option<PathBuf>,
    /// CLI's process, which leads its group.
    pub process: Option<ProcessMark>,
}

impl fmt::Debug for CliMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliMark")
            .field("terminal", &self.terminal)
            .field("session", &self.session.is_some())
            .field("progress", &self.progress.is_some())
            .field("config_dir", &self.config_dir.is_some())
            .field("process", &self.process.is_some())
            .finish_non_exhaustive()
    }
}

/// What the end of a CLI stores with the clearing of its mark, in one transaction.
#[derive(Default)]
pub struct CliClear {
    /// The session the agent goes on from; `None` keeps the one it has.
    pub session: Option<String>,
    /// The CLI's usage, as one row.
    pub usage: Option<RunUsageRow>,
    /// A notice to store with it (skipped when its id is stored already).
    pub notice: Option<NewMessage>,
}

impl fmt::Debug for CliClear {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliClear")
            .field("session", &self.session.is_some())
            .field("usage", &self.usage.is_some())
            .field("notice", &self.notice.is_some())
            .finish()
    }
}

/// The store's CLI marks.
#[async_trait]
pub trait CliRows {
    /// Opens agent `id`'s mark.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when a mark is open already or there is no such agent;
    /// [`StoreError::Sqlx`] on a failed write.
    async fn set_cli_mark(&self, id: AgentId, mark: &CliMark) -> Result<(), StoreError>;

    /// Agent `id`'s open mark; `None` when it has none, or there is no such agent.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on a failed read.
    async fn cli_mark(&self, id: AgentId) -> Result<Option<CliMark>, StoreError>;

    /// Stores `rows` (each marked as from CLI) and, when given, moves the mark's progress to
    /// `progress`, in one transaction. A row whose id is stored already is skipped and not
    /// answered. Answers the rows stored.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when the agent has no open mark; [`StoreError::Sqlx`] on a
    /// failed write. Nothing is stored then.
    async fn import_cli_rows(
        &self,
        id: AgentId,
        rows: Vec<NewMessage>,
        progress: Option<&CliProgress>,
    ) -> Result<Vec<ChatMessage>, StoreError>;

    /// Clears agent `id`'s mark, in one transaction with what `end` holds: its notice, its
    /// usage and its session. Allowed on a closed agent. Answers the notice when it was
    /// stored now.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on a failed write; nothing is stored
    /// then, and the mark stays.
    async fn clear_cli_mark(
        &self,
        id: AgentId,
        end: CliClear,
    ) -> Result<Option<ChatMessage>, StoreError>;

    /// The agents with an open mark, oldest first.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on a failed read.
    async fn agents_with_cli_mark(&self) -> Result<Vec<AgentId>, StoreError>;

    /// A moved home's marks: each mark's folder and configuration folder under `old` is put
    /// at the same place under `new`. Answers how many marks changed.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on a failed read or write.
    async fn rehome_cli_marks(
        &self,
        old: &std::path::Path,
        new: &std::path::Path,
    ) -> Result<usize, StoreError>;
}

/// `path` at the same place under `new` when it lies under `old`.
fn moved(path: &std::path::Path, old: &std::path::Path, new: &std::path::Path) -> Option<PathBuf> {
    path.strip_prefix(old).ok().map(|rest| new.join(rest))
}

fn path_column(path: &std::path::Path) -> Result<&str, StoreError> {
    path.to_str()
        .ok_or_else(|| corrupt("a CLI folder that is not UTF-8"))
}

#[async_trait]
impl CliRows for Store {
    async fn set_cli_mark(&self, id: AgentId, mark: &CliMark) -> Result<(), StoreError> {
        let config_dir = mark.config_dir.as_deref().map(path_column).transpose()?;
        let written = sqlx::query(
            "UPDATE agents SET cli_terminal_id = ?, cli_session_id = ?, cli_last_session = ?, \
             cli_last_entry = ?, cli_opened_at = ?, cli_folder = ?, cli_config_dir = ?, \
             cli_process_id = ?, cli_process_started = ? \
             WHERE id = ? AND cli_opened_at IS NULL",
        )
        .bind(mark.terminal.to_string())
        .bind(mark.session.as_deref())
        .bind(mark.progress.as_ref().map(|p| p.session.as_str()))
        .bind(mark.progress.as_ref().map(|p| p.entry.as_str()))
        .bind(ts(mark.opened_at))
        .bind(path_column(&mark.folder)?)
        .bind(config_dir)
        .bind(mark.process.as_ref().map(|p| i64::from(p.pid)))
        .bind(mark.process.as_ref().map(|p| p.started.as_str()))
        .bind(id.to_string())
        .execute(self.writer())
        .await?;
        if written.rows_affected() == 0 {
            return Err(corrupt("no agent without an open CLI mark"));
        }
        Ok(())
    }

    async fn cli_mark(&self, id: AgentId) -> Result<Option<CliMark>, StoreError> {
        let row = sqlx::query(
            "SELECT cli_terminal_id, cli_session_id, cli_last_session, cli_last_entry, \
             cli_opened_at, cli_folder, cli_config_dir, cli_process_id, cli_process_started \
             FROM agents WHERE id = ? AND cli_opened_at IS NOT NULL",
        )
        .bind(id.to_string())
        .fetch_optional(self.reader())
        .await?;
        let Some(r) = row else {
            return Ok(None);
        };
        let terminal: Option<String> = r.try_get("cli_terminal_id")?;
        let terminal = terminal.ok_or_else(|| corrupt("an open CLI mark with no terminal"))?;
        let progress = match (
            r.try_get::<Option<String>, _>("cli_last_session")?,
            r.try_get::<Option<String>, _>("cli_last_entry")?,
        ) {
            (Some(session), Some(entry)) => Some(CliProgress { session, entry }),
            _ => None,
        };
        let opened_at: String = r.try_get("cli_opened_at")?;
        let folder: Option<String> = r.try_get("cli_folder")?;
        let process = match (
            r.try_get::<Option<i64>, _>("cli_process_id")?,
            r.try_get::<Option<String>, _>("cli_process_started")?,
        ) {
            (Some(pid), Some(started)) => Some(ProcessMark {
                pid: u32::try_from(pid).map_err(corrupt)?,
                started,
            }),
            _ => None,
        };
        Ok(Some(CliMark {
            terminal: parse_id(&terminal)?,
            session: r.try_get("cli_session_id")?,
            progress,
            opened_at: parse_ts(&opened_at)?,
            folder: folder.unwrap_or_default().into(),
            config_dir: r
                .try_get::<Option<String>, _>("cli_config_dir")?
                .map(PathBuf::from),
            process,
        }))
    }

    async fn import_cli_rows(
        &self,
        id: AgentId,
        rows: Vec<NewMessage>,
        progress: Option<&CliProgress>,
    ) -> Result<Vec<ChatMessage>, StoreError> {
        let mut tx = self.begin_write().await?;
        let open: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM agents WHERE id = ? AND cli_opened_at IS NOT NULL")
                .bind(id.to_string())
                .fetch_optional(&mut *tx)
                .await?;
        if open.is_none() {
            return Err(corrupt("no open CLI mark to import into"));
        }
        let mut stored = Vec::new();
        for mut row in rows {
            row.from_cli = true;
            if let Some(message) = insert_new_in(&mut tx, id, &row).await? {
                stored.push(message);
            }
        }
        if let Some(progress) = progress {
            sqlx::query(
                "UPDATE agents SET cli_last_session = ?, cli_last_entry = ? \
                 WHERE id = ? AND cli_opened_at IS NOT NULL",
            )
            .bind(&progress.session)
            .bind(&progress.entry)
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(stored)
    }

    async fn clear_cli_mark(
        &self,
        id: AgentId,
        end: CliClear,
    ) -> Result<Option<ChatMessage>, StoreError> {
        let mut tx = self.begin_write().await?;
        let notice = match end.notice {
            Some(mut notice) => {
                notice.from_cli = true;
                insert_new_in(&mut tx, id, &notice).await?
            }
            None => None,
        };
        if let Some(usage) = &end.usage {
            insert_run_usage_in(&mut tx, usage).await?;
        }
        sqlx::query(
            "UPDATE agents SET harness_session_id = COALESCE(?, harness_session_id), \
             cli_terminal_id = NULL, cli_session_id = NULL, cli_last_session = NULL, \
             cli_last_entry = NULL, cli_opened_at = NULL, cli_folder = NULL, \
             cli_config_dir = NULL, cli_process_id = NULL, cli_process_started = NULL \
             WHERE id = ?",
        )
        .bind(end.session.as_deref())
        .bind(id.to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if end.usage.is_some() {
            self.note_usage_changed();
        }
        Ok(notice)
    }

    async fn agents_with_cli_mark(&self) -> Result<Vec<AgentId>, StoreError> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM agents WHERE cli_opened_at IS NOT NULL ORDER BY cli_opened_at, id",
        )
        .fetch_all(self.reader())
        .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }

    async fn rehome_cli_marks(
        &self,
        old: &std::path::Path,
        new: &std::path::Path,
    ) -> Result<usize, StoreError> {
        let mut changed = 0;
        for id in self.agents_with_cli_mark().await? {
            let Some(mark) = self.cli_mark(id).await? else {
                continue;
            };
            let folder = moved(&mark.folder, old, new);
            let config_dir = mark
                .config_dir
                .as_deref()
                .and_then(|config| moved(config, old, new));
            if folder.is_none() && config_dir.is_none() {
                continue;
            }
            let folder = folder.unwrap_or(mark.folder);
            let config_dir = config_dir.or(mark.config_dir);
            sqlx::query("UPDATE agents SET cli_folder = ?, cli_config_dir = ? WHERE id = ?")
                .bind(path_column(&folder)?)
                .bind(config_dir.as_deref().map(path_column).transpose()?)
                .bind(id.to_string())
                .execute(self.writer())
                .await?;
            changed += 1;
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use helmsmith_contracts::agent::CliProgress;
    use helmsmith_limits_service::rows::limits::{LimitRows, RunKind};
    use helmsmith_protocol::agent::{AgentProgram, Role};
    use helmsmith_protocol::ids::MessageId;
    use helmsmith_protocol::limits::TurnUsage;
    use helmsmith_protocol::parts::PartKind;

    use super::super::agents::{refuse_agent_updates, seeded, AgentRows};
    use super::super::messages::MessageRows;
    use super::*;

    async fn store_with(names: &[&str]) -> (Store, Vec<AgentId>) {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, names).await;
        (store, agents.iter().map(|a| a.id).collect())
    }

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn mark(terminal: TerminalId) -> CliMark {
        CliMark {
            terminal,
            session: Some("0b6c-session".into()),
            progress: None,
            opened_at: at("2027-01-01T14:02:00Z"),
            folder: "/path/to/shop-web".into(),
            config_dir: Some("/path/to/config".into()),
            process: None,
        }
    }

    fn text_row(text: &str) -> NewMessage {
        NewMessage {
            id: MessageId::new(),
            role: Role::User,
            text: text.into(),
            kind: PartKind::Text,
            part: None,
            open: false,
            from_cli: false,
        }
    }

    fn progress(entry: &str) -> CliProgress {
        CliProgress {
            session: "0b6c-session".into(),
            entry: entry.into(),
        }
    }

    fn usage_row(agent: AgentId, input: u64) -> RunUsageRow {
        RunUsageRow {
            program: AgentProgram::ClaudeCode,
            kind: RunKind::Turn,
            agent_id: Some(agent),
            intent_id: None,
            ended_at: at("2027-01-01T14:31:00Z"),
            usage: TurnUsage {
                input_tokens: input,
                ..TurnUsage::default()
            },
        }
    }

    /// While `refused`, every new usage row is turned down.
    async fn refuse_usage(store: &Store, refused: bool) {
        let sql = if refused {
            "CREATE TRIGGER refuse_usage BEFORE INSERT ON run_usage \
             BEGIN SELECT RAISE(ABORT, 'refused for a test'); END"
        } else {
            "DROP TRIGGER refuse_usage"
        };
        sqlx::query(sql).execute(store.writer()).await.unwrap();
    }

    #[tokio::test]
    async fn a_mark_shows_as_in_cli_until_it_is_cleared() {
        let (store, ids) = store_with(&["Mercury"]).await;
        let terminal = TerminalId::new();
        store.set_cli_mark(ids[0], &mark(terminal)).await.unwrap();
        let agent = store.get_agent(ids[0]).await.unwrap().unwrap();
        assert_eq!(agent.in_cli, Some(terminal));
        let listed = store.list_agents(true).await.unwrap();
        assert_eq!(listed[0].in_cli, Some(terminal));

        let clear = CliClear {
            session: Some("s-2".into()),
            ..CliClear::default()
        };
        store.clear_cli_mark(ids[0], clear).await.unwrap();
        let agent = store.get_agent(ids[0]).await.unwrap().unwrap();
        assert_eq!(agent.in_cli, None);
        assert_eq!(agent.harness_session_id.as_deref(), Some("s-2"));
        assert_eq!(store.cli_mark(ids[0]).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_second_mark_is_refused() {
        let (store, ids) = store_with(&["Mercury"]).await;
        let first = TerminalId::new();
        store.set_cli_mark(ids[0], &mark(first)).await.unwrap();
        let second = store.set_cli_mark(ids[0], &mark(TerminalId::new())).await;
        assert!(matches!(second, Err(StoreError::Corrupt(_))), "{second:?}");
        let kept = store.cli_mark(ids[0]).await.unwrap().unwrap();
        assert_eq!(kept.terminal, first);
    }

    #[tokio::test]
    async fn imported_rows_and_the_progress_move_together() {
        let (store, ids) = store_with(&["Mercury"]).await;
        store
            .set_cli_mark(ids[0], &mark(TerminalId::new()))
            .await
            .unwrap();
        let stored = store
            .import_cli_rows(
                ids[0],
                vec![text_row("one"), text_row("two")],
                Some(&progress("e-2")),
            )
            .await
            .unwrap();
        assert_eq!(stored.len(), 2);
        assert!(stored.iter().all(|m| m.from_cli));
        let listed = store.list_messages(ids[0], 0, 100).await.unwrap();
        assert!(listed.iter().all(|m| m.from_cli), "{listed:?}");
        let held = store.cli_mark(ids[0]).await.unwrap().unwrap();
        assert_eq!(held.progress, Some(progress("e-2")));

        // A store that refuses the progress's write keeps neither the rows nor the progress.
        refuse_agent_updates(&store, true).await;
        let refused = store
            .import_cli_rows(ids[0], vec![text_row("three")], Some(&progress("e-3")))
            .await;
        assert!(refused.is_err());
        refuse_agent_updates(&store, false).await;
        let listed = store.list_messages(ids[0], 0, 100).await.unwrap();
        assert_eq!(listed.len(), 2);
        let held = store.cli_mark(ids[0]).await.unwrap().unwrap();
        assert_eq!(held.progress, Some(progress("e-2")));
    }

    #[tokio::test]
    async fn rows_without_progress_leave_it_where_it_was() {
        let (store, ids) = store_with(&["Mercury"]).await;
        store
            .set_cli_mark(ids[0], &mark(TerminalId::new()))
            .await
            .unwrap();
        store
            .import_cli_rows(ids[0], vec![text_row("one")], Some(&progress("e-1")))
            .await
            .unwrap();
        store
            .import_cli_rows(ids[0], vec![text_row("two")], None)
            .await
            .unwrap();
        let held = store.cli_mark(ids[0]).await.unwrap();
        assert_eq!(held.and_then(|m| m.progress), Some(progress("e-1")));
    }

    #[tokio::test]
    async fn an_imported_row_stored_already_is_skipped() {
        let (store, ids) = store_with(&["Mercury"]).await;
        store
            .set_cli_mark(ids[0], &mark(TerminalId::new()))
            .await
            .unwrap();
        let row = text_row("one");
        let again = NewMessage {
            id: row.id,
            ..text_row("one")
        };
        let first = store
            .import_cli_rows(ids[0], vec![row], None)
            .await
            .unwrap();
        assert_eq!(first.len(), 1);
        let second = store
            .import_cli_rows(ids[0], vec![again, text_row("two")], None)
            .await
            .unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].text, "two");
        let listed = store.list_messages(ids[0], 0, 100).await.unwrap();
        assert_eq!(listed.len(), 2);
    }

    #[tokio::test]
    async fn the_clear_writes_its_notice_its_usage_and_its_session_together() {
        let (store, ids) = store_with(&["Mercury"]).await;
        store
            .set_cli_mark(ids[0], &mark(TerminalId::new()))
            .await
            .unwrap();
        let notice = text_row("a notice");
        let notice_id = notice.id;
        let generation = store.usage_generation();

        refuse_usage(&store, true).await;
        let refused = store
            .clear_cli_mark(
                ids[0],
                CliClear {
                    session: Some("s-2".into()),
                    usage: Some(usage_row(ids[0], 30)),
                    notice: Some(NewMessage {
                        id: notice_id,
                        ..text_row("a notice")
                    }),
                },
            )
            .await;
        assert!(refused.is_err());
        assert!(store.cli_mark(ids[0]).await.unwrap().is_some());
        assert!(store
            .list_messages(ids[0], 0, 100)
            .await
            .unwrap()
            .is_empty());
        let agent = store.get_agent(ids[0]).await.unwrap().unwrap();
        assert_ne!(agent.harness_session_id.as_deref(), Some("s-2"));
        assert_eq!(store.usage_generation(), generation);

        refuse_usage(&store, false).await;
        let stored = store
            .clear_cli_mark(
                ids[0],
                CliClear {
                    session: Some("s-2".into()),
                    usage: Some(usage_row(ids[0], 30)),
                    notice: Some(notice),
                },
            )
            .await
            .unwrap();
        assert_eq!(stored.map(|m| (m.id, m.from_cli)), Some((notice_id, true)));
        assert_eq!(store.cli_mark(ids[0]).await.unwrap(), None);
        let agent = store.get_agent(ids[0]).await.unwrap().unwrap();
        assert_eq!(agent.harness_session_id.as_deref(), Some("s-2"));
        assert_eq!(
            store.run_usage_rows().await.unwrap(),
            vec![usage_row(ids[0], 30)]
        );
        assert!(store.usage_generation() > generation);
    }

    #[tokio::test]
    async fn the_process_mark_is_kept_and_read_back() {
        let (store, ids) = store_with(&["Mercury"]).await;
        let held = CliMark {
            process: Some(ProcessMark {
                pid: 4242,
                started: "Fri Jan  1 14:02:00 2027".into(),
            }),
            progress: Some(progress("e-0")),
            ..mark(TerminalId::new())
        };
        store.set_cli_mark(ids[0], &held).await.unwrap();
        assert_eq!(store.cli_mark(ids[0]).await.unwrap(), Some(held));
    }

    #[tokio::test]
    async fn the_marks_are_listed_after_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let id = {
            let store = Store::open(&path).await.unwrap();
            let ids = seeded(&store, &["Mercury", "Venus"]).await;
            store
                .set_cli_mark(ids[1].id, &mark(TerminalId::new()))
                .await
                .unwrap();
            store.close().await;
            ids[1].id
        };
        let store = Store::open(&path).await.unwrap();
        assert_eq!(store.agents_with_cli_mark().await.unwrap(), vec![id]);
    }

    #[tokio::test]
    async fn a_moved_home_s_mark_points_into_the_new_home() {
        let (store, ids) = store_with(&["Mercury"]).await;
        let held = CliMark {
            folder: "/path/to/old-home/worktrees/w/shop-web".into(),
            config_dir: Some("/path/to/old-home/claude-config".into()),
            ..mark(TerminalId::new())
        };
        store.set_cli_mark(ids[0], &held).await.unwrap();
        let (old, new) = (
            std::path::Path::new("/path/to/old-home"),
            std::path::Path::new("/path/to/new-home"),
        );
        assert_eq!(store.rehome_cli_marks(old, new).await.unwrap(), 1);
        let rehomed = store.cli_mark(ids[0]).await.unwrap().unwrap();
        assert_eq!(
            rehomed.folder,
            PathBuf::from("/path/to/new-home/worktrees/w/shop-web")
        );
        assert_eq!(
            rehomed.config_dir,
            Some(PathBuf::from("/path/to/new-home/claude-config"))
        );
        // Once more: nothing is under the old home any longer.
        assert_eq!(store.rehome_cli_marks(old, new).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_closed_agent_s_mark_is_cleared() {
        let (store, ids) = store_with(&["Mercury"]).await;
        store
            .set_cli_mark(ids[0], &mark(TerminalId::new()))
            .await
            .unwrap();
        assert_eq!(store.agents_with_cli_mark().await.unwrap(), ids);
        store
            .close_agent(ids[0], at("2027-01-01T15:00:00Z") + TimeDelta::seconds(1))
            .await
            .unwrap();
        store
            .clear_cli_mark(ids[0], CliClear::default())
            .await
            .unwrap();
        assert!(store.agents_with_cli_mark().await.unwrap().is_empty());
    }
}
