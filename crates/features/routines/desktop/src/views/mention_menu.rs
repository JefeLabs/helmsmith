//! The `@` mention's menu under a routine's prompt: what is typed after an
//! `@` offers what How it's done can be set to by name. It follows the
//! prompt's text and caret ([`follow`]); the form handles its keys.
//!
//! Nothing of the prompt reaches the log.

use crate::views::routines_paint::RoutinesPaint;
use std::rc::Rc;

use gpui_kit::component::label::Label;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_routines_model::mention::{mention_at, mention_items, MentionItem, MentionQuery};

/// The menu's element id.
pub const MENTION_MENU_ID: &str = "routine-mention-menu";

/// The element id of the menu's item `n`.
pub fn mention_item_id(n: usize) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-mention-item-{n}")))
}

/// The menu shown: the query it is for, its items and the one selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionShown {
    pub query: MentionQuery,
    pub items: Vec<MentionItem>,
    pub selected: usize,
}

impl MentionShown {
    /// Moves the selection one item down (`down`) or up, round.
    pub fn step(&mut self, down: bool) {
        let n = self.items.len();
        if n > 0 {
            self.selected = if down {
                (self.selected + 1) % n
            } else {
                (self.selected + n - 1) % n
            };
        }
    }
}

/// The menu for `text` with its caret at `caret`: `None` when no query is
/// typed there, when the query was dismissed (`dismissed`, its `@`'s
/// offset, which a caret out of every query forgets), or when it matches
/// nothing. The selection is kept while the query's `@` is the same.
pub fn follow(
    text: &str,
    caret: usize,
    flow_types: &[FlowTypeName],
    shown: Option<&MentionShown>,
    dismissed: &mut Option<usize>,
) -> Option<MentionShown> {
    let Some(query) = mention_at(text, caret) else {
        *dismissed = None;
        return None;
    };
    if *dismissed == Some(query.start) {
        return None;
    }
    *dismissed = None;
    let items = mention_items(flow_types, &[], &query.typed);
    if items.is_empty() {
        return None;
    }
    let first = items.iter().position(|item| item.enabled).unwrap_or(0);
    let selected = shown
        .filter(|shown| shown.query.start == query.start)
        .map_or(first, |shown| shown.selected.min(items.len() - 1));
    Some(MentionShown {
        query,
        items,
        selected,
    })
}

/// What a click on an item calls with its index.
pub type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The menu: each item by its name, the selected one marked, a greyed one
/// with its reason, which cannot be picked.
pub fn mention_menu(shown: &MentionShown, on_pick: &OnPick, paint: RoutinesPaint) -> AnyElement {
    let theme = paint;
    v_flex()
        .id(MENTION_MENU_ID)
        .test_support()
        .role(Role::ListBox)
        // A press on the menu leaves the keyboard with the prompt.
        .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, _| {
            window.prevent_default();
        })
        .p_1()
        .gap_0p5()
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .children(shown.items.iter().enumerate().map(|(n, item)| {
            let on_pick = on_pick.clone();
            let enabled = item.enabled;
            div()
                .id(mention_item_id(n))
                .test_support()
                .role(Role::ListBoxOption)
                .aria_label(item.name.clone())
                .when_some(item.reason, |this, reason| this.aria_description(reason))
                .px_2()
                .py_0p5()
                .when(n == shown.selected, |this| this.bg(theme.accent))
                .text_color(if enabled {
                    theme.foreground
                } else {
                    theme.muted_foreground
                })
                .child(Label::new(item.name.clone()))
                .children(item.reason.map(|reason| {
                    Label::new(reason)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                }))
                .when(enabled, |this| {
                    this.cursor_pointer()
                        .on_click(move |_, window, cx| on_pick(n, window, cx))
                })
        }))
        .into_any_element()
}
