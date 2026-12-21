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

    /// The ids of the models the program status lists for `program`, as the
    /// program service keeps it: no program is run.
    async fn models(&self, program: Program) -> Option<Vec<String>> {
        let service = self.0.as_ref()?;
        let wanted = match program {
            Program::ClaudeCode => AgentProgram::ClaudeCode,
            Program::Agy => AgentProgram::Agy,
        };
        let status = service.status().await;
        let listed = status.programs.into_iter().find(|p| p.program == wanted);
        Some(listed.map_or_else(Vec::new, |p| p.models.into_iter().map(|m| m.id).collect()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::events::EventBus;
    use crate::plugins::{embedded_plugins, ManagerConfig, PluginManager};
    use crate::store::Store;
    use helmsmith_plugin_host::{CommandFinder, StaticSecrets};

    /// The ids of `program`'s models in the status `service` keeps.
    async fn listed(service: &ProgramService, program: AgentProgram) -> Vec<String> {
        service
            .status()
            .await
            .programs
            .into_iter()
            .find(|p| p.program == program)
            .map(|p| p.models.into_iter().map(|m| m.id).collect())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn the_models_are_the_status_s_model_ids() {
        // The programs' files are looked for in an empty folder: none is found, and none
        // runs.
        let tmp = tempfile::TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let manager = PluginManager::start(
            Store::open_in_memory()
                .await
                .unwrap_or_else(|e| panic!("no store: {e}")),
            EventBus::new(16),
            Arc::new(StaticSecrets(Default::default())),
            embedded_plugins(),
            ManagerConfig {
                commands: CommandFinder::new(vec![tmp.path().into()]),
                ..ManagerConfig::default()
            },
        )
        .await
        .unwrap_or_else(|e| panic!("no plugins: {e}"));
        let service = ProgramService::new(manager);
        let claude = listed(&service, AgentProgram::ClaudeCode).await;
        assert!(!claude.is_empty(), "Claude Code lists its models");
        let here = ServicePrograms(Some(service.clone()));
        assert_eq!(here.models(Program::ClaudeCode).await, Some(claude));
        let agy = listed(&service, AgentProgram::Agy).await;
        assert_eq!(here.models(Program::Agy).await, Some(agy));
        assert_eq!(
            ServicePrograms(None).models(Program::ClaudeCode).await,
            None
        );
    }
}
