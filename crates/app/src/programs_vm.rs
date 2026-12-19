//! The texts of a runtime's agent programs and of its git, from the daemon's
//! programs status: each program's status line and the line of its hold, the
//! programs a menu offers, what an install asks and what it installed, agy's
//! shared sign-in, and what a program's block in Settings, Agent defaults,
//! holds.
//!
//! A path, a link, a model's name, a machine's name or a sentence of the
//! daemon is shown, never printed: each view model's `Debug` prints only
//! whether there is one, or how long it is.

use std::fmt;

use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::{AgentProgram, Effort};
use helmsmith_protocol::intent::{AgentDefaults, ProgramDefaults, ProgramSettings};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::plugin::{InstallItem, InstallPlan};
use helmsmith_protocol::program::{
    GitState, GitStatus, HoldReason, ModelOption, ProgramState, ProgramStatus, ProgramsStatus,
};
use helmsmith_protocol::sign_ins::{SignInKind, SignInsOverview};

use crate::desktop_model::times::{at_text, moment_text, LocalZone};
use crate::workspaces::{Place, Runtime};

/// The caption of the default program's menu.
pub const PROGRAM_CAPTION: &str = "Program";
/// The line under the default program's menu.
pub const PROGRAM_HELP: &str = "New agents and intents use this program unless you choose another. An agent keeps the program it was made with.";
/// The note under the default program's menu while agy is the default.
pub const AGY_DEFAULT_NOTE: &str = "agy is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. While agy is the default, intents are not polished: choose Claude Code to polish.";
/// The caption over the programs' blocks.
pub const AGENT_PROGRAMS_CAPTION: &str = "Agent programs";
pub const CHECK_AGAIN_LABEL: &str = "Check again";
pub const CHECKING_LABEL: &str = "Checking…";
/// The button of a block that offers an install: it asks first.
pub const INSTALL_LABEL: &str = "Install…";
/// The question's button that installs.
pub const INSTALL_CONFIRM_LABEL: &str = "Install";
pub const INSTALLING_LABEL: &str = "Installing…";
pub const TRY_AGAIN_LABEL: &str = "Try again";
/// Where Try again is, said where a held program's line shows without it.
pub const TRY_AGAIN_IN_SETTINGS_TEXT: &str = "Try again is in Settings, Agent defaults.";
pub const MODEL_CAPTION: &str = "Model";
pub const EFFORT_CAPTION: &str = "Effort";
/// The model agy runs with when none is chosen: its manifest's
/// `default_model`.
pub const AGY_DEFAULT_MODEL: &str = "gemini-4-carbon-medium";
/// The note under agy's Model menu: agy has no Effort menu.
pub const AGY_MODEL_NOTE: &str =
    "agy's model names carry their effort, as gemini-4-carbon-medium does.";
/// The last of agy's lines in its block.
pub const AGY_OWN_FOLDER_TEXT: &str = "SmithAgents runs agy in a folder of its own, so agents run by agy do not use your MCP servers, plugins or hooks.";
/// The accessible label of New agent's chooser, the menu button beside it.
pub const NEW_AGENT_PROGRAM_LABEL: &str = "Choose the program and repository for a new agent";
/// The caption of an intent's Program menu.
pub const INTENT_PROGRAM_CAPTION: &str = "Program:";

/// The end of an `unknown_version` program's status line.
const VERSION_UNREAD: &str = "Its version could not be read; it runs anyway.";
/// The variables that give agy a sign-in of its own: a Gemini API key, or
/// the machine's Google Cloud credentials.
const AGY_OWN_SIGN_INS: [&str; 2] = ["GEMINI_API_KEY", "AGY_ADC_AUTH"];
/// The end of agy's shared sign-in sentence.
const OWN_SIGN_IN: &str = "To give this runtime a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).";
/// The name the install route gives Node.js (`InstallItem::node`).
const NODE_JS: &str = "Node.js";

/// Whether a program in `state` can run agents, as the daemon rules: every
/// state but `turned_off`, `unsupported`, `missing` and `too_old`.
pub fn usable(state: ProgramState) -> bool {
    match state {
        ProgramState::Ok
        | ProgramState::UnknownVersion
        | ProgramState::SignedOut
        | ProgramState::Unchecked => true,
        ProgramState::TurnedOff
        | ProgramState::Unsupported
        | ProgramState::Missing
        | ProgramState::TooOld => false,
    }
}

/// `program`'s entry in `status`.
pub fn program_status(status: &ProgramsStatus, program: AgentProgram) -> Option<&ProgramStatus> {
    status
        .programs
        .iter()
        .find(|entry| entry.program == program)
}

/// The listed entries of `status`, in [`AgentProgram::ALL`]'s order.
fn listed(status: Option<&ProgramsStatus>) -> impl Iterator<Item = &ProgramStatus> {
    AgentProgram::ALL
        .into_iter()
        .filter_map(move |program| status.and_then(|status| program_status(status, program)))
}

/// Whether `value` is there, which is all a `Debug` line says of it.
fn shown<T>(value: &Option<T>) -> &'static str {
    if value.is_some() {
        "Some(..)"
    } else {
        "None"
    }
}

/// A program's status line, and whether it carries the warning mark.
#[derive(Clone, PartialEq, Eq)]
pub struct StatusLineVm {
    pub text: String,
    pub warning: bool,
}

/// The line may hold a path, a machine's name or the daemon's sentence: only
/// its length is printed.
impl fmt::Debug for StatusLineVm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StatusLineVm")
            .field("text", &self.text.len())
            .field("warning", &self.warning)
            .finish()
    }
}

/// The machine of an SSH destination: what follows its last `@`.
fn host_of(destination: &str) -> &str {
    destination
        .rsplit_once('@')
        .map_or(destination, |(_, host)| host)
}

/// `entry`'s status line, its program being at `place`. `None` for an `ok`
/// program without a version, and for a `too_old` one without its versions
/// or the daemon's sentence.
pub fn status_line(entry: &ProgramStatus, place: &Where) -> Option<StatusLineVm> {
    let plain = |text: String| StatusLineVm {
        text,
        warning: false,
    };
    match entry.state {
        ProgramState::Ok => {
            let version = entry.version.as_deref()?;
            Some(plain(match &entry.path {
                Some(path) => format!("Version {version} · {path}"),
                None => format!("Version {version}"),
            }))
        }
        ProgramState::Missing => Some(plain(match place {
            Where::ThisComputer => "Not installed on this computer.".to_owned(),
            Where::Ssh { destination, .. } => {
                format!("Not installed on {}.", host_of(destination))
            }
        })),
        ProgramState::UnknownVersion => Some(StatusLineVm {
            text: match &entry.path {
                Some(path) => format!("Installed at {path}. {VERSION_UNREAD}"),
                None => VERSION_UNREAD.to_owned(),
            },
            warning: true,
        }),
        ProgramState::TooOld => match (&entry.version, &entry.minimum) {
            (Some(version), Some(minimum)) => Some(plain(format!(
                "Version {version} is older than {minimum}, the oldest SmithAgents works with. Update it, then Check again."
            ))),
            _ => entry.message.clone().map(plain),
        },
        ProgramState::Unsupported => Some(plain(entry.message.clone().unwrap_or_else(|| {
            format!(
                "This version of SmithAgents cannot run {} yet.",
                entry.name
            )
        }))),
        ProgramState::TurnedOff => Some(plain(
            "Turned off on this runtime (its plugin is disabled).".to_owned(),
        )),
        ProgramState::SignedOut => Some(StatusLineVm {
            text: held_line(entry.program),
            warning: true,
        }),
        ProgramState::Unchecked => Some(plain("Not checked yet.".to_owned())),
    }
}

/// Whether `entry`'s `limit` hold ends when its plan resets: its `until` is
/// the `resets_at` of a plan window of the same program in `limits`. Any
/// other `until` is the daemon's own time to try the program again.
pub fn reset_believed(entry: &ProgramStatus, limits: Option<&LimitsStatus>) -> bool {
    let Some(hold) = &entry.hold else {
        return false;
    };
    let (HoldReason::Limit, Some(until)) = (hold.reason, hold.until) else {
        return false;
    };
    limits.is_some_and(|limits| {
        limits
            .plan
            .iter()
            .any(|window| window.program == entry.program && window.resets_at == Some(until))
    })
}

/// The line of `entry`'s hold, for its block and the runtime's info; `None`
/// when it is not held.
pub fn held_text(
    entry: &ProgramStatus,
    limits: Option<&LimitsStatus>,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Option<String> {
    let hold = entry.hold.as_ref()?;
    if hold.probing {
        return Some(probing_text(entry.program));
    }
    let name = &entry.name;
    let text = match hold.reason {
        HoldReason::Limit => match hold.until {
            Some(until) if reset_believed(entry, limits) => format!(
                "{name} is held: its usage limit is reached, until it resets {}.",
                at_text(until, now, zone)
            ),
            Some(until) => format!(
                "{name} is held: its usage limit is reached, until {}.",
                moment_text(until, now, zone)
            ),
            None => format!("{name} is held: its usage limit is reached."),
        },
        HoldReason::Refused => format!("{name} is held: it refused its sign-in."),
        HoldReason::Failing => match hold.until {
            Some(until) => format!(
                "{name} is held: its last two runs failed before they began, until {}.",
                moment_text(until, now, zone)
            ),
            None => format!("{name} is held: its last two runs failed before they began."),
        },
        HoldReason::AccountOnHold
        | HoldReason::Organization
        | HoldReason::SignedOut
        | HoldReason::OtherSignIn
        | HoldReason::Gone => held_line(entry.program),
        HoldReason::Unrecognised => format!("{name} is held."),
    };
    Some(text)
}

/// Why a queued intent of `entry`'s program waits, while the program is held
/// for its usage limit or for failing runs, or is being tried again after
/// one of those; `None` for any other hold (a sign-in's reason has its own
/// line), a hold without an end, or no hold. A held program this does not
/// word reads in the intent as held, after it.
pub fn waiting_text(
    entry: &ProgramStatus,
    limits: Option<&LimitsStatus>,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Option<String> {
    let hold = entry.hold.as_ref()?;
    let name = &entry.name;
    let timed = matches!(hold.reason, HoldReason::Limit | HoldReason::Failing);
    if hold.probing {
        return timed
            .then(|| format!("Waiting: {name} is being tried again with one intent first."));
    }
    let at = at_text(hold.until?, now, zone);
    match hold.reason {
        HoldReason::Limit if reset_believed(entry, limits) => Some(format!(
            "Waiting: {name}'s usage limit is reached. It resets {at}."
        )),
        HoldReason::Limit => Some(format!(
            "Waiting: {name}'s usage limit is reached. {name} is tried again {at}."
        )),
        HoldReason::Failing => Some(format!(
            "Waiting: {name}'s last two runs failed before they began. {name} is tried again {at}."
        )),
        HoldReason::Refused
        | HoldReason::AccountOnHold
        | HoldReason::Organization
        | HoldReason::SignedOut
        | HoldReason::OtherSignIn
        | HoldReason::Gone
        | HoldReason::Unrecognised => None,
    }
}

/// The runtime's "Queue held:" line while an intent of `entry`'s program is
/// queued and the program is held for its usage limit or for failing runs;
/// `None` while it is being tried again, for any other hold, a hold without
/// an end, or no hold. `_limits` is taken as [`held_text`] takes it: this
/// line does not say whether the time is a reset.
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

/// Each listed program that is held ([`ProgramWarning::Held`], its
/// [`held_text`]) or not usable ([`ProgramWarning::CannotRun`], its status
/// line), in [`AgentProgram::ALL`]'s order.
pub fn program_warnings(
    status: Option<&ProgramsStatus>,
    place: &Where,
    limits: Option<&LimitsStatus>,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Vec<(AgentProgram, ProgramWarning, String)> {
    listed(status)
        .filter_map(|entry| {
            if let Some(line) = held_text(entry, limits, now, zone) {
                return Some((entry.program, ProgramWarning::Held, line));
            }
            if usable(entry.state) {
                return None;
            }
            let line = status_line(entry, place)?.text;
            Some((entry.program, ProgramWarning::CannotRun, line))
        })
        .collect()
}

/// Each listed `unknown_version` program's `message`, in
/// [`AgentProgram::ALL`]'s order: the program runs, so it is a note, never a
/// warning.
pub fn program_notes(status: Option<&ProgramsStatus>) -> Vec<(AgentProgram, String)> {
    listed(status)
        .filter(|entry| entry.state == ProgramState::UnknownVersion)
        .filter_map(|entry| Some((entry.program, entry.message.clone()?)))
        .collect()
}

/// One program of a program menu: whether it can be chosen, and, when it
/// cannot, its status line (under its name, and at the end of its
/// accessible label).
#[derive(Clone, PartialEq, Eq)]
pub struct ProgramChoiceVm {
    pub program: AgentProgram,
    pub usable: bool,
    pub line: Option<String>,
}

/// The line may hold a machine's name or the daemon's sentence: only whether
/// there is one is printed.
impl fmt::Debug for ProgramChoiceVm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProgramChoiceVm")
            .field("program", &self.program)
            .field("usable", &self.usable)
            .field("line", &format_args!("{}", shown(&self.line)))
            .finish()
    }
}

/// One per program of [`AgentProgram::ALL`], in its order: a program the
/// status does not list cannot be chosen and has no line. Empty when
/// `status` is `None`: no status, no choice.
pub fn program_choices(status: Option<&ProgramsStatus>, place: &Where) -> Vec<ProgramChoiceVm> {
    let Some(status) = status else {
        return Vec::new();
    };
    AgentProgram::ALL
        .into_iter()
        .map(|program| match program_status(status, program) {
            Some(entry) if usable(entry.state) => ProgramChoiceVm {
                program,
                usable: true,
                line: None,
            },
            Some(entry) => ProgramChoiceVm {
                program,
                usable: false,
                line: status_line(entry, place).map(|line| line.text),
            },
            None => ProgramChoiceVm {
                program,
                usable: false,
                line: None,
            },
        })
        .collect()
}

/// An item of New agent's program menu: `New agent with agy`, the default
/// program's ending ` (default)`.
pub fn new_agent_item_text(program: AgentProgram, default: AgentProgram) -> String {
    let name = program.name();
    if program == default {
        format!("New agent with {name} (default)")
    } else {
        format!("New agent with {name}")
    }
}

/// An intent's Program menu's text: `Default (Claude Code)` while it names
/// none, else the program it names.
pub fn intent_choice_text(choice: Option<AgentProgram>, default: AgentProgram) -> String {
    match choice {
        None => format!("Default ({})", default.name()),
        Some(program) => program.name().to_owned(),
    }
}

/// git's line, and whether it carries the warning mark.
#[derive(Clone, PartialEq, Eq)]
pub struct GitLineVm {
    pub text: String,
    pub warning: bool,
}

/// The line may hold a path or the daemon's sentence: only its length is
/// printed.
impl fmt::Debug for GitLineVm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitLineVm")
            .field("text", &self.text.len())
            .field("warning", &self.warning)
            .finish()
    }
}

/// A missing git's line: the daemon's sentence, marked. `git`, marked, is a
/// fallback for a missing git without a sentence, which the daemon does not
/// send: it always gives its own.
fn git_missing_line(git: &GitStatus) -> GitLineVm {
    GitLineVm {
        text: git.message.clone().unwrap_or_else(|| "git".to_owned()),
        warning: true,
    }
}

/// git's line in Settings, Agent defaults: `git 2.47.1 · /path/to/git`,
/// without what the daemon did not find.
pub fn git_settings_line(git: &GitStatus) -> GitLineVm {
    match git.state {
        GitState::Ok => GitLineVm {
            text: match (&git.version, &git.path) {
                (Some(version), Some(path)) => format!("git {version} · {path}"),
                (Some(version), None) => format!("git {version}"),
                (None, Some(path)) => format!("git · {path}"),
                (None, None) => "git".to_owned(),
            },
            warning: false,
        },
        GitState::Missing => git_missing_line(git),
        GitState::Unchecked => GitLineVm {
            text: "git: not checked yet.".to_owned(),
            warning: false,
        },
    }
}

/// git's line in the runtime's info: `git 2.47.1`, or a missing git's
/// sentence; `None` while it is not checked, or without a version.
pub fn git_info_line(git: &GitStatus) -> Option<GitLineVm> {
    match git.state {
        GitState::Ok => git.version.as_ref().map(|version| GitLineVm {
            text: format!("git {version}"),
            warning: false,
        }),
        GitState::Missing => Some(git_missing_line(git)),
        GitState::Unchecked => None,
    }
}

/// Whether the program cannot run for a lack of it: `missing` or `too_old`.
fn wants_install(entry: &ProgramStatus) -> bool {
    matches!(entry.state, ProgramState::Missing | ProgramState::TooOld)
}

/// Whether `entry`'s block offers Install: the program is missing or too
/// old, the daemon can install it, and its status names the plugin and the
/// command the install route takes.
pub fn install_offered(entry: &ProgramStatus) -> bool {
    wants_install(entry)
        && entry.installable
        && entry.plugin_id.is_some()
        && entry.command.is_some()
}

/// The line beside Install.
pub fn install_note(entry: &ProgramStatus) -> String {
    format!(
        "Installs {} on this runtime with mise, and mise itself (in ~/.local/bin) when it is not there.",
        entry.name
    )
}

/// Where to install a missing or too old program by hand, when the daemon
/// cannot install it and its manifest names a page.
pub fn by_hand_text(entry: &ProgramStatus) -> Option<String> {
    if !wants_install(entry) || entry.installable {
        return None;
    }
    let url = entry.install_url.as_deref()?;
    Some(format!(
        "Install {} by hand on this runtime: {url}",
        entry.name
    ))
}

/// An item as the install's question names it: mise with its version and
/// its folder (`mise 2026.11.9 (in ~/.local/bin)`), Node.js by its name
/// alone, whatever else its item holds, a command by its label and the spec
/// mise is given (`Claude Code (claude)`).
fn asked(item: &InstallItem) -> String {
    if let Some(place) = &item.place {
        let folder = place
            .rsplit_once('/')
            .map_or(place.as_str(), |(folder, _)| folder);
        return format!("{} (in {folder})", item.said());
    }
    if item.name == NODE_JS {
        return item.name.clone();
    }
    match &item.spec {
        Some(spec) => format!("{} ({spec})", item.name),
        None => item.said(),
    }
}

/// The install's question: each item the daemon's plan names, in its order.
pub fn install_question(plan: &InstallPlan) -> String {
    let items: Vec<String> = plan.will_install.iter().map(asked).collect();
    format!(
        "Install on this runtime, with mise: {}? It can take a few minutes.",
        items.join(", ")
    )
}

/// What an answered install installed; `None` when it names nothing (an
/// older daemon's answer).
pub fn installed_text(installed: &[InstallItem]) -> Option<String> {
    if installed.is_empty() {
        return None;
    }
    let said: Vec<String> = installed.iter().map(InstallItem::said).collect();
    Some(format!("Installed: {}.", said.join(", ")))
}

/// Whether agy's agents row in the sign-ins overview names a sign-in of
/// agy's own among its variables: a Gemini API key or Google Cloud
/// credentials (`AGY_OWN_SIGN_INS`); `None` without an overview or an agy
/// row. It reads only the names Secrets assign: a key or credentials the
/// daemon inherited from its own environment are not among them.
pub fn agy_on_own_sign_in(overview: Option<&SignInsOverview>) -> Option<bool> {
    let row = overview?
        .sign_ins
        .iter()
        .find(|row| row.kind == SignInKind::Agents && row.program == Some(AgentProgram::Agy))?;
    let agents = row.agents.as_ref()?;
    Some(
        agents
            .variables
            .iter()
            .any(|name| AGY_OWN_SIGN_INS.contains(&name.as_str())),
    )
}

/// Whose Google sign-in agy uses at `place`, and who shares it; `None`
/// unless it is known that agy runs on no sign-in of its own there
/// ([`agy_on_own_sign_in`]). `others_here`: another runtime of the app's
/// list runs on this computer.
pub fn agy_shared_text(
    place: &Where,
    others_here: bool,
    own_sign_in: Option<bool>,
) -> Option<String> {
    if own_sign_in != Some(false) {
        return None;
    }
    let shared = match place {
        Where::ThisComputer if others_here => "Uses the Google sign-in stored for your user on this computer, the same as every runtime of yours here that uses agy without an API key, and Antigravity's own app.".to_owned(),
        Where::ThisComputer => "Uses the Google sign-in stored for your user on this computer, shared with Antigravity's own app and any runtime you add here later.".to_owned(),
        Where::Ssh { destination, .. } => match destination.rsplit_once('@') {
            Some((user, host)) => format!(
                "Uses the Google sign-in stored for {user} on {host}, the same as every runtime that runs agy there as {user} without an API key."
            ),
            None => format!(
                "Uses the Google sign-in stored for the user it signs in as on {destination}, the same as every runtime that runs agy there as that user without an API key."
            ),
        },
    };
    Some(format!("{shared} {OWN_SIGN_IN}"))
}

/// What `program` runs with once its own model is cleared, as
/// `program_model_menu`'s `defaults`: for agy a record whose agy model is
/// [`AGY_DEFAULT_MODEL`]; `None` for the others, whose manifests name no
/// default model.
pub fn cleared_defaults(program: AgentProgram) -> Option<AgentDefaults> {
    match program {
        AgentProgram::Agy => Some(with_model(
            AgentDefaults::default(),
            program,
            Some(AGY_DEFAULT_MODEL.to_owned()),
        )),
        AgentProgram::ClaudeCode | AgentProgram::Codex => None,
    }
}

/// `program`'s model and effort in `settings`.
fn defaults_mut(settings: &mut ProgramSettings, program: AgentProgram) -> &mut ProgramDefaults {
    match program {
        AgentProgram::ClaudeCode => &mut settings.claude_code,
        AgentProgram::Agy => &mut settings.agy,
        AgentProgram::Codex => &mut settings.codex,
    }
}

/// `defaults` with `program` the default program.
pub fn with_program(mut defaults: AgentDefaults, program: AgentProgram) -> AgentDefaults {
    defaults.program = program;
    defaults
}

/// `defaults` with `program`'s model `model` (`None`: cleared), the rest
/// kept.
pub fn with_model(
    mut defaults: AgentDefaults,
    program: AgentProgram,
    model: Option<String>,
) -> AgentDefaults {
    defaults_mut(&mut defaults.programs, program).model = model;
    defaults
}

/// `defaults` with `program`'s effort `effort` (`None`: cleared), the rest
/// kept.
pub fn with_effort(
    mut defaults: AgentDefaults,
    program: AgentProgram,
    effort: Option<Effort>,
) -> AgentDefaults {
    defaults_mut(&mut defaults.programs, program).effort = effort;
    defaults
}

/// What a block needs besides its entry; `defaults` is the stored record,
/// `None` while it is not read.
#[derive(Clone, Copy)]
pub struct BlockFacts<'a> {
    pub place: &'a Where,
    pub others_here: bool,
    pub agy_on_own_sign_in: Option<bool>,
    pub defaults: Option<&'a AgentDefaults>,
    pub limits: Option<&'a LimitsStatus>,
    pub now: DateTime<Utc>,
    pub zone: &'a dyn LocalZone,
}

/// How a block offers to install its program.
#[derive(Clone, PartialEq, Eq)]
pub enum InstallOfferVm {
    /// Install…, with its note.
    Install { note: String },
    /// Where to install it by hand, and the page's link.
    ByHand { text: String, url: String },
}

/// A link is the manifest's own: only the variant is printed.
impl fmt::Debug for InstallOfferVm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Install { .. } => "Install",
            Self::ByHand { .. } => "ByHand",
        })
    }
}

/// A program's block in Settings, Agent defaults.
#[derive(Clone, PartialEq, Eq)]
pub struct ProgramBlockVm {
    pub program: AgentProgram,
    pub name: String,
    pub status: Option<StatusLineVm>,
    pub install: Option<InstallOfferVm>,
    /// agy only: the FAQ, the shared sentence when it applies, its own folder.
    pub agy_lines: Vec<String>,
    /// `program_model_menu`'s menu; `None`: no Model menu.
    pub model: Option<Menu<String>>,
    /// agy's note under its Model menu.
    pub model_note: Option<String>,
    /// `program_effort_menu`'s menu; `None`: no Effort menu.
    pub effort: Option<Menu<Effort>>,
    pub held: Option<String>,
    pub try_again: bool,
}

/// The lines hold paths, links, a machine's name, the daemon's sentences and
/// the models a person stored: of each part only whether there is one, or
/// how many, is printed.
impl fmt::Debug for ProgramBlockVm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProgramBlockVm")
            .field("program", &self.program)
            .field("name", &self.name.len())
            .field("status", &format_args!("{}", shown(&self.status)))
            .field("install", &format_args!("{}", shown(&self.install)))
            .field("agy_lines", &self.agy_lines.len())
            .field("model", &format_args!("{}", shown(&self.model)))
            .field("model_note", &format_args!("{}", shown(&self.model_note)))
            .field("effort", &format_args!("{}", shown(&self.effort)))
            .field("held", &format_args!("{}", shown(&self.held)))
            .field("try_again", &self.try_again)
            .finish()
    }
}

/// `entry`'s block. An `unsupported` program's has its status line and
/// agy's lines only. A signed-out program's hold is drawn once: as its held
/// line, with no status line.
pub fn program_block(entry: &ProgramStatus, facts: &BlockFacts<'_>) -> ProgramBlockVm {
    let program = entry.program;
    let agy_lines = if program == AgentProgram::Agy {
        let shared = agy_shared_text(facts.place, facts.others_here, facts.agy_on_own_sign_in);
        [
            Some(AGY_FAQ_TEXT.to_owned()),
            shared,
            Some(AGY_OWN_FOLDER_TEXT.to_owned()),
        ]
        .into_iter()
        .flatten()
        .collect()
    } else {
        Vec::new()
    };
    let mut block = ProgramBlockVm {
        program,
        name: entry.name.clone(),
        status: status_line(entry, facts.place),
        install: None,
        agy_lines,
        model: None,
        model_note: None,
        effort: None,
        held: None,
        try_again: false,
    };
    if entry.state == ProgramState::Unsupported {
        return block;
    }
    block.held = held_text(entry, facts.limits, facts.now, facts.zone);
    if entry.state == ProgramState::SignedOut && block.held.is_some() {
        block.status = None;
    }
    block.install = if install_offered(entry) {
        Some(InstallOfferVm::Install {
            note: install_note(entry),
        })
    } else {
        by_hand_text(entry)
            .zip(entry.install_url.clone())
            .map(|(text, url)| InstallOfferVm::ByHand { text, url })
    };
    let stored = facts.defaults.map(|defaults| defaults.programs.of(program));
    block.model = program_model_menu(
        program,
        stored.and_then(|stored| stored.model.as_deref()),
        Some(entry),
        cleared_defaults(program).as_ref(),
    );
    block.model_note =
        (program == AgentProgram::Agy && block.model.is_some()).then(|| AGY_MODEL_NOTE.to_owned());
    block.effort = program_effort_menu(
        program,
        stored.and_then(|stored| stored.effort),
        Some(entry),
        None,
    );
    block.try_again = try_again_shown(entry);
    block
}

// ---- A program on an agent's row ---------------------------------------------

/// The program as line 1 draws it, after the agent's name and before the
/// marks: its name, and why it is warned of in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowProgramVm {
    pub name: &'static str,
    /// The theme token it is drawn in: "status-warn" or "muted-foreground".
    pub token: &'static str,
    /// Why it is warned of: held, or it cannot run; `None` while it is fine.
    pub warning: Option<ProgramWarning>,
}

impl RowProgramVm {
    /// Whether the program is warned of: drawn in `status-warn`, its words
    /// ([`RowProgramVm::text`]) saying why, so its colour is not the only
    /// cue.
    pub fn warned(&self) -> bool {
        self.warning.is_some()
    }

    /// What line 1 draws: "<name> (held)", "<name> (cannot run)", or the
    /// name alone ([`program_text`]).
    pub fn text(&self) -> String {
        program_text(self.name, self.warning)
    }

    /// What line 1 draws of the program once its name has gone from a
    /// narrow row: "(held)" or "(cannot run)"; `None` while it is fine.
    pub fn warning_text(&self) -> Option<String> {
        self.warning.map(|warning| format!("({})", warning.word()))
    }
}

/// Why a program is warned of: what its line in [`RowPrograms::warnings`]
/// is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramWarning {
    /// It is held: the line is its hold's.
    Held,
    /// It is not usable and not held: the line is its status line.
    CannotRun,
}

impl ProgramWarning {
    /// The words after the program's name in a row's accessible label: "is
    /// held", "cannot run".
    pub fn words(self) -> &'static str {
        match self {
            Self::Held => "is held",
            Self::CannotRun => "cannot run",
        }
    }

    /// The word line 1 puts in brackets after the program's name: "held" or
    /// "cannot run".
    pub fn word(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::CannotRun => "cannot run",
        }
    }
}

/// What the rows know of the programs.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RowPrograms {
    /// The runtime's default program; `None` while the agent defaults are not read.
    pub default: Option<AgentProgram>,
    /// `program_warnings`: each program held or not usable, why, and its line.
    pub warnings: Vec<(AgentProgram, ProgramWarning, String)>,
    /// `program_notes`: each `unknown_version` program's sentence.
    pub notes: Vec<(AgentProgram, String)>,
}

/// A warning or a note can be the daemon's sentence or name a machine: only
/// the programs they are of, and why each is warned of, are printed.
impl std::fmt::Debug for RowPrograms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let warnings: Vec<(AgentProgram, ProgramWarning)> = self
            .warnings
            .iter()
            .map(|(program, kind, _)| (*program, *kind))
            .collect();
        let notes: Vec<AgentProgram> = self.notes.iter().map(|(program, _)| *program).collect();
        f.debug_struct("RowPrograms")
            .field("default", &self.default)
            .field("warnings", &warnings)
            .field("notes", &notes)
            .finish()
    }
}

impl RowPrograms {
    /// `program`'s line in `warnings`, if it has one.
    pub fn warning_of(&self, program: AgentProgram) -> Option<&str> {
        self.warning(program).map(|(_, line)| line.as_str())
    }

    /// Why `program` is in `warnings`, if it is ([`warning_kind_in`]).
    pub fn warning_kind_of(&self, program: AgentProgram) -> Option<ProgramWarning> {
        warning_kind_in(&self.warnings, program)
    }

    /// `program`'s sentence in `notes`, if it has one.
    pub fn note_of(&self, program: AgentProgram) -> Option<&str> {
        self.notes
            .iter()
            .find(|(listed, _)| *listed == program)
            .map(|(_, line)| line.as_str())
    }

    /// `program`'s entry in `warnings`, without the program.
    fn warning(&self, program: AgentProgram) -> Option<(&ProgramWarning, &String)> {
        self.warnings
            .iter()
            .find(|(listed, _, _)| *listed == program)
            .map(|(_, kind, line)| (kind, line))
    }
}

/// A program's name as an agent's row (line 1) and its chat's header draw
/// it: `"<name> (held)"` or `"<name> (cannot run)"` while `warning` says why
/// it is warned of, else the name alone.
pub fn program_text(name: &str, warning: Option<ProgramWarning>) -> String {
    match warning {
        Some(warning) => format!("{name} ({})", warning.word()),
        None => name.to_owned(),
    }
}

/// Why `program` is in `warnings` (each program held or not usable, as
/// [`RowPrograms::warnings`](crate::view_models::RowPrograms::warnings)
/// holds them), if it is: what makes an agent's or an intent's dot blocked,
/// and what a queued intent's waiting sentence says of its program, so the
/// two never disagree.
pub fn warning_kind_in(
    warnings: &[(AgentProgram, ProgramWarning, String)],
    program: AgentProgram,
) -> Option<ProgramWarning> {
    warnings
        .iter()
        .find(|(listed, _, _)| *listed == program)
        .map(|(_, kind, _)| *kind)
}

// ---- A program's menus -------------------------------------------------------

/// A dropdown of the composer: the button's text, and the items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu<T> {
    /// The button's text: the chosen item's.
    pub shown: String,
    /// Each item's value and text; `None` is "Default (…)", first.
    pub items: Vec<(Option<T>, String)>,
    /// The value of the item shown and checked: the agent's own, or `None`
    /// for "Default (…)".
    pub chosen: Option<T>,
}

impl<T: PartialEq> Menu<T> {
    /// The menu of `items`, `chosen` shown on its button.
    fn of(items: Vec<(Option<T>, String)>, chosen: Option<T>) -> Self {
        let shown = items
            .iter()
            .find(|(value, _)| *value == chosen)
            .map(|(_, text)| text.clone())
            .unwrap_or_default();
        Self {
            shown,
            items,
            chosen,
        }
    }
}

/// [`model_menu`](crate::chat_vm::model_menu) of a program rather than an agent: what `model_menu(agent, …)` gives is
/// `program_model_menu(agent.program, agent.model.as_deref(), …)`. `chosen` is the model stored.
pub fn program_model_menu(
    program: AgentProgram,
    chosen: Option<&str>,
    status: Option<&ProgramStatus>,
    defaults: Option<&AgentDefaults>,
) -> Option<Menu<String>> {
    let listed = status.map_or(&[][..], |status| status.models.as_slice());
    if listed.is_empty() && chosen.is_none() {
        return None;
    }
    let runtime = defaults.and_then(|defaults| defaults.programs.of(program).model.as_deref());
    let first = match runtime {
        Some(id) => {
            let named = listed.iter().find(|option| option.id == id);
            format!(
                "Default ({})",
                named.map_or_else(|| id.to_owned(), model_item)
            )
        }
        None => "Default".to_owned(),
    };
    let mut items = vec![(None, first)];
    items.extend(
        listed
            .iter()
            .map(|option| (Some(option.id.clone()), model_item(option))),
    );
    if let Some(stored) = chosen.filter(|stored| !listed.iter().any(|option| option.id == *stored))
    {
        items.push((Some(stored.to_owned()), stored.to_owned()));
    }
    Some(Menu::of(items, chosen.map(str::to_owned)))
}

/// A listed model's item: its label, and its note after a dot when it has one.
fn model_item(option: &ModelOption) -> String {
    match &option.note {
        Some(note) => format!("{} · {note}", option.label),
        None => option.label.clone(),
    }
}

/// [`effort_menu`](crate::chat_vm::effort_menu) of a program rather than an agent: what `effort_menu(agent, …)` gives is
/// `program_effort_menu(agent.program, agent.effort, …)`. `chosen` is the level stored.
pub fn program_effort_menu(
    program: AgentProgram,
    chosen: Option<Effort>,
    status: Option<&ProgramStatus>,
    defaults: Option<&AgentDefaults>,
) -> Option<Menu<Effort>> {
    let listed = status.map_or(&[][..], |status| status.efforts.as_slice());
    if listed.is_empty() {
        return None;
    }
    let runtime = defaults.and_then(|defaults| defaults.programs.of(program).effort);
    let first = match runtime {
        Some(effort) => format!("Default ({})", effort_item(effort)),
        None => "Default thinking".to_owned(),
    };
    let mut items = vec![(None, first)];
    items.extend(
        listed
            .iter()
            .map(|effort| (Some(*effort), effort_item(*effort))),
    );
    if let Some(stored) = chosen.filter(|stored| !listed.contains(stored)) {
        items.push((Some(stored), effort_item(stored)));
    }
    Some(Menu::of(items, chosen))
}

/// A thinking level's item: "Low thinking", "Extra high thinking".
pub(crate) fn effort_item(effort: Effort) -> String {
    format!("{} thinking", effort_label(effort))
}

/// A thinking level's name: "Low", "Medium", "High", "Extra high", "Max".
pub fn effort_label(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "Low",
        Effort::Medium => "Medium",
        Effort::High => "High",
        Effort::Xhigh => "Extra high",
        Effort::Max => "Max",
    }
}

// ---- Where a program runs, and its held lines --------------------------------

/// On agy's row, and under agy's machine choice.
pub const AGY_FAQ_TEXT: &str = "Google's Antigravity FAQ says that running agy inside another application is not supported on consumer plans. A Gemini API key (GEMINI_API_KEY in Secrets) keeps within it.";

/// The line of a program held for its sign-in.
pub fn held_line(program: AgentProgram) -> String {
    format!(
        "{}'s agents wait until its sign-in is fixed.",
        program.name()
    )
}

/// The line of a program whose hold is being probed.
pub fn probing_text(program: AgentProgram) -> String {
    format!("{} is being tried again with one intent.", program.name())
}

/// Where the runtime's daemon is, for the where line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Where {
    ThisComputer,
    Ssh {
        destination: String,
        port: Option<u16>,
    },
}

/// Where `runtime`'s daemon is; with no runtime, this computer.
pub fn where_of(runtime: Option<&Runtime>) -> Where {
    match runtime.map(|runtime| &runtime.place) {
        Some(Place::Ssh(ssh)) => Where::Ssh {
            destination: ssh.destination.as_str().to_owned(),
            port: ssh.port,
        },
        Some(Place::ThisComputer) | None => Where::ThisComputer,
    }
}
