//! The system's web view in GPUI's native view: built by wry, then handed to
//! GPUI, which from then on decides its frame, whether it shows and when it
//! has the keyboard, and draws its own content above it.

use std::borrow::Cow;

use futures::channel::mpsc::unbounded;
use futures::StreamExt as _;
use std::path::Path;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{
    div, AnyElement, App, Focusable as _, Hsla, IntoElement, NativeView, ParentElement as _, Rgba,
    Styled as _, Task, Window,
};
use wry::http::Response;
use wry::{WebView, WebViewBuilder, WebViewExtMacOS as _, RGBA};

use crate::edit::{edit_script, take_edits, Edit, EDIT_SCRIPT};
use crate::menu::{menu_asked, PageMenu};
use crate::scheme::{serve, Served, SCHEME};

/// A builder for a page of `web_root`, loaded from `helmsmith://app`. Web
/// Inspector is there in a debug build only. The page is given
/// [`EDIT_SCRIPT`], so the Edit menu's Undo and Redo reach it.
///
/// The caller adds the page's address and its handlers.
pub fn page_builder(web_root: Arc<Path>) -> WebViewBuilder<'static> {
    WebViewBuilder::new()
        .with_custom_protocol(SCHEME.to_owned(), move |_, request| {
            answer(serve(&web_root, &request.uri().to_string()))
        })
        .with_devtools(cfg!(debug_assertions))
        .with_initialization_script_for_main_only(EDIT_SCRIPT, true)
        // Or wry would bring the app to the front as it builds the page,
        // which may be while GPUI draws. GPUI gives a page the keyboard.
        .with_focused(false)
}

/// `served` as the web view takes it, with every one of its headers.
fn answer(served: Served) -> Response<Cow<'static, [u8]>> {
    let mut response = Response::builder().status(served.status);
    for (name, value) in served.headers {
        response = response.header(name, value);
    }
    response.body(Cow::Owned(served.body)).unwrap_or_else(|_| {
        // The headers are constants, so this cannot happen; an answer
        // without the policy is never given in its place.
        tracing::warn!("an answer to a page could not be made");
        let mut refused = Response::new(Cow::Borrowed(&b""[..]));
        *refused.status_mut() = wry::http::StatusCode::INTERNAL_SERVER_ERROR;
        refused
    })
}

/// One page, shown where its [`view`](Self::view) is painted.
pub struct EmbeddedPage {
    // Dropped first, in this order: GPUI lets go of the view, then wry ends
    // the page.
    view: NativeView,
    // Shared only with what asks the page, which holds a weak handle: the
    // page still ends with this value.
    webview: Rc<WebView>,
    /// Asks the page for an edit.
    ask: Rc<dyn Fn(Edit)>,
    menu: PageMenu,
    /// Opens the menu when the page asks.
    _menu_asked: Task<()>,
}

/// Builds `builder`'s page in `window`, as a native view of it. `background`
/// is the page's own: it shows until the page first paints, and wherever the
/// page has not caught up with its place, instead of the system's white.
///
/// The page's messages go to `on_message`, but for its asking for its
/// right-click menu, which is the engine's own. The builder's own message
/// handler is replaced: give it here.
///
/// # Errors
///
/// If the web view cannot be built, or the platform shows no native view.
#[allow(unsafe_code)]
pub fn embed(
    builder: WebViewBuilder<'_>,
    background: Hsla,
    on_message: impl Fn(String) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Result<EmbeddedPage> {
    let (menus, mut asked) = unbounded();
    let webview = builder
        .with_background_color(bytes(background))
        .with_ipc_handler(move |message| {
            let message = message.into_body();
            // Its size alone: what a page says may hold its text.
            tracing::debug!(bytes = message.len(), "a page's message reached the host");
            match menu_asked(&message) {
                // Nothing receives it once the page has gone.
                Some(at) => drop(menus.unbounded_send(at)),
                None => on_message(message),
            }
        })
        .build_as_child(&*window)?;
    let page = webview.webview();
    page.removeFromSuperview();
    // SAFETY: the pointer is a live `WryWebView`, which is an `NSView`, and
    // the line above took it out of the only view it was in. GPUI retains
    // it, so it lives as long as any `NativeView` of it does: that retain is
    // what this rests on, not the order in which the fields drop. From here
    // on nothing calls wry's functions that move, hide, focus or reparent
    // the view; wry's own drop takes it out of its superview once more,
    // which is harmless.
    let view = unsafe { NativeView::new(NonNull::from(&*page).cast(), window, cx) }?;
    view.set_background(background, cx);
    let webview = Rc::new(webview);
    let page = Rc::downgrade(&webview);
    let ask: Rc<dyn Fn(Edit)> = Rc::new(move |edit| {
        if let Some(page) = page.upgrade() {
            if page.evaluate_script(&edit_script(edit)).is_err() {
                tracing::warn!("a page did not take an edit");
            }
        }
    });
    let menu = PageMenu::new(view.focus_handle(cx), ask.clone(), inspector(&webview));
    let opens = menu.clone();
    let menu_asked = window.spawn(cx, async move |cx| {
        while let Some(at) = asked.next().await {
            if cx
                .update(|window, cx| opens.open_at(at, window, cx))
                .is_err()
            {
                break;
            }
        }
    });
    Ok(EmbeddedPage {
        view,
        webview,
        ask,
        menu,
        _menu_asked: menu_asked,
    })
}

/// Opens Web Inspector on the page: in a debug build only.
fn inspector(webview: &Rc<WebView>) -> Option<Rc<dyn Fn()>> {
    #[cfg(debug_assertions)]
    {
        let page = Rc::downgrade(webview);
        Some(Rc::new(move || {
            if let Some(page) = page.upgrade() {
                page.open_devtools();
            }
        }))
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = webview;
        None
    }
}

/// A color as wry takes it.
fn bytes(color: Hsla) -> RGBA {
    let color = Rgba::from(color);
    let byte = |part: f32| (part * 255.0).round() as u8;
    (byte(color.r), byte(color.g), byte(color.b), byte(color.a))
}

impl EmbeddedPage {
    /// The page's native view, for one frame. It is made again for each
    /// frame and never stored: one that outlived this value would show
    /// nothing, since wry takes the page out of it as this value drops.
    pub fn view(&self) -> NativeView {
        self.view.clone()
    }

    /// The page as an element, for one frame, as [`Self::view`] is: its view,
    /// in an element that gives the page the Edit menu's Undo and Redo while
    /// the page has the keyboard, and that opens the app's menu on a right
    /// click in it.
    pub fn element(&self) -> AnyElement {
        let page = take_edits(div().size_full(), self.ask.clone()).child(self.view());
        self.menu
            .around(div().size_full().child(page))
            .into_any_element()
    }

    /// Changes the color behind the page, as its theme changes.
    pub fn set_background(&self, background: Hsla, cx: &mut App) {
        self.view.set_background(background, cx);
        if self
            .webview
            .set_background_color(bytes(background))
            .is_err()
        {
            tracing::warn!("a page did not take a background");
        }
    }

    /// Runs `js` in the page. A failure is logged, without the script.
    pub fn eval(&self, js: &str) {
        if self.webview.evaluate_script(js).is_err() {
            tracing::warn!("a page did not take a script");
        }
    }

    /// Zooms the whole page by `scale`.
    pub fn zoom(&self, scale: f64) {
        if self.webview.zoom(scale).is_err() {
            tracing::warn!("a page did not take a zoom");
        }
    }

    /// Loads the page again.
    pub fn reload(&self) {
        if self.webview.reload().is_err() {
            tracing::warn!("a page could not be loaded again");
        }
    }
}
