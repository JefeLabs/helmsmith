//! The Flows view: [`FlowPanel`], the full view the Flows button opens over the center. It shows
//! one flow at a time, in a page of its own with flow-designer on it, and runs the effects of
//! that flow's [`FlowEditor`]: the rules are the editor's, the panel holds none of its own.
//!
//! The flow shown is one value ([`Shown`]): its id, its editor, its page and its running reads,
//! saves and timers, made and dropped together. A page or an editor is never given to another
//! flow, so another flow's late message can never pass for this one's.
//!
//! No log line here holds a flow, a flow's id or description, a page message or a daemon's
//! sentence: kinds, counts and numbers only.

use std::time::Duration;

use chrono::{DateTime, Utc};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Context, ElementId, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _, Window,
};
use helmsmith_center_host::{PageMessage, PageNews, TabEvent, TabKind as HostTabKind};
use helmsmith_client::ClientError;
use helmsmith_desktop::pages::{center_page, listen_to_page, PageListener, PageView};
use helmsmith_desktop::registry::{FullView, FullViewPane, Registry};
use helmsmith_desktop::shell_state::ShellServices;
use helmsmith_desktop::theme_adapter::{region_paint, region_token_paint, Region};
use helmsmith_desktop::view_models::tab_error_text;
use helmsmith_desktop_model::connection::Connection;
use helmsmith_flows_model::editor::{BannerAction, Effect, FlowEditor, Input, Refusal};
use helmsmith_flows_model::keep::Draft;
use helmsmith_flows_model::new_flow::{new_flow, Start};
use helmsmith_protocol::flow::FlowRecord;
use helmsmith_protocol::pages::FeaturePage;

use crate::link::{FlowCommandsOf as _, LinkError};
use crate::shell_state::flows::{FlowsOf as _, FlowsState};

/// The Flows view's id: its button's element id is `full-view-flows`.
pub const FLOWS_VIEW: &str = "flows";
/// The Flows button's name.
pub const FLOWS_NAME: &str = "Flows";
/// How long the page is given to answer an ask.
pub const ASK_PATIENCE: Duration = Duration::from_secs(2);
/// The flow the view starts on.
pub const START_FLOW: &str = "implement-and-review";

/// Element ids.
pub const FLOW_VIEW_ID: &str = "flow-view";
pub const FLOW_TITLE_ID: &str = "flow-title";
pub const FLOW_PLACE_ID: &str = "flow-place";
pub const FLOW_BANNER_ID: &str = "flow-banner";
pub const FLOW_PROBLEM_ID: &str = "flow-problem";
pub const FLOW_NOT_RUN_ID: &str = "flow-not-run";
pub const FLOW_TYPED_ID: &str = "flow-typed";
pub const FLOW_STATE_ID: &str = "flow-list-state";
pub const FLOW_LIST_TRY_AGAIN_ID: &str = "flow-list-try-again";
pub const FLOW_IN_MEMORY_ID: &str = "flow-in-memory";

/// Texts the view shows of the list.
pub const READING: &str = "Reading the flows…";
pub const LIST_FAILED: &str = "Could not read the flows.";
pub const TRY_AGAIN: &str = "Try again";
pub const CANNOT_RUN_HERE: &str = "Cannot run here:";
pub const IN_MEMORY: &str = "Another Helmsmith window has this Workspace open, so edits here are not kept on this computer until it is closed.";

/// The element id of a banner's button.
pub fn banner_button_id(action: BannerAction) -> ElementId {
    ElementId::Name(format!("flow-banner-{}", banner_action_name(action)).into())
}

fn banner_action_name(action: BannerAction) -> &'static str {
    match action {
        BannerAction::KeepEditing => "keep-editing",
        BannerAction::Discard => "discard",
        BannerAction::KeepMine => "keep-mine",
        BannerAction::TakeSaved => "take-saved",
        BannerAction::DiscardAndClose => "discard-and-close",
        BannerAction::Close => "close",
        BannerAction::Replace => "replace",
        BannerAction::Cancel => "cancel",
        BannerAction::TryAgain => "try-again",
        BannerAction::OpenAgain => "open-again",
    }
}

/// A banner button's words.
pub fn banner_action_label(action: BannerAction) -> &'static str {
    match action {
        BannerAction::KeepEditing => "Keep editing",
        BannerAction::Discard => "Discard",
        BannerAction::KeepMine => "Keep mine",
        BannerAction::TakeSaved => "Take the new version",
        BannerAction::DiscardAndClose => "Discard and close",
        BannerAction::Close => "Close",
        BannerAction::Replace => "Replace it",
        BannerAction::Cancel => "Cancel",
        BannerAction::TryAgain => TRY_AGAIN,
        BannerAction::OpenAgain => "Open again",
    }
}

/// Registers the Flows view: one button on the left, its view made at the first opening.
pub fn register(registry: &mut Registry, services: &ShellServices) {
    let services = services.clone();
    registry.full_view(FullView {
        id: FLOWS_VIEW,
        name: FLOWS_NAME,
        icon: IconName::Workflow,
        mark: None,
        view: Box::new(move |window, cx| {
            let services = services.clone();
            let panel = cx.new(|cx| FlowPanel::new(services, window, cx));
            let focus = panel.read(cx).focus.clone();
            FullViewPane {
                view: panel.into(),
                focus,
            }
        }),
    });
}

/// The daemon's refusal in `error`, as the editor reads it: an answer of the daemon's keeps its
/// code and sentence; anything else, and an answer that is not the daemon's own (`http_…`), is
/// no answer.
pub fn refusal_of(error: &LinkError) -> Refusal {
    match error {
        LinkError::Client(ClientError::Api { code, message, .. }) if !code.starts_with("http_") => {
            Refusal {
                code: Some(code.clone()),
                message: message.clone(),
            }
        }
        other => Refusal {
            code: None,
            message: other.to_string(),
        },
    }
}

/// The colours the view draws with, read through the center's region.
#[derive(Clone, Copy)]
struct Paint {
    muted: gpui_kit::Hsla,
    muted_foreground: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    destructive: gpui_kit::Hsla,
}

impl Paint {
    fn of(services: &ShellServices, cx: &App) -> Self {
        let native = services.appearance.read(cx).native_theme();
        let token = |name| region_token_paint(native, Region::Center, name, cx);
        Self {
            muted: token("muted"),
            muted_foreground: token("muted-foreground"),
            border: token("border"),
            destructive: token("destructive"),
        }
    }
}

/// The flow shown, and everything of it: made and dropped together.
struct Shown {
    /// Its number in this panel: news, answers and timers of another number are dropped.
    number: u64,
    id: String,
    editor: FlowEditor,
    /// Its page, or the sentence of the host's refusal.
    page: Result<HostTabKind, String>,
    /// Whether the editor was given what this computer keeps of it.
    kept_given: bool,
    /// Its running reads, saves and timers: dropped with it.
    tasks: Vec<Task<()>>,
}

/// The Flows view of one shell.
pub struct FlowPanel {
    services: ShellServices,
    flows: Entity<FlowsState>,
    focus: FocusHandle,
    shown: Option<Shown>,
    numbers: u64,
    /// The connection's count of connects last seen.
    connects: u64,
    _subscriptions: Vec<Subscription>,
}

impl FlowPanel {
    /// The view of the shell `services` are of, made as it first opens.
    pub fn new(services: ShellServices, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let flows = services.flows();
        let subscriptions = vec![
            cx.observe(&flows, |this, _, cx| this.flows_moved(cx)),
            cx.observe(&services.connection, |this, _, cx| {
                this.connection_moved(cx)
            }),
        ];
        let connects = services.connection.read(cx).connects();
        let mut panel = Self {
            services,
            flows,
            focus: cx.focus_handle(),
            shown: None,
            numbers: 0,
            connects,
            _subscriptions: subscriptions,
        };
        panel.read_list(cx);
        panel.choose(cx);
        panel
    }

    /// The id of the flow shown.
    pub fn shown_id(&self) -> Option<&str> {
        self.shown.as_ref().map(|shown| shown.id.as_str())
    }

    /// The page of the flow shown.
    pub fn shown_page(&self) -> Option<&HostTabKind> {
        self.shown
            .as_ref()
            .and_then(|shown| shown.page.as_ref().ok())
    }

    fn connected(&self, cx: &App) -> bool {
        self.services.connection.read(cx).connection() == Connection::Connected
    }

    fn now(&self, cx: &App) -> DateTime<Utc> {
        self.services.connection.read(cx).now().with_timezone(&Utc)
    }

    // ----------------------------------------------------------- choosing

    /// With no flow shown: the start, once the kept files are loaded. A kept draft of it is
    /// opened; else, once the list is read, the flow of that name when the runtime lists it;
    /// else a new one from its start, kept as a draft never saved.
    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.shown.is_some() {
            return;
        }
        let state = self.flows.read(cx);
        let Some(kept) = state.kept() else {
            return;
        };
        if kept.drafts.contains_key(START_FLOW) {
            self.show(START_FLOW.to_owned(), cx);
            return;
        }
        let listed = state.list().map(|list| {
            list.flows
                .iter()
                .any(|flow| flow.id == START_FLOW && !flow.deleted)
        });
        match listed {
            Some(true) => self.show(START_FLOW.to_owned(), cx),
            Some(false) => {
                let flow = new_flow(START_FLOW, Start::ImplementAndReview);
                let draft = Draft::new(None, flow, self.now(cx));
                self.flows.update(cx, |flows, cx| {
                    flows.keep_draft(START_FLOW, Some(draft), cx)
                });
                self.show(START_FLOW.to_owned(), cx);
            }
            // The list is read by whoever made the view, connected, or tried again.
            None => {}
        }
    }

    /// Reads the list, only while connected.
    fn read_list(&mut self, cx: &mut Context<Self>) {
        if self.connected(cx) {
            self.flows.update(cx, |flows, cx| flows.read_list(cx));
        }
    }

    fn flows_moved(&mut self, cx: &mut Context<Self>) {
        if self.shown.is_none() {
            self.choose(cx);
        }
        self.give_kept(cx);
        cx.notify();
    }

    fn connection_moved(&mut self, cx: &mut Context<Self>) {
        let connects = self.services.connection.read(cx).connects();
        if connects == self.connects {
            return;
        }
        self.connects = connects;
        if self.shown.is_some() {
            self.apply(Input::ReadAgain, cx);
        } else {
            self.read_list(cx);
            self.choose(cx);
        }
    }

    /// Try again, with no flow shown.
    fn try_again(&mut self, cx: &mut Context<Self>) {
        self.read_list(cx);
        self.choose(cx);
        cx.notify();
    }

    // ------------------------------------------------------------ showing

    /// Shows flow `id`: a new editor and a new page, listened to before it is first drawn.
    fn show(&mut self, id: String, cx: &mut Context<Self>) {
        self.numbers += 1;
        let number = self.numbers;
        let page = self
            .services
            .tabs
            .update(cx, |tabs, _| tabs.open_page(FeaturePage::Flow))
            .map_err(|e| tab_error_text(&e));
        if let Ok(kind) = &page {
            listen_to_page(kind, self.listener(number, cx), cx);
        }
        tracing::debug!(shown = number, "a flow is shown");
        self.shown = Some(Shown {
            number,
            editor: FlowEditor::new(id.clone()),
            id,
            page,
            kept_given: false,
            tasks: Vec::new(),
        });
        self.apply(Input::ReadAgain, cx);
        self.give_kept(cx);
        cx.notify();
    }

    /// Drops the flow shown and closes its page.
    fn drop_shown(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.take() else {
            return;
        };
        tracing::debug!(shown = shown.number, "a flow is no longer shown");
        if let Ok(kind) = &shown.page {
            self.services
                .tabs
                .update(cx, |tabs, _| tabs.close_page(kind));
        }
    }

    /// Who is told what the page of the flow numbered `number` says.
    fn listener(&self, number: u64, cx: &mut Context<Self>) -> PageListener {
        let panel = cx.entity().downgrade();
        std::rc::Rc::new(move |news, cx| {
            let _ = panel.update(cx, |panel, cx| panel.page_news(number, news, cx));
        })
    }

    fn page_news(&mut self, number: u64, news: PageNews, cx: &mut Context<Self>) {
        if self.shown.as_ref().map(|shown| shown.number) != Some(number) {
            return;
        }
        let input = match news {
            PageNews::Said(PageMessage::Ready) => Input::PageReady,
            PageNews::Said(PageMessage::Flow(message)) => Input::PageSaid(message),
            PageNews::Said(PageMessage::Activated) => return,
            PageNews::Ended { for_good } => Input::PageEnded { for_good },
        };
        self.apply(input, cx);
    }

    /// Gives the editor what this computer keeps of its flow, once it is loaded.
    fn give_kept(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        if shown.kept_given {
            return;
        }
        let Some(kept) = self.flows.read(cx).kept() else {
            return;
        };
        let draft = kept.drafts.get(&shown.id).cloned();
        let layout = kept.layouts.get(&shown.id).cloned().unwrap_or_default();
        if let Some(shown) = &mut self.shown {
            shown.kept_given = true;
        }
        self.apply(Input::Kept { draft, layout }, cx);
    }

    // ------------------------------------------------------------ running

    /// Gives the editor of the flow shown `input`, and runs what it answers.
    fn apply(&mut self, input: Input, cx: &mut Context<Self>) {
        let now = self.now(cx);
        let Some(shown) = &mut self.shown else {
            return;
        };
        let effects = shown.editor.apply(input, now);
        let number = shown.number;
        for effect in effects {
            self.run(number, effect, cx);
        }
        cx.notify();
    }

    fn run(&mut self, number: u64, effect: Effect, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        if shown.number != number {
            return;
        }
        let id = shown.id.clone();
        match effect {
            Effect::Read { read } => self.read(number, read, &id, cx),
            Effect::ToPage(event) => {
                if let Ok(kind) = &shown.page {
                    let kind = kind.clone();
                    self.services.tabs.update(cx, |tabs, _| {
                        tabs.send_to_page(&kind, &TabEvent::Flow(event));
                    });
                }
            }
            Effect::WaitFor { ask } => {
                let timer = cx.background_executor().timer(ASK_PATIENCE);
                self.track(cx.spawn(async move |this, cx| {
                    timer.await;
                    let _ = this.update(cx, |this, cx| {
                        this.answer(number, Input::PageSilent { ask }, cx);
                    });
                }));
            }
            Effect::Save(request) => {
                let answer = self.commands(cx, |commands| commands.save_flow(&id, request));
                self.await_record(number, answer, Input::Saved, cx);
            }
            Effect::KeepDraft(draft) => {
                self.flows
                    .update(cx, |flows, cx| flows.keep_draft(&id, draft, cx));
            }
            Effect::KeepLayout(layout) => {
                self.flows
                    .update(cx, |flows, _| flows.keep_layout(&id, Some(layout)));
            }
            Effect::HandOver { .. } => {}
            Effect::CloseTab => {
                self.drop_shown(cx);
                self.choose(cx);
            }
        }
    }

    /// Reads the flow; not connected, it answers at once that it could not.
    fn read(&mut self, number: u64, read: u64, id: &str, cx: &mut Context<Self>) {
        let answer = if self.connected(cx) {
            self.commands(cx, |commands| commands.flow(id))
        } else {
            None
        };
        self.await_record(
            number,
            answer,
            move |answer| Input::Read { read, answer },
            cx,
        );
    }

    /// The flows' commands' answer `make` asks for; `None` with no commands.
    fn commands<T: 'static>(
        &self,
        cx: &App,
        make: impl FnOnce(&dyn crate::link::FlowCommands) -> crate::link::FlowAnswer<T>,
    ) -> Option<crate::link::FlowAnswer<T>> {
        self.services.connection.read(cx).flow_commands().map(make)
    }

    /// Gives the editor `input` of `answer` once it comes; with no answer, at once as no answer.
    fn await_record(
        &mut self,
        number: u64,
        answer: Option<crate::link::FlowAnswer<FlowRecord>>,
        input: impl FnOnce(Result<FlowRecord, Refusal>) -> Input + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(answer) = answer else {
            let refusal = refusal_of(&LinkError::NotConnected);
            self.answer(number, input(Err(refusal)), cx);
            return;
        };
        self.track(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            if let Err(e) = &answer {
                tracing::debug!(failure = %e.logged(), "a flow's command failed");
            }
            let answer = answer.map_err(|e| refusal_of(&e));
            let _ = this.update(cx, |this, cx| this.answer(number, input(answer), cx));
        }));
    }

    /// `input`, for the flow numbered `number` alone.
    fn answer(&mut self, number: u64, input: Input, cx: &mut Context<Self>) {
        if self.shown.as_ref().map(|shown| shown.number) == Some(number) {
            self.apply(input, cx);
        }
    }

    fn track(&mut self, task: Task<()>) {
        if let Some(shown) = &mut self.shown {
            shown.tasks.retain(|task| !task.is_ready());
            shown.tasks.push(task);
        }
    }
}

impl Focusable for FlowPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FlowPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let (background, foreground) = region_paint(native, Region::Center, cx);
        let not_held = self.flows.read(cx).not_held();
        let body = match &self.shown {
            Some(shown) => self
                .shown_view(shown, background, window, cx)
                .into_any_element(),
            None => self.list_state(cx).into_any_element(),
        };
        v_flex()
            .id(FLOW_VIEW_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(background)
            .text_color(foreground)
            .when(not_held, |this| {
                this.child(
                    div()
                        .id(FLOW_IN_MEMORY_ID)
                        .test_support()
                        .px_3()
                        .py_1()
                        .text_sm()
                        .child(Label::new(IN_MEMORY)),
                )
            })
            .child(body)
    }
}

impl FlowPanel {
    /// What the view says with no flow shown: reading, or a read that failed.
    fn list_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.flows.read(cx);
        let failed = state.list_failed() || (state.list().is_none() && !self.connected(cx));
        let text = if failed { LIST_FAILED } else { READING };
        v_flex()
            .id(FLOW_STATE_ID)
            .test_support()
            .p_3()
            .gap_2()
            .child(Label::new(text))
            .when(failed, |this| {
                this.child(
                    Button::new(FLOW_LIST_TRY_AGAIN_ID)
                        .label(TRY_AGAIN)
                        .on_click(cx.listener(|this, _, _, cx| this.try_again(cx))),
                )
            })
    }

    fn shown_view(
        &self,
        shown: &Shown,
        background: gpui_kit::Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vm = shown.editor.vm();
        let paint = Paint::of(&self.services, cx);
        let muted = paint.muted_foreground;
        let header = h_flex()
            .flex_none()
            .w_full()
            .px_3()
            .py_2()
            .gap_3()
            .border_b_1()
            .border_color(paint.border)
            .child(
                div()
                    .id(FLOW_TITLE_ID)
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(vm.title.clone())
                    .child(Label::new(vm.title.clone())),
            )
            .child(
                div()
                    .id(FLOW_PLACE_ID)
                    .test_support()
                    .text_sm()
                    .text_color(muted)
                    .child(Label::new(vm.place.clone())),
            );
        let page = match &shown.page {
            Ok(kind) => match center_page(kind, background, window, cx) {
                PageView::Shown(page) => page,
                PageView::Unavailable(text) => {
                    div().p_3().child(Label::new(text)).into_any_element()
                }
            },
            Err(text) => div()
                .p_3()
                .child(Label::new(text.clone()))
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .child(header)
            .children(
                vm.banner
                    .as_ref()
                    .map(|banner| self.banner(banner, paint, cx)),
            )
            .children(vm.problem.as_ref().map(|problem| {
                div()
                    .id(FLOW_PROBLEM_ID)
                    .test_support()
                    .px_3()
                    .py_1()
                    .text_sm()
                    .text_color(paint.destructive)
                    .child(Label::new(problem.clone()))
            }))
            .when(!vm.not_run.is_empty(), |this| {
                this.child(
                    v_flex()
                        .id(FLOW_NOT_RUN_ID)
                        .test_support()
                        .px_3()
                        .py_1()
                        .text_sm()
                        .child(Label::new(CANNOT_RUN_HERE))
                        .children(vm.not_run.iter().map(|line| Label::new(line.clone()))),
                )
            })
            .child(div().flex_1().min_h_0().w_full().child(page))
    }

    fn banner(
        &self,
        banner: &helmsmith_flows_model::editor::Banner,
        paint: Paint,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .id(FLOW_BANNER_ID)
            .test_support()
            .role(Role::Status)
            .aria_label(banner.text.clone())
            .flex_none()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .bg(paint.muted)
            .child(div().flex_1().child(Label::new(banner.text.clone())))
            .children(banner.actions.iter().map(|&action| {
                let button = Button::new(banner_button_id(action))
                    .label(banner_action_label(action))
                    .on_click(cx.listener(move |this, _, _, cx| this.pressed(action, cx)));
                if banner.actions.first() == Some(&action) {
                    button.primary()
                } else {
                    button
                }
            }))
    }

    fn pressed(&mut self, action: BannerAction, cx: &mut Context<Self>) {
        self.apply(action.input(), cx);
    }
}
