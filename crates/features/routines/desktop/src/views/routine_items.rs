//! The Routines view's items, as the shell's frame asks for them ([`RoutineItems`]): a card
//! per routine of the shown runtime, the routine the page shows, and what a card, the add card
//! and Try again do. The heading names the runtime.
//!
//! No log line here holds a routine's label or prompt.

use std::rc::Rc;

use gpui_kit::{App, Entity, Subscription, Window};
use helmsmith_protocol::ids::RoutineId;
use helmsmith_routines_model::card_vm::routines_listing;
use helmsmith_routines_model::list_vm::header_text;

use crate::model::Connection;
use crate::registry::{FullViewItems, Listing, OpenAnswer};
use crate::shell_state::routines::RoutinesOf as _;
use crate::views::routines_view::RoutinesView;

/// The Routines view's items: what its view shows and does.
pub struct RoutineItems {
    view: Entity<RoutinesView>,
}

impl RoutineItems {
    pub fn new(view: Entity<RoutinesView>) -> Self {
        Self { view }
    }
}

impl FullViewItems for RoutineItems {
    fn listing(&self, cx: &App) -> Listing {
        let view = self.view.read(cx);
        let rows = view.listed_rows(cx);
        let services = view.services();
        let connected = services.connection.read(cx).connection() == Connection::Connected;
        routines_listing(services.routines().read(cx).model(), &rows, connected)
    }

    fn shown(&self, cx: &App) -> Option<String> {
        self.view.read(cx).selected().map(|id| id.to_string())
    }

    fn page_title(&self, cx: &App) -> Option<String> {
        self.view.read(cx).page_title(cx)
    }

    fn heading(&self, cx: &App) -> Option<String> {
        Some(header_text(&self.view.read(cx).runtime_name(cx)))
    }

    fn open(&self, id: &str, _window: &mut Window, cx: &mut App) -> OpenAnswer {
        let Some(id) = self.id_of(id, cx) else {
            return OpenAnswer::NoPage;
        };
        self.view.update(cx, |view, cx| view.open_routine(id, cx));
        OpenAnswer::Page
    }

    fn add(&self, window: &mut Window, cx: &mut App) -> OpenAnswer {
        self.view
            .update(cx, |view, cx| view.add_routine(window, cx));
        OpenAnswer::PageFocused
    }

    fn can_add(&self, cx: &App) -> bool {
        self.view
            .read(cx)
            .services()
            .connection
            .read(cx)
            .connection()
            == Connection::Connected
    }

    fn try_again(&self, cx: &mut App) {
        self.view.update(cx, |view, cx| view.try_again(cx));
    }

    fn watch(&self, changed: Rc<dyn Fn(&mut App)>, cx: &mut App) -> Vec<Subscription> {
        let view = self.view.read(cx);
        let services = view.services().clone();
        let work = view.work_watch().clone();
        let (routines, connection, meta, work_changed) = (
            changed.clone(),
            changed.clone(),
            changed.clone(),
            changed.clone(),
        );
        vec![
            cx.observe(&services.routines(), move |_, cx| routines(cx)),
            cx.observe(&services.connection, move |_, cx| connection(cx)),
            cx.observe(&services.meta, move |_, cx| meta(cx)),
            cx.observe(&work, move |_, cx| work_changed(cx)),
            cx.observe(&self.view, move |_, cx| changed(cx)),
        ]
    }

    fn steps(&self, cx: &App) -> bool {
        self.view.read(cx).form().is_none()
    }
}

impl RoutineItems {
    /// The listed routine whose id reads `id`.
    fn id_of(&self, id: &str, cx: &App) -> Option<RoutineId> {
        self.view
            .read(cx)
            .listed_rows(cx)
            .into_iter()
            .map(|row| row.id)
            .find(|routine| routine.to_string() == id)
    }
}
