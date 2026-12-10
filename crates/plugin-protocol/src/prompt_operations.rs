//! A plugin's prompt-based operations: the manifest's `[[prompt_operations]]`
//! and the placeholders of a prompt. An operation is a prompt a person runs on
//! records; nothing here runs one.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use smithagents_plugin_sdk::text::hidden;

use crate::actions::is_action_id;
use crate::manifest::{check_text, Manifest, ManifestError, ResourceDecl, MAX_LABEL_CHARS};
use crate::monitors::{is_message_key, MESSAGE_BUILT_INS};
use crate::vocabulary::{Role, Shape};

/// The most operations a plugin declares.
pub const MAX_OPERATIONS_PER_PLUGIN: usize = 16;
/// The most characters of a prompt.
pub const MAX_PROMPT_CHARS: usize = 20_000;
/// The most characters of a value `{row.<key>}` is replaced with.
pub const MAX_ROW_VALUE_CHARS: usize = 256;

/// How many records an operation is called on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationScope {
    Row,
    Selection,
    Dataset,
}

/// What an operation makes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationOutcome {
    #[default]
    Chat,
    Intent,
}

/// `applies_to = { resource = "issue", scope = "row" }`, or `{ shape = "ticket", … }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationAppliesTo {
    #[serde(default)]
    pub resource: Option<String>,
    #[serde(default)]
    pub shape: Option<String>,
    pub scope: OperationScope,
}

/// One `[[prompt_operations]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptOperationDecl {
    /// `^[a-z][a-z0-9_-]{0,31}$`, unique in the plugin.
    pub id: String,
    pub label: String,
    pub applies_to: OperationAppliesTo,
    pub prompt: String,
    #[serde(default)]
    pub outcome: OperationOutcome,
}

/// One placeholder of a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placeholder<'a> {
    Row(&'a str),
    Count,
}

/// Each placeholder of `prompt`, in order: `{row.<key>}` with `<key>` a message key, and
/// `{count}`. Any other text in braces is the prompt's own.
pub fn placeholders(prompt: &str) -> Vec<Placeholder<'_>> {
    let mut found = Vec::new();
    scan(prompt, |piece| {
        if let Piece::Placeholder(p) = piece {
            found.push(p);
        }
    });
    found
}

/// `prompt` with each placeholder replaced by `value(placeholder)`, read once from start to
/// end: what a placeholder is replaced with is never read again.
pub fn substitute(prompt: &str, mut value: impl FnMut(Placeholder<'_>) -> String) -> String {
    let mut text = String::with_capacity(prompt.len());
    scan(prompt, |piece| match piece {
        Piece::Text(plain) => text.push_str(plain),
        Piece::Placeholder(p) => text.push_str(&value(p)),
    });
    text
}

/// What the scanner hands on: text the prompt owns, or a placeholder.
enum Piece<'a> {
    Text(&'a str),
    Placeholder(Placeholder<'a>),
}

/// Reads `prompt` once from start to end, giving `each` the text between
/// placeholders and each placeholder in turn.
fn scan<'a>(prompt: &'a str, mut each: impl FnMut(Piece<'a>)) {
    let mut plain_from = 0;
    for (at, c) in prompt.char_indices() {
        if c != '{' || at < plain_from {
            continue;
        }
        if let Some((placeholder, len)) = placeholder_at(&prompt[at..]) {
            if plain_from < at {
                each(Piece::Text(&prompt[plain_from..at]));
            }
            each(Piece::Placeholder(placeholder));
            plain_from = at + len;
        }
    }
    if plain_from < prompt.len() {
        each(Piece::Text(&prompt[plain_from..]));
    }
}

/// The placeholder `text` starts with, and the bytes it takes: `{count}`, or
/// `{row.<key>}` with `<key>` a message key.
fn placeholder_at(text: &str) -> Option<(Placeholder<'_>, usize)> {
    let inner = text.strip_prefix('{')?;
    if inner.starts_with("count}") {
        return Some((Placeholder::Count, "{count}".len()));
    }
    let after = inner.strip_prefix("row.")?;
    // A key is at most 64 characters, so its closing brace is within 65 bytes.
    let end = after
        .bytes()
        .take(MAX_KEY_BYTES + 1)
        .position(|b| b == b'}')?;
    let key = &after[..end];
    is_message_key(key).then(|| (Placeholder::Row(key), "{row.}".len() + key.len()))
}

/// The most bytes of a key `{row.<key>}` names.
const MAX_KEY_BYTES: usize = 64;

/// Why a prompt is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PromptError {
    #[error("the prompt must be 1 to 20000 characters")]
    Length,
    #[error("the prompt holds a character that draws nothing or reorders the text around it; only line breaks and tabs may")]
    Hidden,
    #[error("the prompt names {{row.{0}}}, but an operation on more than one record is given no record's fields: use {{count}}")]
    RowOutsideRow(String),
    #[error("the prompt names {{count}}, but an operation on one record has no count")]
    CountInRow,
    #[error("the prompt names {{row.{0}}}, which is not a built-in member or a field of what the operation applies to")]
    UnknownKey(String),
}

/// Checks `prompt` for `scope`.
///
/// # Errors
///
/// The first [`PromptError`] found.
pub fn check_prompt(
    prompt: &str,
    scope: OperationScope,
    known: impl Fn(&str) -> bool,
) -> Result<(), PromptError> {
    let chars = prompt.chars().count();
    if chars == 0 || chars > MAX_PROMPT_CHARS || prompt.trim().is_empty() {
        return Err(PromptError::Length);
    }
    if prompt
        .chars()
        .any(|c| hidden(c) && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(PromptError::Hidden);
    }
    for placeholder in placeholders(prompt) {
        match placeholder {
            Placeholder::Row(key) if scope != OperationScope::Row => {
                return Err(PromptError::RowOutsideRow(key.to_owned()));
            }
            Placeholder::Row(key) if !known(key) => {
                return Err(PromptError::UnknownKey(key.to_owned()));
            }
            Placeholder::Count if scope == OperationScope::Row => {
                return Err(PromptError::CountInRow);
            }
            Placeholder::Row(_) | Placeholder::Count => {}
        }
    }
    Ok(())
}

/// The keys `{row.<key>}` may name for a binding: the built-ins
/// ([`MESSAGE_BUILT_INS`]), and for a resource its field keys and the roles it
/// gives a field, for a shape (`None`) every role.
pub fn row_key_known(resource: Option<&ResourceDecl>, key: &str) -> bool {
    if MESSAGE_BUILT_INS.contains(&key) {
        return true;
    }
    let role = Role::parse(key);
    match resource {
        Some(r) => r.field(key).is_some() || role.is_some_and(|role| r.role_field(role).is_some()),
        None => role.is_some(),
    }
}

/// The manifest's `[[prompt_operations]]` against its own resources. Runs once
/// their fields are checked.
pub(crate) fn check_prompt_operations(m: &Manifest) -> Result<(), ManifestError> {
    if m.prompt_operations().len() > MAX_OPERATIONS_PER_PLUGIN {
        return Err(ManifestError::TooManyOperations);
    }
    let mut seen = HashSet::new();
    for (i, d) in m.prompt_operations().iter().enumerate() {
        if !is_action_id(&d.id) {
            return Err(ManifestError::BadOperationId(d.id.clone()));
        }
        if !seen.insert(d.id.as_str()) {
            return Err(ManifestError::DuplicateOperationId(d.id.clone()));
        }
        check_operation(i, d, m)?;
    }
    Ok(())
}

/// The operation `d`, the `i`th of `m`, whose id is checked: its label, what it
/// applies to and its prompt.
fn check_operation(i: usize, d: &PromptOperationDecl, m: &Manifest) -> Result<(), ManifestError> {
    check_text(&d.label, MAX_LABEL_CHARS, || {
        format!("prompt_operations[{i}].label")
    })?;
    let target = || ManifestError::OperationTarget {
        operation: d.id.clone(),
    };
    let resource = match (&d.applies_to.resource, &d.applies_to.shape) {
        (Some(kind), None) => Some(m.resource(kind).ok_or_else(target)?),
        (None, Some(shape)) => {
            Shape::parse(shape).ok_or_else(target)?;
            None
        }
        _ => return Err(target()),
    };
    check_prompt(&d.prompt, d.applies_to.scope, |key| {
        row_key_known(resource, key)
    })
    .map_err(|why| ManifestError::OperationPrompt {
        operation: d.id.clone(),
        why,
    })
}
