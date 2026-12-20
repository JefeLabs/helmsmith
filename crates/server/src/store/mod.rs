//! The kernel's store, re-exported under the paths the daemon's code names
//! it by. Each feature's rows are in its own crate.

pub use helmsmith_kernel::store::*;

#[cfg(test)]
mod tests;
