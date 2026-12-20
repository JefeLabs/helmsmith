//! The bottom pane: a bottom-placed tool's view, below the dock area and
//! between the left pane and the rail, so it runs under the center and the
//! right pane. It is the shell's own flex child, not a dock: gpui-base draws
//! a dock area's bottom dock inside the center's column, between the side
//! docks. Its top edge resizes it; the shell follows the drag
//! ([`BottomPaneResize`]) and draws it at its height fitted to the window
//! ([`bottom_pane_extent`](crate::layout_store::bottom_pane_extent)).
//!
//! [`BottomPane`] keeps one tool's view ([`ToolPane`], made by the plugins'
//! registered factory) per tool id the pane has shown while the daemon
//! lists that tool in the bottom pane, as its view was built, and passes on
//! their Close ([`BottomPaneEvent::Close`]).

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::HandleEdge;
use gpui_kit::component::resize_handle;
use gpui_kit::{
    div, AnyView, App, AppContext as _, Axis, Context, Empty, EventEmitter, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Styled as _,
    Subscription, TestSupportExt as _, Window,
};

use crate::registry::{CloseBottom, ToolPane, ToolPaneFactory};
use crate::shell_state::ShellServices;
use crate::views::dock_skin::unpainted_handle;

/// What the bottom pane tells the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BottomPaneEvent {
    /// A tool's view asked to be closed.
    Close,
}

/// Element id of the bottom pane's frame.
pub const BOTTOM_PANE_ID: &str = "bottom-pane";
/// Element id of the bottom pane's resize handle, along its top edge.
pub const BOTTOM_PANE_RESIZE_ID: &str = "bottom-pane-resize";

/// The drag payload of the bottom pane's resize handle; draws nothing.
#[derive(Clone)]
pub(crate) struct BottomPaneResize;

impl Render for BottomPaneResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The bottom pane's tool views, by tool id. A view's asking to be closed
/// is emitted as the pane's own [`BottomPaneEvent::Close`].
pub(crate) struct BottomPane {
    /// Makes a tool's view; `None` when no feature registered one.
    make: Option<ToolPaneFactory>,
    views: HashMap<String, (ToolPane, Subscription)>,
    /// Drops the views of the tools no longer listed here.
    _prune: Subscription,
}

impl BottomPane {
    pub(crate) fn new(
        services: ShellServices,
        make: Option<ToolPaneFactory>,
        cx: &mut Context<Self>,
    ) -> Self {
        let prune = cx.observe(&services.plugins_state, |pane, _, cx| {
            let before = pane.views.len();
            pane.views.retain(|_, (view, _)| (view.shows_its_tool)(cx));
            if pane.views.len() < before {
                tracing::debug!(
                    at = %"Bottom",
                    dropped = before - pane.views.len(),
                    "tool views the daemon no longer lists as they were"
                );
            }
        });
        Self {
            make,
            views: HashMap::new(),
            _prune: prune,
        }
    }

    /// The view of the tool `id`, made the first time it is shown (and
    /// again after it was dropped): what it draws and the focus it takes.
    pub(crate) fn view(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyView, FocusHandle)> {
        if let Some((view, _)) = self.views.get(id) {
            return Some((view.view.clone(), view.focus.clone()));
        }
        let make = self.make.clone()?;
        let view = make(id, window, cx);
        let pane = cx.weak_entity();
        let close: CloseBottom = Rc::new(move |_, cx| {
            let _ = pane.update(cx, |_, cx| cx.emit(BottomPaneEvent::Close));
        });
        let closed = (view.on_close)(close, window, cx);
        let shown = (view.view.clone(), view.focus.clone());
        self.views.insert(id.to_owned(), (view, closed));
        Some(shown)
    }

    /// The view of the tool `id`, if the pane keeps one.
    pub(crate) fn existing(&self, id: &str) -> Option<AnyView> {
        self.views.get(id).map(|(view, _)| view.view.clone())
    }

    /// Whether the focus is inside one of its views.
    pub(crate) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.views
            .values()
            .any(|(view, _)| view.focus.contains_focused(window, cx))
    }
}

impl EventEmitter<BottomPaneEvent> for BottomPane {}

/// The pane as the shell draws it: `view`, `height` high across the width
/// it is given, with the resize handle along its top edge. No line divides it
/// from the center: the handle keeps its hit area and cursor and paints nothing.
pub(crate) fn bottom_pane(view: AnyView, height: Pixels) -> impl IntoElement {
    div()
        .id(BOTTOM_PANE_ID)
        .test_support()
        .relative()
        .flex_none()
        .w_full()
        .h(height)
        .overflow_hidden()
        .child(view)
        .child(
            resize_handle(BOTTOM_PANE_RESIZE_ID, Axis::Vertical)
                .inside(HandleEdge::Leading)
                .with_appearance(unpainted_handle())
                .on_drag(BottomPaneResize, |drag, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| drag.clone())
                }),
        )
}
