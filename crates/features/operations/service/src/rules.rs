//! The checks of a person's operation, and a plugin's declared operation as
//! the wire shows it.

use helmsmith_plugin_protocol::{
    check_prompt, row_key_known, OperationOutcome as DeclOutcome, OperationScope as DeclScope,
    ResourceDecl, Role, Shape, MESSAGE_BUILT_INS,
};
use helmsmith_protocol::agent::{is_model_name, Isolation, INVALID_MODEL};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::monitor::{Monitor, MonitorKind, MonitorTarget, Watched};
use helmsmith_protocol::prompt_operation::{
    CapSetting, NewPromptOperation, OperationAppliesTo, OperationOutcome, OperationScope,
    OperationTarget, PromptOperation, PromptOperationOrigin, MAX_RECORD_CAP,
};
use helmsmith_protocol::sandbox::SandboxKind;
use helmsmith_protocol::text::hidden;

use super::records::Source;
use super::OperationError;
use helmsmith_kernel::store::Store;
use helmsmith_plugins_service::DeclaredOperation;
use helmsmith_repositories_service::rows::repos::RepoRows;

/// The most characters of an operation's label.
const MAX_LABEL_CHARS: usize = 128;
const BAD_LABEL: &str = "the label must be 1 to 128 characters with no hidden characters";
const NO_PLUGIN: &str = "no such plugin";
const NO_RESOURCE: &str = "no such resource";
const NO_SHAPE: &str = "no such shape";
const NO_REPOSITORY: &str = "no such repository";
const NEEDS_PROGRAM: &str = "a model or a thinking level needs a program";
/// A follow-up's note, and after `not run: ` its automatic call's reason,
/// when the operation it names is gone.
pub(super) const OPERATION_GONE: &str = "the operation this monitor names no longer exists";
/// The same when the operation no longer applies to what the monitor
/// watches.
pub(super) const NO_LONGER_APPLIES: &str =
    "the operation no longer applies to what this monitor watches";
const EACH_TAKES_A_ROW: &str = "an each monitor runs an operation on one record";
const COUNT_TAKES_A_VIEW: &str = "a count monitor runs an operation on the records of a view";
const NOT_WHAT_IT_WATCHES: &str = "this operation does not apply to what this monitor watches";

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

/// A call's check of `op`'s prompt again, as this daemon reads its
/// resources now (overrides included). An operation on a resource is
/// checked against each resource its records came from (`sources`): a key
/// that no longer names anything of it (a role an override took away, a
/// field a plugin's update dropped) refuses the call. An operation on a
/// shape is checked against the shape's resources among `watched`: a role
/// that none of them gives a field any more refuses the call, while one
/// that only the record's own resource leaves unfilled reads empty. With no
/// source, an operation on a resource meets the rules that need none (the
/// length, the hidden characters, the scope's placeholders).
///
/// # Errors
///
/// [`OperationError::InvalidCall`] with the prompt's own sentence, which
/// quotes nothing but a checked key.
pub(crate) fn check_call_prompt(
    op: &PromptOperation,
    sources: &[Source],
    watched: &[Watched],
) -> Result<(), OperationError> {
    let scope = to_decl_scope(op.applies_to.scope);
    let check = |known: &dyn Fn(&str) -> bool| check_prompt(&op.prompt, scope, known);
    let checked = match &op.applies_to.target {
        target @ OperationTarget::Shape { .. } => {
            let of_shape: Vec<&ResourceDecl> = watched
                .iter()
                .filter(|w| applies(target, &w.plugin_id, &w.decl))
                .map(|w| &w.decl)
                .collect();
            check(&|key| shape_key_known(&of_shape, key))
        }
        OperationTarget::Resource { .. } if sources.is_empty() => {
            check(&|key| row_key_known(None, key))
        }
        OperationTarget::Resource { .. } => sources
            .iter()
            .try_for_each(|s| check(&|key| row_key_known(Some(&s.decl), key))),
    };
    checked.map_err(|why| OperationError::InvalidCall(why.to_string()))
}

/// Whether `{row.<key>}` names something over a shape whose resources are
/// `of_shape`: a built-in member, or a role one of them gives a field.
fn shape_key_known(of_shape: &[&ResourceDecl], key: &str) -> bool {
    MESSAGE_BUILT_INS.contains(&key)
        || Role::parse(key)
            .is_some_and(|role| of_shape.iter().any(|d| d.role_field(role).is_some()))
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

/// The refusal of a `what` cap past its bounds, 1 to `most`: an operation's
/// record cap, a follow-up's run cap, and the caps' defaults (which add that
/// null is no limit).
pub(crate) fn cap_range(what: &str, most: u32) -> String {
    format!("a {what} cap is 1 to {most}")
}

fn check_record_cap(cap: &CapSetting) -> Result<(), OperationError> {
    match cap {
        CapSetting::Limit(n) if !(1..=MAX_RECORD_CAP).contains(n) => {
            Err(OperationError::Invalid(cap_range("record", MAX_RECORD_CAP)))
        }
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

/// Whether an operation's target takes the records a monitor over `target`
/// watches: the monitor's resource (`watched` as this daemon reads it now)
/// or that resource's shape, or, for a shape monitor, the same shape.
pub(crate) fn takes_monitor_target(
    op: &OperationTarget,
    target: &MonitorTarget,
    watched: &[Watched],
) -> bool {
    match (op, target) {
        (OperationTarget::Shape { shape: a }, MonitorTarget::Shape { shape: b }) => a == b,
        (OperationTarget::Resource { .. }, MonitorTarget::Shape { .. }) => false,
        (
            op,
            MonitorTarget::Resource {
                plugin_id,
                resource,
            },
        ) => watched
            .iter()
            .find(|w| w.plugin_id == *plugin_id && w.decl.kind == *resource)
            .is_some_and(|w| applies(op, plugin_id, &w.decl)),
    }
}

/// Whether `op` may run when `monitor` alerts: `each` with a `row`
/// operation, `count` with a `dataset` one, over the monitor's resource (or
/// that resource's shape), or, for a shape monitor, a shape operation of the
/// same shape. The `Err` is the Texts table's sentence.
pub(crate) fn applies_to_monitor(
    op: &PromptOperation,
    monitor: &Monitor,
    watched: &[Watched],
) -> Result<(), &'static str> {
    match (monitor.kind, op.applies_to.scope) {
        (MonitorKind::Each, OperationScope::Row)
        | (MonitorKind::Count, OperationScope::Dataset) => {}
        (MonitorKind::Each, _) => return Err(EACH_TAKES_A_ROW),
        (MonitorKind::Count, _) => return Err(COUNT_TAKES_A_VIEW),
    }
    if takes_monitor_target(&op.applies_to.target, &monitor.target, watched) {
        Ok(())
    } else {
        Err(NOT_WHAT_IT_WATCHES)
    }
}

/// Whether an automatic `chat` run may start an agent placed so: in a
/// container, or in a sandbox as a worktree agent (a sandboxed folder
/// agent's folder is writable, its git folder included, so it could leave a
/// hook for whatever git later runs there).
pub(crate) fn automatic_place(isolation: Isolation, sandbox: Option<SandboxKind>) -> bool {
    match isolation {
        Isolation::Container => true,
        Isolation::Worktree => sandbox.is_some(),
        Isolation::Folder => false,
    }
}

/// Whether this daemon's defaults alone put every new agent in a folder of
/// this computer with no sandbox: the default isolation is not `Container`
/// and no sandbox is the default.
pub(crate) fn defaults_refuse_automatic_chat(defaults: &AgentDefaults) -> bool {
    defaults.isolation.default != Isolation::Container
        && defaults.isolation.sandbox.default.is_none()
}

/// Whether an automatic run may make an intent, by default: true, so an
/// automatic `intent` run makes its intent. Its polish passes run on this
/// computer with nobody present, held to the repository's folder by Claude
/// Code's restricted run, which real runs showed refusing a read outside
/// it. False refuses every automatic `intent` run, in every place, with its
/// own sentence.
pub(crate) const AUTOMATIC_INTENTS: bool = true;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_automatic_run_starts_an_agent_only_in_a_container_or_a_sandboxed_worktree() {
        let sandbox = Some(SandboxKind::DockerSandboxes);
        assert!(automatic_place(Isolation::Container, None));
        assert!(automatic_place(Isolation::Worktree, sandbox));
        assert!(!automatic_place(Isolation::Worktree, None));
        // A sandboxed folder agent could leave a hook in the folder's git.
        assert!(!automatic_place(Isolation::Folder, sandbox));
        assert!(!automatic_place(Isolation::Folder, None));
    }

    #[test]
    fn defaults_with_neither_a_container_nor_a_sandbox_refuse_an_automatic_chat() {
        let mut defaults = AgentDefaults::default();
        assert!(defaults_refuse_automatic_chat(&defaults));
        defaults.isolation.sandbox.default = Some(SandboxKind::StrandsBox);
        assert!(!defaults_refuse_automatic_chat(&defaults));
        defaults.isolation.sandbox.default = None;
        defaults.isolation.default = Isolation::Container;
        assert!(!defaults_refuse_automatic_chat(&defaults));
    }
}
