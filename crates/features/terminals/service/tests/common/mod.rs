//! A terminals service over a stand-in shell, for the tests of what is attached to one.
//! What a terminal printed is never in a failure's message, only how much of it there was: a
//! stand-in prints its folder and its environment.

// Each test file uses its own part of this.
#![allow(dead_code)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use axum::body::Bytes;
use helmsmith_kernel::child_env::terminal_process_env;
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::TerminalSize;
use helmsmith_terminals_service::{
    Attachment, Launch, Output, TerminalConfig, TerminalLimits, TerminalService,
};
use helmsmith_test_support::shell_script;
use tokio::time::{sleep, timeout_at, Instant};

/// Prints its folder and its environment, then answers each line it reads.
pub const ECHO: &str = "printf 'ready\\n'; printf 'dir:%s\\n' \"$(pwd -P)\"; env; \
                        while IFS= read -r line; do printf 'got:%s\\n' \"$line\"; done";
/// Starts a process of its own group, then ends with 3 at its first line.
pub const EXIT: &str =
    "sleep 300 & printf 'child:%s\\n' \"$!\"; printf 'ready\\n'; read -r line; exit 3";
/// Prints without end.
pub const FLOOD: &str = "while :; do printf '%01024d\\n' 0; done";
/// Never reads its input.
pub const IGNORE: &str = "printf 'ready\\n'; sleep 300";

pub const SIZE: TerminalSize = TerminalSize { cols: 80, rows: 24 };
/// How long any one thing is waited for: only an upper bound, for a busy machine.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// A service whose shell is a stand-in, and the scratch folder it and the agents' folder are
/// in.
pub struct World {
    pub service: TerminalService,
    dir: tempfile::TempDir,
}

impl World {
    pub fn new(body: &str) -> Self {
        Self::with(body, TerminalLimits::default())
    }

    pub fn with(body: &str, limits: TerminalLimits) -> Self {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let shell = shell_script(&dir.path().join("shell"), body);
        let home = dir.path().join("person");
        for made in [&home, &dir.path().join("shop-web")] {
            std::fs::create_dir(made).unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        }
        let snapshot = [
            ("PATH", OsString::from("/usr/bin:/bin")),
            ("HOME", home.into()),
        ];
        let env = terminal_process_env(snapshot.map(|(name, value)| (name.into(), value)));
        let service = TerminalService::new(TerminalConfig {
            shell,
            env,
            limits,
            sidekick: None,
        });
        Self { service, dir }
    }

    pub fn folder(&self) -> PathBuf {
        self.dir.path().join("shop-web")
    }

    pub fn open(&self, agent: AgentId) -> TerminalId {
        self.service
            .open(agent, &self.folder(), SIZE, &Launch::Shell)
            .unwrap_or_else(|e| panic!("the terminal did not open: {e}"))
            .id
    }

    /// Attaches, which the terminal answers at once whatever it is doing.
    pub async fn attach(&self, agent: AgentId, id: TerminalId) -> Attachment {
        tokio::time::timeout(Duration::from_secs(1), self.service.attach(agent, id))
            .await
            .unwrap_or_else(|_| panic!("the attach was not answered"))
            .unwrap_or_else(|e| panic!("the attach was refused: {e}"))
    }
}

/// What `attachment` gives, its replay first, until it holds `marker`.
pub async fn read_until(attachment: &mut Attachment, marker: &str, within: Duration) -> String {
    let deadline = Instant::now() + within;
    let mut bytes = std::mem::take(&mut attachment.replay);
    // Only what came last is looked through: a long output comes in many small pieces.
    let mut looked = 0;
    loop {
        let found = bytes[looked..]
            .windows(marker.len())
            .any(|part| part == marker.as_bytes());
        if found {
            return String::from_utf8_lossy(&bytes).into_owned();
        }
        looked = bytes.len().saturating_sub(marker.len());
        match timeout_at(deadline, attachment.output.recv()).await {
            Ok(Some(Output::Bytes(more))) => bytes.extend_from_slice(&more),
            Ok(Some(Output::Ended { code })) => {
                panic!(
                    "it ended ({code:?}) with no {marker:?} in {} bytes",
                    bytes.len()
                )
            }
            Ok(None) => panic!("it was let go with no {marker:?} in {} bytes", bytes.len()),
            Err(_) => panic!("no {marker:?} in {} bytes in {within:?}", bytes.len()),
        }
    }
}

/// Reads what is left of `attachment` until its last item, and answers that item's code.
pub async fn ended(attachment: &mut Attachment, within: Duration) -> Option<i32> {
    let deadline = Instant::now() + within;
    let mut last = None;
    loop {
        match timeout_at(deadline, attachment.output.recv()).await {
            Ok(Some(Output::Ended { code })) => {
                assert!(last.is_none(), "it ended twice");
                last = Some(code);
            }
            Ok(Some(Output::Bytes(_))) => assert!(last.is_none(), "it printed after its end"),
            Ok(None) => return last.unwrap_or_else(|| panic!("it was let go with no end")),
            Err(_) => panic!("it did not end in {within:?}"),
        }
    }
}

pub fn write(attachment: &Attachment, text: &'static str) {
    attachment
        .input
        .try_write(Bytes::from_static(text.as_bytes()))
        .unwrap_or_else(|e| panic!("the input was refused: {e}"));
}

/// Waits until `holds`, for at most `within`.
pub async fn eventually(what: &str, within: Duration, holds: impl Fn() -> bool) {
    let deadline = Instant::now() + within;
    while !holds() {
        assert!(Instant::now() < deadline, "not in {within:?}: {what}");
        sleep(Duration::from_millis(20)).await;
    }
}
