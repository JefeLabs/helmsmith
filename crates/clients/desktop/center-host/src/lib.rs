//! Interface between the native shell and the web engine that renders center
//! tabs, plus the page boot data and the navigation policy. Pure: no GUI deps.

use helmsmith_protocol::agent::{Agent, ChatMessage};
pub use helmsmith_protocol::agent_files::DocumentContent;
use helmsmith_protocol::agent_files::DocumentRef;
use helmsmith_protocol::daemon::DaemonToken;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::flow_page::{FlowPageEvent, FlowPageMessage, MAX_FLOW_MESSAGE};
use helmsmith_protocol::ids::AgentId;
pub use helmsmith_protocol::pages::FeaturePage;
use helmsmith_theme::state::ThemeState;
use raw_window_handle::HasWindowHandle;
use serde_json::json;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

/// A document tab's page, under the page's origin.
pub const DOCUMENT_PAGE: &str = "document.html";

/// What a center tab shows: an agent's chat, a document of its folder, or a page a feature opens
/// for itself. `Debug` names a document's kind only, and a feature tab's page and key.
#[derive(Debug, Clone, PartialEq)]
pub enum TabKind {
    Chat {
        agent_id: String,
    },
    Document {
        agent_id: String,
        document: DocumentRef,
    },
    /// A feature's own page. `key` is a UUID minted as the tab opens, unique in the window, so
    /// two tabs of the same thing (one flow's id on two runtimes) are never one tab.
    Feature {
        page: FeaturePage,
        key: String,
    },
}

impl TabKind {
    /// The agent the tab is of; none for a feature's tab.
    pub fn agent_id(&self) -> Option<&str> {
        match self {
            Self::Chat { agent_id } | Self::Document { agent_id, .. } => Some(agent_id),
            Self::Feature { .. } => None,
        }
    }

    /// The kind's name, for a log: never what it shows. A feature's tab is named by its page.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Chat { .. } => "chat",
            Self::Document { .. } => "document",
            Self::Feature { page, .. } => page.name(),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct TabSpec {
    pub id: TabId,
    pub kind: TabKind,
    pub title: String,
}

/// The title left out: a document's title is its file's name.
impl std::fmt::Debug for TabSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TabSpec")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Where the center content area is, for the engine's view.
///
/// `x`, `y`, `w`, `h` are **device pixels** relative to the top-left of the
/// window's content area: the shell's logical pixels times `scale`, the
/// window's scale factor (see `helmsmith_desktop::view_models::center_rect`).
/// Divide by `scale` for points (macOS view frames).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PixelRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub scale: f64,
}

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("daemon port must be in 1..=65535")]
    InvalidPort,
    #[error("serializing boot data failed: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("page origin must be helmsmith://app or http://localhost|127.0.0.1:<port>")]
    InvalidOrigin,
    #[error("token and agent id must not be empty")]
    EmptyBootValue,
    #[error("web engine error: {0}")]
    Engine(String),
}

/// Real-time daemon events delivered to an open chat tab (`window.__helmsmithOnEvent`).
// Made from one daemon event at a time, and the app's queue boxes it: the size
// of `AgentUpdated` costs a copy per event.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum TabEvent {
    AgentUpdated(Agent),
    MessageAppended(ChatMessage),
    AgentClosed {
        agent_id: AgentId,
    },
    /// What a document tab's page shows.
    Document(DocumentContent),
    /// What the app tells a flow page.
    Flow(FlowPageEvent),
}

impl TabEvent {
    /// Extracts a tab-targeted event and its target `AgentId` from a daemon event.
    pub fn from_core_event(kind: &EventKind) -> Option<(AgentId, Self)> {
        match kind {
            EventKind::AgentUpdated(agent) => Some((agent.id, Self::AgentUpdated(agent.clone()))),
            EventKind::MessageAppended(msg) => {
                Some((msg.agent_id, Self::MessageAppended(msg.clone())))
            }
            EventKind::AgentClosed { agent_id } => Some((
                *agent_id,
                Self::AgentClosed {
                    agent_id: *agent_id,
                },
            )),
            _ => None,
        }
    }
}

pub trait CenterTabHost {
    fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), HostError>;
    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError>;
    fn close(&mut self, id: TabId);
    /// Makes one tab visible and hides the others.
    fn show(&mut self, id: TabId);
    /// Toggles native visibility without resizing the view to `0×0`.
    /// Hosts that override this should also return `true` from
    /// [`CenterTabHost::supports_native_hide`]; otherwise the engine falls
    /// back to `0×0` bounds.
    fn set_hidden(&mut self, _hidden: bool) {}
    /// Whether [`CenterTabHost::set_hidden`] hides the native view directly.
    fn supports_native_hide(&self) -> bool {
        false
    }
    fn set_bounds(&mut self, rect: PixelRect);
    fn push_theme(&mut self, state: &ThemeState);
    /// Delivers a filtered daemon event (`agent_updated`, `message_appended`,
    /// `agent_closed`) to an open tab.
    fn push_event(&mut self, _id: TabId, _event: &TabEvent) {}
    /// Hands a filtered target to the system browser.
    fn open_external(&mut self, url: &ExternalUrl);
    /// The app is quitting or its window is closing: release the engine
    /// (for CEF, `CefShutdown`). Called once, after which no other call
    /// comes. The default does nothing.
    fn shutdown(&mut self) {}
    /// Whom to tell when a tab's page takes the pointer or the keyboard, which the app does
    /// not see (a press over a page goes to the page): its tab becomes the active one. A host
    /// whose pages cannot say so keeps nothing.
    fn on_page_activated(&mut self, _activated: PageActivated) {}
}

/// Told the tab whose page took the pointer or the keyboard.
pub type PageActivated = Box<dyn Fn(TabId)>;

/// A boxed host is a host, so a shell can hold `Box<dyn CenterTabHost>` and
/// pick the engine at startup.
impl<H: CenterTabHost + ?Sized> CenterTabHost for Box<H> {
    fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        (**self).attach(window)
    }
    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        (**self).open(spec, boot)
    }
    fn close(&mut self, id: TabId) {
        (**self).close(id)
    }
    fn show(&mut self, id: TabId) {
        (**self).show(id)
    }
    fn set_hidden(&mut self, hidden: bool) {
        (**self).set_hidden(hidden)
    }
    fn supports_native_hide(&self) -> bool {
        (**self).supports_native_hide()
    }
    fn set_bounds(&mut self, rect: PixelRect) {
        (**self).set_bounds(rect)
    }
    fn push_theme(&mut self, state: &ThemeState) {
        (**self).push_theme(state)
    }
    fn push_event(&mut self, id: TabId, event: &TabEvent) {
        (**self).push_event(id, event)
    }
    fn open_external(&mut self, url: &ExternalUrl) {
        (**self).open_external(url)
    }
    fn shutdown(&mut self) {
        (**self).shutdown()
    }
    fn on_page_activated(&mut self, activated: PageActivated) {
        (**self).on_page_activated(activated)
    }
}

/// What the engine needs to boot a page. Only [`page_boot`] and [`feature_boot`] can build one; a
/// feature's page has no daemon port, no token and no agent.
///
/// For the Plan 0 IPC embedder, [`PageBoot::token`], [`PageBoot::daemon_port`],
/// [`PageBoot::agent_id`], and [`PageBoot::ipc_host_script`] keep the daemon
/// bearer token completely out of JS/V8 (`window.__SMITH_BRIDGE__` attaches it in
/// Rust). For the interim direct-HTTP mode, [`PageBoot::host_script`] defines a
/// non-enumerable, one-shot `window.__SMITH_HOST__` at document start. `Debug`
/// and [`PageBoot::redacted_host_script`] never show the token.
#[derive(Clone, PartialEq)]
pub struct PageBoot {
    page_url: String,
    daemon_port: Option<u16>,
    token: Option<DaemonToken>,
    agent_id: Option<String>,
    host_script: String,
    redacted_script: String,
    ipc_host_script: String,
    /// The text scale of the theme the page boots with.
    text_scale: f64,
}

impl PageBoot {
    /// The page to load; never contains the token.
    pub fn page_url(&self) -> &str {
        &self.page_url
    }

    /// Daemon loopback port for Rust-side IPC or pinned CSP; none for a feature's page.
    pub fn daemon_port(&self) -> Option<u16> {
        self.daemon_port
    }

    /// The daemon bearer token, for the native embedder in Rust only; none for a feature's page.
    pub fn token(&self) -> Option<&DaemonToken> {
        self.token.as_ref()
    }

    /// The tab's agent id; none for a feature's page.
    pub fn agent_id(&self) -> Option<&str> {
        self.agent_id.as_deref()
    }

    /// The text scale of the theme the page boots with: what a feature's page is zoomed by
    /// until a theme is pushed.
    pub fn text_scale(&self) -> f64 {
        self.text_scale
    }

    /// The script to run at document start in interim direct-HTTP mode.
    /// Contains the token: do not log it.
    pub fn host_script(&self) -> &str {
        &self.host_script
    }

    /// The script to run at document start in Plan 0 host-mediated IPC mode.
    /// Sets only `window.__SMITH_THEME__`; never contains the token.
    pub fn ipc_host_script(&self) -> &str {
        &self.ipc_host_script
    }

    /// The same script with the token replaced by `REDACTED`, safe to log.
    pub fn redacted_host_script(&self) -> &str {
        &self.redacted_script
    }

    /// Builds the Content-Security-Policy header value for `helmsmith://app`.
    /// Under `ipc_mode` (`window.__SMITH_BRIDGE__`), and for a page with no daemon port,
    /// `connect-src 'none'`; under interim direct-HTTP mode, pinned strictly to
    /// `http://127.0.0.1:<daemon_port>`.
    pub fn content_security_policy(&self, script_sha256: &str, ipc_mode: bool) -> String {
        let connect_src = match self.daemon_port {
            Some(port) if !ipc_mode => format!("connect-src http://127.0.0.1:{port}"),
            _ => "connect-src 'none'".to_owned(),
        };
        [
            "default-src 'none'",
            &format!("script-src 'self' 'sha256-{script_sha256}'"),
            "style-src 'self'",
            "style-src-attr 'unsafe-inline'",
            "img-src 'self' data:",
            "font-src 'self'",
            &connect_src,
            "base-uri 'none'",
            "form-action 'none'",
        ]
        .join("; ")
    }
}

impl std::fmt::Debug for PageBoot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageBoot")
            .field("page_url", &self.page_url)
            .field("daemon_port", &self.daemon_port)
            .field("agent_id", &self.agent_id)
            .field("host_script", &self.redacted_script)
            .finish()
    }
}

/// Serializes to JSON that is safe inside any script context.
fn script_json<T: serde::Serialize>(v: &T) -> Result<String, HostError> {
    Ok(serde_json::to_string(v)?
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029"))
}

fn script(theme: &str, base_url: &str, token: &str, agent_id: &str) -> Result<String, HostError> {
    let host = script_json(&json!({
        "baseUrl": base_url,
        "token": token,
        "agentId": agent_id,
        "pushEvents": true,
    }))?;
    Ok(format!(
        "window.__SMITH_THEME__={theme};Object.defineProperty(window,\"__SMITH_HOST__\",{{value:{host},configurable:true,enumerable:false,writable:false}});"
    ))
}

/// Validates a page origin and returns `scheme://host[:port]`. Only the product
/// origin `helmsmith://app` and the dev origins `http://localhost:<port>` and
/// `http://127.0.0.1:<port>` are accepted, with no credentials, query or fragment.
/// [`page_boot`] applies the same check; a shell calls this to report a bad
/// configured origin at startup rather than at the first open.
pub fn validated_origin(origin: &str) -> Result<String, HostError> {
    let u = Url::parse(origin).map_err(|_| HostError::InvalidOrigin)?;
    let clean = u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none()
        && matches!(u.path(), "" | "/");
    let ok = clean
        && match (u.scheme(), u.host_str(), u.port()) {
            ("helmsmith", Some("app"), None) => true,
            ("http", Some("localhost" | "127.0.0.1"), Some(p)) => p != 0,
            _ => false,
        };
    if !ok {
        return Err(HostError::InvalidOrigin);
    }
    let host = u.host_str().unwrap_or_default();
    Ok(match u.port() {
        Some(p) => format!("{}://{host}:{p}", u.scheme()),
        None => format!("{}://{host}", u.scheme()),
    })
}

/// Builds the boot data for one tab. `page_origin` must be `helmsmith://app`
/// (product) or `http://localhost:<port>` / `http://127.0.0.1:<port>` (dev), else
/// `InvalidOrigin`. Port 0 and an empty token or agent id are rejected. The
/// returned script must be run through an embedder API at document start, because
/// the page's CSP blocks inline scripts.
pub fn page_boot(
    spec: &TabSpec,
    daemon_port: u16,
    token: &str,
    theme: &ThemeState,
    page_origin: &str,
) -> Result<PageBoot, HostError> {
    if daemon_port == 0 {
        return Err(HostError::InvalidPort);
    }
    let origin = validated_origin(page_origin)?;
    let agent_id = spec.kind.agent_id().unwrap_or_default();
    if token.is_empty() || agent_id.is_empty() {
        return Err(HostError::EmptyBootValue);
    }
    let theme_json = script_json(theme)?;
    let base_url = format!("http://127.0.0.1:{daemon_port}");
    Ok(PageBoot {
        page_url: match spec.kind {
            TabKind::Chat { .. } => format!("{origin}/index.html"),
            TabKind::Document { .. } => format!("{origin}/{DOCUMENT_PAGE}"),
            TabKind::Feature { page, .. } => format!("{origin}/{}", page.html()),
        },
        daemon_port: Some(daemon_port),
        token: Some(DaemonToken::new(token)),
        agent_id: Some(agent_id.to_owned()),
        host_script: script(&theme_json, &base_url, token, agent_id)?,
        redacted_script: script(&theme_json, &base_url, "REDACTED", agent_id)?,
        ipc_host_script: format!("window.__SMITH_THEME__={theme_json};"),
        text_scale: theme.text_scale,
    })
}

/// Builds the boot data for a feature's tab: its page under `page_origin` (checked as
/// [`page_boot`] checks it), and its theme. No port, no token and no agent: the page reaches
/// nothing but the app, through its bridge. `spec` must be a feature's tab.
///
/// # Errors
///
/// `InvalidOrigin` for an origin [`validated_origin`] refuses; `EmptyBootValue` for a tab that
/// is not a feature's; `Serialize` should the theme not serialize.
pub fn feature_boot(
    spec: &TabSpec,
    theme: &ThemeState,
    page_origin: &str,
) -> Result<PageBoot, HostError> {
    let origin = validated_origin(page_origin)?;
    let TabKind::Feature { page, .. } = &spec.kind else {
        return Err(HostError::EmptyBootValue);
    };
    let theme_json = script_json(theme)?;
    let ipc_host_script = format!("window.__SMITH_THEME__={theme_json};");
    Ok(PageBoot {
        page_url: format!("{origin}/{}", page.html()),
        daemon_port: None,
        token: None,
        agent_id: None,
        host_script: ipc_host_script.clone(),
        redacted_script: ipc_host_script.clone(),
        ipc_host_script,
        text_scale: theme.text_scale,
    })
}

/// The longest message a document page, or any page's `ready` or `activated`, may send.
pub const PAGE_MESSAGE_MOST: usize = 4096;

/// A message a page sends the app.
#[derive(Clone, PartialEq)]
pub enum PageMessage {
    /// It can take what it shows now.
    Ready,
    /// It took the pointer or the keyboard: its tab is to be the active one.
    Activated,
    /// A flow page's message.
    Flow(FlowPageMessage),
}

/// The variant, and a flow message's own `Debug`, which prints no flow.
impl std::fmt::Debug for PageMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready => f.write_str("Ready"),
            Self::Activated => f.write_str("Activated"),
            Self::Flow(message) => write!(f, "Flow({message:?})"),
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    kind: String,
}

impl PageMessage {
    /// What a page of tab `kind` said in `json`, by each page's allowlist:
    /// - a document's page: only `{"kind":"ready"}` or `{"kind":"activated"}`, at most 4 KiB;
    /// - a flow page: those, and the flow page's five messages, at most
    ///   [`MAX_FLOW_MESSAGE`] bytes, with no unknown field and only finite positions;
    /// - a chat: nothing.
    ///
    /// Anything else is `None`, and is dropped.
    pub fn parse(kind: &TabKind, json: &str) -> Option<Self> {
        match kind {
            TabKind::Chat { .. } => None,
            TabKind::Document { .. } => Self::plain(json),
            TabKind::Feature {
                page: FeaturePage::Flow,
                ..
            } => Self::plain(json).or_else(|| Self::flow(json)),
        }
    }

    /// `ready` or `activated`.
    fn plain(json: &str) -> Option<Self> {
        if json.len() > PAGE_MESSAGE_MOST {
            return None;
        }
        let said: Said = serde_json::from_str(json).ok()?;
        match said.kind.as_str() {
            "ready" => Some(Self::Ready),
            "activated" => Some(Self::Activated),
            _ => None,
        }
    }

    fn flow(json: &str) -> Option<Self> {
        if json.len() > MAX_FLOW_MESSAGE {
            return None;
        }
        serde_json::from_str(json).ok().map(Self::Flow)
    }
}

/// What a tab's listener is told: what its page said, or that the page's process ended, after
/// which it is loaded again, or not (`for_good`).
#[derive(Debug, Clone, PartialEq)]
pub enum PageNews {
    Said(PageMessage),
    Ended { for_good: bool },
}

/// Script for live theme pushes: updates `window.__SMITH_THEME__` and notifies the
/// page if it registered `window.__helmsmithApplyTheme`.
pub fn theme_update_script(state: &ThemeState) -> String {
    // ThemeState is plain strings and numbers; serialization cannot fail.
    let json = script_json(state).unwrap_or_else(|_| "null".into());
    format!(
        "window.__SMITH_THEME__={json};if(window.__helmsmithApplyTheme){{window.__helmsmithApplyTheme(window.__SMITH_THEME__);}}"
    )
}

/// Script for pushing a daemon event to an open chat tab: notifies the page if
/// it registered `window.__helmsmithOnEvent`.
pub fn event_push_script(event: &TabEvent) -> String {
    let json = script_json(event).unwrap_or_else(|_| "null".into());
    format!("if(window.__helmsmithOnEvent){{window.__helmsmithOnEvent({json});}}")
}

/// True only for same-document navigation of the app page (query and fragment may
/// differ). For a denied target, the host should run it through [`external_target`]
/// and then `open_external`, but only for user-initiated navigations: a
/// script-initiated redirect must be dropped, since it could carry page data out.
pub fn navigation_allowed(page_url: &str, target: &str) -> bool {
    let (Ok(page), Ok(t)) = (Url::parse(page_url), Url::parse(target)) else {
        return false;
    };
    page.host_str().is_some()
        && t.username().is_empty()
        && t.password().is_none()
        && t.scheme() == page.scheme()
        && t.host_str() == page.host_str()
        && t.port_or_known_default() == page.port_or_known_default()
        && t.path() == page.path()
}

/// A URL that passed [`external_target`]: `http(s)` with a host, no credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalUrl(String);

impl ExternalUrl {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

const MAX_EXTERNAL_LEN: usize = 8 * 1024;

/// The normalized URL for targets that may go to the system browser: `http(s)`
/// with a host, no embedded credentials, at most 8 KiB.
pub fn external_target(target: &str) -> Option<ExternalUrl> {
    if target.len() > MAX_EXTERNAL_LEN {
        return None;
    }
    let u = Url::parse(target).ok()?;
    let ok = matches!(u.scheme(), "http" | "https")
        && u.host_str().is_some_and(|h| !h.is_empty())
        && u.username().is_empty()
        && u.password().is_none();
    ok.then(|| ExternalUrl(u.to_string()))
}

#[derive(Debug, Clone, PartialEq)]
pub enum HostCall {
    Attach,
    Open { spec: TabSpec, boot: PageBoot },
    Close(TabId),
    Show(TabId),
    SetHidden(bool),
    SetBounds(PixelRect),
    PushTheme(ThemeState),
    PushEvent { id: TabId, event: TabEvent },
    OpenExternal(ExternalUrl),
    Shutdown,
}

/// Records every call, for tests of code that drives a [`CenterTabHost`].
/// Recorded `PageBoot`s print with the token redacted.
#[derive(Default)]
pub struct RecordingHost {
    calls: Vec<HostCall>,
    native_hide: bool,
    activated: Option<PageActivated>,
}

impl std::fmt::Debug for RecordingHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordingHost")
            .field("calls", &self.calls)
            .field("native_hide", &self.native_hide)
            .field("activated", &self.activated.is_some())
            .finish()
    }
}

impl RecordingHost {
    /// Builds a recording host that advertises native visibility toggling
    /// ([`CenterTabHost::supports_native_hide`] returns `true`).
    pub fn with_native_hide() -> Self {
        Self {
            native_hide: true,
            ..Self::default()
        }
    }

    /// As tab `id`'s page taking the pointer or the keyboard: whoever the host was given to
    /// tell is told. Not a recorded call.
    pub fn page_activated(&self, id: TabId) {
        if let Some(activated) = &self.activated {
            activated(id);
        }
    }

    pub fn calls(&self) -> &[HostCall] {
        &self.calls
    }

    pub fn opened_ids(&self) -> Vec<TabId> {
        self.calls
            .iter()
            .filter_map(|c| match c {
                HostCall::Open { spec, .. } => Some(spec.id),
                _ => None,
            })
            .collect()
    }
}

impl CenterTabHost for RecordingHost {
    fn attach(&mut self, _window: &dyn HasWindowHandle) -> Result<(), HostError> {
        self.calls.push(HostCall::Attach);
        Ok(())
    }
    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        self.calls.push(HostCall::Open { spec, boot });
        Ok(())
    }
    fn close(&mut self, id: TabId) {
        self.calls.push(HostCall::Close(id));
    }
    fn show(&mut self, id: TabId) {
        self.calls.push(HostCall::Show(id));
    }
    fn set_hidden(&mut self, hidden: bool) {
        self.calls.push(HostCall::SetHidden(hidden));
    }
    fn supports_native_hide(&self) -> bool {
        self.native_hide
    }
    fn set_bounds(&mut self, rect: PixelRect) {
        self.calls.push(HostCall::SetBounds(rect));
    }
    fn push_theme(&mut self, state: &ThemeState) {
        self.calls.push(HostCall::PushTheme(state.clone()));
    }
    fn push_event(&mut self, id: TabId, event: &TabEvent) {
        self.calls.push(HostCall::PushEvent {
            id,
            event: event.clone(),
        });
    }
    fn open_external(&mut self, url: &ExternalUrl) {
        self.calls.push(HostCall::OpenExternal(url.clone()));
    }
    fn shutdown(&mut self) {
        self.calls.push(HostCall::Shutdown);
    }
    fn on_page_activated(&mut self, activated: PageActivated) {
        self.activated = Some(activated);
    }
}
