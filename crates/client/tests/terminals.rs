//! The client's calls for an agent's terminals, against a daemon over the stand-in shell
//! every test daemon is given, and against a server that upgrades and then says nothing.
//! What a terminal printed is never in a failure's message.

mod common;

use std::time::Duration;

use futures::StreamExt as _;
use helmsmith_client::{Client, TerminalEvent, TerminalOutput, TerminalStreamError};
use helmsmith_protocol::agent::{AddSourceControl, Agent};
use helmsmith_protocol::daemon::{DaemonInfo, DaemonToken};
use helmsmith_protocol::terminal::{Terminal, TerminalKind, TerminalSize};
use helmsmith_test_support::local_daemon;
use tokio::net::TcpListener;
use tokio::time::{timeout, timeout_at, Instant};

use common::TestHome;

/// Bounds each wait: a hang is a failure, not a stuck run.
const PATIENCE: Duration = Duration::from_secs(30);
const SIZE: TerminalSize = TerminalSize { cols: 80, rows: 24 };
/// Long enough that no daemon's ping is missed.
const SILENCE: Duration = Duration::from_secs(45);

async fn agent_of(home: &TestHome) -> (Client, Agent) {
    let client = Client::new(&local_daemon(home).await);
    let folder = home.scratch().join("shop-web");
    std::fs::create_dir(&folder).unwrap_or_else(|e| panic!("no folder: {e}"));
    let repo = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("no repository: {e}"));
    let agent = client
        .create_agent(repo.id)
        .await
        .unwrap_or_else(|e| panic!("no agent: {e}"));
    (client, agent)
}

/// The next event, within the patience.
async fn next(output: &mut TerminalOutput) -> Option<Result<TerminalEvent, TerminalStreamError>> {
    timeout(PATIENCE, output.next())
        .await
        .unwrap_or_else(|_| panic!("no event in {PATIENCE:?}"))
}

/// The replay's event, which comes first.
async fn replay(output: &mut TerminalOutput) -> (bool, u64) {
    match next(output).await {
        Some(Ok(TerminalEvent::Replay { cut, bytes })) => (cut, bytes),
        _ => panic!("the first event is not the replay's"),
    }
}

/// What the terminal prints until it holds `marker`.
async fn printed(output: &mut TerminalOutput, marker: &str) -> String {
    let mut text = String::new();
    let deadline = Instant::now() + PATIENCE;
    while !text.contains(marker) {
        match timeout_at(deadline, output.next()).await {
            Ok(Some(Ok(TerminalEvent::Bytes(bytes)))) => {
                text.push_str(&String::from_utf8_lossy(&bytes));
            }
            Ok(Some(Ok(_))) => {}
            _ => panic!("no {marker:?} in {} bytes", text.len()),
        }
    }
    text
}

async fn opened(client: &Client, agent: &Agent) -> Terminal {
    client
        .open_terminal(agent.id, SIZE, TerminalKind::Shell)
        .await
        .unwrap_or_else(|e| panic!("no terminal: {e}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_client_opens_writes_resizes_and_closes() {
    let home = TestHome::new();
    let (client, agent) = agent_of(&home).await;
    let terminal = opened(&client, &agent).await;
    assert_eq!(
        client.list_terminals(agent.id).await.unwrap(),
        std::slice::from_ref(&terminal)
    );
    let socket = client
        .attach_terminal(agent.id, terminal.id, SILENCE)
        .await
        .unwrap();
    let mut output = socket.output;
    assert!(!replay(&mut output).await.0);
    socket.input.write(b"hi\r".to_vec()).await.unwrap();
    printed(&mut output, "got:hi").await;
    let bigger = TerminalSize {
        cols: 100,
        rows: 30,
    };
    socket.input.resize(bigger).await.unwrap();
    let deadline = Instant::now() + PATIENCE;
    while client.list_terminals(agent.id).await.unwrap()[0].size != bigger {
        assert!(Instant::now() < deadline, "not resized");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    client.close_terminal(agent.id, terminal.id).await.unwrap();
    let ended = loop {
        match next(&mut output).await {
            Some(Ok(TerminalEvent::Bytes(_))) => {}
            other => break other,
        }
    };
    assert_eq!(ended, Some(Ok(TerminalEvent::Ended { code: None })));
    assert_eq!(next(&mut output).await, None);
    assert!(client.list_terminals(agent.id).await.unwrap().is_empty());
    let gone = client
        .close_terminal(agent.id, terminal.id)
        .await
        .unwrap_err();
    assert!(common::answered(&gone, 404, "terminal_not_found"), "{gone}");
    let gone = client
        .attach_terminal(agent.id, terminal.id, SILENCE)
        .await
        .err()
        .unwrap();
    assert!(common::answered(&gone, 404, "terminal_not_found"), "{gone}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_attach_makes_the_first_taken_over() {
    let home = TestHome::new();
    let (client, agent) = agent_of(&home).await;
    let terminal = opened(&client, &agent).await;
    let first = client
        .attach_terminal(agent.id, terminal.id, SILENCE)
        .await
        .unwrap();
    let mut output = first.output;
    replay(&mut output).await;
    let second = client
        .attach_terminal(agent.id, terminal.id, SILENCE)
        .await
        .unwrap();
    let told = loop {
        match next(&mut output).await {
            Some(Ok(TerminalEvent::Bytes(_))) => {}
            other => break other,
        }
    };
    assert_eq!(told, Some(Err(TerminalStreamError::TakenOver)));
    assert_eq!(next(&mut output).await, None);
    drop(second);
}

/// More than a frame takes, as whole lines: one write, sent in frames, in order.
#[tokio::test(flavor = "multi_thread")]
async fn a_large_write_is_split_into_frames() {
    let home = TestHome::new();
    let (client, agent) = agent_of(&home).await;
    let terminal = opened(&client, &agent).await;
    let socket = client
        .attach_terminal(agent.id, terminal.id, SILENCE)
        .await
        .unwrap();
    let mut output = socket.output;
    replay(&mut output).await;
    let lines = (0..3200).map(|n| format!("{n:063}\r"));
    let mut text: String = lines.collect();
    text.push_str("last\r");
    assert!(text.len() > 200 * 1024);
    socket.input.write(text.into_bytes()).await.unwrap();
    let got = printed(&mut output, "got:last").await;
    assert!(got.contains(&format!("got:{:063}\r\n", 3199)));
}

/// A server that upgrades and then sends nothing, not even a ping: a network gone quiet.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_terminal_socket_ends_with_silent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        tokio::time::sleep(Duration::from_secs(30)).await;
        drop(socket);
    });
    let client = Client::new(&DaemonInfo {
        pid: 1,
        port,
        token: DaemonToken::from("5e".repeat(32)),
        version: "0.0.0".into(),
        tls: None,
    });
    let agent = helmsmith_protocol::ids::AgentId::new();
    let terminal = helmsmith_protocol::ids::TerminalId::new();
    let silence = Duration::from_millis(300);
    let mut output = client
        .attach_terminal(agent, terminal, silence)
        .await
        .unwrap()
        .output;
    let quiet = Instant::now();
    assert_eq!(
        next(&mut output).await,
        Some(Err(TerminalStreamError::Silent))
    );
    assert!(quiet.elapsed() < Duration::from_secs(2));
    assert_eq!(next(&mut output).await, None);
    server.abort();
}
