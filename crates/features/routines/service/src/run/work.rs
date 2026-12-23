//! A routine's work read: which of its runs have work not yet pushed or
//! merged in their copies. The runs looked at are its `started` runs, newest
//! first, whose intent names an agent with no turn in flight; a plain
//! folder's are left out. At most [`WORK_RUNS_MAX`] are counted, after the
//! left-out runs are dropped; at most [`WORK_READS_AT_ONCE`] agents are read
//! at once; the whole read answers within [`WORK_READ_WITHIN`], every run not
//! read by then counted unread, and the reads still out dropped (their git
//! killed with them). One read per routine at a time: a second caller joins
//! the one out.
//!
//! The log holds the routine's id and the counts: never a path, a branch or
//! a file name.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::future::{BoxFuture, FutureExt as _, Shared};
use futures::stream::{self, StreamExt as _};
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::ids::{IntentId, RoutineId, RoutineRunId};
use helmsmith_protocol::routine::{RoutineWork, WorkRun, WORK_RUNS_MAX};
use sqlx::Row as _;

use super::ports::{RunParts, WorkSeen};
use crate::error::RoutineError;
use crate::service::RoutineService;

/// The most agents a work read reads at once.
pub const WORK_READS_AT_ONCE: usize = 4;
/// The most time a whole work read takes: under the app's 60 s command
/// timeout.
pub const WORK_READ_WITHIN: Duration = Duration::from_secs(10);

/// The work read out for each routine, which a second caller joins.
pub(crate) type WorkReadsOut =
    Mutex<HashMap<RoutineId, Shared<BoxFuture<'static, Option<RoutineWork>>>>>;

fn lock(
    m: &WorkReadsOut,
) -> MutexGuard<'_, HashMap<RoutineId, Shared<BoxFuture<'static, Option<RoutineWork>>>>> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl RoutineService {
    /// Which of routine `id`'s runs have work not yet pushed or merged.
    ///
    /// # Errors
    ///
    /// [`RoutineError::NotFound`] for no such routine; [`RoutineError::Store`]
    /// when its runs cannot be read.
    pub async fn work(&self, id: RoutineId) -> Result<RoutineWork, RoutineError> {
        let exists = sqlx::query_scalar::<_, i64>("SELECT 1 FROM routines WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.store().reader())
            .await
            .map_err(StoreError::from)?;
        if exists.is_none() {
            return Err(RoutineError::NotFound);
        }
        let out = self.work_reads_out();
        let read = {
            let mut reads = lock(out);
            reads
                .entry(id)
                .or_insert_with(|| self.clone().read_work(id).boxed().shared())
                .clone()
        };
        let answer = read.clone().await;
        {
            let mut reads = lock(out);
            if reads.get(&id).is_some_and(|held| held.ptr_eq(&read)) {
                reads.remove(&id);
            }
        }
        answer.ok_or_else(|| {
            RoutineError::Store(StoreError::Corrupt(
                "a routine's runs could not be read".into(),
            ))
        })
    }

    /// The read itself; `None` when the runs cannot be read.
    async fn read_work(self, id: RoutineId) -> Option<RoutineWork> {
        let empty = RoutineWork {
            waiting: Vec::new(),
            unread: Vec::new(),
            looked_at: 0,
            more: false,
        };
        let deadline = tokio::time::Instant::now() + WORK_READ_WITHIN;
        let Some(parts) = self.run_parts().cloned() else {
            return Some(empty);
        };
        let started = match started_runs(&self, id).await {
            Ok(started) => started,
            Err(e) => {
                tracing::warn!(routine = %id, class = e.class(), "a routine's runs not read for work");
                return None;
            }
        };
        let candidates: Vec<WorkRun> =
            tokio::time::timeout_at(deadline, candidates(&parts, started))
                .await
                .unwrap_or_default();
        let seen = read_agents(&parts, &candidates, deadline).await;
        let work = counted(&candidates, &seen);
        tracing::debug!(
            routine = %id,
            waiting = work.waiting.len(),
            unread = work.unread.len(),
            looked_at = work.looked_at,
            more = work.more,
            "a routine's work read"
        );
        Some(work)
    }
}

/// Routine `id`'s `started` runs with an intent, newest first.
async fn started_runs(
    service: &RoutineService,
    id: RoutineId,
) -> Result<Vec<(RoutineRunId, IntentId, DateTime<Utc>)>, StoreError> {
    let rows = sqlx::query(
        "SELECT id, intent_id, created_at FROM routine_runs \
         WHERE routine_id = ? AND state = 'started' AND intent_id IS NOT NULL \
         ORDER BY created_at DESC, rowid DESC",
    )
    .bind(id.to_string())
    .fetch_all(service.store().reader())
    .await?;
    let mut runs = Vec::with_capacity(rows.len());
    for row in rows {
        let run: String = row.try_get("id")?;
        let intent: String = row.try_get("intent_id")?;
        let created: String = row.try_get("created_at")?;
        let (Ok(run), Ok(intent), Ok(created)) = (
            run.parse::<RoutineRunId>(),
            intent.parse::<IntentId>(),
            DateTime::parse_from_rfc3339(&created),
        ) else {
            return Err(StoreError::Corrupt(
                "a routine run row does not read".into(),
            ));
        };
        runs.push((run, intent, created.with_timezone(&Utc)));
    }
    Ok(runs)
}

/// The runs looked at: each one whose intent names an agent with no turn in
/// flight (a working agent's work is not waiting yet).
async fn candidates(
    parts: &RunParts,
    started: Vec<(RoutineRunId, IntentId, DateTime<Utc>)>,
) -> Vec<WorkRun> {
    let mut runs = Vec::new();
    for (run, intent, created_at) in started {
        let Ok(Some(read)) = parts.solo.intent_of(intent).await else {
            continue;
        };
        let Some(agent) = read.agent else {
            continue;
        };
        if parts.solo.turn_in_flight(agent) {
            continue;
        }
        runs.push(WorkRun {
            run,
            created_at,
            intent,
            agent,
            agent_open: read.agent_open,
        });
    }
    runs
}

/// What each candidate's agent holds, by its place: read at most
/// [`WORK_READS_AT_ONCE`] at once, newest first, until the newest
/// [`WORK_RUNS_MAX`] not left out are known or the deadline passes; `None`
/// for a run not read.
async fn read_agents(
    parts: &RunParts,
    candidates: &[WorkRun],
    deadline: tokio::time::Instant,
) -> Vec<Option<WorkSeen>> {
    let mut seen = vec![None; candidates.len()];
    let work = parts.work.clone();
    let agents: Vec<_> = candidates.iter().map(|run| run.agent).collect();
    let mut reads = stream::iter(agents.into_iter().enumerate())
        .map(move |(ix, agent)| {
            let work = work.clone();
            async move { (ix, work.work_of(agent).await) }
        })
        .buffer_unordered(WORK_READS_AT_ONCE);
    while known(&seen) < WORK_RUNS_MAX {
        match tokio::time::timeout_at(deadline, reads.next()).await {
            Ok(Some((ix, read))) => seen[ix] = Some(read),
            Ok(None) | Err(_) => break,
        }
    }
    seen
}

/// How many runs not left out are known in the newest unbroken stretch.
fn known(seen: &[Option<WorkSeen>]) -> usize {
    seen.iter()
        .map_while(|read| *read)
        .filter(|read| *read != WorkSeen::LeftOut)
        .count()
}

/// The answer: the newest [`WORK_RUNS_MAX`] runs not left out, each waiting,
/// clean, or unread (read so, or not read by the deadline); `more` when runs
/// were left past them.
fn counted(candidates: &[WorkRun], seen: &[Option<WorkSeen>]) -> RoutineWork {
    let mut work = RoutineWork {
        waiting: Vec::new(),
        unread: Vec::new(),
        looked_at: 0,
        more: false,
    };
    let mut looked_at = 0;
    for (run, read) in candidates.iter().zip(seen) {
        if looked_at == WORK_RUNS_MAX {
            work.more = true;
            break;
        }
        match read {
            Some(WorkSeen::LeftOut) => continue,
            Some(WorkSeen::Waiting) => work.waiting.push(run.clone()),
            Some(WorkSeen::Clean) => {}
            Some(WorkSeen::Unread) | None => work.unread.push(run.clone()),
        }
        looked_at += 1;
    }
    work.looked_at = u32::try_from(looked_at).unwrap_or(u32::MAX);
    work
}
