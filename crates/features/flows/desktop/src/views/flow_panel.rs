//! The Flows view: [`FlowPanel`], the full view the Flows button opens over the center. The view
//! opens on a card per flow ([`super::flow_items`]); a card shows its flow, one at a time, in a
//! page of its own with flow-designer on it. The panel runs the effects of that flow's
//! [`FlowEditor`]: the rules are the editor's, the panel holds none of its own. No flow is shown
//! by itself: only one a person or a feature asked for.
//!
//! The flow shown is one value ([`Shown`]): its id, its editor, its page and its running reads,
//! saves and timers, made and dropped together. A page or an editor is never given to another
//! flow, so another flow's late message can never pass for this one's.
//!
//! No log line here holds a flow, a flow's id or description, a page message or a daemon's
//! sentence: kinds, counts and numbers only.

use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, FocusHandle, Focusable, KeyBinding,
    Subscription, Task, Window,
};
use helmsmith_center_host::{PageMessage, PageNews, TabEvent, TabKind as HostTabKind};
use helmsmith_client::ClientError;
use helmsmith_desktop::pages::{listen_to_page, PageListener};
use helmsmith_desktop::registry::{
    CardsCopy, FullView, FullViewCards, FullViewPane, MarkSource, Registry, ViewMark,
};
use helmsmith_desktop::shell::Shell;
use helmsmith_desktop::shell_state::{FullViewAt, ShellServices};
use helmsmith_desktop::view_models::tab_error_text;
use helmsmith_desktop_model::connection::Connection;
use helmsmith_flows_model::editor::{BannerAction, EditorVm, Effect, FlowEditor, Input, Refusal};
use helmsmith_protocol::flow::FlowRecord;
use helmsmith_protocol::flow_page::FlowLayout;
use helmsmith_protocol::pages::FeaturePage;
use serde_json::Value;
use std::rc::Rc;

use crate::link::{FlowCommandsOf as _, LinkError};
use crate::shell_state::flows::{FlowsOf as _, FlowsState};

/// The Flows view's id: its button's element id is `full-view-flows`.
pub const FLOWS_VIEW: &str = "flows";
/// The Flows button's name.
pub const FLOWS_NAME: &str = "Flows";
/// How long the page is given to answer an ask.
pub const ASK_PATIENCE: Duration = Duration::from_secs(2);
/// The key context of the Flows view.
pub const KEY_CONTEXT: &str = "FlowView";

gpui_kit::actions!(
    flows,
    [
        /// Save the flow shown.
        SaveFlow,
    ]
);

/// Binds ⌘S (Ctrl-S elsewhere) to [`SaveFlow`] in the Flows view. Called once at the app's
/// start.
pub fn init(cx: &mut App) {
    let save = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    cx.bind_keys([KeyBinding::new(save, SaveFlow, Some(KEY_CONTEXT))]);
}

/// Element ids.
pub const FLOW_VIEW_ID: &str = "flow-view";
pub const FLOW_PLACE_ID: &str = "flow-place";
pub const FLOW_BANNER_ID: &str = "flow-banner";
pub const FLOW_PROBLEM_ID: &str = "flow-problem";
pub const FLOW_NOT_RUN_ID: &str = "flow-not-run";
pub const FLOW_TYPED_ID: &str = "flow-typed";
pub const FLOW_IN_MEMORY_ID: &str = "flow-in-memory";
pub const FLOW_SAVE_ID: &str = "flow-save";
pub const FLOW_DISCARD_ID: &str = "flow-discard";
pub const FLOW_DESCRIPTION_ID: &str = "flow-description";
pub const FLOW_TYPED_COPY_ID: &str = "flow-typed-copy";
pub const FLOW_TYPED_DISMISS_ID: &str = "flow-typed-dismiss";

/// Texts the view shows of the list.
pub const READING: &str = helmsmith_flows_model::card_vm::READING;
pub const TYPED_TEXT: &str = "This text was being typed and is not part of the flow:";
pub const LIST_FAILED: &str = helmsmith_flows_model::card_vm::LIST_FAILED;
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

/// The Flows button's mark's words while a flow has unsaved edits.
pub const UNSAVED_MARK: &str = "unsaved changes";

/// Registers the Flows view: one button on the left, its view made at the first opening with a
/// card per flow, and its mark while any flow has unsaved edits. The shell observes no feature's state, so the
/// flows draw the shell again when theirs changes, also while the view is closed.
pub fn register(registry: &mut Registry, services: &ShellServices) {
    let flows = services.flows();
    let mark: MarkSource = Rc::new(move |cx: &App| {
        let unsaved = flows
            .read(cx)
            .kept()
            .is_some_and(|kept| !kept.drafts.is_empty());
        unsaved.then(|| ViewMark {
            count: None,
            token: "status-warn",
            words: UNSAVED_MARK.into(),
        })
    });
    registry.on_view_watch::<Shell>(Box::new(|services, _, cx| {
        vec![cx.observe(&services.flows(), |_, _, cx| cx.notify())]
    }));
    let services = services.clone();
    registry.full_view(FullView {
        id: FLOWS_VIEW,
        name: FLOWS_NAME,
        icon: IconName::Workflow,
        mark: Some(mark),
        view: Box::new(move |window, cx| {
            let services = services.clone();
            let panel = cx.new(|cx| FlowPanel::new(services, window, cx));
            let focus = panel.read(cx).focus.clone();
            let items = super::flow_items::FlowItems::new(panel.clone());
            FullViewPane {
                view: panel.into(),
                focus,
                cards: Some(FullViewCards {
                    copy: CardsCopy {
                        noun: "flow",
                        add_label: super::flow_picker::NEW_FLOW,
                        explainer: helmsmith_flows_model::card_vm::FLOWS_EXPLAINER,
                    },
                    items: Rc::new(items),
                }),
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
    /// Who waits for the flow as the person has it ([`flow_on_screen`]).
    copies: Vec<oneshot::Sender<Option<(Value, FlowLayout)>>>,
}

/// The Flows view of one shell.
pub struct FlowPanel {
    services: ShellServices,
    flows: Entity<FlowsState>,
    focus: FocusHandle,
    description: Entity<InputState>,
    shown: Option<Shown>,
    numbers: u64,
    /// The flow to show once the flow shown has closed.
    asked: Option<String>,
    /// Whether the view is open, and on its page, as last seen.
    open: bool,
    on_page: bool,
    /// The connection's count of connects, and the flows' count of changes, last seen.
    connects: u64,
    changes: u64,
    /// The bar's picker, More, and what Delete, Fetch or Import said.
    picker: super::flow_picker::Picker,
    /// The pull request's question or answer.
    pull_request: Option<super::flow_files::PullRequest>,
    /// The description last put in the field or typed in it: the field follows the flow when
    /// the flow's description moves away from it, also while it has the keyboard.
    description_synced: String,
    _subscriptions: Vec<Subscription>,
}

impl FlowPanel {
    /// The view of the shell `services` are of, made as it first opens.
    pub fn new(services: ShellServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let flows = services.flows();
        let description = cx.new(|cx| InputState::new(window, cx).placeholder("Description"));
        let subscriptions = vec![
            cx.observe(&flows, |this, _, cx| this.flows_moved(cx)),
            cx.observe(&services.connection, |this, _, cx| {
                this.connection_moved(cx)
            }),
            cx.observe(&services.chrome, |this, _, cx| this.chrome_moved(cx)),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() && this.open {
                    this.read_again(cx);
                }
            }),
            cx.subscribe(&description, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.description_typed(text, cx);
                }
            }),
        ];
        let weak = cx.entity().downgrade();
        let (connects, changes) = (
            services.connection.read(cx).connects(),
            flows.read(cx).changes(),
        );
        let asked = flows.update(cx, |flows, _| {
            flows.set_panel(weak);
            flows.take_to_show()
        });
        let mut panel = Self {
            services,
            flows,
            focus: cx.focus_handle(),
            description,
            shown: None,
            numbers: 0,
            asked,
            open: false,
            on_page: false,
            connects,
            changes,
            picker: super::flow_picker::Picker::new(cx),
            pull_request: None,
            description_synced: String::new(),
            _subscriptions: subscriptions,
        };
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

    /// What the flow shown draws, its times in the shell's zone.
    pub fn shown_vm(&self, cx: &App) -> Option<EditorVm> {
        let zone = self.services.connection.read(cx).zone();
        self.shown.as_ref().map(|shown| shown.editor.vm_in(&*zone))
    }

    fn connected(&self, cx: &App) -> bool {
        self.services.connection.read(cx).connection() == Connection::Connected
    }

    fn now(&self, cx: &App) -> DateTime<Utc> {
        self.services.connection.read(cx).now().with_timezone(&Utc)
    }

    // ----------------------------------------------------------- choosing

    /// With no flow shown: the one asked for before the panel was made, on the view's page.
    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.shown.is_some() {
            return;
        }
        if let Some(id) = self.asked.take() {
            self.show(id, cx);
            self.show_page(cx);
        }
    }

    /// Opens the view on its page, where the flow shown is.
    fn show_page(&self, cx: &mut Context<Self>) {
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.show_full_view_page(FLOWS_VIEW, cx));
    }

    /// Reads the list, only while connected.
    fn read_list(&mut self, cx: &mut Context<Self>) {
        if self.connected(cx) {
            self.flows.update(cx, |flows, cx| flows.read_list(cx));
        }
    }

    /// The list and the flow shown read again.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        self.read_list(cx);
        self.apply(Input::ReadAgain, cx);
    }

    fn flows_moved(&mut self, cx: &mut Context<Self>) {
        let asked = self.flows.update(cx, |flows, _| flows.take_to_show());
        if let Some(id) = asked {
            self.show_other(id, cx);
        }
        let changes = self.flows.read(cx).changes();
        if changes != self.changes {
            self.changes = changes;
            self.apply(Input::ReadAgain, cx);
        }
        self.choose(cx);
        self.give_kept(cx);
        cx.notify();
    }

    fn connection_moved(&mut self, cx: &mut Context<Self>) {
        let connects = self.services.connection.read(cx).connects();
        if connects == self.connects {
            return;
        }
        self.connects = connects;
        self.read_again(cx);
    }

    /// The view opened or was left, or went from its page to its cards: opened, it reads again;
    /// left or back on its cards, the page is asked for the field being typed in, and nothing is
    /// refused.
    fn chrome_moved(&mut self, cx: &mut Context<Self>) {
        let chrome = self.services.chrome.read(cx);
        let open = chrome.full_view() == Some(FLOWS_VIEW);
        let on_page = open && chrome.full_view_at() == FullViewAt::Page;
        let left_page = std::mem::replace(&mut self.on_page, on_page) && !on_page;
        if open != self.open {
            self.open = open;
            tracing::debug!(open, "the Flows view");
            if open {
                self.read_again(cx);
            } else {
                self.apply(Input::Rest, cx);
            }
        } else if left_page {
            tracing::debug!(at = ?FullViewAt::Cards, "the Flows view");
            self.apply(Input::Rest, cx);
        }
    }

    /// Try again, with no flow shown.
    pub(crate) fn try_again(&mut self, cx: &mut Context<Self>) {
        self.read_list(cx);
        cx.notify();
    }

    /// Shows flow `id`: at once with none shown; else the flow shown is closed first, as its
    /// editor allows, and `id` is shown after it. A page that stopped for good is opened anew.
    pub fn show_other(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else {
            self.show(id, cx);
            return;
        };
        let stopped = self
            .shown_vm(cx)
            .and_then(|vm| vm.banner)
            .is_some_and(|banner| banner.actions.contains(&BannerAction::OpenAgain));
        if shown.id == id && !stopped {
            return;
        }
        self.asked = Some(id);
        self.apply(Input::Close, cx);
    }

    /// Shows the flow shown anew, with a new page and a new editor, once its editor allows a
    /// close.
    pub(crate) fn reshow(&mut self, id: String, cx: &mut Context<Self>) {
        self.asked = Some(id);
        self.apply(Input::Close, cx);
    }

    /// Drops flow `id` at once, without asking, and shows none; nothing for another flow.
    pub fn close_flow(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.shown_id() != Some(id) {
            return;
        }
        self.asked = None;
        self.drop_shown(cx);
        cx.notify();
    }

    /// The flow `id` as the person has it, when it is the one shown; else `None`. Its answer is
    /// `None` when the editor refused, whose sentence is then in the view.
    pub fn flow_on_screen(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<LocalBoxFuture<'static, Option<(Value, FlowLayout)>>> {
        let shown = self.shown.as_mut().filter(|shown| shown.id == id)?;
        let (tx, rx) = oneshot::channel();
        shown.copies.push(tx);
        self.apply(Input::Copy, cx);
        Some(rx.map(|answer| answer.ok().flatten()).boxed_local())
    }

    fn description_typed(&mut self, text: String, cx: &mut Context<Self>) {
        let same = self
            .shown_vm(cx)
            .is_some_and(|vm| vm.description == text || !vm.can_edit);
        if !same {
            self.apply(Input::SetDescription(text.clone()), cx);
        }
        self.description_synced = text;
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
        // What was said of the flow shown before goes with it.
        self.picker.notice = None;
        self.pull_request = None;
        self.shown = Some(Shown {
            number,
            editor: FlowEditor::new(id.clone()),
            id,
            page,
            kept_given: false,
            tasks: Vec::new(),
            copies: Vec::new(),
        });
        self.apply(Input::ReadAgain, cx);
        self.give_kept(cx);
        if self.open {
            self.show_page(cx);
        }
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
        self.settle(cx);
        cx.notify();
    }

    /// After an input: a close the editor refused forgets the flow asked for; a copy it
    /// refused answers `None`, and the view is opened so its sentence is seen.
    fn settle(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.shown else {
            return;
        };
        if self.asked.is_some() && !shown.editor.closing() {
            self.asked = None;
        }
        if !shown.copies.is_empty() && !shown.editor.asking() {
            for copy in shown.copies.drain(..) {
                let _ = copy.send(None);
            }
            self.show_page(cx);
        }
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
            Effect::HandOver { flow, layout } => {
                if let Some(shown) = &mut self.shown {
                    for copy in shown.copies.drain(..) {
                        let _ = copy.send(Some((flow.clone(), layout.clone())));
                    }
                }
            }
            Effect::CloseTab => {
                let asked = self.asked.take();
                self.drop_shown(cx);
                match asked {
                    Some(next) => self.show(next, cx),
                    None => cx.notify(),
                }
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

/// Shows flow `id` on the Flows view's page, opening the view. Before the view was ever made
/// the id waits in the flows' state, and is shown once the view is made, which opening it does.
pub fn open_flow(id: &str, services: &ShellServices, cx: &mut App) {
    let flows = services.flows();
    let panel = flows.read(cx).panel();
    match panel {
        Some(panel) => {
            panel.update(cx, |panel, cx| panel.show_other(id.to_owned(), cx));
        }
        None => flows.update(cx, |flows, _| flows.ask_to_show(id)),
    }
    services
        .chrome
        .update(cx, |chrome, cx| chrome.show_full_view_page(FLOWS_VIEW, cx));
}

/// The flow `id` as the person has it on screen, whether the view is open or not, when it is
/// the flow shown; else `None`. The answer is `None` when the editor refused: its sentence is
/// then in the view, which is opened.
pub fn flow_on_screen(
    id: &str,
    services: &ShellServices,
    cx: &mut App,
) -> Option<LocalBoxFuture<'static, Option<(Value, FlowLayout)>>> {
    let panel = services.flows().read(cx).panel()?;
    panel.update(cx, |panel, cx| panel.flow_on_screen(id, cx))
}

/// Drops flow `id` from the view at once, when it is the flow shown; the view then shows its
/// cards.
pub fn close_flow(id: &str, services: &ShellServices, cx: &mut App) {
    if let Some(panel) = services.flows().read(cx).panel() {
        panel.update(cx, |panel, cx| panel.close_flow(id, cx));
    }
}

impl FlowPanel {
    pub(crate) fn picker(&self) -> &super::flow_picker::Picker {
        &self.picker
    }

    pub(crate) fn picker_mut(&mut self) -> &mut super::flow_picker::Picker {
        &mut self.picker
    }

    pub(crate) fn pull_request(&self) -> Option<&super::flow_files::PullRequest> {
        self.pull_request.as_ref()
    }

    pub(crate) fn set_pull_request(&mut self, state: Option<super::flow_files::PullRequest>) {
        self.pull_request = state;
    }

    pub(crate) fn now_utc(&self, cx: &App) -> DateTime<Utc> {
        self.now(cx)
    }

    pub(crate) fn services(&self) -> &ShellServices {
        &self.services
    }

    pub(crate) fn flows_state(&self) -> &Entity<FlowsState> {
        &self.flows
    }

    pub(crate) fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub(crate) fn description_synced(&mut self) -> &mut String {
        &mut self.description_synced
    }

    pub(crate) fn description(&self) -> &Entity<InputState> {
        &self.description
    }

    /// The page of the flow shown, or the sentence of its host's refusal.
    pub(crate) fn page_or_refusal(&self) -> Result<HostTabKind, String> {
        match self.shown.as_ref().map(|shown| &shown.page) {
            Some(Ok(kind)) => Ok(kind.clone()),
            Some(Err(text)) => Err(text.clone()),
            None => Err(String::new()),
        }
    }

    pub(crate) fn pressed(&mut self, action: BannerAction, cx: &mut Context<Self>) {
        if action == BannerAction::OpenAgain {
            self.asked = self.shown_id().map(str::to_owned);
        }
        self.apply(action.input(), cx);
    }

    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        self.apply(Input::Save, cx);
    }

    pub(crate) fn discard(&mut self, cx: &mut Context<Self>) {
        self.apply(Input::Discard, cx);
    }

    pub(crate) fn dismiss_typed(&mut self, cx: &mut Context<Self>) {
        self.apply(Input::DismissTyped, cx);
    }
}
