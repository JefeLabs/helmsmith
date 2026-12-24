//! The Skills & Tools view (labelled [`SKILLS_LABEL`]): a full view that
//! opens on a card per skill pack of the shown runtime, with New skill pack
//! first, and a pack's page under each card. Command-line tools join it
//! later. The shell's frame draws the cards, the header, the slim list and
//! the steps between pages; the view gives its items ([`SkillItems`]) and
//! draws the page ([`SkillsView`]).

mod pack_page;
mod paint;
mod skill_items;
mod skills_view;

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::AppContext as _;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::intent::Intent;
pub use helmsmith_skill_packs_model::skills_vm::SKILLS_LABEL;
use helmsmith_skill_packs_model::skills_vm::{NEW_PACK_LABEL, NO_PACKS_TEXT, PACK_NOUN};

use crate::registry::{CardsCopy, FullView, FullViewCards, FullViewPane, Read, Registry};
use crate::shell_state::ShellServices;
pub use pack_page::{
    row_label, skill_row_id, skill_text_id, skill_text_view, PAGE_ABOUT_ID, PAGE_EXPLAINER_ID,
    PAGE_SKILLS_ID, PAGE_USES_ID,
};
pub use paint::SkillsPaint;
pub use skill_items::SkillItems;
pub use skills_view::SkillsView;

/// The full view's id.
pub const SKILLS_VIEW: &str = "skills";
/// The words over the cards while there is a pack.
pub const EXPLAINER_ID: &str = "skills-explainer";
/// The page's whole body.
pub const PAGE_BODY_ID: &str = "skills-page-body";

/// What the Skills view reads of the other features' states: the open
/// agents and the intents. The composition root provides it as a part of
/// the shell's services, so this feature names no higher one.
#[derive(Clone)]
pub struct SkillsViewReads {
    pub agents: Read<[Agent]>,
    pub intents: Read<[Intent]>,
}

/// Registers the Skills view: its button on the left, and the view made at
/// its first opening, with its cards.
pub fn register_full_view(registry: &mut Registry, services: &ShellServices) {
    let services = services.clone();
    registry.full_view(FullView {
        id: SKILLS_VIEW,
        name: SKILLS_LABEL,
        icon: IconName::BookOpen,
        mark: None,
        view: Box::new(move |window, cx| {
            let services = services.clone();
            let view = cx.new(|cx| SkillsView::new(services, window, cx));
            let focus = view.read(cx).focus().clone();
            FullViewPane {
                view: view.clone().into(),
                focus,
                cards: Some(FullViewCards {
                    copy: CardsCopy {
                        noun: PACK_NOUN,
                        add_label: NEW_PACK_LABEL,
                        explainer: NO_PACKS_TEXT,
                    },
                    items: Rc::new(SkillItems::new(view)),
                }),
            }
        }),
    });
}
