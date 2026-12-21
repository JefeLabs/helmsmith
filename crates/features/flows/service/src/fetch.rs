//! Fetch's failure line: one line of what git printed, with every
//! credential in a URL and every path of this computer taken out.

use std::path::Path;

/// The longest failure line, in characters.
pub(crate) const LINE_MAX_CHARS: usize = 200;
/// What a path is written as.
const PATH: &str = "<path>";

/// The line of `said` (what git printed) a failure is told with: the first
/// non-empty one starting `fatal:` or `error:`, else the first non-empty
/// one, cleaned by [`scrub_git_line`].
pub(crate) fn failure_line(said: &str, paths: &[&Path]) -> String {
    let lines = || said.lines().map(str::trim).filter(|l| !l.is_empty());
    let line = lines()
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
        .or_else(|| lines().next())
        .unwrap_or_default();
    scrub_git_line(line, paths)
}

/// `line` with, in this order: every `scheme://userinfo@` without its
/// userinfo; each of `paths` (META's folder, the runtime's home, `HOME`)
/// written `<path>`; any other path written `<path>`; and the whole cut to
/// [`LINE_MAX_CHARS`] characters. A path starts at `/` or `~` at the
/// line's start or after whitespace, `'`, `"` or `(`; after an opening
/// quote it runs to the closing one (spaces included, the quotes kept),
/// otherwise to the next whitespace. A `/` inside a word starts none.
pub(crate) fn scrub_git_line(line: &str, paths: &[&Path]) -> String {
    let mut text = without_userinfo(line);
    let mut known: Vec<String> = paths
        .iter()
        .filter_map(|p| p.to_str())
        .map(|p| p.trim_end_matches('/').to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    known.sort_by_key(|p| std::cmp::Reverse(p.len()));
    for path in known {
        text = text.replace(&path, PATH);
    }
    let text = without_paths(&text);
    text.chars().take(LINE_MAX_CHARS).collect()
}

/// `text` with the userinfo of every `scheme://user:pass@host` removed.
fn without_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        let end = after
            .find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(after.len());
        let authority = &after[..end];
        out.push_str(
            authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host),
        );
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// `text` with every path written `<path>` (see [`scrub_git_line`]).
fn without_paths(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let before = i.checked_sub(1).map(|j| chars[j]);
        let starts = (c == '/' || c == '~')
            && before.is_none_or(|b| b.is_whitespace() || matches!(b, '\'' | '"' | '('));
        if !starts {
            out.push(c);
            i += 1;
            continue;
        }
        let quote = before.filter(|b| matches!(b, '\'' | '"'));
        let end = match quote {
            Some(q) => chars[i..]
                .iter()
                .position(|x| *x == q)
                .map_or(chars.len(), |n| i + n),
            None => chars[i..]
                .iter()
                .position(|x| x.is_whitespace())
                .map_or(chars.len(), |n| i + n),
        };
        out.push_str(PATH);
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_and_paths_are_taken_out() {
        let none: [&Path; 0] = [];
        let cases = [
            (
                "fatal: unable to access 'https://u:p@h.example/x.git/': Failed",
                "fatal: unable to access 'https://h.example/x.git/': Failed",
            ),
            ("ssh://u@h.example:22/x", "ssh://h.example:22/x"),
            (
                "fatal: '/x y/missing.git' does not appear",
                "fatal: '<path>' does not appear",
            ),
            (
                "error: (see \"/a b/c\") and /d e",
                "error: (see \"<path>\") and <path> e",
            ),
            ("see ~/notes", "see <path>"),
            ("a/b/c", "a/b/c"),
            ("x=/y", "x=/y"),
        ];
        for (line, want) in cases {
            assert_eq!(scrub_git_line(line, &none), want, "{line}");
        }
        let known = [Path::new("/tmp/a b")];
        assert_eq!(
            scrub_git_line("fatal: '/tmp/a b/x.git' does not appear", &known),
            "fatal: '<path>/x.git' does not appear"
        );
    }

    #[test]
    fn a_long_line_is_cut_on_a_character_boundary() {
        let none: [&Path; 0] = [];
        let line = "é".repeat(300);
        let cut = scrub_git_line(&line, &none);
        assert_eq!(cut.chars().count(), 200);
        assert!(line.starts_with(&cut));
    }

    #[test]
    fn the_failure_line_is_git_s_first_fatal_or_error() {
        let none: [&Path; 0] = [];
        let said = "remote: hello\nfatal: no such thing\nerror: later";
        assert_eq!(failure_line(said, &none), "fatal: no such thing");
        assert_eq!(failure_line("\n  first\nsecond", &none), "first");
    }
}
