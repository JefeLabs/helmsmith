//! Which parts an agent row's line 1 draws in the width it has.
//!
//! Line 1 holds the status dot, the agent's name, its program's words and
//! its marks. As it narrows, its parts leave in a fixed order, each only
//! when the line does not fit with it:
//!
//! 1. the program's name: its warning ("(held)", "(cannot run)") stays
//!    alone, and the name of a program that is fine leaves with nothing left;
//! 2. the marks, once the agent's name would be cut below min(its width,
//!    4 rem);
//! 3. the warning, once the name would be cut below min(its width, 2 rem).
//!
//! The name stays, alone at the last, cut to the row: it is the row's
//! identity. The warning outlasts the marks because it is the cue, besides
//! the dot's colour, that the program is blocked. The row's accessible label
//! keeps every part; the agent's card and its chat's header name the
//! program, and the bar above the chat shows the marks. A part that has
//! gone never comes back while the line narrows further.
//!
//! The width only chooses which parts are drawn. The layout keeps them
//! inside the line: the name is cut first, and the program's words and the
//! marks are cut only when even the name at nothing leaves them too little
//! room, so a width measured wrong costs an ellipsis, never an overflow.

use gpui_kit::component::h_flex;
use gpui_kit::component::label::Label;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, Styled as _, TestSupportExt as _, Window,
};
use helmsmith_protocol::ids::AgentId;

use super::{agent_mark_id, agent_name_id, agent_program_id, Paint, ROW_DOT, STATUS_DOT_ID};
use crate::agent_rows_vm::{AgentMark, AgentRowVm};
use crate::view_models::DotStyle;
use crate::views::status_dot::status_dot;
use crate::workspaces::RuntimeShape;

/// The gap between line 1's parts (`gap_1p5`), in rems.
const GAP_REMS: f32 = 0.375;
/// The name's size (`text_sm`), in rems.
const NAME_REMS: f32 = 0.875;
/// The size of the program's words and of the marks (`text_xs`), in rems.
const SMALL_REMS: f32 = 0.75;

/// What line 1 draws of its program's words at a stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Words {
    /// "agy (held)", or the name of a program that is fine.
    Whole,
    /// "(held)" or "(cannot run)"; nothing for a program that is fine.
    Warning,
    None,
}

/// The least width line 1 leaves its name at a stage.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Floor {
    Whole,
    /// min(its width, this many rems).
    Rems(f32),
    /// Cut to the row.
    Nothing,
}

/// What line 1 draws besides its dot and its name, and the least width its
/// name may be cut to while it does.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stage {
    words: Words,
    marks: bool,
    name: Floor,
}

/// The name alone: the stage drawn when no other fits.
const NAME_ALONE: Stage = Stage {
    words: Words::None,
    marks: false,
    name: Floor::Nothing,
};

/// Line 1's stages, widest first. Each draws the parts of the one before
/// less one, so a part that has gone does not come back as the line
/// narrows further.
const STAGES: [Stage; 4] = [
    Stage {
        words: Words::Whole,
        marks: true,
        name: Floor::Whole,
    },
    Stage {
        words: Words::Warning,
        marks: true,
        name: Floor::Rems(4.),
    },
    Stage {
        words: Words::Warning,
        marks: false,
        name: Floor::Rems(2.),
    },
    NAME_ALONE,
];

/// The widths line 1's parts take whole, in px; `None` for a part the row
/// does not draw.
#[derive(Debug, Clone, Copy)]
struct Widths {
    name: f32,
    words: Option<f32>,
    warning: Option<f32>,
    /// The marks, with the gaps between them.
    marks: Option<f32>,
}

impl Widths {
    /// The width line 1 needs to draw `stage`, with `rem` px to a rem: the
    /// dot, then each part a gap after the one before, the name at its floor.
    fn needed(&self, stage: Stage, rem: f32) -> f32 {
        let gap = GAP_REMS * rem;
        let part = |width: Option<f32>| width.map_or(0., |width| gap + width);
        let name = match stage.name {
            Floor::Whole => self.name,
            Floor::Rems(rems) => self.name.min(rems * rem),
            Floor::Nothing => 0.,
        };
        let words = match stage.words {
            Words::Whole => part(self.words),
            Words::Warning => part(self.warning),
            Words::None => 0.,
        };
        let marks = if stage.marks { part(self.marks) } else { 0. };
        ROW_DOT + gap + name + words + marks
    }

    /// The stage line 1 draws `width` px wide: the first of [`STAGES`] whose
    /// parts fit with the name at its floor.
    fn stage(&self, width: f32, rem: f32) -> Stage {
        STAGES
            .into_iter()
            .find(|stage| self.needed(*stage, rem) <= width)
            .unwrap_or(NAME_ALONE)
    }
}

/// The width `text` takes whole at `size` rems, in px: shaped in the
/// window's text style, which is line 1's font, through the text system's
/// line layout cache (a row drawn again shapes nothing new), and rounded up
/// as a text's box is.
fn text_width(text: &SharedString, size: f32, window: &Window) -> f32 {
    let run = window.text_style().to_run(text.len());
    let layout =
        window
            .text_system()
            .layout_line(text.clone(), window.rem_size() * size, &[run], None);
    f32::from(layout.width).ceil()
}

/// Line 1 of a row, its texts and colours read, drawn once its width is
/// known ([`FirstLine::draw`]).
pub(super) struct FirstLine {
    id: AgentId,
    dot: DotStyle,
    dot_color: Hsla,
    shape: RuntimeShape,
    name: SharedString,
    name_color: Hsla,
    /// The program's words whole and its warning alone, and their colour.
    program: Option<(SharedString, Option<SharedString>, Hsla)>,
    marks: Vec<AgentMark>,
    /// The marks' colour.
    muted: Hsla,
}

impl FirstLine {
    /// `row`'s line 1, its name in `name_color` and its other parts in
    /// `paint`'s colours.
    pub(super) fn new(row: &AgentRowVm, name_color: Hsla, paint: &Paint, cx: &App) -> Self {
        let (dot, dot_color) = paint.dot(row, cx);
        Self {
            id: row.id,
            dot,
            dot_color,
            shape: row.shape,
            name: row.name.clone().into(),
            name_color,
            program: row.program.map(|program| {
                (
                    program.text().into(),
                    program.warning_text().map(Into::into),
                    paint.token(program.token, cx),
                )
            }),
            marks: row.marks.clone(),
            muted: paint.muted_foreground,
        }
    }

    /// The widths of the parts, whole, as `window` draws them.
    fn widths(&self, window: &Window) -> Widths {
        let gap = GAP_REMS * f32::from(window.rem_size());
        let small = |text: &SharedString| text_width(text, SMALL_REMS, window);
        Widths {
            name: text_width(&self.name, NAME_REMS, window),
            words: self.program.as_ref().map(|(whole, _, _)| small(whole)),
            warning: self
                .program
                .as_ref()
                .and_then(|(_, alone, _)| alone.as_ref().map(small)),
            marks: self
                .marks
                .iter()
                .map(|mark| small(&mark.label().into()))
                .reduce(|before, width| before + gap + width),
        }
    }

    /// The line `width` px wide: its dot, then its name and the parts of the
    /// stage that fits ([`Widths::stage`]). The parts after the dot are
    /// clipped to the line (the dot's shape may overhang its box). The name
    /// is cut first; the parts after it keep their width unless the name at
    /// nothing leaves them too little room, and then they are cut.
    pub(super) fn draw(self, width: Pixels, window: &Window) -> Div {
        let rem = f32::from(window.rem_size());
        let stage = self.widths(window).stage(f32::from(width), rem);
        let words = match stage.words {
            Words::Whole => self.program.clone().map(|(whole, _, color)| (whole, color)),
            Words::Warning => self
                .program
                .clone()
                .and_then(|(_, alone, color)| alone.map(|alone| (alone, color))),
            Words::None => None,
        };
        let marks: &[AgentMark] = if stage.marks { &self.marks } else { &[] };
        // The room after the dot, the name at nothing and their two gaps.
        let room = (f32::from(width) - ROW_DOT - 2. * GAP_REMS * rem).max(0.);
        let tail = (words.is_some() || !marks.is_empty()).then(|| {
            h_flex()
                .flex_none()
                .max_w(px(room))
                .gap_1p5()
                .children(words.map(|(text, color)| self.words(text, color)))
                .children(marks.iter().map(|mark| self.mark(*mark)))
        });
        h_flex()
            .size_full()
            .gap_1p5()
            .child(
                status_dot(self.dot, self.shape, ROW_DOT, self.dot_color)
                    .id(STATUS_DOT_ID)
                    .test_support(),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_x_hidden()
                    .gap_1p5()
                    .child(
                        div()
                            .id(agent_name_id(self.id))
                            .test_support()
                            .min_w_0()
                            .child(
                                Label::new(self.name.clone())
                                    .text_sm()
                                    .text_color(self.name_color)
                                    .truncate(),
                            ),
                    )
                    .when_some(tail, |this, tail| this.child(tail)),
            )
    }

    /// The program's words, `text` in `color`.
    fn words(&self, text: SharedString, color: Hsla) -> impl IntoElement {
        div()
            .id(agent_program_id(self.id))
            .test_support()
            .min_w_0()
            .child(Label::new(text).text_xs().text_color(color).truncate())
    }

    /// `mark`'s word, muted.
    fn mark(&self, mark: AgentMark) -> impl IntoElement {
        div()
            .id(agent_mark_id(self.id, mark))
            .test_support()
            .min_w_0()
            .child(
                Label::new(mark.label())
                    .text_xs()
                    .text_color(self.muted)
                    .truncate(),
            )
    }
}
