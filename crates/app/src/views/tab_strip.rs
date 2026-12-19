//! The strip of each group in the tabs' area, drawn by our own [`TabGroupRenderer`]: the agents
//! toggle (in the left-most group only), then one tab per chat (its agent's colour along its
//! top, its title and its close button) in a row that scrolls sideways, then a list of the
//! group's tabs while they do not all fit, and the split button pinned at the right end. It
//! wires the toolkit's own tab drags and drops, and draws where a tab dropped on a group's
//! content lands. It edits nothing itself: every click goes to [`TabStripActions`].
//!
//! [`TabsAreaSkin`] is the tabs' area's skin: gpui-component's own for the area and its splits,
//! and the strip for every group.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName as KitIcon;
use gpui_kit::base::ResizeHandleContext;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{
    DockArea, DockAreaRenderer, DockPlacement, DockSkin, DragPanel, DropIndicator, NodeId, PaneRef,
    PanelId, TabGroupContext, TabGroupRenderer,
};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{
    h_flex, ActiveTheme as _, Disableable as _, ElementExt as _, Icon, IconName, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, App, AppContext as _, Axis, Bounds, Context, Div, ElementId,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    WeakEntity, Window,
};
use helmsmith_protocol::ids::AgentId;
use helmsmith_theme::native::NativeTheme;

use crate::shell_state::ShellServices;
use crate::theme_adapter::{agent_accent, region_paint, region_token_paint, srgb_to_hsla, Region};
use crate::view_models::{tab_title, LeftPaneMode};
use crate::views::chat_panel::ChatPanel;
use crate::views::overlay::dropdown_menu;

/// The widest a tab is drawn; a longer title is cut short with an ellipsis,
/// so one long agent name never pushes the other tabs off the strip.
pub const TAB_MAX_WIDTH: Pixels = px(240.);

/// Element id of the button that compacts or expands the agents pane.
pub const TOGGLE_AGENTS_ID: &str = "toggle-agents-pane";

/// How tall a strip, and each of its tabs, is.
const STRIP_HEIGHT: Pixels = px(32.);
/// The narrowest the empty end of a strip is, so a tab can always be dropped past the last.
const STRIP_END_MIN_WIDTH: Pixels = px(32.);

/// How tall the agent's colour along the top of a tab is.
pub const TAB_ACCENT_HEIGHT: Pixels = px(2.);
/// How strong the agent's colour is on a tab its group does not show.
pub const TAB_ACCENT_FADED: f32 = 0.35;
/// The split button's hover text while it can split, and its accessibility label.
pub const SPLIT_RIGHT: &str = "Split right";
/// The split button's hover text on a group of one tab, where it is disabled.
pub const SPLIT_DISABLED: &str = "Open a second tab to split";
/// The list button's hover text and accessibility label.
pub const ALL_TABS: &str = "All tabs in this group";
/// Element id of the mark that shows where a tab dropped on a group's content lands.
pub const DROP_INDICATOR_ID: &str = "drop-indicator";

/// Element id of `agent`'s tab.
pub fn tab_id(agent: AgentId) -> ElementId {
    ElementId::Name(format!("tab-{agent}").into())
}

/// Element id of the title in `agent`'s tab.
pub fn tab_title_id(agent: AgentId) -> ElementId {
    ElementId::Name(format!("tab-title-{agent}").into())
}

/// Element id of the agent's colour along the top of `agent`'s tab.
pub fn tab_accent_id(agent: AgentId) -> ElementId {
    ElementId::Name(format!("tab-accent-{agent}").into())
}

/// Element id of the close button of `agent`'s tab.
pub fn close_button_id(agent: AgentId) -> ElementId {
    ElementId::Name(format!("close-tab-{agent}").into())
}

/// Element id of the strip of the group `group`.
pub fn group_strip_id(group: NodeId) -> ElementId {
    ("tab-strip", group.as_u64()).into()
}

/// Element id of the empty end of `group`'s strip, after its last tab.
pub fn strip_end_id(group: NodeId) -> ElementId {
    ("strip-end", group.as_u64()).into()
}

/// Element id of the button that lists `group`'s tabs.
pub fn list_button_id(group: NodeId) -> ElementId {
    ("all-tabs", group.as_u64()).into()
}

/// Element id of `group`'s split button.
pub fn split_button_id(group: NodeId) -> ElementId {
    ("split-right", group.as_u64()).into()
}

/// An action on one agent's tab.
pub type TabAction = Rc<dyn Fn(AgentId, &mut Window, &mut App)>;
/// A split of a group: the group's shown agent, and the group.
pub type SplitAction = Rc<dyn Fn(AgentId, NodeId, &mut Window, &mut App)>;
/// An action on the window, such as the agents toggle.
pub type WindowAction = Rc<dyn Fn(&mut Window, &mut App)>;
/// A drag of one agent's tab that has started.
pub type DragAction = Rc<dyn Fn(AgentId, &mut App)>;

/// What the strip asks of the app. The strip edits nothing itself.
#[derive(Clone)]
pub struct TabStripActions {
    /// A tab was clicked, or picked from the group's list.
    pub select: TabAction,
    /// A tab's close button was clicked.
    pub close: TabAction,
    /// A split button was clicked.
    pub split: SplitAction,
    /// The agents toggle was clicked.
    pub toggle_agents: WindowAction,
    /// A tab started to be dragged.
    pub drag_started: DragAction,
}

/// One tab as the strip draws it.
struct TabItem {
    /// Its place in its group.
    ix: usize,
    agent: AgentId,
    title: SharedString,
    /// The agent's colour; `None` only if no theme is known.
    accent: Option<Hsla>,
}

/// A group's sideways scroll, the place in the row of the tab it last brought into view, and
/// whether the group's tabs overflowed its row when the strip was last drawn.
#[derive(Default)]
struct GroupScroll {
    handle: ScrollHandle,
    shown: Option<usize>,
    overflow: bool,
}

/// The `(surface, foreground)` pairs the strip paints with: the strip's own, and the shown
/// tab's, which sits on the center's surface. A tab its group does not show is titled in the
/// strip's muted text.
#[derive(Clone, Copy)]
struct Paint {
    strip: (Hsla, Hsla),
    shown: (Hsla, Hsla),
    muted: Hsla,
}

impl Paint {
    /// The colours of the strip and of its tabs in `native`, the app's theme.
    fn new(native: Option<&NativeTheme>, cx: &App) -> Self {
        Self {
            strip: region_paint(native, Region::TabStrip, cx),
            shown: region_paint(native, Region::Center, cx),
            muted: region_token_paint(native, Region::TabStrip, "muted-foreground", cx),
        }
    }

    /// The colour of a tab's title and close icon: the center's text on the tab its group
    /// shows, the strip's muted text on the others.
    fn tab_text(self, shown: bool) -> Hsla {
        if shown {
            self.shown.1
        } else {
            self.muted
        }
    }
}

/// Our [`TabGroupRenderer`]. One strip draws every group of its area.
/// The agent of the tab whose panel is the one given, while the area holds it.
pub type AgentOf = Rc<dyn Fn(PanelId) -> Option<AgentId>>;

pub struct TabStrip {
    area: WeakEntity<DockArea>,
    services: ShellServices,
    actions: TabStripActions,
    /// Each tab's agent, by its panel.
    agent_of: Option<AgentOf>,
    /// Each group's scroll, by its node. A group whose node changes starts unscrolled.
    scrolls: RefCell<HashMap<u64, GroupScroll>>,
}

impl TabStrip {
    /// The strip of `area`'s groups, reading its agents and colours from `services`.
    pub fn new(
        area: WeakEntity<DockArea>,
        services: ShellServices,
        actions: TabStripActions,
    ) -> Self {
        Self {
            area,
            services,
            actions,
            agent_of: None,
            scrolls: RefCell::default(),
        }
    }

    /// [`TabStrip::new`], each tab's agent read from `agent_of` by the tab's panel.
    pub fn reading(
        area: WeakEntity<DockArea>,
        services: ShellServices,
        actions: TabStripActions,
        agent_of: AgentOf,
    ) -> Self {
        Self {
            agent_of: Some(agent_of),
            ..Self::new(area, services, actions)
        }
    }

    /// The groups of the area's center, depth first: the left-most first.
    fn groups(&self, cx: &App) -> Vec<NodeId> {
        let mut found = Vec::new();
        let Some(area) = self.area.upgrade() else {
            return found;
        };
        if let Some(tree) = area.read(cx).layout(DockPlacement::Center) {
            tree.root().walk(&mut |node| {
                if matches!(node.kind(), PaneRef::Tabs { .. }) {
                    found.push(node.id());
                }
            });
        }
        found
    }

    /// The scroll of the group `node`, and whether its tabs overflow its row, as the last frame
    /// laid the row out. The shown tab, at `shown` in the row, is brought into view whenever it
    /// changed (a group seen for the first time included) and whenever the overflow did: the
    /// list button comes or goes with it, which narrows or widens the row. The scrolls of
    /// groups no longer in `live` are dropped.
    fn scroll(&self, node: NodeId, shown: Option<usize>, live: &[NodeId]) -> (ScrollHandle, bool) {
        let mut scrolls = self.scrolls.borrow_mut();
        scrolls.retain(|kept, _| live.iter().any(|live| live.as_u64() == *kept));
        let scroll = scrolls.entry(node.as_u64()).or_default();
        let overflow = overflows(&scroll.handle);
        if scroll.shown != shown || scroll.overflow != overflow {
            scroll.shown = shown;
            scroll.overflow = overflow;
            if let Some(shown) = shown {
                scroll.handle.scroll_to_item(shown);
            }
        }
        (scroll.handle.clone(), overflow)
    }

    /// The colours of the strip and of its shown tab, from the app's appearance.
    fn paint(&self, cx: &App) -> Paint {
        Paint::new(self.services.appearance.read(cx).native_theme(), cx)
    }

    /// The tabs of `group`'s chats, in order.
    fn items(&self, group: &TabGroupContext, cx: &App) -> Vec<TabItem> {
        let agents = self.services.agents.read(cx);
        let native = self.services.appearance.read(cx).native_theme();
        group
            .panels()
            .iter()
            .enumerate()
            .filter_map(|(ix, panel)| {
                let agent = match &self.agent_of {
                    Some(agent_of) => agent_of(panel.panel_id(cx))?,
                    None => panel.view().downcast::<ChatPanel>().ok()?.read(cx).agent(),
                };
                let known = agents.agent(agent);
                Some(TabItem {
                    ix,
                    agent,
                    title: known
                        .map(|agent| tab_title(agent).into())
                        .unwrap_or_default(),
                    accent: known
                        .zip(native)
                        .map(|(agent, native)| srgb_to_hsla(agent_accent(native, agent.color.h))),
                })
            })
            .collect()
    }

    /// The control that compacts or expands the agents pane.
    fn toggle(&self, foreground: Hsla, cx: &App) -> impl IntoElement {
        let toggle = self.actions.toggle_agents.clone();
        agents_toggle(&self.services, toggle, foreground, cx)
    }

    /// One tab: the agent's colour along its top (full when its group shows it, faded
    /// otherwise), its title and its close button. A click selects it. It drags as the
    /// toolkit's tab does, and a tab dropped on it takes its place and shows.
    fn tab(
        &self,
        group: &TabGroupContext,
        item: TabItem,
        paint: Paint,
        cx: &App,
    ) -> impl IntoElement {
        let TabItem {
            ix,
            agent,
            title,
            accent,
        } = item;
        let shown = ix == group.active_ix();
        let foreground = paint.tab_text(shown);
        let select = self.actions.select.clone();
        let started = self.actions.drag_started.clone();
        let drag = group.drag_panel(ix, cx).filter(|_| group.is_draggable());
        let target = group.clone();
        h_flex()
            .id(tab_id(agent))
            .role(Role::Tab)
            .aria_label(title.clone())
            .aria_selected(shown)
            .relative()
            .flex_none()
            .h(STRIP_HEIGHT)
            .max_w(TAB_MAX_WIDTH)
            .gap_1()
            .pl_3()
            .pr_1()
            .text_sm()
            .text_color(foreground)
            .when(shown, |tab| tab.bg(paint.shown.0))
            .when_some(accent, |tab, accent| {
                let accent = if shown {
                    accent
                } else {
                    accent.opacity(TAB_ACCENT_FADED)
                };
                tab.child(accent_border(agent, accent))
            })
            .child(
                div()
                    .id(tab_title_id(agent))
                    .test_support()
                    .min_w_0()
                    // The toolkit's tab sets its text's line this tight, so a title fits
                    // the strip at the largest text.
                    .line_height(relative(1.25))
                    .truncate()
                    .child(title.clone()),
            )
            .child(self.close_button(agent, &title, foreground))
            .on_click(move |_, window, cx| select(agent, window, cx))
            .when_some(drag, |tab, drag| {
                tab.on_drag(drag, move |drag, offset, _, cx| {
                    started(agent, cx);
                    drag.set_drag_offset(offset);
                    cx.new(|_| drag.clone())
                })
            })
            .when(group.is_droppable(), |tab| {
                tab.on_drop(move |drag: &DragPanel, window, cx| {
                    target.drop_panel(drag.clone(), Some(ix), true, window, cx);
                })
            })
            .test_support()
    }

    /// The close button of `agent`'s tab. Its hover text and its label are `Close` and the
    /// tab's title; a click closes the tab and selects nothing.
    fn close_button(&self, agent: AgentId, title: &SharedString, foreground: Hsla) -> Button {
        let label: SharedString = format!("Close {title}").into();
        let close = self.actions.close.clone();
        Button::new(close_button_id(agent))
            .icon(Icon::new(IconName::Close).text_color(foreground))
            .ghost()
            .xsmall()
            .tab_stop(false)
            .tooltip(label.clone())
            .accessibility_label(label)
            .on_click(move |_, window, cx| {
                // The tab under the button must not also be selected.
                cx.stop_propagation();
                close(agent, window, cx);
            })
    }

    /// The button that lists every tab of the group by title, for tabs scrolled out of view:
    /// picking one selects it.
    fn list_button(&self, node: NodeId, tabs: &[TabItem], foreground: Hsla) -> impl IntoElement {
        let listed: Rc<[(AgentId, SharedString)]> = tabs
            .iter()
            .map(|tab| (tab.agent, tab.title.clone()))
            .collect();
        let select = self.actions.select.clone();
        let button = Button::new(list_button_id(node))
            .icon(Icon::new(KitIcon::ChevronDown).text_color(foreground))
            .ghost()
            .xsmall()
            .tab_stop(false)
            .tooltip(ALL_TABS)
            .accessibility_label(ALL_TABS);
        div()
            .flex_none()
            .child(dropdown_menu(button, move |menu, _, _| {
                listed.iter().fold(menu, |menu, (agent, title)| {
                    let (select, agent) = (select.clone(), *agent);
                    menu.item(
                        PopupMenuItem::new(title.clone())
                            .on_click(move |_, window, cx| select(agent, window, cx)),
                    )
                })
            }))
    }

    /// The split button, pinned at the strip's right end: it splits the group's shown tab off
    /// to the right. A group of one tab has nothing to split, so there it is disabled and its
    /// hover text says why.
    fn split_button(
        &self,
        group: &TabGroupContext,
        shown: Option<AgentId>,
        foreground: Hsla,
    ) -> impl IntoElement {
        let node = group.node();
        let can_split = group.panels().len() >= 2;
        let split = self.actions.split.clone();
        div().flex_none().child(
            Button::new(split_button_id(node))
                .icon(Icon::new(KitIcon::Columns2).text_color(foreground))
                .ghost()
                .xsmall()
                .tab_stop(false)
                .disabled(!can_split)
                .tooltip(if can_split {
                    SPLIT_RIGHT
                } else {
                    SPLIT_DISABLED
                })
                .accessibility_label(SPLIT_RIGHT)
                .on_click(move |_, window, cx| {
                    if let Some(agent) = shown {
                        split(agent, node, window, cx);
                    }
                }),
        )
    }
}

/// The control that compacts or expands the agents pane, with the icon of the pane's mode in
/// `foreground`; a click calls `toggle`.
fn agents_toggle(
    services: &ShellServices,
    toggle: WindowAction,
    foreground: Hsla,
    cx: &App,
) -> impl IntoElement {
    let expanded = services.chrome.read(cx).left_pane_mode() == LeftPaneMode::Expanded;
    let icon = if expanded {
        IconName::PanelLeft
    } else {
        IconName::PanelLeftOpen
    };
    h_flex().flex_none().h_full().items_center().px_2().child(
        Button::new(TOGGLE_AGENTS_ID)
            .icon(Icon::new(icon).text_color(foreground))
            .ghost()
            .xsmall()
            .tab_stop(false)
            .tooltip(if expanded {
                "Compact the agents pane"
            } else {
                "Expand the agents pane"
            })
            .accessibility_label("Compact or expand the agents pane")
            .on_click(move |_, window, cx| toggle(window, cx)),
    )
}

/// The strip of a center with no tab open: the agents toggle alone, painted as a group's strip.
pub(crate) fn empty_strip(
    services: &ShellServices,
    toggle: WindowAction,
    cx: &App,
) -> impl IntoElement {
    let native = services.appearance.read(cx).native_theme();
    let (surface, foreground) = region_paint(native, Region::TabStrip, cx);
    h_flex()
        .flex_none()
        .w_full()
        .h(STRIP_HEIGHT)
        .bg(surface)
        .text_color(foreground)
        .child(agents_toggle(services, toggle, foreground, cx))
}

/// The agent's colour, `accent`, along the top of `agent`'s tab.
fn accent_border(agent: AgentId, accent: Hsla) -> impl IntoElement {
    div()
        .id(tab_accent_id(agent))
        .test_support()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(TAB_ACCENT_HEIGHT)
        .bg(accent)
}

/// Whether the tabs overflow the row `scroll` tracks, as the last layout measured them.
fn overflows(scroll: &ScrollHandle) -> bool {
    scroll.max_offset().x > px(0.)
}

/// Asks for one more frame when the row `scroll` tracks, as this frame laid it out, overflows
/// and the strip was `drawn` without (or the other way round): the next frame shows or hides
/// the list button and brings the shown tab into view in the row's new width.
fn redraw_on_overflow_change(
    scroll: ScrollHandle,
    drawn: bool,
) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) {
    move |_, window, cx| {
        if overflows(&scroll) != drawn {
            // A window asked to redraw while it draws ignores it, so ask once this frame ends.
            window.defer(cx, |window, _| window.refresh());
        }
    }
}

/// The empty end of `group`'s strip. A tab dropped there goes last in the group and shows.
fn strip_end(group: &TabGroupContext) -> impl IntoElement {
    let (node, count, target) = (group.node(), group.panels().len(), group.clone());
    div()
        .id(strip_end_id(node))
        .flex_grow(1.)
        .min_w(STRIP_END_MIN_WIDTH)
        .h(STRIP_HEIGHT)
        .when(group.is_droppable(), |end| {
            end.on_drop(move |drag: &DragPanel, window, cx| {
                // A tab of this group needs a place to move to; one from another is appended.
                let ix = (drag.source() == node).then(|| count.saturating_sub(1));
                target.drop_panel(drag.clone(), ix, true, window, cx);
            })
        })
        .test_support()
}

impl TabGroupRenderer for TabStrip {
    /// The group paints the center's surface under its chat, as the center does.
    fn frame(&self, _: &TabGroupContext, _: &mut Window, cx: &mut App) -> Stateful<Div> {
        let paint = self.paint(cx);
        div()
            .id("tab-group")
            .bg(paint.shown.0)
            .text_color(paint.shown.1)
    }

    fn render_tab_bar(&self, group: &TabGroupContext, _: &mut Window, cx: &mut App) -> AnyElement {
        let node = group.node();
        let live = self.groups(cx);
        let paint = self.paint(cx);
        let items = self.items(group, cx);
        // The tabs are the row's first children, in the order of `items`.
        let shown_at = items.iter().position(|item| item.ix == group.active_ix());
        let shown = shown_at.and_then(|at| items.get(at)).map(|item| item.agent);
        let (scroll, overflow) = self.scroll(node, shown_at, &live);
        let list = overflow.then(|| self.list_button(node, &items, paint.strip.1));
        let tabs: Vec<_> = items
            .into_iter()
            .map(|item| self.tab(group, item, paint, cx))
            .collect();
        h_flex()
            .id(group_strip_id(node))
            .test_support()
            .flex_none()
            .w_full()
            .h(STRIP_HEIGHT)
            .bg(paint.strip.0)
            .text_color(paint.strip.1)
            .when(live.first() == Some(&node), |strip| {
                strip.child(self.toggle(paint.strip.1, cx))
            })
            .child(
                // The tabs scroll sideways, clipped to the group, so a tab that does not fit
                // never lies over a neighbouring group's strip.
                h_flex()
                    .id(("tab-row", node.as_u64()))
                    .role(Role::TabList)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_x_scroll()
                    .track_scroll(&scroll)
                    .children(tabs)
                    .child(strip_end(group))
                    .test_support(),
            )
            .children(list)
            .child(self.split_button(group, shown, paint.strip.1))
            // Last, so the row has been laid out when it runs.
            .on_prepaint(redraw_on_overflow_change(scroll, overflow))
            .into_any_element()
    }

    /// Where a tab dropped on a group's content lands, filled with the toolkit's drop colour.
    fn render_drop_indicator(
        &self,
        indicator: DropIndicator,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let to = indicator.to();
        Some(
            div()
                .id(DROP_INDICATOR_ID)
                .absolute()
                .left(to.origin().x)
                .top(to.origin().y)
                .w(to.size().width)
                .h(to.size().height)
                .bg(cx.theme().tokens.drop_target)
                .test_support()
                .into_any_element(),
        )
    }
}

/// The tabs' area's skin: gpui-component's own for the area, its center and its splits, and
/// one [`TabStrip`] for every group.
pub struct TabsAreaSkin {
    skin: Rc<DockSkin>,
    strip: Rc<TabStrip>,
}

impl TabsAreaSkin {
    /// The skin of the area being built in `cx`, drawing its groups with `strip`.
    pub fn new(strip: TabStrip, cx: &mut Context<DockArea>) -> Self {
        Self {
            skin: DockSkin::new(cx),
            strip: Rc::new(strip),
        }
    }
}

impl DockAreaRenderer for TabsAreaSkin {
    fn frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.skin.frame(window, cx)
    }

    fn split_frame(
        &self,
        node: NodeId,
        axis: Axis,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.skin.split_frame(node, axis, window, cx)
    }

    fn center_frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.skin.center_frame(window, cx)
    }

    fn render_split_handle(
        &self,
        handle: &ResizeHandleContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.skin.render_split_handle(handle, window, cx)
    }

    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        self.strip.clone()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use helmsmith_theme::color::Srgb;
    use helmsmith_theme::regions::Part;
    use helmsmith_theme::tokens::ThemeSet;

    use super::Paint;
    use crate::theme_adapter::srgb_to_hsla;

    #[gpui_kit::test]
    fn a_tab_its_group_does_not_show_is_titled_in_the_strips_muted_text(cx: &mut TestAppContext) {
        let Ok(Some(mut native)) = ThemeSet::embedded().native("smith-dark") else {
            panic!("the dark theme is built in");
        };
        // The strip's text, its muted text and the center's text, each a colour of its own.
        let text = Srgb { r: 1, g: 2, b: 3 };
        let muted = Srgb { r: 4, g: 5, b: 6 };
        let chat = Srgb { r: 7, g: 8, b: 9 };
        native.regions.set(Part::FrameText, text);
        native.regions.set(Part::FrameMutedText, muted);
        native.regions.set(Part::ChatText, chat);
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let paint = Paint::new(Some(&native), cx);
            assert_eq!(
                paint.tab_text(false),
                srgb_to_hsla(muted),
                "a tab its group does not show: the Frame muted text"
            );
            assert_eq!(
                paint.tab_text(true),
                srgb_to_hsla(chat),
                "the shown tab: the Chat text, as the center under it"
            );
        });
    }
}
