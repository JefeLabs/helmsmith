//! `WebHost`: a page per document or feature tab, built in the window as its panel is first painted,
//! and placed, shown, hidden and given the keyboard by GPUI where the panel paints it. Several
//! may show at once (tab groups). A chat tab builds nothing: the chat is drawn natively.
//!
//! The web view's handlers run outside GPUI: each only sends what happened on a channel, and
//! one task takes it in order inside an update of the app, so none runs inside a borrow of
//! GPUI's. A tab's listener is called once the host's own state is let go of, so what it does
//! (open the flow again, close its tab) may reach the host. Logs hold tab numbers and kinds,
//! never a path, a script, a page's address or what a page said.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt as _;
use gpui_kit::{AnyElement, App, Hsla, NativeView, Window};
use helmsmith_center_host::{
    navigation_allowed, CenterTabHost, ExternalUrl, HostError, PageActivated, PageBoot,
    PageMessage, PixelRect, TabEvent, TabId, TabKind, TabSpec,
};
use helmsmith_theme::state::ThemeState;
use raw_window_handle::HasWindowHandle;
use wry::{NewWindowResponse, PageLoadEvent, WebViewBuilderExtDarwin as _};

use crate::boot::boot_script;
use crate::embed::{embed, page_builder, EmbeddedPage};
use crate::tabs::{PageListener, Shown, TabPage, Tabs};

/// A tab's page as the host paints and drives it: the web view's, or a test's.
pub trait HostPage: TabPage {
    /// The page as an element, for one frame: the element that hands it the Edit menu's Undo
    /// and Redo.
    fn element(&self) -> AnyElement;
    /// Changes the color behind the page, as its theme changes.
    fn set_background(&self, background: Hsla, cx: &mut App);
    /// The page's native view, for one frame, when it has one: where the app reserves its own
    /// keys.
    fn native_view(&self) -> Option<NativeView> {
        None
    }
}

impl TabPage for EmbeddedPage {
    fn eval(&self, js: &str) {
        EmbeddedPage::eval(self, js);
    }

    fn reload(&self) {
        EmbeddedPage::reload(self);
    }

    fn zoom(&self, scale: f64) {
        EmbeddedPage::zoom(self, scale);
    }
}

impl HostPage for EmbeddedPage {
    fn element(&self) -> AnyElement {
        EmbeddedPage::element(self)
    }

    fn set_background(&self, background: Hsla, cx: &mut App) {
        EmbeddedPage::set_background(self, background, cx);
    }

    fn native_view(&self) -> Option<NativeView> {
        Some(self.view())
    }
}

/// What a document or feature tab's panel paints.
pub enum CenterContent {
    /// Its page: paint [`HostPage::element`], for this frame only.
    Page(Rc<dyn HostPage>),
    /// A sentence in its place.
    Failed(&'static str),
}

/// How the host builds a tab's page: the app gives wry's, a test its own.
pub type BuildPage =
    Rc<dyn Fn(&TabSpec, &PageBoot, &mut Window, &mut App) -> gpui_kit::Result<Rc<dyn HostPage>>>;

/// What a page's handlers tell the host.
enum HostWork {
    Message(TabId, PageMessage),
    Loading(TabId),
    Crashed(TabId),
    OpenExternal(ExternalUrl),
}

struct Inner {
    tabs: Tabs<dyn HostPage>,
    /// Whom to tell of a page that took the pointer or the keyboard.
    activated: Option<Activated>,
}

/// The center's document and feature tabs, each a page. Cloned, it is the same host.
#[derive(Clone)]
pub struct WebHost {
    inner: Rc<RefCell<Inner>>,
    work: UnboundedSender<HostWork>,
    build: BuildPage,
    /// The color behind a page until it paints: the center's.
    background: Rc<Cell<Hsla>>,
}

impl WebHost {
    /// A host whose pages are the built pages in `web_root`, in the system's web view. Its work
    /// runs in `cx` for as long as the host does.
    pub fn new(web_root: PathBuf, cx: &mut App) -> Self {
        let web_root: Arc<Path> = Arc::from(web_root);
        Self::made(cx, move |work, background| {
            Rc::new(move |spec, boot, window, cx| {
                let page = build(spec, boot, &web_root, background.get(), &work, window, cx)?;
                Ok(Rc::new(page) as Rc<dyn HostPage>)
            })
        })
    }

    /// A host whose pages `build` makes: a test's, with no web view. What such a page says
    /// comes through [`Self::page_posted`].
    pub fn with_builder(_web_root: PathBuf, build: BuildPage, cx: &mut App) -> Self {
        Self::made(cx, move |_, _| build)
    }

    /// The host, its work running in `cx`, its pages built by what `builder` makes of the
    /// work's channel and the background.
    fn made(
        cx: &mut App,
        builder: impl FnOnce(UnboundedSender<HostWork>, Rc<Cell<Hsla>>) -> BuildPage,
    ) -> Self {
        let inner = Rc::new(RefCell::new(Inner {
            tabs: Tabs::new(cfg!(debug_assertions)),
            activated: None,
        }));
        let background = Rc::new(Cell::new(gpui_kit::transparent_black()));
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
        let build = builder(work.clone(), Rc::clone(&background));
        Self {
            inner,
            work,
            build,
            background,
        }
    }

    /// The color behind each page until it paints, and wherever it has not caught up with
    /// its panel: the center's, as the theme makes it.
    pub fn set_background(&self, color: Hsla) {
        self.background.set(color);
    }

    /// `listener` is told what the page of the tab of `kind` says, and when its process ends:
    /// the last one given. Given before the tab is opened, it is kept for it; it is dropped
    /// when that tab closes, or the host shuts down.
    pub fn listen(&self, kind: &TabKind, listener: PageListener) {
        self.inner.borrow_mut().tabs.listen(kind, listener);
    }

    /// What tab `id`'s page posted, `json`, read by its kind's allowlist and taken in, as
    /// wry's message handler hands it over. For tests and the host alike.
    pub fn page_posted(&self, id: TabId, json: &str, cx: &mut App) {
        let kind = self.inner.borrow().tabs.kind_of(id).cloned();
        let Some(message) = kind.and_then(|kind| PageMessage::parse(&kind, json)) else {
            tracing::debug!(tab = id.0, "a page's message was dropped unread");
            return;
        };
        take(&self.inner, HostWork::Message(id, message), cx);
    }

    /// Tab `id`'s page's process ended, as wry tells it. For tests and the host alike.
    pub fn page_ended(&self, id: TabId, cx: &mut App) {
        take(&self.inner, HostWork::Crashed(id), cx);
    }

    /// Builds the tabs opened since the last call (building needs the window), then answers
    /// what the tab of `kind` shows; `None` when it is no tab of this host's.
    pub fn page(&self, kind: &TabKind, window: &mut Window, cx: &mut App) -> Option<CenterContent> {
        let pending = self.inner.borrow_mut().tabs.take_pending();
        for (spec, boot) in pending {
            let built = (self.build)(&spec, &boot, window, cx);
            let mut inner = self.inner.borrow_mut();
            match built {
                Ok(page) => inner.tabs.insert(spec.id, spec.kind, page),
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

/// Applies `work` to the tabs, then tells whoever is to be told, once the tabs are let go of:
/// the one told may read them, or reach the host. Redraws the windows when what a tab shows
/// changed.
fn take(inner: &Rc<RefCell<Inner>>, work: HostWork, cx: &mut App) {
    let (redraw, activated, news) = {
        let mut inner = inner.borrow_mut();
        let (mut activated, mut news) = (None, None);
        match work {
            HostWork::Message(id, PageMessage::Activated) => activated = told(&inner, id),
            HostWork::Message(id, message) => news = inner.tabs.said(id, message),
            HostWork::Loading(id) => inner.tabs.page_loading(id),
            HostWork::Crashed(id) => {
                tracing::warn!(tab = id.0, "a page's web content process ended");
                news = inner.tabs.ended(id);
            }
            HostWork::OpenExternal(url) => cx.open_url(url.as_str()),
        }
        (inner.tabs.take_redraw(), activated, news)
    };
    if let Some((activated, id)) = activated {
        tracing::debug!(tab = id.0, "the web engine tells of a page's activation");
        activated(id);
    }
    if let Some((listener, news)) = news {
        listener(news, cx);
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
    let kind = spec.kind.clone();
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
    let on_message = move |message: String| match PageMessage::parse(&kind, &message) {
        Some(message) => {
            // Its variant and numbers only: `PageMessage`'s `Debug` prints no flow.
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
