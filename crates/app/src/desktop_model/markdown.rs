//! An intent's Markdown body as the app shows it on one line: which body to
//! show, and the body as plain text.

use helmsmith_protocol::intent::Intent;

/// How many characters of a line [`stripped`] strips marks from: plenty for
/// a `PREVIEW_CHARS` preview or the four lines of the agents list's card,
/// and a bound on [`without_links`], which scans the rest of the line again
/// for each `[` that opens no link.
const STRIPPED_CHARS: usize = 2_000;

/// The heading text of `line` when it is a Markdown heading (one to six
/// `#` and a space).
pub(crate) fn heading_of(line: &str) -> Option<&str> {
    let marks = line.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&marks) {
        return None;
    }
    line[marks..].strip_prefix(' ')
}

/// `[text](url)` becomes `text`.
fn without_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            let url = &after[close + 2..];
            url.find(')').map(|end| (close, close + 2 + end + 1))
        });
        match link {
            Some((close, consumed)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[consumed..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A line without its marks: no list or quote marker, links reduced to their
/// text, no emphasis or code marks, trimmed. Only its first
/// [`STRIPPED_CHARS`] characters are read.
pub(crate) fn stripped(line: &str) -> String {
    let line = match line.char_indices().nth(STRIPPED_CHARS) {
        Some((end, _)) => &line[..end],
        None => line,
    };
    let line = line.trim();
    let line = ["- ", "* ", "> "]
        .iter()
        .find_map(|marker| line.strip_prefix(marker))
        .unwrap_or_else(|| {
            let digits = line.chars().take_while(char::is_ascii_digit).count();
            match line[digits..].strip_prefix(". ") {
                Some(rest) if digits > 0 => rest,
                _ => line,
            }
        });
    let line = without_links(line)
        .replace("**", "")
        .replace("__", "")
        .replace('`', "");
    line.trim().to_owned()
}

/// A Markdown body as one line of plain text, for the agents list's card:
/// its fence lines left out, each other line without its marks
/// ([`stripped`], a heading's text without its `#`), the empty ones left
/// out, joined by one space.
pub(crate) fn plain_text(markdown: &str) -> String {
    markdown
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .filter(|line| !line.trim_start().starts_with("```"))
        .map(|line| stripped(heading_of(line).unwrap_or(line)))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The body to show: the current behavior, or the seed text when that is
/// blank.
pub fn body_text(intent: &Intent) -> &str {
    if intent.content.current_behavior.trim().is_empty() {
        &intent.seed.text
    } else {
        &intent.content.current_behavior
    }
}
