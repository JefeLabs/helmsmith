//! The bytes a key sends, xterm's way.

use alacritty_terminal::term::TermMode;

/// A key as the window gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct KeyPress<'a> {
    /// The key's name: `a`, `up`, `f5`, `space`, `[`.
    pub key: &'a str,
    /// The text the key types with the layout and the modifiers held, if any.
    pub key_char: Option<&'a str>,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The command key on macOS, the super key elsewhere: it never reaches the shell.
    pub platform: bool,
    /// Which Option key is held, when the system tells it (macOS).
    pub alt_side: Option<AltSide>,
}

/// The left or the right Option (Alt) key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AltSide {
    Left,
    Right,
}

/// Which Option key sends Meta on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptionAsMeta {
    /// Neither: Option types its layout's character.
    #[default]
    Off,
    Left,
    Right,
    Both,
}

impl OptionAsMeta {
    /// Whether the Option key on `side` sends Meta. A side the system did not tell is Meta only
    /// when both are.
    #[must_use]
    pub fn applies(self, side: Option<AltSide>) -> bool {
        match self {
            OptionAsMeta::Off => false,
            OptionAsMeta::Both => true,
            OptionAsMeta::Left => side == Some(AltSide::Left),
            OptionAsMeta::Right => side == Some(AltSide::Right),
        }
    }
}

/// The system the app runs on: on macOS, Option types what the layout gives unless the
/// setting makes it Meta for the side pressed; elsewhere, Alt is Meta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs(OptionAsMeta),
    Other,
}

const ESC: u8 = 0x1b;

/// The bytes a key sends, or `None` when it sends nothing itself: a `platform` key, and a key
/// that types text (no ctrl, and no alt where alt is not Meta) whose text comes as IME input.
#[must_use]
pub fn encode_key(press: &KeyPress<'_>, mode: TermMode, os: Os) -> Option<Vec<u8>> {
    if press.platform {
        return None;
    }
    let meta = press.alt
        && match os {
            Os::Other => true,
            Os::MacOs(option) => option.applies(press.alt_side),
        };
    if let Some(bytes) = named_key(press, mode, meta) {
        return bytes;
    }
    if press.ctrl {
        let byte = control_byte(press.key)?;
        return Some(if meta { vec![ESC, byte] } else { vec![byte] });
    }
    if !meta {
        return None;
    }
    let text = match os {
        // The layout's Option character is not what Meta sends: the key's own character is,
        // shifted when shift is held.
        Os::MacOs(_) => meta_character(press.key, press.shift)?,
        Os::Other => press
            .key_char
            .or_else(|| (press.key.chars().count() == 1).then_some(press.key))?
            .to_owned(),
    };
    let mut bytes = vec![ESC];
    bytes.extend_from_slice(text.as_bytes());
    Some(bytes)
}

/// The character `key` types with shift held when `shift`, on a US layout: what Meta sends with
/// it on macOS, where the layout's own Option character is not it.
fn meta_character(key: &str, shift: bool) -> Option<String> {
    if key == "space" {
        return Some(" ".to_owned());
    }
    let mut chars = key.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return None;
    };
    if !shift {
        return Some(ch.to_string());
    }
    let shifted = match ch {
        'a'..='z' => ch.to_ascii_uppercase(),
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        '`' => '~',
        other => other,
    };
    Some(shifted.to_string())
}

/// xterm's modifier parameter: 1, plus 1 for shift, 2 for alt and 4 for ctrl.
fn modifier(press: &KeyPress<'_>) -> u8 {
    1 + u8::from(press.shift) + 2 * u8::from(press.alt) + 4 * u8::from(press.ctrl)
}

/// A key of the table: `Some(bytes)` for a key it names (`Some(None)` when that key sends
/// nothing), `None` for any other key.
fn named_key(press: &KeyPress<'_>, mode: TermMode, meta: bool) -> Option<Option<Vec<u8>>> {
    let m = modifier(press);
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let bytes = match press.key {
        "up" => cursor_key(b'A', m, app_cursor),
        "down" => cursor_key(b'B', m, app_cursor),
        "right" => cursor_key(b'C', m, app_cursor),
        "left" => cursor_key(b'D', m, app_cursor),
        "home" => cursor_key(b'H', m, app_cursor),
        "end" => cursor_key(b'F', m, app_cursor),
        "pageup" | "pagedown" if press.shift && !press.ctrl && !press.alt => return Some(None),
        "insert" => tilde_key(2, m),
        "delete" => tilde_key(3, m),
        "pageup" => tilde_key(5, m),
        "pagedown" => tilde_key(6, m),
        "f1" => ss3_key(b'P', m),
        "f2" => ss3_key(b'Q', m),
        "f3" => ss3_key(b'R', m),
        "f4" => ss3_key(b'S', m),
        "f5" => tilde_key(15, m),
        "f6" => tilde_key(17, m),
        "f7" => tilde_key(18, m),
        "f8" => tilde_key(19, m),
        "f9" => tilde_key(20, m),
        "f10" => tilde_key(21, m),
        "f11" => tilde_key(23, m),
        "f12" => tilde_key(24, m),
        "enter" => meta_prefixed(b'\r', meta),
        "tab" if press.shift => b"\x1b[Z".to_vec(),
        "tab" => b"\t".to_vec(),
        "backspace" if press.ctrl => vec![0x08],
        "backspace" => meta_prefixed(0x7f, meta),
        "escape" => vec![ESC],
        _ => return None,
    };
    Some(Some(bytes))
}

/// An arrow, Home or End: `ESC[x`, `ESCOx` under the application cursor mode, `ESC[1;mx`
/// with a modifier.
fn cursor_key(final_byte: u8, m: u8, app_cursor: bool) -> Vec<u8> {
    if m > 1 {
        format!("\x1b[1;{m}{}", char::from(final_byte)).into_bytes()
    } else if app_cursor {
        vec![ESC, b'O', final_byte]
    } else {
        vec![ESC, b'[', final_byte]
    }
}

/// F1 to F4: `ESCOx`, or `ESC[1;mx` with a modifier.
fn ss3_key(final_byte: u8, m: u8) -> Vec<u8> {
    if m > 1 {
        format!("\x1b[1;{m}{}", char::from(final_byte)).into_bytes()
    } else {
        vec![ESC, b'O', final_byte]
    }
}

/// A key sent as `ESC[n~`, or `ESC[n;m~` with a modifier.
fn tilde_key(number: u8, m: u8) -> Vec<u8> {
    if m > 1 {
        format!("\x1b[{number};{m}~").into_bytes()
    } else {
        format!("\x1b[{number}~").into_bytes()
    }
}

fn meta_prefixed(byte: u8, meta: bool) -> Vec<u8> {
    if meta {
        vec![ESC, byte]
    } else {
        vec![byte]
    }
}

/// The control byte of ctrl with `key`: a letter's low five bits, and xterm's symbols.
fn control_byte(key: &str) -> Option<u8> {
    if key == "space" {
        return Some(0);
    }
    let mut chars = key.chars();
    let (Some(ch), None) = (chars.next(), chars.next()) else {
        return None;
    };
    match ch {
        'a'..='z' | 'A'..='Z' => u8::try_from(ch).ok().map(|byte| byte & 0x1f),
        ' ' | '@' | '2' => Some(0),
        '[' => Some(ESC),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '/' | '-' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}
