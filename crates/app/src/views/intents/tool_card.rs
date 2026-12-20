//! The intent card the agent's Intent tool draws, through its
//! [`AGENT_TOOLS_INTENT`] slot: the intent's state, slug, kind and title as
//! the Intents pane's detail heads them, its body as that detail draws it,
//! which scroll, then a button that shows the intent in the Intents pane.
//! Nothing in it edits. It reads the app's own intents list and asks the
//! daemon nothing; an intent the list does not hold draws nothing.

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::{
    rems, AnyElement, App, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};
use helmsmith_protocol::ids::IntentId;

use super::intent_body;
use crate::agent_tools_vm::OPEN_IN_INTENTS;
use crate::intent_vm::{intent_state_label, kind_label};
use crate::registry::{Registry, AGENT_TOOLS_INTENT};
use crate::shell_state::intents::IntentsOf;
use crate::shell_state::ShellServices;
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::views::agent_tools::{AGENT_INTENT_BODY_ID, AGENT_INTENT_OPEN_ID};

/// Element id of the part of the card that scrolls: the intent's heading and
/// body.
const SCROLL_ID: &str = "agent-intent-scroll";

/// Fills the agent's Intent tool's slot with the card of its intent.
pub fn fill_tool_card_slot(registry: &mut Registry, services: &ShellServices) {
    let s = services.clone();
    registry.fill_slot(
        AGENT_TOOLS_INTENT,
        Box::new(move |context, _, cx| {
            context
                .intent
                .and_then(|id| card(&s, id, cx))
                .into_iter()
                .collect()
        }),
    );
}

/// The card of intent `id`; `None` while the app's list does not hold it.
fn card(services: &ShellServices, id: IntentId, cx: &App) -> Option<AnyElement> {
    let intent = services.intents().read(cx).intent(id)?;
    let native = services.appearance.read(cx).shared_native_theme();
    let native = native.as_deref();
    let (_, foreground) = region_paint(native, Region::RightPane, cx);
    let muted = region_token_paint(native, Region::RightPane, "muted-foreground", cx);
    let secondary = region_token_paint(native, Region::RightPane, "secondary-foreground", cx);
    let slug = Tag::secondary()
        .small()
        .min_w_0()
        .font_family(cx.theme().mono_font_family.clone())
        .child(
            Label::new(intent.slug.clone())
                .min_w_0()
                .line_height(rems(1.))
                .text_color(secondary)
                .truncate(),
        );
    let kind = Tag::secondary()
        .outline()
        .small()
        .flex_none()
        .child(Label::new(kind_label(intent.content.kind)).line_height(rems(1.)));
    let (chrome, id) = (services.chrome.clone(), intent.id);
    let open = Button::new(AGENT_INTENT_OPEN_ID)
        .label(OPEN_IN_INTENTS)
        .outline()
        .small()
        .on_click(move |_, _, cx| chrome.update(cx, |chrome, cx| chrome.open_intent(id, cx)));
    Some(
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                v_flex()
                    .id(SCROLL_ID)
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .px_3()
                    .pb_3()
                    .gap_2()
                    .child(
                        Label::new(intent_state_label(intent))
                            .text_xs()
                            .text_color(muted),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .child(slug)
                            .child(kind),
                    )
                    .child(
                        Label::new(intent.content.title.clone())
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(foreground),
                    )
                    .child(intent_body(AGENT_INTENT_BODY_ID, intent, foreground)),
            )
            .child(h_flex().flex_none().w_full().px_3().py_2().child(open))
            .into_any_element(),
    )
}
