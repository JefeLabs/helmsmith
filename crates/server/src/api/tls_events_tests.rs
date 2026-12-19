//! The daemon's events socket over the HTTPS listener, end to end: the
//! listener's own tests serve a stand-in of the socket, these the real one.

use std::io;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{WebSocket, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::Router;
use helmsmith_protocol::daemon::Fingerprint;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;
use tokio_rustls::client;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

use super::{serve_socket, Liveness};
use crate::events::EventBus;
use crate::tls::{
    make_server_config, serve, Slots, TlsLimits, TlsListener, HANDSHAKE_LIMIT, HEAD_LIMIT,
};

/// Pings every 250 ms; an events socket silent for 1 s is closed. The
/// limit leaves room for a stall of half a second on the one test thread
/// that runs both the server and the client.
const QUICK: Liveness = Liveness {
    ping_every: Duration::from_millis(250),
    silence_limit: Duration::from_secs(1),
};
/// Far longer than anything here should take; only guards against a hang.
const PATIENCE: Duration = Duration::from_secs(15);
/// The token [`serve_test_app`] serves with.
const TOKEN: &str = "test-token";

/// The daemon's limits, with `max_open` slots, all of which one address
/// may hold.
fn limits(max_open: usize) -> TlsLimits {
    TlsLimits {
        handshake: HANDSHAKE_LIMIT,
        head: HEAD_LIMIT,
        max_open,
        max_per_address: max_open,
    }
}

/// Trusts only the certificate whose fingerprint is `pinned`, and keeps
/// the end-entity certificate it was shown.
#[derive(Debug)]
struct Pinned {
    pinned: Fingerprint,
    shown: Mutex<Option<Vec<u8>>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        *self.shown.lock().unwrap() = Some(end_entity.to_vec());
        if Fingerprint::of_der(end_entity) == self.pinned {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("not the pinned certificate".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// A client speaking only `versions` and offering ALPN `http/1.1`, that
/// trusts only the certificate whose fingerprint is `pinned`. It keeps
/// rustls's default session store, so it offers to resume a session
/// whenever it holds one.
fn client_config(
    pinned: &Fingerprint,
    versions: &[&'static rustls::SupportedProtocolVersion],
) -> (Arc<ClientConfig>, Arc<Pinned>) {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier = Arc::new(Pinned {
        pinned: pinned.clone(),
        shown: Mutex::new(None),
        provider: Arc::clone(&provider),
    });
    let mut config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    (Arc::new(config), verifier)
}

async fn connect(port: u16, config: Arc<ClientConfig>) -> io::Result<client::TlsStream<TcpStream>> {
    let exchange = async {
        let tcp = TcpStream::connect(("127.0.0.1", port)).await?;
        let name = ServerName::try_from("127.0.0.1").unwrap();
        TlsConnector::from(config).connect(name, tcp).await
    };
    tokio::time::timeout(PATIENCE, exchange)
        .await
        .expect("the handshake neither ended nor failed")
}

/// A TLS 1.3 connection to `port` that trusts only `pinned`.
async fn connect_13(port: u16, pinned: &Fingerprint) -> client::TlsStream<TcpStream> {
    let (config, _) = client_config(pinned, &[&rustls::version::TLS13]);
    connect(port, config).await.expect("the handshake failed")
}

/// `/ok` answers 200, `/refused` 401 as the token check does, `/ws` is a
/// WebSocket that echoes text, `/upload` answers the length of the body
/// it read, and `/events` is the daemon's events socket over a bus of
/// its own, with [`QUICK`] liveness.
fn test_app() -> Router {
    async fn echo(mut socket: WebSocket) {
        while let Some(Ok(message)) = socket.recv().await {
            if socket.send(message).await.is_err() {
                return;
            }
        }
    }
    let bus = EventBus::new(16);
    let clients = Arc::new(AtomicUsize::new(0));
    Router::new()
        .route("/ok", get(|| async { "ok" }))
        .route("/refused", get(|| async { StatusCode::UNAUTHORIZED }))
        .route(
            "/ws",
            get(|ws: WebSocketUpgrade| async { ws.on_upgrade(echo) }),
        )
        .route(
            "/upload",
            post(|body: axum::body::Bytes| async move { body.len().to_string() }),
        )
        .route(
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

/// [`serve`] of [`test_app`] on a listener with `limits`, never stopped.
async fn serve_test_app(limits: TlsLimits) -> (u16, Fingerprint, Slots) {
    let (config, fingerprint) = make_server_config().unwrap();
    let tcp = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp.local_addr().unwrap().port();
    let listener = TlsListener::new(tcp, config, limits);
    let slots = listener.slots();
    tokio::spawn(serve(
        listener,
        test_app(),
        Arc::from(TOKEN),
        std::future::pending(),
    ));
    (port, fingerprint, slots)
}

/// Waits until every slot of `slots` is free again.
async fn all_free(slots: &Slots) {
    let deadline = Instant::now() + PATIENCE;
    while slots.open() != 0 {
        assert!(
            Instant::now() < deadline,
            "{} slots still taken",
            slots.open()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_silent_events_socket_gives_back_its_slot() {
    let (port, fingerprint, slots) = serve_test_app(limits(2)).await;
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
