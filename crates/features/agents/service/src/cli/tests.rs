//! Opening an agent's CLI, over the fake harness and a real terminal service whose CLI is a
//! `/bin/sh` stand-in. Every value is made up.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use helmsmith_agent_run::fake::FakeHarness;
use helmsmith_contracts::agent::{CliLaunch, CliSession};
use helmsmith_contracts::secret::agent_env::{AgentEnv, AgentEnvSource, EnvRefusal, SkipFn};
use helmsmith_kernel::child_env::terminal_process_env;
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::agent::{Agent, AgentProgram, Isolation};
use helmsmith_protocol::cli::{
    AUTOMATIC_START, BESIDE_A_SIDEKICK, LIMITS_HOLD, NOT_CLAUDE_CODE, NOT_IN_A_BOX, NO_SESSION_YET,
};
use helmsmith_protocol::limits::Hold;
use helmsmith_protocol::terminal::{TerminalKind, TerminalSize};
use helmsmith_terminals_service::{Launch, TerminalConfig, TerminalLimits, TerminalService};
use helmsmith_test_support::shell_script;

use super::limits_hold;
use crate::fixtures::{agents_only_users, fixture_with, Fx, NEVER_QUIET, TURN_TIMEOUT};
use crate::rows::agents::AgentRows;
use crate::rows::cli::CliRows;
use crate::{AgentService, ServiceError};

pub(crate) const SIZE: TerminalSize = TerminalSize { cols: 80, rows: 24 };

/// Answers `cli-ready`, then each line, and ends at `exit-marker`.
const CLI: &str = "printf 'cli-ready\\n'; while IFS= read -r line; do \
                   [ \"$line\" = exit-marker ] && exit 0; printf 'got:%s\\n' \"$line\"; done";

pub(crate) struct World {
    pub(crate) fx: Fx,
    pub(crate) svc: AgentService,
    pub(crate) terminals: TerminalService,
    pub(crate) agent: Agent,
    pub(crate) program: PathBuf,
}

impl World {
    pub(crate) async fn new() -> World {
        Self::with_source(None).await
    }

    /// A world whose service asks `source` for the agents' environment.
    pub(crate) async fn with_source(source: Option<Arc<dyn AgentEnvSource>>) -> World {
        let fx = fixture_with(
            FakeHarness::scripted(vec![]),
            NEVER_QUIET,
            agents_only_users,
        )
        .await;
        let svc = match source {
            Some(source) => fx.svc_with(
                Arc::new(fx.harness.clone()),
                fx.svc.limits(),
                None,
                Some(source),
            ),
            None => fx.svc.clone(),
        };
        let agent = svc.create_agent(fx.repo.id).await.unwrap();
        fx.store
            .set_harness_session(agent.id, "0b6c-session")
            .await
            .unwrap();
        let program = shell_script(&fx.tmp.path().join("cli"), CLI);
        let terminals = TerminalService::new(TerminalConfig {
            shell: PathBuf::from("/bin/sh"),
            env: terminal_process_env([(OsString::from("PATH"), "/usr/bin:/bin".into())]),
            limits: TerminalLimits::default(),
            sidekick: Some(program.clone()),
        });
        let agent = fx.agent(agent.id).await;
        World {
            fx,
            svc,
            terminals,
            agent,
            program,
        }
    }

    /// The next launch the harness answers: the stand-in.
    pub(crate) fn script_launch(&self) {
        self.fx.harness.script_cli_launch(Ok(CliLaunch {
            file: self.program.clone(),
            args: vec!["--resume".into(), "0b6c-session".into()],
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
            config_dir: Some(self.fx.tmp.path().join("config")),
            keep: None,
        }));
    }

    pub(crate) async fn open(
        &self,
    ) -> Result<helmsmith_protocol::terminal::Terminal, ServiceError> {
        self.open_of(&self.agent).await
    }

    async fn open_of(
        &self,
        agent: &Agent,
    ) -> Result<helmsmith_protocol::terminal::Terminal, ServiceError> {
        self.svc
            .open_cli(agent.id, &agent.name, SIZE, &self.terminals, |_| {
                Box::pin(async { Ok(false) })
            })
            .await
    }

    /// Waits until the agent is let go.
    pub(crate) async fn until_free(&self, id: helmsmith_protocol::ids::AgentId) {
        let free = tokio::time::timeout(TURN_TIMEOUT, async {
            while self.svc.in_cli(id) || self.svc.turn_in_flight(id) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(free.is_ok(), "the agent was never let go");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_opens_with_the_turn_s_setup() {
    let w = World::new().await;
    w.script_launch();
    let opened = w.open().await.unwrap();
    assert_eq!(opened.kind, TerminalKind::Cli);
    let asked = w.fx.harness.cli_requests();
    assert_eq!(asked.len(), 1);
    let req = &asked[0];
    assert_eq!(req.program, AgentProgram::ClaudeCode);
    // An agent with a set starts in its start copy, as its turns do.
    assert!(w.agent.has_set);
    let start = w.agent.worktree_path.join(&w.agent.working_copies[0].name);
    assert_eq!(req.cwd, start, "the start copy");
    let mark_folder = start.clone();
    assert_eq!(req.session, CliSession::Resume("0b6c-session".into()));
    assert!(!req.snapshot.is_empty(), "the terminal's environment");
    let mark = w.fx.store.cli_mark(w.agent.id).await.unwrap().unwrap();
    assert_eq!(mark.terminal, opened.id);
    assert_eq!(mark.session.as_deref(), Some("0b6c-session"));
    assert!(mark.opened_at <= opened.created_at);
    assert_eq!(mark.config_dir, Some(w.fx.tmp.path().join("config")));
    assert_eq!(mark.folder, mark_folder);
    assert!(mark.process.is_some(), "the leader's process is kept");
    assert_eq!(w.fx.agent(w.agent.id).await.in_cli, Some(opened.id));
    assert!(w.svc.in_cli(w.agent.id));
    w.terminals.close(w.agent.id, opened.id).await.unwrap();
    w.until_free(w.agent.id).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_is_named_up_front() {
    let w = World::new().await;
    // An agent with no intent and no session yet.
    let fresh = w.svc.create_agent(w.fx.repo.id).await.unwrap();
    assert!(fresh.intent_id.is_none() && fresh.harness_session_id.is_none());
    w.script_launch();
    let opened = w.open_of(&fresh).await.unwrap();
    let asked = w.fx.harness.cli_requests();
    let CliSession::New(session) = &asked[0].session else {
        panic!("not a new session: {:?}", asked[0].session);
    };
    assert!(
        uuid::Uuid::parse_str(session).is_ok(),
        "the daemon's own id"
    );
    let mark = w.fx.store.cli_mark(fresh.id).await.unwrap().unwrap();
    assert_eq!(mark.session.as_deref(), Some(session.as_str()));
    w.terminals.close(fresh.id, opened.id).await.unwrap();
    w.until_free(fresh.id).await;
    let read = w.fx.harness.cli_log_requests();
    assert_eq!(read.len(), 1);
    assert_eq!(&read[0].session, session);
    assert!(
        !read[0].existed,
        "a session made at the open was there before"
    );
    // The log was there at the end: the agent goes on in it.
    let now = w.fx.agent(fresh.id).await;
    assert_eq!(now.harness_session_id.as_deref(), Some(session.as_str()));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_starting_an_automatic_task_gets_no_cli_until_its_first_turn_ends() {
    let w = World::new().await;
    // An operation's agent: no intent and no session, its first message sent next.
    let made = w.svc.create_agent(w.fx.repo.id).await.unwrap();
    w.svc.hold_cli_until_first_turn(made.id);
    assert!(w.svc.cli_held_for_first_turn(made.id));
    w.script_launch();
    let refused = w.open_of(&made).await.unwrap_err();
    assert_eq!(
        unavailable(&refused),
        ("cli_unavailable", AUTOMATIC_START.into())
    );
    nothing_kept(&w, &made).await;
    // Its first turn: still refused with the sentence while it runs, free once it ended.
    w.svc
        .send_message(made.id, "Triage REF-3".into())
        .await
        .unwrap();
    w.until_free(made.id).await;
    assert!(!w.svc.cli_held_for_first_turn(made.id));
    let opened = w.open_of(&made).await.unwrap();
    w.terminals.close(made.id, opened.id).await.unwrap();
    w.until_free(made.id).await;
    // A close lets the hold go too.
    let closed = w.svc.create_agent(w.fx.repo.id).await.unwrap();
    w.svc.hold_cli_until_first_turn(closed.id);
    w.svc.close_agent(closed.id).await.unwrap();
    assert!(!w.svc.cli_held_for_first_turn(closed.id));
}

/// What a refused open leaves: the agent free, no mark, no terminal.
async fn nothing_kept(w: &World, agent: &Agent) {
    assert!(!w.svc.in_cli(agent.id), "the agent is still held");
    assert!(w.fx.store.cli_mark(agent.id).await.unwrap().is_none());
    assert!(w.terminals.list(agent.id).is_empty());
}

fn unavailable(refused: &ServiceError) -> (&'static str, String) {
    (refused.status_and_code().1, refused.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_refusals_come_in_order() {
    let w = World::new().await;
    // Another program.
    let agy = w
        .svc
        .create_agent_with_program(w.fx.repo.id, None, Some(AgentProgram::Agy), None)
        .await
        .unwrap();
    w.fx.store
        .set_harness_session(agy.id, "s-agy")
        .await
        .unwrap();
    let refused = w.open_of(&agy).await.unwrap_err();
    assert_eq!(
        unavailable(&refused),
        ("cli_unavailable", NOT_CLAUDE_CODE.into())
    );
    nothing_kept(&w, &agy).await;

    // A container's agent, as the store holds one.
    let contained = Agent {
        id: helmsmith_protocol::ids::AgentId::new(),
        name: "Venus".into(),
        isolation: Isolation::Container,
        harness_session_id: Some("s-c".into()),
        ..w.agent.clone()
    };
    w.fx.store.insert_agent(&contained).await.unwrap();
    let refused = w.open_of(&contained).await.unwrap_err();
    assert_eq!(
        unavailable(&refused),
        ("cli_unavailable", NOT_IN_A_BOX.into())
    );
    nothing_kept(&w, &contained).await;

    // An intent's agent with no session yet: its start sends its first message.
    let starting = Agent {
        id: helmsmith_protocol::ids::AgentId::new(),
        name: "Mars".into(),
        harness_session_id: None,
        intent_id: Some(helmsmith_protocol::ids::IntentId::new()),
        ..w.agent.clone()
    };
    w.fx.store.insert_agent(&starting).await.unwrap();
    let refused = w.open_of(&starting).await.unwrap_err();
    assert_eq!(
        unavailable(&refused),
        ("cli_unavailable", NO_SESSION_YET.into())
    );
    nothing_kept(&w, &starting).await;

    // A sidekick in the agent's folder.
    let sidekick = Launch::Sidekick {
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
    };
    let side = w
        .terminals
        .open(w.agent.id, &w.agent.worktree_path, SIZE, &sidekick)
        .unwrap();
    w.script_launch();
    let refused = w.open().await.unwrap_err();
    assert_eq!(
        unavailable(&refused),
        ("cli_unavailable", BESIDE_A_SIDEKICK.into())
    );
    assert!(!w.svc.in_cli(w.agent.id));
    assert!(w.fx.store.cli_mark(w.agent.id).await.unwrap().is_none());
    w.terminals.close(w.agent.id, side.id).await.unwrap();

    // A turn in flight.
    w.fx.harness.pending_turn();
    w.svc.send_message(w.agent.id, "go".into()).await.unwrap();
    let refused = w.open().await.unwrap_err();
    assert_eq!(refused.status_and_code().1, "turn_in_progress");
    assert!(w.fx.store.cli_mark(w.agent.id).await.unwrap().is_none());
    assert!(w.terminals.list(w.agent.id).is_empty());
    w.fx.harness.end_pending_turn(vec![]);
}

/// A source that answers a hold or a sign-in that does not resolve.
struct Refusing(EnvRefusal);

#[async_trait]
impl AgentEnvSource for Refusing {
    async fn container_git(
        &self,
    ) -> Result<Option<helmsmith_contracts::secret::agent_env::GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        Ok(AgentEnv::default())
    }

    async fn agent_env_checked(
        &self,
        _program: AgentProgram,
        _skip: &SkipFn<'_>,
    ) -> Result<AgentEnv, EnvRefusal> {
        Err(self.0.clone())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_or_unresolved_sign_in_refuses_with_its_sentence() {
    for (refusal, sentence) in [
        (
            EnvRefusal::Held("Claude Code is held on this runtime.".into()),
            "Claude Code is held on this runtime.",
        ),
        (
            EnvRefusal::Unresolved("the agent's environment could not be put together".into()),
            "the agent's environment could not be put together",
        ),
    ] {
        let w = World::with_source(Some(Arc::new(Refusing(refusal)))).await;
        let refused = w.open().await.unwrap_err();
        assert_eq!(unavailable(&refused), ("cli_unavailable", sentence.into()));
        nothing_kept(&w, &w.agent).await;
    }
}

#[test]
fn the_limits_hold_cli_but_for_spacing() {
    let at = crate::fixtures::t("2027-01-01T14:02:00Z");
    let repo = helmsmith_protocol::ids::RepoId::new();
    let gate = |holds: Vec<Hold>| helmsmith_limits_service::rules::split(&holds);
    assert!(!limits_hold(&gate(vec![]), repo));
    assert!(!limits_hold(&gate(vec![Hold::Spacing { until: at }]), repo));
    let budget = Hold::TokensDay {
        used: 10,
        budget: 5,
        until: at,
    };
    assert!(limits_hold(&gate(vec![budget]), repo));
    let disk = |repo_id| Hold::Disk {
        repo_id,
        available_bytes: 1,
        min_free_gb: 5,
    };
    assert!(limits_hold(&gate(vec![disk(Some(repo))]), repo));
    let other = helmsmith_protocol::ids::RepoId::new();
    assert!(!limits_hold(&gate(vec![disk(Some(other))]), repo));
    assert!(LIMITS_HOLD.contains("limits"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_close_between_the_route_s_read_and_the_reserve_opens_nothing() {
    let w = World::new().await;
    let read = w.agent.clone();
    w.svc.close_agent(read.id).await.unwrap();
    w.script_launch();
    let refused = w.open_of(&read).await.unwrap_err();
    assert_eq!(refused.status_and_code().1, "agent_closed");
    nothing_kept(&w, &read).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cli_and_a_message_race_and_one_is_refused() {
    let w = Arc::new(World::new().await);
    for round in 0..20 {
        w.script_launch();
        w.fx.harness.push_turn(crate::fixtures::a_turn());
        let (cli_w, msg_w) = (Arc::clone(&w), Arc::clone(&w));
        let id = w.agent.id;
        let cli = tokio::spawn(async move { cli_w.open().await });
        let message = tokio::spawn(async move { msg_w.svc.send_message(id, "hi".into()).await });
        let (cli, message) = (cli.await.unwrap(), message.await.unwrap());
        match (&cli, &message) {
            (Ok(terminal), Err(refused)) => {
                assert!(
                    matches!(refused, ServiceError::InCli { .. }),
                    "round {round}: {refused:?}"
                );
                w.terminals.close(id, terminal.id).await.unwrap();
            }
            (Err(refused), Ok(_)) => {
                assert_eq!(
                    refused.status_and_code().1,
                    "turn_in_progress",
                    "round {round}"
                );
                assert!(w.fx.store.cli_mark(id).await.unwrap().is_none());
            }
            _ => panic!(
                "round {round}: both or neither: {:?} {:?}",
                cli.as_ref().err(),
                message.as_ref().err()
            ),
        }
        w.until_free(id).await;
        // The pushed turn a refused message never took is not left for the next round.
        let _ = w.fx.harness.end_pending_turn(vec![]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_cli_is_refused_while_one_is_open() {
    let w = World::new().await;
    w.script_launch();
    let first = w.open().await.unwrap();
    w.script_launch();
    let second = w.open().await.unwrap_err();
    assert!(matches!(second, ServiceError::InCli { .. }), "{second:?}");
    assert_eq!(w.terminals.list(w.agent.id).len(), 1);
    w.terminals.close(w.agent.id, first.id).await.unwrap();
    w.until_free(w.agent.id).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_watch_counts_as_work_in_flight() {
    let w = World::new().await;
    let before = w.fx.tasks.active_count();
    w.script_launch();
    let opened = w.open().await.unwrap();
    assert!(w.fx.tasks.active_count() > before, "the watch is no work");
    w.terminals.close(w.agent.id, opened.id).await.unwrap();
    w.until_free(w.agent.id).await;
    let idle = tokio::time::timeout(TURN_TIMEOUT, async {
        while w.fx.tasks.active_count() > before {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(idle.is_ok(), "the watch outlived the CLI");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_open_logs_no_value() {
    // At the level the daemon writes: the binary's other tests capture at that level.
    let (log, _capturing) = Log::capture();
    let w = World::new().await;
    w.fx.harness.script_cli_launch(Ok(CliLaunch {
        file: w.program.clone(),
        args: vec!["--append-system-prompt".into(), "sk-test-0123456789".into()],
        env: vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            (
                "CLAUDE_CODE_OAUTH_TOKEN".into(),
                "sk-test-0123456789".into(),
            ),
        ],
        config_dir: Some(PathBuf::from("/path/to/secret")),
        keep: None,
    }));
    let opened = w.open().await.unwrap();
    w.terminals.close(w.agent.id, opened.id).await.unwrap();
    w.until_free(w.agent.id).await;
    let text = log.lines("").join("\n");
    assert!(!text.contains("sk-test-0123456789"), "a value was logged");
    assert!(!text.contains("/path/to/secret"), "a folder was logged");
    assert!(
        !log.lines("a CLI opened").is_empty(),
        "the open was not logged"
    );
}
