//! The Intent panel: the intent the active agent works on, read-only. While the tool is
//! bright it draws the intent's state, slug, kind and title as the Intents pane's detail
//! heads them, its body as that detail draws it, and a button that shows the intent in the
//! Intents pane. It reads the app's own intents list and asks the daemon nothing.

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::{
    rems, AnyElement, App, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use helmsmith_protocol::intent::Intent;

use super::{active_agent_of, active_tool_light, panel, redraw_on, FrameIds};
use super::{AGENT_INTENT_BAR_ID, AGENT_INTENT_SENTENCE_ID, AGENT_INTENT_TITLE_ID};
use super::{AGENT_INTENT_BODY_ID, AGENT_INTENT_OPEN_ID};
use crate::agent_tools_vm::{AgentTool, ToolLight, OPEN_IN_INTENTS};
use crate::intent_vm::{intent_state_label, kind_label};
use crate::shell::AGENT_INTENT_PANEL;
use crate::shell_state::ShellServices;
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::views::intents::intent_body;

const IDS: FrameIds = FrameIds {
    title: AGENT_INTENT_TITLE_ID,
    bar: AGENT_INTENT_BAR_ID,
    sentence: AGENT_INTENT_SENTENCE_ID,
};

/// Element id of the part of the panel that scrolls: the intent's heading and body.
const SCROLL_ID: &str = "agent-intent-scroll";

/// The Intent panel in the right dock. It has no refresh: the intent is the app's own.
pub struct IntentToolPanel {
    services: ShellServices,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl IntentToolPanel {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = redraw_on(&services, cx);
        Self {
            services,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// The intent the panel draws: the active agent's, while the tool is bright (the app
    /// knows that intent).
    fn intent<'a>(&self, cx: &'a App) -> Option<&'a Intent> {
        if active_tool_light(AgentTool::Intent, &self.services, cx) != ToolLight::Bright {
            return None;
        }
        let id = active_agent_of(self.services.agents.read(cx))?.intent_id?;
        self.services.intents.read(cx).intent(id)
    }

    /// Below the frame: the intent's state, its slug and kind, its title and its body, which
    /// scroll, then the button that shows it in the Intents pane. Nothing in it edits.
    fn body(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let intent = self.intent(cx)?;
        let native = self.services.appearance.read(cx).shared_native_theme();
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
        let (chrome, id) = (self.services.chrome.clone(), intent.id);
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
}

agent_tool_panel!(IntentToolPanel, AgentTool::Intent, AGENT_INTENT_PANEL);

impl Render for IntentToolPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.body(cx);
        panel(
            AGENT_INTENT_PANEL,
            &self.focus,
            AgentTool::Intent,
            (&IDS, AgentTool::Intent.label().into()),
            None,
            &self.services,
            cx,
        )
        .children(body)
    }
}
