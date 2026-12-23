//! The queue's groups and the caps they share: written by the daemon's own
//! coordination, read by the queue alone. A group's intents start in its
//! rank's order among grouped intents, at most a cap's `max` of them work at
//! once, and none while the group has a hold.

use serde::{Deserialize, Serialize};

use crate::ids::GroupId;
use crate::text::line;

/// The most groups the queue holds.
pub const MAX_GROUPS: usize = 64;
/// The most caps the queue holds.
pub const MAX_CAPS: usize = 8;
/// The most characters of a group's hold.
pub const HOLD_MAX: usize = 300;
/// The most characters of a cap's label.
pub const CAP_LABEL_MAX: usize = 120;
/// The most a cap lets work at once.
pub const CAP_MAX: u32 = 99;

/// A group of intents the queue starts in its rank's order among grouped
/// intents, under a cap shared with other groups, and not at all while it
/// has a hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct QueueGroup {
    pub id: GroupId,
    /// Lower starts first.
    pub rank: u32,
    /// The name of the cap its intents count against; none: no cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<String>,
    /// While set, its intents wait, with this sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<String>,
}

/// A cap shared by the groups that name it: at most `max` of their agents
/// work at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct QueueCap {
    pub name: String,
    pub max: u32,
    /// What the app calls it.
    pub label: String,
}

/// The body of `GET /v1/queue-groups`: the groups by rank, then id; the
/// caps by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct QueueGroups {
    pub groups: Vec<QueueGroup>,
    pub caps: Vec<QueueCap>,
}

/// Whether `text` is one line of 1 to `max` characters [`line`] leaves as
/// it is.
fn one_line(text: &str, max: usize) -> bool {
    !text.is_empty() && text.chars().count() <= max && line(text, max) == text
}

/// Whether `name` is a cap's name: `[a-z][a-z0-9_]{0,31}`.
pub fn is_cap_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes.len() <= 32
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

/// Checks a group: its cap's name, and its hold, one line of 1 to
/// [`HOLD_MAX`] characters.
///
/// # Errors
///
/// The rule broken, in a sentence.
pub fn check_group(group: &QueueGroup) -> Result<(), &'static str> {
    if group.cap.as_deref().is_some_and(|cap| !is_cap_name(cap)) {
        return Err("A cap's name is a-z, 0-9 and _, starting with a letter, at most 32.");
    }
    if group
        .hold
        .as_deref()
        .is_some_and(|hold| !one_line(hold, HOLD_MAX))
    {
        return Err("A hold is one line of 1 to 300 characters.");
    }
    Ok(())
}

/// Checks a cap: its name, its `max` (1 to [`CAP_MAX`]) and its label, one
/// line of 1 to [`CAP_LABEL_MAX`] characters.
///
/// # Errors
///
/// The rule broken, in a sentence.
pub fn check_cap(cap: &QueueCap) -> Result<(), &'static str> {
    if !is_cap_name(&cap.name) {
        return Err("A cap's name is a-z, 0-9 and _, starting with a letter, at most 32.");
    }
    if !(1..=CAP_MAX).contains(&cap.max) {
        return Err("A cap lets 1 to 99 work at once.");
    }
    if !one_line(&cap.label, CAP_LABEL_MAX) {
        return Err("A cap's label is one line of 1 to 120 characters.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::GroupId;

    fn cap(name: &str, max: u32, label: &str) -> QueueCap {
        QueueCap {
            name: name.into(),
            max,
            label: label.into(),
        }
    }

    #[test]
    fn a_cap_name_max_and_label_are_checked() {
        assert_eq!(check_cap(&cap("crew_share", 2, "The share")), Ok(()));
        assert_eq!(
            check_cap(&cap(&format!("a{}", "b".repeat(31)), 99, "x")),
            Ok(())
        );
        for bad in ["", "Crew", "1crew", "a-b", &format!("a{}", "b".repeat(32))] {
            assert!(check_cap(&cap(bad, 1, "x")).is_err(), "{bad:?}");
        }
        for max in [0, 100] {
            assert!(check_cap(&cap("c", max, "x")).is_err(), "{max}");
        }
        for label in [
            String::new(),
            "a\nb".into(),
            "x".repeat(121),
            " padded".into(),
        ] {
            assert!(check_cap(&cap("c", 1, &label)).is_err(), "{label:?}");
        }
    }

    #[test]
    fn a_hold_is_one_line_of_at_most_300() {
        let group = |hold: Option<String>, cap: Option<&str>| QueueGroup {
            id: GroupId::new(),
            rank: 7,
            cap: cap.map(str::to_owned),
            hold,
        };
        assert_eq!(check_group(&group(None, None)), Ok(()));
        assert_eq!(
            check_group(&group(Some("x".repeat(300)), Some("c"))),
            Ok(())
        );
        for hold in [
            String::new(),
            "x".repeat(301),
            "a\n## b".into(),
            "\u{202e}".into(),
        ] {
            assert!(
                check_group(&group(Some(hold.clone()), None)).is_err(),
                "{hold:?}"
            );
        }
        assert!(check_group(&group(None, Some("Bad Name"))).is_err());
        let json = serde_json::to_value(group(None, None)).unwrap_or_else(|e| panic!("{e}"));
        assert!(json.get("hold").is_none() || json["hold"].is_null());
    }
}
