//! The one error a flow file is refused with.

/// A flow or catalog flow-spec refuses: `message` is flow-spec's whole
/// sentence, its label and path prefix included; `path` is the place
/// alone (`flows[0].nodes[2].config.toolId`, or `""` at the catalog's
/// top).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct CatalogError {
    pub path: String,
    pub message: String,
}

impl CatalogError {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}
