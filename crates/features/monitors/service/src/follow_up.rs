//! What a monitor asks when one of its alerts opens: the operation a person
//! set it to run. The monitors know only this trait; the operations part
//! answers it.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_protocol::monitor::{Alert, Monitor};

/// What runs a monitor's operation when one of its alerts opens.
#[async_trait]
pub trait AlertFollowUps: Send + Sync {
    /// `alert` of `monitor` opened, and neither is muted. Called under the
    /// evaluation lock: it decides whether the operation may run, records
    /// why not, and returns. It never calls the monitor service.
    async fn opened(&self, monitor: &Monitor, alert: &Alert, now: DateTime<Utc>);

    /// Each minute, under the evaluation lock: the enabled monitors' open
    /// alerts, as presented (muted or not), so a follow-up can try again what
    /// waits on one of them. It never calls the monitor service.
    async fn minute(&self, _open: &[(Monitor, Alert)], _now: DateTime<Utc>) {}
}
