//! An impostor daemon for the restart tests: it holds a home (its lock taken,
//! its lockfile written) and answers `health` as a daemon of another build
//! would, on a port that proves the token. A fake stop frees the home, or
//! fails, or brings up the next impostor in it; nothing is signalled.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use fs2::FileExt;
use helmsmith_client::{DaemonStop, EnsureError};
use helmsmith_protocol::daemon::{lockfile_path, DaemonInfo};
use helmsmith_protocol::{PROTOCOL, WIRE_SCHEMA_HASH};
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "token";

/// A version below any this app has.
pub const OLDER: &str = "0.0.1";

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

/// The health of an older daemon of this protocol and schema, with `agents`
/// running and nothing else in flight.
pub fn older_health(agents: usize) -> Value {
    json!({
        "version": OLDER, "protocol": PROTOCOL, "schema_hash": WIRE_SCHEMA_HASH,
        "pid": std::process::id(), "running_agents": agents, "ws_clients": 0, "busy": 0,
    })
}

/// An impostor holding `home` and answering `health`. The returned guard
/// holds the home until dropped.
pub async fn impostor(home: &Path, health: Value) -> std::fs::File {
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
        version: OLDER.into(),
        tls: None,
    };
    std::fs::write(
        lockfile_path(home),
        serde_json::to_vec(&info).unwrap_or_default(),
    )
    .unwrap_or_else(|e| panic!("writes the lockfile: {e}"));
    guard
}

/// A stop that frees the home (drops every impostor's guard it holds and the
/// lockfile, as a stopped daemon does), or answers `DaemonDidNotStop` when
/// `fail`, or brings up `then` in the freed home; each call counted.
pub struct FakeStop {
    calls: AtomicUsize,
    guards: Mutex<Vec<std::fs::File>>,
    fail: bool,
    then: Option<Value>,
}

impl FakeStop {
    /// A stop of the impostor holding `guard`.
    pub fn new(guard: std::fs::File) -> FakeStop {
        FakeStop {
            calls: AtomicUsize::new(0),
            guards: Mutex::new(vec![guard]),
            fail: false,
            then: None,
        }
    }

    /// One that fails.
    pub fn failing(guard: std::fs::File) -> FakeStop {
        FakeStop {
            fail: true,
            ..FakeStop::new(guard)
        }
    }

    /// One that brings up an impostor answering `health` after each stop.
    pub fn then(guard: std::fs::File, health: Value) -> FakeStop {
        FakeStop {
            then: Some(health),
            ..FakeStop::new(guard)
        }
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl DaemonStop for FakeStop {
    async fn stop(&self, home: &Path, _within: Duration) -> Result<(), EnsureError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Err(EnsureError::DaemonDidNotStop);
        }
        self.guards
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let _ = std::fs::remove_file(lockfile_path(home));
        if let Some(next) = &self.then {
            let guard = impostor(home, next.clone()).await;
            self.guards
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(guard);
        }
        Ok(())
    }
}
