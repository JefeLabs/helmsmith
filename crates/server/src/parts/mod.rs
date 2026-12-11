//! A reply's parts as the daemon keeps them: the bounds every part is cut to
//! before it is stored, the folded form a list or an event carries, the
//! plain line a part's row holds, and what a turn's end does to a part it
//! leaves open.

pub mod bound;
pub mod fold;

pub use fold::{fold, FOLDED_MAX};
use smithagents_core::parts::{Part, ToolCall, ToolStatus};

/// The characters of a tool call's title its plain line shows.
const SUMMARY_CHARS: usize = 80;

/// The line a part's row holds as its `text`, read where a part cannot be
/// drawn: `Bash: cargo test`, `Thought for 6 s`, `To-do: 3 of 7 done`,
/// `Plan`, `Artifact: report.md`, or a notice's sentence.
pub fn plain_line(part: &Part) -> String {
    match part {
        Part::ToolCall(call) => tool_line(call),
        Part::Thought(thought) => {
            // To the nearest second, and at least one.
            let seconds = (thought.duration_ms.saturating_add(500) / 1_000).max(1);
            format!("Thought for {seconds} s")
        }
        Part::Todo(list) => format!(
            "To-do: {} of {} done",
            list.meta.counts.done, list.meta.counts.all
        ),
        Part::Plan(_) => "Plan".to_owned(),
        Part::Artifact(link) => format!("Artifact: {}", link.name),
        Part::Notice(notice) => notice.title.clone(),
    }
}

/// The tool's name and its title's first characters, or the name alone
/// when the title is empty or is the name.
fn tool_line(call: &ToolCall) -> String {
    let tool = &call.meta.tool;
    if call.title.is_empty() || call.title == *tool {
        return tool.clone();
    }
    format!("{tool}: {}", first_chars(&call.title, SUMMARY_CHARS))
}

/// The part as a turn's end leaves it: a tool call still running has
/// failed with the turn (`_meta.endedWithTurn`); any other part is kept as
/// it is.
pub fn close(part: Part) -> Part {
    match part {
        Part::ToolCall(mut call) if call.status.is_running() => {
            call.status = ToolStatus::Failed;
            call.meta.ended_with_turn = true;
            Part::ToolCall(call)
        }
        part => part,
    }
}

/// Whether the part's row stays open while its turn runs: a running tool
/// call, the to-do list and an artifact do; a thought, a plan and a notice
/// are done when written.
pub fn open_while_running(part: &Part) -> bool {
    match part {
        Part::ToolCall(call) => call.status.is_running(),
        Part::Todo(_) | Part::Artifact(_) => true,
        Part::Thought(_) | Part::Plan(_) | Part::Notice(_) => false,
    }
}

/// `text`'s first `count` characters, then `…` when there are more.
fn first_chars(text: &str, count: usize) -> String {
    match text.char_indices().nth(count) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use smithagents_core::parts::{
        EntryMeta, EntryStatus, FoldMeta, LinkMeta, LinkType, Notice, NoticeMeta, NoticeSeverity,
        PlanEntry, PlanForm, PlanPart, Priority, ResourceLink, Thought, TodoCounts, TodoList,
        TodoMeta, ToolCall, ToolCallMeta, ToolKind, ToolStatus,
    };

    use super::*;

    fn tool_with_status(status: ToolStatus) -> Part {
        Part::ToolCall(ToolCall {
            tool_call_id: "toolu_01".into(),
            title: "cargo test".into(),
            kind: ToolKind::Execute,
            status,
            raw_input: None,
            raw_output: None,
            content: vec![],
            locations: vec![],
            meta: ToolCallMeta {
                tool: "Bash".into(),
                more: false,
                ended_with_turn: false,
                diffs: vec![],
                more_files: None,
                diffs_folded: None,
                sub_agent: None,
            },
        })
    }

    fn tool(name: &str, title: &str) -> Part {
        let Part::ToolCall(mut call) = tool_with_status(ToolStatus::Completed) else {
            unreachable!("a tool call");
        };
        call.meta.tool = name.into();
        call.title = title.into();
        Part::ToolCall(call)
    }

    fn thought_lasting(duration_ms: u64) -> Part {
        Part::Thought(Thought {
            text: Some("Because the test fails.".into()),
            duration_ms,
            estimated_tokens: Some(240),
            meta: FoldMeta { more: false },
        })
    }

    fn entry(status: EntryStatus) -> PlanEntry {
        PlanEntry {
            content: "Write the test".into(),
            priority: Priority::Medium,
            status,
            meta: EntryMeta {
                active_form: None,
                task_id: None,
            },
        }
    }

    /// A list of `entries`, with their counts.
    fn todo_of(entries: Vec<PlanEntry>) -> TodoList {
        let mut list = TodoList {
            entries,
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

    fn todo() -> TodoList {
        todo_of(vec![entry(EntryStatus::Pending)])
    }

    /// `done` entries completed of `all`.
    fn todo_done(done: usize, all: usize) -> Part {
        let mut entries = vec![entry(EntryStatus::Completed); done];
        entries.resize(all, entry(EntryStatus::Pending));
        Part::Todo(todo_of(entries))
    }

    fn plan() -> PlanPart {
        PlanPart {
            form: PlanForm::Markdown,
            plan_id: "toolu_09".into(),
            content: "# Plan\n".into(),
            path: None,
            meta: FoldMeta { more: false },
        }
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
    fn plain_lines_are_the_design_s() {
        assert_eq!(plain_line(&tool("Bash", "cargo test")), "Bash: cargo test");
        assert_eq!(
            plain_line(&tool("Bash", &"x".repeat(100))),
            format!("Bash: {}…", "x".repeat(80))
        );
        assert_eq!(plain_line(&tool("Read", "")), "Read");
        assert_eq!(plain_line(&tool("ToolSearch", "ToolSearch")), "ToolSearch");
        assert_eq!(plain_line(&thought_lasting(6_000)), "Thought for 6 s");
        assert_eq!(plain_line(&thought_lasting(300)), "Thought for 1 s");
        assert_eq!(plain_line(&todo_done(3, 7)), "To-do: 3 of 7 done");
        assert_eq!(plain_line(&Part::Plan(plan())), "Plan");
        assert_eq!(plain_line(&Part::Artifact(link())), "Artifact: report.md");
        assert_eq!(plain_line(&Part::Notice(notice())), "The branch is behind.");
    }

    #[test]
    fn closing_fails_a_running_tool_call_and_keeps_the_rest() {
        for status in [ToolStatus::Pending, ToolStatus::InProgress] {
            let Part::ToolCall(closed) = close(tool_with_status(status)) else {
                panic!()
            };
            assert_eq!(
                (closed.status, closed.meta.ended_with_turn),
                (ToolStatus::Failed, true)
            );
        }
        assert_eq!(
            close(tool_with_status(ToolStatus::Completed)),
            tool_with_status(ToolStatus::Completed)
        );
        assert_eq!(close(Part::Todo(todo())), Part::Todo(todo()));
    }

    #[test]
    fn what_stays_open_while_a_turn_runs() {
        assert!(open_while_running(&tool_with_status(ToolStatus::Pending)));
        assert!(!open_while_running(&tool_with_status(
            ToolStatus::Completed
        )));
        assert!(
            open_while_running(&Part::Todo(todo())) && open_while_running(&Part::Artifact(link()))
        );
        assert!(
            !open_while_running(&Part::Plan(plan()))
                && !open_while_running(&Part::Notice(notice()))
        );
        assert!(!open_while_running(&thought_lasting(1)));
    }
}
