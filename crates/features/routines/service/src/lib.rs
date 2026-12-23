//! The routines of the daemon: prompts it runs on a schedule or on demand.

pub mod clock;
pub mod error;
pub mod routes;
pub mod rows;
mod rules;
pub mod run;
pub mod schedule;
pub mod service;
pub mod tick;

pub use clock::{SystemTickClock, TickClock};
pub use error::RoutineError;
pub use service::{RoutineService, RoutinesConfig};

#[cfg(test)]
mod tests;
