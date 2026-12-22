//! What the element holding a web page takes for it, with stand-ins for the page that keep the
//! pointer as a native view does: the Edit menu's Undo and Redo while the page has the
//! keyboard, and the page's right-click menu, the app's own, with Copy and Select All, and
//! Inspect Element where it is given.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::input::{Redo, Undo};
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    div, point, px, size, AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Point, Render, Styled as _, TestAppContext,
    Window, WindowBounds, WindowOptions,
};
use helmsmith_web_host::edit::{take_edits, Edit};
use helmsmith_web_host::menu::{PageMenu, MENU_ID};

/// A page's place for the Edit menu: the edits it was asked for, and an element inside it with the keyboard.
struct EditPlace {
    inside: FocusHandle,
    asked: Rc<RefCell<Vec<Edit>>>,
}

impl Render for EditPlace {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let asked = self.asked.clone();
        let page = div().size_full().track_focus(&self.inside);
        take_edits(
            div().size_full(),
            Rc::new(move |edit| asked.borrow_mut().push(edit)),
        )
        .child(page)
    }
}

#[gpui_kit::test]
fn the_menu_s_undo_and_redo_reach_the_page_that_has_the_keyboard(cx: &mut TestAppContext) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let kept = asked.clone();
    let window = cx.add_window(|_, cx| EditPlace {
        inside: cx.focus_handle(),
        asked: kept,
    });
    window
        .update(cx, |place, window, cx| {
            let inside = place.inside.clone();
            // Elsewhere, the page's place takes nothing, and the menu says so.
            assert!(!window.is_action_available(&Undo, cx));
            inside.focus(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            assert!(window.is_action_available(&Undo, cx));
            assert!(window.is_action_available(&Redo, cx));
            window.dispatch_action(Box::new(Undo), cx);
            window.dispatch_action(Box::new(Redo), cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*asked.borrow(), [Edit::Undo, Edit::Redo]);
}

/// What the menu asked of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    Edit(Edit),
    Inspect,
}

/// A page's place: a stand-in for the page, which keeps the pointer as a native view does,
/// and its menu.
struct Place {
    page: FocusHandle,
    menu: PageMenu,
}

impl Render for Place {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .id("page")
            .size_full()
            .track_focus(&self.page)
            .occlude();
        // Something of the app's own, drawn over a corner of the page.
        let over = div()
            .id("over")
            .absolute()
            .top_0()
            .left_0()
            .size(px(80.))
            .occlude();
        // The page starts 100 px from the window's left edge.
        div()
            .size_full()
            .pl(px(100.))
            .child(self.menu.around(div().size_full().child(page)).child(over))
    }
}

struct Scene {
    page: FocusHandle,
    menu: PageMenu,
    window: gpui_kit::WindowHandle<gpui_kit::base::Root>,
    asked: Rc<RefCell<Vec<Asked>>>,
}

fn scene(cx: &mut TestAppContext, inspect: bool) -> Scene {
    cx.update(gpui_kit::init);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let (edits, inspected) = (asked.clone(), asked.clone());
    let mut kept = None;
    let mut menu_kept = None;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(),
            size: size(px(600.), px(400.)),
        })),
        ..Default::default()
    };
    let opened = cx.update(|cx| {
        gpui_kit::open_window(options, cx, |_, cx| {
            cx.new(|cx| {
                let page = cx.focus_handle();
                kept = Some(page.clone());
                let inspect = inspect.then(|| {
                    Rc::new(move || inspected.borrow_mut().push(Asked::Inspect)) as Rc<dyn Fn()>
                });
                let menu = PageMenu::new(
                    page.clone(),
                    Rc::new(move |edit| edits.borrow_mut().push(Asked::Edit(edit))),
                    inspect,
                );
                menu_kept = Some(menu.clone());
                Place { menu, page }
            })
        })
    });
    let Ok((window, _)) = opened else {
        panic!("the window did not open");
    };
    let Some(window) = window.downcast() else {
        panic!("the window has no root");
    };
    cx.run_until_parked();
    let (Some(page), Some(menu)) = (kept, menu_kept) else {
        panic!("the page was not made");
    };
    Scene {
        page,
        menu,
        window,
        asked,
    }
}

impl Scene {
    /// The page asks for its menu, as it does when it hears a right click at `at`, in the
    /// page's own coordinates.
    fn page_asks(&self, cx: &mut TestAppContext, at: Point<gpui_kit::Pixels>) {
        let menu = self.menu.clone();
        cx.update_window(self.window.into(), |_, window, cx| {
            menu.open_at(at, window, cx);
        })
        .unwrap_or_else(|e| panic!("the window has gone: {e}"));
        cx.run_until_parked();
    }

    fn right_click(&self, cx: &mut TestAppContext, at: Point<gpui_kit::Pixels>) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Right, cx);
            window.pointer_up(at, MouseButton::Right, cx);
        })
        .unwrap_or_else(|e| panic!("the window has gone: {e}"));
        cx.run_until_parked();
    }

    /// Where the open menu is, when one is.
    fn items(&self, cx: &mut TestAppContext) -> Option<Bounds<gpui_kit::Pixels>> {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find(MENU_ID).map(|menu| menu.bounds())
        })
        .unwrap_or_else(|e| panic!("the window has gone: {e}"))
    }

    fn click(&self, cx: &mut TestAppContext, at: Point<gpui_kit::Pixels>) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        })
        .unwrap_or_else(|e| panic!("the window has gone: {e}"));
        cx.run_until_parked();
    }
}

/// Where the menu's item number `ix` is, the first at the top.
fn item(menu: Bounds<gpui_kit::Pixels>, ix: f32) -> Point<gpui_kit::Pixels> {
    point(menu.origin.x + px(24.), menu.origin.y + px(18. + 28. * ix))
}

#[gpui_kit::test]
fn the_page_s_word_opens_the_app_s_menu_where_its_right_click_was(cx: &mut TestAppContext) {
    let scene = scene(cx, false);
    assert_eq!(scene.items(cx), None);
    scene.page_asks(cx, point(px(100.), px(150.)));
    let Some(menu) = scene.items(cx) else {
        panic!("no menu opened");
    };
    assert_eq!(menu.origin, point(px(200.), px(150.)));
    // Copy, then Select All.
    scene.click(cx, item(menu, 0.));
    assert_eq!(*scene.asked.borrow(), [Asked::Edit(Edit::Copy)]);
    assert_eq!(scene.items(cx), None, "a choice closes the menu");
    scene.page_asks(cx, point(px(0.), px(100.)));
    let Some(menu) = scene.items(cx) else {
        panic!("no menu opened");
    };
    scene.click(cx, item(menu, 1.));
    assert_eq!(
        *scene.asked.borrow(),
        [Asked::Edit(Edit::Copy), Asked::Edit(Edit::SelectAll)]
    );
}

/// A page takes the keyboard as it is pressed, after the app has had the press, and the menu
/// stays open.
#[gpui_kit::test]
fn the_menu_stays_when_the_page_takes_the_keyboard(cx: &mut TestAppContext) {
    let scene = scene(cx, false);
    scene.page_asks(cx, point(px(100.), px(150.)));
    let page = scene.page.clone();
    cx.update_window(scene.window.into(), |_, window, cx| page.focus(window, cx))
        .unwrap_or_else(|e| panic!("the window has gone: {e}"));
    cx.run_until_parked();
    let Some(menu) = scene.items(cx) else {
        panic!("the menu closed");
    };
    scene.click(cx, item(menu, 0.));
    assert_eq!(*scene.asked.borrow(), [Asked::Edit(Edit::Copy)]);
}

/// A right click the page did not hear opens nothing: on something of the app's own that lies
/// over the page, it is that thing's, as a left click is. WebKit gives the page a right click
/// where the page is in front, as it gives it a left click, and only then does the page ask.
#[gpui_kit::test]
fn a_right_click_the_page_never_heard_opens_nothing(cx: &mut TestAppContext) {
    let scene = scene(cx, false);
    scene.right_click(cx, point(px(140.), px(40.)));
    assert_eq!(scene.items(cx), None, "over what lies over the page");
    scene.right_click(cx, point(px(300.), px(200.)));
    assert_eq!(scene.items(cx), None, "the page has not asked");
}

#[gpui_kit::test]
fn a_click_elsewhere_closes_the_menu_and_asks_nothing(cx: &mut TestAppContext) {
    let scene = scene(cx, false);
    scene.page_asks(cx, point(px(100.), px(150.)));
    assert!(scene.items(cx).is_some());
    scene.click(cx, point(px(20.), px(380.)));
    assert_eq!(scene.items(cx), None);
    assert!(scene.asked.borrow().is_empty());
}

#[gpui_kit::test]
fn inspect_element_is_there_only_where_it_is_given(cx: &mut TestAppContext) {
    let plain = scene(cx, false);
    plain.page_asks(cx, point(px(100.), px(150.)));
    let short = plain.items(cx).map(|menu| menu.size.height);
    let inspecting = scene(cx, true);
    inspecting.page_asks(cx, point(px(100.), px(150.)));
    let Some(menu) = inspecting.items(cx) else {
        panic!("no menu opened");
    };
    assert!(Some(menu.size.height) > short, "a third item");
    inspecting.click(cx, point(menu.origin.x + px(24.), menu.bottom() - px(18.)));
    assert_eq!(*inspecting.asked.borrow(), [Asked::Inspect]);
}
