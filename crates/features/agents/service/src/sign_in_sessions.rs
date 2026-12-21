use async_trait::async_trait;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::AgentId;

use super::{AgentService, QuietProgram, ServiceError};
use helmsmith_sign_ins_service::{AgentSessions, AgentsBusy, QuietAgents};

/// What the agent service gives the sign-in service for a change of a
/// program's sign-in folder: its quiet window.
pub struct AgentServiceSessions(pub AgentService);

/// The agent service's window, held until it is dropped.
struct Window(QuietProgram);

impl QuietAgents for Window {
    fn agents(&self) -> &[AgentId] {
        self.0.agents()
    }
}

#[async_trait]
impl AgentSessions for AgentServiceSessions {
    async fn quiet(&self, program: AgentProgram) -> Result<Box<dyn QuietAgents>, AgentsBusy> {
        match self.0.quiet_program(program).await {
            Ok(window) => Ok(Box::new(Window(window))),
            Err(ServiceError::Store(e)) => Err(AgentsBusy::Unreadable(e)),
            Err(_) => Err(AgentsBusy::InFlight),
        }
    }
}
