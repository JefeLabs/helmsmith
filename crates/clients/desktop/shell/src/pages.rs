//! The seam between the shell and the app's web pages: a document tab's panel, or a feature's
//! view holding a page of its own, asks [`center_page`] for what to paint, and gives
//! [`listen_to_page`] who is told what its page says. The app, which holds the web engine,
//! answers through the [`CenterPages`] it sets as a GPUI global. With none set (a test, or a
//! build with no web pages) a document says so in a sentence, and no one is told anything.

use std::rc::Rc;

use gpui_kit::{AnyElement, App, Global, Hsla, SharedString, Window};
use helmsmith_center_host::{PageNews, TabKind as HostTabKind};

/// What a document tab's panel paints.
pub enum PageView {
    /// The page, for this frame.
    Shown(AnyElement),
    /// A sentence in its place.
    Unavailable(SharedString),
}

/// Who is told what a page says and when its process ends: the same type as the web host's,
/// which the shell does not depend on.
pub type PageListener = Rc<dyn Fn(PageNews, &mut App)>;

/// The app's pages, by the kind of tab they are for.
pub trait CenterPages {
    /// The page of the tab of `kind`, `background` behind it wherever it has not painted.
    fn page(
        &self,
        kind: &HostTabKind,
        background: Hsla,
        window: &mut Window,
        cx: &mut App,
    ) -> PageView;

    /// `listener` is told what the page of `kind` says, and when its process ends: the last
    /// one given. Given before the page is first drawn, it is kept for it.
    fn listen(&self, kind: &HostTabKind, listener: PageListener);
}

/// What a document says when the app has no pages.
pub const PAGES_UNAVAILABLE: &str = "Documents cannot be shown: this build has no web pages.";

/// The app's pages, set once as a GPUI global by the app's `tab_host` closure.
pub struct CenterPagesGlobal(pub Rc<dyn CenterPages>);

impl Global for CenterPagesGlobal {}

/// The page for a tab of `kind`, `background` (the center's colour) behind it, or
/// [`PAGES_UNAVAILABLE`] when the app set no pages.
pub fn center_page(
    kind: &HostTabKind,
    background: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> PageView {
    match cx.try_global::<CenterPagesGlobal>() {
        Some(pages) => {
            let pages = Rc::clone(&pages.0);
            pages.page(kind, background, window, cx)
        }
        None => PageView::Unavailable(PAGES_UNAVAILABLE.into()),
    }
}

/// Gives `listener` to the page of `kind` ([`CenterPages::listen`]); nothing when the app set
/// no pages.
pub fn listen_to_page(kind: &HostTabKind, listener: PageListener, cx: &App) {
    if let Some(pages) = cx.try_global::<CenterPagesGlobal>() {
        pages.0.listen(kind, listener);
    }
}
