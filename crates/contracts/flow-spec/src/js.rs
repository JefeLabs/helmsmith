//! JavaScript's own rules, as flow-spec relies on them: whitespace,
//! `Number()`, truthiness, `===` and `Array.prototype.includes`, how a
//! number and a value print in a message, and `new RegExp(pattern)`.
//!
//! Two differences from JavaScript:
//! - **Numbers in messages,** in wording only. A number prints as
//!   JavaScript prints it (`1152921504606847000` for 2^60, never its
//!   exact digits), except the exponent forms (`1e21` and above, `1e-7`
//!   and below): JavaScript writes `1e+21` where this writes every digit.
//!   A value is never changed, only how a message words it.
//! - **One form of regular expression is refused,** which changes
//!   answers. Patterns are compiled by `regress`, an ECMAScript engine,
//!   with no flags, as `new RegExp(p)` compiles them. JavaScript without
//!   the `u` flag also takes the legacy (Annex B) forms `]`, `{`, `a{`,
//!   `\q` and `\1(a)`, and so does `regress`, with the same meaning. The
//!   refused form is a `\u{…}` escape (`\u{41}`, `[\u{41}]`): JavaScript
//!   without the `u` flag reads it as a literal `u` repeated (`\u{41}` is
//!   41 of them), where `regress` reads the code point (`A`). A literal
//!   pattern holding one is refused at load with flow-spec's
//!   invalid-pattern sentence, and a pattern from the run's state holding
//!   one never matches, so `"u"` against `[\u{41}]` is false here and
//!   true in flow-spec. An escaped backslash before `u{` (`\\u{2}`) and a
//!   four-digit `\u0041` mean the same in both, and are taken.
//!
//! How a regular expression reads characters, where JavaScript reads
//! UTF-16 units, is in [`crate::expression`]'s notes.

use serde_json::Value;

use crate::expression::Raw;

/// JavaScript's whitespace and line terminators, which `trim` and
/// `Number()` strip.
pub fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'
            | '\u{000A}'
            | '\u{000B}'
            | '\u{000C}'
            | '\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// `String.prototype.trim`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// ECMAScript's StringToNumber: what `Number("…")` gives.
pub fn string_to_number(s: &str) -> f64 {
    let s = js_trim(s);
    if s.is_empty() {
        return 0.0;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = s.strip_prefix(prefix) {
            return radix_to_number(digits, radix);
        }
    }
    let (sign, unsigned) = match s.as_bytes()[0] {
        b'-' => (-1.0, &s[1..]),
        b'+' => (1.0, &s[1..]),
        _ => (1.0, s),
    };
    if unsigned == "Infinity" {
        return sign * f64::INFINITY;
    }
    if !is_decimal_literal(unsigned) {
        return f64::NAN;
    }
    unsigned.parse::<f64>().map_or(f64::NAN, |n| sign * n)
}

/// `digits[.[digits]]` or `.digits`, either with an optional exponent.
fn is_decimal_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let int_digits = count_digits(&b[i..]);
    i += int_digits;
    let mut frac_digits = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        frac_digits = count_digits(&b[i..]);
        i += frac_digits;
    }
    if int_digits == 0 && frac_digits == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exp_digits = count_digits(&b[i..]);
        if exp_digits == 0 {
            return false;
        }
        i += exp_digits;
    }
    i == b.len()
}

fn count_digits(b: &[u8]) -> usize {
    b.iter().take_while(|c| c.is_ascii_digit()).count()
}

/// A `0x`, `0o` or `0b` literal's digits: one or more of the radix, else
/// NaN. However long, its exact value is rounded once to an `f64`.
fn radix_to_number(digits: &str, radix: u32) -> f64 {
    let bits_per_digit = match radix {
        16 => 4,
        8 => 3,
        _ => 1,
    };
    let mut values = Vec::with_capacity(digits.len());
    for c in digits.chars() {
        match c.to_digit(radix) {
            Some(d) => values.push(d),
            None => return f64::NAN,
        }
    }
    if values.is_empty() {
        return f64::NAN;
    }
    // The value's bits, most significant first, without leading zeros.
    let mut bits = Vec::with_capacity(values.len() * bits_per_digit);
    for d in values {
        for shift in (0..bits_per_digit).rev() {
            bits.push((d >> shift) & 1 == 1);
        }
    }
    let first = bits.iter().position(|b| *b).unwrap_or(bits.len());
    let bits = &bits[first..];
    if bits.len() <= 64 {
        let n = bits.iter().fold(0u64, |n, b| (n << 1) | u64::from(*b));
        return n as f64;
    }
    // The top 64 bits, with the lowest one set when any bit below them is:
    // it lies below the rounding position, so it only breaks a tie upward,
    // which is what the exact value would do.
    let (top, rest) = bits.split_at(64);
    let mut n = top.iter().fold(0u64, |n, b| (n << 1) | u64::from(*b));
    if rest.iter().any(|b| *b) {
        n |= 1;
    }
    let top = n as f64;
    match i32::try_from(rest.len()) {
        Ok(exp) => top * 2f64.powi(exp),
        Err(_) => f64::INFINITY,
    }
}

/// ECMAScript's ToNumber of a value.
pub fn to_number(raw: &Raw) -> f64 {
    match raw {
        Raw::Undefined => f64::NAN,
        Raw::Bool(b) => f64::from(u8::from(*b)),
        Raw::Number(n) => *n,
        Raw::Array(_) => string_to_number(&to_js_string(raw)),
        Raw::Object(_) => f64::NAN,
        Raw::Ref(v) => match v {
            Value::Null => 0.0,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
            Value::String(s) => string_to_number(s),
            Value::Array(_) => string_to_number(&to_js_string(raw)),
            Value::Object(_) => f64::NAN,
        },
    }
}

/// ECMAScript's ToString, for what `to_number` needs: an array joins its
/// items with `,`, null and undefined items being empty.
fn to_js_string(raw: &Raw) -> String {
    match raw {
        Raw::Undefined => "undefined".to_owned(),
        Raw::Bool(b) => b.to_string(),
        Raw::Number(n) => number_to_string(*n),
        Raw::Object(_) => "[object Object]".to_owned(),
        Raw::Array(items) => join(items.iter().map(|item| match item {
            Raw::Undefined | Raw::Ref(Value::Null) => String::new(),
            other => to_js_string(other),
        })),
        Raw::Ref(v) => value_to_js_string(v),
    }
}

/// ECMAScript's ToString of a JSON value, as a template literal or
/// `Array.prototype.join` writes one item.
pub(crate) fn value_to_js_string(v: &Value) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        Value::Object(_) => "[object Object]".to_owned(),
        Value::Array(items) => join(items.iter().map(|item| match item {
            Value::Null => String::new(),
            other => value_to_js_string(other),
        })),
    }
}

fn join(items: impl Iterator<Item = String>) -> String {
    items.collect::<Vec<_>>().join(",")
}

/// JavaScript's truthiness.
pub fn truthy(raw: &Raw) -> bool {
    match raw {
        Raw::Undefined => false,
        Raw::Bool(b) => *b,
        Raw::Number(n) => number_truthy(*n),
        Raw::Array(_) | Raw::Object(_) => true,
        Raw::Ref(v) => match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => number_truthy(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => !s.is_empty(),
            Value::Array(_) | Value::Object(_) => true,
        },
    }
}

fn number_truthy(n: f64) -> bool {
    n != 0.0 && !n.is_nan()
}

/// A value as `===` and `includes` see it.
enum Seen<'a> {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(&'a str),
    /// An object or array in the state or an expression's literal, by
    /// its address.
    Held(*const Value),
    /// An object or array a constructor just made: equal to nothing.
    Fresh,
}

fn seen<'a>(raw: &'a Raw) -> Seen<'a> {
    match raw {
        Raw::Undefined => Seen::Undefined,
        Raw::Bool(b) => Seen::Bool(*b),
        Raw::Number(n) => Seen::Number(*n),
        Raw::Array(_) | Raw::Object(_) => Seen::Fresh,
        Raw::Ref(v) => match v {
            Value::Null => Seen::Null,
            Value::Bool(b) => Seen::Bool(*b),
            Value::Number(n) => Seen::Number(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => Seen::String(s),
            Value::Array(_) | Value::Object(_) => Seen::Held(std::ptr::from_ref(*v)),
        },
    }
}

/// `a === b`.
pub fn strict_equals(a: &Raw, b: &Raw) -> bool {
    match (seen(a), seen(b)) {
        (Seen::Undefined, Seen::Undefined) | (Seen::Null, Seen::Null) => true,
        (Seen::Bool(x), Seen::Bool(y)) => x == y,
        (Seen::Number(x), Seen::Number(y)) => x == y,
        (Seen::String(x), Seen::String(y)) => x == y,
        (Seen::Held(x), Seen::Held(y)) => std::ptr::eq(x, y),
        _ => false,
    }
}

/// SameValueZero, as `Array.prototype.includes` compares: `===`, except
/// that NaN equals NaN.
pub fn same_value_zero(a: &Raw, b: &Raw) -> bool {
    match (seen(a), seen(b)) {
        (Seen::Number(x), Seen::Number(y)) if x.is_nan() && y.is_nan() => true,
        _ => strict_equals(a, b),
    }
}

/// A number as a message prints it: as JavaScript prints it, except the
/// exponent forms (see the module's notes).
pub fn number_to_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".to_owned();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    if n == 0.0 {
        return "0".to_owned();
    }
    // The shortest digits that read back, padded with zeros: what
    // JavaScript prints for every number it writes without an exponent.
    format!("{n}")
}

/// `JSON.stringify(v)`, with `None` (undefined) as `undefined`. Numbers
/// print through [`number_to_string`]; an object's keys are in the order
/// written, except integer-like ones (see the crate's notes on key
/// order).
pub fn js_stringify(v: Option<&Value>) -> String {
    let Some(v) = v else {
        return "undefined".to_owned();
    };
    let mut out = String::new();
    stringify_into(v, &mut out);
    out
}

fn stringify_into(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.is_finite() => out.push_str(&number_to_string(f)),
            _ => out.push_str("null"),
        },
        Value::String(s) => out.push_str(&Value::String(s.clone()).to_string()),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                stringify_into(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (k, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                stringify_into(item, out);
            }
            out.push('}');
        }
    }
}

/// A compiled `new RegExp(pattern)`, with no flags. Its engine is this
/// crate's own choice, kept out of the API.
#[derive(Debug, Clone)]
pub struct JsRegex(regress::Regex);

impl JsRegex {
    /// `RegExp.prototype.test` on `text`: whether the pattern matches
    /// somewhere in it.
    pub fn is_match(&self, text: &str) -> bool {
        self.0.find(text).is_some()
    }
}

/// Why a pattern is not one [`regexp`] compiles: `text` says it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{text}")]
pub struct RegexError {
    pub text: String,
}

/// `new RegExp(pattern)`: an ECMAScript regular expression with no flags.
///
/// # Errors
///
/// When the pattern is not one JavaScript accepts, and for a `\u{…}`
/// escape, which the engine reads differently from JavaScript (see the
/// module's notes).
pub fn regexp(pattern: &str) -> Result<JsRegex, RegexError> {
    if has_brace_escape(pattern) {
        return Err(RegexError {
            text: "a \\u{…} escape reads as a literal \"u\" repeated in JavaScript without \
                   the u flag, and as a code point in Helmsmith, so it is refused"
                .to_owned(),
        });
    }
    regress::Regex::new(pattern)
        .map(JsRegex)
        .map_err(|e| RegexError { text: e.text })
}

/// Whether `pattern` holds an unescaped `\u{`: a backslash that is not
/// itself escaped, then `u{`.
fn has_brace_escape(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let escaped = chars.next();
            if escaped == Some('u') && chars.clone().next() == Some('{') {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn to_number_follows_javascript() {
        for (v, n) in [
            (json!(""), 0.0),
            (json!(null), 0.0),
            (json!(true), 1.0),
            (json!("  10 "), 10.0),
            (json!([5]), 5.0),
            (json!(false), 0.0),
            (json!([]), 0.0),
            (json!([[3]]), 3.0),
            (json!([null]), 0.0),
            (json!("0x10"), 16.0),
            (json!("0b101"), 5.0),
            (json!("0o17"), 15.0),
            (json!("1e3"), 1000.0),
            (json!(".5"), 0.5),
            (json!("5."), 5.0),
            (json!("+5"), 5.0),
            (json!("\u{a0}7\u{feff}"), 7.0),
            (json!("Infinity"), f64::INFINITY),
            (json!("-Infinity"), f64::NEG_INFINITY),
            (json!("5.e1"), 50.0),
            (json!(["7"]), 7.0),
            (json!("0x10000000000000000"), 18_446_744_073_709_551_616.0),
            (json!("0x200000000000011"), 144_115_188_075_855_904.0),
        ] {
            assert_eq!(to_number(&Raw::Ref(&v)), n, "{v}");
        }
        for v in [
            json!("inf"),
            json!("NaN"),
            json!("1_000"),
            json!("-0x10"),
            json!("\u{85}7"),
            json!("10px"),
            json!([1, 2]),
            json!({}),
            json!([true]),
            json!("-"),
            json!("e5"),
        ] {
            assert!(to_number(&Raw::Ref(&v)).is_nan(), "{v}");
        }
        assert!(to_number(&Raw::Undefined).is_nan());
    }

    #[test]
    fn a_null_in_a_constructed_array_reads_as_empty() {
        // Number([null]) and Number([[null]]) are 0, whether the array is
        // in the state or made by an `array` constructor.
        let null = Value::Null;
        assert_eq!(to_number(&Raw::Array(vec![Raw::Ref(&null)])), 0.0);
        assert_eq!(
            to_number(&Raw::Array(vec![Raw::Array(vec![Raw::Ref(&null)])])),
            0.0
        );
        assert_eq!(to_number(&Raw::Array(vec![Raw::Undefined])), 0.0);
    }

    #[test]
    fn truthiness_follows_javascript() {
        for v in [json!(""), json!(0), json!(-0.0), json!(null), json!(false)] {
            assert!(!truthy(&Raw::Ref(&v)), "{v}");
        }
        for v in [json!("0"), json!(" "), json!([]), json!({}), json!(-1)] {
            assert!(truthy(&Raw::Ref(&v)), "{v}");
        }
        assert!(!truthy(&Raw::Undefined));
    }

    #[test]
    fn regexp_takes_javascript_s_legacy_syntax() {
        // new RegExp without the u flag accepts each of these (Annex B).
        for p in ["]", "{", "a{", "\\q", "\\1(a)"] {
            assert!(regexp(p).is_ok(), "{p}");
        }
        assert!(regexp("a{").unwrap().is_match("a{"));
        // Without the u flag JavaScript reads `\u{41}` as "u" 41 times,
        // where regress reads the code point "A": refused, so no route
        // can differ in silence.
        const REFUSED_AT_LOAD: [&str; 4] = ["\\u{41}", "[\\u{41}]", "^\\u{41}$", "a|\\u{1F600}"];
        for p in REFUSED_AT_LOAD {
            let e = regexp(p).unwrap_err();
            assert!(e.text.contains("\\u{"), "{p}: {e}");
        }
        // An escaped backslash before `u{`, and `\uXXXX`, mean the same
        // in both.
        for p in ["\\\\u{2}", "\\u0041", "u{2}"] {
            assert!(regexp(p).is_ok(), "{p}");
        }
        assert!(regexp("\\\\u{2}").unwrap().is_match("\\uu"));
        assert!(regexp("\\u0041").unwrap().is_match("A"));
    }

    #[test]
    fn numbers_print_as_javascript_prints_them() {
        for (n, text) in [
            (3_600_000.0, "3600000"),
            (0.1, "0.1"),
            (-2.5, "-2.5"),
            (-0.0, "0"),
            (1e20, "100000000000000000000"),
            // JavaScript prints the shortest digits that read back, then
            // zeros, never the exact value.
            (1_152_921_504_606_846_976.0, "1152921504606847000"),
            (123_456_789_012_345_680_000.0, "123456789012345680000"),
            (-2.0, "-2"),
            (f64::NAN, "NaN"),
            (f64::NEG_INFINITY, "-Infinity"),
        ] {
            assert_eq!(number_to_string(n), text);
        }
    }

    #[test]
    fn values_quote_as_json_stringify_does() {
        assert_eq!(js_stringify(None), "undefined");
        assert_eq!(js_stringify(Some(&json!("bogus"))), "\"bogus\"");
        // node: JSON.stringify([2.0, null, {"b": 1, "a": "x"}]) keeps the
        // keys in the order they were written.
        let two: Value = serde_json::from_str("[2.0, null, {\"b\": 1, \"a\": \"x\"}]").unwrap();
        assert_eq!(js_stringify(Some(&two)), "[2,null,{\"b\":1,\"a\":\"x\"}]");
    }
}
