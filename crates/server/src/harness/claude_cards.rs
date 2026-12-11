//! The turn's mapper: the part events Claude Code's lines make. A card is
//! made of several lines (a thought's start, its text, the line that gives
//! its length, its stop; a tool call's start, its input, its result), so
//! the line reader keeps one [`Cards`] for the turn and gives it every line,
//! after the line's other events.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

use serde_json::{Map, Value};
use smithagents_core::parts::{
    ContentBlock, Diff, FilePatch, Location, SubAgent, ToolCall, ToolCallContent, ToolCallMeta,
    ToolKind, ToolStatus,
};

use super::{HarnessEvent, PartEvent};

/// The tools whose calls make no card: one finds a tool, the others keep
/// the to-do list or propose the plan, which are parts of their own.
const NO_CARD: [&str; 7] = [
    "ToolSearch",
    "TaskGet",
    "TaskList",
    "TaskCreate",
    "TaskUpdate",
    "TodoWrite",
    "ExitPlanMode",
];

/// What the daemon knows of a turn before its first line. `Debug` prints
/// whether a folder is known, never it.
#[derive(Clone, Default)]
pub struct TurnFacts {
    /// The program's configuration folder, when the daemon knows it.
    pub config_dir: Option<PathBuf>,
}

impl fmt::Debug for TurnFacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnFacts")
            .field("config_dir_known", &self.config_dir.is_some())
            .finish()
    }
}

/// A turn's cards: the part events Claude Code's lines make, in order.
/// `Debug` prints counts only.
pub struct Cards {
    facts: TurnFacts,
    /// The thought a line began and no line has ended yet.
    thought: Option<RunningThought>,
    /// The tool calls begun whose result has not come, by tool use id.
    calls: HashMap<String, ToolCall>,
}

/// What a running thought's lines have said of it so far.
struct RunningThought {
    /// Its block's index in its message: the stop of this index ends it.
    index: Option<u64>,
    /// Its length, as the `assistant` line that holds it gives it.
    duration_ms: Option<u64>,
    /// Whether any of its text was given.
    texted: bool,
}

impl fmt::Debug for Cards {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cards")
            .field("facts", &self.facts)
            .field("thought_running", &self.thought.is_some())
            .field("calls_running", &self.calls.len())
            .finish_non_exhaustive()
    }
}

impl Cards {
    /// A turn's mapper, before the turn's first line.
    pub fn new(facts: TurnFacts) -> Cards {
        Cards {
            facts,
            thought: None,
            calls: HashMap::new(),
        }
    }

    /// The part events of `line`, given after the line's other events.
    pub fn line(&mut self, line: &Value) -> Vec<HarnessEvent> {
        // A sub-agent's lines are marked with the id of the tool call that
        // started it: they are not this agent's reply, and make no card.
        if line.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
            return Vec::new();
        }
        let events = match str_at(line, "type") {
            Some("stream_event") => match line.get("event") {
                Some(event) => self.stream_event(event),
                None => Vec::new(),
            },
            Some("system") if str_at(line, "subtype") == Some("thinking_tokens") => {
                thinking_tokens(line)
            }
            Some("assistant") => self.assistant(line),
            Some("user") => self.user(line),
            _ => Vec::new(),
        };
        events.into_iter().map(HarnessEvent::Part).collect()
    }

    /// A thinking block's start, text and stop; a tool call's start.
    fn stream_event(&mut self, event: &Value) -> Vec<PartEvent> {
        let index = event.get("index").and_then(Value::as_u64);
        match str_at(event, "type") {
            Some("content_block_start") => match event.get("content_block") {
                Some(block) => self.block_started(block, index),
                None => Vec::new(),
            },
            Some("content_block_delta") => match event.get("delta") {
                Some(delta) => self.thinking_delta(delta),
                None => Vec::new(),
            },
            // The thought is let go at its stop: each message counts its
            // blocks from 0 again, so a later block of the same index (a
            // tool call's) ends nothing.
            Some("content_block_stop")
                if self
                    .thought
                    .as_ref()
                    .is_some_and(|thought| thought.index == index) =>
            {
                let duration_ms = self.thought.take().and_then(|thought| thought.duration_ms);
                vec![PartEvent::ThoughtEnded { duration_ms }]
            }
            _ => Vec::new(),
        }
    }

    /// A block's start: a thought's begins; a tool call's is made
    /// `pending`, its tool's name for its title, and kept by its id.
    fn block_started(&mut self, block: &Value, index: Option<u64>) -> Vec<PartEvent> {
        match str_at(block, "type") {
            Some("thinking") => {
                self.thought = Some(RunningThought {
                    index,
                    duration_ms: None,
                    texted: false,
                });
                vec![PartEvent::ThoughtStarted]
            }
            Some("tool_use") => {
                let (Some(id), Some(tool)) = (str_at(block, "id"), str_at(block, "name")) else {
                    return Vec::new();
                };
                if !makes_card(tool) {
                    return Vec::new();
                }
                let call = begun(id, tool);
                self.calls.insert(id.to_owned(), call.clone());
                vec![tool_call(call)]
            }
            _ => Vec::new(),
        }
    }

    /// A `thinking_delta`'s text, when it has any; a `signature_delta` and
    /// every other delta give nothing.
    fn thinking_delta(&mut self, delta: &Value) -> Vec<PartEvent> {
        if str_at(delta, "type") != Some("thinking_delta") {
            return Vec::new();
        }
        match str_at(delta, "thinking") {
            Some(text) if !text.is_empty() => {
                if let Some(thought) = &mut self.thought {
                    thought.texted = true;
                }
                vec![PartEvent::ThoughtText {
                    text: text.to_owned(),
                }]
            }
            _ => Vec::new(),
        }
    }

    /// An `assistant` line: the running thought's block, then the input of
    /// each of its tool calls, in the line's order.
    fn assistant(&mut self, line: &Value) -> Vec<PartEvent> {
        let blocks = line
            .pointer("/message/content")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let mut events = self.thinking_block(line, blocks);
        events.extend(
            blocks
                .iter()
                .filter(|block| str_at(block, "type") == Some("tool_use"))
                .filter_map(|block| self.call_input(block)),
        );
        events
    }

    /// The running thought's block of an `assistant` line: its length is
    /// kept for the thought's stop, and its text is given when none of it
    /// streamed (a version that writes it only here).
    fn thinking_block(&mut self, line: &Value, blocks: &[Value]) -> Vec<PartEvent> {
        let Some(thought) = &mut self.thought else {
            return Vec::new();
        };
        let Some(block) = blocks
            .iter()
            .find(|block| str_at(block, "type") == Some("thinking"))
        else {
            return Vec::new();
        };
        if let Some(duration_ms) = line.get("thinking_duration_ms").and_then(Value::as_u64) {
            thought.duration_ms = Some(duration_ms);
        }
        match str_at(block, "thinking") {
            Some(text) if !thought.texted && !text.is_empty() => {
                thought.texted = true;
                vec![PartEvent::ThoughtText {
                    text: text.to_owned(),
                }]
            }
            _ => Vec::new(),
        }
    }

    /// A `tool_use` block's input: its call (begun now when no start came)
    /// gets its title, the file the input names, the input, and runs.
    fn call_input(&mut self, block: &Value) -> Option<PartEvent> {
        let (id, tool) = (str_at(block, "id")?, str_at(block, "name")?);
        if !makes_card(tool) {
            return None;
        }
        let input = block.get("input");
        let call = self
            .calls
            .entry(id.to_owned())
            .or_insert_with(|| begun(id, tool));
        call.title = title_of(tool, input.unwrap_or(&Value::Null));
        call.locations = input.and_then(location_of).into_iter().collect();
        call.raw_input = input.cloned();
        call.status = ToolStatus::InProgress;
        Some(tool_call(call.clone()))
    }

    /// A `user` line's tool results, each matched to its call by id. The
    /// line's `tool_use_result` is a result's only when the line holds that
    /// one result.
    fn user(&mut self, line: &Value) -> Vec<PartEvent> {
        let results: Vec<&Value> = line
            .pointer("/message/content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|block| str_at(block, "type") == Some("tool_result"))
                    .collect()
            })
            .unwrap_or_default();
        let tool_use_result = match results.len() {
            1 => line.get("tool_use_result"),
            _ => None,
        };
        results
            .into_iter()
            .filter_map(|result| self.call_ended(result, tool_use_result))
            .collect()
    }

    /// A `tool_result` block: its call ends, `failed` when the block says
    /// it is an error, else `completed`, with its output. A result whose id
    /// no call is kept under gives nothing.
    fn call_ended(&mut self, result: &Value, tool_use_result: Option<&Value>) -> Option<PartEvent> {
        let mut call = self.calls.remove(str_at(result, "tool_use_id")?)?;
        call.status = match result.get("is_error").and_then(Value::as_bool) {
            Some(true) => ToolStatus::Failed,
            _ => ToolStatus::Completed,
        };
        // A sub-agent's card shows its report: the result's own text is the
        // frame the program hands that report back to the model in.
        let sub_agent = is_sub_agent(&call.meta.tool);
        let output = if sub_agent {
            report_of(tool_use_result).or_else(|| output_of(result, tool_use_result))
        } else {
            output_of(result, tool_use_result)
        };
        call.content = output.map(text_item).into_iter().collect();
        // Only a call that did not fail has diffs: a failed edit shows its
        // error alone.
        if let Some(result) = tool_use_result.filter(|_| call.status == ToolStatus::Completed) {
            add_diffs(&mut call, result);
        }
        call.raw_output = raw_output_of(&call.meta.tool, tool_use_result);
        if sub_agent {
            call.meta.sub_agent = sub_agent_of(tool_use_result);
        }
        Some(tool_call(call))
    }
}

/// A `system` `thinking_tokens` line's estimate of the running thought.
fn thinking_tokens(line: &Value) -> Vec<PartEvent> {
    line.get("estimated_tokens")
        .and_then(Value::as_u64)
        .map(|estimated| PartEvent::ThinkingTokens { estimated })
        .into_iter()
        .collect()
}

/// The string at `key` of `v`.
fn str_at<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

/// Whether a call of `tool` makes a card.
fn makes_card(tool: &str) -> bool {
    !NO_CARD.contains(&tool)
}

/// Whether `tool` starts a sub-agent.
fn is_sub_agent(tool: &str) -> bool {
    matches!(tool, "Agent" | "Task")
}

/// A call of `tool` begun under `id`: `pending`, its tool's name for its
/// title, nothing else known yet.
fn begun(id: &str, tool: &str) -> ToolCall {
    ToolCall {
        tool_call_id: id.to_owned(),
        title: tool.to_owned(),
        kind: kind_of(tool),
        status: ToolStatus::Pending,
        raw_input: None,
        raw_output: None,
        content: Vec::new(),
        locations: Vec::new(),
        meta: ToolCallMeta {
            tool: tool.to_owned(),
            more: false,
            ended_with_turn: false,
            diffs: Vec::new(),
            more_files: None,
            diffs_folded: None,
            sub_agent: None,
        },
    }
}

/// The part event of `call`, whole.
fn tool_call(call: ToolCall) -> PartEvent {
    PartEvent::ToolCall(Box::new(call))
}

/// A text item of a call's `content`.
fn text_item(text: String) -> ToolCallContent {
    ToolCallContent::Content {
        content: ContentBlock::Text { text },
    }
}

/// The file a call's input names (its `file_path`, else its `path`), when
/// it names one as a string.
fn location_of(input: &Value) -> Option<Location> {
    let path = str_at(input, "file_path").or_else(|| str_at(input, "path"))?;
    Some(Location {
        path: path.to_owned(),
        line: None,
    })
}

/// The text of each `text` block of `blocks`, joined by a newline.
fn texts_of(blocks: &[Value]) -> String {
    blocks
        .iter()
        .filter(|block| str_at(block, "type") == Some("text"))
        .filter_map(|block| str_at(block, "text"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A sub-agent's report: the text blocks of its result's `content`, when
/// they hold any text.
fn report_of(tool_use_result: Option<&Value>) -> Option<String> {
    let blocks = tool_use_result?.get("content")?.as_array()?;
    Some(texts_of(blocks)).filter(|report| !report.is_empty())
}

/// What a sub-agent did, when its result gives both counts as whole
/// numbers.
fn sub_agent_of(tool_use_result: Option<&Value>) -> Option<SubAgent> {
    let result = tool_use_result?;
    Some(SubAgent {
        tool_uses: result.get("totalToolUseCount")?.as_u64()?,
        duration_ms: result.get("totalDurationMs")?.as_u64()?,
    })
}

/// What a call of `tool` does, in ACP's words; `other` for a tool not
/// named here (an MCP server's too).
fn kind_of(tool: &str) -> ToolKind {
    match tool {
        "Read" => ToolKind::Read,
        "Edit" | "Write" | "NotebookEdit" | "MultiEdit" => ToolKind::Edit,
        "Bash" | "BashOutput" | "KillShell" => ToolKind::Execute,
        "Grep" | "Glob" => ToolKind::Search,
        "WebFetch" | "WebSearch" => ToolKind::Fetch,
        "Agent" | "Task" => ToolKind::Think,
        _ => ToolKind::Other,
    }
}

/// A call's title: a sub-agent's description; for any other tool the
/// first string its input gives of a command, a file, a path, a pattern, a
/// URL and a description, whole (a part's bound and its plain line cut it);
/// the tool's name when the input gives none, or an empty one.
fn title_of(tool: &str, input: &Value) -> String {
    const NAMED: [&str; 6] = [
        "command",
        "file_path",
        "path",
        "pattern",
        "url",
        "description",
    ];
    let keys: &[&str] = if is_sub_agent(tool) {
        &["description"]
    } else {
        &NAMED
    };
    keys.iter()
        .find_map(|key| str_at(input, key))
        .filter(|title| !title.is_empty())
        .unwrap_or(tool)
        .to_owned()
}

/// A result's output: its `content` as a string, or the text of its text
/// blocks joined by a newline; when that is empty, the line's
/// `tool_use_result` when it is a string (a failed command's); `None` when
/// both are empty. A `tool_use_result` is read as what it is: a string,
/// `null`, an object, or absent (a sub-agent's results carry none).
fn output_of(result: &Value, tool_use_result: Option<&Value>) -> Option<String> {
    let text = match result.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => texts_of(blocks),
        _ => String::new(),
    };
    if !text.is_empty() {
        return Some(text);
    }
    tool_use_result
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// A call's `rawOutput`: the line's `tool_use_result` when it is an
/// object, without what the card shows otherwise or what is large: a file's
/// text before and after, an edit's strings and patch; a read file's text;
/// a command's output and the diff of the files it edited; a sub-agent's
/// report and prompt. `None` for anything that is not an object.
fn raw_output_of(tool: &str, tool_use_result: Option<&Value>) -> Option<Value> {
    let object = tool_use_result?.as_object()?;
    let left_out: &[&str] = match tool {
        "Edit" | "Write" | "MultiEdit" => &[
            "originalFile",
            "content",
            "structuredPatch",
            "oldString",
            "newString",
            "edits",
        ],
        "Bash" => &["stdout", "stderr", "bashEditDiff"],
        "Agent" | "Task" => &["content", "prompt"],
        _ => &[],
    };
    let mut kept = without(object, left_out);
    if tool == "Read" {
        if let Some(Value::Object(file)) = kept.get_mut("file") {
            *file = without(file, &["content"]);
        }
    }
    Some(Value::Object(kept))
}

/// `object` without the members `keys` name, the others in their order.
fn without(object: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    object
        .iter()
        .filter(|(key, _)| !keys.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// The diffs of a call that ended well, read from its result object: a
/// file tool's patch and the file's whole text before and after; a
/// command's patch of each file it edited.
fn add_diffs(call: &mut ToolCall, result: &Value) {
    match call.meta.tool.as_str() {
        "Edit" | "MultiEdit" | "Write" => add_file_diff(call, result),
        "Bash" => add_shell_diffs(call, result),
        _ => {}
    }
}

/// A file tool's patch, in `_meta.diffs`, and its `Diff` after the output
/// when the file's text after can be told: a new file's is its content; an
/// edit's is its file's text before with its replacements made, and there
/// is no `Diff` when one finds nothing.
fn add_file_diff(call: &mut ToolCall, result: &Value) {
    let Some(path) = str_at(result, "filePath") else {
        return;
    };
    let before = str_at(result, "originalFile");
    let hunks = || {
        result
            .get("structuredPatch")
            .and_then(Value::as_array)
            .map(|hunks| patch_of_hunks(path, hunks, false))
    };
    let (patch, texts) = match (call.meta.tool.as_str(), str_at(result, "type")) {
        ("Write", Some("create")) => {
            let Some(content) = str_at(result, "content") else {
                return;
            };
            (
                Some(patch_of_new_file(path, content)),
                Some((None, content.to_owned())),
            )
        }
        ("Write", Some("update")) => (
            hunks(),
            before
                .zip(str_at(result, "content"))
                .map(|(before, after)| (Some(before), after.to_owned())),
        ),
        ("Edit", _) => (
            hunks(),
            before.and_then(|before| Some((Some(before), edit_after(before, result)?))),
        ),
        ("MultiEdit", _) => (
            hunks(),
            before.and_then(|before| {
                Some((Some(before), edits_after(before, call.raw_input.as_ref())?))
            }),
        ),
        _ => return,
    };
    call.meta.diffs.extend(patch);
    call.content.extend(texts.map(|(old_text, new_text)| {
        ToolCallContent::Diff(Diff {
            path: path.to_owned(),
            old_text: old_text.map(str::to_owned),
            new_text,
        })
    }));
}

/// An Edit's file after it: its text before with its string replaced, the
/// first match or every one.
fn edit_after(before: &str, result: &Value) -> Option<String> {
    let all = result.get("replaceAll").and_then(Value::as_bool);
    edited(
        before,
        str_at(result, "oldString")?,
        str_at(result, "newString")?,
        all.unwrap_or(false),
    )
}

/// A MultiEdit's file after it: its text before with each of its input's
/// edits made in turn, `None` when one finds nothing.
fn edits_after(before: &str, input: Option<&Value>) -> Option<String> {
    let edits = input?.get("edits")?.as_array()?;
    edits.iter().try_fold(before.to_owned(), |text, edit| {
        let all = edit.get("replace_all").and_then(Value::as_bool);
        edited(
            &text,
            str_at(edit, "old_string")?,
            str_at(edit, "new_string")?,
            all.unwrap_or(false),
        )
    })
}

/// A command's patch of each file it edited, in order, and how many more
/// files it edited than it gives; never the files' texts.
fn add_shell_diffs(call: &mut ToolCall, result: &Value) {
    let Some(edits) = result.get("bashEditDiff") else {
        return;
    };
    let files = edits.get("files").and_then(Value::as_array);
    call.meta
        .diffs
        .extend(files.into_iter().flatten().filter_map(|file| {
            let hunks = file.get("hunks")?.as_array()?;
            let created = file.get("created").and_then(Value::as_bool);
            Some(patch_of_hunks(
                str_at(file, "filePath")?,
                hunks,
                created.unwrap_or(false),
            ))
        }));
    call.meta.more_files = edits
        .get("moreFiles")
        .and_then(Value::as_u64)
        .filter(|&more| more > 0)
        .map(|more| u32::try_from(more).unwrap_or(u32::MAX));
}

/// The unified diff of one file from the program's hunks: `--- <path>`
/// (`--- /dev/null` for a file `created`), `+++ <path>`, then each hunk's
/// `@@` line and its lines; the lines added and removed counted from
/// them.
fn patch_of_hunks(path: &str, hunks: &[Value], created: bool) -> FilePatch {
    let before = if created { "/dev/null" } else { path };
    let mut patch = format!("--- {before}\n+++ {path}\n");
    let (mut added, mut removed) = (0_u32, 0_u32);
    for hunk in hunks {
        let at = |key: &str| hunk.get(key).and_then(Value::as_u64).unwrap_or(0);
        patch.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            at("oldStart"),
            at("oldLines"),
            at("newStart"),
            at("newLines")
        ));
        let lines = hunk.get("lines").and_then(Value::as_array);
        for line in lines.into_iter().flatten().filter_map(Value::as_str) {
            match line.as_bytes().first() {
                Some(b'+') => added = added.saturating_add(1),
                Some(b'-') => removed = removed.saturating_add(1),
                _ => {}
            }
            patch.push_str(line);
            patch.push('\n');
        }
    }
    file_patch(path, patch, added, removed)
}

/// A new file's unified diff: one hunk adding each of `content`'s lines
/// (a last line end begins no line).
fn patch_of_new_file(path: &str, content: &str) -> FilePatch {
    let lines: Vec<&str> = content.split_terminator('\n').collect();
    let mut patch = format!("--- /dev/null\n+++ {path}\n@@ -0,0 +1,{} @@\n", lines.len());
    for line in &lines {
        patch.push('+');
        patch.push_str(line);
        patch.push('\n');
    }
    let added = u32::try_from(lines.len()).unwrap_or(u32::MAX);
    file_patch(path, patch, added, 0)
}

/// A file's patch as the program gave it: whole, its hunks at the file's
/// own line numbers.
fn file_patch(path: &str, patch: String, added: u32, removed: u32) -> FilePatch {
    FilePatch {
        path: path.to_owned(),
        patch,
        added,
        removed,
        cut: false,
        positions: true,
        texts_omitted: false,
    }
}

/// `original` with `old` replaced by `new`: its first match, or every
/// match when `all`; `None` when it holds no match.
fn edited(original: &str, old: &str, new: &str, all: bool) -> Option<String> {
    if !original.contains(old) {
        return None;
    }
    Some(if all {
        original.replace(old, new)
    } else {
        original.replacen(old, new, 1)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use smithagents_core::parts::ToolKind::{Edit, Execute, Read};
    use smithagents_core::parts::ToolStatus::{Completed, Failed, InProgress, Pending};
    use smithagents_core::parts::{
        ContentBlock, Diff, Location, SubAgent, ToolCall, ToolCallContent, ToolStatus,
    };

    use super::*;
    use crate::harness::claude::ClaudeLines;
    use crate::harness::run::RunParser;

    /// The text of the fixture `name`.
    fn fixture(name: &str) -> String {
        let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn lines_of(name: &str) -> Vec<Value> {
        fixture(name)
            .lines()
            .enumerate()
            .map(|(n, line)| {
                serde_json::from_str(line).unwrap_or_else(|e| panic!("{name}:{n}: {e}"))
            })
            .collect()
    }

    /// The part events of `lines`, through one [`Cards`].
    fn cards_of_lines(lines: &[Value]) -> Vec<HarnessEvent> {
        let mut cards = Cards::new(TurnFacts::default());
        lines.iter().flat_map(|line| cards.line(line)).collect()
    }

    /// The part events of every line of the fixture `name`, through one
    /// [`Cards`].
    fn cards_of(name: &str) -> Vec<HarnessEvent> {
        cards_of_lines(&lines_of(name))
    }

    /// Every event of the fixture `name` through [`ClaudeLines`], so a part
    /// event is seen among the line's other events.
    fn parts_of(name: &str) -> Vec<HarnessEvent> {
        let mut lines = ClaudeLines::new(TurnFacts::default());
        fixture(name)
            .lines()
            .enumerate()
            .flat_map(|(n, line)| {
                lines
                    .line(line)
                    .unwrap_or_else(|e| panic!("{name}:{n}: {e}"))
            })
            .collect()
    }

    fn part(event: PartEvent) -> HarnessEvent {
        HarnessEvent::Part(event)
    }

    /// The text of every `ThoughtText`, joined.
    fn thought_texts(events: &[HarnessEvent]) -> String {
        events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::ThoughtText { text }) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The duration of every `ThoughtEnded`, in order.
    fn ended(events: &[HarnessEvent]) -> Vec<Option<u64>> {
        events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::ThoughtEnded { duration_ms }) => Some(*duration_ms),
                _ => None,
            })
            .collect()
    }

    /// The thinking fixture's lines from its thought's start to its stop:
    /// the counts, the deltas, the signature, the `assistant` line.
    fn thinking_lines() -> Vec<Value> {
        let lines = lines_of("claude_cards_thinking.jsonl");
        let at = |kind: &str| {
            lines
                .iter()
                .position(|line| line["event"]["type"] == kind)
                .unwrap_or_else(|| panic!("no {kind}"))
        };
        lines[at("content_block_start")..=at("content_block_stop")].to_vec()
    }

    /// Every tool call of `events`, in order.
    fn tool_calls(events: &[HarnessEvent]) -> impl Iterator<Item = &ToolCall> {
        events.iter().filter_map(|e| match e {
            HarnessEvent::Part(PartEvent::ToolCall(call)) => Some(call.as_ref()),
            _ => None,
        })
    }

    /// The last of each tool call `events` give, in the order their ids
    /// first came.
    fn last_call_by_id(events: &[HarnessEvent]) -> Vec<ToolCall> {
        let mut calls: Vec<ToolCall> = Vec::new();
        for call in tool_calls(events) {
            match calls
                .iter_mut()
                .find(|kept| kept.tool_call_id == call.tool_call_id)
            {
                Some(kept) => *kept = call.clone(),
                None => calls.push(call.clone()),
            }
        }
        calls
    }

    fn ids(calls: &[ToolCall]) -> Vec<String> {
        calls.iter().map(|call| call.tool_call_id.clone()).collect()
    }

    /// The status each event of the call `id` gives it, in order.
    fn statuses_of(events: &[HarnessEvent], id: &str) -> Vec<ToolStatus> {
        tool_calls(events)
            .filter(|call| call.tool_call_id == id)
            .map(|call| call.status)
            .collect()
    }

    /// The text of the call's text items, joined.
    fn text_of(call: &ToolCall) -> String {
        call.content
            .iter()
            .filter_map(|item| match item {
                ToolCallContent::Content {
                    content: ContentBlock::Text { text },
                } => Some(text.as_str()),
                ToolCallContent::Diff(_) => None,
            })
            .collect()
    }

    /// The first `tool_result` block of a sub-agent's line in the fixture
    /// `name`.
    fn nested_result_of(name: &str) -> Value {
        lines_of(name)
            .iter()
            .filter(|line| line["type"] == "user" && !line["parent_tool_use_id"].is_null())
            .find_map(|line| {
                line["message"]["content"]
                    .as_array()?
                    .iter()
                    .find(|block| block["type"] == "tool_result")
                    .cloned()
            })
            .unwrap_or_else(|| panic!("{name} has no sub-agent's result"))
    }

    /// A `tool_result` block whose `content` is `content`.
    fn result_with_content(content: &str) -> Value {
        json!({"type": "tool_result", "tool_use_id": "toolu_fx_99", "content": content})
    }

    /// `lines` as a sub-agent's: each marked with the tool call that
    /// started it.
    fn as_sub_agent(lines: &[Value]) -> Vec<Value> {
        lines
            .iter()
            .cloned()
            .map(|mut line| {
                line["parent_tool_use_id"] = json!("toolu_fx_09");
                line
            })
            .collect()
    }

    /// The call's `Diff`.
    fn diff_of(call: &ToolCall) -> &Diff {
        call.content
            .iter()
            .find_map(|item| match item {
                ToolCallContent::Diff(diff) => Some(diff),
                ToolCallContent::Content { .. } => None,
            })
            .unwrap_or_else(|| panic!("the {} call has no diff", call.meta.tool))
    }

    /// The call whose result is the fixture `name`'s first `tool_use_result`
    /// holding `key`, that result's line changed by `change` first.
    fn call_with(name: &str, key: &str, change: impl FnOnce(&mut Value)) -> ToolCall {
        let mut lines = lines_of(name);
        let line = lines
            .iter_mut()
            .find(|line| line["tool_use_result"].get(key).is_some())
            .unwrap_or_else(|| panic!("{name} has no result with {key}"));
        change(line);
        let id = line["message"]["content"][0]["tool_use_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        last_call_by_id(&cards_of_lines(&lines))
            .into_iter()
            .find(|call| call.tool_call_id == id)
            .unwrap_or_else(|| panic!("{name} has no call {id}"))
    }

    /// The edits turn's first Edit, its result's line changed by `change`.
    fn first_edit_with(change: impl FnOnce(&mut Value)) -> ToolCall {
        call_with("claude_cards_edits.jsonl", "oldString", change)
    }

    /// The recorded Edit's result, whole, its block marked an error: a
    /// result that would give a diff were it not one.
    fn failed_edit() -> ToolCall {
        first_edit_with(|line| line["message"]["content"][0]["is_error"] = json!(true))
    }

    /// The shell edit's call, its result saying `n` more files were edited.
    fn shell_with_more_files(n: u64) -> ToolCall {
        call_with("claude_cards_shell_edits.jsonl", "bashEditDiff", |line| {
            line["tool_use_result"]["bashEditDiff"]["moreFiles"] = json!(n);
        })
    }

    /// A MultiEdit of one file, written here in the recorded Edit result's
    /// shape: two edits, the second finding `second`, which only the first
    /// writes.
    fn multi_edit_with(second: &str) -> ToolCall {
        let edits = json!([
            {"old_string": "a = 0\nb = 0", "new_string": "a = 1\nb = 3", "replace_all": false},
            {"old_string": second, "new_string": "a = 2", "replace_all": false},
        ]);
        multi_edit_of(&edits, "a = 0\nb = 0\n")
    }

    /// A MultiEdit of `edits` over a file whose text before is `original`,
    /// written here in the recorded Edit result's shape.
    fn multi_edit_of(edits: &Value, original: &str) -> ToolCall {
        let lines = [
            json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [
                {"type": "tool_use", "id": "toolu_fx_94", "name": "MultiEdit",
                    "input": {"file_path": "/work/app/m.py", "edits": edits}},
            ]}}),
            json!({"type": "user", "parent_tool_use_id": null, "message": {"content": [
                {"type": "tool_result", "tool_use_id": "toolu_fx_94", "content": "Applied 2 edits"},
            ]}, "tool_use_result": {"filePath": "/work/app/m.py", "edits": edits,
                "originalFile": original, "structuredPatch": [{"oldStart": 1, "oldLines": 2,
                    "newStart": 1, "newLines": 2, "lines": ["-a = 0", "-b = 0", "+a = 2", "+b = 3"]}],
                "userModified": false}}),
        ];
        last_call_by_id(&cards_of_lines(&lines)).remove(0)
    }

    fn multi_edit() -> ToolCall {
        multi_edit_with("a = 1")
    }

    #[test]
    fn a_summarized_thought_starts_streams_counts_and_ends_with_its_duration() {
        let events = cards_of("claude_cards_thinking.jsonl");
        assert_eq!(events.first(), Some(&part(PartEvent::ThoughtStarted)));
        let text: String = thought_texts(&events);
        assert_eq!(
            text.len(),
            232,
            "the deltas once, not the assistant line's copy too"
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtText { .. })))
                .count(),
            18,
            "one for each delta that holds text, as it streams"
        );
        assert!(
            events
                .iter()
                .filter(|e| matches!(e, HarnessEvent::Part(PartEvent::ThinkingTokens { .. })))
                .count()
                >= 2
        );
        assert_eq!(ended(&events), [Some(1809)]);
        let at_end = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtEnded { .. })))
            .unwrap();
        assert!(!events[at_end..]
            .iter()
            .any(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtText { .. }))));
    }

    #[test]
    fn a_thought_with_no_text_keeps_its_count_and_duration() {
        let events = cards_of("claude_cards_thinking_omitted.jsonl");
        assert_eq!(thought_texts(&events), "");
        assert_eq!(ended(&events), [Some(880)]);
        assert!(events
            .iter()
            .any(|e| matches!(e, HarnessEvent::Part(PartEvent::ThinkingTokens { .. }))));
    }

    #[test]
    fn unrecorded_a_thought_whose_text_comes_only_on_the_assistant_line() {
        let lines = [
            json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                "type": "content_block_start", "index": 0,
                "content_block": {"type": "thinking", "thinking": "", "signature": ""}}}),
            json!({"type": "assistant", "parent_tool_use_id": null, "thinking_duration_ms": 1200,
                "message": {"content": [{"type": "thinking", "thinking": "Why", "signature": "sig"}]}}),
            json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                "type": "content_block_stop", "index": 0}}),
        ];
        assert_eq!(
            cards_of_lines(&lines),
            [
                part(PartEvent::ThoughtStarted),
                part(PartEvent::ThoughtText { text: "Why".into() }),
                part(PartEvent::ThoughtEnded {
                    duration_ms: Some(1200)
                }),
            ]
        );
    }

    #[test]
    fn each_message_s_thought_ends_once_though_indexes_start_again() {
        // Three of the six messages open with a thought at index 0; the other three open with
        // an Edit, a text and a Read at index 0, after a thought at index 0 has stopped.
        let marks: Vec<&str> = cards_of("claude_cards_edits.jsonl")
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::Part(PartEvent::ThoughtStarted) => Some("start"),
                HarnessEvent::Part(PartEvent::ThoughtEnded { .. }) => Some("end"),
                _ => None,
            })
            .collect();
        assert_eq!(marks, ["start", "end", "start", "end", "start", "end"]);
    }

    #[test]
    fn a_sub_agent_s_thinking_gives_nothing() {
        assert!(
            !cards_of_lines(&thinking_lines()).is_empty(),
            "the main agent's lines make a thought"
        );
        assert!(cards_of_lines(&as_sub_agent(&thinking_lines())).is_empty());
    }

    #[test]
    fn text_and_thought_events_keep_the_order_of_their_lines() {
        let events = parts_of("claude_cards_thinking.jsonl");
        let ended = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtEnded { .. })))
            .unwrap();
        let text = events
            .iter()
            .position(|e| matches!(e, HarnessEvent::AssistantText { .. }))
            .unwrap();
        assert!(ended < text);
    }

    #[test]
    fn a_turn_s_facts_and_cards_print_no_folder() {
        let facts = TurnFacts {
            config_dir: Some("/config-s3cr3t".into()),
        };
        let mut cards = Cards::new(facts.clone());
        cards.line(&thinking_lines()[0]);
        for printed in [format!("{facts:?}"), format!("{cards:?}")] {
            assert!(printed.contains("config_dir_known: true"), "{printed}");
            assert!(!printed.contains("s3cr3t"), "the folder is printed");
        }
    }

    #[test]
    fn each_call_of_the_edits_turn_starts_pending_then_runs_then_ends() {
        let events = cards_of("claude_cards_edits.jsonl");
        let calls = last_call_by_id(&events);
        let seen: Vec<(&str, ToolKind, ToolStatus)> = calls
            .iter()
            .map(|c| (c.meta.tool.as_str(), c.kind, c.status))
            .collect();
        assert_eq!(
            seen,
            [
                ("Read", Read, Completed),
                ("Read", Read, Completed),
                ("Edit", Edit, Completed),
                ("Edit", Edit, Completed),
                ("Write", Edit, Completed),
                ("Write", Edit, Completed),
                ("Bash", Execute, Completed),
                ("Bash", Execute, Failed),
                ("Read", Read, Completed),
            ]
        );
        assert_eq!(calls[0].title, "/work/app/a.txt");
        assert_eq!(
            calls[0].locations,
            [Location {
                path: "/work/app/a.txt".into(),
                line: None
            }]
        );
        assert_eq!(calls[6].title, "ls");
        for id in ids(&calls) {
            assert_eq!(
                statuses_of(&events, &id)[..2],
                [Pending, InProgress],
                "{id}"
            );
        }
    }

    #[test]
    fn results_out_of_order_find_their_calls() {
        // the two Bash calls: the failed one's result comes first
        let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
        assert_eq!(text_of(&calls[7]).lines().next(), Some("Exit code 1"));
        assert!(!text_of(&calls[6]).is_empty());
        assert_eq!(calls[7].raw_output, None, "its tool_use_result is a string");
        assert_eq!(calls[6].raw_output.as_ref().unwrap().get("stdout"), None);
    }

    #[test]
    fn read_s_rest_and_a_result_before_the_next_input() {
        let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
        assert_eq!(
            calls[8].raw_output.as_ref().unwrap()["file"]["numLines"],
            json!(3001)
        );
        assert!(calls[8].raw_output.as_ref().unwrap()["file"]
            .get("content")
            .is_none());
        // the first Read's result came before the second Read's assistant line: both end
        // completed (above)
    }

    #[test]
    fn the_agent_card_thinks_and_carries_its_sub_agent_s_detail_and_its_steps_make_no_card() {
        let calls = last_call_by_id(&cards_of("claude_cards_subagent.jsonl"));
        assert_eq!(calls.len(), 1, "the sub-agent's Bash makes no card");
        assert_eq!(
            (calls[0].kind, calls[0].status),
            (ToolKind::Think, ToolStatus::Completed)
        );
        assert_eq!(
            calls[0].meta.sub_agent,
            Some(SubAgent {
                tool_uses: 1,
                duration_ms: 5324
            })
        );
        assert!(!text_of(&calls[0]).is_empty());
        assert!(
            !text_of(&calls[0]).contains("[Subagent hand-back]"),
            "the report, not the frame"
        );
        assert!(!text_of(&calls[0]).contains("agent-fx-01"));
        let raw = calls[0].raw_output.as_ref().unwrap();
        assert!(raw.get("content").is_none() && raw.get("prompt").is_none());
    }

    #[test]
    fn tools_that_read_or_load_make_no_card() {
        let tools: Vec<String> = last_call_by_id(&cards_of("claude_cards_todo.jsonl"))
            .iter()
            .map(|c| c.meta.tool.clone())
            .collect();
        assert_eq!(tools, ["Bash", "Bash", "Bash"]);
        // written here: a start, an input and a result of each of the seven, named here
        // rather than read from the list, so a misspelt entry fails
        for tool in [
            "ToolSearch",
            "TaskGet",
            "TaskList",
            "TaskCreate",
            "TaskUpdate",
            "TodoWrite",
            "ExitPlanMode",
        ] {
            let lines = [
                json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                    "type": "content_block_start", "index": 0,
                    "content_block": {"type": "tool_use", "id": "toolu_fx_95", "name": tool,
                        "input": {}}}}),
                json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [
                    {"type": "tool_use", "id": "toolu_fx_95", "name": tool, "input": {}},
                ]}}),
                json!({"type": "user", "parent_tool_use_id": null, "message": {"content": [
                    {"type": "tool_result", "tool_use_id": "toolu_fx_95", "content": "done"},
                ]}}),
            ];
            assert_eq!(tool_calls(&cards_of_lines(&lines)).count(), 0, "{tool}");
        }
    }

    #[test]
    fn titles_and_kinds_by_tool_name() {
        assert_eq!(
            title_of(
                "Bash",
                &json!({"command": "cargo test", "description": "Run"})
            ),
            "cargo test"
        );
        assert_eq!(
            title_of(
                "Agent",
                &json!({"description": "Look around", "prompt": "…"})
            ),
            "Look around"
        );
        assert_eq!(title_of("Glob", &json!({})), "Glob");
        assert_eq!(kind_of("mcp__github__list"), ToolKind::Other);
        assert_eq!(kind_of("NotebookEdit"), ToolKind::Edit);
        assert_eq!(kind_of("WebSearch"), ToolKind::Fetch);
    }

    #[test]
    fn an_absent_or_null_tool_use_result_is_no_output_object() {
        // recorded: the sub-agent's nested Bash result has no tool_use_result key; its content
        // is a string
        let nested = nested_result_of("claude_cards_subagent.jsonl");
        assert!(output_of(&nested, None).is_some_and(|t| !t.is_empty()));
        assert_eq!(raw_output_of("Bash", None), None);
        // unrecorded, written here: "tool_use_result": null with an empty content
        assert_eq!(
            (
                output_of(&result_with_content(""), Some(&Value::Null)),
                raw_output_of("Bash", Some(&Value::Null))
            ),
            (None, None)
        );
        // unrecorded, written here: an empty content takes the line's tool_use_result string
        assert_eq!(
            output_of(&result_with_content(""), Some(&json!("Error: Exit code 1"))),
            Some("Error: Exit code 1".to_owned())
        );
    }

    #[test]
    fn unrecorded_a_call_with_no_start_two_results_on_a_line_and_an_unknown_id() {
        // written here: two calls whose lines give no start, then one line holding both
        // results, the failed one first, and a result of an id no call has
        let lines = [
            json!({"type": "assistant", "parent_tool_use_id": null, "message": {"content": [
                {"type": "tool_use", "id": "toolu_fx_91", "name": "Bash", "input": {"command": "true"}},
                {"type": "tool_use", "id": "toolu_fx_92", "name": "Bash", "input": {"command": "false"}},
            ]}}),
            json!({"type": "user", "parent_tool_use_id": null, "message": {"content": [
                {"type": "tool_result", "tool_use_id": "toolu_fx_92", "content": "", "is_error": true},
                {"type": "tool_result", "tool_use_id": "toolu_fx_91", "content": "done"},
                {"type": "tool_result", "tool_use_id": "toolu_fx_93", "content": "no call's"},
            ]}, "tool_use_result": {"stdout": "done", "interrupted": false}}),
        ];
        let events = cards_of_lines(&lines);
        let seen: Vec<(&str, ToolStatus)> = tool_calls(&events)
            .map(|c| (c.tool_call_id.as_str(), c.status))
            .collect();
        assert_eq!(
            seen,
            [
                ("toolu_fx_91", InProgress),
                ("toolu_fx_92", InProgress),
                ("toolu_fx_92", Failed),
                ("toolu_fx_91", Completed),
            ]
        );
        let calls = last_call_by_id(&events);
        assert_eq!(calls.iter().map(text_of).collect::<Vec<_>>(), ["done", ""]);
        assert!(
            calls.iter().all(|c| c.raw_output.is_none()),
            "a line of two results gives neither its tool_use_result"
        );
    }

    #[test]
    fn an_edit_carries_its_patch_and_the_whole_file_before_and_after() {
        let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
        let edit = &calls[2];
        assert_eq!(edit.meta.diffs.len(), 1);
        let patch = &edit.meta.diffs[0];
        assert!(patch
            .patch
            .starts_with("--- /work/app/a.txt\n+++ /work/app/a.txt\n@@ -2,7 +2,7 @@\n"));
        assert_eq!((patch.added, patch.removed, patch.positions), (1, 1, true));
        let diff = diff_of(edit);
        assert_eq!(diff.path, "/work/app/a.txt");
        assert_eq!(
            diff.old_text.as_deref().map(str::len),
            Some(71),
            "originalFile, whole"
        );
        assert_ne!(Some(diff.new_text.as_str()), diff.old_text.as_deref());
    }

    #[test]
    fn each_edit_s_text_after_is_the_text_the_next_edit_found() {
        // The two Edits of a.txt, one after the other: the file the program read before the
        // second is the text the daemon worked out after the first.
        let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
        assert_eq!(
            Some(diff_of(&calls[2]).new_text.as_str()),
            diff_of(&calls[3]).old_text.as_deref()
        );
    }

    #[test]
    fn a_new_file_s_diff_has_no_old_text_and_one_hunk_of_every_line() {
        let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
        let create = &calls[4];
        let patch = &create.meta.diffs[0];
        assert!(patch
            .patch
            .starts_with("--- /dev/null\n+++ /work/app/notes.md\n@@ -0,0 +1,"));
        assert_eq!(patch.removed, 0);
        assert_eq!(diff_of(create).old_text, None);
        let update = &calls[5];
        assert_eq!(diff_of(update).old_text.as_deref().map(str::len), Some(4));
    }

    #[test]
    fn a_new_file_s_patch_adds_each_of_its_lines_once() {
        let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
        let patch = &calls[4].meta.diffs[0];
        assert_eq!(
            patch.patch,
            "--- /dev/null\n+++ /work/app/notes.md\n@@ -0,0 +1,4 @@\n\
             +# Notes\n+\n+- First point\n+- Second point\n"
        );
        assert_eq!(
            (patch.added, patch.removed, patch.positions, patch.cut),
            (4, 0, true, false)
        );
        assert_eq!(
            diff_of(&calls[4]).new_text,
            "# Notes\n\n- First point\n- Second point\n"
        );
    }

    #[test]
    fn a_shell_edit_carries_one_patch_per_file_and_no_acp_diff() {
        let calls = last_call_by_id(&cards_of("claude_cards_shell_edits.jsonl"));
        let shell = calls.iter().find(|c| !c.meta.diffs.is_empty()).unwrap();
        assert_eq!(shell.kind, ToolKind::Execute);
        assert_eq!(
            shell
                .meta
                .diffs
                .iter()
                .map(|d| d.path.as_str())
                .collect::<Vec<_>>(),
            ["/work/app/calc.py", "/work/app/test_calc.py"]
        );
        assert!(shell.meta.diffs[1].patch.starts_with("--- /dev/null\n"));
        assert_eq!(shell.meta.diffs[1].added, 33);
        assert!(!shell
            .content
            .iter()
            .any(|c| matches!(c, ToolCallContent::Diff(_))));
        assert_eq!(shell.meta.more_files, None, "moreFiles 0 is not kept");
        assert!(shell
            .raw_output
            .as_ref()
            .unwrap()
            .get("bashEditDiff")
            .is_none());
        assert_eq!(
            calls.iter().filter(|c| c.meta.diffs.is_empty()).count(),
            calls.len() - 1,
            "the other Bash has no diff"
        );
    }

    #[test]
    fn unrecorded_more_files_is_kept_and_a_failed_edit_has_no_diff() {
        // written here: the shell edit's result with "moreFiles": 2; an Edit result with
        // is_error true
        assert_eq!(shell_with_more_files(2).meta.more_files, Some(2));
        let failed = failed_edit();
        assert!(
            failed.meta.diffs.is_empty()
                && !failed
                    .content
                    .iter()
                    .any(|c| matches!(c, ToolCallContent::Diff(_)))
        );
    }

    #[test]
    fn unrecorded_a_multi_edit_applies_its_edits_in_order() {
        // written here, in a MultiEdit result's recorded Edit shape: two edits of one file
        assert_eq!(diff_of(&multi_edit()).new_text, "a = 2\nb = 3\n");
    }

    #[test]
    fn unrecorded_an_edit_not_found_keeps_its_patch_alone() {
        // written here: the recorded Edit's result with an oldString its file does not hold,
        // and the MultiEdit above with a second edit that finds nothing
        let edit = first_edit_with(|line| {
            line["tool_use_result"]["oldString"] = json!("line 11\n");
        });
        for call in [edit, multi_edit_with("a = 9")] {
            assert_eq!(call.meta.diffs.len(), 1, "{}", call.meta.tool);
            assert!(
                !call
                    .content
                    .iter()
                    .any(|c| matches!(c, ToolCallContent::Diff(_))),
                "{}",
                call.meta.tool
            );
        }
    }

    #[test]
    fn edited_replaces_the_first_or_every_match_and_says_when_none() {
        assert_eq!(edited("x x", "x", "y", false), Some("y x".into()));
        assert_eq!(edited("x x", "x", "y", true), Some("y y".into()));
        assert_eq!(edited("x x", "z", "y", false), None);
    }

    #[test]
    fn a_write_over_a_file_carries_its_patch_and_its_new_text() {
        let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
        let update = &calls[5];
        assert_eq!(
            update
                .meta
                .diffs
                .iter()
                .map(|d| (d.patch.as_str(), d.added, d.removed))
                .collect::<Vec<_>>(),
            [(
                "--- /work/app/existing.md\n+++ /work/app/existing.md\n@@ -1,1 +1,1 @@\n\
                 -old\n+replaced\n",
                1,
                1
            )]
        );
        let diff = diff_of(update);
        assert_eq!(
            (diff.old_text.as_deref(), diff.new_text.as_str()),
            (Some("old\n"), "replaced\n")
        );
    }

    #[test]
    fn unrecorded_replace_all_is_read_from_an_edit_s_result_and_a_multi_edit_s_input() {
        // written here: the recorded Edit's result over a file holding its oldString twice
        let edit = |all: bool| {
            first_edit_with(|line| {
                line["tool_use_result"]["originalFile"] = json!("line 5\nline 5\n");
                line["tool_use_result"]["replaceAll"] = json!(all);
            })
        };
        assert_eq!(diff_of(&edit(true)).new_text, "LINE FIVE\nLINE FIVE\n");
        assert_eq!(diff_of(&edit(false)).new_text, "LINE FIVE\nline 5\n");
        // and a MultiEdit whose one edit replaces every match
        let edits = json!([{"old_string": "a = 0", "new_string": "a = 1", "replace_all": true}]);
        assert_eq!(
            diff_of(&multi_edit_of(&edits, "a = 0\na = 0\n")).new_text,
            "a = 1\na = 1\n"
        );
    }

    #[test]
    fn a_shell_edit_s_changed_file_keeps_its_path_on_both_sides() {
        let calls = last_call_by_id(&cards_of("claude_cards_shell_edits.jsonl"));
        let shell = calls.iter().find(|c| !c.meta.diffs.is_empty()).unwrap();
        assert!(shell.meta.diffs[0]
            .patch
            .starts_with("--- /work/app/calc.py\n+++ /work/app/calc.py\n@@ -"));
    }

    #[test]
    fn a_file_tool_s_diff_comes_after_its_output() {
        let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
        for call in [&calls[2], &calls[4], &calls[5]] {
            assert!(
                matches!(
                    call.content.as_slice(),
                    [ToolCallContent::Content { .. }, ToolCallContent::Diff(_)]
                ),
                "{}",
                call.meta.tool
            );
        }
    }
}
