//! A step's policy, as harness-core's `withPolicy` runs it, on events: a
//! retry per execution after an error exit, waiting its backoff; a time
//! limit per attempt; and `onError`'s `continue`. A reject is never
//! retried.

use chrono::TimeDelta;
use helmsmith_flow_spec::{BackoffPolicy, OnError, TaskStep};

use super::numbers::MAX_MS;

/// The note of an attempt that waits out its backoff.
pub(crate) const WAITING_TO_TRY_AGAIN: &str = "Waiting to try again.";

/// The tries an execution of `step` may make: `retry.maxAttempts`, 1 when
/// absent (no retry). The number is checked: a whole number from 1 to
/// 1,000.
pub(crate) fn max_tries(step: &TaskStep) -> u32 {
    step.policy
        .as_ref()
        .and_then(|p| p.retry.as_ref())
        .map_or(1, |r| r.max_attempts.clamp(1.0, 1_000.0) as u32)
}

/// The step's backoff, if it has one.
pub(crate) fn backoff_of(step: &TaskStep) -> Option<&BackoffPolicy> {
    step.policy
        .as_ref()
        .and_then(|p| p.retry.as_ref())
        .and_then(|r| r.backoff.as_ref())
}

/// The step's time limit per attempt, in milliseconds. The number is
/// checked: a whole number from 1 to 2,592,000,000.
pub(crate) fn timeout_ms(step: &TaskStep) -> Option<i64> {
    step.policy
        .as_ref()
        .and_then(|p| p.timeout)
        .map(|ms| ms.clamp(1.0, MAX_MS) as i64)
}

/// Whether the step turns an error that outlasted its retries into a
/// success.
pub(crate) fn continues(step: &TaskStep) -> bool {
    step.policy.as_ref().and_then(|p| p.on_error) == Some(OnError::Continue)
}

/// The sentence of an attempt its time limit ended.
pub(crate) fn timeout_message(step: &str, ms: i64) -> String {
    format!("{step} ran past its time limit of {ms} ms.")
}

/// The wait before try `made + 1` of the current execution, as flow-spec's
/// `backoffDelayMs`: computed in `f64` and taken at most `maxMs` and at
/// most 30 days before it becomes a `TimeDelta`, so it never overflows (the
/// numbers are checked already).
pub(crate) fn backoff(policy: Option<&BackoffPolicy>, made: u32) -> TimeDelta {
    let ms = match policy {
        None => 0.0,
        Some(BackoffPolicy::Fixed { ms }) => *ms,
        Some(BackoffPolicy::Exponential {
            base_ms,
            multiplier,
            max_ms,
        }) => {
            let raw = base_ms
                * multiplier
                    .unwrap_or(2.0)
                    .powf(f64::from(made.saturating_sub(1)));
            raw.min(max_ms.unwrap_or(f64::INFINITY))
        }
    };
    // A NaN (never from checked numbers) waits nothing.
    let ms = if ms.is_nan() {
        0.0
    } else {
        ms.clamp(0.0, MAX_MS)
    };
    TimeDelta::milliseconds(ms as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn policy(value: serde_json::Value) -> BackoffPolicy {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn backoff_follows_flow_spec() {
        let fixed = policy(json!({"kind": "fixed", "ms": 500}));
        for n in [1, 2, 7] {
            assert_eq!(backoff(Some(&fixed), n), TimeDelta::milliseconds(500));
        }
        let exponential =
            policy(json!({"kind": "exponential", "baseMs": 100, "multiplier": 3, "maxMs": 1000}));
        let waits: Vec<i64> = (1..=4)
            .map(|n| backoff(Some(&exponential), n).num_milliseconds())
            .collect();
        assert_eq!(waits, [100, 300, 900, 1000]);
        let doubling = policy(json!({"kind": "exponential", "baseMs": 1000}));
        assert_eq!(backoff(Some(&doubling), 2), TimeDelta::milliseconds(2000));
        assert_eq!(backoff(None, 3), TimeDelta::zero());
        let huge =
            policy(json!({"kind": "exponential", "baseMs": 2_592_000_000_u64, "multiplier": 100}));
        assert_eq!(backoff(Some(&huge), 1_000), TimeDelta::days(30));
    }
}
