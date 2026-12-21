//! Headless checks of the data folder's card as Settings draws it: on a
//! moved data folder until Done, its buttons stay inside the card and each
//! is drawn as a button, its Quit quits the app as ⌘Q does, and the section
//! says its title once; when Move my data, Go back or Done ends, the card's
//! new stage is brought into view while Settings is on screen, and Settings
//! is never brought back once the person left it; after Done, Move this
//! sign-in shows Settings' Sign-ins. The data folder is a temporary one,
//! and no daemon runs: the daemon's program named here does not exist, or
//! is a stand-in written here that prints nothing.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use common::root::{no_remote, offline_shells, open_root, recording_engine};
use common::ui::{open_shell_options, quad_at};
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, AppContext as _, Bounds, ElementId, Entity, Pixels, ScrollDelta, TestAppContext,
    WindowHandle,
};
use helmsmith_desktop_app::app::app_root::AppRootOptions;
use helmsmith_desktop_app::app::data_folder::DataFolderMove;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::view_models::SettingsSection;
use helmsmith_desktop_app::app::views::rail::RailEntry;
use helmsmith_desktop_app::app::views::settings::{section_header_id, SETTINGS_SCROLL_ID};
use helmsmith_desktop_app::app::views::workspaces::move_card::{
    DataFolderCard, CHECK_AGAIN_ID, DATA_FOLDER_ID, DONE_ID, GO_BACK_ID, MOVE_ID, MOVE_SIGN_IN_ID,
    QUIT_ID, SHOW_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_desktop_model::atomic_file::release_home;
use helmsmith_desktop_model::data_folder::{DataFolder, TITLE};
use helmsmith_protocol::daemon::{HomeKind, MovedFrom, MOVED_FROM, MOVED_TO};

/// A user's home whose data folder was moved and Done not pressed: the old
/// folder is kept, the new one names it in its `moved-from`.
struct MovedHome {
    _tmp: tempfile::TempDir,
    folder: DataFolder,
}

impl MovedHome {
    fn new() -> MovedHome {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let folder = DataFolder {
            user_home: tmp.path().join("user"),
            kind: HomeKind::New,
        };
        let (old, new) = (folder.old_home(), folder.new_home());
        fs::create_dir_all(&old).unwrap_or_else(|e| panic!("{e}"));
        fs::create_dir_all(&new).unwrap_or_else(|e| panic!("{e}"));
        let marker = MovedFrom {
            from: old,
            label: "move".to_owned(),
            at: "2026-12-21T10:00:00Z".to_owned(),
            nested: Vec::new(),
        };
        fs::write(
            new.join(MOVED_FROM),
            serde_json::to_vec(&marker).unwrap_or_else(|e| panic!("{e}")),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        MovedHome { _tmp: tmp, folder }
    }

    fn app_home(&self) -> PathBuf {
        self.folder.new_home()
    }

    /// What the app knows of it, as `run` sets it.
    fn global(&self) -> DataFolderMove {
        DataFolderMove {
            folder: self.folder.clone(),
            app_home: self.app_home(),
            daemon_bin: self.folder.user_home.join("no-helmsmithd"),
            root: None,
        }
    }

    /// Done is offered: the new folder's daemon has started once (its run
    /// folder), and the old folder says it was moved.
    fn offer_done(&self) {
        let (old, new) = (self.folder.old_home(), self.folder.new_home());
        fs::create_dir_all(new.join("run")).unwrap_or_else(|e| panic!("{e}"));
        fs::write(old.join(MOVED_TO), b"{}").unwrap_or_else(|e| panic!("{e}"));
    }
}

/// A stand-in for the daemon's program, written in `dir`: it prints nothing
/// and ends well.
fn stand_in(dir: &std::path::Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let program = dir.join("stand-in");
    fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap_or_else(|e| panic!("{e}"));
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| panic!("{e}"));
    program
}

/// A user's home whose data is still in the old folder: the move is
/// offered. The daemon's program is a stand-in written here that prints
/// nothing and ends well, so the check finds nothing that holds the move,
/// and the move's report is empty. No daemon runs on the old folder, so
/// Move my data stops none.
struct OldHome {
    _tmp: tempfile::TempDir,
    folder: DataFolder,
    program: PathBuf,
}

impl OldHome {
    fn new() -> OldHome {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let folder = DataFolder {
            user_home: tmp.path().join("user"),
            kind: HomeKind::OldNotMoved,
        };
        fs::create_dir_all(folder.old_home()).unwrap_or_else(|e| panic!("{e}"));
        let program = stand_in(tmp.path());
        OldHome {
            _tmp: tmp,
            folder,
            program,
        }
    }

    /// What the app knows of it, as `run` sets it.
    fn global(&self) -> DataFolderMove {
        DataFolderMove {
            folder: self.folder.clone(),
            app_home: self.folder.old_home(),
            daemon_bin: self.program.clone(),
            root: None,
        }
    }
}

/// A shell whose Settings holds the Data folder section of `home`, in a
/// window 1200 wide and `height` tall.
fn open(cx: &mut TestAppContext, home: &MovedHome, height: f32) -> WindowHandle<Root> {
    open_with_shell(cx, home, height).0
}

/// [`open`], with the shell.
fn open_with_shell(
    cx: &mut TestAppContext,
    home: &MovedHome,
    height: f32,
) -> (WindowHandle<Root>, Entity<Shell>) {
    let global = home.global();
    cx.update(|cx| cx.set_global(global));
    let (window, shell) = open_shell_options(cx, ShellOptions::default(), (1200., height));
    frame(cx, window);
    (window, shell)
}

/// A shell whose Settings offers the move of `home`, in a window 1200 wide
/// and `height` tall, once the card's first check has ended: Move my data
/// can be pressed.
fn open_offer(cx: &mut TestAppContext, home: &OldHome, height: f32) -> WindowHandle<Root> {
    let global = home.global();
    cx.update(|cx| cx.set_global(global));
    let (window, _) = open_shell_options(cx, ShellOptions::default(), (1200., height));
    for _ in 0..200 {
        frame(cx, window);
        if with_window(cx, window, |window, _| {
            window.find(MOVE_ID).disabled() != Some(true)
        }) {
            return window;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("Move my data is never offered");
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
}

fn with_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        out = Some(f(window, cx));
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    out.unwrap_or_else(|| panic!("nothing was read"))
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
}

fn bounds_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    let bounds = with_window(cx, window, |window, _| {
        window.try_find(id).map(|found| found.bounds())
    });
    bounds.unwrap_or_else(|| panic!("a part the test reads is not drawn"))
}

/// Whether `inner` lies within `outer`.
fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.right() <= outer.right()
        && inner.top() >= outer.top()
        && inner.bottom() <= outer.bottom()
}

/// The app's windows.
fn windows(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| cx.windows().len())
}

/// Until Done, the card offers Done, Go back, Check again and Show in
/// Finder: in the Settings pane's width, the row wraps, so each button is
/// inside the card.
#[gpui_kit::test]
fn each_button_of_a_moved_folder_is_inside_the_card(cx: &mut TestAppContext) {
    let home = MovedHome::new();
    let window = open(cx, &home, 7150.);
    let card = bounds_of(cx, window, DATA_FOLDER_ID);
    for id in [DONE_ID, GO_BACK_ID, CHECK_AGAIN_ID, SHOW_ID] {
        let button = bounds_of(cx, window, id);
        assert!(
            inside(button, card),
            "{id} is not inside the card: {button:?} in {card:?}"
        );
    }
}

/// Show in Finder is drawn as Check again is, a button with its border,
/// never as plain text beside them.
#[gpui_kit::test]
fn show_in_finder_is_drawn_as_a_button(cx: &mut TestAppContext) {
    let home = MovedHome::new();
    let window = open(cx, &home, 7150.);
    for id in [CHECK_AGAIN_ID, SHOW_ID] {
        let button = bounds_of(cx, window, id);
        let edge = point(button.left() + px(0.5), button.center().y);
        let quad = with_window(cx, window, |window, _| quad_at(window, edge));
        assert!(
            quad.border_widths.left > gpui_kit::ScaledPixels(0.)
                && !quad.border_color.is_transparent(),
            "{id} has no border"
        );
    }
}

/// Settings' Data folder section says "Data folder" once, in its header:
/// the card under it does not say it again.
#[gpui_kit::test]
fn the_section_says_its_title_once(cx: &mut TestAppContext) {
    let home = MovedHome::new();
    let window = open(cx, &home, 7150.);
    let header = section_header_id(SettingsSection::DataFolder);
    let label = with_window(cx, window, |window, _| {
        window
            .try_find(header)
            .and_then(|found| found.label().map(str::to_owned))
    });
    assert_eq!(label.as_deref(), Some(TITLE), "the section's header");
    let card = bounds_of(cx, window, DATA_FOLDER_ID);
    let in_card: Vec<Bounds<Pixels>> = with_window(cx, window, |window, _| {
        test_support::texts(window)
            .into_iter()
            .filter(|text| text.text() == TITLE && inside(text.bounds(), card))
            .map(|text| text.bounds())
            .collect()
    });
    assert!(in_card.is_empty(), "the card says its title: {in_card:?}");
}

/// Once the app let go of its data folder, the card offers only Quit, and
/// Quit quits the app as ⌘Q does: the window closes. The press comes in the
/// active window, as a person's does: an action the click asked of the app
/// (`App::dispatch_action`) went to that window while it was being updated
/// by the click itself, and was lost.
#[gpui_kit::test]
fn quit_on_the_card_quits_the_app(cx: &mut TestAppContext) {
    let home = MovedHome::new();
    let window = open(cx, &home, 7150.);
    // The app's window is the active one, as when a person clicks in it.
    with_window(cx, window, |window, _| window.activate_window());
    release_home(&home.app_home());
    click(cx, window, GO_BACK_ID);
    frame(cx, window);
    assert!(
        with_window(cx, window, |window, _| window.try_find(QUIT_ID).is_some()),
        "the card does not offer Quit"
    );
    click(cx, window, QUIT_ID);
    cx.run_until_parked();
    assert_eq!(windows(cx), 0, "the window is still open");
}

/// Scrolls Settings by `dy` (negative: down), as a wheel does.
fn scroll_settings(window: &mut gpui_kit::Window, dy: f32, cx: &mut gpui_kit::App) {
    window.scroll(
        SETTINGS_SCROLL_ID,
        ScrollDelta::Pixels(point(px(0.), px(dy))),
        cx,
    );
}

/// Whether the card's top is within Settings' visible area.
fn card_in_view(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    let (card, pane) = (
        bounds_of(cx, window, DATA_FOLDER_ID),
        bounds_of(cx, window, SETTINGS_SCROLL_ID),
    );
    card.top() >= pane.top() && card.top() < pane.bottom()
}

/// Whether `id` is drawn.
fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) -> bool {
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Lets the press's work run, off the window's thread too, until `id` is
/// drawn.
fn run_until_drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &'static str) {
    for _ in 0..200 {
        frame(cx, window);
        if drawn(cx, window, id) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{id} is never drawn");
}

/// Settings is scrolled to its end, so the card is in view; `press` is
/// pressed, and the card's Running stage is drawn, with the press's own
/// change of stage handled. Then Settings is scrolled to its top, while the
/// work runs: the card is out of view. When the work ends (`ended` is
/// drawn), its change of stage brings the card back into view.
fn the_end_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    press: &'static str,
    ended: &'static str,
) {
    with_window(cx, window, |window, cx| {
        scroll_settings(window, -100_000., cx)
    });
    assert!(
        card_in_view(cx, window),
        "the card is not in view before the press"
    );
    // No task runs between these updates: only a frame's `run_until_parked`
    // lets the press's work go on.
    with_window(cx, window, |window, cx| window.click(press, cx));
    with_window(cx, window, |_, _| ());
    with_window(cx, window, |window, cx| {
        scroll_settings(window, 100_000., cx)
    });
    assert!(
        !drawn(cx, window, ended),
        "{press}'s work ended before Settings was scrolled"
    );
    assert!(
        !card_in_view(cx, window),
        "the card is still in view at Settings' top"
    );
    run_until_drawn(cx, window, ended);
    frame(cx, window);
    assert!(
        card_in_view(cx, window),
        "the card is out of view when {press}'s work ends"
    );
}

/// When Go back ends (here, it did not finish, and Quit is offered), the
/// card's new stage is brought into view.
#[gpui_kit::test]
fn the_end_of_go_back_brings_the_card_into_view(cx: &mut TestAppContext) {
    // Go back runs the daemon's program, which does not exist, on a thread.
    cx.executor().allow_parking();
    let home = MovedHome::new();
    let window = open(cx, &home, 800.);
    the_end_of(cx, window, GO_BACK_ID, QUIT_ID);
}

/// When Done ends (here, the daemon's program does not exist, so Done is
/// offered again with why), the card's new stage is brought into view.
#[gpui_kit::test]
fn the_end_of_done_brings_the_card_into_view(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = MovedHome::new();
    home.offer_done();
    let window = open(cx, &home, 800.);
    assert!(
        !with_window(cx, window, |window, _| window.find(DONE_ID).disabled()
            == Some(true)),
        "Done is not offered"
    );
    the_end_of(cx, window, DONE_ID, DONE_ID);
}

/// When Move my data ends (here, the stand-in program's report is empty,
/// so Quit is offered), the card's new stage is brought into view.
#[gpui_kit::test]
fn the_end_of_move_my_data_brings_the_card_into_view(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = OldHome::new();
    let window = open_offer(cx, &home, 800.);
    the_end_of(cx, window, MOVE_ID, QUIT_ID);
}

/// What the person sees of the shell's right side: the rail entry on
/// screen (`None` with the dock closed), and where the keyboard focus is.
fn right_side(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    shell: &Entity<Shell>,
) -> (Option<RailEntry>, Option<gpui_kit::FocusHandle>) {
    let shell = shell.clone();
    with_window(cx, window, move |window, cx| {
        (shell.read(cx).rail_active(cx), window.focused(cx))
    })
}

/// Go back is pressed in Settings, then the person goes `away` from
/// Settings while it runs. When it ends, the right side is as they left it:
/// Settings is not brought back, the dock is not opened, and the keyboard
/// focus stays where it is. Back in Settings, the card already offers
/// Quit, so Go back ended while they were away.
fn the_end_while_away(away: RailEntry, expected: Option<RailEntry>, cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = MovedHome::new();
    let (window, shell) = open_with_shell(cx, &home, 800.);
    with_window(cx, window, |window, cx| {
        scroll_settings(window, -100_000., cx)
    });
    // No task runs between these updates: only `run_until_parked` lets Go
    // back's work go on.
    with_window(cx, window, |window, cx| window.click(GO_BACK_ID, cx));
    with_window(cx, window, |_, _| ());
    with_window(cx, window, |window, cx| window.click(away.element_id(), cx));
    let before = right_side(cx, window, &shell);
    assert_eq!(before.0, expected, "the person did not leave Settings");
    let card = shell
        .read_with(cx, |shell, cx| {
            shell
                .settings_pane()
                .read(cx)
                .section_view::<DataFolderCard>()
        })
        .unwrap_or_else(|| panic!("Settings has no Data folder section"));
    // The card is drawn again only when its stage changes: here, when Go
    // back ends.
    let changed = Rc::new(Cell::new(false));
    let told = changed.clone();
    cx.update(|cx| cx.observe(&card, move |_, _| told.set(true)).detach());
    for _ in 0..200 {
        cx.run_until_parked();
        if changed.get() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(changed.get(), "Go back never ended");
    frame(cx, window);
    assert!(
        right_side(cx, window, &shell) == before,
        "the end of Go back changed the right side: {:?} then {:?}",
        before.0,
        right_side(cx, window, &shell).0
    );
    with_window(cx, window, |window, cx| {
        window.click(RailEntry::Settings.element_id(), cx)
    });
    assert!(
        drawn(cx, window, QUIT_ID),
        "Go back had not ended while the person was away"
    );
}

/// The person shows Feedback while Go back runs: Feedback stays.
#[gpui_kit::test]
fn the_end_of_go_back_leaves_another_pane_shown(cx: &mut TestAppContext) {
    the_end_while_away(RailEntry::Feedback, Some(RailEntry::Feedback), cx);
}

/// The person closes the right dock while Go back runs: it stays closed.
#[gpui_kit::test]
fn the_end_of_go_back_leaves_the_dock_closed(cx: &mut TestAppContext) {
    the_end_while_away(RailEntry::Settings, None, cx);
}

/// After Done, Move this sign-in shows Settings with Sign-ins expanded, as
/// the Workspaces page's does. Its press comes in the active window, as a
/// person's does: an action the click asked of the app
/// (`App::dispatch_action`) went to that window while it was being updated
/// by the click itself, and was lost. Done runs a stand-in program that
/// ends well, so the old folder is forgotten.
#[gpui_kit::test]
fn move_this_sign_in_shows_sign_ins(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let home = MovedHome::new();
    home.offer_done();
    let global = DataFolderMove {
        daemon_bin: stand_in(home._tmp.path()),
        ..home.global()
    };
    cx.update(|cx| cx.set_global(global));
    let (tab_host, _, _) = recording_engine();
    let (shells, _) = offline_shells(&home.app_home(), |_| vec![]);
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.app_home(),
            tab_host: Some(tab_host),
            shells,
            list_read_only: false,
            remote: no_remote(&home.app_home()),
        },
    );
    frame(cx, window);
    // The app's window is the active one, as when a person clicks in it.
    with_window(cx, window, |window, _| window.activate_window());
    let chrome = root.read_with(cx, |root, cx| {
        root.shell().read(cx).services().chrome.clone()
    });
    chrome.update(cx, |chrome, cx| {
        chrome.set_settings_section_expanded(SettingsSection::SignIns, false, cx)
    });
    with_window(cx, window, |window, cx| {
        scroll_settings(window, -100_000., cx)
    });
    click(cx, window, DONE_ID);
    run_until_drawn(cx, window, MOVE_SIGN_IN_ID);
    click(cx, window, MOVE_SIGN_IN_ID);
    frame(cx, window);
    assert!(
        chrome.read_with(cx, |chrome, _| {
            chrome.settings_section_expanded(SettingsSection::SignIns)
        }),
        "Sign-ins is not expanded"
    );
}
