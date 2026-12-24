//! `helmsmithd`: the Helmsmith daemon.
//!
//! Startup: take the instance lock (exit 3 if another daemon holds it), bind
//! the `--listen` address if one was given (exit 4 if it cannot be bound,
//! and the line says [`LISTEN_IN_USE`] when it is in use),
//! open the store, bind 127.0.0.1 on a random port, generate the token (and,
//! with `--listen`, the HTTPS certificate), write the lockfile, then serve
//! on both until idle (never with `--no-idle-exit`), SIGTERM, SIGHUP or
//! ctrl-c. On the way out the lockfile is removed and the process exits 0.
//! `--version` prints the version line and exits 0 before any of that.

use std::collections::BTreeMap;
use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::future::{Future, IntoFuture as _};
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use helmsmith_agent_agy::agy::AgyFolders;
use helmsmith_contracts::agent::Harness;
use helmsmith_isolation_docker_sandboxes::env::{SbxConfig, SbxEnv};
use helmsmith_isolation_docker_sandboxes::DockerSandboxes;
use helmsmith_isolation_strands_box::env::BoxConfig;
use helmsmith_isolation_strands_box::StrandsBox;
use helmsmith_kernel::child_env::terminal_process_env;
use helmsmith_plugin_host::{CommandFinder, CommandOverride, MiseInstaller, WasmEngine};
use helmsmith_programs_service::ProgramService;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::daemon::{DaemonInfo, DaemonVersion, TlsEndpoint, LISTEN_IN_USE, MOVED_TO};
use helmsmith_protocol::env::read_guard;
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_protocol::skill_packs::{default_choices, AddressRule};
use helmsmith_runtime::agents::rows::agents::{isolation_agents, sign_in_agents, AgentRows};
use helmsmith_runtime::api::{https_router, router, AppState};
use helmsmith_runtime::artifacts::{ArtifactsConfig, ArtifactsService, StorageLimits};
use helmsmith_runtime::engine::lookup::{engine_dirs, EngineLookup, DOCKER, DOCKER_BIN_FLAG};
use helmsmith_runtime::engine::{sweep_at_start, ContainerEngine, NO_ENGINE_LOOKUP};
use helmsmith_runtime::events::{BusError, DeltaHub, EventBus};
use helmsmith_runtime::feedback::FeedbackService;
use helmsmith_runtime::flow_programs::ServicePrograms;
use helmsmith_runtime::flows::runs::{FlowRuns, RunParts};
use helmsmith_runtime::flows::steps::{FlowStepRunner, StepParts};
use helmsmith_runtime::flows::{FlowsParts, FlowsService};
use helmsmith_runtime::git;
use helmsmith_runtime::intent_groups::RuntimeIntentGroups;
use helmsmith_runtime::intents::rows::intents::repository_users;
use helmsmith_runtime::intents::{IntentService, IntentServiceConfig};
use helmsmith_runtime::lifecycle::{
    acquire_instance_lock, clear_turn_settings, generate_instance_id, generate_token,
    remove_lockfile, write_lockfile, write_panic_line, IdleMonitor, LockError,
};
use helmsmith_runtime::limits::{LimitsMonitor, SysinfoProbe, SystemClock};
use helmsmith_runtime::live::own::own_sources;
use helmsmith_runtime::live::{LiveService, Registry};
use helmsmith_runtime::live_inputs::DaemonLiveInputs;
use helmsmith_runtime::monitors::{MonitorEngine, MonitorService};
use helmsmith_runtime::move_home;
use helmsmith_runtime::operations::{AutomaticGate, AutomaticRuns, OperationService};
use helmsmith_runtime::parts::close_all_open;
use helmsmith_runtime::paths::{ensure_private_real_dir, Paths};
use helmsmith_runtime::plugins::{
    builtin_plugins_dir, discover, embedded_first, guard_command_plugin_lookup,
    guard_program_lookup, guard_sandbox_lookup, load_backend, LoadedPlugin, ManagerConfig,
    PluginManager, NO_PROGRAM_LOOKUP,
};
use helmsmith_runtime::plugins::{guard_mise_lookup, mise_install_taken_away, NO_MISE_INSTALL};
use helmsmith_runtime::programs::Programs;
use helmsmith_runtime::queue::Scheduler;
use helmsmith_runtime::repo_coord::RepoCoordinator;
use helmsmith_runtime::repo_lock::RepoLocks;
use helmsmith_runtime::repositories::rows::repos::repo_folders;
use helmsmith_runtime::routine_runs::{RuntimeSoloRuns, RuntimeWorkReads};
use helmsmith_runtime::routines::run::{RoutineRuns, RunParts as RoutineRunParts};
use helmsmith_runtime::routines::tick::ClockParts;
use helmsmith_runtime::routines::{RoutineError, RoutineService, RoutinesConfig, SystemTickClock};
use helmsmith_runtime::sandbox::lookup::sandbox_dirs;
use helmsmith_runtime::sandbox::machine::Machine;
use helmsmith_runtime::sandbox::record_store::spawn_pruning;
use helmsmith_runtime::sandbox::service::{sweep_sandboxes_at_start, SandboxConfig};
use helmsmith_runtime::sandbox::{SandboxAdapters, SandboxService, NO_SANDBOX_LOOKUP};
use helmsmith_runtime::secrets::SecretsService;
use helmsmith_runtime::service::{AgentService, AgentServiceConfig};
use helmsmith_runtime::sign_ins::sources::DaemonSources;
use helmsmith_runtime::sign_ins::{SignInService, SignInServiceHandle};
use helmsmith_runtime::skill_packs::{
    SkillPacksConfig, SkillPacksError, SkillPacksService, MAX_PACK_BYTES,
};
use helmsmith_runtime::store::Store;
use helmsmith_runtime::tasks::TaskScope;
use helmsmith_runtime::terminals::{
    resolve_shell, ShellNotExecutable, StillOpen, TerminalConfig, TerminalLimits, TerminalService,
};
use helmsmith_runtime::tls::{
    self, make_server_config, TlsLimits, TlsListener, HANDSHAKE_LIMIT, HEAD_LIMIT, MAX_PER_ADDRESS,
    MAX_TLS_CONNECTIONS,
};
use tokio::net::TcpListener;

mod move_home_cli;
mod remote_ops;

const USAGE: &str = "usage: helmsmithd [--home <dir>] [--claude-bin <path>] [--agy-bin <path>] \
                     [--codex-bin <path>] [--work-bin <path>] [--git-bin <path>] [--docker-bin <path>] \
                     [--box-bin <path>] [--sbx-bin <path>] [--terminal-shell <path>] [--idle-timeout-secs <n>] [--no-idle-exit] [--listen <ip>:<port>] [--version]\n\
                     remote subcommands: status, stop, log, tools, start, activate, verify-copy";
/// The flag that gives Strands Box's file: the program finder's override for
/// `box` and the sandbox service's flag for Strands Box are the same.
const BOX_BIN_FLAG: &str = "--box-bin";
/// The flag that gives Docker Sandboxes' file: the program finder's override
/// for `sbx` and the sandbox service's flag for Docker Sandboxes are the same.
const SBX_BIN_FLAG: &str = "--sbx-bin";
const EXIT_USAGE: u8 = 2;
const EXIT_ALREADY_RUNNING: u8 = 3;
/// The `--listen` address could not be bound.
const EXIT_CANNOT_LISTEN: u8 = 4;

const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(600);
/// A running turn with no harness output for this long is shown as quiet.
const QUIET_AFTER: Duration = Duration::from_secs(30);
/// Events kept for clients that reconnect with `since`.
const EVENT_BUFFER: usize = 4096;
/// How long open requests get to finish once shutdown starts.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
struct Options {
    /// `None` means the home from the environment and what is on disk
    /// (`HELMSMITH_RUNTIME_HOME`, `SMITHAGENTS_HOME`, an old home not yet
    /// moved, else `~/.helmsmith/runtime`).
    home: Option<PathBuf>,
    claude_bin: PathBuf,
    /// `--agy-bin`: what the command `agy` is, as `--claude-bin` is for
    /// `claude` ([`program_finder`]). Defaults to the command's own name,
    /// which overrides nothing.
    agy_bin: PathBuf,
    /// `--codex-bin`: what the command `codex` is, as `--claude-bin` is for
    /// `claude` ([`program_finder`]). Defaults to the command's own name,
    /// which overrides nothing.
    codex_bin: PathBuf,
    /// `--work-bin`: what the command `work` is (the built-in command plugin
    /// of workbrokr runs it), as `--claude-bin` is for `claude`
    /// ([`program_finder`]). Defaults to the command's own name, which
    /// overrides nothing.
    work_bin: PathBuf,
    /// The git program; repositories without source control need none.
    git_bin: PathBuf,
    /// `--docker-bin`: what the command `docker` is, as `--claude-bin` is for
    /// `claude` ([`engine_lookup`]). Defaults to the command's own name,
    /// which overrides nothing.
    docker_bin: PathBuf,
    /// `--box-bin`: what the command `box` is (Strands Box's), as
    /// `--claude-bin` is for `claude` ([`program_finder`]). Defaults to the
    /// command's own name, which overrides nothing.
    box_bin: PathBuf,
    /// `--sbx-bin`: what the command `sbx` is (Docker Sandboxes'), as
    /// `--box-bin` is for `box` ([`program_finder`]). Defaults to the
    /// command's own name, which overrides nothing.
    sbx_bin: PathBuf,
    /// `--terminal-shell`: the program an agent's terminal runs. `None`: the
    /// person's own shell ([`resolve_shell`]).
    terminal_shell: Option<PathBuf>,
    idle_timeout: Duration,
    /// False with `--no-idle-exit`: the daemon then never exits for being
    /// idle, only for a signal.
    idle_exit: bool,
    /// `--listen`: also serve the API over HTTPS on this address.
    listen: Option<SocketAddr>,
}

// One value, made once at the start: the size of `Run` costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, PartialEq)]
enum Invocation {
    Run(Options),
    Help,
    /// `--version`: print [`DaemonVersion::line`] and exit.
    Version,
}

/// `--version` anywhere among the arguments wins over everything else,
/// an argument that is not valid included: whatever a wrapper puts before
/// it, a client asking for the version gets the line or nothing.
fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Invocation, String> {
    let args: Vec<OsString> = args.into_iter().collect();
    if args.iter().any(|arg| arg == "--version") {
        return Ok(Invocation::Version);
    }
    let mut opts = Options {
        home: None,
        claude_bin: PathBuf::from("claude"),
        agy_bin: PathBuf::from("agy"),
        codex_bin: PathBuf::from("codex"),
        work_bin: PathBuf::from("work"),
        git_bin: PathBuf::from("git"),
        docker_bin: PathBuf::from("docker"),
        box_bin: PathBuf::from("box"),
        sbx_bin: PathBuf::from("sbx"),
        terminal_shell: None,
        idle_timeout: DEFAULT_IDLE_TIMEOUT,
        idle_exit: true,
        listen: None,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str() else {
            return Err(format!("unknown argument {arg:?}"));
        };
        match flag {
            "-h" | "--help" => return Ok(Invocation::Help),
            "--home" => opts.home = Some(flag_value(&mut args, flag)?.into()),
            "--claude-bin" => opts.claude_bin = flag_value(&mut args, flag)?.into(),
            "--agy-bin" => opts.agy_bin = flag_value(&mut args, flag)?.into(),
            "--codex-bin" => opts.codex_bin = flag_value(&mut args, flag)?.into(),
            "--work-bin" => opts.work_bin = flag_value(&mut args, flag)?.into(),
            "--git-bin" => opts.git_bin = flag_value(&mut args, flag)?.into(),
            "--docker-bin" => opts.docker_bin = flag_value(&mut args, flag)?.into(),
            BOX_BIN_FLAG => opts.box_bin = flag_value(&mut args, flag)?.into(),
            SBX_BIN_FLAG => opts.sbx_bin = flag_value(&mut args, flag)?.into(),
            "--terminal-shell" => opts.terminal_shell = Some(flag_value(&mut args, flag)?.into()),
            "--idle-timeout-secs" => {
                let raw = flag_value(&mut args, flag)?;
                let secs = raw
                    .to_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| format!("{flag} expects whole seconds, got {raw:?}"))?;
                opts.idle_timeout = Duration::from_secs(secs);
            }
            "--no-idle-exit" => opts.idle_exit = false,
            "--listen" => {
                let raw = flag_value(&mut args, flag)?;
                let address = raw
                    .to_str()
                    .and_then(|s| s.parse::<SocketAddr>().ok())
                    .ok_or_else(|| format!("{flag} expects <ip>:<port>, got {raw:?}"))?;
                opts.listen = Some(address);
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    Ok(Invocation::Run(opts))
}

fn flag_value(args: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<OsString, String> {
    match args.next() {
        Some(v) if !v.is_empty() => Ok(v),
        _ => Err(format!("{flag} needs a value")),
    }
}

/// `--home` when given, else the home from the environment and what is on
/// disk ([`Paths::from_env`]: `HELMSMITH_RUNTIME_HOME`, `SMITHAGENTS_HOME`,
/// an old `~/.smithagents` not yet moved, else `~/.helmsmith/runtime`), made
/// absolute so stored worktree paths do not depend on the working directory.
///
/// A home whose path is not UTF-8 is refused: the worktrees under it are
/// stored as text and sent as JSON, in answers and in events, and neither
/// can hold such a path. So is the default home under
/// `HELMSMITH_NO_REAL_HOME` ([`HomeError::Refused`]).
fn resolve_paths(home: Option<PathBuf>) -> Result<Paths, HomeError> {
    let home = match home {
        Some(home) => home,
        None => Paths::from_env().map_err(HomeError::Refused)?.home,
    };
    let home = std::path::absolute(home).map_err(HomeError::Io)?;
    if home.to_str().is_none() {
        return Err(HomeError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the home directory must be a UTF-8 path",
        )));
    }
    Ok(Paths { home })
}

/// Why a daemon does not open a home that holds `moved-to`. It names no
/// path.
const MOVED_HOME_REFUSED: &str =
    "This data folder was moved to Helmsmith's new folder, so it is not opened here.";

/// Whether the home holds `moved-to`, readable or not: its data was moved,
/// and a daemon opening it would fork the work. Go back removes the marker
/// before anything starts again.
fn was_moved(paths: &Paths) -> bool {
    std::fs::symlink_metadata(paths.home.join(MOVED_TO)).is_ok()
}

/// Why [`resolve_paths`] gave no home.
#[derive(Debug)]
enum HomeError {
    /// The default home under `HELMSMITH_NO_REAL_HOME`: the daemon stops
    /// with the refusal's sentence alone.
    Refused(helmsmith_protocol::daemon::HomeRefused),
    Io(io::Error),
}

fn main() -> ExitCode {
    let raw_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) =
        remote_ops::try_dispatch(&raw_args).or_else(|| move_home_cli::try_dispatch(&raw_args))
    {
        return code;
    }
    let opts = match parse_args(raw_args) {
        Ok(Invocation::Run(opts)) => opts,
        Ok(Invocation::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        // Before logging, the lock or the home: nothing is created or written.
        Ok(Invocation::Version) => {
            println!("{}", DaemonVersion::this_build().line());
            return ExitCode::SUCCESS;
        }
        Err(msg) => {
            eprintln!("helmsmithd: {msg}\n{USAGE}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    init_logging();
    // Right after logging, before anything can panic: Rust's own hook
    // prints a panic's message to standard error, the daemon's log, and a
    // message can quote a value or the text of secrets.toml.
    std::panic::set_hook(Box::new(|info| {
        let _ = write_panic_line(info, &mut io::stderr().lock());
    }));
    let terminals = match terminal_config(opts.terminal_shell.as_deref()) {
        Ok(terminals) => terminals,
        Err(refused) => {
            eprintln!("helmsmithd: {refused}");
            return ExitCode::FAILURE;
        }
    };
    // Before anything runs git. Nothing does at start: where git is not
    // installed, running it can open the system's dialog offering to
    // install it, and a daemon whose repositories are all plain folders needs none.
    git::set_program(opts.git_bin.clone());

    let paths = match resolve_paths(opts.home.clone()) {
        Ok(paths) => paths,
        Err(HomeError::Refused(refused)) => {
            eprintln!("helmsmithd: {refused}");
            return ExitCode::FAILURE;
        }
        Err(HomeError::Io(e)) => {
            eprintln!("helmsmithd: could not resolve the home directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    // Before the lock, so a moved home is left as it is.
    if was_moved(&paths) {
        eprintln!("helmsmithd: {MOVED_HOME_REFUSED}");
        return ExitCode::FAILURE;
    }
    // Held until main returns; the lockfile is removed before that.
    let _instance = match acquire_instance_lock(&paths) {
        Ok(lock) => lock,
        Err(LockError::AlreadyRunning) => {
            eprintln!(
                "helmsmithd: another daemon is already running for {}",
                paths.home.display()
            );
            return ExitCode::from(EXIT_ALREADY_RUNNING);
        }
        Err(e) => {
            eprintln!("helmsmithd: {e}");
            return ExitCode::FAILURE;
        }
    };
    // Again under the lock: a move that held it while this daemon waited
    // for it marks the home before letting go.
    if was_moved(&paths) {
        eprintln!("helmsmithd: {MOVED_HOME_REFUSED}");
        return ExitCode::FAILURE;
    }
    // Only the daemon holding the lock clears them, before any turn starts.
    clear_turn_settings(&paths);
    // After the lock, so a second daemon for the home still exits 3; before
    // anything starts, so a taken port leaves nothing behind.
    let https = match opts.listen {
        None => None,
        Some(address) => match std::net::TcpListener::bind(address) {
            Ok(listener) => Some(listener),
            Err(e) => {
                // "In use" has a word of its own, for a client to read: the
                // system's sentence after it is not one to match.
                let in_use = if e.kind() == io::ErrorKind::AddrInUse {
                    format!("{LISTEN_IN_USE}: ")
                } else {
                    String::new()
                };
                eprintln!("helmsmithd: could not listen on {address}: {in_use}{e}");
                return ExitCode::from(EXIT_CANNOT_LISTEN);
            }
        },
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("helmsmithd: could not start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(run(&paths, opts, terminals, https));
    // Turns still in flight are dropped here, which kills their processes.
    runtime.shutdown_timeout(Duration::from_secs(1));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("helmsmithd stopped: {e}");
            ExitCode::FAILURE
        }
    }
}

/// What every terminal of this daemon is started with: the shell `flag`
/// gives, else the person's own, and this process's environment without the
/// daemon's variables, both read once, here.
fn terminal_config(flag: Option<&Path>) -> Result<TerminalConfig, ShellNotExecutable> {
    let env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let own = env.iter().find(|(name, _)| name == "SHELL");
    let shell = resolve_shell(flag, own.map(|(_, shell)| shell.as_os_str()))?;
    Ok(TerminalConfig {
        shell,
        env: terminal_process_env(env),
        limits: TerminalLimits::default(),
        // Found with the agent programs, in `run`.
        sidekick: None,
    })
}

/// The agents' terminals, each ended with its agent. They are no work of
/// `tasks`, which would keep an idle daemon from its exit: a terminal alone
/// never does.
fn start_terminals(
    config: TerminalConfig,
    store: &Store,
    bus: &EventBus,
    tasks: &TaskScope,
) -> Result<TerminalService, BusError> {
    let terminals = TerminalService::new(config);
    let store = store.clone();
    let still_open: StillOpen = Arc::new(move |agent| {
        let store = store.clone();
        Box::pin(async move {
            // A store that cannot be read says nothing of the agent, and its
            // terminals are left as they are: no route reaches them while the
            // agent is closed, and they end after their ten detached minutes.
            store
                .get_agent(agent)
                .await
                .map_or(true, |agent| agent.is_some_and(|a| a.closed_at.is_none()))
        })
    });
    terminals.follow_closes(bus.subscribe(None)?.live, tasks.child_token(), still_open);
    Ok(terminals)
}

/// `HELMSMITH_POLISH_MODEL`, else (when it is unset or empty) its name from
/// before the rename, `SMITHAGENTS_POLISH_MODEL`, which is then said once in the log (never
/// the value). A value that is not UTF-8 is none.
fn polish_model_env() -> Option<String> {
    use helmsmith_protocol::env::{
        old_name_read, read_renamed, Renamed, OLD_POLISH_MODEL, POLISH_MODEL,
    };

    match read_renamed(POLISH_MODEL, OLD_POLISH_MODEL) {
        Renamed::New(value) => value.into_string().ok(),
        Renamed::Old(value) => {
            tracing::info!("{}", old_name_read(OLD_POLISH_MODEL, POLISH_MODEL));
            value.into_string().ok()
        }
        Renamed::Unset => None,
    }
}

/// The model for polish passes: unset or blank means the CLI's default.
fn polish_model_from(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// `https` is the `--listen` address, bound.
async fn run(
    paths: &Paths,
    opts: Options,
    mut terminals: TerminalConfig,
    https: Option<std::net::TcpListener>,
) -> Result<(), Box<dyn Error>> {
    // Registered before the lockfile exists, so a signal cannot leave it behind.
    let signal = shutdown_signal()?;
    paths.ensure_dirs()?;
    let store = Store::open(&paths.db_path()).await?;
    // Turns recorded as running belonged to a previous process and died with it.
    let stale = store.mark_stale_running_agents_dead().await?;
    tracing::info!(
        count = stale,
        "marked agents left working or quiet by a previous daemon as dead"
    );
    // Their turns' open parts too: each is closed as a turn's end closes it.
    // The two counts are apart, not a total and a share of it: `closed` the
    // rows whose parts were read, `undecoded` those closed without reading.
    let (closed, undecoded) = close_all_open(&store).await?;
    tracing::info!(
        closed,
        undecoded,
        "closed the parts a previous daemon left open"
    );
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let token = generate_token()?;
    let instance_id = generate_instance_id()?;
    // The certificate is made here, at each start, and kept in memory only.
    let (https, tls) = match https {
        Some(listener) => {
            listener.set_nonblocking(true)?;
            let listener = TcpListener::from_std(listener)?;
            let address = listener.local_addr()?;
            let (config, fingerprint) = make_server_config()?;
            let limits = TlsLimits {
                handshake: HANDSHAKE_LIMIT,
                head: HEAD_LIMIT,
                max_open: MAX_TLS_CONNECTIONS,
                max_per_address: MAX_PER_ADDRESS,
            };
            let endpoint = TlsEndpoint {
                port: address.port(),
                fingerprint,
            };
            let listener = TlsListener::new(listener, config, limits);
            (Some((listener, address)), Some(endpoint))
        }
        None => (None, None),
    };

    let tasks = TaskScope::new();
    // Records a sandbox tool kept are pruned now and once a day.
    spawn_pruning(store.clone(), &tasks);
    let bus = EventBus::new(EVENT_BUFFER);
    let deltas = DeltaHub::new();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone(), repository_users(&store));
    // A clone a stopped daemon left mid-way leaves only its empty template folders.
    repo_coord.remove_clone_templates().await;
    let (kicker, sched_rx) = Scheduler::channel();
    let no_lookup = read_guard(NO_PROGRAM_LOOKUP);
    if let Some(line) = guard_notice(no_lookup.as_deref()) {
        tracing::info!("{line}");
    }
    let no_engine_lookup = read_guard(NO_ENGINE_LOOKUP);
    if let Some(line) = engine_guard_notice(no_engine_lookup.as_deref()) {
        tracing::info!("{line}");
    }
    let no_sandbox_lookup = read_guard(NO_SANDBOX_LOOKUP);
    if let Some(line) = sandbox_guard_notice(no_sandbox_lookup.as_deref()) {
        tracing::info!("{line}");
    }
    let commands = program_finder(&opts, no_lookup.as_deref(), no_sandbox_lookup.as_deref());
    // Read once, for both: under the switch the daemon installs no mise and
    // looks none of this computer's up.
    let no_mise_install = read_guard(NO_MISE_INSTALL);
    if let Some(line) = mise_notice(no_mise_install.as_deref()) {
        tracing::info!("{line}");
    }
    let commands = guard_mise_lookup(commands, no_mise_install.as_deref());
    // A sidekick runs the Claude Code a turn would, found once, here: under the program
    // guard, only where --claude-bin names it.
    terminals.sidekick = commands.find("claude");
    let mise = mise_installer(no_mise_install, std::env::var_os("HOME"));
    // Strands Box's and Docker Sandboxes' adapters: their plugins are honoured
    // and the programs status lists the tools. The daemon never installs,
    // updates or configures `box` or `sbx`.
    let sandbox_adapters = SandboxAdapters::default()
        .with(SandboxKind::StrandsBox, Arc::new(strands_box(paths)))
        .with(
            SandboxKind::DockerSandboxes,
            Arc::new(docker_sandboxes(paths, repo_coord.git_locks())),
        );
    let (plugins, secrets) =
        start_plugins(paths, &store, &bus, commands, mise, &sandbox_adapters).await?;
    let engine = ContainerEngine::new(
        engine_lookup(&opts, no_engine_lookup.as_deref()),
        store.clone(),
        isolation_agents(&store),
    );
    let agy_folders = settle_a_moved_home(&store, paths, &engine).await;
    let sandboxes = sandbox_service(
        &opts,
        sandbox_adapters,
        no_sandbox_lookup.as_deref(),
        &plugins,
        &store,
    );
    // Cloned before `with_sandboxes` takes the service.
    let sweeping_sandboxes = sandboxes.clone();
    let program_service = ProgramService::new(plugins.clone())
        .with_engine(engine.clone())
        .with_sandboxes(sandboxes)
        .with_agy(agy_folders)
        .with_agent_env_names(secrets.clone(), std::env::vars_os().collect());
    // Connected before anything can run a turn: a turn reads the monitor
    // once, at its start, and one started earlier would record nothing. Made
    // before the program service is cloned or started, so its plan runs,
    // the start's first among them, record their readings here.
    let limits = LimitsMonitor::new(
        store.clone(),
        repo_folders(&store),
        bus.clone(),
        paths.home.clone(),
        Arc::new(SysinfoProbe::new()),
        Arc::new(SystemClock),
        Some(kicker.as_kick()),
    )
    .with_agy_default_model(program_service.default_model(AgentProgram::Agy))
    .with_agy_key_use(program_service.agy_key_use());
    let program_service = program_service
        .with_plan_readings(limits.clone(), tasks.clone())
        .with_holds(store.clone(), Arc::new(SystemClock))
        .await?;
    // After `mark_stale_running_agents_dead`: a crash's agents are open
    // `Dead` rows by now. Every container path waits behind the gate until
    // the sweep is done; it runs only when the engine is wanted.
    let sweep_gate = engine.begin_sweep();
    tasks.spawn(sweep_at_start(
        engine.clone(),
        store.clone(),
        paths.home.clone(),
        sweep_gate,
    ));
    // The same for each sandbox tool: what closed agents and earlier turns
    // left is cleaned before anything is prepared. A tool whose file the
    // lookup does not find is not run.
    let sandbox_gate = sweeping_sandboxes.begin_sweep();
    tasks.spawn(sweep_sandboxes_at_start(sweeping_sandboxes, sandbox_gate));
    let held_programs = program_service.clone();
    let program_handle = program_service.start(bus.clone(), tasks.child_token());
    let (sign_ins, sign_in_handle) = start_sign_ins(
        &store,
        &secrets,
        &plugins,
        &program_service,
        paths,
        &bus,
        &tasks,
    );
    let programs = Programs::new(program_service.clone(), tasks.clone());
    let harness: Arc<dyn Harness> = Arc::new(programs);
    // The gate answers from the last sample and never waits for one, and
    // before the first a memory or disk floor holds nothing: while a limit is
    // on, the scheduler's first pass is judged on this one (a disk read is
    // given up on after its timeout, so it ends). With every limit off none
    // is waited for; the sampler takes the first at once.
    limits.sample_at_start().await;
    let skill_packs = open_skill_packs(&store, paths, &bus, &tasks).await;
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: harness.clone(),
        paths: paths.clone(),
        quiet_after: QUIET_AFTER,
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: Some(limits.clone()),
        programs: Some(program_service.clone()),
        // The sign-in service answers for the secrets service: it adds the
        // program's own sign-in folder and holds an assignment that is gone.
        // The secrets service stays in `AppState` for its own routes.
        agent_env: Some(Arc::new(sign_ins.clone())),
    });
    // Before anything can run a turn.
    service.set_skill_packs(skill_packs.clone());
    // A CLI a stopped daemon left open is held before anything can run a turn of its agent,
    // then ended and brought into the chat.
    let left = service.resume_cli_imports().await?;
    tracing::info!(count = left, "CLIs to bring into the chat");
    // A CLI's end has Claude Code's sign-in checked again: a `/login` or a `/logout` in it
    // changes the sign-in for every agent of it.
    let checks = sign_ins.clone();
    service.set_sign_in_check(Arc::new(move || {
        let checks = checks.clone();
        tokio::spawn(async move {
            let _ = checks.request_check(Some("agents:claude_code")).await;
        });
    }));
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness,
        agents: service.clone(),
        paths: paths.clone(),
        kicker: Some(kicker),
        tasks: tasks.clone(),
    })
    .with_polish_model(polish_model_from(polish_model_env()));
    // No Reference may name a key in the home of the OS user the daemon runs as.
    intents.set_user_home(user_home(std::env::var_os("HOME")));
    // Polish passes that were running when the last daemon died are marked
    // failed, so the user can retry them. Must precede the scheduler.
    let recovered = intents.recover().await?;
    tracing::info!(count = recovered, "recovered intents left polishing");
    // The artifacts sit below intents: the daemon answers an intent's group.
    let artifacts = open_artifacts(&store, paths, &bus, (&tasks, &service)).await;
    // An artifact a Reference names is copied from the artifacts kept here.
    intents.set_artifacts(artifacts.clone());
    let routines = open_routines(&store, &bus).await;
    // Calls of prompt-based operations the last daemon left starting are
    // settled by what was made; then the records folders of finished calls
    // go, and each call's goes when its agent is closed.
    let operations = OperationService::new(
        store.clone(),
        bus.clone(),
        plugins.clone(),
        service.clone(),
        intents.clone(),
        None,
    );
    operations.recover(&tasks).await?;
    operations.start_housekeeping(&tasks).await;
    // One gate for every automatic start: the routines' runs count in the
    // operations' slot and day, and are wired, and what a stopped daemon
    // left is settled, all before the monitors' first pass, so no alert of
    // it is decided by operations alone or against stale rows.
    let gate = AutomaticGate::new(operations);
    if let Some(routines) = &routines {
        routines.set_runs(RoutineRunParts {
            gate: Arc::new(gate.clone()),
            solo: Arc::new(RuntimeSoloRuns {
                intents: intents.clone(),
                agents: service.clone(),
                store: store.clone(),
            }),
            work: Arc::new(RuntimeWorkReads {
                store: store.clone(),
                intents: helmsmith_runtime::intents::rows::intents::agent_intents(&store),
            }),
            tasks: tasks.clone(),
        });
        gate.set_other(Arc::new(routines.clone()));
        // Runs a routine's stopped daemon left starting are settled by the
        // intents made, then runs whose intent was made and never sent are
        // resolved, before the clock's first tick and the scheduler's first
        // pass.
        if let Err(e) = routines.settle_at_start().await {
            let kind = match &e {
                RoutineError::Store(e) => e.class(),
                _ => "other",
            };
            tracing::warn!(kind, "the routines' runs could not be settled at the start");
        }
        if let Err(RoutineError::Store(e)) = routines.settle_runs_at_start().await {
            tracing::warn!(
                kind = e.class(),
                "the routines' unsent runs could not be settled at the start"
            );
        }
    }
    // Only now: a call left starting is settled before an automatic run's
    // slot counts it, and an alert of the first pass already has its
    // operation checked.
    let (monitors, monitor_engine) = start_monitors(
        &store,
        &bus,
        &plugins,
        &tasks,
        AutomaticRuns::new(gate.clone(), tasks.clone()),
    );
    // Runs a first pass at once, so queued intents whose dependencies
    // resolved while the daemon was down start now.
    let scheduler = Scheduler::spawn(
        sched_rx,
        intents.clone(),
        service.clone(),
        store.clone(),
        bus.clone(),
    );
    // Each due time passes the shared gate under its lock. The clock is not
    // one of the daemon's tasks.
    let routine_clock = routines.as_ref().map(|routines| {
        routines.start_clock(
            ClockParts {
                due_runs: Arc::new(RoutineRuns::new(routines.clone())),
                starts: Some(gate.starts().mutex()),
            },
            tasks.child_token(),
        )
    });
    let sampler = limits.spawn_sampler();
    let ws_clients = Arc::new(AtomicUsize::new(0));
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        repo_coord,
        plugins.clone(),
        paths.clone(),
        tasks.clone(),
    );
    // Uploads and worktrees of submissions a previous daemon did not finish.
    // Only one daemon runs per home, and none is served yet.
    feedback.remove_leftovers().await;
    let flows = FlowsService::new(FlowsParts {
        store: store.clone(),
        paths: paths.clone(),
        bus: bus.clone(),
        tasks: tasks.clone(),
        feedback: Some(feedback.clone()),
        programs: Arc::new(ServicePrograms(Some(program_service.clone()))),
    });
    // What a save a previous daemon did not finish left.
    flows.remove_leftovers().await;
    // Agent steps run as step intents of the daemon's own agents.
    let steps = FlowStepRunner::new(StepParts {
        store: store.clone(),
        intents: intents.clone(),
        agents: service.clone(),
        flows: flows.clone(),
        tasks: tasks.clone(),
        programs: Arc::new(ServicePrograms(Some(program_service.clone()))),
    });
    let flow_runs = flow_runs_of(
        RunParts {
            store: store.clone(),
            bus: bus.clone(),
            tasks: tasks.clone(),
            clock: Arc::new(SystemClock),
            runner: steps.clone(),
            flows: Some(flows.clone()),
            intents: Some(intents.clone()),
        },
        &steps,
        &service,
    )
    .await;
    let terminals = start_terminals(terminals, &store, &bus, &tasks)?;
    // The live sources read CPU and memory through a probe of their own:
    // a second reader of the limits monitor's would shorten the span of
    // the mean that holds the queue.
    let live = LiveService::new(
        Registry::new(own_sources(
            Arc::new(DaemonLiveInputs {
                store: store.clone(),
                limits: Some(limits.clone()),
            }),
            bus.clone(),
            Arc::new(SysinfoProbe::new()),
        )),
        tasks.clone(),
    );
    let state = AppState {
        service: service.clone(),
        intents,
        feedback,
        bus,
        deltas,
        store: store.clone(),
        plugins: plugins.clone(),
        secrets,
        limits: Some(limits.clone()),
        programs: Some(program_service),
        sign_ins: Some(sign_ins.clone()),
        monitors: Some(monitors.clone()),
        flows: Some(flows),
        flow_runs: Some(flow_runs),
        terminals: Some(terminals.clone()),
        live: Some(live),
        skill_packs,
        artifacts: artifacts.clone(),
        routines: routines.clone(),
        tasks: tasks.clone(),
        token: Arc::from(token.as_str()),
        instance_id: Arc::from(instance_id.as_str()),
        ws_clients: Arc::clone(&ws_clients),
        started_at: Instant::now(),
    };
    // Once the state is made, the listener files what open agents left and
    // each turn's end after it.
    if let Some(artifacts) = &artifacts {
        artifacts.follow();
    }
    let info = DaemonInfo {
        pid: std::process::id(),
        port,
        token: token.into(),
        version: helmsmith_protocol::VERSION.to_owned(),
        tls,
    };
    write_lockfile(paths, &info)?;
    tracing::info!(
        pid = info.pid,
        port,
        version = %info.version,
        home = %paths.home.display(),
        "listening on 127.0.0.1"
    );
    // The address, never the fingerprint.
    if let Some((_, address)) = &https {
        tracing::info!(%address, "listening for HTTPS");
    }

    // A submission whose client went away still runs: the daemon stopping
    // under it would leave a commit without its record. An intent a limit
    // holds waits for the hold to end, often by the clock alone: a daemon
    // that went away would start it only when next started. An install, of
    // up to 30 minutes, asked for by a script with no app connected, would
    // be dropped in its middle.
    let running_submissions = state.feedback.clone();
    // An approved action run is carried out whether a client waits or not.
    let running_actions = plugins.clone();
    let installs = plugins.clone();
    let active_tasks = tasks.clone();
    let scheduler_passing = scheduler.busy_flag();
    // A monitor that is on keeps the daemon up: it never needs a client open.
    let watching = monitors;
    // A scheduled routine that is on, or a run waiting to start, keeps the
    // daemon up: it fires with no client open.
    let keeping_up = routines.clone();
    // The work in flight besides agents' turns: what `/v1/health` says as
    // `busy`, so an update restarts a daemon with none and no agent working
    // without asking. What survives a restart or is no work (the monitors'
    // watching, intents waiting on a limit or a held program) is not in it.
    let in_flight: Arc<dyn Fn() -> usize + Send + Sync> = Arc::new(move || {
        running_submissions.running_submissions()
            + running_actions.busy_runs()
            + usize::from(installs.installing())
            + usize::from(scheduler_passing.load(Ordering::Acquire))
            + active_tasks.active_count()
    });
    let reported = Arc::clone(&in_flight);
    helmsmith_runtime::api::report_work_in_flight(move || reported());
    let idle = opts.idle_exit.then(|| {
        IdleMonitor::new(opts.idle_timeout, ws_clients, move || {
            watching.watching()
                + keeping_up.as_ref().map_or(0, RoutineService::keeping_up)
                + service.running_agent_count()
                + limits.waiting()
                + held_programs.waiting()
                + in_flight()
        })
    });
    // With `--no-idle-exit` only a signal stops the daemon.
    let stop = async move {
        match idle {
            Some(idle) => tokio::select! {
                () = idle.wait_idle_exit() => tracing::info!("idle, shutting down"),
                name = signal => tracing::info!("received {name}, shutting down"),
            },
            None => {
                let name = signal.await;
                tracing::info!("received {name}, shutting down");
            }
        }
    };
    let https = https.map(|(listener, _)| listener);
    let served = serve(listener, https, state, stop).await;
    // Each shell is ended with what it started, and a request still open
    // can start no other.
    terminals.shutdown().await;
    // Cancel active turns, polish jobs, and detached service calls, then wait up to SHUTDOWN_GRACE.
    tasks.shutdown(SHUTDOWN_GRACE).await;
    // A turn whose task ended too late to remove its container leaves none.
    let removed = engine.remove_in_flight().await;
    if removed > 0 {
        tracing::info!(count = removed, "removed containers left running at stop");
    }
    program_handle.shutdown().await;
    monitor_engine.shutdown().await;
    if let Some(routine_clock) = routine_clock {
        routine_clock.shutdown().await;
    }
    // A check in flight is dropped and its process group killed; none is
    // waited for, and none outlives the store.
    sign_in_handle.shutdown().await;
    // No sample wakes the scheduler once it has stopped; a sample in
    // progress is cut short, a disk read that hangs left to its thread.
    sampler.shutdown().await;
    // Let a pass in progress finish before the runtime goes away.
    scheduler.shutdown().await;
    plugins.shutdown().await;
    store.close().await;
    remove_lockfile(paths);
    Ok(served?)
}

/// Builds the sign-in service over the daemon's own parts and starts it:
/// its checks of Claude Code at the start, on the interval and after a
/// change. It runs on a tracker of its own, never on `tasks`, so a check
/// never keeps the daemon from its idle exit; its token is a child of the
/// daemon's, so a stopping daemon waits for no check. Nothing here delays
/// readiness: the start's checks run in the service's own tasks.
/// Before the program service: at a start on a moved home, the sign-in
/// folders that stayed in the old home are stored once
/// ([`move_home::settle_moved_home`]) and the sweep also lists the old home's
/// label. Answers agy's folders, its own folder the stored one when the
/// record holds one, kept: only checked at each run, never made, so a run
/// after the old home was removed says the folder is gone. A failure is
/// logged by a fixed sentence: the start goes on with the home's own
/// folders.
async fn settle_a_moved_home(store: &Store, paths: &Paths, engine: &ContainerEngine) -> AgyFolders {
    match move_home::settle_moved_home(store, &paths.home).await {
        Ok(Some(moved)) => engine.sweep_also_home_label(moved.label),
        Ok(None) => {}
        Err(_) => tracing::warn!("a moved home's sign-in folders could not be settled"),
    }
    let mut folders = AgyFolders::of(paths);
    let record = helmsmith_runtime::sign_ins::record::load(store).await;
    // Never made again: made, it would bring back the old home it was in.
    if let Some(stored) = record.own_folder_of(AgentProgram::Agy) {
        folders.home = stored.to_path_buf();
        folders.kept = true;
    }
    folders
}

/// The artifacts, within the default limits. Where their folder or rows
/// cannot be read, the daemon starts without them: their routes answer 503
/// and nothing is filed. Only the failure's kind is logged, never a path.
async fn open_artifacts(
    store: &Store,
    paths: &Paths,
    bus: &EventBus,
    (tasks, agents): (&TaskScope, &AgentService),
) -> Option<ArtifactsService> {
    let config = ArtifactsConfig {
        store: store.clone(),
        paths: paths.clone(),
        bus: bus.clone(),
        tasks: tasks.clone(),
        intents: Arc::new(RuntimeIntentGroups {
            store: store.clone(),
        }),
        limits: StorageLimits::default(),
        // What a reviewer's copies did, read by the agents' service.
        changes: Arc::new(agents.clone()),
    };
    match ArtifactsService::open(config).await {
        Ok(service) => Some(service),
        Err(e) => {
            tracing::warn!(
                kind = e.class(),
                "the artifacts could not be read; the daemon runs without them"
            );
            None
        }
    }
}

/// The routines, over the computer's clocks. Where their rows cannot be
/// read, the daemon starts without them: their routes answer 503. Only the
/// failure's kind is logged.
async fn open_routines(store: &Store, bus: &EventBus) -> Option<RoutineService> {
    let config = RoutinesConfig {
        store: store.clone(),
        bus: bus.clone(),
        clock: Arc::new(SystemTickClock::new()),
    };
    match RoutineService::open(config).await {
        Ok(service) => Some(service),
        Err(e) => {
            tracing::warn!(
                kind = e.class(),
                "the routines could not be read; the daemon runs without them"
            );
            None
        }
    }
}

/// The skill packs, with the default catalogue and https addresses only.
/// Where the list cannot be read, the daemon starts without them: their
/// routes answer 503 and no turn is given a pack. Only the failure's kind is
/// logged.
async fn open_skill_packs(
    store: &Store,
    paths: &Paths,
    bus: &EventBus,
    tasks: &TaskScope,
) -> Option<SkillPacksService> {
    let config = SkillPacksConfig {
        store: store.clone(),
        paths: paths.clone(),
        bus: bus.clone(),
        tasks: tasks.clone(),
        catalogue: default_choices(),
        rule: AddressRule::HttpsOnly,
        fetch_within: git::FETCH_WITHIN,
        max_bytes: MAX_PACK_BYTES,
    };
    match SkillPacksService::open(config).await {
        Ok(service) => Some(service),
        Err(e) => {
            let kind = match &e {
                SkillPacksError::Store(e) => e.class(),
                _ => "other",
            };
            tracing::warn!(
                kind,
                "the skill packs could not be read; the daemon runs without them"
            );
            None
        }
    }
}

fn start_sign_ins(
    store: &Store,
    secrets: &SecretsService,
    plugins: &PluginManager,
    programs: &ProgramService,
    paths: &Paths,
    bus: &EventBus,
    tasks: &TaskScope,
) -> (SignInService, SignInServiceHandle) {
    let sources = DaemonSources::new(
        store.clone(),
        sign_in_agents(store),
        secrets.clone(),
        plugins.clone(),
        programs.clone(),
        paths.home.clone(),
    );
    let service = SignInService::new(Arc::new(sources), bus, tasks.child_token());
    let handle = service.start(bus);
    (service, handle)
}

/// `CommandFinder::default()` with the overrides the six flags make:
/// `--claude-bin` for `claude`, `--agy-bin` for `agy`, `--codex-bin` for
/// `codex`, `--work-bin` for `work`, `--box-bin` for `box` and `--sbx-bin` for
/// `sbx`. When `no_lookup`, the value of HELMSMITH_NO_PROGRAM_LOOKUP, is
/// exactly `1`, each of the three agent programs that no flag overrides is
/// never looked up ([`guard_program_lookup`]), and `work` likewise, silently
/// ([`guard_command_plugin_lookup`]). When `no_sandbox_lookup`, the value of
/// HELMSMITH_NO_SANDBOX_LOOKUP, is exactly `1`, `box` and `sbx` are never
/// looked up either ([`guard_sandbox_lookup`], which keeps an overridden
/// command): under the guard each is looked up only where its flag
/// (`--box-bin`, `--sbx-bin`) names it.
fn program_finder(
    opts: &Options,
    no_lookup: Option<&OsStr>,
    no_sandbox_lookup: Option<&OsStr>,
) -> CommandFinder {
    let finder = [
        ("--claude-bin", &opts.claude_bin, "claude"),
        ("--agy-bin", &opts.agy_bin, "agy"),
        ("--codex-bin", &opts.codex_bin, "codex"),
        ("--work-bin", &opts.work_bin, "work"),
        (BOX_BIN_FLAG, &opts.box_bin, "box"),
        (SBX_BIN_FLAG, &opts.sbx_bin, "sbx"),
    ]
    .into_iter()
    .fold(
        CommandFinder::default(),
        |finder, (flag, value, command)| match CommandOverride::from_flag(flag, value, command) {
            Some(over) => finder.with_override(command, over),
            None => finder,
        },
    );
    guard_sandbox_lookup(
        guard_command_plugin_lookup(guard_program_lookup(finder, no_lookup), no_lookup),
        no_sandbox_lookup,
    )
}

/// What a daemon under the program guard logs once, at `info`, when it
/// starts: the variable and what follows from it, and no path.
const GUARD_NOTICE: &str = "HELMSMITH_NO_PROGRAM_LOOKUP is 1: claude, agy and codex are found \
                            only where --claude-bin, --agy-bin and --codex-bin give them, and \
                            with no --claude-bin agents do not run";

/// [`GUARD_NOTICE`] when `no_lookup`, the value of
/// HELMSMITH_NO_PROGRAM_LOOKUP, is exactly `1`; else nothing is logged.
fn guard_notice(no_lookup: Option<&OsStr>) -> Option<&'static str> {
    (no_lookup == Some(OsStr::new("1"))).then_some(GUARD_NOTICE)
}

/// The container engine's lookup: `--docker-bin` (an override), else the
/// engine's folders from the daemon's `PATH` and `HOME`; when `no_lookup`, the
/// value of HELMSMITH_NO_ENGINE_LOOKUP, is exactly `1`, the flag only.
fn engine_lookup(opts: &Options, no_lookup: Option<&OsStr>) -> EngineLookup {
    let path = std::env::var_os("PATH").filter(|value| !value.is_empty());
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    EngineLookup::new(
        engine_dirs(path.as_deref(), home.as_deref()),
        CommandOverride::from_flag(DOCKER_BIN_FLAG, &opts.docker_bin, DOCKER),
        no_lookup == Some(OsStr::new("1")),
    )
}

/// What a daemon under the engine guard logs once, at `info`, when it
/// starts: the variable and what follows from it, and no path.
const ENGINE_GUARD_NOTICE: &str = "HELMSMITH_NO_ENGINE_LOOKUP is 1: docker is found only where \
                                   --docker-bin gives it, and with no --docker-bin containers \
                                   do not run";

/// [`ENGINE_GUARD_NOTICE`] when `no_lookup`, the value of
/// HELMSMITH_NO_ENGINE_LOOKUP, is exactly `1`; else nothing is logged.
fn engine_guard_notice(no_lookup: Option<&OsStr>) -> Option<&'static str> {
    (no_lookup == Some(OsStr::new("1"))).then_some(ENGINE_GUARD_NOTICE)
}

/// What a daemon under the sandbox guard logs once, at `info`, when it
/// starts: the variable and what follows from it, and no path.
const SANDBOX_GUARD_NOTICE: &str = "HELMSMITH_NO_SANDBOX_LOOKUP is 1: box and sbx are found \
                                    only where a flag gives them, and with no flag sandboxes \
                                    do not run";

/// [`SANDBOX_GUARD_NOTICE`] when `no_lookup`, the value of
/// HELMSMITH_NO_SANDBOX_LOOKUP, is exactly `1`; else nothing is logged.
fn sandbox_guard_notice(no_lookup: Option<&OsStr>) -> Option<&'static str> {
    (no_lookup == Some(OsStr::new("1"))).then_some(SANDBOX_GUARD_NOTICE)
}

/// The override each sandbox tool's flag makes: `--box-bin` for Strands Box
/// and `--sbx-bin` for Docker Sandboxes, the same ones [`program_finder`]
/// makes for `box` and `sbx`. A flag left at the command's own name overrides
/// nothing.
fn sandbox_flags(opts: &Options) -> BTreeMap<SandboxKind, CommandOverride> {
    [
        (SandboxKind::StrandsBox, BOX_BIN_FLAG, &opts.box_bin, "box"),
        (
            SandboxKind::DockerSandboxes,
            SBX_BIN_FLAG,
            &opts.sbx_bin,
            "sbx",
        ),
    ]
    .into_iter()
    .filter_map(|(kind, flag, value, command)| {
        CommandOverride::from_flag(flag, value, command).map(|over| (kind, over))
    })
    .collect()
}

/// The adapter of Strands Box, over the daemon's home and the few variables
/// of its environment that box is given ([`BoxConfig::reads`]). The daemon
/// only runs the file the sandbox service's lookup finds: it never installs
/// `box`, never changes its settings and never gives it another variable.
fn strands_box(paths: &Paths) -> StrandsBox {
    StrandsBox::new(BoxConfig {
        home: paths.home.clone(),
        user_home: user_home(std::env::var_os("HOME")),
        env: std::env::vars_os()
            .filter(|(name, _)| BoxConfig::reads(name))
            .collect(),
    })
}

/// The adapter of Docker Sandboxes, over the daemon's home and the few
/// variables of its environment that sbx is given ([`SbxEnv::reads`]; on
/// Linux three more than elsewhere), with the machine's own probe for the size
/// of a sandbox and its CPU count, read now. The daemon only runs the file
/// the sandbox service's lookup finds: it never installs, updates or
/// configures `sbx`, never changes its settings and never gives it another
/// variable. `locks` are the repository coordinator's, so that a sandbox's
/// writes to a repository wait for the daemon's own.
fn docker_sandboxes(paths: &Paths, locks: RepoLocks) -> DockerSandboxes {
    let snapshot = std::env::vars_os().filter(|(name, _)| SbxEnv::reads(name));
    DockerSandboxes::new(
        SbxConfig::new(
            paths.clone(),
            SbxEnv::from_snapshot(snapshot, cfg!(target_os = "linux")),
            Arc::new(SysinfoProbe::new()),
            std::thread::available_parallelism()
                .ok()
                .map(NonZeroUsize::get),
        ),
        locks,
    )
}

/// The sandbox service over `adapters` and the plugins' honoured isolation
/// providers: the tools are looked up in the daemon's `PATH`, the usual
/// places and the home's `.local/bin`, and, when `no_lookup`, the value of
/// HELMSMITH_NO_SANDBOX_LOOKUP, is exactly `1`, nowhere but where a flag
/// gives the tool's file ([`sandbox_flags`]).
fn sandbox_service(
    opts: &Options,
    adapters: SandboxAdapters,
    no_lookup: Option<&OsStr>,
    plugins: &PluginManager,
    store: &Store,
) -> SandboxService {
    let path = std::env::var_os("PATH").filter(|value| !value.is_empty());
    let home = user_home(std::env::var_os("HOME"));
    SandboxService::new(
        SandboxConfig {
            adapters,
            dirs: sandbox_dirs(path.as_deref(), home.as_deref()),
            flags: sandbox_flags(opts),
            guarded: no_lookup == Some(OsStr::new("1")),
            machine: Machine::here(),
            home,
        },
        plugins.clone(),
        store.clone(),
        isolation_agents(store),
    )
}

/// What a daemon under [`NO_MISE_INSTALL`] logs once, at `info`, when it
/// starts: the variable and what follows from it.
const MISE_NOTICE: &str = "HELMSMITH_NO_MISE_INSTALL is 1: mise is neither looked up nor installed";

/// [`MISE_NOTICE`] when `no_install`, the value of [`NO_MISE_INSTALL`], is
/// exactly `1`; else nothing is logged.
fn mise_notice(no_install: Option<&OsStr>) -> Option<&'static str> {
    mise_install_taken_away(no_install).then_some(MISE_NOTICE)
}

/// The home of the user the daemon runs as: `HOME`, when it is set, not
/// empty and absolute.
fn user_home(home: Option<OsString>) -> Option<PathBuf> {
    home.map(PathBuf::from).filter(|home| home.is_absolute())
}

/// `MiseInstaller::none()` when `no_install`, the value of
/// [`NO_MISE_INSTALL`], is exactly `1` (its finder is then guarded too:
/// [`guard_mise_lookup`]); else `MiseInstaller::published(user_home(home))`.
fn mise_installer(no_install: Option<OsString>, home: Option<OsString>) -> MiseInstaller {
    if mise_install_taken_away(no_install.as_deref()) {
        return MiseInstaller::none();
    }
    MiseInstaller::published(user_home(home))
}

/// The monitors over `plugins`, whose alerts that open are given to `runs`,
/// and their engine started under `tasks`.
fn start_monitors(
    store: &Store,
    bus: &EventBus,
    plugins: &PluginManager,
    tasks: &TaskScope,
    runs: AutomaticRuns,
) -> (MonitorService, MonitorEngine) {
    let monitors = MonitorService::new(store.clone(), bus.clone(), Arc::new(plugins.clone()))
        .with_follow_ups(Arc::new(runs));
    let engine = monitors.start(tasks.child_token());
    (monitors, engine)
}

/// Finds the plugins, builds a runtime for each and starts the manager with
/// the secrets service, made from the same plugins. The plugins compiled
/// into the daemon come first ([`embedded_first`]): discovery already
/// refuses a directory with one of their ids, and the manager and the
/// service keep the first of two equal ids anyway. A plugin that cannot load
/// stays listed with its failure; one that is rejected is only logged. Logs
/// name directories and fixed reasons, never a manifest's text or a setting.
/// `secrets.toml` is not read here. `commands` finds every plugin's commands,
/// with the flags' overrides ([`program_finder`]). `mise` is what an install
/// installs when `commands` finds no mise ([`mise_installer`]): the
/// published release for the daemon's own home, or none.
async fn start_plugins(
    paths: &Paths,
    store: &Store,
    bus: &EventBus,
    commands: CommandFinder,
    mise: MiseInstaller,
    sandbox_adapters: &SandboxAdapters,
) -> Result<(PluginManager, SecretsService), Box<dyn Error>> {
    let (found, rejected) = discover(builtin_plugins_dir().as_deref(), &paths.plugins_dir());
    for r in &rejected {
        tracing::warn!(dir = %r.dir.display(), reason = %r.reason, "plugin rejected");
    }
    let engine = start_wasm_engine(paths);
    let mut discovered = Vec::with_capacity(found.len());
    for d in &found {
        // Without an engine only wasm plugins fail (inside `load_backend`).
        let backend = load_backend(d, engine.as_deref())
            .await
            .map_err(|e| e.to_string());
        if let Err(message) = &backend {
            tracing::warn!(plugin = %d.manifest().id(), %message, "plugin failed to load");
        }
        discovered.push(LoadedPlugin {
            manifest: d.manifest().clone(),
            origin: d.origin(),
            backend,
            icons: d.icons().to_vec(),
            notes: d.notes().to_vec(),
        });
    }
    let plugins = embedded_first(discovered);
    // Of the same plugins, with the manager's own finder, so the two agree
    // on what a plugin declares and whether its command is installed. It
    // reads and runs nothing until a secret is asked for.
    let commands = commands.with_mise_home(paths.home.clone());
    let cfg = ManagerConfig {
        commands,
        home: Some(paths.home.clone()),
        mise,
        isolation_adapters: sandbox_adapters.words(),
        ..ManagerConfig::default()
    };
    let finder = cfg.commands.clone();
    let bus_for_secrets = bus.clone();
    let paths_for_secrets = paths.clone();
    tracing::info!(count = plugins.len(), "plugins found");
    let (manager, secrets) = PluginManager::start_with_secrets(
        store.clone(),
        bus.clone(),
        plugins,
        cfg,
        |view, plugins| {
            let svc = SecretsService::new(
                &paths_for_secrets,
                plugins,
                finder,
                bus_for_secrets,
                Some(view),
            );
            (Arc::new(svc.clone()), svc)
        },
    )
    .await?;
    Ok((manager, secrets))
}

/// A test daemon's compile budget for WebAssembly plugins, in whole seconds.
/// Read only when the test guard (HELMSMITH_NO_PROGRAM_LOOKUP) is `1`: a debug
/// build's unoptimised compiler can take longer than the product's 30 s on a
/// loaded machine. Without the guard the product's budget always holds.
const TEST_COMPILE_SECS: &str = "HELMSMITH_TEST_WASM_COMPILE_SECS";

/// The compile budget [`TEST_COMPILE_SECS`] gives, when `guard` (the value of
/// HELMSMITH_NO_PROGRAM_LOOKUP) is `1` and `secs` is a whole number of seconds
/// above zero; else `None`, and the engine keeps the product's budget.
fn test_compile_timeout(guard: Option<&OsStr>, secs: Option<&OsStr>) -> Option<Duration> {
    if !helmsmith_protocol::env::guard_is_on(guard) {
        return None;
    }
    let secs: u64 = secs?.to_str()?.parse().ok()?;
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// One engine for every wasm plugin, caching compiled code in a directory
/// only this user can write (it holds native code). Without a safe cache
/// directory the engine runs uncached; `None` if it cannot start at all.
/// A test daemon may get a longer compile budget ([`test_compile_timeout`]).
fn start_wasm_engine(paths: &Paths) -> Option<Arc<WasmEngine>> {
    let engine = open_wasm_engine(paths)?;
    Some(Arc::new(match test_daemon_compile_timeout() {
        Some(budget) => engine.with_compile_timeout(budget),
        None => engine,
    }))
}

/// [`test_compile_timeout`] from this process's environment, logged when it
/// is given.
fn test_daemon_compile_timeout() -> Option<Duration> {
    let budget = test_compile_timeout(
        read_guard(NO_PROGRAM_LOOKUP).as_deref(),
        std::env::var_os(TEST_COMPILE_SECS).as_deref(),
    )?;
    tracing::info!(
        secs = budget.as_secs(),
        "a test daemon's WebAssembly compile budget"
    );
    Some(budget)
}

/// The engine, with its compile cache when the cache directory is safe;
/// `None` if it cannot start at all.
fn open_wasm_engine(paths: &Paths) -> Option<WasmEngine> {
    let cache = paths.wasm_cache_dir();
    let cache = match ensure_private_real_dir(&cache) {
        Ok(()) => Some(cache),
        Err(e) => {
            tracing::warn!(dir = %cache.display(), "running without a compile cache: {e}");
            None
        }
    };
    match WasmEngine::new(cache.as_deref()) {
        Ok(engine) => Some(engine),
        Err(e) if cache.is_some() => {
            tracing::warn!("the compile cache could not be used ({e}); running without it");
            WasmEngine::new(None).ok()
        }
        Err(e) => {
            tracing::error!(
                "the WebAssembly engine could not start ({e}); WebAssembly plugins will show LoadFailed"
            );
            None
        }
    }
}

/// Serves the API on `listener` ([`router`]) and, with `--listen`, on
/// `https` ([`https_router`], with the HTTPS listener's own limits, see
/// [`tls::serve`]), until `stop` resolves; then lets open requests on both
/// finish for at most [`SHUTDOWN_GRACE`].
async fn serve(
    listener: TcpListener,
    https: Option<TlsListener>,
    state: AppState,
    stop: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    // One stop for both: each server ends its graceful shutdown on the same
    // channel, which closes when `stop` resolves.
    let (stopping_tx, stopping_rx) = tokio::sync::watch::channel(());
    let stopped = |mut stopping: tokio::sync::watch::Receiver<()>| async move {
        let _ = stopping.changed().await;
    };
    let https = https.map(|listener| {
        let token = Arc::clone(&state.token);
        tls::serve(
            listener,
            https_router(state.clone()),
            token,
            stopped(stopping_rx.clone()),
        )
    });
    let plain = axum::serve(listener, router(state))
        .with_graceful_shutdown(stopped(stopping_rx))
        .into_future();
    let served = async move {
        match https {
            Some(https) => tokio::join!(plain, https).0,
            None => plain.await,
        }
    };
    let grace_expired = async move {
        stop.await;
        drop(stopping_tx);
        tokio::time::sleep(SHUTDOWN_GRACE).await;
    };
    tokio::select! {
        served = served => served,
        () = grace_expired => {
            tracing::warn!("requests still open {SHUTDOWN_GRACE:?} after shutdown began; closing them");
            Ok(())
        }
    }
}

/// Logs go to stderr. Never log the token, and never add request tracing:
/// `/v1/events` accepts the token in its query string.
///
/// The subscriber is set with `set_global_default`, never with `init()`:
/// `init()` also forwards the `log` crate's records whenever
/// tracing-subscriber's `tracing-log` feature is on (any dependency can turn
/// it on), and the WebSocket library logs handshakes through `log`.
fn init_logging() {
    let subscriber = tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_max_level(tracing::Level::INFO)
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .expect("logging is set up once, before anything else");
}

/// Resolves with the signal's name on SIGTERM, SIGINT (ctrl-c) or SIGHUP
/// (the terminal it was started from closed). An agent's claude leads a
/// process group of its own and so does not get the terminal's signals
/// itself: the daemon must stop in order, which stops its agents.
#[cfg(unix)]
fn shutdown_signal() -> io::Result<impl Future<Output = &'static str> + Send + 'static> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = term.recv() => "SIGTERM",
            _ = interrupt.recv() => "SIGINT",
            _ = hangup.recv() => "SIGHUP",
        }
    })
}

/// Resolves with the signal's name on ctrl-c.
#[cfg(not(unix))]
fn shutdown_signal() -> io::Result<impl Future<Output = &'static str> + Send + 'static> {
    Ok(async {
        match tokio::signal::ctrl_c().await {
            Ok(()) => "ctrl-c",
            // Without a working handler, never resolve rather than shut down.
            Err(_) => std::future::pending().await,
        }
    })
}

/// The flows' runs over `parts`: no step runs yet but the engine's own, so
/// the runner refuses every other kind before a run starts. They guard an
/// intent's resolve, are taken up from the store before any route is
/// served, and then their timer starts.
async fn flow_runs_of(
    parts: RunParts,
    steps: &Arc<FlowStepRunner>,
    agents: &AgentService,
) -> FlowRuns {
    let intents = parts.intents.clone();
    let flow_runs = FlowRuns::new(parts);
    // Its seams set before the runs are taken up, so what recovery starts
    // is told and watched.
    steps.connect(flow_runs.exits());
    agents.set_turn_watch(Some(steps.turn_watch()));
    if let Some(intents) = intents {
        intents.set_resolve_guard(Some(flow_runs.resolve_guard()));
        intents.set_flow_steps(Some(steps.flow_steps()));
    }
    match flow_runs.recover().await {
        Ok(recovered) => tracing::info!(
            runs = recovered.runs,
            unreadable = recovered.unreadable,
            stops_sent = recovered.stops_sent,
            "recovered flow runs"
        ),
        Err(e) => tracing::warn!(code = e.code(), "flow runs could not be taken up"),
    }
    flow_runs.spawn_timer();
    flow_runs
}

#[cfg(test)]
mod tests {
    #[test]
    fn logging_does_not_forward_the_log_crate() {
        // The WebSocket library logs handshakes through `log`; whatever
        // features tracing-subscriber was built with, none of it may reach
        // the daemon's log. (That this build has the feature that would
        // carry it is checked in tests/log_bridge_canary.rs.)
        super::init_logging();
        assert_eq!(log::max_level(), log::LevelFilter::Off);
    }

    use super::*;

    fn parse(args: &[&str]) -> Result<Invocation, String> {
        parse_args(args.iter().map(OsString::from))
    }

    #[cfg(unix)]
    #[test]
    fn a_home_that_is_not_utf8_is_refused() {
        use std::os::unix::ffi::OsStringExt;

        let home = PathBuf::from(OsString::from_vec(b"/srv/home-\xff".to_vec()));
        let HomeError::Io(err) = resolve_paths(Some(home)).expect_err("the path is not UTF-8")
        else {
            panic!("a given home is never refused as the default one");
        };
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(err.to_string(), "the home directory must be a UTF-8 path");
    }

    #[test]
    fn defaults_without_flags() {
        assert_eq!(
            parse(&[]),
            Ok(Invocation::Run(Options {
                home: None,
                claude_bin: PathBuf::from("claude"),
                agy_bin: PathBuf::from("agy"),
                codex_bin: PathBuf::from("codex"),
                work_bin: PathBuf::from("work"),
                git_bin: PathBuf::from("git"),
                docker_bin: PathBuf::from("docker"),
                box_bin: PathBuf::from("box"),
                sbx_bin: PathBuf::from("sbx"),
                terminal_shell: None,
                idle_timeout: Duration::from_secs(600),
                idle_exit: true,
                listen: None,
            }))
        );
    }

    #[test]
    fn all_flags() {
        assert_eq!(
            parse(&[
                "--idle-timeout-secs",
                "5",
                "--home",
                "/h",
                "--claude-bin",
                "/bin/fake",
                "--git-bin",
                "/opt/git/bin/git",
                "--agy-bin",
                "/opt/agy/bin/agy",
                "--codex-bin",
                "codex-dev",
                "--work-bin",
                "/opt/work/bin/work",
                "--docker-bin",
                "/opt/docker/bin/docker",
                "--box-bin",
                "/opt/box/bin/box",
                "--sbx-bin",
                "/opt/sbx/bin/sbx",
                "--terminal-shell",
                "/opt/shell/bin/shell"
            ]),
            Ok(Invocation::Run(Options {
                home: Some(PathBuf::from("/h")),
                claude_bin: PathBuf::from("/bin/fake"),
                agy_bin: PathBuf::from("/opt/agy/bin/agy"),
                codex_bin: PathBuf::from("codex-dev"),
                work_bin: PathBuf::from("/opt/work/bin/work"),
                git_bin: PathBuf::from("/opt/git/bin/git"),
                docker_bin: PathBuf::from("/opt/docker/bin/docker"),
                box_bin: PathBuf::from("/opt/box/bin/box"),
                sbx_bin: PathBuf::from("/opt/sbx/bin/sbx"),
                terminal_shell: Some(PathBuf::from("/opt/shell/bin/shell")),
                idle_timeout: Duration::from_secs(5),
                idle_exit: true,
                listen: None,
            }))
        );
        assert_eq!(parse(&["--help"]), Ok(Invocation::Help));
    }

    #[test]
    fn version_and_no_idle_exit_are_flags() {
        assert_eq!(parse(&["--version"]), Ok(Invocation::Version));
        assert_eq!(
            parse(&["--claude-bin", "/bin/fake", "--version"]),
            Ok(Invocation::Version)
        );
        // Anywhere among the arguments, whatever else is there.
        assert_eq!(
            parse(&["--version", "--home", "/h", "--help"]),
            Ok(Invocation::Version)
        );
        assert_eq!(parse(&["--bogus", "--version"]), Ok(Invocation::Version));
        let Ok(Invocation::Run(opts)) = parse(&["--no-idle-exit"]) else {
            panic!("--no-idle-exit is a flag of its own")
        };
        assert!(!opts.idle_exit);
        let Ok(Invocation::Run(opts)) = parse(&["--idle-timeout-secs", "1", "--no-idle-exit"])
        else {
            panic!("--no-idle-exit goes with an idle timeout")
        };
        assert_eq!(
            (opts.idle_timeout, opts.idle_exit),
            (Duration::from_secs(1), false)
        );
        assert!(USAGE.contains("[--no-idle-exit]") && USAGE.contains("[--version]"));
    }

    #[test]
    fn listen_takes_an_ip_and_a_port() {
        for (value, expected) in [
            ("127.0.0.1:7443", "127.0.0.1:7443"),
            ("127.0.0.1:0", "127.0.0.1:0"),
            ("[::1]:7443", "[::1]:7443"),
        ] {
            let Ok(Invocation::Run(opts)) = parse(&["--listen", value]) else {
                panic!("{value} is an address")
            };
            assert_eq!(opts.listen, Some(expected.parse().unwrap()), "{value}");
        }
        assert!(USAGE.contains("[--listen <ip>:<port>]"));
    }

    #[test]
    fn polish_model_env_value() {
        assert_eq!(polish_model_from(None), None);
        assert_eq!(polish_model_from(Some(String::new())), None);
        assert_eq!(polish_model_from(Some("  ".into())), None);
        assert_eq!(
            polish_model_from(Some(" haiku ".into())),
            Some("haiku".into())
        );
    }

    #[test]
    fn relative_home_is_made_absolute() {
        let paths = resolve_paths(Some(PathBuf::from("rel-home"))).unwrap();
        assert!(paths.home.is_absolute(), "{}", paths.home.display());
        assert_eq!(
            paths.home,
            std::env::current_dir().unwrap().join("rel-home")
        );
        let abs = std::env::temp_dir().join("abs-home");
        assert_eq!(resolve_paths(Some(abs.clone())).unwrap().home, abs);
    }

    #[test]
    fn bad_arguments_are_rejected() {
        for (args, expected) in [
            (&["--bogus"][..], "unknown argument '--bogus'"),
            (&["extra"][..], "unknown argument 'extra'"),
            (&["--home"][..], "--home needs a value"),
            (&["--claude-bin", ""][..], "--claude-bin needs a value"),
            (&["--git-bin"][..], "--git-bin needs a value"),
            (&["--agy-bin"][..], "--agy-bin needs a value"),
            (&["--codex-bin", ""][..], "--codex-bin needs a value"),
            (&["--work-bin"][..], "--work-bin needs a value"),
            (&["--docker-bin"][..], "--docker-bin needs a value"),
            (&["--idle-timeout-secs", "-1"][..], "expects whole seconds"),
            (&["--idle-timeout-secs", "10m"][..], "expects whole seconds"),
            (&["--listen"][..], "--listen needs a value"),
            (&["--listen", "7443"][..], "--listen expects <ip>:<port>"),
            (
                &["--listen", "127.0.0.1"][..],
                "--listen expects <ip>:<port>",
            ),
            (
                &["--listen", "localhost:7443"][..],
                "--listen expects <ip>:<port>",
            ),
            (
                &["--listen", "127.0.0.1:65536"][..],
                "--listen expects <ip>:<port>",
            ),
        ] {
            let err = parse(args).unwrap_err();
            assert!(err.contains(expected), "{args:?}: {err}");
        }
    }

    #[test]
    fn the_program_flags_are_the_commands_overrides() {
        use helmsmith_plugin_host::OverrideTo;

        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        let none = program_finder(&opts(&[]), None, None);
        for command in ["claude", "agy", "codex"] {
            assert_eq!(none.overridden(command), None, "{command}");
        }
        let given = program_finder(
            &opts(&["--claude-bin", "/bin/fake", "--agy-bin", "agy-dev"]),
            None,
            None,
        );
        assert_eq!(
            given.overridden("claude").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--claude-bin", &OverrideTo::Path("/bin/fake".into())))
        );
        assert_eq!(
            given.overridden("agy").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--agy-bin", &OverrideTo::Name("agy-dev".into())))
        );
        assert_eq!(given.overridden("codex"), None);
        assert!(USAGE.contains("[--claude-bin <path>] [--agy-bin <path>] [--codex-bin <path>]"));
    }

    #[test]
    fn the_guard_is_on_only_when_its_variable_is_1_and_never_for_a_flag_s_command() {
        use helmsmith_runtime::plugins::AGENT_PROGRAM_COMMANDS;

        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        // Unset, `0` and empty leave it off: every command is looked up.
        for value in [None, Some("0"), Some("")] {
            let finder = program_finder(&opts(&[]), value.map(OsStr::new), None);
            for command in AGENT_PROGRAM_COMMANDS {
                assert!(finder.looks_up(command), "{value:?}: {command}");
            }
        }
        let on = program_finder(&opts(&[]), Some(OsStr::new("1")), None);
        for command in AGENT_PROGRAM_COMMANDS {
            assert!(!on.looks_up(command), "{command}");
        }
        assert!(on.looks_up("gh"), "only the three");
        // A flag's command keeps its override, and is not guarded.
        let flagged = program_finder(
            &opts(&["--claude-bin", "/bin/fake"]),
            Some(OsStr::new("1")),
            None,
        );
        assert!(flagged.overridden("claude").is_some());
        assert!(flagged.looks_up("claude"));
        assert!(!flagged.looks_up("agy"));
        assert!(!flagged.looks_up("codex"));
    }

    #[test]
    fn work_bin_is_read_and_overrides_the_command_work_only() {
        use helmsmith_plugin_host::OverrideTo;

        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        assert_eq!(opts(&[]).work_bin, PathBuf::from("work"));
        assert_eq!(
            opts(&["--work-bin", "/opt/work/bin/work"]).work_bin,
            PathBuf::from("/opt/work/bin/work")
        );
        let none = program_finder(&opts(&[]), None, None);
        assert_eq!(
            none.overridden("work"),
            None,
            "the default overrides nothing"
        );
        let path = program_finder(&opts(&["--work-bin", "/opt/work/bin/work"]), None, None);
        assert_eq!(
            path.overridden("work").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--work-bin", &OverrideTo::Path("/opt/work/bin/work".into())))
        );
        let name = program_finder(&opts(&["--work-bin", "work-dev"]), None, None);
        assert_eq!(
            name.overridden("work").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--work-bin", &OverrideTo::Name("work-dev".into())))
        );
        for command in ["claude", "agy", "codex"] {
            assert_eq!(path.overridden(command), None, "{command}");
        }
        assert_eq!(
            parse(&["--work-bin", ""]),
            Err("--work-bin needs a value".to_owned())
        );
        assert!(USAGE.contains("[--codex-bin <path>] [--work-bin <path>] [--git-bin <path>]"));
    }

    #[test]
    fn under_the_guard_a_flag_s_work_is_found_and_no_other_is() {
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        let one = Some(OsStr::new("1"));
        let bare = program_finder(&opts(&[]), one, None);
        assert!(!bare.looks_up("work"), "no flag: work is never looked up");
        assert!(bare.looks_up("gh"), "only the program commands");
        let flagged = program_finder(&opts(&["--work-bin", "/opt/work/bin/work"]), one, None);
        assert!(flagged.looks_up("work"));
        assert!(!flagged.looks_up("claude"));
        assert!(!flagged.looks_up("agy"));
        assert!(!flagged.looks_up("codex"));
        // Off, work is looked up as before.
        for value in [None, Some("0"), Some("")] {
            let off = program_finder(&opts(&[]), value.map(OsStr::new), None);
            assert!(off.looks_up("work"), "{value:?}");
        }
    }

    #[test]
    fn a_guarded_daemon_says_so_once_at_its_start_and_names_no_path() {
        assert_eq!(guard_notice(Some(OsStr::new("1"))), Some(GUARD_NOTICE));
        // Unset, `0` and empty leave it off: nothing is logged.
        for off in [None, Some("0"), Some("")] {
            assert_eq!(guard_notice(off.map(OsStr::new)), None, "{off:?}");
        }
        assert_eq!(
            GUARD_NOTICE,
            "HELMSMITH_NO_PROGRAM_LOOKUP is 1: claude, agy and codex are found only where \
             --claude-bin, --agy-bin and --codex-bin give them, and with no --claude-bin agents \
             do not run"
        );
        assert!(GUARD_NOTICE.starts_with(NO_PROGRAM_LOOKUP));
        assert!(!GUARD_NOTICE.contains('/'), "no path");
    }

    #[test]
    fn docker_bin_is_read_and_overrides_docker_only() {
        use helmsmith_plugin_host::OverrideTo;
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        assert_eq!(opts(&[]).docker_bin, PathBuf::from("docker"));
        assert_eq!(
            engine_lookup(&opts(&[]), None).flag(),
            None,
            "the default overrides nothing"
        );
        let path = engine_lookup(&opts(&["--docker-bin", "/path/to/docker"]), None);
        assert_eq!(
            path.flag().map(|o| (o.flag.as_str(), &o.to)),
            Some(("--docker-bin", &OverrideTo::Path("/path/to/docker".into())))
        );
        let name = engine_lookup(&opts(&["--docker-bin", "docker-dev"]), None);
        assert_eq!(
            name.flag().map(|o| &o.to),
            Some(&OverrideTo::Name("docker-dev".into()))
        );
        assert_eq!(
            program_finder(&opts(&["--docker-bin", "/path/to/docker"]), None, None)
                .overridden("docker"),
            None,
            "the programs' finder does not know it"
        );
        assert_eq!(
            parse(&["--docker-bin", ""]),
            Err("--docker-bin needs a value".to_owned())
        );
        assert!(USAGE.contains("[--git-bin <path>] [--docker-bin <path>]"));
    }

    #[test]
    fn box_bin_is_read_and_overrides_box_only() {
        use helmsmith_plugin_host::OverrideTo;
        use helmsmith_protocol::sandbox::SandboxKind;
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        assert_eq!(opts(&[]).box_bin, PathBuf::from("box"));
        let given = program_finder(&opts(&["--box-bin", "/path/to/box"]), None, None);
        assert_eq!(
            given.overridden("box").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--box-bin", &OverrideTo::Path("/path/to/box".into())))
        );
        let name = program_finder(&opts(&["--box-bin", "box-dev"]), None, None);
        assert_eq!(
            name.overridden("box").map(|o| &o.to),
            Some(&OverrideTo::Name("box-dev".into()))
        );
        for other in ["sbx", "claude", "agy", "codex", "work", "docker"] {
            assert!(given.overridden(other).is_none(), "{other}");
        }
        assert!(
            program_finder(&opts(&[]), None, None)
                .overridden("box")
                .is_none(),
            "the default overrides nothing"
        );
        // The sandbox service is given the same override, for Strands Box only.
        let flags = sandbox_flags(&opts(&["--box-bin", "/path/to/box"]));
        assert_eq!(
            flags.keys().copied().collect::<Vec<_>>(),
            [SandboxKind::StrandsBox]
        );
        assert_eq!(
            flags[&SandboxKind::StrandsBox].to,
            OverrideTo::Path("/path/to/box".into())
        );
        assert!(sandbox_flags(&opts(&[])).is_empty());
        assert_eq!(
            parse(&["--box-bin", ""]),
            Err("--box-bin needs a value".to_owned())
        );
        assert!(USAGE.contains("[--docker-bin <path>] [--box-bin <path>]"));
    }

    #[test]
    fn sbx_bin_is_read_and_overrides_sbx_only() {
        use helmsmith_plugin_host::OverrideTo;
        use helmsmith_protocol::sandbox::SandboxKind;
        use std::path::Path;
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        assert_eq!(opts(&[]).sbx_bin, PathBuf::from("sbx"));
        let flags = sandbox_flags(&opts(&[
            "--sbx-bin",
            "/path/to/sbx",
            "--box-bin",
            "/path/to/box",
        ]));
        assert_eq!(
            flags.get(&SandboxKind::DockerSandboxes),
            Some(
                &CommandOverride::from_flag("--sbx-bin", Path::new("/path/to/sbx"), "sbx").unwrap()
            )
        );
        assert!(flags.contains_key(&SandboxKind::StrandsBox));
        // The finder has the same override, for `sbx` only.
        let given = program_finder(&opts(&["--sbx-bin", "/path/to/sbx"]), None, None);
        assert_eq!(
            given.overridden("sbx").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--sbx-bin", &OverrideTo::Path("/path/to/sbx".into())))
        );
        for other in ["box", "claude", "agy", "codex", "work", "docker"] {
            assert!(given.overridden(other).is_none(), "{other}");
        }
        assert!(
            program_finder(&opts(&[]), None, None)
                .overridden("sbx")
                .is_none(),
            "the default overrides nothing"
        );
        assert_eq!(
            sandbox_flags(&opts(&["--sbx-bin", "/path/to/sbx"]))
                .keys()
                .copied()
                .collect::<Vec<_>>(),
            [SandboxKind::DockerSandboxes]
        );
        assert_eq!(
            parse(&["--sbx-bin", ""]),
            Err("--sbx-bin needs a value".to_owned())
        );
        assert!(USAGE.contains("[--box-bin <path>] [--sbx-bin <path>]"));
    }

    #[test]
    fn under_the_sandbox_guard_box_and_sbx_are_looked_up_only_where_their_flags_give_them() {
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        let one = Some(OsStr::new("1"));
        let bare = program_finder(&opts(&[]), None, one);
        assert!(!bare.looks_up("box"), "no flag: never looked up");
        assert!(!bare.looks_up("sbx"), "no flag: never looked up");
        // The flags' paths are the positive controls: they still count.
        let flagged = program_finder(&opts(&["--box-bin", "/path/to/box"]), None, one);
        assert!(flagged.overridden("box").is_some());
        assert!(!flagged.looks_up("sbx"), "--box-bin names box only");
        let flagged = program_finder(&opts(&["--sbx-bin", "/path/to/sbx"]), None, one);
        assert!(flagged.overridden("sbx").is_some());
        assert!(!flagged.looks_up("box"), "--sbx-bin names sbx only");
    }

    #[test]
    fn the_engine_guard_is_on_only_when_its_variable_is_1_and_the_flag_still_counts() {
        use helmsmith_runtime::engine::lookup::EngineFile;
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        for value in [None, Some("0"), Some(""), Some("true"), Some("1 ")] {
            assert!(
                !engine_lookup(&opts(&[]), value.map(OsStr::new)).is_guarded(),
                "{value:?}"
            );
        }
        let on = engine_lookup(&opts(&[]), Some(OsStr::new("1")));
        assert!(on.is_guarded());
        assert!(
            on.file() == EngineFile::Guarded,
            "no flag: nothing is looked up"
        );
        // `--docker-bin docker`, the flag's own default spelled out, is the
        // same as no flag: guarded, and nothing looked up.
        let named = engine_lookup(&opts(&["--docker-bin", "docker"]), Some(OsStr::new("1")));
        assert!(
            named.file() == EngineFile::Guarded,
            "the default's name is no flag"
        );
        let flagged = engine_lookup(
            &opts(&["--docker-bin", "/path/to/missing/docker"]),
            Some(OsStr::new("1")),
        );
        assert!(
            flagged.file() == EngineFile::FlagUnusable("/path/to/missing/docker".into()),
            "the flag counts"
        );
    }

    #[test]
    fn a_daemon_under_the_engine_guard_says_so_once_at_its_start_and_names_no_path() {
        use helmsmith_runtime::engine::NO_ENGINE_LOOKUP;
        assert_eq!(
            engine_guard_notice(Some(OsStr::new("1"))),
            Some(ENGINE_GUARD_NOTICE)
        );
        for off in [None, Some("0"), Some("")] {
            assert_eq!(engine_guard_notice(off.map(OsStr::new)), None, "{off:?}");
        }
        assert_eq!(
            ENGINE_GUARD_NOTICE,
            "HELMSMITH_NO_ENGINE_LOOKUP is 1: docker is found only where --docker-bin gives it, \
             and with no --docker-bin containers do not run"
        );
        assert!(ENGINE_GUARD_NOTICE.starts_with(NO_ENGINE_LOOKUP));
        assert!(!ENGINE_GUARD_NOTICE.contains('/'), "no path");
    }

    #[test]
    fn a_daemon_under_the_sandbox_guard_says_so_once_at_its_start_and_names_no_path() {
        use helmsmith_runtime::sandbox::NO_SANDBOX_LOOKUP;
        assert_eq!(
            sandbox_guard_notice(Some(OsStr::new("1"))),
            Some(SANDBOX_GUARD_NOTICE)
        );
        for off in [None, Some("0"), Some(""), Some("true")] {
            assert_eq!(sandbox_guard_notice(off.map(OsStr::new)), None, "{off:?}");
        }
        assert_eq!(
            SANDBOX_GUARD_NOTICE,
            "HELMSMITH_NO_SANDBOX_LOOKUP is 1: box and sbx are found only where a flag gives \
             them, and with no flag sandboxes do not run"
        );
        assert!(SANDBOX_GUARD_NOTICE.starts_with(NO_SANDBOX_LOOKUP));
        assert!(!SANDBOX_GUARD_NOTICE.contains('/'), "no path");
    }

    #[test]
    fn a_test_compile_budget_is_read_only_under_the_test_guard() {
        fn os(v: &str) -> Option<&OsStr> {
            Some(OsStr::new(v))
        }
        // Without the guard, or with it off, the variable changes nothing.
        for guard in [None, os(""), os("0"), os("true"), os(" 1")] {
            assert_eq!(test_compile_timeout(guard, os("600")), None, "{guard:?}");
        }
        // Under the guard: whole seconds above zero, else nothing.
        assert_eq!(
            test_compile_timeout(os("1"), os("600")),
            Some(Duration::from_secs(600))
        );
        for secs in [None, os(""), os("0"), os("-5"), os("1.5"), os("ten")] {
            assert_eq!(test_compile_timeout(os("1"), secs), None, "{secs:?}");
        }
        assert_eq!(TEST_COMPILE_SECS, "HELMSMITH_TEST_WASM_COMPILE_SECS");
    }

    #[test]
    fn the_sandbox_guard_is_on_only_when_its_variable_is_1() {
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        let on = program_finder(&opts(&[]), None, Some(OsStr::new("1")));
        assert!(!on.looks_up("box") && !on.looks_up("sbx"));
        assert!(on.looks_up("claude") && on.looks_up("gh"), "only the two");
        for value in [None, Some("0"), Some("")] {
            let off = program_finder(&opts(&[]), None, value.map(OsStr::new));
            assert!(off.looks_up("box") && off.looks_up("sbx"), "{value:?}");
        }
        // The two guards are separate: the program guard alone leaves them.
        let programs = program_finder(&opts(&[]), Some(OsStr::new("1")), None);
        assert!(programs.looks_up("box") && programs.looks_up("sbx"));
        assert!(!programs.looks_up("claude"));
    }

    #[test]
    fn mise_goes_into_the_home_of_the_user_the_daemon_runs_as() {
        assert_eq!(
            user_home(Some("/path/to/home".into())),
            Some(PathBuf::from("/path/to/home"))
        );
        assert_eq!(user_home(Some("".into())), None);
        assert_eq!(user_home(Some("relative/home".into())), None);
        assert_eq!(user_home(None), None);
    }

    #[test]
    fn the_variable_takes_installing_mise_away_only_when_it_is_1() {
        let home = || Some(OsString::from("/path/to/home"));
        let published = MiseInstaller::published(Some("/path/to/home".into()));
        // Unset, `0`, empty, ` 1` and any other value leave installing on,
        // and mise is looked up.
        for value in [None, Some("0"), Some(""), Some(" 1"), Some("true")] {
            let i = mise_installer(value.map(OsString::from), home());
            assert_eq!(
                (i.release(), i.destination(), i.url()),
                (
                    published.release(),
                    Some(PathBuf::from("/path/to/home/.local/bin/mise")),
                    published.url()
                ),
                "{value:?}"
            );
            let finder = guard_mise_lookup(CommandFinder::new(Vec::new()), value.map(OsStr::new));
            assert!(finder.looks_up("mise"), "{value:?}");
        }
        let off = mise_installer(Some("1".into()), home());
        assert_eq!(
            (off.release(), off.destination(), off.url()),
            (None, None, None)
        );
        let finder = guard_mise_lookup(CommandFinder::new(Vec::new()), Some(OsStr::new("1")));
        assert!(!finder.looks_up("mise"));
        assert!(finder.looks_up("gh"), "only mise");
        assert_eq!(NO_MISE_INSTALL, "HELMSMITH_NO_MISE_INSTALL");
    }

    #[test]
    fn a_daemon_under_the_mise_switch_says_so_once_at_its_start() {
        assert_eq!(mise_notice(Some(OsStr::new("1"))), Some(MISE_NOTICE));
        for off in [None, Some("0"), Some(""), Some(" 1")] {
            assert_eq!(mise_notice(off.map(OsStr::new)), None, "{off:?}");
        }
        assert_eq!(
            MISE_NOTICE,
            "HELMSMITH_NO_MISE_INSTALL is 1: mise is neither looked up nor installed"
        );
        assert!(MISE_NOTICE.starts_with(NO_MISE_INSTALL));
    }
}
