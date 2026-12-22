//! What a page per document tab keeps: which tabs are built, what each was last given, and
//! what each shows. Plain code over recording pages: no window and no web view.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use helmsmith_center_host::{
    event_push_script, feature_boot, page_boot, theme_update_script, FeaturePage, PageBoot,
    PageMessage, PageNews, TabEvent, TabId, TabKind, TabSpec,
};
use helmsmith_protocol::agent_files::{DocumentContent, DocumentRef};
use helmsmith_protocol::flow_page::{FlowPageEvent, FlowPageMessage};
use helmsmith_theme::state::ThemeState;
use helmsmith_theme::tokens::Appearance;
use helmsmith_web_host::tabs::{
    page_url_allowed, PageListener, Shown, TabPage, Tabs, FAILED_TEXT, FLOW_FAILED_TEXT,
};

/// A page that records the scripts it is given, the times it is loaded again, and its zooms.
#[derive(Default)]
struct RecordingPage {
    scripts: RefCell<Vec<String>>,
    reloads: Cell<usize>,
    zooms: RefCell<Vec<f64>>,
}

impl RecordingPage {
    fn scripts(&self) -> Vec<String> {
        self.scripts.borrow().clone()
    }
}

impl TabPage for RecordingPage {
    fn eval(&self, js: &str) {
        self.scripts.borrow_mut().push(js.to_owned());
    }

    fn reload(&self) {
        self.reloads.set(self.reloads.get() + 1);
    }

    fn zoom(&self, scale: f64) {
        self.zooms.borrow_mut().push(scale);
    }
}

fn doc_kind(path: &str) -> TabKind {
    TabKind::Document {
        agent_id: "agent-1".into(),
        document: DocumentRef::File { path: path.into() },
    }
}

fn doc_spec(n: u64, path: &str) -> TabSpec {
    TabSpec {
        id: TabId(n),
        kind: doc_kind(path),
        title: "a title".into(),
    }
}

fn chat_spec(n: u64) -> TabSpec {
    TabSpec {
        id: TabId(n),
        kind: TabKind::Chat {
            agent_id: "agent-1".into(),
        },
        title: "Chat".into(),
    }
}

fn boot_of(spec: &TabSpec) -> PageBoot {
    page_boot(
        spec,
        4000,
        "tok",
        &theme(Appearance::Dark),
        "helmsmith://app",
    )
    .unwrap_or_else(|e| panic!("no boot: {e}"))
}

fn theme(appearance: Appearance) -> ThemeState {
    ThemeState {
        theme: "smith-dark".into(),
        appearance,
        text_scale: 1.0,
        font: "system".into(),
    }
}

fn doc_event(message: &str) -> TabEvent {
    TabEvent::Document(DocumentContent::Failed {
        message: message.into(),
    })
}

/// Tabs holding document tab `n` of `path`, queued, taken and built with `page`.
fn built(tabs: &mut Tabs<RecordingPage>, n: u64, path: &str) -> Rc<RecordingPage> {
    let spec = doc_spec(n, path);
    let boot = boot_of(&spec);
    tabs.queue(spec, boot)
        .unwrap_or_else(|e| panic!("not queued: {e}"));
    let pending = tabs.take_pending();
    assert_eq!(pending.len(), 1);
    let page = Rc::new(RecordingPage::default());
    tabs.insert(TabId(n), doc_kind(path), page.clone());
    page
}

#[test]
fn a_document_tab_is_built_once_and_found_by_its_kind() {
    let mut tabs = Tabs::new(false);
    let spec = doc_spec(1, "src/login.rs");
    tabs.queue(spec.clone(), boot_of(&spec)).unwrap();
    // Pushed before the page is built: kept until it is ready.
    tabs.push_event(TabId(1), &doc_event("a"));
    let pending = tabs.take_pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].0.id, TabId(1));
    assert!(tabs.take_pending().is_empty(), "built once");
    let page = Rc::new(RecordingPage::default());
    tabs.insert(TabId(1), doc_kind("src/login.rs"), page.clone());
    assert!(matches!(
        tabs.shown(&doc_kind("src/login.rs")),
        Some(Shown::Page(shown)) if Rc::ptr_eq(&shown, &page)
    ));
    assert!(tabs.shown(&doc_kind("src/other.rs")).is_none());
    assert!(page.scripts().is_empty(), "nothing before it is ready");
    tabs.ready(TabId(1));
    assert_eq!(page.scripts(), [event_push_script(&doc_event("a"))]);
}

#[test]
fn a_chat_tab_builds_no_page() {
    let mut tabs: Tabs<RecordingPage> = Tabs::new(false);
    let spec = chat_spec(3);
    tabs.queue(spec.clone(), boot_of(&spec)).unwrap();
    assert!(tabs.take_pending().is_empty());
    assert!(tabs.shown(&spec.kind).is_none());
}

#[test]
fn opening_the_same_tab_twice_is_refused() {
    let mut tabs: Tabs<RecordingPage> = Tabs::new(false);
    let spec = doc_spec(1, "a.rs");
    tabs.queue(spec.clone(), boot_of(&spec)).unwrap();
    assert!(tabs.queue(spec.clone(), boot_of(&spec)).is_err(), "pending");
    tabs.take_pending();
    tabs.insert(
        TabId(1),
        doc_kind("a.rs"),
        Rc::new(RecordingPage::default()),
    );
    assert!(tabs.queue(spec.clone(), boot_of(&spec)).is_err(), "open");
}

#[test]
fn closing_a_tab_drops_its_page() {
    let mut tabs = Tabs::new(false);
    let page = built(&mut tabs, 1, "a.rs");
    assert_eq!(Rc::strong_count(&page), 2);
    tabs.close(TabId(1));
    assert_eq!(Rc::strong_count(&page), 1);
    assert!(tabs.shown(&doc_kind("a.rs")).is_none());
    // A pending tab closed before it was built is never built.
    let spec = doc_spec(2, "b.rs");
    tabs.queue(spec.clone(), boot_of(&spec)).unwrap();
    tabs.close(TabId(2));
    assert!(tabs.take_pending().is_empty());
}

#[test]
fn a_document_waits_for_ready_and_comes_back_after_a_reload() {
    let mut tabs = Tabs::new(false);
    let page = built(&mut tabs, 1, "a.rs");
    let dark = theme(Appearance::Dark);
    tabs.push_theme(&dark);
    tabs.push_event(TabId(1), &doc_event("a"));
    assert!(page.scripts().is_empty());
    tabs.ready(TabId(1));
    let both = [
        theme_update_script(&dark),
        event_push_script(&doc_event("a")),
    ];
    assert_eq!(page.scripts(), both);
    // Its process ended once: loaded again, then given both again once it is ready.
    let _ = tabs.ended(TabId(1));
    assert_eq!(page.reloads.get(), 1);
    tabs.page_loading(TabId(1));
    tabs.push_event(TabId(1), &doc_event("b"));
    assert_eq!(page.scripts().len(), 2, "nothing while it loads");
    tabs.ready(TabId(1));
    assert_eq!(
        page.scripts()[2..],
        [
            theme_update_script(&dark),
            event_push_script(&doc_event("b"))
        ]
    );
}

#[test]
fn a_document_pushed_to_a_tab_not_built_yet_is_kept() {
    let mut tabs = Tabs::new(false);
    let spec = doc_spec(1, "a.rs");
    tabs.queue(spec.clone(), boot_of(&spec)).unwrap();
    tabs.push_event(TabId(1), &doc_event("old"));
    tabs.push_event(TabId(1), &doc_event("new"));
    tabs.take_pending();
    let page = Rc::new(RecordingPage::default());
    tabs.insert(TabId(1), doc_kind("a.rs"), page.clone());
    tabs.ready(TabId(1));
    assert_eq!(page.scripts(), [event_push_script(&doc_event("new"))]);
}

#[test]
fn a_theme_reaches_every_ready_page_and_a_later_one() {
    let mut tabs = Tabs::new(false);
    let (p1, p2, p3) = (
        built(&mut tabs, 1, "a.rs"),
        built(&mut tabs, 2, "b.rs"),
        built(&mut tabs, 3, "c.rs"),
    );
    tabs.ready(TabId(1));
    tabs.ready(TabId(2));
    let dark = theme(Appearance::Dark);
    tabs.push_theme(&dark);
    let script = theme_update_script(&dark);
    assert_eq!(
        (p1.scripts(), p2.scripts(), p3.scripts()),
        (vec![script.clone()], vec![script.clone()], vec![])
    );
    tabs.ready(TabId(3));
    assert_eq!(p3.scripts(), [script]);
}

#[test]
fn an_event_goes_only_to_its_tab() {
    let mut tabs = Tabs::new(false);
    let (p1, p2) = (built(&mut tabs, 1, "a.rs"), built(&mut tabs, 2, "b.rs"));
    tabs.ready(TabId(1));
    tabs.ready(TabId(2));
    tabs.push_event(TabId(2), &doc_event("b"));
    assert_eq!(
        (p1.scripts(), p2.scripts()),
        (vec![], vec![event_push_script(&doc_event("b"))])
    );
}

#[test]
fn a_page_that_crashes_twice_shows_the_error() {
    let mut tabs = Tabs::new(false);
    let page = built(&mut tabs, 1, "a.rs");
    tabs.ready(TabId(1));
    let _ = tabs.ended(TabId(1));
    assert!(matches!(
        tabs.shown(&doc_kind("a.rs")),
        Some(Shown::Page(_))
    ));
    let _ = tabs.ended(TabId(1));
    assert_eq!(page.reloads.get(), 1, "no second reload");
    assert!(matches!(
        tabs.shown(&doc_kind("a.rs")),
        Some(Shown::Failed(FAILED_TEXT))
    ));
}

#[test]
fn a_tab_whose_page_was_not_built_shows_the_error() {
    let mut tabs: Tabs<RecordingPage> = Tabs::new(false);
    let spec = doc_spec(1, "a.rs");
    tabs.queue(spec.clone(), boot_of(&spec)).unwrap();
    tabs.take_pending();
    tabs.not_built(TabId(1), doc_kind("a.rs"));
    assert!(matches!(
        tabs.shown(&doc_kind("a.rs")),
        Some(Shown::Failed(FAILED_TEXT))
    ));
}

#[test]
fn a_crash_or_a_ready_page_asks_for_a_redraw() {
    let mut tabs = Tabs::new(false);
    built(&mut tabs, 1, "a.rs");
    assert!(tabs.take_redraw());
    assert!(!tabs.take_redraw());
    tabs.ready(TabId(1));
    assert!(tabs.take_redraw());
    let _ = tabs.ended(TabId(1));
    assert!(tabs.take_redraw());
    let _ = tabs.ended(TabId(1));
    assert!(tabs.take_redraw());
    assert!(matches!(
        tabs.shown(&doc_kind("a.rs")),
        Some(Shown::Failed(FAILED_TEXT))
    ));
    tabs.push_theme(&theme(Appearance::Dark));
    assert!(!tabs.take_redraw());
}

#[test]
fn clearing_drops_every_page() {
    let mut tabs = Tabs::new(false);
    let page = built(&mut tabs, 1, "a.rs");
    tabs.clear();
    assert_eq!(Rc::strong_count(&page), 1);
}

#[test]
fn navigation_stays_on_the_page() {
    let page = "helmsmith://app/document.html";
    assert!(helmsmith_center_host::navigation_allowed(
        page,
        "helmsmith://app/document.html#x"
    ));
    for target in [
        "helmsmith://app/index.html",
        "helmsmith://evil/document.html",
        "https://example.com/",
        "javascript:alert(1)",
        "about:blank",
    ] {
        assert!(
            !helmsmith_center_host::navigation_allowed(page, target),
            "{target}"
        );
    }
}

#[test]
fn a_release_build_loads_only_the_app_scheme() {
    let ours = "helmsmith://app/document.html";
    let dev = [
        "http://localhost:5173/document.html",
        "http://127.0.0.1:5173/document.html",
    ];
    assert!(page_url_allowed(ours, false));
    assert!(page_url_allowed(ours, true));
    for url in dev {
        assert!(!page_url_allowed(url, false), "{url}");
        assert!(page_url_allowed(url, true), "{url}");
    }
    for url in [
        "https://example.com/document.html",
        "http://localhost/document.html",
        "http://user@localhost:5173/document.html",
        "helmsmith://evil/document.html",
        "helmsmith://app:1/document.html",
        "file:///document.html",
    ] {
        assert!(!page_url_allowed(url, true), "{url}");
    }
    // A boot whose page is not allowed is refused.
    let mut tabs: Tabs<RecordingPage> = Tabs::new(false);
    let spec = doc_spec(1, "a.rs");
    let boot = page_boot(
        &spec,
        4000,
        "tok",
        &theme(Appearance::Dark),
        "http://localhost:5173",
    )
    .unwrap();
    assert!(tabs.queue(spec, boot).is_err());
}

// ------------------------------------------------------------------ flow pages

fn flow_kind(key: &str) -> TabKind {
    TabKind::Feature {
        page: FeaturePage::Flow,
        key: key.into(),
    }
}

/// Tabs holding flow tab `n` of `key`, queued, taken and built.
fn built_flow(tabs: &mut Tabs<RecordingPage>, n: u64, key: &str) -> Rc<RecordingPage> {
    let spec = TabSpec {
        id: TabId(n),
        kind: flow_kind(key),
        title: "Flow: a".into(),
    };
    let boot = feature_boot(&spec, &theme(Appearance::Dark), "helmsmith://app")
        .unwrap_or_else(|e| panic!("no boot: {e}"));
    tabs.queue(spec, boot)
        .unwrap_or_else(|e| panic!("not queued: {e}"));
    tabs.take_pending();
    let page = Rc::new(RecordingPage::default());
    tabs.insert(TabId(n), flow_kind(key), page.clone());
    page
}

/// A listener that is never called here: `Tabs` only answers who to tell.
fn listener() -> PageListener {
    Rc::new(|_, _| {})
}

fn told(answer: Option<(PageListener, PageNews)>, listener: &PageListener) -> PageNews {
    let (who, news) = answer.unwrap_or_else(|| panic!("no one is told"));
    assert!(Rc::ptr_eq(&who, listener), "another listener");
    news
}

fn ask(round: u64) -> TabEvent {
    TabEvent::Flow(FlowPageEvent::Ask { round, ask: 1 })
}

#[test]
fn a_flow_event_is_never_kept() {
    let mut tabs = Tabs::new(false);
    let page = built_flow(&mut tabs, 1, "k1");
    tabs.push_event(TabId(1), &ask(1));
    tabs.ready(TabId(1));
    assert!(
        page.scripts().is_empty(),
        "dropped before ready, not given after"
    );
    tabs.push_event(TabId(1), &ask(2));
    assert_eq!(page.scripts(), [event_push_script(&ask(2))]);
}

#[test]
fn ready_reaches_the_listener_again_after_a_reload() {
    let mut tabs = Tabs::new(false);
    let page = built_flow(&mut tabs, 1, "k1");
    let heard = listener();
    tabs.listen(&flow_kind("k1"), heard.clone());
    let news = told(tabs.said(TabId(1), PageMessage::Ready), &heard);
    assert_eq!(news, PageNews::Said(PageMessage::Ready));
    // Marked ready before the listener is told: what it sends from its call is given.
    tabs.push_event(TabId(1), &ask(1));
    assert_eq!(page.scripts(), [event_push_script(&ask(1))]);
    let news = told(tabs.ended(TabId(1)), &heard);
    assert_eq!(news, PageNews::Ended { for_good: false });
    assert_eq!(page.reloads.get(), 1);
    let news = told(tabs.said(TabId(1), PageMessage::Ready), &heard);
    assert_eq!(news, PageNews::Said(PageMessage::Ready));
}

#[test]
fn a_message_reaches_only_its_tab_s_listener() {
    let mut tabs = Tabs::new(false);
    built_flow(&mut tabs, 1, "k1");
    built_flow(&mut tabs, 2, "k2");
    let (one, two) = (listener(), listener());
    tabs.listen(&flow_kind("k1"), one.clone());
    tabs.listen(&flow_kind("k2"), two.clone());
    let message = PageMessage::Flow(FlowPageMessage::Typing {
        round: 1,
        text: None,
    });
    let news = told(tabs.said(TabId(2), message.clone()), &two);
    assert_eq!(news, PageNews::Said(message));
    // An activation is the host's own to tell.
    assert!(tabs.said(TabId(1), PageMessage::Activated).is_none());
}

#[test]
fn closing_a_tab_drops_its_listener() {
    let mut tabs = Tabs::new(false);
    built_flow(&mut tabs, 1, "k1");
    let heard = listener();
    tabs.listen(&flow_kind("k1"), heard.clone());
    assert_eq!(Rc::strong_count(&heard), 2);
    tabs.close(TabId(1));
    assert_eq!(Rc::strong_count(&heard), 1);
    // A new tab of the same kind hears no one until it is listened to again.
    built_flow(&mut tabs, 2, "k1");
    assert!(tabs.said(TabId(2), PageMessage::Ready).is_none());
}

#[test]
fn a_flow_page_zooms_with_the_text_scale_and_a_document_does_not() {
    let mut tabs = Tabs::new(false);
    let flow = built_flow(&mut tabs, 1, "k1");
    let document = built(&mut tabs, 2, "a.rs");
    let mut larger = theme(Appearance::Dark);
    larger.text_scale = 1.25;
    tabs.push_theme(&larger);
    assert!(flow.zooms.borrow().is_empty(), "nothing before ready");
    tabs.ready(TabId(1));
    tabs.ready(TabId(2));
    larger.text_scale = 1.5;
    tabs.push_theme(&larger);
    assert_eq!(*flow.zooms.borrow(), [1.25, 1.5]);
    assert!(document.zooms.borrow().is_empty());
}

#[test]
fn a_twice_crashed_flow_page_says_its_edits_are_kept() {
    let mut tabs = Tabs::new(false);
    built_flow(&mut tabs, 1, "k1");
    let _ = tabs.ended(TabId(1));
    let _ = tabs.ended(TabId(1));
    assert!(matches!(
        tabs.shown(&flow_kind("k1")),
        Some(Shown::Failed(FLOW_FAILED_TEXT))
    ));
}

#[test]
fn the_listener_is_told_each_time_a_page_ends() {
    let mut tabs = Tabs::new(false);
    built_flow(&mut tabs, 1, "k1");
    let heard = listener();
    tabs.listen(&flow_kind("k1"), heard.clone());
    assert_eq!(
        told(tabs.ended(TabId(1)), &heard),
        PageNews::Ended { for_good: false }
    );
    assert_eq!(
        told(tabs.ended(TabId(1)), &heard),
        PageNews::Ended { for_good: true }
    );
    // A page gone for good says nothing more.
    assert!(tabs.said(TabId(1), PageMessage::Ready).is_none());
}

#[test]
fn a_listener_given_before_the_tab_opens_hears_ready() {
    let mut tabs: Tabs<RecordingPage> = Tabs::new(false);
    let heard = listener();
    tabs.listen(&flow_kind("k1"), heard.clone());
    built_flow(&mut tabs, 1, "k1");
    let news = told(tabs.said(TabId(1), PageMessage::Ready), &heard);
    assert_eq!(news, PageNews::Said(PageMessage::Ready));
}

#[test]
fn a_flow_page_opened_with_larger_text_zooms_at_its_first_ready() {
    let mut tabs: Tabs<RecordingPage> = Tabs::new(false);
    let mut larger = theme(Appearance::Dark);
    larger.text_scale = 1.25;
    let spec = TabSpec {
        id: TabId(1),
        kind: flow_kind("k1"),
        title: "Flow: a".into(),
    };
    let boot =
        feature_boot(&spec, &larger, "helmsmith://app").unwrap_or_else(|e| panic!("no boot: {e}"));
    tabs.queue(spec, boot)
        .unwrap_or_else(|e| panic!("not queued: {e}"));
    tabs.take_pending();
    let page = Rc::new(RecordingPage::default());
    tabs.insert(TabId(1), flow_kind("k1"), page.clone());
    // No theme was pushed: the page was booted with it.
    tabs.ready(TabId(1));
    assert_eq!(*page.zooms.borrow(), [1.25]);
}
