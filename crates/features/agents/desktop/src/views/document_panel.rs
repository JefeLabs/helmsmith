//! One open document tab as a dock panel: a header with the document's path and `↻`, over
//! the document's page, which the app's web engine draws (or a sentence where it has none).
//!
//! The panel reads its document from the agent's daemon as it opens, on `↻`, when its agent's
//! turn ends, when the app connects again, and when its agent becomes the active one. Each
//! read carries its round, and only the latest round's answer reaches the page. The panel
//! saves nothing it could be brought back from: a document tab never comes back after a
//! restart. The log holds codes only: never a path.

use futures::FutureExt as _;
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent, PanelState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, App, Context, ElementId, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task,
    TestSupportExt as _, Window,
};
use helmsmith_center_host::TabKind as HostTabKind;
use helmsmith_desktop::pages::{center_page, PageView};
use helmsmith_desktop_model::center_tabs::{document_hover, document_title};
use helmsmith_protocol::agent_files::DocumentRef;
use helmsmith_protocol::ids::AgentId;

use crate::document_vm::{content_of, DocumentAnswer, ReadRounds};
use crate::link::agent_tools::AgentToolCommandsOf;
use crate::link::LinkError;
use crate::model::{Action, CenterTab, DocumentId};
use crate::shell_state::agents::AgentsOf;
use crate::shell_state::{ShellDispatcher, ShellServices};
use crate::theme_adapter::{region_paint, region_token_paint, Region};

/// Element id of the header's `↻`.
pub const DOCUMENT_REFRESH_ID: &str = "document-refresh";

/// Element id of document tab `id`'s panel.
pub fn document_panel_id(id: DocumentId) -> ElementId {
    ElementId::Name(format!("document-panel-{}", id.0).into())
}

/// What the panel last saw of what makes it read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    turns_ended: u64,
    connects: u64,
    active: bool,
}

pub struct DocumentPanel {
    services: ShellServices,
    agent: AgentId,
    id: DocumentId,
    document: DocumentRef,
    focus: FocusHandle,
    rounds: ReadRounds,
    /// The read in flight; a new one replaces it.
    read: Option<Task<()>>,
    seen: Seen,
    _subscriptions: Vec<Subscription>,
}

impl DocumentPanel {
    /// The persisted panel name. Never change it once shipped.
    pub const NAME: &'static str = "Document";

    /// The panel of document tab `id` of `agent`, showing `document`; it reads the document
    /// at once.
    pub fn new(
        agent: AgentId,
        id: DocumentId,
        document: DocumentRef,
        services: ShellServices,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.agents(), |this, _, cx| this.follow(cx)),
            cx.observe(&services.connection, |this, _, cx| this.follow(cx)),
            cx.observe(&services.tabs, |this, _, cx| this.follow(cx)),
        ];
        let mut this = Self {
            services,
            agent,
            id,
            document,
            focus: cx.focus_handle(),
            rounds: ReadRounds::default(),
            read: None,
            seen: Seen {
                turns_ended: 0,
                connects: 0,
                active: false,
            },
            _subscriptions: subscriptions,
        };
        this.seen = this.now(cx);
        this.read(cx);
        this
    }

    /// The tab the panel is.
    pub fn tab(&self) -> CenterTab {
        CenterTab::Document {
            agent: self.agent,
            id: self.id,
        }
    }

    /// What makes the panel read again, as it is now.
    fn now(&self, cx: &App) -> Seen {
        Seen {
            turns_ended: self.services.agents().read(cx).turns_ended(self.agent),
            connects: self.services.connection.read(cx).connects(),
            active: self.services.tabs.read(cx).active_agent() == Some(self.agent),
        }
    }

    /// Reads again when the agent's turn ended, the app connected again, or the agent became
    /// the active one, since the panel last looked.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let now = self.now(cx);
        let before = std::mem::replace(&mut self.seen, now);
        let again = now.turns_ended != before.turns_ended
            || now.connects != before.connects
            || (now.active && !before.active);
        if again {
            self.read(cx);
        }
    }

    /// Reads the document; the answer, if it is still the latest round's, goes to the page.
    fn read(&mut self, cx: &mut Context<Self>) {
        let round = self.rounds.next_round();
        let commands = self.services.connection.read(cx).agent_tool_commands();
        let answer = commands.map(|commands| match &self.document {
            DocumentRef::File { path } => commands
                .file(self.agent, path.clone())
                .map(|answer| answer.map(DocumentAnswer::File))
                .boxed_local(),
            DocumentRef::Diff { .. } => commands
                .diff(self.agent, self.document.clone())
                .map(|answer| answer.map(DocumentAnswer::Diff))
                .boxed_local(),
        });
        let Some(answer) = answer else {
            tracing::warn!("cannot read a document: not connected");
            self.show(Err(LinkError::NotConnected), cx);
            self.read = None;
            return;
        };
        self.read = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if this.rounds.is_latest(round) {
                    this.show(answer, cx);
                } else {
                    tracing::debug!("an earlier read of a document was dropped");
                }
            });
        }));
    }

    /// Gives the page the content for `answer`.
    fn show(&mut self, answer: Result<DocumentAnswer, LinkError>, cx: &mut Context<Self>) {
        let content = match answer {
            Ok(answer) => content_of(&self.document, Ok(answer)),
            Err(error) => {
                tracing::warn!(error = %error.logged(), "cannot read a document");
                content_of(&self.document, Err(&error))
            }
        };
        let tab = self.tab();
        self.services
            .tabs
            .update(cx, |tabs, _| tabs.show_document(tab, content));
    }

    /// `↻`: the document again.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        tracing::debug!("a document read again");
        self.read(cx);
    }
}

impl BasePanel for DocumentPanel {
    fn panel_name(&self) -> &'static str {
        Self::NAME
    }

    /// A tab zooms to fill the window; the strip draws the control.
    fn zoomable(&self, _: &App) -> bool {
        true
    }

    /// Nothing it could be brought back from.
    fn dump(&self, _: &App) -> PanelState {
        PanelState::new(Self::NAME)
    }
}

impl Panel for DocumentPanel {
    /// The strip draws the zoom control.
    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(document_title(&self.document).into())
    }
}

impl EventEmitter<PanelEvent> for DocumentPanel {}

impl Focusable for DocumentPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DocumentPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = HostTabKind::Document {
            agent_id: self.agent.to_string(),
            document: self.document.clone(),
        };
        let native = self.services.appearance.read(cx).native_theme();
        let muted = region_token_paint(native, Region::Center, "muted-foreground", cx);
        let (background, _) = region_paint(native, Region::Center, cx);
        let body = match center_page(&kind, background, window, cx) {
            PageView::Shown(page) => div().flex_1().min_h_0().w_full().child(page),
            PageView::Unavailable(text) => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .p_3()
                .text_sm()
                .text_color(muted)
                .child(Label::new(text)),
        };
        let refresh = crate::views::agent_tools::refresh_button(DOCUMENT_REFRESH_ID)
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let header = h_flex()
            .flex_none()
            .w_full()
            .gap_2()
            .items_center()
            .px_3()
            .py_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(muted)
                    .child(Label::new(document_hover(&self.document))),
            )
            .child(refresh);
        let (services, agent, document, tab) = (
            self.services.clone(),
            self.agent,
            self.document.clone(),
            self.tab(),
        );
        v_flex()
            .id(document_panel_id(self.id))
            .test_support()
            .track_focus(&self.focus)
            // A press in the document makes its tab the active one, as a chat's does.
            .capture_any_mouse_down(move |_, _, cx| {
                if services.tabs.read(cx).active_tab() != Some(tab) {
                    let open = Action::OpenDocument {
                        agent,
                        document: document.clone(),
                    };
                    ShellDispatcher::dispatch(&services, open, cx);
                }
            })
            .size_full()
            .child(header)
            .child(body)
    }
}
