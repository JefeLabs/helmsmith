//! The center dock panel: the connection banner over the tabs' area, whose groups hold the
//! open chats (`TabsArea`). With no tab open the center draws the agents toggle and a hint
//! in the tabs' area's place, and that place is the web engine's rectangle.

use gpui_kit::component::dock::{BasePanel, DockArea, Panel, PanelControl, PanelEvent};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{v_flex, ActiveTheme as _, ElementExt as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyView, App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};

use helmsmith_center_host::PixelRect;

use crate::model::CenterTab;
use crate::registry::{CenterTabsFactory, DocumentTabs, Registry, TabKindInfo, TerminalTabs};
use crate::shell_state::{report_center_bounds, ConnectionEvent, ShellServices};
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::view_models::{center_rect, OPEN_CHAT_FAILED};
use crate::views::banner::banner;
use crate::views::tab_strip::empty_strip;
use crate::views::tabs_area::{toggle_agents, TabsArea};

/// The connection banner of `vm`, its buttons answered by the connection
/// domain: what the center draws over its tabs, and the shell over a full
/// view.
pub fn connection_banner(
    services: &ShellServices,
    vm: &crate::view_models::BannerVm,
    cx: &App,
) -> impl IntoElement {
    let connection = services.connection.clone();
    let pressed: crate::views::banner::BannerPressed =
        std::rc::Rc::new(move |action, _window, cx| {
            connection.update(cx, |state, cx| match action {
                crate::desktop_model::banners::BannerAction::NotNow => {
                    state.not_now(cx);
                }
                crate::desktop_model::banners::BannerAction::RestartDaemon
                | crate::desktop_model::banners::BannerAction::RetryRestart => {
                    state.restart_daemon(cx);
                }
            });
        });
    banner(vm, &pressed, cx)
}

/// Element id of the center panel's root.
pub const CENTER_PANEL_ID: &str = "center-panel";
/// Element id of the tabs' area's place under the banner. With no tab open it holds the
/// agents toggle and the hint, and its bounds go to the web engine.
pub const TABS_AREA_ID: &str = "tabs-area";
/// Element id of the hint shown when no tab is open.
pub const EMPTY_HINT_ID: &str = "no-chat-hint";
/// What the center says when no tab is open.
pub const EMPTY_HINT: &str = "No chat open";
/// Element id of the text of the notification for a chat that did not open.
pub const CHAT_NOTICE_ID: &str = "chat-notice";

/// The chat notifications replace each other rather than stack.
struct ChatNotice;

/// Shows that a chat tab did not open: an Error notification titled
/// [`OPEN_CHAT_FAILED`] whose text is a [`Label`] with id [`CHAT_NOTICE_ID`]
/// (readable by assistive technology and tests). A newer one replaces it.
pub(crate) fn notify_tab_failure(text: String, window: &mut Window, cx: &mut App) {
    let text = SharedString::from(text);
    tracing::debug!(%text, "chat notice");
    window.push_notification(
        Notification::new()
            .id::<ChatNotice>()
            .with_type(NotificationType::Error)
            .title(OPEN_CHAT_FAILED)
            .content(move |_, _, cx| {
                Label::new(text.clone())
                    .id(CHAT_NOTICE_ID)
                    .text_sm()
                    .text_color(cx.theme().popover_foreground)
                    .into_any_element()
            }),
        cx,
    );
}

/// The center's rectangle for the web engine: `bounds`, laid out in `window`.
pub fn center_bounds_rect(bounds: Bounds<Pixels>, window: &Window) -> PixelRect {
    center_rect(
        bounds.origin.x.into(),
        bounds.origin.y.into(),
        bounds.size.width.into(),
        bounds.size.height.into(),
        window.scale_factor(),
    )
}

pub struct CenterPanel {
    services: ShellServices,
    focus: FocusHandle,
    tabs: TabsArea,
    _subscriptions: Vec<Subscription>,
}

impl CenterPanel {
    /// The persisted panel name. Never change it once shipped.
    pub const NAME: &'static str = "Center";

    /// The center of the shell built on `services`; its tabs are the kind
    /// `tabs` names and makes, as a feature registered them, and the
    /// features' watches of their own states for it are `registry`'s.
    pub fn new(
        services: ShellServices,
        tabs: Option<(TabKindInfo, &CenterTabsFactory)>,
        registry: &Registry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The features' watches first: the agents' changes and their first
        // snapshot (`follow_tabs`, `snapshot_applied`).
        let mut subscriptions = registry.view_watch::<Self>(&services, window, cx);
        subscriptions.extend([
            // The tabs' area follows every change of the open tabs and the active agent.
            cx.observe_in(&services.tabs, window, |this, _, window, cx| {
                this.follow_tabs(window, cx);
            }),
            cx.subscribe_in(
                &services.connection,
                window,
                |this, _, event, window, cx| {
                    if *event == ConnectionEvent::Connected {
                        this.tabs.try_restore(window, cx);
                    }
                },
            ),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe(&services.chrome, |_, _, cx| cx.notify()),
        ]);
        let focus = cx.focus_handle();
        let documents = registry.document_tabs_of();
        let terminals = registry.terminal_tabs_of();
        let tabs = TabsArea::new(
            &services,
            focus.clone(),
            tabs,
            documents,
            terminals,
            window,
            cx,
        );
        let mut this = Self {
            services,
            focus,
            tabs,
            _subscriptions: subscriptions,
        };
        this.tabs.follow(window, cx);
        this
    }

    /// The tabs' area follows a change of the open tabs, the active agent
    /// or the agents, and the center is drawn anew.
    pub fn follow_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.follow(window, cx);
        cx.notify();
    }

    /// The first snapshot came, once connected: the saved arrangement of
    /// the tabs comes back.
    pub fn snapshot_applied(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.snapshot_applied(window, cx);
    }

    /// The dock area whose groups hold the open tabs.
    pub fn tabs_area(&self) -> &Entity<DockArea> {
        self.tabs.area()
    }

    /// Writes at once the tabs' arrangement when a save of it is waiting out its delay.
    pub(crate) fn save_pending_layout(&mut self, cx: &mut Context<Self>) {
        self.tabs.save_pending(cx);
    }

    /// The open tabs in the order they are drawn, the order Ctrl-Tab steps through: each
    /// group's strip, left to right, the groups depth first (left before right, top before
    /// bottom).
    pub(crate) fn tab_order(&self, cx: &App) -> Vec<CenterTab> {
        self.tabs.tab_order(cx)
    }

    /// The tabs' area and its edits, for its strip's buttons and its own events.
    pub(crate) fn tabs_mut(&mut self) -> &mut TabsArea {
        &mut self.tabs
    }

    /// Where the maker of document tabs is kept, as the registry gave it.
    pub fn document_tabs(&self) -> DocumentTabs {
        self.tabs.documents()
    }

    /// Where the terminal tabs are kept, as the registry gave it.
    pub fn terminal_tabs(&self) -> TerminalTabs {
        self.tabs.terminals()
    }

    /// The view of open tab `tab`.
    pub fn tab_view(&self, tab: impl Into<CenterTab>) -> Option<AnyView> {
        self.tabs.panel(tab.into()).map(|pane| pane.panel.view())
    }

    /// The tabs' area's place with no tab open: the agents toggle where a strip would be and
    /// the hint under it. Its bounds are reported on every prepaint that lays it out.
    fn empty_center(&self, cx: &App) -> impl IntoElement {
        let tabs = self.services.tabs.downgrade();
        let native = self.services.appearance.read(cx).native_theme();
        let muted = region_token_paint(native, Region::Center, "muted-foreground", cx);
        v_flex()
            .id(TABS_AREA_ID)
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .on_prepaint(move |bounds, window, cx| {
                report_center_bounds(&tabs, center_bounds_rect(bounds, window), cx);
            })
            .child(empty_strip(
                &self.services,
                toggle_agents(&self.services),
                cx,
            ))
            .child(
                v_flex()
                    .id(EMPTY_HINT_ID)
                    .test_support()
                    .aria_label(EMPTY_HINT)
                    .flex_1()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(muted)
                    .child(EMPTY_HINT),
            )
    }
}

impl BasePanel for CenterPanel {
    fn panel_name(&self) -> &'static str {
        Self::NAME
    }

    fn closable(&self, _: &App) -> bool {
        false
    }

    /// The shell zooms the center's group while a tab is zoomed, which leaves the right dock
    /// out.
    fn zoomable(&self, _: &App) -> bool {
        true
    }
}

impl Panel for CenterPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        SharedString::from("Chats")
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }

    /// The panel draws its own chrome (each group's strip).
    fn title_bar(&self, _: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for CenterPanel {}

impl Focusable for CenterPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CenterPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let banner_vm = self.services.connection.read(cx).banner(cx);
        let native = self.services.appearance.read(cx).native_theme();
        let (surface, foreground) = region_paint(native, Region::Center, cx);
        let area = (!self.tabs.is_empty()).then(|| self.tabs.area().clone());
        let room = self.tabs.room();

        v_flex()
            .id(CENTER_PANEL_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(surface)
            .text_color(foreground)
            // The banner is the center's only other child: once connected, the tabs' area has
            // all of the center.
            .on_prepaint(move |bounds, _, _| room.set(Some(bounds.size)))
            .children(banner_vm.map(|vm| connection_banner(&self.services, &vm, cx)))
            .map(|this| match area {
                Some(area) => this.child(
                    div()
                        .id(TABS_AREA_ID)
                        .test_support()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(area),
                ),
                None => this.child(self.empty_center(cx)),
            })
    }
}
