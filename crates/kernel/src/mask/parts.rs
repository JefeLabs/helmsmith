//! Masking a reply's parts: every string a program wrote into one, before
//! it is bounded, stored, streamed or published.
//!
//! What each string gets:
//! - A tool's output and input (each text item, and every string of its
//!   `rawInput` and `rawOutput`, keys included), a diff's two texts, and
//!   every other string made from a tool's input or result (a tool call's
//!   title, each path a call shows, a to-do entry's words, an artifact's
//!   address, name, title and path), save a plan's Markdown, which keeps
//!   whole values (below), are masked as a text of lines
//!   ([`Masker::mask_lines`]): each whole value first, then the line rule
//!   below, so a value read or written line by line (a `Read` result numbers
//!   each line, a `Grep` result puts a path before it, a command writes a
//!   key's lines indented) is masked too, and a string shows no more of a
//!   value than the input it was made from. Each keeps its number of lines.
//! - A patch is masked one hunk at a time ([`Masker::mask_patch`]): each
//!   side of the file a hunk shows (its old lines, its new lines) is read
//!   whole as a text of lines, so a value written or removed whole shows
//!   none of its lines. Its markers and its hunks' counts are kept.
//! - Every other string is masked whole ([`Masker::mask`]): a tool call's
//!   tool's name; a thought's text; a plan's Markdown and path; a notice's
//!   sentence.
//! - The program's own ids (a tool call's, a plan's, a to-do entry's and
//!   its session's) are left, as a session id is, and so are the daemon's
//!   own words (an artifact's media type, a notice's source).
//!
//! The line rule: each line of a value of several lines, of
//! [`MIN_MASKED_BYTES`](super::MIN_MASKED_BYTES) or more and not of white
//! space alone, is masked wherever it is in a line, so such a value written
//! with other text on its first or last line, or before each of its lines,
//! shows none of those lines. A whole value is masked on every line it
//! covers, its short lines included. Where two places to mask overlap (a
//! value's line running into another value, or two values), both are masked
//! as one, under the mark of the first, so no tail of either shows.
//!
//! Kept limits, which are not safe:
//! - A thought's, a plan's and the reply's own text are masked by whole
//!   values only: a value the model writes indented or quoted, line by line,
//!   shows.
//! - A value of several lines that is broken up (read line by line, split
//!   across two hunks of a patch, or across lines a patch leaves out) shows
//!   its lines shorter than [`MIN_MASKED_BYTES`](super::MIN_MASKED_BYTES).
//! - A value printed transformed shows.
//! - A value's last bytes alone, after the harness's stderr-tail mark, are
//!   masked in the harness's own stderr only (where its cut left them); in a
//!   tool's text they are a value printed transformed.

use aho_corasick::Input;
use helmsmith_protocol::parts::{
    ContentBlock, PlanEntry, PlanPart, ResourceLink, ToolCall, ToolCallContent,
};

use super::{matched, Mask, Masker};

/// A patch's header markers, kept before its first hunk.
const HEADER_MARKERS: [&str; 2] = ["--- ", "+++ "];
/// The markers a hunk's line begins with, kept.
const LINE_MARKERS: [char; 4] = [' ', '+', '-', '\\'];
/// What begins a hunk's header line, and ends its counts.
const HUNK: &str = "@@";
/// The markers of a hunk's lines that belong to the old side of the file,
/// and to the new side: a context line belongs to both.
const SIDES: [[char; 2]; 2] = [[' ', '-'], [' ', '+']];

/// A place to mask in a line: where it begins and ends, in the line's
/// bytes, and the name of its mark.
type Place<'a> = (usize, usize, &'a str);

impl Masker {
    /// A tool call's title, its input and output (every string, keys
    /// included), its text items, each diff's path and texts, each
    /// location's path and each patch's path as texts of lines; each patch's
    /// lines; its tool's name whole. Its id is the program's own, and left.
    pub(crate) fn mask_tool_call(&self, call: &mut ToolCall) {
        if self.is_empty() {
            return;
        }
        call.title = self.mask_lines(&call.title);
        for raw in [&mut call.raw_input, &mut call.raw_output]
            .into_iter()
            .flatten()
        {
            self.mask_json_with(raw, &|text| self.mask_lines(text));
        }
        for item in &mut call.content {
            match item {
                ToolCallContent::Content {
                    content: ContentBlock::Text { text },
                } => *text = self.mask_lines(text),
                ToolCallContent::Diff(diff) => {
                    diff.path = self.mask_lines(&diff.path);
                    if let Some(old_text) = &mut diff.old_text {
                        *old_text = self.mask_lines(old_text);
                    }
                    diff.new_text = self.mask_lines(&diff.new_text);
                }
            }
        }
        for location in &mut call.locations {
            location.path = self.mask_lines(&location.path);
        }
        call.meta.tool = self.mask(&call.meta.tool);
        for patch in &mut call.meta.diffs {
            patch.path = self.mask_lines(&patch.path);
            patch.patch = self.mask_patch(&patch.patch);
        }
    }

    /// A plan's Markdown and its path; its id is left.
    pub(crate) fn mask_plan(&self, plan: &mut PlanPart) {
        if self.is_empty() {
            return;
        }
        plan.content = self.mask(&plan.content);
        if let Some(path) = &mut plan.path {
            *path = self.mask(path);
        }
    }

    /// Each to-do entry's words and its words while it runs, as texts of
    /// lines; its task's id is left.
    pub(crate) fn mask_entries(&self, entries: &mut [PlanEntry]) {
        if self.is_empty() {
            return;
        }
        for entry in entries {
            entry.content = self.mask_lines(&entry.content);
            if let Some(active_form) = &mut entry.meta.active_form {
                *active_form = self.mask_lines(active_form);
            }
        }
    }

    /// An artifact's address, name, title and path in the agent's folder,
    /// as texts of lines; its media type is the daemon's own, and left.
    pub(crate) fn mask_link(&self, link: &mut ResourceLink) {
        if self.is_empty() {
            return;
        }
        link.uri = self.mask_lines(&link.uri);
        link.name = self.mask_lines(&link.name);
        if let Some(title) = &mut link.title {
            *title = self.mask_lines(title);
        }
        link.meta.relative_path = self.mask_lines(&link.meta.relative_path);
    }

    /// `text` masked as a text of lines: each whole value in it, wherever
    /// it is and however many lines it covers, and each line of a value of
    /// several lines, of [`MIN_MASKED_BYTES`](super::MIN_MASKED_BYTES) or
    /// more and not of white space alone, wherever it is in a line, is
    /// replaced by its value's mark, one mark on each line it covers. Of what
    /// starts at one place, the longest; of a value and a value's line alike,
    /// the whole value's mark; places that overlap are masked as one. The
    /// text keeps its number of lines, and each line its end.
    pub(crate) fn mask_lines(&self, text: &str) -> String {
        if self.is_empty() {
            return text.to_owned();
        }
        let mut masked = String::with_capacity(text.len());
        self.put_masked(text, &mut masked);
        masked
    }

    /// A unified diff, each part of a line masked as [`Masker::mask_lines`]
    /// masks a line. The lines before its first hunk are headers: one that
    /// begins `--- ` or `+++ ` keeps those four characters and the rest (a
    /// path) is masked. A line beginning `@@` whose text up to its second
    /// `@@` is a hunk's counts (` -N[,N] +N[,N] `, each `N` digits) keeps
    /// everything through that `@@`, and what follows is masked. A hunk's
    /// ` `, `-` and `+` lines are read side by side ([`Masker::mask_hunk`]),
    /// each keeping its marker; a `\` line keeps its marker and the rest is
    /// masked. A line with none of these beginnings, and a line where a value
    /// or a value's line begins inside what would be kept (a value whose
    /// first character is the line's `-`), is masked whole: no value is
    /// kept. The patch keeps its lines and its hunks' counts.
    pub fn mask_patch(&self, patch: &str) -> String {
        if self.is_empty() {
            return patch.to_owned();
        }
        let mut masked = String::with_capacity(patch.len());
        let mut lines = patch.split_inclusive('\n').peekable();
        while let Some(header) = lines.next_if(|line| !line.starts_with(HUNK)) {
            self.mask_patch_line(header, false, &mut masked);
        }
        while let Some(counts) = lines.next() {
            self.mask_patch_line(counts, true, &mut masked);
            let mut hunk = Vec::new();
            while let Some(line) = lines.next_if(|line| !line.starts_with(HUNK)) {
                hunk.push(line);
            }
            self.mask_hunk(&hunk, &mut masked);
        }
        masked
    }

    /// The lines of one hunk after its `@@` line, into `masked`. Each side of
    /// the file the hunk shows is read whole, as a text of lines: the old
    /// side its ` ` and `-` lines, the new side its ` ` and `+` lines, each
    /// without its marker. Each place of [`Masker::spans`] on a side becomes
    /// its mark on each line it covers (a context line takes the places of
    /// both sides as one), and the line keeps its marker and its end. A line
    /// of neither side, and one where a value begins at its marker, is masked
    /// as [`Masker::mask_patch_line`] masks a hunk's line.
    fn mask_hunk(&self, lines: &[&str], masked: &mut String) {
        let mut places = vec![Vec::new(); lines.len()];
        for side in SIDES {
            self.place_side(lines, side, &mut places);
        }
        for (line, places) in lines.iter().zip(places) {
            if on_a_side(line) && !self.begins_within(line, 1) {
                put_places(line, places, masked);
            } else {
                self.mask_patch_line(line, true, masked);
            }
        }
    }

    /// The places of one side of a hunk, the lines whose markers are
    /// `side`'s: each put in `places` beside each line it covers, in that
    /// line's own bytes and before its end (a place that covers only a line's
    /// end is put at that end).
    fn place_side<'a>(&'a self, lines: &[&str], side: [char; 2], places: &mut [Vec<Place<'a>>]) {
        let mut text = String::new();
        // Each line of the side, and where its text (after its marker)
        // begins in `text`.
        let mut starts = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            if line.starts_with(side) {
                starts.push((at, text.len()));
                text.push_str(&line[1..]);
            }
        }
        for (start, end, name) in self.spans(&text) {
            // The first line whose text ends after the place begins.
            let first = starts.partition_point(|&(at, from)| from + lines[at].len() - 1 <= start);
            let covered = starts[first..].iter().take_while(|(_, from)| *from < end);
            for &(at, from) in covered {
                let content = lines[at].len() - ending(lines[at]).len();
                let begin = (1 + start.saturating_sub(from)).min(content);
                let stop = (1 + end - from).min(content);
                places[at].push((begin, stop, name));
            }
        }
    }

    /// One line of [`Masker::mask_patch`], put in `masked`: a header before
    /// the first hunk, else a hunk's line.
    fn mask_patch_line(&self, line: &str, in_hunks: bool, masked: &mut String) {
        let kept = if let Some(after) = line.strip_prefix(HUNK) {
            after
                .split_once(HUNK)
                .filter(|(counts, _)| are_counts(counts))
                .map(|(counts, _)| HUNK.len() + counts.len() + HUNK.len())
        } else if in_hunks {
            line.chars()
                .next()
                .filter(|c| LINE_MARKERS.contains(c))
                .map(char::len_utf8)
        } else {
            HEADER_MARKERS
                .iter()
                .find(|marker| line.starts_with(**marker))
                .map(|marker| marker.len())
        };
        match kept.and_then(|end| line.split_at_checked(end)) {
            Some((kept, rest)) if !self.begins_within(line, kept.len()) => {
                masked.push_str(kept);
                self.put_masked(rest, masked);
            }
            _ => self.put_masked(line, masked),
        }
    }

    /// `text` into `masked` as [`Masker::mask_lines`] masks it: each place
    /// of [`Masker::spans`] becomes its mark on each line it covers, each
    /// line keeping its end (`\n` or `\r\n`).
    fn put_masked(&self, text: &str, masked: &mut String) {
        let mut pos = 0;
        for (start, end, name) in self.spans(text) {
            masked.push_str(&text[pos..start]);
            for piece in text[start..end].split_inclusive('\n') {
                Mask::Name.put(masked, name);
                masked.push_str(ending(piece));
            }
            pos = end;
        }
        masked.push_str(&text[pos..]);
    }

    /// The places of `text` to mask, in order, each with the name of its
    /// mark: each match of [`Masker::next_match`], joined with every match
    /// that begins inside it and runs past its end, so that what overlaps is
    /// masked as one under the first match's name and no tail shows.
    fn spans(&self, text: &str) -> Vec<(usize, usize, &str)> {
        let mut spans = Vec::new();
        let mut from = 0;
        while let Some((start, mut end, name)) = self.next_match(text, from) {
            let mut next = after_char(text, start);
            while next < end {
                match self.next_match(text, next) {
                    Some((other, other_end, _)) if other < end => {
                        end = end.max(other_end);
                        next = after_char(text, other);
                    }
                    _ => break,
                }
            }
            spans.push((start, end, name));
            // Every value and value line is at least one byte long.
            from = end;
        }
        spans
    }

    /// The first whole value or one of `value_lines` that begins in `text`
    /// at byte `from` (a character's boundary) or after: where it begins and
    /// ends, and its value's name. Of what begins at one place the longest,
    /// of two alike the whole value. Read one character at a time if the
    /// matcher could not be built.
    fn next_match(&self, text: &str, from: usize) -> Option<(usize, usize, &str)> {
        let matcher = if self.value_lines.is_empty() {
            &self.values_ac
        } else {
            &self.line_rule_ac
        };
        let Some(ac) = matcher else {
            return text[from..].char_indices().find_map(|(at, _)| {
                let at = from + at;
                self.longest_at(&text[at..])
                    .map(|(name, len)| (at, at + len, name))
            });
        };
        let found = ac.find(Input::new(text).range(from..))?;
        let pattern = found.pattern().as_usize();
        let value = match pattern.checked_sub(self.values.len()) {
            None => pattern,
            Some(at) => self.value_lines[at].1,
        };
        Some((found.start(), found.end(), self.values[value].0.as_str()))
    }

    /// Of the whole values and `value_lines` that `text` begins with, the
    /// longest (of two alike, the whole value): its mark's name and its
    /// length in bytes.
    fn longest_at(&self, text: &str) -> Option<(&str, usize)> {
        let values = self
            .values
            .iter()
            .map(|(name, value)| (name.as_str(), matched(value)));
        let lines = self
            .value_lines
            .iter()
            .map(|(line, at)| (self.values[*at].0.as_str(), line.as_str()));
        let mut found: Option<(&str, usize)> = None;
        for (name, pattern) in values.chain(lines) {
            if text.starts_with(pattern) && found.is_none_or(|(_, len)| pattern.len() > len) {
                found = Some((name, pattern.len()));
            }
        }
        found
    }

    /// Whether a whole value or one of `value_lines` begins in `line` before
    /// byte `end`, in what a patch line would keep.
    fn begins_within(&self, line: &str, end: usize) -> bool {
        line.char_indices()
            .take_while(|(at, _)| *at < end)
            .any(|(at, _)| self.longest_at(&line[at..]).is_some())
    }
}

/// The byte after the character that begins at byte `at` of `text`.
fn after_char(text: &str, at: usize) -> usize {
    at + text[at..].chars().next().map_or(1, char::len_utf8)
}

/// How `text` ends: `\r\n`, `\n`, or with no line end.
fn ending(text: &str) -> &'static str {
    if text.ends_with("\r\n") {
        "\r\n"
    } else if text.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

/// Whether a hunk's `line` belongs to a side of the file: a context, a
/// removed or an added line.
fn on_a_side(line: &str) -> bool {
    SIDES.iter().any(|side| line.starts_with(*side))
}

/// `line` into `masked`, each of its `places` replaced by its mark: places
/// that overlap (and one that covers only the end of another) are masked as
/// one, under the mark of the one that begins first, the longest of those.
/// The line keeps the rest, its end included.
fn put_places(line: &str, mut places: Vec<Place<'_>>, masked: &mut String) {
    places.sort_unstable_by_key(|&(start, end, _)| (start, std::cmp::Reverse(end)));
    let mut places = places.into_iter().peekable();
    let mut pos = 0;
    while let Some((start, mut end, name)) = places.next() {
        while let Some((_, next_end, _)) =
            places.next_if(|&(next, next_end, _)| next < end || (next == end && next == next_end))
        {
            end = end.max(next_end);
        }
        masked.push_str(&line[pos..start]);
        Mask::Name.put(masked, name);
        pos = end;
    }
    masked.push_str(&line[pos..]);
}

/// Whether `counts`, the text between a hunk line's two `@@`, is
/// ` -N[,N] +N[,N] `, each `N` digits.
fn are_counts(counts: &str) -> bool {
    let Some(ranges) = counts
        .strip_prefix(" -")
        .and_then(|ranges| ranges.strip_suffix(' '))
    else {
        return false;
    };
    ranges
        .split_once(" +")
        .is_some_and(|(old, new)| is_range(old) && is_range(new))
}

/// Whether `range` is `N` or `N,N`, each `N` digits.
fn is_range(range: &str) -> bool {
    let (start, count) = range.split_once(',').unwrap_or((range, "0"));
    is_number(start) && is_number(count)
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::parts::{
        ContentBlock, Diff, EntryMeta, EntryStatus, FilePatch, FoldMeta, LinkMeta, LinkType,
        Location, Notice, NoticeMeta, NoticeSeverity, Part, PlanEntry, PlanForm, PlanPart,
        Priority, ResourceLink, Thought, TodoCounts, TodoList, TodoMeta, ToolCall, ToolCallContent,
        ToolCallMeta, ToolKind, ToolStatus,
    };
    use serde_json::json;

    use super::super::tests::env_of;
    use super::are_counts;
    use crate::mask::Masker;
    use helmsmith_contracts::secret::agent_env::AgentEnv;

    const VALUE: &str = "s3cr3t-value-99";

    fn masker() -> Masker {
        Masker::new(&env_of(&[
            ("API_KEY", VALUE),
            ("PEM", "BEGIN-KEY-LINE-ONE\nSECOND-KEY-LINE-TWO"),
        ]))
    }

    fn text_item(text: String) -> ToolCallContent {
        ToolCallContent::Content {
            content: ContentBlock::Text { text },
        }
    }

    /// A tool call holding `value` in its title, its input's command, its
    /// output's `stdout` and a nested array, a text item, a location's path,
    /// a diff's path and both texts, a patch's path and its lines, and its
    /// tool's name; and in its id, `toolu_` and `value`.
    fn call_holding(value: &str) -> ToolCall {
        let path = format!("/work/{value}.rs");
        let patch = format!(
            "--- {path}\n+++ {path}\n@@ -1,2 +1,2 @@\n a\n-key = {value}\n+key = \"{value}\"\n"
        );
        ToolCall {
            tool_call_id: format!("toolu_{value}"),
            title: format!("Bash {value}"),
            kind: ToolKind::Execute,
            status: ToolStatus::Completed,
            raw_input: Some(json!({"command": format!("cat {path}")})),
            raw_output: Some(json!({"stdout": format!("key = {value}"), "nested": [[value]]})),
            content: vec![
                text_item(format!("key = {value}\n")),
                ToolCallContent::Diff(Diff {
                    path: path.clone(),
                    old_text: Some(format!("a\nkey = {value}\n")),
                    new_text: format!("a\nkey = \"{value}\"\n"),
                }),
            ],
            locations: vec![Location {
                path: path.clone(),
                line: Some(2),
            }],
            meta: ToolCallMeta {
                tool: format!("mcp__{value}__read"),
                more: false,
                ended_with_turn: false,
                diffs: vec![FilePatch {
                    path,
                    patch,
                    added: 1,
                    removed: 1,
                    cut: false,
                    positions: true,
                    texts_omitted: false,
                }],
                more_files: None,
                diffs_folded: None,
                sub_agent: None,
            },
        }
    }

    /// One part of each kind holding `value` wherever a program writes, and
    /// never in an id, a session, a type or the daemon's own words.
    fn parts_holding(value: &str) -> Vec<Part> {
        let mut call = call_holding(value);
        call.tool_call_id = "toolu_01".into();
        let entry = PlanEntry {
            content: format!("Rotate {value}"),
            priority: Priority::High,
            status: EntryStatus::InProgress,
            meta: EntryMeta {
                active_form: Some(format!("Rotating {value}")),
                task_id: Some("1".into()),
            },
        };
        vec![
            Part::Thought(Thought {
                text: Some(format!("I will read {value}.")),
                duration_ms: 6_000,
                estimated_tokens: Some(240),
                meta: FoldMeta { more: false },
            }),
            Part::ToolCall(call),
            Part::Plan(PlanPart {
                form: PlanForm::Markdown,
                plan_id: "toolu_09".into(),
                content: format!("# Plan\n\nUse {value}.\n"),
                path: Some(format!("/work/{value}.md")),
                meta: FoldMeta { more: false },
            }),
            Part::Todo(TodoList {
                entries: vec![entry],
                meta: TodoMeta {
                    session_id: Some("session-1".into()),
                    counts: TodoCounts {
                        done: 0,
                        in_progress: 1,
                        all: 1,
                    },
                    more: false,
                },
            }),
            Part::Artifact(ResourceLink {
                link: LinkType::ResourceLink,
                uri: format!("file:///work/{value}.md"),
                name: format!("{value}.md"),
                mime_type: Some("text/markdown".into()),
                title: Some(format!("The {value} report")),
                size: Some(12),
                meta: LinkMeta {
                    relative_path: format!("{value}.md"),
                    more: false,
                },
            }),
            Part::Notice(Notice {
                title: format!("The branch {value} is behind."),
                severity: NoticeSeverity::Info,
                meta: NoticeMeta {
                    source: "sandbox".into(),
                    more: false,
                    cli: None,
                },
            }),
        ]
    }

    #[test]
    fn every_string_of_a_tool_call_is_masked() {
        // the value in the title, rawInput.command, rawOutput.stdout and a nested array, a text
        // item, a location's path, a Diff's path and texts, a FilePatch's path and patch, and
        // _meta.tool; toolCallId "toolu_s3cr3t-value-99"
        let masker = masker();
        let mut call = call_holding(VALUE);
        let planted = serde_json::to_string(&call).unwrap().matches(VALUE).count();
        masker.mask_tool_call(&mut call);
        let json = serde_json::to_string(&call).unwrap();
        let left = json.matches(VALUE).count();
        assert_eq!(left, 1, "only the program's own id is left, found {left}");
        assert_eq!(
            json.matches("[API_KEY]").count(),
            planted - 1,
            "each place but the id is masked"
        );
        assert_eq!(call.tool_call_id, format!("toolu_{VALUE}"));
    }

    #[test]
    fn a_patch_is_masked_line_by_line_and_keeps_its_counts() {
        let masker = masker();
        let patch = "--- /work/s3cr3t-value-99.rs\n+++ /work/s3cr3t-value-99.rs\n@@ -1,2 +1,2 @@ fn s3cr3t-value-99()\n let a = 1;\n-let key = \"old\";\n+let key = \"s3cr3t-value-99\";\n";
        assert_eq!(
            masker.mask_patch(patch),
            "--- /work/[API_KEY].rs\n+++ /work/[API_KEY].rs\n@@ -1,2 +1,2 @@ fn [API_KEY]()\n let a = 1;\n-let key = \"old\";\n+let key = \"[API_KEY]\";\n"
        );
    }

    #[test]
    fn a_value_of_several_lines_is_masked_on_each_of_its_lines() {
        let masker = masker();
        let patch = "--- /work/k.pem\n+++ /work/k.pem\n@@ -0,0 +1,3 @@\n+BEGIN-KEY-LINE-ONE\n+SECOND-KEY-LINE-TWO\n+end\n";
        assert_eq!(
            masker.mask_patch(patch),
            "--- /work/k.pem\n+++ /work/k.pem\n@@ -0,0 +1,3 @@\n+[PEM]\n+[PEM]\n+end\n"
        );
    }

    #[test]
    fn a_patch_line_without_its_marker_is_masked_whole() {
        // a header line and a hunk's line that begin with the value, a hunk line with no second
        // @@, an empty line in a hunk, and lines that end with \r\n
        let masker = masker();
        let patch = "s3cr3t-value-99.rs\n--- /work/a.rs\r\n+++ /work/a.rs\r\n@@ -1,3 +1,3 @@\r\n\n s3cr3t-value-99\r\ns3cr3t-value-99\n@@ s3cr3t-value-99\n";
        let masked = masker.mask_patch(patch);
        assert_eq!(
            masked,
            "[API_KEY].rs\n--- /work/a.rs\r\n+++ /work/a.rs\r\n@@ -1,3 +1,3 @@\r\n\n [API_KEY]\r\n[API_KEY]\n@@ [API_KEY]\n"
        );
        assert_eq!(masked.lines().count(), patch.lines().count());
    }

    #[test]
    fn diff_texts_keep_their_line_count_when_masked() {
        let masker = masker();
        let text = "a\nBEGIN-KEY-LINE-ONE\nSECOND-KEY-LINE-TWO\nkey = s3cr3t-value-99\nz\n";
        let masked = masker.mask_lines(text);
        assert_eq!(masked, "a\n[PEM]\n[PEM]\nkey = [API_KEY]\nz\n");
        assert_eq!(masked.lines().count(), text.lines().count());
    }

    #[test]
    fn a_line_that_is_a_whole_value_takes_that_value_s_mark() {
        // LINE is the PEM's first line whole: of the two alike, the whole value's mark, as a
        // failure's stderr tail reads them
        let masker = Masker::new(&env_of(&[
            ("LINE", "BEGIN-KEY-LINE-ONE"),
            ("PEM", "BEGIN-KEY-LINE-ONE\nSECOND-KEY-LINE-TWO"),
        ]));
        assert_eq!(
            masker.mask_lines("BEGIN-KEY-LINE-ONE\r\nSECOND-KEY-LINE-TWO"),
            "[LINE]\r\n[PEM]"
        );
    }

    #[test]
    fn a_hunk_line_keeps_only_counts() {
        // the value between the two @@; counts kept, with and without a function after them;
        // counts that are not digits, with a value after them; a value that begins in counts
        let masker = Masker::new(&env_of(&[
            ("API_KEY", VALUE),
            ("TAIL", "x @@ fn tail-secret"),
            ("COUNT", "3 @@ fn count-secret"),
        ]));
        let patch = "--- /work/a.rs\n+++ /work/a.rs\n@@ s3cr3t-value-99 @@ x\n@@ -1 +1 @@\n@@ -1,2 +1,3 @@ fn x\n@@ -1,2 +1,3x @@ fn tail-secret\n@@ -1,2 +1,3 @@ fn count-secret\n";
        let masked = masker.mask_patch(patch);
        assert_eq!(
            masked,
            "--- /work/a.rs\n+++ /work/a.rs\n@@ [API_KEY] @@ x\n@@ -1 +1 @@\n@@ -1,2 +1,3 @@ fn x\n@@ -1,2 +1,3[TAIL]\n@@ -1,2 +1,[COUNT]\n"
        );
        assert_eq!(masked.lines().count(), patch.lines().count());
    }

    #[test]
    fn a_hunk_s_counts_are_digits_only() {
        for counts in [" -1 +1 ", " -1,2 +1,3 ", " -0,0 +1,3000 "] {
            assert!(are_counts(counts), "{counts:?} are counts");
        }
        for not in [
            " -1,2 +1,3x ",
            " s3cr3t-value-99 ",
            "-1 +1",
            " -1 +1",
            " -1, +1 ",
            " -1,2 +1,3 +1 ",
            " - +1 ",
            "",
        ] {
            assert!(!are_counts(not), "{not:?} are not counts");
        }
    }

    #[test]
    fn a_value_of_several_lines_with_text_beside_it_is_masked() {
        // KEY="…" holds the value: its first line follows text, its last is followed by text
        let masker = Masker::new(&env_of(&[("MULTI", "line-one-secret\nline-two-secret")]));
        let text = "KEY=\"line-one-secret\nline-two-secret\"\nz\n";
        let masked = masker.mask_lines(text);
        assert_eq!(masked, "KEY=\"[MULTI]\n[MULTI]\"\nz\n");
        assert_eq!(masked.lines().count(), text.lines().count());
        let patch = "--- /work/.env\n+++ /work/.env\n@@ -0,0 +1,3 @@\n+KEY=\"line-one-secret\n+line-two-secret\"\n+z\n";
        let masked = masker.mask_patch(patch);
        assert_eq!(
            masked,
            "--- /work/.env\n+++ /work/.env\n@@ -0,0 +1,3 @@\n+KEY=\"[MULTI]\n+[MULTI]\"\n+z\n"
        );
        assert_eq!(masked.lines().count(), patch.lines().count());
    }

    #[test]
    fn without_its_matcher_the_line_rule_masks_alike() {
        let mut masker = Masker::new(&env_of(&[
            ("API_KEY", VALUE),
            ("MULTI", "line-one-secret\nline-two-secret"),
        ]));
        masker.line_rule_ac = None;
        let text = "KEY=\"line-one-secret\nline-two-secret\" s3cr3t-value-99\n";
        assert_eq!(
            masker.mask_lines(text),
            "KEY=\"[MULTI]\n[MULTI]\" [API_KEY]\n"
        );
    }

    #[test]
    fn a_value_that_begins_at_a_line_s_marker_masks_the_line_whole() {
        // FLAG begins with "-": a removed line that is FLAG without its own "-", and one that
        // holds FLAG whole; DASH begins inside a header's "--- "
        let masker = Masker::new(&env_of(&[
            ("FLAG", "-flag-s3cr3t-1"),
            ("DASH", "- /work/dash-secret"),
        ]));
        let patch = "--- /work/dash-secret.rs\n+++ /work/b.rs\n@@ -1,2 +0,0 @@\n-flag-s3cr3t-1\n--flag-s3cr3t-1\n";
        let masked = masker.mask_patch(patch);
        assert_eq!(
            masked,
            "--[DASH].rs\n+++ /work/b.rs\n@@ -1,2 +0,0 @@\n[FLAG]\n-[FLAG]\n"
        );
        assert_eq!(masked.lines().count(), patch.lines().count());
    }

    /// Masks `part` by `masker`'s method of its kind; `false` for a thought,
    /// a notice, an approval, a question, a flow step and a task, which have
    /// none: the turn masks a thought's text as it streams, and the strings
    /// of the others are masked before the part is made.
    fn mask_by_kind(masker: &Masker, part: &mut Part) -> bool {
        match part {
            Part::ToolCall(call) => masker.mask_tool_call(call),
            Part::Plan(plan) => masker.mask_plan(plan),
            Part::Todo(list) => masker.mask_entries(&mut list.entries),
            Part::Artifact(link) => masker.mask_link(link),
            Part::Thought(_)
            | Part::Notice(_)
            | Part::Approval(_)
            | Part::Ask(_)
            | Part::Step(_)
            | Part::Task(_) => return false,
        }
        true
    }

    #[test]
    fn a_plan_a_to_do_list_and_a_link_are_masked_in_each_string() {
        // a plan's text and path; an entry's words and its words while it runs; a link's
        // address, name, title and path
        let masker = masker();
        let mut kinds = Vec::new();
        for mut part in parts_holding(VALUE) {
            if !mask_by_kind(&masker, &mut part) {
                continue;
            }
            kinds.push(part.kind().as_str());
            let json = part.to_value().unwrap().to_string();
            assert!(
                !json.contains(VALUE),
                "a {} part kept the value",
                part.kind().as_str()
            );
        }
        assert_eq!(kinds, ["tool_call", "plan", "todo", "artifact"]);
    }

    #[test]
    fn an_empty_masker_changes_nothing() {
        let empty = Masker::new(&AgentEnv::new(vec![]));
        let mut kinds = Vec::new();
        for mut part in parts_holding(VALUE) {
            let before = part.clone();
            if mask_by_kind(&empty, &mut part) {
                kinds.push(part.kind().as_str());
            }
            assert!(part == before, "a {} part changed", part.kind().as_str());
        }
        assert_eq!(kinds, ["tool_call", "plan", "todo", "artifact"]);
    }

    /// A masker of `vars` with its matchers, and one without them, which
    /// reads one character at a time.
    fn fast_and_slow(vars: &[(&str, &str)]) -> [Masker; 2] {
        let mut slow = Masker::new(&env_of(vars));
        slow.values_ac = None;
        slow.line_rule_ac = None;
        [Masker::new(&env_of(vars)), slow]
    }

    #[test]
    fn a_key_read_line_by_line_is_masked_in_a_tool_s_output_and_input() {
        // a Read result numbers each line, so the key never shows whole: as a text item, inside
        // rawOutput, indented in an Edit's rawInput, and indented in a command, its card's title
        let masker = masker();
        let numbered = "1\tBEGIN-KEY-LINE-ONE\n2\tSECOND-KEY-LINE-TWO\n";
        let mut call = call_holding("plain");
        call.title = "cat <<EOF\n    BEGIN-KEY-LINE-ONE\n    SECOND-KEY-LINE-TWO\nEOF".into();
        call.content = vec![text_item(numbered.into())];
        call.raw_output = Some(json!({"type": "text", "file": {"content": numbered}}));
        call.raw_input = Some(json!({
            "old_string": "    BEGIN-KEY-LINE-ONE\n    SECOND-KEY-LINE-TWO\n",
            "new_string": "",
        }));
        masker.mask_tool_call(&mut call);
        assert_eq!(call.title, "cat <<EOF\n    [PEM]\n    [PEM]\nEOF");
        assert_eq!(call.content, vec![text_item("1\t[PEM]\n2\t[PEM]\n".into())]);
        assert_eq!(
            call.raw_output,
            Some(json!({"type": "text", "file": {"content": "1\t[PEM]\n2\t[PEM]\n"}}))
        );
        assert_eq!(
            call.raw_input,
            Some(json!({"old_string": "    [PEM]\n    [PEM]\n", "new_string": ""}))
        );
    }

    /// A path holding one line of the `PEM` value, and that path masked.
    const KEY_LINE_PATH: [&str; 2] = ["/work/BEGIN-KEY-LINE-ONE.md", "/work/[PEM].md"];

    #[test]
    fn a_key_line_in_a_path_is_masked_in_each_path_of_a_call() {
        // the path is in rawInput too, masked by lines: a location's, a diff's and a patch's
        let masker = masker();
        let mut call = call_holding("plain");
        call.locations[0].path = KEY_LINE_PATH[0].into();
        call.content[1] = ToolCallContent::Diff(Diff {
            path: KEY_LINE_PATH[0].into(),
            old_text: None,
            new_text: "x\n".into(),
        });
        call.meta.diffs[0].path = KEY_LINE_PATH[0].into();
        masker.mask_tool_call(&mut call);
        let ToolCallContent::Diff(diff) = &call.content[1] else {
            panic!("the diff is the second item");
        };
        assert_eq!(
            [
                call.locations[0].path.as_str(),
                diff.path.as_str(),
                call.meta.diffs[0].path.as_str(),
            ],
            [KEY_LINE_PATH[1]; 3]
        );
    }

    #[test]
    fn a_key_line_in_a_link_s_path_is_masked_in_each_of_its_strings() {
        // a link is made from a Write's path, which its card's input holds, masked by lines
        let masker = masker();
        let mut link = ResourceLink {
            link: LinkType::ResourceLink,
            uri: format!("file://{}", KEY_LINE_PATH[0]),
            name: "BEGIN-KEY-LINE-ONE.md".into(),
            mime_type: Some("text/markdown".into()),
            title: Some("BEGIN-KEY-LINE-ONE".into()),
            size: Some(1),
            meta: LinkMeta {
                relative_path: "BEGIN-KEY-LINE-ONE.md".into(),
                more: false,
            },
        };
        masker.mask_link(&mut link);
        assert_eq!(
            [
                link.uri.as_str(),
                link.name.as_str(),
                link.title.as_deref().unwrap_or_default(),
                link.meta.relative_path.as_str(),
            ],
            ["file:///work/[PEM].md", "[PEM].md", "[PEM]", "[PEM].md"]
        );
    }

    #[test]
    fn a_key_line_in_a_to_do_entry_s_words_is_masked() {
        // an entry's words are a to-do tool's input
        let masker = masker();
        let mut entries = [PlanEntry {
            content: "Rotate BEGIN-KEY-LINE-ONE".into(),
            priority: Priority::High,
            status: EntryStatus::Pending,
            meta: EntryMeta {
                active_form: Some("Rotating BEGIN-KEY-LINE-ONE".into()),
                task_id: Some("1".into()),
            },
        }];
        masker.mask_entries(&mut entries);
        assert_eq!(
            [
                entries[0].content.as_str(),
                entries[0].meta.active_form.as_deref().unwrap_or_default(),
            ],
            ["Rotate [PEM]", "Rotating [PEM]"]
        );
    }

    #[test]
    fn a_key_written_whole_shows_none_of_its_lines() {
        // its last line is under 8 bytes: masked with the rest when the key is there whole,
        // on lines of its own or with text before its first line and after its last
        let vars = [
            ("KEY", "first-line-of-the-key\nsecond-line-of-it\nend="),
            ("CRLF", "first-line-of-crlf\r\nsecond-line-of-crlf\r\nfin="),
        ];
        for masker in fast_and_slow(&vars) {
            let text = "a\nfirst-line-of-the-key\nsecond-line-of-it\nend=\nz\n";
            assert_eq!(masker.mask_lines(text), "a\n[KEY]\n[KEY]\n[KEY]\nz\n");
            let beside = "KEY=\"first-line-of-the-key\nsecond-line-of-it\nend=\"\n";
            assert_eq!(masker.mask_lines(beside), "KEY=\"[KEY]\n[KEY]\n[KEY]\"\n");
            let crlf = "B=first-line-of-crlf\r\nsecond-line-of-crlf\r\nfin=;\r\n";
            assert_eq!(masker.mask_lines(crlf), "B=[CRLF]\r\n[CRLF]\r\n[CRLF];\r\n");
        }
    }

    #[test]
    fn a_key_written_whole_into_a_patch_shows_none_of_its_lines() {
        // its last line is under 8 bytes: masked with the rest when the key is whole on one
        // side of a hunk, added or removed, with a context line inside it, with text before its
        // first line and after its last, before a `\` line, and with lines that end with \r\n
        let vars = [
            ("KEY", "first-line-of-the-key\nsecond-line-of-it\nend="),
            ("CRLF", "first-line-of-crlf\r\nsecond-line-of-crlf\r\nfin="),
        ];
        let cases = [
            (
                "@@ -0,0 +1,3 @@\n+first-line-of-the-key\n+second-line-of-it\n+end=\n",
                "@@ -0,0 +1,3 @@\n+[KEY]\n+[KEY]\n+[KEY]\n",
            ),
            (
                "@@ -1,3 +0,0 @@\n-first-line-of-the-key\n-second-line-of-it\n-end=\n",
                "@@ -1,3 +0,0 @@\n-[KEY]\n-[KEY]\n-[KEY]\n",
            ),
            (
                "@@ -1,3 +1,3 @@\n-first-line-of-the-key\n second-line-of-it\n-end=\n+a\n+b\n",
                "@@ -1,3 +1,3 @@\n-[KEY]\n [KEY]\n-[KEY]\n+a\n+b\n",
            ),
            (
                "@@ -0,0 +1,3 @@\n+KEY=\"first-line-of-the-key\n+second-line-of-it\n+end=\"\n",
                "@@ -0,0 +1,3 @@\n+KEY=\"[KEY]\n+[KEY]\n+[KEY]\"\n",
            ),
            (
                "@@ -0,0 +1,3 @@\n+first-line-of-the-key\n+second-line-of-it\n+end=\n\\ No newline at end of file\n",
                "@@ -0,0 +1,3 @@\n+[KEY]\n+[KEY]\n+[KEY]\n\\ No newline at end of file\n",
            ),
            (
                "@@ -0,0 +1,3 @@\r\n+B=first-line-of-crlf\r\n+second-line-of-crlf\r\n+fin=;\r\n",
                "@@ -0,0 +1,3 @@\r\n+B=[CRLF]\r\n+[CRLF]\r\n+[CRLF];\r\n",
            ),
        ];
        for masker in fast_and_slow(&vars) {
            for (patch, masked) in cases {
                assert_eq!(masker.mask_patch(patch), masked);
            }
        }
    }

    #[test]
    fn a_value_split_across_two_hunks_shows_only_its_short_lines() {
        // a kept limit: each hunk is read on its own, so the key is never whole; its lines of
        // 8 bytes or more are still masked by the line rule
        let vars = [("KEY", "first-line-of-the-key\nsecond-line-of-it\nend=")];
        let patch =
            "@@ -1 +1 @@\n+first-line-of-the-key\n@@ -10,2 +10,2 @@\n+second-line-of-it\n+end=\n";
        for masker in fast_and_slow(&vars) {
            assert_eq!(
                masker.mask_patch(patch),
                "@@ -1 +1 @@\n+[KEY]\n@@ -10,2 +10,2 @@\n+[KEY]\n+end=\n"
            );
        }
    }

    #[test]
    fn overlapping_values_are_masked_as_one() {
        // a value's line runs into a whole value, and two whole values overlap: the mark of the
        // first covers both, in a text and in a patch's line
        let vars = [
            ("API_KEY", VALUE),
            ("SPLIT", "prefix-s3cr\nsecond-line-x"),
            ("FIRST", "aaa-5ecret-zzz"),
            ("SECOND", "zzz-5ecret-aaa"),
        ];
        for masker in fast_and_slow(&vars) {
            assert_eq!(
                masker.mask_lines("prefix-s3cr3t-value-99 and aaa-5ecret-zzz-5ecret-aaa.\n"),
                "[SPLIT] and [FIRST].\n"
            );
            assert_eq!(
                masker.mask_patch("@@ -1 +1 @@\n+prefix-s3cr3t-value-99\n"),
                "@@ -1 +1 @@\n+[SPLIT]\n"
            );
        }
    }

    #[test]
    fn a_line_of_white_space_is_never_a_value_s_line() {
        // the value's middle line is eight spaces: an indented blank line is no part of it
        let vars = [("INDENTED", "first-line-secret\n        \nlast-line-secret")];
        for masker in fast_and_slow(&vars) {
            assert_eq!(
                masker.mask_lines("fn a() {\n        \n}\n"),
                "fn a() {\n        \n}\n"
            );
            let patch = "@@ -1,3 +1,3 @@\n fn a() {\n+        \n }\n";
            assert_eq!(masker.mask_patch(patch), patch);
        }
    }
}
