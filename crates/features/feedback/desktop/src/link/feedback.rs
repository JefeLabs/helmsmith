//! The commands the Feedback tool, Settings → Source repositories and an
//! idea intent's detail send: the feedback settings, the targets, a
//! submission and its retry, and an idea's pull request and implementation
//! intent.

use std::future::Future;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_client::{Client, ClientError, FeedbackFile};
use helmsmith_protocol::feedback::{
    FeedbackOutcome, FeedbackRequest, FeedbackSettings, FeedbackTargets, SubmissionId,
};
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::intent::Intent;
use std::rc::Rc;

use super::intents::intent_command;
use super::{CommandSource, DaemonLink, IntentAnswer, LinkError, Runner};
use crate::model::Action;

/// The commands the Feedback tool, Settings → Source repositories and an idea
/// intent's detail send to the daemon. [`DaemonLink`] is the production
/// implementation; headless tests inject a fake through
/// `ShellOptions::feedback_commands`. As for
/// [`IntentCommands`](super::intents::IntentCommands), the link tells the model of
/// each answer itself: the settings, the intent an outcome carries
/// (`Action::IntentUpserted`, before the outcome is answered), and the
/// intent an idea action answers with.
pub trait FeedbackCommands {
    fn set_feedback_settings(
        &self,
        settings: FeedbackSettings,
    ) -> LocalBoxFuture<'static, Result<FeedbackSettings, LinkError>>;
    fn feedback_targets(&self) -> LocalBoxFuture<'static, Result<FeedbackTargets, LinkError>>;
    /// Sends `request` and uploads `files` (each local file as its part).
    fn submit_feedback(
        &self,
        request: FeedbackRequest,
        files: Vec<FeedbackFile>,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>>;
    fn retry_feedback(
        &self,
        id: SubmissionId,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>>;
    /// Pushes the idea intent's work as its idea branch and opens a draft
    /// pull request; `public_acknowledged` once the user confirmed that a
    /// public repository shows the screenshots to anyone. The link upserts
    /// the answer.
    fn open_pull_request(&self, id: IntentId, public_acknowledged: bool) -> IntentAnswer;
    /// Creates the idea intent's implementation intent (once);
    /// `public_acknowledged` once the user confirmed that its agent's pull
    /// request may show the idea's files to anyone. The link upserts the
    /// answer.
    fn create_implementation_intent(&self, id: IntentId, public_acknowledged: bool)
        -> IntentAnswer;
}

/// The shell's access to [`FeedbackCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait FeedbackCommandsOf: CommandSource {
    /// The feedback's commands: the ones the shell was given, else the link's;
    /// `None` while there is neither.
    fn feedback_commands(&self) -> Option<&dyn FeedbackCommands> {
        match self.given().get::<Rc<dyn FeedbackCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn FeedbackCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> FeedbackCommandsOf for T {}

impl FeedbackCommands for DaemonLink {
    fn set_feedback_settings(
        &self,
        settings: FeedbackSettings,
    ) -> LocalBoxFuture<'static, Result<FeedbackSettings, LinkError>> {
        FeedbackLinkCommands::set_feedback_settings(self, settings).boxed_local()
    }

    fn feedback_targets(&self) -> LocalBoxFuture<'static, Result<FeedbackTargets, LinkError>> {
        FeedbackLinkCommands::feedback_targets(self).boxed_local()
    }

    fn submit_feedback(
        &self,
        request: FeedbackRequest,
        files: Vec<FeedbackFile>,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>> {
        FeedbackLinkCommands::submit_feedback(self, request, files).boxed_local()
    }

    fn retry_feedback(
        &self,
        id: SubmissionId,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>> {
        FeedbackLinkCommands::retry_feedback(self, id).boxed_local()
    }

    fn open_pull_request(&self, id: IntentId, public_acknowledged: bool) -> IntentAnswer {
        FeedbackLinkCommands::open_pull_request(self, id, public_acknowledged).boxed_local()
    }

    fn create_implementation_intent(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> IntentAnswer {
        FeedbackLinkCommands::create_implementation_intent(self, id, public_acknowledged)
            .boxed_local()
    }
}

/// Feedback's commands on a real link, as `Send` futures that hold no borrow of it: what
/// the trait impls above box, and what tests call on a link.
pub trait FeedbackLinkCommands {
    /// Stores the feedback settings and tells the UI with
    /// `Action::FeedbackSettingsLoaded`, like [`IntentLinkCommands::set_agent_defaults`](super::intents::IntentLinkCommands::set_agent_defaults).
    fn set_feedback_settings(
        &self,
        settings: FeedbackSettings,
    ) -> impl Future<Output = Result<FeedbackSettings, LinkError>> + Send + 'static;

    /// The repositories Submit can choose from and the commands' readiness.
    fn feedback_targets(
        &self,
    ) -> impl Future<Output = Result<FeedbackTargets, LinkError>> + Send + 'static;

    /// Sends a submission; an intent it created reaches the UI as
    /// `Action::IntentUpserted` before the answer does, from the link's
    /// runtime like [`AgentLinkCommands::add_repo`](helmsmith_agents_desktop::link::AgentLinkCommands::add_repo)'s.
    fn submit_feedback(
        &self,
        request: FeedbackRequest,
        files: Vec<FeedbackFile>,
    ) -> impl Future<Output = Result<FeedbackOutcome, LinkError>> + Send + 'static;

    /// Runs the steps of a recorded submission that did not succeed; answered
    /// as [`FeedbackLinkCommands::submit_feedback`] is.
    fn retry_feedback(
        &self,
        id: SubmissionId,
    ) -> impl Future<Output = Result<FeedbackOutcome, LinkError>> + Send + 'static;

    /// An idea intent's "Open pull request" (`public_acknowledged`: the user
    /// confirmed that a public repository shows the screenshots to anyone);
    /// the answer reaches the UI as `Action::IntentUpserted` too, as for
    /// every intent command.
    fn open_pull_request(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static;

    /// An idea intent's "Create implementation intent" (`public_acknowledged`
    /// as for [`FeedbackLinkCommands::open_pull_request`]); the new intent reaches the UI as
    /// `Action::IntentUpserted` too.
    fn create_implementation_intent(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static;
}

impl FeedbackLinkCommands for DaemonLink {
    fn set_feedback_settings(
        &self,
        settings: FeedbackSettings,
    ) -> impl Future<Output = Result<FeedbackSettings, LinkError>> + Send + 'static {
        self.runner().run(move |c, tx| async move {
            let stored = c.set_feedback_settings(&settings).await?;
            let _ = tx
                .send(Action::FeedbackSettingsLoaded(stored.clone()))
                .await;
            Ok(stored)
        })
    }

    fn feedback_targets(
        &self,
    ) -> impl Future<Output = Result<FeedbackTargets, LinkError>> + Send + 'static {
        self.runner()
            .run(move |c, _| async move { Ok(c.feedback_targets().await?) })
    }

    fn submit_feedback(
        &self,
        request: FeedbackRequest,
        files: Vec<FeedbackFile>,
    ) -> impl Future<Output = Result<FeedbackOutcome, LinkError>> + Send + 'static {
        feedback_command(self.runner(), move |c| async move {
            c.submit_feedback(&request, &files).await
        })
    }

    fn retry_feedback(
        &self,
        id: SubmissionId,
    ) -> impl Future<Output = Result<FeedbackOutcome, LinkError>> + Send + 'static {
        feedback_command(
            self.runner(),
            move |c| async move { c.retry_feedback(id).await },
        )
    }

    fn open_pull_request(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        intent_command(self.runner(), move |c| async move {
            c.open_pull_request(id, public_acknowledged).await
        })
    }

    fn create_implementation_intent(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> impl Future<Output = Result<Intent, LinkError>> + Send + 'static {
        intent_command(self.runner(), move |c| async move {
            c.create_implementation_intent(id, public_acknowledged)
                .await
        })
    }
}

/// Runs one submission or retry; an intent in its outcome reaches the UI as
/// `Action::IntentUpserted` first.
fn feedback_command<F, Fut>(
    runner: Runner,
    command: F,
) -> impl Future<Output = Result<FeedbackOutcome, LinkError>> + Send + 'static
where
    F: FnOnce(Client) -> Fut + Send + 'static,
    Fut: Future<Output = Result<FeedbackOutcome, ClientError>> + Send + 'static,
{
    runner.run_then(command, |outcome| {
        outcome.intent.clone().map(Action::IntentUpserted)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::test_support::{
        connected_link as link_and_actions, stand_in, Answer, NO_ROUTE,
    };

    /// An idea intent's "Open pull request" and "Create implementation
    /// intent": the daemon's answer, the intent, reaches the model as
    /// `IntentUpserted` too, as every intent command's does.
    #[tokio::test]
    async fn an_idea_s_intent_commands_send_their_answer_as_an_upsert() {
        const ID: &str = "4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13";
        const INTENT: &str = r#"{"id": "4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13",
            "repo_id": "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35", "slug": "t", "state": "draft",
            "phase": {"kind": "questions"}, "seed": {"source": "text", "text": "s"},
            "content": {"title": "T", "kind": "task", "current_behavior": "", "questions": [],
                "preconditions": [], "criteria": [], "stories": [], "depends_on": []},
            "agent_id": null, "created_at": "2026-11-24T09:00:00Z",
            "updated_at": "2026-11-24T09:00:00Z", "queued_at": null, "sent_at": null,
            "resolved_at": null, "last_start_error": null, "program": null}"#;
        let (client, _closed, server) = stand_in(|method, path| match (method, path) {
            ("POST", "/v1/intents/4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13/pull-request")
            | ("POST", "/v1/intents/4a8d2f60-1b3c-4e57-b9d4-6c0e8a2f7d13/implementation") => {
                Answer::Now(200, INTENT)
            }
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;
        let (link, mut rx) = link_and_actions(client);
        let id: IntentId = ID.parse().unwrap();

        let opened = FeedbackLinkCommands::open_pull_request(&link, id, true)
            .await
            .expect("the daemon's answer to the pull request");
        assert_eq!(rx.try_recv().ok(), Some(Action::IntentUpserted(opened)));
        let made = FeedbackLinkCommands::create_implementation_intent(&link, id, true)
            .await
            .expect("the daemon's answer to the implementation intent");
        assert_eq!(rx.try_recv().ok(), Some(Action::IntentUpserted(made)));
        server.abort();
    }
}
