//! The run setting: how many agent steps of one run work at once. It is
//! read at every event, so a change applies to live runs at their next one.

use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::flow_run::FlowRunSettings;

use super::{FlowRunError, FlowRuns};

/// The setting's key in the store.
pub const FLOW_RUN_SETTINGS_KEY: &str = "flow_run_settings";
/// What a run's agents at once may be.
pub const AGENTS_AT_ONCE: std::ops::RangeInclusive<u32> = 1..=16;

impl FlowRuns {
    /// The stored setting, or the default; a stored value outside 1 to 16,
    /// or one that does not read, reads as the default.
    ///
    /// # Errors
    ///
    /// `Store`.
    pub async fn settings(&self) -> Result<FlowRunSettings, FlowRunError> {
        match self
            .parts()
            .store
            .get_setting::<FlowRunSettings>(FLOW_RUN_SETTINGS_KEY)
            .await
        {
            Ok(Some(settings)) if AGENTS_AT_ONCE.contains(&settings.agents_at_once) => Ok(settings),
            Ok(_) | Err(StoreError::Corrupt(_)) => Ok(FlowRunSettings::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Stores `settings` and answers them.
    ///
    /// # Errors
    ///
    /// `InvalidSettings` outside 1 to 16; `Store`.
    pub async fn set_settings(
        &self,
        settings: FlowRunSettings,
    ) -> Result<FlowRunSettings, FlowRunError> {
        if !AGENTS_AT_ONCE.contains(&settings.agents_at_once) {
            return Err(FlowRunError::InvalidSettings);
        }
        self.parts()
            .store
            .set_setting(FLOW_RUN_SETTINGS_KEY, &settings)
            .await?;
        Ok(settings)
    }
}
