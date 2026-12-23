//! Agent persistence, keyset pagination, and open-agent checks.

use std::collections::BTreeSet;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::{Agent, AgentPatch, AgentProgram, AgentState, Delivery, Effort};
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::intent::IntentState;
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_protocol::skill_packs::RoleName;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use super::working_copies::WorkingCopyRows;
use helmsmith_isolation_service::agent_reads::{ContainerAgentIds, IsolationAgents};
use helmsmith_kernel::store::settings::upsert_setting_in;
use helmsmith_kernel::store::{
    corrupt, enum_from_str, enum_to_str, parse_id, parse_ts, ts, Store, StoreError, WarnedOnce,
};
use helmsmith_sign_ins_service::record::SignInsRecord;
use helmsmith_sign_ins_service::sources::SignInAgents;

/// `agents.branch` is `NOT NULL`: an agent that works in place is stored
/// with the empty string, which is never a branch name.
fn branch_column(branch: Option<&str>) -> &str {
    branch.unwrap_or("")
}

fn branch_from_column(stored: String) -> Option<String> {
    Some(stored).filter(|b| !b.is_empty())
}

/// The agents whose stored role could not be read and were warned about.
static UNREADABLE_ROLES: std::sync::LazyLock<WarnedOnce> =
    std::sync::LazyLock::new(WarnedOnce::default);

/// How many such agents are remembered: past that, each read warns again.
const MAX_WARNED_ROLES: usize = 1024;

/// `agents.role`: a role's id, else none; a word that is not one reads as
/// none, warned about once per agent by its id, never the word.
fn role_from_column(id: AgentId, stored: Option<String>) -> Option<RoleName> {
    let stored = stored?;
    let role = RoleName::new(&stored);
    if role.is_none() && UNREADABLE_ROLES.first_sight(&id.to_string(), MAX_WARNED_ROLES) {
        tracing::warn!(agent_id = %id, "the stored role of an agent is not a role's id, so it reads as none");
    }
    role
}

fn agent_from_row(r: &SqliteRow) -> Result<Agent, StoreError> {
    let id = parse_id(r.try_get("id")?)?;
    Ok(Agent {
        id,
        name: r.try_get("name")?,
        color: serde_json::from_str(r.try_get("color_json")?).map_err(corrupt)?,
        repo_id: parse_id(r.try_get("repo_id")?)?,
        worktree_path: r.try_get::<String, _>("worktree_path")?.into(),
        branch: branch_from_column(r.try_get("branch")?),
        harness_session_id: r.try_get("harness_session_id")?,
        state: enum_from_str(r.try_get("state")?)?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        closed_at: r
            .try_get::<Option<String>, _>("closed_at")?
            .as_deref()
            .map(parse_ts)
            .transpose()?,
        intent_id: r
            .try_get::<Option<String>, _>("intent_id")?
            .as_deref()
            .map(parse_id)
            .transpose()?,
        program: enum_from_str(r.try_get("program")?)?,
        isolation: enum_from_str(r.try_get("isolation")?)?,
        delivery: r
            .try_get::<Option<String>, _>("delivery_json")?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(corrupt)?,
        sandbox: r
            .try_get::<Option<String>, _>("sandbox_json")?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(corrupt)?,
        model: r.try_get("model")?,
        // A thinking level this build does not know reads as none.
        effort: r
            .try_get::<Option<String>, _>("effort")?
            .and_then(|word| enum_from_str::<Effort>(&word).ok()),
        work_session_id: r
            .try_get::<Option<String>, _>("work_session_id")?
            .as_deref()
            .map(parse_id)
            .transpose()?,
        // Filled by `Store::agents_with_copies`.
        working_copies: Vec::new(),
        has_set: r.try_get("has_set")?,
        in_cli: r
            .try_get::<Option<String>, _>("cli_terminal_id")?
            .as_deref()
            .map(parse_id)
            .transpose()?,
        role: role_from_column(id, r.try_get("role")?),
    })
}

/// Writes `agent`'s row with its append on `conn`, which is in a
/// transaction: its session's row first, when it has one and that row is not
/// there yet. The agent's own `model` and `effort` are not written.
pub(super) async fn insert_agent_in(
    conn: &mut sqlx::SqliteConnection,
    agent: &Agent,
    system_prompt_append: Option<&str>,
) -> Result<(), StoreError> {
    if let Some(session) = agent.work_session_id {
        sqlx::query("INSERT OR IGNORE INTO work_sessions (id, created_at) VALUES (?, ?)")
            .bind(session.to_string())
            .bind(ts(agent.created_at))
            .execute(&mut *conn)
            .await?;
    }
    sqlx::query(
        "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, \
         harness_session_id, state, created_at, closed_at, intent_id, system_prompt_append, \
         program, isolation, delivery_json, sandbox_json, work_session_id, has_set, role) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(agent.id.to_string())
    .bind(&agent.name)
    .bind(serde_json::to_string(&agent.color).map_err(corrupt)?)
    .bind(agent.repo_id.to_string())
    .bind(agent.worktree_path.to_string_lossy().into_owned())
    .bind(branch_column(agent.branch.as_deref()))
    .bind(agent.harness_session_id.as_deref())
    .bind(enum_to_str(&agent.state)?)
    .bind(ts(agent.created_at))
    .bind(agent.closed_at.map(ts))
    .bind(agent.intent_id.map(|i| i.to_string()))
    .bind(system_prompt_append)
    .bind(enum_to_str(&agent.program)?)
    .bind(enum_to_str(&agent.isolation)?)
    .bind(
        agent
            .delivery
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(corrupt)?,
    )
    .bind(
        agent
            .sandbox
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(corrupt)?,
    )
    .bind(agent.work_session_id.map(|s| s.to_string()))
    .bind(agent.has_set)
    .bind(agent.role.as_ref().map(RoleName::as_str))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// An agent's own model and thinking level; `None`: its program's default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentTurnSettings {
    pub model: Option<String>,
    pub effort: Option<Effort>,
}

/// The store's agents.
#[async_trait]
pub trait AgentRows {
    /// Writes the agent's own model and thinking level (`None`: its
    /// program's default). Nothing happens for an agent that is not stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on a database failure and
    /// [`StoreError::Corrupt`] if the thinking level cannot be written.
    async fn set_agent_turn_settings(
        &self,
        id: AgentId,
        settings: &AgentTurnSettings,
    ) -> Result<(), StoreError>;

    /// Writes the members `patch` names to the agent's own model and thinking
    /// level (`null`: none, so the runtime's), keeps the others, and does so
    /// in one statement and only to an agent that is not closed. So two
    /// patches at once never undo each other's member, and a closed agent is
    /// never written. Whether a row was written: `false` for an agent that is
    /// closed or not stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on a database failure and
    /// [`StoreError::Corrupt`] if the thinking level cannot be written.
    async fn patch_agent_turn_settings(
        &self,
        id: AgentId,
        patch: &AgentPatch,
    ) -> Result<bool, StoreError>;

    /// The agent's own model and thinking level; both `None` for an agent
    /// that has none or is not stored. A thinking level this build does not
    /// know reads as none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on a database failure.
    async fn agent_turn_settings(&self, id: AgentId) -> Result<AgentTurnSettings, StoreError>;

    /// The programs in use: the default program, those of the open agents and
    /// those of the intents not yet resolved (an intent with no program is the
    /// default's). A spelling this build does not know is skipped.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn programs_in_use(&self) -> Result<BTreeSet<AgentProgram>, StoreError>;

    /// Inserts the agent row. The agent's own `model` and `effort` are not
    /// written: only [`Store::patch_agent_turn_settings`] and
    /// [`Store::set_agent_turn_settings`] write them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn insert_agent(&self, agent: &Agent) -> Result<(), StoreError>;

    /// Inserts the agent row together with its system prompt append, and its
    /// session's row when it has a session, in one transaction. As in
    /// [`Store::insert_agent`], the agent's own `model` and `effort` are not
    /// written.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure;
    /// nothing is written then.
    async fn insert_agent_with_append(
        &self,
        agent: &Agent,
        system_prompt_append: Option<&str>,
    ) -> Result<(), StoreError>;

    /// The agent `id`, with its working copies.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn get_agent(&self, id: AgentId) -> Result<Option<Agent>, StoreError>;

    /// The open agents, or every agent, with their working copies.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, StoreError>;

    /// Keyset-paginated listing of agents ordered by `(created_at, id)`, with
    /// their working copies.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn list_agents_page(
        &self,
        include_closed: bool,
        after: Option<(DateTime<Utc>, AgentId)>,
        limit: u32,
    ) -> Result<Vec<Agent>, StoreError>;

    /// The open host agents of `program`, oldest first. A container agent
    /// is left out: its session lives in its own home volume, so a change of
    /// this machine's sign-in folder never concerns it. A sandboxed agent is
    /// left out too: its sign-in is a variable the tool carries and its
    /// session is the tool's. Each with its working copies.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn open_agents_of(&self, program: AgentProgram) -> Result<Vec<Agent>, StoreError>;

    /// Whether an open agent (`closed_at IS NULL`) is a container agent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    async fn has_open_container_agent(&self) -> Result<bool, StoreError>;

    /// Whether an open agent (`closed_at IS NULL`) is sandboxed by `kind`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    async fn has_open_sandboxed_agent(&self, kind: SandboxKind) -> Result<bool, StoreError>;

    /// The ids of the open agents whose sandbox is `kind`, as
    /// [`Self::has_open_sandboxed_agent`] reads it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn open_sandboxed_agent_ids(&self, kind: SandboxKind)
        -> Result<Vec<AgentId>, StoreError>;

    /// The container agents' ids: the open ones (any state, `Dead`
    /// included) and the closed ones. One query on the reader.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn container_agent_ids(&self) -> Result<ContainerAgentIds, StoreError>;

    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn update_agent_state(&self, id: AgentId, state: AgentState) -> Result<(), StoreError>;

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn set_harness_session(&self, id: AgentId, session: &str) -> Result<(), StoreError>;

    /// Marks every agent stored as `Working` or `Quiet` as `Dead` and returns
    /// how many changed. Run at daemon startup: such a turn belonged to a
    /// previous process and died with it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn mark_stale_running_agents_dead(&self) -> Result<u64, StoreError>;

    /// Marks the agent closed at `at`. Closing an already-closed agent is a
    /// no-op (the original `closed_at` is kept); an unknown id is also a no-op.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn close_agent(&self, id: AgentId, at: DateTime<Utc>) -> Result<(), StoreError>;

    /// Sets the agent's `delivery_json`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn set_agent_delivery(&self, id: AgentId, delivery: &Delivery) -> Result<(), StoreError>;

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn set_agent_system_prompt_append(
        &self,
        id: AgentId,
        text: &str,
    ) -> Result<(), StoreError>;

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn agent_system_prompt_append(&self, id: AgentId) -> Result<Option<String>, StoreError>;

    /// The reviewer's mark kept on agent `id` (`changed` or `unread`); none while its copies
    /// were never seen so.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn review_mark(&self, id: AgentId) -> Result<Option<String>, StoreError>;

    /// Keeps `mark` on agent `id`: never lifted, and `changed` never turned back to `unread`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn keep_review_mark(&self, id: AgentId, mark: &str) -> Result<(), StoreError>;

    /// The start copy of agent `id` (`agents.start_copy`); `None` for one
    /// with none or not stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn agent_start_copy(&self, id: AgentId) -> Result<Option<String>, StoreError>;
}

#[async_trait]
impl AgentRows for Store {
    async fn review_mark(&self, id: AgentId) -> Result<Option<String>, StoreError> {
        let mark: Option<Option<String>> =
            sqlx::query_scalar("SELECT review_mark FROM agents WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(self.reader())
                .await?;
        Ok(mark.flatten())
    }

    async fn keep_review_mark(&self, id: AgentId, mark: &str) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE agents SET review_mark = CASE WHEN review_mark = 'changed' THEN review_mark \
             ELSE ? END WHERE id = ?",
        )
        .bind(mark)
        .bind(id.to_string())
        .execute(self.writer())
        .await?;
        Ok(())
    }

    async fn set_agent_turn_settings(
        &self,
        id: AgentId,
        settings: &AgentTurnSettings,
    ) -> Result<(), StoreError> {
        let effort = settings.effort.as_ref().map(enum_to_str).transpose()?;
        sqlx::query("UPDATE agents SET model = ?, effort = ? WHERE id = ?")
            .bind(settings.model.as_deref())
            .bind(effort)
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn patch_agent_turn_settings(
        &self,
        id: AgentId,
        patch: &AgentPatch,
    ) -> Result<bool, StoreError> {
        let effort = patch
            .effort
            .flatten()
            .as_ref()
            .map(enum_to_str)
            .transpose()?;
        let written = sqlx::query(
            "UPDATE agents SET model = CASE WHEN ?1 THEN ?2 ELSE model END, \
             effort = CASE WHEN ?3 THEN ?4 ELSE effort END \
             WHERE id = ?5 AND closed_at IS NULL",
        )
        .bind(patch.model.is_some())
        .bind(patch.model.clone().flatten())
        .bind(patch.effort.is_some())
        .bind(effort)
        .bind(id.to_string())
        .execute(self.writer())
        .await?
        .rows_affected();
        Ok(written > 0)
    }

    async fn agent_turn_settings(&self, id: AgentId) -> Result<AgentTurnSettings, StoreError> {
        let row = sqlx::query("SELECT model, effort FROM agents WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.reader())
            .await?;
        let Some(row) = row else {
            return Ok(AgentTurnSettings::default());
        };
        let effort: Option<String> = row.try_get("effort")?;
        Ok(AgentTurnSettings {
            model: row.try_get("model")?,
            effort: effort.and_then(|word| enum_from_str::<Effort>(&word).ok()),
        })
    }

    async fn programs_in_use(&self) -> Result<BTreeSet<AgentProgram>, StoreError> {
        let mut programs = BTreeSet::from([self.agent_defaults().await?.program]);
        let open: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT program FROM agents WHERE closed_at IS NULL")
                .fetch_all(self.reader())
                .await?;
        let unresolved: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT program FROM intents WHERE state <> ? AND program IS NOT NULL",
        )
        .bind(enum_to_str(&IntentState::Resolved)?)
        .fetch_all(self.reader())
        .await?;
        programs.extend(
            open.iter()
                .chain(&unresolved)
                .filter_map(|spelling| enum_from_str::<AgentProgram>(spelling).ok()),
        );
        Ok(programs)
    }

    async fn insert_agent(&self, agent: &Agent) -> Result<(), StoreError> {
        self.insert_agent_with_append(agent, None).await
    }

    async fn insert_agent_with_append(
        &self,
        agent: &Agent,
        system_prompt_append: Option<&str>,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_write().await?;
        insert_agent_in(&mut tx, agent, system_prompt_append).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn get_agent(&self, id: AgentId) -> Result<Option<Agent>, StoreError> {
        let row = sqlx::query("SELECT * FROM agents WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.reader())
            .await?;
        match row.as_ref().map(agent_from_row).transpose()? {
            Some(agent) => Ok(Some(self.agent_with_copies(agent).await?)),
            None => Ok(None),
        }
    }

    async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, StoreError> {
        let sql = if include_closed {
            "SELECT * FROM agents ORDER BY created_at, id"
        } else {
            "SELECT * FROM agents WHERE closed_at IS NULL ORDER BY created_at, id"
        };
        let rows = sqlx::query(sql).fetch_all(self.reader()).await?;
        let agents = rows.iter().map(agent_from_row).collect::<Result<_, _>>()?;
        self.agents_with_copies(agents).await
    }

    async fn list_agents_page(
        &self,
        include_closed: bool,
        after: Option<(DateTime<Utc>, AgentId)>,
        limit: u32,
    ) -> Result<Vec<Agent>, StoreError> {
        let rows =
            match (include_closed, after) {
                (true, None) => {
                    sqlx::query("SELECT * FROM agents ORDER BY created_at, id LIMIT ?")
                        .bind(i64::from(limit))
                        .fetch_all(self.reader())
                        .await?
                }
                (false, None) => sqlx::query(
                    "SELECT * FROM agents WHERE closed_at IS NULL ORDER BY created_at, id LIMIT ?",
                )
                .bind(i64::from(limit))
                .fetch_all(self.reader())
                .await?,
                (true, Some((created_at, id))) => {
                    sqlx::query(
                        "SELECT * FROM agents WHERE (created_at, id) > (?, ?) \
                     ORDER BY created_at, id LIMIT ?",
                    )
                    .bind(ts(created_at))
                    .bind(id.to_string())
                    .bind(i64::from(limit))
                    .fetch_all(self.reader())
                    .await?
                }
                (false, Some((created_at, id))) => sqlx::query(
                    "SELECT * FROM agents WHERE closed_at IS NULL AND (created_at, id) > (?, ?) \
                     ORDER BY created_at, id LIMIT ?",
                )
                .bind(ts(created_at))
                .bind(id.to_string())
                .bind(i64::from(limit))
                .fetch_all(self.reader())
                .await?,
            };
        let agents = rows.iter().map(agent_from_row).collect::<Result<_, _>>()?;
        self.agents_with_copies(agents).await
    }

    async fn open_agents_of(&self, program: AgentProgram) -> Result<Vec<Agent>, StoreError> {
        let rows = sqlx::query(
            "SELECT * FROM agents WHERE program = ? AND closed_at IS NULL \
             AND isolation <> 'container' AND sandbox_json IS NULL ORDER BY created_at, id",
        )
        .bind(enum_to_str(&program)?)
        .fetch_all(self.reader())
        .await?;
        let agents = rows.iter().map(agent_from_row).collect::<Result<_, _>>()?;
        self.agents_with_copies(agents).await
    }

    async fn has_open_container_agent(&self) -> Result<bool, StoreError> {
        let exists: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM agents WHERE isolation = 'container' AND closed_at IS NULL)",
        )
        .fetch_one(self.reader())
        .await?;
        Ok(exists != 0)
    }

    async fn has_open_sandboxed_agent(&self, kind: SandboxKind) -> Result<bool, StoreError> {
        let exists: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM agents WHERE closed_at IS NULL \
             AND json_extract(sandbox_json, '$.provider') = ?)",
        )
        .bind(kind.word())
        .fetch_one(self.reader())
        .await?;
        Ok(exists != 0)
    }

    async fn open_sandboxed_agent_ids(
        &self,
        kind: SandboxKind,
    ) -> Result<Vec<AgentId>, StoreError> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM agents WHERE closed_at IS NULL \
             AND json_extract(sandbox_json, '$.provider') = ? ORDER BY created_at, id",
        )
        .bind(kind.word())
        .fetch_all(self.reader())
        .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }

    async fn container_agent_ids(&self) -> Result<ContainerAgentIds, StoreError> {
        let rows: Vec<(String, bool)> = sqlx::query_as(
            "SELECT id, closed_at IS NOT NULL FROM agents WHERE isolation = 'container'",
        )
        .fetch_all(self.reader())
        .await?;
        let mut ids = ContainerAgentIds::default();
        for (id, closed) in rows {
            let id = parse_id(&id)?;
            if closed {
                ids.closed.push(id);
            } else {
                ids.open.push(id);
            }
        }
        Ok(ids)
    }

    async fn update_agent_state(&self, id: AgentId, state: AgentState) -> Result<(), StoreError> {
        sqlx::query("UPDATE agents SET state = ? WHERE id = ?")
            .bind(enum_to_str(&state)?)
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn set_harness_session(&self, id: AgentId, session: &str) -> Result<(), StoreError> {
        sqlx::query("UPDATE agents SET harness_session_id = ? WHERE id = ?")
            .bind(session)
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn mark_stale_running_agents_dead(&self) -> Result<u64, StoreError> {
        let res = sqlx::query("UPDATE agents SET state = ? WHERE state IN ('working', 'quiet')")
            .bind(enum_to_str(&AgentState::Dead)?)
            .execute(self.writer())
            .await?;
        Ok(res.rows_affected())
    }

    async fn close_agent(&self, id: AgentId, at: DateTime<Utc>) -> Result<(), StoreError> {
        sqlx::query("UPDATE agents SET closed_at = ? WHERE id = ? AND closed_at IS NULL")
            .bind(ts(at))
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn set_agent_delivery(&self, id: AgentId, delivery: &Delivery) -> Result<(), StoreError> {
        sqlx::query("UPDATE agents SET delivery_json = ? WHERE id = ?")
            .bind(serde_json::to_string(delivery).map_err(corrupt)?)
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn set_agent_system_prompt_append(
        &self,
        id: AgentId,
        text: &str,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE agents SET system_prompt_append = ? WHERE id = ?")
            .bind(text)
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn agent_system_prompt_append(&self, id: AgentId) -> Result<Option<String>, StoreError> {
        let v: Option<Option<String>> =
            sqlx::query_scalar("SELECT system_prompt_append FROM agents WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(self.reader())
                .await?;
        Ok(v.flatten())
    }

    async fn agent_start_copy(&self, id: AgentId) -> Result<Option<String>, StoreError> {
        let v: Option<Option<String>> =
            sqlx::query_scalar("SELECT start_copy FROM agents WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(self.reader())
                .await?;
        Ok(v.flatten())
    }
}

/// [`Store::set_setting`] and the forgetting of the CLI session of each
/// open agent of `ids` in one transaction (in statements of at most 500
/// ids): the setting is stored and the sessions are forgotten, or
/// neither is. A change of a program's sign-in folder keeps its record
/// and forgets the sessions that were made under the old one together,
/// so no session of the old folder outlives the record that names the
/// new. No message is touched: the chat stays and an agent's next
/// message starts a new session. A closed agent and a container agent
/// keep their sessions.
///
/// # Errors
///
/// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure;
/// nothing is stored or forgotten then.
pub async fn set_setting_forgetting_sessions<T: serde::Serialize>(
    store: &Store,
    key: &str,
    value: &T,
    ids: &[AgentId],
) -> Result<(), StoreError> {
    let json = serde_json::to_string(value).map_err(corrupt)?;
    let mut tx = store.begin_write().await?;
    upsert_setting_in(&mut tx, key, json).await?;
    forget_in(&mut tx, ids).await?;
    tx.commit().await?;
    Ok(())
}

/// Ids a statement binds at most: far under SQLite's limit on parameters.
const FORGET_CHUNK: usize = 500;

/// The statements behind [`Store::set_setting_forgetting_sessions`], on a
/// connection that is in a transaction: one `UPDATE` for each chunk of at
/// most [`FORGET_CHUNK`] ids, so the number of agents never reaches
/// SQLite's limit on parameters. A container agent's session (in its own
/// home volume) is never forgotten, whatever ids are given, and neither is a
/// sandboxed agent's: its sign-in is a variable the tool carries and its
/// session is the tool's, so a change of this machine's sign-in folder never
/// concerns it. Returns how many sessions were forgotten.
pub(super) async fn forget_in(
    conn: &mut sqlx::SqliteConnection,
    ids: &[AgentId],
) -> Result<u64, StoreError> {
    let mut forgotten = 0;
    for chunk in ids.chunks(FORGET_CHUNK) {
        let mut update = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "UPDATE agents SET harness_session_id = NULL \
             WHERE harness_session_id IS NOT NULL AND closed_at IS NULL \
             AND isolation <> 'container' AND sandbox_json IS NULL AND id IN (",
        );
        let mut each = update.separated(", ");
        for id in chunk {
            each.push_bind(id.to_string());
        }
        update.push(")");
        forgotten += update.build().execute(&mut *conn).await?.rows_affected();
    }
    Ok(forgotten)
}

/// The agents of `store` as the isolation reads them: each read is
/// [`AgentRows`]' own.
pub fn isolation_agents(store: &Store) -> Arc<dyn IsolationAgents> {
    Arc::new(StoreIsolationAgents(store.clone()))
}

/// The store, read as the isolation's [`IsolationAgents`].
struct StoreIsolationAgents(Store);

#[async_trait]
impl IsolationAgents for StoreIsolationAgents {
    async fn get_agent(&self, id: AgentId) -> Result<Option<Agent>, StoreError> {
        AgentRows::get_agent(&self.0, id).await
    }

    async fn has_open_container_agent(&self) -> Result<bool, StoreError> {
        AgentRows::has_open_container_agent(&self.0).await
    }

    async fn container_agent_ids(&self) -> Result<ContainerAgentIds, StoreError> {
        AgentRows::container_agent_ids(&self.0).await
    }

    async fn has_open_sandboxed_agent(&self, kind: SandboxKind) -> Result<bool, StoreError> {
        AgentRows::has_open_sandboxed_agent(&self.0, kind).await
    }

    async fn open_sandboxed_agent_ids(
        &self,
        kind: SandboxKind,
    ) -> Result<Vec<AgentId>, StoreError> {
        AgentRows::open_sandboxed_agent_ids(&self.0, kind).await
    }
}

/// The agents of `store` as the sign-ins read and write them: each is the
/// store's own of the same name.
pub fn sign_in_agents(store: &Store) -> Arc<dyn SignInAgents> {
    Arc::new(StoreSignInAgents(store.clone()))
}

/// The store, read and written as the sign-ins' [`SignInAgents`].
struct StoreSignInAgents(Store);

#[async_trait]
impl SignInAgents for StoreSignInAgents {
    async fn programs_in_use(&self) -> Result<BTreeSet<AgentProgram>, StoreError> {
        AgentRows::programs_in_use(&self.0).await
    }

    async fn save_record_forgetting_sessions(
        &self,
        key: &str,
        record: &SignInsRecord,
        ids: &[AgentId],
    ) -> Result<(), StoreError> {
        set_setting_forgetting_sessions(&self.0, key, record, ids).await
    }
}

/// For a test of what a failed insert leaves behind: while `refused`,
/// the database turns every new agent row down, as it would with a full
/// disk.
#[cfg(test)]
pub(crate) async fn refuse_new_agents(store: &Store, refused: bool) {
    let sql = if refused {
        "CREATE TRIGGER refuse_new_agents BEFORE INSERT ON agents \
         BEGIN SELECT RAISE(ABORT, 'refused for a test'); END"
    } else {
        "DROP TRIGGER refuse_new_agents"
    };
    sqlx::query(sql).execute(store.writer()).await.unwrap();
}

/// For a test of a read that fails: the row of agent `id` is written
/// with a state this build does not know, so any list of agents that
/// holds it cannot be read.
#[cfg(test)]
pub(crate) async fn write_agent_unreadable(store: &Store, id: AgentId) {
    let written = sqlx::query("UPDATE agents SET state = 'SECRET-CANARY-STATE' WHERE id = ?")
        .bind(id.to_string())
        .execute(store.writer())
        .await
        .unwrap();
    assert_eq!(written.rows_affected(), 1, "no row of {id}");
}

/// For a test of what a failed update leaves behind: while `refused`,
/// the database turns every update of an agent row down.
#[cfg(test)]
pub(crate) async fn refuse_agent_updates(store: &Store, refused: bool) {
    let sql = if refused {
        "CREATE TRIGGER refuse_agent_updates BEFORE UPDATE ON agents \
         BEGIN SELECT RAISE(ABORT, 'refused for a test'); END"
    } else {
        "DROP TRIGGER refuse_agent_updates"
    };
    sqlx::query(sql).execute(store.writer()).await.unwrap();
}

/// A store with a repository and one agent of it for each of `names`.
#[cfg(any(test, feature = "test-util"))]
pub async fn seeded(store: &Store, names: &[&str]) -> Vec<Agent> {
    use helmsmith_kernel::store::fixtures::{agent, repo};
    use helmsmith_repositories_service::rows::repos::RepoRows;

    let r = repo("/repos/a");
    store
        .insert_repo(&r)
        .await
        .unwrap_or_else(|e| panic!("the repository was not stored: {e}"));
    let mut out = Vec::new();
    for n in names {
        let a = agent(r.id, n);
        store
            .insert_agent(&a)
            .await
            .unwrap_or_else(|e| panic!("the agent was not stored: {e}"));
        out.push(a);
    }
    out
}

/// An in-memory store holding one repository.
#[cfg(any(test, feature = "test-util"))]
pub async fn store_with_repo() -> (Store, helmsmith_protocol::agent::Repo) {
    use helmsmith_kernel::store::fixtures::repo;
    use helmsmith_repositories_service::rows::repos::RepoRows;

    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e}"));
    let r = repo("/repos/i");
    store
        .insert_repo(&r)
        .await
        .unwrap_or_else(|e| panic!("the repository was not stored: {e}"));
    (store, r)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use helmsmith_protocol::agent::{Agent, AgentState, Delivery, Effort, Isolation, Repo};
    use helmsmith_protocol::ids::{AgentId, RepoId};
    use helmsmith_protocol::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};

    use super::*;
    use helmsmith_kernel::store::fixtures::{agent, expected_copies, git, repo};
    use helmsmith_repositories_service::rows::repos::RepoRows;

    #[tokio::test]
    async fn agent_updates_round_trip() {
        let store = Store::open_in_memory().await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0);
        store
            .update_agent_state(a.id, AgentState::Blocked)
            .await
            .unwrap();
        store
            .set_harness_session(a.id, "new-session")
            .await
            .unwrap();
        let got = store.get_agent(a.id).await.unwrap().unwrap();
        assert_eq!(got.state, AgentState::Blocked);
        assert_eq!(got.harness_session_id.as_deref(), Some("new-session"));
        assert!(store.get_agent(AgentId::new()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn forgetting_sessions_reaches_every_open_agent_however_many_ids_it_is_given() {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, &["Earth", "Mars"]).await;
        for a in &agents {
            store.set_harness_session(a.id, "s1").await.unwrap();
        }
        store.close_agent(agents[1].id, Utc::now()).await.unwrap();
        // More ids than SQLite takes as parameters in one statement.
        let mut ids: Vec<AgentId> = (0..40_000).map(|_| AgentId::new()).collect();
        ids.push(agents[0].id);
        ids.push(agents[1].id);
        set_setting_forgetting_sessions(&store, "k", &1, &ids)
            .await
            .unwrap();
        let first = store.get_agent(agents[0].id).await.unwrap().unwrap();
        let closed = store.get_agent(agents[1].id).await.unwrap().unwrap();
        assert_eq!(first.harness_session_id, None);
        assert_eq!(closed.harness_session_id.as_deref(), Some("s1"), "closed");
    }

    #[tokio::test]
    async fn a_setting_and_the_sessions_are_stored_and_forgotten_together_or_not_at_all() {
        let store = Store::open_in_memory().await.unwrap();
        let a = seeded(&store, &["Earth"]).await.remove(0);
        store.set_harness_session(a.id, "s1").await.unwrap();
        store.set_setting("k", &1).await.unwrap();

        refuse_agent_updates(&store, true).await;
        let refused = set_setting_forgetting_sessions(&store, "k", &2, &[a.id]).await;
        assert!(refused.is_err());
        refuse_agent_updates(&store, false).await;
        assert_eq!(store.get_setting::<i32>("k").await.unwrap(), Some(1));
        let kept = store.get_agent(a.id).await.unwrap().unwrap();
        assert_eq!(kept.harness_session_id.as_deref(), Some("s1"));

        set_setting_forgetting_sessions(&store, "k", &2, &[a.id])
            .await
            .unwrap();
        assert_eq!(store.get_setting::<i32>("k").await.unwrap(), Some(2));
        let after = store.get_agent(a.id).await.unwrap().unwrap();
        assert_eq!(after.harness_session_id, None);
    }

    #[tokio::test]
    async fn closed_agents_hidden_unless_requested() {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, &["Earth", "Mars"]).await;
        let first_close = Utc::now();
        store.close_agent(agents[0].id, first_close).await.unwrap();
        // Closing again keeps the original timestamp and does not error.
        store.close_agent(agents[0].id, Utc::now()).await.unwrap();

        let open = store.list_agents(false).await.unwrap();
        assert_eq!(
            open.iter().map(|a| a.id).collect::<Vec<_>>(),
            vec![agents[1].id]
        );
        let all = store.list_agents(true).await.unwrap();
        assert_eq!(all.len(), 2);
        let closed = store.get_agent(agents[0].id).await.unwrap().unwrap();
        assert_eq!(closed.closed_at, Some(first_close));
    }

    #[tokio::test]
    async fn stale_running_agents_are_marked_dead() {
        let store = Store::open_in_memory().await.unwrap();
        let agents = seeded(&store, &["Mercury", "Venus", "Earth", "Mars", "Jupiter"]).await;
        let states = [
            AgentState::Idle,
            AgentState::Working,
            AgentState::Quiet,
            AgentState::Done,
            AgentState::Blocked,
        ];
        for (a, s) in agents.iter().zip(states) {
            store.update_agent_state(a.id, s).await.unwrap();
        }
        // A closed agent left Quiet is stale too.
        store.close_agent(agents[2].id, Utc::now()).await.unwrap();

        assert_eq!(store.mark_stale_running_agents_dead().await.unwrap(), 2);
        let mut after = Vec::new();
        for a in &agents {
            after.push(store.get_agent(a.id).await.unwrap().unwrap().state);
        }
        assert_eq!(
            after,
            [
                AgentState::Idle,
                AgentState::Dead,
                AgentState::Dead,
                AgentState::Done,
                AgentState::Blocked,
            ]
        );
        assert_eq!(store.mark_stale_running_agents_dead().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_plain_repository_and_its_agent_round_trip() {
        let store = Store::open_in_memory().await.unwrap();
        let r = Repo {
            source_control: None,
            ..repo("/repos/plain")
        };
        let id = r.id;
        store.insert_repo(&r).await.unwrap();
        let a = Agent {
            worktree_path: r.path.clone(),
            branch: None,
            isolation: Isolation::Folder,
            ..agent(id, "Earth")
        };
        let agent_id = a.id;
        store.insert_agent(&a).await.unwrap();

        assert_eq!(
            store.get_repo(id).await.unwrap().unwrap().source_control,
            None
        );
        assert_eq!(
            store.get_agent(agent_id).await.unwrap().unwrap().branch,
            None
        );
        assert_eq!(
            store.get_agent(agent_id).await.unwrap(),
            Some(expected_copies(&a, &r, None))
        );

        store
            .set_repo_source_control(id, Some(&git("main")))
            .await
            .unwrap();
        assert_eq!(
            store.get_repo(id).await.unwrap().unwrap().default_branch(),
            Some("main")
        );
        store.set_repo_source_control(id, None).await.unwrap();
        assert!(store.get_repo(id).await.unwrap().unwrap().is_plain());
    }

    #[tokio::test]
    async fn container_agent_ids_are_read_open_and_closed() {
        let (store, r) = store_with_repo().await;
        let container = |name: &str| Agent {
            isolation: Isolation::Container,
            ..agent(r.id, name)
        };
        assert_eq!(
            store.container_agent_ids().await.unwrap(),
            ContainerAgentIds::default()
        );
        let (open, closed, dead) = (container("Mercury"), container("Venus"), container("Earth"));
        let worktree = agent(r.id, "Mars");
        for a in [&open, &closed, &dead, &worktree] {
            store.insert_agent(a).await.unwrap();
        }
        store.close_agent(closed.id, Utc::now()).await.unwrap();
        store
            .update_agent_state(dead.id, AgentState::Dead)
            .await
            .unwrap();
        let ids = store.container_agent_ids().await.unwrap();
        let mut found = ids.open.clone();
        found.sort_by_key(ToString::to_string);
        let mut want = vec![open.id, dead.id];
        want.sort_by_key(ToString::to_string);
        assert_eq!(found, want, "an open one in any state, Dead included");
        assert_eq!(ids.closed, [closed.id]);
    }

    #[tokio::test]
    async fn a_delivery_is_saved_and_read() {
        let (store, r) = store_with_repo().await;
        let a = Agent {
            isolation: Isolation::Container,
            ..agent(r.id, "Mercury")
        };
        store.insert_agent(&a).await.unwrap();
        assert_eq!(store.get_agent(a.id).await.unwrap().unwrap().delivery, None);
        let first = Delivery {
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            branch: "agent/mercury".into(),
            remote: "https://example.invalid/octo/alpha.git".into(),
            at: Utc::now(),
        };
        store.set_agent_delivery(a.id, &first).await.unwrap();
        let read = store.get_agent(a.id).await.unwrap().unwrap();
        assert_eq!(read.delivery.as_ref(), Some(&first));
        // A second delivery replaces the first; no other member of the row changes.
        let second = Delivery {
            commit: "89abcdef0123456789abcdef0123456789abcdef".into(),
            ..first
        };
        store.set_agent_delivery(a.id, &second).await.unwrap();
        let again = store.get_agent(a.id).await.unwrap().unwrap();
        assert_eq!(again.delivery.as_ref(), Some(&second));
        assert_eq!((again.name, again.state), (a.name, a.state));
        // An unknown agent is no error, as the other setters.
        store
            .set_agent_delivery(AgentId::new(), &second)
            .await
            .unwrap();
    }

    fn strands_box() -> Option<AgentSandbox> {
        Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Locked),
        })
    }

    fn docker_sandboxes() -> Option<AgentSandbox> {
        Some(AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        })
    }

    #[tokio::test]
    async fn an_agent_s_sandbox_is_kept_and_read_back() {
        let (store, r) = store_with_repo().await;
        let boxed = Agent {
            sandbox: strands_box(),
            ..agent(r.id, "Mercury")
        };
        let docker = Agent {
            sandbox: docker_sandboxes(),
            ..agent(r.id, "Venus")
        };
        let bare = agent(r.id, "Earth");
        for a in [&boxed, &docker, &bare] {
            store.insert_agent(a).await.unwrap();
        }
        let (boxed, docker, bare) = (
            expected_copies(&boxed, &r, None),
            expected_copies(&docker, &r, None),
            expected_copies(&bare, &r, None),
        );
        assert_eq!(
            store.get_agent(boxed.id).await.unwrap(),
            Some(boxed.clone())
        );
        assert_eq!(
            store.get_agent(docker.id).await.unwrap(),
            Some(docker.clone())
        );
        assert_eq!(store.get_agent(bare.id).await.unwrap(), Some(bare.clone()));
        let listed = store.list_agents(true).await.unwrap();
        for a in [&boxed, &docker, &bare] {
            assert!(listed.contains(a), "{}", a.name);
        }
        assert!(store
            .has_open_sandboxed_agent(SandboxKind::StrandsBox)
            .await
            .unwrap());
        assert_eq!(
            store
                .open_sandboxed_agent_ids(SandboxKind::StrandsBox)
                .await
                .unwrap(),
            [boxed.id]
        );
        store.close_agent(boxed.id, Utc::now()).await.unwrap();
        assert!(store
            .open_sandboxed_agent_ids(SandboxKind::StrandsBox)
            .await
            .unwrap()
            .is_empty());
        assert!(!store
            .has_open_sandboxed_agent(SandboxKind::StrandsBox)
            .await
            .unwrap());
        assert!(store
            .has_open_sandboxed_agent(SandboxKind::DockerSandboxes)
            .await
            .unwrap());
    }

    /// An open Claude Code agent of each kind of guard, with a session.
    async fn four_agents(store: &Store, repo: RepoId) -> [Agent; 4] {
        let made = [
            agent(repo, "Mercury"),
            Agent {
                sandbox: strands_box(),
                ..agent(repo, "Venus")
            },
            Agent {
                sandbox: docker_sandboxes(),
                ..agent(repo, "Earth")
            },
            Agent {
                isolation: Isolation::Container,
                ..agent(repo, "Mars")
            },
        ];
        for a in &made {
            store.insert_agent(a).await.unwrap();
        }
        made
    }

    #[tokio::test]
    async fn a_sandboxed_agent_is_never_quieted_for_the_machine_s_sign_in_folder() {
        let (store, r) = store_with_repo().await;
        let [plain, ..] = four_agents(&store, r.id).await;
        let open = store
            .open_agents_of(AgentProgram::ClaudeCode)
            .await
            .unwrap();
        assert_eq!(open.iter().map(|a| a.id).collect::<Vec<_>>(), [plain.id]);
    }

    #[tokio::test]
    async fn a_sandboxed_agent_keeps_its_session_when_the_sign_in_folder_changes() {
        let (store, r) = store_with_repo().await;
        let made = four_agents(&store, r.id).await;
        let ids: Vec<AgentId> = made.iter().map(|a| a.id).collect();
        set_setting_forgetting_sessions(&store, "sign_in_folder", &"/path/to/folder", &ids)
            .await
            .unwrap();
        let mut sessions = Vec::new();
        for a in &made {
            let read = store.get_agent(a.id).await.unwrap().unwrap();
            sessions.push((a.name.clone(), read.harness_session_id));
        }
        assert_eq!(
            sessions,
            [
                ("Mercury".to_owned(), None),
                ("Venus".to_owned(), Some("sess".to_owned())),
                ("Earth".to_owned(), Some("sess".to_owned())),
                ("Mars".to_owned(), Some("sess".to_owned())),
            ]
        );
    }

    #[tokio::test]
    async fn an_agent_s_own_turn_settings_round_trip() {
        let (store, r) = store_with_repo().await;
        let a = agent(r.id, "Earth");
        store.insert_agent(&a).await.unwrap();
        assert_eq!(
            store.agent_turn_settings(a.id).await.unwrap(),
            AgentTurnSettings::default()
        );
        let own = AgentTurnSettings {
            model: Some("opus".into()),
            effort: Some(Effort::High),
        };
        store.set_agent_turn_settings(a.id, &own).await.unwrap();
        assert_eq!(store.agent_turn_settings(a.id).await.unwrap(), own);
    }

    #[tokio::test]
    async fn a_patch_writes_only_what_it_names_and_only_to_an_open_agent() {
        let (store, r) = store_with_repo().await;
        let a = agent(r.id, "Earth");
        store.insert_agent(&a).await.unwrap();
        let high = AgentPatch {
            effort: Some(Some(Effort::High)),
            ..AgentPatch::default()
        };
        assert!(store.patch_agent_turn_settings(a.id, &high).await.unwrap());
        let sonnet = AgentPatch {
            model: Some(Some("sonnet".into())),
            ..AgentPatch::default()
        };
        assert!(store
            .patch_agent_turn_settings(a.id, &sonnet)
            .await
            .unwrap());
        let both = AgentTurnSettings {
            model: Some("sonnet".into()),
            effort: Some(Effort::High),
        };
        assert_eq!(
            store.agent_turn_settings(a.id).await.unwrap(),
            both,
            "a model-only patch keeps the effort written before it"
        );

        store.close_agent(a.id, Utc::now()).await.unwrap();
        let clear = AgentPatch {
            model: Some(None),
            effort: Some(None),
        };
        assert!(
            !store.patch_agent_turn_settings(a.id, &clear).await.unwrap(),
            "a closed agent is not written"
        );
        assert_eq!(store.agent_turn_settings(a.id).await.unwrap(), both);
    }

    #[tokio::test]
    async fn an_agent_reads_with_its_own_model_and_effort() {
        let (store, r) = store_with_repo().await;
        let a = agent(r.id, "Earth");
        store.insert_agent(&a).await.unwrap();
        let own = AgentTurnSettings {
            model: Some("sonnet".into()),
            effort: Some(Effort::High),
        };
        store.set_agent_turn_settings(a.id, &own).await.unwrap();
        let a = expected_copies(&a, &r, None);
        let with_own = Agent {
            model: Some("sonnet".into()),
            effort: Some(Effort::High),
            ..a.clone()
        };
        assert_eq!(store.get_agent(a.id).await.unwrap(), Some(with_own.clone()));
        let listed = std::slice::from_ref(&with_own);
        assert_eq!(store.list_agents(true).await.unwrap(), listed);
        assert_eq!(
            store.list_agents_page(false, None, 10).await.unwrap(),
            listed
        );
        assert_eq!(
            store
                .open_agents_of(AgentProgram::ClaudeCode)
                .await
                .unwrap(),
            listed
        );
        // The default settings clear both.
        store
            .set_agent_turn_settings(a.id, &AgentTurnSettings::default())
            .await
            .unwrap();
        assert_eq!(store.get_agent(a.id).await.unwrap(), Some(a.clone()));
        assert_eq!(store.list_agents(true).await.unwrap(), [a]);
    }

    #[tokio::test]
    async fn an_effort_word_this_build_does_not_know_reads_as_none() {
        let (store, r) = store_with_repo().await;
        let a = agent(r.id, "Earth");
        store.insert_agent(&a).await.unwrap();
        // As a newer build might write them.
        sqlx::query("UPDATE agents SET model = 'opus', effort = 'ultra' WHERE id = ?")
            .bind(a.id.to_string())
            .execute(store.writer())
            .await
            .unwrap();
        let stored = Agent {
            model: Some("opus".into()),
            effort: None,
            ..expected_copies(&a, &r, None)
        };
        let read = store.get_agent(a.id).await;
        assert!(
            matches!(&read, Ok(Some(got)) if *got == stored),
            "the agent reads with no effort: {read:?}"
        );
        let listed = store.list_agents(true).await;
        assert!(
            matches!(&listed, Ok(all) if *all == [stored.clone()]),
            "the list reads it so too: {listed:?}"
        );
        assert_eq!(
            store.agent_turn_settings(a.id).await.unwrap(),
            AgentTurnSettings {
                model: Some("opus".into()),
                effort: None
            }
        );
    }
}
