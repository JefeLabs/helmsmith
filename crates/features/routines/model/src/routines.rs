//! What the routines' feature holds of the routines of the daemon the shell
//! is connected to, which is the shown runtime's: the routines and the flow
//! types a read gives, when that read was made by the daemon's clock, the
//! runs of each routine whose History was read, and the runs the daemon's
//! events change. GPUI-free; its own actions ([`RoutinesAction`]) and the
//! daemon's events drive it.
//!
//! The routines are unknown until a read answers, never empty for unknown,
//! and a failed read leaves the last known ones. `routines_changed` marks
//! them to be read again ([`RoutinesModel::reread_wanted`]). A read begun
//! before an event never undoes a run the event changed: the runs events
//! changed since the read began are kept over the answer's.
//!
//! Nothing here logs a label, a prompt, a schedule line, a zone, a reason or
//! a daemon's sentence: ids and counts only. The model's `Debug` prints
//! counts.

use std::collections::{HashMap, VecDeque};
use std::fmt;

use chrono::{DateTime, Utc};
use helmsmith_desktop_model::shell_model::{FeatureAction, FeatureId};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::routine::{
    Routine, RoutineRun, RoutineRunsPage, RoutineWork, Routines, RunState,
};

/// The routines' feature, as its actions name it.
pub const FEATURE: FeatureId = FeatureId("routines");

/// What happened to the routines: from the watch, the view or a command's
/// answer.
#[derive(Debug, Clone, PartialEq)]
pub enum RoutinesAction {
    /// The watch began its read of the routines numbered so.
    ReadStarted(u64),
    /// One read's answer, numbered as it began.
    Read(RoutinesRead),
    /// The connection dropped: the routines are read again at the next
    /// connect.
    Stale,
    /// A routine as a command's answer has it (boxed: the other actions are
    /// small).
    Upserted(Box<Routine>),
    /// A routine a delete's answer says is gone.
    Removed(RoutineId),
    /// A page of `routine`'s runs, newest first; `older` when it is the page
    /// before the oldest held ("Show older"), else the first page.
    RunsRead {
        routine: RoutineId,
        page: RoutineRunsPage,
        older: bool,
    },
    /// A run as Run now's or Cancel's answer has it.
    RunChanged(Box<RoutineRun>),
    /// Runs-seen was sent with this `read_at`.
    SeenSent(DateTime<Utc>),
    /// A work read of `routine`: its answer, or `None` when it failed.
    WorkRead {
        routine: RoutineId,
        work: Option<RoutineWork>,
    },
}

impl From<RoutinesAction> for FeatureAction {
    fn from(action: RoutinesAction) -> Self {
        FeatureAction::new(FEATURE, action)
    }
}

/// What one read of the watch brought: the routines, or `None` with why not
/// as a person reads it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RoutinesRead {
    /// The watch's number of this read, counted from 1.
    pub number: u64,
    pub routines: Option<Routines>,
    pub failure: Option<String>,
}

/// A routine's runs the app holds, newest first, and whether the daemon has
/// older ones.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeldRuns {
    pub runs: Vec<RoutineRun>,
    pub more: bool,
}

/// The routines of one daemon, as the model has them.
#[derive(Clone, Default)]
pub struct RoutinesModel {
    /// `None` while not known.
    routines: Option<Vec<Routine>>,
    flow_types: Vec<FlowTypeName>,
    /// The newest `Routines.read_at` held.
    read_at: Option<DateTime<Utc>>,
    /// The `read_at` runs-seen was last sent with.
    seen_sent: Option<DateTime<Utc>>,
    /// Each routine's runs whose History was read.
    runs: HashMap<RoutineId, HeldRuns>,
    /// The runs events (or a command's answer) changed since the last read
    /// began, as they changed them.
    touched: HashMap<RoutineRunId, RoutineRun>,
    reread: bool,
    /// The number `ReadStarted` was given last.
    last_begun: u64,
    /// The highest number loaded.
    last_loaded: u64,
    /// Why the last read failed, while it is the last.
    failure: Option<String>,
    /// Each routine's last work read.
    work: HashMap<RoutineId, RoutineWork>,
    /// How many runs of each routine changed since the model was made.
    run_changes: HashMap<RoutineId, u64>,
    /// The runs live events brought, not yet taken, each once per state.
    news: Vec<RoutineRun>,
    /// The last state each run was news in.
    news_states: HashMap<RoutineRunId, RunState>,
    /// Routines reloads plus run updates, since the model was made.
    changes: u64,
    /// The last [`CHANGES_KEPT`] changes, numbered.
    recent: VecDeque<(u64, Change)>,
}

/// The changes [`RoutinesModel::changed_in`] can tell apart.
const CHANGES_KEPT: usize = 64;

/// A change the calendar may need to read again for: a reload, or a run
/// shown between `first` and `last` (a missed row's span, else one time).
#[derive(Debug, Clone, Copy)]
enum Change {
    Reload,
    Run {
        first: DateTime<Utc>,
        last: DateTime<Utc>,
    },
}

impl fmt::Debug for RoutinesModel {
    /// Counts and numbers only: a routine's label, prompt, schedule and a
    /// run's reason never.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoutinesModel")
            .field("routines", &self.routines.as_ref().map(Vec::len))
            .field("flow_types", &self.flow_types.len())
            .field("histories", &self.runs.len())
            .field("touched", &self.touched.len())
            .field("reread", &self.reread)
            .field("last_begun", &self.last_begun)
            .field("last_loaded", &self.last_loaded)
            .field("failed", &self.failure.is_some())
            .field("news", &self.news.len())
            .finish()
    }
}

impl RoutinesModel {
    /// The routines in the daemon's order; `None` while not known.
    pub fn routines(&self) -> Option<&[Routine]> {
        self.routines.as_deref()
    }

    /// The flow types the daemon accepts; empty while not known.
    pub fn flow_types(&self) -> &[FlowTypeName] {
        &self.flow_types
    }

    /// The routine `id`, if held.
    pub fn routine(&self, id: RoutineId) -> Option<&Routine> {
        self.routines.as_ref()?.iter().find(|r| r.id == id)
    }

    /// The runs of `id` held, newest first, once its History was read.
    pub fn runs(&self, id: RoutineId) -> Option<&HeldRuns> {
        self.runs.get(&id)
    }

    /// The runs that need the person, summed over the routines.
    pub fn runs_need_you(&self) -> u32 {
        self.routines
            .iter()
            .flatten()
            .map(|r| r.runs_need_you)
            .fold(0, u32::saturating_add)
    }

    /// The newest `Routines.read_at` held: the daemon's clock when it read
    /// the routines held; `None` before a read.
    pub fn read_at(&self) -> Option<DateTime<Utc>> {
        self.read_at
    }

    /// `read_at`, when runs-seen was not sent with it (or a later one) yet.
    pub fn seen_to_send(&self) -> Option<DateTime<Utc>> {
        let at = self.read_at?;
        match self.seen_sent {
            Some(sent) if sent >= at => None,
            _ => Some(at),
        }
    }

    /// The routines may be wrong: the watch should read again.
    pub fn reread_wanted(&self) -> bool {
        self.reread
    }

    /// Why the last read failed, while it is the last.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// A read began and its answer has not been loaded.
    pub fn reading(&self) -> bool {
        self.last_begun > self.last_loaded
    }

    /// Routine `id`'s last work read, if any answered.
    pub fn work(&self, id: RoutineId) -> Option<&RoutineWork> {
        self.work.get(&id)
    }

    /// How many of routine `id`'s runs changed so far: a work read's trigger.
    pub fn run_changes(&self, id: RoutineId) -> u64 {
        self.run_changes.get(&id).copied().unwrap_or(0)
    }

    /// Routines reloads plus run updates, since the model was made.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Whether a change after `since` is a routines reload, or a run update
    /// whose shown time is in [`from`, `to`). The last 64 changes are kept;
    /// older is true.
    pub fn changed_in(&self, since: u64, from: DateTime<Utc>, to: DateTime<Utc>) -> bool {
        if since >= self.changes {
            return false;
        }
        let kept_from = self
            .recent
            .front()
            .map_or(self.changes, |(number, _)| *number);
        if since.saturating_add(1) < kept_from {
            return true;
        }
        self.recent
            .iter()
            .filter(|(number, _)| *number > since)
            .any(|(_, change)| match change {
                Change::Reload => true,
                Change::Run { first, last } => *first < to && *last >= from,
            })
    }

    /// Counts a change, keeping the last [`CHANGES_KEPT`].
    fn changed(&mut self, change: Change) {
        self.changes += 1;
        self.recent.push_back((self.changes, change));
        while self.recent.len() > CHANGES_KEPT {
            self.recent.pop_front();
        }
    }

    /// Applies `action`; whether anything held changed.
    pub fn apply(&mut self, action: RoutinesAction) -> bool {
        match action {
            RoutinesAction::ReadStarted(number) => {
                let was = self.reading();
                self.reread = false;
                self.touched.clear();
                self.last_begun = number;
                was != self.reading()
            }
            RoutinesAction::Read(read) => self.load(read),
            RoutinesAction::Stale => !std::mem::replace(&mut self.reread, true),
            RoutinesAction::Upserted(routine) => self.upsert(*routine),
            RoutinesAction::Removed(id) => self.remove(id),
            RoutinesAction::RunsRead {
                routine,
                page,
                older,
            } => self.load_runs(routine, page, older),
            RoutinesAction::RunChanged(run) => self.run_updated(*run),
            RoutinesAction::WorkRead { routine, work } => match work {
                Some(work) => self.work.insert(routine, work.clone()).as_ref() != Some(&work),
                None => false,
            },
            RoutinesAction::SeenSent(at) => {
                let newer = self.seen_sent.is_none_or(|sent| at > sent);
                if newer {
                    self.seen_sent = Some(at);
                }
                newer
            }
        }
    }

    /// `routines_changed` marks the routines to be read again;
    /// `routine_run_updated` holds the run. Any other kind is `false`.
    pub fn apply_event(&mut self, kind: &EventKind) -> bool {
        match kind {
            EventKind::RoutinesChanged {} => !std::mem::replace(&mut self.reread, true),
            EventKind::RoutineRunUpdated(run) => {
                let news = self.news_states.insert(run.id, run.state) != Some(run.state);
                if news {
                    self.news.push((**run).clone());
                }
                self.run_updated((**run).clone()) || news
            }
            _ => false,
        }
    }

    /// The runs live events brought since the last take, in the order they
    /// came, each once per state: never a read's.
    pub fn take_news(&mut self) -> Vec<RoutineRun> {
        std::mem::take(&mut self.news)
    }

    /// Whether news waits to be taken.
    pub fn has_news(&self) -> bool {
        !self.news.is_empty()
    }

    /// Takes a read's answer. An answer numbered below the last loaded
    /// changes nothing; a failed one keeps the routines last known and says
    /// why.
    fn load(&mut self, read: RoutinesRead) -> bool {
        let RoutinesRead {
            number,
            routines,
            failure,
        } = read;
        if number < self.last_loaded {
            tracing::debug!(
                number,
                last_loaded = self.last_loaded,
                "an older read's answer is not loaded"
            );
            return false;
        }
        self.last_loaded = number;
        let Some(answer) = routines else {
            tracing::debug!(number, "the routines' read failed");
            self.failure = failure;
            return true;
        };
        let Routines {
            routines,
            flow_types,
            read_at,
        } = answer;
        let routines: Vec<Routine> = routines
            .into_iter()
            .map(|routine| self.keep_touched(routine))
            .collect();
        tracing::debug!(
            number,
            routines = routines.len(),
            need_you = routines.iter().map(|r| r.runs_need_you).sum::<u32>(),
            "routines loaded"
        );
        let held: Vec<RoutineId> = routines.iter().map(|r| r.id).collect();
        self.runs.retain(|id, _| held.contains(id));
        self.routines = Some(routines);
        self.flow_types = flow_types;
        self.read_at = Some(self.read_at.map_or(read_at, |held| held.max(read_at)));
        self.failure = None;
        self.changed(Change::Reload);
        true
    }

    /// `routine` as the answer has it, but with the last run an event
    /// brought since the read began when that run is not older.
    fn keep_touched(&self, mut routine: Routine) -> Routine {
        let touched = self
            .touched
            .values()
            .filter(|run| run.routine_id == routine.id)
            .max_by_key(|run| (run.created_at, run.id));
        if let Some(run) = touched {
            let newer = routine
                .last_run
                .as_ref()
                .is_none_or(|last| last.id == run.id || run.created_at >= last.created_at);
            if newer {
                routine.last_run = Some(run.clone());
            }
        }
        routine
    }

    fn upsert(&mut self, routine: Routine) -> bool {
        let Some(routines) = self.routines.as_mut() else {
            return false;
        };
        match routines.iter_mut().find(|held| held.id == routine.id) {
            Some(held) if *held == routine => false,
            Some(held) => {
                *held = routine;
                true
            }
            None => {
                routines.push(routine);
                true
            }
        }
    }

    fn remove(&mut self, id: RoutineId) -> bool {
        self.runs.remove(&id);
        let Some(routines) = self.routines.as_mut() else {
            return false;
        };
        let before = routines.len();
        routines.retain(|r| r.id != id);
        before != routines.len()
    }

    /// A page of runs: the first replaces what was held, an older one is
    /// added after it, each run once; a run an event changed since the
    /// routines' read began keeps the event's copy.
    fn load_runs(&mut self, routine: RoutineId, page: RoutineRunsPage, older: bool) -> bool {
        let RoutineRunsPage { runs, more } = page;
        let runs: Vec<RoutineRun> = runs
            .into_iter()
            .map(|run| self.touched.get(&run.id).cloned().unwrap_or(run))
            .collect();
        tracing::debug!(routine = %routine, runs = runs.len(), more, older, "a routine's runs loaded");
        let held = self.runs.entry(routine).or_default();
        let before = held.clone();
        if older {
            for run in runs {
                if !held.runs.iter().any(|h| h.id == run.id) {
                    held.runs.push(run);
                }
            }
        } else {
            held.runs = runs;
        }
        held.more = more;
        *held != before
    }

    /// Holds `run`: kept over a read begun before it; in place of its row in
    /// its routine's History, or at the top when newer than every row held;
    /// its routine's last run when not older. The count of runs that need
    /// the person is the next read's.
    fn run_updated(&mut self, run: RoutineRun) -> bool {
        // Held for the next read whatever else holds it: that is a change.
        let mut changed = self.touched.insert(run.id, run.clone()).as_ref() != Some(&run);
        *self.run_changes.entry(run.routine_id).or_default() += 1;
        let shown = run.shown_at();
        let first = match run.state {
            RunState::Missed => run.first_missed.unwrap_or(shown),
            _ => shown,
        };
        self.changed(Change::Run { first, last: shown });
        if let Some(held) = self.runs.get_mut(&run.routine_id) {
            match held.runs.iter_mut().find(|h| h.id == run.id) {
                Some(row) => {
                    changed |= *row != run;
                    *row = run.clone();
                }
                None => {
                    let newest = held
                        .runs
                        .iter()
                        .all(|h| (run.created_at, run.id) > (h.created_at, h.id));
                    if newest {
                        held.runs.insert(0, run.clone());
                        changed = true;
                    }
                }
            }
        }
        if let Some(routine) = self
            .routines
            .as_mut()
            .and_then(|routines| routines.iter_mut().find(|r| r.id == run.routine_id))
        {
            let moves = routine
                .last_run
                .as_ref()
                .is_none_or(|last| last.id == run.id || run.created_at >= last.created_at);
            if moves && routine.last_run.as_ref() != Some(&run) {
                routine.last_run = Some(run);
                changed = true;
            }
        }
        changed
    }
}
