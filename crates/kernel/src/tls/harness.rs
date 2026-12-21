//! The HTTPS listener's test harness, for this crate's tests and, through
//! `test-util`, other crates' tests that drive a router over the listener:
//! a client that trusts only the listener's certificate, and a listener
//! serving a router of the test's own.
//!
//! Built for other crates' tests, it is not only test code, so it panics
//! with a message in place of `unwrap` and `expect`.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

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

use super::{
    make_server_config, serve, Slots, TlsLimits, TlsListener, HANDSHAKE_LIMIT, HEAD_LIMIT,
};

/// Far longer than anything here should take; only guards against a hang.
pub const PATIENCE: Duration = Duration::from_secs(15);
/// The token [`serve_app`] serves with.
pub const TOKEN: &str = "test-token";

/// The daemon's limits, with `max_open` slots, all of which one address
/// may hold.
#[must_use]
pub fn limits(max_open: usize) -> TlsLimits {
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
pub struct Pinned {
    pinned: Fingerprint,
    /// The end-entity certificate last shown, if any.
    pub shown: Mutex<Option<Vec<u8>>>,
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
        // Nothing under the lock can leave the certificate half written.
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner) = Some(end_entity.to_vec());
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
///
/// # Panics
///
/// When rustls refuses `versions`.
#[must_use]
pub fn client_config(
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
        .unwrap_or_else(|e| panic!("the protocol versions are refused: {e}"))
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    (Arc::new(config), verifier)
}

/// A TLS connection to `port` on 127.0.0.1 with `config`.
///
/// # Errors
///
/// When the connection is refused or the handshake fails.
///
/// # Panics
///
/// When the handshake neither ends nor fails within [`PATIENCE`].
pub async fn connect(
    port: u16,
    config: Arc<ClientConfig>,
) -> io::Result<client::TlsStream<TcpStream>> {
    let exchange = async {
        let tcp = TcpStream::connect(("127.0.0.1", port)).await?;
        let name = ServerName::try_from("127.0.0.1")
            .unwrap_or_else(|e| panic!("127.0.0.1 is not a server name: {e}"));
        TlsConnector::from(config).connect(name, tcp).await
    };
    tokio::time::timeout(PATIENCE, exchange)
        .await
        .unwrap_or_else(|_| panic!("the handshake neither ended nor failed"))
}

/// A TLS 1.3 connection to `port` that trusts only `pinned`.
///
/// # Panics
///
/// When the handshake fails.
pub async fn connect_13(port: u16, pinned: &Fingerprint) -> client::TlsStream<TcpStream> {
    let (config, _) = client_config(pinned, &[&rustls::version::TLS13]);
    connect(port, config)
        .await
        .unwrap_or_else(|e| panic!("the handshake failed: {e}"))
}

/// [`serve`] of `app` with [`TOKEN`] on a listener on 127.0.0.1 with
/// `limits` and a certificate of its own, never stopped. Gives the port,
/// the certificate's fingerprint and the listener's slots.
///
/// # Panics
///
/// When no certificate can be made or no port bound.
pub async fn serve_app(app: Router, limits: TlsLimits) -> (u16, Fingerprint, Slots) {
    let (config, fingerprint) =
        make_server_config().unwrap_or_else(|e| panic!("no server configuration: {e}"));
    let tcp = TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap_or_else(|e| panic!("no port bound: {e}"));
    let port = tcp
        .local_addr()
        .unwrap_or_else(|e| panic!("no local address: {e}"))
        .port();
    let listener = TlsListener::new(tcp, config, limits);
    let slots = listener.slots();
    tokio::spawn(serve(
        listener,
        app,
        Arc::from(TOKEN),
        std::future::pending(),
    ));
    (port, fingerprint, slots)
}

/// Waits until every slot of `slots` is free again.
///
/// # Panics
///
/// When a slot is still taken after [`PATIENCE`].
pub async fn all_free(slots: &Slots) {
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
