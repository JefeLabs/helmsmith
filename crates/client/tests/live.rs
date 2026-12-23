//! The client's live socket and hub over real TCP on the loopback, on the real
//! clock: against a test daemon, and against servers of the test's own that
//! record what they are sent.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt as _;
use helmsmith_client::live::{LiveChange, LiveHub, LiveQuery, LiveStatus, LiveWatch};
use helmsmith_client::Client;
use helmsmith_protocol::agent::AddSourceControl;
use helmsmith_protocol::daemon::{DaemonInfo, DaemonToken};
use helmsmith_protocol::live::{
    LiveClientFrame, LiveData, LiveWindow, MAX_CLIENT_MESSAGE_BYTES, MAX_LIST,
};
use helmsmith_test_support::local_daemon;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::Message;

use common::TestHome;

/// Bounds each wait: a hang is a failure, not a stuck run.
const PATIENCE: Duration = Duration::from_secs(30);

/// The next change of `watch`, within [`PATIENCE`].
async fn next(watch: &mut LiveWatch) -> LiveChange {
    tokio::time::timeout(PATIENCE, watch.next())
        .await
        .unwrap_or_else(|_| panic!("no change within {PATIENCE:?}"))
        .unwrap_or_else(|| panic!("the hub was shut down"))
}

/// A client for a server of the test's own on `port`.
fn client_for(port: u16, token: &str) -> Client {
    Client::new(&DaemonInfo {
        pid: 1,
        port,
        token: DaemonToken::from(token.to_string()),
        version: "0.0.0".into(),
        tls: None,
    })
}

/// What a server of the test's own saw: the request's address and its
/// `Authorization` header, then each text message.
#[derive(Default)]
struct Seen {
    uri: String,
    authorization: Option<String>,
    messages: Vec<String>,
}

/// A server that upgrades one connection, records it and what it is sent,
/// and answers nothing.
// The upgrade's callback returns tungstenite's own error type.
#[allow(clippy::result_large_err)]
async fn recording_server() -> (u16, Arc<Mutex<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("a port: {e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("an address: {e}"))
        .port();
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let record = seen.clone();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap_or_else(|e| panic!("{e}"));
        let header = record.clone();
        let mut socket =
            tokio_tungstenite::accept_hdr_async(tcp, move |req: &Request, resp: Response| {
                let mut seen = header.lock().unwrap_or_else(|e| panic!("{e}"));
                seen.uri = req.uri().to_string();
                seen.authorization = req
                    .headers()
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                Ok(resp)
            })
            .await
            .unwrap_or_else(|e| panic!("the upgrade: {e}"));
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Text(text) = message {
                record
                    .lock()
                    .unwrap_or_else(|e| panic!("{e}"))
                    .messages
                    .push(text.to_string());
            }
        }
    });
    (port, seen)
}

/// Waits until `seen` holds `done`, within [`PATIENCE`].
async fn until(seen: &Arc<Mutex<Seen>>, done: impl Fn(&Seen) -> bool) {
    let began = std::time::Instant::now();
    while !done(&seen.lock().unwrap_or_else(|e| panic!("{e}"))) {
        assert!(began.elapsed() < PATIENCE, "not seen within {PATIENCE:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_watch_gets_a_reset_then_changes() {
    let home = TestHome::new();
    let client = Client::new(&local_daemon(&home).await);
    let hub = LiveHub::new(Arc::new(client.clone()));
    let mut watch = hub.watch(LiveQuery {
        source: "own:activity".into(),
        fields: vec!["kind".into(), "subject".into(), "text".into()],
        window: LiveWindow::Entries(50),
    });
    assert_eq!(next(&mut watch).await, LiveChange::Status(LiveStatus::Live));
    assert!(matches!(next(&mut watch).await, LiveChange::Reset(_)));
    let folder = home.scratch().join("shop-web");
    std::fs::create_dir(&folder).unwrap_or_else(|e| panic!("a folder: {e}"));
    let repo = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("a repository: {e}"));
    let agent = client
        .create_agent(repo.id)
        .await
        .unwrap_or_else(|e| panic!("an agent: {e}"));
    let started = json!(format!("{} started", agent.name));
    loop {
        match next(&mut watch).await {
            LiveChange::Batch(batch) => {
                if batch.entries.iter().any(|e| e.get(3) == Some(&started)) {
                    break;
                }
            }
            LiveChange::Reset(reset) => {
                let LiveData::Entries(entries) = reset.data else {
                    panic!("not entries");
                };
                if entries.iter().any(|e| e.get(3) == Some(&started)) {
                    break;
                }
            }
            LiveChange::Status(status) => assert_eq!(status, LiveStatus::Live),
        }
    }
    hub.shutdown().await;
}

#[tokio::test]
async fn sixty_four_subscriptions_go_in_messages_of_at_most_sixteen_kib() {
    let (port, seen) = recording_server().await;
    let hub = LiveHub::new(Arc::new(client_for(port, "test-token")));
    // Long field names, so the 64 do not fit in one message.
    let fields: Vec<String> = (0..12).map(|i| format!("{}_{i}", "f".repeat(28))).collect();
    let watches: Vec<LiveWatch> = (0..64)
        .map(|i| {
            hub.watch(LiveQuery {
                source: format!("own:source-{i:02}"),
                fields: fields.clone(),
                window: LiveWindow::Rows(10),
            })
        })
        .collect();
    let count = |seen: &Seen| -> usize {
        seen.messages
            .iter()
            .filter_map(|m| serde_json::from_str::<LiveClientFrame>(m).ok())
            .map(|frame| match frame {
                LiveClientFrame::Subscribe { subs } => subs.len(),
                LiveClientFrame::Unsubscribe { .. } => 0,
            })
            .sum()
    };
    until(&seen, |seen| count(seen) == 64).await;
    let messages = seen
        .lock()
        .unwrap_or_else(|e| panic!("{e}"))
        .messages
        .clone();
    assert!(messages.len() >= 2, "{} messages", messages.len());
    for message in &messages {
        assert!(
            message.len() <= MAX_CLIENT_MESSAGE_BYTES,
            "{}",
            message.len()
        );
        let value: Value = serde_json::from_str(message).unwrap_or_else(|e| panic!("{e}"));
        assert!(value["subs"].as_array().map_or(0, Vec::len) <= MAX_LIST);
    }
    drop(watches);
    hub.shutdown().await;
}

#[tokio::test]
async fn the_token_never_leaves_the_header() {
    let (port, seen) = recording_server().await;
    let token = "5e".repeat(32);
    let hub = LiveHub::new(Arc::new(client_for(port, &token)));
    let _watch = hub.watch(LiveQuery {
        source: "own:activity".into(),
        fields: vec!["text".into()],
        window: LiveWindow::Entries(10),
    });
    until(&seen, |seen| !seen.messages.is_empty()).await;
    let (uri, authorization) = {
        let seen = seen.lock().unwrap_or_else(|e| panic!("{e}"));
        (seen.uri.clone(), seen.authorization.clone())
    };
    assert!(!uri.contains("token"), "the address names a token");
    assert!(!uri.contains(&token), "the address holds the token");
    assert_eq!(
        authorization.as_deref(),
        Some(format!("Bearer {token}").as_str())
    );
    hub.shutdown().await;
}
