//! A daemon's prompt-based operations and the caps' defaults through the
//! client, against the real `smithagentsd` started as the tree's helpers
//! start one: a packed WebAssembly fixture installed under a manifest of this
//! test's (it declares no operation, and one monitor), and a person's own
//! operation over its resource `items` made, read, changed, called, set on
//! the monitor and deleted; a refusal a client meets, with its code.
//!
//! Nothing reaches the network: the fixture's address is `fixture.invalid`
//! and its plugin stays off. The one operation called starts an agent of the
//! stand-in program in a plain folder.

mod common;

use std::fs;
use std::io;
use std::path::Path;

use smithagents_client::{ClientError, SpawnOptions};
use smithagents_core::agent::AddSourceControl;
use smithagents_core::prompt_operation::{
    CallState, CallTarget, CapSetting, NewPromptOperation, OnAlert, OperationAppliesTo,
    OperationCallsQuery, OperationCaps, OperationOutcome, OperationScope, OperationTarget,
};
use smithagents_plugins_tool::pack_fixtures_once;

use common::{chmod, daemon_bin, ensure_ready, fake_claude, no_agy_or_codex, TestHome};

/// The packed wasm fixture's entry file.
const FIXTURE_ENTRY: &str = "smithagents_plugin_fixture_wasm.wasm";

/// The monitor the fixture's manifest declares, as the daemon names it.
const DECLARED: &str = "fixture-wasm:many-items";

/// Installs the packed wasm fixture as `fixture-wasm` in `home`'s
/// `plugins/` directory, under a manifest of contract 2 with the resource
/// `items` and one monitor over it, `many-items`, a count that alerts at
/// 1000. An installed plugin starts disabled, and so does its monitor.
fn install_the_fixture(home: &Path) -> io::Result<()> {
    let dir = home.join("plugins").join("fixture-wasm");
    fs::create_dir_all(&dir)?;
    chmod(home, 0o700);
    chmod(&home.join("plugins"), 0o755);
    let wasm = dir.join(FIXTURE_ENTRY);
    fs::copy(
        pack_fixtures_once()
            .dir
            .join("fixture-wasm")
            .join(FIXTURE_ENTRY),
        &wasm,
    )?;
    chmod(&wasm, 0o644);
    let manifest = dir.join("plugin.toml");
    fs::write(
        &manifest,
        format!(
            "id = \"fixture-wasm\"\nname = \"Fixture\"\nversion = \"0.1.0\"\ncontract = 2\n\
             host = \"wasm\"\nentry = \"{FIXTURE_ENTRY}\"\nhosts = [\"fixture.invalid\"]\n\
             [[settings]]\nkey = \"url\"\nlabel = \"Address\"\nkind = \"text\"\nrequired = true\n\
             [[resources]]\nkind = \"items\"\nlabel = \"Items\"\ninterval_secs = 3600\n\
             [[monitors]]\nid = \"many-items\"\nlabel = \"Many items\"\nresource = \"items\"\n\
             kind = \"count\"\nalert_at = 1000\n"
        ),
    )?;
    chmod(&manifest, 0o644);
    chmod(&dir, 0o755);
    Ok(())
}

/// A home with the fixture installed.
fn home_with_the_fixture() -> TestHome {
    let home = TestHome::new();
    fs::create_dir_all(home.path()).unwrap_or_else(|e| panic!("the home was not made: {e}"));
    install_the_fixture(home.path())
        .unwrap_or_else(|e| panic!("the fixture was not installed: {e}"));
    home
}

/// The daemon's start: every stand-in flag.
fn options(home: &Path) -> SpawnOptions {
    let mut args = vec!["--claude-bin".into(), fake_claude().into()];
    args.extend(no_agy_or_codex(home));
    SpawnOptions {
        args,
        env: Vec::new(),
    }
}

/// Whether `err` is the daemon's answer `status` with `code`.
fn answered(err: &ClientError, status: u16, code: &str) -> bool {
    matches!(err, ClientError::Api { status: s, code: c, .. } if *s == status && c == code)
}

/// A person's dataset operation over the fixture's `items`.
fn sweep() -> NewPromptOperation {
    NewPromptOperation {
        label: "Sweep".into(),
        applies_to: OperationAppliesTo {
            target: OperationTarget::Resource {
                plugin_id: "fixture-wasm".into(),
                resource: "items".into(),
            },
            scope: OperationScope::Dataset,
        },
        prompt: "Sort these {count} items.".into(),
        outcome: OperationOutcome::Chat,
        repository: None,
        program: None,
        model: None,
        effort: None,
        record_cap: CapSetting::Default,
    }
}

#[tokio::test]
async fn a_persons_operation_is_made_read_changed_and_deleted_through_the_client() {
    let home = home_with_the_fixture();
    let client = ensure_ready(&home, daemon_bin(), &options(home.path())).await;
    let log = || home.log();
    let made = client
        .create_prompt_operation(&sweep())
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    let read = client
        .prompt_operation(&made.id)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(read, made);
    let listed = client
        .prompt_operations()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(listed, std::slice::from_ref(&made));
    let sort = NewPromptOperation {
        label: "Sort".into(),
        ..sweep()
    };
    let changed = client
        .update_prompt_operation(&made.id, &sort)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(changed.label, "Sort");
    let row_member = NewPromptOperation {
        prompt: "{row.title}".into(),
        ..sweep()
    };
    let bad = client
        .create_prompt_operation(&row_member)
        .await
        .err()
        .unwrap_or_else(|| panic!("a dataset operation naming a row's member was made"));
    assert!(answered(&bad, 400, "invalid_operation"), "{bad:?}");
    let caps = client
        .operation_caps()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        caps,
        OperationCaps {
            record_cap: Some(2000),
            run_cap: Some(5)
        }
    );
    let caps = OperationCaps {
        record_cap: None,
        run_cap: Some(3),
    };
    assert_eq!(
        client
            .set_operation_caps(&caps)
            .await
            .unwrap_or_else(|e| panic!("{e}")),
        caps
    );
    let calls = client
        .operation_calls(&OperationCallsQuery::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(calls.is_empty());
    client
        .delete_prompt_operation(&made.id)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let gone = client
        .prompt_operation(&made.id)
        .await
        .err()
        .unwrap_or_else(|| panic!("the deleted operation is still read"));
    assert!(answered(&gone, 404, "operation_not_found"), "{gone:?}");
}

// A preview, then the call itself, waited for as an agent's making is, in a plain folder added
// to the daemon. The plugin is off and has listed nothing, so its view holds no record; the
// agent is the stand-in's.
#[tokio::test]
async fn an_operation_is_previewed_and_called_through_the_client() {
    let home = home_with_the_fixture();
    let client = ensure_ready(&home, daemon_bin(), &options(home.path())).await;
    let log = || home.log();
    let scratch = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let folder = scratch.path().join("folder");
    fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("the folder was not made: {e}"));
    let repo = client
        .add_repo(&folder, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    let op = client
        .create_prompt_operation(&sweep())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let view = CallTarget::View {
        plugin_id: "fixture-wasm".into(),
        resource: "items".into(),
        q: None,
        sort: None,
        filter: None,
        parent: None,
    };
    let preview = client
        .preview_prompt_operation(&op.id, &view, Some(repo.id))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert_eq!(
        (preview.operation_id.as_str(), preview.repository),
        (op.id.as_str(), repo.id)
    );
    assert_eq!((preview.records, preview.left_out), (0, 0));
    assert!(
        preview.message.starts_with("Sort these 0 items."),
        "{}",
        preview.message
    );
    // The preview started nothing.
    assert!(client
        .operation_calls(&OperationCallsQuery::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"))
        .is_empty());
    let call = client
        .call_prompt_operation(&op.id, &view, Some(repo.id))
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert_eq!(
        (call.operation_id.as_str(), call.state, call.record_count),
        (op.id.as_str(), CallState::Started, 0)
    );
    let agent = call
        .agent_id
        .unwrap_or_else(|| panic!("the call names no agent"));
    let calls = client
        .operation_calls(&OperationCallsQuery::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(calls, vec![call]);
    let agents = client
        .list_agents(false)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(agents.iter().any(|a| a.id == agent), "{agents:?}");
    let refused = client
        .preview_prompt_operation("no-such-operation", &view, Some(repo.id))
        .await
        .err()
        .unwrap_or_else(|| panic!("an operation that does not exist was previewed"));
    assert!(
        answered(&refused, 404, "operation_not_found"),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_monitor_s_operation_is_set_read_and_taken_off_through_the_client() {
    let home = home_with_the_fixture();
    let client = ensure_ready(&home, daemon_bin(), &options(home.path())).await;
    let log = || home.log();
    let op = client
        .create_prompt_operation(&sweep())
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    let on = OnAlert {
        operation_id: op.id.clone(),
        run_cap: CapSetting::Limit(2),
    };
    let set = client
        .set_monitor_on_alert(DECLARED, &on)
        .await
        .unwrap_or_else(|e| panic!("{e}; daemon log:\n{}", log()));
    assert_eq!(set.monitor_id, DECLARED);
    assert_eq!((set.on_alert.clone(), set.runs_last_day), (on.clone(), 0));
    let read = client
        .monitor_on_alert(DECLARED)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(read, Some(set.clone()));
    let all = client
        .monitor_follow_ups()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(all, vec![set]);
    let refused = client
        .delete_prompt_operation(&op.id)
        .await
        .err()
        .unwrap_or_else(|| panic!("an operation a monitor runs was deleted"));
    assert!(answered(&refused, 409, "operation_in_use"), "{refused:?}");
    client
        .remove_monitor_on_alert(DECLARED)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(client
        .monitor_on_alert(DECLARED)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
        .is_none());
    let gone = client
        .set_monitor_on_alert("no-such-monitor", &on)
        .await
        .err()
        .unwrap_or_else(|| panic!("a monitor there is not was given an operation"));
    assert!(answered(&gone, 404, "monitor_not_found"), "{gone:?}");
    // An id that is no path segment is refused before any request.
    for odd in ["", ".", ".."] {
        let refused = [
            client.monitor_on_alert(odd).await.map(drop),
            client.set_monitor_on_alert(odd, &on).await.map(drop),
            client.remove_monitor_on_alert(odd).await,
        ];
        for answer in refused {
            assert!(
                matches!(answer, Err(ClientError::InvalidPathSegment)),
                "{odd:?}: {answer:?}"
            );
        }
    }
}
