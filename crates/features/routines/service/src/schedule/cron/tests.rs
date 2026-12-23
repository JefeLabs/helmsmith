use super::*;

const FIVE: &str = "A line has five fields: minute, hour, day of month, month and day of week.";
const UNSUPPORTED: &str = "L, W, # and ? are not supported.";
const SHORTCUTS: &str = "Shortcuts such as @daily are not supported: write five fields.";

fn line(text: &str) -> CronLine {
    CronLine::parse(text).unwrap_or_else(|e| panic!("{text}: {}", e.message))
}

fn refused(text: &str) -> String {
    match CronLine::parse(text) {
        Ok(_) => panic!("{text} was accepted"),
        Err(e) => e.message,
    }
}

fn minutes(text: &str) -> Vec<u8> {
    line(text).minutes().collect()
}

fn hours(text: &str) -> Vec<u8> {
    line(text).hours().collect()
}

/// Whether `text` matches the date, with its weekday counted from Sunday.
fn on(text: &str, month: u8, day: u8, weekday: u8) -> bool {
    line(text).matches_date(month, day, weekday)
}

#[test]
fn a_line_has_five_fields() {
    for text in ["0 9 * *", "0 9 * * * *", ""] {
        assert_eq!(refused(text), FIVE, "{text}");
    }
    assert_eq!(line(" 0\t9  * * * ").minutes().collect::<Vec<_>>(), [0]);
}

#[test]
fn numbers_ranges_lists_and_steps() {
    assert_eq!(minutes("0,30 8-10 * * *"), [0, 30]);
    assert_eq!(hours("0,30 8-10 * * *"), [8, 9, 10]);
    assert_eq!(minutes("*/15 * * * *"), [0, 15, 30, 45]);
    assert_eq!(minutes("10-50/20 * * * *"), [10, 30, 50]);
    assert_eq!(minutes("08 09 * * *"), [8]);
    assert_eq!(line("0 0 * * 007").weekday_set(), 1);
    assert_eq!(hours("08 09 * * *"), [9]);
    assert_eq!(
        refused("5/15 * * * *"),
        "The minute field: a step needs * or a range before it."
    );
    assert_eq!(hours("0 * * * *"), (0..24).collect::<Vec<u8>>());
}

#[test]
fn out_of_range_is_named() {
    let cases = [
        ("60 * * * *", "The minute field: 60 is out of range (0-59)."),
        ("0 24 * * *", "The hour field: 24 is out of range (0-23)."),
        (
            "0 0 0 * *",
            "The day of month field: 0 is out of range (1-31).",
        ),
        ("0 0 * 13 *", "The month field: 13 is out of range (1-12)."),
        (
            "0 0 * * 8",
            "The day of week field: 8 is out of range (0-7).",
        ),
        (
            "1000000000000 * * * *",
            "The minute field: 1000000000000 is out of range (0-59).",
        ),
    ];
    for (text, message) in cases {
        assert_eq!(refused(text), message, "{text}");
    }
    let error = CronLine::parse("0 24 * * *").err();
    assert_eq!(error.and_then(|e| e.field), Some(CronField::Hour));
}

#[test]
fn sunday_is_0_and_7() {
    assert_eq!(
        line("0 0 * * 7").weekday_set(),
        line("0 0 * * 0").weekday_set()
    );
    assert_eq!(line("0 0 * * 5-7").weekday_set(), (1 << 5) | (1 << 6) | 1);
}

#[test]
fn names_in_any_case() {
    assert_eq!(line("0 0 * jan,Feb MON-fri"), line("0 0 * 1,2 1-5"));
    assert_eq!(line("0 0 * DEC sun"), line("0 0 * 12 0"));
    assert_eq!(
        refused("0 0 * * monday"),
        "The day of week field: monday is not a number, a name, * or a range."
    );
    assert_eq!(
        refused("0 0 * mon *"),
        "The month field: mon is not a number, a name, * or a range."
    );
}

#[test]
fn unsupported_forms_are_refused() {
    for text in ["0 0 L * *", "0 0 ? * *", "0 0 * * 1#2", "0 0 15W * *"] {
        assert_eq!(refused(text), UNSUPPORTED, "{text}");
    }
    assert_eq!(refused("@daily"), SHORTCUTS);
    assert_eq!(refused(" @hourly "), SHORTCUTS);
}

#[test]
fn ranges_run_upward_and_steps_are_positive() {
    assert_eq!(
        refused("0 0 * * 5-1"),
        "The day of week field: 5-1 runs backwards."
    );
    assert_eq!(
        refused("*/0 * * * *"),
        "The minute field: a step is 1 or more."
    );
}

#[test]
fn day_of_month_or_day_of_week() {
    // 2027-08-13 is a Friday, 2027-09-13 a Monday, 2027-09-03 a Friday,
    // 2027-09-14 a Tuesday, 2027-09-10 a Friday and 2027-09-01 a Wednesday.
    assert!(on("0 0 13 * 5", 8, 13, 5));
    assert!(on("0 0 13 * 5", 9, 13, 1));
    assert!(on("0 0 13 * 5", 9, 3, 5));
    assert!(!on("0 0 13 * 5", 9, 14, 2));

    // With day of week `*`, only the 13th matches: of the three September
    // dates, the 13th alone.
    assert!(on("0 0 13 * *", 8, 13, 5));
    assert!(on("0 0 13 * *", 9, 13, 1));
    assert!(!on("0 0 13 * *", 9, 3, 5));
    assert!(!on("0 0 13 * *", 9, 14, 2));

    assert!(on("0 0 */2 * 5", 9, 3, 5));
    assert!(!on("0 0 */2 * 5", 9, 10, 5));
    assert!(!on("0 0 */2 * 5", 9, 1, 3));
}
