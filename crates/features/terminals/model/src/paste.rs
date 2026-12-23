//! A paste as the terminal sends it.

use alacritty_terminal::term::TermMode;

/// `text` as a paste sends it: bracketed (`ESC[200~` … `ESC[201~`, with every ESC byte removed
/// from `text` first) when `BRACKETED_PASTE`, else with each `\r\n` and `\n` as `\r`.
///
/// Every ESC goes, not only the end marker: removing a marker alone can join the pieces left
/// around it into a new one.
#[must_use]
pub fn paste_bytes(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let mut bytes = b"\x1b[200~".to_vec();
        bytes.extend(text.bytes().filter(|byte| *byte != 0x1b));
        bytes.extend_from_slice(b"\x1b[201~");
        bytes
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}
