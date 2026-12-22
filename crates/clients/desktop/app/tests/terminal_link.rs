//! A terminal tab's commands over the real link, against the real `helmsmithd`: a terminal
//! opened, attached (its replay frame first), written to and closed. The daemon's shell is the
//! tests' stand-in (`stand_in_shell`), which says `ready` and answers each line with `got:` and
//! the line; no shell of the person's runs.
//!
//! A failure message names a failure by its logged line, never by its sentence, which can hold
//! the daemon's words or a path.

mod common;

use std::future::Future;
use std::time::Duration;

use common::{daemon_bin, fake_claude, init_repo, no_agy_or_codex, without_shell_keys, TestHome};
use futures::StreamExt as _;
use helmsmith_client::{Client, SpawnOptions, TerminalEvent};
use helmsmith_desktop_app::app::link::{DaemonLink, LinkConfig, LinkError};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::terminals::{PipeError, TerminalCommands as _, TerminalEvents};
use helmsmith_protocol::agent::{AddSourceControl, Agent};
use helmsmith_protocol::daemon::read_lockfile;
use helmsmith_protocol::terminal::{TerminalKind, TerminalSize};
use helmsmith_test_support::stand_in_shell;
use tokio::sync::mpsc::Receiver;

const WAIT: Duration = Duration::from_secs(30);

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, fut)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

fn ok<T>(what: &str, answer: Result<T, LinkError>) -> T {
    answer.unwrap_or_else(|e| panic!("{what} failed: {}", e.logged()))
}

/// The link's configuration: fake-claude, no agy or Codex, no key from the shell, and the
/// stand-in for the person's shell.
fn config(home: &TestHome) -> LinkConfig {
    let mut config = LinkConfig::new(
        home.path().to_owned(),
        daemon_bin().to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
    )
    .with_reads(helmsmith_desktop_app::connect_reads());
    let Some(spawn) = config.spawn_mut() else {
        panic!("a local link has no spawn options");
    };
    *spawn = without_shell_keys(&SpawnOptions {
        args: vec![
            "--claude-bin".into(),
            fake_claude().into(),
            "--idle-timeout-secs".into(),
            "120".into(),
            "--terminal-shell".into(),
            stand_in_shell().into(),
        ],
        env: Vec::new(),
    });
    spawn.args.extend(no_agy_or_codex(home.path()));
    config.backoff_min = Duration::from_millis(50);
    config.backoff_max = Duration::from_millis(200);
    config
}

/// Starts the link and waits until it is connected; the receiver is kept so the link has
/// somewhere to send what it loads.
async fn connected(home: &TestHome) -> (DaemonLink, Receiver<Action>) {
    let (link, mut rx) = DaemonLink::start(config(home))
        .unwrap_or_else(|e| panic!("the link did not start: {:?}", e.kind()));
    within("connected", async {
        while let Some(action) = rx.recv().await {
            if action == Action::ConnectionChanged(Connection::Connected) {
                return;
            }
        }
        panic!("the link closed before it connected");
    })
    .await;
    (link, rx)
}

/// An agent of a new repository, made by a second client.
async fn an_agent(home: &TestHome) -> Agent {
    let repo_dir = home.scratch().join("repo");
    init_repo(&repo_dir);
    let lockfile = read_lockfile(home.path())
        .unwrap_or_else(|e| panic!("the lockfile is unreadable: {:?}", e.kind()));
    let Some(info) = lockfile else {
        panic!("the daemon wrote no lockfile");
    };
    let other = Client::new(&info);
    let repo = other
        .add_repo(&repo_dir, AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| {
            panic!(
                "the repository was not added: {}",
                LinkError::from(e).logged()
            )
        });
    other
        .create_agent(repo.id)
        .await
        .unwrap_or_else(|e| panic!("the agent was not made: {}", LinkError::from(e).logged()))
}

/// Reads `events` until the output so far holds `wanted`; the output read.
async fn output_until(events: &mut TerminalEvents, seen: &mut Vec<u8>, wanted: &str) {
    within(wanted, async {
        while !String::from_utf8_lossy(seen).contains(wanted) {
            match events.next().await {
                Some(Ok(TerminalEvent::Bytes(bytes))) => seen.extend(bytes),
                Some(Ok(_)) => {}
                Some(Err(error)) => panic!("the socket ended: {}", error.logged()),
                None => panic!("the socket ended before {wanted}"),
            }
        }
    })
    .await;
}

#[tokio::test]
async fn the_link_opens_attaches_writes_to_and_closes_a_terminal() {
    let home = TestHome::new();
    let (link, _rx) = connected(&home).await;
    let agent = an_agent(&home).await;

    let size = TerminalSize { cols: 80, rows: 24 };
    let terminal = ok(
        "the open",
        within("the open", link.open(agent.id, size, TerminalKind::Shell)).await,
    );
    let pipe = ok(
        "the attach",
        within("the attach", link.attach(agent.id, terminal.id)).await,
    );
    let mut events = pipe.events;
    let first = within("the first frame", events.next()).await;
    assert!(
        matches!(first, Some(Ok(TerminalEvent::Replay { .. }))),
        "the replay frame comes first"
    );
    let mut seen = Vec::new();
    output_until(&mut events, &mut seen, "ready").await;

    within("the write", pipe.input.write(b"hello\r".to_vec()))
        .await
        .unwrap_or_else(|e| panic!("the write failed: {e}"));
    output_until(&mut events, &mut seen, "got:hello").await;

    ok(
        "the close",
        within("the close", link.close(agent.id, terminal.id)).await,
    );
    let ended = within("the end", async {
        loop {
            match events.next().await {
                Some(Ok(TerminalEvent::Ended { .. })) | None => return true,
                Some(Ok(_)) => {}
                Some(Err(PipeError::Stream(_) | PipeError::Link(_))) => return false,
            }
        }
    })
    .await;
    assert!(ended, "the socket says the terminal ended, and ends");
}
