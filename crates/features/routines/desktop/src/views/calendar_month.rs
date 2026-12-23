//! The calendar's month, drawn from its [`MonthVm`]: the weekday names, then
//! one row of seven cells per week. Each cell shows its day, the daemon's
//! count for it and its marks; days outside the month are muted and today
//! is outlined. Each cell is a list box option named by its text.

use std::rc::Rc;

use chrono::NaiveDate;
use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use helmsmith_routines_model::calendar_month_vm::{CellVm, DayMark, MonthVm};

use crate::views::calendar_week::WeekPaint;

pub const WEEK_ID: &str = "calendar-week";
pub const MONTH_ID: &str = "calendar-month";
/// A cell's height.
const CELL_HEIGHT: f32 = 84.;

/// A day's cell: `calendar-cell-{YYYY-MM-DD}`.
pub fn cell_id(date: NaiveDate) -> ElementId {
    ElementId::Name(SharedString::from(format!("calendar-cell-{date}")))
}

/// A click on a day's cell.
pub type CellClick = Rc<dyn Fn(NaiveDate, &mut Window, &mut App)>;

/// The token a mark is painted in.
fn mark_token(mark: DayMark) -> &'static str {
    match mark {
        DayMark::Trouble | DayMark::OverLimit => "status-error",
        DayMark::Waiting => "status-info",
        DayMark::BusyHour | DayMark::NearLimit => "status-warn",
    }
}

/// The weekday names and the weeks.
pub fn month(
    vm: &MonthVm,
    selected: NaiveDate,
    paint: &WeekPaint,
    click: &CellClick,
) -> impl IntoElement {
    let names = vm.weeks.first().map_or_else(Vec::new, |week| {
        week.iter()
            .map(|cell| cell.date.format("%a").to_string())
            .collect()
    });
    v_flex()
        .w_full()
        .child(
            h_flex()
                .w_full()
                .border_b_1()
                .border_color(paint.border)
                .children(names.into_iter().map(|name| {
                    div()
                        .flex_1()
                        .px_2()
                        .py_1()
                        .text_sm()
                        .text_color(paint.muted)
                        .child(Label::new(name))
                })),
        )
        .children(vm.weeks.iter().map(|week| {
            h_flex().w_full().children(
                week.iter()
                    .map(|cell| cell_element(cell, cell.date == selected, paint, click)),
            )
        }))
}

fn cell_element(
    cell: &CellVm,
    selected: bool,
    paint: &WeekPaint,
    click: &CellClick,
) -> impl IntoElement {
    let text = SharedString::from(cell.text.clone());
    let tip = text.clone();
    let date = cell.date;
    let click = click.clone();
    v_flex()
        .id(cell_id(date))
        .test_support()
        .role(Role::ListBoxOption)
        .aria_label(text)
        .aria_selected(selected)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .flex_1()
        .min_w_0()
        .h(px(CELL_HEIGHT))
        .p_1()
        .gap_1()
        .border_1()
        .border_color(paint.border)
        .when(cell.today, |this| {
            this.border_color(paint.token("status-info"))
        })
        .when(selected, |this| this.bg(paint.accent))
        .when(!cell.in_month, |this| this.text_color(paint.muted))
        .on_click(move |_, window, cx| click(date, window, cx))
        .child(
            h_flex()
                .justify_between()
                .text_sm()
                .child(Label::new(date.format("%-d").to_string()))
                .child(Label::new(cell.count.clone())),
        )
        .child(h_flex().gap_1().children(cell.marks.iter().map(|mark| {
            div()
                .size(px(8.))
                .rounded_full()
                .bg(paint.token(mark_token(*mark)))
        })))
}
