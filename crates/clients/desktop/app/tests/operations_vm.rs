//! Which prompt-based operations a place offers: a resource's of a scope (its
//! own and its shape's), an alert's and a monitor's (by the monitor's kind,
//! as the daemon takes them), three as buttons and the rest in a menu, the
//! targets a table's call sends, and the texts that name an operation, what
//! it applies to and what a call is made on.

mod common;

use common::monitors::{alert, monitor};
use common::operations::{
    github_issue_resource, issue_alert, issue_monitor, operation, other_resource_operation,
    plugin_operation, plugins_with, plugins_with_github, shape_operation,
};
use common::tools::{github_status, github_tools};
use helmsmith_desktop_app::app::operations_vm::{
    alert_operations, applies, applies_to_text, button_label, dataset_target, follow_up_operations,
    on_text, operation_name, outcome_text, placed, records_target, resource_operations, scope_text,
    CalledOn, MAX_BUTTONS, MORE_OPERATIONS_LABEL, NEW_OPERATION_LABEL,
};
use helmsmith_desktop_app::app::plugins_model::PluginsModel;
use helmsmith_desktop_app::app::table_vm::{Fetch, TableModel};
use helmsmith_protocol::monitor::{Monitor, MonitorKind, MonitorTarget};
use helmsmith_protocol::plugin::SortInfo;
use helmsmith_protocol::prompt_operation::{
    CallTarget, OperationOutcome, OperationScope, OperationTarget, PromptOperation,
};
use serde_json::{json, Map};

fn ids(operations: Vec<&PromptOperation>) -> Vec<String> {
    operations.into_iter().map(|o| o.id.clone()).collect()
}

/// [`operation`] `id` that makes an intent.
fn intent_operation(id: &str, scope: OperationScope) -> PromptOperation {
    let mut op = operation(id, scope);
    op.outcome = OperationOutcome::Intent;
    op
}

/// A monitor `id` of `kind` over every resource of `shape`.
fn shape_monitor(id: &str, shape: &str, kind: MonitorKind) -> Monitor {
    Monitor {
        kind,
        target: MonitorTarget::Shape {
            shape: shape.into(),
        },
        ..monitor(id)
    }
}

/// Operations of every scope and kind of target, in the daemon's order:
/// GitHub issue's own of each scope, the `ticket` shape's (an issue's) of a
/// row and of a view, the `change` shape's (a pull request's) of a view, a
/// pull request's of a row, another plugin's issue's of a row, and an
/// issue's row operation that makes an intent.
fn every_kind() -> Vec<PromptOperation> {
    vec![
        operation("own-row", OperationScope::Row),
        shape_operation("tickets", OperationScope::Row, "ticket"),
        operation("own-dataset", OperationScope::Dataset),
        operation("own-selection", OperationScope::Selection),
        shape_operation("tickets-dataset", OperationScope::Dataset, "ticket"),
        shape_operation("changes-dataset", OperationScope::Dataset, "change"),
        other_resource_operation("pulls", OperationScope::Row),
        plugin_operation("gitlab", "elsewhere", OperationScope::Row),
        intent_operation("intent-row", OperationScope::Row),
    ]
}

#[test]
fn a_resource_offers_its_own_and_its_shape_s_operations_of_the_scope() {
    let issue = github_issue_resource();
    let ops = every_kind();
    assert_eq!(
        ids(resource_operations(
            &ops,
            "github",
            &issue,
            OperationScope::Row
        )),
        ["own-row", "tickets", "intent-row"]
    );
    assert_eq!(
        ids(resource_operations(
            &ops,
            "github",
            &issue,
            OperationScope::Dataset
        )),
        ["own-dataset", "tickets-dataset"]
    );
    assert_eq!(
        ids(resource_operations(
            &ops,
            "github",
            &issue,
            OperationScope::Selection
        )),
        ["own-selection"]
    );
    // Bound to the same kind of another plugin: not this one's.
    let elsewhere = ops
        .iter()
        .find(|op| op.id == "gitlab:elsewhere")
        .unwrap_or_else(|| panic!("every_kind() has no gitlab:elsewhere"));
    assert!(!applies(elsewhere, "github", &issue));
    assert!(applies(elsewhere, "gitlab", &issue));
}

#[test]
fn three_buttons_then_the_menu_in_the_daemon_s_order() {
    let ops: Vec<PromptOperation> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|id| operation(id, OperationScope::Dataset))
        .collect();
    let placed_ops = placed(ops.iter().collect());
    assert_eq!(MAX_BUTTONS, 3);
    assert_eq!(ids(placed_ops.buttons), ["a", "b", "c"]);
    assert_eq!(ids(placed_ops.menu), ["d", "e"]);
    let few = placed(ops[..2].iter().collect());
    assert_eq!(ids(few.buttons), ["a", "b"]);
    assert!(few.menu.is_empty());
}

#[test]
fn an_each_alert_offers_row_operations_and_a_count_alert_dataset_ones() {
    let plugins = plugins_with_github();
    let ops = every_kind();
    let each = issue_monitor("m1", "Stale issues", MonitorKind::Each);
    assert_eq!(
        ids(alert_operations(
            &ops,
            &each,
            &issue_alert(1, "m1", "42"),
            &plugins
        )),
        ["own-row", "tickets", "intent-row"]
    );
    // A count alert has no record: it goes by what the monitor watches.
    let count = issue_monitor("m2", "Open issues", MonitorKind::Count);
    assert_eq!(
        ids(alert_operations(&ops, &count, &alert(2, "m2"), &plugins)),
        ["own-dataset", "tickets-dataset"]
    );
    // An each alert without its record offers nothing.
    assert!(alert_operations(&ops, &each, &alert(3, "m1"), &plugins).is_empty());
}

#[test]
fn an_each_alert_goes_by_the_record_that_alerted() {
    let plugins = plugins_with_github();
    let ops = every_kind();
    let over_tickets = shape_monitor("m3", "ticket", MonitorKind::Each);
    assert_eq!(
        ids(alert_operations(
            &ops,
            &over_tickets,
            &issue_alert(4, "m3", "42"),
            &plugins
        )),
        ["own-row", "tickets", "intent-row"]
    );
}

#[test]
fn a_shape_monitor_offers_only_its_shape_s_operations() {
    let plugins = plugins_with_github();
    let ops = every_kind();
    let over_tickets = shape_monitor("m4", "ticket", MonitorKind::Count);
    assert_eq!(
        ids(alert_operations(
            &ops,
            &over_tickets,
            &alert(5, "m4"),
            &plugins
        )),
        ["tickets-dataset"]
    );
    assert_eq!(
        ids(follow_up_operations(&ops, &over_tickets, &plugins)),
        ["tickets-dataset"]
    );
}

#[test]
fn a_monitor_lists_every_operation_that_applies_for_when_it_alerts() {
    let plugins = plugins_with_github();
    let ops = every_kind();
    let each = issue_monitor("m1", "Stale issues", MonitorKind::Each);
    assert_eq!(
        ids(follow_up_operations(&ops, &each, &plugins)),
        ["own-row", "tickets", "intent-row"]
    );
    let mut with_intent = every_kind();
    with_intent.push(intent_operation("intent-dataset", OperationScope::Dataset));
    let count = issue_monitor("m2", "Open issues", MonitorKind::Count);
    assert_eq!(
        ids(follow_up_operations(&with_intent, &count, &plugins)),
        ["own-dataset", "tickets-dataset", "intent-dataset"]
    );
}

#[test]
fn a_resource_the_model_does_not_hold_offers_nothing_and_is_named_by_its_kind() {
    let unknown = PluginsModel::default();
    let ops = every_kind();
    let each = issue_monitor("m1", "Stale issues", MonitorKind::Each);
    assert!(alert_operations(&ops, &each, &issue_alert(1, "m1", "42"), &unknown).is_empty());
    assert!(follow_up_operations(&ops, &each, &unknown).is_empty());
    assert_eq!(
        applies_to_text(
            &OperationTarget::Resource {
                plugin_id: "github".into(),
                resource: "issue".into()
            },
            &unknown
        ),
        "issue in github"
    );
}

#[test]
fn the_dataset_target_is_the_table_s_query() {
    let sort = SortInfo {
        by: "updated_at".into(),
        dir: "desc".into(),
    };
    let mut filter = Map::new();
    filter.insert("state".into(), json!({"in": ["open"]}));
    assert_eq!(
        dataset_target("github", "issue", &sort, &filter),
        CallTarget::View {
            plugin_id: "github".into(),
            resource: "issue".into(),
            q: None,
            sort: Some("updated_at:desc".into()),
            filter: Some(json!({"state": {"in": ["open"]}})),
            parent: None,
        }
    );
    assert_eq!(
        dataset_target("github", "issue", &sort, &Map::new()),
        CallTarget::View {
            plugin_id: "github".into(),
            resource: "issue".into(),
            q: None,
            sort: Some("updated_at:desc".into()),
            filter: None,
            parent: None,
        }
    );
}

#[test]
fn a_records_target_keeps_the_table_s_order() {
    assert_eq!(
        records_target("github", "issue", vec!["7".into(), "3".into(), "5".into()]),
        CallTarget::Records {
            plugin_id: "github".into(),
            resource: "issue".into(),
            ids: vec!["7".into(), "3".into(), "5".into()],
        }
    );
}

#[test]
fn a_label_is_one_clean_line_and_an_empty_one_reads_as_the_id() {
    let mut op = operation("triage", OperationScope::Row);
    op.label = "Tri\u{202e}age\nthis".into();
    let label = button_label(&op);
    assert!(
        !label.contains('\n') && !label.contains('\u{202e}') && label.ends_with('…'),
        "{label:?}"
    );
    assert!(label.starts_with("Tri"), "{label:?}");
    let name = operation_name(&op);
    assert!(
        !name.contains('\n') && !name.contains('\u{202e}'),
        "{name:?}"
    );
    op.label = "\u{200b}".into();
    assert_eq!(operation_name(&op), "triage");
    op.label = "Triage".into();
    assert_eq!(button_label(&op), "Triage…");
}

#[test]
fn the_texts_of_applies_to_scope_outcome_and_on() {
    let plugins = plugins_with_github();
    assert_eq!(
        applies_to_text(
            &OperationTarget::Shape {
                shape: "ticket".into()
            },
            &plugins
        ),
        "Every ticket"
    );
    assert_eq!(
        applies_to_text(
            &OperationTarget::Resource {
                plugin_id: "github".into(),
                resource: "issue".into()
            },
            &plugins
        ),
        "Issues in GitHub"
    );
    assert_eq!(scope_text(OperationScope::Row), "One record");
    assert_eq!(scope_text(OperationScope::Selection), "Selected records");
    assert_eq!(
        scope_text(OperationScope::Dataset),
        "The records of the view"
    );
    assert_eq!(outcome_text(OperationOutcome::Chat), "Open a chat");
    assert_eq!(outcome_text(OperationOutcome::Intent), "Make an intent");
    assert_eq!(
        on_text(&CalledOn::Record {
            resource: "Issues".into(),
            id: "42".into()
        }),
        "On Issues 42"
    );
    assert_eq!(
        on_text(&CalledOn::Selection {
            resource: "Issues".into(),
            count: 4
        }),
        "On 4 selected records of Issues"
    );
    assert_eq!(
        on_text(&CalledOn::Selection {
            resource: "Issues".into(),
            count: 1
        }),
        "On 1 selected record of Issues"
    );
    assert_eq!(
        on_text(&CalledOn::View {
            resource: "Issues".into()
        }),
        "On the records of this view of Issues"
    );
    assert_eq!(
        on_text(&CalledOn::Alert {
            monitor: Some("Stale issues".into())
        }),
        "On this alert of Stale issues"
    );
    assert_eq!(on_text(&CalledOn::Alert { monitor: None }), "On this alert");
    assert_eq!(MORE_OPERATIONS_LABEL, "More operations");
    assert_eq!(NEW_OPERATION_LABEL, "New prompt-based operation…");
}

#[test]
fn what_a_call_is_made_on_is_one_clean_line() {
    let said = on_text(&CalledOn::Alert {
        monitor: Some("Stale\nissues\u{202e}".into()),
    });
    assert!(
        !said.contains('\n') && !said.contains('\u{202e}'),
        "{said:?}"
    );
    assert!(said.starts_with("On this alert of Stale"), "{said:?}");
    let resource = || "Iss\u{200b}ues\n".to_owned();
    for (on, start) in [
        (
            CalledOn::Record {
                resource: "Issues".into(),
                id: "4\u{202e}2\nnow".into(),
            },
            "On Issues 4",
        ),
        (
            CalledOn::Record {
                resource: resource(),
                id: "42".into(),
            },
            "On Iss",
        ),
        (
            CalledOn::Selection {
                resource: resource(),
                count: 4,
            },
            "On 4 selected records of Iss",
        ),
        (
            CalledOn::Selection {
                resource: resource(),
                count: 1,
            },
            "On 1 selected record of Iss",
        ),
        (
            CalledOn::View {
                resource: resource(),
            },
            "On the records of this view of Iss",
        ),
    ] {
        let said = on_text(&on);
        assert!(
            said.starts_with(start)
                && !said.contains('\n')
                && !said.contains('\u{202e}')
                && !said.contains('\u{200b}'),
            "{said:?}"
        );
    }
}

#[test]
fn what_an_operation_applies_to_is_one_clean_line() {
    let mut github = github_status();
    github.name = "Git\u{202e}Hub\nnow".into();
    for resource in &mut github.resources {
        if resource.kind == "issue" {
            resource.label = "Iss\u{200b}ues\n".into();
        }
    }
    let said = applies_to_text(
        &OperationTarget::Resource {
            plugin_id: "github".into(),
            resource: "issue".into(),
        },
        &plugins_with(vec![github]),
    );
    assert!(
        said.starts_with("Iss") && said.contains(" in Git"),
        "{said:?}"
    );
    assert!(
        !said.contains('\n') && !said.contains('\u{202e}') && !said.contains('\u{200b}'),
        "{said:?}"
    );
}

#[test]
fn the_dataset_target_is_the_fetch_the_table_sends() {
    let issues = github_tools()
        .into_iter()
        .find(|tool| tool.id == "github:issues")
        .unwrap_or_else(|| panic!("github_tools() has no github:issues"))
        .view;
    let as_target = |fetch: &Fetch| CallTarget::View {
        plugin_id: "github".into(),
        resource: fetch.resource.clone(),
        q: fetch.params.q.clone(),
        sort: fetch.params.sort.clone(),
        filter: fetch.params.filter.clone(),
        parent: fetch.params.parent.clone(),
    };
    let target = |table: &TableModel| {
        dataset_target(
            "github",
            &issues.resource,
            &table.query().sort,
            &table.query().filter,
        )
    };
    let (mut table, fetch) = TableModel::new(&issues);
    assert_eq!(
        target(&table),
        as_target(&fetch),
        "the view's preset filter"
    );
    let fetch = table.sort_by("comments", "asc");
    assert_eq!(target(&table), as_target(&fetch), "a sort of the person's");
    let fetch = table.set_filter(Map::new());
    assert_eq!(target(&table), as_target(&fetch), "no filter");
}
