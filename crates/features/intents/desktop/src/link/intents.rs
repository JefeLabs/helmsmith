//! The commands the Intents pane and Settings → Agent defaults send: an
//! intent made, changed, answered, reviewed, sent or resolved, its program,
//! and the agent defaults. And what the link reads of the queue's groups
//! (`GET /v1/queue-groups`), at each connect and after each
//! `queue_groups_updated`, as it reads the skill packs: a daemon older than
//! them answers 404 (`QueueGroupsOlder`). No log line here holds a group's
//! sentence.

use std::future::Future;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_client::{Client, ClientError};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::{IntentId, ItemId, QuestionId};
use helmsmith_protocol::intent::{
    AgentDefaults, AnswerInput, CreateIntentRequest, Intent, Patch, ReviewAction,
};
use std::rc::Rc;

use super::{logged_client_error, CommandSource, DaemonLink, LinkError, OverviewReads, Runner};
use crate::model::Action;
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
/// every feature's commands.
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
        IntentLinkCommands::create_intent(self, req).boxed_local()
    }

    fn update_intent(&self, id: IntentId, patch: Patch) -> IntentAnswer {
        IntentLinkCommands::update_intent(self, id, patch).boxed_local()
    }

    fn answer_question(
        &self,
        id: IntentId,
        question: QuestionId,
        answer: AnswerInput,
    ) -> IntentAnswer {
        IntentLinkCommands::answer_question(self, id, question, answer).boxed_local()
    }

    fn retry_polish(&self, id: IntentId) -> IntentAnswer {
        IntentLinkCommands::retry_polish(self, id).boxed_local()
    }

    fn review_item(&self, id: IntentId, item: ItemId, action: ReviewAction) -> IntentAnswer {
        IntentLinkCommands::review_item(self, id, item, action).boxed_local()
    }

    fn send_intent(&self, id: IntentId) -> IntentAnswer {
        IntentLinkCommands::send_intent(self, id).boxed_local()
    }

    fn resolve_intent(&self, id: IntentId) -> IntentAnswer {
        IntentLinkCommands::resolve_intent(self, id).boxed_local()
    }

    fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> LocalBoxFuture<'static, Result<AgentDefaults, LinkError>> {
        IntentLinkCommands::set_agent_defaults(self, defaults).boxed_local()
    }

    fn set_intent_program(&self, id: IntentId, program: Option<AgentProgram>) -> IntentAnswer {
        intent_command(self.runner(), move |c| async move {
            c.set_intent_program(id, program).await
        })
        .boxed_local()
    }
}

/// The intents' commands on a real link, as `Send` futures that hold no borrow of it: what
/// the trait impls above box, and what tests call on a link.
pub trait IntentLinkCommands {
    fn create_intent(
        &self,
        req: CreateIntentRequest,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static;

    fn update_intent(
        &self,
        id: IntentId,
        patch: Patch,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static;

    fn answer_question(
        &self,
        id: IntentId,
        question: QuestionId,
        answer: AnswerInput,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static;

    fn retry_polish(
        &self,
        id: IntentId,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static;

    /// Accepts, edits (which also accepts) or drops one item.
    fn review_item(
        &self,
        id: IntentId,
        item: ItemId,
        action: ReviewAction,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static;

    fn send_intent(
        &self,
        id: IntentId,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static;

    fn resolve_intent(
        &self,
        id: IntentId,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static;

    /// Stores the defaults and tells the UI with `Action::AgentDefaultsLoaded`
    /// (settings have no event), sent from the link's runtime like
    /// [`AgentLinkCommands::add_repo`](helmsmith_agents_desktop::link::AgentLinkCommands::add_repo)'s.
    fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> impl Future<Output = Result<AgentDefaults, LinkError>> + Send + 'static;
}

impl IntentLinkCommands for DaemonLink {
    fn create_intent(
        &self,
        req: CreateIntentRequest,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        intent_command(
            self.runner(),
            move |c| async move { c.create_intent(req).await },
        )
    }

    fn update_intent(
        &self,
        id: IntentId,
        patch: Patch,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        intent_command(self.runner(), move |c| async move {
            c.update_intent(id, patch).await
        })
    }

    fn answer_question(
        &self,
        id: IntentId,
        question: QuestionId,
        answer: AnswerInput,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        intent_command(self.runner(), move |c| async move {
            c.answer_question(id, question, answer).await
        })
    }

    fn retry_polish(
        &self,
        id: IntentId,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        intent_command(
            self.runner(),
            move |c| async move { c.retry_polish(id).await },
        )
    }

    fn review_item(
        &self,
        id: IntentId,
        item: ItemId,
        action: ReviewAction,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        intent_command(self.runner(), move |c| async move {
            match action {
                ReviewAction::Accept => c.accept_item(id, item).await,
                ReviewAction::Edit(text) => c.edit_item(id, item, &text).await,
                ReviewAction::Drop => c.drop_item(id, item).await,
            }
        })
    }

    fn send_intent(
        &self,
        id: IntentId,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        intent_command(
            self.runner(),
            move |c| async move { c.send_intent(id).await },
        )
    }

    fn resolve_intent(
        &self,
        id: IntentId,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        intent_command(
            self.runner(),
            move |c| async move { c.resolve_intent(id).await },
        )
    }

    fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> impl Future<Output = Result<AgentDefaults, LinkError>> + Send + 'static {
        self.runner().run(move |c, tx| async move {
            let stored = c.set_agent_defaults(defaults).await?;
            let _ = tx.send(Action::AgentDefaultsLoaded(stored.clone())).await;
            Ok(stored)
        })
    }
}

/// Runs one intent command and hands its answer to the UI as
/// `Action::IntentUpserted` too, from the link's runtime, so the model has it
/// even when the caller drops the future (the event of the same change may
/// come before or after it; the model keeps the later copy). Feedback's idea
/// intents' commands run through it too.
pub fn intent_command<F, Fut>(
    runner: Runner,
    command: F,
) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static
where
    F: FnOnce(Client) -> Fut + Send + 'static,
    Fut: Future<Output = Result<Intent, ClientError>> + Send + 'static,
{
    runner.run_then(command, |intent| {
        Some(Action::IntentUpserted(intent.clone()))
    })
}

/// Whether `e` is a daemon's 404: one older than the queue's groups.
fn is_older(e: &ClientError) -> bool {
    matches!(e, ClientError::Api { status: 404, .. })
}

/// The queue's groups read at connect, given up on after `limit`.
async fn queue_groups_at_connect(limit: std::time::Duration, client: Client) -> Action {
    let failure = match tokio::time::timeout(limit, client.queue_groups()).await {
        Ok(Ok(groups)) => return Action::QueueGroupsLoaded(groups),
        Ok(Err(e)) if is_older(&e) => return Action::QueueGroupsOlder,
        Ok(Err(e)) => logged_client_error(&e),
        Err(_) => format!("no answer in {limit:?}"),
    };
    tracing::warn!("cannot read the queue's groups at connect, connecting without them: {failure}");
    Action::QueueGroupsUnknown
}

/// The queue's groups read again; nothing sent when the read fails.
async fn queue_groups_reread(client: Client) -> Option<Action> {
    match client.queue_groups().await {
        Ok(groups) => Some(Action::QueueGroupsLoaded(groups)),
        Err(e) if is_older(&e) => Some(Action::QueueGroupsOlder),
        Err(e) => {
            tracing::debug!(
                "cannot read the queue's groups again: {}",
                logged_client_error(&e)
            );
            None
        }
    }
}

/// The queue's groups' reads at connect and after each `queue_groups_updated`.
pub fn queue_groups_connect_reads() -> OverviewReads {
    OverviewReads::new(
        |limit, client| queue_groups_at_connect(limit, client).boxed(),
        |client| queue_groups_reread(client).boxed(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::test_support::{
        connected_link as link_and_actions, stand_in, Answer, NO_ROUTE,
    };
    use crate::model::Action;

    /// An intent's program is put on the intent's own route, and the
    /// daemon's answer reaches the model as `IntentUpserted`.
    #[tokio::test]
    async fn an_intents_program_is_put_on_its_route_and_its_answer_sent() {
        const ID: &str = "4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13";
        const INTENT: &str = r#"{"id": "4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13",
            "repo_id": "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35", "slug": "t", "state": "draft",
            "phase": {"kind": "questions"}, "seed": {"source": "text", "text": "s"},
            "content": {"title": "T", "kind": "task", "current_behavior": "", "questions": [],
                "preconditions": [], "criteria": [], "stories": [], "depends_on": []},
            "agent_id": null, "created_at": "2026-11-24T09:00:00Z",
            "updated_at": "2026-11-24T09:00:00Z", "queued_at": null, "sent_at": null,
            "resolved_at": null, "last_start_error": null, "program": "agy"}"#;
        let (client, _closed, server) = stand_in(|method, path| match (method, path) {
            ("PUT", "/v1/intents/4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13/program") => {
                Answer::Now(200, INTENT)
            }
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;
        let (link, mut rx) = link_and_actions(client);
        let id: IntentId = ID.parse().unwrap();
        let intent = link
            .set_intent_program(id, Some(AgentProgram::Agy))
            .await
            .expect("the daemon's answer");
        server.abort();

        assert_eq!((intent.id, intent.program), (id, Some(AgentProgram::Agy)));
        assert_eq!(rx.try_recv().ok(), Some(Action::IntentUpserted(intent)));
    }

    /// A daemon with no `GET /v1/queue-groups` answers 404: the reads say it is older,
    /// and the model then keeps no groups. The app refuses a daemon of another
    /// `PROTOCOL`, so this is the skill packs' pattern, kept, and decides nothing today.
    #[tokio::test]
    async fn an_older_daemon_s_404_is_queue_groups_older() {
        let (client, _closed, server) = stand_in(|_, _| Answer::Now(404, NO_ROUTE)).await;
        let at_connect =
            queue_groups_at_connect(std::time::Duration::from_secs(5), client.clone()).await;
        let again = queue_groups_reread(client).await;
        server.abort();
        assert_eq!(at_connect, Action::QueueGroupsOlder);
        assert_eq!(again, Some(Action::QueueGroupsOlder));
        let mut model = crate::model::ShellModel::new();
        model.apply(at_connect);
        assert_eq!(
            model.queue_groups(),
            Some(&helmsmith_protocol::queue::QueueGroups::default())
        );
    }
}
