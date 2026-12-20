//! The two features' states a shell's services still hold by type, as the
//! features made them ([`super::StateParts`]): the intents' and the
//! plugins', which the shell's own views still read (the rail, the bottom
//! pane and the facade's record) until those reads go.

use gpui_kit::Entity;

use super::parts::FeatureParts;
use super::{IntentsState, PluginsState};

/// The features' states a shell's services hold by type.
pub(crate) struct FeatureStates {
    pub(crate) intents: Entity<IntentsState>,
    pub(crate) plugins: Entity<PluginsState>,
}

impl FeatureStates {
    /// The states the features provided in `parts`.
    pub(crate) fn of(parts: &FeatureParts) -> Self {
        fn state<T: 'static>(parts: &FeatureParts) -> Entity<T> {
            parts.expect::<Entity<T>>().unwrap_or_else(|| {
                panic!(
                    "a shell was made with no {} state",
                    std::any::type_name::<T>()
                )
            })
        }
        Self {
            intents: state(parts),
            plugins: state(parts),
        }
    }
}
