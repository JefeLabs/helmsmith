//! What the calendar says of itself, under its toolbar: the intro and the
//! note, small and muted, then the legend as one wrapping row of keys. Each
//! key is a swatch in its token and its label, named `{label}: {meaning}`
//! and tooltipped with its meaning.

use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};
use helmsmith_routines_model::calendar_vm::{
    legend_text, LegendKey, INTRO_TEXT, LEGEND, NOTE_TEXT,
};

use crate::views::calendar_week::WeekPaint;

pub const INTRO_ID: &str = "calendar-intro";
pub const NOTE_ID: &str = "calendar-note";
pub const LEGEND_ID: &str = "calendar-legend";

/// A legend key's element id: `calendar-legend-{id}`.
pub fn legend_id(key: &LegendKey) -> ElementId {
    ElementId::Name(SharedString::from(format!("calendar-legend-{}", key.id)))
}

/// The intro, the note and the legend.
pub fn legend(paint: &WeekPaint) -> impl IntoElement {
    v_flex()
        .w_full()
        .px_4()
        .pb_2()
        .gap_1()
        .text_xs()
        .text_color(paint.muted)
        .child(
            div()
                .id(INTRO_ID)
                .test_support()
                .aria_label(INTRO_TEXT)
                .child(Label::new(INTRO_TEXT)),
        )
        .child(
            div()
                .id(NOTE_ID)
                .test_support()
                .aria_label(NOTE_TEXT)
                .child(Label::new(NOTE_TEXT)),
        )
        .child(
            h_flex()
                .id(LEGEND_ID)
                .flex_wrap()
                .gap_3()
                .children(LEGEND.iter().map(|key| legend_key(key, paint))),
        )
}

fn legend_key(key: &LegendKey, paint: &WeekPaint) -> impl IntoElement {
    let color = paint.token(key.token);
    let meaning = SharedString::from(key.meaning);
    h_flex()
        .id(legend_id(key))
        .test_support()
        .aria_label(legend_text(key))
        .tooltip(move |window, cx| Tooltip::new(meaning.clone()).build(window, cx))
        .gap_1()
        .items_center()
        .child(
            div()
                .size(px(10.))
                .rounded_sm()
                .border_1()
                .border_color(color)
                .when(key.filled, |this| this.bg(color)),
        )
        .child(Label::new(key.label))
}
