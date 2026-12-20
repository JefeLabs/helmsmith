//! agy's plan run: `agy -p /usage` in a folder of its own, with the
//! environment every version check runs with, and the reading of the lines it
//! prints as plan windows. Nothing agy prints reaches the daemon's log: a run
//! is logged by its count of windows or by its answer's word.

use std::io;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_agent_run::run::{self, Ended};
use helmsmith_contracts::agent::{HarnessError, PlanRunAnswer, Refusal};
use helmsmith_kernel::paths::ensure_private_real_dir;
use helmsmith_kernel::process;
use helmsmith_plugin_host::set_check_env;
use helmsmith_protocol::limits::{PlanStatus, RateLimitReading};
use tokio::process::Command;

use super::agy::{new_plan_log, AgyFolders};
use super::agy_parser::refusal_of;

/// How long a plan run may take before it is killed.
pub const PLAN_RUN_TIMEOUT: Duration = Duration::from_secs(15);

/// How much of a plan run's standard output is read.
pub const PLAN_RUN_MAX_BYTES: usize = 4096;

/// What the runner's messages and log lines call agy.
const WORD: &str = "agy";

/// The third field of a window agy lists and gives no share for.
const DISABLED: &str = "disabled";

/// The words a window's name ends with, which its name drops.
const LIMIT_REMAINING: [&str; 2] = ["limit", "remaining"];

/// A window's whole name is cut to this many characters.
const NAME_MAX_CHARS: usize = 40;

/// A window's group is cut to this many characters, whatever the window: the
/// length of the longest group agy is known to print,
/// `claude_and_gpt_models`, so a known group is never cut.
const GROUP_MAX_CHARS: usize = 21;

/// The readings of agy's `/usage` lines; a line that does not read (a third
/// field that is not `N%`, such as `disabled`) is skipped.
pub fn read_usage(text: &str) -> Vec<RateLimitReading> {
    text.lines()
        .filter_map(usage_line)
        .filter_map(reading)
        .collect()
}

/// How many lines of `text` have `/usage`'s shape: four tab-separated
/// fields, a group and a window that make a name, the third `N%` (N in
/// 0..=100) or `disabled`. Such a line was agy's own answer, whether or not it
/// gives a reading.
pub fn usage_lines(text: &str) -> usize {
    text.lines().filter_map(usage_line).count()
}

/// `file --gemini_dir <home> --log-file <new log> <args>` in `<plan>` (made
/// 0700), stdin closed, with the check's environment and `fixed`, for at most
/// `timeout`.
pub async fn run_plan(
    file: &Path,
    args: &[String],
    fixed: &[(String, String)],
    folders: &AgyFolders,
    timeout: Duration,
) -> PlanRunAnswer {
    let answer = match plan_command(file, args, fixed, folders) {
        Ok(cmd) => {
            let ended = match run::spawn(cmd, &folders.plan, WORD).await {
                // Nothing on stdin: it is closed at once.
                Ok(child) => run::run_to_end(child, String::new(), timeout, WORD).await,
                Err(e) => Err(e),
            };
            answer_of_end(ended).await
        }
        Err(e) => {
            tracing::debug!("agy's plan folder or log was not made: {:?}", e.kind());
            PlanRunAnswer::Unknown { pinned: false }
        }
    };
    log_answer(&answer);
    answer
}

/// One line of `/usage`'s shape: the window's name, and its third and fourth
/// fields as printed.
struct UsageLine<'a> {
    name: String,
    left: &'a str,
    resets: &'a str,
}

/// `line` when it has `/usage`'s shape.
fn usage_line(line: &str) -> Option<UsageLine<'_>> {
    let mut fields = line.split('\t');
    let (Some(group), Some(window), Some(left), Some(resets), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return None;
    };
    if left != DISABLED && percent_left(left).is_none() {
        return None;
    }
    let name = window_name(group, window)?;
    Some(UsageLine { name, left, resets })
}

/// N of a third field `N%`: digits alone, from 0 to 100.
fn percent_left(field: &str) -> Option<u8> {
    let digits = field.strip_suffix('%')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u8>().ok().filter(|n| *n <= 100)
}

/// `group.window`, each of its words in lower case and kept to `a-z` and
/// `0-9`, joined by `_`, the window's trailing `limit remaining` dropped, and
/// the whole at most [`NAME_MAX_CHARS`]: the group is cut to
/// [`GROUP_MAX_CHARS`] whatever the window, so every window of a group has
/// one group part and a known group keeps its whole name; the window gets the
/// rest, at least `NAME_MAX_CHARS - 1 - GROUP_MAX_CHARS` characters, so the
/// windows of one group keep distinct names unless those first characters
/// match; none when the group or the window has no word left.
fn window_name(group: &str, window: &str) -> Option<String> {
    let group_words = name_words(group);
    let mut window_words = name_words(window);
    if let Some(at) = window_words.len().checked_sub(LIMIT_REMAINING.len()) {
        if window_words[at..] == LIMIT_REMAINING {
            window_words.truncate(at);
        }
    }
    if group_words.is_empty() || window_words.is_empty() {
        return None;
    }
    // Every character is ASCII, so each cut is on one.
    let mut group = group_words.join("_");
    group.truncate(GROUP_MAX_CHARS);
    let mut window = window_words.join("_");
    window.truncate(NAME_MAX_CHARS - 1 - group.len());
    Some(format!("{group}.{window}"))
}

/// The words of `text`, in lower case, each kept to `a-z` and `0-9`; a word
/// with nothing left is dropped.
fn name_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// The reading of `line`: the share of its window used and when it resets;
/// none when its third field is not `N%` or its time does not read.
fn reading(line: UsageLine<'_>) -> Option<RateLimitReading> {
    let left = percent_left(line.left)?;
    let resets_at = resets_at(line.resets)?;
    Some(RateLimitReading {
        status: if left == 0 {
            PlanStatus::Rejected
        } else {
            PlanStatus::Allowed
        },
        window: line.name,
        resets_at,
        utilization: Some(f64::from(100 - left) / 100.0),
    })
}

/// When a window resets: no time for an empty field or the epoch; `None` (no
/// reading) for a time that is not RFC 3339.
fn resets_at(field: &str) -> Option<Option<DateTime<Utc>>> {
    if field.is_empty() {
        return Some(None);
    }
    let at = DateTime::parse_from_rfc3339(field)
        .ok()?
        .with_timezone(&Utc);
    Some((at != DateTime::UNIX_EPOCH).then_some(at))
}

/// The plan run's command: agy's own folder and a new log of its own (among
/// the plan runs' logs, kept apart from the turns'), then `args`, in the plan
/// folder (made 0700), with the check's environment and `fixed`.
fn plan_command(
    file: &Path,
    args: &[String],
    fixed: &[(String, String)],
    folders: &AgyFolders,
) -> io::Result<Command> {
    let log = new_plan_log(folders)?;
    ensure_private_real_dir(&folders.plan)?;
    let mut line = vec![
        "--gemini_dir".to_owned(),
        folders.home.to_string_lossy().into_owned(),
        "--log-file".to_owned(),
        log.to_string_lossy().into_owned(),
    ];
    line.extend_from_slice(args);
    let mut cmd = process::command(file, line, &folders.plan);
    let fixed: Vec<(&str, &str)> = fixed
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    set_check_env(&mut cmd, &fixed);
    Ok(cmd)
}

/// What the end of a plan run said.
async fn answer_of_end(ended: Result<Ended, HarnessError>) -> PlanRunAnswer {
    match ended {
        Ok(ended) if ended.status.success() => answer_of_output(&ended.stdout),
        Ok(ended) => {
            let on_output = refusal_of(kept(&ended.stdout));
            let tail = ended.tail().await;
            if tail.contains("gemini_dir") {
                PlanRunAnswer::RefusesOwnFolder
            } else if let Some(refusal) = refusal_of(&tail).or(on_output) {
                PlanRunAnswer::Refused(refusal)
            } else {
                PlanRunAnswer::Unknown { pinned: false }
            }
        }
        // Killed at its limit: a model's turn would run past it.
        Err(HarnessError::Timeout) => PlanRunAnswer::Unknown { pinned: true },
        Err(_) => PlanRunAnswer::Unknown { pinned: false },
    }
}

/// What a run that exited 0 and printed `stdout` said: the readings of the
/// part read once a line of `/usage`'s shape is in it; else nothing known,
/// pinned when it printed anything at all (that may have been a model's
/// answer).
fn answer_of_output(stdout: &str) -> PlanRunAnswer {
    let read = kept(stdout);
    if usage_lines(read) > 0 {
        PlanRunAnswer::Read(read_usage(read))
    } else {
        PlanRunAnswer::Unknown {
            pinned: !stdout.trim().is_empty(),
        }
    }
}

/// The part of `stdout` that is read: all of it within
/// [`PLAN_RUN_MAX_BYTES`]; else its first that many bytes to their last line
/// break, so no line is read cut.
fn kept(stdout: &str) -> &str {
    if stdout.len() <= PLAN_RUN_MAX_BYTES {
        return stdout;
    }
    let end = stdout.as_bytes()[..PLAN_RUN_MAX_BYTES]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    stdout.get(..end).unwrap_or_default()
}

/// Logs `answer` by its count of windows or its word, never a line of agy's.
fn log_answer(answer: &PlanRunAnswer) {
    match answer {
        PlanRunAnswer::Read(readings) => {
            tracing::debug!(windows = readings.len(), "agy's plan run was read");
        }
        PlanRunAnswer::RefusesOwnFolder => {
            tracing::debug!("agy's plan run: agy refuses its own folder");
        }
        PlanRunAnswer::Refused(refusal) => log_refused(*refusal),
        PlanRunAnswer::Unknown { pinned } => {
            tracing::debug!(pinned, "agy's plan run could not be read");
        }
    }
}

/// Logs agy's refusal of its sign-in by its kind alone.
fn log_refused(refusal: Refusal) {
    tracing::debug!(refusal = ?refusal, "agy's plan run: agy refused its sign-in");
}

#[cfg(test)]
mod tests {
    use super::*;

    const USAGE: &str = include_str!("../../../../daemons/runtime/tests/fixtures/agy_usage.txt");
    const USAGE_DISABLED: &str =
        include_str!("../../../../daemons/runtime/tests/fixtures/agy_usage_disabled.txt");
    /// A line that reads, to put the others between.
    const GOOD: &str = "Gemini Models\tWeekly Limit Remaining\t50%\t2026-12-04T18:00:00Z";

    /// The four windows of `agy_usage.txt`, each `disabled` with no time.
    fn four_disabled() -> String {
        USAGE
            .lines()
            .map(|line| {
                let fields: Vec<&str> = line.split('\t').collect();
                format!("{}\t{}\tdisabled\t\n", fields[0], fields[1])
            })
            .collect()
    }

    #[test]
    fn the_four_lines_become_four_readings() {
        let readings = read_usage(USAGE);
        let names: Vec<_> = readings.iter().map(|r| r.window.as_str()).collect();
        assert_eq!(
            names,
            [
                "gemini_models.weekly",
                "gemini_models.five_hour",
                "claude_and_gpt_models.weekly",
                "claude_and_gpt_models.five_hour"
            ]
        );
        assert_eq!(readings[1].utilization, Some(0.01));
        assert_eq!(readings[1].status, PlanStatus::Allowed);
        assert_eq!(
            readings[1].resets_at,
            Some("2026-11-29T19:00:00Z".parse().unwrap())
        );
        assert_eq!(readings[2].resets_at, None); // the epoch
        assert_eq!(readings[3].utilization, Some(0.0));
    }

    #[test]
    fn a_disabled_window_is_no_reading() {
        let readings = read_usage(USAGE_DISABLED);
        assert_eq!(readings.len(), 3, "{readings:?}");
        assert!(!readings
            .iter()
            .any(|r| r.window == "claude_and_gpt_models.five_hour"));
        let of = |name: &str| {
            readings
                .iter()
                .find(|r| r.window == name)
                .unwrap_or_else(|| panic!("no {name}"))
        };
        let spent = of("claude_and_gpt_models.weekly");
        assert_eq!(spent.status, PlanStatus::Rejected);
        assert_eq!(spent.utilization, Some(1.0));
        assert_eq!(of("gemini_models.weekly").utilization, Some(0.05));
    }

    #[test]
    fn an_empty_reset_reads_none() {
        let readings = read_usage("Gemini Models\tFive Hour Limit Remaining\t40%\t");
        assert_eq!(readings.len(), 1, "{readings:?}");
        assert_eq!(readings[0].resets_at, None);
        assert_eq!(readings[0].utilization, Some(0.6));
    }

    #[test]
    fn usage_lines_counts_usages_own_lines() {
        assert_eq!(usage_lines(USAGE), 4);
        assert_eq!(usage_lines(USAGE_DISABLED), 4, "its disabled line counts");
        assert_eq!(usage_lines(&four_disabled()), 4);
        assert!(read_usage(&four_disabled()).is_empty());
        assert_eq!(usage_lines("a made-up answer of the model\n"), 0);
        assert_eq!(
            usage_lines("Gemini Models\tWeekly Limit Remaining\t50%\n"),
            0,
            "three fields"
        );
        assert_eq!(
            usage_lines("Gemini Models\tWeekly Limit Remaining\tx%\t2026-12-04T18:00:00Z\n"),
            0
        );
    }

    #[test]
    fn zero_left_is_rejected() {
        let readings =
            read_usage("Gemini Models\tWeekly Limit Remaining\t0%\t2026-12-04T18:00:00Z\n");
        assert_eq!(readings.len(), 1, "{readings:?}");
        assert_eq!(readings[0].status, PlanStatus::Rejected);
        assert_eq!(readings[0].utilization, Some(1.0));
    }

    #[test]
    fn a_line_that_does_not_read_is_skipped() {
        for line in [
            "Gemini Models\tWeekly Limit Remaining\t50%",
            "Gemini Models\tWeekly Limit Remaining\t101%\t2026-12-04T18:00:00Z",
            "Gemini Models\tWeekly Limit Remaining\t-1%\t2026-12-04T18:00:00Z",
            "Gemini Models\tWeekly Limit Remaining\t50.5%\t2026-12-04T18:00:00Z",
            "Gemini Models\tWeekly Limit Remaining\tx%\t2026-12-04T18:00:00Z",
            "Gemini Models\tWeekly Limit Remaining\tdisabled\t",
            "Gemini Models\tWeekly Limit Remaining\t\t2026-12-04T18:00:00Z",
            "Gemini Models\tWeekly Limit Remaining\t50%\tnext week",
            "\tWeekly Limit Remaining\t50%\t2026-12-04T18:00:00Z",
        ] {
            let around = format!("{GOOD}\n{line}\n{GOOD}\n");
            assert_eq!(read_usage(&around).len(), 2, "{line:?}");
            assert!(read_usage(line).is_empty(), "{line:?}");
        }
    }

    #[test]
    fn a_name_keeps_letters_digits_and_underscores_and_is_cut_at_40() {
        let names = |text: &str| -> Vec<String> {
            read_usage(text).into_iter().map(|r| r.window).collect()
        };
        assert_eq!(
            names("Gemini-Pro Models!\tWeekly Limit Remaining\t50%\t2026-12-04T18:00:00Z"),
            ["geminipro_models.weekly"]
        );
        assert_eq!(
            names("Gemini 3.8  Models\tFive Hour limit remaining\t50%\t"),
            ["gemini_38_models.five_hour"]
        );
        let long = format!(
            "{}\tWeekly Limit Remaining\t50%\t",
            "Very Long Group Name ".repeat(4)
        );
        // The group is cut, so the window keeps its name.
        assert_eq!(names(&long), ["very_long_group_name_.weekly"]);
        // A window that is only the words dropped makes no name.
        assert!(names("Gemini Models\tLimit Remaining\t50%\t").is_empty());
    }

    #[test]
    fn windows_of_a_long_group_keep_distinct_names() {
        for length in [39, 38, 40, 41, 80] {
            let group = "g".repeat(length);
            let text = format!(
                "{group}\tWeekly Limit Remaining\t50%\t\n\
                 {group}\tFive Hour Limit Remaining\t50%\t\n"
            );
            let names: Vec<String> = read_usage(&text).into_iter().map(|r| r.window).collect();
            assert_eq!(names.len(), 2, "a group of {length} characters");
            assert_ne!(names[0], names[1], "a group of {length} characters");
            for (name, window) in names.iter().zip([".weekly", ".five_hour"]) {
                assert!(
                    name.ends_with(window) && name.len() <= NAME_MAX_CHARS,
                    "{name}"
                );
            }
        }
        // A window too long for a name is cut too, and the group keeps its
        // whole name.
        let long = format!("Gemini Models\t{} Limit Remaining\t50%\t", "w".repeat(60));
        let names: Vec<String> = read_usage(&long).into_iter().map(|r| r.window).collect();
        assert_eq!(names, [format!("gemini_models.{}", "w".repeat(26))]);
    }

    #[test]
    fn a_groups_part_is_one_for_all_its_windows_and_a_known_group_is_never_cut() {
        let group_part = |name: &str| name.split('.').next().unwrap_or_default().to_owned();
        let window = format!("{} Limit Remaining", "w".repeat(30));
        for (group, part) in [
            ("Claude and GPT Models", "claude_and_gpt_models"),
            ("Gemini Models", "gemini_models"),
        ] {
            let text =
                format!("{group}\t{window}\t50%\t\n{group}\tWeekly Limit Remaining\t50%\t\n");
            let names: Vec<String> = read_usage(&text).into_iter().map(|r| r.window).collect();
            assert_eq!(names.len(), 2, "{names:?}");
            for name in &names {
                assert_eq!(group_part(name), part, "{name}");
                assert!(name.len() <= NAME_MAX_CHARS, "{name}");
            }
        }
        // A long group: one part, whatever the window's length.
        let group = "g".repeat(39);
        let text = format!("{group}\t{window}\t50%\t\n{group}\tWeekly Limit Remaining\t50%\t\n");
        let parts: Vec<String> = read_usage(&text)
            .iter()
            .map(|r| group_part(&r.window))
            .collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], parts[1]);
    }

    #[test]
    fn the_kept_part_ends_at_a_line_break_within_the_bound() {
        // Within the bound: all of it, a last line with no line break too.
        assert_eq!(kept(GOOD), GOOD);
        // Past it: to the last line break within the bound.
        let filler = format!("{}\n", "x".repeat(99));
        let long = format!("{}{GOOD}\n", filler.repeat(50));
        let cut = kept(&long);
        assert!(cut == filler.repeat(40), "{} bytes kept", cut.len());
        // A character across the bound is never cut.
        let wide = format!("{}é\n{GOOD}\n", "x".repeat(PLAN_RUN_MAX_BYTES - 1));
        assert_eq!(kept(&wide), "");
    }

    #[test]
    fn blank_is_judged_on_the_whole_output() {
        assert_eq!(
            answer_of_output(" \n\n"),
            PlanRunAnswer::Unknown { pinned: false }
        );
        // Nothing but line breaks within the bound, and text past it.
        let late = format!("{}a made-up answer of the model\n", "\n".repeat(5000));
        assert_eq!(
            answer_of_output(&late),
            PlanRunAnswer::Unknown { pinned: true }
        );
    }
}
