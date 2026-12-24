//! What a CLI's end brings into the chat, over the fake harness's scripted logs and a real
//! terminal service. Every value is made up.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use helmsmith_contracts::agent::{
    CliEntry, CliEntryKind, CliLog, HarnessError, HarnessEvent, PartEvent,
};
use helmsmith_contracts::secret::agent_env::AgentEnv;
use helmsmith_contracts::secret::Secret;
use helmsmith_kernel::mask::Masker;
use helmsmith_kernel::store::Store;
use helmsmith_limits_service::rows::limits::LimitRows;
use helmsmith_protocol::agent::{ChatMessage, Role};
use helmsmith_protocol::cli::{CliNotice, CUT, GAVE_UP, MOVED, REWOUND};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::limits::TurnUsage;
use helmsmith_protocol::parts::{Part, PartKind, ToolStatus};
use helmsmith_terminals_service::TerminalLimits;

use super::*;
use crate::cli::tests::World;
use crate::fixtures::parts::{bash, call};
use crate::fixtures::{t, TURN_TIMEOUT};
use crate::rows::cli::CliRows;
use crate::rows::messages::MessageRows;

fn entry(id: &str, kind: CliEntryKind) -> CliEntry {
    CliEntry {
        id: id.into(),
        session: "0b6c-session".into(),
        at: t("2027-01-01T14:10:00Z"),
        kind,
    }
}

fn prompt(id: &str, text: &str) -> CliEntry {
    entry(id, CliEntryKind::Prompt { text: text.into() })
}

fn reply(id: &str, text: &str) -> CliEntry {
    entry(
        id,
        CliEntryKind::Events(vec![
            HarnessEvent::TextBlockStarted,
            HarnessEvent::AssistantText { text: text.into() },
        ]),
    )
}

fn log_of(entries: Vec<CliEntry>) -> CliLog {
    CliLog {
        entries,
        ended_on: "0b6c-next".into(),
        usage: TurnUsage {
            input_tokens: 30,
            cache_read_tokens: 7,
            ..TurnUsage::default()
        },
    }
}

/// A prompt and its reply.
fn one_exchange() -> CliLog {
    log_of(vec![prompt("e-1", "fix the build"), reply("e-2", "fixed")])
}

/// Every row of the agent, in order.
async fn rows_of(store: &Store, id: AgentId) -> Vec<ChatMessage> {
    store.list_messages(id, 0, 10_000).await.unwrap()
}

/// The CLI rows of the agent, as role and text.
async fn imported(store: &Store, id: AgentId) -> Vec<(Role, String)> {
    rows_of(store, id)
        .await
        .into_iter()
        .filter(|row| row.from_cli)
        .map(|row| (row.role, row.text))
        .collect()
}

/// The CLI notices of the agent's rows, by kind.
async fn notices(store: &Store, id: AgentId) -> Vec<CliNotice> {
    rows_of(store, id)
        .await
        .into_iter()
        .filter_map(|row| match row.decoded_part() {
            Some(Ok(Part::Notice(notice))) => notice.meta.cli,
            _ => None,
        })
        .collect()
}

/// Opens the world's CLI with `log` scripted for its end: the terminal's id.
async fn opened_with(
    w: &World,
    logs: Vec<Result<CliLog, HarnessError>>,
) -> helmsmith_protocol::ids::TerminalId {
    w.script_launch();
    w.fx.harness.script_cli_log(logs);
    w.open().await.unwrap().id
}

#[tokio::test(flavor = "multi_thread")]
async fn every_way_cli_ends_brings_its_work_into_the_chat() {
    for case in ["closed", "by itself"] {
        let w = World::new().await;
        let mut rx = w.fx.live();
        let id = opened_with(&w, vec![Ok(one_exchange())]).await;
        match case {
            "closed" => w.terminals.close(w.agent.id, id).await.unwrap(),
            _ => {
                // The stand-in ends by itself at its marker.
                let attached = w.terminals.attach(w.agent.id, id).await.unwrap();
                attached
                    .input
                    .try_write(axum::body::Bytes::from_static(b"exit-marker\r"))
                    .unwrap();
                w.svc.inner.tasks.spawn(async move {
                    let _kept = attached;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                });
            }
        }
        w.until_free(w.agent.id).await;
        assert_eq!(
            imported(&w.fx.store, w.agent.id).await[1..],
            [
                (Role::User, "fix the build".to_owned()),
                (Role::Assistant, "fixed".to_owned())
            ],
            "{case}"
        );
        let agent = w.fx.agent(w.agent.id).await;
        assert_eq!(agent.in_cli, None, "{case}");
        assert_eq!(
            agent.harness_session_id.as_deref(),
            Some("0b6c-next"),
            "{case}"
        );
        assert_eq!(
            notices(&w.fx.store, w.agent.id).await.len(),
            1,
            "{case}: one divider"
        );
        // The rows come before the update that lets the agent go.
        let mut rows_seen = 0;
        let mut released = false;
        while let Ok(event) = rx.try_recv() {
            match event.kind {
                EventKind::MessageAppended(row) if row.from_cli => rows_seen += 1,
                EventKind::AgentUpdated(a) if a.id == w.agent.id && a.in_cli.is_none() => {
                    assert_eq!(rows_seen, 3, "{case}: an update before the rows");
                    released = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(released, "{case}: no update let the agent go");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detached_cli_ends_and_is_imported() {
    let mut w = World::new().await;
    w.terminals = helmsmith_terminals_service::TerminalService::new(
        helmsmith_terminals_service::TerminalConfig {
            shell: "/bin/sh".into(),
            env: Vec::new(),
            limits: TerminalLimits {
                detached_for: Duration::from_millis(200),
                ..TerminalLimits::default()
            },
            sidekick: None,
        },
    );
    opened_with(&w, vec![Ok(one_exchange())]).await;
    w.until_free(w.agent.id).await;
    assert_eq!(imported(&w.fx.store, w.agent.id).await.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_shutdown_leaves_the_mark() {
    let w = World::new().await;
    opened_with(&w, vec![Ok(one_exchange())]).await;
    w.terminals.shutdown().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        w.svc.in_cli(w.agent.id),
        "the slot was let go before the tasks' cancel"
    );
    assert!(w.fx.store.cli_mark(w.agent.id).await.unwrap().is_some());
    assert!(imported(&w.fx.store, w.agent.id).await.is_empty());
    w.fx.tasks.shutdown(Duration::from_secs(5)).await;
    assert!(!w.svc.in_cli(w.agent.id));
    assert!(
        w.fx.store.cli_mark(w.agent.id).await.unwrap().is_some(),
        "the mark stays"
    );
}

/// A mark of the world's agent, as an open leaves it, for the import's own tests.
async fn marked(w: &World) -> CliMark {
    let mark = CliMark {
        terminal: helmsmith_protocol::ids::TerminalId::new(),
        session: Some("0b6c-session".into()),
        progress: None,
        opened_at: t("2027-01-01T14:02:00Z"),
        folder: w.agent.worktree_path.clone(),
        config_dir: None,
        process: None,
    };
    w.fx.store.set_cli_mark(w.agent.id, &mark).await.unwrap();
    mark
}

/// A new agent with no session, marked as in a CLI opened on a session made at the open.
async fn marked_new(w: &World) -> (AgentId, CliMark) {
    let fresh = w.svc.create_agent(w.fx.repo.id).await.unwrap();
    let mark = CliMark {
        terminal: helmsmith_protocol::ids::TerminalId::new(),
        session: Some("0b6c-new".into()),
        progress: None,
        opened_at: t("2027-01-01T14:02:00Z"),
        folder: fresh.worktree_path.clone(),
        config_dir: None,
        process: None,
    };
    w.fx.store.set_cli_mark(fresh.id, &mark).await.unwrap();
    (fresh.id, mark)
}

/// Ends agent `id`'s CLI as a restart does, each retry after a millisecond.
async fn finish(w: &World, id: AgentId) {
    let held = w.svc.reserve_cli(id, "Mercury").unwrap();
    let svc = w.svc.clone();
    let ended = tokio::spawn(async move {
        svc.finish_cli_after(id, CliEnd::Restart, held, Duration::from_millis(1))
            .await;
    });
    tokio::time::timeout(TURN_TIMEOUT, ended)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_s_log_is_read_as_resumed_only_when_it_is_the_agent_s() {
    let w = World::new().await;
    let mark = marked(&w).await;
    import(&w, &mark).await.unwrap();
    let (fresh, mark) = marked_new(&w).await;
    w.svc
        .import_cli(fresh, &mark, Some(t("2027-01-01T14:31:00Z")))
        .await
        .unwrap();
    let existed: Vec<bool> =
        w.fx.harness
            .cli_log_requests()
            .iter()
            .map(|req| req.existed)
            .collect();
    assert_eq!(existed, [true, false]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_never_written_is_never_kept() {
    let w = World::new().await;
    let (fresh, _) = marked_new(&w).await;
    // Claude Code ended before it wrote the session (a folder not trusted, for one).
    w.fx.harness.script_cli_log(vec![Ok(CliLog::default())]);
    finish(&w, fresh).await;
    let agent = w.fx.agent(fresh).await;
    assert_eq!(agent.in_cli, None);
    assert_eq!(agent.harness_session_id, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_given_up_new_session_is_never_kept() {
    let w = World::new().await;
    let (fresh, _) = marked_new(&w).await;
    w.fx.harness.script_cli_log(
        (0..CLI_IMPORT_TRIES)
            .map(|_| Err(HarnessError::Failed("unreadable".into())))
            .collect(),
    );
    finish(&w, fresh).await;
    let agent = w.fx.agent(fresh).await;
    assert_eq!(agent.in_cli, None);
    assert_eq!(
        agent.harness_session_id, None,
        "a session not known to be there"
    );
}

async fn import(w: &World, mark: &CliMark) -> Result<ImportDone, ImportCut> {
    let mark =
        w.fx.store
            .cli_mark(w.agent.id)
            .await
            .unwrap()
            .unwrap_or_else(|| mark.clone());
    w.svc
        .import_cli(w.agent.id, &mark, Some(t("2027-01-01T14:31:00Z")))
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_run_twice_adds_nothing() {
    let w = World::new().await;
    let mark = marked(&w).await;
    w.fx.harness
        .script_cli_log(vec![Ok(one_exchange()), Ok(one_exchange())]);
    import(&w, &mark).await.unwrap();
    // As a retry would: the progress cleared, the log read again from its start.
    import(&w, &mark).await.unwrap();
    assert_eq!(
        imported(&w.fx.store, w.agent.id).await.len(),
        3,
        "one divider and two rows"
    );
    let progress =
        w.fx.store
            .cli_mark(w.agent.id)
            .await
            .unwrap()
            .unwrap()
            .progress;
    assert_eq!(progress.map(|p| p.entry).as_deref(), Some("e-2"));
}

/// While `refused`, the store turns down the row `id`'s insert.
async fn refuse_row(store: &Store, id: helmsmith_protocol::ids::MessageId, refused: bool) {
    let sql = if refused {
        // `id` is a row id the test made, never outside input.
        format!(
            "CREATE TRIGGER refuse_row BEFORE INSERT ON messages WHEN NEW.id = '{id}' \
             BEGIN SELECT RAISE(ABORT, 'refused for a test'); END"
        )
    } else {
        "DROP TRIGGER refuse_row".to_owned()
    };
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .execute(store.writer())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_cut_after_one_exchange_finishes_the_rest() {
    let w = World::new().await;
    let mark = marked(&w).await;
    let log = log_of(vec![
        prompt("e-1", "one"),
        reply("e-2", "first"),
        prompt("e-3", "two"),
        reply("e-4", "second"),
    ]);
    w.fx.harness.script_cli_log(vec![Ok(log.clone()), Ok(log)]);
    refuse_row(&w.fx.store, row_id(w.agent.id, "e-3#0"), true).await;
    assert!(import(&w, &mark).await.is_err());
    assert_eq!(imported(&w.fx.store, w.agent.id).await.len(), 3);
    let progress =
        w.fx.store
            .cli_mark(w.agent.id)
            .await
            .unwrap()
            .unwrap()
            .progress;
    assert_eq!(progress.map(|p| p.entry).as_deref(), Some("e-2"));
    refuse_row(&w.fx.store, row_id(w.agent.id, "e-3#0"), false).await;
    import(&w, &mark).await.unwrap();
    let texts: Vec<String> = imported(&w.fx.store, w.agent.id)
        .await
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    assert_eq!(texts[1..], ["one", "first", "two", "second"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_cut_inside_an_exchange_finishes_it_whole() {
    let w = World::new().await;
    let mark = marked(&w).await;
    // One exchange of 1 200 rows: a call begins in the first 500 and ends in the third.
    let mut entries = vec![prompt("e-0", "go")];
    entries.push(entry(
        "e-call",
        CliEntryKind::Events(vec![call("toolu_long", ToolStatus::InProgress)]),
    ));
    for n in 0..1_197 {
        entries.push(reply(&format!("e-r{n}"), &format!("line {n}")));
    }
    entries.push(entry(
        "e-done",
        CliEntryKind::Events(vec![call("toolu_long", ToolStatus::Completed)]),
    ));
    let log = log_of(entries);
    w.fx.harness.script_cli_log(vec![Ok(log.clone()), Ok(log)]);
    // A row of the second chunk of 500.
    refuse_row(&w.fx.store, row_id(w.agent.id, "e-r700#0"), true).await;
    assert!(import(&w, &mark).await.is_err());
    assert_eq!(
        w.fx.store
            .cli_mark(w.agent.id)
            .await
            .unwrap()
            .unwrap()
            .progress,
        None,
        "the progress moved before the exchange's last chunk"
    );
    refuse_row(&w.fx.store, row_id(w.agent.id, "e-r700#0"), false).await;
    import(&w, &mark).await.unwrap();
    let rows: Vec<ChatMessage> = rows_of(&w.fx.store, w.agent.id)
        .await
        .into_iter()
        .filter(|row| row.from_cli)
        .collect();
    assert_eq!(
        rows.len(),
        1 + 1 + 1 + 1_197,
        "the divider, the prompt, the call, the replies"
    );
    let calls: Vec<&ChatMessage> = rows
        .iter()
        .filter(|row| row.kind == Some(PartKind::ToolCall))
        .collect();
    assert_eq!(calls.len(), 1);
    match calls[0].decoded_part() {
        Some(Ok(Part::ToolCall(call))) => assert_eq!(call.status, ToolStatus::Completed),
        other => panic!("not a tool call: {:?}", other.map(|p| p.is_ok())),
    }
    let progress =
        w.fx.store
            .cli_mark(w.agent.id)
            .await
            .unwrap()
            .unwrap()
            .progress;
    assert_eq!(progress.map(|p| p.entry).as_deref(), Some("e-done"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rewind_a_compaction_a_move_and_a_cut_are_notices() {
    let w = World::new().await;
    let mark = marked(&w).await;
    let log = log_of(vec![
        entry("rewound#e-0", CliEntryKind::Rewound),
        prompt("e-1", "go"),
        entry("e-2", CliEntryKind::Compacted),
        entry("moved#x", CliEntryKind::Moved),
        entry("cut#e-1", CliEntryKind::Cut),
    ]);
    w.fx.harness.script_cli_log(vec![Ok(log.clone()), Ok(log)]);
    import(&w, &mark).await.unwrap();
    import(&w, &mark).await.unwrap();
    let kinds: Vec<CliNotice> = notices(&w.fx.store, w.agent.id).await;
    assert_eq!(
        kinds.len(),
        5,
        "each notice once, and one divider: {}",
        kinds.len()
    );
    assert!(matches!(kinds[0], CliNotice::Session { .. }));
    assert_eq!(
        kinds[1..],
        [
            CliNotice::Rewound,
            CliNotice::Compacted,
            CliNotice::Moved,
            CliNotice::Cut
        ]
    );
    let texts: Vec<String> = imported(&w.fx.store, w.agent.id)
        .await
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    for sentence in [REWOUND, MOVED, CUT] {
        assert!(texts.iter().any(|text| text == sentence), "{sentence}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_imported_secret_is_masked_everywhere() {
    let (log, _capturing) = helmsmith_kernel::test_log::Log::capture();
    let w = World::new().await;
    let env = AgentEnv::new(vec![("SHOP_TOKEN".into(), Secret::new("canary-secret"))]);
    w.svc
        .inner
        .maskers
        .keep(w.agent.id, Arc::new(Masker::new(&env)));
    let mut rx = w.fx.live();
    let mark = marked(&w).await;
    let mut out = bash("toolu_1", ToolStatus::Completed);
    out.title = "echo canary-secret".into();
    let secret_log = log_of(vec![
        prompt("e-1", "use canary-secret"),
        entry(
            "e-2",
            CliEntryKind::Events(vec![HarnessEvent::Part(PartEvent::ToolCall(Box::new(out)))]),
        ),
    ]);
    w.fx.harness.script_cli_log(vec![Ok(secret_log)]);
    import(&w, &mark).await.unwrap();
    let rows = rows_of(&w.fx.store, w.agent.id).await;
    let stored = serde_json::to_string(&rows).unwrap();
    assert!(
        !stored.contains("canary-secret"),
        "a stored row holds the secret"
    );
    assert!(stored.contains("[SHOP_TOKEN]"), "the mask is not there");
    while let Ok(event) = rx.try_recv() {
        let published = serde_json::to_string(&event).unwrap();
        assert!(
            !published.contains("canary-secret"),
            "the bus carried the secret"
        );
    }
    assert!(
        log.lines("canary-secret").is_empty(),
        "the log holds the secret"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_usage_is_counted_once_however_often_it_runs() {
    let w = World::new().await;
    let _ = marked(&w).await;
    w.fx.harness
        .script_cli_log(vec![Ok(one_exchange()), Ok(one_exchange())]);
    sqlx::query(
        "CREATE TRIGGER refuse_usage BEFORE INSERT ON run_usage \
         BEGIN SELECT RAISE(ABORT, 'refused for a test'); END",
    )
    .execute(w.fx.store.writer())
    .await
    .unwrap();
    assert!(w
        .svc
        .settle_cli(w.agent.id, Some(t("2027-01-01T14:31:00Z")))
        .await
        .is_err());
    assert!(
        w.fx.store.cli_mark(w.agent.id).await.unwrap().is_some(),
        "the mark stays"
    );
    sqlx::query("DROP TRIGGER refuse_usage")
        .execute(w.fx.store.writer())
        .await
        .unwrap();
    assert!(w
        .svc
        .settle_cli(w.agent.id, Some(t("2027-01-01T14:31:00Z")))
        .await
        .is_ok());
    let usage = w.fx.store.run_usage_rows().await.unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].usage.input_tokens, 30);
    assert_eq!(usage[0].usage.cost_usd, None);
    assert_eq!(
        usage[0].usage.counted_tokens(),
        30,
        "a cache read is not counted"
    );
    assert!(w.fx.store.cli_mark(w.agent.id).await.unwrap().is_none());
}

/// Every part event, folded: a new kind fails to build here until it is folded.
#[test]
fn every_part_event_is_folded() {
    let events = [
        PartEvent::ThoughtStarted,
        PartEvent::ThoughtText { text: "x".into() },
        PartEvent::ThinkingTokens { estimated: 1 },
        PartEvent::ThoughtEnded { duration_ms: None },
    ];
    for event in events {
        match &event {
            PartEvent::ThoughtStarted
            | PartEvent::ThoughtText { .. }
            | PartEvent::ThinkingTokens { .. }
            | PartEvent::ThoughtEnded { .. }
            | PartEvent::ToolCall(_)
            | PartEvent::Todo(_)
            | PartEvent::Plan(_)
            | PartEvent::Artifact(_) => {}
        }
    }
    let mut fold = ExchangeFold::new(AgentId::new());
    fold.push(prompt("e-1", "go"));
    fold.push(entry(
        "e-2",
        CliEntryKind::Events(vec![
            HarnessEvent::Part(PartEvent::ThoughtStarted),
            HarnessEvent::Part(PartEvent::ThoughtText { text: "hm".into() }),
            HarnessEvent::Part(PartEvent::ThoughtEnded {
                duration_ms: Some(5),
            }),
        ]),
    ));
    let done = fold.finish();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].rows[1].kind, PartKind::Thought);
}

/// Every harness event, folded: a new kind fails to build here until it is folded.
#[test]
fn every_harness_event_is_folded() {
    let kinds = |event: &HarnessEvent| match event {
        HarnessEvent::SessionStarted { .. }
        | HarnessEvent::TextBlockStarted
        | HarnessEvent::AssistantText { .. }
        | HarnessEvent::ToolUse { .. }
        | HarnessEvent::TurnCompleted { .. }
        | HarnessEvent::Failed { .. }
        | HarnessEvent::Usage(_)
        | HarnessEvent::RateLimit(_)
        | HarnessEvent::Refusal(_)
        | HarnessEvent::SignIn(_)
        | HarnessEvent::Stopped
        | HarnessEvent::OptionRefused
        | HarnessEvent::CallNotShown
        | HarnessEvent::Part(_) => {}
    };
    let mut fold = ExchangeFold::new(AgentId::new());
    let events = vec![
        HarnessEvent::SessionStarted {
            session_id: "s".into(),
        },
        HarnessEvent::ToolUse {
            name: "Bash".into(),
            summary: "ls".into(),
        },
        HarnessEvent::Usage(TurnUsage::default()),
        HarnessEvent::Stopped,
    ];
    events.iter().for_each(kinds);
    fold.push(prompt("e-1", "go"));
    fold.push(entry("e-2", CliEntryKind::Events(events)));
    let done = fold.finish();
    // The prompt and the tool's line; the rest make no row.
    assert_eq!(done[0].rows.len(), 2);
    assert_eq!(done[0].rows[1].text, "Bash: ls");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_masker_is_the_one_cli_opened_with() {
    struct Giving(AgentEnv);
    #[async_trait::async_trait]
    impl helmsmith_contracts::secret::agent_env::AgentEnvSource for Giving {
        async fn container_git(
            &self,
        ) -> Result<Option<helmsmith_contracts::secret::agent_env::GitCredential>, String> {
            Ok(None)
        }
        async fn container_git_host(&self) -> Option<String> {
            None
        }
        async fn agent_env(&self) -> Result<AgentEnv, String> {
            Ok(self.0.clone())
        }
    }
    let env = AgentEnv::new(vec![("NEW_TOKEN".into(), Secret::new("newer-canary"))]);
    let w = World::with_source(Some(Arc::new(Giving(env)))).await;
    // An older masker, kept by an earlier turn, knows nothing of the new secret.
    w.svc
        .inner
        .maskers
        .keep(w.agent.id, Arc::new(Masker::new(&AgentEnv::default())));
    let id = opened_with(
        &w,
        vec![Ok(log_of(vec![prompt("e-1", "print newer-canary")]))],
    )
    .await;
    w.terminals.close(w.agent.id, id).await.unwrap();
    w.until_free(w.agent.id).await;
    let stored = serde_json::to_string(&rows_of(&w.fx.store, w.agent.id).await).unwrap();
    assert!(!stored.contains("newer-canary"));
    assert!(stored.contains("[NEW_TOKEN]"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_that_keeps_failing_lets_the_agent_go() {
    let w = World::new().await;
    let mark = marked(&w).await;
    let held = w.svc.reserve_cli(w.agent.id, "Mercury").unwrap();
    w.fx.harness.script_cli_log(
        (0..CLI_IMPORT_TRIES)
            .map(|_| Err(HarnessError::Failed("unreadable".into())))
            .collect(),
    );
    let svc = w.svc.clone();
    let id = w.agent.id;
    let ended = tokio::spawn(async move {
        svc.finish_cli_after(id, CliEnd::Restart, held, Duration::from_millis(1))
            .await;
    });
    tokio::time::timeout(TURN_TIMEOUT, ended)
        .await
        .unwrap()
        .unwrap();
    assert!(!w.svc.in_cli(w.agent.id));
    let agent = w.fx.agent(w.agent.id).await;
    assert_eq!(agent.in_cli, None);
    assert_eq!(agent.harness_session_id.as_deref(), mark.session.as_deref());
    let texts: Vec<String> = imported(&w.fx.store, w.agent.id)
        .await
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    assert_eq!(texts, [GAVE_UP]);
    assert_eq!(
        w.fx.harness.cli_log_requests().len(),
        CLI_IMPORT_TRIES as usize
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_give_up_with_a_failing_store_writes_its_warning_when_the_store_is_back() {
    let w = World::new().await;
    let _ = marked(&w).await;
    let held = w.svc.reserve_cli(w.agent.id, "Mercury").unwrap();
    w.fx.harness.script_cli_log(
        (0..CLI_IMPORT_TRIES)
            .map(|_| Err(HarnessError::Failed("unreadable".into())))
            .collect(),
    );
    crate::rows::agents::refuse_agent_updates(&w.fx.store, true).await;
    w.svc
        .finish_cli_after(w.agent.id, CliEnd::Restart, held, Duration::from_millis(1))
        .await;
    assert!(!w.svc.in_cli(w.agent.id), "the agent is let go anyway");
    assert!(w.svc.inner.cli_owed.contains(w.agent.id));
    let sent = w.svc.send_message(w.agent.id, "hi".into()).await;
    assert!(sent.is_err(), "a turn ran before its warning");
    crate::rows::agents::refuse_agent_updates(&w.fx.store, false).await;
    w.fx.harness.push_turn(crate::fixtures::a_turn());
    let mut rx = w.fx.live();
    w.svc.send_message(w.agent.id, "hi".into()).await.unwrap();
    crate::fixtures::until_turn_ends(&mut rx, w.agent.id).await;
    let rows = rows_of(&w.fx.store, w.agent.id).await;
    let warning = rows.iter().position(|row| row.text == GAVE_UP);
    let message = rows.iter().position(|row| row.text == "hi");
    assert!(
        warning < message && warning.is_some(),
        "the warning before the message"
    );
    assert!(!w.svc.inner.cli_owed.contains(w.agent.id));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sign_in_is_checked_after_cli_ends() {
    let w = World::new().await;
    let checks = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&checks);
    w.svc.set_sign_in_check(Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    }));
    let id = opened_with(&w, vec![Ok(one_exchange())]).await;
    w.terminals.close(w.agent.id, id).await.unwrap();
    w.until_free(w.agent.id).await;
    let told = tokio::time::timeout(TURN_TIMEOUT, async {
        while checks.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(told.is_ok());
    assert_eq!(checks.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn marks_left_by_a_stop_are_imported_at_start() {
    let w = World::new().await;
    let _ = marked(&w).await;
    // The first read fails, so the import waits for its first retry.
    w.fx.harness.script_cli_log(vec![
        Err(HarnessError::Failed("not yet".into())),
        Ok(one_exchange()),
    ]);
    assert_eq!(w.svc.resume_cli_imports().await.unwrap(), 1);
    let refused = w
        .svc
        .send_message(w.agent.id, "hi".into())
        .await
        .unwrap_err();
    assert!(matches!(refused, ServiceError::InCli { .. }), "{refused:?}");
    let done = tokio::time::timeout(
        CLI_IMPORT_FIRST_RETRY + TURN_TIMEOUT,
        w.until_free(w.agent.id),
    )
    .await;
    assert!(done.is_ok(), "the import never ended");
    assert_eq!(imported(&w.fx.store, w.agent.id).await.len(), 3);
    w.fx.harness.push_turn(crate::fixtures::a_turn());
    w.svc.send_message(w.agent.id, "hi".into()).await.unwrap();
}
