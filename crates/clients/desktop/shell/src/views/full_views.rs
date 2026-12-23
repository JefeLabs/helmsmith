//! The left pane's buttons of the full views the features registered, between
//! the Workspace card and the agents: each opens its view over everything
//! right of the left pane. Expanded, a button shows its icon and name; in the
//! compact strip, its icon alone, its name the tooltip. A view's mark sits on
//! its button: a pill with its count, or a dot.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Icon, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, ElementId, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};
use helmsmith_theme::native::NativeTheme;

use crate::registry::ViewMark;
use crate::theme_adapter::{region_paint, region_token_paint, Region};

/// Element id of the row of full views' buttons; not drawn with none
/// registered.
pub const FULL_VIEWS_ID: &str = "full-views";
/// The largest count a pill shows; above it, [`MANY_TEXT`].
const MOST_SHOWN: u32 = 99;
/// What a pill shows above [`MOST_SHOWN`].
pub const MANY_TEXT: &str = "99+";
const DOT_SIZE: f32 = 6.;
const DOT_INSET: f32 = 3.;

/// `full-view-{id}`: the button of the full view `id`.
pub fn full_view_button_id(id: &str) -> ElementId {
    ElementId::Name(format!("full-view-{id}").into())
}

/// `full-view-{id}-mark`: the mark on the full view `id`'s button.
pub fn full_view_mark_id(id: &str) -> ElementId {
    ElementId::Name(format!("full-view-{id}-mark").into())
}

/// The text a pill shows for `count`.
pub fn pill_text(count: u32) -> String {
    if count > MOST_SHOWN {
        MANY_TEXT.to_owned()
    } else {
        count.to_string()
    }
}

/// A full view's button, as the left pane draws it.
pub struct FullViewButton {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: IconName,
    pub mark: Option<ViewMark>,
    /// Its view is open.
    pub open: bool,
}

impl FullViewButton {
    /// Its accessible name, and the compact strip's tooltip: its name, then
    /// its mark's words.
    pub fn label(&self) -> SharedString {
        match &self.mark {
            Some(mark) => format!("{}, {}", self.name, mark.words).into(),
            None => self.name.into(),
        }
    }
}

/// What a click on a full view's button calls, with the view's id.
pub type OnFullView = Rc<dyn Fn(&'static str, &mut Window, &mut App)>;

/// The buttons, top to bottom in registration order; `None` with none.
pub fn full_view_buttons(
    buttons: Vec<FullViewButton>,
    compact: bool,
    native: Option<&NativeTheme>,
    on_click: &OnFullView,
    cx: &App,
) -> Option<AnyElement> {
    if buttons.is_empty() {
        return None;
    }
    let (_, foreground) = region_paint(native, Region::LeftPane, cx);
    let tile = region_token_paint(native, Region::LeftPane, "accent", cx);
    let rows = buttons.into_iter().map(|button| {
        let mark = button
            .mark
            .as_ref()
            .map(|mark| region_token_paint(native, Region::LeftPane, mark.token, cx));
        if compact {
            compact_button(button, (foreground, tile), mark, on_click)
        } else {
            expanded_button(button, (foreground, tile), mark, on_click)
        }
    });
    Some(
        v_flex()
            .id(FULL_VIEWS_ID)
            .test_support()
            .flex_none()
            .w_full()
            .p_1()
            .gap_0p5()
            .when(compact, |this| this.items_center())
            .children(rows)
            .into_any_element(),
    )
}

/// Expanded: the icon and the name on one row, the mark's pill (or dot) at
/// its end; the row drawn selected while its view is open.
fn expanded_button(
    button: FullViewButton,
    (foreground, tile): (Hsla, Hsla),
    mark_color: Option<Hsla>,
    on_click: &OnFullView,
) -> AnyElement {
    let id = button.id;
    let label = button.label();
    let on_click = on_click.clone();
    h_flex()
        .id(full_view_button_id(id))
        .role(Role::Button)
        .test_support()
        .aria_label(label)
        .aria_selected(button.open)
        .w_full()
        .gap_2()
        .px_2()
        .py_1()
        .rounded(px(6.))
        .items_center()
        .cursor_pointer()
        .text_sm()
        .text_color(foreground)
        .when(button.open, |this| this.bg(tile))
        .when(!button.open, |this| this.hover(move |style| style.bg(tile)))
        // The press keeps the keyboard where it is, so the view knows where
        // to give it back; the shell would take it otherwise.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(move |_, window, cx| on_click(id, window, cx))
        .child(Icon::new(button.icon).small().text_color(foreground))
        .child(Label::new(button.name).flex_1().min_w_0().truncate())
        .when_some(
            button.mark.as_ref().zip(mark_color),
            |this, (mark, color)| this.child(mark_element(id, mark, color, false)),
        )
        .into_any_element()
}

/// Compact: the icon alone, named and described by its label, the mark over
/// its top right corner.
fn compact_button(
    button: FullViewButton,
    (foreground, tile): (Hsla, Hsla),
    mark_color: Option<Hsla>,
    on_click: &OnFullView,
) -> AnyElement {
    let id = button.id;
    let label = button.label();
    let on_click = on_click.clone();
    let tip = label.clone();
    let made = Button::new(full_view_button_id(id))
        .ghost()
        .small()
        .selected(button.open)
        .when(button.open, |this| this.bg(tile))
        .icon(Icon::new(button.icon).text_color(foreground))
        .tooltip(tip)
        .accessibility_label(label)
        .on_click(move |_, window, cx| on_click(id, window, cx));
    div()
        .relative()
        .flex_none()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .child(made)
        .when_some(
            button.mark.as_ref().zip(mark_color),
            |this, (mark, color)| this.child(mark_element(id, mark, color, true)),
        )
        .into_any_element()
}

/// A mark: a pill with its count, or a dot with none; over the corner when
/// `over`, else in line.
pub fn mark_element(id: &'static str, mark: &ViewMark, color: Hsla, over: bool) -> AnyElement {
    let base = div()
        .id(full_view_mark_id(id))
        .test_support()
        .flex_none()
        .rounded_full()
        .bg(color)
        .when(over, |this| {
            this.absolute().top(px(DOT_INSET)).right(px(DOT_INSET))
        });
    match mark.count {
        Some(count) => base
            .px_1()
            .text_xs()
            .line_height(px(14.))
            .child(Label::new(pill_text(count.get())).text_xs())
            .into_any_element(),
        None => base.size(px(DOT_SIZE)).into_any_element(),
    }
}
