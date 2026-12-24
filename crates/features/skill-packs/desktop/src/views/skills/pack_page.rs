//! A pack's page: what a skill pack is, what this one is and where it
//! stands, where it is used, then its skills. A skill's row opens its text
//! under it, read-only: a third party's Markdown, drawn only by
//! [`skill_text_view`], which fetches no image and opens a link only over
//! HTTP.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::text::TextView;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{v_flex, Sizable as _};
use gpui_kit::{
    div, px, AnyElement, Context, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _,
};
use helmsmith_protocol::agent_files::FileText;
use helmsmith_skill_packs_model::skills_vm::{
    without_front_matter, PackPageVm, PackUsesVm, SkillRowVm, BINARY_TEXT, CUT_TEXT,
    SKILLS_HEADING, SKILL_GONE_TEXT, TEXT_FAILED_TEXT, TEXT_READING_TEXT, USES_HEADING,
};

use super::skills_view::{OpenText, TextRead};
use super::{SkillsPaint, SkillsView};
use crate::views::model_text::{no_image, open_body_link};

/// The page's explainer.
pub const PAGE_EXPLAINER_ID: &str = "skills-page-explainer";
/// What the pack is and where it stands.
pub const PAGE_ABOUT_ID: &str = "skills-page-about";
/// Where it is used.
pub const PAGE_USES_ID: &str = "skills-page-uses";
/// Its skills.
pub const PAGE_SKILLS_ID: &str = "skills-page-skills";

/// `skills-skill-row-{name}`: a skill's row, the button that opens its text.
pub fn skill_row_id(name: &str) -> ElementId {
    ElementId::Name(format!("skills-skill-row-{name}").into())
}

/// `skills-skill-text-{name}`: a skill's open text.
pub fn skill_text_id(name: &str) -> ElementId {
    ElementId::Name(format!("skills-skill-text-{name}").into())
}

/// A row's accessible name: `{name}, show its text` or `{name}, hide its
/// text`.
pub fn row_label(name: &str, open: bool) -> String {
    if open {
        format!("{name}, hide its text")
    } else {
        format!("{name}, show its text")
    }
}

/// A SKILL text as read-only Markdown in `color`, in a frame the tests find
/// by `id` (the Markdown view takes the same id), without its front matter.
/// Its images are not drawn ([`no_image`]); its links open only over HTTP
/// ([`open_body_link`]) and show where they point on hover. Every skill's
/// text is drawn here and nowhere else.
pub fn skill_text_view(id: ElementId, text: &str, color: Hsla) -> impl IntoElement {
    div().w_full().min_w_0().text_sm().child(
        TextView::markdown(id, without_front_matter(text).to_owned())
            .selectable(true)
            .image_source(no_image)
            .on_link_click(open_body_link)
            .link_tooltip(|url, window, cx| Tooltip::new(url.clone()).build(window, cx))
            .text_color(color),
    )
}

/// The page's parts under the explainer, in order.
pub(super) fn page_parts(
    vm: &PackPageVm,
    open: Option<&OpenText>,
    view: &SkillsView,
    paint: SkillsPaint,
    cx: &mut Context<SkillsView>,
) -> Vec<AnyElement> {
    vec![
        lines(
            PAGE_EXPLAINER_ID,
            [vm.explainer.to_owned()],
            paint.muted_foreground,
        ),
        lines(
            PAGE_ABOUT_ID,
            vm.about.iter().cloned().chain([vm.state_line.clone()]),
            paint.foreground,
        ),
        uses(&vm.uses, paint),
        skills(vm, open, view, paint, cx),
    ]
}

/// `texts` one under another, in `color`, in a part with `id`.
fn lines(id: &'static str, texts: impl IntoIterator<Item = String>, color: Hsla) -> AnyElement {
    v_flex()
        .id(id)
        .test_support()
        .gap_1()
        .text_sm()
        .text_color(color)
        .children(texts.into_iter().map(Label::new))
        .into_any_element()
}

fn heading(text: &'static str, paint: SkillsPaint) -> impl IntoElement {
    div()
        .pt_2()
        .text_color(paint.foreground)
        .font_weight(FontWeight::SEMIBOLD)
        .child(Label::new(text))
}

/// "Where it's used": every agent, the agents and the intents named, and
/// the flows.
fn uses(uses: &PackUsesVm, paint: SkillsPaint) -> AnyElement {
    let agents = uses
        .agents
        .iter()
        .map(|line| line.text.clone())
        .chain(uses.agents_none.clone());
    let intents = uses
        .intents
        .iter()
        .map(|line| line.text.clone())
        .chain(uses.intents_more.clone())
        .chain(uses.intents_none.clone());
    let all: Vec<String> = [uses.every_agent.clone()]
        .into_iter()
        .chain(agents)
        .chain(intents)
        .chain([uses.flows.to_owned()])
        .collect();
    v_flex()
        .id(PAGE_USES_ID)
        .test_support()
        .gap_1()
        .text_sm()
        .child(heading(USES_HEADING, paint))
        .children(all.into_iter().map(|line| {
            div()
                .text_color(paint.muted_foreground)
                .child(Label::new(line))
        }))
        .into_any_element()
}

/// The skills' heading, then a row per skill, or why none is shown.
fn skills(
    vm: &PackPageVm,
    open: Option<&OpenText>,
    view: &SkillsView,
    paint: SkillsPaint,
    cx: &mut Context<SkillsView>,
) -> AnyElement {
    let rows: Vec<AnyElement> = vm
        .skills
        .iter()
        .map(|row| {
            let open = open.filter(|open| open.skill == row.name);
            skill_row(row, open, view, paint, cx)
        })
        .collect();
    v_flex()
        .id(PAGE_SKILLS_ID)
        .test_support()
        .gap_2()
        .text_sm()
        .child(heading(SKILLS_HEADING, paint))
        .children(vm.not_read.clone().map(|line| {
            div()
                .text_color(paint.muted_foreground)
                .child(Label::new(line))
        }))
        .children(rows)
        .into_any_element()
}

/// A skill's row: its name as a button, its description under it, and its
/// text under that while open.
fn skill_row(
    row: &SkillRowVm,
    open: Option<&OpenText>,
    view: &SkillsView,
    paint: SkillsPaint,
    cx: &mut Context<SkillsView>,
) -> AnyElement {
    let name = row.name.clone();
    let mut button = Button::new(skill_row_id(&row.name))
        .label(SharedString::from(row.name.clone()))
        .ghost()
        .small()
        .accessibility_label(row_label(&row.name, open.is_some()))
        .aria_expanded(open.is_some())
        .on_click(cx.listener(move |view, _, window, cx| view.toggle_skill(&name, window, cx)));
    if let Some(focus) = view.row_focus(&row.name) {
        button = button.track_focus(focus);
    }
    v_flex()
        .gap_1()
        .child(div().child(button))
        .children(row.description.clone().map(|description| {
            div()
                .pl_2()
                .text_color(paint.muted_foreground)
                .child(Label::new(description))
        }))
        .children(open.map(|open| text_part(&row.name, &open.text, paint)))
        .into_any_element()
}

/// A skill's open text, or what stands in its place.
fn text_part(name: &str, text: &TextRead, paint: SkillsPaint) -> AnyElement {
    let id = skill_text_id(name);
    let said = |line: &'static str| {
        div()
            .text_color(paint.muted_foreground)
            .child(Label::new(line))
            .into_any_element()
    };
    let body = match text {
        TextRead::Reading => said(TEXT_READING_TEXT),
        TextRead::Failed => said(TEXT_FAILED_TEXT),
        TextRead::Gone => said(SKILL_GONE_TEXT),
        TextRead::Read(FileText::Binary { .. }) => said(BINARY_TEXT),
        TextRead::Read(FileText::Text { text, truncated }) => v_flex()
            .gap_1()
            .child(skill_text_view(id.clone(), text, paint.foreground))
            .children(truncated.then(|| said(CUT_TEXT)))
            .into_any_element(),
    };
    div()
        .id(id)
        .test_support()
        .ml_2()
        .p_2()
        .border_1()
        .border_color(paint.border)
        .rounded(px(4.))
        .child(body)
        .into_any_element()
}
