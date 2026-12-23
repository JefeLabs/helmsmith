//! The flows' calls through the client, against a loopback server the test
//! runs in place of a daemon: each call's method, path and body, and a
//! refusal read with its code and sentence. Nothing here reaches beyond the
//! loopback interface.

use std::sync::{Arc, Mutex};

use helmsmith_client::{Client, ClientError};
use helmsmith_protocol::daemon::DaemonInfo;
use helmsmith_protocol::flow::{FlowErrorBody, FlowProblem, SaveFlowRequest};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What the server was asked: the method, the path and the body's JSON
/// (`Value::Null` for none).
type Asked = Arc<Mutex<Vec<(String, String, Value)>>>;

/// One request read whole: its head, then the body its length says.
async fn read_request(stream: &mut TcpStream) -> (String, String, Value) {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => panic!("the request ended before its head did"),
            Ok(n) => bytes.extend_from_slice(&buf[..n]),
        }
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while bytes.len() < head_end + length {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => bytes.extend_from_slice(&buf[..n]),
        }
    }
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("").to_owned();
    let path = first.next().unwrap_or("").to_owned();
    let body = &bytes[head_end..head_end + length];
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(body).unwrap_or_else(|e| panic!("the body is not JSON: {e}"))
    };
    (method, path, body)
}

/// A loopback server that answers every request with `status` and `body`
/// and records what it was asked; a client for it.
async fn serve(status: u16, body: Value) -> (Client, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("no loopback port: {e}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("no loopback address: {e}"))
        .port();
    let asked: Asked = Arc::default();
    let recorded = asked.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let request = read_request(&mut stream).await;
            recorded
                .lock()
                .unwrap_or_else(|e| panic!("the record was poisoned: {e}"))
                .push(request);
            let text = if status == 204 {
                String::new()
            } else {
                body.to_string()
            };
            let answer = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                text.len()
            );
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    let client = Client::new(&DaemonInfo {
        pid: 0,
        port,
        token: "test-token-not-a-real-one".into(),
        version: "test".into(),
        tls: None,
    });
    (client, asked)
}

fn list() -> Value {
    json!({ "flows": [], "left_out": 0, "unreadable": [], "kept": "meta" })
}

fn record() -> Value {
    json!({
        "flow": { "id": "review-and-ship", "nodes": [], "edges": [] },
        "where": "branch",
        "branch": "flows/review-and-ship",
        "revision": "r1",
        "problem": null,
        "not_run": [],
        "read_only": false
    })
}

fn asked(asked: &Asked) -> Vec<(String, String, Value)> {
    asked
        .lock()
        .unwrap_or_else(|e| panic!("the record was poisoned: {e}"))
        .clone()
}

#[tokio::test]
async fn each_flow_call_is_its_route() {
    let (client, seen) = serve(200, list()).await;
    client.flows().await.unwrap();
    client.fetch_flows().await.unwrap();
    assert_eq!(
        asked(&seen),
        vec![
            ("GET".into(), "/v1/flows".into(), Value::Null),
            ("POST".into(), "/v1/flows/fetch".into(), Value::Null),
        ]
    );

    let (client, seen) = serve(200, record()).await;
    client.flow("review-and-ship").await.unwrap();
    // A flow named `fetch` is read at the fetch's own path.
    client.flow("fetch").await.unwrap();
    let flow = json!({ "nodes": [], "id": "review-and-ship", "edges": [] });
    client
        .save_flow(
            "review-and-ship",
            &SaveFlowRequest {
                flow: flow.clone(),
                base_revision: Some("r1".into()),
                replace: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        asked(&seen),
        vec![
            (
                "GET".into(),
                "/v1/flows/review-and-ship".into(),
                Value::Null
            ),
            ("GET".into(), "/v1/flows/fetch".into(), Value::Null),
            (
                "PUT".into(),
                "/v1/flows/review-and-ship".into(),
                json!({ "flow": flow, "base_revision": "r1", "replace": false })
            ),
        ]
    );

    let (client, seen) = serve(204, Value::Null).await;
    client.delete_flow("a", Some("r2")).await.unwrap();
    client.delete_flow("b", None).await.unwrap();
    assert_eq!(
        asked(&seen),
        vec![
            (
                "DELETE".into(),
                "/v1/flows/a".into(),
                json!({ "base_revision": "r2" })
            ),
            (
                "DELETE".into(),
                "/v1/flows/b".into(),
                json!({ "base_revision": null })
            ),
        ]
    );

    let (client, seen) = serve(200, json!({ "url": "https://example.invalid/pull/1" })).await;
    let answer = client.open_flow_pull_request("a", true).await.unwrap();
    assert_eq!(answer.url, "https://example.invalid/pull/1");
    assert_eq!(
        asked(&seen),
        vec![(
            "POST".into(),
            "/v1/flows/a/pull-request".into(),
            json!({ "public_acknowledged": true })
        )]
    );
}

#[tokio::test]
async fn an_id_that_is_not_one_segment_is_refused_before_it_is_sent() {
    let (client, seen) = serve(200, record()).await;
    for id in ["", ".", ".."] {
        assert!(matches!(
            client.flow(id).await,
            Err(ClientError::InvalidPathSegment)
        ));
    }
    // A slash stays inside the one segment.
    let _ = client.flow("a/b").await;
    assert_eq!(asked(&seen)[0].1, "/v1/flows/a%2Fb");
}

#[tokio::test]
async fn a_refusal_keeps_its_code_and_sentence() {
    let body = FlowErrorBody {
        error: "flow_replace_needed".into(),
        message: "The saved version is not a valid flow.".into(),
        problem: None,
        not_run: None,
    };
    let (client, _) = serve(409, serde_json::to_value(&body).unwrap()).await;
    let save = SaveFlowRequest {
        flow: json!({ "id": "a", "nodes": [], "edges": [] }),
        base_revision: None,
        replace: false,
    };
    match client.save_flow("a", &save).await {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => {
            assert_eq!((status, code.as_str()), (409, "flow_replace_needed"));
            assert_eq!(message, "The saved version is not a valid flow.");
        }
        other => panic!("not the refusal: {other:?}"),
    }

    let body = FlowErrorBody {
        error: "invalid_flow".into(),
        message: "flows[0].nodes[1]: a step's id is used twice.".into(),
        problem: Some(FlowProblem {
            path: "flows[0].nodes[1]".into(),
            message: "flows[0].nodes[1]: a step's id is used twice.".into(),
        }),
        not_run: None,
    };
    let (client, _) = serve(400, serde_json::to_value(&body).unwrap()).await;
    match client.save_flow("a", &save).await {
        Err(ClientError::Api {
            status,
            code,
            message,
        }) => {
            assert_eq!((status, code.as_str()), (400, "invalid_flow"));
            assert_eq!(message, "flows[0].nodes[1]: a step's id is used twice.");
        }
        other => panic!("not the refusal: {other:?}"),
    }
}
