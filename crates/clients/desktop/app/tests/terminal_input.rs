//! What a person does in a terminal tab reaches the shell: typed text and keys in order, what
//! an input method composes only once it is committed, focus changes when a program asks, and
//! `ctrl-w` and `ctrl-b` though the app binds them. Headless (`#[gpui_kit::test]`): an offline
//! shell with fake terminal commands, no daemon, no shell, no screen.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use common::steps::{frame, label_of, with_window};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::terminals::{AttachAnswer, FakeTerminals};
use common::ui::agent;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    point, px, AppContext as _, ClipboardItem, Entity, EntityInputHandler as _, Focusable as _,
    KeyBinding, Modifiers, MouseButton, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent,
    TestAppContext,
};
use helmsmith_client::{SentFrame, TerminalEvent};
use helmsmith_desktop_app::app::model::{Action, CenterTab};
use helmsmith_desktop_app::app::shell::{CloseActiveTab, ToggleAgentsPane, ToggleLeftMenu};
use helmsmith_desktop_app::app::terminals::keys::{Copy, Find, Paste};
use helmsmith_desktop_app::app::terminals::search::FIND_COUNT_ID;
use helmsmith_desktop_app::app::terminals::view::{
    terminal_cells_id, terminal_grid_id, INPUT_DROPPED, PASTE_TOO_LONG, TERMINAL_BAR_ID,
};
use helmsmith_desktop_app::app::terminals::{cell_metrics, TerminalPanel, TerminalView};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::terminal::TerminalKind;
use helmsmith_theme::state::OptionAsMeta;

/// A shell holding Mercury, connected, with Mercury's first terminal tab open, its replay
/// done, and the keyboard in its grid.
struct Typing {
    shell: TabsShell,
    mercury: Agent,
    fake: Rc<FakeTerminals>,
}

impl Typing {
    fn open(cx: &mut TestAppContext) -> Typing {
        Self::open_with_chat(cx, false)
    }

    /// [`Typing::open`]; with Mercury's chat open beside the terminal when `chat`.
    fn open_with_chat(cx: &mut TestAppContext, chat: bool) -> Typing {
        let mercury = agent("Mercury");
        let fake = Rc::new(FakeTerminals::default());
        let options = ShellOptions {
            terminal_commands: Some(fake.clone()),
            ..Default::default()
        };
        let open: &[&Agent] = if chat { &[&mercury] } else { &[] };
        let shell = open_tabs_shell_with(cx, options, (1200., 800.), &[&mercury], open);
        shell.dispatch(
            cx,
            Action::OpenTerminal {
                agent: mercury.id,
                slot: 0,
                kind: TerminalKind::Shell,
            },
        );
        let typing = Typing {
            shell,
            mercury,
            fake,
        };
        typing.push(
            cx,
            TerminalEvent::Replay {
                cut: false,
                bytes: 0,
            },
        );
        typing.focus(cx);
        let _ = typing.fake.sent();
        typing
    }

    fn view(&self, cx: &TestAppContext) -> Entity<TerminalView> {
        let tab = CenterTab::Terminal {
            agent: self.mercury.id,
            slot: 0,
        };
        let found = cx.read(|cx| {
            let center = self.shell.shell.read(cx).center_panel().read(cx);
            let panel = center.tab_view(tab)?.downcast::<TerminalPanel>().ok()?;
            Some(panel.read(cx).view().clone())
        });
        found.unwrap_or_else(|| panic!("the terminal tab is open"))
    }

    fn push(&self, cx: &mut TestAppContext, event: TerminalEvent) {
        self.fake.push(Ok(event));
        frame(cx, self.shell.window);
    }

    fn output(&self, cx: &mut TestAppContext, bytes: &[u8]) {
        self.push(cx, TerminalEvent::Bytes(bytes.to_vec()));
    }

    /// Puts the keyboard in the terminal's grid.
    fn focus(&self, cx: &mut TestAppContext) {
        let view = self.view(cx);
        self.in_window(cx, |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx);
        });
    }

    fn in_window(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
    ) {
        let done = cx.update_window(self.shell.window.into(), |_, window, cx| f(window, cx));
        if let Err(e) = done {
            panic!("the shell's window: {e}");
        }
        frame(cx, self.shell.window);
    }

    fn keys(&self, cx: &mut TestAppContext, keys: &str) {
        cx.simulate_keystrokes(self.shell.window.into(), keys);
        frame(cx, self.shell.window);
    }

    fn input(&self, cx: &mut TestAppContext, text: &str) {
        cx.simulate_input(self.shell.window.into(), text);
        frame(cx, self.shell.window);
    }

    /// The writes sent since the last read, joined.
    fn written(&self) -> Vec<u8> {
        self.fake.written().concat()
    }

    fn display_offset(&self, cx: &TestAppContext) -> usize {
        let view = self.view(cx);
        cx.read(|cx| view.read(cx).screen().frame().display_offset)
    }
}

#[gpui_kit::test]
fn typed_text_reaches_the_input(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.input(cx, "ls");
    typing.keys(cx, "enter ctrl-c");
    assert_eq!(typing.written(), b"ls\r\x03".to_vec());
}

#[gpui_kit::test]
fn keys_and_replies_keep_their_order(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.input(cx, "a");
    typing.output(cx, b"\x1b[6n");
    typing.input(cx, "b");
    assert_eq!(
        typing.fake.written(),
        [b"a".to_vec(), b"\x1b[1;1R".to_vec(), b"b".to_vec()]
    );
}

#[gpui_kit::test]
fn special_keys_send_their_sequences(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.keys(cx, "up ctrl-c tab f5 ctrl-/");
    assert_eq!(
        typing.fake.written(),
        [
            b"\x1b[A".to_vec(),
            vec![3],
            b"\t".to_vec(),
            b"\x1b[15~".to_vec(),
            vec![31]
        ]
    );
}

#[gpui_kit::test]
fn the_editing_and_moving_keys_reach_the_shell(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.keys(
        cx,
        "escape backspace delete shift-tab home end left down pageup ctrl-a",
    );
    assert_eq!(
        typing.fake.written(),
        [
            vec![0x1b],
            vec![0x7f],
            b"\x1b[3~".to_vec(),
            b"\x1b[Z".to_vec(),
            b"\x1b[H".to_vec(),
            b"\x1b[F".to_vec(),
            b"\x1b[D".to_vec(),
            b"\x1b[B".to_vec(),
            b"\x1b[5~".to_vec(),
            vec![1],
        ]
    );
}

#[gpui_kit::test]
fn ctrl_w_and_ctrl_b_reach_the_shell_not_the_app(cx: &mut TestAppContext) {
    let typing = Typing::open_with_chat(cx, true);
    // The shell's keys as Linux has them.
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new(
                "ctrl-w",
                CloseActiveTab,
                Some(helmsmith_desktop_app::app::shell::KEY_CONTEXT),
            ),
            KeyBinding::new(
                "ctrl-b",
                ToggleAgentsPane,
                Some(helmsmith_desktop_app::app::shell::KEY_CONTEXT),
            ),
            KeyBinding::new(
                "ctrl-\\",
                ToggleLeftMenu,
                Some(helmsmith_desktop_app::app::shell::KEY_CONTEXT),
            ),
        ]);
    });
    let mode = |cx: &TestAppContext| cx.read(|cx| typing.shell.state.read(cx).left_pane_mode());
    let before = mode(cx);
    typing.focus(cx);
    typing.keys(cx, "ctrl-w ctrl-b ctrl-\\");
    assert_eq!(typing.fake.written(), [vec![23], vec![2], vec![28]]);
    assert_eq!(typing.shell.text(cx), "[Mercury,Terminal · Mercury*]");
    assert_eq!(mode(cx), before, "the agents pane did not move");
    let hidden = cx.read(|cx| {
        let chrome = typing.shell.shell.read(cx).services().chrome.clone();
        chrome.read(cx).left_menu_hidden()
    });
    assert!(!hidden, "the left menu is still shown");

    // In the chat, ctrl-w is the app's.
    typing
        .shell
        .dispatch(cx, Action::OpenTab(typing.mercury.id));
    let chat = typing.shell.panel(cx, &typing.mercury);
    typing.in_window(cx, |window, cx| {
        chat.read(cx).focus_handle(cx).focus(window, cx);
    });
    typing.keys(cx, "ctrl-w");
    assert_eq!(typing.shell.text(cx), "[Terminal · Mercury*]");
}

#[gpui_kit::test]
fn ime_marked_text_is_not_sent_until_committed(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    let view = typing.view(cx);
    typing.in_window(cx, |window, cx| {
        view.update(cx, |view, cx| {
            view.replace_and_mark_text_in_range(None, "か", None, window, cx);
        });
    });
    assert!(typing.written().is_empty());
    typing.keys(cx, "up");
    assert!(
        typing.written().is_empty(),
        "a key while marked sends nothing"
    );
    typing.in_window(cx, |window, cx| {
        view.update(cx, |view, cx| {
            view.replace_text_in_range(None, "か", window, cx);
        });
    });
    assert_eq!(typing.written(), "か".as_bytes().to_vec());
    typing.keys(cx, "up");
    assert_eq!(
        typing.written(),
        b"\x1b[A".to_vec(),
        "keys again once committed"
    );
}

#[gpui_kit::test]
fn shift_page_keys_scroll_the_scrollback(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    typing.output(cx, lines.as_bytes());
    typing.keys(cx, "shift-pageup");
    assert!(typing.display_offset(cx) > 0);
    assert!(typing.written().is_empty());
    typing.keys(cx, "shift-pagedown");
    typing.keys(cx, "shift-pageup");
    assert!(typing.display_offset(cx) > 0);
    typing.input(cx, "a");
    assert_eq!(
        typing.display_offset(cx),
        0,
        "typing goes back to the live screen"
    );
}

#[gpui_kit::test]
fn focus_changes_are_reported_only_when_asked(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    // Focus changes are told only in a window that is active.
    typing.in_window(cx, |window, _| window.activate_window());
    typing.in_window(cx, |window, cx| window.blur(cx));
    typing.focus(cx);
    assert!(typing.written().is_empty(), "no report unasked");

    typing.output(cx, b"\x1b[?1004h");
    typing.in_window(cx, |window, cx| window.blur(cx));
    typing.focus(cx);
    assert_eq!(
        typing.fake.written(),
        [b"\x1b[O".to_vec(), b"\x1b[I".to_vec()]
    );
}

impl Typing {
    /// The window position of the middle of shown cell `(col, line)`.
    fn cell(&self, cx: &mut TestAppContext, col: u16, line: u16) -> Point<Pixels> {
        let grid = self.shell.bounds(cx, terminal_cells_id(self.mercury.id, 0));
        let metrics = with_window(cx, self.shell.window, |window, cx| cell_metrics(window, cx));
        point(
            grid.origin.x + metrics.width * (f32::from(col) + 0.5),
            grid.origin.y + metrics.height * (f32::from(line) + 0.5),
        )
    }

    fn act(&self, cx: &mut TestAppContext, action: impl gpui_kit::Action) {
        self.focus(cx);
        self.in_window(cx, |window, cx| {
            window.dispatch_action(Box::new(action), cx)
        });
    }

    fn notice(&self, cx: &TestAppContext) -> Option<&'static str> {
        let view = self.view(cx);
        cx.read(|cx| view.read(cx).notice())
    }

    /// Clicks shown cell `(col, line)` with `modifiers` held.
    fn click_with(&self, cx: &mut TestAppContext, col: u16, line: u16, modifiers: Modifiers) {
        let at = self.cell(cx, col, line);
        self.in_window(cx, |window, cx| {
            window.change_modifiers(modifiers, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
            window.change_modifiers(Modifiers::default(), cx);
        });
    }
}

/// The key that opens a link with a click, held.
fn link_key() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers {
            platform: true,
            ..Modifiers::default()
        }
    } else {
        Modifiers {
            control: true,
            ..Modifiers::default()
        }
    }
}

#[gpui_kit::test]
fn a_paste_is_bracketed_when_the_program_asks(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.output(cx, b"\x1b[?2004h");
    cx.write_to_clipboard(ClipboardItem::new_string("a\x1b[201~b".to_owned()));
    typing.act(cx, Paste);
    assert_eq!(
        typing.fake.written(),
        [b"\x1b[200~a[201~b\x1b[201~".to_vec()],
        "one write"
    );
}

#[gpui_kit::test]
fn a_paste_too_long_for_one_frame_is_not_sent(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("a".repeat(70_000)));
    typing.act(cx, Paste);
    assert!(typing.fake.written().is_empty());
    assert_eq!(typing.notice(cx), Some(PASTE_TOO_LONG));
}

#[gpui_kit::test]
fn a_huge_paste_is_refused_before_it_is_encoded(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("a".repeat(5 * 1024 * 1024)));
    typing.act(cx, Paste);
    assert!(typing.fake.written().is_empty());
    assert_eq!(typing.notice(cx), Some(PASTE_TOO_LONG));
}

#[gpui_kit::test]
fn a_drag_selects_and_copy_copies(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.output(cx, b"hello world");
    let (from, to) = (typing.cell(cx, 6, 0), typing.cell(cx, 10, 0));
    typing.in_window(cx, |window, cx| {
        window.pointer_move(from, None, cx);
        window.pointer_down(from, MouseButton::Left, cx);
        window.pointer_move(to, Some(MouseButton::Left), cx);
        window.pointer_up(to, MouseButton::Left, cx);
    });
    assert!(typing.written().is_empty(), "a selection sends nothing");
    typing.act(cx, Copy);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("world"));
}

#[gpui_kit::test]
fn a_click_is_reported_when_the_program_asks(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.output(cx, b"\x1b[?1000h\x1b[?1006h");
    typing.click_with(cx, 0, 0, Modifiers::default());
    assert_eq!(
        typing.fake.written(),
        [b"\x1b[<0;1;1M".to_vec(), b"\x1b[<0;1;1m".to_vec()]
    );
}

#[gpui_kit::test]
fn motion_is_reported_under_any_motion_mode(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.output(cx, b"\x1b[?1003h\x1b[?1006h");
    let at = typing.cell(cx, 2, 0);
    typing.in_window(cx, |window, cx| window.pointer_move(at, None, cx));
    assert!(typing.fake.written().contains(&b"\x1b[<35;3;1M".to_vec()));
}

#[gpui_kit::test]
fn a_modifier_click_opens_only_http_links(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.output(cx, b"https://example.com/x file:///etc/x");
    typing.click_with(cx, 25, 0, link_key());
    assert_eq!(cx.opened_url(), None, "a file link never opens");
    typing.click_with(cx, 3, 0, link_key());
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/x"));
    assert!(typing.written().is_empty());
}

#[gpui_kit::test]
fn find_counts_and_moves(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.output(cx, b"foo bar foo");
    typing.act(cx, Find);
    typing.input(cx, "foo");
    let count = |cx: &mut TestAppContext| label_of(cx, typing.shell.window, FIND_COUNT_ID);
    assert_eq!(count(cx).as_deref(), Some("1 of 2"));
    typing.keys(cx, "enter");
    assert_eq!(count(cx).as_deref(), Some("2 of 2"));
    assert!(typing.written().is_empty(), "nothing reached the shell");
    typing.keys(cx, "escape");
    assert_eq!(count(cx), None, "the bar is gone");
    let view = typing.view(cx);
    let focused = with_window(cx, typing.shell.window, |window, cx| {
        view.read(cx).focus_handle(cx).is_focused(window)
    });
    assert!(focused, "the keyboard is back in the grid");
}

#[gpui_kit::test]
fn the_wheel_scrolls_the_scrollback(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    let lines: String = (0..200).map(|n| format!("line {n}\r\n")).collect();
    typing.output(cx, lines.as_bytes());
    let grid = terminal_grid_id(typing.mercury.id, 0);
    typing.in_window(cx, |window, cx| {
        window.scroll(grid, ScrollDelta::Lines(point(0., 1.)), cx);
    });
    assert!(typing.display_offset(cx) > 0);
    assert!(typing.written().is_empty());
    typing.input(cx, "a");
    assert_eq!(typing.display_offset(cx), 0);
}

#[gpui_kit::test]
fn a_frame_s_wheel_reports_go_as_one_write(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.output(cx, b"\x1b[?1000h\x1b[?1006h");
    let at = typing.cell(cx, 0, 0);
    // Three turns before the next frame, as a fast wheel gives them.
    typing.in_window(cx, |window, cx| {
        for _ in 0..3 {
            let turn = ScrollEvent {
                position: at,
                delta: ScrollDelta::Lines(point(0., 1.)),
                ..ScrollEvent::default()
            };
            window.dispatch_event(PlatformInput::Scroll(turn), cx);
        }
    });
    let written = typing.fake.written();
    assert_eq!(written.len(), 1, "one write for the frame");
    assert_eq!(
        written[0],
        b"\x1b[<64;1;1M".repeat(9),
        "three lines a turn, three turns"
    );
}

#[gpui_kit::test]
fn a_link_says_where_it_goes_before_a_click_opens_it(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.output(cx, b"\x1b]8;;https://example.com/b\x1b\\here\x1b]8;;\x1b\\");
    let over = typing.cell(cx, 1, 0);
    let bar = |cx: &mut TestAppContext| label_of(cx, typing.shell.window, TERMINAL_BAR_ID);
    typing.in_window(cx, |window, cx| window.pointer_move(over, None, cx));
    assert_eq!(bar(cx), None, "not without the link key");
    typing.in_window(cx, |window, cx| {
        window.change_modifiers(link_key(), cx);
        window.pointer_move(over, None, cx);
    });
    assert_eq!(bar(cx).as_deref(), Some("https://example.com/b"));
    assert_eq!(cx.opened_url(), None, "shown, not opened");
}

#[gpui_kit::test]
fn a_link_key_click_is_the_program_s_off_a_link_and_the_link_s_on_one(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.output(cx, b"\x1b[?1000h\x1b[?1006hplain https://example.com/x");
    let _ = typing.fake.sent();
    typing.click_with(cx, 1, 0, link_key());
    assert_eq!(cx.opened_url(), None);
    assert_eq!(
        typing.fake.written().len(),
        2,
        "off a link, the program hears the press and the release"
    );
    typing.click_with(cx, 9, 0, link_key());
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/x"));
    assert!(
        typing.written().is_empty(),
        "on a link, neither the press nor its release is reported"
    );
}

/// Sets which Option key sends Meta, as Settings does.
fn set_option_as_meta(cx: &mut TestAppContext, typing: &Typing, choice: OptionAsMeta) {
    typing.shell.state.update(cx, |state, cx| {
        let mut settings = state.appearance_settings().clone();
        settings.option_as_meta = choice;
        state.set_appearance(settings, cx);
    });
    frame(cx, typing.shell.window);
}

/// On macOS, Option types its layout's character unless Settings makes it Meta: a simulated key
/// names no side, so only `Both` applies to it.
#[cfg(target_os = "macos")]
#[gpui_kit::test]
fn option_sends_meta_when_settings_say_so(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    typing.keys(cx, "alt-b");
    assert!(typing.written().is_empty(), "off: Option is the layout's");
    set_option_as_meta(cx, &typing, OptionAsMeta::Both);
    typing.focus(cx);
    typing.keys(cx, "alt-b alt-shift-b");
    assert_eq!(
        typing.fake.written(),
        [b"\x1bb".to_vec(), b"\x1bB".to_vec()]
    );
    // A command shortcut is still the app's.
    typing.keys(cx, "cmd-alt-b");
    assert!(typing.written().is_empty());
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
fn option_as_meta_leaves_a_composition_alone(cx: &mut TestAppContext) {
    let typing = Typing::open(cx);
    set_option_as_meta(cx, &typing, OptionAsMeta::Both);
    typing.focus(cx);
    let view = typing.view(cx);
    typing.in_window(cx, |window, cx| {
        view.update(cx, |view, cx| {
            view.replace_and_mark_text_in_range(None, "か", None, window, cx);
        });
    });
    typing.keys(cx, "alt-b");
    assert!(
        typing.written().is_empty(),
        "a key while composing is the input method's"
    );
}

/// A shell holding Mercury with its first terminal open over a socket that hangs: its input
/// waits in one place, which the test reads only when it says so.
fn hung(cx: &mut TestAppContext) -> Typing {
    let mercury = agent("Mercury");
    let fake = Rc::new(FakeTerminals::default());
    fake.answer_attach(AttachAnswer::Hung);
    let options = ShellOptions {
        terminal_commands: Some(fake.clone()),
        ..Default::default()
    };
    let shell = open_tabs_shell_with(cx, options, (1200., 800.), &[&mercury], &[]);
    shell.dispatch(
        cx,
        Action::OpenTerminal {
            agent: mercury.id,
            slot: 0,
            kind: TerminalKind::Shell,
        },
    );
    let typing = Typing {
        shell,
        mercury,
        fake,
    };
    typing.push(
        cx,
        TerminalEvent::Replay {
            cut: false,
            bytes: 0,
        },
    );
    typing.focus(cx);
    typing
}

/// Reads what the hung socket held, a frame at a time, letting the writer go on, until no more
/// comes: every frame sent.
fn unhang(cx: &mut TestAppContext, typing: &Typing) -> Vec<SentFrame> {
    let mut all = Vec::new();
    loop {
        let sent = typing.fake.sent();
        if sent.is_empty() {
            return all;
        }
        all.extend(sent);
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn a_hung_socket_bounds_the_input_and_says_so(cx: &mut TestAppContext) {
    let typing = hung(cx);
    for _ in 0..250 {
        typing.input(cx, "a");
    }
    assert_eq!(typing.notice(cx), Some(INPUT_DROPPED));
    let sent = unhang(cx, &typing)
        .into_iter()
        .filter(|frame| matches!(frame, SentFrame::Input(_)))
        .count();
    assert!(
        (60..=70).contains(&sent),
        "at most the queue's 64 and the socket's few were kept: {sent}"
    );
    // Once the socket reads again, typing is sent and the notice goes.
    typing.input(cx, "b");
    assert_eq!(typing.notice(cx), None);
    let after = unhang(cx, &typing);
    assert_eq!(after, [SentFrame::Input(b"b".to_vec())]);
}

#[gpui_kit::test]
fn a_resize_is_never_dropped(cx: &mut TestAppContext) {
    let typing = hung(cx);
    for _ in 0..100 {
        typing.input(cx, "a");
    }
    cx.simulate_window_resize(
        typing.shell.window.into(),
        gpui_kit::size(px(900.), px(500.)),
    );
    frame(cx, typing.shell.window);
    let sent = unhang(cx, &typing);
    let sizes: Vec<_> = sent
        .iter()
        .filter_map(|frame| match frame {
            SentFrame::Resize(size) => Some(*size),
            SentFrame::Input(_) => None,
        })
        .collect();
    let Some(last) = sizes.last() else {
        panic!("the resize was sent: {sent:?}");
    };
    let view = typing.view(cx);
    let shown = cx.read(|cx| view.read(cx).screen().size());
    assert_eq!((last.cols, last.rows), (shown.cols, shown.rows));
}

#[gpui_kit::test]
fn motion_reports_go_first_and_say_nothing(cx: &mut TestAppContext) {
    let typing = hung(cx);
    typing.output(cx, b"\x1b[?1003h\x1b[?1006h");
    let (a, b) = (typing.cell(cx, 1, 0), typing.cell(cx, 2, 0));
    typing.in_window(cx, |window, cx| {
        for n in 0..200 {
            window.pointer_move(if n % 2 == 0 { a } else { b }, None, cx);
        }
    });
    assert_eq!(
        typing.notice(cx),
        None,
        "a motion report dropped says nothing"
    );
    let sent = unhang(cx, &typing).len();
    assert!(sent <= 70, "the motion waiting is bounded: {sent}");
}
