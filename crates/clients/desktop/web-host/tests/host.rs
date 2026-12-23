//! The real `WebHost` with a real listener, in a test window, its pages built by the test as
//! recording pages (no web view): what a listener sends from inside its call at `ready`
//! reaches the page, after a reload too, and a listener that closes its tab does not panic.
//! The host lets go of its own state before it calls a listener.
#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::{div, AnyElement, App, Hsla, IntoElement as _, TestAppContext};
use helmsmith_center_host::{
    event_push_script, feature_boot, CenterTabHost as _, FeaturePage, PageMessage, PageNews,
    TabEvent, TabId, TabKind, TabSpec,
};
use helmsmith_protocol::flow_page::FlowPageEvent;
use helmsmith_theme::state::ThemeState;
use helmsmith_theme::tokens::Appearance;
use helmsmith_web_host::host::{BuildPage, CenterContent, HostPage, WebHost};
use helmsmith_web_host::tabs::{PageListener, TabPage};

/// A page that records the scripts it is given and its reloads.
#[derive(Default)]
struct RecordingPage {
    scripts: RefCell<Vec<String>>,
    reloads: RefCell<usize>,
}

impl TabPage for RecordingPage {
    fn eval(&self, js: &str) {
        self.scripts.borrow_mut().push(js.to_owned());
    }

    fn reload(&self) {
        *self.reloads.borrow_mut() += 1;
    }
}

impl HostPage for RecordingPage {
    fn element(&self) -> AnyElement {
        div().into_any_element()
    }

    fn set_background(&self, _: Hsla, _: &mut App) {}
}

fn kind() -> TabKind {
    TabKind::Feature {
        page: FeaturePage::Flow,
        key: "6d1f0d4e-27a4-4f3c-9c1e-0b8f1f8b2c11".into(),
    }
}

fn opened(round: u64) -> TabEvent {
    TabEvent::Flow(FlowPageEvent::Open {
        round,
        flow: serde_json::json!({ "id": "a", "nodes": [], "edges": [] }),
        layout: Default::default(),
        read_only: false,
    })
}

/// A host over recording pages, the pages it built, and tab 1 opened on it.
fn host(cx: &mut TestAppContext) -> (WebHost, Rc<RefCell<Vec<Rc<RecordingPage>>>>) {
    let pages: Rc<RefCell<Vec<Rc<RecordingPage>>>> = Rc::default();
    let made = pages.clone();
    let build: BuildPage = Rc::new(move |_, _, _, _| {
        let page = Rc::new(RecordingPage::default());
        made.borrow_mut().push(page.clone());
        Ok(page as Rc<dyn HostPage>)
    });
    let mut host = cx.update(|cx| WebHost::with_builder(PathBuf::new(), build, cx));
    let spec = TabSpec {
        id: TabId(1),
        kind: kind(),
        title: "Flow: a".into(),
    };
    let theme = ThemeState {
        theme: "smith-dark".into(),
        appearance: Appearance::Dark,
        text_scale: 1.0,
        font: "system".into(),
    };
    let boot =
        feature_boot(&spec, &theme, "helmsmith://app").unwrap_or_else(|e| panic!("no boot: {e}"));
    host.open(spec, boot)
        .unwrap_or_else(|e| panic!("not opened: {e}"));
    (host, pages)
}

/// Builds the tab's page in a window, as its panel's first paint does.
fn paint(host: &WebHost, cx: &mut TestAppContext) {
    let window = cx.add_empty_window();
    let shown = window.update(|window, cx| host.page(&kind(), window, cx));
    assert!(matches!(shown, Some(CenterContent::Page(_))));
}

#[gpui_kit::test]
fn a_listener_s_open_at_ready_reaches_the_page(cx: &mut TestAppContext) {
    let (host, pages) = host(cx);
    let rounds = Rc::new(RefCell::new(0u64));
    let (sender, count) = (host.clone(), rounds.clone());
    let listener: PageListener = Rc::new(move |news, _| {
        if news == PageNews::Said(PageMessage::Ready) {
            *count.borrow_mut() += 1;
            let round = *count.borrow();
            sender.clone().push_event(TabId(1), &opened(round));
        }
    });
    host.listen(&kind(), listener);
    paint(&host, cx);
    cx.update(|cx| host.page_posted(TabId(1), r#"{"kind":"ready"}"#, cx));
    let page = pages.borrow()[0].clone();
    assert_eq!(*page.scripts.borrow(), [event_push_script(&opened(1))]);

    // Its process ends once: loaded again, and at its next `ready` opened again.
    cx.update(|cx| host.page_ended(TabId(1), cx));
    assert_eq!(*page.reloads.borrow(), 1);
    cx.update(|cx| host.page_posted(TabId(1), r#"{"kind":"ready"}"#, cx));
    assert_eq!(
        *page.scripts.borrow(),
        [event_push_script(&opened(1)), event_push_script(&opened(2))]
    );
}

#[gpui_kit::test]
fn a_listener_that_closes_its_tab_does_not_panic(cx: &mut TestAppContext) {
    let (host, _) = host(cx);
    let closer = host.clone();
    let listener: PageListener = Rc::new(move |_, _| closer.clone().close(TabId(1)));
    host.listen(&kind(), listener);
    paint(&host, cx);
    cx.update(|cx| host.page_posted(TabId(1), r#"{"kind":"ready"}"#, cx));
    let window = cx.add_empty_window();
    let shown = window.update(|window, cx| host.page(&kind(), window, cx));
    assert!(shown.is_none(), "the tab is closed");
}

#[gpui_kit::test]
fn a_message_the_page_may_not_send_reaches_no_one(cx: &mut TestAppContext) {
    let (host, _) = host(cx);
    let heard = Rc::new(RefCell::new(Vec::new()));
    let noted = heard.clone();
    let listener: PageListener = Rc::new(move |news, _| noted.borrow_mut().push(news));
    host.listen(&kind(), listener);
    paint(&host, cx);
    cx.update(|cx| {
        host.page_posted(TabId(1), r#"{"kind":"request"}"#, cx);
        host.page_posted(TabId(1), r#"{"kind":"typing","round":1,"text":null}"#, cx);
    });
    assert_eq!(heard.borrow().len(), 1);
}
