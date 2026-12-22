//! The seam between the shell and the app's web pages: a document tab's panel asks
//! [`center_page`] for what to paint, and the app, which holds the web engine, answers through
//! the [`CenterPages`] it sets as a GPUI global. With none set (a test, or a build with no web
//! pages) a document says so in a sentence.

use std::rc::Rc;

use gpui_kit::{AnyElement, App, Global, Hsla, SharedString, Window};
use helmsmith_center_host::TabKind as HostTabKind;

/// What a document tab's panel paints.
pub enum PageView {
    /// The page, for this frame.
    Shown(AnyElement),
    /// A sentence in its place.
    Unavailable(SharedString),
}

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
