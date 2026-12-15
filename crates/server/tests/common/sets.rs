//! What the tests of working copies share: the daemon's git, kept from the system's and the
//! user's configuration for the whole test binary; a service world with its repositories
//! ([`SetFx`]); and a folder made read-only for a test ([`ReadOnly`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use smithagents_core::agent::{AddSourceControl, Repo};
use smithagents_core::feedback::FeedbackSettings;
use smithagents_core::ids::IntentId;
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::git;
use smithagents_server::harness::fake::FakeHarness;
use smithagents_server::intents::{IntentService, IntentServiceConfig, PolishRunner};
use smithagents_server::paths::Paths;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use tempfile::TempDir;

use super::{scratch_git, scratch_repo};

/// Makes the daemon's git, for this whole test binary, a wrapper that keeps git from the
/// system's and the user's configuration. Called first, outside any `with_git_program`.
///
/// The wrapper is written once per binary in cargo's own scratch folder, with an empty home
/// of its own, and exports what `common::agent_files::World`'s stand-in exports before it
/// runs the real git: so neither configuration reaches a command the daemon runs, in any of
/// its tasks. The daemon's git is set once for the process; when something set it first,
/// every call panics.
pub fn daemon_git() {
    static WRAPPER: OnceLock<PathBuf> = OnceLock::new();
    let wrapper = WRAPPER.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("daemon-git-{}", env!("CARGO_CRATE_NAME")));
        std::fs::create_dir_all(dir.join("home/.config"))
            .unwrap_or_else(|e| panic!("could not make the daemon git's folder: {e}"));
        let real = git::programs_to_test()
            .into_iter()
            .next()
            .map(|(program, _)| program)
            .unwrap_or_else(|| panic!("no git to test with"));
        let home = dir.join("home");
        let body = format!(
            "export HOME='{home}' XDG_CONFIG_HOME='{home}/.config' GIT_CONFIG_NOSYSTEM=1 \
             GIT_CONFIG_GLOBAL=/dev/null\nexec '{real}' \"$@\"",
            home = home.display(),
            real = real.display(),
        );
        let wrapper = smithagents_test_support::shell_script(&dir.join("git"), &body);
        git::set_program(wrapper.clone());
        wrapper
    });
    assert!(
        git::program_file().as_deref() == Some(wrapper.as_path()),
        "the daemon's git is not the tests' wrapper: something set it first"
    );
}

/// A polish runner that only records the passes it is asked to start.
#[derive(Default)]
pub struct Recorder(pub Mutex<Vec<(IntentId, u8)>>);

impl PolishRunner for Recorder {
    fn start(&self, id: IntentId, pass: u8) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, pass));
    }
}

/// The service world of `intents.rs`' `build`, cut to what the tests of sets use: an
/// in-memory store, the bus, the folders of a scratch home, the agents over the tests' fake
/// harness, and the intents, whose polish runner only records.
pub struct SetFx {
    pub tmp: TempDir,
    pub store: Store,
    pub bus: EventBus,
    pub paths: Paths,
    pub agents: AgentService,
    pub intents: IntentService,
}

impl SetFx {
    /// Calls [`daemon_git`] first.
    pub async fn new() -> SetFx {
        daemon_git();
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e:?}"));
        let bus = EventBus::new(256);
        let tasks = TaskScope::new();
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        paths
            .ensure_dirs()
            .unwrap_or_else(|e| panic!("no home folders: {e:?}"));
        let harness = Arc::new(FakeHarness::scripted(Vec::new()));
        let agents = AgentService::new(AgentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            deltas: DeltaHub::new(),
            harness: harness.clone(),
            paths: paths.clone(),
            quiet_after: Duration::from_secs(3600),
            tasks: tasks.clone(),
            repo_coord: RepoCoordinator::new(store.clone(), paths.clone()),
            limits: None,
            programs: None,
            agent_env: None,
        });
        let intents = IntentService::new(IntentServiceConfig {
            store: store.clone(),
            bus: bus.clone(),
            harness,
            agents: agents.clone(),
            paths: paths.clone(),
            kicker: None,
            tasks,
        })
        .with_polish_runner(Arc::new(Recorder::default()));
        SetFx {
            tmp,
            store,
            bus,
            paths,
            agents,
            intents,
        }
    }

    /// A repository named `name` with source control on `main`, made with `scratch_repo`.
    pub async fn repo(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        scratch_repo(&dir);
        self.agents
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("the repository was not added: {e:?}"))
    }

    /// A plain folder named `name`, added without source control.
    pub async fn plain(&self, name: &str) -> Repo {
        let dir = self.tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        self.agents
            .add_repo(&dir, AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("the folder was not added: {e:?}"))
    }

    /// `repo` chosen as the runtime's META repository in Feedback's setting.
    pub async fn set_meta(&self, repo: &Repo) {
        self.store
            .set_setting(
                "feedback",
                &FeedbackSettings {
                    meta_repo_id: Some(repo.id),
                },
            )
            .await
            .unwrap_or_else(|e| panic!("META was not set: {e:?}"));
    }

    /// The branch checked out in `copy` (`git branch --show-current`).
    pub fn branch_of(&self, copy: &Path) -> String {
        scratch_git(copy, &["branch", "--show-current"])
            .trim()
            .to_owned()
    }
}

/// A folder made read-only (mode 0o555) for a test, its mode put back when it drops.
pub struct ReadOnly(PathBuf);

impl ReadOnly {
    pub fn new(dir: PathBuf) -> Self {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555))
            .unwrap_or_else(|e| panic!("the folder was not made read-only: {e}"));
        Self(dir)
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}
