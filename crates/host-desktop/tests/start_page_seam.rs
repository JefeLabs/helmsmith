//! How the window's root and its start page meet, read before the page is
//! given to the root by the app: the root's key comes first in the keymap
//! and the page's two Escapes right after it, each in its own context; what
//! the page says reaches the root once the page's own update is over; and
//! the root shows and hides the page, which takes the focus while shown.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::page::{frame, start_page};
use common::root::{no_remote, offline_shells, open_root};
use gpui_kit::base::Root;
use gpui_kit::{
    Action, AppContext as _, Entity, Focusable as _, Keystroke, TestAppContext, WindowHandle,
};
use helmsmith_desktop_app::app::app_root::{
    AppRoot, AppRootOptions, CloseWorkspaces, ShowWorkspaces,
};
use helmsmith_desktop_app::app::views::workspaces::{
    CloseForm, PageEvent, FORM_KEY_CONTEXT, KEY_CONTEXT,
};

/// The root's key, as `app_root::init` binds it on this platform.
const SHOW_WORKSPACES: &str = if cfg!(target_os = "macos") {
    "cmd-shift-o"
} else {
    "ctrl-shift-o"
};

/// An offline root on a scratch home, with the built-in Workspace open.
fn opened(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<AppRoot>, tempfile::TempDir) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let (shells, _) = offline_shells(home.path(), |_| Vec::new());
    let (window, root) = open_root(
        cx,
        AppRootOptions {
            app_home: home.path().to_owned(),
            tab_host: None,
            shells,
            list_read_only: false,
            remote: no_remote(home.path()),
        },
    );
    frame(cx, window);
    cx.update_window(window.into(), |_, window, _| window.activate_window())
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    (window, root, home)
}

fn show_page(cx: &mut TestAppContext, window: WindowHandle<Root>, root: &Entity<AppRoot>) {
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.show_page(window, cx));
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
}

#[gpui_kit::test]
fn the_page_s_escapes_follow_the_root_s_key_each_in_its_context(cx: &mut TestAppContext) {
    let (_window, _root, _home) = opened(cx);
    cx.update(|cx| {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let bindings: Vec<_> = keymap.bindings().collect();
        let at = bindings
            .iter()
            .position(|binding| binding.action().partial_eq(&ShowWorkspaces))
            .unwrap_or_else(|| panic!("the root's key is not bound"));
        let read = |offset: usize| {
            let binding = bindings
                .get(at + offset)
                .unwrap_or_else(|| panic!("nothing bound after the root's key"));
            let context = binding.predicate().map(|predicate| predicate.to_string());
            (binding.action().name(), context)
        };
        let typed = |offset: usize, keys: &'static str| {
            let keys = [Keystroke::parse(keys).unwrap_or_else(|e| panic!("{keys}: {e}"))];
            bindings[at + offset].match_keystrokes(&keys) == Some(false)
        };
        assert_eq!(read(0).0, ShowWorkspaces.name());
        assert!(typed(0, SHOW_WORKSPACES), "the root's key");
        assert_eq!(
            read(1),
            (CloseWorkspaces.name(), Some(KEY_CONTEXT.to_owned()))
        );
        assert!(typed(1, "escape"), "the page's Escape");
        assert_eq!(
            read(2),
            (CloseForm.name(), Some(FORM_KEY_CONTEXT.to_owned()))
        );
        assert!(typed(2, "escape"), "the form's Escape");
        assert_eq!(bindings.len(), at + 3, "the page's are the last bound");
    });
}

#[gpui_kit::test]
fn what_the_page_says_reaches_the_root_after_the_page_s_own_update(cx: &mut TestAppContext) {
    let (window, root, _home) = opened(cx);
    show_page(cx, window, &root);
    assert!(root.read_with(cx, |root, _| root.page_shown()));
    let page = start_page(cx, &root);
    let during = page.update(cx, |_, cx| {
        cx.emit(PageEvent::Back);
        root.read(cx).page_shown()
    });
    assert!(
        during,
        "the root heard the page before the page's update ended"
    );
    frame(cx, window);
    assert!(
        !root.read_with(cx, |root, _| root.page_shown()),
        "Back did not reach the root"
    );
}

#[gpui_kit::test]
fn the_shown_page_takes_the_focus_and_gives_it_back_when_hidden(cx: &mut TestAppContext) {
    let (window, root, _home) = opened(cx);
    let page = start_page(cx, &root);
    let page_has_focus = |cx: &mut TestAppContext| {
        cx.update_window(window.into(), |_, window, cx| {
            page.read(cx).focus_handle(cx).contains_focused(window, cx)
        })
        .unwrap_or_else(|e| panic!("the window is gone: {e}"))
    };
    assert!(!page_has_focus(cx), "the page has the focus while hidden");
    show_page(cx, window, &root);
    assert!(page_has_focus(cx), "the shown page does not have the focus");
    cx.update_window(window.into(), |_, window, cx| {
        root.update(cx, |root, cx| root.hide_page(window, cx));
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    assert!(!page_has_focus(cx), "the hidden page kept the focus");
    assert!(!root.read_with(cx, |root, _| root.page_shown()));
}
