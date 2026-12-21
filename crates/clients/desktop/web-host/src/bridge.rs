//! What a page may say to the app.

use serde::Deserialize;

/// The longest message a page may send; a longer one is dropped unread.
const MESSAGE_MOST: usize = 4096;

/// A message a document page sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageMessage {
    /// It can take its document now.
    Ready,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    kind: String,
}

impl PageMessage {
    /// The message `json` holds: only `{"kind":"ready"}`, at most 4 KiB. Anything else is
    /// `None`, and is dropped.
    pub fn parse(json: &str) -> Option<Self> {
        if json.len() > MESSAGE_MOST {
            return None;
        }
        let said: Said = serde_json::from_str(json).ok()?;
        (said.kind == "ready").then_some(Self::Ready)
    }
}
