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

/// A work read out, which every caller joins: its answer, `None` when it
/// ended without one.
type SharedRead = Shared<BoxFuture<'static, Option<Option<Result<RoutineWork, WorkFail>>>>>;

/// The work read out for each routine, by the number it was given, and the
/// next number.
#[derive(Default)]
pub(crate) struct ReadsOut {
    next: u64,
    out: HashMap<RoutineId, (u64, SharedRead)>,
}

/// The work reads out, which a second caller joins.
pub(crate) type WorkReadsOut = Mutex<ReadsOut>;

fn lock(m: &WorkReadsOut) -> MutexGuard<'_, ReadsOut> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl RoutineService {
    /// How many routines have a work read out.
    #[cfg(test)]
    pub(crate) fn work_reads_waiting(&self) -> usize {
        lock(self.work_reads_out()).out.len()
    }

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
        // Not wired: 503, as the route's table says, never an empty answer.
        if self.run_parts().is_none() {
            return Err(RoutineError::RunsUnavailable);
        }
        let read = self.joined_read(id);
        let answer = read.await.flatten();
        if let Some(Err(WorkFail::TooLong)) = answer {
            return Err(RoutineError::WorkTooLong);
        }
        answer.and_then(Result::ok).ok_or_else(|| {
            RoutineError::Store(StoreError::Corrupt(
                "a routine's runs could not be read".into(),
            ))
        })
    }

    /// The read out for routine `id`, or a new one. A new read runs on its
    /// own, on the runs' task scope when they are wired, so a caller that
    /// goes leaves it running to its deadline (its git killed with it there);
    /// it takes its own entry away as it ends, so no caller ever joins a read
    /// that ended.
    fn joined_read(&self, id: RoutineId) -> SharedRead {
        let mut reads = lock(self.work_reads_out());
        if let Some((_, read)) = reads.out.get(&id) {
            return read.clone();
        }
        let number = reads.next;
        reads.next += 1;
        let service = self.clone();
        let work = async move {
            let answer = service.clone().read_work(id).await;
            let mut reads = lock(service.work_reads_out());
            if reads.out.get(&id).is_some_and(|(held, _)| *held == number) {
                reads.out.remove(&id);
            }
            answer
        };
        let read: SharedRead = match self.run_parts() {
            Some(parts) => {
                // The caller's git program goes with it (a test's scratch
                // git; nothing in the daemon itself).
                let handle = parts.tasks.spawn(helmsmith_kernel::git::carried(work));
                async move { handle.await.ok() }.boxed().shared()
            }
            None => async move { Some(work.await) }.boxed().shared(),
        };
        reads.out.insert(id, (number, read.clone()));
        read
    }

    /// The read itself, in pages of the newest runs; `None` when the runs
    /// cannot be read.
    async fn read_work(self, id: RoutineId) -> Option<Result<RoutineWork, WorkFail>> {
        let deadline = tokio::time::Instant::now() + WORK_READ_WITHIN;
        let mut work = RoutineWork {
            waiting: Vec::new(),
            unread: Vec::new(),
            looked_at: 0,
            more: false,
        };
        let Some(parts) = self.run_parts().cloned() else {
            return Some(Ok(work));
        };
        let mut offset = 0;
        let mut known_any = false;
        while (work.looked_at as usize) < WORK_RUNS_MAX {
            let page = match tokio::time::timeout_at(deadline, started_runs(&self, id, offset))
                .await
            {
                Ok(Ok(page)) => page,
                Ok(Err(e)) => {
                    tracing::warn!(routine = %id, class = e.class(), "a routine's runs not read for work");
                    return None;
                }
                Err(_) => return Some(out_of_time(work, known_any)),
            };
            let last = page.len() < WORK_PAGE;
            offset += page.len();
            let Ok(candidates) = tokio::time::timeout_at(deadline, candidates(&parts, page)).await
            else {
                return Some(out_of_time(work, known_any));
            };
            known_any = true;
            let left = WORK_RUNS_MAX - work.looked_at as usize;
            let seen = read_agents(&parts, &candidates, deadline, left).await;
            let full = counted_into(&mut work, &candidates, &seen);
            if full || (!last && work.looked_at as usize == WORK_RUNS_MAX) {
                work.more = true;
                break;
            }
            if last {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                work.more = true;
                break;
            }
        }
        tracing::debug!(
            routine = %id,
            waiting = work.waiting.len(),
            unread = work.unread.len(),
            looked_at = work.looked_at,
            more = work.more,
            "a routine's work read"
        );
        Some(Ok(work))
    }
}

/// How a work read failed, besides its runs not reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkFail {
    /// The deadline passed before any run was known.
    TooLong,
}

/// The deadline passed: what was counted, with `more`, once any run was
/// known; else an error, never an empty "nothing waiting".
fn out_of_time(mut work: RoutineWork, known_any: bool) -> Result<RoutineWork, WorkFail> {
    if known_any {
        work.more = true;
        Ok(work)
    } else {
        Err(WorkFail::TooLong)
    }
}

/// How many of a routine's runs are read at once, newest first: a little
/// over [`WORK_RUNS_MAX`], so one page usually holds them.
const WORK_PAGE: usize = 64;

/// A page of routine `id`'s `started` runs with an intent, newest first,
/// past the `offset` newest.
async fn started_runs(
    service: &RoutineService,
    id: RoutineId,
    offset: usize,
) -> Result<Vec<(RoutineRunId, IntentId, DateTime<Utc>)>, StoreError> {
    let rows = sqlx::query(
        "SELECT id, intent_id, created_at FROM routine_runs \
         WHERE routine_id = ? AND state = 'started' AND intent_id IS NOT NULL \
         ORDER BY created_at DESC, rowid DESC LIMIT ? OFFSET ?",
    )
    .bind(id.to_string())
    .bind(i64::try_from(WORK_PAGE).unwrap_or(i64::MAX))
    .bind(i64::try_from(offset).unwrap_or(i64::MAX))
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
/// [`WORK_READS_AT_ONCE`] at once, newest first, until the newest `left` not
/// left out are known or the deadline passes; `None` for a run not read.
async fn read_agents(
    parts: &RunParts,
    candidates: &[WorkRun],
    deadline: tokio::time::Instant,
    left: usize,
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
    while known(&seen) < left {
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

/// Counts `candidates` into `work`, newest first, until [`WORK_RUNS_MAX`]
/// runs not left out are counted: each waiting, clean, or unread (read so,
/// or not read by the deadline). Whether runs were left past them.
fn counted_into(work: &mut RoutineWork, candidates: &[WorkRun], seen: &[Option<WorkSeen>]) -> bool {
    let mut looked_at = work.looked_at as usize;
    let mut left_past = false;
    for (run, read) in candidates.iter().zip(seen) {
        if looked_at == WORK_RUNS_MAX {
            left_past = true;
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
    left_past
}
