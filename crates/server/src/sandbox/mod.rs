//! The sandbox a guarded agent runs in: the settings that choose and
//! configure it, and the seam each sandbox tool's code plugs into.

mod contract;
pub mod docker_sandboxes;
#[cfg(any(test, feature = "test-util"))]
pub mod fake;
pub mod lookup;
pub mod machine;
pub mod record;
pub mod record_store;
pub mod routes;
pub mod service;
pub mod settings;
pub mod strands_box;

pub use contract::*;
pub use lookup::NO_SANDBOX_LOOKUP;
pub use service::SandboxService;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use helmsmith_protocol::sandbox::SandboxKind;

/// The adapters this build has; empty until an adapter is built in.
#[derive(Clone, Default)]
pub struct SandboxAdapters(BTreeMap<SandboxKind, Arc<dyn SandboxAdapter>>);

impl SandboxAdapters {
    /// These adapters and `adapter` for `kind`, which replaces any it had.
    #[must_use]
    pub fn with(mut self, kind: SandboxKind, adapter: Arc<dyn SandboxAdapter>) -> SandboxAdapters {
        self.0.insert(kind, adapter);
        self
    }

    /// The adapter of `kind`, when this build has one.
    pub fn get(&self, kind: SandboxKind) -> Option<Arc<dyn SandboxAdapter>> {
        self.0.get(&kind).map(Arc::clone)
    }

    /// Each adapter's kind and the programs it wraps, in kind order.
    pub fn words(&self) -> Vec<AdapterWords> {
        self.0
            .iter()
            .map(|(kind, adapter)| AdapterWords {
                kind: *kind,
                wraps: adapter.wraps(),
            })
            .collect()
    }
}

impl fmt::Debug for SandboxAdapters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SandboxAdapters")
            .field(&self.0.keys().collect::<Vec<_>>())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use helmsmith_protocol::agent::AgentProgram;
    use helmsmith_protocol::sandbox::{SandboxKind, SandboxState};

    use super::*;

    #[test]
    fn the_adapters_give_their_words() {
        let fake = Arc::new(fake::FakeSandbox::new());
        let adapters = SandboxAdapters::default().with(SandboxKind::StrandsBox, fake);
        assert_eq!(
            adapters.words(),
            [AdapterWords {
                kind: SandboxKind::StrandsBox,
                wraps: vec![AgentProgram::ClaudeCode]
            }]
        );
        assert!(adapters.get(SandboxKind::StrandsBox).is_some());
        assert!(adapters.get(SandboxKind::DockerSandboxes).is_none());
        assert!(SandboxAdapters::default().words().is_empty());
        assert_eq!(ToolAnswer::default().state, SandboxState::Unknown);
    }
}
