//! A part's size bounds: what the store keeps of a part a program reported.
//!
//! Every bound counts a text's bytes as the part is written in JSON
//! ([`written_len`]): a quote, a backslash or a control character counts as
//! JSON writes it, so a coloured terminal's output cannot pass a bound by
//! its escapes. Every cut falls on a character boundary, and a text that
//! fits is kept unchanged. A long text's cut is marked by a line
//! `[… 1.2 MB cut …]` that reports the bytes of text left out; a short
//! field is cut with an ellipsis instead.
//!
//! A to-do entry is found by its task id in the bounded form a stored list
//! keeps ([`bounded_task_id`]), so a kept limit: two task ids longer than 32
//! written bytes whose first 29 agree are one task (the cut keeps 29 and an
//! ellipsis).

use std::io;

use helmsmith_protocol::parts::{
    Approval, ApprovalSubject, Ask, ContentBlock, Diff, DiffsFolded, FilePatch, Location, Notice,
    Part, PlanPart, ResourceLink, StepPart, TaskPart, Thought, TodoList, ToolCall, ToolCallContent,
};
use serde::Serialize;
use serde_json::Value;

/// A text output keeps its first 8 KiB…
pub const TEXT_OUTPUT_HEAD: usize = 8 * 1024;
/// …and its last 24 KiB, the mark between.
pub const TEXT_OUTPUT_TAIL: usize = 24 * 1024;
/// Read's output keeps its first 16 KiB only.
pub const READ_OUTPUT_MAX: usize = 16 * 1024;
/// A string in a tool call's `rawInput` keeps its first 8 KiB.
pub const RAW_INPUT_STRING_MAX: usize = 8 * 1024;
/// The patch lines one file keeps.
pub const PATCH_LINES_PER_FILE: usize = 2_000;
/// The patch lines the files of one tool call share, in order.
pub const PATCH_LINES_PER_CALL: usize = 4_000;
/// A `Diff` text this long or longer is too large: the `Diff` is left out.
pub const DIFF_TEXT_LIMIT: usize = 16 * 1024;
/// A notice's sentence.
pub const NOTICE_MAX: usize = 1024;
/// A plan's Markdown.
pub const PLAN_MAX: usize = 64 * 1024;
/// The to-do entries kept.
pub const TODO_ENTRIES_MAX: usize = 100;
/// A to-do entry's `content`.
pub const TODO_ENTRY_MAX: usize = 1024;
/// A tool call's title, and the titles, summaries, questions and notes of
/// an approval, an ask, a flow step and a task.
pub const TITLE_MAX: usize = 1024;
/// The locations a tool call keeps.
pub const LOCATIONS_MAX: usize = 20;
/// An artifact's `uri`, `name` and `_meta.relativePath`: an artifact with
/// one past it is not kept.
pub const LINK_FIELD_MAX: usize = 1024;
/// A thought's text.
pub const THOUGHT_MAX: usize = 64 * 1024;
/// A whole part.
pub const PART_MAX: usize = 128 * 1024;
/// A tool call's `toolCallId` and `_meta.tool`, a plan's `planId`, a
/// to-do list's `_meta.sessionId`, and an approval's plan digest and a flow
/// step's name and kind.
pub const ID_MAX: usize = 256;
/// Every path.
pub const PATH_MAX: usize = 4_096;
/// A to-do entry's `_meta.activeForm`.
pub const ACTIVE_FORM_MAX: usize = 128;
/// A to-do entry's `_meta.taskId`.
pub const TASK_ID_MAX: usize = 32;
/// An artifact's `title` and `mimeType`.
pub const LINK_LABEL_MAX: usize = 256;
/// The text items a tool call keeps of those its program gave: the first
/// two. The sentence below, when a `Diff` is left out, is a third.
pub const TEXT_ITEMS_MAX: usize = 2;
/// The text item that stands for a tool call's `Diff`s left out.
pub const TOO_LARGE: &str = "The change is too large to show here.";

const ELLIPSIS: &str = "…";

/// What closing a running tool call adds to it: `,"endedWithTurn":true`
/// (its status, `failed`, is shorter than `pending` or `in_progress`).
const CLOSING_GROWTH: usize = r#","endedWithTurn":true"#.len();

/// The part as the store keeps it, every field within its bound; `None` for
/// an artifact whose `uri`, `name` or `_meta.relativePath` is past
/// [`LINK_FIELD_MAX`], which is not kept.
///
/// Give it a fresh part: a part it already cut is cut again (a cut text and
/// its mark are past the text's bound). A to-do list alone comes out of a
/// second bound unchanged.
///
/// A thought's text and a notice are also bounded by their own helpers
/// (`bounded_thought_text`, `bound_notice`) on paths that never call
/// this: a rule added here for every kind must be added there too.
pub fn bound(part: Part) -> Option<Part> {
    Some(match part {
        Part::Thought(thought) => Part::Thought(bound_thought(thought)),
        Part::ToolCall(call) => Part::ToolCall(bound_tool_call(call)),
        Part::Plan(plan) => Part::Plan(bound_plan(plan)),
        Part::Todo(list) => Part::Todo(bound_todo(list)),
        Part::Artifact(link) => Part::Artifact(bound_link(link)?),
        Part::Notice(notice) => Part::Notice(bound_notice(notice)),
        Part::Approval(approval) => Part::Approval(bound_approval(approval)),
        Part::Ask(ask) => Part::Ask(bound_ask(ask)),
        Part::Step(step) => Part::Step(bound_step(step)),
        Part::Task(task) => Part::Task(bound_task(task)),
    })
}

/// A size as the mark writes it: `999 bytes`, `1.0 KB`, `67.2 KB`,
/// `1.2 MB`. Decimal with one place, and the unit follows the rounded
/// value, so 999,950 bytes read `1.0 MB`.
pub fn human_size(bytes: usize) -> String {
    if bytes == 1 {
        return "1 byte".to_owned();
    }
    if bytes < 1_000 {
        return format!("{bytes} bytes");
    }
    let tenths = bytes.saturating_add(50) / 100;
    if tenths < 10_000 {
        return format!("{}.{} KB", tenths / 10, tenths % 10);
    }
    let tenths = bytes.saturating_add(50_000) / 100_000;
    format!("{}.{} MB", tenths / 10, tenths % 10)
}

/// The line that marks a cut of `cut_bytes` bytes of text:
/// `[… 1.2 MB cut …]`.
pub fn cut_mark(cut_bytes: usize) -> String {
    format!("[… {} cut …]", human_size(cut_bytes))
}

/// `text` as its first `head` and last `tail` written bytes, the mark on a
/// line between them.
pub fn cut_middle(text: &str, head: usize, tail: usize) -> String {
    if written_len(text) <= head.saturating_add(tail) {
        return text.to_owned();
    }
    let head_end = prefix_end(text, head);
    // The text is longer than its head and tail together, so they never
    // meet.
    let tail_start = suffix_start(text, tail).max(head_end);
    format!(
        "{}\n{}\n{}",
        &text[..head_end],
        cut_mark(tail_start - head_end),
        &text[tail_start..]
    )
}

/// `text` as its first `keep` written bytes, the mark on a line after them.
pub fn cut_head(text: &str, keep: usize) -> String {
    if written_len(text) <= keep {
        return text.to_owned();
    }
    let end = prefix_end(text, keep);
    format!("{}\n{}", &text[..end], cut_mark(text.len() - end))
}

/// `text` in at most `max` written bytes, ending with `…` when it is cut.
pub fn cut_ellipsis(text: &str, max: usize) -> String {
    if written_len(text) <= max {
        return text.to_owned();
    }
    let end = prefix_end(text, max.saturating_sub(ELLIPSIS.len()));
    format!("{}{ELLIPSIS}", &text[..end])
}

/// The bytes `text` takes inside a JSON string, as `serde_json` writes it:
/// each character its UTF-8 length, except `"`, `\`, a newline, a carriage
/// return, a tab, U+0008 and U+000C (two bytes each) and every other
/// character below U+0020 (six bytes, `\u00XX`).
pub fn written_len(text: &str) -> usize {
    text.chars().map(written_char_len).sum()
}

fn written_char_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\0'..='\u{1f}' => 6,
        _ => c.len_utf8(),
    }
}

/// Where the longest start of `text` of at most `max` written bytes ends.
pub(super) fn prefix_end(text: &str, max: usize) -> usize {
    let mut written = 0;
    for (at, c) in text.char_indices() {
        written += written_char_len(c);
        if written > max {
            return at;
        }
    }
    text.len()
}

/// Where the longest end of `text` of at most `max` written bytes begins.
fn suffix_start(text: &str, max: usize) -> usize {
    let mut written = 0;
    for (at, c) in text.char_indices().rev() {
        written += written_char_len(c);
        if written > max {
            return at + c.len_utf8();
        }
    }
    0
}

/// A to-do entry's task id as a stored list keeps it: at most
/// [`TASK_ID_MAX`] written bytes, cut with an ellipsis. A bounded id is
/// bounded again unchanged, so an id a program gives is matched against a
/// stored list in this form.
pub fn bounded_task_id(id: &str) -> String {
    cut_ellipsis(id, TASK_ID_MAX)
}

/// A to-do list's session id as a stored list keeps it: at most [`ID_MAX`]
/// written bytes, cut with an ellipsis; bounded again unchanged.
pub fn bounded_session_id(id: &str) -> String {
    cut_ellipsis(id, ID_MAX)
}

/// Cuts `text` with an ellipsis when it is past `max` written bytes.
fn ellipsize(text: &mut String, max: usize) {
    if written_len(text) > max {
        *text = cut_ellipsis(text, max);
    }
}

pub(super) fn text_item(text: &str) -> ToolCallContent {
    ToolCallContent::Content {
        content: ContentBlock::Text {
            text: text.to_owned(),
        },
    }
}

/// The bytes of `piece` a stored thought keeps, when `piece` follows text
/// that JSON writes in `written` bytes: the stored text keeps its first
/// [`THOUGHT_MAX`] written bytes, cut as [`cut_head`] cuts it, then its mark.
/// Fewer than `piece` has once the text passes that bound.
pub fn thought_kept(written: usize, piece: &str) -> usize {
    prefix_end(piece, THOUGHT_MAX.saturating_sub(written))
}

/// A thought's text as its stored row keeps it: its first [`THOUGHT_MAX`]
/// written bytes, then the cut's mark when it is cut.
pub(crate) fn bounded_thought_text(text: &str) -> String {
    cut_head(text, THOUGHT_MAX)
}

fn bound_thought(mut thought: Thought) -> Thought {
    if let Some(text) = &mut thought.text {
        *text = bounded_thought_text(text);
    }
    thought
}

fn bound_plan(mut plan: PlanPart) -> PlanPart {
    ellipsize(&mut plan.plan_id, ID_MAX);
    if let Some(path) = &mut plan.path {
        ellipsize(path, PATH_MAX);
    }
    plan.content = cut_head(&plan.content, PLAN_MAX);
    plan
}

fn bound_todo(mut list: TodoList) -> TodoList {
    list.entries.truncate(TODO_ENTRIES_MAX);
    for entry in &mut list.entries {
        ellipsize(&mut entry.content, TODO_ENTRY_MAX);
        if let Some(active_form) = &mut entry.meta.active_form {
            ellipsize(active_form, ACTIVE_FORM_MAX);
        }
        if let Some(task_id) = &mut entry.meta.task_id {
            *task_id = bounded_task_id(task_id);
        }
    }
    if let Some(session_id) = &mut list.meta.session_id {
        *session_id = bounded_session_id(session_id);
    }
    list.meta.counts = list.counts();
    list
}

fn bound_link(mut link: ResourceLink) -> Option<ResourceLink> {
    let fields = [&link.uri, &link.name, &link.meta.relative_path];
    if fields
        .iter()
        .any(|field| written_len(field) > LINK_FIELD_MAX)
    {
        return None;
    }
    if let Some(title) = &mut link.title {
        ellipsize(title, LINK_LABEL_MAX);
    }
    if let Some(mime_type) = &mut link.mime_type {
        ellipsize(mime_type, LINK_LABEL_MAX);
    }
    Some(link)
}

/// A notice as the store keeps it: its sentence in at most [`NOTICE_MAX`]
/// written bytes, cut with an ellipsis. A notice is always kept.
pub(crate) fn bound_notice(mut notice: Notice) -> Notice {
    ellipsize(&mut notice.title, NOTICE_MAX);
    notice
}

fn bound_approval(mut approval: Approval) -> Approval {
    match &mut approval.subject {
        ApprovalSubject::ActionRun { plan_digest, .. } => {
            if let Some(digest) = plan_digest {
                ellipsize(digest, ID_MAX);
            }
        }
        ApprovalSubject::FlowStep { step, .. } => ellipsize(step, ID_MAX),
    }
    ellipsize(&mut approval.title, TITLE_MAX);
    ellipsize(&mut approval.summary, TITLE_MAX);
    approval
}

fn bound_ask(mut ask: Ask) -> Ask {
    ellipsize(&mut ask.question, TITLE_MAX);
    ask
}

fn bound_step(mut step: StepPart) -> StepPart {
    ellipsize(&mut step.step, ID_MAX);
    ellipsize(&mut step.kind, ID_MAX);
    if let Some(note) = &mut step.note {
        ellipsize(note, TITLE_MAX);
    }
    step
}

fn bound_task(mut task: TaskPart) -> TaskPart {
    ellipsize(&mut task.title, TITLE_MAX);
    task
}

fn bound_tool_call(mut call: ToolCall) -> ToolCall {
    ellipsize(&mut call.tool_call_id, ID_MAX);
    ellipsize(&mut call.meta.tool, ID_MAX);
    ellipsize(&mut call.title, TITLE_MAX);
    cut_paths(&mut call);
    call.locations.truncate(LOCATIONS_MAX);
    keep_first_text_items(&mut call.content);
    if let Some(input) = &mut call.raw_input {
        bound_raw_input(&call.meta.tool, input);
    }
    bound_text_items(&mut call);
    leave_out_diffs(&mut call, too_large);
    share_patch_lines(&mut call.meta.diffs);
    fit_whole(&mut call);
    call
}

/// Cuts every path: the locations', each `Diff`'s and each patch's.
fn cut_paths(call: &mut ToolCall) {
    for location in &mut call.locations {
        ellipsize(&mut location.path, PATH_MAX);
    }
    for item in &mut call.content {
        if let ToolCallContent::Diff(diff) = item {
            ellipsize(&mut diff.path, PATH_MAX);
        }
    }
    for patch in &mut call.meta.diffs {
        ellipsize(&mut patch.path, PATH_MAX);
    }
}

/// Drops the text items past the first [`TEXT_ITEMS_MAX`]; every `Diff`
/// stays.
fn keep_first_text_items(content: &mut Vec<ToolCallContent>) {
    let mut texts = 0;
    content.retain(|item| match item {
        ToolCallContent::Content { .. } => {
            texts += 1;
            texts <= TEXT_ITEMS_MAX
        }
        ToolCallContent::Diff(_) => true,
    });
}

/// Leaves out the texts a `Diff` holds (Write's `content`, Edit's
/// `old_string` and `new_string`, MultiEdit's `edits`), then cuts every
/// string left to its first [`RAW_INPUT_STRING_MAX`] bytes.
fn bound_raw_input(tool: &str, input: &mut Value) {
    let held_by_a_diff: &[&str] = match tool {
        "Write" => &["content"],
        "Edit" => &["old_string", "new_string"],
        "MultiEdit" => &["edits"],
        _ => &[],
    };
    if let Value::Object(fields) = input {
        fields.retain(|key, _| !held_by_a_diff.contains(&key.as_str()));
    }
    cut_strings(input);
}

fn cut_strings(value: &mut Value) {
    match value {
        Value::String(text) => *text = cut_head(text, RAW_INPUT_STRING_MAX),
        Value::Array(items) => items.iter_mut().for_each(cut_strings),
        Value::Object(fields) => fields.values_mut().for_each(cut_strings),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Cuts each text output: Read's to its start, any other's to its start and
/// its end.
fn bound_text_items(call: &mut ToolCall) {
    let read = call.meta.tool == "Read";
    for item in &mut call.content {
        if let ToolCallContent::Content {
            content: ContentBlock::Text { text },
        } = item
        {
            *text = if read {
                cut_head(text, READ_OUTPUT_MAX)
            } else {
                cut_middle(text, TEXT_OUTPUT_HEAD, TEXT_OUTPUT_TAIL)
            };
        }
    }
}

/// A `Diff` whose text before or after is [`DIFF_TEXT_LIMIT`] bytes or more.
fn too_large(diff: &Diff) -> bool {
    let large = |text: &str| written_len(text) >= DIFF_TEXT_LIMIT;
    diff.old_text.as_deref().is_some_and(large) || large(&diff.new_text)
}

/// Leaves out each `Diff` that `leave_out` picks: its file's patch is marked
/// `textsOmitted`, its path is added to the locations when absent and there
/// is room, and the sentence [`TOO_LARGE`] takes the place of the first one
/// left out, once for the call. Returns whether any was left out.
fn leave_out_diffs(call: &mut ToolCall, leave_out: fn(&Diff) -> bool) -> bool {
    let mut first = None;
    let mut paths = Vec::new();
    let mut kept = Vec::with_capacity(call.content.len());
    for item in std::mem::take(&mut call.content) {
        match item {
            ToolCallContent::Diff(diff) if leave_out(&diff) => {
                first.get_or_insert(kept.len());
                paths.push(diff.path);
            }
            item => kept.push(item),
        }
    }
    let sentence = text_item(TOO_LARGE);
    if let Some(at) = first {
        if !kept.contains(&sentence) {
            kept.insert(at, sentence);
        }
    }
    call.content = kept;
    for path in paths {
        for patch in call.meta.diffs.iter_mut().filter(|p| p.path == path) {
            patch.texts_omitted = true;
        }
        let located = call.locations.iter().any(|l| l.path == path);
        if !located && call.locations.len() < LOCATIONS_MAX {
            call.locations.push(Location { path, line: None });
        }
    }
    first.is_some()
}

/// Cuts each file's patch to its share of the call's patch lines: at most
/// [`PATCH_LINES_PER_FILE`], the files sharing [`PATCH_LINES_PER_CALL`] in
/// order.
fn share_patch_lines(patches: &mut [FilePatch]) {
    let mut left = PATCH_LINES_PER_CALL;
    for patch in patches {
        let kept = cut_patch(patch, left.min(PATCH_LINES_PER_FILE));
        left = left.saturating_sub(kept);
    }
}

/// Cuts `patch` to at most `max` lines and returns the lines it keeps. The
/// hunk the bound falls in keeps its lines up to the bound, its header
/// counting the lines kept; a hunk that would keep no body line goes, and
/// so does every later hunk. A patch left with no hunk is emptied, its
/// headers too. `added` and `removed` stay whole.
fn cut_patch(patch: &mut FilePatch, max: usize) -> usize {
    let lines: Vec<&str> = patch.patch.split_inclusive('\n').collect();
    if lines.len() <= max {
        return lines.len();
    }
    let kept = &lines[..max];
    // The hunk the bound falls in goes on past it.
    let hunk_cut = !lines[max].starts_with("@@");
    let text = match kept.iter().rposition(|line| line.starts_with("@@")) {
        Some(at) if at + 1 == max => kept[..at].concat(),
        Some(at) if hunk_cut => {
            let body = &kept[at + 1..];
            format!(
                "{}{}{}",
                kept[..at].concat(),
                hunk_header(kept[at], body),
                body.concat()
            )
        }
        _ => kept.concat(),
    };
    // Every hunk kept has a body line, so a patch with no "@@" left holds
    // none.
    let text = if text.lines().any(|line| line.starts_with("@@")) {
        text
    } else {
        String::new()
    };
    let count = text.split_inclusive('\n').count();
    patch.patch = text;
    patch.cut = true;
    count
}

/// A hunk's header `@@ -a,b +c,d @@…` with `b` and `d` counting `body`, and
/// its text after the second `@@` kept. A header that does not read so is
/// kept as it is.
fn hunk_header(header: &str, body: &[&str]) -> String {
    let line = header.trim_end_matches(['\n', '\r']);
    let ending = &header[line.len()..];
    let Some((ranges, rest)) = line
        .strip_prefix("@@ -")
        .and_then(|ranges| ranges.split_once(" @@"))
    else {
        return header.to_owned();
    };
    let Some((old, new)) = ranges.split_once(" +") else {
        return header.to_owned();
    };
    let first = |range: &str| range.split_once(',').map_or(range, |(at, _)| at).to_owned();
    let (mut before, mut after) = (0_usize, 0_usize);
    for line in body {
        match line.as_bytes().first() {
            Some(b'-') => before += 1,
            Some(b'+') => after += 1,
            Some(b'\\') => {}
            // A context line: a space, or nothing at all from some tools.
            _ => {
                before += 1;
                after += 1;
            }
        }
    }
    format!(
        "@@ -{},{before} +{},{after} @@{rest}{ending}",
        first(old),
        first(new)
    )
}

/// While the whole call is past its bound ([`whole_max`]), in this order:
/// its `rawInput` goes, then its `rawOutput`, then every `Diff`, then the
/// patches past the first that fit, then the locations past the first.
fn fit_whole(call: &mut ToolCall) {
    let steps: [fn(&mut ToolCall) -> bool; 5] = [
        |call| call.raw_input.take().is_some(),
        |call| call.raw_output.take().is_some(),
        |call| leave_out_diffs(call, |_| true),
        fold_patches,
        |call| {
            let had_more = call.locations.len() > 1;
            call.locations.truncate(1);
            had_more
        },
    ];
    if fits_whole(call) {
        return;
    }
    for step in steps {
        if step(call) && fits_whole(call) {
            return;
        }
    }
}

/// The written bytes a whole call may take: [`PART_MAX`], less what
/// closing it adds while it runs, so its closed form fits too.
fn whole_max(call: &ToolCall) -> usize {
    if call.status.is_running() {
        PART_MAX - CLOSING_GROWTH
    } else {
        PART_MAX
    }
}

fn fits_whole(call: &ToolCall) -> bool {
    written_size(call) <= whole_max(call)
}

/// Keeps the patches, in order, while the whole call fits in its bound
/// ([`whole_max`]), and sums the rest into `_meta.diffsFolded`, added to any
/// sum already there. Returns whether any was folded.
fn fold_patches(call: &mut ToolCall) -> bool {
    let mut patches = std::mem::take(&mut call.meta.diffs);
    if patches.is_empty() {
        return false;
    }
    let max = whole_max(call);
    let had = call.meta.diffs_folded.take();
    // Measured with every patch summed: the sum is then at its largest, so
    // the size counted below is never less than what the call will take.
    call.meta.diffs_folded = Some(summed(had.clone(), &patches));
    let mut size = written_size(call).saturating_add(r#","diffs":[]"#.len());
    let mut keep = 0;
    for patch in &patches {
        let more = written_size(patch).saturating_add(usize::from(keep > 0));
        if size.saturating_add(more) > max {
            break;
        }
        size += more;
        keep += 1;
    }
    let folded = patches.split_off(keep);
    call.meta.diffs = patches;
    call.meta.diffs_folded = if folded.is_empty() {
        had
    } else {
        Some(summed(had, &folded))
    };
    !folded.is_empty()
}

/// `sum` (none is zero) with `patches` added to it.
pub(super) fn summed(sum: Option<DiffsFolded>, patches: &[FilePatch]) -> DiffsFolded {
    let none = DiffsFolded {
        files: 0,
        added: 0,
        removed: 0,
    };
    patches
        .iter()
        .fold(sum.unwrap_or(none), |sum, patch| DiffsFolded {
            files: sum.files.saturating_add(1),
            added: sum.added.saturating_add(patch.added),
            removed: sum.removed.saturating_add(patch.removed),
        })
}

/// The bytes `value` takes written as JSON; `usize::MAX`, which never fits,
/// when it cannot be written.
pub(super) fn written_size(value: &impl Serialize) -> usize {
    let mut count = ByteCount(0);
    match serde_json::to_writer(&mut count, value) {
        Ok(()) => count.0,
        Err(_) => usize::MAX,
    }
}

/// A writer that only counts what it is given.
struct ByteCount(usize);

impl io::Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::ids::{ActionRunId, FlowRunId};
    use helmsmith_protocol::parts::{
        ApprovalSubject, EntryMeta, EntryStatus, FoldMeta, PlanEntry, PlanForm, Priority,
        TodoCounts, TodoMeta, ToolKind, ToolStatus,
    };
    use serde_json::json;

    use super::super::fixtures::{approval, ask, call, file_patch, link, notice, step, task};
    use super::super::fold::FOLDED_MAX;
    use super::*;

    // Parts to bound, every path under `/work/`.

    /// A patch of `path` whose hunks have these numbers of body lines, each
    /// an added line.
    fn patch_text(path: &str, hunks: &[usize]) -> String {
        let mut text = format!("--- {path}\n+++ {path}\n");
        let mut start = 1;
        for &body in hunks {
            text.push_str(&format!("@@ -{start},0 +{start},{body} @@\n"));
            text.push_str(&"+x\n".repeat(body));
            start += body;
        }
        text
    }

    fn bash_with_output(output: &str) -> ToolCall {
        let mut call = call("Bash", ToolKind::Execute);
        call.content = vec![text_item(output)];
        call
    }

    fn read_with_output(output: &str) -> ToolCall {
        let mut call = call("Read", ToolKind::Read);
        call.content = vec![text_item(output)];
        call
    }

    fn bash_with_command(command: &str) -> ToolCall {
        let mut call = call("Bash", ToolKind::Execute);
        call.raw_input = Some(json!({ "command": command }));
        call
    }

    fn bash_titled(title: &str) -> ToolCall {
        let mut call = call("Bash", ToolKind::Execute);
        call.title = title.into();
        call
    }

    fn bash_with_id_and_tool(id: &str, tool: &str) -> ToolCall {
        let mut call = call(tool, ToolKind::Execute);
        call.tool_call_id = id.into();
        call
    }

    fn with_locations(count: u32) -> ToolCall {
        let mut call = call("Grep", ToolKind::Search);
        call.locations = (1..=count)
            .map(|line| Location {
                path: format!("/work/{line}.rs"),
                line: Some(line),
            })
            .collect();
        call
    }

    fn write_call(path: &str, body: &str) -> ToolCall {
        let mut call = call("Write", ToolKind::Edit);
        call.raw_input = Some(json!({ "file_path": path, "content": body }));
        call
    }

    fn edit_call(path: &str, old: &str, new: &str) -> ToolCall {
        let mut call = call("Edit", ToolKind::Edit);
        call.raw_input = Some(json!({
            "file_path": path, "old_string": old, "new_string": new, "replace_all": false
        }));
        call
    }

    /// An edit of `/work/a.rs` with its `Diff` and its patch, and no
    /// location.
    fn edit_with_diff(old_text: Option<String>, new_text: String) -> ToolCall {
        let mut call = call("Edit", ToolKind::Edit);
        call.content = vec![ToolCallContent::Diff(Diff {
            path: "/work/a.rs".into(),
            old_text,
            new_text,
        })];
        let patch = patch_text("/work/a.rs", &[1]);
        call.meta.diffs = vec![file_patch("/work/a.rs", patch, 1, 0)];
        call
    }

    fn edit_with_two_large_diffs() -> ToolCall {
        let mut call = call("MultiEdit", ToolKind::Edit);
        for path in ["/work/a.rs", "/work/b.rs"] {
            call.content.push(ToolCallContent::Diff(Diff {
                path: path.into(),
                old_text: Some("a".repeat(16 * 1024)),
                new_text: "b\n".into(),
            }));
            let patch = patch_text(path, &[1]);
            call.meta.diffs.push(file_patch(path, patch, 1, 0));
        }
        call
    }

    fn write_create_of_lines(lines: usize) -> ToolCall {
        let mut call = call("Write", ToolKind::Edit);
        let patch = format!(
            "--- /dev/null\n+++ /work/big.txt\n@@ -0,0 +1,{lines} @@\n{}",
            "+line\n".repeat(lines)
        );
        let added = u32::try_from(lines).unwrap();
        call.meta.diffs = vec![file_patch("/work/big.txt", patch, added, 0)];
        call
    }

    /// Lines 1 and 2 the headers, hunk A's "@@" on line 3 and its 1,996 body
    /// lines, hunk B's "@@" on line 2,000.
    fn two_hunks_with_b_at_line_2000() -> ToolCall {
        let mut call = call("Write", ToolKind::Edit);
        let patch = patch_text("/work/a.txt", &[1_996, 10]);
        call.meta.diffs = vec![file_patch("/work/a.txt", patch, 2_006, 0)];
        call
    }

    /// Three files of `lines` patch lines each: hunks of 100 lines (an "@@"
    /// and 99 body lines), the last one shorter, so a file's line 400 is a
    /// body line.
    fn three_file_call(lines: usize) -> ToolCall {
        let mut call = call("MultiEdit", ToolKind::Edit);
        let hunk_lines = lines - 2;
        let mut hunks = vec![99; hunk_lines / 100];
        if hunk_lines % 100 > 1 {
            hunks.push(hunk_lines % 100 - 1);
        }
        let added = u32::try_from(hunks.iter().sum::<usize>()).unwrap();
        for file in 1..=3 {
            let path = format!("/work/{file}.txt");
            let patch = patch_text(&path, &hunks);
            assert_eq!(patch.lines().count(), lines);
            call.meta.diffs.push(file_patch(&path, patch, added, 0));
        }
        call
    }

    /// Its raw input 220,000 written bytes of short strings, its raw output
    /// 200 KiB, two `Diff`s of 15 KiB texts and two patches of 1,500 long
    /// lines.
    fn huge_call() -> ToolCall {
        let mut call = call("Edit", ToolKind::Edit);
        call.raw_input = Some(Value::Array(vec![json!("abcdefgh"); 20_000]));
        call.raw_output = Some(json!("o".repeat(200 * 1024)));
        for path in ["/work/a.rs", "/work/b.rs"] {
            call.content.push(ToolCallContent::Diff(Diff {
                path: path.into(),
                old_text: Some("a".repeat(15 * 1024)),
                new_text: "b".repeat(15 * 1024),
            }));
            let patch = format!(
                "--- {path}\n+++ {path}\n@@ -1,0 +1,1497 @@\n{}",
                format!("+{}\n", "l".repeat(60)).repeat(1_497)
            );
            call.meta.diffs.push(file_patch(path, patch, 1_497, 0));
        }
        call
    }

    /// `files` patches of 5 lines, every path 5,000 bytes, 20 such
    /// locations, and two outputs of 40,000 bytes.
    fn many_files_call(files: usize) -> ToolCall {
        let path = format!("/work/{}", "p".repeat(4_994));
        let mut call = bash_with_output(&"o".repeat(40_000));
        call.content.push(text_item(&"q".repeat(40_000)));
        call.locations = (1..=20)
            .map(|line| Location {
                path: path.clone(),
                line: Some(line),
            })
            .collect();
        call.meta.diffs = (0..files)
            .map(|file| {
                let added = u32::try_from(file % 7 + 1).unwrap();
                let patch = "--- a\n+++ b\n@@ -1,1 +1,1 @@\n-a\n+b\n".to_owned();
                file_patch(&path, patch, added, 1)
            })
            .collect();
        call
    }

    /// A Bash call in `status` whose raw output makes it `size` bytes
    /// written.
    fn bash_written_as(status: ToolStatus, size: usize) -> ToolCall {
        let mut call = call("Bash", ToolKind::Execute);
        call.status = status;
        call.raw_output = Some(json!(""));
        let empty = serde_json::to_vec(&call).unwrap().len();
        call.raw_output = Some(json!("o".repeat(size - empty)));
        call
    }

    /// Three files: the first two take all but `share` of the call's 4,000
    /// patch lines, and the third has 10 (two headers, an "@@" and 7 body
    /// lines).
    fn third_file_given(share: usize) -> ToolCall {
        let mut call = call("MultiEdit", ToolKind::Edit);
        for (file, lines) in [(1, 2_000), (2, 2_000 - share), (3, 10)] {
            let path = format!("/work/{file}.txt");
            let patch = patch_text(&path, &[lines - 3]);
            let added = u32::try_from(lines - 3).unwrap();
            call.meta.diffs.push(file_patch(&path, patch, added, 0));
        }
        call
    }

    fn notice_saying(sentence: &str) -> Notice {
        Notice {
            title: sentence.into(),
            ..notice()
        }
    }

    fn todo_of_entries_with(
        entries: usize,
        content: &str,
        active_form: &str,
        task_id: &str,
    ) -> TodoList {
        let entry = PlanEntry {
            content: content.into(),
            priority: Priority::Medium,
            status: EntryStatus::InProgress,
            meta: EntryMeta {
                active_form: Some(active_form.into()),
                task_id: Some(task_id.into()),
            },
        };
        TodoList {
            entries: vec![entry; entries],
            meta: TodoMeta {
                session_id: Some("s".repeat(1_000)),
                counts: TodoCounts {
                    done: 0,
                    in_progress: 0,
                    all: 0,
                },
                more: false,
            },
        }
    }

    fn todo_of_entries(entries: usize, content: &str) -> TodoList {
        todo_of_entries_with(entries, content, "Writing the test", "1")
    }

    fn plan_with(content: &str) -> PlanPart {
        PlanPart {
            form: PlanForm::Markdown,
            plan_id: "toolu_09".into(),
            content: content.into(),
            path: None,
            meta: FoldMeta { more: false },
        }
    }

    fn thought_with(text: &str) -> Thought {
        Thought {
            text: Some(text.into()),
            duration_ms: 6_000,
            estimated_tokens: Some(240),
            meta: FoldMeta { more: false },
        }
    }

    fn link_named(name: &str) -> ResourceLink {
        ResourceLink {
            name: name.into(),
            ..link()
        }
    }

    fn link_with_relative_path(relative_path: &str) -> ResourceLink {
        let mut link = link();
        link.meta.relative_path = relative_path.into();
        link
    }

    fn link_titled(title: &str) -> ResourceLink {
        ResourceLink {
            title: Some(title.into()),
            ..link()
        }
    }

    /// The parts that hold `text` where a bound cuts it: a Bash output, a
    /// Read output, a raw input string, a title, a notice, a to-do entry, a
    /// plan and a thought.
    fn parts_holding(text: &str) -> Vec<Part> {
        vec![
            Part::ToolCall(bash_with_output(text)),
            Part::ToolCall(read_with_output(text)),
            Part::ToolCall(bash_with_command(text)),
            Part::ToolCall(bash_titled(text)),
            Part::Notice(notice_saying(text)),
            Part::Todo(todo_of_entries(1, text)),
            Part::Plan(plan_with(text)),
            Part::Thought(thought_with(text)),
        ]
    }

    // What a bound kept.

    fn tool_call_of(part: Part) -> ToolCall {
        let Part::ToolCall(call) = part else {
            panic!("not a tool call");
        };
        call
    }

    fn text_of(part: Part) -> String {
        tool_call_of(part)
            .content
            .into_iter()
            .find_map(|item| match item {
                ToolCallContent::Content {
                    content: ContentBlock::Text { text },
                } => Some(text),
                ToolCallContent::Diff(_) => None,
            })
            .unwrap()
    }

    fn raw_input_of(part: Part) -> Value {
        tool_call_of(part).raw_input.unwrap()
    }

    fn diff_of(call: &ToolCall) -> Diff {
        call.content
            .iter()
            .find_map(|item| match item {
                ToolCallContent::Diff(diff) => Some(diff.clone()),
                ToolCallContent::Content { .. } => None,
            })
            .unwrap()
    }

    fn notice_of(part: Part) -> Notice {
        let Part::Notice(notice) = part else {
            panic!("not a notice");
        };
        notice
    }

    fn todo_of(part: Part) -> TodoList {
        let Part::Todo(list) = part else {
            panic!("not a to-do list");
        };
        list
    }

    fn plan_of(part: Part) -> PlanPart {
        let Part::Plan(plan) = part else {
            panic!("not a plan");
        };
        plan
    }

    fn thought_of(part: Part) -> Thought {
        let Part::Thought(thought) = part else {
            panic!("not a thought");
        };
        thought
    }

    fn link_of(part: Part) -> ResourceLink {
        let Part::Artifact(link) = part else {
            panic!("not an artifact");
        };
        link
    }

    #[test]
    // worst case: 55 + 8,192 + 2 + 24 + 2 + 24,576 = 32,851 written bytes for the item (a newline is written as two)
    fn a_text_output_keeps_its_first_8_kib_and_last_24_kib() {
        let out = format!("{}{}", "h".repeat(50_000), "t".repeat(50_000));
        let kept = text_of(bound(Part::ToolCall(bash_with_output(&out))).unwrap());
        assert!(kept.starts_with(&out[..8 * 1024]));
        assert!(kept.ends_with(&out[100_000 - 24 * 1024..]));
        assert!(
            kept.contains("\n[… 67.2 KB cut …]\n"),
            "100,000 - 32,768 = 67,232 bytes left out"
        );
    }

    #[test]
    // worst case: 55 + 16,384 + 2 + 24 = 16,465
    fn read_s_output_keeps_its_first_16_kib_only() {
        let kept = text_of(bound(Part::ToolCall(read_with_output(&"r".repeat(20_000)))).unwrap());
        assert_eq!(kept, format!("{}\n[… 3.6 KB cut …]", "r".repeat(16 * 1024)));
    }

    #[test]
    // worst case per string: 8,192 + 2 + 24 = 8,218 (any number of strings: the 128 KiB rule drops rawInput first)
    fn raw_input_strings_keep_8_kib_and_the_texts_a_diff_holds_are_dropped() {
        let bash =
            raw_input_of(bound(Part::ToolCall(bash_with_command(&"c".repeat(10_000)))).unwrap());
        assert_eq!(
            bash["command"],
            json!(format!("{}\n[… 1.8 KB cut …]", "c".repeat(8 * 1024)))
        );
        let write = raw_input_of(bound(Part::ToolCall(write_call("/work/a.md", "body"))).unwrap());
        assert_eq!(write, json!({"file_path": "/work/a.md"}));
        let edit =
            raw_input_of(bound(Part::ToolCall(edit_call("/work/a.rs", "old", "new"))).unwrap());
        assert_eq!(
            edit,
            json!({"file_path": "/work/a.rs", "replace_all": false})
        );
    }

    #[test]
    fn a_diff_is_kept_whole_only_while_both_texts_are_under_16_kib() {
        let small = edit_with_diff(Some("a".repeat(16 * 1024 - 1)), "b".repeat(16 * 1024 - 1));
        let kept = tool_call_of(bound(Part::ToolCall(small.clone())).unwrap());
        assert_eq!(kept.content, small.content, "both texts whole");
        let large = edit_with_diff(Some("a".repeat(16 * 1024)), "b\n".into());
        let kept = tool_call_of(bound(Part::ToolCall(large)).unwrap());
        assert!(!kept
            .content
            .iter()
            .any(|c| matches!(c, ToolCallContent::Diff(_))));
        assert!(kept
            .content
            .contains(&text_item("The change is too large to show here.")));
        assert!(kept.meta.diffs[0].texts_omitted);
        assert!(!kept.meta.diffs[0].patch.is_empty() && kept.meta.diffs[0].added > 0);
        assert!(kept
            .locations
            .iter()
            .any(|l| l.path == kept.meta.diffs[0].path));
        let two = tool_call_of(bound(Part::ToolCall(edit_with_two_large_diffs())).unwrap());
        let sentences = two
            .content
            .iter()
            .filter(|c| **c == text_item("The change is too large to show here."))
            .count();
        assert_eq!(sentences, 1, "one sentence per call");
        assert!(two.meta.diffs.iter().all(|d| d.texts_omitted));
    }

    #[test]
    fn a_new_file_s_diff_keeps_old_text_null_and_its_new_text_whole() {
        let kept =
            tool_call_of(bound(Part::ToolCall(edit_with_diff(None, "x\n".repeat(100)))).unwrap());
        assert_eq!(
            diff_of(&kept),
            Diff {
                path: "/work/a.rs".into(),
                old_text: None,
                new_text: "x\n".repeat(100)
            }
        );
    }

    #[test]
    fn a_patch_past_2000_lines_is_cut_and_its_counts_stay_whole() {
        // one hunk of 3,000 added lines: "--- /dev/null", "+++ /work/big.txt", "@@ -0,0 +1,3000 @@", 3,000 "+" lines
        let kept = tool_call_of(bound(Part::ToolCall(write_create_of_lines(3_000))).unwrap());
        let patch = &kept.meta.diffs[0];
        assert!(patch.cut);
        assert_eq!((patch.added, patch.removed), (3_000, 0));
        assert_eq!(patch.patch.lines().count(), 2_000);
        assert_eq!(
            patch.patch.lines().nth(2),
            Some("@@ -0,0 +1,1997 @@"),
            "the header counts the lines kept"
        );
    }

    #[test]
    fn a_hunk_that_would_keep_no_body_line_is_dropped() {
        // two hunks: headers (2 lines), hunk A's "@@" and 1,996 body lines, then hunk B's "@@" at line 2,000
        let kept = tool_call_of(bound(Part::ToolCall(two_hunks_with_b_at_line_2000())).unwrap());
        let patch = &kept.meta.diffs[0];
        assert!(patch.cut);
        assert_eq!(patch.patch.lines().count(), 1_999);
        assert!(
            !patch.patch.lines().skip(3).any(|l| l.starts_with("@@")),
            "hunk B is gone, not kept empty"
        );
    }

    #[test]
    fn the_files_of_one_call_share_4000_patch_lines() {
        // three files of 1,800 patch lines each, each hunk 100 lines: the first two whole, the third cut at 400
        let kept = tool_call_of(bound(Part::ToolCall(three_file_call(1_800))).unwrap());
        let lines: Vec<usize> = kept
            .meta
            .diffs
            .iter()
            .map(|d| d.patch.lines().count())
            .collect();
        assert_eq!(lines, [1_800, 1_800, 400]);
        assert_eq!(
            kept.meta.diffs.iter().map(|d| d.cut).collect::<Vec<_>>(),
            [false, false, true]
        );
    }

    #[test]
    // worst cases: a title 1,024, a notice 1,098, a to-do 128,377, a plan 69,990, a thought 65,668
    fn titles_notices_to_dos_plans_and_thoughts_keep_their_bounds() {
        let title =
            tool_call_of(bound(Part::ToolCall(bash_titled(&"t".repeat(2_000)))).unwrap()).title;
        assert!(title.len() <= 1024 && title.ends_with('…'));
        let notice = notice_of(bound(Part::Notice(notice_saying(&"n".repeat(2_000)))).unwrap());
        assert!(notice.title.len() <= 1024 && notice.title.ends_with('…'));
        let todo = todo_of(bound(Part::Todo(todo_of_entries(150, &"e".repeat(2_000)))).unwrap());
        assert_eq!(todo.entries.len(), 100);
        assert!(todo.entries.iter().all(|e| e.content.len() <= 1024));
        assert_eq!(todo.meta.counts.all, 100);
        let plan = plan_of(bound(Part::Plan(plan_with(&"p".repeat(70_000)))).unwrap());
        assert_eq!(
            plan.content,
            format!("{}\n[… 4.5 KB cut …]", "p".repeat(64 * 1024))
        );
        let thought = thought_of(bound(Part::Thought(thought_with(&"w".repeat(70_000)))).unwrap());
        assert!(thought.text.unwrap().ends_with("\n[… 4.5 KB cut …]"));
        let call = tool_call_of(bound(Part::ToolCall(with_locations(30))).unwrap());
        assert_eq!(call.locations.len(), 20);
        let worst = todo_of(
            bound(Part::Todo(todo_of_entries_with(
                150,
                &"\u{1}".repeat(2_000),
                &"a".repeat(500),
                &"9".repeat(100),
            )))
            .unwrap(),
        );
        assert!(serde_json::to_vec(&worst).unwrap().len() <= 128_377);
        let ids = tool_call_of(
            bound(Part::ToolCall(bash_with_id_and_tool(
                &"i".repeat(1_000),
                &"t".repeat(1_000),
            )))
            .unwrap(),
        );
        assert!(ids.tool_call_id.len() <= 256 && ids.meta.tool.len() <= 256);
    }

    #[test]
    // worst case kept: 3,720, so an artifact always folds whole
    fn an_artifact_past_its_bound_is_not_kept() {
        assert_eq!(bound(Part::Artifact(link_named(&"a".repeat(1_025)))), None);
        assert!(bound(Part::Artifact(link_named(&"a".repeat(1_024)))).is_some());
        assert_eq!(
            bound(Part::Artifact(link_with_relative_path(&"r".repeat(1_025)))),
            None
        );
        let labelled = link_of(bound(Part::Artifact(link_titled(&"t".repeat(2_000)))).unwrap());
        assert!(labelled.title.unwrap().len() <= 256);
    }

    #[test]
    // worst case after the last step: 341 + 256 + 1,024 + 256 + 4,126 + 2 × 32,851 = 71,705,
    // and 92 more when a Diff left out puts its sentence beside two outputs
    fn a_part_past_128_kib_loses_raw_input_then_raw_output_then_its_diffs() {
        // raw_input 200 KiB of many short strings, raw_output 200 KiB, two Diffs of 15 KiB texts, two patches of 1,500 long lines
        let kept = tool_call_of(bound(Part::ToolCall(huge_call())).unwrap());
        assert_eq!(
            (kept.raw_input.as_ref(), kept.raw_output.as_ref()),
            (None, None)
        );
        assert!(serde_json::to_vec(&kept).unwrap().len() <= 128 * 1024);
        assert_eq!(kept.title, huge_call().title);
        assert!(!kept
            .content
            .iter()
            .any(|c| matches!(c, ToolCallContent::Diff(_))));
    }

    #[test]
    fn any_number_of_files_with_long_paths_ends_under_128_kib_and_keeps_every_count() {
        // 2,000 FilePatches of 5 lines each, every path 5,000 bytes, 20 such locations, two 40,000-byte outputs
        let whole = many_files_call(2_000);
        let kept = tool_call_of(bound(Part::ToolCall(whole.clone())).unwrap());
        assert!(serde_json::to_vec(&kept).unwrap().len() <= 71_713);
        let folded = kept.meta.diffs_folded.unwrap();
        assert_eq!(
            u32::try_from(kept.meta.diffs.len()).unwrap() + folded.files,
            2_000
        );
        let added: u32 = kept.meta.diffs.iter().map(|d| d.added).sum::<u32>() + folded.added;
        assert_eq!(added, whole.meta.diffs.iter().map(|d| d.added).sum::<u32>());
        assert_eq!(kept.locations.len(), 1);
        assert!(kept.locations[0].path.len() <= 4_096);
    }

    #[test]
    fn a_part_of_control_characters_stays_under_its_bound() {
        // 40,000 U+0001: each written as six bytes
        let item = written_len(&text_of(
            bound(Part::ToolCall(bash_with_output(&"\u{1}".repeat(40_000)))).unwrap(),
        ));
        // The mark's two newlines are written as two bytes each.
        assert!(item <= 8 * 1024 + 24 * 1024 + 28, "{item}");
        assert_eq!(written_len("a\"\\\n\u{1}é"), 1 + 2 + 2 + 2 + 6 + 2);
    }

    #[test]
    fn every_cut_falls_on_a_character_boundary() {
        // "é" (2 bytes), "€" (3) and "🦀" (4) repeated so each bound falls inside a character
        for unit in ["é", "€", "🦀", "a€🦀é"] {
            let text = unit.repeat(40_000);
            for part in parts_holding(&text) {
                // a Bash output, a Read output, a rawInput string, a title,
                // a notice, a to-do entry, a plan and a thought: no panic
                let kept = bound(part).unwrap();
                assert!(kept.to_value().is_ok(), "{unit}");
            }
            assert!(cut_ellipsis(&text, 1_024).len() <= 1_024);
            assert!(cut_head(&text, 8 * 1024).starts_with(unit));
            // One byte more puts the tail's bound inside a character too.
            assert!(cut_middle(&format!("{text}x"), 8 * 1024, 24 * 1024).ends_with('x'));
        }
    }

    #[test]
    fn sizes_read_in_bytes_kb_and_mb() {
        assert_eq!(human_size(1), "1 byte");
        assert_eq!(human_size(2), "2 bytes");
        assert_eq!(human_size(999), "999 bytes");
        assert_eq!(human_size(1_000), "1.0 KB");
        assert_eq!(human_size(67_232), "67.2 KB");
        assert_eq!(human_size(1_200_000), "1.2 MB");
        assert_eq!(human_size(999_949), "999.9 KB");
        assert_eq!(
            human_size(999_950),
            "1.0 MB",
            "the unit follows the rounded value"
        );
        assert_eq!(cut_mark(1_200_000), "[… 1.2 MB cut …]");
    }

    #[test]
    fn a_to_do_list_bounded_again_is_unchanged() {
        let once = bound(Part::Todo(todo_of_entries_with(
            150,
            &"\u{1}é".repeat(1_000),
            &"a".repeat(500),
            &"9".repeat(100),
        )))
        .unwrap();
        assert_eq!(bound(once.clone()), Some(once));
    }

    #[test]
    fn a_task_id_and_a_session_id_are_bounded_as_a_stored_list_keeps_them() {
        for (id, bounded) in [
            ("9".repeat(40), bounded_task_id as fn(&str) -> String),
            ("s".repeat(300), bounded_session_id),
        ] {
            let mut list = todo_of_entries(1, "one");
            list.entries[0].meta.task_id = Some(id.clone());
            list.meta.session_id = Some(id.clone());
            let Some(Part::Todo(stored)) = bound(Part::Todo(list)) else {
                panic!("a to-do list is always kept");
            };
            let kept = if id.len() == 40 {
                stored.entries[0].meta.task_id.clone()
            } else {
                stored.meta.session_id.clone()
            };
            assert_eq!(Some(bounded(&id)), kept, "the stored list's form");
            assert_ne!(bounded(&id), id, "cut");
            assert_eq!(bounded(&bounded(&id)), bounded(&id), "a fixed point");
        }
        assert_eq!(bounded_task_id("1"), "1");
        assert_eq!(bounded_session_id("s1"), "s1");
    }

    #[test]
    fn a_running_call_is_fitted_so_its_closed_form_still_fits() {
        // Closing a running call writes `failed` and adds `,"endedWithTurn":true` (21 bytes).
        for status in [ToolStatus::Pending, ToolStatus::InProgress] {
            for size in PART_MAX - 21..=PART_MAX {
                let kept = bound(Part::ToolCall(bash_written_as(status, size))).unwrap();
                let closed = tool_call_of(crate::parts::close(kept));
                assert_eq!(closed.status, ToolStatus::Failed);
                let written = serde_json::to_vec(&closed).unwrap().len();
                assert!(written <= PART_MAX, "{size}: {written}");
            }
            let edge = bound(Part::ToolCall(bash_written_as(status, PART_MAX - 21))).unwrap();
            assert!(
                tool_call_of(edge).raw_output.is_some(),
                "a running call at its bound is kept whole"
            );
        }
        let ended = bash_written_as(ToolStatus::Completed, PART_MAX);
        assert!(
            tool_call_of(bound(Part::ToolCall(ended)).unwrap())
                .raw_output
                .is_some(),
            "an ended call is fitted to the whole bound"
        );
    }

    #[test]
    fn a_patch_cut_to_no_body_line_is_emptied() {
        // A share of no line (past the call's budget), or of 1 to 3: the headers and the "@@" at most.
        for share in 0..=3 {
            let kept = tool_call_of(bound(Part::ToolCall(third_file_given(share))).unwrap());
            let third = &kept.meta.diffs[2];
            assert_eq!(third.patch, "", "a share of {share} lines");
            assert!(third.cut && (third.added, third.removed) == (7, 0));
        }
        let kept = tool_call_of(bound(Part::ToolCall(third_file_given(4))).unwrap());
        assert_eq!(
            kept.meta.diffs[2].patch,
            "--- /work/3.txt\n+++ /work/3.txt\n@@ -1,0 +1,1 @@\n+x\n"
        );
    }

    #[test]
    fn a_cut_hunk_s_header_counts_its_context_removed_and_added_lines() {
        // Cut at line 2,000, the hunk keeps 1,997 body lines: its first four and 1,993 more (498 rounds and a
        // context line), so 500 context lines, 997 removed and 499 added; a "\" line counts as neither.
        let mut body = vec![" c", "-r", "\\ No newline at end of file", "+a"];
        body.extend([" c", "-r", "-r", "+a"].into_iter().cycle().take(2_400));
        let patch = format!(
            "--- /work/a.txt\n+++ /work/a.txt\n@@ -1,1802 +1,1202 @@ fn main\n{}\n",
            body.join("\n")
        );
        let mut call = call("Edit", ToolKind::Edit);
        call.meta.diffs = vec![file_patch("/work/a.txt", patch, 601, 1_201)];
        let kept = tool_call_of(bound(Part::ToolCall(call)).unwrap());
        assert_eq!(
            kept.meta.diffs[0].patch.lines().nth(2),
            Some("@@ -1,1497 +1,999 @@ fn main")
        );
    }

    #[test]
    fn a_hunk_that_ends_at_the_bound_is_kept_as_written() {
        // the headers (2 lines), then hunk A's "@@" and 1,997 body lines end at line 2,000; hunk B follows
        let patch = patch_text("/work/a.txt", &[1_997, 10]);
        let mut call = call("Write", ToolKind::Edit);
        call.meta.diffs = vec![file_patch("/work/a.txt", patch.clone(), 2_007, 0)];
        let kept = tool_call_of(bound(Part::ToolCall(call)).unwrap());
        let first_lines: String = patch.split_inclusive('\n').take(2_000).collect();
        assert!(kept.meta.diffs[0].cut);
        assert_eq!(kept.meta.diffs[0].patch, first_lines, "hunk A whole");
    }

    #[test]
    fn a_call_that_fits_once_its_raw_input_goes_keeps_its_raw_output() {
        let mut call = call("Bash", ToolKind::Execute);
        call.raw_input = Some(Value::Array(vec![json!("abcdefgh"); 20_000]));
        call.raw_output = Some(json!("o".repeat(50_000)));
        let kept = tool_call_of(bound(Part::ToolCall(call.clone())).unwrap());
        assert_eq!(kept.raw_input, None);
        assert_eq!(kept.raw_output, call.raw_output);
    }

    #[test]
    fn patches_folded_again_are_added_to_the_sum_already_there() {
        let mut whole = many_files_call(2_000);
        whole.meta.diffs_folded = Some(DiffsFolded {
            files: 2,
            added: 7,
            removed: 1,
        });
        let kept = tool_call_of(bound(Part::ToolCall(whole.clone())).unwrap());
        let folded = kept.meta.diffs_folded.unwrap();
        let shown = u32::try_from(kept.meta.diffs.len()).unwrap();
        assert_eq!(shown + folded.files, 2_000 + 2);
        let added = kept.meta.diffs.iter().map(|d| d.added).sum::<u32>() + folded.added;
        let whole_added = whole.meta.diffs.iter().map(|d| d.added).sum::<u32>();
        assert_eq!(added, whole_added + 7);
        let removed = kept.meta.diffs.iter().map(|d| d.removed).sum::<u32>() + folded.removed;
        assert_eq!(removed, 2_000 + 1);
    }

    #[test]
    fn the_sentence_stands_where_the_first_diff_left_out_was() {
        let diff = |path: &str, old_text: String| {
            ToolCallContent::Diff(Diff {
                path: path.into(),
                old_text: Some(old_text),
                new_text: "b\n".into(),
            })
        };
        let mut call = call("MultiEdit", ToolKind::Edit);
        call.content = vec![
            text_item("before"),
            diff("/work/a.rs", "a\n".into()),
            diff("/work/b.rs", "a".repeat(16 * 1024)),
            text_item("after"),
            diff("/work/c.rs", "a".repeat(16 * 1024)),
        ];
        let kept = tool_call_of(bound(Part::ToolCall(call)).unwrap());
        assert_eq!(
            kept.content,
            [
                text_item("before"),
                diff("/work/a.rs", "a\n".into()),
                text_item(TOO_LARGE),
                text_item("after"),
            ]
        );
    }

    #[test]
    fn each_new_part_at_its_bounds_fits_a_folded_part() {
        let long = |bytes: usize| "x".repeat(bytes);
        let mut flow_approval = approval();
        flow_approval.subject = ApprovalSubject::FlowStep {
            run_id: FlowRunId(uuid::Uuid::from_u128(1)),
            step: long(1024),
        };
        let mut run_approval = approval();
        run_approval.subject = ApprovalSubject::ActionRun {
            id: ActionRunId(uuid::Uuid::from_u128(2)),
            plan_digest: Some(long(1024)),
        };
        let mut longest = Vec::new();
        for mut each in [flow_approval, run_approval] {
            each.title = long(2048);
            each.summary = long(2048);
            each.deadline = Some(chrono::Utc::now());
            longest.push(Part::Approval(each));
        }
        let mut question = ask();
        question.question = long(2048);
        longest.push(Part::Ask(question));
        let mut flow_step = step();
        flow_step.step = long(1024);
        flow_step.kind = long(1024);
        flow_step.note = Some(long(2048));
        longest.push(Part::Step(flow_step));
        let mut intent = task();
        intent.title = long(2048);
        longest.push(Part::Task(intent));
        for part in longest {
            let kind = part.kind().as_str();
            let bounded = bound(part).expect("kept");
            let size = written_size(&bounded.to_value().unwrap());
            assert!(size <= FOLDED_MAX, "{kind}: {size}");
            match bounded {
                Part::Approval(approval) => {
                    assert!(written_len(&approval.title) <= TITLE_MAX);
                    assert!(written_len(&approval.summary) <= TITLE_MAX);
                    match approval.subject {
                        ApprovalSubject::ActionRun { plan_digest, .. } => {
                            assert!(written_len(&plan_digest.unwrap()) <= ID_MAX);
                        }
                        ApprovalSubject::FlowStep { step, .. } => {
                            assert!(written_len(&step) <= ID_MAX);
                        }
                    }
                }
                Part::Ask(ask) => assert!(written_len(&ask.question) <= TITLE_MAX),
                Part::Step(step) => {
                    assert!(written_len(&step.step) <= ID_MAX);
                    assert!(written_len(&step.kind) <= ID_MAX);
                    assert!(written_len(&step.note.unwrap()) <= TITLE_MAX);
                }
                Part::Task(task) => assert!(written_len(&task.title) <= TITLE_MAX),
                other => panic!("not a new part: {other:?}"),
            }
        }
    }
}
