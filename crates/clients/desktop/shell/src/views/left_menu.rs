//! The left menu's own controls: the edge button at its foot, which cycles
//! open, icons only and hidden, and the handle a hidden menu leaves at the
//! main row's left edge, which shows it open again. The agents list's
//! header, with its Configs toggle, is the agents pane's.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};
use helmsmith_theme::native::NativeTheme;

use crate::layout_store::LEFT_MENU_HANDLE_WIDTH;
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::view_models::LeftPaneMode;
use crate::views::full_view_frame::ids::{LEFT_MENU_CYCLE_ID, LEFT_MENU_HANDLE_ID};

/// The edge button's words while the menu is open.
pub const SHOW_ICONS_ONLY: &str = "Show icons only";
/// The edge button's words while the menu shows icons only.
pub const HIDE_LEFT_MENU: &str = "Hide the left menu";
/// The handle's words.
pub const SHOW_LEFT_MENU: &str = "Show the left menu";

/// What a press of the menu's controls calls.
pub type MenuAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// The row at the menu's foot with the edge button: at the end when the
/// menu is open, centred in the strip of icons.
pub fn left_menu_foot(
    mode: LeftPaneMode,
    native: Option<&NativeTheme>,
    cycle: MenuAction,
    cx: &App,
) -> impl IntoElement {
    let (_, foreground) = region_paint(native, Region::LeftPane, cx);
    let words = match mode {
        LeftPaneMode::Expanded => SHOW_ICONS_ONLY,
        LeftPaneMode::Compact => HIDE_LEFT_MENU,
    };
    h_flex()
        .flex_none()
        .w_full()
        .p_1()
        .map(|this| match mode {
            LeftPaneMode::Expanded => this.justify_end(),
            LeftPaneMode::Compact => this.justify_center(),
        })
        .child(
            Button::new(LEFT_MENU_CYCLE_ID)
                .ghost()
                .small()
                .icon(Icon::new(IconName::PanelLeftClose).text_color(foreground))
                .tooltip(words)
                .accessibility_label(words)
                .on_click(move |_, window, cx| cycle(window, cx)),
        )
}

/// The strip a hidden menu leaves: the main row's full height, the left
/// menu's surface, a chevron; a click shows the menu open.
pub fn left_menu_handle(
    native: Option<&NativeTheme>,
    open: MenuAction,
    cx: &App,
) -> impl IntoElement {
    let (surface, foreground) = region_paint(native, Region::LeftPane, cx);
    let tile = region_token_paint(native, Region::LeftPane, "accent", cx);
    div()
        .id(LEFT_MENU_HANDLE_ID)
        .role(Role::Button)
        .test_support()
        .aria_label(SHOW_LEFT_MENU)
        .flex_none()
        .h_full()
        .w(LEFT_MENU_HANDLE_WIDTH)
        .flex()
        .items_center()
        .justify_center()
        .bg(surface)
        .hover(move |style| style.bg(tile))
        .cursor_pointer()
        .on_click(move |_, window, cx| open(window, cx))
        .child(
            Icon::new(IconName::ChevronRight)
                .xsmall()
                .text_color(foreground),
        )
}

/// The Configs toggle, first in the agents list's header.
pub const LEFT_MENU_CONFIGS_TOGGLE_ID: &str = "left-menu-configs-toggle";
/// The count of agents waiting on you, beside the Agents title (on the
/// toggle while the Configs list shows).
pub const LEFT_MENU_WAITING_ID: &str = "left-menu-agents-waiting";
/// The Configs toggle's words, its tooltip and accessible name.
pub const SHOW_CONFIGS: &str = "Show the Workspace's configs";
/// The Configs list's element id.
pub const LEFT_MENU_CONFIGS_ID: &str = "left-menu-configs";
