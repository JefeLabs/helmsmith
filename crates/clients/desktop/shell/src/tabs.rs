//! The center tabs' lifecycle on a [`CenterTabHost`]: the shell model's tab
//! [`Effect`]s become host calls, each new page boots with the theme in effect
//! and the live daemon connection, a theme change is pushed once, and a new
//! daemon identity re-opens the tabs. GPUI-free, so it is tested against a
//! [`RecordingHost`](helmsmith_center_host::RecordingHost).
//!
//! The daemon token reaches the host only inside a [`PageBoot`]; nothing here
//! formats it (a `PageBoot` prints redacted).
//!
//! Beside the tabs it keeps the pages features open for themselves ([`TabManager::open_page`]):
//! no center tab, no agent and no connection. They get the theme like the tabs, keep their page
//! over a new connection, and are closed with the tabs.
//!
//! [`PlaceholderHost`] is the host until a real web engine lands: it draws
//! nothing and only logs. [`SharedHost`] lets a test keep a handle on the host
//! it injects.

use std::cell::RefCell;
use std::rc::Rc;

use helmsmith_center_host::{
    external_target, feature_boot, page_boot, CenterTabHost, ExternalUrl, FeaturePage, HostError,
    PageActivated, PageBoot, PixelRect, TabEvent, TabId, TabKind, TabSpec,
};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::agent_files::DocumentRef;
use helmsmith_protocol::daemon::DaemonToken;
use helmsmith_protocol::ids::AgentId;
use helmsmith_theme::state::ThemeState;
use raw_window_handle::HasWindowHandle;

use crate::desktop_model::center_tabs::document_title;
use crate::model::{CenterTab, Effect};

/// The product's page origin: the custom scheme that serves the built web
/// page (`web/dist`).
pub const DEFAULT_PAGE_ORIGIN: &str = "helmsmith://app";

/// Overrides the page origin in a debug build; in development the Vite dev
/// server, `http://localhost:5173`. Its name from before the rename,
/// `SMITHAGENTS_WEB_ORIGIN`, is read when it is unset or empty
/// ([`page_origin_env`]).
pub const PAGE_ORIGIN_ENV: &str = helmsmith_protocol::env::WEB_ORIGIN;

/// The value of [`PAGE_ORIGIN_ENV`], else of its name from before the
/// rename, which is then said once in the log (never the value).
pub fn page_origin_env() -> Option<String> {
    use helmsmith_protocol::env::{old_name_read, read_renamed, Renamed, OLD_WEB_ORIGIN};

    match read_renamed(PAGE_ORIGIN_ENV, OLD_WEB_ORIGIN) {
        Renamed::New(value) => value.into_string().ok(),
        Renamed::Old(value) => {
            tracing::info!("{}", old_name_read(OLD_WEB_ORIGIN, PAGE_ORIGIN_ENV));
            value.into_string().ok()
        }
        Renamed::Unset => None,
    }
}

/// The page origin for a value of [`PAGE_ORIGIN_ENV`].
///
/// - `dev_build` (the app passes `cfg!(debug_assertions)`): the trimmed
///   value, or [`DEFAULT_PAGE_ORIGIN`] when it is unset or blank. It is not
///   validated here: an invalid origin is reported by the shell and fails
///   every open.
/// - A release build always loads [`DEFAULT_PAGE_ORIGIN`]; a set value is
///   ignored with one warning. Honoring it would hand the token-bearing boot
///   script to whatever serves that origin.
pub fn page_origin_from(value: Option<&str>, dev_build: bool) -> String {
    let value = value.map(str::trim).filter(|origin| !origin.is_empty());
    match value {
        Some(origin) if dev_build => origin.to_owned(),
        Some(_) => {
            tracing::warn!(
                "{PAGE_ORIGIN_ENV} is ignored in a release build; chat pages load from \
                 {DEFAULT_PAGE_ORIGIN}"
            );
            DEFAULT_PAGE_ORIGIN.to_owned()
        }
        None => DEFAULT_PAGE_ORIGIN.to_owned(),
    }
}

/// Why a tab did not open.
#[derive(Debug, thiserror::Error)]
pub enum TabError {
    /// No daemon port and token: the page could not reach the daemon.
    #[error("not connected to the daemon")]
    NotConnected,
    /// The effect names an agent the model does not have.
    #[error("the agent is gone")]
    UnknownAgent,
    /// The boot data could not be built or the host refused the tab.
    #[error(transparent)]
    Host(#[from] HostError),
}

/// The daemon a tab's page was booted for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DaemonIdentity {
    port: u16,
    token: DaemonToken,
}

impl DaemonIdentity {
    fn is(&self, port: u16, token: &DaemonToken) -> bool {
        self.port == port && &self.token == token
    }
}

/// One tab the host has open.
#[derive(Debug)]
struct OpenTab {
    tab: CenterTab,
    id: TabId,
    daemon: DaemonIdentity,
}

/// Carries the shell model's tab effects out on a host. See the module docs.
///
/// Invariants: a tab is recorded as open only after the host accepted it;
/// [`TabId`]s are allocated from a counter and never reused in a session (a
/// closed or re-opened tab gets a new one, so a host that tears views down
/// asynchronously never sees an id come back); at most one tab is shown.
pub struct TabManager<H: CenterTabHost> {
    host: H,
    page_origin: String,
    /// The theme new pages boot with: the one in effect.
    theme: ThemeState,
    /// The center content area's last rectangle.
    bounds: Option<PixelRect>,
    /// The next [`TabId`].
    next_id: u64,
    /// In the order they were opened (a re-open keeps the place).
    open: Vec<OpenTab>,
    /// The pages features opened for themselves, no center tab's: their kind and the host's id.
    pages: Vec<(TabKind, TabId)>,
    shown: Option<CenterTab>,
    /// The host was shut down: it gets no further call.
    shut_down: bool,
}

impl<H: CenterTabHost> TabManager<H> {
    /// `page_origin` is where pages load from (see [`page_origin_from`]);
    /// `theme` is the theme in effect, which the first pages boot with.
    pub fn new(host: H, page_origin: String, theme: ThemeState) -> Self {
        Self {
            host,
            page_origin,
            theme,
            bounds: None,
            next_id: 1,
            open: Vec::new(),
            pages: Vec::new(),
            shown: None,
            shut_down: false,
        }
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// The theme pages boot with.
    pub fn theme(&self) -> &ThemeState {
        &self.theme
    }

    pub fn page_origin(&self) -> &str {
        &self.page_origin
    }

    /// The host's id for tab `tab`, while it is open.
    pub fn tab_id(&self, tab: CenterTab) -> Option<TabId> {
        self.find(tab).map(|open| open.id)
    }

    /// The open tab the host knows by `id`.
    pub fn tab_for(&self, id: TabId) -> Option<CenterTab> {
        self.open
            .iter()
            .find(|open| open.id == id)
            .map(|open| open.tab)
    }

    /// Tells the host whom to tell when a tab's page takes the pointer or the keyboard.
    pub fn on_page_activated(&mut self, activated: PageActivated) {
        self.host.on_page_activated(activated);
    }

    /// The open tabs, in the order they were opened.
    pub fn open_tabs(&self) -> Vec<CenterTab> {
        self.open.iter().map(|open| open.tab).collect()
    }

    /// The tab the host shows.
    pub fn shown(&self) -> Option<CenterTab> {
        self.shown
    }

    /// Shuts the host down (the app quits or the window closes), once: a
    /// second call does nothing. The open tabs and pages are forgotten.
    pub fn shutdown(&mut self) {
        if std::mem::replace(&mut self.shut_down, true) {
            return;
        }
        tracing::debug!(
            tabs = self.open.len(),
            pages = self.pages.len(),
            "shutting the tab host down"
        );
        self.open.clear();
        self.pages.clear();
        self.shown = None;
        self.host.shutdown();
    }

    /// Hands the window to the host (once, when the window exists).
    pub fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), TabError> {
        self.host.attach(window)?;
        Ok(())
    }

    /// Carries out one model effect.
    ///
    /// - `OpenCenterTab`: needs `agent` (the model's record of that agent)
    ///   and `conn` (the daemon's port and token), and for a document tab its
    ///   `document`, else `UnknownAgent` or `NotConnected` with no host call. A terminal
    ///   tab has no page: nothing is opened for it. Boots the page with the theme in
    ///   effect, then opens, positions (when a rectangle is known) and shows
    ///   the tab. A tab already open is only shown. On an error nothing is
    ///   recorded: the caller must drop the tab from its model.
    /// - `FocusCenterTab`: shows the tab if it is open (else nothing).
    /// - `CloseCenterTab`: closes the tab if it is open and forgets it. If
    ///   another tab becomes active, the model's next `FocusCenterTab` shows
    ///   it.
    /// - `UpdateTabAccent`: nothing in v1. The page reads the agent's color
    ///   from the daemon itself.
    pub fn handle(
        &mut self,
        effect: Effect,
        agent: Option<&Agent>,
        conn: Option<(u16, &DaemonToken)>,
        document: Option<&DocumentRef>,
    ) -> Result<(), TabError> {
        match effect {
            Effect::OpenCenterTab(id) => self.open_and_show(id, agent, conn, document),
            Effect::FocusCenterTab(id) => {
                self.show(id);
                Ok(())
            }
            Effect::CloseCenterTab(id) => {
                self.close(id);
                Ok(())
            }
            Effect::UpdateTabAccent(_) => Ok(()),
        }
    }

    /// Stores the theme in effect (later pages boot with it) and pushes it to
    /// the host once, which applies it to every open tab and page. With no tab
    /// or page open, or when `state` is the theme already in effect, the host
    /// is not called.
    pub fn set_theme(&mut self, state: ThemeState) {
        if state == self.theme {
            return;
        }
        if self.any_open() {
            tracing::debug!(theme = %state.theme, tabs = self.open.len(), pages = self.pages.len(), "pushing the theme to the tabs");
            self.host.push_theme(&state);
        }
        self.theme = state;
    }

    /// The center content area moved or resized: positions the open tabs.
    /// The rectangle is kept for tabs opened later.
    pub fn on_bounds(&mut self, rect: PixelRect) {
        self.bounds = Some(rect);
        if self.any_open() {
            self.host.set_bounds(rect);
        }
    }

    /// The daemon connection changed. Every open tab whose page was booted
    /// for another daemon port or token is opened again with a fresh
    /// [`PageBoot`] (the old page holds a stale token), in place and with a
    /// new [`TabId`], and only then is its old view closed, so the old page
    /// stays on screen until the new one exists; the tab that was shown is
    /// shown again. `None` (not connected) changes nothing: a page shows its
    /// own lost-connection state.
    ///
    /// Returns the tabs that could not be re-opened (their agent is gone, or
    /// the host refused): they are closed on the host and forgotten, and the
    /// caller must drop them from its model.
    pub fn on_connection(
        &mut self,
        conn: Option<(u16, &DaemonToken)>,
        agents: &dyn Fn(AgentId) -> Option<Agent>,
    ) -> Vec<(CenterTab, TabError)> {
        let Some((port, token)) = conn else {
            return Vec::new();
        };
        // A document's page holds no token: it is left as it is.
        let stays = |open: &OpenTab| !open.tab.is_chat() || open.daemon.is(port, token);
        if self.open.iter().all(stays) {
            return Vec::new();
        }
        tracing::debug!(port, "the daemon changed; re-opening the chat tabs");
        let shown = self.shown.take();
        let mut failed = Vec::new();
        let mut kept = Vec::with_capacity(self.open.len());
        for tab in std::mem::take(&mut self.open) {
            if stays(&tab) {
                kept.push(tab);
                continue;
            }
            let reopened = match agents(tab.tab.agent()) {
                Some(agent) => self.open_tab(tab.tab, &agent, None, port, token),
                None => Err(TabError::UnknownAgent),
            };
            self.host.close(tab.id);
            match reopened {
                Ok(new) => kept.push(new),
                Err(error) => failed.push((tab.tab, error)),
            }
        }
        self.open = kept;
        if let Some(tab) = shown {
            self.show(tab);
        }
        failed
    }

    /// Hands `url` to the system browser through the host if it is a web
    /// target ([`external_target`]); returns whether it did.
    pub fn open_external(&mut self, url: &str) -> bool {
        match external_target(url) {
            Some(target) => {
                self.host.open_external(&target);
                true
            }
            None => {
                tracing::debug!("an external link was dropped: not an http(s) target");
                false
            }
        }
    }

    /// Delivers a filtered daemon event to open tab `tab`, if it is.
    pub fn push_event(&mut self, tab: CenterTab, event: &TabEvent) {
        if self.shut_down {
            return;
        }
        if let Some(id) = self.tab_id(tab) {
            self.host.push_event(id, event);
        }
    }

    /// Opens a page of `page` for a feature, no center tab's: its key a new UUID, booted with
    /// the theme in effect ([`feature_boot`]), with no agent and no connection. It is not shown
    /// (GPUI draws it where its view paints it) and makes no tab active. Returns its kind, by
    /// which it is drawn, told to and closed.
    ///
    /// # Errors
    ///
    /// What the boot or the host refused with; nothing is then kept.
    pub fn open_page(&mut self, page: FeaturePage) -> Result<TabKind, TabError> {
        if self.shut_down {
            return Err(HostError::Engine("the web engine has shut down".into()).into());
        }
        let kind = TabKind::Feature {
            page,
            key: uuid::Uuid::new_v4().to_string(),
        };
        let id = TabId(self.next_id);
        self.next_id += 1;
        let spec = TabSpec {
            id,
            kind: kind.clone(),
            title: page.name().to_owned(),
        };
        let boot = feature_boot(&spec, &self.theme, &self.page_origin)?;
        tracing::debug!(tab = id.0, kind = kind.name(), "opening a feature's page");
        self.host.open(spec, boot)?;
        if let Some(rect) = self.bounds {
            self.host.set_bounds(rect);
        }
        self.pages.push((kind.clone(), id));
        Ok(kind)
    }

    /// Tells the page of `kind` `event`; nothing for a page that is not open.
    pub fn send_to_page(&mut self, kind: &TabKind, event: &TabEvent) {
        if self.shut_down {
            return;
        }
        if let Some(id) = self.page_id(kind) {
            self.host.push_event(id, event);
        }
    }

    /// Closes the page of `kind` and forgets it; nothing for one that is not open.
    pub fn close_page(&mut self, kind: &TabKind) {
        let Some(at) = self.pages.iter().position(|(of, _)| of == kind) else {
            return;
        };
        let (_, id) = self.pages.remove(at);
        tracing::debug!(tab = id.0, "closing a feature's page");
        self.host.close(id);
    }

    /// The host's id for the page of `kind`, while it is open.
    pub fn page_id(&self, kind: &TabKind) -> Option<TabId> {
        self.pages
            .iter()
            .find(|(of, _)| of == kind)
            .map(|(_, id)| *id)
    }

    /// The pages features opened, in the order they were opened.
    pub fn open_pages(&self) -> Vec<TabKind> {
        self.pages.iter().map(|(kind, _)| kind.clone()).collect()
    }

    /// Whether any tab or page is open on the host.
    fn any_open(&self) -> bool {
        !self.open.is_empty() || !self.pages.is_empty()
    }

    fn find(&self, tab: CenterTab) -> Option<&OpenTab> {
        self.open.iter().find(|open| open.tab == tab)
    }

    fn open_and_show(
        &mut self,
        tab: CenterTab,
        agent: Option<&Agent>,
        conn: Option<(u16, &DaemonToken)>,
        document: Option<&DocumentRef>,
    ) -> Result<(), TabError> {
        // A terminal tab has no page: the app draws it itself.
        if matches!(tab, CenterTab::Terminal { .. }) {
            return Ok(());
        }
        if self.find(tab).is_some() {
            self.show(tab);
            return Ok(());
        }
        let (port, token) = conn.ok_or(TabError::NotConnected)?;
        let agent = agent
            .filter(|agent| agent.id == tab.agent())
            .ok_or(TabError::UnknownAgent)?;
        let open = self.open_tab(tab, agent, document, port, token)?;
        self.open.push(open);
        self.show(tab);
        Ok(())
    }

    /// Boots and opens a page for tab `tab` of `agent` (a document tab's showing
    /// `document`), positioned when a rectangle is known; not shown and not recorded.
    fn open_tab(
        &mut self,
        tab: CenterTab,
        agent: &Agent,
        document: Option<&DocumentRef>,
        port: u16,
        token: &DaemonToken,
    ) -> Result<OpenTab, TabError> {
        if self.shut_down {
            return Err(HostError::Engine("the web engine has shut down".into()).into());
        }
        let agent_id = agent.id.to_string();
        let (kind, title) = match tab {
            CenterTab::Chat(_) => (TabKind::Chat { agent_id }, agent.name.clone()),
            CenterTab::Document { .. } => {
                // A document tab is opened only with its document.
                let document = document.ok_or(TabError::UnknownAgent)?;
                let title = document_title(document);
                let document = document.clone();
                (TabKind::Document { agent_id, document }, title)
            }
            // Never asked: `open_and_show` opens no page for a terminal.
            CenterTab::Terminal { .. } => return Err(TabError::UnknownAgent),
        };
        let id = TabId(self.next_id);
        self.next_id += 1;
        let spec = TabSpec { id, kind, title };
        let boot = page_boot(&spec, port, token.expose(), &self.theme, &self.page_origin)?;
        tracing::debug!(
            tab = id.0,
            kind = spec.kind.name(),
            agent = %agent.id,
            page_url = boot.page_url(),
            "opening a tab"
        );
        self.host.open(spec, boot)?;
        if let Some(rect) = self.bounds {
            self.host.set_bounds(rect);
        }
        Ok(OpenTab {
            tab,
            id,
            daemon: DaemonIdentity {
                port,
                token: token.clone(),
            },
        })
    }

    fn show(&mut self, tab: CenterTab) {
        if let Some(id) = self.tab_id(tab) {
            self.host.show(id);
            self.shown = Some(tab);
        }
    }

    fn close(&mut self, tab: CenterTab) {
        let Some(at) = self.open.iter().position(|open| open.tab == tab) else {
            return;
        };
        let open = self.open.remove(at);
        self.host.close(open.id);
        if self.shown == Some(tab) {
            self.shown = None;
        }
    }
}

/// The host until a real web engine lands: it draws nothing and only logs
/// (at debug), never the token. `open_external` does not launch a browser.
#[derive(Debug, Default, Clone, Copy)]
pub struct PlaceholderHost;

impl CenterTabHost for PlaceholderHost {
    fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        tracing::debug!(
            window_handle = window.window_handle().is_ok(),
            "placeholder host: attach (nothing to embed)"
        );
        Ok(())
    }

    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        tracing::debug!(
            tab = spec.id.0,
            kind = spec.kind.name(),
            agent = spec.kind.agent_id().unwrap_or("none"),
            page_url = boot.page_url(),
            host_script = boot.redacted_host_script(),
            "placeholder host: open"
        );
        Ok(())
    }

    fn close(&mut self, id: TabId) {
        tracing::debug!(tab = id.0, "placeholder host: close");
    }

    fn show(&mut self, id: TabId) {
        tracing::debug!(tab = id.0, "placeholder host: show");
    }

    fn set_hidden(&mut self, hidden: bool) {
        tracing::debug!(hidden, "placeholder host: set_hidden");
    }

    fn supports_native_hide(&self) -> bool {
        true
    }

    fn set_bounds(&mut self, rect: PixelRect) {
        tracing::debug!(?rect, "placeholder host: set_bounds");
    }

    fn push_theme(&mut self, state: &ThemeState) {
        tracing::debug!(?state, "placeholder host: push_theme");
    }

    fn push_event(&mut self, id: TabId, event: &TabEvent) {
        // The event's kind only: an agent and a message hold names, paths
        // and the chat's text.
        let kind = match event {
            TabEvent::AgentUpdated(_) => "agent updated",
            TabEvent::MessageAppended(_) => "message appended",
            TabEvent::AgentClosed { .. } => "agent closed",
            TabEvent::Document(_) => "document",
            TabEvent::Flow(_) => "flow",
        };
        tracing::debug!(tab = id.0, kind, "placeholder host: push_event");
    }

    fn open_external(&mut self, url: &ExternalUrl) {
        tracing::debug!(
            url = url.as_str(),
            "placeholder host: open_external (no browser is launched)"
        );
    }

    fn shutdown(&mut self) {
        tracing::debug!("placeholder host: shutdown");
    }
}

/// A host shared through an `Rc<RefCell<_>>`, so whoever injects it (a test,
/// say) keeps a handle to inspect it while the shell owns the adapter.
pub struct SharedHost<H>(Rc<RefCell<H>>);

impl<H> SharedHost<H> {
    /// Wraps `host`; [`SharedHost::handle`] gives the shared handle.
    pub fn new(host: H) -> Self {
        Self(Rc::new(RefCell::new(host)))
    }

    pub fn handle(&self) -> Rc<RefCell<H>> {
        self.0.clone()
    }
}

impl<H: CenterTabHost> CenterTabHost for SharedHost<H> {
    fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        self.0.borrow_mut().attach(window)
    }
    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        self.0.borrow_mut().open(spec, boot)
    }
    fn close(&mut self, id: TabId) {
        self.0.borrow_mut().close(id)
    }
    fn show(&mut self, id: TabId) {
        self.0.borrow_mut().show(id)
    }
    fn set_hidden(&mut self, hidden: bool) {
        self.0.borrow_mut().set_hidden(hidden)
    }
    fn supports_native_hide(&self) -> bool {
        self.0.borrow().supports_native_hide()
    }
    fn set_bounds(&mut self, rect: PixelRect) {
        self.0.borrow_mut().set_bounds(rect)
    }
    fn push_theme(&mut self, state: &ThemeState) {
        self.0.borrow_mut().push_theme(state)
    }
    fn push_event(&mut self, id: TabId, event: &TabEvent) {
        self.0.borrow_mut().push_event(id, event)
    }
    fn open_external(&mut self, url: &ExternalUrl) {
        self.0.borrow_mut().open_external(url)
    }
    fn shutdown(&mut self) {
        self.0.borrow_mut().shutdown()
    }
    fn on_page_activated(&mut self, activated: PageActivated) {
        self.0.borrow_mut().on_page_activated(activated)
    }
}
