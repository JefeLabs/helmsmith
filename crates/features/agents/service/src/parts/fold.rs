//! A part's folded form: what a list, an event or a stream chunk carries of
//! a stored part, at most [`FOLDED_MAX`] bytes written. A part that fits is
//! carried whole; a larger one keeps what its card shows folded, and its
//! `_meta.more` says that the whole is read from its row.

use helmsmith_protocol::parts::{
    ContentBlock, DiffsFolded, FilePatch, FoldMeta, Location, Part, PartError, PlanEntry, PlanPart,
    Thought, TodoList, TodoMeta, ToolCall, ToolCallContent, ToolCallMeta,
};
use serde::Serialize;
use serde_json::Value;

use super::bound::{cut_ellipsis, prefix_end, summed, text_item, written_size};
use super::first_chars;

/// The most bytes a folded part takes written.
pub const FOLDED_MAX: usize = 4 * 1024;

/// A folded tool call's title, in characters.
const TITLE_CHARS: usize = 256;
/// The locations a folded tool call shows.
const LOCATIONS_SHOWN: usize = 5;
/// The last lines a folded text output shows.
const LAST_LINES: usize = 5;
/// A folded path, a line of output and a to-do entry, in characters.
const SHORT_CHARS: usize = 200;
/// A folded plan's path, in written bytes.
const PLAN_PATH_MAX: usize = 512;
/// A folded plan's Markdown, in written bytes.
const PLAN_CONTENT_MAX: usize = 3 * 1024;

/// The part as a list, an event or a stream chunk carries it: the whole,
/// with `_meta.more: false`, when it is at most [`FOLDED_MAX`] bytes
/// written; else its folded form, with `_meta.more: true`. Give it a stored
/// part, which its bounds have cut: the folded form then fits too.
///
/// # Errors
/// [`PartError::Shape`] when the part cannot be written as JSON.
pub fn fold(part: &Part) -> Result<Value, PartError> {
    let carried = match part {
        // Their bounds keep them within a folded part's.
        Part::Artifact(_)
        | Part::Notice(_)
        | Part::Approval(_)
        | Part::Ask(_)
        | Part::Step(_)
        | Part::Task(_) => whole(part),
        _ if whole_size(part) <= FOLDED_MAX => whole(part),
        Part::Thought(thought) => Part::Thought(fold_thought(thought)),
        Part::ToolCall(call) => Part::ToolCall(fold_tool_call(call)),
        Part::Plan(plan) => Part::Plan(fold_plan(plan)),
        Part::Todo(list) => Part::Todo(fold_todo(list)),
    };
    carried.to_value()
}

/// The part with `_meta.more: false`.
fn whole(part: &Part) -> Part {
    let mut whole = part.clone();
    match &mut whole {
        Part::Thought(thought) => thought.meta.more = false,
        Part::ToolCall(call) => call.meta.more = false,
        Part::Plan(plan) => plan.meta.more = false,
        Part::Todo(list) => list.meta.more = false,
        Part::Artifact(link) => link.meta.more = false,
        Part::Notice(notice) => notice.meta.more = false,
        Part::Approval(approval) => approval.meta.more = false,
        Part::Ask(ask) => ask.meta.more = false,
        Part::Step(step) => step.meta.more = false,
        Part::Task(task) => task.meta.more = false,
    }
    whole
}

/// The bytes [`whole`] takes written, measured without copying the part.
fn whole_size(part: &Part) -> usize {
    let (size, more) = match part {
        Part::Thought(thought) => (written_size(thought), thought.meta.more),
        Part::ToolCall(call) => (written_size(call), call.meta.more),
        Part::Plan(plan) => (written_size(plan), plan.meta.more),
        Part::Todo(list) => (written_size(list), list.meta.more),
        Part::Artifact(link) => (written_size(link), link.meta.more),
        Part::Notice(notice) => (written_size(notice), notice.meta.more),
        Part::Approval(approval) => (written_size(approval), approval.meta.more),
        Part::Ask(ask) => (written_size(ask), ask.meta.more),
        Part::Step(step) => (written_size(step), step.meta.more),
        Part::Task(task) => (written_size(task), task.meta.more),
    };
    // `true` is a byte shorter than the `false` the whole is written with.
    size.saturating_add(usize::from(more))
}

fn fits(folded: &impl Serialize) -> bool {
    written_size(folded) <= FOLDED_MAX
}

/// Adds `items` in order to the list `list` picks while `folded` still
/// fits, and stops at the first that does not. Returns how many it added.
fn push_while_fits<P: Serialize, T>(
    folded: &mut P,
    list: fn(&mut P) -> &mut Vec<T>,
    items: impl IntoIterator<Item = T>,
) -> usize {
    let mut added = 0;
    for item in items {
        list(folded).push(item);
        if !fits(folded) {
            list(folded).pop();
            break;
        }
        added += 1;
    }
    added
}

fn fold_thought(thought: &Thought) -> Thought {
    Thought {
        text: None,
        duration_ms: thought.duration_ms,
        estimated_tokens: thought.estimated_tokens,
        meta: FoldMeta { more: true },
    }
}

/// The call's head (its id, its title's first characters, its kind, status
/// and `_meta` counts), then, while it fits: the last lines of each text
/// output (its last [`LAST_LINES`], or the most of them that fit, down to
/// one: a failed call's card draws its error), its first locations, and its
/// files' patches without their texts. Each list stops at its first item
/// that does not fit, and the next list is still tried. The patches left
/// out are summed into `_meta.diffsFolded`.
fn fold_tool_call(call: &ToolCall) -> ToolCall {
    let mut folded = ToolCall {
        tool_call_id: call.tool_call_id.clone(),
        title: first_chars(&call.title, TITLE_CHARS),
        kind: call.kind,
        status: call.status,
        raw_input: None,
        raw_output: None,
        content: Vec::new(),
        locations: Vec::new(),
        meta: ToolCallMeta {
            tool: call.meta.tool.clone(),
            more: true,
            ended_with_turn: call.meta.ended_with_turn,
            diffs: Vec::new(),
            more_files: call.meta.more_files,
            // Room for the sum at its largest, every patch left out.
            diffs_folded: with_left_out(call.meta.diffs_folded.as_ref(), &call.meta.diffs),
            sub_agent: call.meta.sub_agent.clone(),
        },
    };
    let outputs = call.content.iter().filter_map(|item| match item {
        ToolCallContent::Content {
            content: ContentBlock::Text { text },
        } => Some(text),
        ToolCallContent::Diff(_) => None,
    });
    for output in outputs {
        if !push_last_lines(&mut folded, output) {
            break;
        }
    }
    let locations = call
        .locations
        .iter()
        .take(LOCATIONS_SHOWN)
        .map(|at| Location {
            path: first_chars(&at.path, SHORT_CHARS),
            line: at.line,
        });
    push_while_fits(&mut folded, |folded| &mut folded.locations, locations);
    let patches = call.meta.diffs.iter().map(|patch| FilePatch {
        path: first_chars(&patch.path, SHORT_CHARS),
        patch: String::new(),
        added: patch.added,
        removed: patch.removed,
        cut: patch.cut,
        positions: patch.positions,
        texts_omitted: patch.texts_omitted,
    });
    let shown = push_while_fits(&mut folded, |folded| &mut folded.meta.diffs, patches);
    let left_out = &call.meta.diffs[shown..];
    folded.meta.diffs_folded = with_left_out(call.meta.diffs_folded.as_ref(), left_out);
    folded
}

/// The sum a part had, with the patches `left_out` added to it.
fn with_left_out(had: Option<&DiffsFolded>, left_out: &[FilePatch]) -> Option<DiffsFolded> {
    if left_out.is_empty() {
        had.cloned()
    } else {
        Some(summed(had.cloned(), left_out))
    }
}

/// Adds a text item of `text`'s last lines to `folded`: its last
/// [`LAST_LINES`], or the most of them that still fit, down to one. Returns
/// whether one fit.
fn push_last_lines(folded: &mut ToolCall, text: &str) -> bool {
    let most = text.lines().rev().take(LAST_LINES).count().max(1);
    for count in (1..=most).rev() {
        folded.content.push(text_item(&last_lines(text, count)));
        if fits(folded) {
            return true;
        }
        folded.content.pop();
    }
    false
}

/// The last `count` lines of `text`, each cut to its first characters.
fn last_lines(text: &str, count: usize) -> String {
    let mut last: Vec<String> = text
        .lines()
        .rev()
        .take(count)
        .map(|line| first_chars(line, SHORT_CHARS))
        .collect();
    last.reverse();
    last.join("\n")
}

fn fold_plan(plan: &PlanPart) -> PlanPart {
    PlanPart {
        form: plan.form,
        plan_id: plan.plan_id.clone(),
        content: plan_start(&plan.content).to_owned(),
        path: plan
            .path
            .as_deref()
            .map(|path| cut_ellipsis(path, PLAN_PATH_MAX)),
        meta: FoldMeta { more: true },
    }
}

/// The start of a plan's Markdown, at most [`PLAN_CONTENT_MAX`] bytes
/// written: up to the end of a line, or, when no line ends within it, at a
/// character's end.
fn plan_start(content: &str) -> &str {
    let end = prefix_end(content, PLAN_CONTENT_MAX);
    if end == content.len() {
        return content;
    }
    match content[..end].rfind('\n') {
        Some(newline) => &content[..=newline],
        None => &content[..end],
    }
}

/// The list's `_meta` and counts, and its first entries that fit, each cut
/// to its first characters.
fn fold_todo(list: &TodoList) -> TodoList {
    let mut folded = TodoList {
        entries: Vec::new(),
        meta: TodoMeta {
            session_id: list.meta.session_id.clone(),
            counts: list.meta.counts.clone(),
            more: true,
        },
    };
    let entries = list.entries.iter().map(|entry| PlanEntry {
        content: first_chars(&entry.content, SHORT_CHARS),
        priority: entry.priority,
        status: entry.status,
        meta: entry.meta.clone(),
    });
    push_while_fits(&mut folded, |folded| &mut folded.entries, entries);
    folded
}

#[cfg(test)]
mod tests {
    use helmsmith_protocol::parts::{
        ContentBlock, Diff, DiffsFolded, EntryMeta, EntryStatus, FoldMeta, Location, PlanEntry,
        PlanForm, PlanPart, Priority, SubAgent, Thought, TodoCounts, TodoList, TodoMeta, ToolCall,
        ToolCallContent, ToolKind, ToolStatus,
    };
    use serde_json::json;

    use super::super::bound::bound;
    use super::super::fixtures::{approval, ask, call, file_patch, link, notice, step, task};
    use super::*;

    // Parts to fold, every path under `/work/`.

    fn output(text: &str) -> ToolCallContent {
        ToolCallContent::Content {
            content: ContentBlock::Text { text: text.into() },
        }
    }

    fn bash_with_output(text: &str) -> ToolCall {
        let mut call = call("Bash", ToolKind::Execute);
        call.content = vec![output(text)];
        call
    }

    /// A 300-character title, 8 locations, 2 diffs (each with its texts and
    /// a 500-line patch), a 40,000-byte output whose last 5 lines are 300
    /// characters each, and a raw input and output.
    fn long_call() -> ToolCall {
        let mut call = call("MultiEdit", ToolKind::Edit);
        call.title = "t".repeat(300);
        call.raw_input = Some(json!({"file_path": "/work/a.rs"}));
        call.raw_output = Some(json!("done"));
        call.locations = (1..=8)
            .map(|line| Location {
                path: format!("/work/{line}.rs"),
                line: Some(line),
            })
            .collect();
        for (path, added, removed) in [("/work/a.rs", 12, 3), ("/work/b.rs", 4, 1)] {
            call.content.push(ToolCallContent::Diff(Diff {
                path: path.into(),
                old_text: Some("old\n".repeat(100)),
                new_text: "new\n".repeat(100),
            }));
            let body = "+x\n".repeat(497);
            let patch = format!("--- {path}\n+++ {path}\n@@ -1,3 +1,12 @@\n{body}");
            call.meta
                .diffs
                .push(file_patch(path, patch, added, removed));
        }
        let last = format!("\n{}", "l".repeat(300)).repeat(5);
        let head = "o".repeat(40_000 - last.len());
        call.content.push(output(&format!("{head}{last}")));
        call
    }

    /// 20 locations and `files` patches, every path 1,000 characters; a
    /// title of 1,024 bytes of "é"; an id and a tool name of 256 bytes; 3
    /// more files, and 2 files a bound already summed.
    fn call_with_long_paths(files: usize) -> ToolCall {
        let path = format!("/work/{}", "p".repeat(994));
        let mut call = call(&"t".repeat(256), ToolKind::Edit);
        call.tool_call_id = "i".repeat(256);
        call.title = "é".repeat(512);
        call.locations = (1..=20)
            .map(|line| Location {
                path: path.clone(),
                line: Some(line),
            })
            .collect();
        call.meta.diffs = (0..files)
            .map(|file| {
                let added = u32::try_from(file % 7 + 1).unwrap();
                file_patch(&path, "@@ -1,1 +1,1 @@\n-a\n+b\n".into(), added, 1)
            })
            .collect();
        call.meta.more_files = Some(3);
        call.meta.diffs_folded = Some(DiffsFolded {
            files: 2,
            added: 7,
            removed: 1,
        });
        call
    }

    fn plan_with(path: Option<&str>, content: &str) -> PlanPart {
        PlanPart {
            form: PlanForm::Markdown,
            plan_id: "toolu_09".into(),
            content: content.into(),
            path: path.map(str::to_owned),
            meta: FoldMeta { more: false },
        }
    }

    fn plan_with_path(path: &str, content: &str) -> PlanPart {
        plan_with(Some(path), content)
    }

    /// `lines` lines of 20 bytes.
    fn plan_of_lines(lines: usize) -> PlanPart {
        plan_with(None, &"- Step of the plan.\n".repeat(lines))
    }

    fn thought_with(text: &str) -> Thought {
        Thought {
            text: Some(text.into()),
            duration_ms: 6_000,
            estimated_tokens: Some(240),
            meta: FoldMeta { more: false },
        }
    }

    /// `entries` pending entries saying `content`, with their counts.
    fn todo_of_entries(entries: usize, content: &str) -> TodoList {
        let entry = PlanEntry {
            content: content.into(),
            priority: Priority::Medium,
            status: EntryStatus::Pending,
            meta: EntryMeta {
                active_form: Some("Writing the test".into()),
                task_id: Some("1".into()),
            },
        };
        let mut list = TodoList {
            entries: vec![entry; entries],
            meta: TodoMeta {
                session_id: Some("session-1".into()),
                counts: TodoCounts {
                    done: 0,
                    in_progress: 0,
                    all: 0,
                },
                more: false,
            },
        };
        list.meta.counts = list.counts();
        list
    }

    /// Five lines of 300 characters, the last saying what failed.
    fn error_output() -> String {
        let mut lines = vec!["e".repeat(300); 4];
        lines.push(format!("error: the test failed {}", "x".repeat(278)));
        lines.join("\n")
    }

    /// Five lines of 200 `line_char`, the last beginning with what failed.
    fn error_output_of(line_char: char) -> String {
        let line = line_char.to_string();
        let mut lines = vec![line.repeat(200); 4];
        lines.push(format!("error: the test failed{}", line.repeat(178)));
        lines.join("\n")
    }

    /// A Bash call that failed with `output`, given `locations` paths of
    /// `path_chars` characters each and one patch of a short path.
    fn failed_bash(output: &str, locations: u32, path_chars: usize, path_char: char) -> ToolCall {
        let mut call = bash_with_output(output);
        call.status = ToolStatus::Failed;
        call.locations = (1..=locations)
            .map(|line| Location {
                path: path_char.to_string().repeat(path_chars),
                line: Some(line),
            })
            .collect();
        let patch = "@@ -1,1 +1,1 @@\n-a\n+b\n".to_owned();
        call.meta.diffs = vec![file_patch("/work/a.rs", patch, 1, 1)];
        call
    }

    /// The largest head a stored call can have: an id and a tool name of
    /// 256 bytes, a title of 1,023 bytes, every count at its largest and the
    /// call ended with its turn; five locations of 200 "é", and `output`.
    fn worst_head_failed_bash(output: &str) -> ToolCall {
        let mut call = failed_bash(output, 5, 200, 'é');
        call.tool_call_id = "i".repeat(1_000);
        call.meta.tool = "t".repeat(1_000);
        call.title = "🦀".repeat(1_000);
        call.meta.ended_with_turn = true;
        call.meta.more_files = Some(u32::MAX);
        call.meta.diffs_folded = Some(DiffsFolded {
            files: u32::MAX,
            added: u32::MAX,
            removed: u32::MAX,
        });
        call.meta.sub_agent = Some(SubAgent {
            tool_uses: u64::MAX,
            duration_ms: u64::MAX,
        });
        let Some(Part::ToolCall(stored)) = bound(Part::ToolCall(call)) else {
            panic!("a tool call");
        };
        stored
    }

    /// The text of the folded call's text items.
    fn folded_texts(folded: &Value) -> Vec<&str> {
        folded["content"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["content"]["text"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn a_part_that_fits_folds_to_itself() {
        let part = Part::ToolCall(bash_with_output("ok\n"));
        assert_eq!(fold(&part).unwrap(), part.to_value().unwrap());
        assert_eq!(fold(&part).unwrap()["_meta"]["more"], json!(false));
    }

    #[test]
    fn a_long_tool_call_folds_to_its_title_locations_counts_and_last_lines() {
        // a 300-character title, 8 locations, 2 diffs (each with texts and a 500-line patch),
        // a 40,000-byte output whose last 5 lines are 300 characters each, rawInput and rawOutput
        let folded = fold(&Part::ToolCall(long_call())).unwrap();
        assert!(serde_json::to_vec(&folded).unwrap().len() <= 4096);
        assert_eq!(folded["_meta"]["more"], json!(true));
        assert_eq!(
            folded["title"].as_str().unwrap().chars().count(),
            257,
            "256 and the ellipsis"
        );
        assert_eq!(folded["locations"].as_array().unwrap().len(), 5);
        assert_eq!(
            folded["_meta"]["diffs"][0],
            json!({"path": "/work/a.rs", "added": 12, "removed": 3,
                   "cut": false, "positions": true})
        );
        assert!(folded.get("rawInput").is_none() && folded.get("rawOutput").is_none());
        let text = folded["content"][0]["content"]["text"].as_str().unwrap();
        assert_eq!(text.lines().count(), 5);
        assert!(text.lines().all(|l| l.chars().count() <= 201));
        assert!(!folded["content"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["type"] == "diff"));
    }

    // worst case: the head is at most 1,880 bytes; everything after it is added only while it fits in 4,096
    #[test]
    fn a_tool_call_with_many_long_paths_folds_under_4_kib_and_keeps_every_count_in_sum() {
        // 20 locations and 50 diffs, each path 1,000 characters, a 1,024-byte title of "é",
        // a 256-byte id and tool name, moreFiles 3, and a diffsFolded {files: 2, added: 7, removed: 1} from the bound
        let whole = call_with_long_paths(50);
        let folded = fold(&Part::ToolCall(whole.clone())).unwrap();
        assert!(serde_json::to_vec(&folded).unwrap().len() <= 4096);
        let shown = folded["_meta"]["diffs"].as_array().unwrap();
        let summed = &folded["_meta"]["diffsFolded"];
        let files = u64::try_from(shown.len()).unwrap() + summed["files"].as_u64().unwrap();
        assert_eq!(files, 50 + 2);
        let added = shown
            .iter()
            .map(|d| d["added"].as_u64().unwrap())
            .sum::<u64>()
            + summed["added"].as_u64().unwrap();
        assert_eq!(
            added,
            whole
                .meta
                .diffs
                .iter()
                .map(|d| u64::from(d.added))
                .sum::<u64>()
                + 7
        );
        let removed = shown
            .iter()
            .map(|d| d["removed"].as_u64().unwrap())
            .sum::<u64>()
            + summed["removed"].as_u64().unwrap();
        assert_eq!(removed, 50 + 1);
        assert!(!shown.is_empty(), "the first files that fit are shown");
        assert_eq!(folded["_meta"]["moreFiles"], json!(3));
        assert!(shown
            .iter()
            .all(|d| d["path"].as_str().unwrap().chars().count() <= 201));
    }

    #[test]
    fn a_location_that_does_not_fit_stops_only_the_locations() {
        // five locations of 200 control characters, each written as 1,200 bytes, an output and a patch
        let call = failed_bash(&error_output(), 5, 200, '\u{1}');
        let folded = fold(&Part::ToolCall(call)).unwrap();
        assert!(serde_json::to_vec(&folded).unwrap().len() <= 4096);
        let locations = folded["locations"].as_array().unwrap().len();
        assert!(locations < 5, "{locations} locations fit");
        assert_eq!(folded_texts(&folded).len(), 1, "the output is shown");
        assert_eq!(
            folded["_meta"]["diffs"].as_array().map(Vec::len),
            Some(1),
            "so is the patch after the locations"
        );
    }

    // the head at its largest and five paths of 200 "é" (400 bytes each) would leave no room for the output after them
    #[test]
    fn a_failed_call_at_the_largest_head_keeps_its_error_s_last_line() {
        let folded = fold(&Part::ToolCall(worst_head_failed_bash(&error_output()))).unwrap();
        assert!(serde_json::to_vec(&folded).unwrap().len() <= 4096);
        let texts = folded_texts(&folded);
        assert_eq!(texts.len(), 1, "the output is shown");
        let last = texts[0].lines().last().unwrap();
        assert!(last.starts_with("error: the test failed"), "{last}");
    }

    #[test]
    fn a_text_output_keeps_the_most_of_its_last_lines_that_fit() {
        // five lines of 200 escape characters, each written as 1,200 bytes, the last beginning
        // with what failed: five or four lines never fit in 4 KiB, three do
        let output = error_output_of('\u{1b}');
        let folded = fold(&Part::ToolCall(failed_bash(&output, 0, 0, 'a'))).unwrap();
        assert!(serde_json::to_vec(&folded).unwrap().len() <= 4096);
        let texts = folded_texts(&folded);
        assert_eq!(texts.len(), 1, "the output is shown");
        let last_three: Vec<&str> = output.lines().skip(2).collect();
        assert_eq!(texts[0].lines().collect::<Vec<_>>(), last_three);
    }

    #[test]
    fn a_failed_call_at_the_largest_head_keeps_its_last_lines_of_3_byte_characters() {
        // five lines of 200 "中" (600 bytes each), the last beginning with what failed: after
        // the largest head, five or four lines do not fit, three do
        let output = error_output_of('中');
        let folded = fold(&Part::ToolCall(worst_head_failed_bash(&output))).unwrap();
        assert!(serde_json::to_vec(&folded).unwrap().len() <= 4096);
        let texts = folded_texts(&folded);
        assert_eq!(texts.len(), 1, "the output is shown");
        let last_three: Vec<&str> = output.lines().skip(2).collect();
        assert_eq!(texts[0].lines().collect::<Vec<_>>(), last_three);
    }

    #[test]
    fn a_plan_with_no_line_end_in_its_first_3_kib_is_cut_at_a_character() {
        // 3,000 "é" (6,000 bytes) on one line, then a short line
        let plan = plan_with(None, &format!("{}\nend\n", "é".repeat(3_000)));
        let folded = fold(&Part::Plan(plan)).unwrap();
        assert_eq!(folded["content"], json!("é".repeat(1_536)), "3,072 bytes");
    }

    #[test]
    fn a_long_plan_path_folds_under_4_kib() {
        let folded = fold(&Part::Plan(plan_with_path(
            &"p".repeat(4_096),
            &"line\n".repeat(2_000),
        )))
        .unwrap();
        assert!(serde_json::to_vec(&folded).unwrap().len() <= 3_916);
    }

    #[test]
    fn a_thought_a_plan_and_a_to_do_fold_as_the_design_says() {
        let thought = fold(&Part::Thought(thought_with(&"w".repeat(10_000)))).unwrap();
        assert_eq!(
            thought,
            json!({"durationMs": 6000, "estimatedTokens": 240, "_meta": {"more": true}})
        );
        let plan = fold(&Part::Plan(plan_of_lines(400))).unwrap(); // 400 lines of 20 bytes
        let content = plan["content"].as_str().unwrap();
        assert!(content.len() <= 3 * 1024 && content.ends_with('\n'));
        assert_eq!(
            (plan["planId"].clone(), plan["path"].clone()),
            (json!("toolu_09"), json!(null))
        );
        let todo = fold(&Part::Todo(todo_of_entries(100, &"e".repeat(900)))).unwrap();
        assert_eq!(
            todo["_meta"]["counts"],
            json!({"done": 0, "inProgress": 0, "all": 100})
        );
        let entries = todo["entries"].as_array().unwrap();
        assert!(!entries.is_empty() && entries.len() < 100);
        assert!(entries
            .iter()
            .all(|e| e["content"].as_str().unwrap().chars().count() <= 201));
        assert!(serde_json::to_vec(&todo).unwrap().len() <= 4096);
    }

    #[test]
    fn an_artifact_and_a_notice_fold_whole() {
        for part in [Part::Artifact(link()), Part::Notice(notice())] {
            assert_eq!(fold(&part).unwrap(), part.to_value().unwrap());
        }
    }

    #[test]
    fn a_folded_form_reads_back_as_its_kind() {
        for part in [
            Part::ToolCall(long_call()),
            Part::ToolCall(call_with_long_paths(50)),
            Part::Thought(thought_with(&"w".repeat(10_000))),
            Part::Plan(plan_of_lines(400)),
            Part::Todo(todo_of_entries(100, &"e".repeat(900))),
        ] {
            let folded = fold(&part).unwrap();
            let kind = part.kind().as_str();
            assert_eq!(folded["_meta"]["more"], json!(true), "{kind}");
            assert!(Part::from_value(part.kind(), folded).is_ok());
        }
    }

    #[test]
    fn the_new_parts_bounded_fold_whole() {
        let long = "x".repeat(4096);
        let mut longest_approval = approval();
        longest_approval.title.clone_from(&long);
        longest_approval.summary.clone_from(&long);
        let mut longest_ask = ask();
        longest_ask.question.clone_from(&long);
        let mut longest_step = step();
        longest_step.step.clone_from(&long);
        longest_step.kind.clone_from(&long);
        longest_step.note = Some(long.clone());
        let mut longest_task = task();
        longest_task.title.clone_from(&long);
        for part in [
            Part::Approval(longest_approval),
            Part::Ask(longest_ask),
            Part::Step(longest_step),
            Part::Task(longest_task),
        ] {
            let bounded = bound(part).expect("kept");
            let folded = fold(&bounded).unwrap();
            assert_eq!(folded, bounded.to_value().unwrap(), "{bounded:?}");
            assert_eq!(folded["_meta"]["more"], json!(false));
        }
    }
}
