//! The calendar's items and the week's layout.

mod common;

use helmsmith_protocol::ids::RoutineId;
use helmsmith_protocol::routine::{
    CutWhy, MissedTime, Routine, RunOutcome, RunReason, RunState, ScheduleCut, ScheduleSpan,
    StartedBy,
};
use helmsmith_routines_model::calendar::day_starts;
use helmsmith_routines_model::calendar_vm::{
    day_heading, items, outcome_filled, outcome_token, week_title, CalendarInput, CalendarItem,
};

use common::{d, due, offset, routine, run, span, t};

/// The week of Monday 2027-01-11, in −05:00.
fn week() -> ScheduleSpan {
    span(day_starts(d("2027-01-11"), 7, &offset(-5)))
}

fn items_of(span: &ScheduleSpan, routines: &[Routine]) -> Vec<CalendarItem> {
    items(&CalendarInput {
        span,
        routines,
        now: t("2027-01-13T19:30:00Z"),
        zone: &offset(-5),
    })
}

fn texts(items: &[CalendarItem]) -> Vec<&str> {
    items.iter().map(|item| item.text.as_str()).collect()
}

#[test]
fn a_block_says_its_routine_time_state_and_reason() {
    let start = routine("Start of day");
    let triage = routine("Triage");
    let mut week = week();
    week.due
        .push(due(start.id, "Start of day", &["2027-01-14T13:50:00Z"]));
    let not_run = run(
        start.id,
        "Start of day",
        RunState::NotRun,
        "2027-01-11T13:50:00Z",
        Some(RunReason::ProgramHeld),
    );
    let mut by_hand = run(
        triage.id,
        "Triage",
        RunState::Started,
        "2027-01-12T15:12:00Z",
        None,
    );
    by_hand.started_by = StartedBy::Person;
    by_hand.automatic = false;
    by_hand.due_at = None;
    let mut late = run(
        start.id,
        "Start of day",
        RunState::Started,
        "2027-01-12T13:50:00Z",
        None,
    );
    late.started_by = StartedBy::CatchUp;
    late.started_at = Some(t("2027-01-12T14:05:00Z"));
    let queued = run(
        start.id,
        "Start of day",
        RunState::Started,
        "2027-01-13T13:50:00Z",
        None,
    );
    let mut missed = run(
        start.id,
        "Start of day",
        RunState::Missed,
        "2027-01-08T13:50:00Z",
        Some(RunReason::NotRunning),
    );
    missed.first_missed = Some(t("2027-01-08T13:50:00Z"));
    missed.due_at = Some(t("2027-01-15T13:50:00Z"));
    missed.missed_count = 1;
    week.queued.push(queued.id);
    week.missed.push(MissedTime {
        run: missed.id,
        at: t("2027-01-15T13:50:00Z"),
    });
    week.runs = vec![missed, not_run, by_hand, late, queued];
    let items = items_of(&week, &[start, triage]);
    assert_eq!(
        texts(&items),
        [
            "Start of day, 8:50 AM: Not run: this routine's program is held on this runtime",
            "Start of day, 9:05 AM, late: Started",
            "Triage, 10:12 AM, by you: Started",
            "Start of day, 8:50 AM: Waiting to start",
            "Start of day, 8:50 AM: Due",
            "Start of day, 8:50 AM: Missed: Helmsmith was not running.",
        ]
    );
    let outcomes: Vec<RunOutcome> = items.iter().map(|item| item.outcome).collect();
    assert_eq!(
        outcomes,
        [
            RunOutcome::NotRun,
            RunOutcome::Ran,
            RunOutcome::Ran,
            RunOutcome::Waiting,
            RunOutcome::Due,
            RunOutcome::Missed,
        ]
    );
    assert!(items[2].by_hand);
    assert!(!items[1].by_hand);
    assert_eq!(items[1].at, t("2027-01-12T14:05:00Z"));
    assert_eq!(
        items[4].key,
        format!(
            "due-{}-{}",
            items[4].routine,
            t("2027-01-14T13:50:00Z").timestamp()
        )
    );
    assert_eq!(items[0].key, format!("run-{}", week.runs[1].id));
    assert_eq!(
        items[5].key,
        format!(
            "missed-{}-{}",
            week.runs[0].id,
            t("2027-01-15T13:50:00Z").timestamp()
        )
    );
}

#[test]
fn items_at_or_after_the_cut_are_left_out() {
    let start = routine("Start of day");
    let mut week = week();
    week.due.push(due(
        start.id,
        "Start of day",
        &[
            "2027-01-11T13:50:00Z",
            "2027-01-12T13:50:00Z",
            "2027-01-13T13:50:00Z",
        ],
    ));
    week.runs.push(run(
        start.id,
        "Start of day",
        RunState::Skipped,
        "2027-01-14T13:50:00Z",
        None,
    ));
    week.cut = Some(ScheduleCut {
        at: t("2027-01-12T13:50:00Z"),
        why: CutWhy::Full,
    });
    let items = items_of(&week, &[start]);
    let at: Vec<_> = items.iter().map(|item| item.at).collect();
    assert_eq!(at, [t("2027-01-11T13:50:00Z")]);
}

#[test]
fn items_of_a_routine_not_listed_keep_their_own_label() {
    let listed = routine("Nightly deps");
    let gone = RoutineId::new();
    let mut week = week();
    week.due
        .push(due(listed.id, "Old name", &["2027-01-11T13:50:00Z"]));
    week.due
        .push(due(gone, "Start of day", &["2027-01-12T13:50:00Z"]));
    week.runs.push(run(
        gone,
        "Triage",
        RunState::Skipped,
        "2027-01-13T13:50:00Z",
        None,
    ));
    let items = items_of(&week, &[listed]);
    assert_eq!(
        texts(&items),
        [
            "Nightly deps, 8:50 AM: Due",
            "Start of day, 8:50 AM: Due",
            "Triage, 8:50 AM: Skipped",
        ]
    );
}

#[test]
fn each_outcome_has_its_token_and_fill() {
    let painted: Vec<(&str, bool)> = RunOutcome::ALL
        .into_iter()
        .map(|o| (outcome_token(o), outcome_filled(o)))
        .collect();
    assert_eq!(
        painted,
        [
            ("muted-foreground", false),
            ("status-ok", true),
            ("status-info", true),
            ("status-warn", true),
            ("status-error", false),
            ("status-error", true),
        ]
    );
}

#[test]
fn a_week_s_title_and_day_headings() {
    assert_eq!(week_title(d("2027-01-11")), "Jan 11 – 17, 2027");
    assert_eq!(week_title(d("2027-03-29")), "Mar 29 – Apr 4, 2027");
    assert_eq!(week_title(d("2026-12-28")), "Dec 28, 2026 – Jan 3, 2027");
    assert_eq!(day_heading(d("2027-01-11")), "Mon 11");
    use helmsmith_routines_model::calendar_vm::minute_text;
    assert_eq!(minute_text(530), "8:50 AM");
    assert_eq!(minute_text(0), "12:00 AM");
    assert_eq!(minute_text(870), "2:30 PM");
}

// The week's layout.

use helmsmith_protocol::routine::{BusyWindow, DayFacts};
use helmsmith_routines_model::calendar_vm::{
    cut_text, week_vm, BlockKind, BlockPlace, BlockVm, WeekVm, EMPTY_WEEK_TEXT, NO_ROUTINES_TEXT,
};

/// A local time in −05:00: `2027-01-13 09:00`.
fn l(text: &str) -> String {
    format!("{}:00-05:00", text.replace(' ', "T"))
}

/// Due times of `routine`, at local times.
fn due_l(routine: &Routine, at: &[String]) -> helmsmith_protocol::routine::RoutineDue {
    let at: Vec<&str> = at.iter().map(String::as_str).collect();
    due(routine.id, &routine.spec.label, &at)
}

/// `count` local times from `first`, `every` minutes apart.
fn every(first: &str, every: i64, count: usize) -> Vec<String> {
    let start = t(&l(first));
    (0..count)
        .map(|i| {
            let at = start + chrono::TimeDelta::minutes(every * i64::try_from(i).unwrap_or(0));
            at.to_rfc3339()
        })
        .collect()
}

fn week_of(span: &ScheduleSpan, routines: &[Routine], now: &str) -> WeekVm {
    week_vm(
        &CalendarInput {
            span,
            routines,
            now: t(now),
            zone: &offset(-5),
        },
        d("2027-01-11"),
    )
}

/// Wednesday's blocks of a week with `routines`, each due at its times.
fn wednesday(routines: &[(&Routine, Vec<String>)]) -> Vec<BlockVm> {
    let mut week = week();
    week.due = routines
        .iter()
        .map(|(routine, at)| due_l(routine, at))
        .collect();
    let listed: Vec<Routine> = routines.iter().map(|(r, _)| (*r).clone()).collect();
    let mut vm = week_of(&week, &listed, "2027-01-11T12:00:00Z");
    std::mem::take(&mut vm.days[2].blocks)
}

fn at(text: &str) -> Vec<String> {
    vec![l(text)]
}

#[test]
fn blocks_sit_at_their_wall_clock_minutes_in_their_local_days() {
    let zone = common::spring_2027();
    let start = routine("Start of day");
    let mut week = span(day_starts(d("2027-03-08"), 7, &zone));
    week.due.push(due(
        start.id,
        "Start of day",
        &["2027-03-10T04:50:00Z", "2027-03-14T18:00:00Z"],
    ));
    let routines = [start];
    let vm = week_vm(
        &CalendarInput {
            span: &week,
            routines: &routines,
            now: t("2027-03-01T12:00:00Z"),
            zone: &zone,
        },
        d("2027-03-08"),
    );
    let tuesday = &vm.days[1].blocks;
    assert_eq!((tuesday[0].top, tuesday[0].end), (1430, 1440));
    let sunday = &vm.days[6].blocks;
    assert_eq!((sunday[0].top, sunday[0].end), (840, 870));
    assert_eq!(vm.days[6].heading, "Sun 14");
}

#[test]
fn blocks_at_the_same_time_share_lanes() {
    let (a, b, c) = (routine("A"), routine("B"), routine("C"));
    let blocks = wednesday(&[
        (&a, at("2027-01-13 09:00")),
        (&b, at("2027-01-13 09:00")),
        (&c, at("2027-01-13 09:00")),
    ]);
    let places: Vec<BlockPlace> = blocks.iter().map(|b| b.place).collect();
    assert_eq!(
        places,
        [0, 1, 2].map(|lane| BlockPlace::Lane { lane, lanes: 3 })
    );
    assert!(blocks.iter().all(|b| (b.top, b.end) == (540, 570)));
}

#[test]
fn more_than_three_at_once_fold_into_more() {
    let routines: Vec<Routine> = ["A", "B", "C", "D", "E"].map(routine).into();
    let mut week = week();
    week.due = routines
        .iter()
        .take(2)
        .map(|r| due_l(r, &at("2027-01-13 09:00")))
        .collect();
    for (r, reason) in routines.iter().skip(2).zip([
        RunReason::LastRunWorking,
        RunReason::AtOnce,
        RunReason::ProgramHeld,
    ]) {
        week.runs.push(run(
            r.id,
            &r.spec.label,
            RunState::Skipped,
            &l("2027-01-13 09:00"),
            Some(reason),
        ));
    }
    let vm = week_of(&week, &routines, "2027-01-11T12:00:00Z");
    let blocks = &vm.days[2].blocks;
    assert_eq!(blocks.len(), 3);
    let more = &blocks[2];
    assert_eq!(more.kind, BlockKind::More { count: 3 });
    assert_eq!(more.routine, None);
    assert_eq!(more.place, BlockPlace::Lane { lane: 2, lanes: 3 });
    assert_eq!(more.opens.len(), 3);
    assert!(more.trouble);
    assert_eq!(
        more.text,
        "3 more: C, 9:00 AM: Skipped: the last run is still working. \
         D, 9:00 AM: Skipped: 3 automatic runs are already starting or working on this daemon, the most it runs at once. \
         E, 9:00 AM: Skipped: this routine's program is held on this runtime."
    );
    assert_eq!(more.key, "more-2027-01-13-540");
}

#[test]
fn a_more_spans_only_the_blocks_it_folds() {
    let routines: Vec<Routine> = ["A", "B", "C", "D", "E"].map(routine).into();
    let mut times: Vec<(&Routine, Vec<String>)> = routines
        .iter()
        .take(4)
        .map(|r| (r, at("2027-01-13 09:00")))
        .collect();
    times.push((&routines[4], at("2027-01-13 11:00")));
    let blocks = wednesday(&times);
    let more = blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::More { .. }))
        .unwrap_or_else(|| panic!("no More"));
    assert_eq!((more.top, more.end), (540, 570));
    assert_eq!(more.kind, BlockKind::More { count: 2 });
    let eleven = blocks.last().unwrap_or_else(|| panic!("no block"));
    assert_eq!(eleven.top, 660);
    assert_eq!(eleven.place, BlockPlace::Lane { lane: 0, lanes: 1 });
}

#[test]
fn a_routine_every_15_minutes_is_one_band() {
    let start = routine("Start of day");
    let blocks = wednesday(&[(&start, every("2027-01-13 09:00", 15, 33))]);
    assert_eq!(blocks.len(), 1);
    let band = &blocks[0];
    assert_eq!(band.kind, BlockKind::Band { count: 33 });
    assert_eq!(band.place, BlockPlace::Strip { lane: 0, lanes: 1 });
    assert_eq!((band.top, band.end), (540, 1050));
    assert_eq!(
        band.text,
        "Start of day, 9:00 AM – 5:00 PM: 33 times (33 due)."
    );
    assert_eq!(band.title, "Start of day");
    assert_eq!(band.opens.len(), 33);
    assert!(!band.trouble);
    assert_eq!(
        band.key,
        format!(
            "band-{}-{}",
            start.id,
            t(&l("2027-01-13 09:00")).timestamp()
        )
    );
}

#[test]
fn an_hourly_routine_is_a_band_and_a_daily_one_is_not() {
    let (hourly, daily) = (routine("Nightly deps"), routine("Start of day"));
    let blocks = wednesday(&[
        (&hourly, every("2027-01-13 00:00", 60, 24)),
        (&daily, at("2027-01-13 08:50")),
    ]);
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].kind, BlockKind::Band { count: 24 });
    assert_eq!(blocks[1].kind, BlockKind::One(RunOutcome::Due));
    assert_eq!(blocks[1].place, BlockPlace::Lane { lane: 0, lanes: 1 });
}

#[test]
fn three_close_times_are_not_a_band() {
    let triage = routine("Triage");
    let blocks = wednesday(&[(&triage, every("2027-01-13 09:00", 15, 3))]);
    assert_eq!(blocks.len(), 3);
    assert!(blocks
        .iter()
        .all(|b| b.kind == BlockKind::One(RunOutcome::Due)));
}

#[test]
fn a_band_with_a_skipped_run_is_trouble_and_says_why() {
    let triage = routine("Triage");
    let mut week = week();
    week.due
        .push(due_l(&triage, &every("2027-01-13 09:15", 15, 4)));
    week.runs.push(run(
        triage.id,
        "Triage",
        RunState::Skipped,
        &l("2027-01-13 09:00"),
        Some(RunReason::LastRunWorking),
    ));
    let vm = week_of(&week, &[triage], "2027-01-11T12:00:00Z");
    let band = &vm.days[2].blocks[0];
    assert!(band.trouble);
    assert_eq!(
        band.text,
        "Triage, 9:00 AM – 10:00 AM: 5 times (4 due, 1 skipped). \
         9:00 AM: Skipped: the last run is still working."
    );
}

#[test]
fn a_band_names_its_first_three_trouble_items_then_how_many_more() {
    let triage = routine("Triage");
    let mut week = week();
    for at in every("2027-01-13 09:00", 15, 5) {
        week.runs.push(run(
            triage.id,
            "Triage",
            RunState::NotRun,
            &at,
            Some(RunReason::ProgramHeld),
        ));
    }
    let mut missed = run(
        triage.id,
        "Triage",
        RunState::Missed,
        &l("2027-01-13 10:15"),
        Some(RunReason::NotRunning),
    );
    missed.first_missed = missed.due_at;
    missed.missed_count = 1;
    week.missed.push(helmsmith_protocol::routine::MissedTime {
        run: missed.id,
        at: t(&l("2027-01-13 10:15")),
    });
    week.runs.push(missed);
    let vm = week_of(&week, &[triage], "2027-01-11T12:00:00Z");
    let band = &vm.days[2].blocks[0];
    assert_eq!(
        band.text,
        "Triage, 9:00 AM – 10:15 AM: 6 times (1 missed, 5 not run). \
         9:00 AM: Not run: this routine's program is held on this runtime. \
         9:15 AM: Not run: this routine's program is held on this runtime. \
         9:30 AM: Not run: this routine's program is held on this runtime. \
         And 3 more."
    );
}

#[test]
fn all_day_bands_never_hide_a_daily_block() {
    let hourly: Vec<Routine> = ["Nightly deps", "Triage", "Sync"].map(routine).into();
    let daily = routine("Start of day");
    let mut times: Vec<(&Routine, Vec<String>)> = hourly
        .iter()
        .map(|r| (r, every("2027-01-13 00:00", 60, 24)))
        .collect();
    times.push((&daily, at("2027-01-13 09:00")));
    let blocks = wednesday(&times);
    let strip: Vec<&BlockVm> = blocks
        .iter()
        .filter(|b| matches!(b.place, BlockPlace::Strip { .. }))
        .collect();
    assert_eq!(strip.len(), 3);
    assert!(matches!(strip[0].kind, BlockKind::Band { count: 24 }));
    assert!(matches!(strip[1].kind, BlockKind::Band { count: 24 }));
    assert_eq!(strip[2].kind, BlockKind::More { count: 1 });
    assert_eq!(strip[2].place, BlockPlace::Strip { lane: 2, lanes: 3 });
    assert!(strip[2].key.starts_with("bands-more-2027-01-13-"));
    let nine = blocks
        .iter()
        .find(|b| b.routine == Some(daily.id))
        .unwrap_or_else(|| panic!("the daily block is hidden"));
    assert_eq!(nine.kind, BlockKind::One(RunOutcome::Due));
    assert_eq!(nine.place, BlockPlace::Lane { lane: 0, lanes: 1 });
    let reachable: usize = blocks
        .iter()
        .map(|b| if b.opens.is_empty() { 1 } else { b.opens.len() })
        .sum();
    assert_eq!(reachable, 3 * 24 + 1);
}

#[test]
fn busy_windows_are_drawn_at_their_minutes() {
    let mut week = week();
    week.days[2].busy.push(BusyWindow {
        from: t(&l("2027-01-13 09:50")),
        to: t(&l("2027-01-13 10:50")),
        routines: 4,
    });
    week.days[3].busy.push(BusyWindow {
        from: t(&l("2027-01-14 23:40")),
        to: t(&l("2027-01-15 00:40")),
        routines: 5,
    });
    let vm = week_of(&week, &[routine("A")], "2027-01-11T12:00:00Z");
    let wednesday = &vm.days[2].busy;
    assert_eq!(wednesday.len(), 1);
    assert_eq!((wednesday[0].top, wednesday[0].end), (590, 650));
    assert_eq!(
        wednesday[0].text,
        "4 routines are due between 9:50 AM and 10:50 AM. This runtime starts at most 3 automatic runs at once, so some wait."
    );
    let parts: Vec<(u16, u16)> = vm.days[3..5]
        .iter()
        .flat_map(|day| day.busy.iter().map(|b| (b.top, b.end)))
        .collect();
    assert_eq!(parts, [(1420, 1440), (0, 40)]);
}

#[test]
fn a_day_near_the_limit_is_marked() {
    let mut week = week();
    for (day, starts) in [(0, 39), (1, 40), (2, 51)] {
        week.days[day] = DayFacts {
            starts,
            complete: true,
            ..DayFacts::default()
        };
    }
    let vm = week_of(&week, &[routine("A")], "2027-01-11T12:00:00Z");
    assert_eq!(vm.days[0].limit, None);
    let near = vm.days[1].limit.clone().unwrap_or_else(|| panic!("near"));
    assert!(!near.over);
    assert_eq!(
        near.text,
        "About 40 routine runs on this day, near the 50 this runtime starts in any 24 hours."
    );
    let over = vm.days[2].limit.clone().unwrap_or_else(|| panic!("over"));
    assert!(over.over);
    assert_eq!(
        over.text,
        "About 51 routine runs on this day, more than the 50 this runtime starts in any 24 hours: runs past the 50 are not run."
    );
}

#[test]
fn the_now_line_is_in_today_s_column() {
    let vm = week_of(&week(), &[routine("A")], "2027-01-13T19:30:00Z");
    let now = vm.now.unwrap_or_else(|| panic!("no now line"));
    assert_eq!((now.day, now.minute), (2, 870));
    assert!(vm.days[2].today);
    assert!(!vm.days[1].today);
    let vm = week_of(&week(), &[routine("A")], "2027-01-20T19:30:00Z");
    assert_eq!(vm.now, None);
}

#[test]
fn a_cut_says_why() {
    let full = ScheduleCut {
        at: t(&l("2027-01-13 14:30")),
        why: CutWhy::Full,
    };
    assert_eq!(
        cut_text(&full, &offset(-5), false),
        "Too many times to show after Wed, Jan 13 at 2:30 PM."
    );
    assert_eq!(
        cut_text(&full, &offset(-5), true),
        "Too many times to count after Wed, Jan 13 at 2:30 PM. Show a week to see them."
    );
    let late = ScheduleCut {
        why: CutWhy::Late,
        ..full
    };
    assert_eq!(
        cut_text(&late, &offset(-5), false),
        "This runtime was slow to read the times after Wed, Jan 13 at 2:30 PM. Try again in a moment."
    );
    let mut week = week();
    week.cut = Some(late);
    let vm = week_of(&week, &[routine("A")], "2027-01-11T12:00:00Z");
    assert_eq!(
        vm.cut.as_deref(),
        Some(cut_text(&late, &offset(-5), false).as_str())
    );
}

#[test]
fn an_empty_week_says_so() {
    let vm = week_of(&week(), &[], "2027-01-11T12:00:00Z");
    assert_eq!(vm.empty, Some(NO_ROUTINES_TEXT));
    assert_eq!(vm.title, "Jan 11 – 17, 2027");
    assert_eq!(vm.days.len(), 7);
    let vm = week_of(&week(), &[routine("A")], "2027-01-11T12:00:00Z");
    assert_eq!(vm.empty, Some(EMPTY_WEEK_TEXT));
    let mut busy = week();
    busy.due.push(due_l(&routine("A"), &at("2027-01-13 09:00")));
    assert_eq!(
        week_of(&busy, &[routine("A")], "2027-01-11T12:00:00Z").empty,
        None
    );
}

#[test]
fn the_legend_follows_the_outcomes() {
    use helmsmith_routines_model::calendar_vm::{legend_text, LEGEND};
    for (key, outcome) in LEGEND.iter().zip(RunOutcome::ALL) {
        assert_eq!(
            (key.token, key.filled),
            (outcome_token(outcome), outcome_filled(outcome)),
            "{}",
            key.label
        );
    }
    assert_eq!(legend_text(&LEGEND[1]), "Ran: The run started.");
}
