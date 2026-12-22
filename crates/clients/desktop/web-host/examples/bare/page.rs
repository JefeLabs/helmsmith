//! One page of the bare window, held as the app holds a document: a dock
//! panel that paints its own page and keeps it on that page.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt as _;
use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, AnyElement, App, Bounds, Context, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    Styled as _, Task, Window,
};
use helmsmith_web_host::embed::{embed, page_builder, EmbeddedPage};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{NewWindowResponse, WebView, WebViewBuilder, WebViewBuilderExtDarwin as _};

use crate::document::READY;
use crate::flow::FlowState;
use crate::{CloseWindow, Quit};

/// What a page says once its web content process has ended twice.
const STOPPED: &str = "This page stopped working.";
/// What a page says when the web view could not be made.
const NOT_BUILT: &str = "This page could not be built: the terminal says why.";

/// How a page is put in the window.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In GPUI's native view, beneath GPUI's own content.
    Beneath,
    /// As wry leaves it: a view above GPUI's content, moved and hidden by
    /// hand.
    Above,
}

/// One page: where it is loaded from, and how it is shown.
pub struct PageSpec {
    /// The tab's name.
    pub title: &'static str,
    /// The folder `helmsmith://app` serves to it.
    pub root: PathBuf,
    /// Its address.
    pub url: &'static str,
    /// The page's own background, shown until the page paints and where it
    /// has not caught up with its panel.
    pub background: Hsla,
    pub place: Place,
    /// What runs before the page's own scripts, for a page that has any.
    pub init: Option<String>,
}

/// What GPUI draws over the pages; one of these open hides a page that is
/// [`Place::Above`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    Popover,
    Dropdown,
    ContextMenu,
    Dialog,
}

/// What a page's own handlers tell its panel. wry calls them outside GPUI,
/// so each only sends one of these.
enum PageEvent {
    /// The page's web content process ended.
    Ended,
    /// The page can take a document.
    Ready,
    /// Anything else the page said.
    Said(String),
}

enum Shown {
    /// Built at the panel's first paint.
    Waiting(PageSpec),
    Beneath(EmbeddedPage),
    Above(Rc<WebView>),
    Text(SharedString),
}

pub struct PagePanel {
    title: &'static str,
    shown: Shown,
    focus: FocusHandle,
    /// How many times the page's process has ended.
    ends: usize,
    /// Whether the panel is the shown tab of its group.
    active: bool,
    /// The overlays open now.
    covered_by: Vec<Overlay>,
    /// Whether the page said it can take a document.
    ready: bool,
    /// The scripts of the latest theme and document pushed, given to the
    /// page each time it is ready.
    theme: Option<String>,
    document: Option<String>,
    /// The flow page's state, in the flow mode.
    flow: Option<FlowState>,
    events: UnboundedSender<PageEvent>,
    _events: Task<()>,
}

impl PagePanel {
    /// A panel whose page is built when it is first painted.
    pub fn new(spec: PageSpec, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = spec.title;
        Self::holding(title, Shown::Waiting(spec), window, cx)
    }

    /// A panel whose page is built now.
    pub fn built(spec: PageSpec, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut panel = Self::new(spec, window, cx);
        panel.build_if_waiting(window, cx);
        panel
    }

    /// A panel that shows a sentence and no page.
    pub fn saying(
        title: &'static str,
        text: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::holding(title, Shown::Text(text.into()), window, cx)
    }

    fn holding(
        title: &'static str,
        shown: Shown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (events, mut received) = unbounded();
        let task = cx.spawn_in(window, async move |panel, cx| {
            while let Some(event) = received.next().await {
                let taken = panel.update(cx, |panel, cx| panel.take(event, cx));
                if taken.is_err() {
                    break;
                }
            }
        });
        Self {
            title,
            shown,
            focus: cx.focus_handle(),
            ends: 0,
            active: false,
            covered_by: Vec::new(),
            ready: false,
            theme: None,
            document: None,
            flow: None,
            events,
            _events: task,
        }
    }

    /// The first end of the page's process loads it again; the second gives
    /// it up, in this tab alone.
    fn take(&mut self, event: PageEvent, cx: &mut Context<Self>) {
        match event {
            PageEvent::Ended => {
                self.ends += 1;
                self.ready = false;
                eprintln!(
                    "{}: its web content process ended ({})",
                    self.title, self.ends
                );
                match &self.shown {
                    Shown::Beneath(page) if self.ends == 1 => page.reload(),
                    Shown::Above(page) if self.ends == 1 => {
                        if page.reload().is_err() {
                            eprintln!("{}: it could not be loaded again", self.title);
                        }
                    }
                    _ => self.shown = Shown::Text(STOPPED.into()),
                }
                cx.notify();
            }
            PageEvent::Ready => {
                self.ready = true;
                for script in [&self.theme, &self.document].into_iter().flatten() {
                    self.eval(script);
                }
                // As the app does: the kept flow, opened anew at each ready.
                if let Some(open) = self.flow.as_mut().map(FlowState::open) {
                    self.eval(&open);
                }
                cx.notify();
            }
            PageEvent::Said(message) => {
                if let Some(flow) = &mut self.flow {
                    flow.heard(&message);
                    cx.notify();
                }
            }
        }
    }

    /// Makes this the flow page's panel.
    pub fn hold_flow(&mut self) {
        self.flow = Some(FlowState::new());
    }

    /// What the flow page said, newest last.
    pub fn flow_log(&self) -> Vec<String> {
        self.flow
            .as_ref()
            .map(|flow| flow.log.clone())
            .unwrap_or_default()
    }

    /// Runs what `event` makes of the flow page's state, when the page is ready.
    pub fn send_flow(&mut self, event: fn(&mut FlowState) -> String) {
        let Some(flow) = &mut self.flow else {
            return;
        };
        let script = event(flow);
        if self.ready {
            self.eval(&script);
        }
    }

    /// The flow page's flow shown read-only, or editable again: opened anew.
    pub fn toggle_read_only(&mut self) {
        let Some(flow) = &mut self.flow else {
            return;
        };
        flow.read_only = !flow.read_only;
        let open = flow.open();
        if self.ready {
            self.eval(&open);
        }
    }

    /// Shows a document, now or when the page is ready.
    pub fn push_document(&mut self, script: String) {
        if self.ready {
            self.eval(&script);
        }
        self.document = Some(script);
    }

    /// Changes the page's theme, and the color behind it.
    pub fn push_theme(&mut self, script: String, background: Hsla, cx: &mut App) {
        if self.ready {
            self.eval(&script);
        }
        self.theme = Some(script);
        if let Shown::Beneath(page) = &self.shown {
            page.set_background(background, cx);
        }
    }

    fn eval(&self, script: &str) {
        if let Shown::Beneath(page) = &self.shown {
            page.eval(script);
        }
    }

    fn build_if_waiting(&mut self, window: &mut Window, cx: &mut App) {
        let Shown::Waiting(spec) = &self.shown else {
            return;
        };
        self.shown = match build(spec, self.events.clone(), window, cx) {
            Ok(shown) => shown,
            Err(e) => {
                eprintln!("{}: the page could not be built: {e:#}", self.title);
                Shown::Text(NOT_BUILT.into())
            }
        };
    }

    /// Notes that `overlay` opened or closed over the pages.
    pub fn cover(&mut self, overlay: Overlay, open: bool) {
        self.covered_by.retain(|other| *other != overlay);
        if open {
            self.covered_by.push(overlay);
        }
        self.show_or_hide();
    }

    /// Shows or hides a page above GPUI's content; GPUI does it for one
    /// beneath.
    fn show_or_hide(&self) {
        if let Shown::Above(page) = &self.shown {
            let visible = self.active && self.covered_by.is_empty();
            if page.set_visible(visible).is_err() {
                eprintln!("{}: it could not be shown or hidden", self.title);
            }
        }
    }
}

/// Builds `spec`'s page, with the app's handlers: it stays on its own
/// address, opens no window, and says when its process ends.
fn build(
    spec: &PageSpec,
    events: UnboundedSender<PageEvent>,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Result<Shown> {
    let own = spec.url;
    let ended = events.clone();
    let mut builder: WebViewBuilder<'static> = page_builder(Arc::from(spec.root.as_path()))
        .with_url(own)
        .with_navigation_handler(move |url| url.split('#').next() == Some(own))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_on_web_content_process_terminate_handler(move || {
            // The panel has gone when nothing receives it.
            let _ = ended.unbounded_send(PageEvent::Ended);
        });
    if let Some(init) = &spec.init {
        builder = builder.with_initialization_script_for_main_only(init.as_str(), true);
    }
    if spec.place == Place::Above {
        let page = builder.with_visible(false).build_as_child(&*window)?;
        return Ok(Shown::Above(Rc::new(page)));
    }
    let ready = move |message: String| {
        let event = if message == READY {
            PageEvent::Ready
        } else {
            PageEvent::Said(message)
        };
        let _ = events.unbounded_send(event);
    };
    let page = embed(builder, spec.background, ready, window, cx)?;
    let view = page.view();
    view.reserve_action::<Quit>();
    view.reserve_action::<CloseWindow>();
    Ok(Shown::Beneath(page))
}

/// An element that keeps `page`, which GPUI does not place, where the
/// element is painted.
fn place_above(page: Rc<WebView>) -> impl IntoElement {
    canvas(
        move |bounds: Bounds<Pixels>, _, _| {
            let place = wry::Rect {
                position: LogicalPosition::new(
                    f64::from(bounds.origin.x),
                    f64::from(bounds.origin.y),
                )
                .into(),
                size: LogicalSize::new(f64::from(bounds.size.width), f64::from(bounds.size.height))
                    .into(),
            };
            if page.set_bounds(place).is_err() {
                eprintln!("a page could not be moved");
            }
        },
        |_, (), _, _| {},
    )
    .size_full()
}

impl EventEmitter<PanelEvent> for PagePanel {}

impl Focusable for PagePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for PagePanel {
    fn panel_name(&self) -> &'static str {
        "BarePage"
    }

    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }

    fn set_active(&mut self, active: bool, _: &mut Window, _: &mut Context<Self>) {
        self.active = active;
        self.show_or_hide();
    }
}

impl Panel for PagePanel {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(self.title.into())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.title
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl Render for PagePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // As the app builds a document's page: from the paint that needs it.
        self.build_if_waiting(window, cx);
        let (content, is_text): (AnyElement, bool) = match &self.shown {
            Shown::Beneath(page) => (page.element(), false),
            Shown::Above(page) => (place_above(page.clone()).into_any_element(), false),
            Shown::Text(text) => (text.clone().into_any_element(), true),
            Shown::Waiting(_) => (div().into_any_element(), false),
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .when(is_text, |panel| panel.p_4())
            .child(content)
    }
}
