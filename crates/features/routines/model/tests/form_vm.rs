//! A routine's form: a new draft's defaults, an edit read back, the caps'
//! choices, the repository's first item, the app's own checks, How it's
//! done, the lines in place, odd text, and a draft's Debug.

use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::{AgentProgram, Effort, Repo, SourceControl};
use helmsmith_protocol::ids::{RepoId, RoutineId};
use helmsmith_protocol::intent::{CrewAs, FlowType, FlowTypeName, IntentKind};
use helmsmith_protocol::prompt_operation::CapSetting;
use helmsmith_protocol::routine::{ChangedBy, MissedRuns, Routine, RoutineField};
use helmsmith_routines_model::form_vm::{
    draft_of, how_items, keep_runs_items, new_draft, place_line, HowItem, When, LABEL_NEEDED_TEXT,
    PROMPT_NEEDED_TEXT, REPOSITORY_NEEDED_TEXT,
};
use helmsmith_routines_model::form_vm::{repository_items, AS_SEND_CHOOSES};

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

fn repo(path: &str, git: bool) -> Repo {
    Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: git.then(|| SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: t("2027-01-10T08:00:00Z"),
    }
}

fn routine_of(spec: serde_json::Value) -> Routine {
    Routine {
        id: RoutineId::new(),
        spec: serde_json::from_value(spec).unwrap_or_else(|e| panic!("{e}")),
        enabled: true,
        newer: false,
        next_due_at: None,
        changed_by: ChangedBy::App,
        changed_outside_app: false,
        last_run: None,
        runs_need_you: 0,
        created_at: t("2027-01-10T08:00:00Z"),
        updated_at: t("2027-01-10T08:00:00Z"),
        preset: None,
    }
}

#[test]
fn a_new_draft_has_the_defaults() {
    let draft = new_draft("America/New_York");
    assert_eq!(draft.flow_type, FlowType::Solo);
    assert_eq!(draft.when, When::OnDemand);
    assert_eq!(draft.zone, "America/New_York");
    assert_eq!(draft.missed, MissedRuns::Once);
    assert_eq!(draft.kind, IntentKind::Task);
    assert_eq!(draft.runs_a_day, CapSetting::Default);
    assert_eq!(draft.keep_runs, 5);
    assert_eq!(draft.edit_of, None);
}

#[test]
fn an_edit_reads_the_routine_back() {
    let shop = RepoId::new();
    let docs = RepoId::new();
    let routine = routine_of(serde_json::json!({
        "label": "Triage", "prompt": "Triage new issues",
        "repository": shop, "more_repositories": [docs], "kind": "bug",
        "program": "claude_code", "model": "opus", "effort": "high",
        "role": "reviewer", "runs_a_day": {"limit": 6}, "keep_runs": 7
    }));
    let draft = draft_of(&routine);
    assert_eq!(draft.edit_of, Some(routine.id));
    assert_eq!(draft.base, Some(routine.updated_at));
    let save = draft.to_save().unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        save.routine, routine.spec,
        "the whole routine, the role and 7 too"
    );
    assert_eq!(save.by, ChangedBy::App);
    let _ = (AgentProgram::ClaudeCode, Effort::High);
}

#[test]
fn keep_runs_off_the_list_is_kept() {
    assert_eq!(keep_runs_items(5), [0, 1, 2, 3, 5, 10, 20, 50]);
    assert_eq!(keep_runs_items(7), [0, 1, 2, 3, 5, 7, 10, 20, 50]);
}

#[test]
fn the_repository_s_first_item_is_as_send_chooses() {
    let shop = repo("/src/shop-api", true);
    let items = repository_items(None, std::slice::from_ref(&shop));
    assert_eq!(items[0], (None, AS_SEND_CHOOSES.to_owned()));
    assert_eq!(items[1].0, Some(shop.id));
    let theirs = helmsmith_operations_model::operation_form_vm::repository_items(None, &[shop]);
    assert_eq!(
        theirs[0].1,
        helmsmith_operations_model::operation_form_vm::REPOSITORY_DEFAULT_LABEL,
        "the operations keep their own first item"
    );
}

#[test]
fn blank_label_or_prompt_is_refused_by_the_app() {
    let mut draft = new_draft("UTC");
    draft.label = "   ".into();
    draft.prompt = "\n \t".into();
    let problems = draft.to_save().err().unwrap_or_default();
    let fields: Vec<_> = problems.iter().map(|p| (p.field, p.message)).collect();
    assert_eq!(
        fields,
        [
            (RoutineField::Label, LABEL_NEEDED_TEXT),
            (RoutineField::Prompt, PROMPT_NEEDED_TEXT)
        ]
    );
}

#[test]
fn a_schedule_without_a_repository_is_refused_by_the_app() {
    let mut draft = new_draft("UTC");
    draft.label = "Start of day".into();
    draft.prompt = "Plan the day".into();
    draft.when = When::Custom("0 9 * * 1-5".into());
    let problems = draft.to_save().err().unwrap_or_default();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].field, RoutineField::Repository);
    assert_eq!(problems[0].message, REPOSITORY_NEEDED_TEXT);
    draft.repository = Some(RepoId::new());
    let save = draft.to_save().unwrap_or_else(|e| panic!("{e:?}"));
    let schedule = save
        .routine
        .schedule
        .unwrap_or_else(|| panic!("a schedule"));
    assert_eq!(schedule.times, ["0 9 * * 1-5"]);
    assert_eq!(schedule.zone, "UTC");
}

#[test]
fn the_how_menu_greys_what_the_daemon_does_not_accept() {
    let solo = how_items(&[FlowTypeName::Solo]);
    let on: Vec<(HowItem, bool)> = solo.iter().map(|i| (i.item, i.enabled)).collect();
    assert_eq!(
        on,
        [
            (HowItem::Solo, true),
            (HowItem::CrewGoal, false),
            (HowItem::CrewMessage, false),
            (HowItem::Fleet, false)
        ]
    );
    assert_eq!(
        solo[1].reason,
        Some("Comes with the chief of staff's turns")
    );
    assert_eq!(solo[3].reason, Some("Comes when flows run in the app"));
    let crew = how_items(&[FlowTypeName::Solo, FlowTypeName::Crew]);
    assert!(crew[1].enabled && crew[2].enabled && !crew[3].enabled);
    assert_eq!((crew[1].label, crew[2].label), ("New goal", "Message"));
    assert_eq!(
        HowItem::CrewMessage.flow_type(),
        Some(FlowType::Crew {
            r#as: CrewAs::Message
        })
    );
}

#[test]
fn an_unknown_flow_type_is_never_sent() {
    let routine = routine_of(serde_json::json!({
        "label": "Night", "prompt": "x", "flow_type": {"type": "armada"}
    }));
    let draft = draft_of(&routine);
    let problems = draft.to_save().err().unwrap_or_default();
    assert!(problems.iter().any(|p| p.field == RoutineField::FlowType));
}

#[test]
fn the_place_line_follows_the_repository() {
    let git = repo("/src/shop-api", true);
    let plain = repo("/src/shop-docs", false);
    assert_eq!(
        place_line(Some(&git), 5).as_deref(),
        Some("Each run keeps a worktree until the worktree cleanup removes it. The last 5 runs stay open.")
    );
    assert_eq!(
        place_line(Some(&git), 1).as_deref(),
        Some("Each run keeps a worktree until the worktree cleanup removes it. The last run stays open.")
    );
    assert_eq!(
        place_line(Some(&git), 0).as_deref(),
        Some("Each run keeps a worktree until the worktree cleanup removes it. No run stays open.")
    );
    assert_eq!(
        place_line(Some(&plain), 5).as_deref(),
        Some("On a plain folder only the last run stays open: the next run resolves it first.")
    );
    assert_eq!(place_line(None, 5), None);
}

#[test]
fn odd_text_is_shown_on_one_line_and_saved_as_typed() {
    let label = format!("{}\u{200f}{}", "a".repeat(40), "b".repeat(39));
    let prompt = "Read {\"a\": 1}\nthen fmt.Println(\"{name}\")\r\n  and stop.  ";
    let mut draft = new_draft("UTC");
    draft.label = format!("  {label}\n");
    draft.prompt = prompt.to_owned();
    let save = draft.to_save().unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(save.routine.prompt, prompt, "byte for byte");
    assert_eq!(save.routine.label, label, "trimmed");
    let mut routine = routine_of(serde_json::json!({"label": "x", "prompt": "y"}));
    routine.spec.label = format!("Start\nof\u{200f}  day{}", "x".repeat(90));
    let row = helmsmith_routines_model::list_vm::shown_label(&routine.spec.label);
    assert!(!row.contains('\n') && row.chars().count() <= 80, "{row:?}");
}

#[test]
fn debug_prints_no_label_or_prompt() {
    let mut draft = new_draft("Pacific/Chatham");
    draft.label = "Start of day".into();
    draft.prompt = "private-prompt".into();
    let printed = format!("{draft:?}");
    for word in ["Start of day", "private-prompt", "Chatham"] {
        assert!(!printed.contains(word), "{printed}");
    }
}
