//! What the Skills view gives the shell's frame: a card per pack of the
//! list, the pack its page shows, and what opening, adding and trying again
//! do.

use std::rc::Rc;

use gpui_kit::component::label::Label;
use gpui_kit::{
    div, AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, Subscription, TestSupportExt as _, Window,
};
use helmsmith_skill_packs_model::skills_vm::{cards_heading, SKILLS_EXPLAINER};

use super::{SkillsPaint, SkillsView, EXPLAINER_ID};
use crate::desktop_model::full_view_vm::Listing;
use crate::registry::{FullViewItems, OpenAnswer};

/// The Skills view's items: its packs.
pub struct SkillItems {
    view: Entity<SkillsView>,
}

impl SkillItems {
    pub fn new(view: Entity<SkillsView>) -> Self {
        Self { view }
    }
}

impl FullViewItems for SkillItems {
    fn listing(&self, cx: &App) -> Listing {
        self.view.read(cx).listing(cx)
    }

    fn shown(&self, cx: &App) -> Option<String> {
        self.view.read(cx).shown().map(str::to_owned)
    }

    fn page_title(&self, cx: &App) -> Option<String> {
        let view = self.view.read(cx);
        let shown = view.shown()?;
        view.status(shown, cx)
            .map(|status| status.choice.pin.pack.clone())
    }

    fn heading(&self, cx: &App) -> Option<String> {
        Some(cards_heading(&self.view.read(cx).runtime_name(cx)))
    }

    fn open(&self, id: &str, _window: &mut Window, cx: &mut App) -> OpenAnswer {
        self.view.update(cx, |view, cx| view.open_pack(id, cx));
        OpenAnswer::Page
    }

    fn add(&self, _window: &mut Window, cx: &mut App) -> OpenAnswer {
        self.view.update(cx, |view, cx| view.add(cx));
        OpenAnswer::NoPage
    }

    fn can_add(&self, cx: &App) -> bool {
        self.view.read(cx).can_add(cx)
    }

    fn try_again(&self, cx: &mut App) {
        self.view.update(cx, |view, cx| view.try_again(cx));
    }

    fn watch(&self, changed: Rc<dyn Fn(&mut App)>, cx: &mut App) -> Vec<Subscription> {
        vec![cx.observe(&self.view, move |_, cx| changed(cx))]
    }

    fn above_cards(&self, _window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let view = self.view.read(cx);
        if !view.has_packs(cx) {
            return None;
        }
        let paint = SkillsPaint::of(view.services(), cx);
        Some(
            div()
                .id(EXPLAINER_ID)
                .test_support()
                .text_sm()
                .text_color(paint.muted_foreground)
                .child(Label::new(SKILLS_EXPLAINER))
                .into_any_element(),
        )
    }
}
