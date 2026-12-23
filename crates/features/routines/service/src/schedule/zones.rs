//! Time zones, from the zone data built into this program. Every zone is
//! read through [`database`], never through jiff's global database or the
//! machine's own data: a remote machine with no zone data knows every zone,
//! and two builds read a zone the same way.

use std::collections::HashMap;
use std::sync::OnceLock;

use jiff::tz::{TimeZone, TimeZoneDatabase};

/// The zone data built into this program, read once.
pub fn database() -> &'static TimeZoneDatabase {
    static DATABASE: OnceLock<TimeZoneDatabase> = OnceLock::new();
    DATABASE.get_or_init(TimeZoneDatabase::bundled)
}

/// Each zone's name as the data spells it, by its name in ASCII lower case.
fn spellings() -> &'static HashMap<String, String> {
    static SPELLINGS: OnceLock<HashMap<String, String>> = OnceLock::new();
    SPELLINGS.get_or_init(|| {
        database()
            .available()
            .map(|name| {
                let name = name.as_str().to_owned();
                (name.to_ascii_lowercase(), name)
            })
            .collect()
    })
}

/// The name jiff gives a zone it does not know.
const UNKNOWN: &str = "etc/unknown";

/// The zone named `name`, ASCII case ignored, and its name as the data
/// spells it; `None` for a name the data does not hold.
pub fn zone(name: &str) -> Option<(TimeZone, String)> {
    let lower = name.to_ascii_lowercase();
    if lower == UNKNOWN {
        return None;
    }
    let spelled = match spellings().get(&lower) {
        Some(spelled) => spelled.clone(),
        None if lower == "utc" => "UTC".to_owned(),
        None => return None,
    };
    let zone = database().get(&spelled).ok()?;
    Some((zone, spelled))
}
