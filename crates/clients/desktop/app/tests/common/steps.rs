//! The window steps the hosts' app tests share: a frame, a click, typing, and reading what
//! is drawn. None of them prints what a person typed.

use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, ElementId, MouseButton, Role, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::views::agents::CLOSE_AGENT_LABEL;

/// Lets every task run, draws a frame, and lets what it started run.
pub fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
}

/// Runs `f` on the window after a fresh frame.
pub fn with_window<R>(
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
    out.unwrap_or_else(|| panic!("the window drew no frame"))
}

/// Runs `f` on the frame the app last drew by itself, forcing none. GPUI's
/// test app draws a window again, with no refresh, once an entity its last
/// frame read has notified, and a dock's panel is then drawn from its cache
/// unless it, or a view inside it, notified. So this sees what the app would
/// show, where [`with_window`]'s fresh frame redraws every view.
///
/// Read through it when a test checks that a view drawn from a cache (a
/// dock's panel, the center panel's chats) is told to redraw after a change:
/// [`with_window`] and [`frame`] refresh the window, and a refresh draws
/// every view afresh whether or not it was told, so a missing observe or
/// notify passes there. Draw at least one frame before the change, so the
/// cache holds the old look. It shows that the panel was drawn again, not
/// which view was told: when the same change also tells another view in that
/// panel (the chat panel, through its agent bar, on a change of the
/// programs), count the one view's notifies with `cx.observe` instead.
pub fn as_drawn<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    cx.run_until_parked();
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| out = Some(f(window, cx)))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    out.unwrap_or_else(|| panic!("the window is gone"))
}

/// Clicks `id` after a fresh frame, then lets what it started run.
pub fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

/// Clicks the radio named `label` of the radio group `group`.
pub fn choose_by_label(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    group: &'static str,
    label: &str,
) {
    with_window(cx, window, |window, cx| {
        let target = window.within(group).find_by_label(label);
        let id = target
            .path()
            .last()
            .cloned()
            .unwrap_or_else(|| panic!("no radio named {label}"));
        window.within(group).click(id, cx);
    });
    frame(cx, window);
}

/// Puts `text` in the box `id` in place of what it holds.
pub fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    text: &str,
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.click(id, cx);
        window.press("cmd-a", cx);
        window.press("backspace", cx);
        window.input(text, cx);
    });
    frame(cx, window);
}

/// What the box `id` holds.
pub fn value_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> String {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).value().unwrap_or_default().to_owned()
    })
}

/// The accessible name of `id` (a button's label), when it is drawn.
pub fn name_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|e| e.label().map(str::to_owned))
    })
}

/// Whether `id` is drawn disabled.
pub fn disabled(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|e| e.disabled() == Some(true))
    })
}

/// What `id` reads to assistive technology: a `Label`'s text (its value), else its name;
/// `None` when it is not drawn.
pub fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|e| e.value().or(e.label()).map(str::to_owned))
    })
}

/// Whether a dialog shows.
pub fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    with_window(cx, window, |window, cx| window.has_active_dialog(cx))
}

/// Whether `id` is drawn.
pub fn drawn(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

/// Whether a menu is open.
pub fn menu_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    drawn(cx, window, "popup-menu")
}

/// The open menu's entry `id`: its accessible label, and whether its menu item is checked. The Kit's menu item
/// does not tell assistive technology that it is disabled: a disabled one is known by a click that leaves the menu
/// open ([`menu_open`]), as an item that can be chosen closes it.
pub fn menu_entry(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<(String, bool)> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        let menu = window.within("popup-menu");
        let entry = menu.try_find(id)?;
        let item = menu
            .find_all_by_role(Role::MenuItem)
            .into_iter()
            .find(|item| entry.path().starts_with(item.path()))?;
        Some((
            entry.label().unwrap_or_default().to_owned(),
            item.checked() == Some(true),
        ))
    })
}

/// Right-clicks the agents pane's item `id`, chooses `Close agent`, and lets the question open.
pub fn ask_to_close(cx: &mut TestAppContext, window: WindowHandle<Root>, id: ElementId) {
    cx.update_window(window.into(), |_, window, cx| window.right_click(id, cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    // The context menu is built after the event, deferred.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let item = window.find_by_label(CLOSE_AGENT_LABEL).bounds().center();
        window.pointer_down(item, MouseButton::Left, cx);
        window.pointer_up(item, MouseButton::Left, cx);
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
}
