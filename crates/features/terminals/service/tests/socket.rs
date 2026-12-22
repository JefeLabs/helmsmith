//! A terminal's socket, over loopback, and closing the terminals of an agent that closed.

mod common;

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::WebSocketUpgrade;
use axum::routing::get;
use axum::Router;
use chrono::Utc;
use common::{eventually, read_until, World, ECHO, EXIT, IGNORE, PATIENCE};
use futures::{SinkExt as _, StreamExt as _};
use helmsmith_kernel::events::EventBus;
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::{
    TerminalClientFrame, TerminalServerFrame, CLOSE_TAKEN_OVER, MAX_FRAME_BYTES, REPLAY_BYTES,
};
use helmsmith_terminals_service::{socket, StillOpen};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::broadcast;
use tokio::time::{timeout, timeout_at, Instant};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tokio_util::sync::CancellationToken;

type Peer = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Serves the terminal at `/stream`, attaching for each request, and answers its URL.
async fn serve(world: &World, agent: AgentId, id: TerminalId) -> String {
    let service = world.service.clone();
    let app = Router::new().route(
        "/stream",
        get(move |ws: WebSocketUpgrade| async move {
            let attachment = service
                .attach(agent, id)
                .await
                .unwrap_or_else(|e| panic!("not attached: {e}"));
            ws.on_upgrade(move |socket| socket::serve(socket, attachment))
        }),
    );
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap_or_else(|e| panic!("no listener: {e}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|e| panic!("no address: {e}"));
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("ws://{address}/stream")
}

async fn connect(url: &str) -> Peer {
    let (peer, _) = tokio_tungstenite::connect_async(url)
        .await
        .unwrap_or_else(|e| panic!("not connected: {e}"));
    peer
}

/// The next frame that is not a ping or a pong.
async fn next(peer: &mut Peer, within: Duration) -> Message {
    let deadline = Instant::now() + within;
    loop {
        match timeout_at(deadline, peer.next()).await {
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
            Ok(Some(Ok(frame))) => return frame,
            Ok(Some(Err(e))) => panic!("the socket failed: {e}"),
            Ok(None) => panic!("the socket ended"),
            Err(_) => panic!("no frame in {within:?}"),
        }
    }
}

fn server_frame(frame: &Message) -> TerminalServerFrame {
    let Message::Text(text) = frame else {
        panic!("not a text frame");
    };
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not a server frame: {e}"))
}

/// The first frame, the replay's, and then exactly the bytes it names.
async fn replay(peer: &mut Peer) -> (bool, String) {
    let TerminalServerFrame::Replay { cut, bytes } = server_frame(&next(peer, PATIENCE).await)
    else {
        panic!("the first frame is not the replay's");
    };
    let mut replayed = Vec::new();
    while (replayed.len() as u64) < bytes {
        let Message::Binary(more) = next(peer, PATIENCE).await else {
            panic!("a text frame inside the replay");
        };
        assert!(more.len() <= MAX_FRAME_BYTES);
        replayed.extend_from_slice(&more);
    }
    assert_eq!(replayed.len() as u64, bytes, "a live byte in the replay");
    (cut, String::from_utf8_lossy(&replayed).into_owned())
}

/// What the binary frames hold until it holds `marker`.
async fn printed(peer: &mut Peer, marker: &str) -> String {
    let mut bytes = Vec::new();
    loop {
        let Message::Binary(more) = next(peer, PATIENCE).await else {
            panic!("a text frame before {marker:?}");
        };
        bytes.extend_from_slice(&more);
        let text = String::from_utf8_lossy(&bytes);
        if text.contains(marker) {
            return text.into_owned();
        }
    }
}

async fn send(peer: &mut Peer, frame: Message) {
    peer.send(frame)
        .await
        .unwrap_or_else(|e| panic!("not sent: {e}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_replay_frame_names_its_length() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut attached = world.attach(agent, id).await;
    attached.input.try_write("first\r".into()).unwrap();
    read_until(&mut attached, "got:first", PATIENCE).await;
    drop(attached);

    let mut peer = connect(&serve(&world, agent, id).await).await;
    let (cut, replayed) = replay(&mut peer).await;
    assert!(!cut);
    assert!(replayed.contains("ready") && replayed.contains("got:first"));
    send(&mut peer, Message::binary("x\r")).await;
    let live = printed(&mut peer, "got:x").await;
    assert!(!live.contains("ready") && !live.contains("got:first"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_replay_comes_in_frames_and_says_it_is_cut() {
    let world = World::new(
        "i=0; while [ $i -lt 300 ]; do i=$((i+1)); printf '%01024d\\n' 0; done; \
         printf 'last\\n'; sleep 300",
    );
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut attached = world.attach(agent, id).await;
    read_until(&mut attached, "last", PATIENCE).await;
    drop(attached);
    let mut peer = connect(&serve(&world, agent, id).await).await;
    let (cut, replayed) = replay(&mut peer).await;
    assert!(cut && replayed.contains("last"));
    assert_eq!(replayed.len(), REPLAY_BYTES);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resize_frame_sizes_the_terminal_and_an_unknown_one_is_skipped() {
    let world = World::new("printf 'ready\\n'; while read -r line; do stty size; done");
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut peer = connect(&serve(&world, agent, id).await).await;
    for text in ["not json", r#"{"type":"made_up"}"#] {
        send(&mut peer, Message::text(text)).await;
    }
    let resize = TerminalClientFrame::Resize {
        cols: 120,
        rows: 40,
    };
    let resize = serde_json::to_string(&resize).unwrap();
    send(&mut peer, Message::text(resize)).await;
    send(&mut peer, Message::binary("\r")).await;
    replay(&mut peer).await;
    printed(&mut peer, "40 120").await;
    let size = world.service.list(agent)[0].size;
    assert_eq!((size.cols, size.rows), (120, 40));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_is_the_last_frame_before_a_clean_close() {
    let world = World::new(EXIT);
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut peer = connect(&serve(&world, agent, id).await).await;
    replay(&mut peer).await;
    send(&mut peer, Message::binary("\r")).await;
    let last = loop {
        match next(&mut peer, PATIENCE).await {
            Message::Binary(_) => {}
            frame => break server_frame(&frame),
        }
    };
    assert_eq!(last, TerminalServerFrame::Ended { code: Some(3) });
    let Message::Close(Some(close)) = next(&mut peer, PATIENCE).await else {
        panic!("not closed after its end");
    };
    assert_eq!(u16::from(close.code), 1000);
}

/// Sends `line` until the shell answers it, as a person types again after the terminal said
/// their input was dropped (what the socket before still had queued fills the shell's input
/// for a while); answers what was printed until then, the replay left out.
async fn typed_until_echoed(peer: &mut Peer, line: &'static str) -> String {
    let answer = format!("got:{line}");
    let typed = format!("{line}\r");
    let mut printed = String::new();
    let deadline = Instant::now() + PATIENCE;
    while !printed.contains(&answer) {
        assert!(Instant::now() < deadline, "{line:?} was never answered");
        send(peer, Message::binary(typed.clone())).await;
        let until = Instant::now() + Duration::from_millis(200);
        while let Ok(Some(Ok(frame))) = timeout_at(until, peer.next()).await {
            if let Message::Binary(more) = frame {
                printed.push_str(&String::from_utf8_lossy(&more));
            }
        }
    }
    printed
}

/// The first sends without pause, its frames batched so the socket always has the next one in
/// hand, when the second takes over and types at once, before the first has its close: the
/// first is told within 2 s, and nothing it sends reaches the shell after the second's input.
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_that_is_taken_over_is_told_at_once_and_fenced_off() {
    // It prints nothing for the first's lines until the second's has come, so the socket has
    // nothing of its own to send; after that, each of the first's lines prints `late`. It reads
    // as fast as they come. What the first sent before the takeover is all read before the
    // second's line.
    let world = World::new(
        "stty -echo; printf 'ready\\n'; exec /usr/bin/awk \
         '/^typed/ { if (seen) { print \"late\"; fflush() } next } \
         { seen = 1; print \"got:\" $0; fflush() }'",
    );
    let agent = AgentId::new();
    let id = world.open(agent);
    let url = serve(&world, agent, id).await;
    let mut first = connect(&url).await;
    replay(&mut first).await;
    // Frames written straight to the connection, many megabytes at a time, faster than any
    // socket reads them: the first's socket always has the next one in hand.
    let MaybeTlsStream::Plain(tcp) = first.into_inner() else {
        panic!("not a plain connection");
    };
    let (mut from, mut to) = tcp.into_split();
    let typing = tokio::spawn(async move {
        // FIN and binary; masked, 6 bytes; a mask of zeros; `typed\r`.
        let frame = [0x82, 0x86, 0, 0, 0, 0, b't', b'y', b'p', b'e', b'd', b'\r'];
        let batch = frame.repeat(4 * 1024 * 1024 / frame.len());
        while to.write_all(&batch).await.is_ok() {}
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    let mut second = connect(&url).await;
    let taken = Instant::now();
    let told = tokio::spawn(async move {
        // The server's close: unmasked, 12 bytes (`taken_over`), the code first.
        let [high, low] = CLOSE_TAKEN_OVER.to_be_bytes();
        let close = [0x88, 12, high, low];
        let mut read = Vec::new();
        let mut chunk = vec![0; 64 * 1024];
        loop {
            match from.read(&mut chunk).await {
                Ok(0) | Err(_) => return None,
                Ok(n) => read.extend_from_slice(&chunk[..n]),
            }
            if read.windows(close.len()).any(|w| w == close) {
                return Some(taken.elapsed());
            }
        }
    });
    replay(&mut second).await;
    let mut live = typed_until_echoed(&mut second, "second").await;
    // What else the shell answers for a moment after.
    while let Ok(Some(Ok(Message::Binary(more)))) =
        timeout(Duration::from_millis(500), second.next()).await
    {
        live.push_str(&String::from_utf8_lossy(&more));
    }
    assert!(
        !live.contains("late"),
        "the first reached the shell after the second"
    );
    let told = timeout(Duration::from_secs(5), told).await;
    typing.abort();
    let told = told.unwrap_or_else(|_| panic!("the first was not told within 5 s"));
    let after = told.unwrap().unwrap_or_else(|| panic!("no 4001 close"));
    assert!(after < Duration::from_secs(2), "told after {after:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_that_reads_nothing_is_told_of_its_dropped_input_once() {
    let world = World::new(IGNORE);
    let agent = AgentId::new();
    let id = world.open(agent);
    let peer = connect(&serve(&world, agent, id).await).await;
    let (mut to, mut from) = peer.split();
    // Whole lines, so the terminal keeps them for a reader and is full with them.
    let line = [b'a'; 63].into_iter().chain(*b"\r");
    let frame: Vec<u8> = line.cycle().take(MAX_FRAME_BYTES).collect();
    let sending = tokio::spawn(async move {
        for _ in 0..100 {
            to.send(Message::binary(frame.clone())).await.unwrap();
        }
        to
    });
    let mut told = Vec::new();
    let mut until = Instant::now() + PATIENCE;
    while let Ok(frame) = timeout_at(until, from.next()).await {
        let frame = frame.unwrap().unwrap();
        if frame.is_text() {
            if let TerminalServerFrame::InputDropped { bytes } = server_frame(&frame) {
                told.push(bytes);
                until = Instant::now() + Duration::from_secs(1);
            }
        }
    }
    assert_eq!(told, [MAX_FRAME_BYTES as u64], "at the first drop, once");
    drop(timeout(PATIENCE, sending).await.unwrap().unwrap());
}

/// A frame longer than a frame may be is never given to the shell, and the peer is told.
#[tokio::test(flavor = "multi_thread")]
async fn an_input_frame_past_the_limit_is_dropped_and_told() {
    let world = World::new(ECHO);
    let agent = AgentId::new();
    let id = world.open(agent);
    let mut peer = connect(&serve(&world, agent, id).await).await;
    replay(&mut peer).await;
    let mut big = vec![b'a'; MAX_FRAME_BYTES];
    big.extend_from_slice(b"\r");
    send(&mut peer, Message::binary(big)).await;
    let told = loop {
        if let frame @ Message::Text(_) = next(&mut peer, PATIENCE).await {
            break server_frame(&frame);
        }
    };
    let bytes = MAX_FRAME_BYTES as u64 + 1;
    assert_eq!(told, TerminalServerFrame::InputDropped { bytes });
    send(&mut peer, Message::binary("after\r")).await;
    let printed = printed(&mut peer, "got:after").await;
    assert!(
        !printed.contains("got:aaaa"),
        "the long frame reached the shell"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn follow_closes_closes_the_terminals_of_a_closed_agent() {
    let world = World::new(IGNORE);
    let (mercury, venus) = (AgentId::new(), AgentId::new());
    for agent in [mercury, mercury, venus] {
        world.open(agent);
    }
    let bus = EventBus::new(16);
    let live = bus.subscribe(None).unwrap().live;
    let cancel = CancellationToken::new();
    let nobody_asks: StillOpen = Arc::new(|_| panic!("nothing was missed"));
    let following = world
        .service
        .follow_closes(live, cancel.clone(), nobody_asks);
    bus.publish(EventKind::AgentClosed { agent_id: mercury });
    eventually("the closed agent's terminals end", PATIENCE, || {
        world.service.list(mercury).is_empty()
    })
    .await;
    assert_eq!(world.service.list(venus).len(), 1);
    cancel.cancel();
    timeout(PATIENCE, following).await.unwrap().unwrap();
    assert_eq!(world.service.list(venus).len(), 1, "the stop ends them");
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_lag_follow_closes_asks_which_agents_are_still_open() {
    let world = World::new(IGNORE);
    let (mercury, venus) = (AgentId::new(), AgentId::new());
    world.open(mercury);
    world.open(venus);
    let (events, live) = broadcast::channel(1);
    for (seq, agent_id) in [(1, mercury), (2, AgentId::new()), (3, AgentId::new())] {
        let event = Event {
            seq,
            at: Utc::now(),
            kind: EventKind::AgentClosed { agent_id },
        };
        assert!(events.send(event).is_ok());
    }
    let still_open: StillOpen = Arc::new(move |agent| Box::pin(async move { agent == venus }));
    let _following = world
        .service
        .follow_closes(live, CancellationToken::new(), still_open);
    eventually("the missed agent's terminal ends", PATIENCE, || {
        world.service.list(mercury).is_empty()
    })
    .await;
    assert_eq!(world.service.list(venus).len(), 1);
}
