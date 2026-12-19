//! The daemon's kernel: what every part of the daemon uses and no feature
//! owns.

pub mod child_env;
pub mod clock;
pub mod events;
pub mod git;
pub mod http;
pub mod lifecycle;
pub mod mask;
pub mod paths;
pub mod probe;
pub mod process;
pub mod repo_identity;
pub mod repo_lock;
pub mod store;
pub mod tasks;
#[cfg(any(test, feature = "test-util"))]
pub mod test_log;
pub mod tls;
