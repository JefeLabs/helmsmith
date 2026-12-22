//! A page per document or feature tab, as plain state: which tabs wait to be built, which are
//! built and ready, what each was last given, and who listens to each kind of tab, so a page
//! that loads again, or is built later, gets its theme and its document then. A chat tab builds
//! no page: the chat is drawn natively. Nothing here holds a web view; [`TabPage`] is all it
//! asks of one, and nothing here calls a listener: it answers who to tell.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::App;
use helmsmith_center_host::{
    event_push_script, theme_update_script, FeaturePage, HostError, PageBoot, PageMessage,
    PageNews, TabEvent, TabId, TabKind, TabSpec,
};
use helmsmith_theme::state::ThemeState;
use url::Url;

/// What a tab asks of its page.
pub trait TabPage {
    /// Runs `js` in the page.
    fn eval(&self, js: &str);
    /// Loads the page again.
    fn reload(&self);
    /// Zooms the whole page by `scale`: a feature page follows Larger Text so. The default
    /// does nothing.
    fn zoom(&self, _scale: f64) {}
}

/// Who is told what a tab's page says and when its process ends. The shell names the same
/// type: neither crate depends on the other.
pub type PageListener = Rc<dyn Fn(PageNews, &mut App)>;

/// What a document tab says once its page has stopped twice, or could not be built.
pub const FAILED_TEXT: &str = "This document stopped working. Close the tab and open it again.";

/// What a flow's tab says once its page has stopped twice, or could not be built: every edit is
/// in the app already.
pub const FLOW_FAILED_TEXT: &str =
    "The editor stopped working. Your edits are kept: close the tab and open the flow again.";

/// What a tab of `kind` says in place of its page.
pub fn failed_text(kind: &TabKind) -> &'static str {
    match kind {
        TabKind::Feature {
            page: FeaturePage::Flow,
            ..
        } => FLOW_FAILED_TEXT,
        TabKind::Chat { .. } | TabKind::Document { .. } => FAILED_TEXT,
    }
}

/// Whether a page may be loaded from `url`: `helmsmith://app` only, and in a debug build also
/// Vite's server on this computer (`http://localhost:<port>` or `http://127.0.0.1:<port>`).
pub fn page_url_allowed(url: &str, debug: bool) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let ours = url.scheme() == crate::scheme::SCHEME
        && url.host_str() == Some(crate::scheme::HOST)
        && url.port().is_none();
    let dev = debug
        && url.scheme() == "http"
        && matches!(url.host_str(), Some("localhost" | "127.0.0.1"))
        && url.port().is_some();
    ours || dev
}

/// What a tab's panel shows.
pub enum Shown<P: ?Sized> {
    Page(Rc<P>),
    Failed(&'static str),
}

/// A tab whose page was built, or could not be.
struct Open<P: ?Sized> {
    kind: TabKind,
    /// `None` when the page could not be built.
    page: Option<Rc<P>>,
    ready: bool,
    /// How many times its page's process has ended.
    ends: u8,
}

impl<P: ?Sized> Open<P> {
    fn failed(&self) -> bool {
        self.page.is_none() || self.ends >= 2
    }
}

/// The document and feature tabs, their pages and their listeners.
pub struct Tabs<P: TabPage + ?Sized> {
    debug: bool,
    pending: Vec<(TabSpec, PageBoot)>,
    open: HashMap<TabId, Open<P>>,
    /// The latest document given to each tab, built or not. A flow's events are never kept:
    /// at `ready` its listener opens the flow again.
    documents: HashMap<TabId, TabEvent>,
    /// The listener of each kind of tab, the last one given; kept for a kind not opened yet.
    listeners: Vec<(TabKind, PageListener)>,
    /// The text scale each tab's page booted with, until a theme is pushed.
    booted_scales: HashMap<TabId, f64>,
    theme: Option<ThemeState>,
    redraw: bool,
}

impl<P: TabPage + ?Sized> Tabs<P> {
    /// No tabs. `debug`: a debug build, whose pages may come from Vite's server.
    pub fn new(debug: bool) -> Self {
        Self {
            debug,
            pending: Vec::new(),
            open: HashMap::new(),
            documents: HashMap::new(),
            listeners: Vec::new(),
            booted_scales: HashMap::new(),
            theme: None,
            redraw: false,
        }
    }

    /// Keeps a document or feature tab to be built. A chat tab is accepted and kept nowhere.
    ///
    /// # Errors
    ///
    /// `HostError::Engine` for a tab already waiting or open, or a page `page_url_allowed`
    /// refuses.
    pub fn queue(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        if matches!(spec.kind, TabKind::Chat { .. }) {
            return Ok(());
        }
        let waiting = self.pending.iter().any(|(other, _)| other.id == spec.id);
        if waiting || self.open.contains_key(&spec.id) {
            return Err(HostError::Engine("this tab is open already".into()));
        }
        if !page_url_allowed(boot.page_url(), self.debug) {
            return Err(HostError::Engine("this page may not be loaded".into()));
        }
        self.booted_scales.insert(spec.id, boot.text_scale());
        self.pending.push((spec, boot));
        Ok(())
    }

    /// The tabs to build, in the order they came: each is then [`Self::insert`]ed, or
    /// [`Self::not_built`].
    pub fn take_pending(&mut self) -> Vec<(TabSpec, PageBoot)> {
        std::mem::take(&mut self.pending)
    }

    /// Tab `id`'s page, built.
    pub fn insert(&mut self, id: TabId, kind: TabKind, page: Rc<P>) {
        self.keep(id, kind, Some(page));
    }

    /// Tab `id`, whose page could not be built: it shows its [`failed_text`].
    pub fn not_built(&mut self, id: TabId, kind: TabKind) {
        self.keep(id, kind, None);
    }

    fn keep(&mut self, id: TabId, kind: TabKind, page: Option<Rc<P>>) {
        let open = Open {
            kind,
            page,
            ready: false,
            ends: 0,
        };
        self.open.insert(id, open);
        self.redraw = true;
    }

    /// The kind of tab `id`, built or waiting; `None` when there is none.
    pub fn kind_of(&self, id: TabId) -> Option<&TabKind> {
        self.open.get(&id).map(|open| &open.kind).or_else(|| {
            self.pending
                .iter()
                .find(|(spec, _)| spec.id == id)
                .map(|(spec, _)| &spec.kind)
        })
    }

    /// Closes tab `id`, built or waiting: its page is dropped, and its kind's listener.
    pub fn close(&mut self, id: TabId) {
        let kind = self.kind_of(id).cloned();
        self.pending.retain(|(spec, _)| spec.id != id);
        self.documents.remove(&id);
        self.booted_scales.remove(&id);
        if self.open.remove(&id).is_some() {
            self.redraw = true;
        }
        if let Some(kind) = kind {
            self.listeners.retain(|(listened, _)| listened != &kind);
        }
    }

    /// What the tab of `kind` shows; `None` when no such tab was built.
    pub fn shown(&self, kind: &TabKind) -> Option<Shown<P>> {
        let open = self.open.values().find(|open| &open.kind == kind)?;
        Some(match &open.page {
            Some(page) if !open.failed() => Shown::Page(Rc::clone(page)),
            _ => Shown::Failed(failed_text(&open.kind)),
        })
    }

    /// `listener` is told what the page of the tab of `kind` says, and when its process ends,
    /// in place of any listener given before. Given before the tab opens, it is kept for it.
    pub fn listen(&mut self, kind: &TabKind, listener: PageListener) {
        self.listeners.retain(|(listened, _)| listened != kind);
        self.listeners.push((kind.clone(), listener));
    }

    fn listener_of(&self, id: TabId) -> Option<PageListener> {
        let kind = &self.open.get(&id)?.kind;
        self.listeners
            .iter()
            .find(|(listened, _)| listened == kind)
            .map(|(_, listener)| Rc::clone(listener))
    }

    /// Gives every ready page `state` now, and every other page when it is ready; a feature's
    /// page is zoomed by its text scale.
    pub fn push_theme(&mut self, state: &ThemeState) {
        self.theme = Some(state.clone());
        let script = theme_update_script(state);
        for open in self.open.values() {
            if let Some(page) = Self::ready_page(open) {
                page.eval(&script);
                Self::zoom(open, page, state.text_scale);
            }
        }
    }

    /// Gives tab `id` `event` when its page is ready. A document is kept, for a page that is
    /// built or loads again later; a flow's event is not, and is dropped for a page that is
    /// not ready.
    pub fn push_event(&mut self, id: TabId, event: &TabEvent) {
        if matches!(event, TabEvent::Document(_)) {
            self.documents.insert(id, event.clone());
        }
        if let Some(page) = self.open.get(&id).and_then(Self::ready_page) {
            page.eval(&event_push_script(event));
        }
    }

    /// Tab `id`'s page is loading: it takes nothing until it is ready.
    pub fn page_loading(&mut self, id: TabId) {
        if let Some(open) = self.open.get_mut(&id) {
            open.ready = false;
        }
    }

    /// Tab `id`'s page is ready: it is given the latest theme (and zoom, for a feature's page),
    /// then its latest document.
    pub fn ready(&mut self, id: TabId) {
        let Some(open) = self.open.get_mut(&id) else {
            return;
        };
        if open.failed() {
            return;
        }
        open.ready = true;
        self.redraw = true;
        let Some(open) = self.open.get(&id) else {
            return;
        };
        let Some(page) = open.page.clone() else {
            return;
        };
        if let Some(theme) = &self.theme {
            page.eval(&theme_update_script(theme));
        }
        // The pushed theme's scale, else the one the page booted with.
        let scale = self
            .theme
            .as_ref()
            .map(|theme| theme.text_scale)
            .or_else(|| self.booted_scales.get(&id).copied());
        if let Some(scale) = scale {
            Self::zoom(open, &page, scale);
        }
        if let Some(document) = self.documents.get(&id) {
            page.eval(&event_push_script(document));
        }
    }

    /// Tab `id`'s page said `message`. A `ready` marks the page ready first (as
    /// [`Self::ready`]), so what the listener sends from its call reaches it. Answers whom to
    /// tell and what, for the caller to call once it holds no borrow; `None` when no one
    /// listens, the page has failed, or the message is an activation, which the host tells
    /// itself.
    pub fn said(&mut self, id: TabId, message: PageMessage) -> Option<(PageListener, PageNews)> {
        match message {
            PageMessage::Activated => return None,
            PageMessage::Ready => self.ready(id),
            PageMessage::Flow(_) => {}
        }
        if self.open.get(&id)?.failed() {
            return None;
        }
        Some((self.listener_of(id)?, PageNews::Said(message)))
    }

    /// Tab `id`'s page's process ended: the first time it is loaded again; the second, the tab
    /// shows its [`failed_text`]. Answers whom to tell, and whether it ended for good.
    pub fn ended(&mut self, id: TabId) -> Option<(PageListener, PageNews)> {
        let open = self.open.get_mut(&id)?;
        open.ready = false;
        open.ends = open.ends.saturating_add(1);
        self.redraw = true;
        let for_good = open.ends >= 2;
        if open.ends == 1 {
            if let Some(page) = &open.page {
                page.reload();
            }
        }
        Some((self.listener_of(id)?, PageNews::Ended { for_good }))
    }

    /// Whether what a tab shows changed since the last call (a page built, ready, ended or
    /// closed); resets it.
    pub fn take_redraw(&mut self) -> bool {
        std::mem::take(&mut self.redraw)
    }

    /// Drops every tab, page and listener.
    pub fn clear(&mut self) {
        self.pending.clear();
        self.open.clear();
        self.documents.clear();
        self.listeners.clear();
        self.booted_scales.clear();
        self.redraw = true;
    }

    fn ready_page(open: &Open<P>) -> Option<&Rc<P>> {
        open.page.as_ref().filter(|_| open.ready && !open.failed())
    }

    /// A feature's page follows Larger Text by its zoom; a document's page keeps its own.
    fn zoom(open: &Open<P>, page: &Rc<P>, scale: f64) {
        if matches!(open.kind, TabKind::Feature { .. }) {
            page.zoom(scale);
        }
    }
}
