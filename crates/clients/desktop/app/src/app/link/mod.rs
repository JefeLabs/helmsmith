//! Each feature's commands over the link, beside the link itself
//! (`helmsmith_desktop::link`), named here as before.

pub use helmsmith_desktop::link::*;

pub use helmsmith_agents_desktop::link::{agent_tools, agents, chat};
pub use helmsmith_feedback_desktop::link::feedback;
pub use helmsmith_flows_desktop::link::flows;
pub use helmsmith_intents_desktop::link::intents;
pub use helmsmith_isolation_desktop::link::sandboxes;
pub use helmsmith_monitors_desktop::link::monitors;
pub use helmsmith_operations_desktop::link::operations;
pub use helmsmith_plugins_desktop::link::{tools, vocabulary};
pub use helmsmith_programs_desktop::link::programs;
pub use helmsmith_repositories_desktop::link::hosts;
pub use helmsmith_routines_desktop::link::routines;
pub use helmsmith_secrets_desktop::link::secrets;
pub use helmsmith_sign_ins_desktop::link::sign_ins;
pub use helmsmith_skill_packs_desktop::link::skill_packs;

#[cfg(test)]
mod guards;

pub use agent_tools::{AgentToolCommands, AgentToolCommandsOf};
pub use agents::{AgentCommands, AgentCommandsOf, AgentLinkCommands};
pub use chat::{ChatCommands, ChatCommandsOf, ReplyChunks};
pub use feedback::{FeedbackCommands, FeedbackCommandsOf, FeedbackLinkCommands};
pub use flows::{FlowAnswer, FlowCommands, FlowCommandsOf};
pub use hosts::{HostCommands, HostCommandsOf};
pub use intents::{IntentAnswer, IntentCommands, IntentCommandsOf, IntentLinkCommands};
pub use monitors::{MonitorCommands, MonitorCommandsOf};
pub use operations::{OperationCommands, OperationCommandsOf};
pub use programs::{
    InstallAnswerFuture, InstallPlanAnswer, ProgramAnswer, ProgramCommands, ProgramCommandsOf,
};
pub use routines::{RoutineCommands, RoutineCommandsOf};
pub use sandboxes::{RecordAnswer, RecordsAnswer, SandboxCommands, SandboxCommandsOf};
pub use secrets::{SecretAnswer, SecretCommands, SecretCommandsOf};
pub use sign_ins::{AssignError, AssignStep, SignInAnswer, SignInCommands, SignInCommandsOf};
pub use skill_packs::{SkillPackAnswer, SkillPackCommands, SkillPackCommandsOf};
pub use tools::{ToolCommands, ToolCommandsOf};
pub use vocabulary::{VocabularyCommands, VocabularyCommandsOf, VocabularySaved};
