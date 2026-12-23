//! One row of the Routines list: the runtime's shape, the label on one clean
//! line, the schedule and the flow type, the next time or Paused, the last
//! run's state, the runs that need the person, the marks, Run now, and for a
//! scheduled routine a switch. Greyed while not connected.

use crate::views::routines_paint::RoutinesPaint;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, ElementId, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use helmsmith_desktop::views::status_dot::status_dot;
use helmsmith_desktop_model::banners::{DotFill, DotStyle};
use helmsmith_protocol::ids::RoutineId;
use helmsmith_routines_model::list_vm::{
    RoutineRowVm, CHANGED_OUTSIDE_TEXT, NEWER_TEXT, RUN_NOW_LABEL,
};

use crate::views::routines_view::routine_row_id;

/// What a press on a row's part calls, with the routine's id.
pub type OnRoutine = Rc<dyn Fn(RoutineId, &mut Window, &mut App)>;
/// What the switch calls, with the routine's id and the state asked for.
pub type OnEnabled = Rc<dyn Fn(RoutineId, bool, &mut Window, &mut App)>;

/// What a row's parts call, with the routine's id.
pub struct RowActions {
    pub select: OnRoutine,
    pub run_now: OnRoutine,
    pub set_enabled: OnEnabled,
}

/// The element id of a row's Run now.
pub fn row_run_now_id(id: RoutineId) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-run-now-{id}")))
}

/// The element id of a row's switch.
pub fn row_switch_id(id: RoutineId) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-switch-{id}")))
}

/// The element id of a row's next time, or Paused.
pub fn row_next_id(id: RoutineId) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-next-{id}")))
}

/// The element id of a row's runs that need the person.
pub fn row_needs_you_id(id: RoutineId) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-needs-you-{id}")))
}

/// The element id of a row's schedule and flow type.
pub fn row_schedule_id(id: RoutineId) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-schedule-{id}")))
}

/// The row of `row`: selected, its switch waiting for an answer when
/// `toggling`, its Run now tracking `run_now_focus` (never a tab stop: Tab
/// goes from the list to the detail).
pub fn routine_row(
    row: &RoutineRowVm,
    selected: bool,
    toggling: bool,
    run_now_focus: FocusHandle,
    actions: &RowActions,
    paint: RoutinesPaint,
) -> impl IntoElement {
    let id = row.id;
    let muted = paint.muted_foreground;
    let (select, run_now, set_enabled) = (
        actions.select.clone(),
        actions.run_now.clone(),
        actions.set_enabled.clone(),
    );
    let enabled = row.enabled;
    let dot = status_dot(
        DotStyle {
            token: "status-idle",
            fill: DotFill::Solid,
            dimmed: row.greyed,
        },
        row.shape,
        8.,
        muted,
    );
    h_flex()
        .id(routine_row_id(id))
        .role(Role::ListBoxOption)
        .test_support()
        .aria_label(row.label.clone())
        .aria_selected(selected)
        .w_full()
        .px_3()
        .py_2()
        .gap_2()
        .items_start()
        .when(selected, |this| this.bg(paint.accent))
        .when(row.greyed, |this| this.opacity(0.6))
        .on_click(move |_, window, cx| select(id, window, cx))
        .child(div().pt_1().child(dot))
        .child(row_lines(row, paint))
        .child(
            v_flex()
                .gap_1()
                .items_end()
                .child(
                    Button::new(row_run_now_id(id))
                        .xsmall()
                        .label(RUN_NOW_LABEL)
                        .track_focus(&run_now_focus)
                        .tab_stop(false)
                        .disabled(!row.can_run_now)
                        .on_click(move |_, window, cx| run_now(id, window, cx)),
                )
                .when(row.scheduled, |this| {
                    this.child(
                        Switch::new(row_switch_id(id))
                            .checked(enabled)
                            .tab_stop(false)
                            .disabled(row.greyed || toggling)
                            .accessibility_label(row.label.clone())
                            .on_click(move |_, window, cx| set_enabled(id, !enabled, window, cx)),
                    )
                }),
        )
}

/// A row's lines: the label, the schedule and flow type, the next time, the
/// last run, the runs that need the person, and the marks.
fn row_lines(row: &RoutineRowVm, paint: RoutinesPaint) -> impl IntoElement {
    let id = row.id;
    let muted = paint.muted_foreground;
    let marks: Vec<&'static str> = [
        row.newer.then_some(NEWER_TEXT),
        row.changed_outside.then_some(CHANGED_OUTSIDE_TEXT),
    ]
    .into_iter()
    .flatten()
    .collect();
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(Label::new(row.label.clone()).truncate())
        .child(
            div()
                .id(row_schedule_id(id))
                .test_support()
                .text_xs()
                .text_color(muted)
                .aria_label(format!("{} · {}", row.schedule, row.flow_type))
                .child(Label::new(format!("{} · {}", row.schedule, row.flow_type))),
        )
        .children(row.next.clone().map(|next| {
            div()
                .id(row_next_id(id))
                .test_support()
                .text_xs()
                .text_color(muted)
                .aria_label(next.clone())
                .child(Label::new(next))
        }))
        .children(
            row.last_run
                .clone()
                .map(|state| Label::new(state).text_xs().text_color(muted)),
        )
        .children(row.needs_you.clone().map(|words| {
            div()
                .id(row_needs_you_id(id))
                .test_support()
                .text_xs()
                .text_color(paint.warning)
                .aria_label(words.clone())
                .child(Label::new(words))
        }))
        .children(
            marks
                .into_iter()
                .map(|mark| Label::new(mark).text_xs().text_color(muted)),
        )
}
