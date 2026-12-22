//! An agent program's state from its plugin's, and the one function that
//! names the file a run runs.
//!
//! Every program here is a script a test writes into its own temporary
//! folder, the only place the manager's `CommandFinder` looks: no real
//! `claude`, `agy`, `codex`, `mise` or other installed program is found or
//! run.
#![cfg(unix)]

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use futures::stream::BoxStream;
use futures::StreamExt;
use helmsmith_agent_agy::agy::{AgyCredential, AgyFolders};
use helmsmith_contracts::agent::{
    ContainerRun, Harness, HarnessError, HarnessEvent, PlanRunAnswer, Refusal, StructuredRequest,
    TurnCopies, TurnPlace, TurnRequest,
};
use helmsmith_plugin_host::{
    CallError, CallHandle, CommandFinder, CommandOverride, OverrideTo, PluginRuntime, Secret,
    StaticSecrets,
};
use helmsmith_plugin_protocol::{
    HostMode, Manifest, SyncPage, SyncRequest, EFFORT_WORDS, MODE_WORDS,
};
use helmsmith_programs_service::{
    not_shown_to_polish, unknown_version_sentence, MissingWhy, ProgramService, Unusable,
};
use helmsmith_protocol::agent::{
    AgentProgram, Effort, TurnMode, MODE_UNSUPPORTED, REFUSES_FOR, USABLE_FOR,
};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::limits::{PlanNote, PlanWindow};
use helmsmith_protocol::plugin::AGENT_COMMAND_LOOKED_UP;
use helmsmith_protocol::program::{
    GitState, HoldReason, ProgramState, ProgramStatus, ProgramsStatus,
};
use helmsmith_protocol::secrets::{PointerInput, CLAUDE_CODE_SIGN_IN_VARIABLES};
use helmsmith_protocol::sign_ins::{SignIn, SignInChoice, SignInState};
use helmsmith_runtime::agents::rows::agents::{isolation_agents, sign_in_agents};
use helmsmith_runtime::engine::call::remove_one;
use helmsmith_runtime::engine::container::{InFlight, Labels, Limits};
use helmsmith_runtime::engine::lookup::EngineLookup;
use helmsmith_runtime::engine::ContainerEngine;
use helmsmith_runtime::events::EventBus;
use helmsmith_runtime::limits::rows::limits::LimitRows;
use helmsmith_runtime::limits::{FixedClock, LimitsMonitor, ScriptedProbe, WallClock};
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::{
    embedded_plugins, LoadedPlugin, ManagerConfig, Origin, PluginBackend, PluginManager,
    AGY_PLUGIN_ID,
};
use helmsmith_runtime::program_hold::{HoldRecord, RunEnd};
use helmsmith_runtime::programs::Programs;
use helmsmith_runtime::repositories::rows::repos::repo_folders;
use helmsmith_runtime::secrets::{AgentEnv, SecretsService};
use helmsmith_runtime::sign_ins::agy::{
    ADC_ASSIGNED, KEY_ASSIGNED, PLAN_PINNED, PLAN_REFUSED, PLAN_UNREAD,
};
use helmsmith_runtime::sign_ins::assignment::{under, Assignment, Origin as HoldOrigin};
use helmsmith_runtime::sign_ins::record::SignInsRecord;
use helmsmith_runtime::sign_ins::schedule::RECENT;
use helmsmith_runtime::sign_ins::sources::DaemonSources;
use helmsmith_runtime::sign_ins::{Checked, SignInOptions, SignInService, SignInSources};
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;
use helmsmith_test_support::{agy_fixture, fake_agy, shell_script, FakeDocker};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

// ---------------------------------------------------------------------------
// Environment

/// A runtime that answers every sync with a contract error: no plugin here
/// is meant to sync.
struct Refusing;

#[async_trait]
impl PluginRuntime for Refusing {
    fn mode(&self) -> HostMode {
        HostMode::InProcess
    }

    async fn sync(&self, _call: CallHandle, _req: SyncRequest) -> Result<SyncPage, CallError> {
        Err(CallError::Contract {
            message: "these tests never sync".into(),
        })
    }
}

/// A manager over `plugins`, with a fresh in-memory store, no secrets and
/// `finder` for its commands.
async fn manager_of(plugins: Vec<LoadedPlugin>, finder: CommandFinder) -> PluginManager {
    PluginManager::start(
        Store::open_in_memory().await.unwrap(),
        EventBus::new(256),
        Arc::new(StaticSecrets(Default::default())),
        plugins,
        ManagerConfig {
            commands: finder,
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap()
}

/// A manager over the embedded plugins.
async fn manager(finder: CommandFinder) -> PluginManager {
    manager_of(embedded_plugins(), finder).await
}

/// The built-in plugin of the manifest `text`, with a [`Refusing`] runtime
/// and no icons or notes.
fn builtin(text: &str) -> LoadedPlugin {
    LoadedPlugin {
        manifest: Manifest::parse(text).unwrap(),
        origin: Origin::Builtin,
        backend: Ok(PluginBackend::Code(Arc::new(Refusing))),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}

/// A made-up agent provider: one command `<id>-cli` (label `<id> CLI`,
/// `min_version = "1.0.0"`), `[provides.agent]` naming `variables` and
/// `folder`, and a binding to `adapter`.
fn agent(id: &str, adapter: &str, variables: &[&str], folder: Option<&str>) -> String {
    let vars = variables
        .iter()
        .map(|v| format!("\"{v}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let folder = folder
        .map(|f| format!("sign_in_folder = \"{f}\"\n"))
        .unwrap_or_default();
    format!(
        "id = \"{id}\"\nname = \"Agent {id}\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\n\
         [[commands]]\nname = \"{id}-cli\"\nlabel = \"{id} CLI\"\nmin_version = \"1.0.0\"\n\n\
         [provides.agent]\nsign_in_variables = [{vars}]\n{folder}\n\
         [provides.agent.command]\nadapter = \"{adapter}\"\ncommand = \"{id}-cli\"\n"
    )
}

/// A made-up built-in agent provider `id` bound to `adapter`; its sign-in
/// variable is `<ID>_KEY`.
fn provider(id: &str, adapter: &str) -> LoadedPlugin {
    let key = format!("{}_KEY", id.to_uppercase());
    builtin(&agent(id, adapter, &[&key], None))
}

/// Captured log output.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Logs {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Everything this test binary logs, from every test. Global on purpose: a
/// subscriber set for one thread misses events whose call site another
/// test's thread reached first (tracing caches the interest per call site).
/// Shared by every test, so a test asserts only that a line of its own is
/// there, never that a line is absent from the whole log.
fn logs() -> &'static Logs {
    static LOGS: std::sync::OnceLock<Logs> = std::sync::OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
        logs
    })
}

/// Writes an executable stand-in `name` into `bin` (over an older one):
/// `--version` prints `version_line` and appends `version` to
/// `<bin>/<name>.runs`; anything else appends `run`.
fn stand_in(bin: &Path, name: &str, version_line: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = bin.join(name);
    let runs = bin.join(format!("{name}.runs"));
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo version >> '{runs}'\n  echo '{version_line}'\nelse\n  echo run >> '{runs}'\nfi\n",
        runs = runs.display(),
    );
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// What the stand-in `name` of `bin` was asked, one word per run, in order;
/// none when it never ran.
fn runs_of(bin: &Path, name: &str) -> Vec<String> {
    std::fs::read_to_string(bin.join(format!("{name}.runs")))
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Keeps a paused tokio clock still while held: tokio does not auto-advance
/// it while a blocking task runs, so it moves only when a test calls
/// `advance`.
struct Frozen {
    _release: std::sync::mpsc::Sender<()>,
}

fn freeze() -> Frozen {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || {
        let _ = rx.recv();
    });
    Frozen { _release: tx }
}

// ---------------------------------------------------------------------------
// The states

#[tokio::test]
async fn a_program_found_and_new_enough_runs_the_file_found() {
    let bin = TempDir::new().unwrap();
    let claude = stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    let run = programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    assert_eq!(
        (run.file, run.version),
        (claude, Some(semver::Version::new(2, 1, 332)))
    );
    assert_eq!((run.fixed_env, run.default_model), (vec![], None));
    let rule = run.rules.rule(AgentProgram::ClaudeCode).unwrap();
    assert_eq!(
        rule.variables,
        CLAUDE_CODE_SIGN_IN_VARIABLES.map(String::from).to_vec()
    );
    assert_eq!(
        run.rules.program_of("CODEX_HOME"),
        Some(AgentProgram::Codex)
    );
    assert_eq!(
        run.rules.program_of("GEMINI_API_KEY"),
        Some(AgentProgram::Agy)
    );
    // Trusted a minute: a second run checks nothing.
    programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    assert_eq!(runs_of(bin.path(), "claude"), ["version"]);
}

#[tokio::test]
async fn each_state_refuses_with_its_sentence() {
    let bin = TempDir::new().unwrap();
    let finder = || CommandFinder::new(vec![bin.path().into()]);
    let refused = |finder: CommandFinder| async move {
        ProgramService::new(manager(finder).await)
            .runnable(AgentProgram::ClaudeCode)
            .await
            .unwrap_err()
    };
    // missing, looked up by name, installable
    let missing = refused(finder()).await;
    assert_eq!(missing.for_message(), "Claude Code is not installed on this runtime: no claude where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.");
    assert_eq!(missing.for_start(), missing.for_message());
    // a flag's file that is not there
    let gone = bin.path().join("nothing");
    let flagged = refused(finder().with_override(
        "claude",
        CommandOverride {
            flag: "--claude-bin".into(),
            to: OverrideTo::Path(gone.clone()),
        },
    ))
    .await;
    assert_eq!(flagged.for_message(), format!("Claude Code is not installed on this runtime: nothing can run at {}, which the daemon was given with --claude-bin. Install it there, then Check again in Settings, Agent defaults.", gone.display()));
    // a flag's name that is not found: by hand
    let named = refused(finder().with_override(
        "claude",
        CommandOverride {
            flag: "--claude-bin".into(),
            to: OverrideTo::Name("claude-dev".into()),
        },
    ))
    .await;
    assert_eq!(named.for_message(), "Claude Code is not installed on this runtime: no claude-dev where the daemon looks for it. Install it there by hand (https://code.claude.com/docs/en/setup), then Check again in Settings, Agent defaults.");
    // too old
    stand_in(bin.path(), "claude", "2.1.330 (Claude Code)");
    let old = refused(finder()).await;
    assert_eq!(old.for_message(), "Claude Code 2.1.330 is older than 2.1.331, the oldest version Helmsmith works with. Update it on this runtime, then Check again in Settings, Agent defaults.");
    assert_eq!(old.for_polish(), old.for_message());
    // turned off
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let m = manager(finder()).await;
    m.set_enabled("claude-code", false).await.unwrap();
    let off = ProgramService::new(m)
        .runnable(AgentProgram::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(off.for_message(), "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.");
    assert_eq!(off.for_start(), "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled). The intent starts once the plugin is turned on.");
    assert_eq!(
        off.for_polish(),
        "Claude Code is turned off on this runtime (its plugin, claude-code, is disabled)."
    );
    assert_eq!(off.for_new_agent(), "Claude Code is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.");
    assert_eq!(
        runs_of(bin.path(), "claude"),
        ["version"],
        "only the old one ran: a turned-off program is not checked"
    );
}

#[tokio::test]
async fn a_command_with_no_install_url_and_no_mise_package_is_installed_by_hand() {
    // A made-up provider: its command has neither.
    let bin = TempDir::new().unwrap();
    let programs = ProgramService::new(
        manager_of(
            vec![provider("plain", "claude_code")],
            CommandFinder::new(vec![bin.path().into()]),
        )
        .await,
    );
    let refused = programs
        .runnable(AgentProgram::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        Unusable::Missing {
            program: AgentProgram::ClaudeCode,
            why: MissingWhy::NotFound {
                command: "plain-cli".into(),
                installable: false,
                install_url: None,
            },
        }
    );
    assert_eq!(refused.for_message(), "Claude Code is not installed on this runtime: no plain-cli where the daemon looks for it. Install it there by hand, then Check again in Settings, Agent defaults.");
}

#[tokio::test]
async fn agy_and_codex_are_unsupported_and_never_run() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "agy", "1.5.18");
    stand_in(bin.path(), "codex", "codex-cli 0.151.0");
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    for (program, sentence) in [
        (AgentProgram::Agy, "This daemon cannot run agy yet."),
        (AgentProgram::Codex, "This daemon cannot run Codex yet."),
    ] {
        let refused = programs.runnable(program).await.unwrap_err();
        assert_eq!(
            (refused.for_message(), refused.for_polish()),
            (sentence.to_owned(), sentence.to_owned())
        );
    }
    assert!(runs_of(bin.path(), "agy").is_empty() && runs_of(bin.path(), "codex").is_empty());
}

#[tokio::test]
async fn a_program_refused_under_the_guard_says_no_check_time() {
    // agy and Codex are refused as unsupported, and under the guard nothing
    // of theirs is looked up: no check time either, as for Claude Code.
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let finder = CommandFinder::new(vec![bin.path().into()])
        .never_looked_up("agy")
        .never_looked_up("codex");
    let m = manager(finder).await;
    m.list().await; // a plugin list holds an answer for each plugin
    let service = ProgramService::new(m);
    let status = checked(&service, bin.path()).await;
    for program in &status.programs[1..] {
        assert_eq!(program.state, ProgramState::Unsupported);
        assert!(program.checked_at.is_none(), "{program:?}");
    }
    assert!(status.programs[0].checked_at.is_some());
}

#[tokio::test]
async fn under_the_guard_nothing_is_looked_up_or_run() {
    const GUARD: &str = "Claude Code does not run here: this daemon was started with HELMSMITH_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that variable for everything cargo runs). Start it with HELMSMITH_NO_PROGRAM_LOOKUP=0 to run Claude Code.";
    // The built-in provider: its sentence, and nothing run. No assertion on the log here.
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let guarded = CommandFinder::new(vec![bin.path().into()]).never_looked_up("claude");
    let refused = ProgramService::new(manager(guarded).await)
        .runnable(AgentProgram::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        Unusable::Missing {
            program: AgentProgram::ClaudeCode,
            why: MissingWhy::Guarded {
                flag: "--claude-bin"
            }
        }
    );
    assert_eq!(refused.for_message(), GUARD);
    assert_eq!(
        (
            refused.for_start(),
            refused.for_polish(),
            refused.for_new_agent()
        ),
        (GUARD.to_owned(), GUARD.to_owned(), GUARD.to_owned())
    );
    assert!(!refused.for_message().contains("not installed"));
    assert!(runs_of(bin.path(), "claude").is_empty(), "nothing ran");
    // "Nothing was looked up", by a line of this test's own: a made-up
    // provider of Claude Code's adapter, alone in its manager, whose id no
    // other test of this binary has.
    let logs = logs();
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "guarded-cli", "1.2.3");
    let finder = CommandFinder::new(vec![bin.path().into()]).never_looked_up("guarded-cli");
    let m = manager_of(vec![provider("guarded", "claude_code")], finder).await;
    let service = ProgramService::new(m.clone());
    for _ in 0..2 {
        assert_eq!(
            service
                .runnable(AgentProgram::ClaudeCode)
                .await
                .unwrap_err()
                .for_message(),
            GUARD
        );
    }
    m.list().await; // a status read under the guard
    assert!(runs_of(bin.path(), "guarded-cli").is_empty(), "nothing ran");
    assert!(
        !logs
            .text()
            .contains(&format!("{AGENT_COMMAND_LOOKED_UP} plugin=guarded")),
        "{}",
        logs.text()
    );
}

#[tokio::test]
async fn a_version_that_cannot_be_read_runs_with_one_warning() {
    // A made-up provider, so the warning counted is this test's own.
    let logs = logs();
    let bin = TempDir::new().unwrap();
    let file = stand_in(bin.path(), "mute-cli", "a build of its own");
    let programs = ProgramService::new(
        manager_of(
            vec![provider("mute", "claude_code")],
            CommandFinder::new(vec![bin.path().into()]),
        )
        .await,
    );
    for _ in 0..2 {
        let run = programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
        assert_eq!((run.file, run.version), (file.clone(), None));
    }
    assert_eq!(
        unknown_version_sentence(AgentProgram::ClaudeCode),
        "Claude Code did not say its version; Helmsmith runs it anyway."
    );
    let own: Vec<String> = logs
        .text()
        .lines()
        .filter(|l| {
            l.contains("Claude Code did not say its version; Helmsmith runs it anyway.")
                && l.contains("plugin=mute")
        })
        .map(str::to_owned)
        .collect();
    assert_eq!(own.len(), 1, "once for the two runs: {own:?}");
    assert!(
        own[0].contains("WARN") && !own[0].contains(&bin.path().display().to_string()),
        "at warn, and no path: {own:?}"
    );
}

#[tokio::test]
async fn turned_off_is_said_only_of_a_disabled_plugin() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "stopped-cli", "1.2.3");
    let m = manager_of(
        vec![provider("stopped", "claude_code")],
        CommandFinder::new(vec![bin.path().into()]),
    )
    .await;
    let programs = ProgramService::new(m.clone());
    assert!(!m.view().disabled("stopped") && !m.view().disabled("no-such-plugin"));
    m.set_enabled("stopped", false).await.unwrap();
    assert!(m.view().disabled("stopped"));
    assert!(matches!(
        programs.runnable(AgentProgram::ClaudeCode).await,
        Err(Unusable::TurnedOff { .. })
    ));
    // Enabled again, and the manager shut down: its commands may not run,
    // and no plugin is disabled.
    m.set_enabled("stopped", true).await.unwrap();
    m.shutdown().await;
    let refused = programs
        .runnable(AgentProgram::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(
        refused.for_message(),
        "This daemon cannot run Claude Code yet."
    );
    assert_eq!(refused.for_new_agent(), refused.for_message());
}

#[tokio::test]
async fn a_program_installed_after_a_refusal_runs_once_ten_seconds_have_passed() {
    let bin = TempDir::new().unwrap();
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    assert!(programs.runnable(AgentProgram::ClaudeCode).await.is_err());
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    assert!(
        programs.runnable(AgentProgram::ClaudeCode).await.is_err(),
        "the refusal is 10 s fresh"
    );
    // The manager's clock (`tokio::time::Instant`) is what ages the answer.
    tokio::time::pause();
    tokio::time::advance(REFUSES_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    assert!(programs.runnable(AgentProgram::ClaudeCode).await.is_ok());
}

// ---------------------------------------------------------------------------
// The status, and the check that fills it

/// `service.check()` with git run by a stand-in of the test's own, never
/// this computer's: `<dir>/git`, whose `--version` prints `git version 2.47.1`.
async fn checked(service: &ProgramService, dir: &Path) -> ProgramsStatus {
    let git = stand_in(dir, "git", "git version 2.47.1");
    helmsmith_runtime::git::with_git_program(git, service.check()).await
}

// ---------------------------------------------------------------------------
// `programs_updated`

/// A manager over the embedded plugins that publishes on `bus`.
async fn manager_on(bus: &EventBus, finder: CommandFinder) -> PluginManager {
    PluginManager::start(
        Store::open_in_memory().await.unwrap(),
        bus.clone(),
        Arc::new(StaticSecrets(Default::default())),
        embedded_plugins(),
        ManagerConfig {
            commands: finder,
            ..ManagerConfig::default()
        },
    )
    .await
    .unwrap()
}

/// The next `programs_updated` within 60 s, other events skipped.
async fn next_programs_updated(events: &mut tokio::sync::broadcast::Receiver<Event>) {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event {
                kind: EventKind::ProgramsUpdated {},
                ..
            }) = events.recv().await
            {
                return;
            }
        }
    })
    .await
    .expect("a programs_updated within 60 s");
}

/// Whether no `programs_updated` is waiting now. The publishing is done in
/// the caller's task before its call returns, so nothing can be on its way.
fn no_programs_updated(events: &mut tokio::sync::broadcast::Receiver<Event>) -> bool {
    loop {
        match events.try_recv() {
            Ok(Event {
                kind: EventKind::ProgramsUpdated {},
                ..
            }) => return false,
            Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return true,
        }
    }
}

#[tokio::test]
async fn a_change_of_the_engine_s_status_is_published_as_any_other_change_is() {
    use helmsmith_protocol::agent::Isolation;
    use helmsmith_protocol::intent::{AgentDefaults, IsolationSettings};
    use helmsmith_runtime::engine::lookup::EngineLookup;
    use helmsmith_runtime::engine::ContainerEngine;
    let (bin, engine_dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = helmsmith_test_support::FakeDocker::new(engine_dir.path());
    let bus = EventBus::new(64);
    let store = Store::open_in_memory().await.unwrap();
    let service =
        ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await)
            .with_engine(ContainerEngine::new(
                EngineLookup::flagged(fake.file()),
                store.clone(),
                isolation_agents(&store),
            ));
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    next_programs_updated(&mut events).await;
    // Nothing wanted: a check changes git's state, and the engine stays unknown.
    checked(&service, bin.path()).await;
    tokio::task::yield_now().await;
    while !no_programs_updated(&mut events) {}
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Container,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap();
    // A read settles that the engine is wanted and runs nothing: still unknown, no event.
    service.status().await;
    assert!(no_programs_updated(&mut events), "unknown stays unknown");
    assert!(fake.calls().is_empty());
    let status = checked(&service, bin.path()).await;
    assert_eq!(
        status.container_engine.state,
        helmsmith_protocol::program::EngineState::Ready
    );
    next_programs_updated(&mut events).await;
    // Nothing changed since: the same check publishes nothing.
    checked(&service, bin.path()).await;
    tokio::task::yield_now().await;
    assert!(no_programs_updated(&mut events), "no change, no event");
}

#[tokio::test]
async fn a_build_s_start_and_its_end_are_published() {
    use helmsmith_protocol::agent::Isolation;
    use helmsmith_protocol::intent::{AgentDefaults, IsolationSettings};
    use helmsmith_protocol::program::ImageState;
    let (bin, engine_dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = FakeDocker::new(engine_dir.path());
    fake.set("images", "");
    let bus = EventBus::new(64);
    let store = Store::open_in_memory().await.unwrap();
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Container,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap();
    let service =
        ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await)
            .with_engine(ContainerEngine::new(
                EngineLookup::flagged(fake.file()),
                store.clone(),
                isolation_agents(&store),
            ));
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    next_programs_updated(&mut events).await;
    let before = checked(&service, bin.path()).await;
    assert_eq!(
        before.container_engine.image.unwrap().state,
        ImageState::Missing
    );
    tokio::task::yield_now().await;
    while !no_programs_updated(&mut events) {}
    let tasks = TaskScope::new();
    let started = service
        .build_image(&tasks, engine_dir.path().to_path_buf())
        .await
        .unwrap_or_else(|e| panic!("the build was refused: {e:?}"));
    assert_eq!(
        started.container_engine.image.unwrap().state,
        ImageState::Building
    );
    // Building, then present after the build's own check.
    next_programs_updated(&mut events).await;
    next_programs_updated(&mut events).await;
    assert_eq!(
        service.status().await.container_engine.image.unwrap().state,
        ImageState::Present
    );
    assert!(
        tasks.shutdown(Duration::from_secs(5)).await,
        "the build's task ended"
    );
}

#[tokio::test]
async fn programs_updated_is_published_on_a_change_only() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let bus = EventBus::new(64);
    let m = manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await;
    let service = ProgramService::new(m.clone());
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    // The start's check: unchecked to ok.
    next_programs_updated(&mut events).await;
    // The first check a person asks for checks git too, which the start did
    // not: git's line goes from unchecked to ok, and that is a change.
    checked(&service, bin.path()).await;
    next_programs_updated(&mut events).await;
    assert_eq!(service.status().await.git.state, GitState::Ok);
    // The same answers again: nothing.
    checked(&service, bin.path()).await;
    service.status().await;
    tokio::task::yield_now().await;
    assert!(no_programs_updated(&mut events), "the same answer again");
    m.set_enabled("claude-code", false).await.unwrap();
    // Ok to turned_off.
    next_programs_updated(&mut events).await;
    assert_eq!(
        service.status().await.programs[0].state,
        ProgramState::TurnedOff
    );
}

#[tokio::test]
async fn a_program_installed_by_hand_is_published_when_a_message_finds_it() {
    let bin = TempDir::new().unwrap();
    let bus = EventBus::new(64);
    let service =
        ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await);
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    // Nothing to find: the start's check ends in `missing`, a change from
    // unchecked.
    next_programs_updated(&mut events).await;
    assert!(service.runnable(AgentProgram::ClaudeCode).await.is_err());
    tokio::task::yield_now().await;
    assert!(no_programs_updated(&mut events), "still missing");
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    tokio::time::pause();
    tokio::time::advance(REFUSES_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    // No `check`, no plugin event: the run's own refresh finds it.
    assert!(service.runnable(AgentProgram::ClaudeCode).await.is_ok());
    next_programs_updated(&mut events).await;
    assert_eq!(service.status().await.programs[0].state, ProgramState::Ok);
}

#[tokio::test]
async fn a_turn_that_finds_no_file_fails_at_once_and_the_program_is_checked_again() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let claude = wrapped_claude(bin.path(), records.path());
    let bus = EventBus::new(64);
    let service =
        ProgramService::new(manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await);
    let mut events = bus.subscribe(None).unwrap().live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    next_programs_updated(&mut events).await;
    assert!(service.runnable(AgentProgram::ClaudeCode).await.is_ok());
    let programs = Programs::new(service.clone(), TaskScope::new());
    std::fs::remove_file(&claude).unwrap();
    let cwd = TempDir::new().unwrap();
    // Two turns at once: both fail at once, and one re-check follows. The
    // first finds no file (`Spawn`); the second reads the answer either
    // before the first one's re-check forgets it (`Spawn` too) or after
    // (`ProgramUnavailable`, the answer then missing): both are allowed,
    // whichever the schedule gives.
    let (a, b) = tokio::join!(
        programs.run_turn(turn(AgentProgram::ClaudeCode, cwd.path())),
        programs.run_turn(turn(AgentProgram::ClaudeCode, cwd.path())),
    );
    for result in [a, b] {
        assert!(
            matches!(
                result,
                Err(HarnessError::Spawn(_) | HarnessError::ProgramUnavailable { .. })
            ),
            "{:?}",
            result.err()
        );
    }
    next_programs_updated(&mut events).await;
    assert_eq!(
        service.status().await.programs[0].state,
        ProgramState::Missing
    );
    tokio::task::yield_now().await;
    assert!(no_programs_updated(&mut events), "one change, one event");
}

#[tokio::test]
async fn the_status_runs_nothing_and_says_unchecked_until_a_check_ends() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    // A stand-in codex too: a program this build cannot run is still checked
    // on request, and shown with what was found.
    let codex = stand_in(bin.path(), "codex", "codex-cli 0.151.0");
    let service = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    let read = service.status().await;
    assert_eq!(
        read.programs
            .iter()
            .map(|p| (p.program, p.state))
            .collect::<Vec<_>>(),
        [
            (AgentProgram::ClaudeCode, ProgramState::Unchecked),
            (AgentProgram::Agy, ProgramState::Unsupported),
            (AgentProgram::Codex, ProgramState::Unsupported)
        ]
    );
    assert_eq!(read.git.state, GitState::Unchecked);
    assert!(
        runs_of(bin.path(), "claude").is_empty(),
        "a status read runs nothing"
    );
    let checked = checked(&service, bin.path()).await;
    let found = &checked.programs[2];
    assert_eq!(
        (
            found.state,
            found.path.as_deref(),
            found.version.as_deref(),
            found.message.as_deref()
        ),
        (
            ProgramState::Unsupported,
            codex.to_str(),
            Some("0.151.0"),
            Some("This daemon cannot run Codex yet.")
        )
    );
    assert_eq!(
        (checked.git.state, checked.git.version.as_deref()),
        (GitState::Ok, Some("2.47.1"))
    );
    assert_eq!(checked.git.path.as_deref(), bin.path().join("git").to_str());
    let claude = &checked.programs[0];
    assert_eq!(
        (
            claude.state,
            claude.version.as_deref(),
            claude.minimum.as_deref()
        ),
        (ProgramState::Ok, Some("2.1.332"), Some("2.1.331"))
    );
    assert_eq!(
        claude.path.as_deref(),
        Some(bin.path().join("claude").to_str().unwrap())
    );
    assert_eq!(
        (
            claude.plugin_id.as_deref(),
            claude.command.as_deref(),
            claude.message.as_deref()
        ),
        (Some("claude-code"), Some("claude"), None)
    );
    assert!(claude.installable && claude.checked_at.is_some());
    assert_eq!(
        service.status().await.programs[0],
        checked.programs[0],
        "the held answer"
    );
}

#[test]
fn only_claude_code_declares_ask_or_plan() {
    let ids: Vec<String> = embedded_plugins()
        .iter()
        .filter(|plugin| {
            plugin
                .manifest
                .provides()
                .agent
                .as_ref()
                .is_some_and(|role| {
                    role.mode_words()
                        .iter()
                        .any(|word| *word == "ask" || *word == "plan")
                })
        })
        .map(|plugin| plugin.manifest.id().to_string())
        .collect();
    assert_eq!(ids, ["claude-code"]);
}

#[tokio::test]
async fn each_program_s_status_lists_its_modes() {
    let want = |program| match program {
        AgentProgram::ClaudeCode => vec![TurnMode::Ask, TurnMode::Plan, TurnMode::Agent],
        _ => vec![TurnMode::Agent],
    };
    let bin = TempDir::new().unwrap();
    let finder = || CommandFinder::new(vec![bin.path().into()]);
    // Nothing checked yet, then nothing found.
    let service = ProgramService::new(manager(finder()).await);
    let unchecked = service.status().await;
    let missing = checked(&service, bin.path()).await;
    // Each one installed.
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    stand_in(bin.path(), "agy", "1.5.18");
    stand_in(bin.path(), "codex", "codex-cli 0.151.0");
    let service = ProgramService::new(manager(finder()).await);
    let installed = checked(&service, bin.path()).await;
    for program in AgentProgram::ALL {
        assert_eq!(service.modes_of(program), want(program), "{program:?}");
    }
    // Each one turned off.
    let m = manager(finder()).await;
    for id in ["claude-code", "agy", "codex"] {
        m.set_enabled(id, false).await.unwrap();
    }
    let off = ProgramService::new(m).status().await;
    let mut states = Vec::new();
    for status in [unchecked, missing, installed, off] {
        for p in &status.programs {
            assert_eq!(p.modes, want(p.program), "{:?} {:?}", p.program, p.state);
            states.push((p.program, p.state));
        }
    }
    for state in [
        ProgramState::Unchecked,
        ProgramState::Missing,
        ProgramState::Ok,
        ProgramState::TurnedOff,
    ] {
        assert!(
            states.contains(&(AgentProgram::ClaudeCode, state)),
            "{state:?}"
        );
    }
    for program in [AgentProgram::Agy, AgentProgram::Codex] {
        for state in [ProgramState::Unsupported, ProgramState::TurnedOff] {
            assert!(states.contains(&(program, state)), "{program:?} {state:?}");
        }
    }

    // With no agent provider, Agent alone.
    let none = ProgramService::new(manager_of(Vec::new(), finder()).await);
    for program in AgentProgram::ALL {
        assert_eq!(none.modes_of(program), [TurnMode::Agent], "{program:?}");
    }
    for p in none.status().await.programs {
        assert_eq!(
            (p.state, p.modes),
            (ProgramState::Unsupported, vec![TurnMode::Agent]),
            "{:?}",
            p.program
        );
    }
}

#[tokio::test]
async fn a_manifest_naming_every_mode_word_gives_every_mode() {
    // The manifest's mode words and the daemon's modes are two lists: a
    // manifest that names every word of the daemon's gives back every mode.
    let words = TurnMode::ALL
        .map(|mode| format!("\"{}\"", mode.word()))
        .join(", ");
    let text = agent("every", "claude_code", &["EVERY_KEY"], None).replace(
        "[provides.agent]\n",
        &format!("[provides.agent]\nmodes = [{words}]\n"),
    );
    let m = manager_of(vec![builtin(&text)], CommandFinder::new(Vec::new())).await;
    let providers = m.agent_providers();
    assert_eq!(providers.len(), 1, "{text}");
    assert_eq!(providers[0].modes(), TurnMode::ALL);
    // And the other way: every word a manifest may name is one of the
    // daemon's modes.
    for word in MODE_WORDS {
        assert!(
            TurnMode::ALL.iter().any(|mode| mode.word() == word),
            "{word} is no mode of the daemon's"
        );
    }
}

#[tokio::test]
async fn each_program_s_status_lists_its_models_and_efforts() {
    let bin = TempDir::new().unwrap();
    let finder = || CommandFinder::new(vec![bin.path().into()]);
    let service = ProgramService::new(manager(finder()).await);
    let status = service.status().await;
    let of = |program| {
        status
            .programs
            .iter()
            .find(|p| p.program == program)
            .unwrap_or_else(|| panic!("no {program:?} in the status"))
    };

    let claude = of(AgentProgram::ClaudeCode);
    let ids: Vec<&str> = claude.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["opus", "sonnet", "haiku", "opus[1m]", "sonnet[1m]"]);
    let shown: Vec<(&str, Option<&str>)> = claude
        .models
        .iter()
        .map(|m| (m.label.as_str(), m.note.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Claude Opus", None),
            ("Claude Sonnet", None),
            ("Claude Haiku", None),
            ("Claude Opus", Some("1M context")),
            ("Claude Sonnet", Some("1M context"))
        ]
    );
    assert_eq!(claude.efforts, Effort::ALL);

    let agy = of(AgentProgram::Agy);
    let carbon = agy
        .models
        .iter()
        .find(|m| m.id == "gemini-4-carbon-medium")
        .unwrap_or_else(|| panic!("agy lists no gemini-4-carbon-medium: {agy:?}"));
    assert_eq!(
        (carbon.label.as_str(), carbon.note.as_deref()),
        ("Gemini 4 Carbon (Medium)", None)
    );
    let flash: Vec<&str> = agy
        .models
        .iter()
        .map(|m| m.id.as_str())
        .filter(|id| id.starts_with("gemini-3.8-flash-"))
        .collect();
    assert!(flash.is_empty(), "{flash:?}");
    assert!(agy.efforts.is_empty(), "{agy:?}");

    let codex = of(AgentProgram::Codex);
    assert!(
        codex.models.is_empty() && codex.efforts.is_empty(),
        "{codex:?}"
    );
    for program in AgentProgram::ALL {
        assert_eq!(
            service.efforts_of(program),
            of(program).efforts,
            "{program:?}"
        );
    }

    // With no agent provider, none.
    let none = ProgramService::new(manager_of(Vec::new(), finder()).await);
    for p in none.status().await.programs {
        assert!(p.models.is_empty() && p.efforts.is_empty(), "{p:?}");
        assert!(none.efforts_of(p.program).is_empty(), "{:?}", p.program);
    }
}

#[tokio::test]
async fn a_manifest_naming_every_effort_word_gives_every_effort() {
    // The manifest's effort words and the daemon's efforts are two lists: a
    // manifest that names every word, in any order, gives back every effort,
    // from least to most.
    let words = EFFORT_WORDS
        .iter()
        .rev()
        .map(|word| format!("\"{word}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let text = agent("every", "claude_code", &["EVERY_KEY"], None).replace(
        "[provides.agent]\n",
        &format!("[provides.agent]\nefforts = [{words}]\n"),
    );
    let m = manager_of(vec![builtin(&text)], CommandFinder::new(Vec::new())).await;
    let service = ProgramService::new(m);
    assert_eq!(service.efforts_of(AgentProgram::ClaudeCode), Effort::ALL);
    // And the other way: every word a manifest may name is one of the
    // daemon's efforts.
    assert_eq!(EFFORT_WORDS, Effort::ALL.map(Effort::word));
}

#[tokio::test]
async fn installable_is_false_under_a_flag_or_the_guard() {
    let bin = TempDir::new().unwrap();
    let flagged = CommandFinder::new(vec![bin.path().into()]).with_override(
        "claude",
        CommandOverride {
            flag: "--claude-bin".into(),
            to: OverrideTo::Path(bin.path().join("nothing")),
        },
    );
    let status = checked(&ProgramService::new(manager(flagged).await), bin.path()).await;
    assert_eq!(
        (status.programs[0].state, status.programs[0].installable),
        (ProgramState::Missing, false)
    );
    let guarded = CommandFinder::new(vec![bin.path().into()]).never_looked_up("claude");
    let status = checked(&ProgramService::new(manager(guarded).await), bin.path()).await;
    assert_eq!(
        (
            status.programs[0].state,
            status.programs[0].installable,
            status.programs[0].checked_at
        ),
        (ProgramState::Missing, false, None)
    );
    assert!(status.programs[0]
        .message
        .as_deref()
        .unwrap()
        .starts_with("Claude Code does not run here:"));
}

#[tokio::test]
async fn git_is_checked_only_on_request_and_never_this_computer_s() {
    let bin = TempDir::new().unwrap();
    let service = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    assert_eq!(service.status().await.git.state, GitState::Unchecked);

    // A git that nothing made: missing, with the sentence and nothing else.
    let nothing = bin.path().join("nothing-here");
    let missing = helmsmith_runtime::git::with_git_program(nothing, service.check())
        .await
        .git;
    assert_eq!(missing.state, GitState::Missing);
    assert_eq!(
        missing.message.as_deref(),
        Some("git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.")
    );
    assert_eq!((&missing.path, &missing.version), (&None, &None));
    assert!(missing.checked_at.is_some());
    assert_eq!(service.status().await.git, missing, "what the check found");

    // A git that says its version.
    let ok = checked(&service, bin.path()).await.git;
    assert_eq!(
        (ok.state, ok.version.as_deref(), ok.message.as_deref()),
        (GitState::Ok, Some("2.47.1"), None)
    );
    assert_eq!(ok.path.as_deref(), bin.path().join("git").to_str());
    assert_eq!(service.status().await.git, ok);
    assert_eq!(
        runs_of(bin.path(), "git"),
        ["version"],
        "one check, one run"
    );

    // A git that ran and printed a line with no version in it still runs.
    let own = TempDir::new().unwrap();
    let odd = stand_in(own.path(), "git", "git, a build of its own");
    let found = helmsmith_runtime::git::with_git_program(odd.clone(), service.check())
        .await
        .git;
    assert_eq!(
        (found.state, found.version, found.message),
        (GitState::Ok, None, None)
    );
    assert_eq!(found.path.as_deref(), odd.to_str());
    assert_eq!(runs_of(own.path(), "git"), ["version"]);
    // The status after it runs nothing more.
    service.status().await;
    assert_eq!(runs_of(own.path(), "git"), ["version"]);
    assert_eq!(runs_of(bin.path(), "git"), ["version"]);

    // `program_file`: a value that holds `/` is that path; a relative one
    // comes back absolute.
    let given = bin.path().join("some").join("git");
    let seen = helmsmith_runtime::git::with_git_program(given.clone(), async {
        helmsmith_runtime::git::program_file()
    })
    .await;
    assert_eq!(seen, Some(given));
    let relative = helmsmith_runtime::git::with_git_program(PathBuf::from("bin/git"), async {
        helmsmith_runtime::git::program_file()
    })
    .await
    .unwrap();
    assert!(
        relative.is_absolute() && relative.ends_with("bin/git"),
        "{relative:?}"
    );
}

// ---------------------------------------------------------------------------
// The edge of the two limits: an answer is used only while it is younger
// than the limit, so one exactly that old asks again.

#[tokio::test]
async fn an_answer_exactly_usable_for_old_is_not_used() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    tokio::time::pause();
    let _frozen = freeze();
    programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    tokio::time::advance(USABLE_FOR - Duration::from_millis(1)).await;
    programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    assert_eq!(
        runs_of(bin.path(), "claude"),
        ["version"],
        "1 ms short of the limit: used"
    );
    tokio::time::advance(Duration::from_millis(1)).await;
    programs.runnable(AgentProgram::ClaudeCode).await.unwrap();
    assert_eq!(
        runs_of(bin.path(), "claude"),
        ["version", "version"],
        "exactly the limit: asks again"
    );
}

#[tokio::test]
async fn a_refusal_exactly_refuses_for_old_asks_again() {
    let bin = TempDir::new().unwrap();
    let programs = ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await);
    tokio::time::pause();
    let _frozen = freeze();
    assert!(programs.runnable(AgentProgram::ClaudeCode).await.is_err());
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    tokio::time::advance(REFUSES_FOR - Duration::from_millis(1)).await;
    assert!(
        programs.runnable(AgentProgram::ClaudeCode).await.is_err(),
        "1 ms short of the limit: still refused"
    );
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(
        programs.runnable(AgentProgram::ClaudeCode).await.is_ok(),
        "exactly the limit: checks again"
    );
}

// ---------------------------------------------------------------------------
// The seam: `Programs`

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude_stream_hello.jsonl"
);

fn sh_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Writes `<bin>/claude`, a wrapper that exports the fixture, the record
/// files in `records` and `FAKE_CLAUDE_VERSION=2.1.332 (Claude Code)`, then
/// `exec`s fake-claude; `extra` is exported too. A `--version` is also
/// counted, one line in `<records>/versions`.
fn wrapped_claude_with(bin: &Path, records: &Path, extra: &[(&str, &str)]) -> PathBuf {
    wrapped_named_with(bin, "claude", records, extra)
}

/// [`wrapped_claude_with`] under the command name `name`.
fn wrapped_named_with(bin: &Path, name: &str, records: &Path, extra: &[(&str, &str)]) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-claude");
    let mut script = String::from("#!/bin/sh\n");
    script.push_str(&format!(
        "if [ \"$1\" = \"--version\" ]; then echo version >> {}; fi\n",
        sh_quoted(records.join("versions").to_str().unwrap())
    ));
    let mut vars = vec![
        ("FAKE_CLAUDE_FIXTURE", FIXTURE.to_owned()),
        (
            "FAKE_CLAUDE_ARGS_FILE",
            records.join("args").to_str().unwrap().to_owned(),
        ),
        (
            "FAKE_CLAUDE_CWD_FILE",
            records.join("cwd").to_str().unwrap().to_owned(),
        ),
        ("FAKE_CLAUDE_VERSION", "2.1.332 (Claude Code)".to_owned()),
    ];
    vars.extend(extra.iter().map(|(k, v)| (*k, (*v).to_owned())));
    for (name, value) in vars {
        script.push_str(&format!("export {name}={}\n", sh_quoted(&value)));
    }
    script.push_str(&format!("exec {} \"$@\"\n", sh_quoted(fake)));
    let path = bin.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn wrapped_claude(bin: &Path, records: &Path) -> PathBuf {
    wrapped_claude_with(bin, records, &[])
}

fn turn(program: AgentProgram, cwd: &Path) -> TurnRequest {
    TurnRequest {
        program,
        prompt: "hello".into(),
        cwd: cwd.to_path_buf(),
        resume_session_id: None,
        model: None,
        effort: None,
        system_prompt_append: None,
        env: AgentEnv::default(),
        place: TurnPlace::Host,
        mode: TurnMode::Agent,
        copies: TurnCopies::default(),
        packs: helmsmith_contracts::agent::TurnPacks::default(),
    }
}

fn structured(program: AgentProgram, cwd: &Path) -> StructuredRequest {
    StructuredRequest {
        program,
        prompt: "hello".into(),
        cwd: cwd.to_path_buf(),
        schema: serde_json::json!({"type": "object"}),
        model: None,
        effort: None,
        system_prompt_append: None,
        timeout: Duration::from_secs(10),
        env: AgentEnv::default(),
    }
}

#[tokio::test]
async fn the_seam_runs_the_file_the_check_found_with_the_pinned_command_line() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_claude(bin.path(), records.path());
    let programs = Programs::new(
        ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let events: Vec<_> = programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap()
        .collect()
        .await;
    assert!(
        matches!(
            events.last(),
            Some(HarnessEvent::TurnCompleted {
                is_error: false,
                ..
            })
        ),
        "{events:?}"
    );
    let argv = std::fs::read_to_string(records.path().join("args")).unwrap();
    assert_eq!(
        argv.lines().collect::<Vec<_>>(),
        [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--dangerously-skip-permissions"
        ]
    );
    assert!(
        records.path().join("cwd").exists(),
        "the wrapper the check found ran"
    );
    for program in [AgentProgram::Agy, AgentProgram::Codex] {
        let err = programs
            .run_turn(turn(program, cwd.path()))
            .await
            .err()
            .unwrap();
        assert_eq!(
            err.to_string(),
            format!("This daemon cannot run {} yet.", program.name())
        );
    }
}

#[tokio::test]
async fn without_agent_providers_a_run_says_this_daemon_cannot_run_the_program_yet() {
    let programs = Programs::new(
        ProgramService::new(manager_of(vec![], CommandFinder::new(Vec::new())).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let err = programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .err()
        .unwrap();
    assert!(matches!(
        err,
        HarnessError::ProgramUnavailable {
            program: AgentProgram::ClaudeCode,
            ..
        }
    ));
    assert_eq!(err.to_string(), "This daemon cannot run Claude Code yet.");
    let err = programs
        .run_structured(structured(AgentProgram::Codex, cwd.path()))
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "This daemon cannot run Codex yet.");
}

#[tokio::test]
async fn programs_refuses_a_mode_before_it_looks_for_the_program() {
    let bin = TempDir::new().unwrap();
    for (name, version_line) in [
        ("claude", "2.1.332 (Claude Code)"),
        ("agy", "1.5.18"),
        ("codex", "codex-cli 0.151.0"),
    ] {
        stand_in(bin.path(), name, version_line);
    }
    let programs = Programs::new(
        ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let ask = TurnRequest {
        mode: TurnMode::Ask,
        ..turn(AgentProgram::Agy, cwd.path())
    };
    let err = programs.run_turn(ask).await.err().unwrap();
    // The mode's refusal, not the one agy gets for having no adapter.
    assert!(
        matches!(
            err,
            HarnessError::ModeRefused {
                sentence: MODE_UNSUPPORTED
            }
        ),
        "{err}"
    );
    assert_eq!(err.to_string(), MODE_UNSUPPORTED);
    for name in ["claude", "agy", "codex"] {
        assert!(runs_of(bin.path(), name).is_empty(), "{name} was run");
    }
}

#[tokio::test]
async fn under_the_guard_a_turn_and_a_pass_run_nothing_and_say_why() {
    let bin = TempDir::new().unwrap();
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let programs = Programs::new(
        ProgramService::new(
            manager(CommandFinder::new(vec![bin.path().into()]).never_looked_up("claude")).await,
        ),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let turn_err = programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .err()
        .unwrap();
    let pass_err = programs
        .run_structured(structured(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap_err();
    for err in [turn_err, pass_err] {
        assert!(
            err.to_string().starts_with("Claude Code does not run here: this daemon was started with HELMSMITH_NO_PROGRAM_LOOKUP=1"),
            "{err}"
        );
    }
    assert!(runs_of(bin.path(), "claude").is_empty());
}

#[tokio::test]
async fn a_pass_says_its_polish_sentence_when_the_plugin_is_turned_off() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_claude(bin.path(), records.path());
    let m = manager(CommandFinder::new(vec![bin.path().into()])).await;
    let service = ProgramService::new(m.clone());
    let programs = Programs::new(service, TaskScope::new());
    let id = m
        .agent_providers()
        .into_iter()
        .find(|p| p.program() == Some(AgentProgram::ClaudeCode))
        .unwrap()
        .plugin_id;
    m.set_enabled(&id, false).await.unwrap();
    let cwd = TempDir::new().unwrap();
    let pass = programs
        .run_structured(structured(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap_err();
    assert_eq!(
        pass.to_string(),
        format!("Claude Code is turned off on this runtime (its plugin, {id}, is disabled).")
    );
    let turn = programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .err()
        .unwrap();
    assert!(
        turn.to_string()
            .ends_with("Turn the plugin on, then send again."),
        "{turn}"
    );
    assert!(!records.path().join("args").exists(), "nothing ran");
}

#[tokio::test]
async fn the_seam_gives_the_harness_the_version_its_status_read() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_claude_with(
        bin.path(),
        records.path(),
        &[
            (
                "FAKE_CLAUDE_STDERR",
                "error: unknown option '--permission-prompts'",
            ),
            ("FAKE_CLAUDE_EXIT", "1"),
        ],
    );
    let programs = Programs::new(
        ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let err = programs
        .run_structured(structured(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap_err();
    // 2.1.332 is not older than 2.1.259.
    assert!(
        matches!(err, HarnessError::ProgramLacksOption { .. }),
        "{err:?}"
    );
    let versions = std::fs::read_to_string(records.path().join("versions")).unwrap();
    assert_eq!(versions.lines().count(), 1, "one --version, for the status");
}

#[tokio::test]
async fn a_provider_s_default_model_is_given_when_the_runtime_names_none() {
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_named_with(bin.path(), "modelled-cli", records.path(), &[]);
    let text = agent("modelled", "claude_code", &["MODELLED_KEY"], None).replace(
        "[provides.agent]\n",
        "[provides.agent]\ndefault_model = \"example-model\"\n",
    );
    let programs = Programs::new(
        ProgramService::new(
            manager_of(
                vec![builtin(&text)],
                CommandFinder::new(vec![bin.path().into()]),
            )
            .await,
        ),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let args = || std::fs::read_to_string(records.path().join("args")).unwrap();
    programs
        .run_turn(turn(AgentProgram::ClaudeCode, cwd.path()))
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    let first = args();
    assert!(first.contains("--model\nexample-model"), "{first:?}");
    let mut named = turn(AgentProgram::ClaudeCode, cwd.path());
    named.model = Some("opus".into());
    programs
        .run_turn(named)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    let second = args();
    assert!(second.contains("--model\nopus"), "{second:?}");
    assert!(!second.contains("example-model"), "{second:?}");
    assert!(!first.contains("opus"), "{first:?}");
}

/// A model that is not a model name reaches no command line, for a turn and
/// for a polish pass alike, whichever way it was read.
#[tokio::test]
async fn a_stored_model_that_is_not_a_model_name_is_no_model_for_a_turn_and_a_pass() {
    // The only test of this binary whose bad model reaches the shared log
    // (agy's warns to its own thread's subscriber), so the seam's lines
    // there are this test's own.
    let logs = logs();
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_claude(bin.path(), records.path());
    let programs = Programs::new(
        ProgramService::new(manager(CommandFinder::new(vec![bin.path().into()])).await),
        TaskScope::new(),
    );
    let cwd = TempDir::new().unwrap();
    let args = || std::fs::read_to_string(records.path().join("args")).unwrap();
    for bad in ["-p rm", "opus plan", "-x"] {
        let mut t = turn(AgentProgram::ClaudeCode, cwd.path());
        t.model = Some(bad.into());
        programs
            .run_turn(t)
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await;
        let line = args();
        assert!(
            !line.lines().any(|a| a == "--model" || a == bad),
            "{bad}: {line:?}"
        );
        // The run still ran with its own options.
        assert!(line.lines().any(|a| a == "-p"), "{line:?}");

        let mut s = structured(AgentProgram::ClaudeCode, cwd.path());
        s.model = Some(bad.into());
        let _ = programs.run_structured(s).await;
        let line = args();
        assert!(
            !line.lines().any(|a| a == "--model" || a == bad),
            "{bad}: {line:?}"
        );
        assert!(line.lines().any(|a| a == "--restricted"), "{line:?}");
    }
    // A real name still passes, through both.
    let mut t = turn(AgentProgram::ClaudeCode, cwd.path());
    t.model = Some("example-model".into());
    programs
        .run_turn(t)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    assert!(args().contains("--model\nexample-model"), "{}", args());

    // A provider with a model of its own. A STORED model that is not a model
    // name reaches the seam as no model (the service reads it so), and the
    // provider's own then applies; a REQUEST's own bad model is no model and
    // is not replaced by the provider's.
    let (bin, records) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    wrapped_named_with(bin.path(), "modelled-cli", records.path(), &[]);
    let text = agent("modelled", "claude_code", &["MODELLED_KEY"], None).replace(
        "[provides.agent]\n",
        "[provides.agent]\ndefault_model = \"example-model\"\n",
    );
    let modelled = Programs::new(
        ProgramService::new(
            manager_of(
                vec![builtin(&text)],
                CommandFinder::new(vec![bin.path().into()]),
            )
            .await,
        ),
        TaskScope::new(),
    );
    let args = || std::fs::read_to_string(records.path().join("args")).unwrap();
    let stored_bad_as_the_service_reads_it = turn(AgentProgram::ClaudeCode, cwd.path());
    modelled
        .run_turn(stored_bad_as_the_service_reads_it)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    assert!(args().contains("--model\nexample-model"), "{}", args());
    let mut own_bad = turn(AgentProgram::ClaudeCode, cwd.path());
    own_bad.model = Some("-q bad".into());
    modelled
        .run_turn(own_bad)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    let line = args();
    assert!(
        !line.lines().any(|a| a == "--model") && !line.contains("example-model"),
        "{line:?}"
    );
    assert!(line.lines().any(|a| a == "-p"), "{line:?}");

    // The seam's own warning, once per run and by kind only: the capture is
    // proved by finding the line before anything is said of its content.
    let text = logs.text();
    for (whose, runs) in [("a turn's", 4), ("a polish pass's", 3)] {
        let line = format!("a model that is not a model name was left out of {whose} request");
        let found: Vec<&str> = text.lines().filter(|l| l.contains(&line)).collect();
        assert_eq!(found.len(), runs, "{whose}:\n{text}");
        for l in found {
            assert!(
                !l.contains("-p rm")
                    && !l.contains("opus plan")
                    && !l.contains("-x")
                    && !l.contains("-q bad"),
                "{l}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// agy, given its folders

/// agy's model when the runtime names none: its embedded manifest's, read
/// from the manifest, so a new default there needs no change here.
fn agy_default_model() -> String {
    embedded_plugins()
        .into_iter()
        .find(|plugin| plugin.manifest.id().as_ref() == AGY_PLUGIN_ID)
        .and_then(|plugin| plugin.manifest.provides().agent.clone())
        .and_then(|agent| agent.default_model)
        .unwrap_or_else(|| panic!("agy's embedded manifest names no default model"))
}

/// A temp folder holding `bin/agy` (a guarded wrapper of fake-agy that
/// replays the hello stream and records each run's arguments in
/// `records/args`; its `--version` says `1.5.18` and records nothing), an
/// empty `cwd` and the daemon's `home`.
struct AgyFx {
    tmp: TempDir,
    agy: PathBuf,
}

impl AgyFx {
    fn new() -> AgyFx {
        AgyFx::wrapping(|_| String::new())
    }

    /// [`AgyFx::new`] whose wrapper first runs the lines `before` writes for
    /// the temp folder.
    fn wrapping(before: impl FnOnce(&Path) -> String) -> AgyFx {
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temp folder: {e}"));
        for name in ["bin", "records", "cwd", "home"] {
            std::fs::create_dir(tmp.path().join(name))
                .unwrap_or_else(|e| panic!("no {name} folder: {e}"));
        }
        let mut body = before(tmp.path());
        for (name, value) in [
            ("FAKE_AGY_FIXTURE", agy_fixture("agy_stream_hello.jsonl")),
            (
                "FAKE_AGY_ARGS_FILE",
                tmp.path().join("records").join("args"),
            ),
        ] {
            body.push_str(&format!(
                "export {name}={}\n",
                sh_quoted(&value.to_string_lossy())
            ));
        }
        body.push_str(&format!(
            "exec {} \"$@\"",
            sh_quoted(&fake_agy().to_string_lossy())
        ));
        let agy = shell_script(&tmp.path().join("bin").join("agy"), &body);
        AgyFx { tmp, agy }
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    /// A finder that gives agy's flag the wrapper and looks up the other
    /// programs in `bin`.
    fn finder(&self) -> CommandFinder {
        CommandFinder::new(vec![self.dir("bin")]).with_override(
            "agy",
            CommandOverride {
                flag: "--agy-bin".into(),
                to: OverrideTo::Path(self.agy.clone()),
            },
        )
    }

    /// A program service of [`Self::finder`]; with agy's folders in `home`
    /// when `folders`.
    async fn service(&self, folders: bool) -> ProgramService {
        let service = ProgramService::new(manager(self.finder()).await);
        if folders {
            service.with_agy(AgyFolders::of(&Paths {
                home: self.dir("home"),
            }))
        } else {
            service
        }
    }

    /// Whether agy ran anything but `--version`.
    fn ran(&self) -> bool {
        self.dir("records").join("args").exists()
    }

    /// The arguments of agy's last run.
    fn args(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir("records").join("args"))
            .unwrap_or_else(|e| panic!("agy recorded no arguments: {e}"))
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The daemon's harness over `service`, its agy runs given a made-up
    /// snapshot of the daemon's environment: `PATH` (the test's own, for the
    /// stand-in's tools) and `HOME` (the temp home). So a key in the shell
    /// that runs the tests never reaches agy.
    fn programs(&self, service: ProgramService) -> Programs {
        let snapshot = vec![
            (
                OsString::from("PATH"),
                std::env::var_os("PATH").unwrap_or_default(),
            ),
            (OsString::from("HOME"), self.dir("home").into_os_string()),
        ];
        Programs::new(service, TaskScope::new()).with_env_snapshot(snapshot)
    }

    /// One turn of `req` through `programs`, to its end.
    async fn turn(&self, programs: &Programs, req: TurnRequest) -> Vec<HarnessEvent> {
        match programs.run_turn(req).await {
            Ok(stream) => stream.collect().await,
            Err(e) => panic!("agy's turn was refused: {e}"),
        }
    }
}

#[tokio::test]
async fn with_its_folders_agy_is_checked_and_runs() {
    let fx = AgyFx::new();
    let service = fx.service(true).await;
    let status = checked(&service, &fx.dir("bin")).await;
    let agy = &status.programs[1];
    assert_eq!(
        (
            agy.program,
            agy.state,
            agy.version.as_deref(),
            agy.path.as_deref(),
            agy.message.as_deref()
        ),
        (
            AgentProgram::Agy,
            ProgramState::Ok,
            Some("1.5.18"),
            fx.agy.to_str(),
            None
        )
    );
    let programs = fx.programs(service);
    let events = fx
        .turn(&programs, turn(AgentProgram::Agy, &fx.dir("cwd")))
        .await;
    let text: String = events
        .iter()
        .filter_map(|event| match event {
            HarnessEvent::AssistantText { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "hello\n", "{events:?}");
    assert!(
        matches!(
            events.last(),
            Some(HarnessEvent::TurnCompleted {
                is_error: false,
                ..
            })
        ),
        "{events:?}"
    );
    let own_folder = fx.dir("home").join("agy-home").display().to_string();
    assert_eq!(fx.args()[..2], ["--gemini_dir".to_owned(), own_folder]);
}

#[tokio::test]
async fn without_its_folders_agy_stays_unsupported() {
    let fx = AgyFx::new();
    let service = fx.service(false).await;
    let status = checked(&service, &fx.dir("bin")).await;
    let agy = &status.programs[1];
    assert_eq!(
        (agy.program, agy.state, agy.message.as_deref()),
        (
            AgentProgram::Agy,
            ProgramState::Unsupported,
            Some("This daemon cannot run agy yet.")
        )
    );
    let programs = Programs::new(service, TaskScope::new());
    let cwd = fx.dir("cwd");
    let Err(turn_err) = programs.run_turn(turn(AgentProgram::Agy, &cwd)).await else {
        panic!("agy's turn ran without its folders")
    };
    let Err(pass_err) = programs
        .run_structured(structured(AgentProgram::Agy, &cwd))
        .await
    else {
        panic!("agy's pass ran without its folders")
    };
    for err in [turn_err, pass_err] {
        assert_eq!(err.to_string(), "This daemon cannot run agy yet.");
    }
    assert!(!fx.ran(), "nothing ran");
}

#[tokio::test]
async fn agy_gets_the_default_model_when_the_stored_one_is_not_a_name() {
    // The bad model's warning goes to this thread's own subscriber, never to
    // the binary's shared log, whose lines of it another test counts.
    let _own_log = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_writer(std::io::sink)
            .finish(),
    );
    let fx = AgyFx::new();
    let programs = fx.programs(fx.service(true).await);
    let default = agy_default_model();
    for (stored, given) in [
        ("-p rm", default.as_str()),
        ("gemini-3.8-flash-high", "gemini-3.8-flash-high"),
    ] {
        let mut req = turn(AgentProgram::Agy, &fx.dir("cwd"));
        req.model = Some(stored.into());
        fx.turn(&programs, req).await;
        let args = fx.args();
        assert!(
            args.windows(2).any(|w| w == ["--model", given]),
            "{stored}: {args:?}"
        );
        assert!(!args.iter().any(|a| a == "-p rm"), "{stored}: {args:?}");
    }
}

#[tokio::test]
async fn a_polish_pass_under_agy_does_not_start() {
    let fx = AgyFx::new();
    let programs = Programs::new(fx.service(true).await, TaskScope::new());
    let cwd = fx.dir("cwd");
    match programs
        .run_structured(structured(AgentProgram::Agy, &cwd))
        .await
    {
        Err(HarnessError::ProgramUnavailable { program, sentence }) => assert_eq!(
            (program, sentence),
            (AgentProgram::Agy, not_shown_to_polish(AgentProgram::Agy))
        ),
        other => panic!("agy's pass was not refused: {other:?}"),
    }
    assert!(!fx.ran(), "nothing ran");
    assert!(
        !fx.dir("home").join("logs").exists() && !fx.dir("home").join("run").exists(),
        "no log or schema file was made"
    );
    let codex = programs
        .run_structured(structured(AgentProgram::Codex, &cwd))
        .await
        .map_err(|e| e.to_string());
    assert_eq!(
        codex.err().as_deref(),
        Some("This daemon cannot run Codex yet.")
    );
}

#[tokio::test]
async fn an_agy_runs_key_use_reaches_the_services_own_note() {
    let fx = AgyFx::new();
    let service = fx.service(true).await;
    // The note the limits monitor is given: a clone is the same cell.
    let note = service.agy_key_use();
    assert_eq!(note.on_key(), None);
    let programs = fx.programs(service);
    let mut req = turn(AgentProgram::Agy, &fx.dir("cwd"));
    req.env = AgentEnv::new(vec![(
        "GEMINI_API_KEY".into(),
        Secret::new("sa-made-up-gemini-key"),
    )]);
    fx.turn(&programs, req).await;
    assert!(fx.ran(), "agy ran");
    assert_eq!(note.on_key(), Some(true));
}

// ---------------------------------------------------------------------------
// agy's plan run, in the program service

/// agy's status while its plan run shows it refusing its own folder.
const OWN_FOLDER: &str = "This agy does not take --gemini_dir, which Helmsmith needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it on this runtime, then Check again in Settings, Agent defaults.";

/// A plan run's answer that is kept until Check again or a new version.
const PINNED: PlanRunAnswer = PlanRunAnswer::Unknown { pinned: true };

/// The time of the plan runs' clock when a test starts.
fn plan_start() -> DateTime<Utc> {
    "2026-11-29T12:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("not a time: {e}"))
}

/// The lines the plan run's wrapper runs first, for the temp folder `tmp`: a
/// line in `records/runs` for each run but `--version` (counted here, since a
/// run agy refuses for its folder exits before fake-agy logs it), and one in
/// `records/versions` for each `--version`; `control/`
/// read at each run (`hold`, while it is there a run but `--version` waits,
/// 10 seconds at the most, before it goes on; `version`, exported as
/// `FAKE_AGY_VERSION`; `refuse`, which sets `FAKE_AGY_REFUSE_GEMINI_DIR=1`
/// while it is there; `sleep`, exported as `FAKE_AGY_USAGE_SLEEP`; `usage`,
/// the file `/usage` prints); a run's pid in `records/pid`; then `extra`.
fn plan_wrapper_lines(tmp: &Path, extra: &[(String, String)]) -> String {
    let at = |path: &str| sh_quoted(&tmp.join(path).to_string_lossy());
    let control = at("control");
    let mut lines = format!(
        "if [ \"$#\" -ne 1 ] || [ \"$1\" != --version ]; then echo run >> {runs}; fi\n\
         if [ \"$#\" -ne 1 ] || [ \"$1\" != --version ]; then n=0; while [ -f {control}/hold ] && [ $n -lt 100 ]; do sleep 0.1; n=$((n + 1)); done; fi\n\
         if [ \"$#\" -eq 1 ] && [ \"$1\" = --version ]; then echo version >> {versions}; fi\n\
         if [ -f {control}/version ]; then FAKE_AGY_VERSION=$(cat {control}/version); export FAKE_AGY_VERSION; fi\n\
         if [ -f {control}/refuse ]; then export FAKE_AGY_REFUSE_GEMINI_DIR=1; fi\n\
         if [ -f {control}/sleep ]; then FAKE_AGY_USAGE_SLEEP=$(cat {control}/sleep); export FAKE_AGY_USAGE_SLEEP; fi\n\
         export FAKE_AGY_CONTROL_DIR={control}\n\
         export FAKE_AGY_PID_FILE={pid}\n",
        runs = at("records/runs"),
        versions = at("records/versions"),
        pid = at("records/pid"),
    );
    for (name, value) in extra {
        lines.push_str(&format!("export {name}={}\n", sh_quoted(value)));
    }
    lines
}

/// agy's plan run in a program service: [`AgyFx`] whose wrapper starts with
/// [`plan_wrapper_lines`], and a service given agy's folders, a limits
/// monitor (`limits`, a clone of the service's) and a task scope for its
/// plan readings, and its holds, on one store and one clock; the monitor and
/// a secrets service on the daemon's home publish on `bus`.
struct PlanFx {
    agy: AgyFx,
    store: Store,
    clock: Arc<FixedClock>,
    tasks: TaskScope,
    manager: PluginManager,
    bus: EventBus,
    secrets: SecretsService,
    limits: LimitsMonitor,
    service: ProgramService,
}

impl PlanFx {
    async fn new(extra: &[(&str, &str)]) -> PlanFx {
        PlanFx::with_limit(extra, None).await
    }

    /// [`Self::new`], with the service's plan-run limit `limit` when given.
    async fn with_limit(extra: &[(&str, &str)], limit: Option<Duration>) -> PlanFx {
        PlanFx::build(extra, limit, None).await
    }

    /// [`Self::new`], whose service reads agy's key use from the names of
    /// its secrets service's `[agent_env]` and from `inherited`, a made-up
    /// list of the daemon's variables.
    async fn with_names(extra: &[(&str, &str)], inherited: &[(&str, &str)]) -> PlanFx {
        PlanFx::build(extra, None, Some(inherited)).await
    }

    async fn build(
        extra: &[(&str, &str)],
        limit: Option<Duration>,
        inherited: Option<&[(&str, &str)]>,
    ) -> PlanFx {
        let extra: Vec<(String, String)> = extra
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let agy = AgyFx::wrapping(|tmp| plan_wrapper_lines(tmp, &extra));
        std::fs::create_dir(agy.dir("control"))
            .unwrap_or_else(|e| panic!("no control folder: {e}"));
        let manager = manager(agy.finder()).await;
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let utc = FixedOffset::east_opt(0).unwrap_or_else(|| panic!("no offset"));
        let clock = Arc::new(FixedClock::new(plan_start(), utc));
        let tasks = TaskScope::new();
        let bus = EventBus::new(64);
        let paths = Paths {
            home: agy.dir("home"),
        };
        let secrets = SecretsService::new(
            &paths,
            &[],
            CommandFinder::new(Vec::new()),
            bus.clone(),
            None,
        );
        let limits = LimitsMonitor::new(
            store.clone(),
            repo_folders(&store),
            bus.clone(),
            agy.dir("home"),
            Arc::new(ScriptedProbe::default()),
            clock.clone(),
            None,
        );
        let mut service = ProgramService::new(manager.clone()).with_agy(AgyFolders::of(&paths));
        if let Some(inherited) = inherited {
            let inherited = inherited
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value)))
                .collect();
            service = service.with_agent_env_names(secrets.clone(), inherited);
        }
        let mut service = service.with_plan_readings(limits.clone(), tasks.clone());
        if let Some(limit) = limit {
            service = service.with_plan_run_timeout(limit);
        }
        let service = service
            .with_holds(store.clone(), clock.clone())
            .await
            .unwrap_or_else(|e| panic!("no holds: {e}"));
        PlanFx {
            agy,
            store,
            clock,
            tasks,
            manager,
            bus,
            secrets,
            limits,
            service,
        }
    }

    /// Names a Gemini API key in `[agent_env]`, by a pointer to a variable
    /// nothing sets: the key use reads its name alone.
    async fn name_the_key(&self) {
        let pointer = PointerInput::Env {
            name: "MADE_UP_GEMINI_SOURCE".into(),
        };
        self.secrets
            .set_variable("GEMINI_API_KEY", &pointer)
            .await
            .unwrap_or_else(|e| panic!("the key was not named: {e}"));
    }

    /// Waits, at most 15 s, until the start's plan run has recorded agy's four
    /// windows, then for its lock (held to the run's end, its publish
    /// included): every event after this is the test's own.
    async fn start_ended(&self) {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while self.agy_windows().await.len() < 4 {
            assert!(
                std::time::Instant::now() < deadline,
                "the start's plan run never recorded"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.answer().await;
    }

    /// Waits, at most 5 s, until the service's key note reads `want`.
    async fn key_use_becomes(&self, want: Option<bool>, what: &str) {
        let note = self.service.agy_key_use();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while note.on_key() != want {
            assert!(
                std::time::Instant::now() < deadline,
                "{what}: the key note reads {:?}, not {want:?}",
                note.on_key()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// agy's status after a check, git a stand-in of the test's own.
    async fn check(&self) -> ProgramStatus {
        checked(&self.service, &self.agy.dir("bin")).await.programs[1].clone()
    }

    /// How many times agy ran, `--version` aside.
    fn runs(&self) -> usize {
        std::fs::read_to_string(self.agy.dir("records").join("runs"))
            .map(|text| text.lines().count())
            .unwrap_or(0)
    }

    /// The service's clock, `secs` seconds on.
    fn later(&self, secs: i64) {
        self.clock.advance(TimeDelta::seconds(secs));
    }

    /// Writes `text` to the wrapper's `control/<name>`.
    fn control(&self, name: &str, text: &str) {
        std::fs::write(self.agy.dir("control").join(name), text)
            .unwrap_or_else(|e| panic!("control/{name}: {e}"));
    }

    /// Removes the wrapper's `control/<name>`.
    fn uncontrol(&self, name: &str) {
        std::fs::remove_file(self.agy.dir("control").join(name))
            .unwrap_or_else(|e| panic!("control/{name}: {e}"));
    }

    /// An agy turn's end, then every plan run it started has ended.
    async fn turn_ended(&self) {
        self.service
            .record_run(AgentProgram::Agy, RunEnd::Answered, None)
            .await;
        wait_until("the plan runs to end", Duration::from_secs(15), || {
            self.tasks.active_count() == 0
        })
        .await;
    }

    /// agy's stored plan windows.
    async fn agy_windows(&self) -> Vec<PlanWindow> {
        self.store
            .plan_windows()
            .await
            .unwrap_or_else(|e| panic!("the plan windows could not be read: {e}"))
            .into_iter()
            .filter(|window| window.program == AgentProgram::Agy)
            .collect()
    }

    /// The plan notes the limits monitor lists now.
    async fn plan_notes(&self) -> Vec<PlanNote> {
        self.limits
            .status()
            .await
            .unwrap_or_else(|e| panic!("no limits status: {e}"))
            .plan_notes
    }

    /// What `plan_run(Agy)` answers.
    async fn answer(&self) -> Option<PlanRunAnswer> {
        self.service
            .plan_run(AgentProgram::Agy)
            .await
            .map(|run| run.answer)
    }

    /// After a pinned answer, nothing runs again until Check again, which
    /// forgets a pin whatever its age.
    async fn pins_until_check_again(&self, pin: Pin) {
        self.check().await;
        assert_eq!(self.answer().await, Some(PINNED), "{pin:?}");
        assert_eq!(self.runs(), 1, "{pin:?}");
        self.later(61);
        self.turn_ended().await;
        assert_eq!(self.runs(), 1, "{pin:?}: a turn's end past the minute");
        self.answer().await;
        assert_eq!(self.runs(), 1, "{pin:?}: plan_run itself");
        self.check().await;
        assert_eq!(self.runs(), 2, "{pin:?}: Check again");
        // Pinned afresh: Check again 10 s on does not wait out the minute.
        self.later(10);
        self.check().await;
        assert_eq!(self.runs(), 3, "{pin:?}: Check again inside the minute");
    }

    /// After a pinned answer, a new version of agy runs again.
    async fn pin_ends_with_a_new_version(&self, pin: Pin) {
        self.check().await;
        assert_eq!(self.answer().await, Some(PINNED), "{pin:?}");
        self.control("version", "1.5.19");
        // The held answer is aged by real time, not by the service's clock: it
        // is made fresh here, as in a daemon the next `runnable` past 60 s
        // reads it.
        let id = self.service.status().await.programs[1].plugin_id.clone();
        let id = id.unwrap_or_else(|| panic!("agy has no plugin"));
        self.manager
            .checked_commands(&id, Duration::ZERO)
            .await
            .unwrap_or_else(|e| panic!("agy was not checked: {e}"));
        self.later(61);
        self.turn_ended().await;
        assert_eq!(self.runs(), 2, "{pin:?}: a new version");
    }
}

/// How a plan run's answer comes to be pinned.
#[derive(Debug, Clone, Copy)]
enum Pin {
    /// `/usage` prints made-up text with no window, and exits 0.
    NoWindow,
    /// `/usage` sleeps past the service's plan-run limit.
    PastTheLimit,
}

impl Pin {
    async fn fixture(self) -> PlanFx {
        match self {
            Pin::NoWindow => {
                let fx = PlanFx::new(&[]).await;
                let text = fx.agy.dir("made-up-usage.txt");
                std::fs::write(&text, "a made-up answer of the model\n")
                    .unwrap_or_else(|e| panic!("the made-up text: {e}"));
                fx.control("usage", &text.to_string_lossy());
                fx
            }
            Pin::PastTheLimit => {
                PlanFx::with_limit(
                    &[("FAKE_AGY_USAGE_SLEEP", "30")],
                    Some(Duration::from_millis(300)),
                )
                .await
            }
        }
    }
}

#[tokio::test]
async fn a_check_runs_agys_plan_run_and_records_its_readings() {
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    assert_eq!(fx.runs(), 1, "one plan run");
    let windows = fx.agy_windows().await;
    assert_eq!(windows.len(), 4, "{windows:?}");
    assert!(
        windows.iter().all(|w| w.seen_at == fx.clock.now()),
        "{windows:?}"
    );
    let five_hour = windows
        .iter()
        .find(|w| w.window == "gemini_models.five_hour")
        .unwrap_or_else(|| panic!("{windows:?}"));
    assert_eq!(five_hour.utilization, Some(0.01));
}

#[tokio::test]
async fn two_checks_within_a_minute_make_one_run() {
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    let first = fx.clock.now();
    fx.later(59);
    fx.check().await;
    assert_eq!(fx.runs(), 1, "59 s on");
    let at = fx
        .service
        .plan_run(AgentProgram::Agy)
        .await
        .map(|run| run.at);
    assert_eq!(at, Some(first));
    fx.later(2);
    fx.check().await;
    assert_eq!(fx.runs(), 2, "61 s on");
}

#[tokio::test]
async fn a_plan_run_exactly_a_minute_old_is_made_again() {
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    fx.later(60);
    fx.check().await;
    assert_eq!(fx.runs(), 2, "exactly a minute on");
}

#[tokio::test]
async fn a_turns_end_makes_one_when_the_last_is_older() {
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    fx.later(61);
    fx.turn_ended().await;
    assert_eq!(fx.runs(), 2, "the last 61 s old");
    fx.later(30);
    fx.turn_ended().await;
    assert_eq!(fx.runs(), 2, "within the minute");
}

#[tokio::test]
async fn a_new_agy_version_is_tried_again_within_the_minute() {
    for new_version in [true, false] {
        let fx = PlanFx::new(&[]).await;
        fx.control("refuse", "");
        let agy = fx.check().await;
        assert_eq!(
            (agy.state, agy.message.as_deref()),
            (ProgramState::Unsupported, Some(OWN_FOLDER))
        );
        fx.uncontrol("refuse");
        if new_version {
            fx.control("version", "1.5.19");
        }
        fx.later(10);
        let agy = fx.check().await;
        if new_version {
            assert_eq!(fx.runs(), 2, "a new version runs again");
            assert_eq!(
                (agy.state, agy.version.as_deref(), agy.message.as_deref()),
                (ProgramState::Ok, Some("1.5.19"), None)
            );
        } else {
            assert_eq!(fx.runs(), 1, "the same version within the minute");
            assert_eq!(
                (agy.state, agy.message.as_deref()),
                (ProgramState::Unsupported, Some(OWN_FOLDER))
            );
        }
    }
}

#[tokio::test]
async fn an_agy_that_refuses_its_folder_is_unsupported_and_runs_nothing() {
    let fx = PlanFx::new(&[]).await;
    fx.control("refuse", "");
    fx.check().await;
    let agy = fx.service.status().await.programs[1].clone();
    assert_eq!(
        (
            agy.state,
            agy.message.as_deref(),
            agy.path.as_deref(),
            agy.version.as_deref()
        ),
        (
            ProgramState::Unsupported,
            Some(OWN_FOLDER),
            fx.agy.agy.to_str(),
            Some("1.5.18")
        )
    );
    assert_eq!(
        fx.service.runnable(AgentProgram::Agy).await.err(),
        Some(Unusable::RefusesOwnFolder {
            program: AgentProgram::Agy
        })
    );
    let programs = Programs::new(fx.service.clone(), TaskScope::new());
    match programs
        .run_turn(turn(AgentProgram::Agy, &fx.agy.dir("cwd")))
        .await
    {
        Err(HarnessError::ProgramUnavailable { program, sentence }) => assert_eq!(
            (program, sentence.as_str()),
            (AgentProgram::Agy, OWN_FOLDER)
        ),
        Err(other) => panic!("not the folder's sentence: {other}"),
        Ok(_) => panic!("agy's turn ran"),
    }
    assert!(!fx.agy.ran(), "the arguments were never written");
}

#[tokio::test]
async fn an_unknown_answer_changes_nothing() {
    let fx = PlanFx::new(&[("FAKE_AGY_USAGE_EXIT", "1")]).await;
    let agy = fx.check().await;
    assert_eq!(agy.state, ProgramState::Ok);
    assert!(fx.agy_windows().await.is_empty(), "nothing recorded");
    assert_eq!(
        fx.answer().await,
        Some(PlanRunAnswer::Unknown { pinned: false })
    );
    assert_eq!(fx.runs(), 1);
    fx.later(61);
    fx.turn_ended().await;
    assert_eq!(fx.runs(), 2, "a turn's end 61 s on");
}

#[tokio::test]
async fn a_pinned_unknown_runs_again_only_after_check_again() {
    for pin in [Pin::NoWindow, Pin::PastTheLimit] {
        pin.fixture().await.pins_until_check_again(pin).await;
        pin.fixture().await.pin_ends_with_a_new_version(pin).await;
    }
}

/// agy's note while its plan run's answer is pinned.
fn agy_unread() -> PlanNote {
    PlanNote {
        program: AgentProgram::Agy,
        message: "agy's plan limits could not be read. Check again to try again.".into(),
    }
}

#[tokio::test]
async fn a_pinned_unknown_puts_a_note_and_a_reading_takes_it_away() {
    let fx = Pin::NoWindow.fixture().await;
    fx.check().await;
    assert_eq!(fx.answer().await, Some(PINNED));
    assert_eq!(fx.plan_notes().await, [agy_unread()]);
    // `/usage` prints its four lines again.
    fx.uncontrol("usage");
    fx.check().await;
    assert_eq!(fx.runs(), 2, "Check again ran it");
    assert_eq!(fx.plan_notes().await, [], "a reading takes the note away");
    assert_eq!(
        fx.agy_windows().await.len(),
        4,
        "and its windows are recorded"
    );
}

/// Check again pressed while a turn's plan run runs: the pin that run leaves
/// is forgotten too, so Check again runs agy once more and the note goes.
#[tokio::test]
async fn check_again_during_a_turns_plan_run_forgets_the_pin_it_leaves() {
    // A limit long enough for the runs that read, under load too.
    let fx = PlanFx::with_limit(&[], Some(Duration::from_secs(5))).await;
    fx.check().await;
    assert_eq!(fx.runs(), 1);
    fx.later(61);
    // The turn's plan run sleeps past the limit (5 s), so it ends pinned.
    fx.control("sleep", "30");
    fx.service
        .record_run(AgentProgram::Agy, RunEnd::Answered, None)
        .await;
    let pid_file = fx.agy.dir("records").join("pid");
    wait_until("the turn's plan run", Duration::from_secs(15), || {
        std::fs::read_to_string(&pid_file).is_ok_and(|text| text.trim().parse::<i32>().is_ok())
    })
    .await;
    // Read by that run already; the next reads its four windows.
    fx.uncontrol("sleep");
    // Pressed while the turn's run holds the plan run's lock.
    fx.check().await;
    assert_eq!(fx.runs(), 3, "Check again ran agy after the turn's run");
    assert_eq!(fx.plan_notes().await, [], "a reading takes the note away");
}

#[tokio::test]
async fn an_unpinned_unknown_puts_no_note() {
    let fx = PlanFx::new(&[("FAKE_AGY_USAGE_EXIT", "1")]).await;
    fx.check().await;
    assert_eq!(
        fx.answer().await,
        Some(PlanRunAnswer::Unknown { pinned: false })
    );
    assert_eq!(fx.plan_notes().await, []);
}

#[tokio::test]
async fn four_disabled_windows_put_no_note() {
    let usage = std::fs::read_to_string(agy_fixture("agy_usage.txt"))
        .unwrap_or_else(|e| panic!("agy_usage.txt: {e}"));
    let text: String = usage
        .lines()
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            format!("{}\t{}\tdisabled\t\n", fields[0], fields[1])
        })
        .collect();
    assert_eq!(text.lines().count(), 4, "{text:?}");
    let fx = PlanFx::new(&[]).await;
    let file = fx.agy.dir("disabled-usage.txt");
    std::fs::write(&file, text).unwrap_or_else(|e| panic!("the disabled lines: {e}"));
    fx.control("usage", &file.to_string_lossy());
    fx.check().await;
    assert_eq!(fx.answer().await, Some(PlanRunAnswer::Read(vec![])));
    assert_eq!(fx.plan_notes().await, []);
    assert_eq!(fx.agy_windows().await, [], "agy has no stored window");
}

#[tokio::test]
async fn a_note_goes_when_agy_no_longer_runs() {
    let fx = Pin::NoWindow.fixture().await;
    fx.check().await;
    assert_eq!(fx.plan_notes().await, [agy_unread()]);
    std::fs::remove_file(&fx.agy.agy).unwrap_or_else(|e| panic!("the wrapper: {e}"));
    let agy = fx.check().await;
    assert_eq!(agy.state, ProgramState::Missing);
    assert_eq!(fx.plan_notes().await, [], "no plan run, no note");
}

#[tokio::test]
async fn a_provider_without_a_plan_run_has_none() {
    let fx = PlanFx::new(&[]).await;
    let bin = fx.agy.dir("bin");
    stand_in(&bin, "claude", "2.1.332 (Claude Code)");
    assert_eq!(fx.service.plan_run(AgentProgram::ClaudeCode).await, None);
    assert_eq!(runs_of(&bin, "claude"), Vec::<String>::new(), "nothing ran");
}

/// A made-up provider of Claude Code whose manifest declares a plan run of its
/// own, with the arguments agy's has.
const OWN_RUN_PROVIDER: &str = "id = \"own-run\"\nname = \"Agent own-run\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n\n\
     [[commands]]\nname = \"own-cli\"\nlabel = \"own CLI\"\nmin_version = \"1.0.0\"\n\n\
     [provides.agent]\nsign_in_variables = [\"OWN_KEY\"]\nplan_windows = \"own_run\"\n\n\
     [provides.agent.command]\nadapter = \"claude_code\"\ncommand = \"own-cli\"\nplan_windows_args = [\"-p\", \"/usage\"]\n";

#[tokio::test]
async fn another_providers_own_run_never_gets_agys_command() {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temp folder: {e}"));
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap_or_else(|e| panic!("no bin folder: {e}"));
    stand_in(&bin, "own-cli", "1.0.0");
    let finder = CommandFinder::new(vec![bin.clone()]);
    let service = ProgramService::new(manager_of(vec![builtin(OWN_RUN_PROVIDER)], finder).await)
        .with_agy(AgyFolders::of(&Paths {
            home: tmp.path().join("home"),
        }));
    assert_eq!(service.plan_run(AgentProgram::ClaudeCode).await, None);
    // Its version may be read; agy's folders and `/usage` never reach it.
    assert!(
        !runs_of(&bin, "own-cli").iter().any(|run| run == "run"),
        "{:?}",
        runs_of(&bin, "own-cli")
    );
}

#[tokio::test]
async fn a_refusal_the_plan_runs_check_finds_is_published() {
    let fx = PlanFx::new(&[]).await;
    let id = fx.service.status().await.programs[1].plugin_id.clone();
    let id = id.unwrap_or_else(|| panic!("agy has no plugin"));
    let bus = EventBus::new(64);
    let mut events = bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .live;
    let _handle = fx.service.start(bus.clone(), CancellationToken::new());
    // The start's check is published, then its plan run records.
    next_programs_updated(&mut events).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while fx.agy_windows().await.len() < 4 {
        assert!(
            std::time::Instant::now() < deadline,
            "the start's plan run never recorded"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // agy is now too old, and its check says so; nothing has published it.
    fx.control("version", "1.5.0");
    fx.manager
        .checked_commands(&id, Duration::ZERO)
        .await
        .unwrap_or_else(|e| panic!("agy was not checked: {e}"));
    assert!(no_programs_updated(&mut events), "published before the run");
    // The plan run's own check reads the refusal: it runs nothing and says so.
    assert_eq!(fx.answer().await, None);
    assert!(
        !no_programs_updated(&mut events),
        "the refusal the plan run found was not published"
    );
    assert_eq!(fx.runs(), 1, "only the start's plan run ran");
    assert_eq!(
        fx.service.status().await.programs[1].state,
        ProgramState::TooOld
    );
}

#[tokio::test]
async fn the_start_check_publishes_before_its_plan_run() {
    let fx = PlanFx::new(&[("FAKE_AGY_USAGE_SLEEP", "5")]).await;
    let bus = EventBus::new(64);
    let mut events = bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .live;
    let _handle = fx.service.start(bus.clone(), CancellationToken::new());
    next_programs_updated(&mut events).await;
    assert_eq!(
        fx.service.status().await.programs[1].state,
        ProgramState::Ok
    );
    assert!(
        fx.agy_windows().await.is_empty(),
        "published before the plan run ended"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while fx.agy_windows().await.len() < 4 {
        assert!(
            std::time::Instant::now() < deadline,
            "the plan run's four windows never came"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_plan_run_after_a_turn_ends_with_the_scope() {
    let fx = PlanFx::new(&[("FAKE_AGY_USAGE_SLEEP", "30")]).await;
    // No plan run yet: the last is older than any minute.
    fx.service
        .record_run(AgentProgram::Agy, RunEnd::Answered, None)
        .await;
    let pid_file = fx.agy.dir("records").join("pid");
    wait_until("the plan run's pid file", Duration::from_secs(15), || {
        std::fs::read_to_string(&pid_file).is_ok_and(|text| text.trim().parse::<i32>().is_ok())
    })
    .await;
    let leader = read_pid(&pid_file).await;
    assert!(
        fx.tasks.shutdown(Duration::from_secs(1)).await,
        "the plan run outlived its scope"
    );
    wait_until(
        "the plan run's group to end",
        Duration::from_secs(2),
        || !group_alive(leader),
    )
    .await;
}

/// A turn through a harness given a snapshot ([`AgyFx::programs`]) builds
/// agy's environment from that snapshot alone: a variable this test process
/// has and the snapshot lacks never reaches agy. Only names are recorded.
#[tokio::test]
async fn a_harness_given_a_snapshot_gives_agy_nothing_of_the_process() {
    const PROCESS_ONLY: &str = "CARGO_MANIFEST_DIR";
    assert!(
        std::env::var_os(PROCESS_ONLY).is_some(),
        "cargo sets {PROCESS_ONLY} for a test"
    );
    let fx = AgyFx::wrapping(|tmp| {
        let names = tmp.join("records").join("env-names");
        format!(
            "export FAKE_AGY_ENV_NAMES_FILE={}\n",
            sh_quoted(&names.to_string_lossy())
        )
    });
    let programs = fx.programs(fx.service(true).await);
    fx.turn(&programs, turn(AgentProgram::Agy, &fx.dir("cwd")))
        .await;
    let names = std::fs::read_to_string(fx.dir("records").join("env-names"))
        .unwrap_or_else(|e| panic!("agy wrote no names: {e}"));
    let has = |key: &str| names.lines().any(|name| name == key);
    assert!(has("PATH") && has("HOME"), "the snapshot did not reach agy");
    assert!(!has(PROCESS_ONLY), "{PROCESS_ONLY} reached agy");
}

// ---------------------------------------------------------------------------
// agy's key use, from the names of the agent's environment

/// The daemon's variables as a test's service is given them: no key.
const NO_KEY: &[(&str, &str)] = &[("PATH", "/usr/bin")];

#[tokio::test]
async fn agys_key_use_is_read_from_the_names_at_the_start() {
    let fx = PlanFx::with_names(&[], NO_KEY).await;
    fx.name_the_key().await;
    let _handle = fx.service.start(fx.bus.clone(), CancellationToken::new());
    fx.key_use_becomes(Some(true), "the start").await;
    assert!(!fx.agy.ran(), "no turn of agy ran");
}

#[tokio::test]
async fn with_no_key_named_agy_is_on_its_login() {
    let fx = PlanFx::with_names(&[], NO_KEY).await;
    let _handle = fx.service.start(fx.bus.clone(), CancellationToken::new());
    fx.key_use_becomes(Some(false), "nothing named").await;

    let inherited = [
        ("PATH", "/usr/bin"),
        ("GEMINI_API_KEY", "made-up-inherited-key"),
    ];
    let fx = PlanFx::with_names(&[], &inherited).await;
    let _handle = fx.service.start(fx.bus.clone(), CancellationToken::new());
    fx.key_use_becomes(Some(true), "a key the daemon inherits")
        .await;

    // Not one of agy's sign-in variables: never read as its key.
    let inherited = [
        ("PATH", "/usr/bin"),
        ("GOOGLE_API_KEY", "made-up-inherited-google-key"),
    ];
    let fx = PlanFx::with_names(&[], &inherited).await;
    let _handle = fx.service.start(fx.bus.clone(), CancellationToken::new());
    fx.key_use_becomes(Some(false), "a Google key the daemon inherits")
        .await;
}

/// The next `limits_updated` within 5 s, other events skipped.
async fn next_limits_updated(events: &mut tokio::sync::broadcast::Receiver<Event>) {
    let found = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(Event {
                kind: EventKind::LimitsUpdated(_),
                ..
            }) = events.recv().await
            {
                return;
            }
        }
    })
    .await;
    assert!(found.is_ok(), "no limits_updated within 5 s");
}

#[tokio::test]
async fn removing_the_key_flips_it_and_republishes_the_limits() {
    let fx = PlanFx::with_names(&[], NO_KEY).await;
    fx.name_the_key().await;
    let _handle = fx.service.start(fx.bus.clone(), CancellationToken::new());
    fx.key_use_becomes(Some(true), "the start").await;
    // The start's plan run has recorded and published (its lock is held to
    // its end): every event from here on is the removal's.
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while fx.agy_windows().await.len() < 4 {
        assert!(
            std::time::Instant::now() < deadline,
            "the start's plan run never recorded"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    fx.answer().await;
    let mut events = fx
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .live;
    fx.secrets
        .remove_variable("GEMINI_API_KEY")
        .await
        .unwrap_or_else(|e| panic!("the key was not removed: {e}"));
    fx.key_use_becomes(Some(false), "the key removed").await;
    next_limits_updated(&mut events).await;
    fx.name_the_key().await;
    fx.key_use_becomes(Some(true), "the key named again").await;
}

#[tokio::test]
async fn a_turn_begun_before_the_key_was_added_leaves_the_names_answer() {
    let fx = PlanFx::with_names(&[("FAKE_AGY_SLEEP", "2")], NO_KEY).await;
    let _handle = fx.service.start(fx.bus.clone(), CancellationToken::new());
    fx.key_use_becomes(Some(false), "nothing named").await;
    let programs = fx.agy.programs(fx.service.clone());
    let stream = programs
        .run_turn(turn(AgentProgram::Agy, &fx.agy.dir("cwd")))
        .await
        .unwrap_or_else(|e| panic!("agy's turn was refused: {e}"));
    // It runs: its environment, and its answer, were made before the spawn.
    let pid_file = fx.agy.dir("records").join("pid");
    wait_until("the turn's pid file", Duration::from_secs(15), || {
        std::fs::read_to_string(&pid_file).is_ok_and(|text| text.trim().parse::<i32>().is_ok())
    })
    .await;
    fx.name_the_key().await;
    fx.key_use_becomes(Some(true), "the key named during the turn")
        .await;
    let events: Vec<HarnessEvent> = stream.collect().await;
    assert!(
        matches!(events.last(), Some(HarnessEvent::TurnCompleted { .. })),
        "{events:?}"
    );
    assert_eq!(
        fx.service.agy_key_use().on_key(),
        Some(true),
        "the turn's end wrote over the names' answer"
    );
}

#[tokio::test]
async fn a_check_again_writes_the_names_answer_over_a_runs() {
    let fx = PlanFx::with_names(&[], NO_KEY).await;
    fx.name_the_key().await;
    // As a run on the login would write it.
    fx.service.agy_key_use().record(false);
    fx.check().await;
    assert_eq!(fx.service.agy_key_use().on_key(), Some(true));
}

#[tokio::test]
async fn a_turns_write_does_not_hide_a_change_of_the_names() {
    let fx = PlanFx::with_names(&[], NO_KEY).await;
    let _handle = fx.service.start(fx.bus.clone(), CancellationToken::new());
    fx.key_use_becomes(Some(false), "nothing named").await;
    fx.start_ended().await;
    // A turn given a key of its own writes it before the follower reads the
    // names; it publishes nothing.
    fx.service.agy_key_use().record(true);
    let mut events = fx
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .live;
    fx.name_the_key().await;
    next_limits_updated(&mut events).await;
}

/// Pins the other half: the names' answer is the one last published, but a
/// run wrote the other since (and a status published since may show it).
#[tokio::test]
async fn the_names_answer_over_a_runs_write_is_published() {
    let fx = PlanFx::with_names(&[], NO_KEY).await;
    fx.name_the_key().await;
    let _handle = fx.service.start(fx.bus.clone(), CancellationToken::new());
    fx.key_use_becomes(Some(true), "the start").await;
    fx.start_ended().await;
    // As a run on the login would write it.
    fx.service.agy_key_use().record(false);
    let mut events = fx
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .live;
    fx.check().await;
    assert_eq!(fx.service.agy_key_use().on_key(), Some(true));
    next_limits_updated(&mut events).await;
}

/// Pins the follower's `Lagged` arm: the service hears a bus of its own, of
/// one event, which the secrets' events never reach; two events at once make
/// it lag, and a lost event may have been the secrets', so it reads the
/// names again.
#[tokio::test]
async fn a_lagging_follower_reads_the_names_again() {
    let fx = PlanFx::with_names(&[], NO_KEY).await;
    let own = EventBus::new(1);
    let _handle = fx.service.start(own.clone(), CancellationToken::new());
    fx.key_use_becomes(Some(false), "nothing named").await;
    fx.start_ended().await;
    fx.name_the_key().await;
    assert_eq!(
        fx.service.agy_key_use().on_key(),
        Some(false),
        "the secrets' event reached the service"
    );
    own.publish(EventKind::SignInsUpdated {});
    own.publish(EventKind::SignInsUpdated {});
    fx.key_use_becomes(Some(true), "after the lag").await;
}

#[tokio::test]
async fn agys_credential_is_read_from_the_names_now() {
    assert_eq!(
        PlanFx::new(&[]).await.service.agy_credential().await,
        None,
        "no names given"
    );
    let fx = PlanFx::with_names(&[], &[]).await;
    assert_eq!(
        fx.service.agy_credential().await,
        Some(AgyCredential::Login)
    );
    fx.name_the_key().await;
    assert_eq!(
        fx.service.agy_credential().await,
        Some(AgyCredential::Key),
        "read now, with no event"
    );
    assert_eq!(
        fx.service.agy_key_use().on_key(),
        None,
        "read, never written"
    );
    let fx = PlanFx::with_names(&[], &[("AGY_ADC_AUTH", "true")]).await;
    assert_eq!(fx.service.agy_credential().await, Some(AgyCredential::Adc));
    let fx = PlanFx::with_names(
        &[],
        &[
            ("AGY_ADC_AUTH", "true"),
            ("GEMINI_API_KEY", "made-up-inherited-key"),
        ],
    )
    .await;
    assert_eq!(
        fx.service.agy_credential().await,
        Some(AgyCredential::Key),
        "a key wins"
    );
}

#[tokio::test]
async fn agys_credential_needs_agys_provider() {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("no temp folder: {e}"));
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap_or_else(|e| panic!("no home: {e}"));
    let plugins = embedded_plugins()
        .into_iter()
        .filter(|plugin| plugin.manifest.id().as_ref() != AGY_PLUGIN_ID)
        .collect();
    let manager = manager_of(plugins, CommandFinder::new(Vec::new())).await;
    let secrets = SecretsService::new(
        &Paths { home },
        &[],
        CommandFinder::new(Vec::new()),
        EventBus::new(64),
        None,
    );
    let inherited = vec![(
        OsString::from("GEMINI_API_KEY"),
        OsString::from("made-up-inherited-key"),
    )];
    let service = ProgramService::new(manager).with_agent_env_names(secrets, inherited);
    assert_eq!(
        service.agy_credential().await,
        None,
        "names given, but no provider of agy's"
    );
}

// ---------------------------------------------------------------------------
// agy's sign-in check

const AGY_ROW: &str = "agents:agy";
const NOT_ASSIGNED: &str = "Not assigned: the agents use the agy sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.";
const REFUSED_ROW: &str = "agy refused the agents' sign-in.";
const NOT_FOUND: &str = "agy was not found on the machine the daemon runs on.";
const GONE: &str = "the sign-in assigned to agy cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.";

impl PlanFx {
    /// The daemon's sources over this fixture's store, secrets, plugins and
    /// program service.
    fn sources(&self) -> DaemonSources {
        DaemonSources::new(
            self.store.clone(),
            sign_in_agents(&self.store),
            self.secrets.clone(),
            self.manager.clone(),
            self.service.clone(),
            self.agy.dir("home"),
        )
    }

    /// agy in use: the defaults' program.
    async fn use_agy(&self) {
        let defaults = AgentDefaults {
            program: AgentProgram::Agy,
            ..AgentDefaults::default()
        };
        self.store
            .set_setting("agent_defaults", &defaults)
            .await
            .unwrap_or_else(|e| panic!("the defaults were not kept: {e}"));
    }

    /// agy in use, and a sign-in service over [`Self::sources`] on this
    /// fixture's bus, not started.
    async fn sign_ins(&self) -> SignInService {
        self.use_agy().await;
        SignInService::new(
            Arc::new(self.sources()),
            &self.bus,
            CancellationToken::new(),
        )
    }

    /// agy in use, and a check of its row nobody asked for (an interval's
    /// or a change's): the sources' `check`, which the schedule calls for
    /// them (the sign-in service's `only_a_persons_check_is_asked_as_a_persons`).
    async fn check_agys_row(&self) -> Checked {
        self.use_agy().await;
        let sources = self.sources();
        let record = sources.load().await;
        let plan = sources
            .rows(&record)
            .await
            .into_iter()
            .find(|plan| plan.row.id == AGY_ROW)
            .unwrap_or_else(|| panic!("no row of agy"));
        sources
            .check(&plan, &record, &SignInOptions::default())
            .await
            .unwrap_or_else(|| panic!("agy's row was not checked"))
    }

    /// How many times agy ran `--version` (`runs` leaves them out).
    fn versions(&self) -> usize {
        std::fs::read_to_string(self.agy.dir("records").join("versions"))
            .map(|text| text.lines().count())
            .unwrap_or(0)
    }

    /// Forgets the held answer of agy's commands, as an install through Helmsmith does.
    async fn forget_agys_commands(&self) {
        let id = self.service.status().await.programs[1]
            .plugin_id
            .clone()
            .unwrap_or_else(|| panic!("agy has no plugin"));
        self.manager
            .forget_commands(&id)
            .unwrap_or_else(|e| panic!("not forgotten: {e}"));
    }

    /// The digest of what is assigned to agy now, as the daemon's sources work it out.
    async fn agy_digest(&self) -> String {
        let sources = self.sources();
        let record = sources.load().await;
        sources.assigned_digest(&record, AgentProgram::Agy).await
    }

    /// agy's choice kept in the sign-ins record, as `tests/sign_ins.rs`' `store_choice` keeps one.
    async fn choose(&self, choice: SignInChoice) {
        let mut record = SignInsRecord::default();
        record.set_assignment(
            AgentProgram::Agy,
            &Assignment {
                choice,
                ..Assignment::default()
            },
        );
        let record = serde_json::to_value(&record).unwrap_or_else(|e| panic!("the record: {e}"));
        self.store
            .set_setting("sign_ins", &record)
            .await
            .unwrap_or_else(|e| panic!("the record was not kept: {e}"));
    }

    /// agy's hold as the program service keeps it.
    fn hold(&self) -> Option<HoldRecord> {
        self.service.hold_record(AgentProgram::Agy)
    }
}

/// agy's row in `svc`'s overview.
async fn agy_row(svc: &SignInService) -> SignIn {
    svc.overview()
        .await
        .sign_ins
        .into_iter()
        .find(|row| row.id == AGY_ROW)
        .unwrap_or_else(|| panic!("no row of agy"))
}

/// A person's check of agy's row, then the row's state and sentence.
async fn checked_now(svc: &SignInService) -> (SignInState, Option<String>) {
    svc.check_now(Some(AGY_ROW))
        .await
        .unwrap_or_else(|e| panic!("Check now: {e:?}"));
    let row = agy_row(svc).await;
    (row.state, row.message)
}

/// Waits, at most 15 s, until agy's row is checked and not checking, then the row.
async fn until_agy_checked(svc: &SignInService) -> SignIn {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        let row = agy_row(svc).await;
        if row.checked_at.is_some() && !row.checking {
            return row;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "agy's row was never checked: {row:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits, at most 10 s, for a `sign_ins_updated` (a check marks its row
/// `checking`, then ends: each is one), other events skipped.
async fn sign_ins_updated(live: &mut tokio::sync::broadcast::Receiver<Event>, what: &str) {
    let heard = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match live.recv().await {
                Ok(Event {
                    kind: EventKind::SignInsUpdated {},
                    ..
                }) => return,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("the bus: {e}"),
            }
        }
    })
    .await;
    heard.unwrap_or_else(|e| panic!("{what} said nothing: {e}"));
}

#[tokio::test]
async fn agys_row_reads_signed_in_once_its_plan_run_reads() {
    let fx = PlanFx::new(&[]).await;
    let svc = fx.sign_ins().await;
    let row = agy_row(&svc).await;
    assert_eq!(
        (row.state, row.message.as_deref(), row.checked_at),
        (SignInState::Unchecked, None, None)
    );
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::SignedIn, Some(NOT_ASSIGNED.into()))
    );
    let row = agy_row(&svc).await;
    assert!(row.checked_at.is_some());
    assert_eq!(
        row.agents.as_ref().and_then(|a| a.account.clone()),
        None,
        "agy names no account"
    );
}

#[tokio::test]
async fn the_checks_nobody_asked_for_run_no_usage_while_an_answer_is_kept() {
    // Review Focus 5. The start's plan run, then a quarter of an hour.
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    assert_eq!(fx.runs(), 1);
    let seen = fx.agy_windows().await;
    assert_eq!(seen.len(), 4);
    fx.later(15 * 60);
    // The service's start check takes it.
    let svc = fx.sign_ins().await;
    let handle = svc.start(&fx.bus);
    let row = until_agy_checked(&svc).await;
    assert_eq!(
        (row.state, row.checked_at),
        (SignInState::SignedIn, Some(seen[0].seen_at)),
        "the kept run's end"
    );
    handle.shutdown().await;
    // An interval's or a change's check.
    let checked = fx.check_agys_row().await;
    assert_eq!(
        (checked.state, checked.at),
        (SignInState::SignedIn, seen[0].seen_at)
    );
    assert_eq!(fx.runs(), 1, "no /usage run");
    assert_eq!(
        fx.agy_windows().await,
        seen,
        "the plan windows, and so the plan hold, do not move"
    );
}

#[tokio::test]
async fn the_checks_nobody_asked_for_take_a_pinned_answer_whatever_the_age_of_agys_version() {
    // Review Focus 5. A pinned answer, then its version answer past the
    // minute a message would use it for (the manager's clock) and the run
    // past its own minute: a plan run takes the pin at any age, but checks
    // agy's version again first; the start's check takes both as they are.
    let fx = Pin::NoWindow.fixture().await;
    fx.check().await;
    let (versions, runs) = (fx.versions(), fx.runs());
    assert_eq!(runs, 1);
    tokio::time::pause();
    tokio::time::advance(USABLE_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    fx.later(61);
    let svc = fx.sign_ins().await;
    let handle = svc.start(&fx.bus);
    let row = until_agy_checked(&svc).await;
    handle.shutdown().await;
    assert_eq!(
        (row.state, row.message.as_deref()),
        (SignInState::Unknown, Some(PLAN_PINNED))
    );
    assert_eq!(
        (fx.versions(), fx.runs()),
        (versions, runs),
        "neither --version nor /usage"
    );
}

#[tokio::test]
async fn the_checks_nobody_asked_for_check_no_version_while_one_is_held() {
    // Review Focus 5, `agy --version` counted too.
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    let (versions, runs) = (fx.versions(), fx.runs());
    assert!(versions >= 1, "Check again checked agy's version");
    // The held version answer, past any use `runnable` makes of it (the manager's clock).
    tokio::time::pause();
    tokio::time::advance(USABLE_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    fx.later(15 * 60);
    // An interval's check: the schedule calls the sources' `check`, as this does.
    assert_eq!(fx.check_agys_row().await.state, SignInState::SignedIn);
    // The start's check, then a change's: the service hears
    // `programs_updated` and checks the row once its last check is a minute
    // old (the service's clock moved on) and the change two seconds old.
    let svc = fx.sign_ins().await;
    let handle = svc.start(&fx.bus);
    until_agy_checked(&svc).await;
    let mut live = fx
        .bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("a subscription: {e}"))
        .live;
    tokio::time::pause();
    tokio::time::advance(RECENT + Duration::from_secs(1)).await;
    tokio::time::resume();
    fx.bus.publish(EventKind::ProgramsUpdated {});
    sign_ins_updated(&mut live, "the change's check").await;
    assert_eq!(until_agy_checked(&svc).await.state, SignInState::SignedIn);
    handle.shutdown().await;
    assert_eq!(
        (fx.versions(), fx.runs()),
        (versions, runs),
        "neither --version nor /usage"
    );
    // An install through Helmsmith forgets the held answer. One of the same
    // file and version runs `--version` alone: the kept plan run is still agy's.
    fx.forget_agys_commands().await;
    assert_eq!(fx.check_agys_row().await.state, SignInState::SignedIn);
    assert_eq!(
        (fx.versions(), fx.runs()),
        (versions + 1, runs),
        "--version alone"
    );
    // A new agy installed: each once.
    fx.control("version", "1.5.19");
    fx.forget_agys_commands().await;
    assert_eq!(fx.check_agys_row().await.state, SignInState::SignedIn);
    assert_eq!(
        (fx.versions(), fx.runs()),
        (versions + 2, runs + 1),
        "each once"
    );
    assert_eq!(fx.check_agys_row().await.state, SignInState::SignedIn);
    assert_eq!(
        (fx.versions(), fx.runs()),
        (versions + 2, runs + 1),
        "then neither"
    );
}

#[tokio::test]
async fn plan_run_kept_takes_any_age_and_plan_run_does_not() {
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    let first = fx.clock.now();
    fx.later(15 * 60);
    assert_eq!(
        fx.service
            .plan_run_kept(AgentProgram::Agy)
            .await
            .map(|run| run.at),
        Some(first)
    );
    assert_eq!(fx.runs(), 1);
    fx.answer().await;
    assert_eq!(
        fx.runs(),
        2,
        "plan_run runs an answer over a minute old, as on main"
    );
}

#[tokio::test]
async fn whatever_else_usage_prints_reads_unknown_never_signed_out() {
    // Review Focus 2. Each case on a fixture of its own.
    let failed = PlanFx::new(&[]).await; // the table, then exit 1
    failed.control("usage_exit", "1");
    let silent = PlanFx::new(&[]).await; // nothing, exit 0
    silent.control("usage", "/dev/null");
    let other = PlanFx::new(&[]).await; // an error naming neither refusal
    other.control("usage", "/dev/null");
    other.control("usage_exit", "1");
    other.control("usage_stderr", "error: made-up failure");
    let text = Pin::NoWindow.fixture().await; // other text, exit 0: pinned
    let slow = Pin::PastTheLimit.fixture().await; // past the run's limit: pinned
    let cases = [
        (failed, PLAN_UNREAD),
        (silent, PLAN_UNREAD),
        (other, PLAN_UNREAD),
        (text, PLAN_PINNED),
        (slow, PLAN_PINNED),
    ];
    for (fx, sentence) in cases {
        let svc = fx.sign_ins().await;
        assert_eq!(
            checked_now(&svc).await,
            (SignInState::Unknown, Some(sentence.into()))
        );
        assert_eq!(fx.hold(), None, "holds nothing");
    }
}

#[tokio::test]
async fn agys_own_refusal_of_usage_reads_unknown_and_holds_nothing() {
    for (stderr, exit) in [
        ("error: authentication required", "1"),
        (
            "error: Error 400, Message: API key not valid. Please pass a valid API key.",
            "3",
        ),
    ] {
        let fx = PlanFx::new(&[]).await;
        fx.control("usage", "/dev/null");
        fx.control("usage_exit", exit);
        fx.control("usage_stderr", stderr);
        let svc = fx.sign_ins().await;
        assert_eq!(
            checked_now(&svc).await,
            (SignInState::Unknown, Some(PLAN_REFUSED.into()))
        );
        assert_eq!(fx.hold(), None, "a refusal of /usage holds nothing");
    }
}

#[tokio::test]
async fn after_agy_refused_its_folder_each_check_of_its_row_says_so() {
    let fx = PlanFx::new(&[]).await;
    fx.control("refuse", "");
    // Check again in Settings: its plan run, which agy refuses for its folder, is kept.
    fx.check().await;
    assert_eq!(fx.runs(), 1);
    // A check nobody asked for, then a person's: each ends before any run.
    let checked = fx.check_agys_row().await;
    assert_eq!(
        (checked.state, checked.message.as_deref()),
        (SignInState::Unknown, Some(OWN_FOLDER))
    );
    let svc = fx.sign_ins().await;
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Unknown, Some(OWN_FOLDER.into()))
    );
    assert_eq!((fx.runs(), fx.hold()), (1, None));
}

#[tokio::test]
async fn a_named_key_or_cloud_credentials_run_no_usage() {
    let fx = PlanFx::with_names(&[], &[]).await;
    fx.name_the_key().await;
    let svc = fx.sign_ins().await;
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Unknown, Some(KEY_ASSIGNED.into()))
    );
    assert_eq!(fx.runs(), 0);
    let fx = PlanFx::with_names(&[], &[("AGY_ADC_AUTH", "true")]).await;
    let svc = fx.sign_ins().await;
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Unknown, Some(ADC_ASSIGNED.into()))
    );
    assert_eq!(fx.runs(), 0);
}

#[tokio::test]
async fn an_inherited_key_runs_no_usage_until_agent_env_assigns_agy() {
    // Review Focus 3.
    let fx = PlanFx::with_names(&[], &[("GEMINI_API_KEY", "made-up-inherited-key")]).await;
    let svc = fx.sign_ins().await;
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Unknown, Some(KEY_ASSIGNED.into()))
    );
    assert_eq!(fx.runs(), 0);
    let pointer = PointerInput::Env {
        name: "MADE_UP_BASE_SOURCE".into(),
    };
    fx.secrets
        .set_variable("GOOGLE_GEMINI_BASE_URL", &pointer)
        .await
        .unwrap();
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::SignedIn, None),
        "a variable of agy's is named"
    );
    assert_eq!(fx.runs(), 1);
}

#[tokio::test]
async fn a_gone_sign_in_runs_nothing_and_naming_a_key_ends_it() {
    let fx = PlanFx::with_names(&[], &[]).await;
    fx.choose(SignInChoice::Secrets).await;
    let svc = fx.sign_ins().await;
    let handle = svc.start(&fx.bus);
    let row = until_agy_checked(&svc).await;
    assert_eq!(
        (row.state, row.message.as_deref()),
        (SignInState::SignedOut, Some(GONE))
    );
    assert_eq!(fx.hold().map(|hold| hold.reason), Some(HoldReason::Gone));
    fx.name_the_key().await;
    // Secrets heard from: the pointer is back, and the hold ends at once.
    wait_until("the gone hold to end", Duration::from_secs(15), || {
        fx.hold().is_none()
    })
    .await;
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Unknown, Some(KEY_ASSIGNED.into()))
    );
    assert_eq!(fx.runs(), 0);
    handle.shutdown().await;
}

#[tokio::test]
async fn a_persons_check_that_reads_ends_a_turns_refusal_and_the_starts_does_not() {
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    let turn = under(HoldOrigin::Turn, &fx.agy_digest().await);
    fx.service
        .set_hold(AgentProgram::Agy, HoldReason::Refused, None, Some(turn))
        .await
        .unwrap();
    let first = fx.sign_ins().await;
    let handle = first.start(&fx.bus);
    let row = until_agy_checked(&first).await;
    assert_eq!(
        (row.state, row.message.as_deref()),
        (SignInState::Refused, Some(REFUSED_ROW))
    );
    assert_eq!(
        fx.hold().map(|hold| hold.reason),
        Some(HoldReason::Refused),
        "the start's check keeps it"
    );
    handle.shutdown().await;
    let svc = fx.sign_ins().await;
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::SignedIn, Some(NOT_ASSIGNED.into()))
    );
    assert_eq!(fx.hold(), None, "a person's check that reads ends it");
}

#[tokio::test]
async fn with_a_key_only_try_again_ends_a_turns_refusal() {
    let fx = PlanFx::with_names(&[], &[]).await;
    fx.name_the_key().await;
    let turn = under(HoldOrigin::Turn, &fx.agy_digest().await);
    fx.service
        .set_hold(AgentProgram::Agy, HoldReason::Refused, None, Some(turn))
        .await
        .unwrap();
    let svc = fx.sign_ins().await;
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Refused, Some(REFUSED_ROW.into()))
    );
    let hold = fx.hold().unwrap();
    assert_eq!((hold.reason, hold.probing), (HoldReason::Refused, false));
    fx.service.try_again(AgentProgram::Agy).await.unwrap();
    assert!(
        fx.hold().is_some_and(|hold| hold.probing),
        "Try again: probing"
    );
    // The intent it lets start answers: the refusal ends, and the row says
    // the key's sentence again.
    fx.turn_ended().await;
    assert_eq!(fx.hold(), None, "the probe's answer ends it");
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Unknown, Some(KEY_ASSIGNED.into()))
    );
}

#[tokio::test]
async fn a_persons_plan_run_skips_a_young_answer_and_takes_a_pinned_one() {
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    assert_eq!(fx.runs(), 1);
    let now = fx
        .service
        .plan_run_now(AgentProgram::Agy)
        .await
        .map(|run| run.answer);
    assert!(matches!(now, Some(PlanRunAnswer::Read(_))), "{now:?}");
    assert_eq!(fx.runs(), 2);
    fx.answer().await;
    assert_eq!(fx.runs(), 2, "plan_run takes what plan_run_now kept");
    let fx = Pin::NoWindow.fixture().await;
    fx.check().await;
    assert_eq!(fx.runs(), 1);
    // However old.
    fx.later(61);
    assert_eq!(
        fx.service
            .plan_run_now(AgentProgram::Agy)
            .await
            .map(|run| run.answer),
        Some(PINNED)
    );
    assert_eq!(
        fx.runs(),
        1,
        "a pinned answer is never run again by a press"
    );
}

#[tokio::test]
async fn check_now_after_signing_in_again_ends_a_turns_refusal() {
    // Review Focus 1. The refused turn's plan run, kept for its minute (young, not pinned).
    let fx = PlanFx::new(&[]).await;
    fx.control("usage", "/dev/null");
    fx.control("usage_exit", "1");
    fx.control("usage_stderr", "error: authentication required");
    fx.check().await;
    assert_eq!(
        fx.answer().await,
        Some(PlanRunAnswer::Refused(Refusal::NotSignedIn))
    );
    let turn = under(HoldOrigin::Turn, &fx.agy_digest().await);
    fx.service
        .set_hold(AgentProgram::Agy, HoldReason::Refused, None, Some(turn))
        .await
        .unwrap();
    // Signed in again in a terminal, within the minute.
    for name in ["usage", "usage_exit", "usage_stderr"] {
        fx.uncontrol(name);
    }
    let svc = fx.sign_ins().await;
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::SignedIn, Some(NOT_ASSIGNED.into()))
    );
    assert_eq!((fx.runs(), fx.hold()), (2, None));
}

#[tokio::test]
async fn a_pinned_answer_waits_for_check_again_then_check_now_reads() {
    // Review Focus 4: the way out, followed to its end.
    let fx = Pin::NoWindow.fixture().await;
    fx.check().await;
    assert_eq!(fx.runs(), 1);
    let svc = fx.sign_ins().await;
    // Check now runs nothing and names the way out.
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Unknown, Some(PLAN_PINNED.into()))
    );
    assert_eq!(fx.runs(), 1);
    // A turn's refusal stands through it.
    let turn = under(HoldOrigin::Turn, &fx.agy_digest().await);
    fx.service
        .set_hold(AgentProgram::Agy, HoldReason::Refused, None, Some(turn))
        .await
        .unwrap();
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Refused, Some(REFUSED_ROW.into()))
    );
    assert_eq!(
        (fx.runs(), fx.hold().map(|hold| hold.reason)),
        (1, Some(HoldReason::Refused))
    );
    // agy fixed, then Check again beside agy's plan note in Settings, Limits: `/usage` runs once.
    fx.uncontrol("usage");
    fx.check().await;
    assert_eq!(fx.runs(), 2);
    // Then Check now here: it reads, and the turn's refusal ends.
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::SignedIn, Some(NOT_ASSIGNED.into()))
    );
    assert_eq!(fx.hold(), None);
    assert_eq!(fx.runs(), 3, "Check now ran the young answer anew");
}

#[tokio::test]
async fn check_now_during_the_start_check_joins_it() {
    // Review Focus 5. Nothing kept: the start's check runs `/usage`, which
    // waits while `control/hold` is there, so the press lands while it runs.
    let fx = PlanFx::new(&[]).await;
    fx.control("hold", "");
    let svc = fx.sign_ins().await;
    let handle = svc.start(&fx.bus);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !agy_row(&svc).await.checking {
        assert!(
            std::time::Instant::now() < deadline,
            "agy's start check never began"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Check now as the app sends it: it returns once the press has joined.
    svc.request_check(Some(AGY_ROW))
        .await
        .unwrap_or_else(|e| panic!("Check now: {e}"));
    fx.uncontrol("hold");
    let row = until_agy_checked(&svc).await;
    assert_eq!(
        (row.state, row.message.as_deref()),
        (SignInState::SignedIn, Some(NOT_ASSIGNED))
    );
    assert_eq!(fx.runs(), 1, "the press joined the running check");
    handle.shutdown().await;
}

#[tokio::test]
async fn check_now_finds_an_agy_put_in_place_by_hand_and_a_check_nobody_asked_for_does_not() {
    let fx = PlanFx::new(&[]).await;
    let away = fx.agy.dir("agy-away");
    std::fs::rename(&fx.agy.agy, &away).unwrap_or_else(|e| panic!("agy not moved away: {e}"));
    let svc = fx.sign_ins().await;
    let not_found = (SignInState::Unknown, Some(NOT_FOUND.to_owned()));
    assert_eq!(checked_now(&svc).await, not_found);
    // agy put in place by hand.
    std::fs::rename(&away, &fx.agy.agy).unwrap_or_else(|e| panic!("agy not put back: {e}"));
    assert_eq!(
        checked_now(&svc).await,
        not_found,
        "the refusal is 10 s fresh"
    );
    // The manager's clock (`tokio::time::Instant`) is what ages the answer.
    tokio::time::pause();
    tokio::time::advance(REFUSES_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    // First a check nobody asked for: it reads the held answer and runs
    // nothing. (A person's check refreshes that answer, so it comes second.)
    let checked = fx.check_agys_row().await;
    assert_eq!(
        (checked.state, checked.message.as_deref()),
        (SignInState::Unknown, Some(NOT_FOUND))
    );
    assert_eq!(
        (fx.versions(), fx.runs()),
        (0, 0),
        "neither --version nor /usage"
    );
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::SignedIn, Some(NOT_ASSIGNED.into())),
        "agy's commands checked again, then its plan run"
    );
    assert_eq!((fx.versions(), fx.runs()), (1, 1));
}

#[tokio::test]
async fn check_now_reads_an_agy_removed_after_its_answer_was_held_as_not_found() {
    let fx = PlanFx::new(&[]).await;
    fx.check().await;
    assert_eq!(fx.runs(), 1);
    // The held answer, past any use `runnable` makes of it (the manager's clock).
    tokio::time::pause();
    tokio::time::advance(USABLE_FOR + Duration::from_secs(1)).await;
    tokio::time::resume();
    // agy removed by hand.
    std::fs::rename(&fx.agy.agy, fx.agy.dir("agy-away"))
        .unwrap_or_else(|e| panic!("agy not moved away: {e}"));
    let svc = fx.sign_ins().await;
    assert_eq!(
        checked_now(&svc).await,
        (SignInState::Unknown, Some(NOT_FOUND.into())),
        "agy's commands checked again, not the held answer"
    );
    assert_eq!(fx.runs(), 1, "no /usage");
}

// ---------------------------------------------------------------------------
// A service with holds

/// How many `programs_updated` a service publishes from its start until its
/// start's check has ended and a few turns of the runtime passed: with
/// holds kept in an empty store when `with_holds`.
async fn updates_at_start(with_holds: bool) -> usize {
    let bin = TempDir::new().unwrap_or_else(|e| panic!("makes a folder: {e}"));
    stand_in(bin.path(), "claude", "2.1.332 (Claude Code)");
    let bus = EventBus::new(64);
    let m = manager_on(&bus, CommandFinder::new(vec![bin.path().into()])).await;
    let mut service = ProgramService::new(m);
    if with_holds {
        let clock = Arc::new(helmsmith_runtime::limits::SystemClock);
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("opens a store: {e}"));
        service = service
            .with_holds(store, clock)
            .await
            .unwrap_or_else(|e| panic!("opens the holds: {e}"));
    }
    let mut events = bus
        .subscribe(None)
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .live;
    let _handle = service.start(bus.clone(), CancellationToken::new());
    next_programs_updated(&mut events).await;
    let mut count = 1;
    // A bounded real wait, half a second in all: a store await or a thread
    // that publishes late lands inside it, which twenty `yield_now`s do not
    // promise.
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(10)).await;
        while !no_programs_updated(&mut events) {
            count += 1;
        }
    }
    count
}

#[tokio::test]
async fn a_service_with_no_holds_publishes_nothing_more_at_its_start() {
    let plain = updates_at_start(false).await;
    assert_eq!(updates_at_start(true).await, plain);
}

#[tokio::test]
async fn a_binding_needs_no_file_on_this_computer() {
    let empty = tempfile::tempdir().unwrap();
    let service =
        ProgramService::new(manager(CommandFinder::new(vec![empty.path().to_owned()])).await);
    assert!(matches!(
        service.runnable(AgentProgram::ClaudeCode).await,
        Err(Unusable::Missing { .. })
    ));
    let binding = service.binding(AgentProgram::ClaudeCode).unwrap();
    assert_eq!(
        (binding.program, binding.fixed_env.is_empty()),
        (AgentProgram::ClaudeCode, true)
    );
    assert!(binding
        .rules
        .rule(AgentProgram::ClaudeCode)
        .is_some_and(|r| r.variables.iter().any(|v| v == "CLAUDE_CODE_OAUTH_TOKEN")));
    // agy has a provider: its binding is given; the container check refuses it.
    assert!(service.binding(AgentProgram::Agy).is_ok());
}

#[tokio::test]
async fn a_binding_is_refused_only_for_a_turned_off_or_unsupported_program() {
    let empty = tempfile::tempdir().unwrap();
    let m = manager(CommandFinder::new(vec![empty.path().to_owned()])).await;
    let service = ProgramService::new(m.clone());
    m.set_enabled("claude-code", false).await.unwrap();
    assert!(matches!(
        service.binding(AgentProgram::ClaudeCode),
        Err(Unusable::TurnedOff { .. })
    ));
    let none = ProgramService::new(manager_of(Vec::new(), CommandFinder::new(Vec::new())).await);
    assert!(matches!(
        none.binding(AgentProgram::ClaudeCode),
        Err(Unusable::Unsupported { .. })
    ));
    assert!(none.engine().is_none());
}

/// One turn of Claude Code in a container of `fake`, as `Programs` runs it
/// with no `claude` on this computer: its events, or why it did not start.
/// With `turned_off` its plugin is turned off first.
async fn container_turn(
    fake: &FakeDocker,
    root: &Path,
    given: &[(&str, &str)],
    turned_off: bool,
) -> Result<Vec<HarnessEvent>, HarnessError> {
    container_turn_of(AgentProgram::ClaudeCode, fake, root, given, turned_off).await
}

/// [`container_turn`] of `program`.
async fn container_turn_of(
    program: AgentProgram,
    fake: &FakeDocker,
    root: &Path,
    given: &[(&str, &str)],
    turned_off: bool,
) -> Result<Vec<HarnessEvent>, HarnessError> {
    let stream =
        container_stream_of(program, fake, root, given, turned_off, InFlight::default()).await?;
    Ok(stream.collect().await)
}

/// The stream of one turn of Claude Code in a container of `fake`, its
/// containers in flight noted in `in_flight`.
async fn container_turn_stream(
    fake: &FakeDocker,
    root: &Path,
    given: &[(&str, &str)],
    in_flight: &InFlight,
) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
    container_stream_of(
        AgentProgram::ClaudeCode,
        fake,
        root,
        given,
        false,
        in_flight.clone(),
    )
    .await
}

/// The stream of a turn of `program` in a container of `fake`.
async fn container_stream_of(
    program: AgentProgram,
    fake: &FakeDocker,
    root: &Path,
    given: &[(&str, &str)],
    turned_off: bool,
    in_flight: InFlight,
) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
    let none = root.join("no-programs");
    std::fs::create_dir_all(&none).unwrap_or_else(|e| panic!("no empty folder: {e}"));
    let cwd = root.join("cwd");
    std::fs::create_dir_all(&cwd).unwrap_or_else(|e| panic!("no working folder: {e}"));
    let plugins = manager(CommandFinder::new(vec![none])).await;
    if turned_off {
        plugins
            .set_enabled("claude-code", false)
            .await
            .unwrap_or_else(|e| panic!("could not turn the plugin off: {e}"));
    }
    let programs = Programs::new(ProgramService::new(plugins), TaskScope::new());
    let agent = "1a2b3c4d-5e6f-4a8b-9c0d-112233445566"
        .parse()
        .unwrap_or_else(|e| panic!("not an agent id: {e}"));
    let env = AgentEnv::new(
        given
            .iter()
            .map(|&(name, value)| (name.to_owned(), Secret::new(value)))
            .collect(),
    );
    let req = TurnRequest {
        env,
        place: TurnPlace::Container(ContainerRun {
            file: fake.file().into(),
            image: "helmsmith-agent:1".into(),
            labels: Labels {
                home: "0123456789abcdef".into(),
                agent,
            },
            limits: Limits {
                memory_mb: 4096,
                cpus: 2.0,
            },
            in_flight,
            remove: remove_one,
            image_claude: Some(semver::Version::new(2, 1, 337)),
        }),
        prompt: "hello".into(),
        cwd,
        ..turn(program, root)
    };
    programs.run_turn(req).await
}

#[tokio::test]
async fn a_container_turn_of_another_program_is_refused_and_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    for program in [AgentProgram::Agy, AgentProgram::Codex] {
        let started = container_turn_of(program, &fake, tmp.path(), &[], false).await;
        assert!(
            matches!(started, Err(HarnessError::ProgramUnavailable { .. })),
            "{program:?}"
        );
    }
    assert!(fake.calls().is_empty());
}

#[tokio::test]
async fn an_agy_turn_in_a_container_is_refused_with_the_containers_sentence() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    match container_turn_of(AgentProgram::Agy, &fake, tmp.path(), &[], false).await {
        Err(HarnessError::ProgramUnavailable { program, sentence }) => assert_eq!(
            (program, sentence.as_str()),
            (
                AgentProgram::Agy,
                "agy does not run in a container yet. Choose Claude Code, or a worktree."
            )
        ),
        other => panic!("agy's container turn was not refused: {other:?}"),
    }
    assert!(fake.calls().is_empty(), "no engine call");
}

#[tokio::test]
async fn a_container_turn_given_a_variable_the_engine_needs_is_refused_and_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    for name in ["DOCKER_HOST", "HOME", "PATH"] {
        let started =
            container_turn(&fake, tmp.path(), &[(name, "tcp://other.invalid:1")], false).await;
        let Err(refused) = started else {
            panic!("{name} was not refused")
        };
        assert!(matches!(refused, HarnessError::Failed(_)), "{name}");
        assert!(!refused.to_string().contains("other.invalid"));
    }
    assert!(fake.calls().is_empty());
}

/// A fake engine holding the image, and a `claude` in its containers that
/// records its arguments and `CLAUDE_CODE_OAUTH_TOKEN` in `tmp`: the
/// two files, `(args, values)`.
fn claude_in_container(fake: &FakeDocker, tmp: &Path) -> (PathBuf, PathBuf) {
    let (args, values) = (tmp.join("args"), tmp.join("values"));
    fake.set("images", "helmsmith-agent:1\n");
    let fixture = helmsmith_test_support::claude_fixture();
    fake.install_claude(&[
        ("FAKE_CLAUDE_FIXTURE", fixture.as_os_str()),
        ("FAKE_CLAUDE_ARGS_FILE", args.as_os_str()),
        (
            "FAKE_CLAUDE_ENV_VALUES",
            OsStr::new("CLAUDE_CODE_OAUTH_TOKEN"),
        ),
        ("FAKE_CLAUDE_ENV_VALUES_FILE", values.as_os_str()),
    ]);
    (args, values)
}

#[tokio::test]
async fn a_container_turn_hands_its_values_by_name_only() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    let (args, values) = claude_in_container(&fake, tmp.path());
    let events = container_turn(
        &fake,
        tmp.path(),
        &[("CLAUDE_CODE_OAUTH_TOKEN", "sa-oauth-3b9f")],
        false,
    )
    .await
    .unwrap();
    assert!(events
        .iter()
        .any(|e| matches!(e, HarnessEvent::SessionStarted { .. })));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, HarnessEvent::Failed { .. })),
        "{events:?}"
    );
    // The program got the value by name; no argument the engine got holds it.
    assert_eq!(
        std::fs::read_to_string(&values).unwrap(),
        "CLAUDE_CODE_OAUTH_TOKEN=sa-oauth-3b9f\n"
    );
    let run = fake
        .calls()
        .into_iter()
        .find(|c| c.args.first().map(String::as_str) == Some("run"))
        .unwrap();
    assert!(run.args.iter().all(|a| !a.contains("sa-oauth-3b9f")));
    assert!(run
        .args
        .windows(2)
        .any(|w| w == ["-e", "CLAUDE_CODE_OAUTH_TOKEN"]));
    assert!(run.env.contains(&"CLAUDE_CODE_OAUTH_TOKEN".to_owned()));
    assert_eq!(
        std::fs::read_to_string(&args)
            .unwrap()
            .lines()
            .take(3)
            .collect::<Vec<_>>(),
        ["-p", "--output-format", "stream-json"]
    );
}

#[tokio::test]
async fn a_container_turn_s_exit_statuses_have_their_sentences() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    for (code, sentence) in [
        ("125", "The container engine could not start the container."),
        ("127", "This version of the image has no claude. Build the image again in Settings, or name another."),
        ("137", "The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept."),
    ] {
        fake.set("exit", code);
        let events = container_turn(
            &fake,
            tmp.path(),
            &[("CLAUDE_CODE_OAUTH_TOKEN", "t")],
            false,
        )
        .await
        .unwrap();
        let Some(HarnessEvent::Failed { message }) = events.last() else {
            panic!("{events:?}")
        };
        assert!(
            message.starts_with(&format!("claude exited with exit status: {code}. {sentence}")),
            "{message}"
        );
    }
}

#[tokio::test]
async fn a_container_turn_of_a_turned_off_program_is_refused_and_runs_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    let started =
        container_turn(&fake, tmp.path(), &[("CLAUDE_CODE_OAUTH_TOKEN", "t")], true).await;
    assert!(matches!(
        started,
        Err(HarnessError::ProgramUnavailable { .. })
    ));
    assert!(fake.calls().is_empty());
}

/// The name of the turn's container for the agent [`container_stream_of`] fixes.
const TURN_CONTAINER: &str = "sa-1a2b3c4d5e6f";
const SIGN_IN: [(&str, &str); 1] = [("CLAUDE_CODE_OAUTH_TOKEN", "t")];

/// A fake engine holding the image, whose `claude` sleeps 30 s, so its
/// container is still there when a test looks.
fn sleeping_claude_in_container(fake: &FakeDocker) {
    fake.set("images", "helmsmith-agent:1\n");
    let fixture = helmsmith_test_support::claude_fixture();
    fake.install_claude(&[
        ("FAKE_CLAUDE_FIXTURE", fixture.as_os_str()),
        ("FAKE_CLAUDE_SLEEP", OsStr::new("30")),
    ]);
}

/// Polls `done` every 50 ms for at most `within`; panics saying `what` it waited for.
async fn wait_until(what: &str, within: Duration, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + within;
    while !done() {
        assert!(
            std::time::Instant::now() < deadline,
            "waited {within:?} for {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits for the container's `pid` file and reads the process group leader in it.
async fn read_pid(file: &Path) -> i32 {
    wait_until("the container's pid file", Duration::from_secs(15), || {
        std::fs::read_to_string(file).is_ok_and(|text| text.trim().parse::<i32>().is_ok())
    })
    .await;
    std::fs::read_to_string(file)
        .unwrap_or_else(|e| panic!("could not read the pid file: {e}"))
        .trim()
        .parse()
        .unwrap_or_else(|e| panic!("the pid file holds no number: {e}"))
}

/// Whether any process of the group led by `leader` is left (a signal 0:
/// nothing is sent).
fn group_alive(leader: i32) -> bool {
    rustix::process::Pid::from_raw(leader)
        .is_some_and(|pid| rustix::process::test_kill_process_group(pid).is_ok())
}

/// Waits until no process of the group is left.
async fn wait_until_group_gone(leader: i32) {
    wait_until(
        "the container's process group to end",
        Duration::from_secs(15),
        || !group_alive(leader),
    )
    .await;
}

fn recorded_removal(fake: &FakeDocker) -> bool {
    fake.calls()
        .iter()
        .any(|c| c.args == ["rm", "-f", TURN_CONTAINER])
}

#[tokio::test]
async fn a_dropped_container_turn_removes_its_container() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    sleeping_claude_in_container(&fake);
    let in_flight = InFlight::default();
    let stream = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap();
    let group = read_pid(&fake.dir().join(format!("containers/{TURN_CONTAINER}/pid"))).await;
    assert_eq!(in_flight.names(), [TURN_CONTAINER]);
    // The runner kills the `docker` command's group; the container's own
    // group lives on, as with the real engine.
    drop(stream);
    wait_until("the recorded rm -f", Duration::from_secs(15), || {
        recorded_removal(&fake)
    })
    .await;
    wait_until(
        "the container's folder gone",
        Duration::from_secs(15),
        || {
            !fake
                .dir()
                .join(format!("containers/{TURN_CONTAINER}"))
                .exists()
        },
    )
    .await;
    wait_until_group_gone(group).await;
    wait_until("the in-flight set empty", Duration::from_secs(5), || {
        in_flight.names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_turn_sent_at_once_after_one_was_given_up_starts_after_the_removal() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    sleeping_claude_in_container(&fake);
    let in_flight = InFlight::default();
    let pid_file = fake.dir().join(format!("containers/{TURN_CONTAINER}/pid"));
    let first = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap();
    let first_group = read_pid(&pid_file).await;
    drop(first);
    // The next message, at once: the engine refuses a name still in use
    // (125), so this turn may only start once the removal has ended.
    let mut second = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap();
    let second_group = read_pid(&pid_file).await;
    assert_ne!(first_group, second_group, "a new container, not the old");
    // Its claude sleeps: events that arrive are the start of a turn, and
    // none of them is a failure.
    while let Ok(next) = tokio::time::timeout(Duration::from_millis(1500), second.next()).await {
        assert!(
            matches!(next, Some(ref event) if !matches!(event, HarnessEvent::Failed { .. })),
            "the second turn ended at once: the engine refused its start"
        );
    }
    drop(second);
    wait_until_group_gone(second_group).await;
    wait_until("the in-flight set empty", Duration::from_secs(15), || {
        in_flight.names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_container_turn_waits_for_the_sweep_before_it_reaches_the_engine() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    sleeping_claude_in_container(&fake);
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("store: {e}"));
    let agents = isolation_agents(&store);
    let engine = ContainerEngine::new(EngineLookup::flagged(fake.file()), store, agents);
    let gate = engine.begin_sweep();
    let in_flight = engine.in_flight();
    let started = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight);
    tokio::pin!(started);
    assert!(
        tokio::time::timeout(Duration::from_millis(800), &mut started)
            .await
            .is_err(),
        "the gate is held: the turn started"
    );
    let ran = |fake: &FakeDocker| fake.calls().iter().any(|c| c.args[0] == "run");
    assert!(!ran(&fake), "a run reached the engine behind the gate");
    drop(gate);
    let stream = started.await.unwrap();
    wait_until("the turn's run", Duration::from_secs(15), || ran(&fake)).await;
    drop(stream);
    wait_until("the in-flight set empty", Duration::from_secs(15), || {
        in_flight.names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_container_turn_that_ends_well_is_left_alone_and_one_that_fails_is_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    claude_in_container(&fake, tmp.path());
    let in_flight = InFlight::default();
    let events = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    assert!(!events
        .iter()
        .any(|e| matches!(e, HarnessEvent::Failed { .. })));
    assert!(!fake
        .calls()
        .iter()
        .any(|c| c.args.first().map(String::as_str) == Some("rm")));
    assert!(in_flight.names().is_empty());
    fake.set("exit", "137");
    let failed = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &in_flight)
        .await
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    assert!(matches!(failed.last(), Some(HarnessEvent::Failed { .. })));
    wait_until("the recorded rm -f", Duration::from_secs(15), || {
        recorded_removal(&fake)
    })
    .await;
    wait_until("the in-flight set empty", Duration::from_secs(5), || {
        in_flight.names().is_empty()
    })
    .await;
}

#[tokio::test]
async fn the_stop_path_removes_every_container_in_flight() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = FakeDocker::new(tmp.path());
    sleeping_claude_in_container(&fake);
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("store: {e}"));
    let agents = isolation_agents(&store);
    let engine = ContainerEngine::new(EngineLookup::flagged(fake.file()), store, agents);
    let stream = container_turn_stream(&fake, tmp.path(), &SIGN_IN, &engine.in_flight())
        .await
        .unwrap();
    let group = read_pid(&fake.dir().join(format!("containers/{TURN_CONTAINER}/pid"))).await;
    assert_eq!(engine.remove_in_flight().await, 1);
    assert!(!fake
        .dir()
        .join(format!("containers/{TURN_CONTAINER}"))
        .exists());
    wait_until_group_gone(group).await;
    drop(stream);
}
