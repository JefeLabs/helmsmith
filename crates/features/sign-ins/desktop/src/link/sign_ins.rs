//! What the link reads of the daemon's sign-ins overview (`GET
//! /v1/sign-ins`: what each sign-in of the daemon stands at, never a
//! credential), and the commands the Sign-ins popover and section send: a
//! check, the interval, a sign-out, Try again and an assignment.
//!
//! Everything of the overview is another party's text (for a runtime on
//! another machine, that machine's daemon's): it is data in the model, and no
//! log line here holds any of it, nor a label, a variable's name or a
//! pointer. A failure is logged by [`LinkError::logged`] or
//! [`logged_client_error`] alone.

use std::future::Future;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_client::{Client, ClientError};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::secrets::PointerInput;
use helmsmith_protocol::sign_ins::{SignInChoice, SignInsOverview};
use tokio::sync::mpsc;

use super::{
    logged_client_error, programs, send_read, CommandSource, DaemonLink, Known, LinkError,
    OverviewReads, LIMITS_READ_TIMEOUT,
};
use crate::model::Action;

pub use crate::sign_ins_vm::AssignStep;

/// The answer of a sign-in command. The model learns of the overview through
/// `Action::SignInsLoaded`, which the link sends itself (a fake leaves that
/// to the test).
pub type SignInAnswer<T> = LocalBoxFuture<'static, Result<T, LinkError>>;

/// An assignment that stopped: `done` steps succeeded (a removal of a
/// variable already gone counts), the next one failed with `error`.
#[derive(Debug)]
pub struct AssignError {
    pub done: usize,
    pub error: LinkError,
}

/// The commands the Sign-ins popover and section send to the daemon.
/// [`DaemonLink`] is the production implementation; headless tests inject a
/// fake through `ShellOptions::sign_in_commands`. None of them sends or
/// answers a credential: an assignment sends a choice and a pointer's name.
/// The futures are `'static` and need not be `Send`, as for
/// [`SecretCommands`](super::SecretCommands).
pub trait SignInCommands {
    /// Reads the overview again (the popover or the section came into view).
    fn refresh_sign_ins(&self) -> SignInAnswer<SignInsOverview>;
    /// Check now: the sign-in `id`, or every one with `None`.
    fn check_sign_ins(&self, id: Option<&str>) -> SignInAnswer<()>;
    /// How often the daemon checks, in minutes; `None` for only when asked.
    fn set_sign_in_interval(&self, interval_mins: Option<u32>) -> SignInAnswer<()>;
    /// Signs `program` out of the daemon's own sign-in folder (the daemon
    /// runs the program's sign-out there).
    fn sign_agents_out(&self, program: AgentProgram) -> SignInAnswer<()>;
    /// Ends `program`'s hold on the daemon and starts its probe.
    fn try_again(&self, program: AgentProgram) -> SignInAnswer<ProgramsStatus>;
    /// Move this sign-in: the daemon forgets the folder `program` kept in
    /// the old data folder and uses its own; the sign-ins are read again.
    fn move_sign_in(&self, program: AgentProgram) -> SignInAnswer<()>;
    /// Sends `steps` one after another, on the link's runtime, and stops at
    /// the first refusal.
    fn assign(&self, steps: Vec<AssignStep>) -> LocalBoxFuture<'static, Result<(), AssignError>>;
}

/// The shell's access to [`SignInCommands`]: what a connection, or the test facade,
/// gives a view to send them with.
pub trait SignInCommandsOf: CommandSource {
    /// The Sign-ins popover's and section's commands: the ones the shell was
    /// given, else the link's; `None` while there is neither.
    fn sign_in_commands(&self) -> Option<&dyn SignInCommands> {
        match self.given().get::<Rc<dyn SignInCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn SignInCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> SignInCommandsOf for T {}

/// Each command runs on the link's runtime and sends the overview from
/// there, so it is not lost when the caller drops the future: a read sends
/// its answer; an edit that succeeded reads the overview again within
/// `LIMITS_READ_TIMEOUT` and sends it (see `edited`); an edit that failed
/// reads nothing.
impl SignInCommands for DaemonLink {
    fn refresh_sign_ins(&self) -> SignInAnswer<SignInsOverview> {
        let known = self.runner().known(Known::SignIns);
        self.runner()
            .run(move |c, tx| async move {
                let overview = c.sign_ins().await?;
                known.store(true, Ordering::Release);
                let _ = tx.send(Action::SignInsLoaded(overview.clone())).await;
                Ok(overview)
            })
            .boxed_local()
    }

    fn check_sign_ins(&self, id: Option<&str>) -> SignInAnswer<()> {
        let id = id.map(str::to_owned);
        let known = self.runner().known(Known::SignIns);
        self.runner()
            .run(move |c, tx| async move {
                let edit = c.check_sign_ins(id.as_deref());
                edited(&c, &tx, LIMITS_READ_TIMEOUT, edit, &known).await
            })
            .boxed_local()
    }

    fn set_sign_in_interval(&self, interval_mins: Option<u32>) -> SignInAnswer<()> {
        let known = self.runner().known(Known::SignIns);
        self.runner()
            .run(move |c, tx| async move {
                let edit = c.set_sign_in_interval(interval_mins);
                edited(&c, &tx, LIMITS_READ_TIMEOUT, edit, &known).await
            })
            .boxed_local()
    }

    fn sign_agents_out(&self, program: AgentProgram) -> SignInAnswer<()> {
        let known = self.runner().known(Known::SignIns);
        self.runner()
            .run(move |c, tx| async move {
                let edit = c.sign_agents_out(program);
                edited(&c, &tx, LIMITS_READ_TIMEOUT, edit, &known).await
            })
            .boxed_local()
    }

    fn move_sign_in(&self, program: AgentProgram) -> SignInAnswer<()> {
        let known = self.runner().known(Known::SignIns);
        self.runner()
            .run(move |c, tx| async move {
                let edit = c.move_sign_in(program);
                edited(&c, &tx, LIMITS_READ_TIMEOUT, edit, &known).await
            })
            .boxed_local()
    }

    fn try_again(&self, program: AgentProgram) -> SignInAnswer<ProgramsStatus> {
        let sign_ins_known = self.runner().known(Known::SignIns);
        let programs_known = self.runner().known(Known::Programs);
        self.runner()
            .run(move |c, tx| async move {
                tried_again(
                    &tx,
                    LIMITS_READ_TIMEOUT,
                    c.try_again(program),
                    c.sign_ins(),
                    &sign_ins_known,
                    &programs_known,
                )
                .await
            })
            .boxed_local()
    }

    fn assign(&self, steps: Vec<AssignStep>) -> LocalBoxFuture<'static, Result<(), AssignError>> {
        let cmd = self.runner();
        let known = (cmd.known(Known::SignIns), cmd.known(Known::Secrets));
        // The steps that succeeded, kept outside the command so a failure
        // that is the link's own (not connected, stopped) says how far it
        // got: nothing was sent before the command ran.
        let done = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&done);
        // When the link's runtime is torn down mid-assignment,
        // `Runner::run` answers `Stopped` with `done` still 0 although
        // earlier steps may have been sent. That happens only when the link
        // itself is dropped (a switch of Workspace or of runtime), when no
        // view shows the answer.
        async move {
            cmd.run(move |c, tx| async move {
                let outcome = run_steps(&c, &steps).await;
                let attempted = match &outcome {
                    Ok(()) => steps.len(),
                    Err(stopped) => stopped.done + 1,
                };
                let sent = &steps[..attempted.min(steps.len())];
                read_after_assignment(&c, &tx, sent, &known).await;
                outcome.map_err(|stopped| {
                    counted.store(stopped.done, Ordering::Release);
                    stopped.error
                })
            })
            .await
            .map_err(|error| AssignError {
                done: done.load(Ordering::Acquire),
                error,
            })
        }
        .boxed_local()
    }
}

/// The three calls an assignment makes, as the link's client makes them:
/// what `run_steps` is run against, so a test stands in for the daemon
/// without HTTP.
trait StepClient {
    fn assign_agents(
        &self,
        program: AgentProgram,
        choice: SignInChoice,
        label: Option<&str>,
        assigned_on: Option<&str>,
    ) -> impl Future<Output = Result<(), ClientError>> + Send;

    fn set_agent_variable(
        &self,
        name: &str,
        pointer: &PointerInput,
    ) -> impl Future<Output = Result<(), ClientError>> + Send;

    fn remove_agent_variable(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<(), ClientError>> + Send;
}

impl StepClient for Client {
    async fn assign_agents(
        &self,
        program: AgentProgram,
        choice: SignInChoice,
        label: Option<&str>,
        assigned_on: Option<&str>,
    ) -> Result<(), ClientError> {
        Client::assign_agents(self, program, choice, label, assigned_on).await
    }

    async fn set_agent_variable(
        &self,
        name: &str,
        pointer: &PointerInput,
    ) -> Result<(), ClientError> {
        Client::set_agent_variable(self, name, pointer)
            .await
            .map(|_| ())
    }

    async fn remove_agent_variable(&self, name: &str) -> Result<(), ClientError> {
        Client::remove_agent_variable(self, name).await
    }
}

/// Sends `steps` one after another and stops at the first failure, saying
/// how many succeeded. A removal answered `variable_not_found` is done: the
/// variable is gone, which is what it asked for.
async fn run_steps(client: &impl StepClient, steps: &[AssignStep]) -> Result<(), AssignError> {
    for (done, step) in steps.iter().enumerate() {
        let sent = match step {
            AssignStep::Choice {
                program,
                choice,
                label,
                assigned_on,
            } => {
                client
                    .assign_agents(*program, *choice, label.as_deref(), assigned_on.as_deref())
                    .await
            }
            AssignStep::SetVariable { name, pointer } => {
                client.set_agent_variable(name, pointer).await
            }
            AssignStep::RemoveVariable { name } => match client.remove_agent_variable(name).await {
                Err(ClientError::Api { code, .. }) if code == "variable_not_found" => Ok(()),
                other => other,
            },
        };
        if let Err(e) = sent {
            let error = LinkError::Client(e);
            tracing::debug!(
                "an assignment stopped after {done} of {} steps: {}",
                steps.len(),
                error.logged()
            );
            return Err(AssignError { done, error });
        }
    }
    Ok(())
}

/// Whatever happened to an assignment, the sign-in overview is read again,
/// and the secrets overview too when a variable step was sent: the rows and
/// the Secrets section show what the daemon holds now. Each read has
/// `LIMITS_READ_TIMEOUT`.
async fn read_after_assignment(
    client: &Client,
    tx: &mpsc::Sender<Action>,
    sent: &[AssignStep],
    known: &(Arc<AtomicBool>, Arc<AtomicBool>),
) {
    let limit = LIMITS_READ_TIMEOUT;
    send_read(
        tx,
        limit,
        "sign-ins overview",
        client.sign_ins(),
        Action::SignInsLoaded,
        &known.0,
    )
    .await;
    let variable_sent = sent.iter().any(|step| {
        matches!(
            step,
            AssignStep::SetVariable { .. } | AssignStep::RemoveVariable { .. }
        )
    });
    if variable_sent {
        send_read(
            tx,
            limit,
            "secrets overview",
            client.secrets(),
            Action::SecretsLoaded,
            &known.1,
        )
        .await;
    }
}

/// What an edit answers: `edit`'s own answer. When it succeeded, the
/// sign-in overview is read again within `limit` and sent as
/// `Action::SignInsLoaded` first (see [`send_read`]). An edit that failed
/// reads nothing.
async fn edited<T>(
    client: &Client,
    tx: &mpsc::Sender<Action>,
    limit: Duration,
    edit: impl Future<Output = Result<T, ClientError>>,
    known: &AtomicBool,
) -> Result<T, LinkError> {
    let answer = edit.await?;
    send_read(
        tx,
        limit,
        "sign-ins overview",
        client.sign_ins(),
        Action::SignInsLoaded,
        known,
    )
    .await;
    Ok(answer)
}

/// Try again's end: the edit's answer, then the sign-ins read again as after
/// every edit, then the programs status it answered sent as
/// `Action::ProgramsLoaded` and marked known. An edit that failed sends and
/// reads nothing.
async fn tried_again(
    tx: &mpsc::Sender<Action>,
    limit: Duration,
    edit: impl Future<Output = Result<ProgramsStatus, ClientError>>,
    sign_ins: impl Future<Output = Result<SignInsOverview, ClientError>>,
    sign_ins_known: &AtomicBool,
    programs_known: &AtomicBool,
) -> Result<ProgramsStatus, LinkError> {
    let status = edit.await?;
    send_read(
        tx,
        limit,
        "sign-ins overview",
        sign_ins,
        Action::SignInsLoaded,
        sign_ins_known,
    )
    .await;
    Ok(programs::sent_answer(tx, programs_known, status).await)
}

/// What the overview read at connect sends: `Action::SignInsLoaded`. The
/// connect does not depend on it: a read that fails or does not answer
/// within `limit` is logged once, by its kind, and is
/// `Action::SignInsUnknown`, so the UI drops what it kept from an earlier
/// connection, and the link connects without it. A daemon without the route
/// (one older than this app) is such a failure.
pub(super) async fn overview_at_connect(
    limit: Duration,
    read: impl Future<Output = Result<SignInsOverview, ClientError>>,
) -> Action {
    let failure = match tokio::time::timeout(limit, read).await {
        Ok(Ok(overview)) => return Action::SignInsLoaded(overview),
        Ok(Err(e)) => logged_client_error(&e),
        Err(_) => format!("no answer in {limit:?}"),
    };
    tracing::warn!(
        "cannot read the sign-ins overview at connect, connecting without it: {failure}"
    );
    Action::SignInsUnknown
}

/// The read after a `sign_ins_updated` event, and after each read of the
/// limits status while the overview is not known (the connect's read
/// failed): the overview again (`Action::SignInsLoaded`). A read that fails
/// is logged at debug by its kind and answers nothing: what the model holds
/// stays.
pub(super) async fn reread_overview(client: Client) -> Option<Action> {
    match client.sign_ins().await {
        Ok(overview) => Some(Action::SignInsLoaded(overview)),
        Err(e) => {
            tracing::debug!(
                "cannot read the sign-ins overview again: {}",
                logged_client_error(&e)
            );
            None
        }
    }
}

/// The sign-ins overview's reads, which the link makes at each connect and
/// while connected: [`overview_at_connect`] and [`reread_overview`].
pub fn connect_reads() -> OverviewReads {
    OverviewReads::new(
        |limit, client| async move { overview_at_connect(limit, client.sign_ins()).await }.boxed(),
        |client| reread_overview(client).boxed(),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Log lines written while a test runs.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(|e| panic!("the log is poisoned: {e}"))
                .extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Captured {
        /// Every line logged since the last call.
        fn take(&self) -> Vec<String> {
            let mut held = self
                .0
                .lock()
                .unwrap_or_else(|e| panic!("the log is poisoned: {e}"));
            let bytes = std::mem::take(&mut *held);
            String::from_utf8_lossy(&bytes)
                .lines()
                .map(str::to_owned)
                .collect()
        }
    }

    /// Captures this thread's whole log, at TRACE, until the guard drops.
    fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        (captured, tracing::subscriber::set_default(subscriber))
    }

    /// A stand-in for the three calls an assignment makes: it records each
    /// as the step that sends it, and refuses the call whose position
    /// (counted from 0) is `refuse_at`, or answers `variable_not_found` to a
    /// removal when `gone` is set.
    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<AssignStep>>,
        refuse_at: Option<usize>,
        gone: bool,
    }

    impl Recorder {
        fn record(&self, step: AssignStep) -> Result<(), ClientError> {
            let mut calls = self
                .calls
                .lock()
                .unwrap_or_else(|e| panic!("the calls are poisoned: {e}"));
            let position = calls.len();
            let removal = matches!(step, AssignStep::RemoveVariable { .. });
            calls.push(step);
            if self.refuse_at == Some(position) {
                return Err(ClientError::Api {
                    status: 409,
                    code: "some_code".into(),
                    message: "A2_PASTED_5ecret".into(),
                });
            }
            if self.gone && removal {
                return Err(ClientError::Api {
                    status: 404,
                    code: "variable_not_found".into(),
                    message: "no such variable".into(),
                });
            }
            Ok(())
        }

        fn seen(&self) -> Vec<AssignStep> {
            self.calls
                .lock()
                .unwrap_or_else(|e| panic!("the calls are poisoned: {e}"))
                .clone()
        }
    }

    impl StepClient for Recorder {
        async fn assign_agents(
            &self,
            program: AgentProgram,
            choice: SignInChoice,
            label: Option<&str>,
            assigned_on: Option<&str>,
        ) -> Result<(), ClientError> {
            self.record(AssignStep::Choice {
                program,
                choice,
                label: label.map(str::to_owned),
                assigned_on: assigned_on.map(str::to_owned),
            })
        }

        async fn set_agent_variable(
            &self,
            name: &str,
            pointer: &PointerInput,
        ) -> Result<(), ClientError> {
            self.record(AssignStep::SetVariable {
                name: name.to_owned(),
                pointer: pointer.clone(),
            })
        }

        async fn remove_agent_variable(&self, name: &str) -> Result<(), ClientError> {
            self.record(AssignStep::RemoveVariable {
                name: name.to_owned(),
            })
        }
    }

    fn choice(choice: SignInChoice) -> AssignStep {
        AssignStep::Choice {
            program: AgentProgram::ClaudeCode,
            choice,
            label: Some("Max (personal)".into()),
            assigned_on: None,
        }
    }

    fn remove(name: &str) -> AssignStep {
        AssignStep::RemoveVariable { name: name.into() }
    }

    fn token() -> AssignStep {
        AssignStep::SetVariable {
            name: "CLAUDE_CODE_OAUTH_TOKEN".into(),
            pointer: PointerInput::Env {
                name: "HELMSMITH_SECRET_WORK".into(),
            },
        }
    }

    #[tokio::test]
    async fn an_assignment_sends_its_steps_in_order() {
        let recorder = Recorder::default();
        let steps = vec![choice(SignInChoice::Secrets), token()];
        let outcome = run_steps(&recorder, &steps).await;
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(recorder.seen(), steps, "the two calls, in that order");
    }

    // Review Focus 2
    #[tokio::test]
    async fn an_assignment_stops_at_the_first_refusal_and_says_how_much_was_done() {
        let recorder = Recorder {
            refuse_at: Some(2),
            ..Recorder::default()
        };
        let steps = vec![
            choice(SignInChoice::Secrets),
            remove("A2_ONE"),
            remove("A2_TWO"),
            choice(SignInChoice::Machine),
        ];
        let outcome = run_steps(&recorder, &steps).await;
        match outcome {
            Err(AssignError {
                done: 2,
                error:
                    LinkError::Client(ClientError::Api {
                        status: 409, code, ..
                    }),
            }) => assert_eq!(code, "some_code"),
            other => panic!("not a refusal after two steps: {other:?}"),
        }
        // The refused call was sent; the last choice never was.
        assert_eq!(
            recorder.seen(),
            steps[..3],
            "the refused call was sent and the last choice never was"
        );
    }

    #[tokio::test]
    async fn a_variable_already_gone_counts_as_removed() {
        let recorder = Recorder {
            gone: true,
            ..Recorder::default()
        };
        let steps = vec![remove("A2_ONE"), choice(SignInChoice::Machine)];
        let outcome = run_steps(&recorder, &steps).await;
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(recorder.seen(), steps, "the next step was sent");
    }

    // Review Focus 5
    #[test]
    fn an_assign_step_prints_no_label_and_no_pointer() {
        let printed = format!(
            "{:?}",
            vec![
                AssignStep::Choice {
                    program: AgentProgram::ClaudeCode,
                    choice: SignInChoice::Secrets,
                    label: Some("Max (personal)".into()),
                    assigned_on: Some("2026-11-29".into()),
                },
                token(),
                remove("A2_ONE"),
            ]
        );
        for secret in [
            "Max (personal)",
            "HELMSMITH_SECRET_WORK",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "A2_ONE",
        ] {
            assert!(!printed.contains(secret), "{secret}");
        }
        assert!(printed.contains("2026-11-29") && printed.contains("Secrets"));
    }

    fn overview() -> SignInsOverview {
        SignInsOverview {
            interval_mins: Some(15),
            sign_ins: vec![],
        }
    }

    #[tokio::test]
    async fn the_overview_at_connect_is_unknown_when_the_daemon_cannot_say_it() {
        let (log, _guard) = capture();
        let limit = Duration::from_millis(20);

        // Refused (a daemon older than this app has no such route): the
        // daemon's message is never logged.
        let refused = async {
            Err(ClientError::Api {
                status: 404,
                code: "not_found".into(),
                message: "A2_PASTED_5ecret".into(),
            })
        };
        assert_eq!(
            overview_at_connect(limit, refused).await,
            Action::SignInsUnknown
        );
        let lines = log.take();
        let warnings: Vec<&String> = lines.iter().filter(|l| l.contains("WARN")).collect();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains("daemon answered 404 not_found"),
            "{warnings:?}"
        );
        assert!(
            lines.iter().all(|l| !l.contains("5ecret")),
            "a message logged"
        );

        // Silent: given up on after the limit.
        let silent = overview_at_connect(limit, std::future::pending());
        let action = tokio::time::timeout(Duration::from_secs(10), silent)
            .await
            .unwrap_or_else(|_| panic!("the read is not given up on after its limit"));
        assert_eq!(action, Action::SignInsUnknown);
        let warnings: Vec<String> = log
            .take()
            .into_iter()
            .filter(|l| l.contains("WARN"))
            .collect();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("no answer in 20ms"), "{warnings:?}");

        // Answered: the overview, and nothing logged.
        let answered = overview_at_connect(limit, async { Ok(overview()) }).await;
        assert_eq!(answered, Action::SignInsLoaded(overview()));
        let warnings: Vec<String> = log
            .take()
            .into_iter()
            .filter(|l| l.contains("WARN"))
            .collect();
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[tokio::test]
    async fn a_stop_is_logged_by_its_counts_and_its_code_alone() {
        let (log, _guard) = capture();
        let recorder = Recorder {
            refuse_at: Some(1),
            ..Recorder::default()
        };
        let steps = vec![choice(SignInChoice::Secrets), token(), remove("A2_ONE")];
        let outcome = run_steps(&recorder, &steps).await;
        assert!(outcome.is_err());
        let lines = log.take();
        let said: Vec<&String> = lines
            .iter()
            .filter(|l| l.contains("an assignment stopped"))
            .collect();
        assert_eq!(said.len(), 1, "{lines:?}");
        assert!(
            said[0].contains("DEBUG")
                && said[0].contains("after 1 of 3 steps")
                && said[0].contains("daemon answered 409 some_code"),
            "{said:?}"
        );
        for held in [
            "Max (personal)",
            "HELMSMITH_SECRET_WORK",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "A2_ONE",
            "5ecret",
        ] {
            assert!(
                lines.iter().all(|l| !l.contains(held)),
                "the log holds {held}"
            );
        }
    }

    #[tokio::test]
    async fn try_again_reads_the_sign_ins_again_and_sends_the_programs_status_it_answered() {
        let (tx, mut rx) = mpsc::channel(4);
        let limit = Duration::from_millis(20);
        let status: ProgramsStatus = serde_json::from_value(serde_json::json!({
            "programs": [],
            "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
        }))
        .unwrap();
        let (sign_ins_known, programs_known) = (AtomicBool::new(false), AtomicBool::new(false));
        let answered = tried_again(
            &tx,
            limit,
            async { Ok(status.clone()) },
            async { Ok(overview()) },
            &sign_ins_known,
            &programs_known,
        )
        .await;
        assert_eq!(answered.ok(), Some(status.clone()));
        assert_eq!(rx.try_recv().ok(), Some(Action::SignInsLoaded(overview())));
        assert_eq!(rx.try_recv().ok(), Some(Action::ProgramsLoaded(status)));
        assert!(
            sign_ins_known.load(Ordering::Acquire),
            "the sign-ins not marked known"
        );
        assert!(
            programs_known.load(Ordering::Acquire),
            "the programs status not marked known"
        );
        // A refused Try again sends nothing and marks nothing.
        let (sign_ins_known, programs_known) = (AtomicBool::new(false), AtomicBool::new(false));
        let refused = tried_again(
            &tx,
            limit,
            async {
                Err(ClientError::Api {
                    status: 409,
                    code: "some_code".into(),
                    message: "refused".into(),
                })
            },
            async { Ok(overview()) },
            &sign_ins_known,
            &programs_known,
        )
        .await;
        assert!(refused.is_err());
        assert!(rx.try_recv().is_err(), "a refusal sent an action");
        assert!(!sign_ins_known.load(Ordering::Acquire));
        assert!(!programs_known.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn a_read_after_a_change_marks_the_overview_known_only_when_it_answers() {
        let known = AtomicBool::new(false);
        let (tx, mut rx) = mpsc::channel(4);
        let limit = Duration::from_millis(20);
        let refused = async {
            Err::<SignInsOverview, _>(ClientError::Api {
                status: 500,
                code: "some_code".into(),
                message: "A2_PASTED_5ecret".into(),
            })
        };
        send_read(
            &tx,
            limit,
            "sign-ins overview",
            refused,
            Action::SignInsLoaded,
            &known,
        )
        .await;
        send_read(
            &tx,
            limit,
            "sign-ins overview",
            std::future::pending::<Result<SignInsOverview, ClientError>>(),
            Action::SignInsLoaded,
            &known,
        )
        .await;
        assert!(rx.try_recv().is_err(), "an overview was sent");
        assert!(!known.load(Ordering::Acquire), "marked known by a failure");
        send_read(
            &tx,
            limit,
            "sign-ins overview",
            async { Ok(overview()) },
            Action::SignInsLoaded,
            &known,
        )
        .await;
        assert_eq!(rx.try_recv().ok(), Some(Action::SignInsLoaded(overview())));
        assert!(known.load(Ordering::Acquire), "not marked known");
    }

    #[tokio::test]
    async fn each_command_store_marks_its_overview_known_only_when_it_answers() {
        use crate::link::secrets::test_support::STAND_IN_VARIABLE;
        use crate::link::test_support::{
            link_to, overviews_known as known, stand_in, Answer, NO_ROUTE,
        };
        use crate::link::{SecretCommands as _, SignInCommands as _};

        const SECRETS: &str = r#"{"file": {"state": "ok", "message": null},
            "providers": [], "plugins": [], "agent_env": [], "unused": []}"#;
        const SIGN_INS: &str = r#"{"interval_mins": 15, "sign_ins": []}"#;
        let pointer = PointerInput::Env {
            name: "HELMSMITH_SECRET_A2_STAND_IN".into(),
        };

        // A daemon that answers every call.
        let (client, _closed, server) = stand_in(|method, path| match (method, path) {
            ("GET", "/v1/secrets") | ("POST", "/v1/secrets/check") => Answer::Now(200, SECRETS),
            ("GET", "/v1/sign-ins") => Answer::Now(200, SIGN_INS),
            ("POST", "/v1/sign-ins/check") => Answer::Now(200, "{}"),
            ("PUT", "/v1/secrets/agent-env/A2_STAND_IN") => Answer::Now(200, STAND_IN_VARIABLE),
            _ => Answer::Now(404, NO_ROUTE),
        })
        .await;
        let link = link_to(client.clone());
        assert_eq!(known(&link), (false, false));
        link.refresh_secrets().await.expect("the secrets answer");
        assert_eq!(known(&link), (true, false), "refresh_secrets");
        link.refresh_sign_ins().await.expect("the sign-ins answer");
        assert_eq!(known(&link), (true, true), "refresh_sign_ins");
        let checking = link_to(client.clone());
        checking.check_secrets().await.expect("check_secrets");
        assert_eq!(known(&checking), (true, false), "check_secrets");
        let checking = link_to(client.clone());
        checking.check_sign_ins(None).await.expect("check_sign_ins");
        assert_eq!(known(&checking), (false, true), "check_sign_ins");
        let edit = link_to(client.clone());
        edit.set_agent_variable("A2_STAND_IN", pointer.clone())
            .await
            .expect("the edit answers");
        assert_eq!(known(&edit), (true, false), "an edit's read marks it known");
        server.abort();

        // A daemon that refuses every call: nothing becomes known.
        let (client, _closed, server) = stand_in(|_, _| {
            Answer::Now(
                500,
                r#"{"error": "io_error", "message": "a2 made-up reason"}"#,
            )
        })
        .await;
        let link = link_to(client);
        assert!(link.refresh_secrets().await.is_err());
        assert!(link.check_secrets().await.is_err());
        assert!(link.refresh_sign_ins().await.is_err());
        assert!(link.check_sign_ins(None).await.is_err());
        assert!(link
            .set_agent_variable("A2_STAND_IN", pointer)
            .await
            .is_err());
        assert_eq!(known(&link), (false, false), "a failure marks nothing");
        server.abort();
    }
}
