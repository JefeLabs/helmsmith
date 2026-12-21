//! The masker's tests of parts built by the parts' own fixtures.

use futures::executor::block_on;
use futures::stream::{self, StreamExt};
use helmsmith_contracts::secret::Secret;
use helmsmith_protocol::parts::{
    EntryMeta, EntryStatus, FoldMeta, PlanEntry, PlanForm, PlanPart, Priority, ToolKind,
};
use serde_json::{json, Value};

use helmsmith_contracts::agent::{HarnessEvent, PartEvent, TodoChange};
use helmsmith_secrets_service::mask::{masked_events, Masker};
use helmsmith_secrets_service::AgentEnv;

fn masker() -> Masker {
    Masker::new(&AgentEnv::new(vec![
        ("GH_TOKEN".into(), Secret::new("ghx-12345-5ecret")),
        ("SHORT".into(), Secret::new("7-bytes")),
        ("NPM_TOKEN".into(), Secret::new("npm-5ecret-longer")),
    ]))
}

fn text(text: &str) -> HarnessEvent {
    HarnessEvent::AssistantText { text: text.into() }
}

/// `events` through a masked stream, read to its end.
fn masked(m: Masker, events: Vec<HarnessEvent>) -> Vec<HarnessEvent> {
    block_on(masked_events(stream::iter(events).boxed(), m).collect())
}

fn thought_text(text: &str) -> HarnessEvent {
    HarnessEvent::Part(PartEvent::ThoughtText { text: text.into() })
}

/// A `Bash` call whose title, input and output hold `value`.
fn part_tool_call_holding(value: &str) -> HarnessEvent {
    let mut call = crate::parts::fixtures::call("Bash", ToolKind::Execute);
    call.title = format!("echo {value}");
    call.raw_input = Some(json!({"command": format!("echo {value}")}));
    call.content = vec![crate::parts::fixtures::text_item(value)];
    HarnessEvent::Part(PartEvent::ToolCall(Box::new(call)))
}

/// The JSON of the tool call `event` holds; `null` for any other event.
fn tool_call_json(event: &HarnessEvent) -> Value {
    match event {
        HarnessEvent::Part(PartEvent::ToolCall(call)) => {
            serde_json::to_value(call).unwrap_or_default()
        }
        _ => Value::Null,
    }
}

#[test]
fn a_tool_call_is_masked_whole_and_ends_the_text() {
    let out = masked(
        masker(),
        vec![
            text("before ghx-12"),
            part_tool_call_holding("ghx-12345-5ecret"),
        ],
    );
    assert_eq!(out[..2], [text("before "), text("ghx-12")]);
    let call = tool_call_json(&out[2]);
    assert_eq!(call["title"], json!("echo [GH_TOKEN]"));
    assert!(!format!("{call:?}").contains("5ecret"));
}

#[test]
fn a_to_do_s_words_a_plan_and_an_artifact_are_masked_and_tokens_wait_beside_the_text() {
    let entry = PlanEntry {
        content: "use npm-5ecret-longer".into(),
        priority: Priority::Medium,
        status: EntryStatus::Pending,
        meta: EntryMeta {
            active_form: None,
            task_id: Some("1".into()),
        },
    };
    let mut link = crate::parts::fixtures::link();
    link.name = "ghx-12345-5ecret.md".into();
    let plan = PlanPart {
        form: PlanForm::Markdown,
        plan_id: "plan-1".into(),
        content: "# Use ghx-12345-5ecret\n".into(),
        path: None,
        meta: FoldMeta { more: false },
    };
    let out = masked(
        masker(),
        vec![
            thought_text("ghx-12"),
            HarnessEvent::Part(PartEvent::ThinkingTokens { estimated: 9 }),
            HarnessEvent::Part(PartEvent::Todo(TodoChange::Added {
                task_id: "1".into(),
                content: "run ghx-12345-5ecret".into(),
                active_form: Some("running npm-5ecret-longer".into()),
            })),
            HarnessEvent::Part(PartEvent::Todo(TodoChange::Resync(vec![entry]))),
            HarnessEvent::Part(PartEvent::Plan(Box::new(plan))),
            HarnessEvent::Part(PartEvent::Artifact(Box::new(link))),
        ],
    );
    assert_eq!(
        out[..2],
        [
            thought_text("ghx-12"),
            HarnessEvent::Part(PartEvent::ThinkingTokens { estimated: 9 })
        ]
    );
    let HarnessEvent::Part(PartEvent::Todo(TodoChange::Added {
        content,
        active_form,
        ..
    })) = &out[2]
    else {
        panic!("the to-do change is the third event");
    };
    assert_eq!(
        (content.as_str(), active_form.as_deref()),
        ("run [GH_TOKEN]", Some("running [NPM_TOKEN]"))
    );
    let HarnessEvent::Part(PartEvent::Todo(TodoChange::Resync(entries))) = &out[3] else {
        panic!("the resync is the fourth event");
    };
    assert_eq!(entries[0].content, "use [NPM_TOKEN]");
    let HarnessEvent::Part(PartEvent::Plan(plan)) = &out[4] else {
        panic!("the plan is the fifth event");
    };
    assert_eq!(plan.content, "# Use [GH_TOKEN]\n");
    let HarnessEvent::Part(PartEvent::Artifact(link)) = &out[5] else {
        panic!("the artifact is the sixth event");
    };
    assert_eq!(link.name, "[GH_TOKEN].md");
}
