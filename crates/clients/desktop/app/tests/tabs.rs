//! The tab lifecycle ([`TabManager`]) against a [`RecordingHost`]: the model's
//! effects become host calls, boots carry the current theme and the live
//! connection, a theme change is one push, and a new daemon identity re-opens
//! the tabs. No GPUI.

mod common;

use std::sync::{Arc, Mutex};

use common::ui::{agent, theme_state};
use helmsmith_center_host::{
    CenterTabHost, DocumentContent, ExternalUrl, HostCall, HostError, PageBoot, PixelRect,
    RecordingHost, TabEvent, TabId, TabKind, TabSpec,
};
use helmsmith_desktop_app::app::model::{CenterTab, DocumentId, Effect};
use helmsmith_desktop_app::app::tabs::{
    page_origin_from, TabError, TabManager, DEFAULT_PAGE_ORIGIN,
};
use helmsmith_desktop_app::app::view_models::tab_error_text;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::agent_files::DocumentRef;
use helmsmith_protocol::daemon::DaemonToken;
use helmsmith_protocol::ids::AgentId;
use helmsmith_theme::state::ThemeState;
use helmsmith_theme::tokens::Appearance;
use raw_window_handle::{HandleError, HasWindowHandle, WindowHandle};

const PORT: u16 = 4123;
const TOKEN: &str = "tok-SECRET-first-4123";
const NEW_PORT: u16 = 4999;
const NEW_TOKEN: &str = "tok-SECRET-second-4999";
const ORIGIN: &str = "helmsmith://app";

fn manager() -> TabManager<RecordingHost> {
    TabManager::new(
        RecordingHost::default(),
        ORIGIN.into(),
        theme_state(Appearance::Dark),
    )
}

/// [`TOKEN`] as the manager takes it.
static FIRST: std::sync::LazyLock<DaemonToken> = std::sync::LazyLock::new(|| TOKEN.into());

fn conn() -> Option<(u16, &'static DaemonToken)> {
    Some((PORT, &*FIRST))
}

fn rect(w: f64) -> PixelRect {
    PixelRect {
        x: 10.0,
        y: 20.0,
        w,
        h: 300.0,
        scale: 2.0,
    }
}

fn open(m: &mut TabManager<RecordingHost>, agent: &Agent) {
    m.handle(
        Effect::OpenCenterTab(CenterTab::Chat(agent.id)),
        Some(agent),
        conn(),
        None,
    )
    .expect("the tab opens");
}

fn calls(m: &TabManager<RecordingHost>) -> Vec<HostCall> {
    m.host().calls().to_vec()
}

/// The calls made since `from` calls were recorded.
fn calls_since(m: &TabManager<RecordingHost>, from: usize) -> Vec<HostCall> {
    m.host().calls()[from..].to_vec()
}

fn opened(call: &HostCall) -> (&TabSpec, &PageBoot) {
    match call {
        HostCall::Open { spec, boot } => (spec, boot),
        other => panic!("expected an open, got {other:?}"),
    }
}

fn json(state: &ThemeState) -> String {
    serde_json::to_string(state).unwrap()
}

fn lookup(agents: &[Agent]) -> impl Fn(AgentId) -> Option<Agent> + '_ {
    move |id| agents.iter().find(|a| a.id == id).cloned()
}

#[test]
fn opening_a_tab_opens_then_shows_it_with_the_current_theme_and_connection() {
    let mercury = agent("Mercury");
    let light = theme_state(Appearance::Light);
    let mut m = manager();
    m.set_theme(light.clone());
    assert!(calls(&m).is_empty(), "no tab yet: nothing to push");

    open(&mut m, &mercury);

    let calls = calls(&m);
    assert_eq!(calls.len(), 2, "{calls:?}");
    let (spec, boot) = opened(&calls[0]);
    let id = m
        .tab_id(CenterTab::Chat(mercury.id))
        .expect("the tab is recorded as open");
    assert_eq!(spec.id, id);
    assert_eq!(
        spec.kind,
        TabKind::Chat {
            agent_id: mercury.id.to_string()
        }
    );
    assert_eq!(spec.title, "Mercury");
    assert_eq!(calls[1], HostCall::Show(id));
    assert_eq!(m.shown(), Some(CenterTab::Chat(mercury.id)));

    assert_eq!(boot.page_url(), "helmsmith://app/index.html");
    assert!(!boot.page_url().contains(TOKEN));
    assert!(
        boot.host_script().contains(&json(&light)),
        "the boot carries the light theme set before the open: {}",
        boot.redacted_host_script()
    );
    assert!(!boot
        .host_script()
        .contains(&json(&theme_state(Appearance::Dark))));
    assert!(boot.host_script().contains(TOKEN));
    assert!(boot.host_script().contains(&mercury.id.to_string()));
    assert!(boot
        .redacted_host_script()
        .contains(&format!("http://127.0.0.1:{PORT}")));
    assert!(!format!("{calls:?}").contains(TOKEN), "Debug is redacted");
}

#[test]
fn bounds_known_before_the_first_open_are_applied_right_after_it() {
    let mercury = agent("Mercury");
    let mut m = manager();
    m.on_bounds(rect(800.0));
    assert!(calls(&m).is_empty(), "no tab to position yet");

    open(&mut m, &mercury);
    let id = m.tab_id(CenterTab::Chat(mercury.id)).unwrap();
    let calls = calls(&m);
    assert_eq!(calls.len(), 3, "{calls:?}");
    opened(&calls[0]);
    assert_eq!(calls[1], HostCall::SetBounds(rect(800.0)));
    assert_eq!(calls[2], HostCall::Show(id));

    // With a tab open, a new rectangle goes straight to the host.
    m.on_bounds(rect(900.0));
    assert_eq!(
        m.host().calls().last(),
        Some(&HostCall::SetBounds(rect(900.0)))
    );
}

#[test]
fn a_theme_change_is_one_push_however_many_tabs_are_open() {
    let agents = [agent("Mercury"), agent("Venus"), agent("Earth")];
    let mut m = manager();
    for a in &agents {
        open(&mut m, a);
    }
    let before = calls(&m).len();

    let light = theme_state(Appearance::Light);
    m.set_theme(light.clone());

    assert_eq!(calls_since(&m, before), vec![HostCall::PushTheme(light)]);
}

#[test]
fn a_theme_change_with_no_tab_is_kept_for_the_next_open() {
    let mercury = agent("Mercury");
    let light = theme_state(Appearance::Light);
    let mut m = manager();
    m.set_theme(light.clone());
    assert!(calls(&m).is_empty());

    open(&mut m, &mercury);
    let (_, boot) = opened(&m.host().calls()[0]);
    assert!(boot.host_script().contains(&json(&light)));
    assert_eq!(m.theme(), &light);
}

#[test]
fn opening_without_a_connection_fails_and_calls_no_host() {
    let mercury = agent("Mercury");
    let mut m = manager();
    let err = m
        .handle(
            Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
            Some(&mercury),
            None,
            None,
        )
        .unwrap_err();
    assert!(matches!(err, TabError::NotConnected), "{err:?}");
    assert_eq!(err.to_string(), "not connected to the daemon");
    assert!(calls(&m).is_empty());
    assert_eq!(m.tab_id(CenterTab::Chat(mercury.id)), None);
    assert_eq!(m.shown(), None);
}

#[test]
fn opening_an_unknown_agent_fails_and_calls_no_host() {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let mut m = manager();
    let err = m
        .handle(
            Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
            None,
            conn(),
            None,
        )
        .unwrap_err();
    assert!(matches!(err, TabError::UnknownAgent), "{err:?}");
    // An agent that is not the one asked for is no agent at all.
    let err = m
        .handle(
            Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
            Some(&venus),
            conn(),
            None,
        )
        .unwrap_err();
    assert!(matches!(err, TabError::UnknownAgent), "{err:?}");
    assert!(calls(&m).is_empty());
}

#[test]
fn an_empty_token_is_a_host_error_with_no_host_call() {
    let mercury = agent("Mercury");
    let mut m = manager();
    let err = m
        .handle(
            Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
            Some(&mercury),
            Some((PORT, &"".into())),
            None,
        )
        .unwrap_err();
    assert!(
        matches!(err, TabError::Host(HostError::EmptyBootValue)),
        "{err:?}"
    );
    assert!(calls(&m).is_empty());
}

#[test]
fn focus_shows_an_open_tab_and_ignores_one_that_is_not_open() {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let mut m = manager();
    open(&mut m, &mercury);
    open(&mut m, &venus);
    let before = calls(&m).len();

    m.handle(
        Effect::FocusCenterTab(CenterTab::Chat(mercury.id)),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        calls_since(&m, before),
        vec![HostCall::Show(
            m.tab_id(CenterTab::Chat(mercury.id)).unwrap()
        )]
    );
    assert_eq!(m.shown(), Some(CenterTab::Chat(mercury.id)));

    let earth = agent("Earth");
    m.handle(
        Effect::FocusCenterTab(CenterTab::Chat(earth.id)),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(calls(&m).len(), before + 1, "a tab never opened: no call");
    assert_eq!(m.shown(), Some(CenterTab::Chat(mercury.id)));
}

#[test]
fn closing_forgets_the_tab_and_a_reopen_gets_a_new_id() {
    let mercury = agent("Mercury");
    let mut m = manager();
    open(&mut m, &mercury);
    let first = m.tab_id(CenterTab::Chat(mercury.id)).unwrap();

    m.handle(
        Effect::CloseCenterTab(CenterTab::Chat(mercury.id)),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(m.host().calls().last(), Some(&HostCall::Close(first)));
    assert_eq!(m.tab_id(CenterTab::Chat(mercury.id)), None);
    assert_eq!(m.shown(), None, "the last tab closed: none is visible");
    assert!(m.open_tabs().is_empty());

    // Closing again, or a tab never opened, calls nothing.
    let before = calls(&m).len();
    m.handle(
        Effect::CloseCenterTab(CenterTab::Chat(mercury.id)),
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(calls(&m).len(), before);

    open(&mut m, &mercury);
    let second = m.tab_id(CenterTab::Chat(mercury.id)).unwrap();
    assert_ne!(second, first, "a TabId is never reused");
}

#[test]
fn ids_are_distinct_per_tab() {
    let agents = [agent("Mercury"), agent("Venus"), agent("Earth")];
    let mut m = manager();
    for a in &agents {
        open(&mut m, a);
    }
    let mut ids: Vec<TabId> = agents
        .iter()
        .map(|a| m.tab_id(CenterTab::Chat(a.id)).unwrap())
        .collect();
    ids.dedup();
    assert_eq!(ids.len(), 3);
    assert_eq!(m.host().opened_ids(), ids);
    assert_eq!(
        m.open_tabs(),
        agents
            .iter()
            .map(|a| CenterTab::Chat(a.id))
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_accent_update_calls_no_host() {
    let mercury = agent("Mercury");
    let mut m = manager();
    open(&mut m, &mercury);
    let before = calls(&m).len();
    m.handle(
        Effect::UpdateTabAccent(mercury.id),
        Some(&mercury),
        conn(),
        None,
    )
    .unwrap();
    assert_eq!(calls(&m).len(), before);
}

#[test]
fn an_already_open_tab_is_shown_not_opened_twice() {
    let mercury = agent("Mercury");
    let mut m = manager();
    open(&mut m, &mercury);
    let id = m.tab_id(CenterTab::Chat(mercury.id)).unwrap();
    let before = calls(&m).len();
    open(&mut m, &mercury);
    assert_eq!(calls_since(&m, before), vec![HostCall::Show(id)]);
}

#[test]
fn a_new_token_reopens_every_tab_with_it_and_reshows_the_shown_one() {
    let agents = vec![agent("Mercury"), agent("Venus"), agent("Earth")];
    let mut m = manager();
    m.on_bounds(rect(800.0));
    for a in &agents {
        open(&mut m, a);
    }
    m.handle(
        Effect::FocusCenterTab(CenterTab::Chat(agents[1].id)),
        None,
        None,
        None,
    )
    .unwrap();
    let old: Vec<TabId> = agents
        .iter()
        .map(|a| m.tab_id(CenterTab::Chat(a.id)).unwrap())
        .collect();
    let before = calls(&m).len();

    let failed = m.on_connection(Some((NEW_PORT, &NEW_TOKEN.into())), &lookup(&agents));
    assert!(failed.is_empty(), "{failed:?}");

    let new: Vec<TabId> = agents
        .iter()
        .map(|a| m.tab_id(CenterTab::Chat(a.id)).unwrap())
        .collect();
    let calls = calls_since(&m, before);
    assert_eq!(calls.len(), 10, "{calls:?}");
    // Per tab: the new view first (hidden, positioned), then the old one
    // closes, so the old page stays on screen until the new one exists.
    for (ix, a) in agents.iter().enumerate() {
        let (spec, boot) = opened(&calls[ix * 3]);
        assert_eq!(spec.id, new[ix]);
        assert_ne!(new[ix], old[ix], "a re-opened tab gets a fresh id");
        assert_eq!(spec.title, a.name);
        assert!(boot.host_script().contains(NEW_TOKEN));
        assert!(
            !boot.host_script().contains(TOKEN),
            "the stale token is gone"
        );
        assert!(boot
            .redacted_host_script()
            .contains(&format!("http://127.0.0.1:{NEW_PORT}")));
        assert_eq!(calls[ix * 3 + 1], HostCall::SetBounds(rect(800.0)));
        assert_eq!(calls[ix * 3 + 2], HostCall::Close(old[ix]));
    }
    assert_eq!(calls[9], HostCall::Show(new[1]), "Venus is shown again");
    assert_eq!(m.shown(), Some(CenterTab::Chat(agents[1].id)));
    assert_eq!(
        m.open_tabs(),
        agents
            .iter()
            .map(|a| CenterTab::Chat(a.id))
            .collect::<Vec<_>>(),
        "the order is kept"
    );
    assert!(!format!("{calls:?}").contains(NEW_TOKEN));

    // The same identity again: nothing to do.
    let after = m.host().calls().len();
    assert!(m
        .on_connection(Some((NEW_PORT, &NEW_TOKEN.into())), &lookup(&agents))
        .is_empty());
    assert_eq!(m.host().calls().len(), after);
}

#[test]
fn a_new_port_alone_reopens_the_tabs() {
    let mercury = agent("Mercury");
    let agents = vec![mercury.clone()];
    let mut m = manager();
    open(&mut m, &mercury);
    let old = m.tab_id(CenterTab::Chat(mercury.id)).unwrap();
    let before = calls(&m).len();

    assert!(m
        .on_connection(Some((NEW_PORT, &TOKEN.into())), &lookup(&agents))
        .is_empty());
    let new = m.tab_id(CenterTab::Chat(mercury.id)).unwrap();
    let calls = calls_since(&m, before);
    assert_eq!(calls.len(), 3, "{calls:?}");
    let (_, boot) = opened(&calls[0]);
    assert!(boot
        .redacted_host_script()
        .contains(&format!("http://127.0.0.1:{NEW_PORT}")));
    assert_eq!(calls[1], HostCall::Close(old), "after the new view");
    assert_eq!(calls[2], HostCall::Show(new));
}

#[test]
fn the_same_connection_or_none_changes_nothing() {
    let mercury = agent("Mercury");
    let agents = vec![mercury.clone()];
    let mut m = manager();
    open(&mut m, &mercury);
    let id = m.tab_id(CenterTab::Chat(mercury.id)).unwrap();
    let before = calls(&m).len();

    assert!(m.on_connection(conn(), &lookup(&agents)).is_empty());
    assert!(m.on_connection(None, &lookup(&agents)).is_empty());
    assert_eq!(calls(&m).len(), before);
    assert_eq!(m.tab_id(CenterTab::Chat(mercury.id)), Some(id));
}

#[test]
fn a_new_connection_with_no_tab_calls_nothing() {
    let mut m = manager();
    assert!(m
        .on_connection(Some((NEW_PORT, &NEW_TOKEN.into())), &|_| None)
        .is_empty());
    assert!(calls(&m).is_empty());
}

#[test]
fn a_tab_whose_agent_is_gone_is_closed_and_reported_on_reconnect() {
    let (mercury, venus) = (agent("Mercury"), agent("Venus"));
    let mut m = manager();
    open(&mut m, &mercury);
    open(&mut m, &venus);
    let old_venus = m.tab_id(CenterTab::Chat(venus.id)).unwrap();
    let before = calls(&m).len();

    // Only Mercury is still known.
    let known = vec![mercury.clone()];
    let failed = m.on_connection(Some((NEW_PORT, &NEW_TOKEN.into())), &lookup(&known));
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].0, CenterTab::Chat(venus.id));
    assert!(matches!(failed[0].1, TabError::UnknownAgent));
    assert_eq!(m.tab_id(CenterTab::Chat(venus.id)), None);
    assert_eq!(m.open_tabs(), vec![CenterTab::Chat(mercury.id)]);
    let calls = calls_since(&m, before);
    assert!(calls.contains(&HostCall::Close(old_venus)));
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, HostCall::Open { .. }))
            .count(),
        1,
        "only Mercury is re-opened: {calls:?}"
    );
    // Venus was shown and is gone: nothing is re-shown in its place (the
    // shell's model picks the next tab).
    assert_eq!(m.shown(), None);
}

#[test]
fn open_external_forwards_only_web_targets() {
    let mut m = manager();
    assert!(m.open_external("https://example.com/docs?q=1"));
    assert!(!m.open_external("javascript:alert(1)"));
    assert!(!m.open_external("file:///etc/passwd"));
    assert!(!m.open_external("data:text/html,hi"));
    let calls = calls(&m);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(matches!(
        &calls[0],
        HostCall::OpenExternal(url) if url.as_str() == "https://example.com/docs?q=1"
    ));
}

/// A host whose `open` fails; everything else is recorded.
#[derive(Default)]
struct FailingHost(RecordingHost);

impl CenterTabHost for FailingHost {
    fn attach(&mut self, window: &dyn HasWindowHandle) -> Result<(), HostError> {
        self.0.attach(window)
    }
    fn open(&mut self, _: TabSpec, _: PageBoot) -> Result<(), HostError> {
        Err(HostError::Engine("the engine is down".into()))
    }
    fn close(&mut self, id: TabId) {
        self.0.close(id)
    }
    fn show(&mut self, id: TabId) {
        self.0.show(id)
    }
    fn set_bounds(&mut self, rect: PixelRect) {
        self.0.set_bounds(rect)
    }
    fn push_theme(&mut self, state: &ThemeState) {
        self.0.push_theme(state)
    }
    fn open_external(&mut self, url: &ExternalUrl) {
        self.0.open_external(url)
    }
}

#[test]
fn a_host_open_error_is_returned_and_the_tab_is_not_recorded() {
    let mercury = agent("Mercury");
    let mut m = TabManager::new(
        FailingHost::default(),
        ORIGIN.into(),
        theme_state(Appearance::Dark),
    );
    m.on_bounds(rect(800.0));
    let err = m
        .handle(
            Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
            Some(&mercury),
            conn(),
            None,
        )
        .unwrap_err();
    assert!(
        matches!(&err, TabError::Host(HostError::Engine(text)) if text == "the engine is down"),
        "{err:?}"
    );
    assert_eq!(m.tab_id(CenterTab::Chat(mercury.id)), None);
    assert_eq!(m.shown(), None);
    // No show, no bounds and no theme push for a tab that never opened.
    m.set_theme(theme_state(Appearance::Light));
    assert!(m.host().0.calls().is_empty(), "{:?}", m.host().0.calls());
}

#[test]
fn an_invalid_page_origin_fails_every_open() {
    let mercury = agent("Mercury");
    let mut m = TabManager::new(
        RecordingHost::default(),
        "file:///tmp/web".into(),
        theme_state(Appearance::Dark),
    );
    let err = m
        .handle(
            Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
            Some(&mercury),
            conn(),
            None,
        )
        .unwrap_err();
    assert!(
        matches!(err, TabError::Host(HostError::InvalidOrigin)),
        "{err:?}"
    );
    assert!(calls(&m).is_empty());
}

#[test]
fn the_dev_origin_is_used_for_the_page_url() {
    let mercury = agent("Mercury");
    let mut m = TabManager::new(
        RecordingHost::default(),
        "http://localhost:5173".into(),
        theme_state(Appearance::Dark),
    );
    open(&mut m, &mercury);
    let (_, boot) = opened(&m.host().calls()[0]);
    assert_eq!(boot.page_url(), "http://localhost:5173/index.html");
}

#[test]
fn a_debug_build_takes_the_page_origin_from_the_environment_value() {
    assert_eq!(DEFAULT_PAGE_ORIGIN, "helmsmith://app");
    let dev = |value| page_origin_from(value, true);
    assert_eq!(dev(None), DEFAULT_PAGE_ORIGIN);
    assert_eq!(dev(Some("")), DEFAULT_PAGE_ORIGIN);
    assert_eq!(dev(Some("  ")), DEFAULT_PAGE_ORIGIN);
    assert_eq!(
        dev(Some(" http://localhost:5173 ")),
        "http://localhost:5173"
    );
    // An invalid value is kept as given: opening reports it.
    assert_eq!(dev(Some("file:///x")), "file:///x");
}

#[test]
fn a_release_build_always_loads_the_product_origin_and_warns_once_when_set() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        assert_eq!(page_origin_from(None, false), DEFAULT_PAGE_ORIGIN);
        assert_eq!(page_origin_from(Some("  "), false), DEFAULT_PAGE_ORIGIN);
        assert_eq!(
            page_origin_from(Some("http://localhost:5173"), false),
            DEFAULT_PAGE_ORIGIN
        );
    });
    let log = captured.text();
    let warnings: Vec<&str> = log.lines().filter(|line| line.contains("WARN")).collect();
    assert_eq!(warnings.len(), 1, "{log}");
    assert!(warnings[0].contains("HELMSMITH_WEB_ORIGIN"), "{log}");
}

struct NoWindow;

impl HasWindowHandle for NoWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

#[test]
fn attach_goes_to_the_host() {
    let mut m = manager();
    m.attach(&NoWindow).unwrap();
    assert_eq!(calls(&m), vec![HostCall::Attach]);
}

/// A host that refuses every page with an error naming what it was given
/// (the page and the redacted script, never the token).
struct RefusingHost;

impl CenterTabHost for RefusingHost {
    fn attach(&mut self, _: &dyn HasWindowHandle) -> Result<(), HostError> {
        Ok(())
    }
    fn open(&mut self, spec: TabSpec, boot: PageBoot) -> Result<(), HostError> {
        Err(HostError::Engine(format!(
            "cannot load {} for {:?}: {boot:?}",
            boot.page_url(),
            spec.title
        )))
    }
    fn close(&mut self, _: TabId) {}
    fn show(&mut self, _: TabId) {}
    fn set_bounds(&mut self, _: PixelRect) {}
    fn push_theme(&mut self, _: &ThemeState) {}
    fn open_external(&mut self, _: &ExternalUrl) {}
}

#[test]
fn errors_never_carry_the_token() {
    let mercury = agent("Mercury");
    let theme = theme_state(Appearance::Dark);
    let open = |m: &mut TabManager<RecordingHost>, agent: Option<&Agent>, conn| {
        m.handle(
            Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
            agent,
            conn,
            None,
        )
        .expect_err("the open fails")
    };
    let given = conn();
    let mut errors = vec![
        // The open was given the token each time.
        open(&mut manager(), None, given),
        open(&mut manager(), Some(&agent("Venus")), given),
        open(&mut manager(), Some(&mercury), Some((0, &*FIRST))),
        open(&mut manager(), Some(&mercury), None),
    ];
    let mut invalid = TabManager::new(RecordingHost::default(), "file:///x".into(), theme.clone());
    errors.push(open(&mut invalid, Some(&mercury), given));
    let mut refusing = TabManager::new(RefusingHost, ORIGIN.into(), theme.clone());
    errors.push(
        refusing
            .handle(
                Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
                Some(&mercury),
                given,
                None,
            )
            .unwrap_err(),
    );
    // A re-open for a new daemon whose agent is gone.
    let mut reopened = manager();
    reopened
        .handle(
            Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
            Some(&mercury),
            given,
            None,
        )
        .unwrap();
    let failed = reopened.on_connection(Some((NEW_PORT, &NEW_TOKEN.into())), &|_| None);
    errors.extend(failed.into_iter().map(|(_, error)| error));

    let kinds: Vec<String> = errors.iter().map(|e| format!("{e:?}")).collect();
    assert!(
        matches!(
            errors.as_slice(),
            [
                TabError::UnknownAgent,
                TabError::UnknownAgent,
                TabError::Host(HostError::InvalidPort),
                TabError::NotConnected,
                TabError::Host(HostError::InvalidOrigin),
                TabError::Host(HostError::Engine(_)),
                TabError::UnknownAgent,
            ]
        ),
        "{kinds:?}"
    );
    for err in &errors {
        for token in [TOKEN, NEW_TOKEN] {
            assert!(!err.to_string().contains(token), "{err}");
            assert!(!format!("{err:?}").contains(token), "{err:?}");
            assert!(!tab_error_text(err).contains(token));
        }
    }
}

/// Collects formatted `tracing` output.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

#[test]
fn setting_the_theme_already_in_effect_pushes_nothing() {
    let mercury = agent("Mercury");
    let mut m = manager();
    open(&mut m, &mercury);
    let before = calls(&m).len();
    m.set_theme(theme_state(Appearance::Dark));
    assert_eq!(calls(&m).len(), before, "unchanged: no push");
    let light = theme_state(Appearance::Light);
    m.set_theme(light.clone());
    m.set_theme(light.clone());
    assert_eq!(calls_since(&m, before), vec![HostCall::PushTheme(light)]);
}

#[test]
fn shutdown_reaches_the_host_once_and_nothing_follows_it() {
    let mercury = agent("Mercury");
    let mut m = manager();
    open(&mut m, &mercury);
    m.shutdown();
    m.shutdown();
    let before = calls(&m).len();
    assert_eq!(calls(&m).last(), Some(&HostCall::Shutdown));
    assert_eq!(
        calls(&m)
            .iter()
            .filter(|call| **call == HostCall::Shutdown)
            .count(),
        1
    );
    m.on_bounds(rect(500.0));
    m.set_theme(theme_state(Appearance::Light));
    assert!(m
        .handle(
            Effect::OpenCenterTab(CenterTab::Chat(mercury.id)),
            Some(&mercury),
            conn(),
            None
        )
        .is_err());
    assert_eq!(calls(&m).len(), before, "no call after the shutdown");
}

/// The file `src/login.rs`.
fn login() -> DocumentRef {
    DocumentRef::File {
        path: "src/login.rs".into(),
    }
}

/// Document tab `id` of `agent`.
fn document_tab(agent: &Agent, id: u64) -> CenterTab {
    CenterTab::Document {
        agent: agent.id,
        id: DocumentId(id),
    }
}

/// Opens document tab `id` of `agent`, showing [`login`].
fn open_document(m: &mut TabManager<RecordingHost>, agent: &Agent, id: u64) {
    let opened = m.handle(
        Effect::OpenCenterTab(document_tab(agent, id)),
        Some(agent),
        conn(),
        Some(&login()),
    );
    if let Err(e) = opened {
        panic!("the document did not open: {e}");
    }
}

#[test]
fn a_document_opens_the_document_page() {
    let mercury = agent("Mercury");
    let mut m = manager();
    open_document(&mut m, &mercury, 1);
    let calls = calls(&m);
    let (spec, boot) = opened(&calls[0]);
    assert_eq!(
        spec.kind,
        TabKind::Document {
            agent_id: mercury.id.to_string(),
            document: login(),
        }
    );
    assert_eq!(spec.title, "login.rs");
    assert!(boot.page_url().ends_with("document.html"));
    assert_eq!(calls[1], HostCall::Show(spec.id));
}

#[test]
fn a_document_tab_with_no_document_is_not_opened() {
    let mercury = agent("Mercury");
    let mut m = manager();
    let opened = m.handle(
        Effect::OpenCenterTab(document_tab(&mercury, 1)),
        Some(&mercury),
        conn(),
        None,
    );
    assert!(opened.is_err());
    assert!(calls(&m).is_empty());
}

#[test]
fn a_reconnect_keeps_document_pages() {
    let mercury = agent("Mercury");
    let mut m = manager();
    open(&mut m, &mercury);
    open_document(&mut m, &mercury, 1);
    let document = m.tab_id(document_tab(&mercury, 1)).unwrap();
    let chat = m.tab_id(CenterTab::Chat(mercury.id)).unwrap();
    let before = calls(&m).len();

    let known = vec![mercury.clone()];
    let failed = m.on_connection(Some((NEW_PORT, &NEW_TOKEN.into())), &lookup(&known));

    assert!(failed.is_empty());
    let calls = calls_since(&m, before);
    let opens: Vec<&TabKind> = calls
        .iter()
        .filter_map(|call| match call {
            HostCall::Open { spec, .. } => Some(&spec.kind),
            _ => None,
        })
        .collect();
    assert_eq!(
        opens,
        [&TabKind::Chat {
            agent_id: mercury.id.to_string()
        }]
    );
    assert!(calls.contains(&HostCall::Close(chat)));
    assert!(!calls.contains(&HostCall::Close(document)));
    assert_eq!(m.tab_id(document_tab(&mercury, 1)), Some(document));
}

#[test]
fn a_document_s_content_reaches_its_page_only() {
    let mercury = agent("Mercury");
    let mut m = manager();
    open(&mut m, &mercury);
    open_document(&mut m, &mercury, 1);
    let document = m.tab_id(document_tab(&mercury, 1)).unwrap();
    let before = calls(&m).len();
    let content = DocumentContent::Failed {
        message: "It could not be read.".into(),
    };
    m.push_event(
        document_tab(&mercury, 1),
        &TabEvent::Document(content.clone()),
    );
    assert_eq!(
        calls_since(&m, before),
        [HostCall::PushEvent {
            id: document,
            event: TabEvent::Document(content),
        }]
    );
}

/// A page a feature opens is no tab: it boots with no port, token or agent, gets the theme,
/// keeps its page over a new daemon, is told what it is sent, and closes alone.
#[test]
fn a_feature_s_page_is_kept_beside_the_tabs() {
    use helmsmith_center_host::FeaturePage;
    let mut m = manager();
    let kind = m
        .open_page(FeaturePage::Flow)
        .unwrap_or_else(|e| panic!("the page opens: {e}"));
    let other = m
        .open_page(FeaturePage::Flow)
        .unwrap_or_else(|e| panic!("a second page opens: {e}"));
    assert_ne!(kind, other, "two pages of one thing have two keys");
    let calls = calls(&m);
    let (spec, boot) = opened(&calls[0]);
    assert_eq!(spec.kind, kind);
    assert_eq!(boot.page_url(), "helmsmith://app/flow.html");
    assert_eq!((boot.daemon_port(), boot.token()), (None, None));
    let Some(id) = m.page_id(&kind) else {
        panic!("the page is open");
    };
    assert_eq!(m.tab_for(id), None, "no center tab");
    assert!(m.open_tabs().is_empty());

    let light = theme_state(Appearance::Light);
    let before = calls.len();
    m.set_theme(light.clone());
    assert_eq!(calls_since(&m, before), [HostCall::PushTheme(light)]);

    let mercury = agent("Mercury");
    let before = calls_since(&m, 0).len();
    let failed = m.on_connection(Some((NEW_PORT, &NEW_TOKEN.into())), &|_| {
        Some(mercury.clone())
    });
    assert!(failed.is_empty());
    assert_eq!(
        calls_since(&m, before),
        [],
        "a new daemon leaves the pages be"
    );

    let event =
        TabEvent::Flow(helmsmith_protocol::flow_page::FlowPageEvent::Ask { round: 1, ask: 2 });
    m.send_to_page(&kind, &event);
    m.close_page(&other);
    m.close_page(&other);
    m.send_to_page(&other, &event);
    let other_id = TabId(id.0 + 1);
    assert_eq!(
        calls_since(&m, before),
        [HostCall::PushEvent { id, event }, HostCall::Close(other_id)],
        "told once, closed once, a closed page told nothing"
    );
    assert_eq!(m.open_pages(), [kind]);

    m.shutdown();
    assert!(m.open_pages().is_empty(), "forgotten at shutdown");
}
