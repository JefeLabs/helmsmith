//! Headless checks of the data folder's card as Settings draws it, on a
//! moved data folder until Done: its buttons stay inside the card and each
//! is drawn as a button, its Quit quits the app as ⌘Q does, and the section
//! says its title once, and a change of the card's stage brings it into
//! view. The data folder is a
//! temporary one, and no daemon runs: the daemon's program named here does
//! not exist, and no press here runs it.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::fs;
use std::path::PathBuf;

use common::ui::{open_shell_options, quad_at};
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    point, px, AppContext as _, Bounds, ElementId, Pixels, ScrollDelta, TestAppContext,
    WindowHandle,
};
use helmsmith_desktop_app::app::data_folder::DataFolderMove;
use helmsmith_desktop_app::app::view_models::SettingsSection;
use helmsmith_desktop_app::app::views::settings::{section_header_id, SETTINGS_SCROLL_ID};
use helmsmith_desktop_app::app::views::workspaces::move_card::{
    CHECK_AGAIN_ID, DATA_FOLDER_ID, DONE_ID, GO_BACK_ID, QUIT_ID, SHOW_ID,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_desktop_model::atomic_file::release_home;
use helmsmith_desktop_model::data_folder::{DataFolder, TITLE};
use helmsmith_protocol::daemon::{HomeKind, MovedFrom, MOVED_FROM};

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
}

/// A shell whose Settings holds the Data folder section of `home`, in a
/// window 1200 wide and `height` tall.
fn open(cx: &mut TestAppContext, home: &MovedHome, height: f32) -> WindowHandle<Root> {
    let global = home.global();
    cx.update(|cx| cx.set_global(global));
    let (window, _) = open_shell_options(cx, ShellOptions::default(), (1200., height));
    frame(cx, window);
    window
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

/// Go back is pressed with the card in view, then Settings is scrolled to
/// its top while Go back runs: when it ends, the card's new stage (here,
/// that going back did not finish, with Quit) is brought into view, its top
/// within Settings' visible area.
#[gpui_kit::test]
fn a_change_of_stage_brings_the_card_into_view(cx: &mut TestAppContext) {
    // Go back runs the daemon's program, which does not exist, on a thread.
    cx.executor().allow_parking();
    let home = MovedHome::new();
    let window = open(cx, &home, 800.);
    with_window(cx, window, |window, cx| {
        scroll_settings(window, -100_000., cx)
    });
    let (card, pane) = (
        bounds_of(cx, window, DATA_FOLDER_ID),
        bounds_of(cx, window, SETTINGS_SCROLL_ID),
    );
    assert!(
        card.top() >= pane.top() && card.top() < pane.bottom(),
        "the card is not in view before the press: {card:?} in {pane:?}"
    );
    with_window(cx, window, |window, cx| {
        window.click(GO_BACK_ID, cx);
        scroll_settings(window, 100_000., cx);
    });
    for _ in 0..200 {
        frame(cx, window);
        if with_window(cx, window, |window, _| window.try_find(QUIT_ID).is_some()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    frame(cx, window);
    let (card, pane) = (
        bounds_of(cx, window, DATA_FOLDER_ID),
        bounds_of(cx, window, SETTINGS_SCROLL_ID),
    );
    assert!(
        with_window(cx, window, |window, _| window.try_find(QUIT_ID).is_some()),
        "Go back did not end"
    );
    assert!(
        card.top() >= pane.top() && card.top() < pane.bottom(),
        "the card is out of view: {card:?} in {pane:?}"
    );
}
