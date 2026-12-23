//! A range's due times, runs and missed times, and each day's facts, for the
//! routines' calendar: one bounded walk serves the week and the month.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::prompt_operation::{CapSetting, AUTOMATIC_AT_ONCE};
use helmsmith_protocol::routine::{
    BusyWindow, CutWhy, DayFacts, MissedTime, RoutineDue, RoutineRun, RunOutcome, RunState,
    ScheduleCut, ScheduleDays, ScheduleSpan, SCHEDULE_DAYS_STARTS_MAX, SCHEDULE_DAY_MAX_HOURS,
    SCHEDULE_TIMES_MAX,
};

use super::check::cap_of;
use super::due::Schedule;
use crate::rows::counts_toward_caps;

/// A routine as the walk reads it.
#[derive(Clone)]
pub struct SpanRoutine {
    pub id: RoutineId,
    pub label: String,
    /// Its lines, when they read.
    pub schedule: Option<Schedule>,
    /// The routine clock keeps it: it has times ahead.
    pub ahead: bool,
    pub considered_until: Option<DateTime<Utc>>,
    /// The seam when `considered_until` is unset.
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub runs_a_day: CapSetting,
}

/// What the walk reads: the day starts, the routines and their rows.
pub struct SpanInput<'a> {
    pub starts: &'a [DateTime<Utc>],
    pub routines: &'a [SpanRoutine],
    /// Runs that may be shown in the span; never missed rows.
    pub runs: &'a [RoutineRun],
    /// Missed rows whose due times may meet the span.
    pub missed: &'a [RoutineRun],
    /// The started runs whose intent is still queued.
    pub queued: &'a [RoutineRunId],
    /// The store read was full: its rows are complete before this instant only.
    pub rows_complete_until: Option<DateTime<Utc>>,
    /// The most due and missed times counted for the facts.
    pub max_count: usize,
    /// The most due and missed times kept as blocks.
    pub max_times: usize,
    /// The most runs kept.
    pub max_runs: usize,
}

/// Whether `starts` can be read: 2 to `max` instants, strictly up, each gap
/// at most `SCHEDULE_DAY_MAX_HOURS`.
///
/// # Errors
///
/// The route's sentence for the first rule broken.
pub fn check_starts(starts: &[DateTime<Utc>], max: usize) -> Result<(), &'static str> {
    if !(2..=max).contains(&starts.len()) {
        return Err(if max >= SCHEDULE_DAYS_STARTS_MAX {
            MONTH_STARTS
        } else {
            WEEK_STARTS
        });
    }
    let longest = TimeDelta::hours(SCHEDULE_DAY_MAX_HOURS);
    let fits = starts
        .windows(2)
        .all(|pair| matches!(pair, [a, b] if a < b && *b - *a <= longest));
    if fits {
        Ok(())
    } else {
        Err(STARTS_ORDER)
    }
}

const WEEK_STARTS: &str = "the week's times need 2 to 9 day starts";
const MONTH_STARTS: &str = "the month's counts need 2 to 43 day starts";
const STARTS_ORDER: &str = "day starts go up, at most 26 hours apart";

/// A week. `spent` is asked before each due or missed time is walked; once
/// it answers true, the walk stops there and the cut says `Late`.
pub fn span_of(input: &SpanInput<'_>, spent: &mut dyn FnMut() -> bool) -> ScheduleSpan {
    let mut blocks = Blocks::new(input);
    let walked = walk(input, spent, Some(&mut blocks));
    let cut_at = match (walked.stop.map(|s| s.at), blocks.cut) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let cut = cut_of(input.starts, cut_at, walked.stop);
    let kept = blocks.answer(input, cut_at);
    ScheduleSpan {
        starts: input.starts.to_vec(),
        due: kept.due,
        runs: kept.runs,
        missed: kept.missed,
        queued: kept.queued,
        days: walked.days,
        cut,
    }
}

/// A month: the same walk, keeping no block.
pub fn days_of(input: &SpanInput<'_>, spent: &mut dyn FnMut() -> bool) -> ScheduleDays {
    let walked = walk(input, spent, None);
    ScheduleDays {
        starts: input.starts.to_vec(),
        days: walked.days,
        cut: cut_of(input.starts, walked.stop.map(|s| s.at), walked.stop),
    }
}

/// The answer's cut: where it stops, when that is before the last start.
fn cut_of(
    starts: &[DateTime<Utc>],
    at: Option<DateTime<Utc>>,
    stop: Option<Stop>,
) -> Option<ScheduleCut> {
    let last = starts.last()?;
    let at = at.filter(|at| at < last)?;
    let why = if stop.is_some_and(|s| s.late) {
        CutWhy::Late
    } else {
        CutWhy::Full
    };
    Some(ScheduleCut { at, why })
}

/// Where the walk stopped; `late`: the deadline stopped it.
#[derive(Clone, Copy)]
struct Stop {
    at: DateTime<Utc>,
    late: bool,
}

struct Walked {
    days: Vec<DayFacts>,
    stop: Option<Stop>,
}

/// What an item of the walk is. At one instant a run comes first, then a
/// missed time, then a due time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Run,
    Missed,
    Due,
}

/// The walk: due times, missed times and runs over [first start, last
/// start), in time order, each added to its day's facts and, for a week,
/// kept as a block. It stops at the count's end, where the rows stop being
/// complete, or when `spent`.
fn walk(
    input: &SpanInput<'_>,
    spent: &mut dyn FnMut() -> bool,
    mut blocks: Option<&mut Blocks>,
) -> Walked {
    let mut facts = Facts::new(input);
    let (Some(&first), Some(&last)) = (input.starts.first(), input.starts.last()) else {
        return Walked {
            days: facts.finish(None),
            stop: None,
        };
    };
    let queued: HashSet<RoutineRunId> = input.queued.iter().copied().collect();
    let missed = missed_times(input, first, last, spent);
    let mut merge = Merge::new(input, first, last, &missed);
    let rows_stop = input.rows_complete_until.filter(|x| *x < last);
    let mut stop = rows_stop.map(|at| Stop { at, late: false });
    let mut counted = 0usize;
    while let Some((at, kind, idx)) = merge.pop() {
        if rows_stop.is_some_and(|x| at >= x) {
            break;
        }
        if kind != Kind::Run {
            if counted >= input.max_count {
                stop = Some(Stop { at, late: false });
                break;
            }
            if spent() {
                stop = Some(Stop { at, late: true });
                break;
            }
            counted += 1;
        }
        let item = Item { at, kind, idx };
        item.add(input, &missed, &queued, &mut facts, blocks.as_deref_mut());
    }
    for run in input.runs.iter().filter(|r| counts_toward_caps(r.state)) {
        if let Some(started) = run.started_at {
            facts.add_start(started, run.routine_id);
        }
    }
    Walked {
        days: facts.finish(stop.map(|s| s.at)),
        stop,
    }
}

/// One walked item.
struct Item {
    at: DateTime<Utc>,
    kind: Kind,
    idx: usize,
}

impl Item {
    fn add(
        &self,
        input: &SpanInput<'_>,
        missed: &[(DateTime<Utc>, usize)],
        queued: &HashSet<RoutineRunId>,
        facts: &mut Facts,
        blocks: Option<&mut Blocks>,
    ) {
        let at = self.at;
        match self.kind {
            Kind::Due => {
                let Some(routine) = input.routines.get(self.idx) else {
                    return;
                };
                facts.add(at, routine.id, RunOutcome::Due, true, true);
                if let Some(blocks) = blocks {
                    blocks.keep_due(at, self.idx);
                }
            }
            Kind::Missed => {
                let Some((_, row_idx)) = missed.get(self.idx) else {
                    return;
                };
                let Some(row) = input.missed.get(*row_idx) else {
                    return;
                };
                facts.add(at, row.routine_id, RunOutcome::Missed, true, false);
                if let Some(blocks) = blocks {
                    blocks.keep_missed(at, *row_idx, row.id);
                }
            }
            Kind::Run => {
                let Some(run) = input.runs.get(self.idx) else {
                    return;
                };
                let outcome = run.outcome(queued.contains(&run.id));
                let held = run.state == RunState::Held;
                facts.add(at, run.routine_id, outcome, run.automatic, held);
                if let Some(blocks) = blocks {
                    blocks.keep_run(at, self.idx);
                }
            }
        }
    }
}

/// The items in time order: a heap of each routine's next due time, the
/// missed times and the runs shown in the span. A routine's due times are
/// read one at a time, so a stopped walk reads no more of them.
struct Merge<'a> {
    heap: BinaryHeap<Reverse<(DateTime<Utc>, Kind, usize)>>,
    due: Vec<Box<dyn Iterator<Item = DateTime<Utc>> + 'a>>,
}

impl<'a> Merge<'a> {
    fn new(
        input: &SpanInput<'a>,
        first: DateTime<Utc>,
        last: DateTime<Utc>,
        missed: &[(DateTime<Utc>, usize)],
    ) -> Merge<'a> {
        let mut heap = BinaryHeap::new();
        for (idx, run) in input.runs.iter().enumerate() {
            let at = run.shown_at();
            if first <= at && at < last {
                heap.push(Reverse((at, Kind::Run, idx)));
            }
        }
        for (idx, (at, _)) in missed.iter().enumerate() {
            heap.push(Reverse((*at, Kind::Missed, idx)));
        }
        let mut due: Vec<Box<dyn Iterator<Item = DateTime<Utc>> + 'a>> = Vec::new();
        for (idx, routine) in input.routines.iter().enumerate() {
            let mut times = due_times(routine, first, last);
            if let Some(at) = times.next() {
                heap.push(Reverse((at, Kind::Due, idx)));
            }
            due.push(times);
        }
        Merge { heap, due }
    }

    fn pop(&mut self) -> Option<(DateTime<Utc>, Kind, usize)> {
        let Reverse((at, kind, idx)) = self.heap.pop()?;
        if kind == Kind::Due {
            if let Some(next) = self.due.get_mut(idx).and_then(|times| times.next()) {
                self.heap.push(Reverse((next, Kind::Due, idx)));
            }
        }
        Some((at, kind, idx))
    }
}

/// A routine's due times in [first, last) after the clock's seam: none for
/// a routine the clock does not keep.
fn due_times<'a>(
    routine: &'a SpanRoutine,
    first: DateTime<Utc>,
    last: DateTime<Utc>,
) -> Box<dyn Iterator<Item = DateTime<Utc>> + 'a> {
    let schedule = routine.schedule.as_ref().filter(|_| routine.ahead);
    let Some(schedule) = schedule else {
        return Box::new(std::iter::empty());
    };
    let seam = routine.considered_until.unwrap_or(routine.created_at);
    let after = seam.max(first - TimeDelta::nanoseconds(1));
    Box::new(schedule.due_between(after, last - TimeDelta::nanoseconds(1)))
}

/// Each missed row's due times in [first, last), with the row's index,
/// ascending. A row is walked through its routine's lines when they still
/// give its count; else its first and last times stand for it.
fn missed_times(
    input: &SpanInput<'_>,
    first: DateTime<Utc>,
    last: DateTime<Utc>,
    spent: &mut dyn FnMut() -> bool,
) -> Vec<(DateTime<Utc>, usize)> {
    let routines: HashMap<RoutineId, &SpanRoutine> =
        input.routines.iter().map(|r| (r.id, r)).collect();
    let one_ns = TimeDelta::nanoseconds(1);
    let mut times = Vec::new();
    for (idx, row) in input.missed.iter().enumerate() {
        let Some(last_missed) = row.due_at else {
            continue;
        };
        let first_missed = row.first_missed.unwrap_or(last_missed);
        let routine = routines.get(&row.routine_id);
        match routine.and_then(|r| lines_of(r, row, first_missed, last_missed, spent)) {
            Some(schedule) => {
                let after = first_missed.max(first) - one_ns;
                let until = last_missed.min(last - one_ns);
                times.extend(schedule.due_between(after, until).map(|at| (at, idx)));
            }
            None => {
                let ends = [first_missed, last_missed];
                let shown = ends.into_iter().filter(|at| first <= *at && *at < last);
                let mut ends: Vec<_> = shown.collect();
                ends.dedup();
                times.extend(ends.into_iter().map(|at| (at, idx)));
            }
        }
    }
    times.sort_unstable();
    times
}

/// The routine's schedule when it can stand for the row's times: it was not
/// changed after the row was made, the row is not huge, and its lines give
/// exactly the row's count. The count asks `spent` too.
fn lines_of<'a>(
    routine: &'a SpanRoutine,
    row: &RoutineRun,
    first_missed: DateTime<Utc>,
    last_missed: DateTime<Utc>,
    spent: &mut dyn FnMut() -> bool,
) -> Option<&'a Schedule> {
    let schedule = routine.schedule.as_ref()?;
    let count = usize::try_from(row.missed_count).ok()?;
    if routine.updated_at > row.created_at || count > SCHEDULE_TIMES_MAX {
        return None;
    }
    let mut given = 0usize;
    let after = first_missed - TimeDelta::nanoseconds(1);
    for _ in schedule.due_between(after, last_missed).take(count + 1) {
        if spent() {
            return None;
        }
        given += 1;
    }
    (given == count).then_some(schedule)
}

/// The days' facts as the walk adds to them.
struct Facts<'a> {
    starts: &'a [DateTime<Utc>],
    days: Vec<DayFacts>,
    caps: HashMap<RoutineId, Option<u32>>,
    /// The automatic Due, Ran and Waiting items, in time order.
    busy: Vec<(DateTime<Utc>, RoutineId)>,
    /// Each routine's starts in each day, before its cap.
    started: HashMap<(usize, RoutineId), u32>,
}

impl<'a> Facts<'a> {
    fn new(input: &SpanInput<'a>) -> Facts<'a> {
        Facts {
            starts: input.starts,
            days: vec![DayFacts::default(); input.starts.len().saturating_sub(1)],
            caps: input
                .routines
                .iter()
                .map(|r| (r.id, cap_of(&r.runs_a_day)))
                .collect(),
            busy: Vec::new(),
            started: HashMap::new(),
        }
    }

    /// The day `at` falls in.
    fn day_of(&self, at: DateTime<Utc>) -> Option<usize> {
        let after = self.starts.partition_point(|s| *s <= at);
        (1..self.starts.len()).contains(&after).then(|| after - 1)
    }

    fn add(
        &mut self,
        at: DateTime<Utc>,
        routine: RoutineId,
        outcome: RunOutcome,
        automatic: bool,
        starts: bool,
    ) {
        let Some(day) = self.day_of(at) else {
            return;
        };
        if let Some(facts) = self.days.get_mut(day) {
            facts.counts.add(outcome);
        }
        let takes_a_slot = matches!(
            outcome,
            RunOutcome::Due | RunOutcome::Ran | RunOutcome::Waiting
        );
        if automatic && takes_a_slot {
            self.busy.push((at, routine));
        }
        if starts {
            let n = self.started.entry((day, routine)).or_default();
            *n = n.saturating_add(1);
        }
    }

    /// A run that started at `at`, counted on that day.
    fn add_start(&mut self, at: DateTime<Utc>, routine: RoutineId) {
        if let Some(day) = self.day_of(at) {
            let n = self.started.entry((day, routine)).or_default();
            *n = n.saturating_add(1);
        }
    }

    /// The facts, with each day from `stop`'s on marked not complete.
    fn finish(mut self, stop: Option<DateTime<Utc>>) -> Vec<DayFacts> {
        for window in busy_windows(&self.busy) {
            if let Some(day) = self.day_of(window.from) {
                if let Some(facts) = self.days.get_mut(day) {
                    facts.busy.push(window);
                }
            }
        }
        for ((day, routine), n) in &self.started {
            let cap = self.caps.get(routine).copied().flatten();
            let counted = cap.map_or(*n, |cap| (*n).min(cap));
            if let Some(facts) = self.days.get_mut(*day) {
                facts.starts = facts.starts.saturating_add(counted);
            }
        }
        for (day, facts) in self.days.iter_mut().enumerate() {
            let end = self.starts.get(day + 1);
            facts.complete = stop.is_none_or(|stop| end.is_some_and(|end| *end <= stop));
        }
        self.days
    }
}

/// The windows in which more than `AUTOMATIC_AT_ONCE` distinct routines
/// have an item within an hour, overlapping ones merged. `items` is in time
/// order.
fn busy_windows(items: &[(DateTime<Utc>, RoutineId)]) -> Vec<BusyWindow> {
    let hour = TimeDelta::minutes(60);
    let mut in_hour: HashMap<RoutineId, u32> = HashMap::new();
    let mut end = 0usize;
    let mut windows: Vec<BusyWindow> = Vec::new();
    for (at, routine) in items {
        while let Some((next, other)) = items.get(end) {
            if *next >= *at + hour {
                break;
            }
            *in_hour.entry(*other).or_default() += 1;
            end += 1;
        }
        let routines = u32::try_from(in_hour.len()).unwrap_or(u32::MAX);
        if routines > AUTOMATIC_AT_ONCE {
            merge_window(&mut windows, *at, *at + hour, routines);
        }
        if let Some(n) = in_hour.get_mut(routine) {
            *n -= 1;
            if *n == 0 {
                in_hour.remove(routine);
            }
        }
    }
    windows
}

fn merge_window(windows: &mut Vec<BusyWindow>, from: DateTime<Utc>, to: DateTime<Utc>, n: u32) {
    match windows.last_mut() {
        Some(last) if from < last.to => {
            last.to = last.to.max(to);
            last.routines = last.routines.max(n);
        }
        _ => windows.push(BusyWindow {
            from,
            to,
            routines: n,
        }),
    }
}

/// A week's blocks as the walk keeps them, until `max_times` or `max_runs`
/// is passed: then `cut` is the first item left out, and none after it is
/// kept.
struct Blocks {
    max_times: usize,
    max_runs: usize,
    times: usize,
    runs_kept: usize,
    due: Vec<Vec<DateTime<Utc>>>,
    missed: Vec<MissedTime>,
    runs: Vec<usize>,
    rows: Vec<usize>,
    cut: Option<DateTime<Utc>>,
}

/// The blocks before the cut, as the answer holds them.
struct Kept {
    due: Vec<RoutineDue>,
    runs: Vec<RoutineRun>,
    missed: Vec<MissedTime>,
    queued: Vec<RoutineRunId>,
}

impl Blocks {
    fn new(input: &SpanInput<'_>) -> Blocks {
        Blocks {
            max_times: input.max_times,
            max_runs: input.max_runs,
            times: 0,
            runs_kept: 0,
            due: vec![Vec::new(); input.routines.len()],
            missed: Vec::new(),
            runs: Vec::new(),
            rows: Vec::new(),
            cut: None,
        }
    }

    /// Takes a time's room, or cuts at `at`.
    fn take_time(&mut self, at: DateTime<Utc>) -> bool {
        if self.cut.is_some() {
            return false;
        }
        if self.times >= self.max_times {
            self.cut = Some(at);
            return false;
        }
        self.times += 1;
        true
    }

    /// Takes a run's room, or cuts at `at`.
    fn take_run(&mut self, at: DateTime<Utc>) -> bool {
        if self.cut.is_some() {
            return false;
        }
        if self.runs_kept >= self.max_runs {
            self.cut = Some(at);
            return false;
        }
        self.runs_kept += 1;
        true
    }

    fn keep_due(&mut self, at: DateTime<Utc>, routine: usize) {
        if self.take_time(at) {
            if let Some(times) = self.due.get_mut(routine) {
                times.push(at);
            }
        }
    }

    fn keep_missed(&mut self, at: DateTime<Utc>, row: usize, run: RoutineRunId) {
        if !self.rows.contains(&row) {
            if !self.take_run(at) {
                return;
            }
            self.rows.push(row);
        }
        if self.take_time(at) {
            self.missed.push(MissedTime { run, at });
        }
    }

    fn keep_run(&mut self, at: DateTime<Utc>, run: usize) {
        if self.take_run(at) {
            self.runs.push(run);
        }
    }

    /// The blocks before `cut`: none at or after it.
    fn answer(self, input: &SpanInput<'_>, cut: Option<DateTime<Utc>>) -> Kept {
        let before = |at: &DateTime<Utc>| cut.is_none_or(|cut| *at < cut);
        let due = self
            .due
            .into_iter()
            .zip(input.routines)
            .filter_map(|(mut at, routine)| {
                at.retain(|at| before(at));
                (!at.is_empty()).then(|| RoutineDue {
                    routine: routine.id,
                    label: routine.label.clone(),
                    at,
                })
            })
            .collect();
        let missed: Vec<MissedTime> = self.missed.into_iter().filter(|m| before(&m.at)).collect();
        let shown_rows: HashSet<RoutineRunId> = missed.iter().map(|m| m.run).collect();
        let mut runs: Vec<(DateTime<Utc>, &RoutineRun)> = self
            .runs
            .iter()
            .filter_map(|idx| input.runs.get(*idx))
            .map(|run| (run.shown_at(), run))
            .filter(|(at, _)| before(at))
            .collect();
        runs.extend(
            self.rows
                .iter()
                .filter_map(|idx| input.missed.get(*idx))
                .filter(|row| shown_rows.contains(&row.id))
                .map(|row| (row.first_missed.unwrap_or_else(|| row.shown_at()), row)),
        );
        runs.sort_by_key(|(at, _)| *at);
        let shown: HashSet<RoutineRunId> = runs.iter().map(|(_, run)| run.id).collect();
        let mut queued: Vec<RoutineRunId> = Vec::new();
        for id in input.queued.iter().filter(|id| shown.contains(id)) {
            if !queued.contains(id) {
                queued.push(*id);
            }
        }
        Kept {
            due,
            runs: runs.into_iter().map(|(_, run)| run.clone()).collect(),
            missed,
            queued,
        }
    }
}

#[cfg(test)]
mod tests;
