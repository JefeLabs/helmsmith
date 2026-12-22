//! A page's right-click menu, drawn by the app: Copy and Select All, and Inspect Element where
//! it is given (a debug build). It opens on the page's own word. WebKit hands a page a right
//! click only where the page is in front, as it hands it a left click, so a right click on
//! something of the app's own that lies over the page is that thing's. The page then never
//! opens WebKit's own menu, and asks for this one where the click was
//! ([`EDIT_SCRIPT`](crate::edit::EDIT_SCRIPT) does both).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::base::POPUP_PRIORITY;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{
    anchored, canvas, deferred, div, point, px, App, Bounds, DismissEvent, Div, Entity,
    FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Point, Styled as _, Subscription, TestSupportExt as _, Window,
};
use serde::Deserialize;

use crate::edit::Edit;

/// The open menu, for tests.
pub const MENU_ID: &str = "page-menu";

/// The longest message a page may send; a longer one is dropped unread.
pub const MESSAGE_MOST: usize = 4096;

/// The page's request for its menu, as `edit.js` posts it.
#[derive(Deserialize)]
#[serde(tag = "kind", rename = "menu")]
struct Asked {
    x: f32,
    y: f32,
}

/// Where, in the page, a page's message asks for its menu: `{"kind":"menu","x":…,"y":…}`, in
/// CSS pixels from the page's top left corner. Any other message, or one too long or with an
/// odd place, is `None`.
pub fn menu_asked(message: &str) -> Option<Point<Pixels>> {
    if message.len() > MESSAGE_MOST {
        return None;
    }
    let asked: Asked = serde_json::from_str(message).ok()?;
    let fair = |at: f32| at.is_finite() && (0.0..=100_000.0).contains(&at);
    (fair(asked.x) && fair(asked.y)).then(|| point(px(asked.x), px(asked.y)))
}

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
    /// Where the page was last painted.
    bounds: Cell<Bounds<Pixels>>,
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
            bounds: Cell::new(Bounds::default()),
        }))
    }

    /// `element`, which holds the page, with the menu when it is open.
    pub fn around(&self, element: Div) -> Div {
        let menu = self.0.clone();
        let place = canvas(
            move |bounds: Bounds<Pixels>, _, _| menu.bounds.set(bounds),
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0();
        element.relative().child(place).children(self.layer())
    }

    /// Opens the menu at `at`, a place in the page, as the page asked.
    pub fn open_at(&self, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let bounds = self.0.bounds.get();
        let at = point(
            at.x.min(bounds.size.width).max(px(0.)),
            at.y.min(bounds.size.height).max(px(0.)),
        );
        self.open(bounds.origin + at, window, cx);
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
