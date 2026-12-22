//! `WebHost`: a page per document tab, built in the window as its panel is first painted,
//! and placed, shown, hidden and given the keyboard by GPUI where the panel paints it. Several
//! may show at once (tab groups). A chat tab builds nothing: the chat is drawn natively.
//!
//! The web view's handlers run outside GPUI: each only sends what happened on a channel, and
//! one task takes it in order inside an update of the app, so none runs inside a borrow of
//! GPUI's. Logs hold tab numbers and kinds, never a path, a script or a page's address.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt as _;
use gpui_kit::{App, Hsla, Window};
use helmsmith_center_host::{
    navigation_allowed, CenterTabHost, ExternalUrl, HostError, PageActivated, PageBoot, PixelRect,
    TabEvent, TabId, TabKind, TabSpec,
};
use helmsmith_theme::state::ThemeState;
use raw_window_handle::HasWindowHandle;
use wry::{NewWindowResponse, PageLoadEvent, WebViewBuilderExtDarwin as _};

use crate::boot::boot_script;
use crate::bridge::PageMessage;
use crate::embed::{embed, page_builder, EmbeddedPage};
use crate::tabs::{Shown, TabPage, Tabs};

impl TabPage for EmbeddedPage {
    fn eval(&self, js: &str) {
        EmbeddedPage::eval(self, js);
    }

    fn reload(&self) {
        EmbeddedPage::reload(self);
    }
}

/// What a document tab's panel paints.
pub enum CenterContent {
    /// Its page: paint [`EmbeddedPage::element`], for this frame only.
    Page(Rc<EmbeddedPage>),
    /// A sentence in its place.
    Failed(&'static str),
}

/// What a page's handlers tell the host.
enum HostWork {
    Message(TabId, PageMessage),
    Loading(TabId),
    Crashed(TabId),
    OpenExternal(ExternalUrl),
}

struct Inner {
    tabs: Tabs<EmbeddedPage>,
    /// Whom to tell of a page that took the pointer or the keyboard.
    activated: Option<Activated>,
    web_root: Arc<Path>,
    /// The color behind a page until it paints: the center's.
    background: Cell<Hsla>,
}

/// The center's document tabs, each a page. Cloned, it is the same host.
#[derive(Clone)]
pub struct WebHost {
    inner: Rc<RefCell<Inner>>,
    work: UnboundedSender<HostWork>,
}

impl WebHost {
    /// A host whose pages are the built pages in `web_root`. Its work runs in `cx` for as long
    /// as the host does.
    pub fn new(web_root: PathBuf, cx: &mut App) -> Self {
        let inner = Rc::new(RefCell::new(Inner {
            tabs: Tabs::new(cfg!(debug_assertions)),
            activated: None,
            web_root: Arc::from(web_root),
            background: Cell::new(gpui_kit::transparent_black()),
        }));
        let (work, mut done) = unbounded();
        // Weak: a host dropped ends the task.
        let weak = Rc::downgrade(&inner);
        cx.spawn(async move |cx| {
            while let Some(work) = done.next().await {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                cx.update(|cx| take(&inner, work, cx));
            }
        })
        .detach();
        Self { inner, work }
    }

    /// The color behind each page until it paints, and wherever it has not caught up with
    /// its panel: the center's, as the theme makes it.
    pub fn set_background(&self, color: Hsla) {
        self.inner.borrow().background.set(color);
    }

    /// Builds the tabs opened since the last call (building needs the window), then answers
    /// what the tab of `kind` shows; `None` when it is no tab of this host's.
    pub fn page(&self, kind: &TabKind, window: &mut Window, cx: &mut App) -> Option<CenterContent> {
        let (pending, web_root, background) = {
            let mut inner = self.inner.borrow_mut();
            (
                inner.tabs.take_pending(),
                Arc::clone(&inner.web_root),
                inner.background.get(),
            )
        };
        for (spec, boot) in pending {
            let built = build(&spec, &boot, &web_root, background, &self.work, window, cx);
            let mut inner = self.inner.borrow_mut();
            match built {
                Ok(page) => inner.tabs.insert(spec.id, spec.kind, Rc::new(page)),
                Err(e) => {
                    tracing::warn!(
                        tab = spec.id.0,
                        kind = spec.kind.name(),
                        "a page could not be built: {e}"
                    );
                    inner.tabs.not_built(spec.id, spec.kind);
                }
            }
        }
        let shown = self.inner.borrow().tabs.shown(kind)?;
        Some(match shown {
            Shown::Page(page) => CenterContent::Page(page),
            Shown::Failed(text) => CenterContent::Failed(text),
        })
    }
}

/// Applies `work` to the tabs; redraws the windows when what a tab shows changed.
fn take(inner: &Rc<RefCell<Inner>>, work: HostWork, cx: &mut App) {
    let (redraw, activated) = {
        let mut inner = inner.borrow_mut();
        let activated = match work {
            // Told once the tabs are let go of: the one told may read them.
            HostWork::Message(id, PageMessage::Activated) => told(&inner, id),
            HostWork::Message(id, PageMessage::Ready) => {
                inner.tabs.ready(id);
                None
            }
            HostWork::Loading(id) => {
                inner.tabs.page_loading(id);
                None
            }
            HostWork::Crashed(id) => {
                tracing::warn!(tab = id.0, "a page's web content process ended");
                inner.tabs.crashed(id);
                None
            }
            HostWork::OpenExternal(url) => {
                cx.open_url(url.as_str());
                None
            }
        };
        (inner.tabs.take_redraw(), activated)
    };
    if let Some((activated, id)) = activated {
        tracing::debug!(tab = id.0, "the web engine tells of a page's activation");
        activated(id);
    }
    if redraw {
        cx.refresh_windows();
    }
}

/// Who is told that a page was activated.
type Activated = Rc<dyn Fn(TabId)>;

/// Whom to tell that tab `id`'s page was activated, if anyone.
fn told(inner: &Inner, id: TabId) -> Option<(Activated, TabId)> {
    let activated = inner.activated.clone();
    if activated.is_none() {
        tracing::debug!(tab = id.0, "no one is told of a page's activation");
    }
    activated.map(|activated| (activated, id))
}

/// `spec`'s page, built in `window`: given its boot, kept on its own address, opening no
/// window, and telling the host what happens to it.
fn build(
    spec: &TabSpec,
    boot: &PageBoot,
    web_root: &Arc<Path>,
    background: Hsla,
    work: &UnboundedSender<HostWork>,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Result<EmbeddedPage> {
    let id = spec.id;
    let page_url = boot.page_url().to_owned();
    let (loading, ended, said) = (work.clone(), work.clone(), work.clone());
    // Nothing receives a send once the host has gone.
    let builder = page_builder(Arc::clone(web_root))
        .with_initialization_script_for_main_only(boot_script(boot), true)
        .with_url(boot.page_url())
        .with_navigation_handler(move |target| navigation_allowed(&page_url, &target))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_on_page_load_handler(move |event, _| {
            if matches!(event, PageLoadEvent::Started) {
                let _ = loading.unbounded_send(HostWork::Loading(id));
            }
        })
        .with_on_web_content_process_terminate_handler(move || {
            let _ = ended.unbounded_send(HostWork::Crashed(id));
        });
    let on_message = move |message: String| match PageMessage::parse(&message) {
        Some(message) => {
            tracing::debug!(tab = id.0, ?message, "a page's message was read");
            let _ = said.unbounded_send(HostWork::Message(id, message));
        }
        None => tracing::debug!(tab = id.0, "a page's message was dropped unread"),
    };
    embed(builder, background, on_message, window, cx)
}

impl CenterTabHost for WebHost {
    fn attach(&mut self, _: &dyn HasWindowHandle) -> Result<(), HostError> {
        Ok(())
    }

    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        let (id, kind) = (spec.id.0, spec.kind.name());
        self.inner.borrow_mut().tabs.queue(spec, boot)?;
        tracing::debug!(tab = id, kind, "a tab will be built at its first paint");
        Ok(())
    }

    fn close(&mut self, id: TabId) {
        self.inner.borrow_mut().tabs.close(id);
    }

    /// GPUI shows a page where its panel paints it.
    fn show(&mut self, _: TabId) {}

    fn set_hidden(&mut self, _: bool) {}

    fn supports_native_hide(&self) -> bool {
        true
    }

    /// GPUI places a page where its panel paints it.
    fn set_bounds(&mut self, _: PixelRect) {}

    fn push_theme(&mut self, state: &ThemeState) {
        self.inner.borrow_mut().tabs.push_theme(state);
    }

    fn push_event(&mut self, id: TabId, event: &TabEvent) {
        self.inner.borrow_mut().tabs.push_event(id, event);
    }

    fn open_external(&mut self, url: &ExternalUrl) {
        let _ = self
            .work
            .unbounded_send(HostWork::OpenExternal(url.clone()));
    }

    fn shutdown(&mut self) {
        self.inner.borrow_mut().tabs.clear();
    }

    fn on_page_activated(&mut self, activated: PageActivated) {
        self.inner.borrow_mut().activated = Some(Rc::from(activated));
    }
}
