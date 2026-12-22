//! What a page may say to the app.

use serde::Deserialize;

/// The longest message a page may send; a longer one is dropped unread.
const MESSAGE_MOST: usize = 4096;

/// A message a document page sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageMessage {
    /// It can take its document now.
    Ready,
    /// It took the pointer or the keyboard: its tab is to be the active one.
    Activated,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    kind: String,
}

impl PageMessage {
    /// The message `json` holds: only `{"kind":"ready"}` or `{"kind":"activated"}`, at most
    /// 4 KiB. Anything else is `None`, and is dropped.
    pub fn parse(json: &str) -> Option<Self> {
        if json.len() > MESSAGE_MOST {
            return None;
        }
        let said: Said = serde_json::from_str(json).ok()?;
        match said.kind.as_str() {
            "ready" => Some(Self::Ready),
            "activated" => Some(Self::Activated),
            _ => None,
        }
    }
}
