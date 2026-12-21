//! A flow checked the whole way: flow-spec's validator first, so its
//! sentence is the one a person sees; then the schema artifact's shape,
//! which refuses what that validator lets through, chiefly a field it
//! does not know; then the types.

use serde::Deserialize;
use serde_json::Value;

use crate::error::CatalogError;
use crate::shape::flow_shape;
use crate::types::FlowDef;
use crate::validate::{validate_flow, UnsupportedFeature, ValidateOptions};

/// A flow that passed every check, typed, with flow-spec's reports of
/// what it uses that flow-spec's runtime does not run. Only
/// [`check_flow`] makes one, so holding one is proof of the checks.
#[derive(Debug, Clone)]
pub struct CheckedFlow {
    flow: FlowDef,
    unsupported: Vec<UnsupportedFeature>,
}

impl CheckedFlow {
    /// The flow, typed.
    pub fn flow(&self) -> &FlowDef {
        &self.flow
    }

    /// flow-spec's reports of what the flow uses that its runtime does
    /// not run, in flow-spec's order.
    pub fn unsupported(&self) -> &[UnsupportedFeature] {
        &self.unsupported
    }
}

/// flow-spec's validator, then the artifact's shape, then the types.
///
/// # Errors
///
/// The first refusal: flow-spec's sentence, the shape gate's, or, if the
/// types and the artifact were ever to disagree, `{label}: flows[0] could
/// not be read: {error}`.
pub fn check_flow(flow: &Value, label: &str) -> Result<CheckedFlow, CatalogError> {
    let unsupported = validate_flow(flow, label, &ValidateOptions::default())?;
    flow_shape(flow, label)?;
    let typed = FlowDef::deserialize(flow).map_err(|e| {
        CatalogError::new(
            "flows[0]",
            format!("{label}: flows[0] could not be read: {e}"),
        )
    })?;
    Ok(CheckedFlow {
        flow: typed,
        unsupported,
    })
}
