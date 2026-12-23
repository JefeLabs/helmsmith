//! An alert's automatic call refused by the slot waits, `waiting`, and is
//! tried again at each monitors' minute while its alert stays open and
//! unmuted, at most [`ALERT_WAIT_WITHIN`] after it was written. Every check of
//! an opened alert runs again (its own row is not its record's run of the
//! day); the slot refusing again leaves it waiting, and no younger call is
//! started after it, since every one would be refused alike. The walk still
//! goes on through the younger calls to end those that can never start: an
//! alert that ended, a window that passed, an operation gone, changed or no
//! longer the monitor's. An operation changed while its call waited (its
//! outcome or label) ends the call: it never starts with what it was written
//! with.

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::monitor::{Alert, Monitor};
use helmsmith_protocol::plugin::RecordRef;
use helmsmith_protocol::prompt_operation::{CallStarter, CallState, OperationCall};
use tokio::sync::OwnedMutexGuard;

use super::super::rules::{NO_LONGER_APPLIES, OPERATION_GONE};
use super::super::OperationError;
use super::{logged_not_run, AutomaticRuns, Claimed, Refused};
use crate::rows::operations::OperationRows;

/// How long after it was written a waiting call may still start.
pub const ALERT_WAIT_WITHIN: TimeDelta = TimeDelta::hours(24);
const ALERT_ENDED: &str = "the alert recovered or was muted before a slot was free";
const NO_SLOT_IN_TIME: &str = "no slot was free within 24 hours of the alert";
const OPERATION_CHANGED: &str = "the operation changed while it waited";

/// What a try of one waiting call came to.
enum Tried {
    /// Started, or ended `not_run`: the walk goes on.
    Done,
    /// The slot refused it again: it waits, and so does every younger call.
    StillWaits,
}

/// The open, unmuted alert `alert_id` among `open` with its monitor, while
/// `call` is within its window; else why the call ends.
fn ended<'a>(
    open: &'a [(Monitor, Alert)],
    alert_id: helmsmith_protocol::ids::AlertId,
    call: &OperationCall,
    now: DateTime<Utc>,
) -> Result<(&'a Monitor, &'a Alert), Refused> {
    match open.iter().find(|(_, alert)| alert.id == alert_id) {
        Some((_, alert)) if alert.muted => Err(Refused::new("alert_ended", ALERT_ENDED)),
        None => Err(Refused::new("alert_ended", ALERT_ENDED)),
        Some(_) if now.signed_duration_since(call.created_at) > ALERT_WAIT_WITHIN => {
            Err(Refused::new("no_slot_in_time", NO_SLOT_IN_TIME))
        }
        Some((monitor, alert)) => Ok((monitor, alert)),
    }
}

impl AutomaticRuns {
    /// Each waiting call, oldest first, under the shared lock. Once the slot
    /// refuses one again, the younger ones are only ended when they can
    /// never start, never claimed. `open` is the enabled monitors' open
    /// alerts, as presented.
    pub(super) async fn retry_waiting(&self, open: &[(Monitor, Alert)], now: DateTime<Utc>) {
        let waiting = match self.svc.store.waiting_calls().await {
            Ok(waiting) => waiting,
            Err(e) => {
                tracing::warn!(
                    class = e.class(),
                    "the waiting operations' calls could not be read"
                );
                return;
            }
        };
        let mut slot_full = false;
        for call in waiting {
            let CallStarter::Alert { alert_id, .. } = &call.started_by else {
                continue;
            };
            let alert_id = *alert_id;
            let starts = self.gate.starts().mutex().lock_owned().await;
            let id = call.id;
            let tried = match ended(open, alert_id, &call, now) {
                Ok((monitor, alert)) => {
                    self.retry(monitor, alert, call, now, starts, slot_full)
                        .await
                }
                Err(refused) => self.end_waiting(call, refused).await,
            };
            match tried {
                Ok(Tried::Done) => {}
                Ok(Tried::StillWaits) => slot_full = true,
                Err(e) => tracing::warn!(
                    call = %id,
                    reason = e.reason(),
                    "a waiting operation's call could not be tried again"
                ),
            }
        }
    }

    /// Every check of `opened` again for the waiting `call` of `alert`:
    /// the slot refusing again leaves it waiting; another refusal ends it
    /// `not_run`; none claims it, the same row, and its run goes on. With
    /// `slot_full` (an older call found the slot full this minute), only the
    /// operation is checked: one gone, changed or no longer the monitor's
    /// ends the call; else it waits on.
    async fn retry(
        &self,
        monitor: &Monitor,
        alert: &Alert,
        call: OperationCall,
        now: DateTime<Utc>,
        starts: OwnedMutexGuard<()>,
        slot_full: bool,
    ) -> Result<Tried, OperationError> {
        let on_alert = match self.follow_up_of(monitor).await? {
            Some(on_alert) if on_alert.operation_id == call.operation_id => on_alert,
            _ => {
                let refused = Refused::new("operation_not_applies", NO_LONGER_APPLIES);
                return self.end_waiting(call, refused).await;
            }
        };
        let op = match self.svc.get(&call.operation_id).await {
            Err(OperationError::NotFound) => {
                let refused = Refused::new("operation_gone", OPERATION_GONE);
                return self.end_waiting(call, refused).await;
            }
            other => other?,
        };
        // The call was written with the operation as it was then: one
        // changed since never starts with the old one's words or outcome.
        if op.outcome != call.outcome || op.label != call.label {
            let refused = Refused::new("operation_changed", OPERATION_CHANGED);
            return self.end_waiting(call, refused).await;
        }
        if slot_full {
            return Ok(Tried::StillWaits);
        }
        let record = alert.record.as_ref().map(|r| RecordRef {
            plugin_id: r.plugin_id.clone(),
            resource: r.resource.clone(),
            id: r.id.clone(),
        });
        let refused = self
            .first_refusal(monitor, &on_alert, &op, record.as_ref(), now, Some(call.id))
            .await?;
        match refused {
            Some(refused) if refused.waits() => Ok(Tried::StillWaits),
            Some(refused) => self.end_waiting(call, refused).await,
            None => {
                let mut claimed = call;
                claimed.state = CallState::Starting;
                claimed.reason = None;
                claimed.updated_at = Utc::now();
                // Claimed now, on the monitors' clock: the caps and the day
                // count it from here, not from when it began to wait.
                if !self
                    .svc
                    .store
                    .update_waiting_call(&claimed, Some(now))
                    .await?
                {
                    return Ok(Tried::Done);
                }
                self.svc
                    .bus
                    .publish(EventKind::OperationCallUpdated(claimed.clone()));
                tracing::info!(
                    monitor = %monitor.id,
                    alert = %alert.id,
                    call = %claimed.id,
                    "a monitor's operation started after it waited"
                );
                drop(starts);
                let from = Claimed {
                    monitor: monitor.clone(),
                    alert: alert.clone(),
                    op,
                    now,
                };
                self.go_on(from, claimed);
                Ok(Tried::Done)
            }
        }
    }

    /// The waiting `call` written `not_run` with `refused`'s sentence, while
    /// it is still waiting, then published and logged by its code.
    async fn end_waiting(
        &self,
        mut call: OperationCall,
        refused: Refused,
    ) -> Result<Tried, OperationError> {
        call.state = CallState::NotRun;
        call.reason = Some(format!("not run: {}", refused.sentence));
        call.updated_at = Utc::now();
        if !self.svc.store.update_waiting_call(&call, None).await? {
            return Ok(Tried::Done);
        }
        let (id, started_by) = (call.id, call.started_by.clone());
        self.svc.bus.publish(EventKind::OperationCallUpdated(call));
        if let CallStarter::Alert {
            alert_id,
            monitor_id,
            ..
        } = started_by
        {
            logged_not_run(&monitor_id, alert_id, id, refused.code);
        }
        Ok(Tried::Done)
    }
}
