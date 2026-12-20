//! The shape gate: a flow, or a run's record, checked against flow-spec's
//! generated schema artifact, read in place as JSON Schema draft-07.
//!
//! flow-spec's own validator ignores fields it does not know, so a
//! misspelled field (`"systemprompt"` in an agent) would be silently lost.
//! The artifact refuses it. flow-spec has no sentence for such a refusal,
//! so a gate failure reads `{label}: {path} does not match flow-spec's
//! schema: {detail}`, where `{path}` is the failing place written as
//! flow-spec writes places (`flows[0].nodes[1].config`) and `{detail}` is
//! the schema checker's message for the first failure.
//!
//! Under an `anyOf` (a step's `config`, a publish step's actions) the
//! checker's own message names no field, so the failure reported is the
//! one of the branch the value was meant to be: not one whose
//! discriminator (`kind`, `action`, `type`) it fails, and of those the
//! one it got furthest into. The detail never quotes a value of the flow
//! (each reads as `value`), since a value can be a system prompt or a
//! script's `env`, and it is cut to [`DETAIL_MAX_CHARS`] characters.

use std::sync::LazyLock;

use jsonschema::error::ValidationErrorKind;
use jsonschema::{ValidationError, Validator};
use serde_json::{json, Value};

use crate::error::CatalogError;

/// flow-spec's generated JSON Schema artifact, as flow-spec ships it.
pub const SCHEMA_ARTIFACT: &str =
    include_str!("../../../../platform/harness/flow-spec/schema/flow-spec.schema.json");

/// A shape of the artifact the gate checks against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Flow,
    Catalog,
    RunState,
    RejectionPayload,
    ApprovalRequest,
    ApprovalResume,
    NodeExit,
}

impl Shape {
    const ALL: [Shape; 7] = [
        Shape::Flow,
        Shape::Catalog,
        Shape::RunState,
        Shape::RejectionPayload,
        Shape::ApprovalRequest,
        Shape::ApprovalResume,
        Shape::NodeExit,
    ];

    /// The artifact's definition this shape is.
    pub fn definition(self) -> &'static str {
        match self {
            Shape::Flow => "FlowDef",
            Shape::Catalog => "Catalog",
            Shape::RunState => "FlowRunState",
            Shape::RejectionPayload => "RejectionPayload",
            Shape::ApprovalRequest => "ApprovalRequest",
            Shape::ApprovalResume => "ApprovalResume",
            Shape::NodeExit => "NodeExit",
        }
    }
}

/// The most characters of a gate failure's detail.
pub const DETAIL_MAX_CHARS: usize = 300;

/// Discriminators: a branch failing one of these at its top is not the
/// branch the value was meant to be.
const DISCRIMINATORS: [&str; 3] = ["kind", "action", "type"];

/// A value that does not fit its shape: the JSON pointer of the first
/// failing place (`"/nodes/1/config"`, `""` at the top) and the checker's
/// message for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeError {
    pub pointer: String,
    pub detail: String,
}

/// One validator per shape, each built once, in `Shape::ALL`'s order.
static VALIDATORS: LazyLock<Vec<Result<Validator, String>>> = LazyLock::new(|| {
    let artifact: Value = match serde_json::from_str(SCHEMA_ARTIFACT) {
        Ok(artifact) => artifact,
        Err(e) => return Shape::ALL.iter().map(|_| Err(e.to_string())).collect(),
    };
    Shape::ALL
        .iter()
        .map(|shape| {
            let root = json!({
                "$schema": artifact["$schema"],
                "$ref": format!("#/definitions/{}", shape.definition()),
                "definitions": artifact["definitions"],
            });
            jsonschema::draft7::new(&root).map_err(|e| e.to_string())
        })
        .collect()
});

/// Checks `value` against the artifact's definition for `shape`.
///
/// # Errors
///
/// The first place that does not fit, with the checker's message; or, if
/// the artifact itself cannot be read, a `ShapeError` at `""` saying so.
pub fn shape_check(shape: Shape, value: &Value) -> Result<(), ShapeError> {
    // `Shape::ALL` lists the shapes in their declared order.
    let validator = match VALIDATORS.get(shape as usize) {
        Some(Ok(validator)) => validator,
        Some(Err(e)) => return Err(unreadable(e)),
        None => return Err(unreadable("no validator was built")),
    };
    validator.validate(value).map_err(|e| {
        let meant = meant(&e);
        ShapeError {
            pointer: meant.instance_path().as_str().to_owned(),
            detail: cut(&meant.masked().to_string(), DETAIL_MAX_CHARS),
        }
    })
}

/// `error`, or under an `anyOf` or `oneOf` the error of the branch the
/// value was meant to be, followed down: of the branches whose
/// discriminator it does not fail, the one with the deepest error, then
/// the one with fewest errors. `error` itself when no branch is left.
fn meant<'e, 'a>(error: &'e ValidationError<'a>) -> &'e ValidationError<'a> {
    let (ValidationErrorKind::AnyOf { context } | ValidationErrorKind::OneOfNotValid { context }) =
        error.kind()
    else {
        return error;
    };
    let base = error.instance_path().as_str();
    let fails_discriminator = |branch: &[ValidationError<'static>]| {
        branch.iter().any(|e| {
            matches!(
                e.kind(),
                ValidationErrorKind::Constant { .. } | ValidationErrorKind::Enum { .. }
            ) && e
                .instance_path()
                .as_str()
                .strip_prefix(base)
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|key| DISCRIMINATORS.contains(&key))
        })
    };
    let depth = |e: &ValidationError<'static>| e.instance_path().as_str().matches('/').count();
    let deepest = |branch: &'e [ValidationError<'static>]| branch.iter().max_by_key(|e| depth(e));
    let chosen = context
        .iter()
        .filter(|branch| !branch.is_empty() && !fails_discriminator(branch))
        .filter_map(|branch| deepest(branch).map(|e| (e, branch.len())))
        .max_by(|(a, a_len), (b, b_len)| depth(a).cmp(&depth(b)).then_with(|| b_len.cmp(a_len)));
    match chosen {
        Some((e, _)) => meant(e),
        None => error,
    }
}

/// `text` cut to at most `max` characters, on a character boundary, with
/// `…` at the cut.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut kept: String = text.chars().take(max.saturating_sub(1)).collect();
    kept.push('…');
    kept
}

fn unreadable(why: &str) -> ShapeError {
    ShapeError {
        pointer: String::new(),
        detail: format!("flow-spec's schema could not be read: {why}"),
    }
}

/// Checks one flow against the artifact's `FlowDef`, answering as the
/// validator answers: a place under `flows[0]` and a sentence that starts
/// with `label`.
///
/// # Errors
///
/// The first place that does not fit, as a [`CatalogError`].
pub fn flow_shape(flow: &Value, label: &str) -> Result<(), CatalogError> {
    shape_check(Shape::Flow, flow).map_err(|e| {
        let path = format!("flows[0]{}", pointer_to_path(&e.pointer));
        let message = format!(
            "{label}: {path} does not match flow-spec's schema: {}",
            e.detail
        );
        CatalogError::new(path, message)
    })
}

/// A JSON pointer written as flow-spec writes a place: each all-digit
/// segment as `[n]`, every other as `.name`, with `~1` and `~0` decoded.
pub fn pointer_to_path(pointer: &str) -> String {
    let mut path = String::new();
    for segment in pointer.split('/').skip(1) {
        let segment = segment.replace("~1", "/").replace("~0", "~");
        if !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit()) {
            path.push('[');
            path.push_str(&segment);
            path.push(']');
        } else {
            path.push('.');
            path.push_str(&segment);
        }
    }
    path
}
