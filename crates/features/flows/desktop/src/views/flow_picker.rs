//! Choosing a flow, and New, Duplicate, Delete and Fetch: the bar at the top of the Flows view.
//! Its picker is a button holding the title; it opens a list of the runtime's flows, drawn over
//! the page, worked by Up, Down, Enter and Esc. New flow… and More hold the rest; an entry that
//! is off says why. New flow and Duplicate ask for an id (and New for a start) in a small
//! dialog; Delete asks first.
//!
//! No log line here holds a flow's id, a description or a daemon's sentence.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input as TextInput, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Selectable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, AppContext as _, Context, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window,
};
use helmsmith_flows_model::keep::Draft;
use helmsmith_flows_model::list_vm::{flows_vm, FlowRow, Lamp, UNSAVED_CHANGES};
use helmsmith_flows_model::new_flow::{check_new_id, copy_of, new_flow, Start};
use helmsmith_protocol::flow::FlowList;

use super::flow_panel::{FlowPanel, LIST_FAILED, READING, TRY_AGAIN};
use crate::link::FlowCommandsOf as _;
use crate::shell_state::flows::FlowsState;

/// Element ids.
pub const FLOW_PICKER_LIST_ID: &str = "flow-picker-list";
pub const FLOW_POPOVER_BACKDROP_ID: &str = "flow-popover-backdrop";
pub const FLOW_NEW_ID: &str = "flow-new";
pub const FLOW_MORE_ID: &str = "flow-more";
pub const FLOW_MORE_LIST_ID: &str = "flow-more-list";
pub const FLOW_DUPLICATE_ID: &str = "flow-duplicate";
pub const FLOW_FETCH_ID: &str = "flow-fetch";
pub const FLOW_DELETE_ID: &str = "flow-delete";
pub const FLOW_NOTICE_ID: &str = "flow-notice";
pub const FLOW_SHEET_ID: &str = "flow-sheet";
pub const FLOW_SHEET_INPUT_ID: &str = "flow-sheet-id";
pub const FLOW_SHEET_OK_ID: &str = "flow-sheet-ok";
pub const FLOW_SHEET_CANCEL_ID: &str = "flow-sheet-cancel";
pub const FLOW_SHEET_SENTENCE_ID: &str = "flow-sheet-sentence";
pub const FLOW_PICKER_TRY_AGAIN_ID: &str = "flow-picker-try-again";

/// Texts.
pub const NEW_FLOW: &str = "New flow…";
pub const FETCHING: &str = "Fetching…";
pub const NOT_READY: &str = "The flows are still being read.";
pub const NO_FLOW_SHOWN: &str = "No flow is shown.";
/// What a notice says when the daemon did not answer.
pub const NO_ANSWER: &str = "The daemon did not answer. Try again.";
/// A notice of `error`: the daemon's sentence, or a plain one when it did not answer. Never
/// the link's own text, which can hold a request's address.
pub(crate) fn notice_of(error: &crate::link::LinkError) -> String {
    let refusal = super::flow_panel::refusal_of(error);
    match refusal.code {
        Some(_) => refusal.message,
        None => NO_ANSWER.to_owned(),
    }
}

/// A deletion's row's act.
pub const OPEN_PULL_REQUEST: &str = "Open pull request…";
pub const NOT_DELETABLE: &str = "This flow's deletion is not merged yet.";

/// The element id of a picker's row.
pub fn flow_row_id(id: &str) -> ElementId {
    ElementId::Name(format!("flow-row-{id}").into())
}

/// The element id of a start offered with no flows.
pub fn start_button_id(start: Start) -> ElementId {
    ElementId::Name(format!("flow-start-{}", start_name(start)).into())
}

/// The element id of a start's choice in New flow.
pub fn start_choice_id(start: Start) -> ElementId {
    ElementId::Name(format!("flow-sheet-start-{}", start_name(start)).into())
}

fn start_name(start: Start) -> &'static str {
    match start {
        Start::Empty => "empty",
        Start::ImplementAndReview => "implement-and-review",
        Start::PartsInParallel => "parts-in-parallel",
        Start::Sample => "sample",
    }
}

/// The Delete question.
pub fn delete_question(id: &str, unsaved: bool) -> String {
    let mut text = format!(
        "Delete {id}? With META, the deletion is saved on the branch flows/{id} until you merge it."
    );
    if unsaved {
        text.push_str(" Its unsaved edits are deleted too.");
    }
    text
}

/// What the bar of one panel holds.
pub struct Picker {
    pub(crate) open: bool,
    pub(crate) more_open: bool,
    pub(crate) selected: usize,
    pub(crate) focus: FocusHandle,
    pub(crate) button: FocusHandle,
    pub(crate) more_selected: usize,
    pub(crate) more_focus: FocusHandle,
    pub(crate) more_button: FocusHandle,
    /// A refusal of Delete, Fetch or the pull request, in the daemon's words.
    pub(crate) notice: Option<String>,
    pub(crate) fetching: bool,
    /// The acts that run (Fetch, Delete, Duplicate, Import, Export, the pull request), each
    /// kept until it ends: one never drops another.
    pub(crate) tasks: Vec<Task<()>>,
}

impl Picker {
    /// Keeps `task` running, beside the others still running.
    pub(crate) fn track(&mut self, task: Task<()>) {
        self.tasks.retain(|task| !task.is_ready());
        self.tasks.push(task);
    }

    pub(crate) fn new(cx: &mut App) -> Self {
        Self {
            open: false,
            more_open: false,
            selected: 0,
            focus: cx.focus_handle(),
            button: cx.focus_handle(),
            more_selected: 0,
            more_focus: cx.focus_handle(),
            more_button: cx.focus_handle(),
            notice: None,
            fetching: false,
            tasks: Vec::new(),
        }
    }
}

/// The picker's rows: the list's when it is read, else the drafts kept, by id alone.
pub(crate) fn picker_rows(flows: &FlowsState) -> Vec<FlowRow> {
    let empty = BTreeMap::new();
    let drafts = flows.kept().map_or(&empty, |kept| &kept.drafts);
    match flows.list() {
        Some(list) => flows_vm(list, drafts).rows,
        None => drafts
            .keys()
            .map(|id| FlowRow {
                id: id.clone(),
                description: None,
                place: String::new(),
                lamp: Lamp::NotSaved,
                unsaved: true,
                can_open: true,
                can_delete: false,
                can_open_pull_request: false,
                steps: Vec::new(),
                step_count: 0,
            })
            .collect(),
    }
}

/// The list's lines: kept on the runtime, left out, not readable.
fn picker_lines(flows: &FlowsState) -> Vec<String> {
    let empty = BTreeMap::new();
    let drafts = flows.kept().map_or(&empty, |kept| &kept.drafts);
    flows
        .list()
        .map(|list| flows_vm(list, drafts).lines)
        .unwrap_or_default()
}

/// Whether New flow, Duplicate and Import may run: the kept files are loaded and the list read.
pub(crate) fn ready(flows: &FlowsState) -> bool {
    flows.kept().is_some() && flows.list().is_some()
}

// ------------------------------------------------------------------ the panel's acts

impl FlowPanel {
    pub(crate) fn toggle_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = self.picker_mut();
        picker.open = !picker.open;
        picker.more_open = false;
        if picker.open {
            let focus = picker.focus.clone();
            focus.focus(window, cx);
        } else {
            let button = picker.button.clone();
            button.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn toggle_more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = self.picker_mut();
        picker.more_open = !picker.more_open;
        picker.open = false;
        picker.more_selected = 0;
        let focus = if picker.more_open {
            picker.more_focus.clone()
        } else {
            picker.more_button.clone()
        };
        focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_popovers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picker = self.picker_mut();
        let (was_open, more_was_open) = (picker.open, picker.more_open);
        picker.open = false;
        picker.more_open = false;
        if was_open {
            let button = picker.button.clone();
            button.focus(window, cx);
        } else if more_was_open {
            let button = picker.more_button.clone();
            button.focus(window, cx);
        }
        cx.notify();
    }

    /// A row chosen: it opens, or, for a deletion with no draft, its pull request is offered.
    pub(crate) fn choose_row(
        &mut self,
        row: &FlowRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_popovers(window, cx);
        if row.can_open {
            self.show_other(row.id.clone(), cx);
        } else if row.can_open_pull_request {
            // A deletion not merged: its pull request pushes its branch, so it is asked first.
            let branch = self
                .flows_state()
                .read(cx)
                .list()
                .and_then(|list| list.flows.iter().find(|flow| flow.id == row.id))
                .and_then(|flow| flow.branch.clone())
                .unwrap_or_else(|| format!("flows/{}", row.id));
            self.confirm_pull_request(row.id.clone(), branch, window, cx);
        }
    }

    pub(crate) fn picker_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = picker_rows(self.flows_state().read(cx));
        let count = rows.len();
        match event.keystroke.key.as_str() {
            "down" if count > 0 => {
                let picker = self.picker_mut();
                picker.selected = (picker.selected + 1).min(count - 1);
            }
            "up" => {
                let picker = self.picker_mut();
                picker.selected = picker.selected.saturating_sub(1);
            }
            "enter" => {
                let at = self.picker_mut().selected;
                if let Some(row) = rows.get(at) {
                    self.choose_row(row, window, cx);
                }
            }
            "escape" => self.close_popovers(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Fetch: META fetched, then the list; a refusal is said under the bar.
    pub(crate) fn fetch(&mut self, cx: &mut Context<Self>) {
        let answer = self
            .services()
            .connection
            .read(cx)
            .flow_commands()
            .map(|commands| commands.fetch_flows());
        let Some(answer) = answer else {
            return;
        };
        let picker = self.picker_mut();
        picker.fetching = true;
        picker.more_open = false;
        picker.notice = None;
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.picker_mut().fetching = false;
                match answer {
                    Ok(list) => this.list_fetched(list, cx),
                    Err(e) => {
                        tracing::debug!(failure = %e.logged(), "the flows could not be fetched");
                        this.picker_mut().notice = Some(notice_of(&e));
                    }
                }
                cx.notify();
            });
        });
        self.picker_mut().track(task);
        cx.notify();
    }

    fn list_fetched(&mut self, list: FlowList, cx: &mut Context<Self>) {
        self.flows_state()
            .clone()
            .update(cx, |flows, cx| flows.set_list(list, cx));
    }

    /// Delete, once confirmed: the flow's revision as its row has it. Only on the daemon's
    /// success the flow shown is dropped, and after that its draft and positions.
    pub(crate) fn delete(&mut self, id: String, cx: &mut Context<Self>) {
        let flows = self.flows_state().clone();
        // "Never saved" is decided only from a list that was read and has no row for the flow.
        let Some(listed) = flows.read(cx).list().map(|list| {
            list.flows
                .iter()
                .find(|flow| flow.id == id)
                .map(|flow| flow.revision.clone())
        }) else {
            tracing::debug!("a delete waits for the list: nothing was done");
            return;
        };
        let Some(revision) = listed else {
            // Never saved: dropped with nothing sent.
            self.close_flow(&id, cx);
            flows.update(cx, |flows, cx| {
                flows.keep_draft(&id, None, cx);
                flows.keep_layout(&id, None);
            });
            return;
        };
        let answer = self
            .services()
            .connection
            .read(cx)
            .flow_commands()
            .map(|commands| commands.delete_flow(&id, Some(revision)));
        let Some(answer) = answer else {
            return;
        };
        self.picker_mut().notice = None;
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(()) => {
                        this.close_flow(&id, cx);
                        let flows = this.flows_state().clone();
                        flows.update(cx, |flows, cx| {
                            flows.keep_draft(&id, None, cx);
                            flows.keep_layout(&id, None);
                            flows.read_list(cx);
                        });
                    }
                    Err(e) => {
                        tracing::debug!(failure = %e.logged(), "a flow could not be deleted");
                        this.picker_mut().notice = Some(notice_of(&e));
                    }
                }
                cx.notify();
            });
        });
        self.picker_mut().track(task);
    }

    /// Keeps `flow` as a draft never saved of `id`, with `layout`, and shows it.
    pub(crate) fn make_draft(
        &mut self,
        id: &str,
        flow: serde_json::Value,
        layout: Option<helmsmith_protocol::flow_page::FlowLayout>,
        cx: &mut Context<Self>,
    ) {
        let now = self.now_utc(cx);
        let flows = self.flows_state().clone();
        flows.update(cx, |flows, cx| {
            flows.keep_draft(id, Some(Draft::new(None, flow, now)), cx);
            if let Some(layout) = layout {
                flows.keep_layout(id, Some(layout));
            }
        });
        self.show_other(id.to_owned(), cx);
    }

    /// Opens New flow, `start` chosen.
    pub(crate) fn open_new(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_mut().more_open = false;
        let panel = cx.entity().downgrade();
        open_sheet(SheetKind::New(start), String::new(), panel, window, cx);
    }

    /// Opens Duplicate, offering `{id}-copy`.
    pub(crate) fn open_duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_mut().more_open = false;
        let Some(id) = self.shown_id().map(str::to_owned) else {
            return;
        };
        let panel = cx.entity().downgrade();
        open_sheet(
            SheetKind::Duplicate(id.clone()),
            format!("{id}-copy"),
            panel,
            window,
            cx,
        );
    }

    /// Opens Delete's question.
    pub(crate) fn open_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_mut().more_open = false;
        let Some(id) = self.shown_id().map(str::to_owned) else {
            return;
        };
        if !ready(self.flows_state().read(cx)) {
            return;
        }
        // Edits kept here, whether or not the editor could open them.
        let unsaved = self
            .flows_state()
            .read(cx)
            .kept()
            .is_some_and(|kept| kept.drafts.contains_key(&id));
        let panel = cx.entity().downgrade();
        open_sheet(
            SheetKind::Delete { id, unsaved },
            String::new(),
            panel,
            window,
            cx,
        );
    }

    /// A sheet confirmed.
    fn confirmed(&mut self, kind: &SheetKind, id: String, start: Start, cx: &mut Context<Self>) {
        match kind {
            SheetKind::New(_) => self.make_draft(&id, new_flow(&id, start), None, cx),
            SheetKind::Duplicate(of) => {
                let of = of.clone();
                let Some(copy) = self.flow_on_screen(&of, cx) else {
                    return;
                };
                let task = cx.spawn(async move |this, cx| {
                    if let Some((flow, layout)) = copy.await {
                        let _ = this.update(cx, |this, cx| {
                            this.make_draft(&id, copy_of(&id, &flow), Some(layout), cx);
                        });
                    }
                });
                self.picker_mut().track(task);
            }
            SheetKind::Delete { id, .. } => self.delete(id.clone(), cx),
        }
    }
}

// --------------------------------------------------------------------- the sheets

/// What a sheet asks.
#[derive(Clone)]
enum SheetKind {
    New(Start),
    Duplicate(String),
    Delete { id: String, unsaved: bool },
}

/// The small dialog of New flow, Duplicate and Delete.
struct FlowSheet {
    kind: SheetKind,
    panel: gpui_kit::WeakEntity<FlowPanel>,
    input: Entity<InputState>,
    start: Start,
    sentence: Option<String>,
}

fn open_sheet(
    kind: SheetKind,
    id: String,
    panel: gpui_kit::WeakEntity<FlowPanel>,
    window: &mut Window,
    cx: &mut App,
) {
    let start = match &kind {
        SheetKind::New(start) => *start,
        _ => Start::Empty,
    };
    let title = match &kind {
        SheetKind::New(_) => "New flow",
        SheetKind::Duplicate(_) => "Duplicate",
        SheetKind::Delete { .. } => "Delete",
    };
    let sheet = cx.new(|cx| {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(id, window, cx);
            input
        });
        FlowSheet {
            kind,
            panel,
            input,
            start,
            sentence: None,
        }
    });
    let focused = Rc::new(std::cell::Cell::new(false));
    helmsmith_desktop::views::overlay::open_dialog(window, cx, move |dialog, window, cx| {
        if !focused.replace(true) {
            let input = sheet.read(cx).input.clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        let content = sheet.clone();
        dialog
            .width(px(420.))
            .close_button(false)
            .overlay_closable(false)
            .on_ok(|_, _, _| false)
            .title(Label::new(title))
            .content(move |body, _, _| body.child(content.clone()))
    });
}

impl FlowSheet {
    fn ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.input.read(cx).value().trim().to_owned();
        let Some(panel) = self.panel.upgrade() else {
            window.close_dialog(cx);
            return;
        };
        if !matches!(self.kind, SheetKind::Delete { .. }) {
            let flows = panel.read(cx).flows_state().read(cx);
            let empty = BTreeMap::new();
            let drafts = flows.kept().map_or(&empty, |kept| &kept.drafts);
            let checked = match flows.list() {
                Some(list) => check_new_id(&id, list, drafts),
                None => Err(NOT_READY.to_owned()),
            };
            if let Err(sentence) = checked {
                self.sentence = Some(sentence);
                cx.notify();
                return;
            }
        }
        let (kind, start) = (self.kind.clone(), self.start);
        window.close_dialog(cx);
        panel.update(cx, |panel, cx| panel.confirmed(&kind, id, start, cx));
    }
}

impl Render for FlowSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ok_label = match &self.kind {
            SheetKind::New(_) => "Create",
            SheetKind::Duplicate(_) => "Duplicate",
            SheetKind::Delete { .. } => "Delete",
        };
        let body = match &self.kind {
            SheetKind::Delete { id, unsaved } => div()
                .id(FLOW_SHEET_SENTENCE_ID)
                .test_support()
                .child(Label::new(delete_question(id, *unsaved)))
                .into_any_element(),
            SheetKind::New(_) | SheetKind::Duplicate(_) => v_flex()
                .gap_2()
                .child(
                    div()
                        .id(FLOW_SHEET_INPUT_ID)
                        .test_support()
                        .child(TextInput::new(&self.input)),
                )
                .when(matches!(self.kind, SheetKind::New(_)), |this| {
                    this.child(h_flex().gap_1().children(Start::ALL.iter().map(|&start| {
                        Button::new(start_choice_id(start))
                            .label(start.label())
                            .selected(start == self.start)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start = start;
                                cx.notify();
                            }))
                    })))
                })
                .children(self.sentence.as_ref().map(|sentence| {
                    div()
                        .id(FLOW_SHEET_SENTENCE_ID)
                        .test_support()
                        .text_sm()
                        .child(Label::new(sentence.clone()))
                }))
                .into_any_element(),
        };
        v_flex()
            .id(FLOW_SHEET_ID)
            .test_support()
            .gap_3()
            .child(body)
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new(FLOW_SHEET_CANCEL_ID)
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(FLOW_SHEET_OK_ID)
                            .label(ok_label)
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.ok(window, cx))),
                    ),
            )
    }
}

// ---------------------------------------------------------------------- drawing

/// The bar: the picker, New flow… and More.
pub(crate) fn bar(
    panel: &FlowPanel,
    title: String,
    border: gpui_kit::Hsla,
    cx: &mut Context<FlowPanel>,
) -> impl IntoElement {
    let flows = panel.flows_state().read(cx);
    let ready = ready(flows);
    let picker = panel.picker();
    h_flex()
        .flex_none()
        .w_full()
        .px_3()
        .py_2()
        .gap_2()
        .border_b_1()
        .border_color(border)
        .child(
            div()
                .id(super::flow_panel::FLOW_TITLE_ID)
                .test_support()
                .role(Role::Button)
                .aria_label(title.clone())
                .track_focus(&picker.button)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.toggle_picker(window, cx)))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        this.toggle_picker(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Label::new(format!("{title} ▾"))),
        )
        .child(div().flex_1())
        .child(
            Button::new(FLOW_NEW_ID)
                .label(NEW_FLOW)
                .disabled(!ready)
                .tooltip(if ready { NEW_FLOW } else { NOT_READY })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_new(Start::Empty, window, cx);
                })),
        )
        .child(
            div()
                .id(FLOW_MORE_ID)
                .test_support()
                .role(Role::Button)
                .aria_label("More")
                .track_focus(&picker.more_button)
                .px_2()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.toggle_more(window, cx)))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        this.toggle_more(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Label::new("More ▾")),
        )
}

/// The picker's list, drawn over the page.
pub(crate) fn picker_list(panel: &FlowPanel, cx: &mut Context<FlowPanel>) -> impl IntoElement {
    let flows = panel.flows_state().read(cx);
    let rows = picker_rows(flows);
    let lines = picker_lines(flows);
    let failed = flows.list_failed() || (flows.list().is_none() && !panel.is_connected(cx));
    let state = match flows.list() {
        Some(_) => None,
        None if failed => Some(LIST_FAILED),
        None => Some(READING),
    };
    let picker = panel.picker();
    let shown = panel.shown_id().map(str::to_owned);
    v_flex()
        .id(FLOW_PICKER_LIST_ID)
        .test_support()
        // Over the backdrop: a press in the list is the list's alone.
        .occlude()
        .role(Role::ListBox)
        .track_focus(&picker.focus)
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.picker_key(event, window, cx);
        }))
        .absolute()
        .top(px(44.))
        .left(px(12.))
        .w(px(420.))
        .max_h(px(420.))
        .overflow_y_scroll()
        .p_2()
        .gap_1()
        .bg(cx.theme_background())
        .border_1()
        .children(state.map(|text| Label::new(text)))
        .when(failed, |this| {
            this.child(
                Button::new(FLOW_PICKER_TRY_AGAIN_ID)
                    .label(TRY_AGAIN)
                    .on_click(cx.listener(|this, _, _, cx| this.try_again(cx))),
            )
        })
        .children(rows.into_iter().enumerate().map(|(at, row)| {
            let chosen = row.clone();
            let ticked = shown.as_deref() == Some(row.id.as_str());
            let words = row_words(&row, flows.list().is_some());
            div()
                .id(flow_row_id(&row.id))
                .test_support()
                .role(Role::ListBoxOption)
                .aria_label(words.join(", "))
                .when(at == picker.selected, |this| this.border_1())
                .cursor_pointer()
                .on_click(
                    cx.listener(move |this, _, window, cx| this.choose_row(&chosen, window, cx)),
                )
                .child(Label::new(format!(
                    "{}{}",
                    if ticked { "✓ " } else { "" },
                    words.join(" · ")
                )))
        }))
        .children(lines.into_iter().map(Label::new))
}

/// A row's words: its lamp, its id, where it is kept, its edits and its description's first
/// line. Before the list is read, a draft says its id and `Unsaved changes` alone.
pub fn row_words(row: &FlowRow, listed: bool) -> Vec<String> {
    if !listed {
        return vec![row.id.clone(), UNSAVED_CHANGES.to_owned()];
    }
    let mut words = vec![row.lamp.text(), row.id.clone()];
    if !row.place.is_empty() && row.lamp != Lamp::NotSaved {
        words.push(row.place.clone());
    }
    if !row.can_open && row.can_open_pull_request {
        words.push(OPEN_PULL_REQUEST.to_owned());
    }
    if row.unsaved && row.lamp != Lamp::NotSaved {
        words.push(UNSAVED_CHANGES.to_owned());
    }
    if let Some(description) = &row.description {
        words.push(description.clone());
    }
    words
}

/// One of More's entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoreAct {
    Duplicate,
    Import,
    Export,
    Fetch,
    PullRequest,
    Delete,
}

/// An entry of More as drawn: its act, element id, words, whether it is on, and why not.
struct MoreEntry {
    act: MoreAct,
    id: &'static str,
    label: &'static str,
    on: bool,
    why: &'static str,
}

/// More's entries, in order, each on or off with its reason.
fn more_entries(panel: &FlowPanel, cx: &App) -> Vec<MoreEntry> {
    let flows = panel.flows_state().read(cx);
    let ready = ready(flows);
    let shown = panel.shown_id().is_some();
    let fetching = panel.picker().fetching;
    // Delete waits for the kept files and the list, and follows the row: a deletion not merged
    // has nothing left to delete.
    let row = panel
        .shown_id()
        .and_then(|id| picker_rows(flows).into_iter().find(|row| row.id == id));
    let deletable = ready && row.as_ref().is_some_and(|row| row.can_delete);
    let why_not = |on_shown: bool| {
        if !shown {
            NO_FLOW_SHOWN
        } else if !ready && on_shown {
            NOT_READY
        } else {
            NOT_DELETABLE
        }
    };
    let (import, export, pull_request, pr_why) = super::flow_files::more_state(panel, cx);
    let entry = |act, id, label, on, why| MoreEntry {
        act,
        id,
        label,
        on,
        why,
    };
    vec![
        entry(
            MoreAct::Duplicate,
            FLOW_DUPLICATE_ID,
            "Duplicate…",
            shown && ready,
            if shown { NOT_READY } else { NO_FLOW_SHOWN },
        ),
        entry(
            MoreAct::Import,
            super::flow_files::FLOW_IMPORT_ID,
            "Import…",
            import,
            NOT_READY,
        ),
        entry(
            MoreAct::Export,
            super::flow_files::FLOW_EXPORT_ID,
            "Export…",
            export,
            NO_FLOW_SHOWN,
        ),
        entry(
            MoreAct::Fetch,
            FLOW_FETCH_ID,
            if fetching { FETCHING } else { "Fetch" },
            !fetching,
            FETCHING,
        ),
        entry(
            MoreAct::PullRequest,
            super::flow_files::FLOW_PULL_REQUEST_ID,
            "Open pull request",
            pull_request,
            pr_why,
        ),
        entry(
            MoreAct::Delete,
            FLOW_DELETE_ID,
            "Delete…",
            deletable,
            why_not(true),
        ),
    ]
}

impl FlowPanel {
    /// Runs More's entry `act`, when it is on.
    pub(crate) fn run_more(&mut self, act: MoreAct, window: &mut Window, cx: &mut Context<Self>) {
        let on = more_entries(self, cx)
            .iter()
            .any(|entry| entry.act == act && entry.on);
        if !on {
            return;
        }
        self.close_popovers(window, cx);
        match act {
            MoreAct::Duplicate => self.open_duplicate(window, cx),
            MoreAct::Import => self.import(cx),
            MoreAct::Export => self.export(cx),
            MoreAct::Fetch => self.fetch(cx),
            MoreAct::PullRequest => {
                if let Some(id) = self.shown_id().map(str::to_owned) {
                    self.open_pull_request(id, window, cx);
                }
            }
            MoreAct::Delete => self.open_delete(window, cx),
        }
    }

    /// More's keys: Up and Down move over its entries, Enter runs the one chosen, Esc closes it.
    pub(crate) fn more_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries = more_entries(self, cx);
        let count = entries.len();
        match event.keystroke.key.as_str() {
            "down" => {
                let picker = self.picker_mut();
                picker.more_selected = (picker.more_selected + 1).min(count - 1);
            }
            "up" => {
                let picker = self.picker_mut();
                picker.more_selected = picker.more_selected.saturating_sub(1);
            }
            "enter" | "space" => {
                let at = self.picker_mut().more_selected;
                if let Some(entry) = entries.get(at) {
                    self.run_more(entry.act, window, cx);
                }
            }
            "escape" => self.close_popovers(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// More's entries, drawn over the page: each reached by Up, Down and Enter; one that is off
/// says why.
pub(crate) fn more_list(panel: &FlowPanel, cx: &mut Context<FlowPanel>) -> impl IntoElement {
    let entries = more_entries(panel, cx);
    let picker = panel.picker();
    v_flex()
        .id(FLOW_MORE_LIST_ID)
        .test_support()
        // Over the backdrop: a press in the list is the list's alone.
        .occlude()
        .role(Role::Menu)
        .track_focus(&picker.more_focus)
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.more_key(event, window, cx);
        }))
        .absolute()
        .top(px(44.))
        .right(px(12.))
        .w(px(240.))
        .p_2()
        .gap_1()
        .bg(cx.theme_background())
        .border_1()
        .children(entries.into_iter().enumerate().map(|(at, entry)| {
            let act = entry.act;
            let words = if entry.on {
                entry.label.to_owned()
            } else {
                format!("{} ({})", entry.label, entry.why)
            };
            div()
                .id(entry.id)
                .test_support()
                .role(Role::MenuItem)
                .aria_label(words.clone())
                .px_2()
                .py_1()
                .when(at == picker.more_selected, |this| this.border_1())
                .when(entry.on, |this| this.cursor_pointer())
                .on_click(cx.listener(move |this, _, window, cx| this.run_more(act, window, cx)))
                .child(Label::new(words))
        }))
}

/// Behind an open list: a press anywhere else closes it.
pub(crate) fn backdrop(cx: &mut Context<FlowPanel>) -> impl IntoElement {
    div()
        .id(FLOW_POPOVER_BACKDROP_ID)
        .test_support()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .on_mouse_down(
            gpui_kit::MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.close_popovers(window, cx);
                cx.stop_propagation();
            }),
        )
}

/// What the view offers with no flows: the four starts, each opening New flow.
pub(crate) fn starts(cx: &mut Context<FlowPanel>) -> impl IntoElement {
    h_flex().gap_2().children(Start::ALL.iter().map(|&start| {
        Button::new(start_button_id(start))
            .label(start.label())
            .on_click(cx.listener(move |this, _, window, cx| this.open_new(start, window, cx)))
    }))
}

/// The theme's background for a popover, read through the center's region.
trait ThemeBackground {
    fn theme_background(&self) -> gpui_kit::Hsla;
}

impl ThemeBackground for App {
    fn theme_background(&self) -> gpui_kit::Hsla {
        helmsmith_desktop::theme_adapter::region_token_paint(
            None,
            helmsmith_desktop::theme_adapter::Region::Center,
            "popover",
            self,
        )
    }
}

/// The view's notice line, when Delete, Fetch or a pull request was refused.
pub(crate) fn notice(panel: &FlowPanel) -> Option<impl IntoElement> {
    panel.picker().notice.as_ref().map(|text| {
        div()
            .id(FLOW_NOTICE_ID)
            .test_support()
            .px_3()
            .py_1()
            .text_sm()
            .child(Label::new(text.clone()))
    })
}
