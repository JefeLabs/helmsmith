//! This computer's time zone, by its IANA name, for a new routine's zone
//! and the schedule check's "here": a port, so no test reads the machine's.

/// This computer's IANA zone name.
pub trait AppZone {
    /// The name ("America/New_York"); `None` when it cannot be read.
    fn name(&self) -> Option<String>;
}

/// The operating system's zone, as `iana-time-zone` reads it.
pub struct SystemZone;

impl AppZone for SystemZone {
    fn name(&self) -> Option<String> {
        match iana_time_zone::get_timezone() {
            Ok(name) => Some(name),
            Err(error) => {
                tracing::warn!(error = %error, "this computer's time zone could not be read");
                None
            }
        }
    }
}
