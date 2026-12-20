//! The commands the Feedback tool, Settings → Source repositories and an
//! idea intent's detail send: the feedback settings, the targets, a
//! submission and its retry, and an idea's pull request and implementation
//! intent.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_client::FeedbackFile;
use helmsmith_protocol::feedback::{
    FeedbackOutcome, FeedbackRequest, FeedbackSettings, FeedbackTargets, SubmissionId,
};
use helmsmith_protocol::ids::IntentId;
use std::rc::Rc;

use super::{CommandSource, DaemonLink, IntentAnswer, LinkError};

/// The commands the Feedback tool, Settings → Source repositories and an idea
/// intent's detail send to the daemon. [`DaemonLink`] is the production
/// implementation; headless tests inject a fake through
/// `ShellOptions::feedback_commands`. As for
/// [`IntentCommands`](super::IntentCommands), the link tells the model of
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
        DaemonLink::set_feedback_settings(self, settings).boxed_local()
    }

    fn feedback_targets(&self) -> LocalBoxFuture<'static, Result<FeedbackTargets, LinkError>> {
        DaemonLink::feedback_targets(self).boxed_local()
    }

    fn submit_feedback(
        &self,
        request: FeedbackRequest,
        files: Vec<FeedbackFile>,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>> {
        DaemonLink::submit_feedback(self, request, files).boxed_local()
    }

    fn retry_feedback(
        &self,
        id: SubmissionId,
    ) -> LocalBoxFuture<'static, Result<FeedbackOutcome, LinkError>> {
        DaemonLink::retry_feedback(self, id).boxed_local()
    }

    fn open_pull_request(&self, id: IntentId, public_acknowledged: bool) -> IntentAnswer {
        DaemonLink::open_pull_request(self, id, public_acknowledged).boxed_local()
    }

    fn create_implementation_intent(
        &self,
        id: IntentId,
        public_acknowledged: bool,
    ) -> IntentAnswer {
        DaemonLink::create_implementation_intent(self, id, public_acknowledged).boxed_local()
    }
}
