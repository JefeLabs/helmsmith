//! A page per document tab, as plain state: which tabs wait to be built, which are built and
//! ready, and what each was last given, so a page that loads again, or is built later, gets
//! its theme and its document then. A chat tab builds no page: the chat is drawn natively.
//! Nothing here holds a web view; [`TabPage`] is all it asks of one.

use std::collections::HashMap;
use std::rc::Rc;

use helmsmith_center_host::{
    event_push_script, theme_update_script, HostError, PageBoot, TabEvent, TabId, TabKind, TabSpec,
};
use helmsmith_theme::state::ThemeState;
use url::Url;

/// What a tab asks of its page.
pub trait TabPage {
    /// Runs `js` in the page.
    fn eval(&self, js: &str);
    /// Loads the page again.
    fn reload(&self);
}

/// What a document tab says once its page has stopped twice, or could not be built.
pub const FAILED_TEXT: &str = "This document stopped working. Close the tab and open it again.";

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
pub enum Shown<P> {
    Page(Rc<P>),
    Failed(&'static str),
}

/// A tab whose page was built, or could not be.
struct Open<P> {
    kind: TabKind,
    /// `None` when the page could not be built.
    page: Option<Rc<P>>,
    ready: bool,
    /// How many times its page's process has ended.
    ends: u8,
}

impl<P> Open<P> {
    fn failed(&self) -> bool {
        self.page.is_none() || self.ends >= 2
    }
}

/// The document tabs and their pages.
pub struct Tabs<P: TabPage> {
    debug: bool,
    pending: Vec<(TabSpec, PageBoot)>,
    open: HashMap<TabId, Open<P>>,
    /// The latest document given to each tab, built or not.
    documents: HashMap<TabId, TabEvent>,
    theme: Option<ThemeState>,
    redraw: bool,
}

impl<P: TabPage> Tabs<P> {
    /// No tabs. `debug`: a debug build, whose pages may come from Vite's server.
    pub fn new(debug: bool) -> Self {
        Self {
            debug,
            pending: Vec::new(),
            open: HashMap::new(),
            documents: HashMap::new(),
            theme: None,
            redraw: false,
        }
    }

    /// Keeps a document tab to be built. A chat tab is accepted and kept nowhere.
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

    /// Tab `id`, whose page could not be built: it shows [`FAILED_TEXT`].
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

    /// Closes tab `id`, built or waiting: its page is dropped.
    pub fn close(&mut self, id: TabId) {
        self.pending.retain(|(spec, _)| spec.id != id);
        self.documents.remove(&id);
        if self.open.remove(&id).is_some() {
            self.redraw = true;
        }
    }

    /// What the tab of `kind` shows; `None` when no such tab was built.
    pub fn shown(&self, kind: &TabKind) -> Option<Shown<P>> {
        let open = self.open.values().find(|open| &open.kind == kind)?;
        Some(match &open.page {
            Some(page) if !open.failed() => Shown::Page(Rc::clone(page)),
            _ => Shown::Failed(FAILED_TEXT),
        })
    }

    /// Gives every ready page `state` now, and every other page when it is ready.
    pub fn push_theme(&mut self, state: &ThemeState) {
        self.theme = Some(state.clone());
        let script = theme_update_script(state);
        for page in self.open.values().filter_map(Self::ready_page) {
            page.eval(&script);
        }
    }

    /// Gives tab `id` `event` when its page is ready. A document is kept, for a page that
    /// is built or loads again later.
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

    /// Tab `id`'s page is ready: it is given the latest theme, then its latest document.
    pub fn ready(&mut self, id: TabId) {
        let Some(open) = self.open.get_mut(&id) else {
            return;
        };
        if open.failed() {
            return;
        }
        open.ready = true;
        self.redraw = true;
        let Some(page) = open.page.clone() else {
            return;
        };
        if let Some(theme) = &self.theme {
            page.eval(&theme_update_script(theme));
        }
        if let Some(document) = self.documents.get(&id) {
            page.eval(&event_push_script(document));
        }
    }

    /// Tab `id`'s page's process ended: the first time it is loaded again; the second, the
    /// tab shows [`FAILED_TEXT`].
    pub fn crashed(&mut self, id: TabId) {
        let Some(open) = self.open.get_mut(&id) else {
            return;
        };
        open.ready = false;
        open.ends = open.ends.saturating_add(1);
        self.redraw = true;
        if open.ends == 1 {
            if let Some(page) = &open.page {
                page.reload();
            }
        }
    }

    /// Whether what a tab shows changed since the last call (a page built, ready, ended or
    /// closed); resets it.
    pub fn take_redraw(&mut self) -> bool {
        std::mem::take(&mut self.redraw)
    }

    /// Drops every tab and page.
    pub fn clear(&mut self) {
        self.pending.clear();
        self.open.clear();
        self.documents.clear();
        self.redraw = true;
    }

    fn ready_page(open: &Open<P>) -> Option<&Rc<P>> {
        open.page.as_ref().filter(|_| open.ready && !open.failed())
    }
}
