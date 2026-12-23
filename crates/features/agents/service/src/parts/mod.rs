//! A reply's parts as the daemon keeps them: the bounds every part is cut to
//! before it is stored, the folded form a list or an event carries, the
//! plain line a part's row holds, and what a turn's end, or the daemon's
//! start, does to a part left open.

pub mod bound;
#[cfg(any(test, feature = "test-util"))]
pub mod fixtures;
pub mod fold;
#[cfg(test)]
mod mask_tests;

use std::collections::BTreeMap;

pub use fold::{fold, FOLDED_MAX};
use helmsmith_protocol::agent::ChatMessage;
use helmsmith_protocol::ids::{AgentId, MessageId};
use helmsmith_protocol::parts::{Part, ToolCall, ToolStatus};

use crate::rows::messages::{logged_word, MessageRows};
use helmsmith_kernel::store::{Store, StoreError};

/// The characters of a tool call's title its plain line shows.
const SUMMARY_CHARS: usize = 80;

/// A row that changes often is written at most once in this time: a change
/// that comes sooner waits, a newer one taking its place.
pub const UPDATE_EVERY: std::time::Duration = std::time::Duration::from_millis(500);

/// Closes every row left open, of every agent, as [`close_open`] closes an
/// agent's: at the daemon's start, when no turn runs. One whose part reads
/// is closed by [`close`] and `update_part` (a stored part is never bounded
/// again), one whose part does not by `Store::close_row`. Returns the
/// number of each: (closed by [`close`], closed without decoding).
///
/// # Errors
/// A store error only.
pub async fn close_all_open(store: &Store) -> Result<(usize, usize), StoreError> {
    let (mut closed, mut undecoded) = (0, 0);
    for agent in store.agents_with_open_parts().await? {
        let done = close_open(store, agent).await?;
        closed += done.rows.len() - done.undecoded;
        undecoded += done.undecoded;
    }
    Ok((closed, undecoded))
}

/// The line a part's row holds as its `text`, read where a part cannot be
/// drawn: `Bash: cargo test`, `Thought for 6 s`, `To-do: 3 of 7 done`,
/// `Plan`, `Artifact: report.md`, a notice's sentence, an approval's title,
/// the question asked, a flow step's name or an intent's title.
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
        Part::Approval(approval) => approval.title.clone(),
        Part::Ask(ask) => ask.question.clone(),
        Part::Step(step) => step.step.clone(),
        Part::Task(task) => task.title.clone(),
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
/// are done when written. An approval, a question, a flow step and a task
/// are not written by a turn.
pub fn open_while_running(part: &Part) -> bool {
    match part {
        Part::ToolCall(call) => call.status.is_running(),
        Part::Todo(_) | Part::Artifact(_) => true,
        Part::Thought(_)
        | Part::Plan(_)
        | Part::Notice(_)
        | Part::Approval(_)
        | Part::Ask(_)
        | Part::Step(_)
        | Part::Task(_) => false,
    }
}

/// What closing an agent's open rows did.
pub(crate) struct Closed {
    /// Each row closed, as the store gave it back (its part folded).
    pub(crate) rows: Vec<ChatMessage>,
    /// How many of them were closed by SQL alone, their parts not read.
    pub(crate) undecoded: usize,
}

/// Closes each open row of `agent`. One whose part reads is closed
/// ([`close`]) with its plain line again, `open` false and `rev` one more,
/// by `update_part` alone: a stored part is never bounded again. One whose
/// part does not read is closed by SQL alone (`Store::close_row`, whose
/// read logs it by kind and count). A row whose close fails is left as it
/// is and the rest are still closed; those are logged as one line per kind
/// with their count, never the error or the part.
///
/// # Errors
/// A store error reading the open rows.
pub(crate) async fn close_open(store: &Store, agent: AgentId) -> Result<Closed, StoreError> {
    let mut closed = Closed {
        rows: Vec::new(),
        undecoded: 0,
    };
    let mut failed: BTreeMap<String, usize> = BTreeMap::new();
    for row in store.open_part_rows(agent).await? {
        let undecoded = row.part.is_none();
        match close_one(store, agent, row.id, row.part).await {
            Ok(Some(message)) => {
                closed.undecoded += usize::from(undecoded);
                closed.rows.push(message);
            }
            Ok(None) => {}
            Err(_) => *failed.entry(logged_word(&row.kind)).or_default() += 1,
        }
    }
    for (kind, count) in failed {
        tracing::warn!(kind = %kind, count, "open parts could not be closed");
    }
    Ok(closed)
}

/// Closes the row `id`: `part` closed and written back, or, with no part
/// read, the row closed by SQL alone. `None` when the agent has no such row.
async fn close_one(
    store: &Store,
    agent: AgentId,
    id: MessageId,
    part: Option<Part>,
) -> Result<Option<ChatMessage>, StoreError> {
    let Some(part) = part else {
        return store.close_row(agent, id).await;
    };
    let part = close(part);
    let json = part
        .to_value()
        .map_err(|e| StoreError::Corrupt(e.to_string()))?
        .to_string();
    store
        .update_part(agent, id, &plain_line(&part), &json, false)
        .await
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
    use helmsmith_protocol::parts::{
        DiffsFolded, EntryMeta, EntryStatus, FoldMeta, Location, PlanEntry, PlanForm, PlanPart,
        Priority, SubAgent, Thought, TodoCounts, TodoList, TodoMeta, ToolKind, ToolStatus,
    };
    use serde_json::json;

    use helmsmith_protocol::agent::Role;
    use helmsmith_protocol::parts::PartKind;

    use super::bound::{bound, text_item};
    use super::fixtures::{approval, ask, call, file_patch, link, notice, step, task};
    use super::*;
    use crate::rows::agents::seeded;
    use crate::rows::messages::{stored_part_of, NewMessage};

    fn bash_with_status(status: ToolStatus) -> ToolCall {
        let mut call = call("Bash", ToolKind::Execute);
        call.title = "cargo test".into();
        call.status = status;
        call
    }

    fn tool_with_status(status: ToolStatus) -> Part {
        Part::ToolCall(bash_with_status(status))
    }

    /// A call in `status` with every field it can have set.
    fn call_with_everything(status: ToolStatus) -> ToolCall {
        let mut call = bash_with_status(status);
        call.raw_input = Some(json!({"command": "cargo test"}));
        call.raw_output = Some(json!("running 3 tests"));
        call.content = vec![text_item("test a ... ok")];
        call.locations = vec![Location {
            path: "/work/a.rs".into(),
            line: Some(3),
        }];
        let patch = "@@ -1,1 +1,1 @@\n-a\n+b\n".to_owned();
        call.meta.diffs = vec![file_patch("/work/a.rs", patch, 1, 1)];
        call.meta.more_files = Some(2);
        call.meta.diffs_folded = Some(DiffsFolded {
            files: 1,
            added: 3,
            removed: 0,
        });
        call.meta.sub_agent = Some(SubAgent {
            tool_uses: 4,
            duration_ms: 900,
        });
        call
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
        assert_eq!(
            plain_line(&Part::Approval(approval())),
            "Merge octo/alpha#12"
        );
        assert_eq!(plain_line(&Part::Ask(ask())), "Which branch?");
        assert_eq!(plain_line(&Part::Step(step())), "review");
        assert_eq!(plain_line(&Part::Task(task())), "Add the export button");
    }

    #[test]
    fn closing_fails_a_running_tool_call_and_keeps_the_rest() {
        for status in [ToolStatus::Pending, ToolStatus::InProgress] {
            let running = call_with_everything(status);
            let mut failed = running.clone();
            failed.status = ToolStatus::Failed;
            failed.meta.ended_with_turn = true;
            assert_eq!(
                close(Part::ToolCall(running)),
                Part::ToolCall(failed),
                "only its status and endedWithTurn change"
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
        // None of these is written by a turn.
        for part in [
            Part::Approval(approval()),
            Part::Ask(ask()),
            Part::Step(step()),
            Part::Task(task()),
        ] {
            assert!(!open_while_running(&part), "{part:?}");
        }
    }

    /// A `tool_call` row of `agent` holding `part` as given.
    async fn plant(store: &Store, agent: AgentId, part: String, open: bool) -> MessageId {
        let id = MessageId::new();
        let new = NewMessage {
            id,
            role: Role::Tool,
            text: "Bash: ls".into(),
            kind: PartKind::ToolCall,
            part: Some(part),
            open,
            from_cli: false,
        };
        store.insert_message(agent, new).await.unwrap();
        id
    }

    /// The row `id` of `agent`, its part whole.
    async fn whole_row(store: &Store, agent: AgentId, id: MessageId) -> ChatMessage {
        let listed = store.list_messages(agent, 0, 100).await.unwrap();
        let seq = listed.iter().find(|m| m.id == id).unwrap().seq;
        store.get_message(agent, seq).await.unwrap().unwrap()
    }

    fn stored(call: ToolCall) -> String {
        Part::ToolCall(call).to_value().unwrap().to_string()
    }

    #[tokio::test]
    async fn close_all_open_closes_every_agent_s_open_rows() {
        let store = Store::open_in_memory().await.unwrap();
        let agents: Vec<AgentId> = seeded(&store, &["Earth", "Mars"])
            .await
            .iter()
            .map(|a| a.id)
            .collect();
        let mut running = Vec::new();
        for &agent in &agents {
            let part = stored(bash_with_status(ToolStatus::InProgress));
            running.push((agent, plant(&store, agent, part, true).await));
        }
        let done = stored(bash_with_status(ToolStatus::Completed));
        let done = plant(&store, agents[0], done, false).await;
        let nonsense = plant(&store, agents[1], r#"{"nonsense":1}"#.into(), true).await;
        assert_eq!(close_all_open(&store).await.unwrap(), (2, 1));
        for (agent, id) in running {
            let row = whole_row(&store, agent, id).await;
            assert_eq!((row.open, row.rev), (false, 1));
            let part = row.part.unwrap();
            assert_eq!(part["status"], json!("failed"));
            assert_eq!(part["_meta"]["endedWithTurn"], json!(true));
        }
        let row = whole_row(&store, agents[1], nonsense).await;
        assert_eq!((row.open, row.rev, row.part), (false, 1, None));
        assert_eq!(
            stored_part_of(&store, nonsense).await.as_deref(),
            Some(r#"{"nonsense":1}"#),
            "its part as stored"
        );
        let row = whole_row(&store, agents[0], done).await;
        assert_eq!((row.open, row.rev), (false, 0), "a closed row is left");
        assert_eq!(close_all_open(&store).await.unwrap(), (0, 0));
    }

    #[tokio::test]
    async fn a_running_call_s_long_input_is_kept_byte_for_byte_when_closed_at_the_start() {
        let store = Store::open_in_memory().await.unwrap();
        let agent = seeded(&store, &["Earth"]).await[0].id;
        let mut running = bash_with_status(ToolStatus::InProgress);
        running.raw_input = Some(json!({"command": format!("echo {}", "x".repeat(9_000))}));
        let Some(Part::ToolCall(bounded)) = bound(Part::ToolCall(running.clone())) else {
            panic!("the bound refused the call");
        };
        assert_ne!(
            bounded.raw_input, running.raw_input,
            "the bound cut the command"
        );
        let id = plant(&store, agent, stored(bounded.clone()), true).await;
        assert_eq!(close_all_open(&store).await.unwrap(), (1, 0));
        assert_eq!(
            whole_row(&store, agent, id).await.part,
            Some(close(Part::ToolCall(bounded)).to_value().unwrap()),
            "closed as stored, never cut again"
        );
    }
}
