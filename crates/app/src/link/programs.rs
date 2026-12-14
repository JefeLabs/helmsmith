//! What the link reads of the daemon's programs status (`GET /v1/programs`:
//! each agent program's state, git's and the container engine's, with the
//! agent image's), and the commands Settings sends: a check of the programs
//! and the build of the agent image, which answer with it, and a program's
//! install, asked first (what it would install) and then made, after which
//! the status is read again.
//!
//! The status holds a sentence the engine printed and the daemon's own, for
//! a runtime on another machine that machine's: it is data in the model, and
//! no log line here holds any of it, nor an image's name, nor what an install
//! names. A failure is logged by [`LinkError::logged`] or
//! [`logged_client_error`] alone.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_client::{Client, ClientError};
use smithagents_core::plugin::{InstallAnswer, InstallPlan};
use smithagents_core::program::ProgramsStatus;
use tokio::sync::mpsc;

use super::{logged_client_error, DaemonLink, LinkError};
use crate::model::Action;

/// The answer of a program command. The model learns of the status through
/// `Action::ProgramsLoaded`, which the link sends itself (a fake leaves that
/// to the test).
pub type ProgramAnswer = LocalBoxFuture<'static, Result<ProgramsStatus, LinkError>>;

/// The answer of [`ProgramCommands::install_plan`]: what an install would
/// install now.
pub type InstallPlanAnswer = LocalBoxFuture<'static, Result<InstallPlan, LinkError>>;

/// The answer of [`ProgramCommands::install`]: the plugin's status after the
/// install, and what it installed.
pub type InstallAnswerFuture = LocalBoxFuture<'static, Result<InstallAnswer, LinkError>>;

/// What Settings asks of the daemon's programs. A check's and a build's
/// answer is also sent as `Action::ProgramsLoaded` by the link itself, and an
/// install's is followed by the status read again (a fake leaves both to the
/// test). The futures are `'static` and need not be `Send`, as for
/// [`SignInCommands`](super::SignInCommands).
pub trait ProgramCommands {
    /// `POST /v1/programs/check`: every program, git and the container
    /// engine are checked now.
    fn check_programs(&self) -> ProgramAnswer;
    /// `POST /v1/container-image/build`: the agent image's build starts in
    /// the daemon, and the status answers with the image `building`.
    fn build_container_image(&self) -> ProgramAnswer;
    /// `GET /v1/plugins/{plugin_id}/commands/{command}/install`: what an
    /// install would install now.
    fn install_plan(&self, plugin_id: &str, command: &str) -> InstallPlanAnswer;
    /// `POST` of the same route. Once answered, the link reads `GET
    /// /v1/programs` again and sends `Action::ProgramsLoaded` (a failed read
    /// is logged at debug and sends nothing).
    fn install(&self, plugin_id: &str, command: &str) -> InstallAnswerFuture;
}

/// Each command runs on the link's runtime and sends from there what it
/// sends (a check's or a build's answer, the status an install reads again),
/// so it is not lost when the caller drops the future; an install's plan
/// sends nothing, and neither does a command that failed.
impl ProgramCommands for DaemonLink {
    fn check_programs(&self) -> ProgramAnswer {
        let known = self.cmd.programs_known();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let status = c.check_programs().await?;
                Ok(sent_answer(&tx, &known, status).await)
            })
            .boxed_local()
    }

    fn build_container_image(&self) -> ProgramAnswer {
        let known = self.cmd.programs_known();
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let status = c.build_container_image().await?;
                Ok(sent_answer(&tx, &known, status).await)
            })
            .boxed_local()
    }

    fn install_plan(&self, plugin_id: &str, command: &str) -> InstallPlanAnswer {
        let (plugin_id, command) = (plugin_id.to_owned(), command.to_owned());
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.install_plan(&plugin_id, &command).await?) })
            .boxed_local()
    }

    fn install(&self, plugin_id: &str, command: &str) -> InstallAnswerFuture {
        let (plugin_id, command) = (plugin_id.to_owned(), command.to_owned());
        self.cmd
            .clone()
            .run(move |c, tx| async move {
                let answer = c.install_plugin_command(&plugin_id, &command).await?;
                if let Some(status) = reread_status(c).await {
                    let _ = tx.send(status).await;
                }
                Ok(answer)
            })
            .boxed_local()
    }
}

/// Marks the status known, so the limits ticks stop rereading it, sends it
/// as `Action::ProgramsLoaded` and answers it.
pub(super) async fn sent_answer(
    tx: &mpsc::Sender<Action>,
    known: &AtomicBool,
    status: ProgramsStatus,
) -> ProgramsStatus {
    known.store(true, Ordering::Release);
    let _ = tx.send(Action::ProgramsLoaded(status.clone())).await;
    status
}

/// What the status read at connect sends: `Action::ProgramsLoaded`. The
/// connect does not depend on it: a read that fails or does not answer
/// within `limit` is logged once at debug, by its kind, and is
/// `Action::ProgramsUnknown`, so the UI drops what it kept from an earlier
/// connection, and the link connects without it. A daemon without the route
/// is such a failure.
pub(super) async fn status_at_connect(
    limit: Duration,
    read: impl Future<Output = Result<ProgramsStatus, ClientError>>,
) -> Action {
    match tokio::time::timeout(limit, read).await {
        Ok(Ok(status)) => Action::ProgramsLoaded(status),
        Ok(Err(e)) => {
            tracing::debug!(
                "cannot read the programs status at connect, connecting without it: {}",
                logged_client_error(&e)
            );
            Action::ProgramsUnknown
        }
        Err(_) => {
            tracing::debug!("the programs status did not come in {limit:?} at connect");
            Action::ProgramsUnknown
        }
    }
}

/// The read after a `programs_updated` event, and after each read of the
/// limits status while the status is not known (the connect's read failed):
/// the status again (`Action::ProgramsLoaded`). A read that fails is logged
/// at debug by its kind and answers nothing: what the model holds stays.
pub(super) async fn reread_status(client: Client) -> Option<Action> {
    match client.programs().await {
        Ok(status) => Some(Action::ProgramsLoaded(status)),
        Err(e) => {
            tracing::debug!(
                "cannot read the programs status again: {}",
                logged_client_error(&e)
            );
            None
        }
    }
}
