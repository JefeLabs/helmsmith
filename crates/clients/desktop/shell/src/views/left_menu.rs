//! The left menu's own controls: the "Agents | Configs" switch under the
//! Workspace card, the edge button at its foot, which cycles open, icons
//! only and hidden, and the handle a hidden menu leaves at the main row's
//! left edge, which shows it open again.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window,
};
use helmsmith_theme::native::NativeTheme;

use crate::layout_store::LEFT_MENU_HANDLE_WIDTH;
use crate::left_menu_state::{agents_tab_label, MenuTab};
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::view_models::LeftPaneMode;
use crate::views::full_view_frame::ids::{LEFT_MENU_CYCLE_ID, LEFT_MENU_HANDLE_ID};
use crate::views::full_views::pill_text;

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

/// The tab switch's element id.
pub const LEFT_MENU_TABS_ID: &str = "left-menu-tabs";
/// The Agents tab's element id.
pub const LEFT_MENU_TAB_AGENTS_ID: &str = "left-menu-tab-agents";
/// The Configs tab's element id.
pub const LEFT_MENU_TAB_CONFIGS_ID: &str = "left-menu-tab-configs";
/// The badge on the Agents tab: how many agents wait on you.
pub const LEFT_MENU_WAITING_ID: &str = "left-menu-tab-agents-waiting";
/// The key context of the tab switch.
pub const TABS_KEY_CONTEXT: &str = "LeftMenuTabs";

/// What choosing a tab calls.
pub type ChooseTab = Rc<dyn Fn(MenuTab, &mut Window, &mut App)>;

/// The "Agents | Configs" switch under the Workspace card: one keyboard
/// stop, the arrow keys move between the two; a row when the menu is open,
/// stacked icons when it shows icons only. The Agents tab carries the count
/// of agents waiting on you, none at 0.
pub fn left_menu_tabs(
    (tab, waiting, mode): (MenuTab, usize, LeftPaneMode),
    native: Option<&NativeTheme>,
    focus: &FocusHandle,
    choose: ChooseTab,
    cx: &App,
) -> impl IntoElement {
    let (_, foreground) = region_paint(native, Region::LeftPane, cx);
    let tile = region_token_paint(native, Region::LeftPane, "accent", cx);
    let warn = region_token_paint(native, Region::LeftPane, "status-warn", cx);
    let compact = mode == LeftPaneMode::Compact;
    let keys = choose.clone();
    let tabs = [MenuTab::Agents, MenuTab::Configs].map(|this_tab| {
        let chosen = this_tab == tab;
        let choose = choose.clone();
        let (id, icon, label) = match this_tab {
            MenuTab::Agents => (
                LEFT_MENU_TAB_AGENTS_ID,
                IconName::Bot,
                agents_tab_label(waiting),
            ),
            MenuTab::Configs => (
                LEFT_MENU_TAB_CONFIGS_ID,
                IconName::SlidersHorizontal,
                MenuTab::Configs.label().to_owned(),
            ),
        };
        let badge = (this_tab == MenuTab::Agents && waiting > 0).then(|| {
            div()
                .id(LEFT_MENU_WAITING_ID)
                .test_support()
                .flex_none()
                .px_1()
                .rounded_full()
                .bg(warn)
                .text_xs()
                .child(Label::new(pill_text(u32::try_from(waiting).unwrap_or(u32::MAX))).text_xs())
                .when(compact, |this| this.absolute().top_0().right_0())
        });
        h_flex()
            .id(id)
            .role(Role::Tab)
            .test_support()
            .aria_label(label.clone())
            .aria_selected(chosen)
            .relative()
            .gap_1()
            .px_2()
            .py_1()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .text_sm()
            .text_color(foreground)
            .when(!compact, |this| this.flex_1())
            .when(chosen, |this| this.bg(tile))
            .when(!chosen, |this| this.hover(move |style| style.bg(tile)))
            .on_click(move |_, window, cx| choose(this_tab, window, cx))
            .map(|this| {
                if compact {
                    this.child(Icon::new(icon).small().text_color(foreground))
                } else {
                    this.child(Label::new(this_tab.label()))
                }
            })
            .children(badge)
    });
    div()
        .id(LEFT_MENU_TABS_ID)
        .role(Role::TabList)
        .test_support()
        .track_focus(focus)
        .key_context(TABS_KEY_CONTEXT)
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let next = match event.keystroke.key.as_str() {
                "left" | "up" | "right" | "down" => tab.other(),
                _ => return,
            };
            keys(next, window, cx);
            cx.stop_propagation();
        })
        .flex_none()
        .w_full()
        .p_1()
        .gap_0p5()
        .flex()
        .map(|this| {
            if compact {
                this.flex_col().items_center()
            } else {
                this.flex_row()
            }
        })
        .children(tabs)
}
