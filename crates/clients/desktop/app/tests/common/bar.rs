//! The steps the tests of the bar above an agent's chat share: opening an agent's tab, the
//! daemon's word about an agent, and reading the text drawn inside an element.

use gpui_kit::base::{test_support, Root};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, ElementId, Entity, Pixels, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::Action;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_protocol::event::{Event, EventKind};
use helmsmith_protocol::ids::AgentId;

/// Opens `id`'s tab, which makes it the active one, and lets what it started run.
pub fn open_tab(cx: &mut TestAppContext, state: &Entity<ShellState>, id: AgentId) {
    state.update(cx, |state, cx| state.dispatch(Action::OpenTab(id), cx));
    cx.run_until_parked();
}

/// Sends the daemon's event `kind` as number `seq`.
pub fn agent_event(cx: &mut TestAppContext, state: &Entity<ShellState>, kind: EventKind, seq: u64) {
    let at = "2026-11-24T10:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("a time: {e}"));
    state.update(cx, |state, cx| {
        state.dispatch(Action::Event(Event { seq, at, kind }), cx)
    });
    cx.run_until_parked();
}

/// The text painted in the last frame inside the element `id`.
pub fn texts_within(window: &gpui_kit::Window, id: &ElementId) -> Vec<(String, Bounds<Pixels>)> {
    test_support::texts(window)
        .into_iter()
        .filter(|text| text.path().contains(id))
        .map(|text| (text.text().to_owned(), text.bounds()))
        .collect()
}

/// The first text drawn inside `id` in a fresh frame, else (a button's text is not drawn
/// under its id) the element's accessible name; `None` when `id` is not drawn. Unlike
/// [`super::steps::label_of`], the text painted comes first.
pub fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    let mut text = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        text = texts_within(window, &id)
            .into_iter()
            .next()
            .map(|(text, _)| text)
            .or_else(|| {
                window
                    .try_find(id.clone())
                    .and_then(|element| element.label().map(str::to_owned))
            });
    })
    .unwrap_or_else(|e| panic!("the window: {e}"));
    text
}
