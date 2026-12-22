//! Drops over a page. A web page is a native view, and GPUI gives a native view a hitbox that
//! keeps the pointer from everything behind it: a dock group's content, which takes the drop of
//! a tab, never sees the pointer over the page it shows. So while a drag that the dock takes is
//! over a group, [`DropsOverPages`] lays a clear element over the group's content, in front of
//! the page, and hands what is dropped on it to the group, as the content would have.

use std::rc::Rc;

use gpui_kit::component::dock::{
    AnyDrag, DragPanel, DropIndicator, TabGroupContext, TabGroupRenderer,
};
use gpui_kit::{
    deferred, div, AnyElement, AnyView, App, Div, InteractiveElement as _, IntoElement,
    ParentElement as _, Stateful, Styled as _, TestSupportExt as _, Window,
};

/// The clear element over a page while something is dragged over it.
pub const PAGE_DROP_ID: &str = "page-drop";

/// A tab group's skin, whose content takes a drop where a page covers it too.
pub struct DropsOverPages(Rc<dyn TabGroupRenderer>);

impl DropsOverPages {
    /// `skin`, with its groups' content open to drops over a page.
    pub fn new(skin: Rc<dyn TabGroupRenderer>) -> Rc<Self> {
        Rc::new(Self(skin))
    }
}

/// The clear element in front of `group`'s content, while a tab or something of the host's own
/// is dragged over it: the group says where it would land then, and only then. At any other
/// time the element would take the pointer from the page, which has it only while nothing that
/// takes the pointer lies in front.
fn drop_cover(group: &TabGroupContext) -> Option<impl IntoElement> {
    let placement = group.drop_indicator()?.placement();
    let (tabs, items) = (group.clone(), group.clone());
    let cover = div()
        .id(PAGE_DROP_ID)
        .absolute()
        .inset_0()
        // The group knows itself where the tab lands.
        .on_drop(move |tab: &DragPanel, window, cx| {
            tabs.drop_panel(tab.clone(), None, true, window, cx);
        })
        .on_drop(move |item: &AnyDrag, window, cx| {
            items.drop_item(item.clone(), placement, window, cx);
        })
        .test_support();
    // The content's frame is given its children before the page: deferred, the element is laid
    // over the page all the same.
    Some(deferred(cover))
}

impl TabGroupRenderer for DropsOverPages {
    fn frame(&self, group: &TabGroupContext, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.0.frame(group, window, cx)
    }

    fn content_frame(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.0
            .content_frame(group, window, cx)
            .children(drop_cover(group))
    }

    fn render_tab_bar(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.0.render_tab_bar(group, window, cx)
    }

    fn render_active_panel(
        &self,
        panel: AnyView,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.0.render_active_panel(panel, group, window, cx)
    }

    fn render_drop_indicator(
        &self,
        indicator: DropIndicator,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.0.render_drop_indicator(indicator, window, cx)
    }

    fn render_empty(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.0.render_empty(group, window, cx)
    }
}
