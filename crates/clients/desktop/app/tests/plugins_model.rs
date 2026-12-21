//! The plugins and tools the plugins' feature holds (`PluginsModel`): what a
//! load, a failed load and the daemon's plugin events do to them, and when a
//! resource's records count as changed. Each step says whether it changed
//! anything held, which is what decides a redraw.

mod common;

use chrono::{DateTime, Utc};
use common::tools::{github_status, github_tools, right_tool_status};
use helmsmith_desktop_app::app::plugins_model::{PluginsAction, PluginsModel};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::plugin::{PluginState, PluginStatus, ResourceStatus};

/// The GitHub plugin's resources: repositories, then the three kinds of
/// record under a repository.
const KINDS: [&str; 4] = ["repository", "branch", "issue", "pull_request"];

fn at() -> DateTime<Utc> {
    "2026-11-29T10:00:00Z".parse().unwrap()
}

/// A run of the GitHub plugin's `resource` that stored records.
fn synced(resource: &str, upserted: u32, deleted: u32) -> EventKind {
    EventKind::ResourceSynced {
        plugin_id: "github".into(),
        resource: resource.into(),
        upserted,
        deleted,
        at: at(),
    }
}

fn kind<'a>(status: &'a PluginStatus, kind: &str) -> &'a ResourceStatus {
    status
        .resources
        .iter()
        .find(|r| r.kind == kind)
        .unwrap_or_else(|| panic!("no resource {kind}"))
}

fn kind_mut<'a>(status: &'a mut PluginStatus, kind: &str) -> &'a mut ResourceStatus {
    status
        .resources
        .iter_mut()
        .find(|r| r.kind == kind)
        .unwrap_or_else(|| panic!("no resource {kind}"))
}

/// `status` with `count` records of `resource`.
fn with_count(mut status: PluginStatus, resource: &str, count: u64) -> PluginStatus {
    kind_mut(&mut status, resource).item_count = count;
    status
}

/// The GitHub plugin and its tools loaded.
fn loaded() -> PluginsModel {
    let mut m = PluginsModel::default();
    m.apply(PluginsAction::Loaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    m
}

#[test]
fn an_event_is_merged_into_the_held_status_and_keeps_its_declarations() {
    let mut m = PluginsModel::default();
    m.apply(PluginsAction::Loaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    let held = m.plugin("github").unwrap().clone();
    let mut event = held.clone().for_event();
    event.state = PluginState::NeedsAuth {
        missing: vec!["token".into()],
        message: "GitHub CLI is not signed in. Run: gh auth login".into(),
    };
    kind_mut(&mut event, "issue").item_count = 9;
    m.apply_event(&EventKind::PluginUpdated(event));
    let now = m.plugin("github").unwrap();
    assert_eq!(
        kind(now, "issue").fields,
        kind(&held, "issue").fields,
        "declarations kept"
    );
    assert_eq!(kind(now, "issue").item_count, 9);
    assert_eq!(now.views, held.views);
    assert!(matches!(
        m.tool("github:issues").unwrap().state,
        PluginState::NeedsAuth { .. }
    ));
    // An event of a plugin the model does not hold changes nothing.
    let notes = EventKind::PluginUpdated(right_tool_status().for_event());
    let changed = m.apply_event(&notes);
    assert_eq!((changed, m.plugin("notes")), (false, None));
}

#[test]
fn counts_and_syncs_move_a_resources_data_revision() {
    let mut m = loaded();
    let rev = |m: &PluginsModel, k: &str| m.data_revision("github", k);
    let base: Vec<u64> = KINDS.iter().map(|k| rev(&m, k)).collect();
    assert!(base.iter().all(|r| *r > 0), "a load moves every resource");
    m.apply_event(&synced("issue", 1, 0));
    assert_eq!(rev(&m, "issue"), base[2] + 1);
    assert_eq!(rev(&m, "branch"), base[1]);
    // The same counts.
    m.apply_event(&EventKind::PluginUpdated(github_status().for_event()));
    assert_eq!(rev(&m, "pull_request"), base[3]);
    let counted = with_count(github_status(), "pull_request", 7).for_event();
    m.apply_event(&EventKind::PluginUpdated(counted));
    assert_eq!(rev(&m, "pull_request"), base[3] + 1);
    // A repository removed takes its children, though no event names them.
    m.apply_event(&synced("repository", 0, 1));
    for (i, k) in KINDS.iter().enumerate().skip(1) {
        assert!(rev(&m, k) > base[i], "{k}");
    }
    // No deletion: only the resource itself.
    let issue = rev(&m, "issue");
    m.apply_event(&synced("repository", 1, 0));
    assert_eq!(rev(&m, "issue"), issue);
    // A deletion raises only what descends from the resource: nothing is
    // under a branch, and the issues and pull requests are its siblings.
    let before: Vec<u64> = KINDS.iter().map(|k| rev(&m, k)).collect();
    m.apply_event(&synced("branch", 0, 1));
    let after: Vec<u64> = KINDS.iter().map(|k| rev(&m, k)).collect();
    assert_eq!(
        after,
        [before[0], before[1] + 1, before[2], before[3]],
        "{KINDS:?}"
    );
}

/// A load holds the tools it brings.
#[test]
fn a_load_holds_the_tools_it_brings() {
    let mut m = PluginsModel::default();
    m.apply(PluginsAction::Loaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    assert_eq!(m.tools(), github_tools());
}

#[test]
fn nothing_is_known_before_a_load_or_after_a_failed_one() {
    let mut m = PluginsModel::default();
    assert!(!m.known() && m.tools().is_empty());
    m.apply(PluginsAction::ToolsLoaded(github_tools()));
    assert!(
        m.tools().is_empty(),
        "tools alone are not taken while unknown"
    );
    m.apply(PluginsAction::Loaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    assert!(m.known());
    m.apply(PluginsAction::ToolsLoaded(vec![]));
    assert!(m.tools().is_empty() && m.plugin("github").is_some());
    m.apply(PluginsAction::Unknown);
    assert!(!m.known() && m.plugin("github").is_none());
}

#[test]
fn a_read_that_failed_is_told_from_one_not_answered_yet() {
    let mut m = PluginsModel::default();
    assert!(!m.known());
    assert!(!m.unreadable(), "not read yet");
    m.apply(PluginsAction::Unknown);
    assert!(m.unreadable(), "the read failed");
    m.apply(PluginsAction::Loaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    assert!(!m.unreadable(), "read since");
    m.apply(PluginsAction::Unknown);
    assert!(m.unreadable(), "the next connect's read failed");
}

#[test]
fn only_what_changes_the_plugins_held_counts_as_a_change() {
    let mut m = PluginsModel::default();
    let nothing_held = [
        m.apply(PluginsAction::Unknown),
        m.apply(PluginsAction::ToolsLoaded(github_tools())),
        m.apply_event(&synced("issue", 1, 0)),
    ];
    assert_eq!(nothing_held, [false; 3], "nothing was held");

    let load = m.apply(PluginsAction::Loaded {
        plugins: vec![github_status()],
        tools: github_tools(),
    });
    assert!(load, "a load");
    let same = [
        m.apply(PluginsAction::ToolsLoaded(github_tools())),
        m.apply_event(&EventKind::PluginUpdated(github_status().for_event())),
    ];
    assert_eq!(
        same, [false; 2],
        "the same tools, and an event of what is held"
    );

    let mut moved = github_status();
    moved.resources[0].syncing = true;
    let merged = m.apply_event(&EventKind::PluginUpdated(moved.for_event()));
    assert!(merged, "a merged event that changes the status");
    let synced = m.apply_event(&synced("issue", 1, 0));
    assert!(synced, "records that changed");
    let other = m.apply(PluginsAction::ToolsLoaded(Vec::new()));
    assert!(other, "other tools");
    let dropped = m.apply(PluginsAction::Unknown);
    assert!(dropped, "what was held is dropped");
    let again = m.apply(PluginsAction::Unknown);
    assert!(!again, "nothing left to drop");
}

#[test]
fn a_fields_read_takes_the_fields_and_nothing_else() {
    let mut m = loaded();
    let revision = m.data_revision("github", "issue");
    let held_before = m.resource("github", "issue").unwrap().clone();
    let mut read = github_status();
    let issue = kind_mut(&mut read, "issue");
    issue
        .fields
        .iter_mut()
        .find(|f| f.key == "author")
        .unwrap_or_else(|| panic!("no author field"))
        .role = Some("assignee".into());
    issue.item_count = held_before.item_count + 87;
    issue.syncing = true;
    read.state = PluginState::Disabled;
    let changed = m.apply(PluginsAction::FieldsRead(vec![read.clone()]));
    assert!(changed, "the fields changed what is drawn");
    let held = m.resource("github", "issue").unwrap();
    assert_eq!(held.fields, kind(&read, "issue").fields);
    assert_ne!(held.fields, held_before.fields);
    assert_eq!(
        (held.item_count, held.syncing),
        (held_before.item_count, false)
    );
    assert_eq!(m.plugin("github").unwrap().state, PluginState::Ready);
    assert_eq!(m.data_revision("github", "issue"), revision);
}

#[test]
fn an_unchanged_fields_read_changes_nothing() {
    let mut m = loaded();
    let changed = m.apply(PluginsAction::FieldsRead(vec![github_status()]));
    assert!(!changed, "nothing the shell draws changed");
    let mut other = github_status();
    other.id = "elsewhere".into();
    kind_mut(&mut other, "issue").fields.clear();
    let changed = m.apply(PluginsAction::FieldsRead(vec![other]));
    assert!(!changed, "a plugin not held is skipped");
}

#[test]
fn a_fields_read_naming_a_resource_the_model_does_not_hold_changes_nothing() {
    let mut m = loaded();
    let held_kinds = m.plugin("github").unwrap().resources.len();
    let mut read = github_status();
    let mut stranger = kind(&read, "issue").clone();
    stranger.kind = "discussion".into();
    read.resources.push(stranger);
    let changed = m.apply(PluginsAction::FieldsRead(vec![read]));
    assert!(!changed, "nothing the shell draws changed");
    assert!(m.resource("github", "discussion").is_none());
    assert_eq!(m.plugin("github").unwrap().resources.len(), held_kinds);
}
