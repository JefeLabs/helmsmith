//! What the Flows view draws: the header (the title, where the flow is kept, its description,
//! Save and Discard edits), the banner, the problem, the lines of `Cannot run here:`, the text
//! that was being typed, and the page; or, with no flow shown, what the list says.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input as TextInput;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, ClipboardItem, Context, Focusable as _, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};
use helmsmith_desktop::pages::{center_page, PageView};
use helmsmith_desktop::theme_adapter::{region_paint, region_token_paint, Region};
use helmsmith_flows_model::editor::{Banner, EditorVm};

use super::flow_panel::{
    banner_action_label, banner_button_id, FlowPanel, SaveFlow, CANNOT_RUN_HERE, FLOW_BANNER_ID,
    FLOW_DESCRIPTION_ID, FLOW_DISCARD_ID, FLOW_IN_MEMORY_ID, FLOW_LIST_TRY_AGAIN_ID,
    FLOW_NOT_RUN_ID, FLOW_PLACE_ID, FLOW_PROBLEM_ID, FLOW_SAVE_ID, FLOW_STATE_ID,
    FLOW_TYPED_COPY_ID, FLOW_TYPED_DISMISS_ID, FLOW_TYPED_ID, FLOW_VIEW_ID, IN_MEMORY, KEY_CONTEXT,
    LIST_FAILED, NO_FLOWS, READING, TRY_AGAIN, TYPED_TEXT,
};

/// The colours the view draws with, read through the center's region.
#[derive(Clone, Copy)]
pub(crate) struct Paint {
    pub background: Hsla,
    pub foreground: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub border: Hsla,
    pub destructive: Hsla,
}

impl Paint {
    fn of(panel: &FlowPanel, cx: &App) -> Self {
        let native = panel.services().appearance.read(cx).native_theme();
        let (background, foreground) = region_paint(native, Region::Center, cx);
        let token = |name| region_token_paint(native, Region::Center, name, cx);
        Self {
            background,
            foreground,
            muted: token("muted"),
            muted_foreground: token("muted-foreground"),
            border: token("border"),
            destructive: token("destructive"),
        }
    }
}

impl Render for FlowPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::of(self, cx);
        let not_held = self.flows_state().read(cx).not_held();
        let vm = self.shown_vm(cx);
        let title = vm
            .as_ref()
            .map_or_else(|| "Flows".to_owned(), |vm| vm.title.clone());
        let bar = super::flow_picker::bar(self, title, paint.border, cx);
        let notice = super::flow_picker::notice(self);
        let pull_request = super::flow_files::pull_request_view(self, cx);
        let body = match &vm {
            Some(vm) => {
                self.sync_description(vm, window, cx);
                self.shown_view(vm, paint, window, cx).into_any_element()
            }
            None => self.list_state(cx).into_any_element(),
        };
        let picker = self
            .picker()
            .open
            .then(|| super::flow_picker::picker_list(self, cx));
        let more = self
            .picker()
            .more_open
            .then(|| super::flow_picker::more_list(self, cx));
        v_flex()
            .id(FLOW_VIEW_ID)
            .test_support()
            .key_context(KEY_CONTEXT)
            .track_focus(self.focus())
            .on_action(cx.listener(|this, _: &SaveFlow, _, cx| this.save(cx)))
            .relative()
            .size_full()
            .bg(paint.background)
            .text_color(paint.foreground)
            .child(bar)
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
            .children(notice)
            .children(pull_request)
            .child(body)
            .when(picker.is_some() || more.is_some(), |this| {
                this.child(super::flow_picker::backdrop(cx))
            })
            .children(picker)
            .children(more)
    }
}

impl FlowPanel {
    /// What the view says with no flow shown: reading, none, or a read that failed.
    fn list_state(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.flows_state().read(cx);
        let failed = state.list_failed() || (state.list().is_none() && !self.is_connected(cx));
        let text = match state.list() {
            _ if failed => LIST_FAILED,
            Some(_) if state.kept().is_some() => NO_FLOWS,
            _ => READING,
        };
        let none = text == NO_FLOWS;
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
            .when(none, |this| this.child(super::flow_picker::starts(cx)))
    }

    /// The description field follows the flow while it does not have the keyboard.
    /// The description field follows the flow: while it does not have the keyboard, and
    /// whenever the flow's description moves away from what was last put in or typed in it
    /// (Discard edits, a new version), also while it has.
    fn sync_description(&mut self, vm: &EditorVm, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.description().clone();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let moved = *self.description_synced() != vm.description;
        if (moved || !focused) && input.read(cx).value().as_ref() != vm.description {
            let text = vm.description.clone();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        vm.description.clone_into(self.description_synced());
    }

    fn header(&self, vm: &EditorVm, paint: Paint, cx: &mut Context<Self>) -> impl IntoElement {
        let save_label = if vm.saving { "Saving…" } else { "Save" };
        h_flex()
            .flex_none()
            .w_full()
            .px_3()
            .py_2()
            .gap_3()
            .border_b_1()
            .border_color(paint.border)
            .child(
                div()
                    .id(FLOW_PLACE_ID)
                    .test_support()
                    .text_sm()
                    .text_color(paint.muted_foreground)
                    .child(Label::new(vm.place.clone())),
            )
            .child(
                div()
                    .id(FLOW_DESCRIPTION_ID)
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .child(TextInput::new(self.description()).disabled(!vm.can_edit)),
            )
            .child(
                Button::new(FLOW_DISCARD_ID)
                    .label("Discard edits")
                    .disabled(!vm.unsaved)
                    .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
            )
            .child(
                Button::new(FLOW_SAVE_ID)
                    .label(save_label)
                    .primary()
                    .disabled(!vm.can_save)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )
    }

    fn shown_view(
        &self,
        vm: &EditorVm,
        paint: Paint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let page = match self.page_or_refusal() {
            Ok(kind) => match center_page(&kind, paint.background, window, cx) {
                PageView::Shown(page) => page,
                PageView::Unavailable(text) => {
                    div().p_3().child(Label::new(text)).into_any_element()
                }
            },
            Err(text) => div().p_3().child(Label::new(text)).into_any_element(),
        };
        v_flex()
            .size_full()
            .child(self.header(vm, paint, cx))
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
            .children(vm.typed.as_ref().map(|typed| self.typed(typed, paint, cx)))
            .child(div().flex_1().min_h_0().w_full().child(page))
    }

    /// The text that was being typed, to copy.
    fn typed(&self, typed: &str, paint: Paint, cx: &mut Context<Self>) -> impl IntoElement {
        let copied = typed.to_owned();
        v_flex()
            .id(FLOW_TYPED_ID)
            .test_support()
            .px_3()
            .py_2()
            .gap_1()
            .bg(paint.muted)
            .child(Label::new(TYPED_TEXT))
            .child(Label::new(typed.to_owned()))
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new(FLOW_TYPED_COPY_ID).label("Copy").on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                        },
                    ))
                    .child(
                        Button::new(FLOW_TYPED_DISMISS_ID)
                            .label("Dismiss")
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss_typed(cx))),
                    ),
            )
    }

    fn banner(&self, banner: &Banner, paint: Paint, cx: &mut Context<Self>) -> impl IntoElement {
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
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(banner.text.clone())),
            )
            .children(banner.actions.iter().map(|&action| {
                let button = Button::new(banner_button_id(action))
                    .flex_none()
                    .label(banner_action_label(action))
                    .on_click(cx.listener(move |this, _, _, cx| this.pressed(action, cx)));
                if banner.actions.first() == Some(&action) {
                    button.primary()
                } else {
                    button
                }
            }))
    }
}
