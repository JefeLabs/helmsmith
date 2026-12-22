//! Web links in a line's text: `http://` and `https://` only.

use std::sync::OnceLock;

use regex::Regex;

/// Characters cut from a link's end: sentence punctuation is rarely part of it.
const TRAILING: &[char] = &['.', ',', ';', ':', '!', '?'];

fn url_pattern() -> Option<&'static Regex> {
    static PATTERN: OnceLock<Option<Regex>> = OnceLock::new();
    PATTERN
        .get_or_init(|| Regex::new(r#"(?i)https?://[^\s<>"'`]+"#).ok())
        .as_ref()
}

/// Whether `uri` is a link the app may open: an http or https one.
pub(crate) fn is_web(uri: &str) -> bool {
    let lower = uri
        .get(..8)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// The web links in `text`, as byte ranges, each with trailing punctuation and an unbalanced
/// closing parenthesis cut off.
pub(crate) fn web_links(text: &str) -> Vec<std::ops::Range<usize>> {
    let Some(pattern) = url_pattern() else {
        return Vec::new();
    };
    pattern
        .find_iter(text)
        .map(|found| found.start()..found.start() + trimmed_len(found.as_str()))
        .collect()
}

/// The length of `url` once its end is trimmed.
fn trimmed_len(url: &str) -> usize {
    let mut end = url.len();
    loop {
        let part = &url[..end];
        let unbalanced =
            part.ends_with(')') && part.matches(')').count() > part.matches('(').count();
        if part.ends_with(TRAILING) || unbalanced {
            end -= 1;
        } else {
            return end;
        }
    }
}
