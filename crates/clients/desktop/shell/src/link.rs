//! The app's connection to the daemon: find or start it, take a snapshot,
//! forward its events, reconnect, and run commands.
//!
//! GPUI owns the main thread, so the link runs its own tokio runtime on a
//! dedicated OS thread and talks to the UI through a channel of [`Action`]s.
//! The app is only a client: dropping the link stops its thread but never the
//! daemon, and a healthy daemon is never restarted. The one exception is a
//! daemon installed before the rename (`smithagentsd`) still running on the
//! home: finding it, `ensure_daemon_with` stops it and starts this build's.
//!
//! A daemon on another machine ([`DaemonPlace::Remote`]) is reached through
//! a [`Connector`]: its relay, on this computer's loopback, carries every
//! connection to the daemon over pinned HTTPS or an SSH port-forward, so
//! the snapshot, the events, the commands and the chat tabs all reach it as
//! they reach a local daemon. A failure that needs the owner stops the link
//! ([`LinkFailure::Stopped`]); the others are tried again.

use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use futures::future::BoxFuture;
use futures::{Stream, StreamExt};
use helmsmith_client::{
    ensure_daemon_restarting, Client, ClientError, DaemonStop, EnsureError, EventStreamError,
    LoginItem, NoLoginItem, RestartOlder, RestartParts, SignalStop, SpawnOptions,
};
use helmsmith_protocol::daemon::{read_lockfile, DaemonToken, DaemonVersion};
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::intent::IntentFilter;
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_runtime_ssh::{Connector, PathInUse, Remote, RemoteError, SshFailure};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, Notify};
use tokio::time::{Instant, MissedTickBehavior};

use crate::model::{Action, Connection};
use crate::shell_state::Given;
use crate::workspace_vm::remote_failure_text;

pub use crate::desktop_model::link_types::logged_client_error;
pub use crate::desktop_model::link_types::{LinkError, LinkErrorKind, LinkFailure, SideOutcome};
use crate::desktop_model::words::{NEWER_DAEMON_BANNER, STILL_MISMATCHED_BANNER};

/// Actions buffered between the link and the UI.
const CHANNEL_CAPACITY: usize = 256;

/// How long a read of the limits status while connected may take before it
/// counts as failed. The events wait while it runs, and the daemon closes a
/// subscriber that falls too far behind, so a read that hangs must not hold
/// them long; the reads after a plugin event and after a secrets event have
/// this limit too. The reads at connect the connect does not need (the
/// limits status, the plugins, the tools, the secrets overview) run at once,
/// each with this limit too.
pub const LIMITS_READ_TIMEOUT: Duration = Duration::from_secs(3);

/// How long after a connect the limits status is first read again: a daemon
/// that has just started has no CPU figure in its first sample, and has one
/// in the next, 5 seconds later.
const LIMITS_FIRST_READ: Duration = Duration::from_secs(5);

/// How often the limits status is read again after that, while connected.
const LIMITS_READ_EVERY: Duration = Duration::from_secs(15);

/// Reads an overview after a change and sends it as `loaded` makes it, and
/// marks the overview known (`known`) so the limits ticks stop rereading it.
/// A read that fails or does not answer in time is logged once at debug, by
/// its kind, and sends nothing: the change's own answer stands, and the next
/// event, or the view coming into view, brings the overview.
pub async fn send_read<T>(
    tx: &mpsc::Sender<Action>,
    limit: Duration,
    what: &str,
    read: impl Future<Output = Result<T, ClientError>>,
    loaded: fn(T) -> Action,
    known: &AtomicBool,
) {
    match tokio::time::timeout(limit, read).await {
        Ok(Ok(overview)) => {
            known.store(true, Ordering::Release);
            let _ = tx.send(loaded(overview)).await;
        }
        Ok(Err(e)) => tracing::debug!(
            "cannot read the {what} after a change: {}",
            logged_client_error(&e)
        ),
        Err(_) => tracing::debug!("the {what} did not come in {limit:?} after a change"),
    }
}

/// How long the events stream may bring no frame at all before its
/// connection counts as dropped: the daemon pings each events socket every
/// 20 s (and closes one silent for 45 s itself).
const EVENTS_SILENCE: Duration = Duration::from_secs(45);

/// How long a daemon on another machine may answer that it is still
/// starting before the link stops with "The daemon did not start": each of
/// those answers comes from a start that waited 10 s for its lockfile.
const STILL_STARTING: Duration = Duration::from_secs(60);

/// The longest reconnect delay of a link to a daemon on another machine: a
/// reconnect over a port-forward costs an SSH call.
const REMOTE_BACKOFF_MAX: Duration = Duration::from_secs(30);
/// The delays after a refused key or an unknown host key on the way to a
/// daemon on another machine: see [`LinkConfig::refused_backoff_min`].
const REFUSED_BACKOFF_MIN: Duration = Duration::from_secs(30);
const REFUSED_BACKOFF_MAX: Duration = Duration::from_secs(600);
/// How long a session of a link to a daemon on another machine stays
/// connected before it resets the backoff: see [`LinkConfig::steady`].
const REMOTE_STEADY: Duration = Duration::from_secs(30);

/// Why a read at connect gave nothing: the limits status, the plugins or
/// the tools.
#[derive(Debug, thiserror::Error)]
pub enum ReadFailed {
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("no answer in {0:?}")]
    TimedOut(Duration),
}

impl ReadFailed {
    /// The failure as the app's log gives it: [`logged_client_error`]'s
    /// line, or "no answer in" the time limit. Never the daemon's message.
    pub fn logged(&self) -> String {
        match self {
            ReadFailed::Client(error) => logged_client_error(error),
            ReadFailed::TimedOut(limit) => format!("no answer in {limit:?}"),
        }
    }
}

/// `read`'s answer, or [`ReadFailed::TimedOut`] once `limit` has passed.
///
/// # Errors
/// [`ReadFailed::Client`] when `read` failed, [`ReadFailed::TimedOut`] when
/// it did not answer within `limit`.
pub async fn within<T>(
    limit: Duration,
    read: impl Future<Output = Result<T, ClientError>>,
) -> Result<T, ReadFailed> {
    match tokio::time::timeout(limit, read).await {
        Ok(answer) => Ok(answer?),
        Err(_) => Err(ReadFailed::TimedOut(limit)),
    }
}

/// What a read after `plugin_updated` events came to: the actions to send, in
/// order, and the plugins whose status did not come (no answer within the
/// limit, or a transport failure; never the daemon's refusal), to be read by
/// the next one.
#[derive(Debug, Default)]
pub struct Reread {
    pub(super) actions: Vec<Action>,
    pub(super) unread: Vec<String>,
}

impl Reread {
    /// A read that came to `actions`, with the plugins named in `unread`
    /// still to read.
    pub fn new(actions: Vec<Action>, unread: Vec<String>) -> Self {
        Self { actions, unread }
    }

    /// The actions to send, in order.
    pub fn actions(&self) -> &[Action] {
        &self.actions
    }

    /// The plugins whose status did not come.
    pub fn unread(&self) -> &[String] {
        &self.unread
    }
}

/// Where the daemon is, and how the link connects to it.
#[derive(Clone)]
pub struct LinkConfig {
    /// Where the daemon runs: on this computer, or on another machine.
    pub daemon: DaemonPlace,
    /// The daemon version this app expects.
    pub version: String,
    /// First reconnect delay; doubles per failed attempt, and per session
    /// shorter than `steady`.
    pub backoff_min: Duration,
    /// Longest reconnect delay.
    pub backoff_max: Duration,
    /// For a daemon on another machine, after a key that was refused or a
    /// host key that is not known ([`RemoteError::permission_failure`],
    /// [`RemoteError::host_key_failure`]): the first delay, which doubles
    /// up to `refused_backoff_max`. 30 s to 10 minutes: such a failure
    /// needs the owner, and asking again often can make that machine ban
    /// this computer. Every other failure keeps `backoff_min` to
    /// `backoff_max`.
    pub refused_backoff_min: Duration,
    pub refused_backoff_max: Duration,
    /// A session connected for less than this does not reset the backoff: the next wait goes
    /// on doubling, as after a failed connect. 30 s for a remote link (`LinkConfig::remote`);
    /// zero for a local one (`LinkConfig::new`), which always resets, as on `main`.
    pub steady: Duration,
    /// How long health, the lists and the subscription may take together
    /// before the daemon counts as unreachable.
    pub snapshot_timeout: Duration,
    /// How long after connecting the limits status is first read again.
    pub limits_first: Duration,
    /// How often the limits status is read again after that while
    /// connected: no event says that the machine's numbers moved, so this is
    /// how old they may be.
    pub limits_interval: Duration,
    /// For a daemon on another machine: how long the events stream may
    /// bring no frame of any kind (an event, or the daemon's ping every
    /// 20 s) before its connection counts as dropped and the link connects
    /// again. A local link's stream has no such limit, as on `main` (a
    /// daemon built before the pings sends none).
    pub events_silence: Duration,
    /// How long a daemon on another machine may answer that it is still
    /// starting before the link stops with "The daemon did not start". Each
    /// of those answers comes after the start waited 10 s; meanwhile the
    /// link asks again after its backoff and shows only its headline.
    pub still_starting: Duration,
    /// What the link reads besides what its connect needs: the features'
    /// reads ([`ConnectReads`]); none until [`with_reads`](Self::with_reads).
    reads: ConnectReads,
    /// What the link's first attempt may do about an older local daemon
    /// (`IfIdle` by default). The link keeps its own copy as it goes: this
    /// field never changes.
    pub restart: RestartOlder,
    /// How a local daemon is stopped for a restart (`SignalStop` by default).
    pub stop: Arc<dyn DaemonStop>,
    /// The login item that starts the next daemon, when it is on
    /// (`NoLoginItem` by default).
    pub login_item: Arc<dyn LoginItem>,
}

impl fmt::Debug for LinkConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkConfig")
            .field("daemon", &self.daemon)
            .field("version", &self.version)
            .field("backoff_min", &self.backoff_min)
            .field("backoff_max", &self.backoff_max)
            .field("refused_backoff_min", &self.refused_backoff_min)
            .field("refused_backoff_max", &self.refused_backoff_max)
            .field("steady", &self.steady)
            .field("snapshot_timeout", &self.snapshot_timeout)
            .field("limits_first", &self.limits_first)
            .field("limits_interval", &self.limits_interval)
            .field("events_silence", &self.events_silence)
            .field("still_starting", &self.still_starting)
            .field("reads", &self.reads)
            .field("restart", &self.restart)
            .finish_non_exhaustive()
    }
}

/// A feature's overview the link keeps known ([`Known`]): its read at each
/// connect and its reread while connected.
#[derive(Clone, Copy)]
pub struct OverviewReads {
    at_connect: fn(Duration, Client) -> BoxFuture<'static, Action>,
    reread: fn(Client) -> BoxFuture<'static, Option<Action>>,
}

impl OverviewReads {
    /// The read at connect, `at_connect` (given up on after the limit it
    /// is given; its action says the overview, or that it is unknown), and
    /// the reread while connected, `reread` (its action, if one is to be
    /// sent).
    pub fn new(
        at_connect: fn(Duration, Client) -> BoxFuture<'static, Action>,
        reread: fn(Client) -> BoxFuture<'static, Option<Action>>,
    ) -> Self {
        Self { at_connect, reread }
    }
}

/// The plugins' reads: at each connect, with the limits status, the
/// plugins and their tools as one action; which actions list the plugins;
/// and their reread while connected.
#[derive(Clone, Copy)]
pub struct PluginsReads {
    at_connect: AtConnectWithLimits,
    lists: fn(&Action) -> bool,
    reread: fn(Client, bool, Vec<String>) -> BoxFuture<'static, Reread>,
}

impl PluginsReads {
    /// The reads at connect, `at_connect`: the limits status and the
    /// plugins' action, all at once, each given up on after the limit it is
    /// given; whether an action lists the plugins, `lists` (they are known
    /// from then on); and the reread while connected, `reread` (of every
    /// plugin while they are not known, else of the plugins named).
    pub fn new(
        at_connect: AtConnectWithLimits,
        lists: fn(&Action) -> bool,
        reread: fn(Client, bool, Vec<String>) -> BoxFuture<'static, Reread>,
    ) -> Self {
        Self {
            at_connect,
            lists,
            reread,
        }
    }
}

/// The plugins' reads at connect, which read the limits status with them:
/// the status (or why it was not read) and the plugins' action.
pub type AtConnectWithLimits =
    fn(Duration, Client) -> BoxFuture<'static, (Result<LimitsStatus, ReadFailed>, Action)>;

/// What a link reads of its daemon besides what its connect needs, each
/// slot filled by the feature whose reads they are: at each connect all at
/// once, each given up on after [`LIMITS_READ_TIMEOUT`], and again while
/// connected. An empty slot reads nothing and sends nothing.
#[derive(Clone, Copy, Default)]
pub struct ConnectReads {
    plugins: Option<PluginsReads>,
    secrets: Option<OverviewReads>,
    sign_ins: Option<OverviewReads>,
    programs: Option<OverviewReads>,
    skill_packs: Option<OverviewReads>,
    queue_groups: Option<OverviewReads>,
}

impl ConnectReads {
    /// These reads, with the plugins' `reads`.
    #[must_use]
    pub fn with_plugins(mut self, reads: PluginsReads) -> Self {
        self.plugins = Some(reads);
        self
    }

    /// These reads, with `reads` for `overview`.
    #[must_use]
    pub fn with_overview(mut self, overview: Known, reads: OverviewReads) -> Self {
        let slot = match overview {
            Known::Secrets => &mut self.secrets,
            Known::SignIns => &mut self.sign_ins,
            Known::Programs => &mut self.programs,
            Known::SkillPacks => &mut self.skill_packs,
            Known::QueueGroups => &mut self.queue_groups,
        };
        *slot = Some(reads);
        self
    }

    /// Whether no slot is filled.
    pub fn is_empty(&self) -> bool {
        self.plugins.is_none()
            && self.secrets.is_none()
            && self.sign_ins.is_none()
            && self.programs.is_none()
            && self.skill_packs.is_none()
            && self.queue_groups.is_none()
    }
}

/// The slots filled, by name.
impl fmt::Debug for ConnectReads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let filled = [
            ("plugins", self.plugins.is_some()),
            ("secrets", self.secrets.is_some()),
            ("sign-ins", self.sign_ins.is_some()),
            ("programs", self.programs.is_some()),
            ("skill packs", self.skill_packs.is_some()),
            ("queue groups", self.queue_groups.is_some()),
        ];
        f.debug_list()
            .entries(filled.iter().filter(|(_, is)| *is).map(|(name, _)| name))
            .finish()
    }
}

/// Where the daemon runs: on the runtime the link goes to, this computer or
/// another machine.
#[derive(Clone)]
pub enum DaemonPlace {
    /// On this computer: the daemon of `home`, started from `daemon_bin`
    /// with `spawn`'s extra arguments and environment when none runs there.
    Local {
        home: PathBuf,
        daemon_bin: PathBuf,
        spawn: SpawnOptions,
    },
    /// On another machine, reached through `remote`. `runtime` is the
    /// runtime's name in a sentence as the link starts with it
    /// ([`runtime_in_sentence`](crate::workspace_vm::runtime_in_sentence)),
    /// for the sentences: a name changed later never reaches them.
    Remote {
        remote: Arc<dyn Remote>,
        runtime: String,
    },
}

/// A remote prints as its destination: its configuration also names the
/// `ssh` program and the home there, which no log needs.
impl fmt::Debug for DaemonPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DaemonPlace::Local {
                home,
                daemon_bin,
                spawn,
            } => f
                .debug_struct("Local")
                .field("home", home)
                .field("daemon_bin", daemon_bin)
                .field("spawn", spawn)
                .finish(),
            DaemonPlace::Remote { remote, runtime } => f
                .debug_struct("Remote")
                .field("destination", &remote.config().destination.as_str())
                .field("runtime", runtime)
                .finish(),
        }
    }
}

impl LinkConfig {
    /// A daemon on this computer. Defaults: backoff from 0.5 s to 10 s,
    /// reset by every session that connected, the limits status read again
    /// 5 s after connecting and then every 15 s, no extra daemon arguments.
    pub fn new(home: PathBuf, daemon_bin: PathBuf, version: String) -> Self {
        let daemon = DaemonPlace::Local {
            home,
            daemon_bin,
            spawn: SpawnOptions::default(),
        };
        Self::with_defaults(daemon, version)
    }

    /// A daemon on another machine, reached through `remote`; `runtime` is
    /// the runtime's name in a sentence at the link's start, for the
    /// sentences ([`DaemonPlace::Remote`]). The defaults of
    /// [`LinkConfig::new`], but the backoff goes from 0.5 s to 30 s: a
    /// reconnect costs one SSH call (the check) on a port-forward, and none
    /// over pinned HTTPS while the same daemon answers. Only a session that
    /// stayed connected for 30 s resets it: a daemon that drops each stream
    /// soon after the connect is asked again more slowly each time. An
    /// events stream silent for 45 s counts as dropped, and a daemon still
    /// starting is asked again for up to 60 s.
    pub fn remote(remote: Arc<dyn Remote>, runtime: String, version: String) -> Self {
        let daemon = DaemonPlace::Remote { remote, runtime };
        Self {
            backoff_max: REMOTE_BACKOFF_MAX,
            steady: REMOTE_STEADY,
            ..Self::with_defaults(daemon, version)
        }
    }

    fn with_defaults(daemon: DaemonPlace, version: String) -> Self {
        Self {
            daemon,
            version,
            backoff_min: Duration::from_millis(500),
            backoff_max: Duration::from_secs(10),
            refused_backoff_min: REFUSED_BACKOFF_MIN,
            refused_backoff_max: REFUSED_BACKOFF_MAX,
            steady: Duration::ZERO,
            snapshot_timeout: Duration::from_secs(10),
            limits_first: LIMITS_FIRST_READ,
            limits_interval: LIMITS_READ_EVERY,
            events_silence: EVENTS_SILENCE,
            still_starting: STILL_STARTING,
            reads: ConnectReads::default(),
            restart: RestartOlder::IfIdle,
            stop: Arc::new(SignalStop),
            login_item: Arc::new(NoLoginItem),
        }
    }

    /// This config, its link reading `reads` besides what its connect
    /// needs.
    #[must_use]
    pub fn with_reads(mut self, reads: ConnectReads) -> Self {
        self.reads = reads;
        self
    }

    /// Whether the link reads nothing besides what its connect needs.
    pub fn reads_nothing_more(&self) -> bool {
        self.reads.is_empty()
    }

    /// The home of a daemon on this computer.
    pub fn home(&self) -> Option<&Path> {
        match &self.daemon {
            DaemonPlace::Local { home, .. } => Some(home),
            DaemonPlace::Remote { .. } => None,
        }
    }

    /// The extra arguments and environment of a daemon on this computer
    /// that the link starts.
    pub fn spawn_mut(&mut self) -> Option<&mut SpawnOptions> {
        match &mut self.daemon {
            DaemonPlace::Local { spawn, .. } => Some(spawn),
            DaemonPlace::Remote { .. } => None,
        }
    }
}

/// How long one runtime's side push may take.
pub const SIDE_PUSH_WITHIN: Duration = Duration::from_secs(30);

/// Sends `packs` to the daemon at `place` (`PUT /v1/skill-packs` and nothing
/// else) without ever starting or stopping a daemon: on this computer, only
/// a daemon of version `version` already running on its home; on another
/// machine, one connect told not to start a missing daemon, then the relay
/// and its forward are shut. Bounded by [`SIDE_PUSH_WITHIN`]. Nothing is
/// asked of the person.
pub async fn push_without_starting(
    place: DaemonPlace,
    version: String,
    packs: Vec<helmsmith_protocol::skill_packs::SkillPackChoice>,
) -> SideOutcome {
    tokio::time::timeout(SIDE_PUSH_WITHIN, side_push(place, version, packs))
        .await
        .unwrap_or(SideOutcome::NotReached)
}

async fn side_push(
    place: DaemonPlace,
    version: String,
    packs: Vec<helmsmith_protocol::skill_packs::SkillPackChoice>,
) -> SideOutcome {
    match place {
        DaemonPlace::Local { home, .. } => {
            match helmsmith_client::running_daemon(&home, &version).await {
                Ok(Some(client)) => side_put(&client, &packs).await,
                Ok(None) => SideOutcome::NotRunning,
                Err(
                    helmsmith_client::EnsureError::VersionMismatch { .. }
                    | helmsmith_client::EnsureError::ProtocolMismatch { .. },
                ) => SideOutcome::Older,
                Err(_) => SideOutcome::NotReached,
            }
        }
        DaemonPlace::Remote { remote, .. } => {
            let expected = DaemonVersion {
                version,
                protocol: helmsmith_protocol::PROTOCOL,
                schema_hash: Some(helmsmith_protocol::WIRE_SCHEMA_HASH.to_owned()),
            };
            let limits = helmsmith_runtime_ssh::ConnectLimits {
                start_missing: false,
                ..helmsmith_runtime_ssh::ConnectLimits::default()
            };
            let Ok(mut connector) = Connector::start_with(remote, expected, limits).await else {
                return SideOutcome::NotReached;
            };
            let outcome = match connector.connect().await {
                Ok(connected) => side_put(&connected.client, &packs).await,
                Err(RemoteError::NotRunning) => SideOutcome::NotRunning,
                Err(RemoteError::Older { .. } | RemoteError::Newer { .. }) => SideOutcome::Older,
                Err(_) => SideOutcome::NotReached,
            };
            connector.shutdown(Duration::from_secs(1)).await;
            outcome
        }
    }
}

async fn side_put(
    client: &Client,
    packs: &[helmsmith_protocol::skill_packs::SkillPackChoice],
) -> SideOutcome {
    match client.put_skill_packs(packs).await {
        Ok(_) => SideOutcome::Sent,
        Err(ClientError::Api { status: 404, .. }) => SideOutcome::Older,
        Err(ClientError::Api {
            status: 422,
            message,
            ..
        }) => SideOutcome::Refused(message.chars().take(200).collect()),
        Err(_) => SideOutcome::NotReached,
    }
}

/// A failure on the way to another machine as the app's log gives it: one
/// fixed text per variant, never a field (ssh's last line can name a user and
/// a host, an entry's name or a version a machine's own words): its `Display`
/// where that holds no field ("the daemon there cannot be used", …), "ssh
/// failed", "the SSH port-forward failed", "the answer could not be read",
/// "the daemon there is older", "the daemon there is newer".
///
/// Every variant is named, with no catch-all: a variant added later does not
/// compile here until its text is decided.
pub fn logged_remote_error(error: &RemoteError) -> &'static str {
    match error {
        RemoteError::SshMissing => "the ssh program could not be started",
        RemoteError::SshFailed { .. } => "ssh failed",
        RemoteError::SshTimedOut => "ssh did not answer in time",
        RemoteError::NoCheck => "the check could not run on that machine",
        RemoteError::NotInstalled => "the daemon is not installed there",
        RemoteError::Unusable => "the daemon there cannot be used",
        RemoteError::NotRunning => "the daemon there is not running",
        RemoteError::Older { .. } => "the daemon there is older",
        RemoteError::Newer { .. } => "the daemon there is newer",
        RemoteError::DidNotStart { .. } => "the daemon did not start",
        RemoteError::PortInUse { .. } => "the daemon's port is already in use there",
        RemoteError::NotAnswering { .. } => "the daemon is not answering",
        RemoteError::ForwardFailed { .. } => "the SSH port-forward failed",
        RemoteError::BadAnswer(_) => "the answer could not be read",
        RemoteError::CopyFailed { .. } => "the daemon could not be copied there",
        RemoteError::WrongBundle { .. } => "the daemon copied there is not the one this app needs",
        RemoteError::DidNotStop => "the daemon there did not stop",
        RemoteError::NoTar => "tar is not installed there",
        RemoteError::NoBundle { .. } => {
            "there is no daemon on this computer for that kind of machine"
        }
        RemoteError::BadBundle { .. } => "the daemon's bundle on this computer cannot be copied",
        RemoteError::NotWritable => "the daemon's folder there cannot be written",
        RemoteError::NoRoom { .. } => "not enough free space there",
        RemoteError::ForeignBin => {
            "the daemon's folder there has a bin folder that is not Helmsmith's own"
        }
        // Neither the names nor the count: an entry's name is a person's file name.
        RemoteError::StrayInBin { .. } => {
            "the daemon's bin folder there holds entries that are not Helmsmith's own"
        }
        RemoteError::CannotTellMounts => {
            "what is mounted in the daemon's folder there cannot be told"
        }
        RemoteError::RunsWithoutProgram => {
            "a daemon runs there whose program is missing or cannot be used"
        }
        RemoteError::DidNotAnswer => "the daemon there did not answer",
        RemoteError::NoLocalRelay => "the relay on this computer could not be opened",
        RemoteError::RunsThere => "a daemon runs there",
        RemoteError::OperationInProgress => {
            "another remote daemon operation is already in progress"
        }
    }
}

/// Next reconnect delay: doubled, never above `max`.
fn next_delay(current: Duration, max: Duration) -> Duration {
    current.saturating_mul(2).min(max)
}

/// The backoff bounds made sane: at least 1 ms, `min <= max`.
fn clamp_backoff(min: Duration, max: Duration) -> (Duration, Duration) {
    let max = max.max(Duration::from_millis(1));
    (min.clamp(Duration::from_millis(1), max), max)
}

/// The port and token of the connected daemon: for a daemon on another
/// machine, the relay's port on this computer.
#[derive(Clone, Debug)]
struct Endpoint {
    port: u16,
    token: DaemonToken,
}

/// What commands use while connected.
struct Live {
    client: Client,
    endpoint: Endpoint,
    /// A remote link's: told when a command finds its connection lost, and
    /// the link then connects again, as when its events stream ends. A
    /// local link reports such a failure as the command's alone.
    lost: Option<Arc<Notify>>,
    /// Whether the secrets overview, the sign-ins overview and the programs
    /// status are known (read at connect, by a reread, or by a command's
    /// read), whoever asked: the limits ticks reread one only while it is
    /// not. They belong to this connection: a command that started on an
    /// earlier one marks only that one's flags.
    secrets_known: Arc<AtomicBool>,
    sign_ins_known: Arc<AtomicBool>,
    programs_known: Arc<AtomicBool>,
    skill_packs_known: Arc<AtomicBool>,
    queue_groups_known: Arc<AtomicBool>,
}

impl Live {
    /// The secrets overview's reread, ticking on this connection's own flag.
    fn secrets_read<F>(&self, reread: F) -> OverviewRead<F> {
        OverviewRead::shared(reread, Arc::clone(&self.secrets_known))
    }

    /// The sign-ins overview's reread, ticking on this connection's own flag.
    fn sign_ins_read<F>(&self, reread: F) -> OverviewRead<F> {
        OverviewRead::shared(reread, Arc::clone(&self.sign_ins_known))
    }

    /// The programs status's reread, ticking on this connection's own flag.
    fn programs_read<F>(&self, reread: F) -> OverviewRead<F> {
        OverviewRead::shared(reread, Arc::clone(&self.programs_known))
    }

    /// The skill packs' reread, ticking on this connection's own flag.
    fn skill_packs_read<F>(&self, reread: F) -> OverviewRead<F> {
        OverviewRead::shared(reread, Arc::clone(&self.skill_packs_known))
    }

    /// The queue groups' reread, ticking on this connection's own flag.
    fn queue_groups_read<F>(&self, reread: F) -> OverviewRead<F> {
        OverviewRead::shared(reread, Arc::clone(&self.queue_groups_known))
    }
}

#[derive(Default)]
struct Shared {
    /// Set while connected (snapshot taken, events subscribed).
    connected: Mutex<Option<Live>>,
    last_error: Mutex<Option<LinkFailure>>,
    /// A press of Restart or Retry in the banner: one more stop, the
    /// person's own. Only a link waiting for it is woken; a press is never
    /// kept for later.
    restart_pressed: Notify,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Handle to the link thread. Dropping it stops and joins the thread; the
/// daemon keeps running.
pub struct DaemonLink {
    shared: Arc<Shared>,
    cmd: Runner,
    /// Whether it reads nothing besides what its connect needs.
    reads_nothing_more: bool,
    stop: Arc<Notify>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl DaemonLink {
    /// Starts the link thread. The receiver yields what the UI must apply:
    /// `Snapshot`, `IntentsLoaded`, `AgentDefaultsLoaded`, `FeedbackSettingsLoaded`,
    /// `LimitsLoaded` (`LimitsUnknown` when the limits status cannot be read),
    /// `PluginsLoaded` (`PluginsUnknown` when the plugins or their tools
    /// cannot be read), `SecretsLoaded` (`SecretsUnknown` when the secrets
    /// overview cannot be read), `SignInsLoaded` (`SignInsUnknown` when the
    /// sign-ins overview cannot be read), `ProgramsLoaded` (`ProgramsUnknown`
    /// when the programs status cannot be read), `DaemonHostLoaded`, `DataPathChanged`
    /// (`None` for a daemon on this computer), `ConnectionChanged(Connected)`,
    /// then daemon events, each `plugin_updated` followed by `ToolsLoaded`
    /// (`PluginsLoaded` while the plugins are not known), each
    /// `secrets_updated` by `SecretsLoaded`, each `sign_ins_updated` by
    /// `SignInsLoaded`, each `programs_updated` by `ProgramsLoaded` and each
    /// `skill_packs_updated` by `SkillPacksLoaded` (or `SkillPacksOlder`) and
    /// each `queue_groups_updated` by `QueueGroupsLoaded` (or `QueueGroupsOlder`),
    /// when that read succeeds, with
    /// `LimitsLoaded` again [`LinkConfig::limits_first`] after
    /// connecting and then every [`LinkConfig::limits_interval`] (each
    /// followed by a read of the overview while the connect's read has not
    /// been answered by one since); after a
    /// loss `ConnectionChanged(Reconnecting)` and the same loads again. After
    /// a failure it does not retry ([`LinkFailure::Stopped`]) the link sends
    /// `ConnectionChanged(Reconnecting)` and waits until it is dropped.
    ///
    /// Nothing here waits for the network: the connector of a daemon on
    /// another machine is made on the link's thread. Dropping the link stops
    /// that thread at once, and nothing on its way out waits for the network
    /// or for a process: the relay closes, a port-forward's `ssh` and an
    /// `ssh` call under way are killed with their process groups, and the
    /// forward's folder is removed.
    /// # Errors
    /// Returns an error if the link's Tokio runtime or OS thread cannot be created.
    pub fn start(config: LinkConfig) -> io::Result<(DaemonLink, mpsc::Receiver<Action>)> {
        let (tx, rx) = mpsc::channel(CHANNEL_CAPACITY);
        let reads_nothing_more = config.reads_nothing_more();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let handle = runtime.handle().clone();
        let shared = Arc::new(Shared::default());
        let stop = Arc::new(Notify::new());
        let thread = {
            let (shared, stop, tx) = (shared.clone(), stop.clone(), tx.clone());
            std::thread::Builder::new()
                .name("helmsmith-link".into())
                .spawn(move || {
                    runtime.block_on(async {
                        tokio::select! {
                            () = stop.notified() => {}
                            // Nobody listens any more: stop retrying.
                            () = tx.closed() => {}
                            () = run(config, shared, tx.clone()) => {}
                        }
                    });
                    // Shutting the runtime down cancels command tasks still
                    // running. It does not wait for a blocking task (a host
                    // name being looked up for a remote daemon's HTTPS), so
                    // whoever joins this thread never waits on the network.
                    runtime.shutdown_background();
                })?
        };
        let link = DaemonLink {
            cmd: Runner {
                shared: shared.clone(),
                handle,
                tx,
            },
            shared,
            reads_nothing_more,
            stop,
            thread: Mutex::new(Some(thread)),
        };
        Ok((link, rx))
    }

    /// Whether the link reads nothing besides what its connect needs: its
    /// config was given no reads ([`LinkConfig::with_reads`]).
    pub fn reads_nothing_more(&self) -> bool {
        self.reads_nothing_more
    }

    /// Stops the link thread and returns its join handle so a caller can
    /// join it off the UI thread.
    pub(crate) fn begin_shutdown(&self) -> Option<JoinHandle<()>> {
        // `notify_one` stores a permit, so this works even before the loop polls.
        self.stop.notify_one();
        lock(&self.thread).take()
    }

    /// Signals the link thread to stop and joins it off the calling thread.
    pub fn detach_shutdown(self) -> impl Future<Output = ()> + Send + 'static {
        let thread = self.begin_shutdown();
        async move {
            let Some(thread) = thread else {
                return;
            };
            let (tx, rx) = futures::channel::oneshot::channel::<()>();
            if std::thread::Builder::new()
                .name("helmsmith-link-reap".into())
                .spawn(move || {
                    let _ = thread.join();
                    let _ = tx.send(());
                })
                .is_err()
            {
                return;
            }
            let _ = rx.await;
        }
    }

    /// Stops the link thread and waits for it. The daemon is left running.
    pub fn shutdown(self) {
        if let Some(thread) = self.begin_shutdown() {
            let _ = thread.join();
        }
    }

    /// The person pressed Restart (or Retry): a link waiting on a restart's
    /// question tries again, with one stop allowed, and the question is
    /// gone meanwhile. A press while the link waits for nothing (a second
    /// click while the first restart goes) does nothing.
    pub fn press_restart(&self) {
        let mut last = lock(&self.shared.last_error);
        if last.as_ref().is_some_and(waits_for_a_press) {
            *last = None;
            drop(last);
            self.shared.restart_pressed.notify_waiters();
        }
    }

    /// The latest connect error, cleared once connected again.
    pub fn last_failure(&self) -> Option<LinkFailure> {
        lock(&self.shared.last_error).clone()
    }

    /// The text of [`DaemonLink::last_failure`].
    pub fn last_error(&self) -> Option<String> {
        lock(&self.shared.last_error)
            .as_ref()
            .map(LinkFailure::message)
    }

    /// The kind of [`DaemonLink::last_failure`].
    pub fn last_error_kind(&self) -> Option<LinkErrorKind> {
        lock(&self.shared.last_error)
            .as_ref()
            .map(LinkFailure::kind)
    }

    /// Whether the link thread has ended (shut down, or nobody listens).
    pub fn is_finished(&self) -> bool {
        lock(&self.thread).as_ref().is_none_or(|t| t.is_finished())
    }

    /// What a feature's commands run through to reach the daemon.
    pub fn runner(&self) -> Runner {
        self.cmd.clone()
    }

    /// Port and token of the connected daemon, for the web tabs: for a
    /// daemon on another machine, the relay's port on this computer.
    pub fn connection_info(&self) -> Option<(u16, DaemonToken)> {
        lock(&self.shared.connected)
            .as_ref()
            .map(|live| (live.endpoint.port, live.endpoint.token.clone()))
    }
}

/// What gives a feature's commands to the views that send them: the
/// connection, and the test facade. A feature's own accessor (each
/// `<Feature>CommandsOf`) answers the commands the shell was given for it,
/// else the link's.
pub trait CommandSource {
    /// What the shell was given, the command overrides among it.
    fn given(&self) -> &Given;
    /// What the shell was given, to change: tests adopt and drop commands.
    fn given_mut(&mut self) -> &mut Given;
    /// The daemon link, while there is one.
    fn daemon_link(&self) -> Option<&DaemonLink>;
}

/// What a command needs of the link, cloneable into `'static` futures: the
/// one way a feature's commands reach the daemon ([`DaemonLink::runner`]).
#[derive(Clone)]
pub struct Runner {
    shared: Arc<Shared>,
    handle: Handle,
    tx: mpsc::Sender<Action>,
}

/// An overview whose reread the limits ticks make only while it is not
/// known, and a command marks known when its read answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    Secrets,
    SignIns,
    Programs,
    SkillPacks,
    QueueGroups,
}

impl Runner {
    /// The flag a command sets when its read of `overview` answers: the
    /// current connection's (a throwaway one while not connected).
    pub fn known(&self, overview: Known) -> Arc<AtomicBool> {
        lock(&self.shared.connected)
            .as_ref()
            .map_or_else(Arc::default, |live| {
                Arc::clone(match overview {
                    Known::Secrets => &live.secrets_known,
                    Known::SignIns => &live.sign_ins_known,
                    Known::Programs => &live.programs_known,
                    Known::SkillPacks => &live.skill_packs_known,
                    Known::QueueGroups => &live.queue_groups_known,
                })
            })
    }

    /// Runs `f` on the link's runtime, so it works from any executor. On a
    /// remote link, a failure that says its connection was lost makes the
    /// link connect again: through a relay, the events socket can go on
    /// while new connections fail (a daemon's HTTPS listener that is full).
    ///
    /// # Errors
    /// [`LinkError::NotConnected`] while the link is not connected,
    /// [`LinkError::Stopped`] when the link stopped while `f` ran, and what
    /// `f` answers.
    pub async fn run<T, F, Fut>(self, f: F) -> Result<T, LinkError>
    where
        T: Send + 'static,
        F: FnOnce(Client, mpsc::Sender<Action>) -> Fut,
        Fut: Future<Output = Result<T, LinkError>> + Send + 'static,
    {
        let (client, lost) = lock(&self.shared.connected)
            .as_ref()
            .map(|live| (live.client.clone(), live.lost.clone()))
            .ok_or(LinkError::NotConnected)?;
        let command = f(client, self.tx);
        let task = self.handle.spawn(async move {
            let answer = command.await;
            if let Err(LinkError::Client(e)) = &answer {
                tell_if_lost(e, lost.as_deref());
            }
            answer
        });
        task.await.map_err(|_| LinkError::Stopped)?
    }

    /// Runs `command` as [`run`](Self::run) does, then sends the UI what
    /// `then` makes of its answer, from the link's runtime, so the UI has it
    /// even when the caller drops the future.
    ///
    /// # Errors
    /// What [`run`](Self::run) answers.
    pub async fn run_then<T, F, Fut>(
        self,
        command: F,
        then: fn(&T) -> Option<Action>,
    ) -> Result<T, LinkError>
    where
        T: Send + 'static,
        F: FnOnce(Client) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, ClientError>> + Send + 'static,
    {
        self.run(move |c, tx| async move {
            let answer = command(c).await?;
            if let Some(action) = then(&answer) {
                let _ = tx.send(action).await;
            }
            Ok(answer)
        })
        .await
    }

    /// Spawns what `f` makes, from the connection's client and the
    /// connection's "lost" signal (a remote link's; a local link has none),
    /// on the link's runtime: for a request whose answer is not one value,
    /// such as a reply that streams, which `f`'s task hands on itself.
    ///
    /// # Errors
    /// [`LinkError::NotConnected`] while the link is not connected; then
    /// `f` is not called.
    pub fn spawn_with<F, Fut>(self, f: F) -> Result<(), LinkError>
    where
        F: FnOnce(Client, Option<Arc<Notify>>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (client, lost) = lock(&self.shared.connected)
            .as_ref()
            .map(|live| (live.client.clone(), live.lost.clone()))
            .ok_or(LinkError::NotConnected)?;
        self.handle.spawn(f(client, lost));
        Ok(())
    }
}

/// Whether a request's failure says its connection was lost: it could not
/// be made, or it ended before the whole answer came. A time limit that
/// passed is not that.
fn connection_lost(error: &ClientError) -> bool {
    error.is_connection_lost()
}

/// Tells `lost` (a remote link's; a local link has none) when `error` says
/// its connection was lost.
pub fn tell_if_lost(error: &ClientError, lost: Option<&Notify>) {
    if let Some(lost) = lost.filter(|_| connection_lost(error)) {
        lost.notify_one();
    }
}

impl Drop for DaemonLink {
    fn drop(&mut self) {
        if let Some(thread) = self.begin_shutdown() {
            let _ = thread.join();
        }
    }
}

/// Why a session ended.
enum Exit {
    /// The UI dropped its receiver: nothing left to serve.
    ReceiverGone,
    /// The stream ended after being connected, or a remote link's request
    /// found its connection lost.
    StreamEnded,
    Failed(LinkFailure),
}

fn unreachable(e: impl std::fmt::Display) -> Exit {
    Exit::Failed(LinkFailure::Other {
        message: format!("could not reach the daemon: {e}"),
        kind: LinkErrorKind::Unreachable,
    })
}

async fn run(config: LinkConfig, shared: Arc<Shared>, tx: mpsc::Sender<Action>) {
    let (backoff_min, backoff_max) = clamp_backoff(config.backoff_min, config.backoff_max);
    let mut delay = backoff_min;
    let mut announced = false;
    // At most one restart of the local daemon by itself per link, and one
    // more per press of Restart (or Retry): see `reach_local`.
    let mut restart = config.restart;
    let mut source = match Source::open(&config).await {
        Ok(source) => source,
        Err(failure) => return stopped(failure, &shared, &tx, announced).await,
    };
    loop {
        let mut connected_at = None;
        let exit = session(
            &config,
            &mut source,
            &mut restart,
            &shared,
            &tx,
            &mut connected_at,
        )
        .await;
        // At once, before any wait: until the next connect has finished, the
        // relay carries nothing to a port-forward.
        source.pause();
        *lock(&shared.connected) = None;
        if let Some(at) = connected_at {
            announced = false;
            // A session that ended soon after its connect leaves the wait
            // doubling, as a failed connect does.
            if at.elapsed() >= config.steady {
                delay = backoff_min;
            }
        }
        match after_exit(exit, &mut source, &shared, &tx, &mut announced).await {
            AfterExit::Gone => return,
            AfterExit::Pressed => {
                restart = RestartOlder::Confirmed;
                delay = backoff_min;
                continue;
            }
            AfterExit::Wait => {}
        }
        if !announce(&tx, &mut announced).await {
            return;
        }
        tokio::time::sleep(delay).await;
        delay = next_delay(delay, backoff_max);
    }
}

/// What the link's loop does once a session has ended.
enum AfterExit {
    /// The UI is gone, or the link stopped: the loop ends.
    Gone,
    /// The person pressed Restart (or Retry): try again at once, with one
    /// stop allowed.
    Pressed,
    /// Wait the back-off, then try again.
    Wait,
}

/// A session's `exit`, handled: a failure recorded, a stop held, or a
/// press of Restart awaited.
async fn after_exit(
    exit: Exit,
    source: &mut Source,
    shared: &Shared,
    tx: &mpsc::Sender<Action>,
    announced: &mut bool,
) -> AfterExit {
    match exit {
        Exit::ReceiverGone => AfterExit::Gone,
        Exit::StreamEnded => {
            tracing::debug!("event stream ended; reconnecting");
            AfterExit::Wait
        }
        // The person decides: the link waits for a press of Restart (or
        // Retry), then tries again with one stop allowed. It never asks or
        // stops again by itself.
        Exit::Failed(failure) if waits_for_a_press(&failure) => {
            if wait_for_a_press(failure, shared, tx, announced).await {
                AfterExit::Pressed
            } else {
                AfterExit::Gone
            }
        }
        Exit::Failed(failure @ LinkFailure::Stopped { .. }) => {
            // What reaches the other machine goes now; the relay keeps its
            // port, where the chat pages still send the token, until the
            // link is dropped.
            source.disconnect();
            stopped(failure, shared, tx, *announced).await;
            AfterExit::Gone
        }
        Exit::Failed(failure) => {
            tracing::debug!(kind = ?failure.kind(), "daemon link failed");
            *lock(&shared.last_error) = Some(failure);
            AfterExit::Wait
        }
    }
}

/// Shows `failure`, which waits for the person, and waits for a press of
/// Restart (or Retry): true once pressed, false when the UI is gone.
async fn wait_for_a_press(
    failure: LinkFailure,
    shared: &Shared,
    tx: &mpsc::Sender<Action>,
    announced: &mut bool,
) -> bool {
    tracing::debug!(kind = ?failure.kind(), "daemon link waits for a restart");
    // Listening before the failure is shown: a press right after it is not
    // lost.
    let pressed = shared.restart_pressed.notified();
    tokio::pin!(pressed);
    pressed.as_mut().enable();
    *lock(&shared.last_error) = Some(failure);
    if !announce(tx, announced).await {
        return false;
    }
    tokio::select! {
        () = pressed => true,
        () = tx.closed() => false,
    }
}

/// Tells the UI the link is reconnecting, once until the next connect;
/// false when the UI is gone.
async fn announce(tx: &mpsc::Sender<Action>, announced: &mut bool) -> bool {
    if *announced {
        return true;
    }
    *announced = true;
    tx.send(Action::ConnectionChanged(Connection::Reconnecting))
        .await
        .is_ok()
}

/// Whether `failure` waits for the person: a restart's question, a mismatch
/// left after a restart, or a stop that failed.
fn waits_for_a_press(failure: &LinkFailure) -> bool {
    match failure {
        LinkFailure::RestartAsked { .. } => true,
        LinkFailure::Stopped { kind, .. } => {
            matches!(
                kind,
                LinkErrorKind::StillMismatched | LinkErrorKind::RestartFailed
            )
        }
        LinkFailure::VersionMismatch { .. } | LinkFailure::Other { .. } => false,
    }
}

/// A failure the link does not retry: it is recorded, the UI is told the
/// link is not connected (unless it was already), and the link waits until
/// it is dropped, holding what it holds then (a remote link's relay, with no
/// upstream). Opening the Workspace again makes a new link.
async fn stopped(
    failure: LinkFailure,
    shared: &Shared,
    tx: &mpsc::Sender<Action>,
    announced: bool,
) {
    tracing::debug!(kind = ?failure.kind(), "daemon link stopped");
    *lock(&shared.last_error) = Some(failure);
    if !announced
        && tx
            .send(Action::ConnectionChanged(Connection::Reconnecting))
            .await
            .is_err()
    {
        return;
    }
    std::future::pending::<()>().await;
}

/// What the link reaches its daemon through, for its whole life.
enum Source {
    /// A daemon on this computer, found through its lockfile or started.
    Local {
        home: PathBuf,
        daemon_bin: PathBuf,
        spawn: SpawnOptions,
    },
    /// A daemon on another machine, through a connector's relay.
    Remote(Box<RemoteSource>),
}

impl Source {
    /// For a daemon on another machine, its connector: a relay that cannot
    /// start stops the link.
    async fn open(config: &LinkConfig) -> Result<Source, LinkFailure> {
        match &config.daemon {
            DaemonPlace::Local {
                home,
                daemon_bin,
                spawn,
            } => Ok(Source::Local {
                home: home.clone(),
                daemon_bin: daemon_bin.clone(),
                spawn: spawn.clone(),
            }),
            DaemonPlace::Remote { remote, runtime } => {
                let expected = DaemonVersion {
                    version: config.version.clone(),
                    protocol: helmsmith_protocol::PROTOCOL,
                    schema_hash: Some(helmsmith_protocol::WIRE_SCHEMA_HASH.to_owned()),
                };
                let connector = Connector::start(Arc::clone(remote), expected)
                    .await
                    .map_err(|e| LinkFailure::Stopped {
                        message: format!("Helmsmith could not open its local relay: {e}"),
                        kind: LinkErrorKind::Other,
                    })?;
                Ok(Source::Remote(Box::new(RemoteSource {
                    connector,
                    runtime: runtime.clone(),
                    destination: remote.config().destination.as_str().to_owned(),
                    starting: None,
                })))
            }
        }
    }

    async fn reach(
        &mut self,
        config: &LinkConfig,
        restart: &mut RestartOlder,
    ) -> Result<Reached, Exit> {
        match self {
            Source::Local {
                home,
                daemon_bin,
                spawn,
            } => reach_local(home, daemon_bin, &config.version, spawn, restart, config).await,
            Source::Remote(remote) => remote.reach(config.still_starting).await,
        }
    }

    /// The session ended: see [`Connector::pause`].
    fn pause(&mut self) {
        if let Source::Remote(remote) = self {
            remote.connector.pause();
        }
    }

    /// The link stopped: see [`Connector::disconnect`].
    fn disconnect(&mut self) {
        if let Source::Remote(remote) = self {
            remote.connector.disconnect();
        }
    }

    /// A daemon on another machine: its events stream has a silence limit,
    /// and a request that finds its connection lost ends the session. A
    /// local link has neither, as on `main`.
    fn is_remote(&self) -> bool {
        matches!(self, Source::Remote(_))
    }
}

/// A daemon on another machine.
struct RemoteSource {
    connector: Connector,
    /// The runtime's name in a sentence at the link's start
    /// ([`DaemonPlace::Remote`]) and the destination, for the sentences.
    runtime: String,
    destination: String,
    /// The first of the start's answers, in a row, that the daemon is still
    /// starting: when it came, and its log's last line.
    starting: Option<(Instant, Option<String>)>,
}

impl RemoteSource {
    /// One connect: a client on the relay, and the path the relay uses. The
    /// client is new at every connect; the one before, and its events
    /// socket, are gone with the session before.
    async fn reach(&mut self, patience: Duration) -> Result<Reached, Exit> {
        match self.connector.connect().await {
            Ok(connected) => {
                self.starting = None;
                Ok(Reached {
                    client: connected.client,
                    endpoint: Endpoint {
                        port: self.connector.relay_port(),
                        token: connected.token,
                    },
                    path: Some(connected.path),
                })
            }
            Err(error) => {
                tracing::debug!(
                    "the daemon on the other machine was not reached: {}",
                    logged_remote_error(&error)
                );
                let failure = self.failure(&error, patience);
                Err(Exit::Failed(failure))
            }
        }
    }

    /// What the link shows for `error`, and whether it tries again
    /// ([`RemoteError::retried`]): a retried error is its sentence; a
    /// daemon still starting is asked again with nothing shown but the
    /// headline, until `patience` has passed since it first said so, and
    /// then stops the link with the log's last line of that first answer;
    /// any other failure stops the link with its sentence.
    fn failure(&mut self, error: &RemoteError, patience: Duration) -> LinkFailure {
        let RemoteError::DidNotStart { exit: None, log } = error else {
            self.starting = None;
            return self.sentence(error);
        };
        let (since, first_line) = self
            .starting
            .get_or_insert_with(|| (Instant::now(), log.last().cloned()))
            .clone();
        if since.elapsed() < patience {
            return LinkFailure::Other {
                message: String::new(),
                kind: LinkErrorKind::StartFailed,
            };
        }
        // Each start after the first launched another daemon, which exited
        // and logged that one runs already: the starting daemon's own line
        // is the first answer's.
        self.sentence(&RemoteError::DidNotStart {
            exit: None,
            log: first_line.into_iter().collect(),
        })
    }

    /// A retried error's sentence, or the stop with its sentence.
    fn sentence(&self, error: &RemoteError) -> LinkFailure {
        if error.retried() {
            return LinkFailure::Other {
                message: remote_failure_text(&self.runtime, &self.destination, error),
                kind: LinkErrorKind::Unreachable,
            };
        }
        LinkFailure::Stopped {
            message: remote_failure_text(&self.runtime, &self.destination, error),
            kind: stopped_kind(error),
        }
    }
}

/// The kind of a failure the link does not retry.
fn stopped_kind(error: &RemoteError) -> LinkErrorKind {
    match error {
        RemoteError::NotInstalled | RemoteError::Unusable => LinkErrorKind::NotInstalled,
        RemoteError::Older { .. } => LinkErrorKind::Older,
        RemoteError::Newer { .. } => LinkErrorKind::Newer,
        RemoteError::SshFailed { .. } | RemoteError::ForwardFailed { .. } => {
            LinkErrorKind::Unreachable
        }
        _ => LinkErrorKind::StartFailed,
    }
}

/// A daemon reached: a client of it, what the chat tabs get, and the path
/// to a daemon on another machine (`None` on this computer).
struct Reached {
    client: Client,
    endpoint: Endpoint,
    path: Option<PathInUse>,
}

/// The daemon of `home` on this computer, started from `daemon_bin` when
/// none runs there. An older build's daemon is restarted as `restart` allows
/// ([`ensure_daemon_restarting`]): `Confirmed` is used by this attempt alone,
/// and after any restart the link restarts nothing more by itself.
async fn reach_local(
    home: &Path,
    daemon_bin: &Path,
    version: &str,
    spawn: &SpawnOptions,
    restart: &mut RestartOlder,
    config: &LinkConfig,
) -> Result<Reached, Exit> {
    let parts = RestartParts {
        stop: &*config.stop,
        login_item: &*config.login_item,
    };
    let asked = *restart;
    if asked == RestartOlder::Confirmed {
        *restart = RestartOlder::IfIdle;
    }
    let answer = ensure_daemon_restarting(home, daemon_bin, version, spawn, asked, parts).await;
    let restarted = match &answer {
        Ok(ensured) => ensured.restarted,
        Err(e) => matches!(
            e,
            EnsureError::StillMismatched { .. }
                | EnsureError::RestartStopFailed { .. }
                | EnsureError::RestartStartFailed { .. }
        ),
    };
    if restarted {
        *restart = RestartOlder::Never;
    }
    let client = answer.map(|ensured| ensured.client).map_err(|e| {
        Exit::Failed(match e {
            EnsureError::VersionMismatch { running, expected } => {
                LinkFailure::VersionMismatch { running, expected }
            }
            EnsureError::ProtocolMismatch {
                version,
                running,
                expected,
            } => LinkFailure::protocol_mismatch(&version, running, expected),
            EnsureError::RestartAsked {
                running_agents,
                busy,
                order,
                ..
            } => LinkFailure::RestartAsked {
                running_agents,
                busy,
                order,
            },
            EnsureError::NewerDaemon { .. } => LinkFailure::Stopped {
                message: NEWER_DAEMON_BANNER.to_owned(),
                kind: LinkErrorKind::Newer,
            },
            EnsureError::StillMismatched { .. } => LinkFailure::Stopped {
                message: STILL_MISMATCHED_BANNER.to_owned(),
                kind: LinkErrorKind::StillMismatched,
            },
            e @ EnsureError::RestartStopFailed { .. } => LinkFailure::Stopped {
                message: e.to_string(),
                kind: LinkErrorKind::RestartFailed,
            },
            // The error names what failed: the daemon binary, or a file or
            // folder of the home that the start needs.
            e => LinkFailure::Other {
                message: e.to_string(),
                kind: LinkErrorKind::StartFailed,
            },
        })
    })?;
    let info = read_lockfile(home)
        .map_err(unreachable)?
        .ok_or_else(|| unreachable("the daemon's lockfile is gone"))?;
    Ok(Reached {
        client,
        endpoint: Endpoint {
            port: info.port,
            token: info.token,
        },
        path: None,
    })
}

/// One connection: snapshot, subscribe, forward events until it breaks.
/// Sets `connected_at` to when `Connected` was sent.
async fn session(
    config: &LinkConfig,
    source: &mut Source,
    restart: &mut RestartOlder,
    shared: &Shared,
    tx: &mpsc::Sender<Action>,
    connected_at: &mut Option<Instant>,
) -> Exit {
    match connect_and_forward(config, source, restart, shared, tx, connected_at).await {
        Ok(()) => Exit::StreamEnded,
        Err(exit) => exit,
    }
}

async fn connect_and_forward(
    config: &LinkConfig,
    source: &mut Source,
    restart: &mut RestartOlder,
    shared: &Shared,
    tx: &mpsc::Sender<Action>,
    connected_at: &mut Option<Instant>,
) -> Result<(), Exit> {
    let Reached {
        client,
        endpoint,
        path,
    } = source.reach(config, restart).await?;
    let remote = source.is_remote();
    // The seq is read before listing, so an event between the lists and the
    // subscription is replayed rather than missed; the model drops duplicates.
    // A 410 on subscribing (events too old, or a restarted daemon) is a
    // failure like any other: the next round takes a fresh snapshot. The
    // limits status, the plugins, the tools, the secrets overview, the
    // sign-ins overview and the programs status alone are kept as they came:
    // the connect does not need them, so they are read at once, and each
    // read counts as failed after 3 s.
    let fetch = async {
        let health = client.health().await?;
        let latest_seq = health.latest_seq;
        let repos = client.list_repos().await?;
        let agents = client.list_agents(false).await?;
        let intents = client.list_intents(IntentFilter::default()).await?;
        let defaults = client.agent_defaults().await?;
        let feedback = client.feedback_settings().await?;
        let reads = config.reads;
        let ((limits, plugins), secrets, sign_ins, programs, (skill_packs, queue_groups)) = tokio::join!(
            limits_and_plugins_at_connect(reads.plugins, &client),
            at_connect(reads.secrets.map(|read| read.at_connect), &client),
            at_connect(reads.sign_ins.map(|read| read.at_connect), &client),
            at_connect(reads.programs.map(|read| read.at_connect), &client),
            async {
                tokio::join!(
                    at_connect(reads.skill_packs.map(|read| read.at_connect), &client),
                    at_connect(reads.queue_groups.map(|read| read.at_connect), &client),
                )
            },
        );
        let events = if remote {
            client
                .events_until_silent(Some(latest_seq), config.events_silence)
                .await?
        } else {
            client.events(Some(latest_seq)).await?
        };
        Ok::<_, ClientError>((
            health.host,
            latest_seq,
            repos,
            agents,
            intents,
            defaults,
            feedback,
            limits,
            plugins,
            secrets,
            sign_ins,
            programs,
            (skill_packs, queue_groups),
            events,
        ))
    };
    let (
        host,
        latest_seq,
        repos,
        agents,
        intents,
        defaults,
        feedback,
        limits,
        plugins,
        secrets,
        sign_ins,
        programs,
        (skill_packs, queue_groups),
        events,
    ) = match tokio::time::timeout(config.snapshot_timeout, fetch).await {
        Ok(fetched) => fetched.map_err(unreachable)?,
        Err(_) => return Err(unreachable("the daemon did not answer in time")),
    };

    send(
        tx,
        Action::Snapshot {
            agents,
            repos,
            latest_seq,
        },
    )
    .await?;
    send(tx, Action::IntentsLoaded(intents)).await?;
    send(tx, Action::AgentDefaultsLoaded(defaults)).await?;
    send(tx, Action::FeedbackSettingsLoaded(feedback)).await?;
    send_limits_at_connect(tx, limits).await?;
    let reads = config.reads;
    let lists = reads
        .plugins
        .map_or(lists_nothing as fn(&Action) -> bool, |read| read.lists);
    let plugins_known = sent_at_connect(tx, plugins, lists).await?;
    let secrets_known = sent_at_connect(tx, secrets, |action| {
        matches!(action, Action::SecretsLoaded(_))
    })
    .await?;
    let sign_ins_known = sent_at_connect(tx, sign_ins, |action| {
        matches!(action, Action::SignInsLoaded(_))
    })
    .await?;
    let programs_known = sent_at_connect(tx, programs, |action| {
        matches!(action, Action::ProgramsLoaded(_))
    })
    .await?;
    let skill_packs_known = sent_at_connect(tx, skill_packs, skill_packs_answered).await?;
    let queue_groups_known = sent_at_connect(tx, queue_groups, queue_groups_answered).await?;
    send(tx, Action::DaemonHostLoaded(host)).await?;
    send(tx, Action::DataPathChanged(path)).await?;
    // Commands work from here on; the UI sees `Connected` after this.
    let lost = remote.then(|| Arc::new(Notify::new()));
    // This connect's own reading, in the flags the commands set too.
    let live = Live {
        client: client.clone(),
        endpoint,
        lost: lost.clone(),
        secrets_known: Arc::new(AtomicBool::new(secrets_known)),
        sign_ins_known: Arc::new(AtomicBool::new(sign_ins_known)),
        programs_known: Arc::new(AtomicBool::new(programs_known)),
        skill_packs_known: Arc::new(AtomicBool::new(skill_packs_known)),
        queue_groups_known: Arc::new(AtomicBool::new(queue_groups_known)),
    };
    let secrets = live.secrets_read(overview_reread(reads.secrets, &client));
    let sign_ins = live.sign_ins_read(overview_reread(reads.sign_ins, &client));
    let programs = live.programs_read(overview_reread(reads.programs, &client));
    let skill_packs = live.skill_packs_read(overview_reread(reads.skill_packs, &client));
    let queue_groups = live.queue_groups_read(overview_reread(reads.queue_groups, &client));
    *lock(&shared.connected) = Some(live);
    *lock(&shared.last_error) = None;
    send(tx, Action::ConnectionChanged(Connection::Connected)).await?;
    *connected_at = Some(Instant::now());

    let read_limits = {
        let (client, lost) = (client.clone(), lost.clone());
        move || {
            let (client, lost) = (client.clone(), lost.clone());
            async move {
                let read = client.limits().await;
                if let Err(e) = &read {
                    tell_if_lost(e, lost.as_deref());
                }
                read
            }
        }
    };
    let reread = {
        let (client, plugins) = (client.clone(), reads.plugins);
        move |known, named| match plugins {
            Some(read) => (read.reread)(client.clone(), known, named),
            None => Box::pin(async { Reread::default() }),
        }
    };
    let lost_connection = async {
        match &lost {
            Some(lost) => lost.notified().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        forwarded = forward(
            events,
            config.limits_first,
            config.limits_interval,
            read_limits,
            plugins_known,
            reread,
            lists,
            secrets,
            sign_ins,
            programs,
            (skill_packs, queue_groups),
            tx,
        ) => forwarded,
        () = lost_connection => {
            tracing::debug!("a request found its connection to the daemon lost; reconnecting");
            Ok(())
        }
    }
}

/// The limits status and the plugins' action at connect: the plugins'
/// reads make both, all at once; with no plugins' reads, the limits status
/// alone, given up on after [`LIMITS_READ_TIMEOUT`].
async fn limits_and_plugins_at_connect(
    plugins: Option<PluginsReads>,
    client: &Client,
) -> (Result<LimitsStatus, ReadFailed>, Option<Action>) {
    match plugins {
        Some(read) => {
            let (limits, plugins) = (read.at_connect)(LIMITS_READ_TIMEOUT, client.clone()).await;
            (limits, Some(plugins))
        }
        None => (within(LIMITS_READ_TIMEOUT, client.limits()).await, None),
    }
}

/// The answer of the read at connect `read` makes over `client`, given up
/// on after [`LIMITS_READ_TIMEOUT`]; `None` for an empty slot.
async fn at_connect(
    read: Option<fn(Duration, Client) -> BoxFuture<'static, Action>>,
    client: &Client,
) -> Option<Action> {
    match read {
        Some(read) => Some(read(LIMITS_READ_TIMEOUT, client.clone()).await),
        None => None,
    }
}

/// Sends what a read at connect answered, if it read, and says whether what
/// it read is known from then on (`known` says it of the answer). A slot
/// that read nothing is known: nothing is read again for it.
async fn sent_at_connect(
    tx: &mpsc::Sender<Action>,
    answer: Option<Action>,
    known: impl Fn(&Action) -> bool,
) -> Result<bool, Exit> {
    let Some(answer) = answer else {
        return Ok(true);
    };
    let is_known = known(&answer);
    send(tx, answer).await?;
    Ok(is_known)
}

/// Whether a skill packs read answered: with the list, or with the daemon
/// saying it has none (it is older, and nothing more is to be read).
fn skill_packs_answered(action: &Action) -> bool {
    matches!(
        action,
        Action::SkillPacksLoaded(_) | Action::SkillPacksOlder
    )
}

/// Whether a queue groups read answered: with them, or with the daemon saying it has
/// none (it is older).
fn queue_groups_answered(action: &Action) -> bool {
    matches!(
        action,
        Action::QueueGroupsLoaded(_) | Action::QueueGroupsOlder
    )
}

/// What lists the plugins with no plugins' reads: nothing.
fn lists_nothing(_: &Action) -> bool {
    false
}

/// The reread of an overview `read` gives over `client` while connected;
/// with an empty slot, a reread that sends nothing.
fn overview_reread(
    read: Option<OverviewReads>,
    client: &Client,
) -> impl FnMut() -> BoxFuture<'static, Option<Action>> + Send + 'static {
    let client = client.clone();
    move || match read {
        Some(read) => (read.reread)(client.clone()),
        None => Box::pin(async { None }),
    }
}

/// Sends the limits status read at connect as `Action::LimitsLoaded`. The
/// connect does not depend on it: a read that failed is logged and sends
/// `Action::LimitsUnknown` instead, so the UI drops the status it kept from
/// an earlier connection (a daemon that restarted since may have another),
/// the link connects without a status, and the reads while connected keep
/// trying. Fails only when the UI is gone.
async fn send_limits_at_connect(
    tx: &mpsc::Sender<Action>,
    read: Result<LimitsStatus, ReadFailed>,
) -> Result<(), Exit> {
    match read {
        Ok(status) => send(tx, Action::LimitsLoaded(status)).await,
        Err(e) => {
            tracing::warn!(
                "cannot read the limits status at connect, connecting without it: {}",
                e.logged()
            );
            send(tx, Action::LimitsUnknown).await
        }
    }
}

async fn wait_cancel(cancel: &mut tokio::sync::watch::Receiver<bool>) {
    if *cancel.borrow() {
        return;
    }
    while cancel.changed().await.is_ok() {
        if *cancel.borrow() {
            return;
        }
    }
}

fn log_stream_error(err: &EventStreamError) {
    match err {
        EventStreamError::Lagged => tracing::debug!(
            "the daemon closed the event stream because this subscriber lagged; \
             resubscribe with the last seen seq"
        ),
        // The close's reason, an undecodable frame's error and a transport
        // failure are the daemon's or the library's words: the log says a
        // fixed sentence, with the close code only.
        EventStreamError::Closed { code, .. } => {
            tracing::debug!(code, "the daemon closed the event stream");
        }
        EventStreamError::Silent(silence) => tracing::debug!(
            "no frame on the event stream for {silence:?}: its connection counts as dropped"
        ),
        EventStreamError::Decode(_) => {
            tracing::warn!("ending the event stream: an event could not be decoded");
        }
        EventStreamError::UnexpectedBinary => {
            tracing::warn!("ending the event stream: unexpected binary message");
        }
        EventStreamError::Transport(_) => {
            tracing::warn!("the event stream failed");
        }
    }
}

/// One overview's reread, and whether the connect knew the overview: what
/// `forward` needs of the secrets overview and of the sign-ins overview
/// alike, in one argument.
struct OverviewRead<F> {
    reread: F,
    known: Arc<AtomicBool>,
}

impl<F> OverviewRead<F> {
    #[cfg(test)]
    fn new(reread: F, known: bool) -> Self {
        Self::shared(reread, Arc::new(AtomicBool::new(known)))
    }

    /// With the flag the link's commands set too, so a read any of them
    /// made counts.
    fn shared(reread: F, known: Arc<AtomicBool>) -> Self {
        Self { reread, known }
    }
}

/// What wakes one overview's reread task, and whether the overview is
/// known (the connect's read answered, or a reread since).
#[derive(Clone)]
struct Wake {
    dirty: Arc<AtomicBool>,
    notify: Arc<Notify>,
    known: Arc<AtomicBool>,
}

impl Wake {
    fn new(known: Arc<AtomicBool>) -> Self {
        Self {
            dirty: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
            known,
        }
    }

    /// Asks for one reread (asks that arrive meanwhile are one more).
    fn mark(&self) {
        self.dirty.store(true, Ordering::Release);
        self.notify.notify_one();
    }

    /// Asks for a reread while the overview is not known.
    fn mark_if_unknown(&self) {
        if !self.known.load(Ordering::Acquire) {
            self.mark();
        }
    }
}

/// The single-flight coalescing task of one overview: it rereads when
/// `wake` is marked, one read at a time and each within
/// `LIMITS_READ_TIMEOUT`, and sends the action a read answers; `is_loaded`
/// says which actions mean the overview is known. It ends when `cancel`
/// says so or the UI is gone.
fn spawn_overview_reread<F, Fut>(
    name: &'static str,
    mut reread: F,
    wake: Wake,
    tx: mpsc::Sender<Action>,
    mut cancel: tokio::sync::watch::Receiver<bool>,
    is_loaded: fn(&Action) -> bool,
) -> tokio::task::JoinHandle<()>
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = Option<Action>> + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            if !wake.dirty.swap(false, Ordering::AcqRel) {
                tokio::select! {
                    () = wake.notify.notified() => {}
                    () = wait_cancel(&mut cancel) => return,
                }
                continue;
            }
            let res = tokio::select! {
                r = tokio::time::timeout(LIMITS_READ_TIMEOUT, reread()) => r,
                () = wait_cancel(&mut cancel) => return,
            };
            match res {
                Ok(Some(action)) => {
                    if is_loaded(&action) {
                        wake.known.store(true, Ordering::Release);
                    }
                    if tx.send(action).await.is_err() {
                        return;
                    }
                }
                Ok(None) => {}
                Err(_) => tracing::debug!("the {name} did not come in {LIMITS_READ_TIMEOUT:?}"),
            }
        }
    })
}

/// Forwards `events` to the UI without awaiting HTTP calls inline, while
/// session-scoped single-flight coalescing tasks handle:
/// 1. limits polling on `first` / `every`,
/// 2. plugins/tools rereads (woken on `PluginUpdated` or by limits ticks while unknown,
///    and while a plugin's status is unread),
///    which also read the status of each plugin the events named, so a change
///    of its resources' fields shows whichever client made it,
/// 3. secrets rereads (woken on `SecretsUpdated` or by limits ticks while unknown),
/// 4. sign-ins rereads (woken on `SignInsUpdated` or by limits ticks while unknown),
/// 5. programs rereads (woken on `ProgramsUpdated` or by limits ticks while unknown),
/// 6. skill packs rereads (woken on `SkillPacksUpdated` or by limits ticks while unknown),
/// 7. queue groups rereads (woken on `QueueGroupsUpdated` or by limits ticks while unknown).
///
/// All seven tasks cancel and join when `forward` ends.
#[allow(clippy::too_many_arguments)]
async fn forward<R, Fut, P, PFut, S, SFut, G, GFut, Q, QFut, K, KFut, L, LFut>(
    mut events: impl Stream<Item = Result<Event, EventStreamError>> + Unpin,
    first: Duration,
    every: Duration,
    mut read: R,
    plugins_known: bool,
    mut reread: P,
    lists: fn(&Action) -> bool,
    secrets: OverviewRead<S>,
    sign_ins: OverviewRead<G>,
    programs: OverviewRead<Q>,
    (skill_packs, queue_groups): (OverviewRead<K>, OverviewRead<L>),
    tx: &mpsc::Sender<Action>,
) -> Result<(), Exit>
where
    R: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = Result<LimitsStatus, ClientError>> + Send + 'static,
    P: FnMut(bool, Vec<String>) -> PFut + Send + 'static,
    PFut: Future<Output = Reread> + Send + 'static,
    S: FnMut() -> SFut + Send + 'static,
    SFut: Future<Output = Option<Action>> + Send + 'static,
    G: FnMut() -> GFut + Send + 'static,
    GFut: Future<Output = Option<Action>> + Send + 'static,
    Q: FnMut() -> QFut + Send + 'static,
    QFut: Future<Output = Option<Action>> + Send + 'static,
    K: FnMut() -> KFut + Send + 'static,
    KFut: Future<Output = Option<Action>> + Send + 'static,
    L: FnMut() -> LFut + Send + 'static,
    LFut: Future<Output = Option<Action>> + Send + 'static,
{
    let shortest = Duration::from_millis(1);
    let (first, every) = (first.max(shortest), every.max(shortest));
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);

    let plugins_known_flag = Arc::new(AtomicBool::new(plugins_known));
    let secrets_wake = Wake::new(Arc::clone(&secrets.known));
    let sign_ins_wake = Wake::new(Arc::clone(&sign_ins.known));
    let programs_wake = Wake::new(Arc::clone(&programs.known));
    let skill_packs_wake = Wake::new(Arc::clone(&skill_packs.known));
    let queue_groups_wake = Wake::new(Arc::clone(&queue_groups.known));

    let limits_dirty = Arc::new(AtomicBool::new(false));
    let limits_notify = Arc::new(Notify::new());
    let plugins_dirty = Arc::new(AtomicBool::new(false));
    let plugins_notify = Arc::new(Notify::new());
    // The plugins the `plugin_updated` events named since the last read began,
    // and those whose status a read could not get, filled before the task is
    // woken.
    let plugins_named: Arc<Mutex<BTreeSet<String>>> = Arc::new(Mutex::new(BTreeSet::new()));

    // 1. Limits ticker + single-flight limits reader.
    let limits_task = tokio::spawn({
        let tx = tx.clone();
        let mut cancel = cancel_rx.clone();
        let limits_dirty = Arc::clone(&limits_dirty);
        let limits_notify = Arc::clone(&limits_notify);
        let plugins_known_flag = Arc::clone(&plugins_known_flag);
        let plugins_dirty = Arc::clone(&plugins_dirty);
        let plugins_notify = Arc::clone(&plugins_notify);
        let plugins_named = Arc::clone(&plugins_named);
        let secrets_wake = secrets_wake.clone();
        let sign_ins_wake = sign_ins_wake.clone();
        let programs_wake = programs_wake.clone();
        let skill_packs_wake = skill_packs_wake.clone();
        let queue_groups_wake = queue_groups_wake.clone();
        async move {
            let mut ticks = tokio::time::interval_at(Instant::now() + first, every);
            ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                if !limits_dirty.swap(false, Ordering::AcqRel) {
                    tokio::select! {
                        _ = ticks.tick() => {
                            limits_dirty.store(true, Ordering::Release);
                        }
                        () = limits_notify.notified() => {}
                        () = wait_cancel(&mut cancel) => return,
                    }
                    continue;
                }
                let res = tokio::select! {
                    r = tokio::time::timeout(LIMITS_READ_TIMEOUT, read()) => r,
                    () = wait_cancel(&mut cancel) => return,
                };
                match res {
                    Ok(Ok(status)) => {
                        if tx.send(Action::LimitsLoaded(status)).await.is_err() {
                            return;
                        }
                    }
                    Ok(Err(e)) => tracing::debug!(
                        "cannot read the limits status: {}",
                        logged_client_error(&e)
                    ),
                    Err(_) => {
                        tracing::debug!("the limits status did not come in {LIMITS_READ_TIMEOUT:?}")
                    }
                }
                // Wakes the plugins read while they are unknown, and for a
                // plugin whose status an earlier read could not get: nothing
                // else would read it before the next event.
                if !plugins_known_flag.load(Ordering::Acquire) || !lock(&plugins_named).is_empty() {
                    plugins_dirty.store(true, Ordering::Release);
                    plugins_notify.notify_one();
                }
                secrets_wake.mark_if_unknown();
                sign_ins_wake.mark_if_unknown();
                programs_wake.mark_if_unknown();
                skill_packs_wake.mark_if_unknown();
                queue_groups_wake.mark_if_unknown();
            }
        }
    });

    // 2. Single-flight coalescing plugins/tools reread task.
    let plugins_task = tokio::spawn({
        let tx = tx.clone();
        let mut cancel = cancel_rx.clone();
        let dirty = Arc::clone(&plugins_dirty);
        let notify = Arc::clone(&plugins_notify);
        let known_flag = Arc::clone(&plugins_known_flag);
        let named_set = Arc::clone(&plugins_named);
        async move {
            loop {
                if !dirty.swap(false, Ordering::AcqRel) {
                    tokio::select! {
                        () = notify.notified() => {}
                        () = wait_cancel(&mut cancel) => return,
                    }
                    continue;
                }
                let known = known_flag.load(Ordering::Acquire);
                // Each read names a plugin once; one named while it is out is
                // read by the next.
                let named: Vec<String> =
                    std::mem::take(&mut *lock(&named_set)).into_iter().collect();
                // No limit of its own: each read inside is bounded, and a slow
                // status must not drop the tools.
                let done = tokio::select! {
                    r = reread(known, named) => r,
                    () = wait_cancel(&mut cancel) => return,
                };
                for action in done.actions {
                    if lists(&action) {
                        known_flag.store(true, Ordering::Release);
                    }
                    if tx.send(action).await.is_err() {
                        return;
                    }
                }
                // Read with the next event's, or at the next limits tick.
                lock(&named_set).extend(done.unread);
            }
        }
    });

    // 3., 4. and 5. Single-flight coalescing secrets, sign-ins and programs
    // reread tasks.
    let secrets_task = spawn_overview_reread(
        "secrets overview",
        secrets.reread,
        secrets_wake.clone(),
        tx.clone(),
        cancel_rx.clone(),
        |action| matches!(action, Action::SecretsLoaded(_)),
    );
    let sign_ins_task = spawn_overview_reread(
        "sign-ins overview",
        sign_ins.reread,
        sign_ins_wake.clone(),
        tx.clone(),
        cancel_rx.clone(),
        |action| matches!(action, Action::SignInsLoaded(_)),
    );
    let programs_task = spawn_overview_reread(
        "programs status",
        programs.reread,
        programs_wake.clone(),
        tx.clone(),
        cancel_rx.clone(),
        |action| matches!(action, Action::ProgramsLoaded(_)),
    );
    // 6. The same for the skill packs.
    let skill_packs_task = spawn_overview_reread(
        "skill packs",
        skill_packs.reread,
        skill_packs_wake.clone(),
        tx.clone(),
        cancel_rx.clone(),
        skill_packs_answered,
    );
    // 7. And for the queue's groups.
    let queue_groups_task = spawn_overview_reread(
        "queue groups",
        queue_groups.reread,
        queue_groups_wake.clone(),
        tx.clone(),
        cancel_rx,
        queue_groups_answered,
    );

    let result = loop {
        match events.next().await {
            Some(Ok(event)) => {
                let plugin = match &event.kind {
                    EventKind::PluginUpdated(status) => Some(status.id.clone()),
                    _ => None,
                };
                let secrets_event = matches!(event.kind, EventKind::SecretsUpdated {});
                let sign_ins_event = matches!(event.kind, EventKind::SignInsUpdated {});
                let programs_event = matches!(event.kind, EventKind::ProgramsUpdated {});
                let skill_packs_event = matches!(event.kind, EventKind::SkillPacksUpdated {});
                let queue_groups_event = matches!(event.kind, EventKind::QueueGroupsUpdated {});
                if let Err(e) = send(tx, Action::Event(event)).await {
                    break Err(e);
                }
                if let Some(id) = plugin {
                    lock(&plugins_named).insert(id);
                    plugins_dirty.store(true, Ordering::Release);
                    plugins_notify.notify_one();
                }
                if secrets_event {
                    secrets_wake.mark();
                }
                if sign_ins_event {
                    sign_ins_wake.mark();
                }
                if programs_event {
                    programs_wake.mark();
                }
                if skill_packs_event {
                    skill_packs_wake.mark();
                }
                if queue_groups_event {
                    queue_groups_wake.mark();
                }
            }
            Some(Err(err)) => {
                log_stream_error(&err);
                break Ok(());
            }
            None => break Ok(()),
        }
    };
    let _ = cancel_tx.send(true);
    let _ = tokio::join!(
        limits_task,
        plugins_task,
        secrets_task,
        sign_ins_task,
        programs_task,
        skill_packs_task,
        queue_groups_task
    );
    result
}

async fn send(tx: &mpsc::Sender<Action>, action: Action) -> Result<(), Exit> {
    tx.send(action).await.map_err(|_| Exit::ReceiverGone)
}

/// What tests of the link and of each feature's commands share: a stand-in
/// daemon, and a link connected to it with no thread of its own.
#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use helmsmith_client::Client;
    use tokio::runtime::Handle;
    use tokio::sync::{mpsc, Notify};

    use super::{lock, Action, DaemonLink, Endpoint, Known, Live, Runner, Shared};

    /// How the stand-in daemon answers one request.
    #[derive(Clone, Copy)]
    pub enum Answer {
        /// At once, with this status and JSON body.
        Now(u16, &'static str),
        /// Never: the connection is held until the client lets it go.
        Never,
    }

    /// A stand-in daemon on a loopback port, answering each request as
    /// `answer` says from its method and path. Returns a client of it, a
    /// receiver told each time the client closes a connection whose request
    /// was never answered, and the stand-in's task.
    pub async fn stand_in(
        answer: fn(&str, &str) -> Answer,
    ) -> (
        Client,
        mpsc::UnboundedReceiver<()>,
        tokio::task::JoinHandle<()>,
    ) {
        use helmsmith_protocol::daemon::{DaemonInfo, DaemonToken};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|e| panic!("the stand-in daemon could not listen: {e}"));
        let port = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("the stand-in daemon has no address: {e}"))
            .port();
        let (closed_tx, closed) = mpsc::unbounded_channel();
        let server = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, answer, closed_tx.clone()));
            }
        });
        let info = DaemonInfo {
            pid: 0,
            port,
            token: DaemonToken::new("a1-stand-in-token"),
            version: "0.0.0".into(),
            tls: None,
        };
        (Client::new(&info), closed, server)
    }

    /// Serves the requests of one connection, one after another.
    async fn serve(
        mut socket: tokio::net::TcpStream,
        answer: fn(&str, &str) -> Answer,
        closed: mpsc::UnboundedSender<()>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let head_end = loop {
                if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                    break at + 4;
                }
                match socket.read(&mut chunk).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                }
            };
            let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
            let length = head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            while buffer.len() < head_end + length {
                match socket.read(&mut chunk).await {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                }
            }
            buffer.drain(..head_end + length);
            let mut words = head.split_whitespace();
            let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
            match answer(method, path) {
                Answer::Now(status, body) => {
                    let response = format!(
                        "HTTP/1.1 {status} Stand-in\r\ncontent-type: application/json\r\n\
                         content-length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    if socket.write_all(response.as_bytes()).await.is_err() {
                        return;
                    }
                }
                Answer::Never => {
                    while matches!(socket.read(&mut chunk).await, Ok(n) if n > 0) {}
                    let _ = closed.send(());
                    return;
                }
            }
        }
    }

    pub const NO_ROUTE: &str = r#"{"error": "not_found", "message": "no such route"}"#;

    /// A link connected to `client`, with every overview unknown, and what
    /// it sends.
    pub fn connected_link(client: Client) -> (DaemonLink, mpsc::Receiver<Action>) {
        use helmsmith_protocol::daemon::DaemonToken;

        let shared = Arc::new(Shared::default());
        let (tx, rx) = mpsc::channel(16);
        *lock(&shared.connected) = Some(Live {
            client,
            endpoint: Endpoint {
                port: 1,
                token: DaemonToken::new("a2-stand-in-token"),
            },
            lost: None,
            secrets_known: Arc::new(AtomicBool::new(false)),
            sign_ins_known: Arc::new(AtomicBool::new(false)),
            programs_known: Arc::new(AtomicBool::new(false)),
            skill_packs_known: Arc::new(AtomicBool::new(false)),
            queue_groups_known: Arc::new(AtomicBool::new(false)),
        });
        let link = DaemonLink {
            cmd: Runner {
                shared: Arc::clone(&shared),
                handle: Handle::current(),
                tx,
            },
            shared,
            reads_nothing_more: true,
            stop: Arc::new(Notify::new()),
            thread: Mutex::new(None),
        };
        (link, rx)
    }

    /// A link that is connected to `client`, with both overviews unknown.
    pub fn link_to(client: Client) -> DaemonLink {
        connected_link(client).0
    }

    /// Whether the limits status `read` at connect is sent as a connect
    /// sends it and the connect goes on (`false`: the UI is gone).
    pub async fn limits_sent_at_connect(
        tx: &mpsc::Sender<Action>,
        read: Result<helmsmith_protocol::limits::LimitsStatus, super::ReadFailed>,
    ) -> bool {
        super::send_limits_at_connect(tx, read).await.is_ok()
    }

    /// Whether the secrets overview and the sign-ins overview are known to
    /// the ticks of `link`'s connection.
    pub fn overviews_known(link: &DaemonLink) -> (bool, bool) {
        (
            link.runner().known(Known::Secrets).load(Ordering::Acquire),
            link.runner().known(Known::SignIns).load(Ordering::Acquire),
        )
    }
}

#[cfg(test)]
mod tests {
    use futures::FutureExt as _;
    use helmsmith_protocol::program::ProgramsStatus;

    use super::*;
    use crate::desktop_model::shell_model::{FeatureAction, FeatureId};
    use helmsmith_protocol::ids::AgentId;
    use helmsmith_protocol::plugin::{PluginStatus, ToolInfo};

    /// A stand-in feature's message, for what the plugins' reads send: the
    /// link knows no feature, so its tests bring their own, named as
    /// [`short`] names them. Each feature's real reads are pinned against
    /// the daemon (`link_connect_reads`, the plugins' link tests).
    #[derive(Debug, Clone, PartialEq)]
    enum StandIn {
        /// The tools, read again.
        Tools(Vec<ToolInfo>),
        /// The fields of the plugins read again.
        Fields(Vec<PluginStatus>),
        /// The plugins and their tools: after it, the plugins are known.
        Listed {
            plugins: Vec<PluginStatus>,
            tools: Vec<ToolInfo>,
        },
    }

    impl From<StandIn> for FeatureAction {
        fn from(message: StandIn) -> Self {
            FeatureAction::new(FeatureId("stand-in"), message)
        }
    }

    /// Whether `action` lists the plugins: the stand-in's `Listed`.
    fn lists_stand_in(action: &Action) -> bool {
        matches!(action, Action::Feature(feature) if matches!(feature.message::<StandIn>(), Some(StandIn::Listed { .. })))
    }

    /// A stand-in for a feature's read at connect: what `loaded` makes of
    /// `read`'s answer within `limit`, else `unknown`. Each feature's real
    /// read is pinned against the daemon (`link_connect_reads`).
    async fn read_at_connect<T>(
        limit: Duration,
        read: impl Future<Output = Result<T, ClientError>>,
        loaded: fn(T) -> Action,
        unknown: Action,
    ) -> Action {
        match tokio::time::timeout(limit, read).await {
            Ok(Ok(answer)) => loaded(answer),
            _ => unknown,
        }
    }

    #[test]
    fn delay_doubles_up_to_the_cap_and_never_overflows() {
        let max = Duration::from_secs(10);
        assert_eq!(
            next_delay(Duration::from_millis(500), max),
            Duration::from_secs(1)
        );
        assert_eq!(next_delay(Duration::from_secs(6), max), max);
        assert_eq!(next_delay(Duration::MAX, max), max);
    }

    /// A local link's every session resets the backoff, as on `main`; a
    /// remote link's only after 30 s connected.
    #[test]
    fn a_local_link_always_resets_its_backoff() {
        use helmsmith_runtime_ssh::{Destination, RemoteConfig, RemoteHome, SshRemote};

        let local = LinkConfig::new(
            "/path/to/home".into(),
            "/path/to/helmsmithd".into(),
            "0.1.0".into(),
        );
        assert_eq!(local.steady, Duration::ZERO);
        // An SshRemote runs nothing until it is asked.
        let remote = Arc::new(SshRemote::new(RemoteConfig {
            ssh_program: "/path/to/no-ssh".into(),
            destination: Destination::parse("dev@build.example").unwrap(),
            ssh_port: None,
            home: RemoteHome::parse("~/.smithagents").unwrap(),
            https: None,
            https_address: None,
        }));
        let remote = LinkConfig::remote(remote, "build box".into(), "0.1.0".into());
        assert_eq!(remote.steady, Duration::from_secs(30));
    }

    #[test]
    fn backoff_bounds_are_clamped() {
        let ms = Duration::from_millis;
        assert_eq!(clamp_backoff(Duration::ZERO, ms(200)), (ms(1), ms(200)));
        assert_eq!(clamp_backoff(ms(500), ms(200)), (ms(200), ms(200)));
        assert_eq!(clamp_backoff(ms(5), Duration::ZERO), (ms(1), ms(1)));
    }

    /// A status whose CPU mean is `cpu`; nothing else is known.
    fn status(cpu: f64) -> LimitsStatus {
        use helmsmith_protocol::limits::{MachineStatus, PeriodUsage, UsageStatus};
        let at = "2026-11-28T15:00:00Z".parse().unwrap();
        let period = PeriodUsage {
            from: at,
            to: at,
            counted_tokens: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_creation_tokens: 0,
            cache_read_tokens: 0,
            cost_usd: None,
            runs: 0,
        };
        LimitsStatus {
            at,
            machine: MachineStatus {
                cpu_percent: Some(cpu),
                memory: None,
                disks: Vec::new(),
            },
            usage: UsageStatus {
                day: period.clone(),
                week: period,
            },
            plan: Vec::new(),
            holds: Vec::new(),
            plan_notes: Vec::new(),
        }
    }

    fn event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-11-28T15:00:00Z".parse().unwrap(),
            kind: helmsmith_protocol::event::EventKind::AgentClosed {
                agent_id: AgentId::new(),
            },
        }
    }

    /// An action as the test compares it.
    fn short(action: &Action) -> String {
        match action {
            Action::LimitsLoaded(status) => {
                format!("status {}", status.machine.cpu_percent.unwrap_or(-1.0))
            }
            Action::LimitsUnknown => "no status".to_owned(),
            Action::Event(event) => format!("event {}", event.seq),
            Action::Feature(feature) => match feature.message::<StandIn>() {
                Some(StandIn::Tools(tools)) => format!("tools {}", tools.len()),
                Some(StandIn::Fields(statuses)) => {
                    let ids: Vec<&str> = statuses.iter().map(|s| s.id.as_str()).collect();
                    format!("fields {}", ids.join(","))
                }
                Some(StandIn::Listed { plugins, tools }) => {
                    format!("plugins {}, tools {}", plugins.len(), tools.len())
                }
                _ => panic!("forward sent {feature:?}"),
            },
            Action::SecretsLoaded(_) => "secrets".to_owned(),
            Action::SignInsLoaded(_) => "sign-ins".to_owned(),
            Action::ProgramsLoaded(_) => "programs".to_owned(),
            Action::ProgramsUnknown => "programs unknown".to_owned(),
            Action::QueueGroupsLoaded(_) => "queue groups".to_owned(),
            other => panic!("forward sent {other:?}"),
        }
    }

    #[tokio::test]
    async fn the_status_is_read_again_one_read_at_a_time_and_a_failure_changes_nothing() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let (tx, mut rx) = mpsc::channel(16);
        let calls = Arc::new(AtomicUsize::new(0));
        let read = {
            let calls = calls.clone();
            let publisher = Arc::new(Mutex::new(Some(events_tx.clone())));
            move || {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                let (calls, publisher) = (calls.clone(), publisher.clone());
                async move {
                    match n {
                        1 => {
                            if let Some(p) = publisher.lock().unwrap().take() {
                                p.unbounded_send(Ok(event(1))).unwrap();
                            }
                            tokio::time::sleep(Duration::from_millis(30)).await;
                            assert_eq!(calls.load(Ordering::SeqCst), 1, "two reads at once");
                            Ok(status(1.0))
                        }
                        2 => Err(ClientError::Api {
                            status: 500,
                            code: "internal".into(),
                            message: "the store failed".into(),
                        }),
                        3 => std::future::pending().await,
                        n => Ok(status(n as f64)),
                    }
                }
            }
        };
        let first = Duration::from_millis(200);
        let every = Duration::from_millis(10);
        let start = Instant::now();
        let mut publisher = Some(events_tx);
        let ui = async {
            let mut seen: Vec<String> = Vec::new();
            while !(seen.iter().any(|s| s == "event 1") && seen.iter().any(|s| s == "status 4")) {
                let action = short(&rx.recv().await.expect("the link goes on"));
                if seen.is_empty() {
                    assert!(
                        start.elapsed() >= first,
                        "the first action came after {:?}",
                        start.elapsed()
                    );
                }
                if action == "status 4" {
                    assert!(
                        start.elapsed() >= LIMITS_READ_TIMEOUT,
                        "{:?}",
                        start.elapsed()
                    );
                }
                seen.push(action);
            }
            let publisher = publisher.take().unwrap();
            publisher.unbounded_send(Ok(event(2))).unwrap();
            drop(publisher);
            loop {
                let action = short(&rx.recv().await.expect("the link goes on"));
                if action == "event 2" {
                    break;
                }
            }
            seen
        };
        let both = async {
            tokio::join!(
                forward(
                    events,
                    first,
                    every,
                    read,
                    true,
                    |_, _| async { Reread::default() },
                    lists_stand_in,
                    no_overview(),
                    no_overview(),
                    no_overview(),
                    (no_overview(), no_overview()),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the UI saw the actions it waits for");
        // Non-blocking: `event 1` is forwarded immediately while read #1 sleeps.
        assert!(seen.contains(&"event 1".to_owned()), "{seen:?}");
        let statuses: Vec<&str> = seen
            .iter()
            .map(String::as_str)
            .filter(|s| s.starts_with("status"))
            .collect();
        assert_eq!(statuses[..2], ["status 1", "status 4"], "{seen:?}");
        assert!(
            matches!(forwarded, Ok(())),
            "the forwarding, and its reads, end with the stream"
        );
    }

    /// A remote link is told when a request's connection could not be made
    /// (it then connects again); an answer that says no is not that, and a
    /// local link is told nothing.
    #[tokio::test]
    async fn only_a_lost_connection_is_told_and_only_to_a_remote_link() {
        let refused = ClientError::Connect("connection refused".to_owned());
        let unauthorized = ClientError::Api {
            status: 401,
            code: "unauthorized".into(),
            message: "missing or invalid token".into(),
        };
        assert!(connection_lost(&refused));
        assert!(!connection_lost(&unauthorized));

        let lost = Notify::new();
        tell_if_lost(&unauthorized, Some(&lost));
        assert!(lost.notified().now_or_never().is_none(), "told of a 401");
        tell_if_lost(&refused, Some(&lost));
        assert!(lost.notified().now_or_never().is_some(), "not told");
        // A local link has nothing to tell: nothing happens.
        tell_if_lost(&refused, None);
    }

    #[tokio::test]
    async fn a_read_that_fails_at_connect_clears_the_status_and_the_link_still_connects() {
        let (tx, mut rx) = mpsc::channel(16);
        let refused = Err(ClientError::Api {
            status: 500,
            code: "store_error".into(),
            message: "the store failed".into(),
        });
        let connect = send_limits_at_connect(&tx, refused.map_err(ReadFailed::from)).await;
        if let Err(Exit::Failed(failure)) = &connect {
            panic!("the connect failed: {}", failure.message());
        }
        assert!(connect.is_ok(), "the connect goes on");
        assert_eq!(short(&rx.try_recv().unwrap()), "no status");
        assert!(rx.try_recv().is_err(), "nothing else is sent");

        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let read = || async { Ok(status(7.0)) };
        let ui = async {
            let first = short(&rx.recv().await.expect("the link goes on"));
            drop(events_tx);
            first
        };
        let (soon, hour) = (Duration::from_millis(10), Duration::from_secs(3600));
        let both = async {
            tokio::join!(
                forward(
                    events,
                    soon,
                    hour,
                    read,
                    true,
                    |_, _| async { Reread::default() },
                    lists_stand_in,
                    no_overview(),
                    no_overview(),
                    no_overview(),
                    (no_overview(), no_overview()),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, first) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("a read while connected sent the status");
        assert_eq!(first, "status 7");
        assert!(matches!(forwarded, Ok(())));
        assert!(rx.try_recv().is_err(), "one read");

        let (tx, mut rx) = mpsc::channel(16);
        let connect = send_limits_at_connect(&tx, Ok(status(1.0))).await;
        assert!(connect.is_ok());
        assert_eq!(short(&rx.try_recv().unwrap()), "status 1");
        assert!(rx.try_recv().is_err(), "nothing else is sent");
    }

    fn github() -> helmsmith_protocol::plugin::PluginStatus {
        serde_json::from_value(serde_json::json!({
            "id": "github", "name": "GitHub", "version": "0.1.0", "host": "dylib",
            "builtin": true, "enabled": true, "state": {"kind": "ready"},
            "hosts": [], "secrets": [], "settings": [], "resources": []
        }))
        .unwrap()
    }

    fn plugin_event(seq: u64) -> Event {
        plugin_event_of(seq, "github")
    }

    /// A `plugin_updated` event of the plugin `id`.
    fn plugin_event_of(seq: u64, id: &str) -> Event {
        let mut status = github();
        status.id = id.to_owned();
        Event {
            seq,
            at: "2026-11-29T10:00:00Z".parse().unwrap(),
            kind: helmsmith_protocol::event::EventKind::PluginUpdated(status),
        }
    }

    /// The fields read of the plugins `named`: each status is `github`'s, its
    /// `id` set to the name.
    fn fields_of(named: &[String]) -> Action {
        Action::feature(StandIn::Fields(
            named
                .iter()
                .map(|id| {
                    let mut status = github();
                    status.id = id.clone();
                    status
                })
                .collect(),
        ))
    }

    fn tools_read(tools: Vec<helmsmith_protocol::plugin::ToolInfo>) -> Action {
        Action::feature(StandIn::Tools(tools))
    }

    fn plugins_read(tools: Vec<helmsmith_protocol::plugin::ToolInfo>) -> Action {
        Action::feature(StandIn::Listed {
            plugins: Vec::new(),
            tools,
        })
    }

    fn issues_tool() -> helmsmith_protocol::plugin::ToolInfo {
        use helmsmith_protocol::plugin::{PluginState, SortInfo, ToolInfo, ViewInfo};
        ToolInfo {
            id: "github:issues".into(),
            plugin_id: "github".into(),
            tool_id: "issues".into(),
            label: "Issues".into(),
            icon: None,
            placement: "bottom".into(),
            view: ViewInfo {
                id: "issue".into(),
                resource: "issue".into(),
                columns: vec!["title".into()],
                sort: SortInfo {
                    by: "updated_at".into(),
                    dir: "desc".into(),
                },
                filters: Vec::new(),
                filter: None,
                children: None,
            },
            state: PluginState::Ready,
        }
    }

    /// Streams `events` one by one with a brief yield between plugin/secrets
    /// triggers so background coalescing tasks can process, keeping the stream
    /// open until `expected_calls` (if set) or `expected_actions` have arrived.
    async fn forwarded_with_triggers<P, PFut, S, SFut>(
        events: Vec<Event>,
        known: bool,
        reread: P,
        reread_secrets: S,
        wait_actions: usize,
    ) -> Vec<Action>
    where
        P: FnMut(bool, Vec<String>) -> PFut + Send + 'static,
        PFut: Future<Output = Reread> + Send + 'static,
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
    {
        forwarded_with_overviews(
            events,
            known,
            reread,
            OverviewRead::new(reread_secrets, true),
            no_overview(),
            no_overview(),
            wait_actions,
        )
        .await
    }

    /// An overview that is known and whose reread answers nothing: the
    /// tests that do not look at it never see an action of it.
    fn no_overview() -> OverviewRead<impl FnMut() -> std::future::Ready<Option<Action>> + Send> {
        OverviewRead::new(|| std::future::ready(None), true)
    }

    /// [`forwarded_with_triggers`] with the three overviews' rereads given.
    async fn forwarded_with_overviews<P, PFut, S, SFut, G, GFut, Q, QFut>(
        events: Vec<Event>,
        known: bool,
        reread: P,
        secrets: OverviewRead<S>,
        sign_ins: OverviewRead<G>,
        programs: OverviewRead<Q>,
        wait_actions: usize,
    ) -> Vec<Action>
    where
        P: FnMut(bool, Vec<String>) -> PFut + Send + 'static,
        PFut: Future<Output = Reread> + Send + 'static,
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
        G: FnMut() -> GFut + Send + 'static,
        GFut: Future<Output = Option<Action>> + Send + 'static,
        Q: FnMut() -> QFut + Send + 'static,
        QFut: Future<Output = Option<Action>> + Send + 'static,
    {
        let overviews = (secrets, sign_ins, programs);
        let hour = Duration::from_secs(3600);
        forwarded_paced(events, known, reread, overviews, None, hour, wait_actions).await
    }

    /// Streams `events` like [`forwarded_with_overviews`]. With a `gate`, the
    /// second event and each later one wait for the gate to be opened (once
    /// each), so a test orders them by what the reread has done and not by
    /// the time between them.
    async fn forwarded_paced<P, PFut, S, SFut, G, GFut, Q, QFut>(
        events: Vec<Event>,
        known: bool,
        reread: P,
        overviews: (OverviewRead<S>, OverviewRead<G>, OverviewRead<Q>),
        gate: Option<Arc<Notify>>,
        tick: Duration,
        wait_actions: usize,
    ) -> Vec<Action>
    where
        P: FnMut(bool, Vec<String>) -> PFut + Send + 'static,
        PFut: Future<Output = Reread> + Send + 'static,
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
        G: FnMut() -> GFut + Send + 'static,
        GFut: Future<Output = Option<Action>> + Send + 'static,
        Q: FnMut() -> QFut + Send + 'static,
        QFut: Future<Output = Option<Action>> + Send + 'static,
    {
        let (secrets, sign_ins, programs) = overviews;
        let (tx, mut rx) = mpsc::channel(32);
        let (events_tx, events_rx) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let read = || async { Ok(status(1.0)) };
        let producer = async move {
            for (n, ev) in events.into_iter().enumerate() {
                if let (Some(gate), true) = (&gate, n > 0) {
                    gate.notified().await;
                }
                events_tx.unbounded_send(Ok(ev)).unwrap();
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            // Hold stream open until expected actions are collected by consumer.
            events_tx
        };
        let ui = async {
            let holder = producer.await;
            let mut seen = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(5);
            while seen.len() < wait_actions {
                let left = deadline.saturating_duration_since(Instant::now());
                match tokio::time::timeout(left, rx.recv()).await {
                    Ok(Some(action)) => seen.push(action),
                    _ => break,
                }
            }
            drop(holder);
            while let Ok(action) = rx.try_recv() {
                seen.push(action);
            }
            seen
        };
        let both = async {
            tokio::join!(
                forward(
                    events_rx,
                    tick,
                    tick,
                    read,
                    known,
                    reread,
                    lists_stand_in,
                    secrets,
                    sign_ins,
                    programs,
                    (no_overview(), no_overview()),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the forwarding ends with the stream");
        assert!(matches!(forwarded, Ok(())));
        seen
    }

    /// What each call of a reread was given: whether the plugins were known
    /// and the plugins the events named.
    type RereadCalls = Arc<Mutex<Vec<(bool, Vec<String>)>>>;

    /// A reread that records each call and answers `answer(n, named)`, `n`
    /// counting the calls from 1.
    fn recording_reread(
        calls: &RereadCalls,
        answer: impl Fn(usize, &[String]) -> Reread + Send + Sync + 'static,
    ) -> impl FnMut(bool, Vec<String>) -> std::future::Ready<Reread> + Send + 'static {
        let calls = calls.clone();
        let answer = Arc::new(answer);
        move |known, named| {
            let mut guard = calls.lock().unwrap();
            let reply = {
                let n = guard.len() + 1;
                answer(n, &named)
            };
            guard.push((known, named));
            std::future::ready(reply)
        }
    }

    /// Actions to send and no plugin left unread.
    fn reread_of(actions: Vec<Action>) -> Reread {
        Reread {
            actions,
            unread: Vec::new(),
        }
    }

    #[tokio::test]
    async fn a_plugin_event_is_followed_by_a_fresh_read_of_the_tools() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |n, _| {
            reread_of(if n == 1 {
                vec![tools_read(vec![issues_tool()])]
            } else {
                Vec::new()
            })
        });
        let events = vec![plugin_event(1), event(2), plugin_event(3)];
        let seen: Vec<String> = forwarded_with_triggers(events, true, reread, || async { None }, 4)
            .await
            .iter()
            .map(short)
            .collect();
        assert_eq!(seen, ["event 1", "tools 1", "event 2", "event 3"]);
        let github = vec!["github".to_owned()];
        assert_eq!(
            *calls.lock().unwrap(),
            [(true, github.clone()), (true, github)],
            "one read per plugin event, naming its plugin"
        );
    }

    #[tokio::test]
    async fn each_plugin_an_event_names_is_read_again_with_the_tools() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |_, named: &[String]| Reread {
            actions: vec![tools_read(vec![issues_tool()]), fields_of(named)],
            unread: Vec::new(),
        });
        let events = vec![
            plugin_event_of(1, "github"),
            event(2),
            plugin_event_of(3, "notes"),
            plugin_event_of(4, "github"),
        ];
        let seen: Vec<String> = forwarded_with_triggers(events, true, reread, || async { None }, 6)
            .await
            .iter()
            .map(short)
            .collect();
        assert!(seen.iter().any(|s| s.starts_with("fields ")), "{seen:?}");
        let calls = calls.lock().unwrap();
        assert!(calls.iter().all(|(known, _)| *known));
        let named: Vec<&String> = calls.iter().flat_map(|(_, n)| n).collect();
        for id in ["github", "notes"] {
            assert!(named.iter().any(|n| *n == id), "{id} is read: {calls:?}");
        }
        assert!(
            calls.iter().all(|(_, n)| n.windows(2).all(|w| w[0] < w[1])),
            "each read names a plugin once"
        );
    }

    #[tokio::test]
    async fn a_plugin_whose_status_did_not_come_is_read_with_the_next_event() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        // The second event is sent once the first read has begun, so the two
        // can never be one read whatever the time between them.
        let gate = Arc::new(Notify::new());
        let opens = gate.clone();
        let reread = recording_reread(&calls, move |n, _| {
            if n == 1 {
                opens.notify_one();
            }
            Reread {
                actions: Vec::new(),
                // The first read could not read `notes`.
                unread: if n == 1 {
                    vec!["notes".to_owned()]
                } else {
                    Vec::new()
                },
            }
        });
        let events = vec![plugin_event_of(1, "notes"), plugin_event_of(2, "github")];
        let overviews = (
            OverviewRead::new(|| async { None }, true),
            no_overview(),
            no_overview(),
        );
        let hour = Duration::from_secs(3600);
        forwarded_paced(events, true, reread, overviews, Some(gate), hour, 2).await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "one read per event: {calls:?}");
        assert_eq!(calls[0].1, ["notes"]);
        assert_eq!(
            calls[1].1,
            ["github", "notes"],
            "the plugin left unread is named again, once, in order"
        );
    }

    #[tokio::test]
    async fn a_plugin_whose_status_did_not_come_is_read_again_at_the_next_limits_tick() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |n, _| Reread {
            // The first read could not read `notes`; the second can.
            actions: if n == 1 {
                Vec::new()
            } else {
                vec![tools_read(vec![issues_tool()])]
            },
            unread: if n == 1 {
                vec!["notes".to_owned()]
            } else {
                Vec::new()
            },
        });
        let overviews = (
            OverviewRead::new(|| async { None }, true),
            no_overview(),
            no_overview(),
        );
        // One event, and no other: only a tick can wake the read again. Each
        // tick brings a limits status too, so the test waits for several.
        let seen: Vec<String> = forwarded_paced(
            vec![plugin_event_of(1, "notes")],
            true,
            reread,
            overviews,
            None,
            Duration::from_millis(20),
            6,
        )
        .await
        .iter()
        .map(short)
        .collect();
        assert!(
            seen.iter().any(|s| s == "tools 1"),
            "the second read ran: {seen:?}"
        );
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "one read more, not one per tick: {calls:?}");
        assert_eq!(calls[1].1, ["notes"], "the plugin left unread");
    }

    #[tokio::test]
    async fn a_status_that_never_comes_is_read_at_every_limits_tick_one_read_at_a_time() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |_, _| Reread {
            actions: Vec::new(),
            unread: vec!["notes".to_owned()],
        });
        let overviews = (
            OverviewRead::new(|| async { None }, true),
            no_overview(),
            no_overview(),
        );
        forwarded_paced(
            vec![plugin_event_of(1, "notes")],
            true,
            reread,
            overviews,
            None,
            Duration::from_millis(20),
            10,
        )
        .await;
        let calls = calls.lock().unwrap();
        assert!(
            calls.len() >= 3,
            "read again at each tick, not once: {} reads",
            calls.len()
        );
        assert!(
            calls
                .iter()
                .all(|(known, named)| *known && named == &["notes"]),
            "each read names the plugin once, and no other: {calls:?}"
        );
    }

    #[tokio::test]
    async fn while_the_plugins_are_unknown_a_reread_asks_for_them_too() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |n, _| {
            reread_of(if n == 1 {
                vec![plugins_read(vec![issues_tool()])]
            } else {
                Vec::new()
            })
        });
        let seen: Vec<String> = forwarded_with_triggers(
            vec![plugin_event(1), plugin_event(2)],
            false,
            reread,
            || async { None },
            3,
        )
        .await
        .iter()
        .map(short)
        .collect();
        assert_eq!(seen, ["event 1", "plugins 0, tools 1", "event 2"]);
        assert_eq!(known_of(&calls), [false, true], "known from the load on");

        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |_, _| reread_of(Vec::new()));
        let seen: Vec<String> = forwarded_with_triggers(
            vec![plugin_event(1), plugin_event(2)],
            false,
            reread,
            || async { None },
            2,
        )
        .await
        .iter()
        .map(short)
        .collect();
        assert_eq!(seen, ["event 1", "event 2"]);
        assert_eq!(known_of(&calls), [false, false]);
    }

    /// Whether the plugins were known at each call of a reread.
    fn known_of(calls: &RereadCalls) -> Vec<bool> {
        calls
            .lock()
            .unwrap()
            .iter()
            .map(|(known, _)| *known)
            .collect()
    }

    #[tokio::test]
    async fn plugins_left_unknown_at_connect_are_read_again_with_the_status() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let reread = recording_reread(&calls, |_, _| {
            reread_of(vec![plugins_read(vec![issues_tool()])])
        });
        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let read = || async { Ok(status(1.0)) };
        let ui = async {
            let mut seen = Vec::new();
            while seen.len() < 3 {
                seen.push(short(&rx.recv().await.expect("the link goes on")));
            }
            drop(events_tx);
            seen
        };
        let every = Duration::from_millis(10);
        let both = async {
            tokio::join!(
                forward(
                    events,
                    every,
                    every,
                    read,
                    false,
                    reread,
                    lists_stand_in,
                    no_overview(),
                    no_overview(),
                    no_overview(),
                    (no_overview(), no_overview()),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the ticks sent the status and the plugins");
        assert!(seen.contains(&"plugins 0, tools 1".to_owned()), "{seen:?}");
        assert!(seen.contains(&"status 1".to_owned()), "{seen:?}");
        assert_eq!(
            *calls.lock().unwrap(),
            [(false, Vec::<String>::new())],
            "one read, while unknown, of no plugin an event named"
        );
        assert!(matches!(forwarded, Ok(())));
    }

    #[tokio::test]
    async fn forward_drains_ws_events_immediately_while_slow_rereads_are_in_flight() {
        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let (tx, mut rx) = mpsc::channel(16);
        let reread = |_, _| std::future::pending::<Reread>();
        let read = || std::future::pending::<Result<LimitsStatus, ClientError>>();

        let start = Instant::now();
        let every = Duration::from_millis(5);
        let ui = async {
            events_tx.unbounded_send(Ok(plugin_event(1))).unwrap();
            events_tx.unbounded_send(Ok(event(2))).unwrap();
            let first = short(&rx.recv().await.unwrap());
            let second = short(&rx.recv().await.unwrap());
            assert_eq!((first.as_str(), second.as_str()), ("event 1", "event 2"));
            assert!(
                start.elapsed() < Duration::from_millis(500),
                "events stalled behind slow HTTP rereads: {:?}",
                start.elapsed()
            );
            drop(events_tx);
        };
        let both = async {
            tokio::join!(
                forward(
                    events,
                    every,
                    every,
                    read,
                    true,
                    reread,
                    lists_stand_in,
                    no_overview(),
                    no_overview(),
                    no_overview(),
                    (no_overview(), no_overview()),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, ()) = tokio::time::timeout(Duration::from_secs(2), both)
            .await
            .expect("forward must cancel hung tasks and exit promptly");
        assert!(matches!(forwarded, Ok(())));
    }

    fn secrets_event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-11-29T10:00:00Z".parse().unwrap(),
            kind: EventKind::SecretsUpdated {},
        }
    }

    fn empty_overview() -> helmsmith_protocol::secrets::SecretsOverview {
        serde_json::from_value(serde_json::json!({
            "file": {"state": "missing", "message": null},
            "providers": [], "plugins": [], "agent_env": [], "unused": []
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn a_secrets_event_is_followed_by_the_overview_the_reread_answers() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
                std::future::ready((n == 1).then(|| Action::SecretsLoaded(empty_overview())))
            }
        };
        let events = vec![secrets_event(1), event(2), secrets_event(3)];
        let sent = forwarded_with_triggers(
            events,
            true,
            |_, _| async { Reread::default() },
            reread_secrets,
            4,
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen, ["event 1", "secrets", "event 2", "event 3"]);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "one read per secrets event"
        );
    }

    async fn ticked<S, SFut>(
        statuses: usize,
        secrets_known: bool,
        reread_secrets: S,
    ) -> (Vec<Action>, usize)
    where
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
    {
        ticked_overviews(
            statuses,
            OverviewRead::new(reread_secrets, secrets_known),
            no_overview(),
            no_overview(),
        )
        .await
    }

    /// [`ticked`] with the three overviews' rereads given.
    async fn ticked_overviews<S, SFut, G, GFut, Q, QFut>(
        statuses: usize,
        secrets: OverviewRead<S>,
        sign_ins: OverviewRead<G>,
        programs: OverviewRead<Q>,
    ) -> (Vec<Action>, usize)
    where
        S: FnMut() -> SFut + Send + 'static,
        SFut: Future<Output = Option<Action>> + Send + 'static,
        G: FnMut() -> GFut + Send + 'static,
        GFut: Future<Output = Option<Action>> + Send + 'static,
        Q: FnMut() -> QFut + Send + 'static,
        QFut: Future<Output = Option<Action>> + Send + 'static,
    {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let reads = Arc::new(AtomicUsize::new(0));
        let read = {
            let reads = reads.clone();
            move || {
                reads.fetch_add(1, Ordering::SeqCst);
                async { Ok(status(1.0)) }
            }
        };
        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        let ui = async {
            let mut seen = Vec::new();
            while seen
                .iter()
                .filter(|action| matches!(action, Action::LimitsLoaded(_)))
                .count()
                < statuses
            {
                seen.push(rx.recv().await.expect("the link goes on"));
            }
            drop(events_tx);
            seen
        };
        let every = Duration::from_millis(10);
        let both = async {
            tokio::join!(
                forward(
                    events,
                    every,
                    every,
                    read,
                    true,
                    |_, _| async { Reread::default() },
                    lists_stand_in,
                    secrets,
                    sign_ins,
                    programs,
                    (no_overview(), no_overview()),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, mut seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the ticks sent the statuses");
        assert!(matches!(forwarded, Ok(())));
        while let Ok(action) = rx.try_recv() {
            seen.push(action);
        }
        (seen, reads.load(Ordering::SeqCst))
    }

    #[tokio::test]
    async fn an_overview_the_connect_could_not_read_is_read_again_with_the_status() {
        use crate::model::ShellModel;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let refused = async {
            Err(ClientError::Api {
                status: 500,
                code: "internal".into(),
                message: "the store failed".into(),
            })
        };
        let at_connect = read_at_connect(
            Duration::from_millis(20),
            refused,
            Action::SecretsLoaded,
            Action::SecretsUnknown,
        )
        .await;
        assert_eq!(at_connect, Action::SecretsUnknown);
        let known = matches!(at_connect, Action::SecretsLoaded(_));

        let calls = Arc::new(AtomicUsize::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Some(Action::SecretsLoaded(empty_overview())))
            }
        };
        let (sent, _) = ticked(4, known, reread_secrets).await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.contains(&"secrets".to_owned()), "{seen:?}");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "read again once: {seen:?}");
        let mut model = ShellModel::new();
        model.apply(Action::Snapshot {
            agents: Vec::new(),
            repos: Vec::new(),
            latest_seq: 0,
        });
        model.apply(at_connect);
        assert_eq!(model.secrets(), None);
        for action in sent {
            model.apply(action);
        }
        assert_eq!(model.secrets(), Some(&empty_overview()));

        let calls = Arc::new(AtomicUsize::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        let (sent, reads) = ticked(3, false, reread_secrets).await;
        assert!(reads >= 3, "{reads}");
        assert!(
            calls.load(Ordering::SeqCst) >= 1,
            "overview read while unknown"
        );
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.iter().all(|action| action == "status 1"), "{seen:?}");

        let calls = Arc::new(AtomicUsize::new(0));
        let reread_secrets = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked(3, true, reread_secrets).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    fn sign_ins_event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-12-07T10:00:00Z".parse().unwrap(),
            kind: EventKind::SignInsUpdated {},
        }
    }

    fn empty_sign_ins() -> helmsmith_protocol::sign_ins::SignInsOverview {
        helmsmith_protocol::sign_ins::SignInsOverview {
            interval_mins: Some(15),
            sign_ins: Vec::new(),
        }
    }

    /// A reread of the sign-ins that takes a moment, so events that come
    /// meanwhile find it running, and counts its calls.
    fn slow_sign_ins_reread(
        calls: &Arc<std::sync::atomic::AtomicUsize>,
    ) -> impl FnMut() -> futures::future::BoxFuture<'static, Option<Action>> + Send + 'static {
        use std::sync::atomic::Ordering;

        let calls = calls.clone();
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
            async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                Some(Action::SignInsLoaded(empty_sign_ins()))
            }
            .boxed()
        }
    }

    #[tokio::test]
    async fn a_sign_ins_event_reads_the_overview_again_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        // Three events in a row, the reread slower than all of them: the
        // reads run one at a time and the events that come meanwhile are
        // one more read, never three.
        let events = vec![sign_ins_event(1), sign_ins_event(2), sign_ins_event(3)];
        let sent = forwarded_with_overviews(
            events,
            true,
            |_, _| async { Reread::default() },
            no_overview(),
            OverviewRead::new(slow_sign_ins_reread(&calls), true),
            no_overview(),
            4,
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen[..3], ["event 1", "event 2", "event 3"], "{seen:?}");
        assert_eq!(seen[3], "sign-ins", "{seen:?}");
        let reads = calls.load(Ordering::SeqCst);
        assert!(
            (1..=2).contains(&reads),
            "{reads} reads for three events in a row"
        );
    }

    #[tokio::test]
    async fn while_the_sign_ins_are_unknown_a_limits_tick_reads_them_again() {
        use crate::model::ShellModel;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let unknown = Duration::from_millis(20);
        let at_connect = read_at_connect(
            unknown,
            std::future::pending(),
            Action::SignInsLoaded,
            Action::SignInsUnknown,
        )
        .await;
        assert_eq!(at_connect, Action::SignInsUnknown);
        let known = matches!(at_connect, Action::SignInsLoaded(_));
        assert!(!known);

        let calls = Arc::new(AtomicUsize::new(0));
        let reread = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Some(Action::SignInsLoaded(empty_sign_ins())))
            }
        };
        let (sent, _) = ticked_overviews(
            4,
            no_overview(),
            OverviewRead::new(reread, known),
            no_overview(),
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.contains(&"sign-ins".to_owned()), "{seen:?}");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "read again once, then known: {seen:?}"
        );
        let mut model = ShellModel::new();
        model.apply(at_connect);
        assert_eq!(model.sign_ins(), None);
        for action in sent {
            model.apply(action);
        }
        assert_eq!(model.sign_ins(), Some(&empty_sign_ins()));

        // A read that answers nothing leaves it unknown: every tick asks.
        let calls = Arc::new(AtomicUsize::new(0));
        let silent = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        let (sent, reads) = ticked_overviews(
            3,
            no_overview(),
            OverviewRead::new(silent, false),
            no_overview(),
        )
        .await;
        assert!(reads >= 3, "{reads}");
        assert!(calls.load(Ordering::SeqCst) >= 1, "read while unknown");
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.iter().all(|action| action == "status 1"), "{seen:?}");

        // Known: the ticks never ask.
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(
            3,
            no_overview(),
            OverviewRead::new(unasked, true),
            no_overview(),
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn an_overview_an_edit_read_is_known_to_the_ticks() {
        use std::sync::atomic::AtomicUsize;

        // The connect's read failed: the overview starts unknown.
        let known = Arc::new(AtomicBool::new(false));
        // An edit's read succeeds and sends the overview.
        let (tx, mut rx) = mpsc::channel(4);
        send_read(
            &tx,
            Duration::from_secs(10),
            "sign-ins overview",
            async { Ok(empty_sign_ins()) },
            Action::SignInsLoaded,
            &known,
        )
        .await;
        assert_eq!(
            rx.try_recv().ok(),
            Some(Action::SignInsLoaded(empty_sign_ins()))
        );
        // The next limits ticks read nothing.
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(
            3,
            no_overview(),
            OverviewRead::shared(unasked, Arc::clone(&known)),
            no_overview(),
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0, "reread a known overview");
    }

    fn programs_event(seq: u64) -> Event {
        Event {
            seq,
            at: "2026-12-08T10:00:00Z".parse().unwrap(),
            kind: EventKind::ProgramsUpdated {},
        }
    }

    fn empty_programs() -> ProgramsStatus {
        serde_json::from_value(serde_json::json!({
            "programs": [],
            "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
        }))
        .unwrap()
    }

    /// [`slow_sign_ins_reread`]'s twin for the programs status: a moment
    /// long, counting its calls.
    fn slow_programs_reread(
        calls: &Arc<std::sync::atomic::AtomicUsize>,
    ) -> impl FnMut() -> futures::future::BoxFuture<'static, Option<Action>> + Send + 'static {
        use std::sync::atomic::Ordering;

        let calls = calls.clone();
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
            async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                Some(Action::ProgramsLoaded(empty_programs()))
            }
            .boxed()
        }
    }

    #[tokio::test]
    async fn queue_groups_are_read_at_connect_and_on_their_event() {
        use helmsmith_protocol::queue::QueueGroups;
        use std::sync::atomic::{AtomicUsize, Ordering};

        // At connect: the read's answer is sent, and an answer (or an older daemon's)
        // is known; a failed read is not, and the ticks read it again.
        let at_connect = read_at_connect(
            Duration::from_millis(20),
            async { Ok::<_, ClientError>(QueueGroups::default()) },
            Action::QueueGroupsLoaded,
            Action::QueueGroupsUnknown,
        )
        .await;
        assert_eq!(
            at_connect,
            Action::QueueGroupsLoaded(QueueGroups::default())
        );
        assert!(queue_groups_answered(&at_connect));
        assert!(queue_groups_answered(&Action::QueueGroupsOlder));
        assert!(!queue_groups_answered(&Action::QueueGroupsUnknown));
        // Each `queue_groups_updated` reads them again.
        let calls = Arc::new(AtomicUsize::new(0));
        let reread = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Some(Action::QueueGroupsLoaded(QueueGroups::default())))
            }
        };
        let event = Event {
            seq: 1,
            at: "2026-12-22T10:00:00Z".parse().unwrap(),
            kind: EventKind::QueueGroupsUpdated {},
        };
        let (tx, mut rx) = mpsc::channel(16);
        let (events_tx, events) =
            futures::channel::mpsc::unbounded::<Result<Event, EventStreamError>>();
        events_tx.unbounded_send(Ok(event)).unwrap();
        let ui = async {
            let mut seen = Vec::new();
            while seen.len() < 2 {
                seen.push(short(&rx.recv().await.expect("the link goes on")));
            }
            drop(events_tx);
            seen
        };
        let hour = Duration::from_secs(3600);
        let both = async {
            tokio::join!(
                forward(
                    events,
                    hour,
                    hour,
                    || async { Ok(status(1.0)) },
                    true,
                    |_, _| async { Reread::default() },
                    lists_stand_in,
                    no_overview(),
                    no_overview(),
                    no_overview(),
                    (no_overview(), OverviewRead::new(reread, true)),
                    &tx,
                ),
                ui
            )
        };
        let (forwarded, seen) = tokio::time::timeout(Duration::from_secs(10), both)
            .await
            .expect("the forwarding ends with the stream");
        assert!(matches!(forwarded, Ok(())));
        assert_eq!(seen, ["event 1", "queue groups"]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_programs_event_reads_the_status_again_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let events = vec![programs_event(1), programs_event(2), programs_event(3)];
        let sent = forwarded_with_overviews(
            events,
            true,
            |_, _| async { Reread::default() },
            no_overview(),
            no_overview(),
            OverviewRead::new(slow_programs_reread(&calls), true),
            4,
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert_eq!(seen[..3], ["event 1", "event 2", "event 3"], "{seen:?}");
        assert_eq!(seen[3], "programs", "{seen:?}");
        let reads = calls.load(Ordering::SeqCst);
        assert!(
            (1..=2).contains(&reads),
            "{reads} reads for three events in a row"
        );
    }

    #[tokio::test]
    async fn while_the_programs_are_unknown_a_limits_tick_reads_them_again() {
        use crate::model::ShellModel;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let at_connect = read_at_connect(
            Duration::from_millis(20),
            std::future::pending(),
            Action::ProgramsLoaded,
            Action::ProgramsUnknown,
        )
        .await;
        assert_eq!(at_connect, Action::ProgramsUnknown);
        let calls = Arc::new(AtomicUsize::new(0));
        let reread = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Some(Action::ProgramsLoaded(empty_programs())))
            }
        };
        let (sent, _) = ticked_overviews(
            4,
            no_overview(),
            no_overview(),
            OverviewRead::new(reread, false),
        )
        .await;
        let seen: Vec<String> = sent.iter().map(short).collect();
        assert!(seen.contains(&"programs".to_owned()), "{seen:?}");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "read again once, then known: {seen:?}"
        );
        let mut model = ShellModel::new();
        model.apply(at_connect);
        assert_eq!(model.programs(), None);
        for action in sent {
            model.apply(action);
        }
        assert_eq!(model.programs(), Some(&empty_programs()));
        // Known: the ticks never ask.
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(
            3,
            no_overview(),
            no_overview(),
            OverviewRead::new(unasked, true),
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_program_command_s_answer_is_sent_and_known_to_the_ticks() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let known = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = mpsc::channel(4);
        // A stand-in for a programs command's answer, which marks the status
        // known and sends it (`link_programs_daemon`'s Try again pins the
        // real one).
        known.store(true, Ordering::Release);
        let _ = tx.send(Action::ProgramsLoaded(empty_programs())).await;
        let answered = empty_programs();
        assert_eq!(answered, empty_programs());
        assert_eq!(
            rx.try_recv().ok(),
            Some(Action::ProgramsLoaded(empty_programs()))
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let unasked = {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(None)
            }
        };
        ticked_overviews(
            3,
            no_overview(),
            no_overview(),
            OverviewRead::shared(unasked, Arc::clone(&known)),
        )
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    // The flag a reread ticks on is the connection's own, the one its commands
    // set too: a later change cannot hand the ticks another flag.
    #[test]
    fn a_reread_ticks_on_the_flag_the_connection_holds() {
        use helmsmith_protocol::daemon::{DaemonInfo, DaemonToken};

        let info = DaemonInfo {
            pid: 0,
            port: 1,
            token: DaemonToken::new("a2-stand-in-token"),
            version: "0.0.0".into(),
            tls: None,
        };
        let live = Live {
            client: Client::new(&info),
            endpoint: Endpoint {
                port: 1,
                token: DaemonToken::new("a2-stand-in-token"),
            },
            lost: None,
            secrets_known: Arc::new(AtomicBool::new(false)),
            sign_ins_known: Arc::new(AtomicBool::new(false)),
            programs_known: Arc::new(AtomicBool::new(false)),
            skill_packs_known: Arc::new(AtomicBool::new(false)),
            queue_groups_known: Arc::new(AtomicBool::new(false)),
        };
        let secrets = live.secrets_read(|| std::future::ready(None::<Action>));
        let sign_ins = live.sign_ins_read(|| std::future::ready(None::<Action>));
        let programs = live.programs_read(|| std::future::ready(None::<Action>));
        assert!(Arc::ptr_eq(&secrets.known, &live.secrets_known));
        assert!(Arc::ptr_eq(&sign_ins.known, &live.sign_ins_known));
        assert!(Arc::ptr_eq(&programs.known, &live.programs_known));
        assert!(!Arc::ptr_eq(&secrets.known, &sign_ins.known));
        assert!(!Arc::ptr_eq(&programs.known, &sign_ins.known));
    }

    /// A command that started on one connection and answers after the next
    /// connect marks only its own connection's overview known.
    #[tokio::test]
    async fn a_command_of_an_old_connection_does_not_mark_the_new_one_known() {
        use helmsmith_protocol::daemon::{DaemonInfo, DaemonToken};

        let shared = Arc::new(Shared::default());
        let (tx, _rx) = mpsc::channel(4);
        let cmd = Runner {
            shared: Arc::clone(&shared),
            handle: Handle::current(),
            tx,
        };
        let info = DaemonInfo {
            pid: 0,
            port: 1,
            token: DaemonToken::new("a2-stand-in-token"),
            version: "0.0.0".into(),
            tls: None,
        };
        let connect = |secrets_known: bool, sign_ins_known: bool, programs_known: bool| {
            *lock(&shared.connected) = Some(Live {
                client: Client::new(&info),
                endpoint: Endpoint {
                    port: 1,
                    token: DaemonToken::new("a2-stand-in-token"),
                },
                lost: None,
                secrets_known: Arc::new(AtomicBool::new(secrets_known)),
                sign_ins_known: Arc::new(AtomicBool::new(sign_ins_known)),
                programs_known: Arc::new(AtomicBool::new(programs_known)),
                skill_packs_known: Arc::new(AtomicBool::new(false)),
                queue_groups_known: Arc::new(AtomicBool::new(false)),
            });
        };
        // A command starts on connection A and holds its read.
        connect(true, true, true);
        let (held_secrets, held_sign_ins, held_programs) = (
            cmd.known(Known::Secrets),
            cmd.known(Known::SignIns),
            cmd.known(Known::Programs),
        );
        // Connection B's connect read failed: every overview starts unknown.
        connect(false, false, false);
        // The held reads answer: they mark A's flags, which are gone.
        held_secrets.store(true, Ordering::Release);
        held_sign_ins.store(true, Ordering::Release);
        held_programs.store(true, Ordering::Release);
        // The ticks of B still reread all three.
        assert!(!cmd.known(Known::Secrets).load(Ordering::Acquire));
        assert!(!cmd.known(Known::SignIns).load(Ordering::Acquire));
        assert!(!cmd.known(Known::Programs).load(Ordering::Acquire));
        // A command of B marks B's.
        cmd.known(Known::SignIns).store(true, Ordering::Release);
        assert!(cmd.known(Known::SignIns).load(Ordering::Acquire));
        cmd.known(Known::Programs).store(true, Ordering::Release);
        assert!(cmd.known(Known::Programs).load(Ordering::Acquire));
        // Not connected: a throwaway flag, shared with nothing.
        *lock(&shared.connected) = None;
        cmd.known(Known::SignIns).store(true, Ordering::Release);
        cmd.known(Known::Programs).store(true, Ordering::Release);
        connect(false, false, false);
        assert!(!cmd.known(Known::SignIns).load(Ordering::Acquire));
        assert!(!cmd.known(Known::Programs).load(Ordering::Acquire));
    }
}
