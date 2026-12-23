//! The calendar's week, drawn from its [`WeekVm`]: the day headings with
//! their limit marks, then, scrolling, an hour gutter and seven day columns.
//! In each column the band strip sits at the left, the lanes after it and
//! busy windows as a bar at the right edge; the now line crosses today.
//!
//! Each block is a list box option named by its text, so its routine, time,
//! state and reason are read without a pointer, and its tooltip says the
//! same. A band's or More's list is drawn over its column from the block's
//! top.

use std::collections::HashMap;
use std::rc::Rc;

use chrono::NaiveDate;
use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, App, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};
use helmsmith_desktop::theme_adapter::{region_paint, region_token_paint, Region};
use helmsmith_routines_model::calendar_vm::{
    minute_text, BlockKind, BlockPlace, BlockVm, CalendarItem, DayVm, WeekVm, HOUR_HEIGHT,
};

use crate::shell_state::ShellServices;

pub const NOW_LINE_ID: &str = "calendar-now";
pub const LIST_ID: &str = "calendar-list";
/// The hour gutter's width.
const GUTTER: f32 = 56.;
/// The band strip's width in each column.
const STRIP: f32 = 36.;
/// The busy bar's width at a column's right edge.
const BUSY: f32 = 4.;
/// A band's fill.
const BAND_OPACITY: f32 = 0.3;

/// A block's element id: `calendar-block-{key}`.
pub fn block_id(key: &str) -> ElementId {
    ElementId::Name(SharedString::from(format!("calendar-block-{key}")))
}

/// A day column's: `calendar-day-{YYYY-MM-DD}`.
pub fn day_id(date: NaiveDate) -> ElementId {
    ElementId::Name(SharedString::from(format!("calendar-day-{date}")))
}

/// A busy window's part in a day.
pub fn busy_id(date: NaiveDate, top: u16) -> ElementId {
    ElementId::Name(SharedString::from(format!("calendar-busy-{date}-{top}")))
}

/// A day's limit mark, in its heading.
pub fn limit_id(date: NaiveDate) -> ElementId {
    ElementId::Name(SharedString::from(format!("calendar-limit-{date}")))
}

/// A row of a band's or More's list: `calendar-list-{key}`.
pub fn list_row_id(key: &str) -> ElementId {
    ElementId::Name(SharedString::from(format!("calendar-list-{key}")))
}

/// The pixels of a wall-clock minute down the grid.
pub fn minute_px(minute: u16) -> f32 {
    f32::from(minute) / 60. * HOUR_HEIGHT
}

/// The week's colours, read through the center's region.
#[derive(Clone)]
pub struct WeekPaint {
    pub background: Hsla,
    pub foreground: Hsla,
    pub border: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub popover: Hsla,
    tokens: HashMap<&'static str, Hsla>,
}

impl WeekPaint {
    pub fn of(services: &ShellServices, cx: &App) -> Self {
        let native = services.appearance.read(cx).native_theme();
        let (background, foreground) = region_paint(native, Region::Center, cx);
        let token = |name| region_token_paint(native, Region::Center, name, cx);
        let tokens = [
            "muted-foreground",
            "status-ok",
            "status-info",
            "status-warn",
            "status-error",
        ]
        .into_iter()
        .map(|name| (name, token(name)))
        .collect();
        Self {
            background,
            foreground,
            border: token("border"),
            muted: token("muted-foreground"),
            accent: token("accent"),
            popover: token("popover"),
            tokens,
        }
    }

    /// A token's colour; the muted one for a token not read.
    pub fn token(&self, name: &str) -> Hsla {
        self.tokens.get(name).copied().unwrap_or(self.muted)
    }
}

/// What the grid draws beside the week: the selection, the open list, and
/// whether the last answer is greyed.
pub struct WeekState<'a> {
    pub selected_day: NaiveDate,
    pub selected_block: usize,
    pub list_open: Option<&'a str>,
    pub list_row: usize,
    pub greyed: bool,
}

/// A click on a block of a date, at its place in the day's key order.
pub type BlockClick = Rc<dyn Fn(NaiveDate, usize, &mut Window, &mut App)>;
/// A click on a row of the open list, by its place.
pub type RowClick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// What a click on a block or a list row does.
#[derive(Clone)]
pub struct WeekActions {
    pub block: BlockClick,
    pub row: RowClick,
}

/// The day headings, with each day's limit mark.
pub fn headings(vm: &WeekVm, paint: &WeekPaint) -> impl IntoElement {
    h_flex()
        .w_full()
        .pl(px(GUTTER))
        .border_b_1()
        .border_color(paint.border)
        .children(vm.days.iter().map(|day| heading(day, paint)))
}

fn heading(day: &DayVm, paint: &WeekPaint) -> impl IntoElement {
    h_flex()
        .flex_1()
        .min_w_0()
        .px_2()
        .py_1()
        .gap_1()
        .items_center()
        .text_sm()
        .when(day.today, |this| {
            this.text_color(paint.token("status-info"))
        })
        .child(Label::new(day.heading.clone()).truncate())
        .children(day.limit.as_ref().map(|limit| {
            let token = if limit.over {
                "status-error"
            } else {
                "status-warn"
            };
            let text = SharedString::from(limit.text.clone());
            div()
                .id(limit_id(day.date))
                .test_support()
                .size(px(8.))
                .rounded_full()
                .bg(paint.token(token))
                .aria_label(text.clone())
                .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        }))
}

/// The hour gutter and the seven columns, `24 × HOUR_HEIGHT` tall.
pub fn body(
    vm: &WeekVm,
    state: &WeekState<'_>,
    paint: &WeekPaint,
    actions: &WeekActions,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .h(px(24. * HOUR_HEIGHT))
        .flex_none()
        .items_start()
        .when(state.greyed, |this| this.opacity(0.6))
        .child(gutter(paint))
        .children(vm.days.iter().enumerate().map(|(index, day)| {
            let now = vm.now.filter(|now| now.day == index).map(|now| now.minute);
            day_column(day, now, state, paint, actions)
        }))
}

fn gutter(paint: &WeekPaint) -> impl IntoElement {
    v_flex()
        .flex_none()
        .w(px(GUTTER))
        .h_full()
        .children((0u16..24).map(|hour| {
            div()
                .h(px(HOUR_HEIGHT))
                .px_1()
                .text_xs()
                .text_color(paint.muted)
                .child(Label::new(minute_text(hour * 60)))
        }))
}

fn day_column(
    day: &DayVm,
    now: Option<u16>,
    state: &WeekState<'_>,
    paint: &WeekPaint,
    actions: &WeekActions,
) -> AnyElement {
    let selected = (day.date == state.selected_day).then_some(state.selected_block);
    let open = state
        .list_open
        .and_then(|key| day.blocks.iter().find(|block| block.key == key));
    div()
        .id(day_id(day.date))
        .test_support()
        .role(Role::ListBox)
        .aria_label(day.heading.clone())
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .border_l_1()
        .border_color(paint.border)
        .children((1u16..24).map(|hour| {
            div()
                .absolute()
                .top(px(minute_px(hour * 60)))
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(paint.border)
        }))
        .children(day.busy.iter().map(|busy| {
            let text = SharedString::from(busy.text.clone());
            div()
                .id(busy_id(day.date, busy.top))
                .test_support()
                .absolute()
                .right_0()
                .w(px(BUSY))
                .top(px(minute_px(busy.top)))
                .h(px(minute_px(busy.end.saturating_sub(busy.top))))
                .bg(paint.token("status-warn"))
                .aria_label(text.clone())
                .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        }))
        .children(day.blocks.iter().enumerate().map(|(index, block)| {
            block_element(
                day.date,
                index,
                block,
                selected == Some(index),
                paint,
                actions,
            )
        }))
        .children(now.map(|minute| {
            div()
                .id(NOW_LINE_ID)
                .test_support()
                .absolute()
                .left_0()
                .right_0()
                .top(px(minute_px(minute)))
                .h(px(2.))
                .bg(paint.token("status-error"))
        }))
        .children(open.map(|block| list(block, state.list_row, paint, actions)))
        .into_any_element()
}

/// Where a block sits across its column: its left and width, as fractions
/// of the lanes' or the strip's part.
fn across(place: BlockPlace) -> (bool, f32, f32) {
    match place {
        BlockPlace::Lane { lane, lanes } => (false, f32::from(lane), f32::from(lanes.max(1))),
        BlockPlace::Strip { lane, lanes } => (true, f32::from(lane), f32::from(lanes.max(1))),
    }
}

fn block_element(
    date: NaiveDate,
    index: usize,
    block: &BlockVm,
    selected: bool,
    paint: &WeekPaint,
    actions: &WeekActions,
) -> AnyElement {
    let (strip, lane, lanes) = across(block.place);
    let color = paint.token(block.token);
    let text = SharedString::from(block.text.clone());
    let tip = text.clone();
    let click = actions.block.clone();
    let line = match block.kind {
        BlockKind::One(_) | BlockKind::More { .. } => {
            format!("{} {}", minute_text(block.top), block.title)
        }
        BlockKind::Band { count } => format!("{} ×{count}", block.title),
    };
    let fill = match block.kind {
        BlockKind::Band { .. } => color.opacity(BAND_OPACITY),
        _ if block.filled => color.opacity(0.85),
        _ => paint.background,
    };
    div()
        .absolute()
        .top(px(minute_px(block.top)))
        .h(px(minute_px(block.end.saturating_sub(block.top)).max(14.)))
        .map(|this| {
            if strip {
                this.left(px(STRIP * lane / lanes)).w(px(STRIP / lanes))
            } else {
                this.left(px(STRIP)).right(px(BUSY))
            }
        })
        .child(
            div()
                .id(block_id(&block.key))
                .test_support()
                .role(Role::ListBoxOption)
                .aria_label(text)
                .aria_selected(selected)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .absolute()
                .top_0()
                .bottom_0()
                .when(!strip, |this| {
                    this.left(relative(lane / lanes)).w(relative(1. / lanes))
                })
                .when(strip, |this| this.left_0().right_0())
                .overflow_hidden()
                .px_1()
                .rounded_sm()
                .border_1()
                .border_color(
                    if block.trouble && !matches!(block.kind, BlockKind::One(_)) {
                        paint.token("status-error")
                    } else {
                        color
                    },
                )
                .bg(fill)
                .when(selected, |this| {
                    this.border_2().border_color(paint.foreground)
                })
                .text_xs()
                .text_color(paint.foreground)
                .on_click(move |_, window, cx| click(date, index, window, cx))
                .when(!strip, |this| this.child(Label::new(line).truncate())),
        )
        .into_any_element()
}

/// The list a band or More opens, over its column from its top.
fn list(block: &BlockVm, row: usize, paint: &WeekPaint, actions: &WeekActions) -> AnyElement {
    v_flex()
        .id(LIST_ID)
        .test_support()
        .role(Role::ListBox)
        .aria_label(block.title.clone())
        .absolute()
        .top(px(minute_px(block.top)))
        .left_0()
        .right_0()
        .max_h(px(8. * HOUR_HEIGHT))
        .overflow_y_scroll()
        .p_1()
        .gap_0p5()
        .rounded_md()
        .border_1()
        .border_color(paint.border)
        .bg(paint.popover)
        .children(
            block
                .opens
                .iter()
                .enumerate()
                .map(|(index, item)| list_row(item, index == row, index, paint, actions)),
        )
        .into_any_element()
}

fn list_row(
    item: &CalendarItem,
    selected: bool,
    index: usize,
    paint: &WeekPaint,
    actions: &WeekActions,
) -> impl IntoElement {
    let text = SharedString::from(item.text.clone());
    let tip = text.clone();
    let click = actions.row.clone();
    h_flex()
        .id(list_row_id(&item.key))
        .test_support()
        .role(Role::ListBoxOption)
        .aria_label(text.clone())
        .aria_selected(selected)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .px_1()
        .gap_1()
        .text_xs()
        .when(selected, |this| this.bg(paint.accent))
        .on_click(move |_, window, cx| click(index, window, cx))
        .child(
            div()
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(
                    paint.token(helmsmith_routines_model::calendar_vm::outcome_token(
                        item.outcome,
                    )),
                ),
        )
        .child(Label::new(text).truncate())
}
