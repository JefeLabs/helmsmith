//! A page's right-click menu, drawn by the app: Copy and Select All, and Inspect Element where
//! it is given (a debug build). WebKit's own never opens ([`EDIT_SCRIPT`](crate::edit::EDIT_SCRIPT)
//! stops it). A page is a native view, which keeps the pointer from every element, so the menu
//! hears the right click as the window does, and opens where it was.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::base::POPUP_PRIORITY;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{
    anchored, canvas, deferred, div, px, App, Bounds, DismissEvent, Div, Entity, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Point, Styled as _, Subscription, TestSupportExt as _, Window,
};

use crate::edit::Edit;

/// The open menu, for tests.
pub const MENU_ID: &str = "page-menu";

/// A page's right-click menu. Kept with its page, and drawn around it each frame
/// ([`Self::around`]).
#[derive(Clone)]
pub struct PageMenu(Rc<Menu>);

struct Menu {
    /// Where the keyboard goes back to, and the page's own.
    page: FocusHandle,
    ask: Rc<dyn Fn(Edit)>,
    inspect: Option<Rc<dyn Fn()>>,
    shown: Cell<bool>,
    open: RefCell<Option<Open>>,
}

struct Open {
    at: Point<Pixels>,
    menu: Entity<PopupMenu>,
    _dismissed: Subscription,
}

impl PageMenu {
    /// The menu of the page whose keyboard is `page`. Its choices go to `ask`; Inspect
    /// Element is there when `inspect` is given.
    pub fn new(page: FocusHandle, ask: Rc<dyn Fn(Edit)>, inspect: Option<Rc<dyn Fn()>>) -> Self {
        Self(Rc::new(Menu {
            page,
            ask,
            inspect,
            shown: Cell::new(false),
            open: RefCell::new(None),
        }))
    }

    /// `element`, which holds the page, with the menu: it opens on a right click inside it.
    pub fn around(&self, element: Div) -> Div {
        let menu = self.clone();
        let listen = canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, (), window, _| {
                let menu = menu.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    let ours =
                        event.button == MouseButton::Right && bounds.contains(&event.position);
                    if phase.bubble() && ours {
                        cx.stop_propagation();
                        menu.open(event.position, window, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        element.relative().child(listen).children(self.layer())
    }

    /// The open menu, over everything.
    fn layer(&self) -> Option<impl IntoElement> {
        if !self.0.shown.get() {
            return None;
        }
        let open = self.0.open.borrow();
        let open = open.as_ref()?;
        let menu = div().id(MENU_ID).test_support().child(open.menu.clone());
        Some(
            deferred(
                anchored()
                    .position(open.at)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .with_priority(POPUP_PRIORITY),
        )
    }

    fn open(&self, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let (ask, inspect, page) = (
            self.0.ask.clone(),
            self.0.inspect.clone(),
            self.0.page.clone(),
        );
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let choice = |label: &'static str, edit: Edit| {
                let ask = ask.clone();
                PopupMenuItem::new(label).on_click(move |_, _, _| ask(edit))
            };
            let menu = menu
                .action_context(page)
                .item(choice("Copy", Edit::Copy))
                .item(choice("Select All", Edit::SelectAll));
            match inspect {
                Some(inspect) => menu
                    .separator()
                    .item(PopupMenuItem::new("Inspect Element").on_click(move |_, _, _| inspect())),
                None => menu,
            }
        });
        menu.focus_handle(cx).focus(window, cx);
        // Weak: the menu's own subscription must not keep the menu alive.
        let closed = Rc::downgrade(&self.0);
        let dismissed = window.subscribe(&menu, cx, move |_, _: &DismissEvent, window, _| {
            if let Some(closed) = closed.upgrade() {
                closed.shown.set(false);
                window.refresh();
            }
        });
        *self.0.open.borrow_mut() = Some(Open {
            at,
            menu,
            _dismissed: dismissed,
        });
        self.0.shown.set(true);
        window.refresh();
    }
}
