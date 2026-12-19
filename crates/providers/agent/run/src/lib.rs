//! What every agent program's harness shares: the program's process, its
//! structured answer and, for tests, a scripted harness.

#[cfg(feature = "test-util")]
pub mod fake;
pub mod run;
pub mod structured;
