//! The daemon's programs status for the tests of the app's isolation
//! screens and of the chat's modes, models and thinking levels, and
//! [`FakePrograms`], which stands in
//! for the link's program commands: it records each call and answers it with
//! the next queued answer, else never. As a fake, it leaves the status's
//! `Action::ProgramsLoaded` to the test. Every value is made up.

use std::cell::RefCell;
use std::collections::VecDeque;

use futures::FutureExt as _;
use smithagents_app::link::{LinkError, ProgramAnswer, ProgramCommands};
use smithagents_core::agent::{AgentProgram, Effort, TurnMode};
use smithagents_core::program::{EngineState, ModelOption, ProgramStatus, ProgramsStatus};

/// One call of the program commands, as the fake records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramCall {
    Check,
    Build,
}

/// The program commands' stand-in.
#[derive(Default)]
pub struct FakePrograms {
    pub calls: RefCell<Vec<ProgramCall>>,
    answers: RefCell<VecDeque<Result<ProgramsStatus, LinkError>>>,
}

impl FakePrograms {
    /// The answer of the next call that has none yet.
    pub fn queue(&self, answer: Result<ProgramsStatus, LinkError>) {
        self.answers.borrow_mut().push_back(answer);
    }

    /// Records `call`, then answers with the next queued answer, or never.
    fn reply(&self, call: ProgramCall) -> ProgramAnswer {
        self.calls.borrow_mut().push(call);
        match self.answers.borrow_mut().pop_front() {
            Some(answer) => async move { answer }.boxed_local(),
            None => std::future::pending().boxed_local(),
        }
    }
}

impl ProgramCommands for FakePrograms {
    fn check_programs(&self) -> ProgramAnswer {
        self.reply(ProgramCall::Check)
    }

    fn build_container_image(&self) -> ProgramAnswer {
        self.reply(ProgramCall::Build)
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
