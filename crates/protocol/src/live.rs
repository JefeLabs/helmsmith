//! Live data: the frames of the socket `GET /v1/live`, the declarations of
//! the daemon's live sources, and the bounds both sides keep.
//!
//! Every value a frame carries is an array in the order of its `columns`,
//! never an object keyed by a field's name.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The path of the live socket.
pub const LIVE_PATH: &str = "/v1/live";
/// The most bytes of a source's id, `<owner>:<name>`.
pub const MAX_SOURCE_ID_BYTES: usize = 128;
/// The most fields a source declares.
pub const MAX_DECLARED_FIELDS: usize = 32;
/// The most fields a subscription to rows asks for.
pub const MAX_ROW_FIELDS: usize = 12;
/// The most fields a subscription to points asks for.
pub const MAX_POINT_FIELDS: usize = 8;
/// The most fields a subscription to entries asks for.
pub const MAX_ENTRY_FIELDS: usize = 8;
/// The most rows of a window.
pub const MAX_ROWS: u16 = 200;
/// The most points of a window, in each series.
pub const MAX_POINTS: u32 = 5_000;
/// The longest window of points by time, in seconds.
pub const MAX_SECONDS: u32 = 3_600;
/// The most entries of a window.
pub const MAX_ENTRIES: u16 = 500;
/// A text value is cut at this many characters, then stripped of control
/// characters.
pub const MAX_TEXT_CHARS: usize = 256;
/// The most bytes of a row's key; a longer one is refused when it is written.
pub const MAX_KEY_BYTES: usize = 128;
/// The most subscriptions one socket holds.
pub const MAX_SUBS_PER_SOCKET: usize = 64;
/// The most subscriptions one daemon holds, over all its sockets.
pub const MAX_SUBS: usize = 128;
/// The most live sockets one daemon holds.
pub const MAX_LIVE_SOCKETS: usize = 16;
/// The most bytes of one message from the host.
pub const MAX_CLIENT_MESSAGE_BYTES: usize = 16 * 1024;
/// The most entries of one list in a message from the host.
pub const MAX_LIST: usize = 64;
/// The highest `sub` number.
pub const MAX_SUB: u32 = 1 << 31;
/// The most bytes of one encoded batch.
pub const MAX_BATCH_BYTES: usize = 64 * 1024;
/// The most bytes of one encoded reset frame, `type` and `columns` included.
pub const MAX_RESET_BYTES: usize = 1024 * 1024;
/// The WebSocket close code for a host that broke the socket's rules.
pub const CLOSE_POLICY: u16 = 1008;

/// What one update of a source is, and what its window holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Rows by key, kept in the declared order.
    Rows,
    /// A time and one number for each field; each field is a series.
    Points,
    /// A time and typed fields, appended.
    Entries,
}

/// The type of a source's field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LiveFieldType {
    Text,
    Number,
    Bool,
    /// Sent as RFC 3339 text.
    Datetime,
    Enum,
    /// Read on request only, never watched live.
    Link,
    /// Read on request only, never watched live.
    Ref,
    /// Read on request only, never watched live.
    Tags,
}

impl LiveFieldType {
    /// Whether a live subscription may ask for a field of this type: every
    /// type but `link`, `ref` and `tags`.
    pub fn is_live(self) -> bool {
        !matches!(self, Self::Link | Self::Ref | Self::Tags)
    }
}

/// What a number counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Percent,
    Bytes,
    Count,
    Tokens,
    Seconds,
}

/// How an enum's value is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Ok,
    Warn,
    Error,
    Info,
    Neutral,
}

/// One value of an enum field, in its declared order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EnumValue {
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
}

/// One field a source declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LiveField {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: LiveFieldType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<Unit>,
    /// An enum's values, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<EnumValue>,
    #[serde(default)]
    pub sortable: bool,
}

/// One key of an order: a field, rising unless `descending`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OrderKey {
    pub field: String,
    #[serde(default)]
    pub descending: bool,
}

/// A live source as the catalog lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceDecl {
    /// `<owner>:<name>`, the owner set by the daemon.
    pub id: String,
    pub label: String,
    pub shape: Shape,
    /// Whether it may be watched live.
    pub live: bool,
    pub fields: Vec<LiveField>,
    /// Rows: the name of the key, which is never one of `fields`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Rows: the window's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<OrderKey>,
    /// Points and entries: the name of the time, which is never one of
    /// `fields`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    /// The most updates a second it expects.
    pub rate: u32,
}

/// What a subscription's window holds: `{"rows":200}`, `{"points":5000}`,
/// `{"seconds":600}` or `{"entries":500}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LiveWindow {
    /// The first rows in the declared order.
    Rows(u16),
    /// The newest points of each series.
    Points(u32),
    /// The points of the last seconds.
    Seconds(u32),
    /// The newest entries.
    Entries(u16),
}

impl LiveWindow {
    /// The shape of source this window is for.
    pub fn shape(&self) -> Shape {
        match self {
            Self::Rows(_) => Shape::Rows,
            Self::Points(_) | Self::Seconds(_) => Shape::Points,
            Self::Entries(_) => Shape::Entries,
        }
    }

    /// Whether its size is between 1 and its bound.
    pub fn is_within_bounds(&self) -> bool {
        match *self {
            Self::Rows(n) => (1..=MAX_ROWS).contains(&n),
            Self::Points(n) => (1..=MAX_POINTS).contains(&n),
            Self::Seconds(n) => (1..=MAX_SECONDS).contains(&n),
            Self::Entries(n) => (1..=MAX_ENTRIES).contains(&n),
        }
    }
}

/// One entry of a `subscribe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LiveSubscription {
    /// The host's number for it, rising on each socket.
    pub sub: u32,
    pub source: String,
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<Vec<OrderKey>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
    pub window: LiveWindow,
}

/// A text frame the host sends on the live socket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveClientFrame {
    Subscribe { subs: Vec<LiveSubscription> },
    Unsubscribe { subs: Vec<u32> },
}

/// A column of a reset: one asked field. A rows key and a time are not
/// columns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LiveColumn {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: LiveFieldType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<Unit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<EnumValue>,
}

/// One series of points: its low and its high at each time. A point that was
/// not thinned has its low equal to its high; a value that could not be read
/// is `null`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LiveSeries {
    pub lo: Vec<Option<f64>>,
    pub hi: Vec<Option<f64>>,
}

/// Points: the times in milliseconds, and the series in the order of
/// `columns`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LivePoints {
    pub t: Vec<i64>,
    pub series: Vec<LiveSeries>,
}

/// What a reset holds, by shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LiveData {
    /// Each row is its key, then its values in the order of `columns`.
    Rows(Vec<Vec<Value>>),
    Points(LivePoints),
    /// Each entry is its time, then its values in the order of `columns`.
    Entries(Vec<Vec<Value>>),
}

/// A subscription's whole window, which replaces whatever the host held.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LiveReset {
    pub sub: u32,
    pub columns: Vec<LiveColumn>,
    #[serde(flatten)]
    pub data: LiveData,
    /// Rows: the keys of the window, in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
    /// Some bucket holds more than one point.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub thinned: bool,
    /// The window did not fit in one frame and was cut.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// What changed in a subscription's window since its last frame. Rows: `gone`
/// first, then `rows`, then `order`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LiveBatch {
    pub sub: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<LivePoints>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<Vec<Value>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub thinned: bool,
    /// Entries that were not sent.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub skipped: u64,
}

/// Serde passes the field by reference.
fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl LiveBatch {
    /// A batch for `sub` that changes nothing.
    pub fn empty(sub: u32) -> LiveBatch {
        LiveBatch {
            sub,
            gone: Vec::new(),
            rows: Vec::new(),
            order: None,
            points: None,
            entries: Vec::new(),
            thinned: false,
            skipped: 0,
        }
    }

    /// Whether it changes nothing and counts nothing skipped.
    pub fn is_empty(&self) -> bool {
        self.gone.is_empty()
            && self.rows.is_empty()
            && self.order.is_none()
            && self.points.as_ref().is_none_or(|p| p.t.is_empty())
            && self.entries.is_empty()
            && self.skipped == 0
    }
}

/// A subscription's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LiveState {
    Live,
    /// What the host holds may be old.
    Stale,
    /// Nothing more comes.
    Ended,
    /// The subscription was not taken.
    Refused,
}

/// Why a subscription was refused, is stale or ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LiveCode {
    UnknownSource,
    NotLive,
    UnknownField,
    BadFilter,
    BadSort,
    ShapeMismatch,
    WindowTooLarge,
    TooManySubscriptions,
    DuplicateSub,
    SourcePaused,
    SourceTooFast,
    ResetBudget,
    SourceGone,
    DaemonStopping,
}

/// A text frame the daemon sends on the live socket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveServerFrame {
    Reset(LiveReset),
    Batch(LiveBatch),
    State {
        sub: u32,
        state: LiveState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<LiveCode>,
    },
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_subscribe_reads_as_the_wire_has_it() {
        let frame: LiveClientFrame = serde_json::from_value(json!({
            "type": "subscribe",
            "subs": [{"sub": 1, "source": "own:runtime", "fields": ["cpu"], "window": {"seconds": 600}}]
        }))
        .unwrap();
        let LiveClientFrame::Subscribe { subs } = frame else {
            panic!("not a subscribe: {frame:?}");
        };
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].window, LiveWindow::Seconds(600));
        assert_eq!(subs[0].filter, None);
        assert_eq!(subs[0].sort, None);
        assert_eq!(subs[0].fields, vec!["cpu".to_string()]);
    }

    #[test]
    fn points_have_fixed_keys_and_positional_series() {
        let mut batch = LiveBatch::empty(3);
        batch.points = Some(LivePoints {
            t: vec![1000],
            series: vec![LiveSeries {
                lo: vec![Some(1.0)],
                hi: vec![Some(2.0)],
            }],
        });
        let text = serde_json::to_string(&LiveServerFrame::Batch(batch)).unwrap();
        assert_eq!(
            text,
            r#"{"type":"batch","sub":3,"points":{"t":[1000],"series":[{"lo":[1.0],"hi":[2.0]}]}}"#
        );
    }

    #[test]
    fn a_reset_of_rows_writes_its_data_beside_its_columns() {
        let reset = LiveReset {
            sub: 1,
            columns: vec![LiveColumn {
                key: "name".into(),
                label: "Name".into(),
                kind: LiveFieldType::Text,
                unit: None,
                values: Vec::new(),
            }],
            data: LiveData::Rows(vec![vec![json!("a1"), json!("Mercury")]]),
            order: Some(vec!["a1".into()]),
            thinned: false,
            cut: false,
        };
        let value = serde_json::to_value(LiveServerFrame::Reset(reset.clone())).unwrap();
        assert_eq!(value["type"], json!("reset"));
        assert_eq!(value["rows"], json!([["a1", "Mercury"]]));
        assert_eq!(value["order"], json!(["a1"]));
        assert!(value.get("thinned").is_none() && value.get("cut").is_none());
        let back: LiveServerFrame = serde_json::from_value(value).unwrap();
        assert_eq!(back, LiveServerFrame::Reset(reset));
    }

    #[test]
    fn a_refusal_names_its_code() {
        let frame = LiveServerFrame::State {
            sub: 9,
            state: LiveState::Refused,
            code: Some(LiveCode::BadFilter),
        };
        assert_eq!(
            serde_json::to_string(&frame).unwrap(),
            r#"{"type":"state","sub":9,"state":"refused","code":"bad_filter"}"#
        );
    }

    #[test]
    fn windows_know_their_shape_and_bounds() {
        assert!(LiveWindow::Rows(200).is_within_bounds());
        assert!(!LiveWindow::Rows(201).is_within_bounds());
        assert!(!LiveWindow::Seconds(3601).is_within_bounds());
        assert!(!LiveWindow::Entries(0).is_within_bounds());
        assert!(LiveWindow::Points(5000).is_within_bounds());
        assert_eq!(LiveWindow::Points(10).shape(), Shape::Points);
        assert_eq!(LiveWindow::Seconds(10).shape(), Shape::Points);
        assert_eq!(LiveWindow::Rows(10).shape(), Shape::Rows);
        assert_eq!(LiveWindow::Entries(10).shape(), Shape::Entries);
        assert_eq!(
            serde_json::to_value(LiveWindow::Points(5000)).unwrap(),
            json!({"points": 5000})
        );
    }

    #[test]
    fn a_field_s_missing_values_read_as_empty() {
        let field: LiveField = serde_json::from_value(json!({
            "key": "state", "label": "State", "type": "enum"
        }))
        .unwrap();
        assert!(field.values.is_empty());
        assert_eq!(field.kind, LiveFieldType::Enum);
        assert_eq!(field.unit, None);
        assert!(!field.sortable);
    }

    #[test]
    fn a_batch_with_only_a_skipped_count_is_not_empty() {
        let mut batch = LiveBatch::empty(2);
        assert!(batch.is_empty());
        batch.points = Some(LivePoints {
            t: Vec::new(),
            series: Vec::new(),
        });
        assert!(batch.is_empty());
        batch.skipped = 3;
        assert!(!batch.is_empty());
        assert_eq!(
            serde_json::to_string(&LiveServerFrame::Batch(LiveBatch {
                points: None,
                ..batch
            }))
            .unwrap(),
            r#"{"type":"batch","sub":2,"skipped":3}"#
        );
    }

    #[test]
    fn only_link_ref_and_tags_are_not_live() {
        for kind in [
            LiveFieldType::Text,
            LiveFieldType::Number,
            LiveFieldType::Bool,
            LiveFieldType::Datetime,
            LiveFieldType::Enum,
        ] {
            assert!(kind.is_live(), "{kind:?}");
        }
        for kind in [LiveFieldType::Link, LiveFieldType::Ref, LiveFieldType::Tags] {
            assert!(!kind.is_live(), "{kind:?}");
        }
    }
}
