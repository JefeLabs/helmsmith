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
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_client::{Client, ClientError};
use helmsmith_protocol::plugin::{InstallAnswer, InstallPlan};
use helmsmith_protocol::program::ProgramsStatus;
use tokio::sync::mpsc;

use super::{
    logged_client_error, send_read, CommandSource, DaemonLink, Known, LinkError, OverviewReads,
    LIMITS_READ_TIMEOUT,
};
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
    /// /v1/programs` again, waiting at most as long as for any read after a
    /// change, then sends `Action::ProgramsLoaded` and marks the status known
    /// (a read that fails or does not answer in time is logged at debug and
    /// sends nothing).
    fn install(&self, plugin_id: &str, command: &str) -> InstallAnswerFuture;
}

/// The shell's access to [`ProgramCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait ProgramCommandsOf: CommandSource {
    /// What Settings asks of the daemon's programs (a check, the image's build):
    /// the ones the shell was given, else the link's; `None` while there is
    /// neither.
    fn program_commands(&self) -> Option<&dyn ProgramCommands> {
        match self.given().get::<Rc<dyn ProgramCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn ProgramCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> ProgramCommandsOf for T {}

/// Each command runs on the link's runtime and sends from there what it
/// sends (a check's or a build's answer, the status an install reads again),
/// so it is not lost when the caller drops the future; an install's plan
/// sends nothing, and neither does a command that failed.
impl ProgramCommands for DaemonLink {
    fn check_programs(&self) -> ProgramAnswer {
        let known = self.runner().known(Known::Programs);
        self.runner()
            .run(move |c, tx| async move {
                let status = c.check_programs().await?;
                Ok(sent_answer(&tx, &known, status).await)
            })
            .boxed_local()
    }

    fn build_container_image(&self) -> ProgramAnswer {
        let known = self.runner().known(Known::Programs);
        self.runner()
            .run(move |c, tx| async move {
                let status = c.build_container_image().await?;
                Ok(sent_answer(&tx, &known, status).await)
            })
            .boxed_local()
    }

    fn install_plan(&self, plugin_id: &str, command: &str) -> InstallPlanAnswer {
        let (plugin_id, command) = (plugin_id.to_owned(), command.to_owned());
        self.runner()
            .run(move |c, _| async move { Ok(c.install_plan(&plugin_id, &command).await?) })
            .boxed_local()
    }

    fn install(&self, plugin_id: &str, command: &str) -> InstallAnswerFuture {
        let (plugin_id, command) = (plugin_id.to_owned(), command.to_owned());
        let known = self.runner().known(Known::Programs);
        self.runner()
            .run(move |c, tx| async move {
                installed(&c, &tx, LIMITS_READ_TIMEOUT, &known, &plugin_id, &command).await
            })
            .boxed_local()
    }
}

/// An install's end: the daemon's answer to `POST
/// /v1/plugins/{plugin_id}/commands/{command}/install`, after the programs
/// status is read again within `limit`, sent as `Action::ProgramsLoaded` and
/// marked known (`known`). A read that fails or does not answer in time is
/// logged once at debug, by its kind, and sends nothing: the install's answer
/// stands. An install that was refused reads nothing.
async fn installed(
    client: &Client,
    tx: &mpsc::Sender<Action>,
    limit: Duration,
    known: &AtomicBool,
    plugin_id: &str,
    command: &str,
) -> Result<InstallAnswer, LinkError> {
    let answer = client.install_plugin_command(plugin_id, command).await?;
    send_read(
        tx,
        limit,
        "programs status",
        client.programs(),
        Action::ProgramsLoaded,
        known,
    )
    .await;
    Ok(answer)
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

/// The programs status's reads, which the link makes at each connect and
/// while connected: [`status_at_connect`] and [`reread_status`].
pub fn connect_reads() -> OverviewReads {
    OverviewReads::new(
        |limit, client| async move { status_at_connect(limit, client.programs()).await }.boxed(),
        |client| reread_status(client).boxed(),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use helmsmith_protocol::plugin::InstallItem;

    use super::*;
    use crate::link::secrets::tests::{stand_in, Answer, NO_ROUTE};

    /// The route of agy's install.
    const INSTALL: &str = "/v1/plugins/agy/commands/agy/install";

    /// An install's answer: agy's plugin ready, and agy installed.
    const INSTALLED: &str = r#"{"plugin": {"id": "agy", "name": "agy", "version": "1.0.0",
        "host": "command", "builtin": true, "enabled": true, "state": {"kind": "ready"},
        "hosts": [], "secrets": [], "settings": [], "resources": []},
        "installed": [{"name": "agy", "spec": "npm:example-agy"}]}"#;

    /// A programs status: no program, git `ok`.
    const STATUS: &str = r#"{"programs": [], "git": {"state": "ok", "path": null,
        "version": null, "message": null, "checked_at": null}}"#;

    /// Installs agy's `agy` through `client`, reading the status again within
    /// `limit`: the answer, what was sent by the time it came, and whether
    /// the status is marked known.
    async fn install_on(
        client: &Client,
        limit: Duration,
    ) -> (Result<InstallAnswer, LinkError>, Vec<Action>, bool) {
        let (tx, mut rx) = mpsc::channel(4);
        let known = AtomicBool::new(false);
        let install = installed(client, &tx, limit, &known, "agy", "agy");
        let answer = tokio::time::timeout(Duration::from_secs(10), install)
            .await
            .expect("the install answers");
        let mut sent = Vec::new();
        while let Ok(action) = rx.try_recv() {
            sent.push(action);
        }
        (answer, sent, known.load(Ordering::Acquire))
    }

    #[tokio::test]
    async fn an_answered_install_sends_the_status_read_again_and_marks_it_known() {
        let (client, _closed, server) = stand_in(|method, path| match (method, path) {
            ("POST", INSTALL) => Answer::Now(200, INSTALLED),
            ("GET", "/v1/programs") => Answer::Now(200, STATUS),
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;
        let (answer, sent, known) = install_on(&client, LIMITS_READ_TIMEOUT).await;
        server.abort();

        let answer = answer.expect("the install's answer");
        assert_eq!(
            answer.installed,
            [InstallItem::command("agy", "npm:example-agy")]
        );
        let status: ProgramsStatus = serde_json::from_str(STATUS).unwrap();
        assert_eq!(sent, [Action::ProgramsLoaded(status)]);
        assert!(known, "the status read again is not marked known");
    }

    #[tokio::test]
    async fn a_refused_install_reads_and_sends_nothing() {
        static READS: AtomicUsize = AtomicUsize::new(0);
        let (client, _closed, server) = stand_in(|method, path| match (method, path) {
            ("POST", INSTALL) => Answer::Now(
                409,
                r#"{"error": "command_overridden",
                    "message": "this daemon was started with --agy-bin, so it runs that file"}"#,
            ),
            ("GET", "/v1/programs") => {
                READS.fetch_add(1, Ordering::SeqCst);
                Answer::Now(200, STATUS)
            }
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;
        let (answer, sent, known) = install_on(&client, LIMITS_READ_TIMEOUT).await;
        server.abort();

        assert!(
            matches!(&answer, Err(LinkError::Client(ClientError::Api { code, .. }))
                if code == "command_overridden"),
            "{answer:?}"
        );
        assert_eq!(READS.load(Ordering::SeqCst), 0, "a refused install read");
        assert!(sent.is_empty(), "{sent:?}");
        assert!(!known);
    }

    #[tokio::test]
    async fn an_install_whose_read_fails_answers_and_sends_nothing() {
        let (client, _closed, server) = stand_in(|method, path| match (method, path) {
            ("POST", INSTALL) => Answer::Now(200, INSTALLED),
            ("GET", "/v1/programs") => Answer::Now(
                500,
                r#"{"error": "io_error", "message": "an a3 made-up reason"}"#,
            ),
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;
        let (answer, sent, known) = install_on(&client, LIMITS_READ_TIMEOUT).await;
        server.abort();

        let answer = answer.expect("the install's success stands");
        assert_eq!(answer.installed.len(), 1);
        assert!(sent.is_empty(), "{sent:?}");
        assert!(!known);
    }

    #[tokio::test]
    async fn an_install_whose_read_never_comes_answers_within_the_limit() {
        let (client, mut closed, server) = stand_in(|method, path| match (method, path) {
            ("POST", INSTALL) => Answer::Now(200, INSTALLED),
            ("GET", "/v1/programs") => Answer::Never,
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;
        let limit = Duration::from_millis(100);
        let start = std::time::Instant::now();
        let (answer, sent, known) = install_on(&client, limit).await;
        let took = start.elapsed();

        let answer = answer.expect("the install's success stands");
        assert_eq!(answer.installed.len(), 1);
        // Wide enough for a loaded machine: the read that never comes would
        // hold the install for ever.
        assert!(
            took >= limit && took < limit + Duration::from_secs(5),
            "{took:?}"
        );
        assert!(sent.is_empty(), "{sent:?}");
        assert!(!known);
        // The read's connection is let go.
        tokio::time::timeout(Duration::from_secs(10), closed.recv())
            .await
            .expect("the read's connection is closed")
            .expect("the stand-in tells");
        server.abort();
    }
}
