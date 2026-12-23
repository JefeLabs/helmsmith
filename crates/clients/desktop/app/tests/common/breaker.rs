//! A forwarder between a link and a daemon of this computer that breaks the
//! reads a test names. While a read's flag is set, its request is changed on
//! its way (one letter of its path, so its length stays) into one the daemon
//! answers with an error; or, for a read whose answer is to be lost, its
//! connection is dropped before the daemon sees it, so no answer comes.
//! Everything else, the events socket too, passes as it is. It counts each
//! read it sees, broken or not.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use helmsmith_desktop_app::app::link::LinkConfig;
use helmsmith_protocol::daemon::{lockfile_path, DaemonInfo};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::TestHome;

/// The reads a [`Breaker`] can break, by name, each with the request it
/// changes and what it changes it into.
const READS: [(&str, &[u8], &[u8]); 7] = [
    ("limits", b"GET /v1/limits ", b"GET /v1/limitz "),
    ("plugins", b"GET /v1/plugins ", b"GET /v1/pluginz "),
    ("tools", b"GET /v1/tools ", b"GET /v1/toolz "),
    ("secrets", b"GET /v1/secrets ", b"GET /v1/secretz "),
    ("sign-ins", b"GET /v1/sign-ins ", b"GET /v1/sign-inz "),
    ("programs", b"GET /v1/programs ", b"GET /v1/programz "),
    (
        "queue-groups",
        b"GET /v1/queue-groups ",
        b"GET /v1/queue-groupz ",
    ),
];

/// The reads whose answer a [`Breaker`] can lose, by name, each with its
/// request: the built-in Feedback plugin's own status, which brings its
/// fields.
const LOST: [(&str, &[u8]); 1] = [("feedback", b"GET /v1/plugins/feedback ")];

/// Every read's name, and the request a [`Breaker`] counts it by.
fn every_read() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    READS
        .iter()
        .map(|(name, from, _)| (*name, *from))
        .chain(LOST.iter().copied())
}

/// The forwarder, listening on `port`.
pub struct Breaker {
    pub port: u16,
    broken: Arc<HashMap<&'static str, AtomicBool>>,
    seen: Arc<HashMap<&'static str, AtomicUsize>>,
}

impl Breaker {
    /// Forwards to the daemon on `to`, with the reads `broken` names broken
    /// from the start.
    pub async fn start(to: u16, broken: &[&str]) -> Breaker {
        for name in broken {
            assert!(
                every_read().any(|(read, _)| read == *name),
                "no read is named {name}"
            );
        }
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap_or_else(|e| panic!("could not listen: {e}"));
        let port = listener
            .local_addr()
            .unwrap_or_else(|e| panic!("no address: {e}"))
            .port();
        let flags = every_read()
            .map(|(name, _)| (name, AtomicBool::new(broken.contains(&name))))
            .collect();
        let seen = every_read()
            .map(|(name, _)| (name, AtomicUsize::new(0)))
            .collect();
        let breaker = Breaker {
            port,
            broken: Arc::new(flags),
            seen: Arc::new(seen),
        };
        let (broken, seen) = (breaker.broken.clone(), breaker.seen.clone());
        tokio::spawn(async move {
            while let Ok((local, _)) = listener.accept().await {
                tokio::spawn(carry(local, to, broken.clone(), seen.clone()));
            }
        });
        breaker
    }

    /// How many times the read `name` was sent, broken or not.
    pub fn seen(&self, name: &str) -> usize {
        self.seen
            .get(name)
            .unwrap_or_else(|| panic!("no read is named {name}"))
            .load(Ordering::Acquire)
    }

    /// Breaks the read `name`, or lets it through again.
    pub fn set(&self, name: &str, broken: bool) {
        self.broken
            .get(name)
            .unwrap_or_else(|| panic!("no read is named {name}"))
            .store(broken, Ordering::Release);
    }
}

/// How many times `from` is in `text`.
fn count(text: &[u8], from: &[u8]) -> usize {
    text.windows(from.len()).filter(|at| *at == from).count()
}

/// `text` with each `from` in it turned into `into` (the same length).
fn changed(text: &mut [u8], from: &[u8], into: &[u8]) {
    let mut at = 0;
    while at + from.len() <= text.len() {
        if &text[at..at + from.len()] == from {
            text[at..at + from.len()].copy_from_slice(into);
            at += from.len();
        } else {
            at += 1;
        }
    }
}

async fn carry(
    local: TcpStream,
    to: u16,
    broken: Arc<HashMap<&'static str, AtomicBool>>,
    seen: Arc<HashMap<&'static str, AtomicUsize>>,
) {
    let Ok(upstream) = TcpStream::connect(("127.0.0.1", to)).await else {
        return;
    };
    let (mut from_link, mut to_link) = local.into_split();
    let (mut from_daemon, mut to_daemon) = upstream.into_split();
    let up = async move {
        let mut buf = vec![0u8; 16 * 1024];
        while let Ok(n) = from_link.read(&mut buf).await {
            if n == 0 {
                break;
            }
            for (name, from, into) in READS {
                seen[name].fetch_add(count(&buf[..n], from), Ordering::AcqRel);
                if broken[name].load(Ordering::Acquire) {
                    changed(&mut buf[..n], from, into);
                }
            }
            let mut lost = false;
            for (name, request) in LOST {
                let times = count(&buf[..n], request);
                seen[name].fetch_add(times, Ordering::AcqRel);
                lost |= times > 0 && broken[name].load(Ordering::Acquire);
            }
            if lost {
                // The request never reaches the daemon, and the connection
                // closes with no answer.
                break;
            }
            if to_daemon.write_all(&buf[..n]).await.is_err() {
                break;
            }
        }
        let _ = to_daemon.shutdown().await;
    };
    let down = async move {
        let _ = tokio::io::copy(&mut from_daemon, &mut to_link).await;
        let _ = to_link.shutdown().await;
    };
    tokio::join!(up, down);
}

/// A config, made by `config`, for a link that reaches the daemon `runs`
/// started through `breaker`: its home holds a lockfile that names the
/// forwarder.
pub fn config_through(
    breaker: &Breaker,
    info: &DaemonInfo,
    runs: &TestHome,
    config: impl FnOnce(&TestHome) -> LinkConfig,
) -> (TestHome, LinkConfig) {
    let home = TestHome::new();
    let lockfile = lockfile_path(home.path());
    let run = lockfile
        .parent()
        .unwrap_or_else(|| panic!("a lockfile has a folder"))
        .to_owned();
    std::fs::create_dir_all(&run).unwrap_or_else(|e| panic!("could not make the run folder: {e}"));
    std::fs::hard_link(
        runs.path().join("run").join("daemon.lock"),
        home.path().join("run").join("daemon.lock"),
    )
    .unwrap_or_else(|e| panic!("could not link the daemon's lock: {e}"));
    let through = DaemonInfo {
        port: breaker.port,
        ..info.clone()
    };
    let text = serde_json::to_string(&through).unwrap_or_else(|e| panic!("the lockfile: {e}"));
    std::fs::write(&lockfile, text).unwrap_or_else(|e| panic!("could not write the lockfile: {e}"));
    let cfg = config(&home);
    (home, cfg)
}
