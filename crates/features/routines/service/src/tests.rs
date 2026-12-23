//! The routines service over an in-memory store, a fake tick clock at
//! 2027-01-10T12:00Z and two repositories: shop-web, with source control,
//! and shop-docs, a plain folder. The store is opened before the clock is
//! paused, and `freeze()` is held for the whole test: SQLite answers from
//! its own thread, and a paused clock with nothing else to run would jump.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::store::{ts, Store};
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::agent::{Repo, SourceControl};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{RepoId, RoutineId, RoutineRunId};
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::prompt_operation::CapSetting;
use helmsmith_protocol::routine::{
    ChangedBy, CutWhy, NewRoutine, RoutineField, RoutineRun, RunReason, RunState, SaveRoutine,
    ScheduleCheckRequest, StartedBy, SCHEDULE_WEEK_STARTS_MAX,
};
use helmsmith_repositories_service::rows::repos::RepoRows;
use serde_json::{json, Value};

use crate::clock::FakeTickClock;
use crate::error::RoutineError;
use crate::rows::{insert_run_in, RoutineRows};
use crate::schedule::span::span_of;
use crate::service::{RoutineService, RoutinesConfig};

const START: &str = "2027-01-10T12:00:00Z";

struct Frozen {
    _release: std::sync::mpsc::Sender<()>,
}

/// Keeps the paused clock from jumping while SQLite answers from its own
/// thread.
fn freeze() -> Frozen {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || {
        let _ = rx.recv();
    });
    Frozen { _release: tx }
}

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

struct Setup {
    service: RoutineService,
    store: Store,
    bus: EventBus,
    clock: Arc<FakeTickClock>,
    web: RepoId,
    docs: RepoId,
    _frozen: Frozen,
}

async fn add_repo(store: &Store, name: &str, git: bool) -> RepoId {
    let repo = Repo {
        id: RepoId::new(),
        path: PathBuf::from(format!("/repos/{name}")),
        source_control: git.then(|| SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: t(START),
    };
    store.insert_repo(&repo).await.unwrap();
    repo.id
}

async fn setup() -> Setup {
    let store = Store::open_in_memory().await.unwrap();
    tokio::time::pause();
    let frozen = freeze();
    let clock = FakeTickClock::new(t(START));
    let web = add_repo(&store, "shop-web", true).await;
    let docs = add_repo(&store, "shop-docs", false).await;
    let bus = EventBus::new(1024);
    let service = RoutineService::open(RoutinesConfig {
        store: store.clone(),
        bus: bus.clone(),
        clock: clock.clone(),
    })
    .await
    .unwrap();
    Setup {
        service,
        store,
        bus,
        clock,
        web,
        docs,
        _frozen: frozen,
    }
}

fn routine(value: Value) -> NewRoutine {
    serde_json::from_value(value).unwrap()
}

fn on_demand(label: &str) -> NewRoutine {
    routine(json!({"label": label, "prompt": "Triage new issues"}))
}

/// Weekdays at 08:50 in `zone`, on `repo`.
fn weekdays(label: &str, zone: &str, repo: RepoId) -> NewRoutine {
    routine(json!({
        "label": label, "prompt": "Plan the day",
        "schedule": {"zone": zone, "times": ["50 8 * * 1-5"]},
        "repository": repo
    }))
}

fn api(routine: NewRoutine) -> SaveRoutine {
    SaveRoutine {
        routine,
        by: ChangedBy::Api,
    }
}

fn app(routine: NewRoutine) -> SaveRoutine {
    SaveRoutine {
        routine,
        by: ChangedBy::App,
    }
}

fn events(bus: &EventBus) -> Vec<EventKind> {
    bus.subscribe(Some(0))
        .unwrap()
        .backlog
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

fn changed(bus: &EventBus) -> usize {
    events(bus)
        .iter()
        .filter(|k| matches!(k, EventKind::RoutinesChanged {}))
        .count()
}

/// The refusal's field and sentence.
fn bad(result: Result<impl std::fmt::Debug, RoutineError>) -> (RoutineField, String) {
    match result {
        Err(RoutineError::Bad { field, message }) => (field, message),
        other => panic!("not a refusal: {other:?}"),
    }
}

async fn insert_raw(store: &Store, spec_json: &str) -> RoutineId {
    let id = RoutineId::new();
    sqlx::query(
        "INSERT INTO routines (id, spec_json, enabled, changed_by, created_at, updated_at) \
         VALUES (?, ?, 1, 'api', ?, ?)",
    )
    .bind(id.to_string())
    .bind(spec_json)
    .bind(ts(t(START)))
    .bind(ts(t(START)))
    .execute(store.writer())
    .await
    .unwrap();
    id
}

async fn spec_json_of(store: &Store, id: RoutineId) -> String {
    sqlx::query_scalar("SELECT spec_json FROM routines WHERE id = ?")
        .bind(id.to_string())
        .fetch_one(store.reader())
        .await
        .unwrap()
}

fn run(routine_id: RoutineId, state: RunState, reason: Option<RunReason>, at: &str) -> RoutineRun {
    RoutineRun {
        id: RoutineRunId::new(),
        routine_id,
        label: "Start of day".into(),
        flow_type: FlowTypeName::Solo,
        started_by: StartedBy::Person,
        automatic: false,
        state,
        due_at: Some(t(at)),
        started_at: None,
        first_missed: None,
        missed_count: 0,
        intent_id: None,
        flow_run_id: None,
        flow_revision: None,
        goal_id: None,
        message_id: None,
        record_count: 0,
        left_out: 0,
        reason_code: reason,
        reason: reason.map(|r| r.sentence().to_owned()),
        created_at: t(at),
        updated_at: t(at),
    }
}

async fn insert_run(store: &Store, run: &RoutineRun) {
    let mut tx = store.begin_write().await.unwrap();
    assert!(insert_run_in(&mut tx, run).await.unwrap());
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn a_routine_is_made_listed_and_kept() {
    let s = setup().await;
    let made = s
        .service
        .create(api(weekdays("Start of day", "america/new_york", s.web)))
        .await
        .unwrap();
    assert!(made.enabled);
    assert!(!made.newer);
    assert_eq!(made.next_due_at, Some(t("2027-01-11T13:50:00Z")));
    assert!(made.changed_outside_app);
    assert_eq!(
        made.spec.schedule.as_ref().map(|s| s.zone.as_str()),
        Some("America/New_York")
    );
    let listed = s.service.list().await.unwrap();
    assert_eq!(listed.flow_types, [FlowTypeName::Solo]);
    assert_eq!(listed.routines, [made]);
    assert_eq!(changed(&s.bus), 1);
}

#[tokio::test]
async fn labels_are_checked() {
    let s = setup().await;
    s.service
        .create(api(on_demand("Start of day")))
        .await
        .unwrap();
    for label in [String::new(), "x".repeat(81), "a\nb".to_owned()] {
        let (field, _) = bad(s.service.create(api(on_demand(&label))).await);
        assert_eq!(field, RoutineField::Label, "{label:?}");
    }
    let (field, message) = bad(s.service.create(api(on_demand("start of day"))).await);
    assert_eq!(field, RoutineField::Label);
    assert_eq!(message, "Another routine is called start of day.");
    s.service
        .create(api(on_demand(&"x".repeat(80))))
        .await
        .unwrap();
}

#[tokio::test]
async fn prompts_are_checked() {
    let s = setup().await;
    let with_prompt = |prompt: &str| routine(json!({"label": "Triage", "prompt": prompt}));
    for prompt in [
        String::new(),
        "  \n\t ".to_owned(),
        "x".repeat(32_769),
        "turn \u{202e}this".to_owned(),
        "Plan from {data.my_tickets}".to_owned(),
    ] {
        let (field, _) = bad(s.service.create(api(with_prompt(&prompt))).await);
        assert_eq!(field, RoutineField::Prompt, "{}", prompt.len());
    }
    let (_, message) = bad(s
        .service
        .create(api(with_prompt("Plan from {data.my_tickets}")))
        .await);
    assert_eq!(
        message,
        "The prompt names {data.my_tickets}, but this routine has no data reference called \
         my_tickets."
    );
    s.service
        .create(api(with_prompt(&"x".repeat(32_768))))
        .await
        .unwrap();
    s.service
        .create(api(routine(
            json!({"label": "Lines", "prompt": "one\r\ntwo\tthree"}),
        )))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_prompt_with_code_braces_is_kept() {
    let s = setup().await;
    let prompt = "Run fmt.Println(\"{name}\") and parse {\"a\": 1} at {now}, since {last_run}";
    let made = s
        .service
        .create(api(routine(json!({"label": "Code", "prompt": prompt}))))
        .await
        .unwrap();
    assert_eq!(made.spec.prompt, prompt);
    assert_eq!(
        s.service.list().await.unwrap().routines[0].spec.prompt,
        prompt
    );
}

#[tokio::test]
async fn only_solo_is_accepted() {
    let s = setup().await;
    let typed = |flow_type: Value| {
        routine(json!({"label": "Triage", "prompt": "x", "flow_type": flow_type}))
    };
    let cases = [
        (
            json!({"type": "crew"}),
            "This runtime runs routines Solo for now.",
        ),
        (
            json!({"type": "fleet", "flow_id": "upgrade-test-review"}),
            "Fleet routines need flows to run in the app first.",
        ),
        (
            json!({"type": "armada"}),
            "This runtime does not know that flow type.",
        ),
        (
            json!({"type": "crew", "as": "council"}),
            "This runtime does not know that flow type.",
        ),
    ];
    for (flow_type, sentence) in cases {
        let (field, message) = bad(s.service.create(api(typed(flow_type.clone()))).await);
        assert_eq!(field, RoutineField::FlowType, "{flow_type}");
        assert_eq!(message, sentence, "{flow_type}");
    }
    s.service
        .create(api(typed(json!({"type": "solo"}))))
        .await
        .unwrap();
    assert_eq!(s.service.accepted_flow_types(), [FlowTypeName::Solo]);
}

#[tokio::test]
async fn repositories_are_checked() {
    let s = setup().await;
    let scheduled = routine(json!({
        "label": "Nightly deps", "prompt": "x",
        "schedule": {"zone": "UTC", "times": ["0 2 * * *"]}
    }));
    let (field, message) = bad(s.service.create(api(scheduled)).await);
    assert_eq!(field, RoutineField::Repository);
    assert_eq!(message, "A scheduled routine needs a repository.");
    let unknown = weekdays("Nightly deps", "UTC", RepoId::new());
    let (field, message) = bad(s.service.create(api(unknown)).await);
    assert_eq!(field, RoutineField::Repository);
    assert_eq!(message, "This repository is not added to this runtime.");
    s.service
        .create(api(weekdays("Docs", "UTC", s.docs)))
        .await
        .unwrap();
    for more in [vec![s.docs], vec![s.web, s.web]] {
        let mut on_web = routine(json!({"label": "More", "prompt": "x"}));
        on_web.repository = Some(s.docs);
        on_web.more_repositories = more;
        let (field, _) = bad(s.service.create(api(on_web)).await);
        assert_eq!(field, RoutineField::MoreRepositories);
    }
    let mut fine = routine(json!({"label": "More", "prompt": "x"}));
    fine.repository = Some(s.docs);
    fine.more_repositories = vec![s.web];
    s.service.create(api(fine)).await.unwrap();
}

#[tokio::test]
async fn settings_are_checked() {
    let s = setup().await;
    let cases = [
        (json!({"model": "opus"}), RoutineField::Model),
        (json!({"effort": "high"}), RoutineField::Effort),
        (
            json!({"program": "claude_code", "model": "-bad"}),
            RoutineField::Model,
        ),
        (json!({"role": "reviewer"}), RoutineField::Role),
        (json!({"runs_a_day": {"limit": 0}}), RoutineField::RunsADay),
        (json!({"runs_a_day": {"limit": 51}}), RoutineField::RunsADay),
        (json!({"keep_runs": 51}), RoutineField::KeepRuns),
    ];
    for (extra, expected) in cases {
        let mut body = json!({"label": "Triage", "prompt": "x"});
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        let (field, message) = bad(s.service.create(api(routine(body))).await);
        assert_eq!(field, expected, "{extra}");
        if field == RoutineField::Role {
            assert_eq!(message, "Roles are not enforced yet.");
        }
    }
    s.service
        .create(api(routine(json!({
            "label": "Triage", "prompt": "x", "program": "claude_code", "model": "opus",
            "effort": "high", "runs_a_day": {"limit": 50}, "keep_runs": 50
        }))))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_bad_schedule_is_bad_schedule() {
    let s = setup().await;
    let mut every_ten = weekdays("Triage", "UTC", s.web);
    every_ten.schedule.as_mut().unwrap().times = vec!["*/10 * * * *".into()];
    match s.service.create(api(every_ten)).await {
        Err(RoutineError::BadSchedule(problem)) => {
            assert_eq!(problem.field, RoutineField::Times);
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_hundred_and_first_is_refused() {
    let s = setup().await;
    for n in 0..100 {
        s.service
            .create(api(on_demand(&format!("Routine {n}"))))
            .await
            .unwrap();
    }
    assert!(matches!(
        s.service.create(api(on_demand("Routine 100"))).await,
        Err(RoutineError::Full)
    ));
}

#[tokio::test]
async fn a_value_this_build_lacks_makes_a_row_newer() {
    let s = setup().await;
    let rows = [
        (
            r#"{"label":"Night","prompt":"x","program":"future_program"}"#,
            "program",
        ),
        (
            r#"{"label":"Night","prompt":"x","effort":"extreme"}"#,
            "effort",
        ),
    ];
    for (spec_json, key) in rows {
        let id = insert_raw(&s.store, spec_json).await;
        let listed = s.service.list().await.unwrap();
        let row = listed
            .routines
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("{key}: not listed"));
        assert!(row.newer, "{key}");
        assert_eq!(row.spec.program, None, "{key}");
        assert_eq!(row.spec.effort, None, "{key}");
        s.service.set_enabled(id, false).await.unwrap();
        s.service.set_enabled(id, true).await.unwrap();
        assert_eq!(spec_json_of(&s.store, id).await, spec_json, "{key}");
        let (field, _) = bad(s.service.create(api(on_demand("night"))).await);
        assert_eq!(field, RoutineField::Label, "{key}");
        s.service.delete(id).await.unwrap();
    }
}

#[tokio::test]
async fn a_schedule_this_build_cannot_read_makes_a_row_newer() {
    let s = setup().await;
    let zone = insert_raw(
        &s.store,
        r#"{"label":"Mars","prompt":"x","schedule":{"zone":"Mars/Olympus","times":["0 9 * * *"]}}"#,
    )
    .await;
    let line = insert_raw(
        &s.store,
        r#"{"label":"Second Monday","prompt":"x","schedule":{"zone":"UTC","times":["0 9 * * MON#2"]}}"#,
    )
    .await;
    let listed = s.service.list().await.unwrap();
    for id in [zone, line] {
        let row = listed.routines.iter().find(|r| r.id == id).unwrap();
        assert!(row.newer);
        assert_eq!(row.next_due_at, None);
    }
    s.service.set_enabled(zone, true).await.unwrap();
    assert_eq!(s.service.keeping_up(), 0);
}

#[tokio::test]
async fn an_edited_paused_routine_has_no_next_due_time() {
    let s = setup().await;
    let made = s
        .service
        .create(api(weekdays("Start of day", "UTC", s.web)))
        .await
        .unwrap();
    s.service.set_enabled(made.id, false).await.unwrap();
    s.service
        .update(made.id, api(weekdays("Start of the day", "UTC", s.web)))
        .await
        .unwrap();
    let listed = s.service.list().await.unwrap();
    assert_eq!(listed.routines[0].spec.label, "Start of the day");
    assert!(!listed.routines[0].enabled);
    assert_eq!(listed.routines[0].next_due_at, None);
}

#[tokio::test]
async fn a_page_before_another_routine_s_run_is_run_not_found() {
    let s = setup().await;
    let a = s.service.create(api(on_demand("A"))).await.unwrap();
    let b = s.service.create(api(on_demand("B"))).await.unwrap();
    insert_run(&s.store, &run(a.id, RunState::Failed, None, START)).await;
    let of_b = run(b.id, RunState::Failed, None, START);
    insert_run(&s.store, &of_b).await;
    for before in [of_b.id, RoutineRunId::new()] {
        assert!(matches!(
            s.service.runs(a.id, Some(before), 10).await,
            Err(RoutineError::RunNotFound)
        ));
    }
    assert!(matches!(
        s.service.runs(RoutineId::new(), None, 10).await,
        Err(RoutineError::NotFound)
    ));
}

#[tokio::test]
async fn a_reason_code_this_build_lacks_reads_as_none() {
    let s = setup().await;
    let made = s.service.create(api(on_demand("Triage"))).await.unwrap();
    let mut newer = run(made.id, RunState::NotRun, Some(RunReason::Late), START);
    newer.reason = Some("Over this month's budget.".into());
    insert_run(&s.store, &newer).await;
    sqlx::query("UPDATE routine_runs SET reason_code = 'over_budget' WHERE id = ?")
        .bind(newer.id.to_string())
        .execute(s.store.writer())
        .await
        .unwrap();
    let page = s.service.runs(made.id, None, 10).await.unwrap();
    assert_eq!(page.runs[0].reason_code, None);
    assert_eq!(
        page.runs[0].reason.as_deref(),
        Some("Over this month's budget.")
    );
    let listed = s.service.list().await.unwrap();
    let last = listed.routines[0].last_run.as_ref().unwrap();
    assert_eq!(last.reason_code, None);
    assert_eq!(listed.routines[0].runs_need_you, 1);
}

#[tokio::test]
async fn a_newer_routine_is_listed_and_kept_byte_for_byte() {
    let s = setup().await;
    let spec_json = r#"{"label":"Night","prompt":"x","flow_type":{"type":"armada","ships":3}}"#;
    a_newer_row_is_kept(&s, spec_json).await;
}

#[tokio::test]
async fn a_spec_with_a_key_this_build_lacks_is_newer() {
    let s = setup().await;
    let spec_json = r#"{"label":"Night","prompt":"x","flow_type":{"type":"solo"},"colour":"red"}"#;
    a_newer_row_is_kept(&s, spec_json).await;
}

async fn a_newer_row_is_kept(s: &Setup, spec_json: &str) {
    let id = insert_raw(&s.store, spec_json).await;
    let listed = s.service.list().await.unwrap();
    let row = listed.routines.iter().find(|r| r.id == id).unwrap();
    assert!(row.newer);
    assert_eq!(row.next_due_at, None);
    assert!(matches!(
        s.service.update(id, api(on_demand("Night"))).await,
        Err(RoutineError::Newer)
    ));
    let paused = s.service.set_enabled(id, false).await.unwrap();
    assert!(!paused.enabled && paused.newer);
    s.service.set_enabled(id, true).await.unwrap();
    assert_eq!(spec_json_of(&s.store, id).await, spec_json);
    s.service.delete(id).await.unwrap();
    assert!(s.service.list().await.unwrap().routines.is_empty());
}

#[tokio::test]
async fn an_unreadable_row_is_left_out_and_warned_once() {
    let s = setup().await;
    let (log, _capturing) = Log::capture();
    let id = insert_raw(&s.store, "[]").await;
    assert!(s.service.list().await.unwrap().routines.is_empty());
    assert!(s.service.list().await.unwrap().routines.is_empty());
    let warned = log.lines("routine");
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].contains(&id.to_string()));
    assert!(matches!(
        s.service.set_enabled(id, false).await,
        Err(RoutineError::NotFound)
    ));
    let enabled: i64 = sqlx::query_scalar("SELECT enabled FROM routines WHERE id = ?")
        .bind(id.to_string())
        .fetch_one(s.store.reader())
        .await
        .unwrap();
    assert_eq!(enabled, 0);
    s.service.delete(id).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM routines")
        .fetch_one(s.store.reader())
        .await
        .unwrap();
    assert_eq!(left, 0);
}

async fn considered_until(store: &Store, id: RoutineId) -> Option<String> {
    sqlx::query_scalar("SELECT considered_until FROM routines WHERE id = ?")
        .bind(id.to_string())
        .fetch_one(store.reader())
        .await
        .unwrap()
}

#[tokio::test]
async fn saving_and_resuming_start_from_now() {
    let s = setup().await;
    let made = s
        .service
        .create(api(weekdays("Start of day", "UTC", s.web)))
        .await
        .unwrap();
    assert_eq!(crate::clock::TickClock::wall(&*s.clock), t(START));
    assert_eq!(
        considered_until(&s.store, made.id).await,
        Some(ts(t(START)))
    );
    let paused = s.service.set_enabled(made.id, false).await.unwrap();
    assert_eq!(paused.next_due_at, None);
    tokio::time::advance(Duration::from_secs(3 * 24 * 3600)).await;
    let resumed = s.service.set_enabled(made.id, true).await.unwrap();
    assert_eq!(
        considered_until(&s.store, made.id).await,
        Some(ts(t("2027-01-13T12:00:00Z")))
    );
    assert_eq!(resumed.next_due_at, Some(t("2027-01-14T08:50:00Z")));
}

#[tokio::test]
async fn changed_outside_the_app_is_a_hint() {
    let s = setup().await;
    let made = s.service.create(api(on_demand("Triage"))).await.unwrap();
    assert!(made.changed_outside_app);
    tokio::time::advance(Duration::from_secs(60)).await;
    let by_app = s
        .service
        .update(made.id, app(on_demand("Triage")))
        .await
        .unwrap();
    assert!(!by_app.changed_outside_app);
    tokio::time::advance(Duration::from_secs(60)).await;
    let by_api = s
        .service
        .update(made.id, api(on_demand("Triage")))
        .await
        .unwrap();
    assert!(by_api.changed_outside_app);
    tokio::time::advance(Duration::from_secs(60)).await;
    s.service.seen(made.id).await.unwrap();
    assert!(!s.service.list().await.unwrap().routines[0].changed_outside_app);
}

#[tokio::test]
async fn runs_need_you_leaves_out_runs_not_built() {
    let s = setup().await;
    let made = s.service.create(api(on_demand("Triage"))).await.unwrap();
    let rows = [
        run(
            made.id,
            RunState::Failed,
            Some(RunReason::StoppedWhileStarting),
            START,
        ),
        run(made.id, RunState::NotRun, Some(RunReason::Late), START),
        run(
            made.id,
            RunState::NotRun,
            Some(RunReason::RunsNotBuilt),
            START,
        ),
        run(
            made.id,
            RunState::Missed,
            Some(RunReason::NotRunning),
            START,
        ),
    ];
    for row in &rows {
        insert_run(&s.store, row).await;
    }
    let need = |s: &Setup| {
        let service = s.service.clone();
        async move { service.list().await.unwrap().routines[0].runs_need_you }
    };
    // The failed, the late and the missed rows; never the one of a build that did
    // not run routines.
    assert_eq!(need(&s).await, 3);
    s.service.runs_seen(t(START)).await.unwrap();
    assert_eq!(need(&s).await, 0);
    s.service
        .runs_seen(t("2027-01-01T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(need(&s).await, 0);
    let seen_until: Option<String> =
        sqlx::query_scalar("SELECT runs_seen_until FROM routines WHERE id = ?")
            .bind(made.id.to_string())
            .fetch_one(s.store.reader())
            .await
            .unwrap();
    assert_eq!(seen_until, Some(ts(t(START))));
}

#[tokio::test]
async fn history_pages_newest_first() {
    let s = setup().await;
    let made = s.service.create(api(on_demand("Triage"))).await.unwrap();
    let mut ids = Vec::new();
    for n in 0..7 {
        let row = run(
            made.id,
            RunState::Failed,
            None,
            &format!("2027-01-10T12:0{n}:00Z"),
        );
        ids.push(row.id);
        insert_run(&s.store, &row).await;
    }
    ids.reverse();
    let first = s.service.runs(made.id, None, 3).await.unwrap();
    let got: Vec<_> = first.runs.iter().map(|r| r.id).collect();
    assert_eq!(got, ids[..3]);
    assert!(first.more);
    let second = s.service.runs(made.id, Some(ids[2]), 3).await.unwrap();
    let got: Vec<_> = second.runs.iter().map(|r| r.id).collect();
    assert_eq!(got, ids[3..6]);
    assert!(second.more);
    let last = s.service.runs(made.id, Some(ids[5]), 3).await.unwrap();
    assert_eq!(last.runs.len(), 1);
    assert!(!last.more);
}

#[tokio::test]
async fn deleting_ends_a_held_run() {
    let s = setup().await;
    let made = s.service.create(api(on_demand("Triage"))).await.unwrap();
    let held = run(made.id, RunState::Held, None, START);
    insert_run(&s.store, &held).await;
    s.service.delete(made.id).await.unwrap();
    let ended: Vec<RoutineRun> = events(&s.bus)
        .into_iter()
        .filter_map(|k| match k {
            EventKind::RoutineRunUpdated(run) => Some(*run),
            _ => None,
        })
        .collect();
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].id, held.id);
    assert_eq!(ended[0].state, RunState::NotRun);
    assert_eq!(ended[0].reason_code, Some(RunReason::RoutineDeleted));
    assert_eq!(ended[0].reason.as_deref(), Some("the routine was deleted"));
    assert!(matches!(
        events(&s.bus).last(),
        Some(EventKind::RoutinesChanged {})
    ));
    let page = s.service.runs(made.id, None, 10).await.unwrap();
    assert_eq!(page.runs.len(), 1);
    assert_eq!(page.runs[0].state, RunState::NotRun);
    assert!(s.service.list().await.unwrap().routines.is_empty());
}

#[tokio::test]
async fn keeping_up_counts_scheduled_enabled_routines_and_held_runs() {
    let s = setup().await;
    s.service
        .create(api(weekdays("One", "UTC", s.web)))
        .await
        .unwrap();
    s.service
        .create(api(weekdays("Two", "UTC", s.web)))
        .await
        .unwrap();
    let paused = s
        .service
        .create(api(weekdays("Three", "UTC", s.web)))
        .await
        .unwrap();
    s.service.set_enabled(paused.id, false).await.unwrap();
    let demand = s.service.create(api(on_demand("Four"))).await.unwrap();
    insert_raw(
        &s.store,
        r#"{"label":"Five","prompt":"x","flow_type":{"type":"armada"},"schedule":{"zone":"UTC","times":["0 9 * * *"]}}"#,
    )
    .await;
    insert_run(&s.store, &run(demand.id, RunState::Held, None, START)).await;
    // A save recomputes the count from the rows.
    s.service.seen(demand.id).await.unwrap();
    assert_eq!(s.service.keeping_up(), 3);
}

#[tokio::test]
async fn keeping_up_leaves_out_routines_that_can_never_start() {
    let s = setup().await;
    s.service
        .create(api(weekdays("Runs", "UTC", s.web)))
        .await
        .unwrap();
    // Its repository removed: every due time would be not run.
    s.service
        .create(api(weekdays("Gone", "UTC", s.docs)))
        .await
        .unwrap();
    sqlx::query("DELETE FROM repos WHERE id = ?")
        .bind(s.docs.to_string())
        .execute(s.store.writer())
        .await
        .unwrap();
    // A flow type this build does not run Solo (a later build's row).
    insert_raw(
        &s.store,
        &format!(
            r#"{{"label":"Crew","prompt":"x","flow_type":{{"type":"crew","as":"goal"}},"schedule":{{"zone":"UTC","times":["0 9 * * *"]}},"repository":"{}"}}"#,
            s.web
        ),
    )
    .await;
    let on_demand = s.service.create(api(on_demand("Recount"))).await.unwrap();
    s.service.seen(on_demand.id).await.unwrap();
    assert_eq!(s.service.keeping_up(), 1);
}

#[tokio::test]
async fn checking_a_schedule_counts_the_other_routines() {
    let s = setup().await;
    let mut hourly = weekdays("Hourly", "UTC", s.web);
    hourly.schedule.as_mut().unwrap().times = vec!["0 * * * *".into()];
    let made = s.service.create(api(hourly)).await.unwrap();
    let request = |routine: Option<RoutineId>| ScheduleCheckRequest {
        schedule: serde_json::from_value(json!({"zone": "UTC", "times": ["*/30 * * * *"]}))
            .unwrap(),
        runs_a_day: CapSetting::NoLimit,
        app_zone: None,
        routine,
    };
    let with_others = s.service.check_schedule(request(None)).await.unwrap();
    assert!(with_others
        .warnings
        .iter()
        .any(|w| w.message.contains("72 runs a day")));
    let editing = s
        .service
        .check_schedule(request(Some(made.id)))
        .await
        .unwrap();
    assert!(editing.warnings.is_empty(), "{:?}", editing.warnings);
}

#[tokio::test]
async fn no_label_prompt_or_zone_in_logs() {
    let s = setup().await;
    let (log, _capturing) = Log::capture();
    let marked = || {
        routine(json!({
            "label": "Start of day POISON-L", "prompt": "Plan POISON-P",
            "schedule": {"zone": "America/New_York", "times": ["50 8 * * 1-5"]},
            "repository": s.web
        }))
    };
    let made = s.service.create(api(marked())).await.unwrap();
    s.service.update(made.id, app(marked())).await.unwrap();
    s.service.set_enabled(made.id, false).await.unwrap();
    let _ = s.service.create(api(marked())).await;
    let mut mars = marked();
    mars.label = "Mars".into();
    mars.schedule.as_mut().unwrap().zone = "Mars/POISON-Z".into();
    let _ = s.service.create(api(mars)).await;
    let _ = s
        .service
        .check_schedule(ScheduleCheckRequest {
            schedule: serde_json::from_value(
                json!({"zone": "Mars/POISON-Z", "times": ["POISON-T"]}),
            )
            .unwrap(),
            runs_a_day: Default::default(),
            app_zone: Some("America/POISON-A".into()),
            routine: None,
        })
        .await;
    let stored = RoutineRows::routine(&s.store, made.id)
        .await
        .unwrap()
        .unwrap();
    let shown = format!("{stored:?} {:?}", marked());
    assert!(!shown.contains("POISON"), "{shown}");
    s.service.delete(made.id).await.unwrap();
    assert!(s.service.list().await.unwrap().routines.is_empty());
    let text = log.lines("").join("\n");
    for marker in ["POISON", "America/"] {
        assert!(!text.contains(marker), "{text}");
    }
}

/// Sets run `id`'s state, reason and `updated_at` as an ending writes them.
async fn end_run(
    store: &Store,
    id: RoutineRunId,
    state: RunState,
    reason: RunReason,
    at: DateTime<Utc>,
) {
    sqlx::query(
        "UPDATE routine_runs SET state = ?, reason_code = ?, reason = ?, updated_at = ? \
         WHERE id = ?",
    )
    .bind(enum_text(&state))
    .bind(enum_text(&reason))
    .bind(reason.sentence())
    .bind(ts(at))
    .bind(id.to_string())
    .execute(store.writer())
    .await
    .unwrap();
}

/// `value`'s name on the wire, as the rows keep it.
fn enum_text<T: serde::Serialize>(value: &T) -> String {
    match serde_json::to_value(value).unwrap() {
        Value::String(text) => text,
        other => panic!("not a plain name: {other}"),
    }
}

#[tokio::test]
async fn the_list_says_when_it_was_read() {
    let s = setup().await;
    let year_on = t("2028-01-10T12:00:00Z");
    s.clock.set_wall(year_on);
    s.service.create(api(on_demand("Triage"))).await.unwrap();
    assert_eq!(s.service.list().await.unwrap().read_at, year_on);
}

#[tokio::test]
async fn a_run_that_changes_after_the_read_still_counts() {
    let s = setup().await;
    let made = s.service.create(api(on_demand("Triage"))).await.unwrap();
    let shown = run(
        made.id,
        RunState::Failed,
        Some(RunReason::IntentNotMade),
        START,
    );
    insert_run(&s.store, &shown).await;
    let held = run(made.id, RunState::Held, None, START);
    insert_run(&s.store, &held).await;
    let read = s.service.list().await.unwrap();
    assert_eq!(
        read.routines[0].runs_need_you, 1,
        "the failed run; a held run needs no one yet"
    );
    let a_minute_on = read.read_at + chrono::TimeDelta::minutes(1);
    s.clock.set_wall(a_minute_on);
    end_run(
        &s.store,
        held.id,
        RunState::NotRun,
        RunReason::HeldTooLong,
        a_minute_on,
    )
    .await;
    s.service.runs_seen(read.read_at).await.unwrap();
    let again = s.service.list().await.unwrap();
    assert_eq!(
        again.routines[0].runs_need_you, 1,
        "the run shown is cleared; the one that ended after the look still counts"
    );
}

#[tokio::test]
async fn a_run_that_ended_after_a_newer_one_is_cleared_by_read_at() {
    let s = setup().await;
    let made = s.service.create(api(on_demand("Triage"))).await.unwrap();
    let r1 = run(made.id, RunState::Held, None, "2027-01-11T08:00:00Z");
    let mut r2 = run(
        made.id,
        RunState::Failed,
        Some(RunReason::IntentNotMade),
        "2027-01-11T09:00:00Z",
    );
    r2.updated_at = t("2027-01-11T09:05:00Z");
    insert_run(&s.store, &r1).await;
    insert_run(&s.store, &r2).await;
    end_run(
        &s.store,
        r1.id,
        RunState::NotRun,
        RunReason::HeldTooLong,
        t("2027-01-11T20:00:00Z"),
    )
    .await;
    s.clock.set_wall(t("2027-01-11T20:05:00Z"));
    let read = s.service.list().await.unwrap();
    assert_eq!(read.routines[0].runs_need_you, 2);
    assert_eq!(read.read_at, t("2027-01-11T20:05:00Z"));
    s.service.runs_seen(read.read_at).await.unwrap();
    assert_eq!(s.service.list().await.unwrap().routines[0].runs_need_you, 0);
}

#[tokio::test]
async fn the_preset_is_the_daemon_s_reading() {
    use helmsmith_protocol::routine::{ClockTime, SchedulePreset};
    let s = setup().await;
    let scheduled = |label: &str, times: Value| {
        routine(json!({
            "label": label, "prompt": "Plan the day",
            "schedule": {"zone": "UTC", "times": times},
            "repository": s.web
        }))
    };
    let weekdays = s
        .service
        .create(api(scheduled("Start of day", json!(["0 9 * * MON-FRI"]))))
        .await
        .unwrap();
    let half_hours = s
        .service
        .create(api(scheduled("Nightly deps", json!(["*/30 * * * *"]))))
        .await
        .unwrap();
    let unrelated = s
        .service
        .create(api(scheduled(
            "Triage",
            json!(["0 9 * * 1", "30 17 15 * *"]),
        )))
        .await
        .unwrap();
    let on_demand = s.service.create(api(on_demand("Review"))).await.unwrap();
    let listed = s.service.list().await.unwrap();
    let preset = |id: RoutineId| {
        listed
            .routines
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.preset.clone())
    };
    assert_eq!(
        preset(weekdays.id),
        Some(SchedulePreset::Weekdays {
            at: ClockTime { hour: 9, minute: 0 }
        })
    );
    assert_eq!(preset(half_hours.id), None);
    assert_eq!(preset(unrelated.id), None);
    assert_eq!(preset(on_demand.id), None);
}

/// A routine's intent is a Solo intent: a document kind (design, plan)
/// would make a document intent, which its place may refuse. Refused at
/// save, made or replaced.
#[tokio::test]
async fn a_document_kind_is_refused() {
    let s = setup().await;
    for kind in ["design", "plan"] {
        let mut made = routine(json!({"label": "Design it", "prompt": "x"}));
        made.kind = serde_json::from_value(json!(kind)).unwrap();
        let (field, _) = bad(s.service.create(api(made)).await);
        assert_eq!(field, RoutineField::Kind, "{kind}");
    }
    let kept = s
        .service
        .create(api(routine(json!({"label": "Fine", "prompt": "x"}))))
        .await
        .unwrap();
    let mut changed = routine(json!({"label": "Fine", "prompt": "x"}));
    changed.kind = serde_json::from_value(json!("design")).unwrap();
    let (field, _) = bad(s.service.update(kept.id, api(changed)).await);
    assert_eq!(field, RoutineField::Kind);
}

// ---------------------------------------------------------------------------
// A range's schedule

/// The week from Sunday 10 January 2027, by New York's midnights.
fn week_starts() -> Vec<DateTime<Utc>> {
    (0..8)
        .map(|d| t("2027-01-10T05:00:00Z") + chrono::TimeDelta::days(d))
        .collect()
}

/// What [`two_routines`] made.
struct TwoRoutines {
    start_of_day: RoutineId,
    by_hand: RoutineRunId,
    skipped: RoutineRunId,
    missed: RoutineRunId,
}

/// "Start of day", weekdays at 08:50 in New York, with a run by hand at
/// 09:00Z and a skipped run at 10:00Z on Sunday; and "Nightly deps", paused,
/// with a row of its 06:00Z and 07:00Z times missed that Sunday.
async fn two_routines(s: &Setup) -> TwoRoutines {
    let start_of_day = s
        .service
        .create(app(weekdays("Start of day", "America/New_York", s.web)))
        .await
        .unwrap()
        .id;
    let mut nightly = weekdays("Nightly deps", "UTC", s.web);
    nightly.schedule.as_mut().unwrap().times = vec!["0 6,7 * * *".into()];
    let nightly = s.service.create(app(nightly)).await.unwrap().id;
    s.service.set_enabled(nightly, false).await.unwrap();

    let mut by_hand = run(
        start_of_day,
        RunState::Started,
        None,
        "2027-01-10T09:00:00Z",
    );
    by_hand.started_at = by_hand.due_at;
    let mut skipped = run(
        start_of_day,
        RunState::Skipped,
        Some(RunReason::LastRunWorking),
        "2027-01-10T10:00:00Z",
    );
    skipped.started_by = StartedBy::Schedule;
    skipped.automatic = true;
    let mut missed = run(
        nightly,
        RunState::Missed,
        Some(RunReason::NotRunning),
        "2027-01-10T07:00:00Z",
    );
    missed.started_by = StartedBy::Schedule;
    missed.automatic = true;
    missed.first_missed = Some(t("2027-01-10T06:00:00Z"));
    missed.missed_count = 2;
    missed.created_at = t("2027-01-10T07:30:00Z");
    for r in [&by_hand, &skipped, &missed] {
        insert_run(&s.store, r).await;
    }
    TwoRoutines {
        start_of_day,
        by_hand: by_hand.id,
        skipped: skipped.id,
        missed: missed.id,
    }
}

#[tokio::test]
async fn the_span_holds_due_times_runs_missed_times_and_days() {
    let s = setup().await;
    let made = two_routines(&s).await;
    let span = s.service.schedule_span(week_starts()).await.unwrap();
    assert_eq!(span.starts, week_starts());
    assert_eq!(span.due.len(), 1);
    assert_eq!(span.due[0].routine, made.start_of_day);
    let weekdays: Vec<_> = (11..=15)
        .map(|d| t(&format!("2027-01-{d}T13:50:00Z")))
        .collect();
    assert_eq!(span.due[0].at, weekdays);
    let runs: Vec<_> = span.runs.iter().map(|r| r.id).collect();
    assert_eq!(runs, [made.missed, made.by_hand, made.skipped]);
    let missed: Vec<_> = span.missed.iter().map(|m| m.at).collect();
    assert_eq!(
        missed,
        [t("2027-01-10T06:00:00Z"), t("2027-01-10T07:00:00Z")]
    );
    let sunday = &span.days[0].counts;
    assert_eq!(
        (sunday.ran, sunday.skipped, sunday.missed, sunday.due),
        (1, 1, 2, 0)
    );
    assert_eq!(span.days.len(), 7);
    assert!(span.days[1..6].iter().all(|d| d.counts.due == 1));
    assert_eq!(span.cut, None);
}

#[tokio::test]
async fn the_days_hold_counts_only() {
    let s = setup().await;
    two_routines(&s).await;
    let span = s.service.schedule_span(week_starts()).await.unwrap();
    let days = s.service.schedule_days(week_starts()).await.unwrap();
    assert_eq!(days.starts, week_starts());
    assert_eq!(days.days.len(), 7);
    assert_eq!(days.days, span.days);
    assert_eq!(days.cut, None);
}

#[tokio::test]
async fn the_span_holds_no_prompt_or_path() {
    let s = setup().await;
    let mut secret = weekdays("Start of day", "America/New_York", s.web);
    secret.prompt = "private-prompt".into();
    let made = s.service.create(app(secret)).await.unwrap();
    let by_hand = run(made.id, RunState::Started, None, "2027-01-10T09:00:00Z");
    insert_run(&s.store, &by_hand).await;
    let span = s.service.schedule_span(week_starts()).await.unwrap();
    let text = serde_json::to_string(&span).unwrap();
    assert!(text.contains("2027-01-11T13:50:00Z"), "{text}");
    assert!(text.contains(&by_hand.id.to_string()), "{text}");
    for secret in ["private-prompt", "/repos/shop-web"] {
        assert!(!text.contains(secret), "{text}");
    }
}

#[tokio::test]
async fn a_read_past_its_deadline_is_refused() {
    let s = setup().await;
    two_routines(&s).await;
    let read_by = tokio::time::Instant::now() + Duration::from_secs(2);
    tokio::time::advance(Duration::from_secs(3)).await;
    let answer = s
        .service
        .schedule_within(
            week_starts(),
            SCHEDULE_WEEK_STARTS_MAX,
            read_by,
            None,
            span_of,
        )
        .await;
    assert!(
        matches!(answer, Err(RoutineError::ScheduleReadSlow)),
        "{answer:?}"
    );
}

#[tokio::test]
async fn a_read_within_its_deadline_answers() {
    let s = setup().await;
    two_routines(&s).await;
    let read_by = tokio::time::Instant::now() + Duration::from_secs(2);
    let span = s
        .service
        .schedule_within(
            week_starts(),
            SCHEDULE_WEEK_STARTS_MAX,
            read_by,
            None,
            span_of,
        )
        .await
        .unwrap();
    assert_eq!(span.due.iter().map(|d| d.at.len()).sum::<usize>(), 5);
    assert_eq!(span.cut, None);
}

#[tokio::test]
async fn a_walk_past_its_deadline_is_cut_late() {
    let s = setup().await;
    let made = two_routines(&s).await;
    let now = tokio::time::Instant::now();
    tokio::time::advance(Duration::from_secs(2)).await;
    let span = s
        .service
        .schedule_within(
            week_starts(),
            SCHEDULE_WEEK_STARTS_MAX,
            now + Duration::from_secs(10),
            Some(now + Duration::from_secs(1)),
            span_of,
        )
        .await
        .unwrap();
    let cut = span.cut.unwrap();
    // The first time walked is the missed row's first.
    assert_eq!((cut.at, cut.why), (t("2027-01-10T06:00:00Z"), CutWhy::Late));
    assert!(span.due.is_empty());
    assert!(!span.runs.iter().any(|r| r.id == made.by_hand));
    assert!(span.days.iter().all(|d| !d.complete));
}

#[tokio::test]
async fn bad_starts_are_refused_with_the_route_s_sentence() {
    let s = setup().await;
    let one = vec![t("2027-01-10T05:00:00Z")];
    let refused = s.service.schedule_span(one.clone()).await;
    assert!(
        matches!(refused, Err(RoutineError::BadStarts(m)) if m == "the week's times need 2 to 9 day starts"),
        "{refused:?}"
    );
    let refused = s.service.schedule_days(one).await;
    assert!(
        matches!(refused, Err(RoutineError::BadStarts(m)) if m == "the month's counts need 2 to 43 day starts"),
        "{refused:?}"
    );
}
