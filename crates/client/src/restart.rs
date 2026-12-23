//! Restarting an older local daemon after an update. A daemon of an older
//! build is stopped and this build's started, with no question when nothing
//! works in it (no agent's turn and no other work in flight), with one
//! otherwise; a daemon of a newer build is never stopped. One call stops a
//! daemon at most once: a mismatch left after its restart is answered, never
//! restarted again.

use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use helmsmith_protocol::daemon::{DaemonVersion, Health};

use crate::ensure::{
    ensure_daemon_with, running_daemon, running_health, stop_daemon, EnsureError, SpawnOptions,
};
use crate::Client;

/// How long an older daemon is given to stop.
pub const RESTART_STOP_WITHIN: Duration = Duration::from_secs(20);

/// A running daemon's build against this one's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildOrder {
    Older,
    Newer,
    /// The same version and protocol (another schema hash), or a version
    /// that does not read: no order.
    Unknown,
}

/// A version's `MAJOR.MINOR.PATCH`, a pre-release or build part left out;
/// `None` when it does not read.
fn core_of(version: &str) -> Option<[u64; 3]> {
    let core = version
        .find(['-', '+'])
        .map_or(version, |at| &version[..at]);
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let major = parts.next()??;
    let minor = parts.next()??;
    let patch = parts.next()??;
    if parts.next().is_some() {
        return None;
    }
    Some([major, minor, patch])
}

/// `running` against this build's: a lower protocol is `Older`, a higher
/// `Newer`; with the same, the order of the versions; the same version and
/// protocol, or a version that does not read, is `Unknown`.
pub fn build_order(running: &Health, expected_version: &str) -> BuildOrder {
    use std::cmp::Ordering as O;
    match running.protocol.cmp(&helmsmith_protocol::PROTOCOL) {
        O::Less => return BuildOrder::Older,
        O::Greater => return BuildOrder::Newer,
        O::Equal => {}
    }
    let (Some(theirs), Some(ours)) = (core_of(&running.version), core_of(expected_version)) else {
        return BuildOrder::Unknown;
    };
    match theirs.cmp(&ours) {
        O::Less => BuildOrder::Older,
        O::Greater => BuildOrder::Newer,
        O::Equal => BuildOrder::Unknown,
    }
}

/// The same version, `PROTOCOL` and wire schema hash as this build: what
/// `ensure` accepts as this build (a daemon that reports no hash is taken as
/// this build's, as `ensure` takes it).
pub fn same_build(running: &Health, expected_version: &str) -> bool {
    running.version == expected_version
        && running.protocol == helmsmith_protocol::PROTOCOL
        && running
            .schema_hash
            .as_deref()
            .is_none_or(|hash| hash == helmsmith_protocol::WIRE_SCHEMA_HASH)
}

/// What a call may do about a mismatch; the app's link keeps it between its
/// attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartOlder {
    /// Restart an older daemon when nothing works in it; otherwise ask.
    IfIdle,
    /// The person said Restart: restart an older or unknown daemon whatever
    /// works in it.
    Confirmed,
    /// A restart was made already: any mismatch is answered, never restarted.
    Never,
}

/// Whether a home's routines' login item is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginItemState {
    Off,
    On,
}

/// The routines' login item of a home.
#[async_trait]
pub trait LoginItem: Send + Sync {
    fn state(&self, home: &Path) -> LoginItemState;
    /// Starts the stopped job's new binary and waits until its daemon is
    /// ready, or answers why not.
    async fn start_stopped(&self, home: &Path) -> Result<(), EnsureError>;
}

/// No login item: always off.
pub struct NoLoginItem;

#[async_trait]
impl LoginItem for NoLoginItem {
    fn state(&self, _home: &Path) -> LoginItemState {
        LoginItemState::Off
    }

    async fn start_stopped(&self, _home: &Path) -> Result<(), EnsureError> {
        Err(EnsureError::DaemonDidNotStop)
    }
}

/// How a daemon on a home is stopped.
#[async_trait]
pub trait DaemonStop: Send + Sync {
    async fn stop(&self, home: &Path, within: Duration) -> Result<(), EnsureError>;
}

/// [`stop_daemon`]: its token proved, SIGTERM, never SIGKILL.
pub struct SignalStop;

#[async_trait]
impl DaemonStop for SignalStop {
    async fn stop(&self, home: &Path, within: Duration) -> Result<(), EnsureError> {
        stop_daemon(home, within).await
    }
}

/// How a restart stops a daemon and starts the next.
pub struct RestartParts<'a> {
    pub stop: &'a dyn DaemonStop,
    pub login_item: &'a dyn LoginItem,
}

/// A client, and whether a daemon was restarted to give it.
pub struct Ensured {
    pub client: Client,
    pub restarted: bool,
}

/// A failed stop's cause, as a restart's sentence says it: never "Quit it".
pub(crate) fn stop_cause(source: &EnsureError) -> String {
    match source {
        EnsureError::DaemonDidNotStop => "the daemon on this home did not stop".to_owned(),
        other => other.to_string(),
    }
}

/// What a mismatch's error says runs.
fn mismatch_of(e: &EnsureError) -> Option<String> {
    match e {
        EnsureError::VersionMismatch { running, .. } => Some(running.clone()),
        EnsureError::ProtocolMismatch {
            version, running, ..
        } => Some(format!("{version} (protocol {running})")),
        _ => None,
    }
}

/// [`ensure_daemon_with`], and on a mismatch, the running daemon's health,
/// its identity proved, then:
/// - a version that is not one: the mismatch, of an unknown version, nothing
///   stopped;
/// - newer: [`EnsureError::NewerDaemon`], nothing stopped, whatever `restart`
///   says;
/// - `Never`: [`EnsureError::StillMismatched`], nothing stopped;
/// - older with nothing working (no agent running and `busy` 0), or
///   `Confirmed` (older or unknown): `parts.stop`; a stop that fails is
///   [`EnsureError::RestartStopFailed`] and nothing more is tried. Then the
///   start: with the login item off, [`ensure_daemon_with`]; on, its
///   `start_stopped`, then [`running_daemon`], and only if either fails
///   [`ensure_daemon_with`]. A start that still fails is
///   [`EnsureError::RestartStartFailed`]; a mismatch after the restart is
///   [`EnsureError::StillMismatched`], never a second restart;
/// - otherwise [`EnsureError::RestartAsked`], nothing stopped.
///
/// # Errors
/// As above, and [`ensure_daemon_with`]'s own.
pub async fn ensure_daemon_restarting(
    home: &Path,
    daemon_bin: &Path,
    expected_version: &str,
    options: &SpawnOptions,
    restart: RestartOlder,
    parts: RestartParts<'_>,
) -> Result<Ensured, EnsureError> {
    let mismatch = match ensure_daemon_with(home, daemon_bin, expected_version, options).await {
        Ok(client) => {
            return Ok(Ensured {
                client,
                restarted: false,
            })
        }
        Err(e) if mismatch_of(&e).is_some() => e,
        Err(e) => return Err(e),
    };
    let Some(health) = running_health(home).await? else {
        return Err(mismatch);
    };
    // A daemon whose health says no version is answered as the mismatch of
    // an unknown version: never asked about nor stopped, and nothing of its
    // text reaches a sentence or a log line.
    if !DaemonVersion::is_version(&health.version) {
        return Err(mismatch);
    }
    let running = health.version.clone();
    let order = build_order(&health, expected_version);
    if order == BuildOrder::Newer {
        return Err(EnsureError::NewerDaemon { running });
    }
    if restart == RestartOlder::Never {
        return Err(EnsureError::StillMismatched {
            running,
            expected: expected_version.to_owned(),
        });
    }
    let idle = health.running_agents == 0 && health.busy == Some(0);
    let go = restart == RestartOlder::Confirmed || (order == BuildOrder::Older && idle);
    if !go {
        return Err(EnsureError::RestartAsked {
            running,
            running_agents: health.running_agents,
            busy: health.busy,
            order,
        });
    }
    if let Err(source) = parts.stop.stop(home, RESTART_STOP_WITHIN).await {
        return Err(EnsureError::RestartStopFailed {
            source: Box::new(source),
        });
    }
    let started = start_after_stop(home, daemon_bin, expected_version, options, &parts).await;
    match started {
        Ok(client) => Ok(Ensured {
            client,
            restarted: true,
        }),
        Err(e) => match mismatch_of(&e) {
            Some(running) => Err(EnsureError::StillMismatched {
                running,
                expected: expected_version.to_owned(),
            }),
            None => Err(EnsureError::RestartStartFailed {
                source: Box::new(e),
            }),
        },
    }
}

/// This build's daemon started after the older one stopped: by the login
/// item when it is on (falling back once to the app's normal start), else by
/// the app's normal start.
async fn start_after_stop(
    home: &Path,
    daemon_bin: &Path,
    expected_version: &str,
    options: &SpawnOptions,
    parts: &RestartParts<'_>,
) -> Result<Client, EnsureError> {
    if parts.login_item.state(home) == LoginItemState::On
        && parts.login_item.start_stopped(home).await.is_ok()
    {
        match running_daemon(home, expected_version).await {
            Ok(Some(client)) => return Ok(client),
            Err(e) if mismatch_of(&e).is_some() => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    ensure_daemon_with(home, daemon_bin, expected_version, options).await
}

/// What a person was asked before a restart of this computer's daemon, and
/// agreed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalAsk {
    /// Nothing ran: only this build's daemon is started.
    StartOnly,
    /// A daemon of this very build: a plain stop and start.
    SameBuild,
    /// An older build, or another build at this version.
    OtherBuild,
    /// A daemon that did not answer.
    Silent,
}

/// A person's Restart of this computer's daemon, of what they were `asked`
/// about, its health read again at the press. Nothing is stopped unless what
/// runs now is what the question said:
/// - nothing holds the home: this build's daemon is started; `Ok(false)`;
/// - a newer daemon: [`EnsureError::NewerDaemon`], nothing stopped;
/// - asked `StartOnly` (nothing ran) and a daemon holds the home now, asked
///   `Silent` and it answers now, or asked `SameBuild` and it is another
///   build now: [`EnsureError::NotAsAsked`], nothing stopped;
/// - asked `SameBuild`, and it is this build: a plain stop and start;
///   `Ok(true)`;
/// - asked `OtherBuild`, and it is this build now: `Ok(false)`, nothing
///   stopped; another build: [`ensure_daemon_restarting`] with `Confirmed`;
/// - asked `Silent`, and it still does not answer: stopped (never when its
///   lockfile names a newer version, or none that reads) and started.
///
/// A stop that fails is [`EnsureError::RestartStopFailed`] and nothing more
/// is tried; a start that fails after it is
/// [`EnsureError::RestartStartFailed`]; a mismatch after the start is
/// [`EnsureError::StillMismatched`].
///
/// # Errors
/// As above, and [`ensure_daemon_with`]'s own.
pub async fn restart_local(
    home: &Path,
    daemon_bin: &Path,
    expected_version: &str,
    options: &SpawnOptions,
    parts: RestartParts<'_>,
    asked: LocalAsk,
) -> Result<bool, EnsureError> {
    use crate::ensure::LocalHealth;
    let now = crate::ensure::local_health(home).await?;
    if let LocalHealth::Answers(health) = &now {
        if build_order(health, expected_version) == BuildOrder::Newer {
            return Err(EnsureError::NewerDaemon {
                running: health.version.clone(),
            });
        }
    }
    match (asked, &now) {
        (_, LocalHealth::Free) => {
            ensure_daemon_with(home, daemon_bin, expected_version, options).await?;
            return Ok(false);
        }
        (LocalAsk::StartOnly, _) | (LocalAsk::Silent, LocalHealth::Answers(_)) => {
            return Err(EnsureError::NotAsAsked);
        }
        (LocalAsk::SameBuild, LocalHealth::Answers(h)) if same_build(h, expected_version) => {}
        (LocalAsk::SameBuild, _) | (LocalAsk::OtherBuild, LocalHealth::Silent { .. }) => {
            return Err(EnsureError::NotAsAsked);
        }
        (LocalAsk::OtherBuild, LocalHealth::Answers(h)) if same_build(h, expected_version) => {
            return Ok(false);
        }
        (LocalAsk::OtherBuild, LocalHealth::Answers(_)) => {
            let ensured = ensure_daemon_restarting(
                home,
                daemon_bin,
                expected_version,
                options,
                RestartOlder::Confirmed,
                parts,
            )
            .await?;
            return Ok(ensured.restarted);
        }
        (LocalAsk::Silent, LocalHealth::Silent { version }) => {
            let newer_or_unread = match (core_of(version), core_of(expected_version)) {
                (Some(theirs), Some(ours)) => theirs > ours,
                _ => true,
            };
            if newer_or_unread {
                return Err(EnsureError::NotAsAsked);
            }
        }
    }
    if let Err(source) = parts.stop.stop(home, RESTART_STOP_WITHIN).await {
        return Err(EnsureError::RestartStopFailed {
            source: Box::new(source),
        });
    }
    match start_after_stop(home, daemon_bin, expected_version, options, &parts).await {
        Ok(_) => Ok(true),
        Err(e) => match mismatch_of(&e) {
            Some(running) => Err(EnsureError::StillMismatched {
                running,
                expected: expected_version.to_owned(),
            }),
            None => Err(EnsureError::RestartStartFailed {
                source: Box::new(e),
            }),
        },
    }
}
