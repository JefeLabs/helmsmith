//! Fake sources and declarations, for this crate's tests and other crates'.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use async_trait::async_trait;
use axum::extract::ws::Message;
use futures::{Sink, Stream};
use helmsmith_protocol::live::{
    EnumValue, LiveField, LiveFieldType, OrderKey, Shape, SourceDecl, Tone, Unit,
};
use tokio::sync::mpsc;
use tokio_util::sync::{CancellationToken, PollSender};

use crate::source::{FeedSender, FeedState, FeedUpdate, Source};

/// A source that starts its feed with a given state, then sends what a test
/// gives it; it counts its runs and keeps the sender it was last given.
pub struct FakeSource {
    decl: SourceDecl,
    first: FeedState,
    updates: tokio::sync::Mutex<mpsc::UnboundedReceiver<FeedUpdate>>,
    runs: AtomicUsize,
    running: AtomicBool,
    sender: Mutex<Option<FeedSender>>,
}

impl FakeSource {
    /// The fake, and where a test sends its updates.
    pub fn new(
        decl: SourceDecl,
        first: FeedState,
    ) -> (Arc<FakeSource>, mpsc::UnboundedSender<FeedUpdate>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let fake = Arc::new(FakeSource {
            decl,
            first,
            updates: tokio::sync::Mutex::new(rx),
            runs: AtomicUsize::new(0),
            running: AtomicBool::new(false),
            sender: Mutex::new(None),
        });
        (fake, tx)
    }

    /// How many times its feed was started.
    pub fn runs(&self) -> usize {
        self.runs.load(Ordering::SeqCst)
    }

    /// Whether its feed runs now.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// The sender of its last run, for a test to write the feed directly.
    pub fn sender(&self) -> Option<FeedSender> {
        self.sender
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[async_trait]
impl Source for FakeSource {
    fn declaration(&self) -> SourceDecl {
        self.decl.clone()
    }

    async fn run(&self, out: FeedSender, stop: CancellationToken) {
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.running.store(true, Ordering::SeqCst);
        out.replace(self.first.clone());
        *self.sender.lock().unwrap_or_else(PoisonError::into_inner) = Some(out.clone());
        let mut updates = self.updates.lock().await;
        loop {
            tokio::select! {
                () = stop.cancelled() => break,
                update = updates.recv() => match update {
                    Some(update) => out.send(update),
                    None => {
                        stop.cancelled().await;
                        break;
                    }
                },
            }
        }
        self.running.store(false, Ordering::SeqCst);
    }
}

/// A fake source of `decl` that starts with `first`, and where a test sends
/// its updates.
pub fn fake_source(
    decl: SourceDecl,
    first: FeedState,
) -> (Arc<dyn Source>, mpsc::UnboundedSender<FeedUpdate>) {
    let (fake, tx) = FakeSource::new(decl, first);
    (fake, tx)
}

fn field(key: &str, kind: LiveFieldType) -> LiveField {
    LiveField {
        key: key.into(),
        label: key.into(),
        kind,
        unit: None,
        values: Vec::new(),
        sortable: false,
    }
}

fn values(words: &[&str]) -> Vec<EnumValue> {
    words
        .iter()
        .map(|w| EnumValue {
            value: (*w).into(),
            label: (*w).into(),
            tone: Some(Tone::Neutral),
        })
        .collect()
}

/// Entries of `kind` (enum), `subject` and `text`.
pub fn entries_decl(id: &str) -> SourceDecl {
    let mut kind = field("kind", LiveFieldType::Enum);
    kind.values = values(&["agent", "intent", "alert"]);
    SourceDecl {
        id: id.into(),
        label: "Entries".into(),
        shape: Shape::Entries,
        live: true,
        fields: vec![
            kind,
            field("subject", LiveFieldType::Text),
            field("text", LiveFieldType::Text),
        ],
        key: None,
        order: Vec::new(),
        time: Some("t".into()),
        rate: 50,
    }
}

/// Points of `series` numbers, `s0`, `s1`….
pub fn points_decl(id: &str, series: usize) -> SourceDecl {
    SourceDecl {
        id: id.into(),
        label: "Points".into(),
        shape: Shape::Points,
        live: true,
        fields: (0..series)
            .map(|i| {
                let mut f = field(&format!("s{i}"), LiveFieldType::Number);
                f.unit = Some(Unit::Count);
                f
            })
            .collect(),
        key: None,
        order: Vec::new(),
        time: Some("t".into()),
        rate: 1,
    }
}

/// Rows of `name` (text, sortable) and `state` (enum `working`, `idle`),
/// ordered by state, then name.
pub fn rows_decl(id: &str) -> SourceDecl {
    let mut name = field("name", LiveFieldType::Text);
    name.sortable = true;
    let mut state = field("state", LiveFieldType::Enum);
    state.values = values(&["working", "idle"]);
    state.sortable = true;
    SourceDecl {
        id: id.into(),
        label: "Rows".into(),
        shape: Shape::Rows,
        live: true,
        fields: vec![name, state],
        key: Some("id".into()),
        order: vec![
            OrderKey {
                field: "state".into(),
                descending: false,
            },
            OrderKey {
                field: "name".into(),
                descending: false,
            },
        ],
        time: None,
        rate: 20,
    }
}

/// The server's end of an in-memory transport: what [`crate::socket::serve`]
/// reads and writes. A write waits while the peer's end holds `capacity`
/// messages unread.
pub struct MemoryServerEnd {
    from_peer: mpsc::Receiver<Message>,
    to_peer: PollSender<Message>,
}

/// The peer's end of an in-memory transport.
pub struct MemoryPeer {
    /// Frames to the server; dropping it ends the server's stream.
    pub to_server: mpsc::Sender<Message>,
    /// Frames from the server; it ends when the server lets go.
    pub from_server: mpsc::Receiver<Message>,
}

/// Both ends of an in-memory transport whose peer holds 8 unread messages.
pub fn memory_transport() -> (MemoryServerEnd, MemoryPeer) {
    memory_transport_with(8)
}

/// Both ends of an in-memory transport whose peer holds `capacity` unread
/// messages.
pub fn memory_transport_with(capacity: usize) -> (MemoryServerEnd, MemoryPeer) {
    let (to_server, from_peer) = mpsc::channel(1024);
    let (to_peer, from_server) = mpsc::channel(capacity.max(1));
    (
        MemoryServerEnd {
            from_peer,
            to_peer: PollSender::new(to_peer),
        },
        MemoryPeer {
            to_server,
            from_server,
        },
    )
}

impl Stream for MemoryServerEnd {
    type Item = Result<Message, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.from_peer.poll_recv(cx).map(|m| m.map(Ok))
    }
}

impl Sink<Message> for MemoryServerEnd {
    type Error = axum::Error;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.to_peer.poll_reserve(cx).map_err(axum::Error::new)
    }

    fn start_send(mut self: Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
        self.to_peer.send_item(item).map_err(axum::Error::new)
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        self.to_peer.close();
        Poll::Ready(Ok(()))
    }
}
