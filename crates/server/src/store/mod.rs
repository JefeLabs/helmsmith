//! Each feature's rows in the daemon's state database, over the kernel's
//! store, which this module re-exports under the paths the daemon's code
//! names it by.

pub mod feedback;
pub mod intents;
pub mod operations;

pub use helmsmith_kernel::store::*;

#[cfg(test)]
mod tests;
