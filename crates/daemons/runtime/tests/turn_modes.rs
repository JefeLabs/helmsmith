//! A message's mode, through an agent service whose turns run through the real `Programs`
//! harness over the embedded plugins: `claude` is the tree's `fake-claude`, found in the test's
//! own folder, and no other program is found or run.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use helmsmith_contracts::agent::{Harness, TurnRefusal, TurnSignal};
use helmsmith_plugin_host::{CommandFinder, StaticSecrets};
use helmsmith_programs_service::ProgramService;
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentPatch, AgentProgram, AgentState, Effort, Role, TurnMode,
    EFFORT_UNSUPPORTED, KEY_SOURCE_NOTICE, MODE_UNSUPPORTED, SETTINGS_KEY_NOTICE,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::program::HoldReason;
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::agents::rows::messages::MessageRows;
use helmsmith_runtime::events::{DeltaHub, EventBus};
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::{embedded_plugins, ManagerConfig, PluginManager};
use helmsmith_runtime::programs::Programs;
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::secrets::{AgentEnv, AgentEnvSource, GitCredential};
use helmsmith_runtime::service::{AgentService, AgentServiceConfig, ServiceError};
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;
use tempfile::TempDir;

/// Upper bound for anything the tests wait on; only guards against a hang.
const WAIT: Duration = Duration::from_secs(10);
/// What Claude Code says of an option it does not know, as the refused Ask turns print it.
const REFUSED_TOOLS: &str = "error: unknown option '--tools'";

struct Mx {
    tmp: TempDir,
    store: Store,
    bus: EventBus,
    programs: ProgramService,
    svc: AgentService,
}

/// The agents' source, standing in for the sign-in service: an empty environment, and the
/// signal of each turn it was told of, in order.
#[derive(Default)]
struct Noted(Mutex<Vec<TurnSignal>>);

impl Noted {
    fn signals(&self) -> Vec<TurnSignal> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[async_trait]
impl AgentEnvSource for Noted {
    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        Ok(AgentEnv::default())
    }

    async fn note_turn(&self, _program: AgentProgram, signal: TurnSignal) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(signal);
    }
}

/// The service, with `claude` a wrapper that gives `fake-claude` its version, the hello
/// transcript, an args file, a control folder and, when given, a line on stderr. Given
/// `--plugin-dir`, the wrapper makes the empty data folder Claude Code makes for a pack.
async fn fixture(stderr: Option<&str>) -> Mx {
    fixture_with(stderr, None).await
}

/// As [`fixture`], with `agent_env` as the agents' source.
async fn fixture_with(stderr: Option<&str>, agent_env: Option<Arc<dyn AgentEnvSource>>) -> Mx {
    fixture_at("2.1.332", stderr, agent_env).await
}

/// As [`fixture_with`], `fake-claude` saying it is `version`.
async fn fixture_at(
    version: &str,
    stderr: Option<&str>,
    agent_env: Option<Arc<dyn AgentEnvSource>>,
) -> Mx {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("no store: {e}"));
    let bus = EventBus::new(256);
    let tasks = TaskScope::new();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    paths
        .ensure_dirs()
        .unwrap_or_else(|e| panic!("no home: {e}"));
    let program_bin = tmp.path().join("program-bin");
    let control = tmp.path().join("control");
    for dir in [&program_bin, &control] {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("no folder: {e}"));
    }
    let stderr = stderr
        .map(|line| format!("export FAKE_CLAUDE_STDERR=\"{line}\"\n"))
        .unwrap_or_default();
    let wrapper = format!(
        "export FAKE_CLAUDE_VERSION='{version} (Claude Code)'\n\
         export FAKE_CLAUDE_FIXTURE='{}'\n\
         export FAKE_CLAUDE_ARGS_FILE='{}'\n\
         export FAKE_CLAUDE_CONTROL_DIR='{}'\n\
         case \" $* \" in *\" --plugin-dir \"*)\n\
           mkdir -p \"$CLAUDE_CONFIG_DIR/plugins/data/shop-pack-inline\" \
           && : > \"$CLAUDE_CONFIG_DIR/plugins/made\";;\n\
         esac\n\
         {stderr}exec '{}' \"$@\"",
        helmsmith_test_support::claude_fixture().display(),
        tmp.path().join("args").display(),
        control.display(),
        helmsmith_test_support::fake_claude().display()
    );
    helmsmith_test_support::shell_script(&program_bin.join("claude"), &wrapper);
    let plugins = PluginManager::start(
        store.clone(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        ManagerConfig {
            commands: CommandFinder::new(vec![program_bin]),
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap_or_else(|e| panic!("no plugin manager: {e}"));
    let programs = ProgramService::new(plugins);
    let harness: Arc<dyn Harness> = Arc::new(Programs::new(programs.clone(), tasks.clone()));
    let svc = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: DeltaHub::new(),
        harness,
        paths: paths.clone(),
        quiet_after: Duration::from_secs(3600),
        tasks,
        repo_coord: RepoCoordinator::new(store.clone(), paths, repository_users(&store)),
        limits: None,
        programs: Some(programs.clone()),
        agent_env,
    });
    Mx {
        tmp,
        store,
        bus,
        programs,
        svc,
    }
}

impl Mx {
    /// A Claude Code agent of a git repository of the test's own.
    async fn claude_agent(&self) -> Agent {
        let dir = self.tmp.path().join("alpha");
        common::init_repo(&dir);
        let repo = self
            .svc
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("the repository was not added: {e}"));
        self.svc
            .create_agent(repo.id)
            .await
            .unwrap_or_else(|e| panic!("the agent was not made: {e}"))
    }

    fn args_file(&self) -> PathBuf {
        self.tmp.path().join("args")
    }

    fn args(&self) -> Vec<String> {
        std::fs::read_to_string(self.args_file())
            .unwrap_or_else(|e| panic!("fake-claude never ran: {e}"))
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// What the next runs of fake-claude read from the control folder (`exit`, `fixture`);
    /// `None` takes the file away.
    fn control(&self, name: &str, value: Option<&str>) {
        let file = self.tmp.path().join("control").join(name);
        match value {
            Some(value) => {
                std::fs::write(&file, value).unwrap_or_else(|e| panic!("no control file: {e}"))
            }
            None => {
                if file.exists() {
                    std::fs::remove_file(&file).unwrap_or_else(|e| panic!("not removed: {e}"));
                }
            }
        }
    }

    /// Why Claude Code is held, as the programs status says; `None` while it is not.
    async fn claude_hold(&self) -> Option<HoldReason> {
        let status = self.programs.status().await;
        status
            .programs
            .iter()
            .find(|p| p.program == AgentProgram::ClaudeCode)
            .unwrap_or_else(|| panic!("no Claude Code in the status"))
            .hold
            .as_ref()
            .map(|hold| hold.reason)
    }

    async fn messages(&self, id: AgentId) -> Vec<(Role, String, Option<TurnMode>)> {
        self.store
            .list_messages(id, 0, 1000)
            .await
            .unwrap_or_else(|e| panic!("no messages: {e}"))
            .into_iter()
            .map(|m| (m.role, m.text, m.mode))
            .collect()
    }

    /// Sends `text` in `mode` and waits for the turn's end state.
    async fn say(&self, id: AgentId, text: &str, mode: TurnMode) -> AgentState {
        let mut rx = self
            .bus
            .subscribe(None)
            .unwrap_or_else(|e| panic!("no events: {e}"))
            .live;
        self.svc
            .send_message_as(id, text.into(), mode)
            .await
            .unwrap_or_else(|e| panic!("the message was refused: {e}"));
        turn_end(&mut rx, id).await
    }
}

async fn turn_end(rx: &mut tokio::sync::broadcast::Receiver<Event>, id: AgentId) -> AgentState {
    tokio::time::timeout(WAIT, async {
        loop {
            match rx.recv().await {
                Ok(Event {
                    kind: EventKind::AgentUpdated(agent),
                    ..
                }) if agent.id == id
                    && matches!(agent.state, AgentState::Done | AgentState::Dead) =>
                {
                    return agent.state;
                }
                Ok(_) => {}
                Err(e) => panic!("the events ended: {e}"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the turn did not end in time"))
}

fn fixture_file(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .display()
        .to_string()
}

#[tokio::test]
async fn a_mode_the_program_does_not_declare_is_refused_and_nothing_is_kept() {
    let mx = fixture(None).await;
    let host = mx.claude_agent().await;
    // This fixture's program service is given no folders of agy's, so a new
    // agy agent would be refused: one is stored as it is.
    let agy = Agent {
        id: AgentId::new(),
        name: format!("{}-agy", host.name),
        program: AgentProgram::Agy,
        ..host
    };
    mx.store
        .insert_agent(&agy)
        .await
        .unwrap_or_else(|e| panic!("the agy agent was not stored: {e}"));

    let refused = mx
        .svc
        .send_message_as(agy.id, "hi".into(), TurnMode::Ask)
        .await
        .err();
    let Some(refused) = refused else {
        panic!("an Ask message to an agy agent was taken");
    };
    assert!(
        matches!(refused, ServiceError::ModeUnsupported),
        "{refused}"
    );
    assert_eq!(
        (
            refused.status_and_code().0.as_u16(),
            refused.status_and_code().1
        ),
        (400, "mode_unsupported")
    );
    assert_eq!(refused.to_string(), MODE_UNSUPPORTED);
    assert!(mx.messages(agy.id).await.is_empty(), "nothing was kept");
    assert!(!mx.args_file().exists(), "fake-claude never ran a turn");
    assert!(!mx.svc.turn_in_flight(agy.id));
}

#[tokio::test]
async fn an_effort_for_a_program_without_levels_is_refused() {
    let mx = fixture(None).await;
    let host = mx.claude_agent().await;
    // This fixture's program service is given no folders of agy's, so a new
    // agy agent would be refused: one is stored as it is.
    let agy = Agent {
        id: AgentId::new(),
        name: format!("{}-agy", host.name),
        program: AgentProgram::Agy,
        ..host.clone()
    };
    mx.store
        .insert_agent(&agy)
        .await
        .unwrap_or_else(|e| panic!("the agy agent was not stored: {e}"));
    async fn stored(mx: &Mx, id: AgentId) -> Agent {
        mx.store
            .get_agent(id)
            .await
            .unwrap_or_else(|e| panic!("no agent: {e}"))
            .unwrap_or_else(|| panic!("the agent is gone"))
    }
    let before = stored(&mx, agy.id).await;

    let high = AgentPatch {
        effort: Some(Some(Effort::High)),
        ..AgentPatch::default()
    };
    let Err(refused) = mx.svc.update_agent(agy.id, high.clone()).await else {
        panic!("a thinking level for an agy agent was taken");
    };
    assert_eq!(
        (
            refused.status_and_code().0.as_u16(),
            refused.status_and_code().1
        ),
        (400, "effort_unsupported")
    );
    assert_eq!(refused.to_string(), EFFORT_UNSUPPORTED);
    assert_eq!(stored(&mx, agy.id).await, before, "nothing changed");

    // A model that is not a model name is refused first.
    let both_bad = AgentPatch {
        model: Some(Some("-x".into())),
        ..high.clone()
    };
    let Err(refused) = mx.svc.update_agent(agy.id, both_bad).await else {
        panic!("a bad model with a thinking level for agy was taken");
    };
    assert_eq!(
        (
            refused.status_and_code().0.as_u16(),
            refused.status_and_code().1
        ),
        (400, "invalid_model"),
        "the model is refused before the thinking level"
    );
    assert_eq!(stored(&mx, agy.id).await, before, "nothing changed");

    // `null` is no thinking level, and a model is any program's: both are taken.
    let model_only = AgentPatch {
        model: Some(Some("gemini-4-carbon-medium".into())),
        effort: Some(None),
    };
    let agy = mx
        .svc
        .update_agent(agy.id, model_only)
        .await
        .unwrap_or_else(|e| panic!("the agy agent's model was refused: {e}"));
    assert_eq!(
        (agy.model.as_deref(), agy.effort),
        (Some("gemini-4-carbon-medium"), None)
    );

    // Claude Code lists its levels: the same patch is taken.
    let claude = mx
        .svc
        .update_agent(host.id, high)
        .await
        .unwrap_or_else(|e| panic!("Claude Code's thinking level was refused: {e}"));
    assert_eq!(claude.effort, Some(Effort::High));
}

#[tokio::test]
async fn a_refused_mode_is_logged_by_its_code_and_its_word() {
    let logs = common::logs::logs();
    let mx = fixture(None).await;
    let host = mx.claude_agent().await;
    let agy = Agent {
        id: AgentId::new(),
        name: format!("{}-agy", host.name),
        program: AgentProgram::Agy,
        ..host
    };
    mx.store
        .insert_agent(&agy)
        .await
        .unwrap_or_else(|e| panic!("the agy agent was not stored: {e}"));

    let refused = mx
        .svc
        .send_message_as(agy.id, "hi".into(), TurnMode::Plan)
        .await;
    assert!(refused.is_err(), "a Plan message to an agy agent was taken");
    let lines = logs.lines_with(&[&agy.id.to_string()]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let line = &lines[0];
    for wanted in ["DEBUG", "mode_unsupported", "plan"] {
        assert!(line.contains(wanted), "{wanted} not in {line}");
    }
    assert!(!line.contains(MODE_UNSUPPORTED), "the sentence in {line}");
}

#[tokio::test]
async fn an_ask_message_runs_ask_s_line() {
    let mx = fixture(None).await;
    let agent = mx.claude_agent().await;
    let state = mx.say(agent.id, "hi", TurnMode::Ask).await;
    assert_eq!(state, AgentState::Done);
    let args = mx.args();
    assert!(args.iter().any(|a| a == "--tools"), "{args:?}");
    assert!(args.iter().any(|a| a == "Read,Grep,Glob"), "{args:?}");
    assert!(
        !args.iter().any(|a| a == "--dangerously-skip-permissions"),
        "{args:?}"
    );
    assert_eq!(
        mx.messages(agent.id).await[0],
        (Role::User, "hi".to_string(), Some(TurnMode::Ask))
    );
}

#[tokio::test]
async fn two_refused_ask_turns_never_hold_claude_code() {
    let mx = fixture(Some(REFUSED_TOOLS)).await;
    let agent = mx.claude_agent().await;
    // A refusal prints nothing on stdout and exits 1.
    let empty = mx.tmp.path().join("empty.jsonl");
    std::fs::write(&empty, "").unwrap_or_else(|e| panic!("no empty transcript: {e}"));
    mx.control("exit", Some("1"));
    mx.control("fixture", Some(&empty.display().to_string()));
    for _ in 0..2 {
        assert_eq!(
            mx.say(agent.id, "look", TurnMode::Ask).await,
            AgentState::Dead
        );
    }
    let status = mx.programs.status().await;
    let claude = status
        .programs
        .iter()
        .find(|p| p.program == AgentProgram::ClaudeCode)
        .unwrap_or_else(|| panic!("no Claude Code in the status"));
    assert_eq!(claude.hold, None, "two refused options hold nothing");

    mx.control("exit", None);
    mx.control("fixture", None);
    assert_eq!(
        mx.say(agent.id, "go", TurnMode::Agent).await,
        AgentState::Done
    );
    let args = mx.args();
    assert!(
        args.iter().any(|a| a == "--dangerously-skip-permissions"),
        "{args:?}"
    );
}

#[tokio::test]
async fn the_key_source_notice_from_fake_init_lines() {
    let mx = fixture(None).await;
    let agent = mx.claude_agent().await;
    mx.control(
        "fixture",
        Some(&fixture_file("claude_stream_api_key_helper.jsonl")),
    );
    assert_eq!(
        mx.say(agent.id, "go", TurnMode::Agent).await,
        AgentState::Done
    );
    // `apiKeySource: none`.
    mx.control("fixture", Some(&fixture_file("claude_stream_hello.jsonl")));
    assert_eq!(
        mx.say(agent.id, "look", TurnMode::Ask).await,
        AgentState::Done
    );
    let messages = mx.messages(agent.id).await;
    let roles: Vec<Role> = messages.iter().map(|m| m.0).collect();
    assert_eq!(
        roles,
        [
            Role::User,
            Role::Assistant,
            Role::User,
            Role::Assistant,
            Role::Tool
        ],
        "{messages:?}"
    );
    assert_eq!(messages[3].1, "Hi! How can I help you today?");
    assert_eq!(
        messages[4].1, KEY_SOURCE_NOTICE,
        "after the Ask turn's reply, a notice part"
    );
    assert_eq!(messages[4].2, None);
}

#[tokio::test]
async fn an_ask_or_plan_turn_without_a_sign_in_holds_nothing_and_tells_the_sign_ins_nothing() {
    for mode in [TurnMode::Ask, TurnMode::Plan] {
        let noted = Arc::new(Noted::default());
        let mx = fixture_with(None, Some(noted.clone())).await;
        let agent = mx.claude_agent().await;
        mx.control(
            "fixture",
            Some(&fixture_file("claude_stream_not_signed_in.jsonl")),
        );
        // Twice: neither one refusal nor two runs that failed before they began hold it.
        for _ in 0..2 {
            assert_eq!(
                mx.say(agent.id, "look", mode).await,
                AgentState::Dead,
                "{mode:?}"
            );
        }
        assert_eq!(
            mx.claude_hold().await,
            None,
            "a {mode:?} turn held Claude Code"
        );
        let signals = noted.signals();
        assert!(
            signals.is_empty(),
            "{mode:?}: the sign-ins were told: {signals:?}"
        );
        // The chat's own end of each turn says why it failed, in the program's words. A new
        // agent's first such turn, with no Agent turn before it, then says the reason once;
        // the second says nothing more.
        let messages = mx.messages(agent.id).await;
        let roles: Vec<Role> = messages.iter().map(|m| m.0).collect();
        assert_eq!(
            roles,
            [
                Role::User,
                Role::Assistant,
                Role::Tool,
                Role::User,
                Role::Assistant
            ],
            "{mode:?}: {messages:?}"
        );
        for failed in [1, 4] {
            assert!(
                messages[failed]
                    .1
                    .ends_with("Not logged in · Please run /login"),
                "{mode:?}: {messages:?}"
            );
        }
        assert_eq!(
            (messages[2].1.as_str(), messages[2].2),
            (SETTINGS_KEY_NOTICE, None),
            "{mode:?}: after the first turn's failure, the reason alone"
        );
        assert!(
            !messages.iter().any(|m| m.1 == KEY_SOURCE_NOTICE),
            "{mode:?}: a turn that never signed in said it signed in another way"
        );

        // An Agent turn after them is as it was: its message and its reply, nothing more.
        mx.control("fixture", None);
        assert_eq!(
            mx.say(agent.id, "go", TurnMode::Agent).await,
            AgentState::Done,
            "{mode:?}"
        );
        let after: Vec<(Role, String)> = mx.messages(agent.id).await[5..]
            .iter()
            .map(|m| (m.0, m.1.clone()))
            .collect();
        assert_eq!(
            after,
            [
                (Role::User, "go".to_string()),
                (Role::Assistant, "Hi! How can I help you today?".to_string())
            ],
            "{mode:?}"
        );
        assert_eq!(
            noted.signals().len(),
            1,
            "{mode:?}: the Agent turn told the sign-ins"
        );
    }
}

/// The recorded stream with no sign-in, its init line written to name `apiKeySource: none`.
fn signed_out_stream(mx: &Mx) -> String {
    let recorded = std::fs::read_to_string(fixture_file("claude_stream_not_signed_in.jsonl"))
        .unwrap_or_else(|e| panic!("no recorded stream: {e}"));
    let init = r#"{"type":"system","subtype":"init","#;
    assert!(recorded.starts_with(init), "the stream's first line moved");
    let written = recorded.replacen(init, &format!(r#"{init}"apiKeySource":"none","#), 1);
    let signed_out = mx.tmp.path().join("signed-out.jsonl");
    std::fs::write(&signed_out, written).unwrap_or_else(|e| panic!("not written: {e}"));
    signed_out.display().to_string()
}

#[tokio::test]
async fn an_ask_or_plan_turn_without_a_sign_in_after_signed_in_agent_turns_says_only_why() {
    let mx = fixture(None).await;
    let agent = mx.claude_agent().await;
    mx.control(
        "fixture",
        Some(&fixture_file("claude_stream_api_key_helper.jsonl")),
    );
    assert_eq!(
        mx.say(agent.id, "go", TurnMode::Agent).await,
        AgentState::Done
    );
    // The recorded stream, whose init line names no key source.
    mx.control(
        "fixture",
        Some(&fixture_file("claude_stream_not_signed_in.jsonl")),
    );
    assert_eq!(
        mx.say(agent.id, "look", TurnMode::Ask).await,
        AgentState::Dead
    );
    let messages = mx.messages(agent.id).await;
    let roles: Vec<Role> = messages.iter().map(|m| m.0).collect();
    assert_eq!(
        roles,
        [
            Role::User,
            Role::Assistant,
            Role::User,
            Role::Assistant,
            Role::Tool
        ],
        "{messages:?}"
    );
    assert!(
        messages[3].1.ends_with("Not logged in · Please run /login"),
        "{messages:?}"
    );
    assert_eq!(
        (messages[4].1.as_str(), messages[4].2),
        (SETTINGS_KEY_NOTICE, None),
        "after the turn's failure, the reason alone"
    );

    // Once for the Agent turns' source: a Plan turn whose init line names `none` adds its
    // failure only.
    mx.control("fixture", Some(&signed_out_stream(&mx)));
    assert_eq!(
        mx.say(agent.id, "plan", TurnMode::Plan).await,
        AgentState::Dead
    );
    let messages = mx.messages(agent.id).await;
    assert_eq!(messages.len(), 7, "{messages:?}");
    assert!(
        messages[6].1.ends_with("Not logged in · Please run /login"),
        "{messages:?}"
    );
    assert_eq!(
        messages
            .iter()
            .filter(|m| m.1 == SETTINGS_KEY_NOTICE)
            .count(),
        1,
        "{messages:?}"
    );
    assert!(
        !messages.iter().any(|m| m.1 == KEY_SOURCE_NOTICE),
        "a turn that never signed in said it signed in another way: {messages:?}"
    );
}

#[tokio::test]
async fn an_agent_turn_without_a_sign_in_still_holds_claude_code() {
    let noted = Arc::new(Noted::default());
    let mx = fixture_with(None, Some(noted.clone())).await;
    let agent = mx.claude_agent().await;
    mx.control(
        "fixture",
        Some(&fixture_file("claude_stream_not_signed_in.jsonl")),
    );
    assert_eq!(
        mx.say(agent.id, "go", TurnMode::Agent).await,
        AgentState::Dead
    );
    assert_eq!(mx.claude_hold().await, Some(HoldReason::Refused));
    let refusals: Vec<Option<TurnRefusal>> = noted
        .signals()
        .iter()
        .map(|signal| signal.refusal)
        .collect();
    assert_eq!(refusals, [Some(TurnRefusal::Refused)]);
    let refused = mx
        .svc
        .send_message_as(agent.id, "again".into(), TurnMode::Agent)
        .await
        .err();
    let Some(refused) = refused else {
        panic!("a message to a held program was taken");
    };
    assert_eq!(refused.status_and_code().1, "program_held", "{refused}");
}

/// The agents' source giving each turn `CLAUDE_CONFIG_DIR`, a folder of the test's own.
struct ConfigDir(PathBuf);

#[async_trait]
impl AgentEnvSource for ConfigDir {
    async fn container_git(&self) -> Result<Option<GitCredential>, String> {
        Ok(None)
    }

    async fn container_git_host(&self) -> Option<String> {
        None
    }

    async fn agent_env(&self) -> Result<AgentEnv, String> {
        Ok(AgentEnv::new(vec![(
            "CLAUDE_CONFIG_DIR".to_owned(),
            helmsmith_plugin_host::Secret::new(self.0.to_string_lossy().into_owned()),
        )]))
    }
}

/// A host Plan turn of Claude Code at 2.1.348 with one pack ready is pointed at the pack, runs
/// with hooks off and no server of its own, and the empty data folder it made is gone once it
/// ended; an Ask turn runs with hooks off and no pack.
#[tokio::test]
async fn plan_turns_get_the_packs_and_hooks_off() {
    use helmsmith_protocol::skill_packs::{AddressRule, SkillPackChoice, SkillPackPin};
    use helmsmith_runtime::skill_packs::{SkillPacksConfig, SkillPacksService, MAX_PACK_BYTES};
    let config_dir = TempDir::new().unwrap_or_else(|e| panic!("no folder: {e}"));
    let data = config_dir.path().join("plugins").join("data");
    std::fs::create_dir_all(data.join("kept-inline"))
        .unwrap_or_else(|e| panic!("no data folder: {e}"));
    let source: Arc<dyn AgentEnvSource> = Arc::new(ConfigDir(config_dir.path().to_owned()));
    let mx = fixture_at("2.1.348", None, Some(source)).await;
    let paths = Paths {
        home: mx.tmp.path().join("home"),
    };
    let config = || SkillPacksConfig {
        store: mx.store.clone(),
        paths: paths.clone(),
        bus: mx.bus.clone(),
        tasks: TaskScope::new(),
        catalogue: Vec::new(),
        rule: AddressRule::HttpsOnly,
        fetch_within: Duration::from_secs(120),
        max_bytes: MAX_PACK_BYTES,
    };
    let commit = "1".repeat(40);
    let packs = SkillPacksService::open(config())
        .await
        .unwrap_or_else(|e| panic!("no skill packs: {e}"));
    packs
        .put(vec![SkillPackChoice {
            pin: SkillPackPin {
                pack: "shop-pack".to_owned(),
                address: "https://git.example/shop/pack.git".to_owned(),
                version: "1.0.0".to_owned(),
                commit: commit.clone(),
            },
            on: true,
        }])
        .await
        .unwrap_or_else(|e| panic!("the list was not kept: {e}"));
    sqlx::query(
        "UPDATE skill_packs SET answer = 'fetch', answered_commit = commit_id, \
         fetched_commit = commit_id",
    )
    .execute(mx.store.writer())
    .await
    .unwrap_or_else(|e| panic!("not marked fetched: {e}"));
    let folder = paths.skill_packs_dir().join("shop-pack").join(&commit);
    // A manifest that declares no server, as the default packs' do: a Plan turn takes it.
    std::fs::create_dir_all(folder.join(".claude-plugin"))
        .unwrap_or_else(|e| panic!("no pack folder: {e}"));
    std::fs::write(
        folder.join(".claude-plugin/plugin.json"),
        r#"{"name":"shop-pack"}"#,
    )
    .unwrap_or_else(|e| panic!("no manifest: {e}"));
    let packs = SkillPacksService::open(config())
        .await
        .unwrap_or_else(|e| panic!("no skill packs: {e}"));
    mx.svc.set_skill_packs(Some(packs));
    let agent = mx.claude_agent().await;
    let hooks_off = ["--settings", r#"{"disableAllHooks":true}"#];

    assert_eq!(
        mx.say(agent.id, "plan", TurnMode::Plan).await,
        AgentState::Done
    );
    let args = mx.args();
    let folder = folder.to_string_lossy().into_owned();
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--plugin-dir", folder.as_str()]),
        "{args:?}"
    );
    assert!(args.windows(2).any(|pair| pair == hooks_off), "{args:?}");
    assert!(args.iter().any(|a| a == "--strict-mcp-config"), "{args:?}");
    // The folder the turn made goes once the program is reaped; the one there before stays.
    assert!(
        config_dir.path().join("plugins").join("made").exists(),
        "the stand-in never made the pack's data folder"
    );
    let made = data.join("shop-pack-inline");
    tokio::time::timeout(WAIT, async {
        while made.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the pack's empty data folder was left"));
    assert!(data.join("kept-inline").is_dir());

    assert_eq!(
        mx.say(agent.id, "ask", TurnMode::Ask).await,
        AgentState::Done
    );
    let args = mx.args();
    assert!(args.windows(2).any(|pair| pair == hooks_off), "{args:?}");
    assert!(!args.iter().any(|a| a == "--plugin-dir"), "{args:?}");
}
