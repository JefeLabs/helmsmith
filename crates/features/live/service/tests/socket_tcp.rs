//! The live socket over real TCP on the loopback, on the real clock, with
//! short timings and bounds of ten times them or more.

use std::io::{Read, Write};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_live_service::routes::live::{routes, LiveRoutes};
use helmsmith_live_service::socket::Timing;
use helmsmith_live_service::testing::{entries_decl, points_decl, FakeSource};
use helmsmith_live_service::{FeedState, FeedUpdate, LiveService, Point, Registry, Source};
use helmsmith_protocol::live::{
    LiveClientFrame, LiveCode, LiveServerFrame, LiveState, LiveSubscription, LiveWindow, LIVE_PATH,
    MAX_BATCH_BYTES,
};
use tokio_tungstenite::tungstenite::{self, Message};

/// Short timings: a write is given up after 300 ms, and a peer silent for a
/// second is let go.
const SHORT: Timing = Timing {
    ping: Duration::from_millis(250),
    silence: Duration::from_secs(1),
    write: Duration::from_millis(300),
    batch_every: Duration::from_millis(50),
    reset_span: Duration::from_secs(1),
    message_span: Duration::from_secs(5),
};

type Client =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn serve_live(live: Option<LiveService>) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    let router = routes(LiveRoutes { live });
    tokio::spawn(async move { axum::serve(listener, router).await });
    addr
}

async fn connect(addr: SocketAddr) -> Result<Client, tungstenite::Error> {
    tokio_tungstenite::connect_async(format!("ws://{addr}{LIVE_PATH}"))
        .await
        .map(|(client, _)| client)
}

/// The status and body of a refused upgrade.
fn refusal(result: Result<Client, tungstenite::Error>) -> (u16, String) {
    match result {
        Err(tungstenite::Error::Http(response)) => (
            response.status().as_u16(),
            String::from_utf8_lossy(response.body().as_deref().unwrap_or_default()).into_owned(),
        ),
        Err(other) => panic!("another error: {other}"),
        Ok(_) => panic!("the upgrade was taken"),
    }
}

fn sub(n: u32, source: &str, fields: &[&str], window: LiveWindow) -> LiveSubscription {
    LiveSubscription {
        sub: n,
        source: source.into(),
        fields: fields.iter().map(|f| (*f).to_string()).collect(),
        sort: None,
        filter: None,
        window,
    }
}

fn subscribe_text(subs: Vec<LiveSubscription>) -> String {
    serde_json::to_string(&LiveClientFrame::Subscribe { subs }).unwrap_or_else(|e| panic!("{e}"))
}

/// Waits, within `bound`, until `done` holds; panics with `what` otherwise.
async fn until(bound: Duration, what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < bound, "{what} within {bound:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A client's text frame: masked, as every frame from a client is.
fn masked_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mask = [0x37, 0xfa, 0x21, 0x3d];
    let mut frame = vec![0x80 | opcode];
    match payload.len() {
        n if n < 126 => frame.push(0x80 | u8::try_from(n).unwrap_or_else(|e| panic!("{e}"))),
        n => {
            frame.push(0x80 | 126);
            frame.extend_from_slice(
                &u16::try_from(n)
                    .unwrap_or_else(|e| panic!("{e}"))
                    .to_be_bytes(),
            );
        }
    }
    frame.extend_from_slice(&mask);
    frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    frame
}

/// A raw connection with a 4 KiB receive buffer, upgraded and subscribed by
/// hand. It never reads after the upgrade.
fn stuck_host(addr: SocketAddr, subscribe: &str) -> std::net::TcpStream {
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None)
        .unwrap_or_else(|e| panic!("{e}"));
    socket
        .set_recv_buffer_size(4096)
        .unwrap_or_else(|e| panic!("{e}"));
    socket
        .connect(&addr.into())
        .unwrap_or_else(|e| panic!("{e}"));
    let mut stream: std::net::TcpStream = socket.into();
    stream
        .write_all(
            format!(
                "GET {LIVE_PATH} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream
            .read_exact(&mut byte)
            .unwrap_or_else(|e| panic!("{e}"));
        head.push(byte[0]);
    }
    assert!(
        head.starts_with(b"HTTP/1.1 101"),
        "{}",
        String::from_utf8_lossy(&head)
    );
    stream
        .write_all(&masked_frame(0x1, subscribe.as_bytes()))
        .unwrap_or_else(|e| panic!("{e}"));
    stream
}

/// How long the stuck host waits to be let go: far past
/// [`STUCK_HOST_PATIENCE`], so it never falls silent while the test waits.
const STUCK_HOST_TALKS_FOR: Duration = Duration::from_secs(90);
/// How long the test waits for the stuck host to be let go.
const STUCK_HOST_PATIENCE: Duration = Duration::from_secs(30);

/// Tells the stuck host the test is done with it when dropped, a failing
/// test's too, so the runtime is not kept waiting for it.
struct DoneWithIt(Arc<AtomicBool>);

impl Drop for DoneWithIt {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Why the stuck host stopped talking.
#[derive(Debug, PartialEq, Eq)]
enum Stopped {
    /// A write failed: the daemon let it go.
    LetGo,
    /// The test was done with it.
    Told,
    /// It gave up waiting, and fell silent.
    GaveUp,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_that_stops_reading_is_let_go_and_holds_nothing() {
    let tasks = TaskScope::new();
    let (points, _) = FakeSource::new(points_decl("own:runtime", 2), FeedState::points());
    let sources: Vec<Arc<dyn Source>> = vec![points.clone()];
    let registry = Registry::new(sources).with_linger(Duration::from_secs(1));
    let live = LiveService::new(registry, tasks.clone()).with_timing(SHORT);
    let addr = serve_live(Some(live.clone())).await;
    let window = LiveWindow::Seconds(600);
    let text = subscribe_text(vec![sub(1, "own:runtime", &["s0", "s1"], window)]);

    let mut stuck = tokio::task::spawn_blocking({
        let text = text.clone();
        move || stuck_host(addr, &text)
    })
    .await
    .unwrap();
    let out = loop {
        if let Some(out) = points.sender() {
            break out;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    // Points until the test ends it, however long the stuck host takes to
    // fill.
    let sending = tokio::spawn(async move {
        let mut t = 1_700_000_000_000_i64;
        loop {
            for i in 0..1000 {
                t += 1;
                out.send(FeedUpdate::Point(Point {
                    t,
                    values: vec![Some(f64::from(i)), Some(1.0 / f64::from(i + 1))],
                }));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    // The stuck host keeps talking, every 200 ms (its silence is let go at
    // 1 s), until it is let go or the test is done with it: only its unread
    // writes can end it, however long they take to fill.
    let done_with_it = DoneWithIt(Arc::new(AtomicBool::new(false)));
    let pinging = tokio::task::spawn_blocking({
        let done_with_it = done_with_it.0.clone();
        move || {
            let gives_up = Instant::now() + STUCK_HOST_TALKS_FOR;
            while !done_with_it.load(Ordering::SeqCst) {
                if stuck.write_all(&masked_frame(0x9, b"")).is_err() {
                    return Stopped::LetGo;
                }
                if Instant::now() > gives_up {
                    return Stopped::GaveUp;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Stopped::Told
        }
    });

    let mut client = connect(addr).await.unwrap();
    client.send(Message::Text(text.into())).await.unwrap();
    let reset = loop {
        let message = tokio::time::timeout(Duration::from_secs(10), client.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Message::Text(text) = message {
            break serde_json::from_str::<LiveServerFrame>(&text).unwrap();
        }
    };
    assert!(matches!(reset, LiveServerFrame::Reset(r) if r.sub == 1));
    let reading = tokio::spawn(async move { while let Some(Ok(_)) = client.next().await {} });

    let mut largest = 0;
    // Patience, not the property: how soon the buffers fill depends on the
    // machine's load.
    until(STUCK_HOST_PATIENCE, "the stuck host let go", || {
        largest = largest.max(live.largest_waiting_bytes());
        live.counts() == (1, 1)
    })
    .await;
    // It was let go while it still talked, so not for its silence.
    drop(done_with_it);
    let stopped = pinging.await.unwrap();
    assert_ne!(stopped, Stopped::GaveUp);
    assert!(largest <= MAX_BATCH_BYTES, "{largest}");
    reading.abort();
    until(Duration::from_secs(10), "the second socket let go", || {
        live.counts() == (0, 0)
    })
    .await;
    until(Duration::from_secs(10), "the feed stopped", || {
        !points.is_running()
    })
    .await;
    sending.abort();
    tasks.cancel();
}

fn activity_service(tasks: &TaskScope) -> LiveService {
    let (activity, _) = FakeSource::new(entries_decl("own:activity"), FeedState::entries());
    let sources: Vec<Arc<dyn Source>> = vec![activity];
    LiveService::new(Registry::new(sources), tasks.clone())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_seventeenth_socket_is_refused_before_the_upgrade() {
    let tasks = TaskScope::new();
    let live = activity_service(&tasks);
    let addr = serve_live(Some(live.clone())).await;
    let mut open = Vec::new();
    for _ in 0..16 {
        open.push(connect(addr).await.unwrap());
    }
    let (status, body) = refusal(connect(addr).await);
    assert_eq!(status, 429);
    assert!(body.contains("too_many_live_connections"), "{body}");
    let mut first = open.remove(0);
    first.close(None).await.unwrap();
    until(Duration::from_secs(10), "a slot given back", || {
        live.counts().0 == 15
    })
    .await;
    open.push(connect(addr).await.unwrap());
    assert_eq!(live.counts().0, 16);
    tasks.cancel();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_with_no_live_service_answers_live_unavailable() {
    let addr = serve_live(None).await;
    let (status, body) = refusal(connect(addr).await);
    assert_eq!(status, 503);
    assert!(body.contains("live_unavailable"), "{body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_hundred_and_twenty_ninth_subscription_is_refused() {
    let tasks = TaskScope::new();
    let live = activity_service(&tasks);
    let addr = serve_live(Some(live.clone())).await;
    let mut held = Vec::new();
    for socket in 0..2 {
        let mut client = connect(addr).await.unwrap();
        let subs = (1..=64)
            .map(|n| sub(n, "own:activity", &["text"], LiveWindow::Entries(10)))
            .collect();
        client
            .send(Message::Text(subscribe_text(subs).into()))
            .await
            .unwrap();
        until(Duration::from_secs(10), "the subscriptions counted", || {
            live.counts().1 == 64 * (socket + 1)
        })
        .await;
        held.push(client);
    }
    let mut third = connect(addr).await.unwrap();
    let one = vec![sub(1, "own:activity", &["text"], LiveWindow::Entries(10))];
    third
        .send(Message::Text(subscribe_text(one).into()))
        .await
        .unwrap();
    let refused = loop {
        let message = tokio::time::timeout(Duration::from_secs(10), third.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Message::Text(text) = message {
            break serde_json::from_str::<LiveServerFrame>(&text).unwrap();
        }
    };
    assert_eq!(
        refused,
        LiveServerFrame::State {
            sub: 1,
            state: LiveState::Refused,
            code: Some(LiveCode::TooManySubscriptions),
        }
    );
    assert_eq!(live.counts(), (3, 128));
    tasks.cancel();
}
