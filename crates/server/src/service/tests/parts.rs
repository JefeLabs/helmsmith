//! A turn's parts: each stored as a tool row with its plain line, published
//! with each change, and closed at every end of the turn.

use helmsmith_protocol::parts::{
    EntryMeta, EntryStatus, FoldMeta, NoticeSeverity, Part, PartKind, PlanEntry, PlanForm,
    PlanPart, Priority, ToolCall, ToolKind, ToolStatus,
};
use serde_json::{json, Value};

use super::*;
use crate::events::DeltaItem;
use crate::harness::{PartEvent, TodoChange};
use crate::parts::bound::bound;
use crate::parts::{close, fixtures};
use crate::store::messages::{refuse_updates_of, MessageRows, NewMessage};

fn part(event: PartEvent) -> HarnessEvent {
    HarnessEvent::Part(event)
}

/// A `Bash` call of `cargo test`, of id `id`, in `status`.
fn bash(id: &str, status: ToolStatus) -> ToolCall {
    let mut call = fixtures::call("Bash", ToolKind::Execute);
    call.tool_call_id = id.into();
    call.title = "cargo test".into();
    call.status = status;
    call
}

fn call(id: &str, status: ToolStatus) -> HarnessEvent {
    part(PartEvent::ToolCall(Box::new(bash(id, status))))
}

fn thought_start() -> HarnessEvent {
    part(PartEvent::ThoughtStarted)
}

fn thought_text(text: &str) -> HarnessEvent {
    part(PartEvent::ThoughtText { text: text.into() })
}

fn tokens(estimated: u64) -> HarnessEvent {
    part(PartEvent::ThinkingTokens { estimated })
}

fn thought_end(duration_ms: Option<u64>) -> HarnessEvent {
    part(PartEvent::ThoughtEnded { duration_ms })
}

fn added(task_id: &str, content: &str) -> HarnessEvent {
    added_doing(task_id, content, None)
}

fn added_doing(task_id: &str, content: &str, active_form: Option<&str>) -> HarnessEvent {
    part(PartEvent::Todo(TodoChange::Added {
        task_id: task_id.into(),
        content: content.into(),
        active_form: active_form.map(Into::into),
    }))
}

fn status_of(task_id: &str, status: EntryStatus) -> HarnessEvent {
    part(PartEvent::Todo(TodoChange::Status {
        task_id: task_id.into(),
        status,
    }))
}

/// An entry as a program's whole list gives it: no `activeForm`.
fn entry(task_id: &str, content: &str, status: EntryStatus) -> PlanEntry {
    PlanEntry {
        content: content.into(),
        priority: Priority::Medium,
        status,
        meta: EntryMeta {
            active_form: None,
            task_id: Some(task_id.into()),
        },
    }
}

fn plan(content: &str) -> HarnessEvent {
    part(PartEvent::Plan(Box::new(PlanPart {
        form: PlanForm::Markdown,
        plan_id: "plan-1".into(),
        content: content.into(),
        path: None,
        meta: FoldMeta { more: false },
    })))
}

/// An artifact `/work/<name>` of `size` bytes.
fn artifact(name: &str, size: u64) -> HarnessEvent {
    let mut link = fixtures::link();
    link.uri = format!("file:///work/{name}");
    link.name = name.into();
    link.meta.relative_path = name.into();
    link.size = Some(size);
    part(PartEvent::Artifact(Box::new(link)))
}

/// A turn with text, a thought, a tool call that runs and completes, a
/// to-do entry, a plan, an artifact and text again.
fn a_turn_of_every_part() -> Vec<HarnessEvent> {
    vec![
        started("s1"),
        text("Let me look."),
        thought_start(),
        thought_text("Why"),
        tokens(240),
        thought_end(Some(6_000)),
        call("toolu_1", ToolStatus::Pending),
        call("toolu_1", ToolStatus::InProgress),
        call("toolu_1", ToolStatus::Completed),
        added("1", "Write the test"),
        plan("# Plan\n"),
        artifact("report.md", 12),
        text("Done."),
        completed("s1", None),
    ]
}

/// A new agent of `fx`, sent `hi`: its id, and the events until its turn
/// ends.
async fn first_turn(fx: &Fx) -> (AgentId, Vec<EventKind>) {
    let Ok(agent) = fx.svc.create_agent(fx.repo.id).await else {
        panic!("the agent was not made");
    };
    let events = next_turn(fx, agent.id).await;
    (agent.id, events)
}

/// `agent` sent `hi`: the events until its turn ends.
async fn next_turn(fx: &Fx, agent: AgentId) -> Vec<EventKind> {
    let mut rx = fx.live();
    let sent = fx.svc.send_message(agent, "hi".into()).await;
    assert!(sent.is_ok(), "the message was refused");
    until_turn_ends(&mut rx, agent).await
}

fn said(lines: &[(Role, &str)]) -> Vec<(Role, String)> {
    lines
        .iter()
        .map(|(role, text)| (*role, (*text).to_owned()))
        .collect()
}

/// `lines` with a thought's line cut to `Thought for `: its seconds are the
/// clock's, which a busy machine can lengthen.
fn with_thought_line(mut lines: Vec<(Role, String)>) -> Vec<(Role, String)> {
    const LINE: &str = "Thought for ";
    for (role, text) in &mut lines {
        if *role == Role::Tool && text.starts_with(LINE) {
            *text = LINE.to_owned();
        }
    }
    lines
}

async fn rows(fx: &Fx, agent: AgentId) -> Vec<ChatMessage> {
    let Ok(rows) = fx.store.list_messages(agent, 0, 1000).await else {
        panic!("the rows did not read");
    };
    rows
}

async fn rows_of(fx: &Fx, agent: AgentId, kind: PartKind) -> Vec<ChatMessage> {
    let mut rows = rows(fx, agent).await;
    rows.retain(|m| m.kind == Some(kind));
    rows
}

/// The whole part of each row of `kind`, in order.
async fn whole_parts(fx: &Fx, agent: AgentId, kind: PartKind) -> Vec<Value> {
    let mut parts = Vec::new();
    for row in rows_of(fx, agent, kind).await {
        let Ok(Some(whole)) = fx.store.get_message(agent, row.seq).await else {
            panic!("a {} row did not read whole", kind.as_str());
        };
        parts.push(whole.part.unwrap_or_default());
    }
    parts
}

/// Each event that carries a row of `kind`, as `appended` or `updated` and
/// the row's `rev`, in order.
fn revs_of(events: &[EventKind], kind: PartKind) -> Vec<(&'static str, u64)> {
    events
        .iter()
        .filter_map(|event| match event {
            EventKind::MessageAppended(m) if m.kind == Some(kind) => Some(("appended", m.rev)),
            EventKind::MessageUpdated(m) if m.kind == Some(kind) => Some(("updated", m.rev)),
            _ => None,
        })
        .collect()
}

/// A tool call's status and whether it ended with its turn.
fn how_it_ended(call: &Value) -> (Value, Value) {
    (
        call["status"].clone(),
        call["_meta"]["endedWithTurn"].clone(),
    )
}

/// The words of a to-do list's entries.
fn contents(list: &Value) -> Vec<String> {
    list["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["content"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// An open `tool_call` row of `agent` whose part is not a tool call's shape,
/// as a newer build might leave one.
async fn plant_unreadable_row(fx: &Fx, agent: AgentId) -> MessageId {
    let id = MessageId::new();
    let planted = fx
        .store
        .insert_message(
            agent,
            NewMessage {
                id,
                role: Role::Tool,
                text: "Bash: a newer build's call".into(),
                kind: PartKind::ToolCall,
                part: Some(r#"{"nonsense":1}"#.into()),
                open: true,
            },
        )
        .await;
    assert!(planted.is_ok(), "the row was not planted");
    id
}

#[test]
fn a_reply_s_text_keeps_one_id_until_it_is_taken() {
    let mut reply = Reply::default();
    assert!(reply.push("").is_none());
    let one = reply.push("One").unwrap();
    reply.start_block();
    let two = reply.push("Two.").unwrap();
    assert_eq!((one.text.as_str(), two.text.as_str()), ("One", "\n\nTwo."));
    assert_eq!(one.id, two.id, "one text, one id");
    let taken = reply.take().unwrap();
    assert_eq!((taken.id, taken.text.as_str()), (one.id, "One\n\nTwo."));
    let next = reply.push("Three").unwrap();
    assert_ne!(next.id, one.id, "the next text has its own id");
}

#[tokio::test]
async fn a_turn_s_parts_are_tool_rows_with_plain_lines_in_order() {
    let fx = fixture(vec![a_turn_of_every_part()]).await;
    let (agent, _) = first_turn(&fx).await;
    assert_eq!(
        fx.messages(agent).await,
        said(&[
            (Role::User, "hi"),
            (Role::Assistant, "Let me look."),
            (Role::Tool, "Thought for 6 s"),
            (Role::Tool, "Bash: cargo test"),
            (Role::Tool, "To-do: 0 of 1 done"),
            (Role::Tool, "Plan"),
            (Role::Tool, "Artifact: report.md"),
            (Role::Assistant, "Done."),
        ])
    );
    let kinds: Vec<_> = rows(&fx, agent).await.iter().map(|m| m.kind).collect();
    assert_eq!(
        kinds,
        [
            Some(PartKind::Text),
            Some(PartKind::Text),
            Some(PartKind::Thought),
            Some(PartKind::ToolCall),
            Some(PartKind::Todo),
            Some(PartKind::Plan),
            Some(PartKind::Artifact),
            Some(PartKind::Text),
        ]
    );
    assert_eq!(
        whole_parts(&fx, agent, PartKind::Thought).await,
        [
            json!({"text": "Why", "durationMs": 6000, "estimatedTokens": 240, "_meta": {"more": false}})
        ]
    );
}

#[tokio::test]
async fn each_change_of_a_row_is_published_with_rev_one_higher() {
    let fx = fixture(vec![a_turn_of_every_part()]).await;
    let (_, events) = first_turn(&fx).await;
    // Its three changes come at once: the first is written, the third waits in the second's
    // place and is written at the turn's end.
    assert_eq!(
        revs_of(&events, PartKind::ToolCall),
        [("appended", 0), ("updated", 1)]
    );
    let last = events.iter().rev().find_map(|event| match event {
        EventKind::MessageUpdated(m) if m.kind == Some(PartKind::ToolCall) => m.part.clone(),
        _ => None,
    });
    assert_eq!(
        last.map(|call| call["status"].clone()),
        Some(json!("completed"))
    );
}

#[tokio::test]
async fn a_thought_end_with_no_thought_running_stores_nothing() {
    let fx = fixture(vec![vec![
        started("s1"),
        thought_start(),
        thought_text("Why"),
        thought_end(Some(2_000)),
        thought_end(Some(3_000)),
        text("Done."),
        completed("s1", None),
    ]])
    .await;
    let (agent, _) = first_turn(&fx).await;
    assert_eq!(
        fx.messages(agent).await,
        said(&[
            (Role::User, "hi"),
            (Role::Tool, "Thought for 2 s"),
            (Role::Assistant, "Done."),
        ])
    );
}

#[tokio::test]
async fn a_thought_with_no_text_keeps_its_count() {
    let fx = fixture(vec![vec![
        started("s1"),
        thought_start(),
        tokens(120),
        tokens(240),
        thought_end(Some(4_000)),
        completed("s1", None),
    ]])
    .await;
    let (agent, _) = first_turn(&fx).await;
    assert_eq!(
        whole_parts(&fx, agent, PartKind::Thought).await,
        [json!({"text": "", "durationMs": 4000, "estimatedTokens": 240, "_meta": {"more": false}})]
    );
}

#[tokio::test]
async fn parts_are_absent_from_polish_s_seed_and_the_intents_reads() {
    let fx = fixture(vec![a_turn_of_every_part()]).await;
    let (agent, _) = first_turn(&fx).await;
    let rows = rows(&fx, agent).await;
    let seed =
        crate::polish::seed_from_transcript(&rows, None, None, crate::polish::MAX_SEED_BYTES)
            .unwrap();
    assert_eq!(
        seed,
        "User: hi\n\nAssistant: Let me look.\n\nAssistant: Done."
    );
    let read = fx
        .store
        .list_messages_range(
            agent,
            None,
            None,
            Some(&[Role::User, Role::Assistant]),
            None,
        )
        .await
        .unwrap();
    let kinds: Vec<_> = read.iter().map(|m| m.kind).collect();
    assert_eq!(kinds, [Some(PartKind::Text); 3]);
}

#[tokio::test]
async fn a_to_do_row_starts_from_the_same_session_s_newest_list() {
    let fx = fixture(vec![
        vec![
            started("s1"),
            added("1", "one"),
            added("2", "two"),
            status_of("1", EntryStatus::Completed),
            completed("s1", None),
        ],
        vec![started("s1"), added("3", "three"), completed("s1", None)],
        vec![started("s2"), added("1", "one"), completed("s2", None)],
    ])
    .await;
    let (agent, _) = first_turn(&fx).await;
    let first_rev = |rows: Vec<ChatMessage>| rows.first().map(|m| m.rev);
    let after_one = first_rev(rows_of(&fx, agent, PartKind::Todo).await);
    next_turn(&fx, agent).await;
    let after_two = first_rev(rows_of(&fx, agent, PartKind::Todo).await);
    next_turn(&fx, agent).await;
    let texts: Vec<_> = rows_of(&fx, agent, PartKind::Todo)
        .await
        .into_iter()
        .map(|m| m.text)
        .collect();
    assert_eq!(
        texts,
        [
            "To-do: 1 of 2 done",
            "To-do: 1 of 3 done",
            "To-do: 0 of 1 done"
        ]
    );
    let lists = whole_parts(&fx, agent, PartKind::Todo).await;
    assert_eq!(contents(&lists[1]), ["one", "two", "three"]);
    assert_eq!(contents(&lists[2]), ["one"]);
    assert_eq!(
        lists
            .iter()
            .map(|list| list["_meta"]["sessionId"].clone())
            .collect::<Vec<_>>(),
        [json!("s1"), json!("s1"), json!("s2")]
    );
    assert_eq!(
        after_two, after_one,
        "a later turn never changes an earlier row"
    );
}

#[tokio::test]
async fn a_to_do_change_of_a_task_it_does_not_hold_changes_nothing_and_a_replace_replaces() {
    let replaced = vec![
        entry("a", "a", EntryStatus::Pending),
        entry("b", "b", EntryStatus::InProgress),
    ];
    let fx = fixture(vec![
        vec![
            started("s1"),
            status_of("9", EntryStatus::Completed),
            completed("s1", None),
        ],
        vec![
            started("s1"),
            added("1", "one"),
            status_of("9", EntryStatus::Completed),
            part(PartEvent::Todo(TodoChange::Replaced(replaced))),
            completed("s1", None),
        ],
    ])
    .await;
    let (agent, _) = first_turn(&fx).await;
    let events = next_turn(&fx, agent).await;
    assert_eq!(
        revs_of(&events, PartKind::Todo),
        [("appended", 0), ("updated", 1), ("updated", 2)],
        "inserted, replaced, closed: the unknown task wrote nothing"
    );
    let lists = whole_parts(&fx, agent, PartKind::Todo).await;
    assert_eq!(lists.len(), 1, "the first turn started no row");
    assert_eq!(contents(&lists[0]), ["a", "b"]);
    assert_eq!(rows_of(&fx, agent, PartKind::Todo).await[0].rev, 2);
}

#[tokio::test]
async fn a_resync_keeps_each_entry_s_active_form_and_writes_nothing_when_nothing_changed() {
    let listed = vec![
        entry("1", "one", EntryStatus::Completed),
        entry("2", "two", EntryStatus::Pending),
    ];
    let resync = || part(PartEvent::Todo(TodoChange::Resync(listed.clone())));
    let fx = fixture(vec![
        vec![
            started("s1"),
            added_doing("1", "one", Some("Doing one")),
            added_doing("2", "two", Some("Doing two")),
            completed("s1", None),
        ],
        vec![started("s1"), resync(), resync(), completed("s1", None)],
        vec![started("s1"), resync(), completed("s1", None)],
    ])
    .await;
    let (agent, _) = first_turn(&fx).await;
    next_turn(&fx, agent).await;
    let rows = rows_of(&fx, agent, PartKind::Todo).await;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[1].rev, 1,
        "inserted at the first resync, closed at the turn's end; the second wrote nothing"
    );
    assert_eq!(rows[1].text, "To-do: 1 of 2 done");
    let lists = whole_parts(&fx, agent, PartKind::Todo).await;
    let active_forms: Vec<_> = lists[1]["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["_meta"]["activeForm"].clone())
        .collect();
    assert_eq!(active_forms, [json!("Doing one"), json!("Doing two")]);
    next_turn(&fx, agent).await;
    assert_eq!(
        rows_of(&fx, agent, PartKind::Todo).await.len(),
        2,
        "a resync of the list the last turn left starts no row"
    );
}

#[tokio::test]
async fn a_second_plan_in_a_turn_changes_the_first_row() {
    let fx = fixture(vec![vec![
        started("s1"),
        plan("# One\n"),
        plan("# Two\n"),
        completed("s1", None),
    ]])
    .await;
    let (agent, events) = first_turn(&fx).await;
    assert_eq!(
        revs_of(&events, PartKind::Plan),
        [("appended", 0), ("updated", 1)]
    );
    let plans = rows_of(&fx, agent, PartKind::Plan).await;
    assert_eq!(
        plans.iter().map(|m| (m.rev, m.open)).collect::<Vec<_>>(),
        [(1, false)]
    );
    assert_eq!(
        whole_parts(&fx, agent, PartKind::Plan).await[0]["content"],
        json!("# Two\n")
    );
}

#[tokio::test]
async fn a_later_write_of_an_artifact_changes_its_size_and_one_past_its_bound_is_not_kept() {
    let past_its_bound = "a".repeat(1_025);
    let fx = fixture(vec![vec![
        started("s1"),
        artifact("report.md", 12),
        artifact("report.md", 40),
        artifact(&past_its_bound, 1),
        completed("s1", None),
    ]])
    .await;
    let (agent, events) = first_turn(&fx).await;
    assert_eq!(
        revs_of(&events, PartKind::Artifact),
        [("appended", 0), ("updated", 1), ("updated", 2)],
        "inserted, changed, closed at the turn's end"
    );
    let links = whole_parts(&fx, agent, PartKind::Artifact).await;
    assert_eq!(
        links
            .iter()
            .map(|link| link["size"].clone())
            .collect::<Vec<_>>(),
        [json!(40)],
        "one row: the one past its bound is not kept"
    );
}

#[tokio::test]
async fn the_log_holds_no_part_text() {
    let mut running = bash("toolu_1", ToolStatus::Pending);
    running.title = "s3cr3t-title".into();
    running.raw_input = Some(json!({"command": "s3cr3t-command"}));
    running.content = vec![fixtures::text_item("s3cr3t-output")];
    let fx = fixture(vec![vec![
        started("s1"),
        text("s3cr3t-text "),
        thought_start(),
        thought_text("s3cr3t-thought"),
        tokens(9),
        thought_end(None),
        part(PartEvent::ToolCall(Box::new(running))),
        added_doing("1", "s3cr3t-entry", Some("s3cr3t-doing")),
        plan("# s3cr3t-plan\n"),
        artifact("s3cr3t-report.md", 12),
        artifact(&format!("s3cr3t-{}", "a".repeat(1_025)), 1),
        text("s3cr3t-done"),
        completed("s1", None),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    plant_unreadable_row(&fx, agent.id).await;
    let (log, _capturing) = Log::capture();
    next_turn(&fx, agent.id).await;
    // The capture is proved by a line the turn's end writes: the row that
    // does not read, closed by its kind and count.
    assert_eq!(log.lines("kind=tool_call count=1").len(), 1);
    assert!(log.lines("s3cr3t").is_empty());
}

#[tokio::test]
async fn every_end_of_a_turn_closes_its_open_rows() {
    let ends = [
        ("a completion", vec![completed("s1", None)]),
        ("a failure", vec![failed("boom")]),
        ("the stream's end", vec![]),
    ];
    for (end, last) in ends {
        let mut script = vec![
            started("s1"),
            call("toolu_1", ToolStatus::Pending),
            added("1", "Write the test"),
            artifact("report.md", 12),
        ];
        script.extend(last);
        let fx = fixture(vec![script]).await;
        let (agent, events) = first_turn(&fx).await;
        let calls: Vec<_> = whole_parts(&fx, agent, PartKind::ToolCall)
            .await
            .iter()
            .map(how_it_ended)
            .collect();
        assert_eq!(calls, [(json!("failed"), json!(true))], "after {end}");
        assert!(
            rows(&fx, agent).await.iter().all(|m| !m.open),
            "after {end}, a row is open"
        );
        assert_eq!(
            contents(&whole_parts(&fx, agent, PartKind::Todo).await[0]),
            ["Write the test"]
        );
        for kind in [PartKind::ToolCall, PartKind::Todo, PartKind::Artifact] {
            assert_eq!(
                revs_of(&events, kind),
                [("appended", 0), ("updated", 1)],
                "after {end}, the {} row",
                kind.as_str()
            );
        }
    }
}

#[tokio::test]
async fn a_shutdown_closes_the_turn_s_open_rows() {
    let mut script = vec![started("s1"), call("toolu_1", ToolStatus::Pending)];
    script.extend((0..10).map(|n| text(&format!("{n} "))));
    script.push(completed("s1", None));
    let harness = FakeHarness::scripted(vec![script]).with_delay(Duration::from_millis(200));
    let fx = fixture_with(harness, NEVER_QUIET).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    let mut drx = fx.deltas(agent.id);
    fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
    // The first text comes after the call: the daemon stops while it runs.
    let first = tokio::time::timeout(TURN_TIMEOUT, async {
        while let Ok(delta) = drx.recv().await {
            if matches!(delta.item, DeltaItem::Text { .. }) {
                return true;
            }
        }
        false
    })
    .await;
    assert!(matches!(first, Ok(true)), "no text came");
    fx.tasks.cancel();
    until_turn_ends(&mut rx, agent.id).await;
    let calls: Vec<_> = whole_parts(&fx, agent.id, PartKind::ToolCall)
        .await
        .iter()
        .map(|call| call["status"].clone())
        .collect();
    assert_eq!(calls, [json!("failed")]);
    assert!(rows(&fx, agent.id).await.iter().all(|m| !m.open));
}

#[tokio::test]
async fn a_thought_cut_off_by_a_failure_is_kept() {
    let fx = fixture(vec![vec![
        started("s1"),
        thought_start(),
        thought_text("Half a th"),
        tokens(90),
        failed("boom"),
    ]])
    .await;
    let (agent, _) = first_turn(&fx).await;
    assert_eq!(
        with_thought_line(fx.messages(agent).await),
        said(&[
            (Role::User, "hi"),
            (Role::Tool, "Thought for "),
            (Role::Assistant, "Agent process failed: boom"),
        ])
    );
    let thoughts = whole_parts(&fx, agent, PartKind::Thought).await;
    assert_eq!(
        (
            thoughts[0]["text"].clone(),
            thoughts[0]["estimatedTokens"].clone()
        ),
        (json!("Half a th"), json!(90))
    );
}

/// A harness whose stream gives the start of a thought, then panics.
struct ThinkingThenPanicking;

#[async_trait]
impl Harness for ThinkingThenPanicking {
    async fn run_turn(
        &self,
        _req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        let thinking = stream::iter([thought_start(), thought_text("Half")]);
        let panicking = stream::once(async { panic!("harness stream exploded") });
        Ok(thinking.chain(panicking).boxed())
    }

    async fn run_structured(
        &self,
        _req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        Err(HarnessError::Failed("not used".into()))
    }
}

#[tokio::test]
async fn a_panic_stores_the_running_thought_before_the_failure_line() {
    let fx = fixture(vec![]).await;
    let svc = fx.svc_with(Arc::new(ThinkingThenPanicking), None, None, None);
    let agent = svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    svc.send_message(agent.id, "hi".into()).await.unwrap();
    until_turn_ends(&mut rx, agent.id).await;
    let failure = format!("{FAILURE_PREFIX}turn aborted: panic: harness stream exploded");
    assert_eq!(
        with_thought_line(fx.messages(agent.id).await),
        said(&[
            (Role::User, "hi"),
            (Role::Tool, "Thought for "),
            (Role::Assistant, &failure),
        ])
    );
    let thoughts = whole_parts(&fx, agent.id, PartKind::Thought).await;
    assert_eq!(
        (
            thoughts[0]["text"].clone(),
            thoughts[0]["estimatedTokens"].clone()
        ),
        (json!("Half"), Value::Null)
    );
    assert!(rows(&fx, agent.id).await.iter().all(|m| !m.open));
}

#[tokio::test]
async fn a_row_that_does_not_read_is_closed_by_sql_and_the_rest_are_closed_too() {
    let fx = fixture(vec![vec![
        started("s1"),
        call("toolu_1", ToolStatus::Pending),
        completed("s1", None),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let planted = plant_unreadable_row(&fx, agent.id).await;
    // After the planting, whose own read logs the row.
    let (log, _capturing) = Log::capture();
    next_turn(&fx, agent.id).await;
    let unread = log.lines("stored parts that do not read were served as their lines");
    assert_eq!(
        unread.len(),
        1,
        "one line for the row, by its kind and count"
    );
    assert!(unread[0].contains("kind=tool_call count=1"), "{unread:?}");
    assert!(log.lines("nonsense").is_empty());
    let rows = rows(&fx, agent.id).await;
    assert!(rows.iter().all(|m| !m.open));
    let kept = rows.iter().find(|m| m.id == planted);
    assert_eq!(
        kept.map(|m| (m.rev, m.text.as_str(), m.kind)),
        Some((1, "Bash: a newer build's call", None)),
        "closed by SQL alone: its line as it was, its part still not a tool call's"
    );
    let calls: Vec<_> = whole_parts(&fx, agent.id, PartKind::ToolCall)
        .await
        .iter()
        .map(how_it_ended)
        .collect();
    assert_eq!(calls, [(json!("failed"), json!(true))]);
}

#[tokio::test]
async fn rows_are_closed_before_the_end_state_is_published() {
    let fx = fixture(vec![vec![
        started("s1"),
        call("toolu_1", ToolStatus::Pending),
        completed("s1", None),
    ]])
    .await;
    let (_, events) = first_turn(&fx).await;
    let closed = events.iter().position(|e| {
        matches!(e, EventKind::MessageUpdated(m) if !m.open && m.kind == Some(PartKind::ToolCall))
    });
    let done = events
        .iter()
        .position(|e| matches!(e, EventKind::AgentUpdated(a) if a.state == AgentState::Done));
    assert!(
        closed.is_some_and(|closed| done.is_some_and(|done| closed < done)),
        "closed at {closed:?}, done at {done:?}"
    );
}

#[tokio::test]
async fn a_running_call_s_long_input_is_kept_byte_for_byte_when_closed() {
    let mut running = bash("toolu_1", ToolStatus::InProgress);
    running.raw_input = Some(json!({"command": format!("echo {}", "x".repeat(9_000))}));
    let fx = fixture(vec![vec![
        started("s1"),
        part(PartEvent::ToolCall(Box::new(running.clone()))),
        completed("s1", None),
    ]])
    .await;
    let (agent, _) = first_turn(&fx).await;
    let stored = bound(Part::ToolCall(running.clone()));
    assert!(
        matches!(&stored, Some(Part::ToolCall(call)) if call.raw_input != running.raw_input),
        "the bound cut the command"
    );
    let closed = stored.map(close).map(|part| part.to_value().unwrap());
    assert_eq!(
        whole_parts(&fx, agent, PartKind::ToolCall).await,
        closed.into_iter().collect::<Vec<_>>(),
        "closed as stored, never cut again"
    );
}

/// A task id of 40 bytes, past the 32 a stored entry keeps of it.
fn long_task_id() -> String {
    format!("task-{}", "7".repeat(35))
}

/// Each entry of a to-do list: its words, its status and its words while
/// it runs.
fn entries_of(list: &Value) -> Vec<(String, Value, Value)> {
    list["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            (
                entry["content"].as_str().unwrap_or_default().to_owned(),
                entry["status"].clone(),
                entry["_meta"]["activeForm"].clone(),
            )
        })
        .collect()
}

fn listed(entries: &[(&str, &str, Option<&str>)]) -> Vec<(String, Value, Value)> {
    entries
        .iter()
        .map(|(content, status, active_form)| {
            ((*content).to_owned(), json!(status), json!(active_form))
        })
        .collect()
}

#[tokio::test]
async fn a_task_id_past_its_bound_keeps_one_entry_across_turns() {
    let id = long_task_id();
    let fx = fixture(vec![
        vec![
            started("s1"),
            added(&id, "one"),
            status_of(&id, EntryStatus::Completed),
            completed("s1", None),
        ],
        vec![
            started("s1"),
            added(&id, "one again"),
            completed("s1", None),
        ],
        vec![
            started("s1"),
            status_of(&id, EntryStatus::InProgress),
            completed("s1", None),
        ],
    ])
    .await;
    let (agent, _) = first_turn(&fx).await;
    next_turn(&fx, agent).await;
    next_turn(&fx, agent).await;
    let lists: Vec<_> = whole_parts(&fx, agent, PartKind::Todo)
        .await
        .iter()
        .map(entries_of)
        .collect();
    assert_eq!(
        lists,
        [
            listed(&[("one", "completed", None)]),
            listed(&[("one again", "pending", None)]),
            listed(&[("one again", "in_progress", None)]),
        ],
        "each change found the entry of that task, in its turn and in the next"
    );
}

#[tokio::test]
async fn a_replaced_or_resynced_task_id_past_its_bound_is_matched() {
    let id = long_task_id();
    let replaced = vec![entry(&id, "two", EntryStatus::Pending)];
    let resynced = vec![entry(&id, "two", EntryStatus::InProgress)];
    let fx = fixture(vec![
        vec![
            started("s1"),
            part(PartEvent::Todo(TodoChange::Replaced(replaced))),
            status_of(&id, EntryStatus::Completed),
            completed("s1", None),
        ],
        vec![
            started("s1"),
            added_doing(&id, "two", Some("Doing two")),
            part(PartEvent::Todo(TodoChange::Resync(resynced))),
            completed("s1", None),
        ],
    ])
    .await;
    let (agent, _) = first_turn(&fx).await;
    next_turn(&fx, agent).await;
    let lists: Vec<_> = whole_parts(&fx, agent, PartKind::Todo)
        .await
        .iter()
        .map(entries_of)
        .collect();
    assert_eq!(
        lists,
        [
            listed(&[("two", "completed", None)]),
            listed(&[("two", "in_progress", Some("Doing two"))]),
        ]
    );
}

#[tokio::test]
async fn a_session_id_past_its_bound_starts_from_its_newest_list() {
    let session = format!("session-{}", "9".repeat(300));
    let fx = fixture(vec![
        vec![
            started(&session),
            added("1", "one"),
            completed(&session, None),
        ],
        vec![
            started(&session),
            added("2", "two"),
            completed(&session, None),
        ],
    ])
    .await;
    let (agent, _) = first_turn(&fx).await;
    next_turn(&fx, agent).await;
    let lists = whole_parts(&fx, agent, PartKind::Todo).await;
    assert_eq!(contents(&lists[1]), ["one", "two"]);
}

/// An open row of a `Bash` call of id `id`, still pending.
async fn plant_open_call(fx: &Fx, agent: AgentId, id: &str) -> MessageId {
    let row = MessageId::new();
    let part = Part::ToolCall(bash(id, ToolStatus::Pending))
        .to_value()
        .unwrap_or_else(|e| panic!("the call did not write: {e}"));
    let planted = fx
        .store
        .insert_message(
            agent,
            NewMessage {
                id: row,
                role: Role::Tool,
                text: "Bash: cargo test".into(),
                kind: PartKind::ToolCall,
                part: Some(part.to_string()),
                open: true,
            },
        )
        .await;
    assert!(planted.is_ok(), "the row was not planted");
    row
}

#[tokio::test]
async fn a_row_whose_close_fails_stays_open_and_the_rest_are_closed() {
    let fx = fixture(vec![]).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut planted = Vec::new();
    for id in ["toolu_1", "toolu_2", "toolu_3"] {
        planted.push(plant_open_call(&fx, agent.id, id).await);
    }
    refuse_updates_of(&fx.store, planted[1]).await;
    let (log, _capturing) = Log::capture();
    let closed = fx.svc.close_open_rows(agent.id, MessageId::new()).await;
    assert!(matches!(closed, Ok(2)), "{closed:?}");
    let rows = rows(&fx, agent.id).await;
    let open: Vec<_> = planted
        .iter()
        .map(|id| rows.iter().find(|m| m.id == *id).map(|m| m.open))
        .collect();
    assert_eq!(open, [Some(false), Some(true), Some(false)]);
    let failed = log.lines("open parts could not be closed");
    assert_eq!(failed.len(), 1, "one line for the kind, with its count");
    assert!(failed[0].contains("kind=tool_call count=1"), "{failed:?}");
    assert!(log.lines("refused for a test").is_empty());
}

#[tokio::test]
async fn a_value_in_a_tool_call_s_output_is_in_no_row_or_event() {
    let mut ran = bash("toolu_1", ToolStatus::Completed);
    ran.content = vec![fixtures::text_item(&format!("token {VALUE}\n"))];
    ran.raw_output = Some(json!({"stdout": format!("token {VALUE}")}));
    let fx = fixture(vec![vec![
        started("s1"),
        part(PartEvent::ToolCall(Box::new(ran))),
        completed("s1", None),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let source = SwitchedEnv::new();
    let svc = fx.svc_with(
        Arc::new(fx.harness.clone()),
        fx.svc.limits(),
        None,
        Some(Arc::new(source.clone())),
    );
    source.give(&[("GH_TOKEN", VALUE)]);
    let mut rx = fx.live();
    assert!(svc.send_message(agent.id, "hi".into()).await.is_ok());
    let events = until_turn_ends(&mut rx, agent.id).await;
    let published: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            EventKind::MessageAppended(m) | EventKind::MessageUpdated(m)
                if m.kind == Some(PartKind::ToolCall) =>
            {
                m.part.as_ref().map(Value::to_string)
            }
            _ => None,
        })
        .collect();
    let stored: Vec<String> = whole_parts(&fx, agent.id, PartKind::ToolCall)
        .await
        .iter()
        .map(Value::to_string)
        .collect();
    let shown = published
        .iter()
        .chain(&stored)
        .any(|p| p.contains("5ecret"));
    assert!(!shown, "a stored or published part holds the value");
    let marked = !published.is_empty()
        && !stored.is_empty()
        && stored.iter().all(|p| p.matches("[GH_TOKEN]").count() == 2);
    assert!(
        marked,
        "the stored part does not carry the value's mark twice"
    );
}

/// The events of `agent`'s turn until it ends, each with the time the test
/// took it from the hub.
async fn stamped_until_turn_ends(
    rx: &mut broadcast::Receiver<Event>,
    agent: AgentId,
) -> Vec<(tokio::time::Instant, EventKind)> {
    let taken = tokio::time::timeout(TURN_TIMEOUT, async {
        let mut seen = Vec::new();
        loop {
            let Ok(event) = rx.recv().await else {
                panic!("the hub closed or lagged");
            };
            let ended = matches!(&event.kind, EventKind::AgentUpdated(a)
                if a.id == agent && matches!(a.state, AgentState::Done | AgentState::Dead));
            seen.push((tokio::time::Instant::now(), event.kind));
            if ended {
                return seen;
            }
        }
    })
    .await;
    taken.unwrap_or_else(|_| panic!("the turn did not end in time"))
}

/// Where the first of `events` that `found` matches is.
fn position(
    events: &[(tokio::time::Instant, EventKind)],
    found: impl Fn(&EventKind) -> bool,
) -> usize {
    let at = events.iter().position(|(_, event)| found(event));
    at.unwrap_or_else(|| panic!("no such event"))
}

#[tokio::test]
async fn a_held_change_is_written_while_the_program_is_silent() {
    // An event every 300 ms: the session at 300, the call pending at 600, in progress at
    // 900 (held until 1,100), then texts from 1,200 to 2,700 and the completion. The held
    // write comes from the timer, so its MessageUpdated is published before the reply's
    // row is appended.
    let mut script = vec![
        started("s1"),
        call("toolu_1", ToolStatus::Pending),
        call("toolu_1", ToolStatus::InProgress),
    ];
    script.extend((0..6).map(|n| text(&format!("{n} "))));
    script.push(completed("s1", None));
    let harness = FakeHarness::scripted(vec![script]).with_delay(Duration::from_millis(300));
    let fx = fixture_with(harness, NEVER_QUIET).await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut rx = fx.live();
    fx.svc.send_message(agent.id, "hi".into()).await.unwrap();
    let events = stamped_until_turn_ends(&mut rx, agent.id).await;
    let appended = position(
        &events,
        |e| matches!(e, EventKind::MessageAppended(m) if m.kind == Some(PartKind::ToolCall)),
    );
    let updated = position(
        &events,
        |e| matches!(e, EventKind::MessageUpdated(m) if m.kind == Some(PartKind::ToolCall) && m.rev == 1),
    );
    let reply = position(
        &events,
        |e| matches!(e, EventKind::MessageAppended(m) if m.role == Role::Assistant),
    );
    assert!(updated < reply, "the held change waited for the turn's end");
    // The held change is due 500 ms after the insert returned, so the gap is 500 ms and the
    // update's own write, less how late this test took the insert's event; without holding
    // it is about 300 ms.
    let gap = events[updated].0 - events[appended].0;
    assert!(gap >= Duration::from_millis(450), "written {gap:?} after");
    // The timer's write, then the close at the turn's end, each one rev higher.
    let kinds: Vec<EventKind> = events.into_iter().map(|(_, kind)| kind).collect();
    assert_eq!(
        revs_of(&kinds, PartKind::ToolCall),
        [("appended", 0), ("updated", 1), ("updated", 2)]
    );
}

#[tokio::test]
async fn changes_held_at_the_turn_s_end_are_written() {
    let fx = fixture(vec![vec![
        started("s1"),
        call("toolu_1", ToolStatus::Pending),
        call("toolu_1", ToolStatus::InProgress),
        call("toolu_1", ToolStatus::Completed),
        completed("s1", None),
    ]])
    .await;
    let (agent, events) = first_turn(&fx).await;
    assert_eq!(
        revs_of(&events, PartKind::ToolCall),
        [("appended", 0), ("updated", 1)],
        "inserted, then the last change once"
    );
    let calls = rows_of(&fx, agent, PartKind::ToolCall).await;
    assert_eq!(
        calls.iter().map(|m| (m.rev, m.open)).collect::<Vec<_>>(),
        [(1, false)]
    );
    assert_eq!(
        whole_parts(&fx, agent, PartKind::ToolCall)
            .await
            .iter()
            .map(how_it_ended)
            .collect::<Vec<_>>(),
        [(json!("completed"), Value::Null)],
        "never closed as failed"
    );
}

#[tokio::test]
async fn the_thinking_count_reaches_the_stream_at_most_every_500_ms() {
    let fx = fixture(vec![vec![
        started("s1"),
        thought_start(),
        thought_text("Why"),
        tokens(100),
        tokens(200),
        tokens(300),
        tokens(400),
        tokens(500),
        thought_end(Some(2_000)),
        completed("s1", None),
    ]])
    .await;
    let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
    let mut drx = fx.deltas(agent.id);
    next_turn(&fx, agent.id).await;
    let mut counts = Vec::new();
    while let Ok(delta) = drx.try_recv() {
        if let DeltaItem::ThoughtTokens { estimated, .. } = delta.item {
            counts.push(estimated);
        }
    }
    assert_eq!(
        counts,
        [100],
        "the first at once, the four after it within 500 ms"
    );
    let thoughts = whole_parts(&fx, agent.id, PartKind::Thought).await;
    assert_eq!(
        thoughts[0]["estimatedTokens"],
        json!(500),
        "the stored thought keeps the last"
    );
}

/// A new agent of `fx`, sent `hi`: its id, and what the delta hub carried of
/// its turn.
async fn first_turn_on_the_hub(fx: &Fx) -> (AgentId, Vec<DeltaItem>) {
    let Ok(agent) = fx.svc.create_agent(fx.repo.id).await else {
        panic!("the agent was not made");
    };
    let mut drx = fx.deltas(agent.id);
    next_turn(fx, agent.id).await;
    let mut items = Vec::new();
    while let Ok(delta) = drx.try_recv() {
        items.push(delta.item);
    }
    (agent.id, items)
}

/// The id of the first of `rows` of `kind` written by the program.
fn id_of(rows: &[ChatMessage], kind: PartKind) -> MessageId {
    let row = rows
        .iter()
        .find(|m| m.kind == Some(kind) && m.role != Role::User);
    row.map(|m| m.id)
        .unwrap_or_else(|| panic!("no {} row", kind.as_str()))
}

#[tokio::test]
async fn a_thought_and_a_text_are_ended_on_the_stream_as_each_is_stored() {
    let fx = fixture(vec![vec![
        started("s1"),
        thought_start(),
        thought_text("Why"),
        tokens(240),
        thought_end(Some(2_000)),
        text("Let me look."),
        call("toolu_1", ToolStatus::Completed),
        completed("s1", None),
    ]])
    .await;
    let (agent, items) = first_turn_on_the_hub(&fx).await;
    let rows = rows(&fx, agent).await;
    let (t, r) = (
        id_of(&rows, PartKind::Thought),
        id_of(&rows, PartKind::Text),
    );
    let c = id_of(&rows, PartKind::ToolCall);
    let seen: Vec<(String, MessageId)> = items
        .iter()
        .map(|item| match item {
            DeltaItem::ThoughtStarted { id } => ("thought started".to_owned(), *id),
            DeltaItem::Thought { id, text } => (format!("thought {text}"), *id),
            DeltaItem::ThoughtTokens { id, estimated } => (format!("tokens {estimated}"), *id),
            DeltaItem::Ended { id } => ("ended".to_owned(), *id),
            DeltaItem::Text { id, text } => (format!("text {text}"), *id),
            DeltaItem::Part(row) => (format!("part rev {}", row.rev), row.id),
        })
        .collect();
    let want = [
        ("thought started", t),
        ("thought Why", t),
        ("tokens 240", t),
        ("ended", t),
        ("text Let me look.", r),
        ("ended", r),
        ("part rev 0", c),
    ];
    let want: Vec<(String, MessageId)> = want
        .iter()
        .map(|(what, id)| ((*what).to_owned(), *id))
        .collect();
    assert_eq!(seen, want);
}

#[tokio::test]
async fn a_thought_past_its_bound_streams_as_it_is_stored() {
    // Two pieces of 40,002 bytes of a 3-byte character: the second crosses the 64 KiB a
    // stored thought keeps, and a cut there by bytes alone would fall inside a character.
    let piece = "€".repeat(13_334);
    let fx = fixture(vec![vec![
        started("s1"),
        thought_start(),
        thought_text(&piece),
        thought_text(&piece),
        thought_end(Some(2_000)),
        completed("s1", None),
    ]])
    .await;
    let (agent, items) = first_turn_on_the_hub(&fx).await;
    let streamed: String = items
        .iter()
        .filter_map(|item| match item {
            DeltaItem::Thought { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let stored = whole_parts(&fx, agent, PartKind::Thought).await;
    let stored = stored[0]["text"].as_str().unwrap_or_default();
    assert!(stored.ends_with(" cut …]"), "the stored thought is not cut");
    assert!(
        streamed == stored,
        "the streamed thought is {} bytes, the stored one {}",
        streamed.len(),
        stored.len()
    );
}

#[tokio::test]
async fn a_thought_of_escaped_characters_past_its_bound_streams_as_it_is_stored() {
    // JSON writes a newline in 2 bytes and U+0001 in 6: the first piece's 20,000 newlines
    // take 40,000 of the 65,536 bytes a stored thought keeps, which leaves room for 4,256 of
    // the second piece's 5,000. Counted by their own bytes, all 5,000 would fit.
    let fx = fixture(vec![vec![
        started("s1"),
        thought_start(),
        thought_text(&"\n".repeat(20_000)),
        thought_text(&"\u{1}".repeat(5_000)),
        thought_end(Some(2_000)),
        completed("s1", None),
    ]])
    .await;
    let (agent, items) = first_turn_on_the_hub(&fx).await;
    let streamed: String = items
        .iter()
        .filter_map(|item| match item {
            DeltaItem::Thought { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let stored = whole_parts(&fx, agent, PartKind::Thought).await;
    let stored = stored[0]["text"].as_str().unwrap_or_default();
    assert!(stored.ends_with(" cut …]"), "the stored thought is not cut");
    assert_eq!(streamed.matches('\u{1}').count(), 4_256);
    assert!(
        streamed == stored,
        "the streamed thought is {} bytes, the stored one {}",
        streamed.len(),
        stored.len()
    );
}

#[tokio::test]
async fn a_text_of_white_space_alone_streams_under_no_id() {
    let fx = fixture(vec![vec![
        started("s1"),
        text("\n"),
        call("toolu_1", ToolStatus::Completed),
        text(" "),
        text("Done."),
        completed("s1", None),
    ]])
    .await;
    let (agent, items) = first_turn_on_the_hub(&fx).await;
    let texts: Vec<(MessageId, &str)> = items
        .iter()
        .filter_map(|item| match item {
            DeltaItem::Text { id, text } => Some((*id, text.as_str())),
            _ => None,
        })
        .collect();
    let reply = id_of(&rows(&fx, agent).await, PartKind::Text);
    assert_eq!(
        texts,
        [(reply, " Done.")],
        "the white space before the call is no row's; the space after it streams with its text"
    );
    assert_eq!(
        fx.messages(agent).await,
        said(&[
            (Role::User, "hi"),
            (Role::Tool, "Bash: cargo test"),
            (Role::Assistant, " Done."),
        ])
    );
}

#[tokio::test]
async fn a_notice_goes_on_the_turn_s_stream_as_its_stored_row() {
    let fx = fixture(vec![]).await;
    let Ok(agent) = fx.svc.create_agent(fx.repo.id).await else {
        panic!("the agent was not made");
    };
    let mut drx = fx.deltas(agent.id);
    let (fence, sentence) = (MessageId::new(), "The branch moved.");
    let Ok(row) = fx
        .svc
        .append_notice(agent.id, fence, sentence, NoticeSeverity::Info, "sandbox")
        .await
    else {
        panic!("the notice was not stored");
    };
    let mut streamed = Vec::new();
    while let Ok(delta) = drx.try_recv() {
        streamed.push(delta);
    }
    let [delta] = streamed.as_slice() else {
        panic!("{} items on the stream, not one", streamed.len());
    };
    let DeltaItem::Part(part) = &delta.item else {
        panic!("the item on the stream is not a part");
    };
    let Ok(Some(whole)) = fx.store.get_message(agent.id, row.seq).await else {
        panic!("the notice did not read whole");
    };
    assert_eq!(delta.message_id, fence, "on the turn's own stream");
    assert_eq!(
        (part.id, part.kind, part.rev),
        (row.id, Some(PartKind::Notice), 0)
    );
    assert!(part.part.is_some() && part.part == whole.part);
}
