//! The calendar's month: the daemon's counts per day and its marks.

mod common;

use chrono::Weekday;
use helmsmith_protocol::routine::{
    BusyWindow, CutWhy, DayFacts, OutcomeCounts, ScheduleCut, ScheduleDays,
};
use helmsmith_routines_model::calendar::{day_starts, month_grid};
use helmsmith_routines_model::calendar_month_vm::{
    month_title, month_vm, CellVm, DayMark, MonthVm, EMPTY_MONTH_TEXT,
};
use helmsmith_routines_model::calendar_vm::NO_ROUTINES_TEXT;

use common::{d, offset, t};

/// January 2027 from Monday: Dec 28 and 35 days, each counted, empty.
fn january() -> ScheduleDays {
    let (first, days) = month_grid(2027, 1, Weekday::Mon);
    ScheduleDays {
        starts: day_starts(first, days, &offset(-5)),
        days: vec![
            DayFacts {
                complete: true,
                ..DayFacts::default()
            };
            35
        ],
        cut: None,
    }
}

/// The index of `date` in January's grid.
fn at(date: &str) -> usize {
    usize::try_from((d(date) - d("2026-12-28")).num_days()).unwrap_or(0)
}

fn vm(days: &ScheduleDays, listed: bool) -> MonthVm {
    month_vm(
        days,
        month_grid(2027, 1, Weekday::Mon),
        1,
        listed,
        d("2027-01-13"),
        &offset(-5),
    )
}

fn cell<'a>(vm: &'a MonthVm, date: &str) -> &'a CellVm {
    vm.weeks
        .iter()
        .flatten()
        .find(|cell| cell.date == d(date))
        .unwrap_or_else(|| panic!("{date} is in the grid"))
}

#[test]
fn a_day_shows_the_daemon_s_counts() {
    let mut days = january();
    days.days[at("2027-01-11")].counts = OutcomeCounts {
        due: 3,
        ran: 2,
        ..OutcomeCounts::default()
    };
    let vm = vm(&days, true);
    assert_eq!(vm.title, "January 2027");
    assert_eq!(vm.weeks.len(), 5);
    assert!(vm.weeks.iter().all(|week| week.len() == 7));
    let monday = cell(&vm, "2027-01-11");
    assert_eq!(monday.count, "5");
    assert_eq!(monday.text, "Mon, Jan 11: 5 times (3 due, 2 ran)");
    assert!(monday.marks.is_empty());
    let quiet = cell(&vm, "2027-01-12");
    assert_eq!(quiet.count, "");
    assert_eq!(quiet.text, "Tue, Jan 12: nothing");
    assert!(cell(&vm, "2027-01-13").today);
    assert!(!monday.today);
}

#[test]
fn problem_days_are_marked() {
    let mut days = january();
    days.days[at("2027-01-11")].counts = OutcomeCounts {
        skipped: 1,
        waiting: 1,
        ..OutcomeCounts::default()
    };
    days.days[at("2027-01-12")].busy.push(BusyWindow {
        from: t("2027-01-12T14:50:00Z"),
        to: t("2027-01-12T15:50:00Z"),
        routines: 4,
    });
    days.days[at("2027-01-12")].starts = 40;
    days.days[at("2027-01-13")].starts = 51;
    days.days[at("2027-01-14")].starts = 39;
    let vm = vm(&days, true);
    let monday = cell(&vm, "2027-01-11");
    assert_eq!(monday.marks, [DayMark::Trouble, DayMark::Waiting]);
    assert_eq!(
        monday.text,
        "Mon, Jan 11: 2 times (1 waiting to start, 1 skipped). Skipped. Waiting to start."
    );
    let tuesday = cell(&vm, "2027-01-12");
    assert_eq!(tuesday.marks, [DayMark::BusyHour, DayMark::NearLimit]);
    assert_eq!(
        tuesday.text,
        "Tue, Jan 12: nothing. Busy hour. Near the daily limit."
    );
    assert_eq!(cell(&vm, "2027-01-13").marks, [DayMark::OverLimit]);
    assert!(cell(&vm, "2027-01-14").marks.is_empty());
}

#[test]
fn a_month_s_title() {
    assert_eq!(month_title(2027, 1), "January 2027");
    assert_eq!(month_title(2026, 12), "December 2026");
}

#[test]
fn days_outside_the_month_are_muted() {
    let vm = vm(&january(), true);
    assert!(!cell(&vm, "2026-12-28").in_month);
    assert!(cell(&vm, "2027-01-01").in_month);
    assert!(cell(&vm, "2027-01-31").in_month);
}

#[test]
fn a_cut_month_counts_with_plus() {
    let mut days = january();
    for day in &mut days.days[at("2027-01-20")..] {
        day.complete = false;
    }
    days.days[at("2027-01-20")].counts.due = 96;
    days.days[at("2027-01-19")].counts.due = 96;
    days.cut = Some(ScheduleCut {
        at: t("2027-01-20T17:00:00Z"),
        why: CutWhy::Full,
    });
    let vm = vm(&days, true);
    assert_eq!(cell(&vm, "2027-01-19").count, "96");
    let cut = cell(&vm, "2027-01-20");
    assert_eq!(cut.count, "96+");
    assert_eq!(
        cut.text,
        "Wed, Jan 20: 96+ times (96 due). Too many times to count them all."
    );
    assert_eq!(cell(&vm, "2027-01-21").count, "0+");
    assert_eq!(
        vm.cut.as_deref(),
        Some("Too many times to count after Wed, Jan 20 at 12:00 PM. Show a week to see them.")
    );
}

#[test]
fn an_empty_month_says_so() {
    assert_eq!(vm(&january(), true).empty, Some(EMPTY_MONTH_TEXT));
    assert_eq!(vm(&january(), false).empty, Some(NO_ROUTINES_TEXT));
    let mut days = january();
    days.days[at("2027-01-11")].counts.due = 1;
    assert_eq!(vm(&days, true).empty, None);
}
