use helmsmith_protocol::intent::FlowType;
use helmsmith_protocol::routine::MissedRuns;

use super::*;

#[test]
fn a_spec_this_build_reads_is_not_newer() {
    let (spec, newer) = read_spec(
        r#"{"label":"Triage","prompt":"x","schedule":{"zone":"UTC","times":["0 9 * * *"]}}"#,
    )
    .unwrap();
    assert!(!newer);
    assert_eq!(spec.label, "Triage");
}

#[test]
fn a_key_that_does_not_read_takes_its_default() {
    let (spec, newer) = read_spec(
        r#"{"label":"Night","prompt":"x","program":"future_program","keep_runs":7,
            "schedule":{"zone":"UTC","times":["0 9 * * *"],"missed":"twice"}}"#,
    )
    .unwrap();
    assert!(newer);
    assert_eq!(spec.program, None);
    assert_eq!(spec.keep_runs, 7);
    let schedule = spec.schedule.unwrap();
    assert_eq!(schedule.times, ["0 9 * * *"]);
    assert_eq!(schedule.missed, MissedRuns::Once);
}

#[test]
fn a_spec_without_a_label_and_a_prompt_does_not_read() {
    for json in [
        "[]",
        "{}",
        r#"{"label":"x"}"#,
        r#"{"label":1,"prompt":"x"}"#,
        "not json",
    ] {
        assert!(read_spec(json).is_none(), "{json}");
    }
}

#[test]
fn an_unknown_flow_type_or_an_unreadable_schedule_is_newer() {
    let (spec, newer) =
        read_spec(r#"{"label":"Night","prompt":"x","flow_type":{"type":"armada"}}"#).unwrap();
    assert!(newer);
    assert_eq!(spec.flow_type, FlowType::Unknown);
    let (_, newer) = read_spec(
        r#"{"label":"Night","prompt":"x","schedule":{"zone":"Mars/Olympus","times":["0 9 * * *"]}}"#,
    )
    .unwrap();
    assert!(newer);
}

// ---------------------------------------------------------------------------
// The runs' counts and reads

mod runs {
    use std::path::PathBuf;

    use chrono::{DateTime, TimeDelta, Utc};
    use helmsmith_agents_service::fixtures::{agent_with_no_set, intent_in};
    use helmsmith_agents_service::rows::agents::AgentRows;
    use helmsmith_intents_service::rows::intents::IntentRows;
    use helmsmith_kernel::store::{ts, Store};
    use helmsmith_protocol::agent::{Repo, SourceControl};
    use helmsmith_protocol::ids::{IntentId, RepoId, RoutineId, RoutineRunId};
    use helmsmith_protocol::intent::{
        Content, FlowTypeName, IntentKind, IntentState, IntentVersion, VersionAuthor,
    };
    use helmsmith_protocol::routine::{RoutineRun, RunReason, RunState, StartedBy};
    use helmsmith_repositories_service::rows::repos::RepoRows;

    use super::super::*;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2027-01-11T13:50:00Z")
            .unwrap_or_else(|e| panic!("{e}"))
            .with_timezone(&Utc)
    }

    struct World {
        store: Store,
        repo: Repo,
        routine: RoutineId,
    }

    /// A store with shop-web and one routine, on demand, enabled.
    async fn world() -> World {
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("opens: {e}"));
        let repo = Repo {
            id: RepoId::new(),
            path: PathBuf::from("/repos/shop-web"),
            source_control: Some(SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: now(),
        };
        store
            .insert_repo(&repo)
            .await
            .unwrap_or_else(|e| panic!("adds the repository: {e}"));
        let routine = routine_row(&store, true, r#"{"label":"Start of day","prompt":"x"}"#).await;
        World {
            store,
            repo,
            routine,
        }
    }

    async fn routine_row(store: &Store, enabled: bool, spec: &str) -> RoutineId {
        let id = RoutineId::new();
        sqlx::query(
            "INSERT INTO routines (id, spec_json, enabled, changed_by, created_at, updated_at) \
             VALUES (?, ?, ?, 'app', ?, ?)",
        )
        .bind(id.to_string())
        .bind(spec)
        .bind(i64::from(enabled))
        .bind(ts(now()))
        .bind(ts(now()))
        .execute(store.writer())
        .await
        .unwrap_or_else(|e| panic!("writes the routine: {e}"));
        id
    }

    fn run(routine: RoutineId, state: RunState, automatic: bool) -> RoutineRun {
        RoutineRun {
            id: RoutineRunId::new(),
            routine_id: routine,
            label: "Start of day".into(),
            flow_type: FlowTypeName::Solo,
            started_by: if automatic {
                StartedBy::Schedule
            } else {
                StartedBy::Person
            },
            automatic,
            state,
            due_at: automatic.then(now),
            started_at: matches!(
                state,
                RunState::Starting | RunState::Started | RunState::Failed
            )
            .then(now),
            first_missed: None,
            missed_count: 0,
            intent_id: None,
            flow_run_id: None,
            flow_revision: None,
            goal_id: None,
            message_id: None,
            record_count: 0,
            left_out: 0,
            reason_code: None,
            reason: None,
            created_at: now(),
            updated_at: now(),
        }
    }

    /// Writes `run`, its due time made unique.
    async fn insert(w: &World, mut run: RoutineRun) -> RoutineRun {
        static NEXT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);
        if run.automatic {
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            run.due_at = Some(now() - TimeDelta::seconds(n));
        }
        let mut conn = w
            .store
            .writer()
            .acquire()
            .await
            .unwrap_or_else(|e| panic!("a connection: {e}"));
        assert!(insert_run_in(&mut conn, &run)
            .await
            .unwrap_or_else(|e| panic!("writes the run: {e}")));
        run
    }

    /// An intent of the world's repository in `state`, with an agent when `agent` (closed
    /// when `closed`).
    async fn intent(w: &World, state: IntentState, agent: bool, closed: bool) -> IntentId {
        let mut made = intent_in(w.repo.id, &format!("i-{}", IntentId::new()), state, false);
        if agent {
            let mut row = agent_with_no_set(&w.repo, PathBuf::from("/wt/x"));
            row.intent_id = Some(made.id);
            w.store
                .insert_agent(&row)
                .await
                .unwrap_or_else(|e| panic!("writes the agent: {e}"));
            if closed {
                w.store
                    .close_agent(row.id, now())
                    .await
                    .unwrap_or_else(|e| panic!("closes the agent: {e}"));
            }
            made.agent_id = Some(row.id);
        }
        let version = IntentVersion {
            intent_id: made.id,
            version: 1,
            author: VersionAuthor::Seed,
            content: Content {
                title: "t".into(),
                kind: IntentKind::Task,
                current_behavior: String::new(),
                questions: vec![],
                preconditions: vec![],
                criteria: vec![],
                stories: vec![],
                depends_on: vec![],
            },
            at: now(),
        };
        w.store
            .insert_intent(&made, &version)
            .await
            .unwrap_or_else(|e| panic!("writes the intent: {e}"));
        made.id
    }

    async fn started_with(w: &World, state: IntentState, agent: bool, closed: bool) -> RoutineRun {
        let mut r = run(w.routine, RunState::Started, true);
        r.intent_id = Some(intent(w, state, agent, closed).await);
        insert(w, r).await
    }

    #[tokio::test]
    async fn counted_states_are_counted_by_started_at() {
        let w = world().await;
        for state in [RunState::Starting, RunState::Started, RunState::Failed] {
            insert(&w, run(w.routine, state, true)).await;
        }
        for state in [
            RunState::Held,
            RunState::Skipped,
            RunState::NotRun,
            RunState::Missed,
        ] {
            insert(&w, run(w.routine, state, true)).await;
        }
        let mut old = run(w.routine, RunState::Started, true);
        old.started_at = Some(now() - TimeDelta::hours(25));
        insert(&w, old).await;
        insert(&w, run(w.routine, RunState::Started, false)).await;
        let since = now() - TimeDelta::hours(24);
        assert_eq!(
            w.store.started_since(Some(w.routine), since).await.ok(),
            Some(4)
        );
        assert_eq!(w.store.started_since(None, since).await.ok(), Some(4));
        assert_eq!(
            w.store
                .started_since(Some(RoutineId::new()), since)
                .await
                .ok(),
            Some(0)
        );
    }

    #[tokio::test]
    async fn the_counted_states_are_the_ones_started_since_counts() {
        let w = world().await;
        let states = [
            RunState::Starting,
            RunState::Held,
            RunState::Started,
            RunState::Skipped,
            RunState::NotRun,
            RunState::Missed,
            RunState::Failed,
        ];
        for state in states {
            let mut r = run(w.routine, state, true);
            r.started_at = Some(now());
            insert(&w, r).await;
        }
        let counted = states.into_iter().filter(|s| counts_toward_caps(*s));
        let since = now() - TimeDelta::hours(24);
        assert_eq!(
            w.store.started_since(None, since).await.ok(),
            Some(u32::try_from(counted.count()).unwrap_or(u32::MAX))
        );
    }

    #[tokio::test]
    async fn only_automatic_starting_runs_fill_the_slot() {
        let w = world().await;
        insert(&w, run(w.routine, RunState::Starting, true)).await;
        insert(&w, run(w.routine, RunState::Starting, false)).await;
        assert_eq!(w.store.automatic_starting().await.ok(), Some(1));
        let started = started_with(&w, IntentState::Sent, true, false).await;
        let read = w
            .store
            .automatic_started_intents(now() - TimeDelta::hours(24))
            .await
            .unwrap_or_default();
        assert_eq!(read, started.intent_id.into_iter().collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn live_runs_are_the_newest_live_and_the_last_started() {
        let w = world().await;
        let mut older = run(w.routine, RunState::Started, true);
        older.created_at = now() - TimeDelta::hours(2);
        older.started_at = Some(now() - TimeDelta::hours(2));
        older.intent_id = Some(intent(&w, IntentState::Sent, true, false).await);
        let older = insert(&w, older).await;
        let mut held = run(w.routine, RunState::Held, true);
        held.created_at = now() - TimeDelta::hours(1);
        let held = insert(&w, held).await;
        insert(&w, run(w.routine, RunState::NotRun, true)).await;
        let live = w
            .store
            .live_runs(w.routine, None)
            .await
            .unwrap_or_else(|e| panic!("reads: {e}"));
        assert_eq!(live.newest.map(|r| r.id), Some(held.id));
        assert_eq!(live.last_started.map(|r| r.id), Some(older.id));
        let live = w
            .store
            .live_runs(w.routine, Some(held.id))
            .await
            .unwrap_or_else(|e| panic!("reads: {e}"));
        assert_eq!(
            live.newest.map(|r| r.id),
            Some(older.id),
            "the held one left out"
        );
    }

    #[tokio::test]
    async fn runs_past_keep_the_newest() {
        let w = world().await;
        let mut made = Vec::new();
        for n in 0..7 {
            let mut r = run(w.routine, RunState::Started, true);
            r.started_at = Some(now() - TimeDelta::hours(7 - n));
            r.intent_id = Some(intent(&w, IntentState::Sent, true, false).await);
            made.push(insert(&w, r).await);
        }
        let mut resolved = run(w.routine, RunState::Started, true);
        resolved.started_at = Some(now() - TimeDelta::hours(20));
        resolved.intent_id = Some(intent(&w, IntentState::Resolved, true, false).await);
        insert(&w, resolved).await;
        let mut closed = run(w.routine, RunState::Started, true);
        closed.started_at = Some(now() - TimeDelta::hours(21));
        closed.intent_id = Some(intent(&w, IntentState::Sent, true, true).await);
        insert(&w, closed).await;
        let newest = made[6].id;
        let past = w
            .store
            .runs_past(w.routine, 5, newest)
            .await
            .unwrap_or_else(|e| panic!("reads: {e}"));
        let ids: Vec<_> = past.iter().map(|r| r.id).collect();
        assert_eq!(
            ids,
            vec![made[1].id, made[0].id],
            "the oldest two, newest first"
        );
        let past = w
            .store
            .runs_past(w.routine, 0, newest)
            .await
            .unwrap_or_else(|e| panic!("reads: {e}"));
        assert_eq!(past.len(), 6);
        assert!(
            past.iter().all(|r| r.id != newest),
            "the run just started stays"
        );
    }

    #[tokio::test]
    async fn started_runs_are_read_by_their_intent_s_state() {
        let w = world().await;
        let queued = started_with(&w, IntentState::Queued, false, false).await;
        let mut by_hand = run(w.routine, RunState::Started, false);
        by_hand.intent_id = Some(intent(&w, IntentState::Queued, false, false).await);
        let by_hand = insert(&w, by_hand).await;
        let unsent = started_with(&w, IntentState::Complete, false, false).await;
        let dropped = started_with(&w, IntentState::Resolved, false, false).await;
        let ended = started_with(&w, IntentState::Resolved, true, false).await;
        started_with(&w, IntentState::Sent, true, false).await;
        let ids = |runs: Vec<RoutineRun>| {
            let mut ids: Vec<_> = runs.into_iter().map(|r| r.id).collect();
            ids.sort_by_key(|id| id.to_string());
            ids
        };
        let mut both = vec![queued.id, by_hand.id];
        both.sort_by_key(|id| id.to_string());
        assert_eq!(
            ids(w.store.started_and_queued(true).await.unwrap_or_default()),
            vec![queued.id]
        );
        assert_eq!(
            ids(w.store.started_and_queued(false).await.unwrap_or_default()),
            both
        );
        assert_eq!(
            ids(w.store.started_and_unsent().await.unwrap_or_default()),
            vec![unsent.id]
        );
        let dropped_read = ids(w.store.started_and_dropped().await.unwrap_or_default());
        assert_eq!(dropped_read, vec![dropped.id]);
        assert!(
            !dropped_read.contains(&ended.id),
            "an agent was made for it"
        );
    }

    #[tokio::test]
    async fn a_held_run_is_claimed_once() {
        let w = world().await;
        let held = insert(&w, run(w.routine, RunState::Held, true)).await;
        let mut conn = w
            .store
            .writer()
            .acquire()
            .await
            .unwrap_or_else(|e| panic!("a connection: {e}"));
        assert_eq!(
            claim_held_in(&mut conn, held.id, now()).await.ok(),
            Some(true)
        );
        assert_eq!(
            claim_held_in(&mut conn, held.id, now()).await.ok(),
            Some(false)
        );
        drop(conn);
        let rows = w.store.held_runs().await.unwrap_or_default();
        assert!(rows.is_empty());
    }

    #[tokio::test]
    async fn a_held_run_of_a_paused_or_newer_routine_is_never_claimed() {
        let w = world().await;
        let paused = routine_row(&w.store, false, r#"{"label":"Nightly deps","prompt":"x"}"#).await;
        let newer = routine_row(
            &w.store,
            true,
            r#"{"label":"Triage","prompt":"x","flow_type":{"type":"armada"}}"#,
        )
        .await;
        for routine in [paused, newer] {
            let held = insert(&w, run(routine, RunState::Held, true)).await;
            let mut conn = w
                .store
                .writer()
                .acquire()
                .await
                .unwrap_or_else(|e| panic!("a connection: {e}"));
            assert_eq!(
                claim_held_in(&mut conn, held.id, now()).await.ok(),
                Some(false)
            );
        }
        assert_eq!(w.store.held_runs().await.unwrap_or_default().len(), 2);
    }

    #[tokio::test]
    async fn a_conditional_update_loses_to_a_change() {
        let w = world().await;
        let mut gone = insert(&w, run(w.routine, RunState::NotRun, true)).await;
        gone.state = RunState::Started;
        gone.reason_code = Some(RunReason::Cancelled);
        let mut conn = w
            .store
            .writer()
            .acquire()
            .await
            .unwrap_or_else(|e| panic!("a connection: {e}"));
        assert_eq!(
            update_run_from_in(&mut conn, &gone, RunState::Started)
                .await
                .ok(),
            Some(false)
        );
        drop(conn);
        let page = w
            .store
            .runs_of(w.routine, None, 10)
            .await
            .unwrap_or_default()
            .unwrap_or_else(|| panic!("a page"));
        assert_eq!(page.runs[0].state, RunState::NotRun, "nothing was written");
    }

    async fn seen_until(w: &World, at: DateTime<Utc>) {
        sqlx::query("UPDATE routines SET runs_seen_until = ? WHERE id = ?")
            .bind(ts(at))
            .bind(w.routine.to_string())
            .execute(w.store.writer())
            .await
            .unwrap_or_else(|e| panic!("writes: {e}"));
    }

    #[tokio::test]
    async fn runs_need_you_counts_missed_and_skips_behind_an_answer() {
        let w = world().await;
        insert(&w, run(w.routine, RunState::Missed, true)).await;
        let mut behind = run(w.routine, RunState::Skipped, true);
        behind.reason_code = Some(RunReason::LastRunWaiting);
        insert(&w, behind).await;
        let mut working = run(w.routine, RunState::Skipped, true);
        working.reason_code = Some(RunReason::LastRunWorking);
        insert(&w, working).await;
        let mut not_built = run(w.routine, RunState::NotRun, true);
        not_built.reason_code = Some(RunReason::RunsNotBuilt);
        insert(&w, not_built).await;
        let counts = w.store.runs_need_you().await.unwrap_or_default();
        assert_eq!(counts.get(&w.routine), Some(&2));
    }

    #[tokio::test]
    async fn runs_need_you_leaves_out_the_person_s_own_acts() {
        let w = world().await;
        for reason in [
            RunReason::Cancelled,
            RunReason::RoutinePaused,
            RunReason::RoutineChanged,
            RunReason::RoutineDeleted,
        ] {
            let mut own = run(w.routine, RunState::NotRun, false);
            own.reason_code = Some(reason);
            insert(&w, own).await;
        }
        assert_eq!(
            w.store
                .runs_need_you()
                .await
                .unwrap_or_default()
                .get(&w.routine),
            None
        );
        // A held row made before History was opened that ends after it counts.
        let mut ended = run(w.routine, RunState::NotRun, true);
        ended.reason_code = Some(RunReason::HeldTooLong);
        ended.created_at = now() - TimeDelta::hours(3);
        ended.updated_at = now();
        insert(&w, ended).await;
        seen_until(&w, now() - TimeDelta::hours(1)).await;
        assert_eq!(
            w.store
                .runs_need_you()
                .await
                .unwrap_or_default()
                .get(&w.routine),
            Some(&1)
        );
    }
}
