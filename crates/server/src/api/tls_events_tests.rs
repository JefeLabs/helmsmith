//! The daemon's events socket over the HTTPS listener, end to end: the
//! listener's own tests serve a stand-in of the socket, these the real one.

use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::WebSocketUpgrade;
use axum::routing::get;
use axum::Router;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

use super::{serve_socket, Liveness};
use crate::events::EventBus;
use crate::tls::harness::{all_free, connect_13, limits, serve_app, PATIENCE, TOKEN};

/// Pings every 250 ms; an events socket silent for 1 s is closed. The
/// limit leaves room for a stall of half a second on the one test thread
/// that runs both the server and the client.
const QUICK: Liveness = Liveness {
    ping_every: Duration::from_millis(250),
    silence_limit: Duration::from_secs(1),
};

/// `/events` is the daemon's events socket over a bus of its own, with
/// [`QUICK`] liveness.
fn test_app() -> Router {
    let bus = EventBus::new(16);
    let clients = Arc::new(AtomicUsize::new(0));
    Router::new().route(
        "/events",
        get(move |ws: WebSocketUpgrade| {
            let (bus, clients) = (bus.clone(), Arc::clone(&clients));
            async move {
                let sub = bus.subscribe(None).unwrap();
                ws.on_upgrade(move |socket| serve_socket(socket, sub, clients, QUICK))
            }
        }),
    )
}

#[tokio::test]
async fn a_silent_events_socket_gives_back_its_slot() {
    let (port, fingerprint, slots) = serve_app(test_app(), limits(2)).await;
    let started = Instant::now();
    let client = connect_13(port, &fingerprint).await;
    let mut request = "ws://127.0.0.1/events".into_client_request().unwrap();
    request
        .headers_mut()
        .insert("authorization", format!("Bearer {TOKEN}").parse().unwrap());
    // Opened, then never read: no pong ever comes back.
    let _silent = tokio::time::timeout(PATIENCE, tokio_tungstenite::client_async(request, client))
        .await
        .expect("the WebSocket did not open")
        .unwrap();
    assert_eq!(slots.open(), 1);
    all_free(&slots).await;
    assert!(
        started.elapsed() >= QUICK.silence_limit,
        "closed before the silence limit"
    );
}
