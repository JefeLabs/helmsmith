//! The agents list's header and the Configs list it swaps in. The header's
//! first button, the Configs toggle, swaps the agents for the Workspace's
//! configurations (the full views' buttons, as the shell gives them, in
//! their order) and back; the title says which list shows, and the count of
//! agents waiting on you sits beside "Agents", or on the toggle while the
//! Configs show.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, rems, AnyElement, App, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};
use helmsmith_desktop::left_menu_state::{agents_title_label, MenuList};
use helmsmith_desktop::shell_state::{LeftMenuConfigs, ShellServices};
use helmsmith_desktop::theme_adapter::{region_token_paint, Region};
use helmsmith_desktop::views::full_views::{
    full_view_button_id, full_view_buttons, mark_element, pill_text, OnFullView,
};
use helmsmith_desktop::views::left_menu::{
    LEFT_MENU_CONFIGS_ID, LEFT_MENU_CONFIGS_TOGGLE_ID, LEFT_MENU_WAITING_ID, SHOW_CONFIGS,
};
use helmsmith_theme::native::NativeTheme;

use super::{EXPANDED_TITLE_ID, ROW_MIN_HEIGHT_REMS};

/// What the header and the list read: the list shown, how many agents
/// wait on you, and the Configs the shell gives (none: no toggle).
pub(super) struct MenuLists {
    pub list: MenuList,
    pub waiting: usize,
    pub configs: Option<Rc<dyn LeftMenuConfigs>>,
}

impl MenuLists {
    /// Whether the Configs list shows in the agents' place.
    pub fn configs_shown(&self) -> bool {
        self.configs.is_some() && self.list == MenuList::Configs
    }
}

/// The count of agents waiting on you, in the warning colour; none at 0.
fn waiting_badge(waiting: usize, color: Hsla, over: bool) -> Option<AnyElement> {
    (waiting > 0).then(|| {
        div()
            .id(LEFT_MENU_WAITING_ID)
            .test_support()
            .flex_none()
            .px_1()
            .rounded_full()
            .bg(color)
            .text_xs()
            .when(over, |this| this.absolute().top_0().right_0())
            .child(Label::new(pill_text(u32::try_from(waiting).unwrap_or(u32::MAX))).text_xs())
            .into_any_element()
    })
}

/// The Configs toggle, pressed while the Configs show, with the count of
/// agents waiting on you on it then; none while the shell gives no Configs.
pub(super) fn configs_toggle(
    lists: &MenuLists,
    services: &ShellServices,
    (foreground, warn): (Hsla, Hsla),
) -> Option<AnyElement> {
    lists.configs.as_ref()?;
    let shown = lists.configs_shown();
    let chrome = services.chrome.downgrade();
    let badge = shown
        .then(|| waiting_badge(lists.waiting, warn, true))
        .flatten();
    Some(
        div()
            .relative()
            .flex_none()
            .child(
                Button::new(LEFT_MENU_CONFIGS_TOGGLE_ID)
                    .icon(
                        gpui_kit::component::Icon::new(IconName::SlidersHorizontal)
                            .text_color(foreground),
                    )
                    .ghost()
                    .small()
                    .selected(shown)
                    .toggled(shown)
                    .tooltip(SHOW_CONFIGS)
                    .accessibility_label(SHOW_CONFIGS)
                    .on_click(move |_, _, cx| {
                        tracing::debug!(source = "toggle", "left menu list");
                        let _ = chrome.update(cx, |chrome, cx| chrome.toggle_left_menu_list(cx));
                    }),
            )
            .children(badge)
            .into_any_element(),
    )
}

/// The expanded header: the title of the list shown (with the count beside
/// "Agents"), then the toggle, then New agent and its chooser while the
/// agents show.
pub(super) fn expanded_header(
    lists: &MenuLists,
    toggle: Option<AnyElement>,
    new_agent: Option<AnyElement>,
    warn: Hsla,
) -> impl IntoElement {
    let configs = lists.configs_shown();
    let (title, label) = if configs {
        (
            MenuList::Configs.label(),
            MenuList::Configs.label().to_owned(),
        )
    } else {
        (MenuList::Agents.label(), agents_title_label(lists.waiting))
    };
    let badge = (!configs)
        .then(|| waiting_badge(lists.waiting, warn, false))
        .flatten();
    h_flex()
        .flex_none()
        .w_full()
        .items_center()
        .justify_between()
        .gap_2()
        .pl_3()
        .pr_1()
        .py_2()
        .child(
            h_flex()
                .min_w_0()
                .gap_1p5()
                .items_center()
                .child(
                    div()
                        .id(EXPANDED_TITLE_ID)
                        // A node needs an id and a role to reach assistive
                        // technology.
                        .role(Role::Heading)
                        .test_support()
                        .aria_label(label)
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(badge),
        )
        .child(
            h_flex()
                .flex_none()
                .items_center()
                .gap_0p5()
                .children(toggle)
                .children(new_agent),
        )
}

/// The Configs list in the agents' place: a row per full view, as an
/// agent's row is sized, its name on one line (icons only: its icon).
pub(super) fn configs_list(
    configs: &Rc<dyn LeftMenuConfigs>,
    compact: bool,
    native: Option<&NativeTheme>,
    (foreground, hover): (Hsla, Hsla),
    cx: &App,
) -> AnyElement {
    let buttons = configs.buttons(cx);
    let press: OnFullView = {
        let configs = configs.clone();
        Rc::new(move |id, window: &mut Window, cx: &mut App| configs.press(id, window, cx))
    };
    if compact {
        return full_view_buttons(buttons, true, native, &press, cx)
            .unwrap_or_else(|| div().into_any_element());
    }
    let tile = region_token_paint(native, Region::LeftPane, "accent", cx);
    let rows = buttons.into_iter().map(|button| {
        let id = button.id;
        let press = press.clone();
        let mark = button.mark.as_ref().map(|mark| {
            let color = region_token_paint(native, Region::LeftPane, mark.token, cx);
            mark_element(id, mark, color, false)
        });
        h_flex()
            .id(full_view_button_id(id))
            .role(Role::Button)
            .test_support()
            .aria_label(button.label())
            .aria_selected(button.open)
            .flex_none()
            .w_full()
            .min_h(rems(ROW_MIN_HEIGHT_REMS))
            .items_center()
            .gap_2()
            .px_3()
            .cursor_pointer()
            .text_sm()
            .text_color(foreground)
            .when(button.open, |this| this.bg(tile))
            .when(!button.open, |this| {
                this.hover(move |style| style.bg(hover))
            })
            // The press keeps the keyboard where it is, so the view knows
            // where to give it back.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(move |_, window, cx| press(id, window, cx))
            .child(Label::new(button.name).flex_1().min_w_0().truncate())
            .children(mark)
    });
    v_flex()
        .id(LEFT_MENU_CONFIGS_ID)
        .test_support()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .gap_0p5()
        .children(rows)
        .into_any_element()
}
