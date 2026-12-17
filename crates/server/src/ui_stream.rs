//! Encoder for the Vercel AI SDK "UI message stream" (SSE) wire format.

use helmsmith_protocol::parts::PartKind;
use serde::Serialize;

/// Response header that marks a UI message stream.
pub const STREAM_HEADER: (&str, &str) = ("x-vercel-ai-ui-message-stream", "v1");

/// Terminal sentinel event.
pub const DONE_SSE: &str = "data: [DONE]\n\n";

/// One UI message stream chunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Chunk {
    Start {
        #[serde(rename = "messageId")]
        message_id: String,
    },
    StartStep,
    TextStart {
        id: String,
    },
    TextDelta {
        id: String,
        delta: String,
    },
    TextEnd {
        id: String,
    },
    ReasoningStart {
        id: String,
    },
    ReasoningDelta {
        id: String,
        delta: String,
    },
    ReasoningEnd {
        id: String,
    },
    /// A part row, its part folded, sent again whole with each change.
    DataPart {
        id: String,
        data: PartData,
    },
    /// The running thought's count; `transient`: never kept in the message.
    DataThinking {
        id: String,
        data: ThinkingData,
        transient: bool,
    },
    FinishStep,
    Finish,
    Error {
        #[serde(rename = "errorText")]
        error_text: String,
    },
}

/// A `data-part` chunk's data: the row's `seq`, `rev` and `kind`, and its
/// part folded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PartData {
    pub seq: u64,
    pub rev: u64,
    pub kind: PartKind,
    pub part: serde_json::Value,
}

/// A `data-thinking` chunk's data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThinkingData {
    #[serde(rename = "estimatedTokens")]
    pub estimated_tokens: u64,
}

impl Chunk {
    /// Encode as one SSE event: `data: {json}\n\n`. JSON escaping guarantees
    /// no raw newline inside the data line.
    pub fn to_sse(&self) -> String {
        let json = serde_json::to_string(self).expect("chunk serialization is infallible");
        format!("data: {json}\n\n")
    }
}

/// Canonical stream used by the golden fixture and the web contract test.
pub fn golden_transcript() -> String {
    let chunks = [
        Chunk::Start {
            message_id: "msg_golden".into(),
        },
        Chunk::StartStep,
        Chunk::TextStart { id: "t1".into() },
        Chunk::TextDelta {
            id: "t1".into(),
            delta: "Hello".into(),
        },
        Chunk::TextDelta {
            id: "t1".into(),
            delta: " \"world\"\nCaf\u{e9}".into(),
        },
        Chunk::TextEnd { id: "t1".into() },
        Chunk::FinishStep,
        Chunk::Finish,
    ];
    let mut out: String = chunks.iter().map(Chunk::to_sse).collect();
    out.push_str(DONE_SSE);
    out
}

/// Canonical stream of a turn's cards, used by its golden fixture: a
/// thought with its count, a text, and a tool call sent again when it
/// completes. Each part's keys are in sorted order at every level, so its
/// bytes are the same whether or not `serde_json` keeps insertion order (a
/// crate of the Cargo workspace turns that on for the whole build).
pub fn cards_transcript() -> String {
    let call = |rev: u64, status: &str, content: serde_json::Value| Chunk::DataPart {
        id: "m3".into(),
        data: PartData {
            seq: 4,
            rev,
            kind: PartKind::ToolCall,
            part: serde_json::json!({
                "_meta": {"more": false, "tool": "Bash"},
                "content": content,
                "kind": "execute",
                "locations": [],
                "status": status,
                "title": "cargo test",
                "toolCallId": "toolu_01",
            }),
        },
    };
    let output = serde_json::json!([{
        "content": {"text": "test result: ok. 12 passed", "type": "text"},
        "type": "content",
    }]);
    let chunks = [
        Chunk::Start {
            message_id: "msg_cards".into(),
        },
        Chunk::StartStep,
        Chunk::ReasoningStart { id: "m1".into() },
        Chunk::ReasoningDelta {
            id: "m1".into(),
            delta: "Reading the tests first.".into(),
        },
        Chunk::DataThinking {
            id: "m1".into(),
            data: ThinkingData {
                estimated_tokens: 240,
            },
            transient: true,
        },
        Chunk::ReasoningEnd { id: "m1".into() },
        Chunk::TextStart { id: "m2".into() },
        Chunk::TextDelta {
            id: "m2".into(),
            delta: "All 12 tests pass.".into(),
        },
        Chunk::TextEnd { id: "m2".into() },
        call(0, "pending", serde_json::json!([])),
        call(1, "completed", output),
        Chunk::FinishStep,
        Chunk::Finish,
    ];
    let mut out: String = chunks.iter().map(Chunk::to_sse).collect();
    out.push_str(DONE_SSE);
    out
}
