//! A routine's History, under its detail's buttons: one row per run, newest
//! first, with when, who, its state's sentence, and `Cancel`, `Open chat`
//! and `Open intent` where they apply; `Show older` while the daemon has
//! older runs.

use crate::views::routines_paint::RoutinesPaint;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use helmsmith_protocol::ids::{AgentId, IntentId, RoutineRunId};
use helmsmith_routines_model::history_vm::{
    RunRowVm, CANCEL_RUN_LABEL, HISTORY_LABEL, NO_RUNS_TEXT, OPEN_CHAT_LABEL, OPEN_INTENT_LABEL,
    SHOW_OLDER_LABEL, WORK_TIP_TEXT, WORK_WAITING_MARK,
};

use crate::views::routine_form::line;

/// Element ids of History's parts.
pub const HISTORY_ID: &str = "routine-history";
pub const NO_RUNS_ID: &str = "routine-history-empty";
pub const SHOW_OLDER_ID: &str = "routine-history-older";

fn named(kind: &str, run: RoutineRunId) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-history-{kind}-{run}")))
}

/// A run's row.
pub fn history_row_id(run: RoutineRunId) -> ElementId {
    named("row", run)
}

/// A run's sentence.
pub fn history_sentence_id(run: RoutineRunId) -> ElementId {
    named("sentence", run)
}

/// A run's Cancel.
pub fn history_cancel_id(run: RoutineRunId) -> ElementId {
    named("cancel", run)
}

/// A run's Open chat.
pub fn history_chat_id(run: RoutineRunId) -> ElementId {
    named("chat", run)
}

/// A run's Open intent.
pub fn history_intent_id(run: RoutineRunId) -> ElementId {
    named("intent", run)
}

/// What Cancel's refusal said on a run's row.
pub fn history_said_id(run: RoutineRunId) -> ElementId {
    named("said", run)
}

/// A run's work mark.
pub fn history_work_id(run: RoutineRunId) -> ElementId {
    named("work", run)
}

/// What a press calls with `T`.
pub type OnPress<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;
/// What Show older calls.
pub type OnOlder = Rc<dyn Fn(&mut Window, &mut App)>;

/// What History's buttons call.
pub struct HistoryActions {
    pub cancel: OnPress<RoutineRunId>,
    pub chat: OnPress<AgentId>,
    pub intent: OnPress<IntentId>,
    pub older: OnOlder,
}

/// History: its rows, what Cancel's refusals said, and Show older while
/// `more`.
pub fn history(
    rows: &[RunRowVm],
    more: bool,
    said: &HashMap<RoutineRunId, String>,
    actions: &HistoryActions,
    paint: RoutinesPaint,
) -> AnyElement {
    let muted = paint.muted_foreground;
    v_flex()
        .id(HISTORY_ID)
        .test_support()
        .gap_2()
        .pt_2()
        .child(Label::new(HISTORY_LABEL).text_sm().text_color(muted))
        .when(rows.is_empty(), |this| {
            this.child(line(NO_RUNS_ID, NO_RUNS_TEXT, muted))
        })
        .children(
            rows.iter()
                .map(|row| run_row(row, said.get(&row.id), actions, paint)),
        )
        .when(more, |this| {
            let older = actions.older.clone();
            this.child(
                Button::new(SHOW_OLDER_ID)
                    .xsmall()
                    .ghost()
                    .label(SHOW_OLDER_LABEL)
                    .on_click(move |_, window, cx| older(window, cx)),
            )
        })
        .into_any_element()
}

fn run_row(
    row: &RunRowVm,
    said: Option<&String>,
    actions: &HistoryActions,
    paint: RoutinesPaint,
) -> AnyElement {
    let muted = paint.muted_foreground;
    let id = row.id;
    let buttons = h_flex()
        .gap_1()
        .when(row.cancel, |this| {
            let cancel = actions.cancel.clone();
            this.child(
                Button::new(history_cancel_id(id))
                    .xsmall()
                    .label(CANCEL_RUN_LABEL)
                    .on_click(move |_, window, cx| cancel(id, window, cx)),
            )
        })
        .when_some(row.chat, |this, agent| {
            let chat = actions.chat.clone();
            this.child(
                Button::new(history_chat_id(id))
                    .xsmall()
                    .label(OPEN_CHAT_LABEL)
                    .on_click(move |_, window, cx| chat(agent, window, cx)),
            )
        })
        .when_some(row.intent, |this, intent_id| {
            let intent = actions.intent.clone();
            this.child(
                Button::new(history_intent_id(id))
                    .xsmall()
                    .label(OPEN_INTENT_LABEL)
                    .on_click(move |_, window, cx| intent(intent_id, window, cx)),
            )
        });
    v_flex()
        .id(history_row_id(id))
        .test_support()
        .gap_0p5()
        .py_1()
        .border_b_1()
        .border_color(paint.border)
        .child(
            h_flex()
                .gap_2()
                .text_xs()
                .text_color(muted)
                .child(Label::new(row.when.clone()))
                .child(Label::new(row.who))
                .when(row.work_waiting, |this| {
                    this.child(
                        div()
                            .id(history_work_id(id))
                            .test_support()
                            .aria_label(WORK_WAITING_MARK)
                            .aria_description(WORK_TIP_TEXT)
                            .text_color(paint.warning)
                            .child(Label::new(WORK_WAITING_MARK)),
                    )
                }),
        )
        .child(line(
            history_sentence_id(id),
            row.sentence.clone(),
            paint.foreground,
        ))
        .children(said.map(|said| line(history_said_id(id), said.clone(), paint.danger)))
        .child(buttons)
        .into_any_element()
}
