//! A page's right-click menu: the app's own, with Copy and Select All, and Inspect Element in a
//! debug build. WebKit's own, with its ways to send the selection out of the app, never opens.

use std::cell::RefCell;
use std::fs;
use std::process::Command;
use std::rc::Rc;

use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    div, point, px, size, AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Point, Render, Styled as _, TestAppContext,
    Window, WindowBounds, WindowOptions,
};
use helmsmith_test_support::node::node_program;
use helmsmith_web_host::edit::{Edit, EDIT_SCRIPT};
use helmsmith_web_host::menu::{PageMenu, MENU_ID};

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
        self.menu.around(div().size_full().child(page))
    }
}

struct Scene {
    window: gpui_kit::WindowHandle<gpui_kit::base::Root>,
    asked: Rc<RefCell<Vec<Asked>>>,
}

fn scene(cx: &mut TestAppContext, inspect: bool) -> Scene {
    cx.update(gpui_kit::init);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let (edits, inspected) = (asked.clone(), asked.clone());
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
                let inspect = inspect.then(|| {
                    Rc::new(move || inspected.borrow_mut().push(Asked::Inspect)) as Rc<dyn Fn()>
                });
                Place {
                    menu: PageMenu::new(
                        page.clone(),
                        Rc::new(move |edit| edits.borrow_mut().push(Asked::Edit(edit))),
                        inspect,
                    ),
                    page,
                }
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
    Scene { window, asked }
}

impl Scene {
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
fn a_right_click_on_a_page_opens_the_app_s_menu_where_it_was(cx: &mut TestAppContext) {
    let scene = scene(cx, false);
    assert_eq!(scene.items(cx), None);
    scene.right_click(cx, point(px(200.), px(150.)));
    let Some(menu) = scene.items(cx) else {
        panic!("no menu opened");
    };
    assert_eq!(menu.origin, point(px(200.), px(150.)));
    // Copy, then Select All.
    scene.click(cx, item(menu, 0.));
    assert_eq!(*scene.asked.borrow(), [Asked::Edit(Edit::Copy)]);
    assert_eq!(scene.items(cx), None, "a choice closes the menu");
    scene.right_click(cx, point(px(100.), px(100.)));
    let Some(menu) = scene.items(cx) else {
        panic!("no menu opened");
    };
    scene.click(cx, item(menu, 1.));
    assert_eq!(
        *scene.asked.borrow(),
        [Asked::Edit(Edit::Copy), Asked::Edit(Edit::SelectAll)]
    );
}

#[gpui_kit::test]
fn a_click_elsewhere_closes_the_menu_and_asks_nothing(cx: &mut TestAppContext) {
    let scene = scene(cx, false);
    scene.right_click(cx, point(px(200.), px(150.)));
    assert!(scene.items(cx).is_some());
    scene.click(cx, point(px(20.), px(380.)));
    assert_eq!(scene.items(cx), None);
    assert!(scene.asked.borrow().is_empty());
}

#[gpui_kit::test]
fn inspect_element_is_there_only_where_it_is_given(cx: &mut TestAppContext) {
    let plain = scene(cx, false);
    plain.right_click(cx, point(px(200.), px(150.)));
    let short = plain.items(cx).map(|menu| menu.size.height);
    let inspecting = scene(cx, true);
    inspecting.right_click(cx, point(px(200.), px(150.)));
    let Some(menu) = inspecting.items(cx) else {
        panic!("no menu opened");
    };
    assert!(Some(menu.size.height) > short, "a third item");
    inspecting.click(cx, point(menu.origin.x + px(24.), menu.bottom() - px(18.)));
    assert_eq!(*inspecting.asked.borrow(), [Asked::Inspect]);
}

#[test]
fn a_page_never_opens_webkit_s_own_menu() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("edit.js");
    fs::write(&script, EDIT_SCRIPT).unwrap();
    let page = r#"
const fs = require("fs");
globalThis.window = new EventTarget();
globalThis.document = { execCommand: () => true };
new Function(fs.readFileSync(process.argv[1], "utf8"))();
const opened = new Event("contextmenu", { cancelable: true });
window.dispatchEvent(opened);
process.stdout.write(String(opened.defaultPrevented));
"#;
    let out = Command::new(node_program())
        .arg("-e")
        .arg(page)
        .arg(&script)
        .output()
        .unwrap_or_else(|e| panic!("node could not be run: {e}"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "true");
}
