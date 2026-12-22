//! The terminal's find bar: a field over the grid that finds plain text in the screen and its
//! scrollback, and says which match is shown of how many.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, Sizable as _};
use gpui_kit::{
    div, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};

/// The field's placeholder.
pub const FIND_PLACEHOLDER: &str = "Find";
/// What the count says with no match.
pub const NO_MATCHES: &str = "No matches";

/// Element id of the find bar.
pub const FIND_BAR_ID: &str = "terminal-find-bar";
/// Element id of the find bar's field.
pub const FIND_INPUT_ID: &str = "terminal-find-input";
/// Element id of the find bar's count.
pub const FIND_COUNT_ID: &str = "terminal-find-count";

/// The count's text: `2 of 5`, or `No matches`.
pub fn count_text(at: Option<(usize, usize)>) -> SharedString {
    match at {
        Some((index, count)) if count > 0 => format!("{} of {count}", index + 1).into(),
        _ => NO_MATCHES.into(),
    }
}

/// The find bar a terminal shows above its grid while the person finds.
pub struct FindBar {
    pub(crate) input: Entity<InputState>,
    pub(crate) count: SharedString,
    pub(crate) _events: Subscription,
}

impl FindBar {
    /// A bar whose field the view `V` hears through `subscribe`.
    pub fn new<V: 'static>(
        window: &mut Window,
        cx: &mut Context<V>,
        subscribe: impl FnOnce(&Entity<InputState>, &mut Window, &mut Context<V>) -> Subscription,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(FIND_PLACEHOLDER));
        let events = subscribe(&input, window, cx);
        input.update(cx, |input, cx| input.focus(window, cx));
        Self {
            input,
            count: NO_MATCHES.into(),
            _events: events,
        }
    }

    /// The text the field holds.
    pub fn text(&self, cx: &gpui_kit::App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// The bar, with its field and its count.
    pub fn element(&self) -> impl IntoElement {
        h_flex()
            .id(FIND_BAR_ID)
            .test_support()
            .flex_none()
            .w_full()
            .gap_2()
            .items_center()
            .px_3()
            .py_1()
            .child(
                div()
                    .w_64()
                    .child(Input::new(&self.input).id(FIND_INPUT_ID).small()),
            )
            .child(
                div()
                    .id(FIND_COUNT_ID)
                    .test_support()
                    .aria_label(self.count.clone())
                    .text_sm()
                    .child(self.count.clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::count_text;

    #[test]
    fn the_count_says_which_of_how_many() {
        assert_eq!(count_text(Some((0, 2))), "1 of 2");
        assert_eq!(count_text(Some((1, 2))), "2 of 2");
        assert_eq!(count_text(None), "No matches");
    }
}
