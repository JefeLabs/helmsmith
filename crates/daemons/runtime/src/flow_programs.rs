//! The agent programs on this runtime, as the flows' service reads them.

use helmsmith_flow_spec::run_table::{Program, Programs};
use helmsmith_programs_service::ProgramService;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::program::ProgramState;

use crate::flows::ProgramsHere;

/// The programs the program service finds here: each one that is not
/// missing, turned off or unsupported. Codex is none of flow-spec's
/// programs. Without a program service there are none.
pub struct ServicePrograms(pub Option<ProgramService>);

#[async_trait::async_trait]
impl ProgramsHere for ServicePrograms {
    async fn programs(&self) -> Programs {
        let Some(service) = &self.0 else {
            return Programs::default();
        };
        let status = service.status().await;
        let on_this_runtime = status
            .programs
            .iter()
            .filter(|p| {
                !matches!(
                    p.state,
                    ProgramState::Missing | ProgramState::TurnedOff | ProgramState::Unsupported
                )
            })
            .filter_map(|p| match p.program {
                AgentProgram::ClaudeCode => Some(Program::ClaudeCode),
                AgentProgram::Agy => Some(Program::Agy),
                AgentProgram::Codex => None,
            })
            .collect();
        Programs { on_this_runtime }
    }
}
