//! The app's pages as a test sets them: [`FakePages`] draws a box for each page it is asked
//! for, records which pages each frame asked for and the listener given to each, and lets a
//! test speak as a page.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{
    div, App, Hsla, InteractiveElement as _, IntoElement as _, Styled as _, TestAppContext,
    TestSupportExt as _, Window,
};
use helmsmith_center_host::{PageNews, TabKind};
use helmsmith_desktop_app::app::pages::{CenterPages, CenterPagesGlobal, PageListener, PageView};

#[derive(Default)]
struct Kept {
    /// The pages asked for since the last [`FakePages::take_asked`], in order.
    asked: Vec<TabKind>,
    /// The listener of each page, the last one given.
    listeners: Vec<(TabKind, PageListener)>,
}

/// The app's pages, in a test. Cloned, it is the same pages.
#[derive(Clone, Default)]
pub struct FakePages(Rc<RefCell<Kept>>);

impl FakePages {
    /// New pages, set as the app's.
    pub fn installed(cx: &mut TestAppContext) -> Self {
        let pages = Self::default();
        let global = pages.clone();
        cx.update(|cx| cx.set_global(CenterPagesGlobal(Rc::new(global))));
        pages
    }

    /// The pages asked for since the last call, in order, each once.
    pub fn take_asked(&self) -> Vec<TabKind> {
        let asked = std::mem::take(&mut self.0.borrow_mut().asked);
        let mut once: Vec<TabKind> = Vec::new();
        for kind in asked {
            if !once.contains(&kind) {
                once.push(kind);
            }
        }
        once
    }

    /// Whether page `kind` has a listener.
    pub fn listened(&self, kind: &TabKind) -> bool {
        self.0.borrow().listeners.iter().any(|(of, _)| of == kind)
    }

    /// Page `kind` says `news`, as its host tells its listener; nothing without one.
    pub fn say(&self, kind: &TabKind, news: PageNews, cx: &mut App) {
        let listener = self
            .0
            .borrow()
            .listeners
            .iter()
            .rev()
            .find(|(of, _)| of == kind)
            .map(|(_, listener)| Rc::clone(listener));
        if let Some(listener) = listener {
            listener(news, cx);
        }
    }
}

/// The element id of the box drawn for page `kind`.
pub fn page_box(kind: &TabKind) -> String {
    match kind {
        TabKind::Feature { key, .. } => format!("page-{key}"),
        TabKind::Document { .. } => "page-document".to_owned(),
        TabKind::Chat { .. } => "page-chat".to_owned(),
    }
}

impl CenterPages for FakePages {
    fn page(&self, kind: &TabKind, _: Hsla, _: &mut Window, _: &mut App) -> PageView {
        self.0.borrow_mut().asked.push(kind.clone());
        PageView::Shown(
            div()
                .id(page_box(kind))
                .test_support()
                .size_full()
                .into_any_element(),
        )
    }

    fn listen(&self, kind: &TabKind, listener: PageListener) {
        let mut kept = self.0.borrow_mut();
        kept.listeners.retain(|(of, _)| of != kind);
        kept.listeners.push((kind.clone(), listener));
    }
}
