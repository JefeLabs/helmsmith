//! What the sheets of prompt-based operations share: a menu of values whose
//! button reads the value chosen, checked among its entries, and a caption
//! above a control.

use gpui_kit::component::button::Button;
use gpui_kit::component::{v_flex, Disableable as _, Sizable as _};
use gpui_kit::{
    div, Context, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement as _, Styled as _,
    WeakEntity, Window,
};

use crate::desktop_model::words::{shown_text, MAX_SHOWN_LABEL_CHARS};
use crate::views::input_form::menu_entry;

/// Entry `index` of the menu `menu`.
pub(super) fn choice_id(menu: &str, index: usize) -> ElementId {
    ElementId::Name(format!("{menu}-{index}").into())
}

/// What a pick of a menu's entry does to the sheet `S`.
pub(super) type Pick<S, T> = fn(&mut S, T, &mut Window, &mut Context<S>);

/// One of a sheet's menus: each entry's value and text, the value checked,
/// the button's text, and what a pick does.
pub(super) struct Menu<S, T> {
    id: &'static str,
    items: Vec<(T, String)>,
    chosen: Option<T>,
    shown: String,
    pick: Pick<S, T>,
}

impl<S: 'static, T: Clone + PartialEq + 'static> Menu<S, T> {
    /// A choice: the button reads the entry of `chosen`, which is checked.
    pub(super) fn choice(
        id: &'static str,
        items: Vec<(T, String)>,
        chosen: T,
        pick: Pick<S, T>,
    ) -> Self {
        let shown = items
            .iter()
            .find(|(value, _)| *value == chosen)
            .map(|(_, text)| text.clone())
            .unwrap_or_default();
        Self {
            id,
            items,
            chosen: Some(chosen),
            shown,
            pick,
        }
    }

    /// A menu of actions: the button reads `shown` and no entry is checked.
    pub(super) fn actions(
        id: &'static str,
        items: Vec<(T, String)>,
        shown: String,
        pick: Pick<S, T>,
    ) -> Self {
        Self {
            id,
            items,
            chosen: None,
            shown,
            pick,
        }
    }

    /// Keeps the value chosen offered when the items no longer hold it, named by `name`: a
    /// value picked that left its list while the sheet is open (a repository no longer added,
    /// a model or a level no longer listed) still reads on the button, as a stored one does.
    pub(super) fn keeping(mut self, name: impl FnOnce(&T) -> String) -> Self {
        let Some(chosen) = self.chosen.clone() else {
            return self;
        };
        if !self.items.iter().any(|(value, _)| *value == chosen) {
            let text = name(&chosen);
            self.shown.clone_from(&text);
            self.items.push((chosen, text));
        }
        self
    }

    /// The button that opens the entries; each one's text is shown on one
    /// line, cut as a label is.
    pub(super) fn button(self, off: bool, sheet: WeakEntity<S>) -> impl IntoElement {
        let Menu {
            id,
            items,
            chosen,
            shown,
            pick,
        } = self;
        let trigger = Button::new(id)
            .label(shown_text(&shown, MAX_SHOWN_LABEL_CHARS))
            .outline()
            .small()
            .dropdown_caret(true)
            .disabled(off);
        crate::views::overlay::dropdown_menu(trigger, move |mut menu, _, _| {
            for (index, (value, text)) in items.iter().enumerate() {
                let (sheet, value) = (sheet.clone(), value.clone());
                menu = menu.item(
                    menu_entry(
                        choice_id(id, index),
                        shown_text(text, MAX_SHOWN_LABEL_CHARS),
                    )
                    .checked(chosen.as_ref() == Some(&value))
                    .on_click(move |_, window, cx| {
                        let value = value.clone();
                        let _ = sheet.update(cx, |sheet, cx| pick(sheet, value, window, cx));
                    }),
                );
            }
            menu
        })
    }
}

/// A caption above its control.
pub(super) fn captioned(caption: &'static str, control: impl IntoElement, muted: Hsla) -> Div {
    v_flex()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(caption),
        )
        .child(div().child(control))
}
