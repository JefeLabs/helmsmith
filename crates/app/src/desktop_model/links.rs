//! Which links the app opens: one in an intent's body, and the address a
//! plugin's value gives.

use super::words::shown_text;

/// The most characters of a value a cell shows. It is past the 1024 bytes
/// the daemon indexes, so a value too long to sort or filter by still reads
/// as itself, and bounded so a long body is never laid out whole on one line.
/// The detail shows the whole value.
pub const MAX_CELL_CHARS: usize = 4_096;

/// Whether a link in an intent's body may open: only an absolute `http` or
/// `https` URL (in any case) with a host. The body is model output, so a
/// file, another app's scheme (or this one's), `javascript:`, `mailto:`, a
/// relative path and anything unparsable open nothing.
pub fn body_link_opens(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host().is_some())
}

/// The address a link cell opens, which is `text` itself: what opens is the
/// very string the cell shows, and `web_address` returns nothing else.
///
/// `text` comes from a plugin, so it opens only when it is an absolute
/// `http://` or `https://` address (in any case) with a host and without a
/// user or a password, shown in a cell exactly as it is (at most
/// [`MAX_CELL_CHARS`], no space, control, line break or bidirectional mark),
/// without a backslash (which the parser would read as a slash), and whose
/// authority the URL parser reads as written, ignoring ASCII case. That last
/// rule refuses every host the parser would turn into another one before
/// opening it: a look-alike letter it would write in punycode, an encoded or
/// ideographic dot, a missing host it would take from the path, a number it
/// would read as an address, and a default or empty port it would drop. A
/// host the plugin writes in punycode itself is read as written, so it
/// opens. `javascript:`, `file:`, `data:`, any other scheme, a relative path
/// and anything that does not parse open nothing.
pub fn web_address(text: &str) -> Option<String> {
    let (scheme, rest) = text.split_once("://")?;
    let web_scheme = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    let shown_as_it_is = text.chars().count() <= MAX_CELL_CHARS
        && !text.chars().any(|c| c.is_whitespace() || c == '\\')
        && shown_text(text, MAX_CELL_CHARS) == text;
    if !web_scheme || !shown_as_it_is {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    let host = url.host_str().filter(|host| !host.is_empty())?;
    let read = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    // What the authority is as written: up to the path, query or fragment.
    let written = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let opens = matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && written.eq_ignore_ascii_case(&read);
    opens.then(|| text.to_owned())
}

/// Whether `url` is exactly `https://github.com/<owner>/<name>/<kind>/<number>`
/// (`kind` is `issues` or `pull`), names of the characters GitHub allows, a
/// number of 1 to 20 digits, nothing after it.
pub(crate) fn is_github_address(url: &str, kind: &str) -> bool {
    let Some(path) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    let name = |part: &str| {
        (1..=100).contains(&part.len())
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    };
    match path.split('/').collect::<Vec<_>>().as_slice() {
        [owner, repo, segment, number] if *segment == kind => {
            name(owner)
                && name(repo)
                && (1..=20).contains(&number.len())
                && number.bytes().all(|b| b.is_ascii_digit())
        }
        _ => false,
    }
}
