//! The checks of a person's operation, and a plugin's declared operation as
//! the wire shows it.

use smithagents_core::agent::{is_model_name, INVALID_MODEL};
use smithagents_core::prompt_operation::{
    CapSetting, NewPromptOperation, OperationAppliesTo, OperationOutcome, OperationScope,
    OperationTarget, PromptOperation, PromptOperationOrigin, MAX_RECORD_CAP,
};
use smithagents_core::text::hidden;
use smithagents_plugin_protocol::{
    check_prompt, row_key_known, OperationOutcome as DeclOutcome, OperationScope as DeclScope,
    ResourceDecl, Shape,
};

use super::OperationError;
use crate::monitors::Watched;
use crate::plugins::DeclaredOperation;
use crate::store::Store;

/// The most characters of an operation's label.
const MAX_LABEL_CHARS: usize = 128;
const BAD_LABEL: &str = "the label must be 1 to 128 characters with no hidden characters";
const NO_PLUGIN: &str = "no such plugin";
const NO_RESOURCE: &str = "no such resource";
const NO_SHAPE: &str = "no such shape";
const NO_REPOSITORY: &str = "no such repository";
const NEEDS_PROGRAM: &str = "a model or a thinking level needs a program";

fn invalid(why: &str) -> OperationError {
    OperationError::Invalid(why.to_owned())
}

/// The checks of a person's operation, in this order: the label (1 to 128
/// characters, none hidden), the target (the plugin is one this daemon holds
/// and declares the resource, or `Shape::parse` knows the shape), the prompt
/// ([`check_prompt`] over the effective declaration), the repository (added
/// here), the model and effort (a program first; [`is_model_name`]), the
/// record cap (1 to 100,000).
///
/// # Errors
///
/// [`OperationError::Invalid`] with the first rule broken, its sentence quoting
/// nothing the person wrote but a checked key; [`OperationError::Store`] when
/// the repository cannot be looked up.
pub(crate) async fn check_new(
    store: &Store,
    watched: &[Watched],
    new: &NewPromptOperation,
) -> Result<(), OperationError> {
    check_label(&new.label)?;
    let decl = check_target(&new.applies_to.target, watched)?;
    check_prompt(&new.prompt, to_decl_scope(new.applies_to.scope), |key| {
        row_key_known(decl, key)
    })
    .map_err(|why| OperationError::Invalid(why.to_string()))?;
    if let Some(id) = new.repository {
        if store.get_repo(id).await?.is_none() {
            return Err(invalid(NO_REPOSITORY));
        }
    }
    check_turn_settings(new)?;
    check_record_cap(&new.record_cap)
}

/// The label: shown text of 1 to 128 characters, none of them hidden.
fn check_label(label: &str) -> Result<(), OperationError> {
    let bad = label.trim().is_empty()
        || label.chars().count() > MAX_LABEL_CHARS
        || label.chars().any(hidden);
    if bad {
        return Err(invalid(BAD_LABEL));
    }
    Ok(())
}

/// The resource a target names, as this daemon reads it now (`None` for a
/// shape): the plugin must be held and declare the resource, the shape known.
fn check_target<'a>(
    target: &OperationTarget,
    watched: &'a [Watched],
) -> Result<Option<&'a ResourceDecl>, OperationError> {
    match target {
        OperationTarget::Resource { plugin_id, .. } => {
            if !watched.iter().any(|w| w.plugin_id == *plugin_id) {
                return Err(invalid(NO_PLUGIN));
            }
            watched
                .iter()
                .find(|w| applies(target, &w.plugin_id, &w.decl))
                .map(|w| Some(&w.decl))
                .ok_or_else(|| invalid(NO_RESOURCE))
        }
        OperationTarget::Shape { shape } => {
            Shape::parse(shape).ok_or_else(|| invalid(NO_SHAPE))?;
            Ok(None)
        }
    }
}

/// A model and a thinking level are one program's: they need a program, and
/// a model must be a model name.
fn check_turn_settings(new: &NewPromptOperation) -> Result<(), OperationError> {
    if (new.model.is_some() || new.effort.is_some()) && new.program.is_none() {
        return Err(invalid(NEEDS_PROGRAM));
    }
    if new.model.as_deref().is_some_and(|m| !is_model_name(m)) {
        return Err(invalid(INVALID_MODEL));
    }
    Ok(())
}

fn check_record_cap(cap: &CapSetting) -> Result<(), OperationError> {
    match cap {
        CapSetting::Limit(n) if !(1..=MAX_RECORD_CAP).contains(n) => Err(OperationError::Invalid(
            format!("a record cap is 1 to {MAX_RECORD_CAP}"),
        )),
        _ => Ok(()),
    }
}

/// Whether an operation's target takes records of `plugin_id`'s `decl`.
pub(crate) fn applies(target: &OperationTarget, plugin_id: &str, decl: &ResourceDecl) -> bool {
    match target {
        OperationTarget::Resource {
            plugin_id: p,
            resource,
        } => p == plugin_id && *resource == decl.kind,
        OperationTarget::Shape { shape } => decl.shape.as_deref() == Some(shape.as_str()),
    }
}

/// A plugin's declared operation as the wire shows it: id `<plugin>:<id>`,
/// origin `plugin`, the target `Resource { plugin_id, resource }` or
/// `Shape { shape }`, no repository, program, model or effort, record cap
/// `Default`.
pub(crate) fn declared(d: &DeclaredOperation) -> PromptOperation {
    let target = match (&d.decl.applies_to.resource, &d.decl.applies_to.shape) {
        (Some(resource), _) => OperationTarget::Resource {
            plugin_id: d.plugin_id.clone(),
            resource: resource.clone(),
        },
        (None, shape) => OperationTarget::Shape {
            shape: shape.clone().unwrap_or_default(),
        },
    };
    PromptOperation {
        id: format!("{}:{}", d.plugin_id, d.decl.id),
        origin: PromptOperationOrigin::Plugin {
            plugin_id: d.plugin_id.clone(),
        },
        label: d.decl.label.clone(),
        applies_to: OperationAppliesTo {
            target,
            scope: from_decl_scope(d.decl.applies_to.scope),
        },
        prompt: d.decl.prompt.clone(),
        outcome: match d.decl.outcome {
            DeclOutcome::Chat => OperationOutcome::Chat,
            DeclOutcome::Intent => OperationOutcome::Intent,
        },
        repository: None,
        program: None,
        model: None,
        effort: None,
        record_cap: CapSetting::Default,
    }
}

/// A person's operation `new`, stored as `id`, as the wire shows it.
pub(crate) fn user(id: &str, new: &NewPromptOperation) -> PromptOperation {
    PromptOperation {
        id: id.to_owned(),
        origin: PromptOperationOrigin::User,
        label: new.label.clone(),
        applies_to: new.applies_to.clone(),
        prompt: new.prompt.clone(),
        outcome: new.outcome,
        repository: new.repository,
        program: new.program,
        model: new.model.clone(),
        effort: new.effort,
        record_cap: new.record_cap.clone(),
    }
}

fn to_decl_scope(scope: OperationScope) -> DeclScope {
    match scope {
        OperationScope::Row => DeclScope::Row,
        OperationScope::Selection => DeclScope::Selection,
        OperationScope::Dataset => DeclScope::Dataset,
    }
}

fn from_decl_scope(scope: DeclScope) -> OperationScope {
    match scope {
        DeclScope::Row => OperationScope::Row,
        DeclScope::Selection => OperationScope::Selection,
        DeclScope::Dataset => OperationScope::Dataset,
    }
}
