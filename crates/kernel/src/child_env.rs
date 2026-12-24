//! What the processes the daemon starts (agents, git) inherit from it, and
//! what an agent's process is given and what the container engine's is; and
//! how one is stopped together with what it started.

pub mod lists;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::time::Duration;

use helmsmith_contracts::secret::agent_env::AgentEnv;
use helmsmith_contracts::secret::agent_env::GitCredential;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::sandbox::BOX_ENV_ALLOWLIST;
use helmsmith_protocol::secrets::SignInRules;
use tokio::process::Command;

use self::lists::{NO_AUTO_INSTALL, PLATFORM_ENV_ALLOWLIST};

/// Set last on every agent program's process: a program that is a mise shim
/// never installs. The plugin host's own pair, so the two cannot differ.
pub const NO_MISE_INSTALL_ON_RUN: (&str, &str) = NO_AUTO_INSTALL;

/// The variable that keeps git from asking for a password; its value, `0`,
/// is set on the command's environment.
pub const NO_PROMPT_VAR: &str = "GIT_TERMINAL_PROMPT";

/// The variable that carries a git token to git, by name: into a one-shot container, or to
/// the daemon's own clone.
pub const TOKEN_VAR: &str = "HELMSMITH_GIT_TOKEN";
/// The variable that carries the user name given with it.
pub const USER_VAR: &str = "HELMSMITH_GIT_USER";

/// The longest a process group that was asked to stop ([`GroupKiller::stop`])
/// gets before it is killed: enough for git to remove its lock files and for
/// an agent to stop what it started, short enough not to hold anything up.
pub const STOP_GRACE: Duration = Duration::from_secs(2);
/// How often [`GroupKiller::stop`] looks whether the leader has ended.
const STOP_POLL: Duration = Duration::from_millis(20);

/// How the variables begin that hold plugin secrets:
/// `HELMSMITH_SECRET_<PLUGIN>__<KEY>`, and `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`
/// from before the rename.
const PLUGIN_SECRET_PREFIXES: [&str; 2] = [
    helmsmith_protocol::env::SECRET_PREFIX,
    helmsmith_protocol::env::OLD_SECRET_PREFIX,
];

/// Whether `name` is a plugin secret's variable, under either name.
fn is_plugin_secret(name: &OsStr) -> bool {
    PLUGIN_SECRET_PREFIXES
        .iter()
        .any(|prefix| name.as_encoded_bytes().starts_with(prefix.as_bytes()))
}

/// Removes every `HELMSMITH_SECRET_*` and `SMITHAGENTS_SECRET_*` variable from
/// `cmd`'s environment, both those the daemon inherited and any set on `cmd`
/// itself: git never needs a plugin's secret. Other variables, such as
/// `SMITHAGENTS_HOME`, stay. (An agent's process is built by
/// [`set_agent_env`] instead.)
pub(crate) fn remove_plugin_secrets(cmd: &mut Command) -> &mut Command {
    let inherited = std::env::vars_os().map(|(name, _)| name);
    let set_here = cmd.as_std().get_envs().map(|(name, _)| name.to_owned());
    let names: Vec<_> = inherited
        .chain(set_here)
        .filter(|name| is_plugin_secret(name))
        .collect();
    for name in names {
        cmd.env_remove(name);
    }
    cmd
}

/// How the names of the daemon's own variables begin, plugin secrets and git's credential
/// among them, now and from before the rename.
const OWN_PREFIXES: [&str; 2] = ["HELMSMITH_", "SMITHAGENTS_"];

/// What a terminal's shell is given, from `snapshot` (the daemon's environment, read once):
/// every variable but the daemon's own (`HELMSMITH_*` and `SMITHAGENTS_*`), then
/// `TERM=xterm-256color` and `COLORTERM=truecolor`, which win. With no `LANG` and no `LC_*`
/// (a daemon started by an app opened from the Finder has neither), also a UTF-8 `LANG`:
/// `en_US.UTF-8` on macOS, `C.UTF-8` elsewhere. Each name once, sorted.
pub fn terminal_process_env(
    snapshot: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let begins =
        |name: &OsStr, prefix: &str| name.as_encoded_bytes().starts_with(prefix.as_bytes());
    let mut env: BTreeMap<OsString, OsString> = snapshot
        .into_iter()
        .filter(|(name, _)| !OWN_PREFIXES.iter().any(|prefix| begins(name, prefix)))
        .collect();
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("COLORTERM".into(), "truecolor".into());
    if !env.keys().any(|name| name == "LANG" || begins(name, "LC_")) {
        let utf8 = if cfg!(target_os = "macos") {
            "en_US.UTF-8"
        } else {
            "C.UTF-8"
        };
        env.insert("LANG".into(), utf8.into());
    }
    env.into_iter().collect()
}

/// What an agent's process is given, from `snapshot` (the daemon's
/// environment, read once), in this order, the later winning:
///
/// 1. every variable of `snapshot`, but those that start with
///    `HELMSMITH_SECRET_` or `SMITHAGENTS_SECRET_` (an agent never needs a
///    plugin's secret; the daemon's other variables, such as
///    `SMITHAGENTS_HOME`, stay), and, when `given` names one that `program`'s rule assigns, those
///    of that rule's `variables`: the sign-in `given` assigns is then the
///    only one the process has. The rule's `folder` stays unless named. A
///    variable that is another program's stays too (an agent may run
///    another program as a tool);
/// 2. each variable of `given`, set to its value, replacing an inherited
///    one of the same name, except one that `rules` give to another
///    program: another program's sign-in never reaches this one;
/// 3. `fixed`, the variables the daemon sets for this program (its
///    binding's), which win over `given`;
/// 4. [`NO_MISE_INSTALL_ON_RUN`], which wins over everything.
///
/// A program with no rule in `rules` assigns nothing and drops nothing of
/// its own. Names are compared byte for byte. A variable of `snapshot` that
/// is not UTF-8 is carried as it is. Each name comes once, sorted.
///
/// This is the one place that takes the text of a value of `given`
/// (`Secret::expose`); it goes only into what this returns.
pub fn agent_process_env(
    snapshot: impl IntoIterator<Item = (OsString, OsString)>,
    given: &AgentEnv,
    program: AgentProgram,
    rules: &SignInRules,
    fixed: &[(String, String)],
) -> Vec<(OsString, OsString)> {
    let own = rules.rule(program);
    let assigned = own.is_some_and(|rule| given.names().any(|name| rule.assigns(name)));
    let signs_in = |name: &OsString| {
        own.is_some_and(|rule| {
            rule.variables
                .iter()
                .any(|v| v.as_bytes() == name.as_encoded_bytes())
        })
    };
    let mut env: BTreeMap<OsString, OsString> = snapshot
        .into_iter()
        .filter(|(name, _)| !is_plugin_secret(name) && !(assigned && signs_in(name)))
        .collect();
    env.extend(
        given
            .iter()
            .filter(|(name, _)| rules.program_of(name).is_none_or(|owner| owner == program))
            .map(|(name, value)| (OsString::from(name), OsString::from(value.expose()))),
    );
    env.extend(
        fixed
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value))),
    );
    let (name, value) = NO_MISE_INSTALL_ON_RUN;
    env.insert(OsString::from(name), OsString::from(value));
    env.into_iter().collect()
}

/// Gives `cmd` an agent's environment: `env_clear`, then
/// [`agent_process_env`]`(std::env::vars_os(), given, program, rules, fixed)`,
/// one `env` per variable (see [`set_agent_env_from`]).
///
/// For any process of an agent program, a turn or not: the caller passes
/// that program, the rules of the programs and its binding's `fixed`
/// variables. Never put `cmd` in a log line or a message: its `Debug` shows
/// the values.
///
/// The sign-in check of Claude Code (`sign_ins::claude::run_auth_status`) is
/// its first caller that is not a turn; a harness builds with
/// [`set_agent_env_from`], so a test can hand it a snapshot.
pub fn set_agent_env<'c>(
    cmd: &'c mut Command,
    given: &AgentEnv,
    program: AgentProgram,
    rules: &SignInRules,
    fixed: &[(String, String)],
) -> &'c mut Command {
    set_agent_env_from(cmd, std::env::vars_os(), given, program, rules, fixed)
}

/// [`set_agent_env`] from `snapshot`, the daemon's environment as the
/// caller read it (once): `env_clear`, then [`agent_process_env`], one `env`
/// per variable. Nothing reaches the process that is not in that result: not
/// a variable the daemon sets after the snapshot, not one set on `cmd`
/// before.
pub fn set_agent_env_from<'c>(
    cmd: &'c mut Command,
    snapshot: impl IntoIterator<Item = (OsString, OsString)>,
    given: &AgentEnv,
    program: AgentProgram,
    rules: &SignInRules,
    fixed: &[(String, String)],
) -> &'c mut Command {
    cmd.env_clear();
    for (name, value) in agent_process_env(snapshot, given, program, rules, fixed) {
        cmd.env(name, value);
    }
    cmd
}

/// Clears `cmd`'s environment and gives it exactly `env`: a sandbox tool's
/// process inherits nothing of the daemon's, and gets only what its adapter
/// built. Never put `cmd` in a log line or a message: its `Debug` shows the
/// values.
pub fn set_sandbox_env(cmd: &mut Command, env: &[(OsString, OsString)]) {
    cmd.env_clear();
    cmd.envs(env.iter().cloned());
}

/// `snapshot`'s pairs whose name is in [`BOX_ENV_ALLOWLIST`] (never a
/// secret, a socket or a cloud key), in the list's order. Names are compared
/// byte for byte; a name that comes twice keeps its last value.
pub fn box_process_env(snapshot: &[(OsString, OsString)]) -> Vec<(OsString, OsString)> {
    BOX_ENV_ALLOWLIST
        .iter()
        .filter_map(|known| {
            snapshot
                .iter()
                .rev()
                .find(|(name, _)| name.as_encoded_bytes() == known.as_bytes())
        })
        .cloned()
        .collect()
}

/// The only variables the container engine's command is given, each when the
/// daemon has it, with the plugin host's `PLATFORM_ENV_ALLOWLIST`. No value
/// of a secret is among them: never a `DOCKER_PASSWORD`, a cloud key or a
/// `HELMSMITH_*` or `SMITHAGENTS_*` variable.
pub(crate) const ENGINE_ENV_ALLOWLIST: [&str; 13] = [
    "PATH",
    "HOME",
    "USER",
    "TMPDIR",
    "LANG",
    "XDG_CONFIG_HOME",
    "XDG_RUNTIME_DIR",
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "DOCKER_CONFIG",
    "DOCKER_CERT_PATH",
    "DOCKER_TLS_VERIFY",
    "DOCKER_API_VERSION",
];

/// The variables of `snapshot` (the daemon's environment, read once) whose
/// names are in [`ENGINE_ENV_ALLOWLIST`] or the plugin host's
/// `PLATFORM_ENV_ALLOWLIST`. Names are compared byte for byte; each comes
/// once, sorted.
pub(crate) fn engine_process_env(
    snapshot: impl IntoIterator<Item = (OsString, OsString)>,
) -> BTreeMap<OsString, OsString> {
    let allowed = |name: &OsString| {
        ENGINE_ENV_ALLOWLIST
            .iter()
            .chain(PLATFORM_ENV_ALLOWLIST)
            .any(|known| known.as_bytes() == name.as_encoded_bytes())
    };
    snapshot
        .into_iter()
        .filter(|(name, _)| allowed(name))
        .collect()
}

/// Gives `cmd` the container engine's environment: `env_clear`, then each
/// variable of [`engine_process_env`]`(snapshot)`. Nothing reaches the
/// process that is not in that result, not what was set on `cmd` before.
/// Never put `cmd` in a log line or a message: its `Debug` shows the values.
pub fn set_engine_env_from(
    cmd: &mut Command,
    snapshot: impl IntoIterator<Item = (OsString, OsString)>,
) -> &mut Command {
    cmd.env_clear();
    for (name, value) in engine_process_env(snapshot) {
        cmd.env(name, value);
    }
    cmd
}

/// [`set_engine_env_from`], then each of `values` set on `cmd`: the one way a
/// value reaches the container engine's command. The arguments name a value
/// (`-e NAME`); they never hold it.
pub fn set_engine_env_with(
    cmd: &mut Command,
    snapshot: &[(OsString, OsString)],
    values: &[(OsString, OsString)],
) {
    set_engine_env_from(cmd, snapshot.iter().cloned());
    cmd.envs(values.iter().cloned());
}

/// What a container's program is given: the names for `-e`, the values for
/// the engine command's environment (the arguments name a value, never hold
/// it). `Debug` prints the names only.
pub struct ContainerEnv {
    names: Vec<String>,
    values: Vec<(OsString, OsString)>,
}

impl ContainerEnv {
    /// The variables' names, each once, sorted ([`git_env`]'s are in its
    /// own order).
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The variables, as `(name, value)`, in the order of [`Self::names`].
    pub fn values(&self) -> &[(OsString, OsString)] {
        &self.values
    }
}

impl std::fmt::Debug for ContainerEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerEnv")
            .field("names", &self.names)
            .finish_non_exhaustive()
    }
}

/// [`agent_process_env`] on an empty snapshot: the variables `given` holds
/// for `program` (never another program's), the binding's `fixed` variables
/// and [`NO_MISE_INSTALL_ON_RUN`]; nothing of the daemon's. The run line
/// gives `HOME` itself (`-e HOME=/home/agent`), so a `HOME` here is one the
/// owner chose, and the engine's collision check refuses it
/// ([`colliding_name`]).
///
/// This is the one caller of [`agent_process_env`] for a container, and so
/// the one place that takes the text of a value of `given` for it.
pub fn container_env(
    given: &AgentEnv,
    program: AgentProgram,
    rules: &SignInRules,
    fixed: &[(String, String)],
) -> ContainerEnv {
    // The program's folder variable names a path of this computer: never
    // handed in, whatever `given` or `fixed` hold.
    let folder = rules.rule(program).and_then(|rule| rule.folder.as_deref());
    let values: Vec<_> = agent_process_env(Vec::new(), given, program, rules, fixed)
        .into_iter()
        .filter(|(name, _)| folder.is_none_or(|f| name.as_encoded_bytes() != f.as_bytes()))
        .collect();
    let names = values
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    ContainerEnv { names, values }
}

/// A one-shot container's git variables, handed by name like any other
/// (`-e NAME`, the value on the engine command's environment):
/// `GIT_TERMINAL_PROMPT=0`, and with a credential `HELMSMITH_GIT_TOKEN`
/// and `HELMSMITH_GIT_USER`. The names are in that order, not sorted.
///
/// With [`container_env`], the one place that takes the text of a git token
/// for a process: a one-shot container's, or the daemon's own clone's.
pub fn git_env(credential: Option<&GitCredential>) -> ContainerEnv {
    let mut values = vec![(OsString::from(NO_PROMPT_VAR), OsString::from("0"))];
    if let Some(credential) = credential {
        values.push((
            OsString::from(TOKEN_VAR),
            OsString::from(credential.token.expose()),
        ));
        values.push((
            OsString::from(USER_VAR),
            OsString::from(credential.user.as_str()),
        ));
    }
    let names = values
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    ContainerEnv { names, values }
}

/// A name the engine's own command is given: one of [`ENGINE_ENV_ALLOWLIST`]
/// or the plugin host's `PLATFORM_ENV_ALLOWLIST`.
pub(crate) fn is_engine_name(name: &str) -> bool {
    ENGINE_ENV_ALLOWLIST
        .iter()
        .chain(PLATFORM_ENV_ALLOWLIST)
        .any(|known| *known == name)
}

/// The first of `env`'s names, sorted, that is an engine's name.
pub fn colliding_name(env: &ContainerEnv) -> Option<&str> {
    env.names()
        .iter()
        .map(String::as_str)
        .find(|name| is_engine_name(name))
}

/// Whether `env` holds one of `program`'s sign-in variables
/// (`ProgramSignIn::variables`; its folder does not count). A program with
/// no rule needs none: true.
pub fn holds_sign_in(env: &ContainerEnv, program: AgentProgram, rules: &SignInRules) -> bool {
    rules.rule(program).is_none_or(|rule| {
        env.names()
            .iter()
            .any(|name| rule.variables.iter().any(|v| v == name))
    })
}

/// Kills the process group led by the process it names when dropped, unless
/// disarmed first. The process must have been started as the leader of a
/// group of its own (`process_group(0)`).
///
/// Declare it after the child it guards, so it is dropped first: the group
/// is then killed while its leader is not yet reaped and the id cannot have
/// been given to another process. For the same reason, disarm it once the
/// leader has been waited for.
pub struct GroupKiller(Option<u32>);

impl GroupKiller {
    /// A guard for the group led by the process with this id (`None`: the
    /// process is already gone, and nothing is killed).
    pub fn of(leader: Option<u32>) -> Self {
        Self(leader)
    }

    /// Leaves the group alone from here on.
    pub fn disarm(&mut self) {
        self.0 = None;
    }

    /// Asks the group to stop (SIGTERM), then waits until its leader has
    /// ended, for at most [`STOP_GRACE`]. The leader is looked at without
    /// being reaped, so the group's id stays its own. The guard stays armed:
    /// what is left when it is dropped is killed. Nothing happens once it
    /// is disarmed.
    pub async fn stop(&self) {
        self.stop_after(STOP_GRACE).await;
    }

    /// [`Self::stop`], waiting `grace` instead of [`STOP_GRACE`]: a sandbox
    /// tool has a grace of its own.
    pub async fn stop_after(&self, grace: Duration) {
        let Some(leader) = self.0 else {
            return;
        };
        signal_group(Some(leader), rustix::process::Signal::TERM);
        let deadline = tokio::time::Instant::now() + grace;
        while !leader_has_ended(leader) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(STOP_POLL).await;
        }
    }

    /// Sends SIGHUP to the group, as a terminal that closes does. The guard
    /// stays armed.
    pub fn hang_up(&self) {
        signal_group(self.0, rustix::process::Signal::HUP);
    }

    /// Kills the group now, once.
    pub fn kill(&mut self) {
        kill_group(self.0.take());
    }
}

impl Drop for GroupKiller {
    fn drop(&mut self) {
        kill_group(self.0);
    }
}

/// Sends SIGKILL to every process of the group led by `leader`.
pub(crate) fn kill_group(leader: Option<u32>) {
    signal_group(leader, rustix::process::Signal::KILL);
}

/// Whether the process `leader`, a child of this one, has ended. It is not
/// reaped, so its group's id stays its own. One that cannot be looked at
/// (not ours, or gone) counts as ended.
pub fn leader_has_ended(leader: u32) -> bool {
    #[cfg(unix)]
    {
        use rustix::process::{waitid, Pid, WaitId, WaitIdOptions};
        let Some(pid) = i32::try_from(leader).ok().and_then(Pid::from_raw) else {
            return true;
        };
        let peek = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        !matches!(waitid(WaitId::Pid(pid), peek), Ok(None))
    }
    #[cfg(not(unix))]
    {
        let _ = leader;
        true
    }
}

fn signal_group(leader: Option<u32>, signal: rustix::process::Signal) {
    #[cfg(unix)]
    if let Some(pid) = leader
        .and_then(|id| i32::try_from(id).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        // The group may be gone already.
        let _ = rustix::process::kill_process_group(pid, signal);
    }
}

/// A process as it was when it was started: its id, and its start time as the system reports
/// it. An id is given again once its process has ended; with the start time it names one
/// process only. `Debug` prints the id only.
#[derive(Clone, PartialEq, Eq)]
pub struct ProcessMark {
    pub pid: u32,
    pub started: String,
}

impl ProcessMark {
    /// The mark of the process `pid` now: its start time from `/proc/<pid>/stat` on Linux,
    /// from the system's own `ps` elsewhere. `None` when it cannot be read (no such process,
    /// for one). Blocking: an async caller runs it with `spawn_blocking`.
    pub fn read(pid: u32) -> Option<ProcessMark> {
        let started = start_time_of(pid)?;
        Some(ProcessMark { pid, started })
    }

    /// Whether the process this mark names still runs: a process has its id, and that
    /// process started when the mark says. Blocking, as [`Self::read`].
    pub fn is_running(&self) -> bool {
        self.look() == Leader::Same
    }
}

/// Whether a process has the id `pid` (one that is not ours counts).
fn process_exists(pid: u32) -> bool {
    #[cfg(unix)]
    {
        use rustix::process::{test_kill_process, Pid};
        let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
            return false;
        };
        match test_kill_process(pid) {
            Ok(()) => true,
            Err(e) => e == rustix::io::Errno::PERM,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// The start time of the process `pid`, as the system reports it; `None` when it cannot be
/// read.
fn start_time_of(pid: u32) -> Option<String> {
    if cfg!(target_os = "linux") {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The program's name, in parentheses, may hold spaces: the fields after it are
        // counted from its closing one. The start time is field 22, the 20th after it.
        let after = stat.get(stat.rfind(')')? + 1..)?;
        return after.split_whitespace().nth(19).map(str::to_owned);
    }
    let mut ps = std::process::Command::new("/bin/ps");
    ps.args(["-o", "lstart=", "-p", &pid.to_string()])
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    // Through the fence, as every program the daemon starts.
    let out = crate::process::spawn_std(&mut ps)
        .ok()?
        .wait_with_output()
        .ok()?;
    let started = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !started.is_empty()).then_some(started)
}

/// What a mark's process id names now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leader {
    /// The process the mark names still runs.
    Same,
    /// No process has the id.
    Gone,
    /// Another process has the id: its start time is not the mark's.
    Other,
    /// A process has the id, and its start time cannot be read.
    Unknown,
}

/// What a mark's id names, from whether a process has the id and the start time read for it.
fn leader_from(mark: &ProcessMark, exists: bool, started: Option<&str>) -> Leader {
    if !exists {
        return Leader::Gone;
    }
    match started {
        None => Leader::Unknown,
        Some(now) if now == mark.started => Leader::Same,
        Some(_) => Leader::Other,
    }
}

impl ProcessMark {
    /// What this mark's id names now. Blocking, as [`Self::read`].
    fn look(&self) -> Leader {
        let exists = process_exists(self.pid);
        let started = if exists {
            start_time_of(self.pid)
        } else {
            None
        };
        leader_from(self, exists, started.as_deref())
    }
}

/// How [`end_group_by`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LostGroup {
    /// The id did not name the mark's process: nothing was signalled.
    NotOurs,
    /// The id names another process now: the group was asked to stop, and not killed.
    Reused,
    /// The group was asked to stop, then killed.
    Ended,
}

/// Ends a lost group by its leader's id: `look` tells what the id names, `signal` sends a
/// signal to the group. Nothing is sent unless the first look finds the mark's own process.
/// After a hang-up and a stop, it waits up to `grace` while the leader runs, then kills the
/// group.
async fn end_group_by<L, F>(
    mut look: L,
    mut signal: impl FnMut(rustix::process::Signal),
    grace: Duration,
    poll: Duration,
) -> LostGroup
where
    L: FnMut() -> F,
    F: std::future::Future<Output = Leader>,
{
    use rustix::process::Signal;
    if look().await != Leader::Same {
        return LostGroup::NotOurs;
    }
    signal(Signal::HUP);
    signal(Signal::TERM);
    let deadline = tokio::time::Instant::now() + grace;
    // A start time that cannot be read is no end: the leader is waited on as one that runs.
    let last = loop {
        let now = look().await;
        if !matches!(now, Leader::Same | Leader::Unknown) || tokio::time::Instant::now() >= deadline
        {
            break now;
        }
        tokio::time::sleep(poll).await;
    };
    // A leader gone may leave its group behind, so the group is killed whatever the leader's
    // state, unless its id now names another process.
    if last == Leader::Other {
        return LostGroup::Reused;
    }
    signal(Signal::KILL);
    LostGroup::Ended
}

/// Ends the process group a stopped daemon's CLI left, led by `mark`'s process. Only when
/// that process is still the one the mark names (its id, and its start time) is the group
/// hung up, asked to stop and given [`STOP_GRACE`] while its leader runs. It is then killed,
/// unless the id now names another process. A process whose start time differs, or cannot be
/// read, is never signalled. It is no child of this daemon, so it is looked at by its mark,
/// never waited for.
pub async fn end_lost_group(mark: &ProcessMark) {
    let look = || {
        let mark = mark.clone();
        async move {
            tokio::task::spawn_blocking(move || mark.look())
                .await
                .unwrap_or(Leader::Unknown)
        }
    };
    let leader = Some(mark.pid);
    let signal = |signal| signal_group(leader, signal);
    // Each look starts the system's `ps`: a look every tenth of a second is enough.
    match end_group_by(look, signal, STOP_GRACE, Duration::from_millis(100)).await {
        LostGroup::NotOurs => tracing::info!(pid = mark.pid, "cli_process_not_ours"),
        LostGroup::Reused => tracing::info!(pid = mark.pid, "cli_process_reused"),
        LostGroup::Ended => tracing::info!(pid = mark.pid, "a lost CLI was ended"),
    }
}

impl std::fmt::Debug for ProcessMark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessMark")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod process_mark_tests {
    use super::ProcessMark;

    #[test]
    fn a_process_mark_matches_its_own_process_only() {
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 30"])
            .spawn()
            .unwrap();
        let pid = child.id();
        let mark = ProcessMark::read(pid).unwrap_or_else(|| panic!("the child's mark is read"));
        assert_eq!(mark.pid, pid);
        assert!(mark.is_running(), "its own mark");
        let other = ProcessMark {
            pid,
            started: "Thu Jan  1 00:00:00 1970".into(),
        };
        assert!(!other.is_running(), "another start time");
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!mark.is_running(), "a reaped process");
        assert!(ProcessMark::read(pid).is_none() || !mark.is_running());
        assert!(!format!("{mark:?}").contains(&mark.started));
    }

    /// A `/bin/sh` child that ignores a hang-up and a stop, in a group of its own.
    fn stubborn() -> std::process::Child {
        use std::os::unix::process::CommandExt as _;
        std::process::Command::new("/bin/sh")
            .args(["-c", "trap '' HUP TERM; while :; do sleep 1; done"])
            .process_group(0)
            .spawn()
            .unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_lost_group_is_ended_only_when_it_is_its_own() {
        // Another start time: never signalled.
        let mut other = stubborn();
        let not_ours = ProcessMark {
            pid: other.id(),
            started: "Thu Jan  1 00:00:00 1970".into(),
        };
        super::end_lost_group(&not_ours).await;
        assert!(
            other.try_wait().unwrap().is_none(),
            "another's process was ended"
        );
        other.kill().unwrap();
        other.wait().unwrap();
        // Its own: ended, though it ignores a hang-up and a stop.
        let mut own = stubborn();
        let mark = ProcessMark::read(own.id()).unwrap_or_else(|| panic!("its mark is read"));
        super::end_lost_group(&mark).await;
        // Bounded: a group left running fails here, and is killed so the test ends.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let status = loop {
            if let Some(status) = own.try_wait().unwrap() {
                break Some(status);
            }
            if std::time::Instant::now() >= deadline {
                own.kill().unwrap();
                own.wait().unwrap();
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        assert!(
            status.is_some_and(|status| !status.success()),
            "its own group still ran"
        );
    }
}

#[cfg(test)]
mod lost_group_tests {
    use std::time::Duration;

    use rustix::process::Signal;

    use super::{end_group_by, leader_from, Leader, LostGroup, ProcessMark};

    /// Runs `end_group_by` over these looks (the last one repeats), with a grace of 300 ms.
    /// Answers how it ended, the signals sent, and how many looks it took.
    async fn ends_over(looks: &[Leader]) -> (LostGroup, Vec<Signal>, usize) {
        let taken = std::cell::Cell::new(0_usize);
        let look = || {
            let at = taken.get();
            taken.set(at + 1);
            let leader = looks[at.min(looks.len() - 1)];
            async move { leader }
        };
        let mut sent = Vec::new();
        let ended = end_group_by(
            look,
            |signal| sent.push(signal),
            Duration::from_millis(300),
            Duration::from_millis(10),
        )
        .await;
        (ended, sent, taken.get())
    }

    #[tokio::test]
    async fn a_leader_gone_with_its_group_left_still_gets_the_group_killed() {
        let (ended, sent, _) = ends_over(&[Leader::Same, Leader::Gone]).await;
        assert_eq!(ended, LostGroup::Ended);
        assert_eq!(sent, [Signal::HUP, Signal::TERM, Signal::KILL]);
    }

    #[tokio::test]
    async fn a_leader_that_outlasts_the_grace_is_killed() {
        let (ended, sent, _) = ends_over(&[Leader::Same]).await;
        assert_eq!(ended, LostGroup::Ended);
        assert_eq!(sent, [Signal::HUP, Signal::TERM, Signal::KILL]);
    }

    #[tokio::test]
    async fn a_reused_pid_is_untouched() {
        let (ended, sent, _) = ends_over(&[Leader::Same, Leader::Other]).await;
        assert_eq!(ended, LostGroup::Reused);
        assert_eq!(sent, [Signal::HUP, Signal::TERM], "the group was killed");
        for first in [Leader::Other, Leader::Gone, Leader::Unknown] {
            let (ended, sent, _) = ends_over(&[first]).await;
            assert_eq!(ended, LostGroup::NotOurs, "{first:?}");
            assert!(sent.is_empty(), "{first:?} was signalled");
        }
    }

    #[tokio::test]
    async fn an_unreadable_start_time_is_not_taken_for_an_end() {
        // A start time that cannot be read is waited on as a leader that runs, then killed.
        let (ended, sent, looks) = ends_over(&[Leader::Same, Leader::Unknown]).await;
        assert_eq!(ended, LostGroup::Ended);
        assert_eq!(sent, [Signal::HUP, Signal::TERM, Signal::KILL]);
        assert!(looks > 3, "it stopped waiting after {looks} looks");
        let mark = ProcessMark {
            pid: 1,
            started: "Thu Jan  1 00:00:00 1970".into(),
        };
        assert_eq!(leader_from(&mark, true, None), Leader::Unknown);
        assert_eq!(leader_from(&mark, false, None), Leader::Gone);
        assert_eq!(leader_from(&mark, true, Some("another")), Leader::Other);
        assert_eq!(leader_from(&mark, true, Some(&mark.started)), Leader::Same);
    }

    /// Whether a process has the id `pid` (an ended child of `init` is reaped at once).
    fn alive(pid: i32) -> bool {
        rustix::process::Pid::from_raw(pid)
            .is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_child_outliving_its_leader_is_ended() {
        use std::os::unix::process::CommandExt as _;
        let scratch = tempfile::tempdir().unwrap();
        let pid_file = scratch.path().join("child.pid");
        // The leader ends on a hang-up; its child, in the same group, ignores a hang-up and a
        // stop.
        let mut leader = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                "sh -c \"trap '' HUP TERM; while :; do sleep 1; done\" & echo $! > \"$1\"; wait",
                "leader",
            ])
            .arg(&pid_file)
            .process_group(0)
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let child = loop {
            if let Some(pid) = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|text| text.trim().parse::<i32>().ok())
            {
                break pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the child never started"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        let mark = ProcessMark::read(leader.id()).unwrap_or_else(|| panic!("its mark is read"));
        // The leader is reaped as soon as it ends, as a lost CLI's leader is by `init`.
        let reaper = std::thread::spawn(move || leader.wait());
        super::end_lost_group(&mark).await;
        reaper.join().unwrap().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while alive(child) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let outlived = alive(child);
        if outlived {
            if let Some(pid) = rustix::process::Pid::from_raw(child) {
                let _ = rustix::process::kill_process(pid, Signal::KILL);
            }
        }
        assert!(!outlived, "the leader's child outlived it");
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::ffi::{OsStr, OsString};

    use helmsmith_contracts::secret::Secret;
    use helmsmith_protocol::secrets::{
        ProgramSignIn, SignInRule, CLAUDE_CODE_SIGN_IN, CLAUDE_CODE_SIGN_IN_VARIABLES,
    };

    use super::*;
    use helmsmith_contracts::secret::agent_env::AgentEnv;

    // Every value below is made up; `5ecret` marks the ones a leak would show.

    /// A daemon's environment, injected: never the test process's own.
    fn snapshot(vars: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        vars.iter()
            .map(|&(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    fn given(vars: &[(&str, &str)]) -> AgentEnv {
        AgentEnv::new(
            vars.iter()
                .map(|&(k, v)| (k.to_owned(), Secret::new(v)))
                .collect(),
        )
    }

    /// A set of rules of the test's own: `(program, variables, folder)`.
    fn rules(rules: &[(AgentProgram, &[&str], Option<&str>)]) -> SignInRules {
        SignInRules::new(
            rules
                .iter()
                .map(|&(program, variables, folder)| ProgramSignIn {
                    program,
                    variables: variables.iter().map(|v| (*v).to_owned()).collect(),
                    folder: folder.map(str::to_owned),
                })
                .collect(),
        )
        .expect("the test's rules share no name")
    }

    /// What the process of `program` is given, by name; a name given twice
    /// would fail.
    fn built_for(
        snapshot: Vec<(OsString, OsString)>,
        given: &AgentEnv,
        program: AgentProgram,
        rules: &SignInRules,
        fixed: &[(String, String)],
    ) -> HashMap<OsString, OsString> {
        let vars = agent_process_env(snapshot, given, program, rules, fixed);
        let count = vars.len();
        let env: HashMap<_, _> = vars.into_iter().collect();
        assert_eq!(env.len(), count, "a name is given once");
        env
    }

    /// [`built_for`] Claude Code, whose rule alone is `rule`, with nothing
    /// fixed.
    fn built(
        snapshot: Vec<(OsString, OsString)>,
        given: &AgentEnv,
        rule: &SignInRule,
    ) -> HashMap<OsString, OsString> {
        let rules = rules(&[(AgentProgram::ClaudeCode, rule.variables, rule.folder)]);
        built_for(snapshot, given, AgentProgram::ClaudeCode, &rules, &[])
    }

    fn three() -> SignInRules {
        rules(&[
            (
                AgentProgram::ClaudeCode,
                &["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"],
                Some("CLAUDE_CONFIG_DIR"),
            ),
            (AgentProgram::Agy, &["GEMINI_API_KEY"], None),
            (
                AgentProgram::Codex,
                &["CODEX_API_KEY", "OPENAI_API_KEY"],
                Some("CODEX_HOME"),
            ),
        ])
    }

    #[test]
    fn each_program_s_assigned_sign_in_reaches_its_own_agents_only() {
        let daemon = snapshot(&[
            ("PATH", "/usr/bin"),
            ("OPENAI_API_KEY", "inherited-5ecret"),
            ("ANTHROPIC_API_KEY", "inherited-5ecret"),
        ]);
        let given = given(&[
            ("CLAUDE_CODE_OAUTH_TOKEN", "claude-5ecret"),
            ("CODEX_API_KEY", "codex-5ecret"),
            ("GH_TOKEN", "gh-5ecret"),
        ]);
        let claude = built_for(
            daemon.clone(),
            &given,
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        is(&claude, "CLAUDE_CODE_OAUTH_TOKEN", Some("claude-5ecret"));
        is(&claude, "CODEX_API_KEY", None); // another program's assigned variable
        is(&claude, "GH_TOKEN", Some("gh-5ecret"));
        is(&claude, "ANTHROPIC_API_KEY", None); // its own inherited sign-in, assigned away
        is(&claude, "OPENAI_API_KEY", Some("inherited-5ecret")); // another's inherited one stays
        let codex = built_for(daemon.clone(), &given, AgentProgram::Codex, &three(), &[]);
        is(&codex, "CODEX_API_KEY", Some("codex-5ecret"));
        is(&codex, "CLAUDE_CODE_OAUTH_TOKEN", None);
        is(&codex, "OPENAI_API_KEY", None); // its own, assigned away
        let agy = built_for(daemon, &given, AgentProgram::Agy, &three(), &[]);
        is(&agy, "CLAUDE_CODE_OAUTH_TOKEN", None);
        is(&agy, "CODEX_API_KEY", None);
        is(&agy, "GH_TOKEN", Some("gh-5ecret"));
    }

    /// A pin: it held on the code as it stood (the folder variable is in
    /// `ProgramSignIn::assigns`), and it is what an own-folder agent depends
    /// on: the sign-in service gives it the folder and nothing else.
    #[test]
    fn an_environment_that_names_only_the_folder_still_strips_the_programs_inherited_variables() {
        let daemon = snapshot(&[
            ("PATH", "/usr/bin"),
            ("ANTHROPIC_API_KEY", "inherited-5ecret"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "inherited-tok"),
            ("OPENAI_API_KEY", "other-5ecret"),
        ]);
        let env = built_for(
            daemon,
            &given(&[("CLAUDE_CONFIG_DIR", "/path/to/home/claude-config")]),
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        is(
            &env,
            "CLAUDE_CONFIG_DIR",
            Some("/path/to/home/claude-config"),
        );
        is(&env, "ANTHROPIC_API_KEY", None);
        is(&env, "CLAUDE_CODE_OAUTH_TOKEN", None);
        // Another program's inherited variable is not Claude Code's to lose.
        is(&env, "OPENAI_API_KEY", Some("other-5ecret"));
    }

    #[test]
    fn the_daemon_s_own_variables_are_set_last() {
        let given = given(&[
            ("AGY_CLI_DISABLE_AUTO_UPDATE", "false"),
            ("MISE_NOT_FOUND_AUTO_INSTALL", "true"),
        ]);
        let fixed = [("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned())];
        let env = built_for(
            snapshot(&[("MISE_NOT_FOUND_AUTO_INSTALL", "true")]),
            &given,
            AgentProgram::Agy,
            &three(),
            &fixed,
        );
        // The binding's over [agent_env].
        is(&env, "AGY_CLI_DISABLE_AUTO_UPDATE", Some("true"));
        // Over everything: the snapshot, [agent_env] and the binding's.
        is(&env, "MISE_NOT_FOUND_AUTO_INSTALL", Some("false"));
        assert_eq!(
            NO_MISE_INSTALL_ON_RUN,
            ("MISE_NOT_FOUND_AUTO_INSTALL", "false")
        );
    }

    #[test]
    fn the_daemon_s_own_variable_wins_over_a_binding_s() {
        let fixed = [("MISE_NOT_FOUND_AUTO_INSTALL".to_owned(), "true".to_owned())];
        let env = built_for(
            snapshot(&[("MISE_NOT_FOUND_AUTO_INSTALL", "true")]),
            &given(&[]),
            AgentProgram::Agy,
            &three(),
            &fixed,
        );
        is(&env, "MISE_NOT_FOUND_AUTO_INSTALL", Some("false"));
    }

    /// Asserts a variable's value; a failure names the variable, never its value.
    #[track_caller]
    fn is(env: &HashMap<OsString, OsString>, name: &str, want: Option<&str>) {
        assert!(value(env, name) == want, "{name} is not what it should be");
    }

    fn value<'a>(env: &'a HashMap<OsString, OsString>, name: &str) -> Option<&'a str> {
        env.get(OsStr::new(name))
            .map(|v| v.to_str().expect("a test's values are UTF-8"))
    }

    const DAEMON: [(&str, &str); 13] = [
        ("PATH", "/usr/bin"),
        ("HOME", "/path/to/home"),
        ("SMITHAGENTS_HOME", "/path/to/sa"),
        ("SMITHAGENTS_SECRET_X__TOKEN", "plugin-5ecret"),
        // One variable of each group of Claude Code's sign-in rule: a
        // provider switch, credentials, the base address.
        ("CLAUDE_CODE_USE_BEDROCK", "1"),
        ("ANTHROPIC_API_KEY", "api-5ecret"),
        ("ANTHROPIC_BASE_URL", "https://gateway.invalid"),
        ("ANTHROPIC_AUTH_TOKEN", "auth-5ecret"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "inherited-5ecret"),
        // Inherited on purpose.
        ("CLAUDE_CONFIG_DIR", "/path/to/cfg"),
        ("AWS_REGION", "eu-west-1"),
        ("CLOUD_ML_REGION", "europe-west1"),
        ("GH_TOKEN", "old"),
    ];

    #[test]
    fn an_assigned_sign_in_is_the_only_one_the_agent_has() {
        let rule = &CLAUDE_CODE_SIGN_IN;
        let env = built(
            snapshot(&DAEMON),
            &given(&[
                ("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret"),
                ("GH_TOKEN", "new-5ecret"),
            ]),
            rule,
        );
        is(&env, "CLAUDE_CODE_OAUTH_TOKEN", Some("assigned-5ecret"));
        is(&env, "GH_TOKEN", Some("new-5ecret"));
        for gone in [
            "CLAUDE_CODE_USE_BEDROCK",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_AUTH_TOKEN",
            "SMITHAGENTS_SECRET_X__TOKEN",
        ] {
            is(&env, gone, None);
        }
        for kept in [
            "PATH",
            "HOME",
            "SMITHAGENTS_HOME",
            "CLAUDE_CONFIG_DIR",
            "AWS_REGION",
            "CLOUD_ML_REGION",
        ] {
            is(
                &env,
                kept,
                DAEMON.iter().find(|(k, _)| *k == kept).map(|(_, v)| *v),
            );
        }
        is(&env, NO_MISE_INSTALL_ON_RUN.0, Some("false"));
        assert_eq!(env.len(), 9, "nothing else");

        // No sign-in assigned: everything passes as it did, plugin secrets
        // aside.
        let env = built(
            snapshot(&DAEMON),
            &given(&[("GH_TOKEN", "new-5ecret")]),
            rule,
        );
        is(&env, "GH_TOKEN", Some("new-5ecret"));
        assert_eq!(value(&env, "CLAUDE_CODE_USE_BEDROCK"), Some("1"));
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), Some("api-5ecret"));
        assert_eq!(
            value(&env, "ANTHROPIC_BASE_URL"),
            Some("https://gateway.invalid")
        );
        assert_eq!(
            value(&env, "CLAUDE_CODE_OAUTH_TOKEN"),
            Some("inherited-5ecret")
        );
        assert_eq!(value(&env, "SMITHAGENTS_SECRET_X__TOKEN"), None);
        assert_eq!(
            env.len(),
            DAEMON.len(),
            "the plugin secret gone, mise's variable added"
        );

        // Named beside the sign-in, a variable of the rule is set again, to
        // the value given; the others of the rule stay gone.
        let env = built(
            snapshot(&DAEMON),
            &given(&[
                ("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret"),
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
                ("ANTHROPIC_API_KEY", "named-api-5ecret"),
                ("ANTHROPIC_BASE_URL", "https://named.invalid"),
            ]),
            rule,
        );
        assert_eq!(
            value(&env, "CLAUDE_CODE_OAUTH_TOKEN"),
            Some("assigned-5ecret")
        );
        assert_eq!(value(&env, "CLAUDE_CODE_USE_BEDROCK"), Some("1"));
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), Some("named-api-5ecret"));
        assert_eq!(
            value(&env, "ANTHROPIC_BASE_URL"),
            Some("https://named.invalid")
        );
        assert_eq!(value(&env, "ANTHROPIC_AUTH_TOKEN"), None);

        // The folder alone assigns a sign-in too: then none of the rule's
        // variables is inherited, all of them in the daemon's environment.
        let mut every = snapshot(&DAEMON);
        every.extend(snapshot(
            &CLAUDE_CODE_SIGN_IN_VARIABLES.map(|name| (name, "inherited-5ecret")),
        ));
        let env = built(
            every,
            &given(&[("CLAUDE_CONFIG_DIR", "/path/to/given")]),
            rule,
        );
        for name in CLAUDE_CODE_SIGN_IN_VARIABLES {
            assert_eq!(value(&env, name), None, "{name}");
        }
        assert_eq!(value(&env, "CLAUDE_CONFIG_DIR"), Some("/path/to/given"));

        // Given nothing: the snapshot as `remove_plugin_secrets` left it.
        let env = built(snapshot(&DAEMON), &AgentEnv::default(), rule);
        let want: HashMap<_, _> = snapshot(&DAEMON)
            .into_iter()
            .filter(|(k, _)| k != "SMITHAGENTS_SECRET_X__TOKEN")
            .chain(snapshot(&[NO_MISE_INSTALL_ON_RUN]))
            .collect();
        assert_eq!(env, want);
    }

    #[test]
    fn the_rule_applied_is_the_one_handed_in() {
        // A test's own rules: the builder knows no agent program, so
        // Claude Code's variables are only another program's here.
        let with_folder = SignInRule {
            variables: &["A1_RULE_KEY"],
            folder: Some("A1_RULE_HOME"),
        };
        let mut daemon = snapshot(&DAEMON);
        daemon.extend(snapshot(&[
            ("A1_RULE_KEY", "inherited"),
            ("A1_RULE_HOME", "/path/to/old"),
        ]));
        let claude_codes = [
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("ANTHROPIC_API_KEY", "api-5ecret"),
            ("ANTHROPIC_BASE_URL", "https://gateway.invalid"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "inherited-5ecret"),
        ];

        let env = built(
            daemon.clone(),
            &given(&[("A1_RULE_KEY", "given-5ecret")]),
            &with_folder,
        );
        assert_eq!(value(&env, "A1_RULE_KEY"), Some("given-5ecret"));
        // A folder that is not named stays the daemon's.
        assert_eq!(value(&env, "A1_RULE_HOME"), Some("/path/to/old"));
        for (name, inherited) in claude_codes {
            assert_eq!(value(&env, name), Some(inherited), "{name}");
        }

        let env = built(
            daemon.clone(),
            &given(&[("A1_RULE_HOME", "/path/to/new")]),
            &with_folder,
        );
        assert_eq!(value(&env, "A1_RULE_KEY"), None);
        assert_eq!(value(&env, "A1_RULE_HOME"), Some("/path/to/new"));

        // Two variables and no folder: naming one drops the other; naming
        // what is Claude Code's folder assigns this program nothing.
        let two = SignInRule {
            variables: &["A1_RULE_KEY", "A1_RULE_URL"],
            folder: None,
        };
        daemon.extend(snapshot(&[("A1_RULE_URL", "https://old.invalid")]));
        let env = built(
            daemon.clone(),
            &given(&[("A1_RULE_KEY", "given-5ecret")]),
            &two,
        );
        assert_eq!(value(&env, "A1_RULE_KEY"), Some("given-5ecret"));
        assert_eq!(value(&env, "A1_RULE_URL"), None);
        assert_eq!(value(&env, "A1_RULE_HOME"), Some("/path/to/old"));
        for (name, inherited) in claude_codes {
            assert_eq!(value(&env, name), Some(inherited), "{name}");
        }
        let env = built(
            daemon.clone(),
            &given(&[("CLAUDE_CONFIG_DIR", "/path/to/given")]),
            &two,
        );
        assert_eq!(value(&env, "A1_RULE_KEY"), Some("inherited"));
        assert_eq!(value(&env, "A1_RULE_URL"), Some("https://old.invalid"));
        assert_eq!(value(&env, "CLAUDE_CONFIG_DIR"), Some("/path/to/given"));
    }

    #[test]
    fn names_are_compared_exactly() {
        let rule = &CLAUDE_CODE_SIGN_IN;
        let mut daemon = snapshot(&DAEMON);
        daemon.extend(snapshot(&[
            ("anthropic_api_key", "lower-5ecret"),
            ("smithagents_secret_x__token", "lower-plugin-5ecret"),
            ("SMITHAGENTS_SECRET", "no-underscore"),
        ]));

        // Not one of the rule's names: no sign-in is assigned.
        let env = built(
            daemon.clone(),
            &given(&[("claude_code_oauth_token", "x")]),
            rule,
        );
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), Some("api-5ecret"));
        assert_eq!(
            value(&env, "CLAUDE_CODE_OAUTH_TOKEN"),
            Some("inherited-5ecret")
        );
        assert_eq!(value(&env, "claude_code_oauth_token"), Some("x"));

        // Assigned: only the rule's exact names go, and only the exact
        // plugin secret prefix.
        let env = built(
            daemon,
            &given(&[("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret")]),
            rule,
        );
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), None);
        assert_eq!(value(&env, "anthropic_api_key"), Some("lower-5ecret"));
        assert_eq!(value(&env, "SMITHAGENTS_SECRET_X__TOKEN"), None);
        assert_eq!(
            value(&env, "smithagents_secret_x__token"),
            Some("lower-plugin-5ecret")
        );
        assert_eq!(value(&env, "SMITHAGENTS_SECRET"), Some("no-underscore"));
    }

    #[cfg(unix)]
    #[test]
    fn a_variable_that_is_not_utf8_is_carried_as_it_is() {
        use std::os::unix::ffi::OsStringExt;

        let odd_value = OsString::from_vec(b"caf\xe9".to_vec());
        let odd_name = OsString::from_vec(b"A1_CAF\xc9".to_vec());
        let mut daemon = snapshot(&DAEMON);
        daemon.push((OsString::from("A1_LATIN1"), odd_value.clone()));
        daemon.push((odd_name.clone(), OsString::from("plain")));
        daemon.push((OsString::from("ANTHROPIC_PROFILE"), odd_value.clone()));

        for agent in [
            AgentEnv::default(),
            given(&[("CLAUDE_CODE_OAUTH_TOKEN", "a-5ecret")]),
        ] {
            let env = built(daemon.clone(), &agent, &CLAUDE_CODE_SIGN_IN);
            assert_eq!(env.get(OsStr::new("A1_LATIN1")), Some(&odd_value));
            assert_eq!(env.get(&odd_name), Some(&OsString::from("plain")));
        }
        // One of the rule's, dropped by its name whatever its value.
        let env = built(daemon.clone(), &AgentEnv::default(), &CLAUDE_CODE_SIGN_IN);
        assert_eq!(env.get(OsStr::new("ANTHROPIC_PROFILE")), Some(&odd_value));
        let assigned = given(&[("CLAUDE_CODE_OAUTH_TOKEN", "a-5ecret")]);
        let env = built(daemon, &assigned, &CLAUDE_CODE_SIGN_IN);
        assert_eq!(env.get(OsStr::new("ANTHROPIC_PROFILE")), None);
    }

    /// What `cmd` is spawned with beyond clearing: each name and its value,
    /// `None` for a removal.
    fn explicit(cmd: &Command) -> HashMap<&OsStr, Option<&OsStr>> {
        cmd.as_std().get_envs().collect()
    }

    #[test]
    fn the_command_is_given_exactly_what_is_built() {
        // A snapshot of the test's own: the process's environment is
        // neither read nor changed here.
        let daemon = snapshot(&[
            ("PATH", "/usr/bin"),
            ("SMITHAGENTS_HOME", "/path/to/sa"),
            ("SMITHAGENTS_SECRET_X__TOKEN", "plugin-5ecret"),
            ("ANTHROPIC_API_KEY", "api-5ecret"),
            ("A1_CHILD_ENV_ORDINARY", "ordinary"),
        ]);
        let mut cmd = Command::new("true");
        cmd.env("A1_CHILD_ENV_SET_BEFORE", "dropped")
            .env("SMITHAGENTS_SECRET_A1_CHILD_ENV__TOKEN", "plugin-5ecret");
        set_agent_env_from(
            &mut cmd,
            daemon,
            &given(&[("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret")]),
            AgentProgram::ClaudeCode,
            &rules(&[(
                AgentProgram::ClaudeCode,
                CLAUDE_CODE_SIGN_IN.variables,
                CLAUDE_CODE_SIGN_IN.folder,
            )]),
            &[],
        );
        // Exactly this, each with its value: no plugin secret, none of the
        // rule's variables but the one given, and nothing set before (the
        // environment is cleared, not edited by name).
        let want: HashMap<&OsStr, Option<&OsStr>> = [
            ("PATH", "/usr/bin"),
            ("SMITHAGENTS_HOME", "/path/to/sa"),
            ("A1_CHILD_ENV_ORDINARY", "ordinary"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "assigned-5ecret"),
            NO_MISE_INSTALL_ON_RUN,
        ]
        .into_iter()
        .map(|(k, v)| (OsStr::new(k), Some(OsStr::new(v))))
        .collect();
        assert_eq!(explicit(&cmd), want);
    }

    #[test]
    fn the_engine_gets_the_allowed_names_only() {
        let built = engine_process_env(snapshot(&[
            ("PATH", "/usr/bin"),
            ("HOME", "/path/to/home"),
            ("LANG", "C.UTF-8"),
            ("DOCKER_HOST", "unix:///path/to/docker.sock"),
            ("DOCKER_CONTEXT", "example"),
            ("DOCKER_PASSWORD", "LEAK-1"),
            ("AWS_SECRET_ACCESS_KEY", "LEAK-2"),
            ("SMITHAGENTS_SECRET_VAULT__TOKEN", "LEAK-3"),
            ("HELMSMITH_SECRET_VAULT__TOKEN", "LEAK-5"),
            ("HELMSMITH_NO_ENGINE_LOOKUP", "1"),
            ("HELMSMITH_NO_SANDBOX_LOOKUP", "1"),
            ("SMITHAGENTS_HOME", "/path/to/home/.smithagents"),
            ("CONTAINER_HOST", "x"),
            ("XDG_DATA_HOME", "/x"),
            ("LC_ALL", "C"),
            ("GH_TOKEN", "LEAK-4"),
        ]));
        let names: Vec<&str> = built.keys().map(|k| k.to_str().unwrap()).collect();
        assert_eq!(
            names,
            ["DOCKER_CONTEXT", "DOCKER_HOST", "HOME", "LANG", "PATH"]
        );
        assert_eq!(
            built[OsStr::new("DOCKER_HOST")],
            OsStr::new("unix:///path/to/docker.sock")
        );
        let platform = engine_process_env(
            PLATFORM_ENV_ALLOWLIST
                .iter()
                .map(|n| (OsString::from(n), OsString::from("v"))),
        );
        assert_eq!(platform.len(), PLATFORM_ENV_ALLOWLIST.len());
        assert!(ENGINE_ENV_ALLOWLIST
            .iter()
            .chain(PLATFORM_ENV_ALLOWLIST)
            .all(|n| !n.starts_with("SMITHAGENTS_") && !n.starts_with("HELMSMITH_")));
        assert!(engine_process_env(Vec::new()).is_empty());
    }

    #[test]
    fn the_engine_s_command_is_given_exactly_what_is_built() {
        let mut cmd = Command::new("docker");
        cmd.env("SMITHAGENTS_SECRET_X__Y", "LEAK-5");
        set_engine_env_from(
            &mut cmd,
            snapshot(&[("PATH", "/usr/bin"), ("DOCKER_PASSWORD", "LEAK-6")]),
        );
        let given = explicit(&cmd);
        assert_eq!(given.len(), 1, "{given:?}");
        assert_eq!(
            given.get(OsStr::new("PATH")),
            Some(&Some(OsStr::new("/usr/bin")))
        );
        assert!(cmd
            .as_std()
            .get_envs()
            .all(|(_, v)| v.is_none_or(|v| !v.to_string_lossy().contains("LEAK"))));
    }

    #[test]
    fn the_engine_s_command_gets_its_values_and_nothing_else() {
        let snap = snapshot(&[
            ("PATH", "/usr/bin"),
            ("DOCKER_HOST", "unix:///run/docker.sock"),
            ("AWS_SECRET_ACCESS_KEY", "LEAK-7"),
            ("SMITHAGENTS_SECRET_X__Y", "LEAK-8"),
        ]);
        let mut cmd = Command::new("docker");
        cmd.env("BEFORE", "LEAK-9");
        set_engine_env_with(&mut cmd, &snap, &[("SA_VALUE".into(), "v-1".into())]);
        let given = explicit(&cmd);
        assert_eq!(given.len(), 3, "{given:?}");
        assert_eq!(
            given.get(OsStr::new("PATH")),
            Some(&Some(OsStr::new("/usr/bin")))
        );
        assert!(given.contains_key(OsStr::new("DOCKER_HOST")));
        assert_eq!(
            given.get(OsStr::new("SA_VALUE")),
            Some(&Some(OsStr::new("v-1")))
        );
    }

    #[test]
    fn set_agent_env_starts_from_the_daemon_s_environment() {
        // The one test that goes through `std::env::vars_os()`. It changes
        // nothing and looks only at the names it chose: `PATH`, which cargo
        // runs every test with, and its own.
        let mut cmd = Command::new("true");
        cmd.env("A1_CHILD_ENV_SET_BEFORE", "dropped");
        set_agent_env(
            &mut cmd,
            &given(&[("A1_CHILD_ENV_GIVEN", "given-5ecret")]),
            AgentProgram::ClaudeCode,
            &SignInRules::default(),
            &[],
        );
        let envs = explicit(&cmd);
        assert!(
            envs.contains_key(OsStr::new("PATH")),
            "the daemon's PATH is not inherited"
        );
        assert_eq!(
            envs.get(OsStr::new("A1_CHILD_ENV_GIVEN")),
            Some(&Some(OsStr::new("given-5ecret")))
        );
        assert!(!envs.contains_key(OsStr::new("A1_CHILD_ENV_SET_BEFORE")));
        assert!(
            envs.values().all(Option::is_some),
            "nothing is removed by name"
        );
    }

    /// A plugin's secret under either name, the new
    /// `HELMSMITH_SECRET_<PLUGIN>__<KEY>` or the old
    /// `SMITHAGENTS_SECRET_<PLUGIN>__<KEY>`, never reaches an agent, nor git.
    #[test]
    fn neither_secret_prefix_is_inherited_by_agents() {
        let mut daemon = snapshot(&DAEMON);
        daemon.extend(snapshot(&[
            ("SMITHAGENTS_SECRET_X__Y", "old-5ecret"),
            ("HELMSMITH_SECRET_X__Y", "new-5ecret"),
            ("HELMSMITH_HOME", "/path/to/tools-home"),
        ]));
        let env = built(daemon, &given(&[]), &CLAUDE_CODE_SIGN_IN);
        // No message quotes a value.
        for name in ["SMITHAGENTS_SECRET_X__Y", "HELMSMITH_SECRET_X__Y"] {
            assert!(value(&env, name).is_none(), "{name} reached the agent");
        }
        assert_eq!(value(&env, "HELMSMITH_HOME"), Some("/path/to/tools-home"));

        let mut cmd = Command::new("true");
        cmd.env("SMITHAGENTS_SECRET_SET__HERE", "x")
            .env("HELMSMITH_SECRET_SET__HERE", "x");
        remove_plugin_secrets(&mut cmd);
        let envs: HashMap<_, _> = cmd.as_std().get_envs().collect();
        for name in ["SMITHAGENTS_SECRET_SET__HERE", "HELMSMITH_SECRET_SET__HERE"] {
            assert!(
                envs.get(OsStr::new(name)).copied() == Some(None),
                "{name} reaches git"
            );
        }
    }

    #[test]
    fn only_plugin_secret_variables_are_removed() {
        let mut cmd = Command::new("true");
        cmd.env("SMITHAGENTS_SECRET_SET__HERE", "x")
            .env("SMITHAGENTS_HOME", "/home")
            .env("OTHER", "y");
        remove_plugin_secrets(&mut cmd);
        let envs: HashMap<_, _> = cmd.as_std().get_envs().collect();
        let val = |k: &str| envs.get(OsStr::new(k)).copied();
        assert_eq!(val("SMITHAGENTS_SECRET_SET__HERE"), Some(None));
        assert_eq!(val("SMITHAGENTS_HOME"), Some(Some(OsStr::new("/home"))));
        assert_eq!(val("OTHER"), Some(Some(OsStr::new("y"))));
    }

    #[test]
    fn a_container_gets_its_program_s_variables_and_nothing_of_the_daemon_s() {
        let env = container_env(
            &given(&[
                ("CLAUDE_CODE_OAUTH_TOKEN", "t-1"),
                ("GEMINI_API_KEY", "g-1"),
                ("SA_PLAIN", "p-1"),
            ]),
            AgentProgram::ClaudeCode,
            &three(),
            &[("FIXED_ONE".into(), "1".into())],
        );
        // agent_process_env gives each name once, sorted (a BTreeMap), the mise pair among them.
        assert_eq!(
            env.names(),
            [
                "CLAUDE_CODE_OAUTH_TOKEN",
                "FIXED_ONE",
                "MISE_NOT_FOUND_AUTO_INSTALL",
                "SA_PLAIN"
            ]
        );
        assert!(env
            .values()
            .contains(&("CLAUDE_CODE_OAUTH_TOKEN".into(), "t-1".into())));
        assert!(!env
            .names()
            .iter()
            .any(|n| n == "HOME" || n == "PATH" || n == "GEMINI_API_KEY"));
        assert!(!format!("{env:?}").contains("t-1"));
    }

    #[test]
    fn a_container_never_gets_the_program_s_folder_of_this_machine() {
        let env = container_env(
            &given(&[
                ("CLAUDE_CONFIG_DIR", "/path/to/folder"),
                ("CLAUDE_CODE_OAUTH_TOKEN", "t-1"),
            ]),
            AgentProgram::ClaudeCode,
            &three(),
            &[("CLAUDE_CONFIG_DIR".into(), "/fixed/folder".into())],
        );
        assert!(env.names().iter().any(|n| n == "CLAUDE_CODE_OAUTH_TOKEN"));
        assert!(!env.names().iter().any(|n| n == "CLAUDE_CONFIG_DIR"));
        assert!(!env
            .values()
            .iter()
            .any(|(name, _)| name == "CLAUDE_CONFIG_DIR"));
        assert!(holds_sign_in(&env, AgentProgram::ClaudeCode, &three()));
    }

    #[test]
    fn an_engine_s_name_collides_and_a_sign_in_needs_a_variable() {
        assert!(
            is_engine_name("DOCKER_HOST")
                && is_engine_name("TMPDIR")
                && !is_engine_name("CLAUDE_CODE_OAUTH_TOKEN")
        );
        let env = container_env(
            &given(&[("DOCKER_HOST", "x"), ("LANG", "C")]),
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        assert_eq!(colliding_name(&env), Some("DOCKER_HOST"));
        assert!(!holds_sign_in(&env, AgentProgram::ClaudeCode, &three()));
        let token = container_env(
            &given(&[("CLAUDE_CODE_OAUTH_TOKEN", "t")]),
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        assert!(
            holds_sign_in(&token, AgentProgram::ClaudeCode, &three())
                && colliding_name(&token).is_none()
        );
        let folder = container_env(
            &given(&[("CLAUDE_CONFIG_DIR", "/path/to/folder")]),
            AgentProgram::ClaudeCode,
            &three(),
            &[],
        );
        assert!(!holds_sign_in(&folder, AgentProgram::ClaudeCode, &three()));
    }

    #[test]
    fn a_one_shot_container_gets_git_s_variables_by_name_and_the_credential_with_them() {
        use helmsmith_contracts::secret::agent_env::GitCredential;
        // No credential: git is told never to ask for one.
        let bare = git_env(None);
        assert_eq!(bare.names(), ["GIT_TERMINAL_PROMPT"]);
        assert_eq!(
            bare.values(),
            [(OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("0"))]
        );
        // With one: the token and its user follow, in this order.
        let credential = GitCredential {
            user: "octo-bot".into(),
            host: "github.com".into(),
            token: Secret::new("5ecret-push-token"),
        };
        let with = git_env(Some(&credential));
        assert_eq!(
            with.names(),
            [
                "GIT_TERMINAL_PROMPT",
                "HELMSMITH_GIT_TOKEN",
                "HELMSMITH_GIT_USER"
            ]
        );
        assert_eq!(
            with.values(),
            [
                (OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("0")),
                (
                    OsString::from("HELMSMITH_GIT_TOKEN"),
                    OsString::from("5ecret-push-token")
                ),
                (
                    OsString::from("HELMSMITH_GIT_USER"),
                    OsString::from("octo-bot")
                ),
            ]
        );
        // The names are not the engine's own, so nothing collides.
        assert_eq!(colliding_name(&with), None);
        assert!(!format!("{with:?}").contains("5ecret"));
    }

    #[test]
    fn a_sandbox_tool_gets_exactly_its_given_environment() {
        let mut cmd = Command::new("box");
        cmd.env("BEFORE", "5ecret-before");
        set_sandbox_env(
            &mut cmd,
            &[
                (OsString::from("PATH"), OsString::from("/usr/bin")),
                (OsString::from("ONLY"), OsString::from("1")),
            ],
        );
        let given = explicit(&cmd);
        assert_eq!(given.len(), 2, "{given:?}");
        assert_eq!(
            given.get(OsStr::new("PATH")),
            Some(&Some(OsStr::new("/usr/bin")))
        );
        assert_eq!(given.get(OsStr::new("ONLY")), Some(&Some(OsStr::new("1"))));
        assert!(
            !given.contains_key(OsStr::new("BEFORE")),
            "what was set before is dropped"
        );
    }

    #[test]
    fn box_is_given_the_allowlist_in_its_order_and_nothing_else() {
        let kept = box_process_env(&snapshot(&[
            ("USER", "someone"),
            ("SSH_AUTH_SOCK", "/path/to/agent.sock"),
            ("PATH", "/usr/bin"),
            ("AWS_SECRET_ACCESS_KEY", "5ecret-aws"),
            ("HOME", "/path/to/person"),
            ("PATH", "/usr/local/bin"),
        ]));
        assert_eq!(
            kept,
            snapshot(&[("PATH", "/usr/local/bin"), ("USER", "someone")])
        );
    }

    #[test]
    fn a_terminal_gets_no_helmsmith_variable_and_a_term() {
        let env = terminal_process_env(snapshot(&[
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/scratch/home"),
            ("HELMSMITH_SECRET_SHOP__KEY", "5ecret-new"),
            ("SMITHAGENTS_SECRET_SHOP__KEY", "5ecret-old"),
            (TOKEN_VAR, "5ecret-token"),
            (USER_VAR, "5ecret-user"),
            ("HELMSMITH_RUNTIME_HOME", "/scratch/runtime"),
            ("SMITHAGENTS_HOME", "/scratch/old"),
            ("TERM", "dumb"),
            ("COLORTERM", "no"),
        ]));
        let utf8 = if cfg!(target_os = "macos") {
            "en_US.UTF-8"
        } else {
            "C.UTF-8"
        };
        assert_eq!(
            env,
            snapshot(&[
                ("COLORTERM", "truecolor"),
                ("HOME", "/scratch/home"),
                ("LANG", utf8),
                ("PATH", "/usr/bin:/bin"),
                ("TERM", "xterm-256color"),
            ])
        );
    }

    #[test]
    fn a_terminal_keeps_the_daemon_s_own_locale() {
        let with_lang = terminal_process_env(snapshot(&[("LANG", "fr_FR.UTF-8")]));
        assert!(with_lang.contains(&("LANG".into(), "fr_FR.UTF-8".into())));
        let with_lc = terminal_process_env(snapshot(&[("LC_ALL", "C")]));
        assert!(with_lc.iter().all(|(name, _)| name != "LANG"));
        assert!(with_lc.contains(&("LC_ALL".into(), "C".into())));
    }

    /// The leader ends by its own trap, looked at before it is reaped, and
    /// what it started is hung up with it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_hang_up_reaches_every_process_of_the_group() {
        use std::os::unix::process::CommandExt as _;
        use std::process::Stdio;

        use tokio::io::{AsyncBufReadExt as _, BufReader};

        let dir = tempfile::tempdir().unwrap();
        // Started before the trap is set: until a child of a shell that traps a signal becomes
        // its program, it has the trap's handler and a signal then is lost.
        let script = helmsmith_test_support::shell_script(
            &dir.path().join("group"),
            "sleep 30 &\ntrap 'exit 7' HUP\nprintf '%s\\n' \"$!\"\nwait",
        );
        let mut cmd = std::process::Command::new(script);
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = Command::from(cmd).spawn().unwrap();
        let leader = child.id().unwrap();
        let mut group = GroupKiller::of(Some(leader));
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        // The line comes after the trap is set.
        let started: u32 = lines.next_line().await.unwrap().unwrap().parse().unwrap();
        assert!(!leader_has_ended(leader));

        group.hang_up();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !leader_has_ended(leader) {
            assert!(tokio::time::Instant::now() < deadline, "still running");
            tokio::time::sleep(STOP_POLL).await;
        }
        let status = child.wait().await.unwrap();
        group.disarm();
        assert_eq!(status.code(), Some(7), "its own trap ended it");
        helmsmith_test_support::wait_until_ended(started, Duration::from_secs(5)).unwrap();
        assert!(leader_has_ended(leader), "a reaped one counts as ended");
    }
}
