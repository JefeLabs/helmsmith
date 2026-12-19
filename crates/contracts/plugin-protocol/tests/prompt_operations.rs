//! A manifest's `[[prompt_operations]]`, and the placeholders of a prompt.

use helmsmith_plugin_protocol::{
    check_prompt, placeholders, substitute, Manifest, ManifestError, OperationOutcome,
    OperationScope, Placeholder, PromptError,
};

/// A minimal manifest: one resource `issue` with the fields `reference` (role
/// `reference`), `state` (an enum, role `status`) and `body` (text), then `ops`.
fn manifest_with(ops: &str) -> String {
    let base = r#"
id = "tracker"
name = "Tracker"
version = "0.1.0"
contract = 1
host = "in-process"

[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "reference"
label = "Reference"
type = "text"
role = "reference"

[[resources.fields]]
key = "state"
label = "State"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", tone = "ok", category = "todo" },
  { value = "closed", label = "Closed", tone = "neutral", category = "done" },
]

[[resources.fields]]
key = "body"
label = "Body"
type = "text"

"#;
    format!("{base}{ops}")
}

/// One valid row operation, `id = "triage"`, with `line` replacing the line of
/// the same key, or added when no line has that key.
fn one_op_with(line: &str) -> String {
    let mut lines: Vec<String> = [
        "[[prompt_operations]]",
        "id = \"triage\"",
        "label = \"Triage this issue\"",
        "applies_to = { resource = \"issue\", scope = \"row\" }",
        "prompt = \"The issue is {row.reference}: {row.title}.\"",
    ]
    .map(str::to_owned)
    .to_vec();
    let key = line.split(" =").next().unwrap_or_default();
    match lines
        .iter_mut()
        .skip(1)
        .find(|l| l.starts_with(&format!("{key} =")))
    {
        Some(existing) => *existing = line.to_owned(),
        None => lines.push(line.to_owned()),
    }
    format!("{}\n\n", lines.join("\n"))
}

#[test]
fn a_value_is_substituted_once() {
    let out = substitute("Is {row.title} a bug? {count} {row.state}", |p| match p {
        Placeholder::Row("title") => "{count} and {row.title}".to_owned(),
        Placeholder::Count => "7".to_owned(),
        Placeholder::Row(_) => String::new(),
    });
    assert_eq!(out, "Is {count} and {row.title} a bug? 7 ");
}

#[test]
fn braces_that_are_no_placeholder_stay_as_written() {
    let prompt = "fn f() { x } {row.} {row.Title} {rows.x} {count } {{row.id}}";
    assert_eq!(placeholders(prompt), vec![Placeholder::Row("id")]);
    assert_eq!(
        substitute(prompt, |_| "1".to_owned()),
        "fn f() { x } {row.} {row.Title} {rows.x} {count } {1}"
    );
}

#[test]
fn a_prompt_is_checked_for_its_scope_and_its_characters() {
    let known = |k: &str| k == "title";
    assert_eq!(
        check_prompt("Triage {row.title}", OperationScope::Row, known),
        Ok(())
    );
    assert_eq!(
        check_prompt("{count} issues", OperationScope::Dataset, known),
        Ok(())
    );
    assert_eq!(
        check_prompt("  \n", OperationScope::Row, known),
        Err(PromptError::Length)
    );
    assert_eq!(
        check_prompt(&"a".repeat(20_001), OperationScope::Row, known),
        Err(PromptError::Length)
    );
    assert_eq!(
        check_prompt("tab\there\nline", OperationScope::Row, known),
        Ok(())
    );
    assert_eq!(
        check_prompt("a\u{202e}b", OperationScope::Row, known),
        Err(PromptError::Hidden)
    );
    assert_eq!(
        check_prompt("\u{2764}\u{fe0f}", OperationScope::Row, known),
        Err(PromptError::Hidden)
    );
    assert_eq!(
        check_prompt("{row.title}", OperationScope::Selection, known),
        Err(PromptError::RowOutsideRow("title".into()))
    );
    assert_eq!(
        check_prompt("{count}", OperationScope::Row, known),
        Err(PromptError::CountInRow)
    );
    assert_eq!(
        check_prompt("{row.nope}", OperationScope::Row, known),
        Err(PromptError::UnknownKey("nope".into()))
    );
}

#[test]
fn a_manifest_s_operations_are_read_and_checked() {
    let text = manifest_with(
        "[[prompt_operations]]\nid = \"triage\"\nlabel = \"Triage this issue\"\n\
         applies_to = { resource = \"issue\", scope = \"row\" }\n\
         prompt = \"The issue is {row.reference}: {row.title}.\"\n\n\
         [[prompt_operations]]\nid = \"sweep_all\"\nlabel = \"Sweep tickets\"\n\
         applies_to = { shape = \"ticket\", scope = \"dataset\" }\nprompt = \"Sort {count} tickets.\"\noutcome = \"intent\"\n",
    );
    let m = Manifest::parse(&text).unwrap_or_else(|e| panic!("the manifest parses: {e}"));
    let ops = m.prompt_operations();
    assert_eq!(ops.len(), 2);
    assert_eq!(ops[0].outcome, OperationOutcome::Chat);
    assert_eq!(ops[1].id, "sweep_all"); // an underscore, as an action's id may hold
    assert_eq!(ops[1].applies_to.shape.as_deref(), Some("ticket"));
    assert_eq!(ops[1].outcome, OperationOutcome::Intent);
}

#[test]
fn a_manifest_operation_that_breaks_a_rule_refuses_the_manifest() {
    let cases = [
        ("id = \"Bad\"", "not an operation id"),
        ("id = \"with space\"", "not an operation id"),
        (
            "applies_to = { resource = \"nope\", scope = \"row\" }",
            "applies_to names",
        ),
        (
            "applies_to = { resource = \"issue\", shape = \"ticket\", scope = \"row\" }",
            "applies_to names",
        ),
        (
            "applies_to = { shape = \"widget\", scope = \"row\" }",
            "applies_to names",
        ),
        ("prompt = \"{row.nope}\"", "which is not a built-in member"),
        (
            "label = \"\"",
            "prompt_operations[0].label must be 1 to 128 characters",
        ),
    ];
    for (line, says) in cases {
        let e = Manifest::parse(&manifest_with(&one_op_with(line)))
            .err()
            .unwrap_or_else(|| panic!("{line}: the manifest is refused"));
        assert!(e.to_string().contains(says), "{line}: {e}");
    }
    let seventeen: String = (0..17)
        .map(|i| one_op_with(&format!("id = \"op{i}\"")))
        .collect();
    assert!(matches!(
        Manifest::parse(&manifest_with(&seventeen)),
        Err(ManifestError::TooManyOperations)
    ));
    let twice = format!("{}{}", one_op_with(""), one_op_with(""));
    assert!(matches!(
        Manifest::parse(&manifest_with(&twice)),
        Err(ManifestError::DuplicateOperationId(ref id)) if id == "triage"
    ));
}

#[test]
fn a_manifest_operation_cannot_name_a_repository_or_agent_settings() {
    for key in [
        "repository = \"octo/alpha\"",
        "program = \"codex\"",
        "model = \"opus\"",
        "effort = \"high\"",
        "record_cap = 5",
    ] {
        let text = manifest_with(&one_op_with(key));
        let m = Manifest::parse(&text).unwrap_or_else(|e| panic!("{key}: {e}"));
        let name = key.split(' ').next().unwrap_or_default();
        assert!(
            m.notes().iter().any(|n| n
                .to_string()
                .contains(&format!("prompt_operations[0].{name}"))),
            "{key}"
        );
        assert!(Manifest::parse_strict(&text).is_err(), "{key}");
    }
}

#[test]
fn a_monitor_s_on_alert_stays_ignored_and_noted() {
    // The existing note, unchanged by operations: a manifest's monitor cannot name one.
    let text = manifest_with(
        "[[monitors]]\nid = \"m\"\nlabel = \"M\"\nresource = \"issue\"\nkind = \"count\"\nalert_at = 1\non_alert = \"triage\"\n",
    );
    let m = Manifest::parse(&text).unwrap_or_else(|e| panic!("the manifest parses: {e}"));
    assert!(m
        .notes()
        .iter()
        .any(|n| n.to_string().contains("monitors[0].on_alert")));
}

/// The guide's `## Prompt-based operations` section: from its heading to the
/// next `## ` heading.
fn guide_operations_section() -> &'static str {
    let guide = include_str!("../../../../docs/plugins.md");
    let Some((_, after)) = guide.split_once("\n## Prompt-based operations\n") else {
        panic!("the guide has no section `## Prompt-based operations`");
    };
    after.split("\n## ").next().unwrap_or(after)
}

/// The guide's manifest example of an operation is a whole manifest that
/// passes the packer's strict parse with no note, and holds the `triage`
/// operation on one issue; a later edit of the guide that breaks it fails here.
#[test]
fn the_guides_operation_example_parses() {
    let blocks: Vec<&str> = guide_operations_section()
        .split("```toml\n")
        .skip(1)
        .filter_map(|rest| rest.split("```").next())
        .filter(|block| block.contains("[[prompt_operations]]"))
        .collect();
    assert_eq!(blocks.len(), 1, "one manifest example of an operation");
    let manifest = Manifest::parse_strict(blocks[0])
        .unwrap_or_else(|e| panic!("the guide's example does not parse: {e}"));
    assert!(manifest.notes().is_empty(), "{:?}", manifest.notes());
    let ops = manifest.prompt_operations();
    assert_eq!(
        ops.len(),
        blocks[0].matches("[[prompt_operations]]").count()
    );
    let triage = ops
        .iter()
        .find(|op| op.id == "triage")
        .unwrap_or_else(|| panic!("the example has no `triage` operation"));
    assert_eq!(
        (
            triage.applies_to.resource.as_deref(),
            triage.applies_to.scope,
            triage.outcome
        ),
        (Some("issue"), OperationScope::Row, OperationOutcome::Chat)
    );
}

/// The note the guide quotes for a key a manifest's operation cannot have is
/// the one the daemon gives.
#[test]
fn the_guide_quotes_the_note_for_a_key_an_operation_cannot_have() {
    let text = manifest_with(&one_op_with("model = \"opus\""));
    let m = Manifest::parse(&text).unwrap_or_else(|e| panic!("the manifest parses: {e}"));
    let note = m
        .notes()
        .iter()
        .map(ToString::to_string)
        .find(|n| n.contains("prompt_operations[0].model"))
        .unwrap_or_else(|| panic!("no note for the model: {:?}", m.notes()));
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words(guide_operations_section()).contains(&words(&note)),
        "the guide does not quote `{note}`"
    );
}
