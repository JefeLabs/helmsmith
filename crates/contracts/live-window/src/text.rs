//! What a value may hold before it is sent: text cut and stripped, numbers
//! finite.

use helmsmith_protocol::live::MAX_TEXT_CHARS;
use serde_json::Value;

/// `text` cut at [`MAX_TEXT_CHARS`] characters, then with every control
/// character removed. Cut first, so the result never passes the bound.
pub fn clean_text(text: &str) -> String {
    text.chars()
        .take(MAX_TEXT_CHARS)
        .filter(|c| !c.is_control())
        .collect()
}

/// A string cleaned with [`clean_text`]; any other value as it is.
pub fn clean_value(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(clean_text(&text)),
        other => other,
    }
}

/// The number, or `None` for NaN and the infinities, which are sent as
/// `null`.
pub fn clean_number(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}
