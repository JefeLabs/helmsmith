//! A skill's text through the client, from a loopback server the test runs
//! in place of a daemon and writes HTTP to by hand: the request names the
//! pack and the skill as query values, each encoded, and the daemon's
//! refusal comes back with its own code. Nothing here reaches beyond the
//! loopback interface.

use std::time::Duration;

use helmsmith_client::{Client, ClientError};
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::daemon::DaemonInfo;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

/// How long a test waits for the client or the server.
const PATIENCE: Duration = Duration::from_secs(60);

/// Reads one request's head, up to its blank line, and answers its first line.
async fn request_line(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    String::from_utf8_lossy(&head)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// A loopback server that takes one connection, answers it with `status`
/// and `body`, and sends the request's first line; a client for it.
async fn serve(status: &'static str, body: &'static str) -> (Client, oneshot::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("bind: {e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("address: {e}"))
        .port();
    let (line_tx, line) = oneshot::channel();
    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let first = request_line(&mut stream).await;
        let answer = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
             content-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(answer.as_bytes()).await;
        let _ = line_tx.send(first);
    });
    let client = Client::new(&DaemonInfo {
        pid: 0,
        port,
        token: "test-token-not-a-real-one".into(),
        version: "test".into(),
        tls: None,
    });
    (client, line)
}

/// The client's answer to `ask`; one that takes longer than [`PATIENCE`]
/// fails the test.
async fn within<T>(
    ask: impl std::future::Future<Output = Result<T, ClientError>>,
) -> Result<T, ClientError> {
    tokio::time::timeout(PATIENCE, ask)
        .await
        .unwrap_or_else(|_| panic!("the client did not answer"))
}

#[tokio::test]
async fn skill_text_asks_with_both_keys_encoded() {
    let (client, line) = serve(
        "200 OK",
        r##"{"kind":"text","text":"# Checkout\n","truncated":false}"##,
    )
    .await;
    let answer = within(client.skill_text("shop-pack", "check out&more"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        answer,
        FileText::Text {
            text: "# Checkout\n".to_owned(),
            truncated: false,
        }
    );
    let line = tokio::time::timeout(PATIENCE, line)
        .await
        .unwrap_or_else(|_| panic!("the server did not finish"))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        line,
        "GET /v1/skill-packs/skill-text?pack=shop-pack&skill=check+out%26more HTTP/1.1"
    );
}

#[tokio::test]
async fn a_404_is_the_daemon_s_code() {
    let (client, _line) = serve(
        "404 Not Found",
        r#"{"error":"skill_not_found","message":"No such skill."}"#,
    )
    .await;
    match within(client.skill_text("shop-pack", "checkout")).await {
        Err(ClientError::Api { status, code, .. }) => {
            assert_eq!((status, code.as_str()), (404, "skill_not_found"));
        }
        other => panic!("not the daemon's refusal: {other:?}"),
    }
}

#[tokio::test]
async fn the_catalogue_is_read_from_its_route() {
    let (client, line) = serve("200 OK", r#"{"packs":[{"pack":"shop-pack","read":false}]}"#).await;
    let catalog = within(client.skill_catalog())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(catalog.packs.len(), 1);
    assert_eq!(catalog.packs[0].pack, "shop-pack");
    assert!(!catalog.packs[0].read);
    let line = tokio::time::timeout(PATIENCE, line)
        .await
        .unwrap_or_else(|_| panic!("the server did not finish"))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(line, "GET /v1/skill-packs/skills HTTP/1.1");
}
