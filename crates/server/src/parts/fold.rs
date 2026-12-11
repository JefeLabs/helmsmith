//! A part's folded form: what a list, an event or a stream chunk carries of
//! a stored part, at most [`FOLDED_MAX`] bytes written. A part that fits is
//! carried whole; a larger one keeps what its card shows folded, and its
//! `_meta.more` says that the whole is read from its row.

use serde::Serialize;
use serde_json::Value;
use smithagents_core::parts::{
    ContentBlock, DiffsFolded, FilePatch, FoldMeta, Location, Part, PartError, PlanEntry, PlanPart,
    Thought, TodoList, TodoMeta, ToolCall, ToolCallContent, ToolCallMeta,
};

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
        Part::Artifact(_) | Part::Notice(_) => whole(part),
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
/// and `_meta` counts), then, while it fits: its first locations, the last
/// lines of each text output, and its files' patches without their texts.
/// The patches left out are summed into `_meta.diffsFolded`.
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
    let locations = call
        .locations
        .iter()
        .take(LOCATIONS_SHOWN)
        .map(|at| Location {
            path: first_chars(&at.path, SHORT_CHARS),
            line: at.line,
        });
    push_while_fits(&mut folded, |folded| &mut folded.locations, locations);
    let outputs = call.content.iter().filter_map(|item| match item {
        ToolCallContent::Content {
            content: ContentBlock::Text { text },
        } => Some(text_item(&last_lines(text))),
        ToolCallContent::Diff(_) => None,
    });
    push_while_fits(&mut folded, |folded| &mut folded.content, outputs);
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

/// The last lines of `text`, each cut to its first characters.
fn last_lines(text: &str) -> String {
    let mut last: Vec<String> = text
        .lines()
        .rev()
        .take(LAST_LINES)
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
    use serde_json::json;
    use smithagents_core::parts::{
        ContentBlock, Diff, DiffsFolded, EntryMeta, EntryStatus, FilePatch, FoldMeta, LinkMeta,
        LinkType, Location, Notice, NoticeMeta, NoticeSeverity, PlanEntry, PlanForm, PlanPart,
        Priority, ResourceLink, Thought, TodoCounts, TodoList, TodoMeta, ToolCall, ToolCallContent,
        ToolCallMeta, ToolKind, ToolStatus,
    };

    use super::*;

    // Parts to fold, every path under `/work/`.

    fn call(tool: &str, kind: ToolKind) -> ToolCall {
        ToolCall {
            tool_call_id: "toolu_01".into(),
            title: format!("{tool} /work/a.rs"),
            kind,
            status: ToolStatus::Completed,
            raw_input: None,
            raw_output: None,
            content: vec![],
            locations: vec![],
            meta: ToolCallMeta {
                tool: tool.into(),
                more: false,
                ended_with_turn: false,
                diffs: vec![],
                more_files: None,
                diffs_folded: None,
                sub_agent: None,
            },
        }
    }

    fn output(text: &str) -> ToolCallContent {
        ToolCallContent::Content {
            content: ContentBlock::Text { text: text.into() },
        }
    }

    fn file_patch(path: &str, patch: String, added: u32, removed: u32) -> FilePatch {
        FilePatch {
            path: path.into(),
            patch,
            added,
            removed,
            cut: false,
            positions: true,
            texts_omitted: false,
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

    fn link() -> ResourceLink {
        ResourceLink {
            link: LinkType::ResourceLink,
            uri: "file:///work/report.md".into(),
            name: "report.md".into(),
            mime_type: Some("text/markdown".into()),
            title: None,
            size: Some(12),
            meta: LinkMeta {
                relative_path: "report.md".into(),
                more: false,
            },
        }
    }

    fn notice() -> Notice {
        Notice {
            title: "The branch is behind.".into(),
            severity: NoticeSeverity::Info,
            meta: NoticeMeta {
                source: "sandbox".into(),
                more: false,
            },
        }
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

    #[test]
    // worst case: the head is at most 1,880 bytes; everything after it is added only while it fits in 4,096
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
        assert_eq!(folded["_meta"]["moreFiles"], json!(3));
        assert!(shown
            .iter()
            .all(|d| d["path"].as_str().unwrap().chars().count() <= 201));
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
}
