//! What the sections' own tests make them with: a shell's services with no
//! shell around them, offline, and a count of a view's notifications.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{AppContext as _, Entity, Subscription, TestAppContext};
use helmsmith_theme::tokens::{Appearance, ThemeSet};

use crate::appearance::AppearanceRuntime;
use crate::layout_store::LeftPaneLayout;
use crate::model::ShellModel;
use crate::shell_state::{Given, ShellServices, ShellState};

/// The services of an offline shell's state, with nothing loaded.
pub(super) fn services(cx: &mut TestAppContext) -> (Entity<ShellState>, ShellServices) {
    let state = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::shell::init(cx);
        cx.new(|cx| {
            ShellState::new(
                ShellModel::new(),
                AppearanceRuntime::new(ThemeSet::embedded(), None, Appearance::Dark),
                None,
                LeftPaneLayout::default(),
                Given::default(),
                None,
                cx,
            )
        })
    });
    let services = state.read_with(cx, |state, _| state.services().clone());
    (state, services)
}

/// Counts the notifications of `view` for as long as the subscription is
/// kept.
pub(super) fn notifications<V: 'static>(
    cx: &mut TestAppContext,
    view: &Entity<V>,
) -> (Rc<Cell<u32>>, Subscription) {
    let told = Rc::new(Cell::new(0));
    let counted = told.clone();
    let subscription = cx.update(|cx| cx.observe(view, move |_, _| counted.set(counted.get() + 1)));
    (told, subscription)
}
