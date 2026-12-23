//! What the editor of a prompt-based operation asks, checks and sends.
//! Derived without GPUI so it can be unit-tested.
//!
//! The app checks only that `Label` and `Prompt` are given (text left once
//! trimmed, and both are sent trimmed); the daemon judges the rest of what is
//! sent. A field's label, a role and an
//! operation's label are shown as one clean line ([`shown_text`]).

use helmsmith_protocol::agent::{AgentProgram, Effort, Repo};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::plugin::ResourceStatus;
use helmsmith_protocol::prompt_operation::{
    CapSetting, NewPromptOperation, OperationAppliesTo, OperationOutcome, OperationScope,
    OperationTarget, PromptOperation, AUTOMATIC_AT_ONCE, AUTOMATIC_RUNS_A_DAY,
};
use serde_json::Value;

use helmsmith_desktop_model::words::{repo_title, shown_text, MAX_SHOWN_LABEL_CHARS};
use helmsmith_plugins_model::form_vm::{Entry, FieldKind, FormField, Problem};
use helmsmith_plugins_model::plugins_model::PluginsModel;

/// The editor's title for a new operation.
pub const NEW_TITLE: &str = "New prompt-based operation";
/// The editor's title for an edit.
pub const EDIT_TITLE: &str = "Edit prompt-based operation";
/// The key of the `Label` box in the form's values.
pub const KEY_LABEL: &str = "label";
/// The key of the `Prompt` box in the form's values.
pub const KEY_PROMPT: &str = "prompt";
pub const APPLIES_TO_LABEL: &str = "Applies to";
pub const SCOPE_LABEL: &str = "Scope";
pub const OUTCOME_LABEL: &str = "Outcome";
pub const REPOSITORY_LABEL: &str = "Repository";
pub const PROGRAM_LABEL: &str = "Program";
pub const MODEL_LABEL: &str = "Model";
pub const THINKING_LABEL: &str = "Thinking";
pub const RECORD_CAP_LABEL: &str = "Record cap";
/// The button whose entries put a placeholder at the prompt's caret.
pub const INSERT_LABEL: &str = "Insert a field";
pub const SAVE_NEW_LABEL: &str = "Save operation";
pub const SAVE_EDIT_LABEL: &str = "Save changes";
pub const CANCEL_LABEL: &str = "Cancel";
/// Under `Outcome`, while `Make an intent` is chosen.
pub const INTENT_MONITOR_TEXT: &str =
    "When a monitor runs it, the intent is made and polished at once; no agent starts until you accept it.";
/// Under `Outcome`, while `Make an intent` is chosen with a model or a
/// thinking level ([`intent_note`]).
pub const INTENT_MODEL_TEXT: &str =
    "An intent keeps the program only: its agent takes the program's default model and thinking level.";
/// Under `Program`, while none is chosen.
pub const CHOOSE_PROGRAM_TEXT: &str = "Choose a program to choose its model and thinking level.";
/// Under `Record cap`.
pub const RECORD_CAP_HELP: &str =
    "How many records one call hands its agent at most; the call sheet says how many were left out.";
/// What a save that got no answer says.
pub const SAVE_SILENT_TEXT: &str =
    "The daemon did not answer in time. Look in Settings, Prompt-based operations, to see whether the operation was saved.";
pub const NO_LIMIT_LABEL: &str = "No limit";
/// The first item of the program and cap menus, with what it stands for in
/// brackets once that is read.
const DEFAULT_LABEL: &str = "Default";
/// The `Repository` choice that names none.
pub const REPOSITORY_DEFAULT_LABEL: &str = "As the records say, else the last used";
/// The `Repository` choice of a stored repository the model does not hold.
pub const REPOSITORY_GONE_LABEL: &str = "A repository no longer added";
/// The numbers a record cap's menu offers.
pub const RECORD_CAP_CHOICES: [u32; 8] = [100, 500, 1000, 2000, 5000, 10000, 50000, 100000];
/// The numbers a run cap's menu offers.
pub const RUN_CAP_CHOICES: [u32; 9] = [1, 2, 3, 5, 10, 20, 50, 100, 1000];

/// What the editor holds besides its two texts.
#[derive(Debug, Clone, PartialEq)]
pub struct OperationDraft {
    /// The operation's id, for an edit.
    pub edit_of: Option<String>,
    /// What `Applies to` offers: the resource, then its shape when it has
    /// one; a shape operation's own shape alone.
    pub targets: Vec<OperationTarget>,
    pub applies_to: OperationAppliesTo,
    pub outcome: OperationOutcome,
    pub repository: Option<RepoId>,
    pub program: Option<AgentProgram>,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub record_cap: CapSetting,
    /// The boxes' starting texts.
    pub label: String,
    pub prompt: String,
}

/// The four placeholders every record has: (its name, its key).
const BUILT_INS: [(&str, &str); 4] = [
    ("Id", "id"),
    ("Title", "title"),
    ("Link", "url"),
    ("Updated", "updated_at"),
];

/// The insert menu's entry of a call's number of records.
const COUNT_ENTRY: (&str, &str) = ("Number of records {count}", "{count}");

/// What `Applies to` offers for `target`: a resource, then its shape when
/// `shape` names one; a shape alone.
fn targets_of(target: &OperationTarget, shape: Option<&str>) -> Vec<OperationTarget> {
    let mut targets = vec![target.clone()];
    if let (OperationTarget::Resource { .. }, Some(shape)) = (target, shape) {
        targets.push(OperationTarget::Shape {
            shape: shape.to_owned(),
        });
    }
    targets
}

/// A table's: its resource, `One record`, `Open a chat`, every other choice
/// its default, the boxes empty.
pub fn draft_from_table(plugin: &str, resource: &ResourceStatus) -> OperationDraft {
    let target = OperationTarget::Resource {
        plugin_id: plugin.to_owned(),
        resource: resource.kind.clone(),
    };
    OperationDraft {
        edit_of: None,
        targets: targets_of(&target, resource.shape.as_deref()),
        applies_to: OperationAppliesTo {
            target,
            scope: OperationScope::Row,
        },
        outcome: OperationOutcome::Chat,
        repository: None,
        program: None,
        model: None,
        effort: None,
        record_cap: CapSetting::Default,
        label: String::new(),
        prompt: String::new(),
    }
}

/// An edit of `operation` (a person's), with what it holds. A resource
/// operation's shape is offered while `plugins` holds the resource.
pub fn draft_from_operation(operation: &PromptOperation, plugins: &PluginsModel) -> OperationDraft {
    let target = &operation.applies_to.target;
    let shape = match target {
        OperationTarget::Resource {
            plugin_id,
            resource,
        } => plugins
            .resource(plugin_id, resource)
            .and_then(|resource| resource.shape.as_deref()),
        OperationTarget::Shape { .. } => None,
    };
    OperationDraft {
        edit_of: Some(operation.id.clone()),
        targets: targets_of(target, shape),
        applies_to: operation.applies_to.clone(),
        outcome: operation.outcome,
        repository: operation.repository,
        program: operation.program,
        model: operation.model.clone(),
        effort: operation.effort,
        record_cap: operation.record_cap.clone(),
        label: operation.label.clone(),
        prompt: operation.prompt.clone(),
    }
}

/// `Label` (a line, required) and `Prompt` (an area, required).
pub fn form_fields() -> Vec<FormField> {
    vec![
        FormField {
            key: KEY_LABEL.to_owned(),
            label: "Label".to_owned(),
            kind: FieldKind::Text,
            required: true,
        },
        FormField {
            key: KEY_PROMPT.to_owned(),
            label: "Prompt".to_owned(),
            kind: FieldKind::Multiline,
            required: true,
        },
    ]
}

/// The insert menu: (entry text, placeholder) for the draft's target and
/// scope. `One record` offers the built-ins, then a resource's fields
/// (`<label> {row.<key>}`, in its order; a label with nothing left once
/// cleaned reads as the key) or the roles a shape's resources give
/// (`<role> {row.<role>}`), leaving out a key or a role a built-in already
/// names; the other scopes offer the count alone. A resource the model does
/// not hold offers the built-ins alone.
pub fn placeholders(draft: &OperationDraft, plugins: &PluginsModel) -> Vec<(String, String)> {
    if draft.applies_to.scope != OperationScope::Row {
        return vec![(COUNT_ENTRY.0.to_owned(), COUNT_ENTRY.1.to_owned())];
    }
    let shown = |text: &str| shown_text(text, MAX_SHOWN_LABEL_CHARS);
    let named: Vec<(String, String)> = match &draft.applies_to.target {
        OperationTarget::Resource {
            plugin_id,
            resource,
        } => plugins
            .resource(plugin_id, resource)
            .map(|resource| {
                resource
                    .fields
                    .iter()
                    .map(|field| {
                        let label = shown(&field.label);
                        let label = if label.is_empty() {
                            shown(&field.key)
                        } else {
                            label
                        };
                        (label, field.key.clone())
                    })
                    .collect()
            })
            .unwrap_or_default(),
        OperationTarget::Shape { shape } => plugins
            .shape_roles(shape)
            .into_iter()
            .map(|role| (shown(&role), role))
            .collect(),
    };
    let not_built_in = |(_, key): &(String, String)| !BUILT_INS.iter().any(|(_, own)| own == key);
    BUILT_INS
        .iter()
        .map(|(name, key)| ((*name).to_owned(), (*key).to_owned()))
        .chain(named.into_iter().filter(not_built_in))
        .map(|(name, key)| {
            let placeholder = format!("{{row.{key}}}");
            (format!("{name} {}", shown(&placeholder)), placeholder)
        })
        .collect()
}

/// Sets the program; a change of program clears the model and the thinking
/// level.
pub fn set_program(draft: &mut OperationDraft, program: Option<AgentProgram>) {
    if draft.program != program {
        draft.model = None;
        draft.effort = None;
    }
    draft.program = program;
}

/// `Default (<program>)` (`Default` with no defaults read), `Claude Code`,
/// `agy`, and `Codex` only when chosen.
pub fn program_items(
    chosen: Option<AgentProgram>,
    defaults: Option<&AgentDefaults>,
) -> Vec<(Option<AgentProgram>, String)> {
    let first = defaults.map_or_else(
        || DEFAULT_LABEL.to_owned(),
        |defaults| format!("{DEFAULT_LABEL} ({})", defaults.program.name()),
    );
    let offered = AgentProgram::ALL
        .into_iter()
        .filter(|program| *program != AgentProgram::Codex || chosen == Some(*program))
        .map(|program| (Some(program), program.name().to_owned()));
    std::iter::once((None, first)).chain(offered).collect()
}

/// [`REPOSITORY_DEFAULT_LABEL`], each repository by its title, and a chosen
/// one no longer added as [`REPOSITORY_GONE_LABEL`].
pub fn repository_items(chosen: Option<RepoId>, repos: &[Repo]) -> Vec<(Option<RepoId>, String)> {
    repository_items_with(REPOSITORY_DEFAULT_LABEL, chosen, repos)
}

/// `default_label` for no repository chosen, each repository by its title,
/// and a chosen one no longer added as [`REPOSITORY_GONE_LABEL`].
pub fn repository_items_with(
    default_label: &str,
    chosen: Option<RepoId>,
    repos: &[Repo],
) -> Vec<(Option<RepoId>, String)> {
    let mut items = vec![(None, default_label.to_owned())];
    items.extend(
        repos
            .iter()
            .map(|repo| (Some(repo.id), repo_title(&repo.path))),
    );
    if let Some(gone) = chosen.filter(|chosen| !repos.iter().any(|repo| repo.id == *chosen)) {
        items.push((Some(gone), REPOSITORY_GONE_LABEL.to_owned()));
    }
    items
}

/// `Default (<n>)`/`Default (No limit)`/`Default`, `No limit`, the choices,
/// and a chosen number off them. `default` is the daemon's default as read
/// (`None` while not read; `Some(None)` is no limit).
pub fn cap_items(
    chosen: CapSetting,
    choices: &[u32],
    default: Option<Option<u32>>,
) -> Vec<(CapSetting, String)> {
    let mut items = vec![
        (CapSetting::Default, default_text(default)),
        (CapSetting::NoLimit, NO_LIMIT_LABEL.to_owned()),
    ];
    items.extend(
        choices
            .iter()
            .map(|n| (CapSetting::Limit(*n), n.to_string())),
    );
    if let CapSetting::Limit(n) = chosen {
        if !choices.contains(&n) {
            items.push((CapSetting::Limit(n), n.to_string()));
        }
    }
    items
}

/// What a cap setting reads as: `<n>`, `No limit`, or the default's text.
pub fn cap_text(setting: CapSetting, default: Option<Option<u32>>) -> String {
    match setting {
        CapSetting::Default => default_text(default),
        CapSetting::NoLimit => NO_LIMIT_LABEL.to_owned(),
        CapSetting::Limit(n) => n.to_string(),
    }
}

/// `Default (<n>)`, `Default (No limit)`, or `Default` while not read.
fn default_text(default: Option<Option<u32>>) -> String {
    match default {
        None => DEFAULT_LABEL.to_owned(),
        Some(None) => format!("{DEFAULT_LABEL} ({NO_LIMIT_LABEL})"),
        Some(Some(n)) => format!("{DEFAULT_LABEL} ({n})"),
    }
}

/// Under the default record cap in Settings.
pub const RECORD_CAP_DEFAULT_HELP: &str = "How many records a prompt-based operation hands its agent in one call, unless the operation says otherwise.";
/// Under the default run cap in Settings.
pub const RUN_CAP_DEFAULT_HELP: &str = "How many times a monitor's operation runs by itself in 24 hours, unless the monitor says otherwise.";

/// `The caps could not be read: <reason>`.
pub fn caps_unread_text(reason: &str) -> String {
    format!("The caps could not be read: {reason}")
}

/// `No limit`, the choices, and `chosen` when it is none of them.
pub fn default_cap_items(chosen: Option<u32>, choices: &[u32]) -> Vec<(Option<u32>, String)> {
    let mut items = vec![(None, NO_LIMIT_LABEL.to_owned())];
    items.extend(choices.iter().map(|n| (Some(*n), n.to_string())));
    if let Some(n) = chosen.filter(|n| !choices.contains(n)) {
        items.push((Some(n), n.to_string()));
    }
    items
}

/// `<n>` or `No limit`.
pub fn default_cap_text(cap: Option<u32>) -> String {
    cap.map_or_else(|| NO_LIMIT_LABEL.to_owned(), |n| n.to_string())
}

/// `Whatever the run cap, No limit included, the daemon on <runtime> starts
/// at most 50 automatic runs in 24 hours, and 3 at once.`, where `runtime`
/// is already a name in a sentence.
pub fn ceiling_text(runtime: &str) -> String {
    format!(
        "Whatever the run cap, No limit included, the daemon on {runtime} starts at most \
         {AUTOMATIC_RUNS_A_DAY} automatic runs in 24 hours, and {AUTOMATIC_AT_ONCE} at once."
    )
}

/// [`INTENT_MODEL_TEXT`] while `Make an intent` is chosen with a model or a
/// thinking level.
pub fn intent_note(draft: &OperationDraft) -> Option<&'static str> {
    (draft.outcome == OperationOutcome::Intent && (draft.model.is_some() || draft.effort.is_some()))
        .then_some(INTENT_MODEL_TEXT)
}

/// `<field> is required.` under each of `Label` and `Prompt` that is blank
/// once trimmed, as the form says of an empty box; none when both hold text.
pub fn blank_problems(values: &Value) -> Vec<Problem> {
    form_fields()
        .into_iter()
        .filter(|field| sent_text(values, &field.key).is_empty())
        .map(|field| Problem {
            text: format!("{} is required.", field.label),
            key: field.key,
        })
        .collect()
}

/// What Save sends: `checked`'s values (the form's own checks of the boxes)
/// when every box holds text once trimmed. `entries` are what the boxes hold,
/// in [`form_fields`]' order.
///
/// # Errors
///
/// Every problem at one press, in the fields' order: those of `checked`,
/// and, for each of `Label` and `Prompt` that is blank once trimmed and not
/// already said, `<field> is required.`.
pub fn checked_values(
    checked: Result<Value, Vec<Problem>>,
    entries: &[Entry],
) -> Result<Value, Vec<Problem>> {
    let fields = form_fields();
    let typed: serde_json::Map<String, Value> = fields
        .iter()
        .zip(entries)
        .filter_map(|(field, entry)| match entry {
            Entry::Text(text) => Some((field.key.clone(), Value::String(text.clone()))),
            Entry::Bool(_) | Entry::Choice(_) => None,
        })
        .collect();
    let blank = blank_problems(&Value::Object(typed));
    match checked {
        Ok(values) if blank.is_empty() => Ok(values),
        Ok(_) => Err(blank),
        Err(said) => {
            let unsaid: Vec<Problem> = blank
                .into_iter()
                .filter(|problem| said.iter().all(|other| other.key != problem.key))
                .collect();
            let mut problems = said;
            problems.extend(unsaid);
            problems.sort_by_key(|problem| fields.iter().position(|f| f.key == problem.key));
            Err(problems)
        }
    }
}

/// Field `key`'s text in `values`, trimmed; empty when it holds none.
fn sent_text(values: &Value, key: &str) -> String {
    values
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// The operation sent: the draft, and the label and prompt
/// `InputForm::values` gave, each trimmed.
pub fn new_operation(draft: &OperationDraft, values: &Value) -> NewPromptOperation {
    NewPromptOperation {
        label: sent_text(values, KEY_LABEL),
        applies_to: draft.applies_to.clone(),
        prompt: sent_text(values, KEY_PROMPT),
        outcome: draft.outcome,
        repository: draft.repository,
        program: draft.program,
        model: draft.model.clone(),
        effort: draft.effort,
        record_cap: draft.record_cap.clone(),
    }
}

/// `Saved the prompt-based operation <label>.`
pub fn saved_text(label: &str) -> String {
    format!(
        "Saved the prompt-based operation {}.",
        shown_text(label, MAX_SHOWN_LABEL_CHARS)
    )
}
