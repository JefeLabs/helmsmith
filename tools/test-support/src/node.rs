//! The one way a test finds node: the program [`NODE_VAR`] names, never one
//! found on `PATH`, since tests run with a `PATH` that holds none.

use std::ffi::OsStr;
use std::path::PathBuf;

/// The variable that holds the absolute path of the node program tests run.
pub const NODE_VAR: &str = "HELMSMITH_TEST_NODE";

/// What a test that cannot run node says.
const NO_NODE: &str =
    "These tests run node: set HELMSMITH_TEST_NODE to the absolute path of a node program.";

/// The node program `value` names.
///
/// # Errors
///
/// The sentence that says what to set, when `value` is missing, empty, not
/// an absolute path or not a file.
pub fn node_program_from(value: Option<&OsStr>) -> Result<PathBuf, String> {
    value
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file())
        .ok_or_else(|| NO_NODE.to_owned())
}

/// The node program [`NODE_VAR`] names.
///
/// # Panics
///
/// If it names none: a test that runs node fails, and is never skipped.
pub fn node_program() -> PathBuf {
    node_program_from(std::env::var_os(NODE_VAR).as_deref()).unwrap_or_else(|why| panic!("{why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENTENCE: &str = "These tests run node: set HELMSMITH_TEST_NODE to the absolute path \
                            of a node program.";

    #[test]
    fn node_is_found_only_through_its_variable() {
        for value in [
            None,
            Some(""),
            Some("/no/such/node"),
            Some("node"),
            Some("/"),
        ] {
            assert_eq!(
                node_program_from(value.map(OsStr::new)),
                Err(SENTENCE.to_owned()),
                "{value:?}"
            );
        }
        let own = std::env::current_exe().unwrap();
        assert_eq!(node_program_from(Some(own.as_os_str())), Ok(own));
    }
}
