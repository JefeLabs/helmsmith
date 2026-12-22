//! Fake sources and declarations, for this crate's tests and other crates'.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use helmsmith_protocol::live::{
    EnumValue, LiveField, LiveFieldType, OrderKey, Shape, SourceDecl, Tone, Unit,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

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
