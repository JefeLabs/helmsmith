//! Mouse and focus reports, and the wheel as arrow keys, as a program asked for them.

use alacritty_terminal::term::TermMode;

/// The button a report names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

/// What the mouse did. `Move` is motion with no button held; its `button` is not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Drag,
    Move,
}

/// The modifiers held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct MouseMods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// The last 0-based column or line the normal form can name: it writes each as one byte, plus 33.
const NORMAL_FORM_LAST: u16 = 222;

/// The report a program asked for, or `None` when its mode asks none for this action
/// (press and release need any of `MOUSE_REPORT_CLICK`, `MOUSE_DRAG`, `MOUSE_MOTION`; a drag
/// needs `MOUSE_DRAG` or `MOUSE_MOTION`; a move needs `MOUSE_MOTION`, and reports button code
/// 3 + 32). SGR when `SGR_MOUSE`, else the normal form, with `None` past column or line 223.
/// `at` is the cell, column then line, from 0. A wheel has no release.
#[must_use]
pub fn encode_mouse(
    button: MouseButton,
    action: MouseAction,
    at: (u16, u16),
    mods: MouseMods,
    mode: TermMode,
) -> Option<Vec<u8>> {
    let asked = match action {
        MouseAction::Press | MouseAction::Release => mode.intersects(TermMode::MOUSE_MODE),
        MouseAction::Drag => mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
        MouseAction::Move => mode.contains(TermMode::MOUSE_MOTION),
    };
    let wheel = matches!(button, MouseButton::WheelUp | MouseButton::WheelDown);
    if !asked || (wheel && action != MouseAction::Press) {
        return None;
    }
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let base: u16 = match (action, button) {
        (MouseAction::Move, _) => 3,
        (MouseAction::Release, _) if !sgr => 3,
        (_, MouseButton::Left) => 0,
        (_, MouseButton::Middle) => 1,
        (_, MouseButton::Right) => 2,
        (_, MouseButton::WheelUp) => 64,
        (_, MouseButton::WheelDown) => 65,
    };
    let code = base
        + 4 * u16::from(mods.shift)
        + 8 * u16::from(mods.alt)
        + 16 * u16::from(mods.ctrl)
        + if matches!(action, MouseAction::Drag | MouseAction::Move) {
            32
        } else {
            0
        };
    let (col, line) = at;
    if sgr {
        let end = if action == MouseAction::Release {
            'm'
        } else {
            'M'
        };
        return Some(
            format!(
                "\x1b[<{code};{};{}{end}",
                u32::from(col) + 1,
                u32::from(line) + 1
            )
            .into_bytes(),
        );
    }
    if col > NORMAL_FORM_LAST || line > NORMAL_FORM_LAST {
        return None;
    }
    let byte = |value: u16| u8::try_from(value).ok();
    Some(vec![
        0x1b,
        b'[',
        b'M',
        byte(code + 32)?,
        byte(col + 33)?,
        byte(line + 33)?,
    ])
}

/// A wheel turn of `lines` (negative = up) where no report is asked: arrow keys in the
/// alternate screen with `ALTERNATE_SCROLL`, else `None` (the scrollback scrolls).
#[must_use]
pub fn wheel_as_keys(lines: i32, mode: TermMode) -> Option<Vec<u8>> {
    if lines == 0 || !mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        return None;
    }
    let lead = if mode.contains(TermMode::APP_CURSOR) {
        b'O'
    } else {
        b'['
    };
    let arrow = if lines < 0 { b'A' } else { b'B' };
    let count = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX);
    Some([0x1b, lead, arrow].repeat(count))
}

/// `ESC[I` when `focused`, `ESC[O` when not, only under `FOCUS_IN_OUT`; else `None`.
#[must_use]
pub fn focus_report(focused: bool, mode: TermMode) -> Option<Vec<u8>> {
    mode.contains(TermMode::FOCUS_IN_OUT).then(|| {
        if focused {
            b"\x1b[I".to_vec()
        } else {
            b"\x1b[O".to_vec()
        }
    })
}
