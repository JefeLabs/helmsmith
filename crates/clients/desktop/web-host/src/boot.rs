//! What a document page is given before its own scripts: its theme, and a bridge that can only
//! say it is ready. Never the daemon's token: the page reaches nothing but the app.

use helmsmith_center_host::PageBoot;

/// The bridge a page says it is ready through.
const BRIDGE: &str = include_str!("bridge.js");

/// `boot`'s theme, then the bridge.
pub fn boot_script(boot: &PageBoot) -> String {
    format!("{}\n{BRIDGE}", boot.ipc_host_script())
}
