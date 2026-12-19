//! The name of an agent's sandbox.

use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::sandbox::{id12, HOME_DIGITS};
use sha2::{Digest, Sha256};

pub use helmsmith_protocol::sandbox::is_sandbox_name;

/// The agent's sandbox: `sa-<h6>-<id12>`, `<h6>` the first 6 hex digits of
/// the SHA-256 of the daemon's home path as bytes (so two daemons on one
/// machine never name one sandbox) and `<id12>` the first 12 hex digits of
/// the agent's id.
#[must_use]
pub fn sandbox_name(home: &Path, id: AgentId) -> String {
    let hash = Sha256::digest(home.as_os_str().as_bytes());
    let mut digits = String::with_capacity(HOME_DIGITS);
    for byte in hash.iter().take(HOME_DIGITS / 2) {
        // Writing to a string cannot fail.
        let _ = write!(digits, "{byte:02x}");
    }
    format!("sa-{digits}-{}", id12(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn an_id() -> AgentId {
        "01234567-89ab-cdef-0123-456789abcdef"
            .parse()
            .unwrap_or_else(|e| panic!("not an id: {e}"))
    }

    #[test]
    fn a_sandbox_is_named_for_the_home_and_the_agent() {
        // The first 6 hex digits of the SHA-256 of the home's bytes, then the
        // agent id's first 12.
        assert_eq!(
            sandbox_name(Path::new("/path/to/home"), an_id()),
            "sa-b54ddc-0123456789ab"
        );
        // Another home, another name for the same agent.
        assert_ne!(
            sandbox_name(Path::new("/path/to/other"), an_id()),
            sandbox_name(Path::new("/path/to/home"), an_id())
        );
        assert!(is_sandbox_name(&sandbox_name(
            Path::new("/path/to/other"),
            an_id()
        )));
    }

    /// The name's rule lives in the protocol; this path names that same
    /// function, not a copy of it.
    #[test]
    fn this_path_names_the_protocol_s_sandbox_name_rule() {
        fn type_of<T: 'static>(_: T) -> std::any::TypeId {
            std::any::TypeId::of::<T>()
        }
        assert_eq!(
            type_of(is_sandbox_name),
            type_of(helmsmith_protocol::sandbox::is_sandbox_name)
        );
    }
}
