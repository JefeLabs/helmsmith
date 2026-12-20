//! The commands the Intents pane and Settings → Agent defaults send: an
//! intent made, changed, answered, reviewed, sent or resolved, its program,
//! and the agent defaults.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::{IntentId, ItemId, QuestionId};
use helmsmith_protocol::intent::{
    AgentDefaults, AnswerInput, CreateIntentRequest, Intent, Patch, ReviewAction,
};
use std::rc::Rc;

use super::{CommandSource, DaemonLink, LinkError};
use crate::shell_state::ConnectionState;
use crate::views::settings::WriteDefaults;

/// The daemon's answer to an intent command: the intent as it now is.
pub type IntentAnswer = LocalBoxFuture<'static, Result<Intent, LinkError>>;

/// The commands the Intents pane and Settings → Agent defaults send to the
/// daemon. [`DaemonLink`] is the production implementation; headless tests
/// inject a fake through `ShellOptions::intent_commands`.
///
/// The model learns of each answer through `Action::IntentUpserted` (or
/// `Action::AgentDefaultsLoaded`), which the link sends itself; a fake leaves
/// that to the test. The futures are `'static` and need not be `Send`, as for
/// [`AgentCommands`](super::AgentCommands).
pub trait IntentCommands {
    fn create_intent(&self, req: CreateIntentRequest) -> IntentAnswer;
    fn update_intent(&self, id: IntentId, patch: Patch) -> IntentAnswer;
    fn answer_question(
        &self,
        id: IntentId,
        question: QuestionId,
        answer: AnswerInput,
    ) -> IntentAnswer;
    fn retry_polish(&self, id: IntentId) -> IntentAnswer;
    /// Accepts, edits (which also accepts) or drops one item.
    fn review_item(&self, id: IntentId, item: ItemId, action: ReviewAction) -> IntentAnswer;
    fn send_intent(&self, id: IntentId) -> IntentAnswer;
    fn resolve_intent(&self, id: IntentId) -> IntentAnswer;
    fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> LocalBoxFuture<'static, Result<AgentDefaults, LinkError>>;
    /// `PUT /v1/intents/{id}/program` (`None`: the runtime's default). The
    /// answer is sent as `Action::IntentUpserted`, as `update_intent`'s is.
    fn set_intent_program(&self, id: IntentId, program: Option<AgentProgram>) -> IntentAnswer;
}

/// The shell's access to [`IntentCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait IntentCommandsOf: CommandSource {
    /// The intents' commands: the ones the shell was given, else the link's; None
    /// while there is neither.
    fn intent_commands(&self) -> Option<&dyn IntentCommands> {
        match self.given().get::<Rc<dyn IntentCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn IntentCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> IntentCommandsOf for T {}

/// What Settings' defaults coordinator sends the runtime's agent defaults
/// with: the intents' `set_agent_defaults`, over the connection it is given.
pub fn agent_defaults_writer() -> WriteDefaults {
    Rc::new(|connection: &ConnectionState, defaults| {
        connection
            .intent_commands()
            .map(|commands| commands.set_agent_defaults(defaults))
    })
}

impl IntentCommands for DaemonLink {
    fn create_intent(&self, req: CreateIntentRequest) -> IntentAnswer {
        DaemonLink::create_intent(self, req).boxed_local()
    }

    fn update_intent(&self, id: IntentId, patch: Patch) -> IntentAnswer {
        DaemonLink::update_intent(self, id, patch).boxed_local()
    }

    fn answer_question(
        &self,
        id: IntentId,
        question: QuestionId,
        answer: AnswerInput,
    ) -> IntentAnswer {
        DaemonLink::answer_question(self, id, question, answer).boxed_local()
    }

    fn retry_polish(&self, id: IntentId) -> IntentAnswer {
        DaemonLink::retry_polish(self, id).boxed_local()
    }

    fn review_item(&self, id: IntentId, item: ItemId, action: ReviewAction) -> IntentAnswer {
        DaemonLink::review_item(self, id, item, action).boxed_local()
    }

    fn send_intent(&self, id: IntentId) -> IntentAnswer {
        DaemonLink::send_intent(self, id).boxed_local()
    }

    fn resolve_intent(&self, id: IntentId) -> IntentAnswer {
        DaemonLink::resolve_intent(self, id).boxed_local()
    }

    fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> LocalBoxFuture<'static, Result<AgentDefaults, LinkError>> {
        DaemonLink::set_agent_defaults(self, defaults).boxed_local()
    }

    fn set_intent_program(&self, id: IntentId, program: Option<AgentProgram>) -> IntentAnswer {
        self.intent_command(move |c| async move { c.set_intent_program(id, program).await })
            .boxed_local()
    }
}
