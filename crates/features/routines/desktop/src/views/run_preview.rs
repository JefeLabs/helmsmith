//! Run now's preview, in place of the Routines view's detail: the composed
//! message, the repository and the others, where the run works, then
//! `Run now` and `Cancel`. `Run now` starts the run; its answer is kept and
//! the preview closes. A refusal (of the preview or of the run) shows the
//! daemon's sentence and keeps the preview open. The preview takes the
//! keyboard on its `Run now`; Escape is `Cancel`.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyBinding, ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _,
    Task, TestSupportExt as _, Window,
};
use helmsmith_agents_desktop::shell_state::agents::AgentsOf;
use helmsmith_protocol::ids::RoutineId;
use helmsmith_protocol::routine::{RoutineRun, RunPreview};
use helmsmith_routines_model::preview_vm::{
    preview_title, preview_vm, RunPreviewVm, PREVIEW_CANCEL_LABEL, PREVIEW_RUN_LABEL,
    PREVIEW_SILENT_TEXT,
};

use crate::link::routines::RoutineCommandsOf;
use crate::link::LinkError;
use crate::model::Action;
use crate::routines::RoutinesAction;
use crate::shell_state::{ShellDispatcher, ShellServices};
use crate::views::answered;
use crate::views::routine_form::line;

gpui_kit::actions!(
    helmsmith_routines,
    [
        /// Close Run now's preview, running nothing.
        CancelRunPreview,
    ]
);

/// Key context of the preview.
pub const PREVIEW_CONTEXT: &str = "RunPreview";
/// Element ids of the preview's parts.
pub const PREVIEW_ID: &str = "run-preview";
pub const PREVIEW_TITLE_ID: &str = "run-preview-title";
pub const PREVIEW_MESSAGE_ID: &str = "run-preview-message";
pub const PREVIEW_REPOSITORY_ID: &str = "run-preview-repository";
pub const PREVIEW_ALSO_ID: &str = "run-preview-also";
pub const PREVIEW_PLACE_ID: &str = "run-preview-place";
pub const PREVIEW_SAID_ID: &str = "run-preview-said";
pub const PREVIEW_RUN_ID: &str = "run-preview-run";
pub const PREVIEW_CANCEL_ID: &str = "run-preview-cancel";

/// The preview's keys.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "escape",
        CancelRunPreview,
        Some(PREVIEW_CONTEXT),
    )]);
}

/// What the preview tells the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewEvent {
    /// The preview closed: a run started, or Cancel.
    Closed,
}

/// Run now's preview of one routine.
pub struct RunPreviewView {
    services: ShellServices,
    routine: RoutineId,
    title: String,
    shown: Option<RunPreviewVm>,
    /// A refusal's sentence, or what no answer says.
    said: Option<String>,
    focus: FocusHandle,
    run_focus: FocusHandle,
    asking: Option<Task<()>>,
    running: Option<Task<()>>,
}

impl EventEmitter<PreviewEvent> for RunPreviewView {}

impl Focusable for RunPreviewView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RunPreviewView {
    /// The preview of routine `routine`, labelled `label`: it asks the daemon
    /// at once.
    pub fn new(
        services: ShellServices,
        routine: RoutineId,
        label: &str,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            services,
            routine,
            title: preview_title(label),
            shown: None,
            said: None,
            focus: cx.focus_handle(),
            run_focus: cx.focus_handle(),
            asking: None,
            running: None,
        };
        view.ask(label.to_owned(), cx);
        view
    }

    /// `Run now`'s focus, which the preview takes.
    pub fn run_focus(&self) -> &FocusHandle {
        &self.run_focus
    }

    fn ask(&mut self, label: String, cx: &mut Context<Self>) {
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.routine_commands()
                    .map(|commands| commands.preview_run(self.routine)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        tracing::debug!(routine = %self.routine, "run now: preview asked");
        let timer = cx.background_executor().timer(timeout);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| this.previewed(&label, answer, cx));
        }));
    }

    fn previewed(
        &mut self,
        label: &str,
        answer: Option<Result<RunPreview, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        self.asking = None;
        match answer {
            Some(Ok(preview)) => {
                let repos = self.services.agents().read(cx).repos().to_vec();
                self.shown = Some(preview_vm(label, &preview, &repos));
                tracing::debug!(routine = %self.routine, "run now: previewed");
            }
            Some(Err(error)) => {
                tracing::warn!(routine = %self.routine, error = %error.logged(), "run now: preview refused");
                self.said = Some(helmsmith_desktop::view_models::command_error_text(&error));
            }
            None => {
                tracing::warn!(routine = %self.routine, "run now: preview not answered");
                self.said = Some(PREVIEW_SILENT_TEXT.to_owned());
            }
        }
        cx.notify();
    }

    /// `Run now`: starts the run; its answer is kept and the preview closes.
    pub fn run(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.shown.is_none() {
            return;
        }
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.routine_commands()
                    .map(|commands| commands.run_routine(self.routine)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        tracing::debug!(routine = %self.routine, "run now: run sent");
        self.said = None;
        let timer = cx.background_executor().timer(timeout);
        self.running = Some(cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| this.ran(answer, cx));
        }));
        cx.notify();
    }

    fn ran(&mut self, answer: Option<Result<RoutineRun, LinkError>>, cx: &mut Context<Self>) {
        self.running = None;
        match answer {
            Some(Ok(run)) => {
                tracing::debug!(routine = %self.routine, run = %run.id, "run now: started");
                ShellDispatcher::dispatch(
                    &self.services,
                    Action::feature(RoutinesAction::RunChanged(Box::new(run))),
                    cx,
                );
                cx.emit(PreviewEvent::Closed);
            }
            Some(Err(error)) => {
                tracing::warn!(routine = %self.routine, error = %error.logged(), "run now: refused");
                self.said = Some(helmsmith_desktop::view_models::command_error_text(&error));
            }
            None => {
                tracing::warn!(routine = %self.routine, "run now: not answered");
                self.said = Some(PREVIEW_SILENT_TEXT.to_owned());
            }
        }
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        tracing::debug!(routine = %self.routine, "run now: cancelled");
        cx.emit(PreviewEvent::Closed);
    }

    fn on_cancel(&mut self, _: &CancelRunPreview, _: &mut Window, cx: &mut Context<Self>) {
        self.cancel(cx);
    }
}

impl RunPreviewView {
    /// The preview's colours, read through the center's region.
    fn paint(&self, cx: &App) -> crate::views::routines_paint::RoutinesPaint {
        crate::views::routines_paint::RoutinesPaint::of(&self.services, cx)
    }
}

impl Render for RunPreviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = self.paint(cx).muted_foreground;
        let (run, cancel) = (cx.entity().downgrade(), cx.entity().downgrade());
        let can_run = self.shown.is_some() && self.running.is_none();
        v_flex()
            .id(PREVIEW_ID)
            .test_support()
            .key_context(PREVIEW_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_cancel))
            .size_full()
            .p_4()
            .gap_3()
            .child(
                div()
                    .id(PREVIEW_TITLE_ID)
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(self.title.clone())
                    .text_lg()
                    .child(Label::new(self.title.clone())),
            )
            .when_some(self.shown.clone(), |this, vm| {
                this.child(
                    div()
                        .id(PREVIEW_MESSAGE_ID)
                        .test_support()
                        .aria_label(vm.message.clone())
                        .max_h_64()
                        .overflow_y_scroll()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(self.paint(cx).border)
                        .font_family("monospace")
                        .text_sm()
                        .child(Label::new(vm.message.clone())),
                )
                .child(line(PREVIEW_REPOSITORY_ID, vm.repository.clone(), muted))
                .children(
                    vm.also
                        .clone()
                        .map(|also| line(PREVIEW_ALSO_ID, also, muted)),
                )
                .child(line(PREVIEW_PLACE_ID, vm.place, muted))
            })
            .children(
                self.said
                    .clone()
                    .map(|said| line(PREVIEW_SAID_ID, said, self.paint(cx).danger)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new(PREVIEW_CANCEL_ID)
                            .small()
                            .label(PREVIEW_CANCEL_LABEL)
                            .on_click(move |_, _, cx| {
                                let _ = cancel.update(cx, |this, cx| this.cancel(cx));
                            }),
                    )
                    .child(
                        Button::new(PREVIEW_RUN_ID)
                            .small()
                            .primary()
                            .label(PREVIEW_RUN_LABEL)
                            .track_focus(&self.run_focus)
                            .disabled(!can_run)
                            .on_click(move |_, _, cx| {
                                let _ = run.update(cx, |this, cx| this.run(cx));
                            }),
                    ),
            )
    }
}
