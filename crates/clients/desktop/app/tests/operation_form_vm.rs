//! What the editor of a prompt-based operation asks, checks and sends: the
//! draft a table or an operation starts it from, its two boxes, the fields
//! it offers to insert, the items and texts of its menus, and the operation
//! it sends.

mod common;

use common::hosts::host_plugin_status;
use common::operations::{
    defaults_with, github_issue_resource, operation, plugins_with, plugins_with_github, repo_at,
    repo_id, shape_operation,
};
use common::tools::{field, github_status, role};
use helmsmith_desktop_app::app::form_vm::{Entry, FieldKind, FormField, Problem};
use helmsmith_desktop_app::app::operation_form_vm::{
    blank_problems, cap_items, cap_text, caps_unread_text, ceiling_text, checked_values,
    default_cap_items, default_cap_text, draft_from_operation, draft_from_table, form_fields,
    intent_note, new_operation, placeholders, program_items, repository_items, saved_text,
    set_program, OperationDraft, INTENT_MODEL_TEXT, KEY_LABEL, KEY_PROMPT, RECORD_CAP_CHOICES,
    RUN_CAP_CHOICES,
};
use helmsmith_desktop_app::app::plugins_model::PluginsModel;
use helmsmith_protocol::agent::{AgentProgram, Effort};
use helmsmith_protocol::prompt_operation::{
    CapSetting, NewPromptOperation, OperationOutcome, OperationScope, OperationTarget,
};
use serde_json::json;

/// The four placeholders every record has, as the insert menu lists them.
const BUILT_INS: [&str; 4] = [
    "Id {row.id}",
    "Title {row.title}",
    "Link {row.url}",
    "Updated {row.updated_at}",
];

fn github_issue() -> OperationTarget {
    OperationTarget::Resource {
        plugin_id: "github".into(),
        resource: "issue".into(),
    }
}

fn ticket() -> OperationTarget {
    OperationTarget::Shape {
        shape: "ticket".into(),
    }
}

/// The entries' texts, top to bottom.
fn entry_texts(entries: Vec<(String, String)>) -> Vec<String> {
    entries.into_iter().map(|(text, _)| text).collect()
}

#[test]
fn a_table_s_draft_applies_to_its_resource_or_its_shape() {
    let mut issue = github_issue_resource();
    issue.shape = Some("ticket".into());
    let draft = draft_from_table("github", &issue);
    assert_eq!(draft.targets, vec![github_issue(), ticket()]);
    assert_eq!(draft.applies_to.target, github_issue());
    assert_eq!(draft.applies_to.scope, OperationScope::Row);
    assert_eq!(
        (draft.outcome, draft.record_cap),
        (OperationOutcome::Chat, CapSetting::Default)
    );
    assert_eq!(
        (draft.repository, draft.program, draft.model, draft.effort),
        (None, None, None, None)
    );
    assert!(draft.edit_of.is_none() && draft.label.is_empty() && draft.prompt.is_empty());
    issue.shape = None;
    assert_eq!(
        draft_from_table("github", &issue).targets,
        vec![github_issue()],
        "a resource with no shape offers itself alone"
    );
}

#[test]
fn an_edit_starts_from_the_operation() {
    let mut op = operation("op1", OperationScope::Dataset);
    op.outcome = OperationOutcome::Intent;
    op.repository = Some(repo_id(3));
    op.program = Some(AgentProgram::Agy);
    op.model = Some("model-a".into());
    op.effort = Some(Effort::Low);
    op.record_cap = CapSetting::Limit(1234);
    let draft = draft_from_operation(&op, &plugins_with_github());
    assert_eq!(
        draft,
        OperationDraft {
            edit_of: Some("op1".into()),
            targets: vec![github_issue(), ticket()],
            applies_to: op.applies_to.clone(),
            outcome: OperationOutcome::Intent,
            repository: Some(repo_id(3)),
            program: Some(AgentProgram::Agy),
            model: Some("model-a".into()),
            effort: Some(Effort::Low),
            record_cap: CapSetting::Limit(1234),
            label: "Triage op1".into(),
            prompt: "Triage this issue".into(),
        }
    );
    assert_eq!(
        draft_from_operation(&op, &PluginsModel::default()).targets,
        vec![github_issue()],
        "a resource the model does not hold offers itself alone"
    );
}

#[test]
fn one_record_offers_its_fields_and_more_offer_the_count() {
    let mut draft = draft_from_table("github", &github_issue_resource());
    let entries = placeholders(&draft, &plugins_with_github());
    assert_eq!(
        entries[0],
        ("Id {row.id}".to_owned(), "{row.id}".to_owned())
    );
    assert!(entries.contains(&("Status {row.status}".to_owned(), "{row.status}".to_owned())));
    draft.applies_to.scope = OperationScope::Dataset;
    assert_eq!(
        placeholders(&draft, &plugins_with_github()),
        vec![("Number of records {count}".to_owned(), "{count}".to_owned())]
    );
}

#[test]
fn the_built_ins_come_first_then_the_fields_in_their_order() {
    let plugins = plugins_with_github();
    let mut draft = draft_from_table("github", &github_issue_resource());
    let mut every = BUILT_INS.map(str::to_owned).to_vec();
    every.extend(
        [
            "Repository {row.repository}",
            "Reference {row.reference}",
            "Status {row.status}",
            "Author {row.author}",
            "Labels {row.labels}",
            "Comments {row.comments}",
            "Body {row.body}",
            "Created {row.created_at}",
        ]
        .map(str::to_owned),
    );
    assert_eq!(entry_texts(placeholders(&draft, &plugins)), every);
    assert_eq!(
        entry_texts(placeholders(&draft, &PluginsModel::default())),
        BUILT_INS,
        "a resource the model does not hold offers the built-ins alone"
    );
    draft.applies_to.scope = OperationScope::Selection;
    assert_eq!(
        placeholders(&draft, &plugins),
        vec![("Number of records {count}".to_owned(), "{count}".to_owned())]
    );
}

#[test]
fn a_field_s_label_is_shown_as_one_clean_line() {
    let mut github = github_status();
    for resource in &mut github.resources {
        for field in &mut resource.fields {
            if field.key == "status" {
                field.label = "Sta\u{202e}tus\nnow".into();
            }
        }
    }
    let draft = draft_from_table("github", &github_issue_resource());
    let entries = placeholders(&draft, &plugins_with(vec![github]));
    let (text, _) = entries
        .iter()
        .find(|(_, placeholder)| placeholder == "{row.status}")
        .unwrap_or_else(|| panic!("no status entry: {entries:?}"));
    assert!(
        text.starts_with("Sta") && text.ends_with(" {row.status}"),
        "{text:?}"
    );
    assert!(
        !text.contains('\n') && !text.contains('\u{202e}'),
        "{text:?}"
    );
}

#[test]
fn a_field_with_no_label_left_is_named_by_its_key() {
    let mut github = github_status();
    for resource in &mut github.resources {
        for field in &mut resource.fields {
            if field.key == "status" {
                field.label = " \u{200b}\n".into();
            }
        }
    }
    let draft = draft_from_table("github", &github_issue_resource());
    let entries = placeholders(&draft, &plugins_with(vec![github]));
    assert!(
        entries.contains(&("status {row.status}".to_owned(), "{row.status}".to_owned())),
        "{entries:?}"
    );
}

#[test]
fn a_field_or_a_role_named_as_a_built_in_is_not_offered_again() {
    let mut github = github_status();
    for resource in &mut github.resources {
        if resource.kind == "issue" {
            resource
                .fields
                .push(role(field("title", "Headline", "text"), "url"));
        }
    }
    let plugins = plugins_with(vec![github]);
    let times = |draft: &OperationDraft, placeholder: &str| {
        placeholders(draft, &plugins)
            .iter()
            .filter(|(_, offered)| offered == placeholder)
            .count()
    };
    let own = draft_from_table("github", &github_issue_resource());
    assert_eq!(times(&own, "{row.title}"), 1, "a field keyed as a built-in");
    let shaped = draft_from_operation(
        &shape_operation("op2", OperationScope::Row, "ticket"),
        &plugins,
    );
    assert_eq!(times(&shaped, "{row.url}"), 1, "a role named as a built-in");
}

#[test]
fn a_shape_offers_its_roles() {
    let plugins = plugins_with_github();
    let draft = draft_from_operation(
        &shape_operation("op2", OperationScope::Row, "ticket"),
        &plugins,
    );
    let entries = placeholders(&draft, &plugins);
    let mut every = BUILT_INS.map(str::to_owned).to_vec();
    every.extend(
        [
            "repository {row.repository}",
            "reference {row.reference}",
            "status {row.status}",
            "body {row.body}",
        ]
        .map(str::to_owned),
    );
    assert_eq!(entry_texts(entries.clone()), every);
    assert!(entries.contains(&("status {row.status}".to_owned(), "{row.status}".to_owned())));
    assert_eq!(
        draft.targets,
        vec![ticket()],
        "a shape operation offers its own shape alone"
    );
}

#[test]
fn a_shape_s_roles_come_once_in_plugin_then_field_order() {
    let plugins = plugins_with(vec![github_status(), host_plugin_status()]);
    assert_eq!(
        plugins.shape_roles("repository"),
        ["repository", "clone_url"]
    );
    assert_eq!(
        plugins.shape_roles("ticket"),
        ["repository", "reference", "status", "body"]
    );
    assert!(plugins.shape_roles("nothing").is_empty());
    assert!(
        PluginsModel::default().shape_roles("ticket").is_empty(),
        "plugins not known"
    );
}

#[test]
fn a_change_of_program_clears_model_and_thinking() {
    let mut draft = draft_from_table("github", &github_issue_resource());
    set_program(&mut draft, Some(AgentProgram::ClaudeCode));
    draft.model = Some("opus".into());
    draft.effort = Some(Effort::High);
    set_program(&mut draft, Some(AgentProgram::ClaudeCode));
    assert_eq!(draft.model.as_deref(), Some("opus"));
    assert_eq!(draft.effort, Some(Effort::High));
    set_program(&mut draft, Some(AgentProgram::Agy));
    assert_eq!((draft.model.as_deref(), draft.effort), (None, None));
    assert_eq!(draft.program, Some(AgentProgram::Agy));
}

#[test]
fn the_programs_offered_leave_codex_out_unless_named() {
    let texts = |items: Vec<(Option<AgentProgram>, String)>| {
        items.into_iter().map(|(_, t)| t).collect::<Vec<_>>()
    };
    assert_eq!(
        texts(program_items(None, None)),
        ["Default", "Claude Code", "agy"]
    );
    assert_eq!(
        texts(program_items(
            Some(AgentProgram::Codex),
            Some(&defaults_with(AgentProgram::Agy))
        )),
        ["Default (agy)", "Claude Code", "agy", "Codex"]
    );
    let values: Vec<Option<AgentProgram>> = program_items(Some(AgentProgram::Agy), None)
        .into_iter()
        .map(|(value, _)| value)
        .collect();
    assert_eq!(
        values,
        [
            None,
            Some(AgentProgram::ClaudeCode),
            Some(AgentProgram::Agy)
        ]
    );
}

#[test]
fn the_cap_menu_says_the_default_it_reads_and_never_guesses() {
    let texts =
        |items: Vec<(CapSetting, String)>| items.into_iter().map(|(_, t)| t).collect::<Vec<_>>();
    assert_eq!(
        texts(cap_items(CapSetting::Default, &RECORD_CAP_CHOICES, None))[0],
        "Default"
    );
    assert_eq!(
        texts(cap_items(
            CapSetting::Default,
            &RECORD_CAP_CHOICES,
            Some(Some(2000))
        ))[0],
        "Default (2000)"
    );
    assert_eq!(
        texts(cap_items(
            CapSetting::Default,
            &RECORD_CAP_CHOICES,
            Some(None)
        ))[0],
        "Default (No limit)"
    );
    let off_list = texts(cap_items(
        CapSetting::Limit(1234),
        &RECORD_CAP_CHOICES,
        None,
    ));
    assert_eq!(off_list.last().map(String::as_str), Some("1234"));
    assert_eq!(cap_text(CapSetting::NoLimit, Some(Some(5))), "No limit");
    assert_eq!(
        ceiling_text("Build box"),
        "Whatever the run cap, No limit included, the daemon on Build box starts at most 50 automatic runs in 24 hours, and 3 at once."
    );
}

#[test]
fn a_cap_menu_lists_every_choice_and_a_cap_reads_as_it_is_set() {
    let mut every = vec![
        (CapSetting::Default, "Default (5)".to_owned()),
        (CapSetting::NoLimit, "No limit".to_owned()),
    ];
    every.extend(RUN_CAP_CHOICES.map(|n| (CapSetting::Limit(n), n.to_string())));
    assert_eq!(
        cap_items(CapSetting::Limit(5), &RUN_CAP_CHOICES, Some(Some(5))),
        every,
        "a chosen number on the list adds nothing"
    );
    assert_eq!(cap_text(CapSetting::Limit(500), None), "500");
    assert_eq!(cap_text(CapSetting::NoLimit, None), "No limit");
    assert_eq!(cap_text(CapSetting::Default, None), "Default");
    assert_eq!(
        cap_text(CapSetting::Default, Some(Some(2000))),
        "Default (2000)"
    );
    assert_eq!(
        cap_text(CapSetting::Default, Some(None)),
        "Default (No limit)"
    );
}

#[test]
fn a_repository_no_longer_added_is_said() {
    let items = repository_items(Some(repo_id(9)), &[repo_at("/path/to/alpha", 1)]);
    let texts: Vec<_> = items.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(
        texts,
        [
            "As the records say, else the last used",
            "alpha",
            "A repository no longer added"
        ]
    );
    let values: Vec<_> = items.iter().map(|(value, _)| *value).collect();
    assert_eq!(values, [None, Some(repo_id(1)), Some(repo_id(9))]);
    assert_eq!(
        repository_items(Some(repo_id(1)), &[repo_at("/path/to/alpha", 1)]).len(),
        2,
        "a repository still added is its own item"
    );
}

#[test]
fn the_operation_sent_is_the_draft_and_the_two_texts() {
    let mut draft = draft_from_table("github", &github_issue_resource());
    set_program(&mut draft, Some(AgentProgram::ClaudeCode));
    draft.record_cap = CapSetting::Limit(500);
    let sent = new_operation(
        &draft,
        &json!({"label": "Triage this issue", "prompt": "Triage {row.title}"}),
    );
    assert_eq!(
        sent,
        NewPromptOperation {
            label: "Triage this issue".into(),
            applies_to: draft.applies_to.clone(),
            prompt: "Triage {row.title}".into(),
            outcome: OperationOutcome::Chat,
            repository: None,
            program: Some(AgentProgram::ClaudeCode),
            model: None,
            effort: None,
            record_cap: CapSetting::Limit(500),
        }
    );
}

#[test]
fn every_choice_of_an_edit_is_sent_as_it_stands() {
    let mut op = operation("op1", OperationScope::Selection);
    op.outcome = OperationOutcome::Intent;
    op.repository = Some(repo_id(3));
    op.program = Some(AgentProgram::Agy);
    op.model = Some("model-a".into());
    op.effort = Some(Effort::Low);
    op.record_cap = CapSetting::Limit(1234);
    let draft = draft_from_operation(&op, &plugins_with_github());
    let sent = new_operation(
        &draft,
        &json!({"label": "Triage op1", "prompt": "Triage this issue"}),
    );
    assert_eq!(
        sent,
        NewPromptOperation {
            label: op.label.clone(),
            applies_to: op.applies_to.clone(),
            prompt: op.prompt.clone(),
            outcome: OperationOutcome::Intent,
            repository: Some(repo_id(3)),
            program: Some(AgentProgram::Agy),
            model: Some("model-a".into()),
            effort: Some(Effort::Low),
            record_cap: CapSetting::Limit(1234),
        }
    );
}

#[test]
fn a_box_of_spaces_only_is_required() {
    let problem = |key: &str, text: &str| Problem {
        key: key.into(),
        text: text.into(),
    };
    assert_eq!(
        blank_problems(&json!({"label": "   ", "prompt": " \n\t "})),
        [
            problem(KEY_LABEL, "Label is required."),
            problem(KEY_PROMPT, "Prompt is required.")
        ]
    );
    assert_eq!(
        blank_problems(&json!({"label": "Triage", "prompt": "\n  "})),
        [problem(KEY_PROMPT, "Prompt is required.")]
    );
    assert_eq!(
        blank_problems(&json!({"label": " Triage ", "prompt": "Look at {row.title}"})),
        []
    );
}

#[test]
fn every_box_s_problem_is_said_at_one_press() {
    let problem = |key: &str, text: &str| Problem {
        key: key.into(),
        text: text.into(),
    };
    let typed = |label: &str, prompt: &str| [Entry::Text(label.into()), Entry::Text(prompt.into())];
    let label_required = problem(KEY_LABEL, "Label is required.");
    let prompt_required = problem(KEY_PROMPT, "Prompt is required.");
    // The form refused the empty Label: the Prompt of spaces is said with it.
    assert_eq!(
        checked_values(Err(vec![label_required.clone()]), &typed("", "  ")),
        Err(vec![label_required.clone(), prompt_required.clone()])
    );
    // The form refused the empty Prompt: the Label of spaces comes first.
    assert_eq!(
        checked_values(Err(vec![prompt_required.clone()]), &typed(" \n", "")),
        Err(vec![label_required.clone(), prompt_required.clone()])
    );
    // A problem the form said is said once, in its own words.
    let too_long = problem(KEY_LABEL, "Label is too long.");
    assert_eq!(
        checked_values(Err(vec![too_long.clone()]), &typed("  ", "Look")),
        Err(vec![too_long])
    );
    // The form took both: a blank one is still required.
    let values = json!({"label": "Triage", "prompt": " "});
    assert_eq!(
        checked_values(Ok(values), &typed("Triage", " ")),
        Err(vec![prompt_required])
    );
    let values = json!({"label": "Triage", "prompt": "Look"});
    assert_eq!(
        checked_values(Ok(values.clone()), &typed("Triage", "Look")),
        Ok(values)
    );
}

#[test]
fn the_two_texts_are_sent_trimmed() {
    let draft = draft_from_table("github", &github_issue_resource());
    let sent = new_operation(
        &draft,
        &json!({"label": "  Triage this issue \n", "prompt": "\n Look at {row.title}\n\tnow  "}),
    );
    assert_eq!(
        (sent.label.as_str(), sent.prompt.as_str()),
        ("Triage this issue", "Look at {row.title}\n\tnow")
    );
}

#[test]
fn an_intent_with_a_model_says_it_keeps_the_program_only() {
    let mut draft = draft_from_table("github", &github_issue_resource());
    draft.outcome = OperationOutcome::Intent;
    assert_eq!(intent_note(&draft), None);
    set_program(&mut draft, Some(AgentProgram::ClaudeCode));
    draft.effort = Some(Effort::High);
    assert_eq!(intent_note(&draft), Some(INTENT_MODEL_TEXT));
    draft.effort = None;
    draft.model = Some("opus".into());
    assert_eq!(
        intent_note(&draft),
        Some(INTENT_MODEL_TEXT),
        "a model alone"
    );
    draft.outcome = OperationOutcome::Chat;
    assert_eq!(intent_note(&draft), None, "a chat keeps its model");
}

#[test]
fn the_two_boxes_are_required_and_saved_names_the_label() {
    assert_eq!(
        form_fields(),
        vec![
            FormField {
                key: KEY_LABEL.into(),
                label: "Label".into(),
                kind: FieldKind::Text,
                required: true,
            },
            FormField {
                key: KEY_PROMPT.into(),
                label: "Prompt".into(),
                kind: FieldKind::Multiline,
                required: true,
            },
        ]
    );
    assert_eq!(
        saved_text("Triage this issue"),
        "Saved the prompt-based operation Triage this issue."
    );
    let said = saved_text("Tri\u{200b}age\nthis");
    assert!(
        said.starts_with("Saved the prompt-based operation Tri") && said.ends_with("this."),
        "{said:?}"
    );
    assert!(
        !said.contains('\n') && !said.contains('\u{200b}'),
        "{said:?}"
    );
}

#[test]
fn the_defaults_menus_start_with_no_limit_and_keep_a_number_off_the_list() {
    let texts =
        |items: Vec<(Option<u32>, String)>| items.into_iter().map(|(_, t)| t).collect::<Vec<_>>();
    assert_eq!(
        texts(default_cap_items(Some(2000), &RECORD_CAP_CHOICES))[..3],
        ["No limit", "100", "500"]
    );
    assert_eq!(
        texts(default_cap_items(Some(7), &RUN_CAP_CHOICES))
            .last()
            .map(String::as_str),
        Some("7")
    );
    assert_eq!(default_cap_text(None), "No limit");
    assert_eq!(
        caps_unread_text("internal error"),
        "The caps could not be read: internal error"
    );
}
