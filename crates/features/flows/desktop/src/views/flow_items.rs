//! The Flows view's items, as the shell's frame asks for them ([`FlowItems`]): a card per flow
//! and per draft never saved, the flow the page shows, and what a card, the add card and Try
//! again do. On the cards, Import… and Fetch sit at the header's end, and the notice, the pull
//! request's question and the line about another window sit over the grid.
//!
//! No log line here holds a flow's id, a description or a daemon's sentence.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::{
    div, AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use helmsmith_desktop::registry::{FullViewItems, Listing, OpenAnswer};
use helmsmith_desktop::shell_state::FullViewAt;
use helmsmith_desktop_model::connection::Connection;
use helmsmith_flows_model::card_vm::flows_listing;
use helmsmith_flows_model::new_flow::Start;

use super::flow_files::{more_state, pull_request_view, FLOW_IMPORT_ID};
use super::flow_panel::{FlowPanel, FLOW_IN_MEMORY_ID, IN_MEMORY};
use super::flow_picker::{notice, picker_rows, ready, FETCHING, FLOW_FETCH_ID, NOT_READY};

/// The element id of what the Flows view draws over its cards.
pub const FLOW_ABOVE_CARDS_ID: &str = "flow-above-cards";
/// The element id of Import… and Fetch on the cards.
pub const FLOW_CARDS_ACTS_ID: &str = "flow-cards-acts";

/// The Flows view's items: what its panel shows and does.
pub struct FlowItems {
    panel: Entity<FlowPanel>,
}

impl FlowItems {
    pub fn new(panel: Entity<FlowPanel>) -> Self {
        Self { panel }
    }
}

impl FullViewItems for FlowItems {
    fn listing(&self, cx: &App) -> Listing {
        let panel = self.panel.read(cx);
        let connected = panel.services().connection.read(cx).connection() == Connection::Connected;
        let flows = panel.flows_state().read(cx);
        let failed = flows.list_failed() || (flows.list().is_none() && !connected);
        flows_listing(flows.list(), flows.kept().map(|kept| &kept.drafts), failed)
    }

    fn shown(&self, cx: &App) -> Option<String> {
        self.panel.read(cx).shown_id().map(str::to_owned)
    }

    /// The flow's name for the header, after "Flows": a flow has no name of its own, so its id.
    fn page_title(&self, cx: &App) -> Option<String> {
        self.panel.read(cx).shown_id().map(str::to_owned)
    }

    fn open(&self, id: &str, window: &mut Window, cx: &mut App) -> OpenAnswer {
        self.panel
            .update(cx, |panel, cx| panel.open_card(id, window, cx))
    }

    fn add(&self, window: &mut Window, cx: &mut App) -> OpenAnswer {
        self.panel.update(cx, |panel, cx| {
            panel.open_new(Start::Empty, window, cx);
        });
        OpenAnswer::NoPage
    }

    fn can_add(&self, cx: &App) -> bool {
        ready(self.panel.read(cx).flows_state().read(cx))
    }

    fn try_again(&self, cx: &mut App) {
        self.panel.update(cx, |panel, cx| panel.try_again(cx));
    }

    fn watch(&self, changed: Rc<dyn Fn(&mut App)>, cx: &mut App) -> Vec<Subscription> {
        let flows = self.panel.read(cx).flows_state().clone();
        let on_flows = changed.clone();
        vec![
            cx.observe(&flows, move |_, cx| on_flows(cx)),
            cx.observe(&self.panel, move |_, cx| changed(cx)),
        ]
    }

    fn above_cards(&self, _window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        self.panel.update(cx, |panel, cx| above_cards(panel, cx))
    }

    fn header_end(&self, at: FullViewAt, _window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        match at {
            FullViewAt::Cards => Some(self.panel.update(cx, |panel, cx| cards_acts(panel, cx))),
            FullViewAt::Page => None,
        }
    }
}

impl FlowPanel {
    /// A card, the switcher or a step chose flow `id`: a flow that opens is shown; a deletion
    /// with no draft offers its pull request, over the cards.
    pub(crate) fn open_card(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> OpenAnswer {
        let row = picker_rows(self.flows_state().read(cx))
            .into_iter()
            .find(|row| row.id == id);
        match row {
            Some(row) if row.can_open => {
                self.choose_row(&row, window, cx);
                OpenAnswer::Page
            }
            Some(row) => {
                self.choose_row(&row, window, cx);
                OpenAnswer::NoPage
            }
            None => OpenAnswer::NoPage,
        }
    }
}

/// Over the cards: the line about another window, the notice, and the pull request's question
/// or answer; none when there is nothing to say.
fn above_cards(panel: &FlowPanel, cx: &mut Context<FlowPanel>) -> Option<AnyElement> {
    let not_held = panel.flows_state().read(cx).not_held();
    let in_memory = not_held.then(|| {
        div()
            .id(FLOW_IN_MEMORY_ID)
            .test_support()
            .text_sm()
            .child(Label::new(IN_MEMORY))
    });
    let notice = notice(panel);
    let question = pull_request_view(panel, cx);
    if in_memory.is_none() && notice.is_none() && question.is_none() {
        return None;
    }
    Some(
        v_flex()
            .id(FLOW_ABOVE_CARDS_ID)
            .test_support()
            .gap_1()
            .children(in_memory)
            .children(notice)
            .children(question)
            .into_any_element(),
    )
}

/// At the header's end on the cards: Import… and Fetch, each off with its reason.
fn cards_acts(panel: &FlowPanel, cx: &mut Context<FlowPanel>) -> AnyElement {
    let (import, _, _, _) = more_state(panel, cx);
    let fetching = panel.picker().fetching;
    h_flex()
        .id(FLOW_CARDS_ACTS_ID)
        .gap_2()
        .child(
            Button::new(FLOW_IMPORT_ID)
                .label("Import…")
                .disabled(!import)
                .tooltip(if import { "Import…" } else { NOT_READY })
                .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
        )
        .child(
            Button::new(FLOW_FETCH_ID)
                .label(if fetching { FETCHING } else { "Fetch" })
                .disabled(fetching)
                .on_click(cx.listener(|this, _, _, cx| this.fetch(cx))),
        )
        .into_any_element()
}
