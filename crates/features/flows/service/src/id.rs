//! A flow's id and the limits every flow a runtime keeps is held to.

use crate::error::FlowsError;

/// The most flows one list reads, by id in ascending order.
pub const MAX_FLOWS: usize = 200;
/// The largest flow file, in bytes.
pub const MAX_FILE_BYTES: u64 = 512 * 1024;
/// The longest id.
pub const MAX_ID_CHARS: usize = 63;
/// What every flow file's name ends with.
pub const FLOW_FILE_SUFFIX: &str = ".flow.json";
/// The folder flows are kept in, in META and in the runtime's home.
pub const FLOWS_FOLDER: &str = "flows";

/// A flow's id: lowercase letters, digits and hyphens, starting with a
/// letter or digit, at most 63 characters. It is the name of its file and
/// of its branch, so it can never be read by git as an option or a path
/// of more than one part.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FlowId(String);

impl FlowId {
    /// # Errors
    /// `FlowsError::InvalidFlowId` unless `text` matches the id rule.
    pub fn parse(text: &str) -> Result<FlowId, FlowsError> {
        if is_flow_id(text) {
            Ok(FlowId(text.to_owned()))
        } else {
            Err(FlowsError::InvalidFlowId)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `<id>.flow.json`.
    pub fn file_name(&self) -> String {
        format!("{}{FLOW_FILE_SUFFIX}", self.0)
    }

    /// `flows/<id>.flow.json`, its place in META.
    pub fn path(&self) -> String {
        format!("{FLOWS_FOLDER}/{}", self.file_name())
    }

    /// `flows/<id>`, its branch in META.
    pub fn branch(&self) -> String {
        format!("{FLOWS_FOLDER}/{}", self.0)
    }
}

impl std::fmt::Display for FlowId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether `text` is a flow's id: `^[a-z0-9][a-z0-9-]{0,62}$`.
pub fn is_flow_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    let allowed = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    match bytes.split_first() {
        Some((first, rest)) => {
            bytes.len() <= MAX_ID_CHARS
                && allowed(first)
                && rest.iter().all(|b| allowed(b) || *b == b'-')
        }
        None => false,
    }
}

/// The id a file name `<id>.flow.json` names, valid or not; `None` for a
/// file that is not a flow's.
pub fn stem_of(name: &str) -> Option<&str> {
    name.strip_suffix(FLOW_FILE_SUFFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_rule() {
        let longest = "a".repeat(63);
        for good in [
            "a",
            "0",
            "a-b",
            "implement-and-review",
            "fetch",
            longest.as_str(),
        ] {
            assert!(FlowId::parse(good).is_ok(), "{good}");
        }
        let too_long = "a".repeat(64);
        for bad in ["", "-a", "A", "a_b", "a.b", "a/b", "é", too_long.as_str()] {
            assert!(
                matches!(FlowId::parse(bad), Err(FlowsError::InvalidFlowId)),
                "{bad}"
            );
        }
    }

    #[test]
    fn an_id_names_its_file_and_its_branch() {
        let id = FlowId::parse("implement-and-review").unwrap();
        assert_eq!(id.file_name(), "implement-and-review.flow.json");
        assert_eq!(id.path(), "flows/implement-and-review.flow.json");
        assert_eq!(id.branch(), "flows/implement-and-review");
    }
}
