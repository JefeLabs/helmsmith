//! A routine's schedule: five-field cron lines read in a time zone, their
//! check before a save, and the form's presets.

pub mod check;
pub mod cron;
pub mod due;
pub mod preset;
pub mod span;
pub mod zones;
