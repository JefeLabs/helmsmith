//! The texts of the limits: every number and sentence Settings, a
//! runtime's popover and a queued intent show about them, derived without
//! GPUI so it can be unit-tested.
//!
//! A reading that is not known is said to be so, or left out of its line; it
//! never reads as zero, and a reading beside its limit never reads on the
//! other side of it. A time reads in the [`LocalZone`] it is given.

use std::fmt;

use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::IntentState;
use helmsmith_protocol::limits::{
    Hold, Limits, LimitsStatus, MachineStatus, PeriodUsage, PlanStatus, PlanWindow, GIB,
};
use helmsmith_protocol::program::{HoldReason, ProgramStatus, ProgramsStatus};

use crate::desktop_model::connection::Connection;
use crate::desktop_model::shell_model::ShellCore;
use crate::desktop_model::times::age_text;
use crate::desktop_model::words::capitalized;
use crate::programs_vm::{self, git_info_line, program_notes, GitLineVm};
use crate::sign_ins_vm::{intent_sign_in_hold, queue_held_sign_in_text};

pub use crate::desktop_model::times::{at_text, moment_text, LocalZone};

// ---- Settings ----------------------------------------------------------------

/// The caption of the limits, under "Agents working at once".
pub const LIMITS_CAPTION: &str = "Hold the queue while";

/// The help line under the limits.
pub const LIMITS_HELP: &str = "Limits hold queued intents only. A turn that is running is never \
     stopped, and agents you start yourself never wait. CPU use is averaged over the last \
     minute. With a machine limit or the plan limit on, queued intents start at least a minute \
     apart.";

/// The help line of the token budgets.
pub const BUDGETS_HELP: &str = "Counts input, output and cache-write tokens of every turn and \
     polish run. Cache reads are not counted. A day starts at midnight and a week on Monday, by \
     the clock of the machine the daemon runs on.";

/// The caption of the block that shows what the daemon measures now.
pub const NOW_CAPTION: &str = "Now";

/// The `Now` block's line for the plan before any turn reported a window.
pub const PLAN_NOT_KNOWN: &str = "Plan usage: not known yet. The agent reports it with each turn.";

/// The CPU limits offered, in percent.
pub const CPU_CHOICES: [u64; 6] = [50, 60, 70, 80, 90, 95];

/// The free memory limits offered, in GB.
pub const MEMORY_CHOICES: [u64; 6] = [1, 2, 4, 8, 16, 32];

/// The free disk space limits offered, in GB.
pub const DISK_CHOICES: [u64; 7] = [1, 2, 5, 10, 20, 50, 100];

/// The token budgets offered, for a day and for a week.
pub const TOKEN_CHOICES: [u64; 12] = [
    1_000_000,
    2_000_000,
    5_000_000,
    10_000_000,
    20_000_000,
    50_000_000,
    100_000_000,
    200_000_000,
    500_000_000,
    1_000_000_000,
    2_000_000_000,
    5_000_000_000,
];

/// The plan's one value after "Off": on.
const PLAN_ON: [u64; 1] = [1];

/// One of the six limits Settings offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitField {
    Cpu,
    Memory,
    Disk,
    TokensDay,
    TokensWeek,
    Plan,
}

impl LimitField {
    /// Every limit, in the order Settings shows them.
    pub const ALL: [LimitField; 6] = [
        LimitField::Cpu,
        LimitField::Memory,
        LimitField::Disk,
        LimitField::TokensDay,
        LimitField::TokensWeek,
        LimitField::Plan,
    ];

    /// The control's caption.
    pub fn label(self) -> &'static str {
        match self {
            LimitField::Cpu => "CPU use is above",
            LimitField::Memory => "Free memory is below",
            LimitField::Disk => "Free disk space is below",
            LimitField::TokensDay => "Tokens used today reach",
            LimitField::TokensWeek => "Tokens used this week reach",
            LimitField::Plan => "The plan's limit is reached",
        }
    }

    /// Element id stem: "limit-cpu", "limit-memory", "limit-disk",
    /// "limit-tokens-day", "limit-tokens-week", "limit-plan".
    pub fn id(self) -> &'static str {
        match self {
            LimitField::Cpu => "limit-cpu",
            LimitField::Memory => "limit-memory",
            LimitField::Disk => "limit-disk",
            LimitField::TokensDay => "limit-tokens-day",
            LimitField::TokensWeek => "limit-tokens-week",
            LimitField::Plan => "limit-plan",
        }
    }

    /// The values offered after "Off"; the plan's is `[1]`, meaning On.
    pub fn offered(self) -> &'static [u64] {
        match self {
            LimitField::Cpu => &CPU_CHOICES,
            LimitField::Memory => &MEMORY_CHOICES,
            LimitField::Disk => &DISK_CHOICES,
            LimitField::TokensDay | LimitField::TokensWeek => &TOKEN_CHOICES,
            LimitField::Plan => &PLAN_ON,
        }
    }

    /// The value `limits` holds (`None`: off; the plan: `Some(1)` when on).
    pub fn value(self, limits: &Limits) -> Option<u64> {
        match self {
            LimitField::Cpu => limits.cpu_max_percent.map(u64::from),
            LimitField::Memory => limits.memory_min_free_gb.map(u64::from),
            LimitField::Disk => limits.disk_min_free_gb.map(u64::from),
            LimitField::TokensDay => limits.tokens_per_day,
            LimitField::TokensWeek => limits.tokens_per_week,
            LimitField::Plan => limits.hold_on_plan_limit.then_some(1),
        }
    }

    /// `limits` with this field set to `value`, every other field as it was.
    /// A value too large for its field is set to the largest the field
    /// holds, which the daemon refuses as out of range; the plan is on for
    /// any value.
    pub fn with(self, limits: &Limits, value: Option<u64>) -> Limits {
        let mut limits = limits.clone();
        match self {
            LimitField::Cpu => {
                limits.cpu_max_percent = value.map(|v| u8::try_from(v).unwrap_or(u8::MAX));
            }
            LimitField::Memory => {
                limits.memory_min_free_gb = value.map(|v| u32::try_from(v).unwrap_or(u32::MAX));
            }
            LimitField::Disk => {
                limits.disk_min_free_gb = value.map(|v| u32::try_from(v).unwrap_or(u32::MAX));
            }
            LimitField::TokensDay => limits.tokens_per_day = value,
            LimitField::TokensWeek => limits.tokens_per_week = value,
            LimitField::Plan => limits.hold_on_plan_limit = value.is_some(),
        }
        limits
    }

    /// "Off", "85%", "4 GB", "5M", "On".
    pub fn value_label(self, value: Option<u64>) -> String {
        let Some(value) = value else {
            return "Off".to_owned();
        };
        match self {
            LimitField::Cpu => format!("{value}%"),
            LimitField::Memory | LimitField::Disk => format!("{value} GB"),
            LimitField::TokensDay | LimitField::TokensWeek => tokens_text(value),
            LimitField::Plan => "On".to_owned(),
        }
    }
}

// ---- Numbers -----------------------------------------------------------------

/// Bytes in GB of 2^30, to the nearest: one decimal under 10 GB, a trailing
/// ".0" dropped, and whole GB from 10 up: "6.1 GB", "16 GB", "120 GB".
pub fn gb_text(bytes: u64) -> String {
    let (bytes, gib) = (u128::from(bytes), u128::from(GIB));
    let tenths = (bytes * 10 + gib / 2) / gib;
    if tenths < 100 {
        format!("{} GB", one_decimal(tenths))
    } else {
        format!("{} GB", (bytes + gib / 2) / gib)
    }
}

/// Free memory or disk space, as [`gb_text`] reads it but rounded down. The
/// queue holds while free space is below its limit, so space under a limit
/// never reads as the limit ("3.9 GB", not "4 GB", for 3.97 GB), and space at
/// or above it never reads as under it. A count half a byte short of a tenth
/// counts as that tenth: a tenth of 2^30 bytes is no whole number of bytes,
/// and the count nearest to it reads as it ("6.1 GB" for 6,549,825,126 bytes,
/// as the design shows it). A limit is a whole number of GB, a whole number
/// of bytes, so that half byte never lifts space under it to it.
pub fn free_gb_text(bytes: u64) -> String {
    let tenths = (u128::from(bytes) * 10 + 5) / u128::from(GIB);
    if tenths < 100 {
        format!("{} GB", one_decimal(tenths))
    } else {
        format!("{} GB", tenths / 10)
    }
}

/// A count of tokens, to the nearest, with one decimal of K, M or B, a
/// trailing ".0" dropped ("22.7K", "3.2M", "5B"); one that rounds to 1000 of
/// a unit takes the next ("1M", not "1000K"). Below 1000 as it is.
pub fn tokens_text(tokens: u64) -> String {
    shown_tokens(u128::from(tokens), nearest).1
}

/// Tokens used, as [`tokens_text`] reads them but rounded down, and never on
/// the other side of `budget`'s own text. The queue holds once the count
/// reaches its budget, so a count that has reached it reads at least the
/// budget's text, and one under it reads below that text ("4.9M of 5M", not
/// "5M of 5M", for 4,960,000).
///
/// Rounding down alone does that for every budget Settings offers, each a
/// whole tenth of its unit. A budget set otherwise through the API reads to
/// the nearest tenth, so a count beside it is moved to its side: "7.6M of
/// 7.6M" for 7,570,000 of 7,560,000, and "7.4M of 7.5M" for 7,530,000 of
/// 7,540,000. With no budget, rounded down.
pub fn used_tokens_text(tokens: u64, budget: Option<u64>) -> String {
    let (shown, text) = shown_tokens(u128::from(tokens), round_down);
    let Some(budget) = budget else {
        return text;
    };
    let (limit, limit_text) = shown_tokens(u128::from(budget), nearest);
    if tokens >= budget && shown < limit {
        limit_text
    } else if tokens < budget && shown >= limit {
        // The largest count a text shows below the budget's.
        shown_tokens(limit.saturating_sub(1), round_down).1
    } else {
        text
    }
}

/// `n` in units, to the nearest.
fn nearest(n: u128, unit: u128) -> u128 {
    (n + unit / 2) / unit
}

/// `n` in whole units, rounded down.
fn round_down(n: u128, unit: u128) -> u128 {
    n / unit
}

/// The text of `tokens`, with the count it stands for: below 1000 as they
/// are, else in the first of K, M and B in which `divide` gives fewer than
/// 10,000 tenths (B when none does), with one decimal.
fn shown_tokens(tokens: u128, divide: fn(u128, u128) -> u128) -> (u128, String) {
    const UNITS: [(u128, &str); 3] = [(1_000, "K"), (1_000_000, "M"), (1_000_000_000, "B")];
    if tokens < 1_000 {
        return (tokens, tokens.to_string());
    }
    let tenths_of = |unit: u128| divide(tokens * 10, unit);
    let (unit, suffix) = UNITS
        .into_iter()
        .find(|&(unit, _)| tenths_of(unit) < 10_000)
        .unwrap_or(UNITS[UNITS.len() - 1]);
    let tenths = tenths_of(unit);
    (
        tenths * unit / 10,
        format!("{}{suffix}", one_decimal(tenths)),
    )
}

/// A cost in dollars, with two decimals: "$41.20".
pub fn cost_text(usd: f64) -> String {
    format!("${usd:.2}")
}

/// A share in percent, rounded to a whole one: "91%".
pub fn percent_text(percent: f64) -> String {
    format!("{}%", percent.round())
}

/// CPU use, to the nearest whole percent but on the side of `max_percent`
/// it is on: above the limit it reads at least one more than the limit
/// ("86%" for 85.3 over 85), at or below it no more than the limit. With no
/// limit, the nearest percent.
///
/// The queue holds while CPU use is above its limit, so a use that holds it
/// never reads as the limit itself, nor one that does not as over it. Away
/// from the limit the figure stays the nearest ("91%" for 91.3 over 85, as
/// the design shows it), where rounding up would say more than was read.
/// The hold sentence, a runtime's popover and the `Now` block all read CPU
/// use through this, so they never disagree.
pub fn cpu_text(percent: f64, max_percent: Option<u8>) -> String {
    let shown = percent.round();
    let shown = match max_percent.map(f64::from) {
        Some(max) if percent > max => shown.max(max + 1.0),
        Some(max) => shown.min(max),
        None => shown,
    };
    format!("{shown}%")
}

/// A count of tenths with one decimal, a trailing ".0" dropped: "6.1", "16".
fn one_decimal(tenths: u128) -> String {
    match tenths % 10 {
        0 => (tenths / 10).to_string(),
        tenth => format!("{}.{tenth}", tenths / 10),
    }
}

/// "1 run", "57 runs".
fn runs_text(runs: u64) -> String {
    match runs {
        1 => "1 run".to_owned(),
        n => format!("{n} runs"),
    }
}

/// When a plan reading was read: "read just now" under a minute, else
/// "read 12m ago", "read 3h ago" or "read 2d ago".
fn read_text(seen_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    if (now - seen_at).num_seconds() < 60 {
        "read just now".to_owned()
    } else {
        format!("read {} ago", age_text(seen_at, now))
    }
}

// ---- The `Now` block ---------------------------------------------------------

/// The name of a plan window: "5-hour window", "Extra usage"; a name the app
/// does not know as written, with spaces for `_`.
pub fn window_name(window: &str) -> String {
    match window {
        "five_hour" => "5-hour window".to_owned(),
        "seven_day" => "7-day window".to_owned(),
        "seven_day_opus" => "7-day Opus window".to_owned(),
        "seven_day_sonnet" => "7-day Sonnet window".to_owned(),
        "overage" => "Extra usage".to_owned(),
        "unknown" => "Plan".to_owned(),
        other => other.replace('_', " "),
    }
}

/// The label of the button beside a plan note's line in the `Now` block.
pub const PLAN_NOTE_CHECK_LABEL: &str = "Check again";

/// One line of the `Now` block, with its element id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowLine {
    pub id: String,
    pub text: String,
    /// The line has a Check again button beside it (a plan note's line).
    pub check_again: bool,
}

fn now_line(id: impl Into<String>, text: impl Into<String>) -> NowLine {
    NowLine {
        id: id.into(),
        text: text.into(),
        check_again: false,
    }
}

/// The `Now` block, in order: CPU, memory, disk, today, this week, then one
/// line per plan window (or [`PLAN_NOT_KNOWN`]), then one per plan note,
/// each with a Check again beside it. Ids: "limits-now-cpu", "-memory",
/// "-disk", "-day", "-week", "limits-now-plan-<window>" (or
/// "limits-now-plan"), "limits-now-plan-note-<program>".
///
/// A machine reading that is not available says so; the disk is the least
/// free of those with a reading. `limits` gives the CPU limit and the
/// budgets the readings are shown against.
pub fn now_lines(
    status: &LimitsStatus,
    limits: &Limits,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Vec<NowLine> {
    let machine = &status.machine;
    let cpu = match machine.cpu_percent {
        Some(percent) => format!(
            "CPU {} over the last minute",
            cpu_text(percent, limits.cpu_max_percent)
        ),
        None => not_read_text("CPU use"),
    };
    let memory = match machine.memory {
        Some(memory) => format!(
            "Memory {} free of {}",
            free_gb_text(memory.available_bytes),
            gb_text(memory.total_bytes)
        ),
        None => not_read_text("Memory"),
    };
    let disk = match least_free_disk(machine) {
        Some(bytes) => format!("Disk {} free", free_gb_text(bytes)),
        None => not_read_text("Disk space"),
    };
    let mut lines = vec![
        now_line("limits-now-cpu", cpu),
        now_line("limits-now-memory", memory),
        now_line("limits-now-disk", disk),
        now_line(
            "limits-now-day",
            period_text("Today", &status.usage.day, limits.tokens_per_day),
        ),
        now_line(
            "limits-now-week",
            period_text("This week", &status.usage.week, limits.tokens_per_week),
        ),
    ];
    if status.plan.is_empty() {
        lines.push(now_line("limits-now-plan", PLAN_NOT_KNOWN));
    }
    lines.extend(status.plan.iter().map(|window| {
        now_line(
            format!("limits-now-plan-{}", window.window),
            window_text(window, now, zone),
        )
    }));
    lines.extend(status.plan_notes.iter().map(|note| NowLine {
        id: format!("limits-now-plan-note-{}", note.program.adapter()),
        text: note.message.clone(),
        check_again: true,
    }));
    lines
}

/// "CPU use cannot be read on this machine, so its limit is not applied."
fn not_read_text(what: &str) -> String {
    format!("{what} cannot be read on this machine, so its limit is not applied.")
}

/// The free bytes of the disk with the least, of those with a reading.
fn least_free_disk(machine: &MachineStatus) -> Option<u64> {
    machine
        .disks
        .iter()
        .filter_map(|disk| disk.available_bytes)
        .min()
}

/// "Today: 3.2M of 5M tokens, est. $41.20, 57 runs": the budget and the
/// cost only when there is one.
fn period_text(name: &str, period: &PeriodUsage, budget: Option<u64>) -> String {
    let used = used_tokens_text(period.counted_tokens, budget);
    let tokens = match budget {
        Some(budget) => format!("{name}: {used} of {} tokens", tokens_text(budget)),
        None => format!("{name}: {used} tokens"),
    };
    let mut parts = vec![tokens];
    parts.extend(
        period
            .cost_usd
            .map(|usd| format!("est. {}", cost_text(usd))),
    );
    parts.push(runs_text(period.runs));
    parts.join(", ")
}

/// A plan window's name after its program's: "Claude Code, 5-hour window".
/// A name with a group, as agy's are, says its group between them, `_` read
/// as a space and its first letter upper-cased: "agy, Gemini models, 5-hour
/// window" for `gemini_models.five_hour`.
pub fn window_title(program: AgentProgram, window: &str) -> String {
    match window.split_once('.') {
        Some((group, window)) => format!(
            "{}, {}, {}",
            program.name(),
            capitalized(&group.replace('_', " ")),
            window_name(window)
        ),
        None => format!("{}, {}", program.name(), window_name(window)),
    }
}

/// "Claude Code, 5-hour window: 82% used, resets at 12:40 PM, read 12m
/// ago" ([`window_title`]); a rejected one reads "limit reached" in place of
/// its share. The share and the reset only when known; when it was read,
/// always.
fn window_text(window: &PlanWindow, now: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    let mut parts = Vec::new();
    match (window.status, window.utilization) {
        (PlanStatus::Rejected, _) => parts.push("limit reached".to_owned()),
        (_, Some(share)) => parts.push(format!("{} used", percent_text(share * 100.0))),
        (_, None) => {}
    }
    parts.extend(
        window
            .resets_at
            .map(|at| format!("resets {}", at_text(at, now, zone))),
    );
    parts.push(read_text(window.seen_at, now));
    format!(
        "{}: {}",
        window_title(window.program, &window.window),
        parts.join(", ")
    )
}

// ---- A runtime's popover ------------------------------------------------------

/// What a runtime's popover says, while connected with a status
/// ([`runtime_info`]). The Workspace card shows it on the runtime's line.
#[derive(Clone, PartialEq, Eq)]
pub struct RuntimeInfoVm {
    /// While an intent is Queued: the first hold on it, drawn in
    /// `status-warn`: its program's sign-in hold ("Queue held: Claude Code
    /// is not signed in"), else its program's hold for its usage limit or
    /// for failing runs ("Queue held: agy's runs fail before they begin"),
    /// else a hold on every intent other than `spacing` ("Queue held: CPU
    /// use is at 91%"). A plan hold counts only while an intent of its
    /// program is Queued.
    pub held: Option<String>,
    /// Each held program's line ([`programs_vm::held_text`], a hold being
    /// tried again included), in [`AgentProgram::ALL`]'s order, drawn in
    /// `status-warn`, whether or not an intent of it waits.
    pub programs: Vec<String>,
    /// Where Try again is ([`programs_vm::try_again_where_text`]), while a
    /// held program's line shows here without it.
    pub try_again: Option<&'static str>,
    /// Each program that did not say its version, by the daemon's sentence
    /// ([`programs_vm::program_notes`]): it runs, so it is no warning.
    pub notes: Vec<String>,
    /// git's line ([`programs_vm::git_info_line`]).
    pub git: Option<GitLineVm>,
    /// The machine's numbers that are known, in this order: "CPU 91%",
    /// "Memory 6.1 GB free", "Disk 80 GB free". A number that is not
    /// available is left out.
    pub readings: Vec<String>,
}

/// A note is the daemon's sentence, and git's line may hold a path or the
/// daemon's sentence: of the programs' lines and the notes only how many is
/// printed, of `try_again` whether it is there, and of git's line its length
/// ([`GitLineVm`]'s own `Debug`).
impl fmt::Debug for RuntimeInfoVm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeInfoVm")
            .field("held", &self.held)
            .field("programs", &self.programs.len())
            .field("try_again", &self.try_again.is_some())
            .field("notes", &self.notes.len())
            .field("git", &self.git)
            .field("readings", &self.readings)
            .finish()
    }
}

impl RuntimeInfoVm {
    /// One line for a screen reader: every line the popover draws from it,
    /// in its order (the hold, the held programs, where Try again is, the
    /// notes, git, then the readings), joined with ", ".
    pub fn text(&self) -> String {
        self.held
            .iter()
            .chain(&self.programs)
            .map(String::as_str)
            .chain(self.try_again)
            .chain(self.notes.iter().map(String::as_str))
            .chain(self.git.iter().map(|git| git.text.as_str()))
            .chain(self.readings.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// What the popover says while connected before the daemon's status is
/// known, or when it holds nothing to say.
pub const NO_READINGS_TEXT: &str = "No readings yet.";

/// What a runtime's popover says: `None` unless connected with the limits'
/// status, the sign-in overview or the programs status known.
///
/// The hold is, while an intent is Queued, first a program's sign-in hold
/// (the first program of [`AgentProgram::ALL`] that is held for its sign-in
/// and has a Queued intent), then a program's own hold (the first program
/// of [`AgentProgram::ALL`] with a Queued intent whose
/// [`programs_vm::queue_held_program_text`] says one), then the first limits
/// hold on every intent other than `spacing` (a plan hold only while an
/// intent of its program is Queued, an intent with no program being the
/// defaults' program's). The programs' lines, the notes and git's line come
/// from the programs status (none without it); the readings are the
/// machine's numbers that are known (none without the limits' status), read
/// against the model's limits as the `Now` block reads them.
pub fn runtime_info(
    model: &ShellCore,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Option<RuntimeInfoVm> {
    if model.connection() != Connection::Connected {
        return None;
    }
    let programs = model.programs();
    if model.limits().is_none() && model.sign_ins().is_none() && programs.is_none() {
        return None;
    }
    Some(RuntimeInfoVm {
        held: queue_hold(model, now, zone),
        programs: AgentProgram::ALL
            .into_iter()
            .filter_map(|program| programs.and_then(|status| program_status(status, program)))
            .filter_map(|entry| programs_vm::held_text(entry, model.limits(), now, zone))
            .collect(),
        try_again: try_again_where_text(programs),
        notes: program_notes(programs)
            .into_iter()
            .map(|(_, note)| note)
            .collect(),
        git: programs.and_then(|status| git_info_line(&status.git)),
        readings: machine_readings(model),
    })
}

/// [`RuntimeInfoVm::held`]: `None` while no intent is Queued.
fn queue_hold(model: &ShellCore, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<String> {
    let queued = queued_programs(model);
    if queued.is_empty() {
        return None;
    }
    sign_in_queue_hold(model)
        .or_else(|| program_queue_hold(model, &queued, now, zone))
        .or_else(|| {
            model.limits()?.holds.iter().find_map(|hold| {
                let shown = match hold {
                    Hold::Plan { program, .. } => queued.contains(program),
                    _ => hold.on_every_intent(),
                };
                shown.then(|| queue_held_text(hold, now, zone)).flatten()
            })
        })
}

/// The popover's sentence for the first program, in [`AgentProgram::ALL`]
/// order, of `queued` that the programs status holds for its usage limit or
/// for failing runs ([`programs_vm::queue_held_program_text`]).
fn program_queue_hold(
    model: &ShellCore,
    queued: &[AgentProgram],
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Option<String> {
    let status = model.programs()?;
    AgentProgram::ALL
        .into_iter()
        .filter(|program| queued.contains(program))
        .find_map(|program| {
            queue_held_program_text(program_status(status, program)?, model.limits(), now, zone)
        })
}

/// The machine's numbers that are known, as [`RuntimeInfoVm::readings`]
/// says; none without the limits' status.
fn machine_readings(model: &ShellCore) -> Vec<String> {
    let Some(status) = model.limits() else {
        return Vec::new();
    };
    let machine = &status.machine;
    let max_percent = model
        .agent_defaults()
        .and_then(|defaults| defaults.limits.cpu_max_percent);
    [
        machine
            .cpu_percent
            .map(|percent| format!("CPU {}", cpu_text(percent, max_percent))),
        machine
            .memory
            .map(|memory| format!("Memory {} free", free_gb_text(memory.available_bytes))),
        least_free_disk(machine).map(|bytes| format!("Disk {} free", free_gb_text(bytes))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The program of each Queued intent of `model` (an intent with no program
/// uses the defaults' program).
fn queued_programs(model: &ShellCore) -> Vec<AgentProgram> {
    let default = model.default_program();
    model
        .intents()
        .iter()
        .filter(|intent| intent.state == IntentState::Queued)
        .map(|intent| intent.program.unwrap_or(default))
        .collect()
}

/// The popover's sentence for the first program, in [`AgentProgram::ALL`]
/// order, that is held for its sign-in while an intent of it is Queued (an
/// intent with no program uses the defaults' program).
fn sign_in_queue_hold(model: &ShellCore) -> Option<String> {
    let overview = model.sign_ins()?;
    let default = model.default_program();
    let intents = model.intents();
    AgentProgram::ALL.into_iter().find_map(|program| {
        intents
            .iter()
            .filter(|intent| intent.state == IntentState::Queued)
            .filter_map(|intent| intent_sign_in_hold(overview, intent, default))
            .find(|(held, _)| *held == program)
            .and_then(|(held, reason)| queue_held_sign_in_text(held, reason))
    })
}

/// The popover's sentence for a hold on every intent, a plan hold naming its
/// program ("Queue held: agy's plan limit is reached until 1:10 PM"); `None`
/// for `spacing`, which it never shows.
fn queue_held_text(hold: &Hold, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<String> {
    let what = match hold {
        Hold::Plan { program, until, .. } => format!(
            "{}'s plan limit is reached until {}",
            program.name(),
            moment_text(*until, now, zone)
        ),
        Hold::TokensWeek { .. } => "this week's token budget is used".to_owned(),
        Hold::TokensDay { .. } => "today's token budget is used".to_owned(),
        Hold::Disk {
            available_bytes, ..
        } => format!("{} of disk space is free", free_gb_text(*available_bytes)),
        Hold::Memory {
            available_bytes, ..
        } => format!("{} of memory is free", free_gb_text(*available_bytes)),
        Hold::Cpu {
            percent,
            max_percent,
        } => format!("CPU use is at {}", cpu_text(*percent, Some(*max_percent))),
        Hold::Spacing { .. } => return None,
    };
    Some(format!("Queue held: {what}"))
}

// ---- A program's hold --------------------------------------------------------

/// Where Try again is, said where a held program's line shows without it.
pub const TRY_AGAIN_IN_SETTINGS_TEXT: &str = "Try again is in Settings, Agent defaults.";

/// `program`'s entry in `status`.
pub fn program_status(status: &ProgramsStatus, program: AgentProgram) -> Option<&ProgramStatus> {
    status
        .programs
        .iter()
        .find(|entry| entry.program == program)
}

/// The listed entries of `status`, in [`AgentProgram::ALL`]'s order.
pub(crate) fn listed(status: Option<&ProgramsStatus>) -> impl Iterator<Item = &ProgramStatus> {
    AgentProgram::ALL
        .into_iter()
        .filter_map(move |program| status.and_then(|status| program_status(status, program)))
}

/// The runtime's "Queue held:" line while an intent of `entry`'s program is
/// queued and the program is held for its usage limit or for failing runs;
/// `None` while it is being tried again, for any other hold, a hold without
/// an end, or no hold. `_limits` is taken as
/// [`held_text`](crate::programs_vm::held_text) takes it: this line does not
/// say whether the time is a reset.
pub fn queue_held_program_text(
    entry: &ProgramStatus,
    _limits: Option<&LimitsStatus>,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Option<String> {
    let hold = entry.hold.as_ref()?;
    if hold.probing {
        return None;
    }
    let until = hold.until?;
    let name = &entry.name;
    match hold.reason {
        HoldReason::Limit => Some(format!(
            "Queue held: {name}'s usage limit is reached until {}",
            moment_text(until, now, zone)
        )),
        HoldReason::Failing => Some(format!("Queue held: {name}'s runs fail before they begin")),
        HoldReason::Refused
        | HoldReason::AccountOnHold
        | HoldReason::Organization
        | HoldReason::SignedOut
        | HoldReason::OtherSignIn
        | HoldReason::Gone
        | HoldReason::Unrecognised => None,
    }
}

/// Whether `entry`'s block shows Try again: a hold that Try again lifts,
/// and that is not already being tried again.
pub fn try_again_shown(entry: &ProgramStatus) -> bool {
    entry
        .hold
        .as_ref()
        .is_some_and(|hold| hold.reason.lifted_by_try_again() && !hold.probing)
}

/// [`TRY_AGAIN_IN_SETTINGS_TEXT`] while a listed program's
/// [`try_again_shown`]; else `None`.
pub fn try_again_where_text(status: Option<&ProgramsStatus>) -> Option<&'static str> {
    listed(status)
        .any(try_again_shown)
        .then_some(TRY_AGAIN_IN_SETTINGS_TEXT)
}

// ---- A queued intent ---------------------------------------------------------

/// The first hold of `status` that applies to an intent of `repo` whose
/// program is `program`, with `spacing` after every other: one on every
/// intent (a plan hold only when it is `program`'s), or a `disk` hold of
/// `repo`. The daemon lists `spacing` before the repositories' disks, and a
/// minute's wait is the least of the reasons.
pub fn hold_for(status: &LimitsStatus, repo: RepoId, program: AgentProgram) -> Option<&Hold> {
    let applies = |hold: &&Hold| match hold {
        Hold::Plan { program: held, .. } => *held == program,
        _ => {
            hold.on_every_intent()
                || matches!(hold, Hold::Disk { repo_id: Some(id), .. } if *id == repo)
        }
    };
    let mut holds = status.holds.iter().filter(applies);
    holds
        .clone()
        .find(|hold| !matches!(hold, Hold::Spacing { .. }))
        .or_else(|| holds.next())
}

/// A queued intent's sentence for `hold`: "Waiting: CPU use is at 91%. The
/// limit is 85%."
pub fn hold_reason(hold: &Hold, now: DateTime<Utc>, zone: &dyn LocalZone) -> String {
    match hold {
        Hold::Plan {
            resets_at: Some(at),
            ..
        } => format!(
            "Waiting: the plan's usage limit is reached. It resets {}.",
            at_text(*at, now, zone)
        ),
        Hold::Plan {
            resets_at: None,
            until,
            ..
        } => format!(
            "Waiting: the plan's usage limit is reached. The queue tries again {}.",
            at_text(*until, now, zone)
        ),
        Hold::TokensWeek { budget, until, .. } => format!(
            "Waiting: this week's token budget ({}) is used. A new week starts {}.",
            tokens_text(*budget),
            at_text(*until, now, zone)
        ),
        Hold::TokensDay { budget, until, .. } => format!(
            "Waiting: today's token budget ({}) is used. A new day starts {}.",
            tokens_text(*budget),
            at_text(*until, now, zone)
        ),
        Hold::Disk {
            repo_id,
            available_bytes,
            min_free_gb,
        } => {
            let place = match repo_id {
                Some(_) => "where this repository is",
                None => "where SmithAgents keeps its data",
            };
            format!(
                "Waiting: {} of disk space is free {place}. The limit is {}.",
                free_gb_text(*available_bytes),
                LimitField::Disk.value_label(Some(u64::from(*min_free_gb)))
            )
        }
        Hold::Memory {
            available_bytes,
            min_free_gb,
        } => format!(
            "Waiting: {} of memory is free. The limit is {}.",
            free_gb_text(*available_bytes),
            LimitField::Memory.value_label(Some(u64::from(*min_free_gb)))
        ),
        Hold::Cpu {
            percent,
            max_percent,
        } => format!(
            "Waiting: CPU use is at {}. The limit is {}.",
            cpu_text(*percent, Some(*max_percent)),
            LimitField::Cpu.value_label(Some(u64::from(*max_percent)))
        ),
        Hold::Spacing { .. } => {
            "Waiting: measuring the machine before the next agent starts.".to_owned()
        }
    }
}
