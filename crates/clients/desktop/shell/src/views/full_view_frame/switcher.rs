//! The switcher: the header's button named for the page opens a list of the
//! view's items over the page, with a search at its top that has the
//! keyboard. Up and Down move in the list, Enter opens the item as its card
//! would, and Escape (or a press outside) closes the list and gives the
//! keyboard back to the button.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, KeystrokeEvent, MouseButton, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use helmsmith_theme::native::NativeTheme;

use super::cards::card_label;
use super::ids::{switcher_backdrop_id, switcher_item_id, switcher_list_id, switcher_search_id};
use super::FullViewFrame;
use crate::desktop_model::full_view_vm::{matching, ItemCard};
use crate::registry::OpenAnswer;
use crate::shell_state::FullViewAt;
use crate::theme_adapter::{region_paint, region_token_paint, Region};

/// The list's width, in pixels.
const LIST_WIDTH: f32 = 320.;
/// How far below the frame's top the list opens, under the header.
const LIST_TOP: f32 = 48.;

/// The search's placeholder.
pub fn search_placeholder(noun: &str) -> String {
    format!("Find a {noun}")
}

/// What the list says when no item matches.
pub fn no_match_text(noun: &str) -> String {
    format!("No {noun} matches.")
}

/// The switcher's search field, and what follows its typing and the keys it
/// leaves to the list.
pub(super) fn search(
    noun: &str,
    window: &mut Window,
    cx: &mut Context<FullViewFrame>,
) -> (Entity<InputState>, Vec<Subscription>) {
    let search = cx.new(|cx| InputState::new(window, cx).placeholder(search_placeholder(noun)));
    let typed = cx.subscribe(&search, |frame, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            frame.switcher_at = 0;
            cx.notify();
        }
    });
    // A one-line field takes Up, Down and Enter for itself; the list has
    // them first while it is open.
    let frame = cx.weak_entity();
    let keys = cx.intercept_keystrokes(move |event, window, cx| {
        let _ = frame.update(cx, |frame, cx| frame.switcher_key(event, window, cx));
    });
    (search, vec![typed, keys])
}

impl FullViewFrame {
    /// The items the open list shows, as the search has them.
    fn switcher_items(&self, cx: &gpui_kit::App) -> Vec<ItemCard> {
        let listing = self.items.listing(cx);
        let query = self.search.read(cx).value();
        matching(&listing.items, &query)
            .into_iter()
            .cloned()
            .collect()
    }

    /// The switcher button's press: opens the list over the page, or closes
    /// it when open.
    pub(super) fn toggle_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher_open {
            self.close_switcher(window, cx);
            return;
        }
        if self.now(cx) != Some(FullViewAt::Page) {
            return;
        }
        tracing::debug!(view = self.view, "full view switcher open");
        self.switcher_open = true;
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        let shown = self.items.shown(cx);
        self.switcher_at = self
            .switcher_items(cx)
            .iter()
            .position(|item| Some(&item.id) == shown.as_ref())
            .unwrap_or(0);
        self.search.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Closes the list and gives the keyboard back to the switcher button.
    pub(super) fn close_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.switcher_open {
            return;
        }
        self.switcher_open = false;
        self.switcher_focus.focus(window, cx);
        cx.notify();
    }

    /// Opens the item `id` from the list, which closes.
    fn switch_to(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.switcher_open = false;
        if self.open_item(id, window, cx) == OpenAnswer::NoPage {
            self.switcher_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// The keys the open list takes from its search.
    fn switcher_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.switcher_open || !self.search.focus_handle(cx).is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        if keystroke.modifiers.modified() {
            return;
        }
        let count = self.switcher_items(cx).len();
        match keystroke.key.as_str() {
            "down" => self.switcher_at = (self.switcher_at + 1).min(count.saturating_sub(1)),
            "up" => self.switcher_at = self.switcher_at.saturating_sub(1),
            "enter" => {
                let chosen = self
                    .switcher_items(cx)
                    .get(self.switcher_at.min(count.saturating_sub(1)))
                    .map(|item| item.id.clone());
                if let Some(id) = chosen {
                    self.switch_to(&id, window, cx);
                }
            }
            "escape" => self.close_switcher(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The open list and the press-catcher behind it; none while closed.
    pub(super) fn switcher_list(
        &mut self,
        native: Option<&NativeTheme>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.switcher_open {
            return None;
        }
        let view = self.view;
        let noun = self.copy.noun;
        let items = self.switcher_items(cx);
        // The list follows the items: the selection stays within it.
        self.switcher_at = self.switcher_at.min(items.len().saturating_sub(1));
        let (surface, _) = region_paint(native, Region::Center, cx);
        let border = region_token_paint(native, Region::Center, "border", cx);
        let tile = region_token_paint(native, Region::Center, "accent", cx);
        let muted = region_token_paint(native, Region::Center, "muted-foreground", cx);
        let rows = items.iter().enumerate().map(|(at, item)| {
            let id = item.id.clone();
            let chosen = at == self.switcher_at;
            h_flex()
                .id(switcher_item_id(view, &item.id))
                .role(Role::ListBoxOption)
                .test_support()
                .aria_label(card_label(item))
                .aria_selected(chosen)
                .w_full()
                .px_2()
                .py_1()
                .gap_2()
                .rounded(px(6.))
                .cursor_pointer()
                .when(chosen, |this| this.bg(tile))
                .when(!chosen, |this| this.hover(move |style| style.bg(tile)))
                .on_click(
                    cx.listener(move |frame: &mut FullViewFrame, _, window, cx| {
                        frame.switch_to(&id, window, cx);
                    }),
                )
                .child(Label::new(item.name.clone()).flex_1().truncate())
                .children(
                    item.status
                        .as_ref()
                        .map(|status| Label::new(status.text.clone()).text_color(muted)),
                )
        });
        let none = items
            .is_empty()
            .then(|| Label::new(no_match_text(noun)).text_color(muted));
        let list = v_flex()
            .id(switcher_list_id(view))
            .role(Role::ListBox)
            .test_support()
            // Over the backdrop: a press in the list is the list's alone.
            .occlude()
            .absolute()
            .top(px(LIST_TOP))
            .left(px(16.))
            .w(px(LIST_WIDTH))
            .max_h(px(420.))
            .overflow_y_scroll()
            .p_2()
            .gap_1()
            .bg(surface)
            .border_1()
            .border_color(border)
            .rounded(px(8.))
            .child(
                div()
                    .id(switcher_search_id(view))
                    .child(Input::new(&self.search)),
            )
            .children(rows)
            .children(none);
        let backdrop = div()
            .id(switcher_backdrop_id(view))
            .test_support()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|frame: &mut FullViewFrame, _, window, cx| {
                    frame.close_switcher(window, cx);
                    cx.stop_propagation();
                }),
            );
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(backdrop)
                .child(list)
                .into_any_element(),
        )
    }
}
