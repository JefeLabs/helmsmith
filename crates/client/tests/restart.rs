//! Restarting an older local daemon: the decision over impostors that hold a
//! home and answer health as a daemon of another build would (a fake stop and
//! a fake login item; the daemon binary given does not exist, so a spawn
//! shows as "could not start"), and one restart of the real daemon.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use fs2::FileExt;
use helmsmith_client::restart::RESTART_STOP_WITHIN;
use helmsmith_client::{
    build_order, ensure_daemon_restarting, BuildOrder, DaemonStop, EnsureError, LoginItem,
    LoginItemState, NoLoginItem, RestartOlder, RestartParts, SignalStop, SpawnOptions,
};
use helmsmith_protocol::daemon::{lockfile_path, read_lockfile, DaemonInfo, Health};
use helmsmith_protocol::{PROTOCOL, VERSION, WIRE_SCHEMA_HASH};
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use common::{daemon_bin, ensure_ready, fake_claude, no_agy_or_codex, TestHome};

const TOKEN: &str = "token";

async fn read_head(socket: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match socket.read(&mut buf).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    Some(String::from_utf8_lossy(&head).into_owned())
}

fn response(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// A daemon's health of `version` and `protocol`, its schema `hash`, with
/// `agents` running and `busy` work in flight (no key for `None`).
fn health(version: &str, protocol: u32, hash: &str, agents: usize, busy: Option<usize>) -> Value {
    let mut h = json!({
        "version": version, "protocol": protocol, "schema_hash": hash,
        "pid": std::process::id(), "running_agents": agents, "ws_clients": 0,
    });
    if let Some(busy) = busy {
        h["busy"] = json!(busy);
    }
    h
}

/// An impostor holding `home`: its lock taken, its lockfile written, and a
/// port that proves the token and answers `health`. Its lock guard holds the
/// home until dropped.
async fn impostor(home: &Path, health: Value) -> std::fs::File {
    let lock_path = home.join("run").join("daemon.lock");
    std::fs::create_dir_all(lock_path.parent().unwrap_or(home))
        .unwrap_or_else(|e| panic!("makes run/: {e}"));
    let guard = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap_or_else(|e| panic!("opens the lock: {e}"));
    guard
        .lock_exclusive()
        .unwrap_or_else(|e| panic!("locks: {e}"));
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("binds: {e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("a port: {e}"))
        .port();
    let body = health.to_string();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let Some(head) = read_head(&mut socket).await else {
                continue;
            };
            let target = head
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("")
                .to_owned();
            let answer = if let Some(nonce) = target.strip_prefix("/v1/identify?nonce=") {
                let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(TOKEN.as_bytes()) else {
                    continue;
                };
                mac.update(nonce.as_bytes());
                let hex: String = mac
                    .finalize()
                    .into_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                response(&json!({ "pid": std::process::id(), "hmac": hex }).to_string())
            } else {
                response(&body)
            };
            let _ = socket.write_all(answer.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    let info = DaemonInfo {
        pid: std::process::id(),
        port,
        token: TOKEN.into(),
        version: VERSION.into(),
        tls: None,
    };
    let path = lockfile_path(home);
    std::fs::write(&path, serde_json::to_vec(&info).unwrap_or_default())
        .unwrap_or_else(|e| panic!("writes the lockfile: {e}"));
    guard
}

/// A stop that frees the impostor's home (drops its lock guard), or answers
/// `fail`, or brings up `then` in the freed home; each call counted.
struct FakeStop {
    calls: AtomicUsize,
    guard: Mutex<Option<std::fs::File>>,
    fail: bool,
    then: Option<Value>,
    kept: Mutex<Vec<std::fs::File>>,
}

impl FakeStop {
    fn new(guard: std::fs::File) -> FakeStop {
        FakeStop {
            calls: AtomicUsize::new(0),
            guard: Mutex::new(Some(guard)),
            fail: false,
            then: None,
            kept: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl DaemonStop for FakeStop {
    async fn stop(&self, home: &Path, within: Duration) -> Result<(), EnsureError> {
        assert_eq!(within, RESTART_STOP_WITHIN);
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Err(EnsureError::DaemonDidNotStop);
        }
        drop(self.guard.lock().unwrap_or_else(|e| e.into_inner()).take());
        // A stopped daemon removes its lockfile as it exits. (A process
        // another test forks at this moment can still hold the lock's file
        // description until it execs.)
        let _ = std::fs::remove_file(lockfile_path(home));
        if let Some(next) = &self.then {
            let guard = impostor(home, next.clone()).await;
            self.kept
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(guard);
        }
        Ok(())
    }
}

/// A login item in `state`; its start brings up `bring_up` in the home, or
/// fails.
struct FakeItem {
    state: LoginItemState,
    starts: AtomicUsize,
    bring_up: Option<Value>,
    kept: Mutex<Vec<std::fs::File>>,
}

impl FakeItem {
    fn new(state: LoginItemState, bring_up: Option<Value>) -> FakeItem {
        FakeItem {
            state,
            starts: AtomicUsize::new(0),
            bring_up,
            kept: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl LoginItem for FakeItem {
    fn state(&self, _home: &Path) -> LoginItemState {
        self.state
    }

    async fn start_stopped(&self, home: &Path) -> Result<(), EnsureError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let Some(health) = &self.bring_up else {
            return Err(EnsureError::DaemonDidNotStop);
        };
        let guard = impostor(home, health.clone()).await;
        self.kept
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(guard);
        Ok(())
    }
}

fn missing_bin(home: &TestHome) -> PathBuf {
    home.path().join("no-such-helmsmithd")
}

async fn restart(
    home: &TestHome,
    restart: RestartOlder,
    stop: &FakeStop,
    item: &dyn LoginItem,
) -> Result<helmsmith_client::Ensured, EnsureError> {
    let parts = RestartParts {
        stop,
        login_item: item,
    };
    tokio::time::timeout(
        Duration::from_secs(60),
        ensure_daemon_restarting(
            home.path(),
            &missing_bin(home),
            VERSION,
            &SpawnOptions::default(),
            restart,
            parts,
        ),
    )
    .await
    .unwrap_or_else(|_| panic!("the call ended"))
}

fn older(agents: usize, busy: Option<usize>) -> Value {
    health(VERSION, PROTOCOL - 1, WIRE_SCHEMA_HASH, agents, busy)
}

fn could_not_start(e: &EnsureError) -> bool {
    match e {
        EnsureError::RestartStartFailed { source } => {
            matches!(
                **source,
                EnsureError::Io {
                    what: "could not start",
                    ..
                }
            )
        }
        _ => false,
    }
}

fn health_of(v: Value) -> Health {
    serde_json::from_value(v).unwrap_or_else(|e| panic!("a health: {e}"))
}

#[test]
fn build_order_reads_protocol_then_version() {
    let at = |version: &str, protocol: u32| {
        build_order(
            &health_of(health(version, protocol, WIRE_SCHEMA_HASH, 0, None)),
            "0.1.0",
        )
    };
    assert_eq!(at("0.1.0", PROTOCOL - 1), BuildOrder::Older);
    assert_eq!(at("0.1.0", PROTOCOL + 1), BuildOrder::Newer);
    assert_eq!(at("0.0.1", PROTOCOL), BuildOrder::Older);
    assert_eq!(at("9.9.9", PROTOCOL), BuildOrder::Newer);
    assert_eq!(at("0.1.0", PROTOCOL), BuildOrder::Unknown);
    assert_eq!(at("not a version", PROTOCOL), BuildOrder::Unknown);
}

#[test]
fn a_health_without_busy_reads_none() {
    let read = health_of(health(VERSION, PROTOCOL, WIRE_SCHEMA_HASH, 0, None));
    assert_eq!(read.busy, None);
    let written = serde_json::to_value(&read).unwrap_or_default();
    assert!(written.get("busy").is_none(), "no key written: {written}");
}

#[tokio::test]
async fn an_older_idle_daemon_is_stopped_then_spawned() {
    let home = TestHome::new();
    let stop = FakeStop::new(impostor(home.path(), older(0, Some(0))).await);
    let item = FakeItem::new(LoginItemState::Off, None);
    let err = restart(&home, RestartOlder::IfIdle, &stop, &item)
        .await
        .err()
        .unwrap_or_else(|| panic!("no daemon could start"));
    assert!(could_not_start(&err), "{err:?}");
    assert_eq!((stop.calls(), item.starts.load(Ordering::SeqCst)), (1, 0));
}

#[tokio::test]
async fn with_the_login_item_on_it_is_started_by_the_item() {
    let home = TestHome::new();
    let stop = FakeStop::new(impostor(home.path(), older(0, Some(0))).await);
    let this = health(VERSION, PROTOCOL, WIRE_SCHEMA_HASH, 0, Some(0));
    let item = FakeItem::new(LoginItemState::On, Some(this));
    let ensured = restart(&home, RestartOlder::IfIdle, &stop, &item)
        .await
        .unwrap_or_else(|e| panic!("restarted: {e:?}"));
    assert!(ensured.restarted);
    assert_eq!((stop.calls(), item.starts.load(Ordering::SeqCst)), (1, 1));
}

#[tokio::test]
async fn a_failed_item_start_falls_back_to_a_spawn() {
    let home = TestHome::new();
    let stop = FakeStop::new(impostor(home.path(), older(0, Some(0))).await);
    let item = FakeItem::new(LoginItemState::On, None);
    let err = restart(&home, RestartOlder::IfIdle, &stop, &item)
        .await
        .err()
        .unwrap_or_else(|| panic!("no daemon could start"));
    assert!(could_not_start(&err), "{err:?}");
    assert_eq!((stop.calls(), item.starts.load(Ordering::SeqCst)), (1, 1));
}

#[tokio::test]
async fn an_older_daemon_with_agents_working_is_not_stopped_unasked() {
    let home = TestHome::new();
    let stop = FakeStop::new(impostor(home.path(), older(2, Some(0))).await);
    match restart(&home, RestartOlder::IfIdle, &stop, &NoLoginItem).await {
        Err(EnsureError::RestartAsked {
            running_agents: 2,
            order: BuildOrder::Older,
            ..
        }) => {}
        other => panic!("expected the question: {:?}", other.err()),
    }
    assert_eq!(stop.calls(), 0);
    let _ = restart(&home, RestartOlder::Confirmed, &stop, &NoLoginItem).await;
    assert_eq!(stop.calls(), 1);
}

#[tokio::test]
async fn an_older_daemon_with_other_work_is_not_stopped_unasked() {
    for busy in [Some(1), None] {
        let home = TestHome::new();
        let stop = FakeStop::new(impostor(home.path(), older(0, busy)).await);
        match restart(&home, RestartOlder::IfIdle, &stop, &NoLoginItem).await {
            Err(EnsureError::RestartAsked { busy: asked, .. }) => assert_eq!(asked, busy),
            other => panic!("expected the question: {:?}", other.err()),
        }
        assert_eq!(stop.calls(), 0);
    }
}

#[tokio::test]
async fn a_newer_daemon_is_never_stopped() {
    let home = TestHome::new();
    let newer = health(VERSION, PROTOCOL + 1, WIRE_SCHEMA_HASH, 0, Some(0));
    let stop = FakeStop::new(impostor(home.path(), newer).await);
    for asked in [
        RestartOlder::IfIdle,
        RestartOlder::Confirmed,
        RestartOlder::Never,
    ] {
        assert!(matches!(
            restart(&home, asked, &stop, &NoLoginItem).await,
            Err(EnsureError::NewerDaemon { .. })
        ));
    }
    assert_eq!(stop.calls(), 0);
}

#[tokio::test]
async fn another_schema_hash_always_asks() {
    let home = TestHome::new();
    let other = health(VERSION, PROTOCOL, "0123456789abcdef", 0, Some(0));
    let stop = FakeStop::new(impostor(home.path(), other).await);
    match restart(&home, RestartOlder::IfIdle, &stop, &NoLoginItem).await {
        Err(EnsureError::RestartAsked {
            order: BuildOrder::Unknown,
            ..
        }) => {}
        other => panic!("expected the question: {:?}", other.err()),
    }
    assert_eq!(stop.calls(), 0);
    let _ = restart(&home, RestartOlder::Confirmed, &stop, &NoLoginItem).await;
    assert_eq!(stop.calls(), 1);
}

#[tokio::test]
async fn a_daemon_that_says_no_version_is_never_asked_about_or_stopped() {
    // What its health says is not a version: no question, no stop, and
    // nothing of its text, whatever the link was told.
    let home = TestHome::new();
    let hostile = "9.9.9-hostile\u{1b}[31m\u{202E}\nhelmsmithd 9.9.9 protocol 99";
    let other = health(hostile, PROTOCOL, WIRE_SCHEMA_HASH, 0, None);
    let stop = FakeStop::new(impostor(home.path(), other).await);
    for asked in [
        RestartOlder::IfIdle,
        RestartOlder::Confirmed,
        RestartOlder::Never,
    ] {
        match restart(&home, asked, &stop, &NoLoginItem).await {
            Err(EnsureError::VersionMismatch { running, .. }) => {
                assert_eq!(running, helmsmith_client::UNKNOWN_VERSION);
            }
            other => panic!(
                "expected a mismatch of an unknown version: {asked:?}, {}",
                other.is_ok()
            ),
        }
    }
    assert_eq!(stop.calls(), 0);
}

#[tokio::test]
async fn a_mismatch_after_a_restart_is_never_restarted_again() {
    let home = TestHome::new();
    let mut stop = FakeStop::new(impostor(home.path(), older(2, Some(0))).await);
    stop.then = Some(older(0, Some(0)));
    assert!(matches!(
        restart(&home, RestartOlder::Confirmed, &stop, &NoLoginItem).await,
        Err(EnsureError::StillMismatched { .. })
    ));
    assert_eq!(stop.calls(), 1, "one stop in the call");
    assert!(matches!(
        restart(&home, RestartOlder::Never, &stop, &NoLoginItem).await,
        Err(EnsureError::StillMismatched { .. })
    ));
    assert_eq!(stop.calls(), 1, "none under Never");
}

#[tokio::test]
async fn a_stop_that_fails_is_said_once() {
    let home = TestHome::new();
    let mut stop = FakeStop::new(impostor(home.path(), older(0, Some(0))).await);
    stop.fail = true;
    let err = restart(&home, RestartOlder::IfIdle, &stop, &NoLoginItem)
        .await
        .err()
        .unwrap_or_else(|| panic!("the stop failed"));
    assert!(
        matches!(err, EnsureError::RestartStopFailed { .. }),
        "{err:?}"
    );
    let said = err.to_string();
    assert!(
        said.starts_with("Couldn't restart Helmsmith's background service"),
        "{said}"
    );
    assert!(!said.contains("Quit it"), "{said}");
    assert_eq!(stop.calls(), 1);
}

#[tokio::test]
async fn a_failed_start_after_a_stop_falls_back_then_says_why() {
    let home = TestHome::new();
    let stop = FakeStop::new(impostor(home.path(), older(0, Some(0))).await);
    let err = restart(&home, RestartOlder::IfIdle, &stop, &NoLoginItem)
        .await
        .err()
        .unwrap_or_else(|| panic!("no daemon could start"));
    assert!(could_not_start(&err), "{err:?}");
    let said = err.to_string();
    assert!(
        said.contains("stopped its older background service") && said.contains("could not start"),
        "{said}"
    );
}

#[tokio::test]
async fn an_older_idle_daemon_is_restarted() {
    let home = TestHome::new();
    std::fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("the home: {e}"));
    let mut args = vec!["--claude-bin".into(), fake_claude().into()];
    args.extend(no_agy_or_codex(home.path()));
    let options = SpawnOptions {
        args,
        env: Vec::new(),
    };
    ensure_ready(&home, daemon_bin(), &options).await;
    let before = read_lockfile(home.path())
        .unwrap_or_else(|e| panic!("reads the lockfile: {e}"))
        .unwrap_or_else(|| panic!("a lockfile"))
        .pid;
    let parts = RestartParts {
        stop: &SignalStop,
        login_item: &NoLoginItem,
    };
    // This build expects a version above the running one's: it is older.
    let answer = tokio::time::timeout(
        Duration::from_secs(90),
        ensure_daemon_restarting(
            home.path(),
            daemon_bin(),
            "999.0.0",
            &options,
            RestartOlder::IfIdle,
            parts,
        ),
    )
    .await
    .unwrap_or_else(|_| panic!("the restart ended; daemon log:\n{}", home.log()));
    assert!(
        matches!(answer, Err(EnsureError::StillMismatched { .. })),
        "{:?}; daemon log:\n{}",
        answer.err(),
        home.log()
    );
    let after = read_lockfile(home.path())
        .unwrap_or_else(|e| panic!("reads the lockfile: {e}"))
        .unwrap_or_else(|| panic!("a lockfile"))
        .pid;
    assert_ne!(after, before, "a new daemon holds the home");
    assert!(process_gone(before), "the old daemon's process is gone");
}

/// Whether no process `pid` runs (`kill -0` refused).
fn process_gone(pid: u32) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| !s.success())
        .unwrap_or(false)
}

/// A person's Restart of this computer's daemon.
async fn restart_here(
    home: &TestHome,
    stop: &FakeStop,
    asked: helmsmith_client::LocalAsk,
) -> Result<bool, EnsureError> {
    let parts = RestartParts {
        stop,
        login_item: &NoLoginItem,
    };
    tokio::time::timeout(
        Duration::from_secs(60),
        helmsmith_client::restart_local(
            home.path(),
            &missing_bin(home),
            VERSION,
            &SpawnOptions::default(),
            parts,
            asked,
        ),
    )
    .await
    .unwrap_or_else(|_| panic!("the call ended"))
}

#[test]
fn same_build_reads_version_protocol_and_hash() {
    let same = |v: Value| helmsmith_client::same_build(&health_of(v), VERSION);
    assert!(same(health(VERSION, PROTOCOL, WIRE_SCHEMA_HASH, 0, None)));
    assert!(!same(health("0.0.1", PROTOCOL, WIRE_SCHEMA_HASH, 0, None)));
    assert!(!same(health(
        VERSION,
        PROTOCOL - 1,
        WIRE_SCHEMA_HASH,
        0,
        None
    )));
    assert!(!same(health(
        VERSION,
        PROTOCOL,
        "0123456789abcdef",
        0,
        None
    )));
}

#[tokio::test]
async fn restart_local_never_stops_a_newer_daemon() {
    let home = TestHome::new();
    let newer = health(VERSION, PROTOCOL + 1, WIRE_SCHEMA_HASH, 0, Some(0));
    let stop = FakeStop::new(impostor(home.path(), newer).await);
    assert!(matches!(
        restart_here(&home, &stop, helmsmith_client::LocalAsk::OtherBuild).await,
        Err(EnsureError::NewerDaemon { .. })
    ));
    assert_eq!(stop.calls(), 0);
}

/// The ruling on Question 14: a daemon of this very build is restarted as
/// a plain stop and start, when a person asks.
#[tokio::test]
async fn restart_local_restarts_this_build_plainly() {
    let home = TestHome::new();
    let this = health(VERSION, PROTOCOL, WIRE_SCHEMA_HASH, 0, Some(0));
    let stop = FakeStop::new(impostor(home.path(), this).await);
    let answer = restart_here(&home, &stop, helmsmith_client::LocalAsk::SameBuild).await;
    assert_eq!(stop.calls(), 1, "stopped once");
    assert!(
        answer.as_ref().is_err_and(could_not_start),
        "then started (a missing binary here): {:?}",
        answer.err()
    );
}

#[tokio::test]
async fn restart_local_restarts_an_older_daemon_with_agents_working() {
    let home = TestHome::new();
    let stop = FakeStop::new(impostor(home.path(), older(2, Some(0))).await);
    let answer = restart_here(&home, &stop, helmsmith_client::LocalAsk::OtherBuild).await;
    assert_eq!(stop.calls(), 1);
    assert!(
        answer.as_ref().is_err_and(could_not_start),
        "the start after the stop: {:?}",
        answer.err()
    );
}

#[tokio::test]
async fn restart_local_restarts_another_build_at_this_version() {
    let home = TestHome::new();
    let other = health(VERSION, PROTOCOL, "0123456789abcdef", 1, None);
    let stop = FakeStop::new(impostor(home.path(), other).await);
    let answer = restart_here(&home, &stop, helmsmith_client::LocalAsk::OtherBuild).await;
    assert_eq!(stop.calls(), 1);
    assert!(
        answer.as_ref().is_err_and(could_not_start),
        "{:?}",
        answer.err()
    );
}

#[tokio::test]
async fn restart_local_with_nothing_running_only_starts() {
    let home = TestHome::new();
    let stop = FakeStop {
        calls: AtomicUsize::new(0),
        guard: Mutex::new(None),
        fail: false,
        then: None,
        kept: Mutex::new(Vec::new()),
    };
    let answer = restart_here(&home, &stop, helmsmith_client::LocalAsk::StartOnly).await;
    assert_eq!(stop.calls(), 0, "nothing to stop");
    assert!(
        matches!(
            answer,
            Err(EnsureError::Io {
                what: "could not start",
                ..
            })
        ),
        "a start with a missing binary: {:?}",
        answer.err()
    );
}

/// The ruling's C1: asked only to start (nothing answered at the question),
/// a run that finds a daemon answering stops nothing; the person is asked.
#[tokio::test]
async fn restart_local_asked_to_start_never_stops() {
    let home = TestHome::new();
    let this = health(VERSION, PROTOCOL, WIRE_SCHEMA_HASH, 2, Some(0));
    let stop = FakeStop::new(impostor(home.path(), this).await);
    let answer = restart_here(&home, &stop, helmsmith_client::LocalAsk::StartOnly).await;
    assert!(
        matches!(answer, Err(EnsureError::NotAsAsked)),
        "{:?}",
        answer.err()
    );
    assert_eq!(stop.calls(), 0);
}

/// Asked about an older build, the press finds this build (another window
/// restarted it): nothing is stopped.
#[tokio::test]
async fn an_older_asked_daemon_that_is_now_this_build_is_not_stopped() {
    let home = TestHome::new();
    let this = health(VERSION, PROTOCOL, WIRE_SCHEMA_HASH, 0, Some(0));
    let stop = FakeStop::new(impostor(home.path(), this).await);
    let answer = restart_here(&home, &stop, helmsmith_client::LocalAsk::OtherBuild).await;
    assert!(matches!(answer, Ok(false)), "{:?}", answer.err());
    assert_eq!(stop.calls(), 0);
}

/// A daemon that holds the home and does not answer is never "nothing":
/// a run asked only to start stops nothing.
#[tokio::test]
async fn a_silent_daemon_is_not_nothing() {
    let home = TestHome::new();
    let this = health(VERSION, PROTOCOL, WIRE_SCHEMA_HASH, 0, Some(0));
    let guard = impostor(home.path(), this).await;
    // Its lockfile gone: the lock is held, and nothing proves who holds it.
    std::fs::remove_file(lockfile_path(home.path())).unwrap_or_else(|e| panic!("{e}"));
    let read = helmsmith_client::local_health(home.path())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        matches!(read, helmsmith_client::LocalHealth::Silent { .. }),
        "{read:?}"
    );
    let stop = FakeStop::new(guard);
    let answer = restart_here(&home, &stop, helmsmith_client::LocalAsk::StartOnly).await;
    assert!(
        matches!(answer, Err(EnsureError::NotAsAsked)),
        "{:?}",
        answer.err()
    );
    assert_eq!(stop.calls(), 0);
}
