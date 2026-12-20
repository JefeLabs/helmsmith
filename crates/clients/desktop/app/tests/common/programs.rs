//! The daemon's programs status for the tests of the app's isolation
//! screens, of the chat's modes, models and thinking levels and of the agent
//! programs' texts (each entry as the daemon sends it), and
//! [`FakePrograms`], which stands in
//! for the link's program commands: it records each call and answers it with
//! the next queued answer, else never (an install: when the test answers
//! it). As a fake, it leaves the status's `Action::ProgramsLoaded` to the
//! test. Every value is made up.

use std::cell::RefCell;
use std::collections::VecDeque;

use chrono::{DateTime, Utc};
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_desktop_app::app::link::{
    InstallAnswerFuture, InstallPlanAnswer, LinkError, ProgramAnswer, ProgramCommands,
};
use helmsmith_protocol::agent::{AgentProgram, Effort, TurnMode};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::plugin::{InstallAnswer, InstallPlan};
use helmsmith_protocol::program::{
    EngineState, GitState, GitStatus, HoldReason, ModelOption, ProgramHold, ProgramState,
    ProgramStatus, ProgramsStatus,
};

/// One call of the program commands, as the fake records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramCall {
    Check,
    Build,
    InstallPlan,
    Install,
}

/// The program commands' stand-in.
#[derive(Default)]
pub struct FakePrograms {
    pub calls: RefCell<Vec<ProgramCall>>,
    answers: RefCell<VecDeque<Result<ProgramsStatus, LinkError>>>,
    plans: RefCell<VecDeque<Result<InstallPlan, LinkError>>>,
    installed: RefCell<VecDeque<Result<InstallAnswer, LinkError>>>,
    /// The installs sent with no answer queued, oldest first, each waiting
    /// for [`FakePrograms::answer_install`].
    waiting: RefCell<VecDeque<oneshot::Sender<Result<InstallAnswer, LinkError>>>>,
    installs: RefCell<Vec<(String, String)>>,
}

impl FakePrograms {
    /// The answer of the next check or build that has none yet.
    pub fn queue(&self, answer: Result<ProgramsStatus, LinkError>) {
        self.answers.borrow_mut().push_back(answer);
    }

    /// The answer of the next `install_plan` that has none yet; without one,
    /// it never answers.
    pub fn queue_plan(&self, answer: Result<InstallPlan, LinkError>) {
        self.plans.borrow_mut().push_back(answer);
    }

    /// The answer of the next `install` that has none yet; without one, it
    /// waits until the test answers it ([`FakePrograms::answer_install`]),
    /// or forever.
    pub fn queue_install(&self, answer: Result<InstallAnswer, LinkError>) {
        self.installed.borrow_mut().push_back(answer);
    }

    /// Answers the oldest `install` still waiting.
    pub fn answer_install(&self, answer: Result<InstallAnswer, LinkError>) {
        let waiting = self
            .waiting
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("no install waits for an answer"));
        let _ = waiting.send(answer);
    }

    /// `(plugin_id, command)` of each `install_plan` and `install` call, in
    /// order.
    pub fn installs(&self) -> Vec<(String, String)> {
        self.installs.borrow().clone()
    }

    /// Records `call`, then answers with the next queued answer, or never.
    fn reply(&self, call: ProgramCall) -> ProgramAnswer {
        self.calls.borrow_mut().push(call);
        answer_or_never(self.answers.borrow_mut().pop_front())
    }

    /// Records `call` and what it names.
    fn record_install(&self, call: ProgramCall, plugin_id: &str, command: &str) {
        self.calls.borrow_mut().push(call);
        self.installs
            .borrow_mut()
            .push((plugin_id.to_owned(), command.to_owned()));
    }
}

impl ProgramCommands for FakePrograms {
    fn check_programs(&self) -> ProgramAnswer {
        self.reply(ProgramCall::Check)
    }

    fn build_container_image(&self) -> ProgramAnswer {
        self.reply(ProgramCall::Build)
    }

    fn install_plan(&self, plugin_id: &str, command: &str) -> InstallPlanAnswer {
        self.record_install(ProgramCall::InstallPlan, plugin_id, command);
        answer_or_never(self.plans.borrow_mut().pop_front())
    }

    fn install(&self, plugin_id: &str, command: &str) -> InstallAnswerFuture {
        self.record_install(ProgramCall::Install, plugin_id, command);
        if let Some(answer) = self.installed.borrow_mut().pop_front() {
            return async move { answer }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        self.waiting.borrow_mut().push_back(tx);
        async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
    }
}

/// `answer` as a future, or one that never answers.
fn answer_or_never<T: 'static>(
    answer: Option<Result<T, LinkError>>,
) -> LocalBoxFuture<'static, Result<T, LinkError>> {
    match answer {
        Some(answer) => async move { answer }.boxed_local(),
        None => std::future::pending().boxed_local(),
    }
}

/// An entry of `program` (its wire word), `ok`, listing `modes`.
fn entry_with_modes(program: &str, modes: &[TurnMode]) -> serde_json::Value {
    serde_json::json!({
        "program": program, "plugin_id": null, "name": program, "command": null,
        "state": "ok", "path": null, "version": null, "minimum": null,
        "installable": false, "install_url": null, "message": null, "checked_at": null,
        "modes": modes
    })
}

/// Git `ok`, a Claude Code entry listing every mode, and an agy entry listing
/// Agent alone.
pub fn programs_with_modes() -> ProgramsStatus {
    serde_json::from_value(serde_json::json!({
        "programs": [
            entry_with_modes("claude_code", &TurnMode::ALL),
            entry_with_modes("agy", &[TurnMode::Agent]),
        ],
        "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
    }))
    .unwrap_or_else(|e| panic!("a programs status: {e}"))
}

/// Claude Code's models as its manifest lists them: each one's name, label
/// and note.
pub const CLAUDE_CODE_MODELS: [(&str, &str, Option<&str>); 5] = [
    ("opus", "Claude Opus", None),
    ("sonnet", "Claude Sonnet", None),
    ("haiku", "Claude Haiku", None),
    ("opus[1m]", "Claude Opus", Some("1M context")),
    ("sonnet[1m]", "Claude Sonnet", Some("1M context")),
];

/// [`programs_with_modes`], with Claude Code listing [`CLAUDE_CODE_MODELS`]
/// and every thinking level, and agy one made-up model and no level.
pub fn programs_with_models() -> ProgramsStatus {
    let mut status = programs_with_modes();
    for entry in &mut status.programs {
        match entry.program {
            AgentProgram::ClaudeCode => {
                entry.models = CLAUDE_CODE_MODELS
                    .iter()
                    .map(|(id, label, note)| model(id, label, *note))
                    .collect();
                entry.efforts = Effort::ALL.to_vec();
            }
            AgentProgram::Agy => entry.models = vec![model("gemini-test", "Gemini Test", None)],
            AgentProgram::Codex => {}
        }
    }
    status
}

/// The entry of `program` in `status`.
pub fn entry_of(status: &ProgramsStatus, program: AgentProgram) -> ProgramStatus {
    status
        .programs
        .iter()
        .find(|entry| entry.program == program)
        .cloned()
        .unwrap_or_else(|| panic!("the status has no entry for {}", program.name()))
}

fn model(id: &str, label: &str, note: Option<&str>) -> ModelOption {
    ModelOption {
        id: id.to_owned(),
        label: label.to_owned(),
        note: note.map(str::to_owned),
    }
}

/// No programs, git `ok`, the engine in `state` with no version, sentence or
/// image.
pub fn programs_status(state: EngineState) -> ProgramsStatus {
    let mut status: ProgramsStatus = serde_json::from_value(serde_json::json!({
        "programs": [],
        "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
    }))
    .unwrap_or_else(|e| panic!("a programs status: {e}"));
    status.container_engine.state = state;
    status
}

/// Two of agy's models as its manifest lists them
/// (`crates/features/plugins/service/src/embedded/agy.toml:26-27`), the first its
/// `default_model`.
pub const AGY_MODELS: [(&str, &str); 2] = [
    ("gemini-4-carbon-medium", "Gemini 4 Carbon (Medium)"),
    ("gemini-4-carbon-high", "Gemini 4 Carbon (High)"),
];

/// The daemon's sentence for a missing git (`GIT_MISSING` in
/// `crates/features/programs/service/src/lib.rs`).
pub const GIT_MISSING: &str = "git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.";

/// When [`held`] holds a program: 2026-11-28T14:00:00Z.
fn held_since() -> DateTime<Utc> {
    "2026-11-28T14:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("the hold's time is not a time: {e}"))
}

/// `program`'s entry in `state` as the daemon's `program_status` sends it
/// (`crates/features/programs/service/src/lib.rs`): [`unchecked_entry`], then what `state`
/// adds, each sentence the daemon's own. The daemon sends `signed_out` only
/// with a sign-in hold: `SignedOut` is
/// `held(program_entry(program, Ok), HoldReason::SignedOut, None)`.
pub fn program_entry(program: AgentProgram, state: ProgramState) -> ProgramStatus {
    let mut entry = unchecked_entry(program);
    let name = program.name();
    let command = entry.command.clone().unwrap_or_default();
    let found = Some(format!("/path/to/{command}"));
    match state {
        ProgramState::Ok => {
            entry.path = found;
            entry.version = entry.minimum.clone();
        }
        ProgramState::UnknownVersion => {
            entry.path = found;
            entry.message = Some(format!(
                "{name} did not say its version; SmithAgents runs it anyway."
            ));
        }
        ProgramState::TurnedOff => {
            let plugin = entry.plugin_id.clone().unwrap_or_default();
            entry.message = Some(format!(
                "{name} is turned off on this runtime (its plugin, {plugin}, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again."
            ));
        }
        ProgramState::Unsupported => {
            entry.message = Some(format!("This daemon cannot run {name} yet."));
        }
        ProgramState::Missing => {
            entry.message = Some(format!(
                "{name} is not installed on this runtime: no {command} where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there."
            ));
        }
        ProgramState::TooOld => {
            let minimum = entry.minimum.clone().unwrap_or_default();
            entry.version = Some("0.1.0".into());
            entry.message = Some(format!(
                "{name} 0.1.0 is older than {minimum}, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults."
            ));
        }
        ProgramState::SignedOut => {
            return held(
                program_entry(program, ProgramState::Ok),
                HoldReason::SignedOut,
                None,
            )
        }
        ProgramState::Unchecked => {}
    }
    entry.state = state;
    entry
}

/// `program`'s entry before any check, as the daemon sends it: its
/// provider's plugin and command, its manifest's minimum, install link,
/// modes, models and thinking levels, installable, no check time and no
/// hold.
fn unchecked_entry(program: AgentProgram) -> ProgramStatus {
    let (plugin_id, command, minimum, install_url) = match program {
        AgentProgram::ClaudeCode => (
            "claude-code",
            "claude",
            "2.1.331",
            "https://code.claude.com/docs/en/setup",
        ),
        AgentProgram::Agy => (
            "agy",
            "agy",
            "1.5.18",
            "https://antigravity.google/docs/cli/install",
        ),
        AgentProgram::Codex => (
            "codex",
            "codex",
            "0.151.0",
            "https://github.com/openai/codex",
        ),
    };
    let (modes, models, efforts) = match program {
        AgentProgram::ClaudeCode => (
            TurnMode::ALL.to_vec(),
            CLAUDE_CODE_MODELS
                .iter()
                .map(|(id, label, note)| model(id, label, *note))
                .collect(),
            Effort::ALL.to_vec(),
        ),
        AgentProgram::Agy => (
            vec![TurnMode::Agent],
            AGY_MODELS
                .iter()
                .map(|(id, label)| model(id, label, None))
                .collect(),
            vec![],
        ),
        AgentProgram::Codex => (vec![TurnMode::Agent], vec![], vec![]),
    };
    ProgramStatus {
        program,
        plugin_id: Some(plugin_id.into()),
        name: program.name().into(),
        command: Some(command.into()),
        state: ProgramState::Unchecked,
        path: None,
        version: None,
        minimum: Some(minimum.into()),
        installable: true,
        install_url: Some(install_url.into()),
        message: None,
        checked_at: None,
        hold: None,
        modes,
        models,
        efforts,
        sign_in_variables: vec![],
        sign_in_folder: None,
    }
}

/// `entry` held for `reason` since 2026-11-28T14:00:00Z until `until`, not
/// probing, as the daemon's `with_hold` sends it
/// (`crates/features/programs/service/src/lib.rs`): a sign-in reason
/// (`HoldReason::is_sign_in`) turns `ok` and `unknown_version` into
/// `signed_out`, its `message` the hold's sentence ([`hold_sentence`]).
pub fn held(
    mut entry: ProgramStatus,
    reason: HoldReason,
    until: Option<DateTime<Utc>>,
) -> ProgramStatus {
    entry.hold = Some(ProgramHold {
        reason,
        since: held_since(),
        until,
        probing: false,
    });
    let runs = matches!(entry.state, ProgramState::Ok | ProgramState::UnknownVersion);
    if reason.is_sign_in() && runs {
        entry.state = ProgramState::SignedOut;
        entry.message = Some(hold_sentence(entry.program, reason));
    }
    entry
}

/// `entry`'s hold probing, as `with_hold` sends a probing hold: a
/// `signed_out` entry goes back to `ok`, with no `message`.
pub fn probing(mut entry: ProgramStatus) -> ProgramStatus {
    let hold = entry
        .hold
        .as_mut()
        .unwrap_or_else(|| panic!("only a held entry can be probing"));
    hold.probing = true;
    if entry.state == ProgramState::SignedOut {
        entry.state = ProgramState::Ok;
        entry.message = None;
    }
    entry
}

/// The sentence of a hold of a sign-in's reason that the sign-in service did
/// not set, as the daemon's `hold_sentence` writes it
/// (`crates/features/limits/service/src/program_hold.rs`), for the six
/// sign-in reasons.
fn hold_sentence(program: AgentProgram, reason: HoldReason) -> String {
    let name = program.name();
    match reason {
        HoldReason::Refused => format!(
            "{name} refused its sign-in, so its agents wait. Sign it in again on this runtime, then press Try again in Settings, Agent defaults."
        ),
        HoldReason::AccountOnHold => format!(
            "the agents' {name} account is on hold, so its agents wait. When it is restored, press Try again on its row in Sign-ins."
        ),
        HoldReason::Organization => format!(
            "the agents' {name} sign-in is not allowed by its organization, so its agents wait. Assign another, then press Try again on its row in Sign-ins."
        ),
        HoldReason::SignedOut => format!(
            "{name} is signed out, so its agents wait. Sign in (Sign-ins shows how), then Check now."
        ),
        HoldReason::OtherSignIn => format!(
            "{name} runs with another sign-in than the one assigned to its agents, so they wait. Sign-ins says which; fix it, then Check now."
        ),
        HoldReason::Gone => format!(
            "the sign-in assigned to {name} cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there."
        ),
        HoldReason::Limit | HoldReason::Failing | HoldReason::Unrecognised => {
            panic!("{} is not a sign-in's reason", reason.word())
        }
    }
}

/// These entries, git `ok` at `/path/to/git`, version 2.47.1; built on
/// [`programs_status`]`(EngineState::Unknown)`.
pub fn status_of(entries: Vec<ProgramStatus>) -> ProgramsStatus {
    let mut status = programs_status(EngineState::Unknown);
    status.programs = entries;
    status.git.path = Some("/path/to/git".into());
    status.git.version = Some("2.47.1".into());
    status
}

/// git missing as the daemon sends it (`ProgramService::check_git`): no
/// path, no version, [`GIT_MISSING`]; no check time.
pub fn git_missing() -> GitStatus {
    GitStatus {
        state: GitState::Missing,
        path: None,
        version: None,
        message: Some(GIT_MISSING.into()),
        checked_at: None,
    }
}

/// The design's `GET /v1/limits` example (`tests/limits_vm.rs`' `EXAMPLE`,
/// copied), with one plan window of `program` named `window` resetting at
/// `resets_at` (RFC 3339), and no hold.
pub fn limits_with_window(
    program: AgentProgram,
    window: &str,
    resets_at: Option<&str>,
) -> LimitsStatus {
    serde_json::from_value(serde_json::json!({
        "at": "2026-11-28T15:04:05Z",
        "machine": {
            "cpu_percent": 91.3,
            "memory": {"available_bytes": 6549825126_u64, "total_bytes": 17179869184_u64},
            "disks": [
                {"repo_id": null, "available_bytes": 128849018880_u64,
                 "total_bytes": 494384795648_u64},
                {"repo_id": "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35",
                 "available_bytes": 85899345920_u64, "total_bytes": 1000204886016_u64}
            ]
        },
        "usage": {
            "day": {"from": "2026-11-28T05:00:00Z", "to": "2026-11-29T05:00:00Z",
                    "counted_tokens": 3200000, "input_tokens": 41000,
                    "output_tokens": 310000, "cache_creation_tokens": 2849000,
                    "cache_read_tokens": 61200000, "cost_usd": 41.2, "runs": 57},
            "week": {"from": "2026-11-23T05:00:00Z", "to": "2026-11-30T05:00:00Z",
                     "counted_tokens": 18900000, "input_tokens": 230000,
                     "output_tokens": 1870000, "cache_creation_tokens": 16800000,
                     "cache_read_tokens": 402000000_u64, "cost_usd": 212.0, "runs": 301}
        },
        "plan": [
            {"program": program, "window": window, "status": "allowed_warning",
             "utilization": 0.82, "resets_at": resets_at, "seen_at": "2026-11-28T14:52:00Z"}
        ],
        "holds": []
    }))
    .unwrap_or_else(|e| panic!("a limits status: {e}"))
}
