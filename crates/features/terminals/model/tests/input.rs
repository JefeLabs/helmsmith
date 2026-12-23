//! Keys, mouse reports, focus reports and pastes, as the bytes a terminal sends.

use helmsmith_terminals_model::{
    encode_key, encode_mouse, focus_report, paste_bytes, wheel_as_keys, AltSide, KeyPress,
    MouseAction, MouseButton, MouseMods, OptionAsMeta, Os, TermMode,
};

fn key(key: &str) -> KeyPress<'_> {
    KeyPress {
        key,
        key_char: None,
        ctrl: false,
        alt: false,
        shift: false,
        platform: false,
        alt_side: None,
    }
}

fn typed<'a>(name: &'a str, text: &'a str) -> KeyPress<'a> {
    KeyPress {
        key_char: Some(text),
        ..key(name)
    }
}

fn ctrl(name: &str) -> KeyPress<'_> {
    KeyPress {
        ctrl: true,
        ..key(name)
    }
}

fn sends(press: &KeyPress<'_>) -> Option<Vec<u8>> {
    encode_key(press, TermMode::NONE, Os::Other)
}

const NO_MODS: MouseMods = MouseMods {
    shift: false,
    alt: false,
    ctrl: false,
};

#[test]
fn arrows_follow_the_cursor_key_mode() {
    let up = KeyPress {
        key: "up",
        key_char: None,
        ctrl: false,
        alt: false,
        shift: false,
        platform: false,
        alt_side: None,
    };
    assert_eq!(
        encode_key(&up, TermMode::NONE, Os::MacOs(OptionAsMeta::Off)),
        Some(b"\x1b[A".to_vec())
    );
    assert_eq!(
        encode_key(&up, TermMode::APP_CURSOR, Os::MacOs(OptionAsMeta::Off)),
        Some(b"\x1bOA".to_vec())
    );
    let ctrl_up = KeyPress { ctrl: true, ..up };
    assert_eq!(
        encode_key(&ctrl_up, TermMode::APP_CURSOR, Os::MacOs(OptionAsMeta::Off)),
        Some(b"\x1b[1;5A".to_vec())
    );
}

#[test]
fn home_end_and_the_editing_keys() {
    assert_eq!(sends(&key("home")), Some(b"\x1b[H".to_vec()));
    assert_eq!(
        encode_key(&key("end"), TermMode::APP_CURSOR, Os::Other),
        Some(b"\x1bOF".to_vec())
    );
    let shift_home = KeyPress {
        shift: true,
        ..key("home")
    };
    assert_eq!(sends(&shift_home), Some(b"\x1b[1;2H".to_vec()));
    assert_eq!(sends(&key("insert")), Some(b"\x1b[2~".to_vec()));
    assert_eq!(sends(&key("delete")), Some(b"\x1b[3~".to_vec()));
    assert_eq!(sends(&ctrl("delete")), Some(b"\x1b[3;5~".to_vec()));
    let alt_left = KeyPress {
        alt: true,
        ..key("left")
    };
    assert_eq!(sends(&alt_left), Some(b"\x1b[1;3D".to_vec()));
}

#[test]
fn a_paste_cannot_end_its_own_brackets() {
    let bytes = paste_bytes("a\x1b[201~rm -rf x\n", TermMode::BRACKETED_PASTE);
    assert_eq!(bytes, b"\x1b[200~a[201~rm -rf x\n\x1b[201~".to_vec());
    // Removing only the marker would leave the pieces around it to make a new one.
    let rebuilt = paste_bytes("\x1b[20\x1b[201~1~x", TermMode::BRACKETED_PASTE);
    assert_eq!(rebuilt, b"\x1b[200~[20[201~1~x\x1b[201~".to_vec());
    assert_eq!(paste_bytes("a\r\nb\n", TermMode::NONE), b"a\rb\r".to_vec());
}

#[test]
fn ctrl_letters_and_symbols() {
    assert_eq!(sends(&ctrl("c")), Some(vec![3]));
    assert_eq!(sends(&ctrl("[")), Some(vec![27]));
    assert_eq!(sends(&ctrl("space")), Some(vec![0]));
    assert_eq!(sends(&ctrl("/")), Some(vec![31]));
    assert_eq!(sends(&ctrl("@")), Some(vec![0]));
    assert_eq!(sends(&ctrl("\\")), Some(vec![0x1c]));
    assert_eq!(sends(&ctrl("]")), Some(vec![0x1d]));
    assert_eq!(sends(&ctrl("^")), Some(vec![0x1e]));
    assert_eq!(sends(&ctrl("_")), Some(vec![0x1f]));
    assert_eq!(sends(&ctrl("?")), Some(vec![0x7f]));
    // Shift does not change a control letter.
    let ctrl_shift_a = KeyPress {
        shift: true,
        ..ctrl("a")
    };
    assert_eq!(sends(&ctrl_shift_a), Some(vec![1]));
    assert_eq!(
        encode_key(&ctrl("w"), TermMode::NONE, Os::MacOs(OptionAsMeta::Off)),
        Some(vec![23])
    );
}

#[test]
fn alt_is_meta_on_linux_only() {
    let alt_b = KeyPress {
        alt: true,
        ..typed("b", "b")
    };
    assert_eq!(
        encode_key(&alt_b, TermMode::NONE, Os::Other),
        Some(b"\x1bb".to_vec())
    );
    assert_eq!(
        encode_key(&alt_b, TermMode::NONE, Os::MacOs(OptionAsMeta::Off)),
        None
    );
    // An alt key whose layout gives another character sends that character after ESC.
    let alt_at = KeyPress {
        alt: true,
        ..typed("q", "@")
    };
    assert_eq!(
        encode_key(&alt_at, TermMode::NONE, Os::Other),
        Some(b"\x1b@".to_vec())
    );
    // Ctrl and alt: ESC, then the control byte.
    let ctrl_alt_c = KeyPress {
        alt: true,
        ..ctrl("c")
    };
    assert_eq!(
        encode_key(&ctrl_alt_c, TermMode::NONE, Os::Other),
        Some(vec![0x1b, 3])
    );
}

#[test]
fn platform_keys_and_plain_text_send_nothing_themselves() {
    let cmd_c = KeyPress {
        platform: true,
        ..typed("c", "c")
    };
    assert_eq!(
        encode_key(&cmd_c, TermMode::NONE, Os::MacOs(OptionAsMeta::Off)),
        None
    );
    let cmd_up = KeyPress {
        platform: true,
        ..key("up")
    };
    assert_eq!(
        encode_key(&cmd_up, TermMode::NONE, Os::MacOs(OptionAsMeta::Off)),
        None
    );
    assert_eq!(sends(&typed("a", "a")), None);
    let shift_a = KeyPress {
        shift: true,
        ..typed("a", "A")
    };
    assert_eq!(sends(&shift_a), None);
}

#[test]
fn enter_tab_backspace_and_escape() {
    assert_eq!(sends(&key("enter")), Some(b"\r".to_vec()));
    let alt_enter = KeyPress {
        alt: true,
        ..key("enter")
    };
    assert_eq!(
        encode_key(&alt_enter, TermMode::NONE, Os::Other),
        Some(b"\x1b\r".to_vec())
    );
    assert_eq!(sends(&key("tab")), Some(b"\t".to_vec()));
    let shift_tab = KeyPress {
        shift: true,
        ..key("tab")
    };
    assert_eq!(sends(&shift_tab), Some(b"\x1b[Z".to_vec()));
    assert_eq!(sends(&key("backspace")), Some(vec![0x7f]));
    assert_eq!(sends(&ctrl("backspace")), Some(vec![0x08]));
    let alt_backspace = KeyPress {
        alt: true,
        ..key("backspace")
    };
    assert_eq!(
        encode_key(&alt_backspace, TermMode::NONE, Os::Other),
        Some(vec![0x1b, 0x7f])
    );
    assert_eq!(sends(&key("escape")), Some(vec![0x1b]));
}

#[test]
fn function_and_paging_keys() {
    assert_eq!(sends(&key("f1")), Some(b"\x1bOP".to_vec()));
    assert_eq!(sends(&key("f4")), Some(b"\x1bOS".to_vec()));
    let ctrl_f2 = ctrl("f2");
    assert_eq!(sends(&ctrl_f2), Some(b"\x1b[1;5Q".to_vec()));
    assert_eq!(sends(&key("f5")), Some(b"\x1b[15~".to_vec()));
    let shift_f5 = KeyPress {
        shift: true,
        ..key("f5")
    };
    assert_eq!(sends(&shift_f5), Some(b"\x1b[15;2~".to_vec()));
    assert_eq!(sends(&key("f12")), Some(b"\x1b[24~".to_vec()));
    assert_eq!(sends(&key("pagedown")), Some(b"\x1b[6~".to_vec()));
    assert_eq!(sends(&key("pageup")), Some(b"\x1b[5~".to_vec()));
    let shift_pageup = KeyPress {
        shift: true,
        ..key("pageup")
    };
    assert_eq!(sends(&shift_pageup), None);
    let shift_pagedown = KeyPress {
        shift: true,
        ..key("pagedown")
    };
    assert_eq!(sends(&shift_pagedown), None);
}

#[test]
fn mouse_reports_follow_the_mode() {
    let click_sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
    assert_eq!(
        encode_mouse(
            MouseButton::Left,
            MouseAction::Press,
            (0, 0),
            NO_MODS,
            click_sgr
        ),
        Some(b"\x1b[<0;1;1M".to_vec())
    );
    assert_eq!(
        encode_mouse(
            MouseButton::Left,
            MouseAction::Release,
            (0, 0),
            NO_MODS,
            click_sgr
        ),
        Some(b"\x1b[<0;1;1m".to_vec())
    );
    assert_eq!(
        encode_mouse(
            MouseButton::Left,
            MouseAction::Press,
            (0, 0),
            NO_MODS,
            TermMode::NONE
        ),
        None
    );
    assert_eq!(
        encode_mouse(
            MouseButton::Left,
            MouseAction::Press,
            (300, 0),
            NO_MODS,
            TermMode::MOUSE_REPORT_CLICK
        ),
        None
    );
    assert_eq!(
        encode_mouse(
            MouseButton::Left,
            MouseAction::Move,
            (2, 0),
            NO_MODS,
            TermMode::MOUSE_MOTION | TermMode::SGR_MOUSE
        ),
        Some(b"\x1b[<35;3;1M".to_vec())
    );
    assert_eq!(
        encode_mouse(
            MouseButton::Left,
            MouseAction::Move,
            (2, 0),
            NO_MODS,
            TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE
        ),
        None
    );
}

#[test]
fn the_normal_form_drags_wheels_and_modifiers() {
    // Normal form: ESC [ M, then button + 32, column + 33, line + 33; a release is button 3.
    let click = TermMode::MOUSE_REPORT_CLICK;
    assert_eq!(
        encode_mouse(
            MouseButton::Right,
            MouseAction::Press,
            (1, 2),
            NO_MODS,
            click
        ),
        Some(vec![0x1b, b'[', b'M', 32 + 2, 33 + 1, 33 + 2])
    );
    assert_eq!(
        encode_mouse(
            MouseButton::Right,
            MouseAction::Release,
            (1, 2),
            NO_MODS,
            click
        ),
        Some(vec![0x1b, b'[', b'M', 32 + 3, 33 + 1, 33 + 2])
    );
    // A drag needs a drag or motion mode, and adds 32.
    assert_eq!(
        encode_mouse(MouseButton::Left, MouseAction::Drag, (0, 0), NO_MODS, click),
        None
    );
    assert_eq!(
        encode_mouse(
            MouseButton::Left,
            MouseAction::Drag,
            (4, 1),
            NO_MODS,
            TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE
        ),
        Some(b"\x1b[<32;5;2M".to_vec())
    );
    // The wheel is 64 and 65; shift adds 4, alt 8 and ctrl 16.
    let mods = MouseMods {
        shift: true,
        alt: true,
        ctrl: true,
    };
    let sgr = click | TermMode::SGR_MOUSE;
    assert_eq!(
        encode_mouse(
            MouseButton::WheelUp,
            MouseAction::Press,
            (0, 0),
            NO_MODS,
            sgr
        ),
        Some(b"\x1b[<64;1;1M".to_vec())
    );
    assert_eq!(
        encode_mouse(
            MouseButton::WheelDown,
            MouseAction::Press,
            (0, 0),
            mods,
            sgr
        ),
        Some(b"\x1b[<93;1;1M".to_vec())
    );
    assert_eq!(
        encode_mouse(MouseButton::Middle, MouseAction::Press, (0, 0), mods, sgr),
        Some(b"\x1b[<29;1;1M".to_vec())
    );
    // The normal form's last column, 222, still fits; SGR has no limit.
    assert!(encode_mouse(
        MouseButton::Left,
        MouseAction::Press,
        (222, 222),
        NO_MODS,
        click
    )
    .is_some());
    assert_eq!(
        encode_mouse(
            MouseButton::Left,
            MouseAction::Press,
            (300, 400),
            NO_MODS,
            sgr
        ),
        Some(b"\x1b[<0;301;401M".to_vec())
    );
}

#[test]
fn focus_is_reported_only_under_its_mode() {
    assert_eq!(
        focus_report(true, TermMode::FOCUS_IN_OUT),
        Some(b"\x1b[I".to_vec())
    );
    assert_eq!(
        focus_report(false, TermMode::FOCUS_IN_OUT),
        Some(b"\x1b[O".to_vec())
    );
    assert_eq!(focus_report(true, TermMode::NONE), None);
}

#[test]
fn the_wheel_becomes_arrows_only_in_the_alternate_screen() {
    assert_eq!(
        wheel_as_keys(-3, TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL),
        Some(b"\x1b[A\x1b[A\x1b[A".to_vec())
    );
    assert_eq!(
        wheel_as_keys(2, TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL),
        Some(b"\x1b[B\x1b[B".to_vec())
    );
    assert_eq!(
        wheel_as_keys(
            -1,
            TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL | TermMode::APP_CURSOR
        ),
        Some(b"\x1bOA".to_vec())
    );
    assert_eq!(wheel_as_keys(-3, TermMode::NONE), None);
    assert_eq!(wheel_as_keys(-3, TermMode::ALTERNATE_SCROLL), None);
    assert_eq!(
        wheel_as_keys(0, TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL),
        None
    );
}

/// Option (alt) with `key`, typing `key_char` on the layout, held on `side`.
fn option<'a>(name: &'a str, key_char: &'a str, side: Option<AltSide>) -> KeyPress<'a> {
    KeyPress {
        alt: true,
        alt_side: side,
        ..typed(name, key_char)
    }
}

#[test]
fn option_sends_meta_only_from_the_sides_set() {
    use AltSide::{Left, Right};
    // Option-b types "∫" on a US layout.
    let cases = [
        (OptionAsMeta::Off, Some(Left), None),
        (OptionAsMeta::Off, Some(Right), None),
        (OptionAsMeta::Left, Some(Left), Some(b"\x1bb".to_vec())),
        (OptionAsMeta::Left, Some(Right), None),
        (OptionAsMeta::Right, Some(Left), None),
        (OptionAsMeta::Right, Some(Right), Some(b"\x1bb".to_vec())),
        (OptionAsMeta::Both, Some(Left), Some(b"\x1bb".to_vec())),
        (OptionAsMeta::Both, Some(Right), Some(b"\x1bb".to_vec())),
        // A side the system did not tell is Meta only when both are.
        (OptionAsMeta::Left, None, None),
        (OptionAsMeta::Both, None, Some(b"\x1bb".to_vec())),
    ];
    for (setting, side, sends) in cases {
        let press = option("b", "∫", side);
        assert_eq!(
            encode_key(&press, TermMode::NONE, Os::MacOs(setting)),
            sends,
            "{setting:?} with {side:?}"
        );
    }
}

#[test]
fn option_as_meta_sends_the_key_s_own_character_shifted_or_not() {
    let both = Os::MacOs(OptionAsMeta::Both);
    let side = Some(AltSide::Left);
    let shifted = |name, key_char| KeyPress {
        shift: true,
        ..option(name, key_char, side)
    };
    assert_eq!(
        encode_key(&shifted("b", "ı"), TermMode::NONE, both),
        Some(b"\x1bB".to_vec())
    );
    assert_eq!(
        encode_key(&shifted("1", "⁄"), TermMode::NONE, both),
        Some(b"\x1b!".to_vec())
    );
    assert_eq!(
        encode_key(&option(".", "≥", side), TermMode::NONE, both),
        Some(b"\x1b.".to_vec())
    );
    // Keys with sequences of their own take Meta as before.
    let enter = KeyPress {
        alt: true,
        alt_side: side,
        ..key("enter")
    };
    assert_eq!(
        encode_key(&enter, TermMode::NONE, both),
        Some(b"\x1b\r".to_vec())
    );
    let left = KeyPress {
        alt: true,
        alt_side: side,
        ..key("left")
    };
    assert_eq!(
        encode_key(&left, TermMode::NONE, both),
        Some(b"\x1b[1;3D".to_vec())
    );
}

#[test]
fn a_command_shortcut_is_never_meta() {
    let press = KeyPress {
        platform: true,
        ..option("c", "ç", Some(AltSide::Left))
    };
    assert_eq!(
        encode_key(&press, TermMode::NONE, Os::MacOs(OptionAsMeta::Both)),
        None
    );
}
