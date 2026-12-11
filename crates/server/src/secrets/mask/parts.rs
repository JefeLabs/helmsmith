//! Masking a reply's parts: every string a program wrote into one, before
//! it is bounded, stored, streamed or published.
//!
//! A tool's input and output are masked as a polish pass's answer is
//! ([`Masker::mask_json`]), keys included. A diff's texts are masked line by
//! line ([`Masker::mask_lines`]), and so is a patch, its markers and its
//! hunks' counts kept ([`Masker::mask_patch`]): each keeps its number of
//! lines, and a value of several lines shows none of its lines of
//! [`MIN_MASKED_BYTES`](super::MIN_MASKED_BYTES) or more. Every other
//! string is masked whole ([`Masker::mask`]). The program's own ids (a tool
//! call's, a plan's, a to-do entry's and its session's) are left, as a
//! session id is, and so are the daemon's own words (an artifact's media
//! type, a notice's source).

use smithagents_core::parts::{
    ContentBlock, Part, PlanEntry, PlanPart, ResourceLink, ToolCall, ToolCallContent,
};

use super::{matched, Mask, Masker};

/// A patch's header markers, kept before its first hunk.
const HEADER_MARKERS: [&str; 2] = ["--- ", "+++ "];
/// The markers a hunk's line begins with, kept.
const LINE_MARKERS: [char; 4] = [' ', '+', '-', '\\'];
/// What begins a hunk's header line, and ends its counts.
const HUNK: &str = "@@";

// The turn's masking is the caller; until it gives these a part, only the
// tests do.
#[allow(dead_code)]
impl Masker {
    /// Every string of `part` a program wrote, masked as its kind says: a
    /// thought's text; a tool call's as [`Masker::mask_tool_call`] says; a
    /// plan's, the to-do entries' and an artifact's as their own methods
    /// say; a notice's sentence.
    pub(crate) fn mask_part(&self, part: &mut Part) {
        if self.is_empty() {
            return;
        }
        match part {
            Part::Thought(thought) => {
                if let Some(text) = &mut thought.text {
                    *text = self.mask(text);
                }
            }
            Part::ToolCall(call) => self.mask_tool_call(call),
            Part::Plan(plan) => self.mask_plan(plan),
            Part::Todo(list) => self.mask_entries(&mut list.entries),
            Part::Artifact(link) => self.mask_link(link),
            Part::Notice(notice) => notice.title = self.mask(&notice.title),
        }
    }

    /// A tool call's title, its input and output (every string, keys
    /// included), its text items, each diff's path and its texts line by
    /// line, each location's path, its tool's name, and each patch's path
    /// and its lines. Its id is the program's own, and left.
    pub(crate) fn mask_tool_call(&self, call: &mut ToolCall) {
        if self.is_empty() {
            return;
        }
        call.title = self.mask(&call.title);
        for raw in [&mut call.raw_input, &mut call.raw_output]
            .into_iter()
            .flatten()
        {
            self.mask_json(raw);
        }
        for item in &mut call.content {
            match item {
                ToolCallContent::Content {
                    content: ContentBlock::Text { text },
                } => *text = self.mask(text),
                ToolCallContent::Diff(diff) => {
                    diff.path = self.mask(&diff.path);
                    if let Some(old_text) = &mut diff.old_text {
                        *old_text = self.mask_lines(old_text);
                    }
                    diff.new_text = self.mask_lines(&diff.new_text);
                }
            }
        }
        for location in &mut call.locations {
            location.path = self.mask(&location.path);
        }
        call.meta.tool = self.mask(&call.meta.tool);
        for patch in &mut call.meta.diffs {
            patch.path = self.mask(&patch.path);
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

    /// Each to-do entry's words and its words while it runs; its task's id
    /// is left.
    pub(crate) fn mask_entries(&self, entries: &mut [PlanEntry]) {
        if self.is_empty() {
            return;
        }
        for entry in entries {
            entry.content = self.mask(&entry.content);
            if let Some(active_form) = &mut entry.meta.active_form {
                *active_form = self.mask(active_form);
            }
        }
    }

    /// An artifact's address, name, title and path in the agent's folder;
    /// its media type is the daemon's own, and left.
    pub(crate) fn mask_link(&self, link: &mut ResourceLink) {
        if self.is_empty() {
            return;
        }
        link.uri = self.mask(&link.uri);
        link.name = self.mask(&link.name);
        if let Some(title) = &mut link.title {
            *title = self.mask(title);
        }
        link.meta.relative_path = self.mask(&link.meta.relative_path);
    }

    /// Each line of `text` (to and with its `\n`) masked on its own; and a
    /// line that is a whole line, of
    /// [`MIN_MASKED_BYTES`](super::MIN_MASKED_BYTES) or more, of a value of
    /// several lines (compared without its `\r`) replaced by that value's
    /// mark, as a failure's stderr tail is read. Of a value of one line and a
    /// value's line alike, the whole value's mark. The text keeps its number
    /// of lines.
    pub(crate) fn mask_lines(&self, text: &str) -> String {
        if self.is_empty() {
            return text.to_owned();
        }
        let mut masked = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            self.mask_line(line, &mut masked);
        }
        masked
    }

    /// A unified diff, line by line. The lines before its first hunk are
    /// headers: one that begins `--- ` or `+++ ` keeps those four characters
    /// and the rest (a path) is masked. A line beginning `@@` keeps
    /// everything through its second `@@` (its counts), and what follows is
    /// masked. Any other line of a hunk keeps its first character (` `, `+`,
    /// `-` or `\`) and the rest is masked as a line of
    /// [`Masker::mask_lines`]. A line with none of these beginnings is masked
    /// whole, as a line of [`Masker::mask_lines`], so no value begins in what
    /// is kept. The patch keeps its lines and its hunks' counts.
    pub(crate) fn mask_patch(&self, patch: &str) -> String {
        if self.is_empty() {
            return patch.to_owned();
        }
        let mut masked = String::with_capacity(patch.len());
        let mut in_hunks = false;
        for line in patch.split_inclusive('\n') {
            in_hunks |= line.starts_with(HUNK);
            self.mask_patch_line(line, in_hunks, &mut masked);
        }
        masked
    }

    /// One line of [`Masker::mask_patch`], put in `masked`: a header before
    /// the first hunk, else a hunk's line.
    fn mask_patch_line(&self, line: &str, in_hunks: bool, masked: &mut String) {
        if let Some(after) = line.strip_prefix(HUNK) {
            if let Some((counts, rest)) = after.split_once(HUNK) {
                masked.push_str(HUNK);
                masked.push_str(counts);
                masked.push_str(HUNK);
                masked.push_str(&self.mask(rest));
                return;
            }
        } else if in_hunks {
            let mut rest = line.chars();
            if let Some(marker) = rest.next().filter(|c| LINE_MARKERS.contains(c)) {
                masked.push(marker);
                self.mask_line(rest.as_str(), masked);
                return;
            }
        } else if let Some((marker, rest)) = HEADER_MARKERS
            .iter()
            .find_map(|marker| Some((*marker, line.strip_prefix(marker)?)))
        {
            masked.push_str(marker);
            masked.push_str(&self.mask(rest));
            return;
        }
        self.mask_line(line, masked);
    }

    /// One line of [`Masker::mask_lines`], put in `masked`.
    fn mask_line(&self, line: &str, masked: &mut String) {
        match self.line_at(line) {
            Some((name, end)) if !self.is_a_value(&line[..line.len() - end.len()]) => {
                Mask::Name.put(masked, name);
                masked.push_str(end);
            }
            _ => masked.push_str(&self.mask(line)),
        }
    }

    /// Whether `text` is a whole value, as it is matched.
    fn is_a_value(&self, text: &str) -> bool {
        self.values.iter().any(|(_, value)| matched(value) == text)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use smithagents_core::parts::{
        ContentBlock, Diff, EntryMeta, EntryStatus, FilePatch, FoldMeta, LinkMeta, LinkType,
        Location, Notice, NoticeMeta, NoticeSeverity, Part, PlanEntry, PlanForm, PlanPart,
        Priority, ResourceLink, Thought, TodoCounts, TodoList, TodoMeta, ToolCall, ToolCallContent,
        ToolCallMeta, ToolKind, ToolStatus,
    };

    use super::super::tests::env_of;
    use crate::secrets::mask::Masker;
    use crate::secrets::AgentEnv;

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
    fn a_plan_a_to_do_a_link_a_thought_and_a_notice_are_masked() {
        let masker = masker();
        for mut part in parts_holding(VALUE) {
            masker.mask_part(&mut part);
            let json = part.to_value().unwrap().to_string();
            assert!(
                !json.contains(VALUE),
                "a {} part kept the value",
                part.kind().as_str()
            );
        }
    }

    #[test]
    fn an_empty_masker_changes_nothing() {
        let empty = Masker::new(&AgentEnv::new(vec![]));
        let mut call = call_holding(VALUE);
        empty.mask_tool_call(&mut call);
        assert_eq!(call, call_holding(VALUE));
        for mut part in parts_holding(VALUE) {
            let before = part.clone();
            empty.mask_part(&mut part);
            assert!(part == before, "a {} part changed", part.kind().as_str());
        }
    }
}
