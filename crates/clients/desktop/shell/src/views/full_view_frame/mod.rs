//! The frame the shell draws a full view in when its feature gives it cards
//! ([`crate::registry::FullViewCards`]): the header, the cards it opens on,
//! and the page an item's card opens. It names no feature: it knows a view
//! by its registered id, name and items alone.
//!
//! The keyboard follows the frame's rules. A card's press gives the page
//! the keyboard; going back to the cards gives it to the grid. When the
//! feature itself shows its page, or its page comes to show nothing, the
//! keyboard moves the same way if it was in what goes (or nowhere).

mod cards;
mod header;
pub mod ids;
mod slim_list;
mod switcher;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::component::ElementExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, AnyElement, AnyView, App, Bounds, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Pixels, Render, Styled as _, Subscription,
    TestSupportExt as _, Window,
};
use helmsmith_theme::native::NativeTheme;

use crate::desktop_model::full_view_vm::{
    breadth, columns, grid_move, ordered, step_from, Breadth, GridKey, Listing, Step,
};
use crate::registry::{CardsCopy, FullViewCards, FullViewItems, OpenAnswer};
use crate::shell_state::{FullViewAt, ShellServices};
use crate::theme_adapter::{region_paint, Region};

gpui_kit::actions!(
    helmsmith_shell,
    [
        /// Show the next item's page in the open full view (the first after
        /// the last), skipping items with no page.
        NextItem,
        /// Show the previous item's page in the open full view (the last
        /// before the first), skipping items with no page.
        PreviousItem,
    ]
);

gpui_kit::actions!(
    full_view_frame,
    [
        /// Move the grid's cursor one card left.
        CardLeft,
        /// Move the grid's cursor one card right.
        CardRight,
        /// Move the grid's cursor one row up.
        CardUp,
        /// Move the grid's cursor one row down.
        CardDown,
        /// Move the grid's cursor to the add card.
        CardFirst,
        /// Move the grid's cursor to the last card.
        CardLast,
        /// Press the card under the grid's cursor.
        OpenCard,
        /// Move the slim list's selection up.
        ListUp,
        /// Move the slim list's selection down.
        ListDown,
        /// Open the item selected in the slim list.
        ListOpen,
    ]
);

/// Key context of a full view's frame, for next and previous.
pub const FULL_VIEW_KEY_CONTEXT: &str = "FullViewFrame";
/// Key context of the grid of cards.
pub const CARDS_KEY_CONTEXT: &str = "FullViewCards";
/// Key context of the slim list beside a wide page.
pub const LIST_KEY_CONTEXT: &str = "FullViewList";

/// The frame's key bindings, which the shell binds with its own.
pub fn key_bindings() -> Vec<KeyBinding> {
    let [next, previous] = if cfg!(target_os = "macos") {
        ["cmd-]", "cmd-["]
    } else {
        ["ctrl-]", "ctrl-["]
    };
    let cards = Some(CARDS_KEY_CONTEXT);
    let list = Some(LIST_KEY_CONTEXT);
    vec![
        KeyBinding::new(next, NextItem, Some(FULL_VIEW_KEY_CONTEXT)),
        KeyBinding::new(previous, PreviousItem, Some(FULL_VIEW_KEY_CONTEXT)),
        KeyBinding::new("left", CardLeft, cards),
        KeyBinding::new("right", CardRight, cards),
        KeyBinding::new("up", CardUp, cards),
        KeyBinding::new("down", CardDown, cards),
        KeyBinding::new("home", CardFirst, cards),
        KeyBinding::new("end", CardLast, cards),
        KeyBinding::new("enter", OpenCard, cards),
        KeyBinding::new("space", OpenCard, cards),
        KeyBinding::new("up", ListUp, list),
        KeyBinding::new("down", ListDown, list),
        KeyBinding::new("enter", ListOpen, list),
    ]
}

/// What the shell makes a frame from: the view's id and name, the page (the
/// feature's own view) and its focus, and the view's cards.
pub struct FrameParts {
    pub view: &'static str,
    pub name: &'static str,
    pub page: AnyView,
    pub page_focus: FocusHandle,
    pub cards: FullViewCards,
}

/// A full view's frame.
pub struct FullViewFrame {
    view: &'static str,
    name: &'static str,
    page: AnyView,
    page_focus: FocusHandle,
    copy: CardsCopy,
    items: Rc<dyn FullViewItems>,
    services: ShellServices,
    grid_focus: FocusHandle,
    list_focus: FocusHandle,
    switcher_focus: FocusHandle,
    /// The switcher's search, and whether its list is open over the page,
    /// with its selection among the matching items.
    search: Entity<InputState>,
    switcher_open: bool,
    switcher_at: usize,
    /// The grid's cursor: 0 is the add card, then the items in order.
    cursor: usize,
    /// Whether the cursor stays where the view's opening put it: no key or
    /// press has moved it since.
    cursor_at_opening: bool,
    /// How many items the listing had when the frame last looked.
    listed: usize,
    /// The slim list's selection, by its place in the order; none follows
    /// the item shown.
    list_cursor: Option<usize>,
    /// The frame's width as last painted, in pixels.
    width: Rc<Cell<Option<f32>>>,
    breadth: Breadth,
    /// Where the view was when the frame last looked: none while another
    /// view or none is open.
    seen: Option<FullViewAt>,
    _watching: Vec<Subscription>,
}

impl FullViewFrame {
    /// The frame of `parts`, following the items and the chrome.
    pub fn new(
        parts: FrameParts,
        services: ShellServices,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let FrameParts {
            view,
            name,
            page,
            page_focus,
            cards,
        } = parts;
        let frame = cx.weak_entity();
        let handle = window.window_handle();
        // Told outside any update, so the window is free to look at.
        let changed: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
            let frame = frame.clone();
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = frame.update(cx, |frame, cx| frame.follow(window, cx));
                });
            });
        });
        let mut watching = cards.items.watch(changed, cx);
        let (search, switcher_watch) = switcher::search(cards.copy.noun, window, cx);
        watching.extend(switcher_watch);
        watching.push(
            cx.observe_in(&services.chrome, window, |frame, _, window, cx| {
                frame.follow(window, cx);
            }),
        );
        let mut frame = Self {
            view,
            name,
            page,
            page_focus,
            copy: cards.copy,
            items: cards.items,
            services,
            grid_focus: cx.focus_handle().tab_stop(true),
            list_focus: cx.focus_handle().tab_stop(true),
            switcher_focus: cx.focus_handle().tab_stop(true),
            search,
            switcher_open: false,
            switcher_at: 0,
            cursor: 0,
            cursor_at_opening: true,
            listed: 0,
            list_cursor: None,
            width: Rc::new(Cell::new(None)),
            breadth: Breadth::Wide,
            seen: None,
            _watching: watching,
        };
        frame.seen = frame.now(cx);
        if frame.seen.is_some() {
            frame.cursor = frame.opening_cursor(cx);
        }
        frame.listed = frame.items.listing(cx).items.len();
        frame
    }

    /// Where the keyboard goes when the view opens or is shown: the
    /// landing's or the grid's focus on the cards, the page's on the page.
    pub fn entry_focus(&self, cx: &App) -> FocusHandle {
        if self.now(cx) == Some(FullViewAt::Page) {
            return self.page_focus.clone();
        }
        self.cards_focus(cx)
    }

    /// The grid's cursor: 0 is the add card.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The focus of the header's switcher button, on a page.
    pub fn switcher_focus(&self) -> FocusHandle {
        self.switcher_focus.clone()
    }

    /// The focus of the switcher's search, while its list is open.
    pub fn search_focus(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }

    /// Wide or narrow, as last measured.
    pub fn breadth(&self) -> Breadth {
        self.breadth
    }

    /// The landing's focus when the view gives one, else the grid's.
    fn cards_focus(&self, cx: &App) -> FocusHandle {
        self.items
            .landing(cx)
            .map_or_else(|| self.grid_focus.clone(), |landing| landing.focus)
    }

    /// Where this view is now: none while it is not the open view.
    fn now(&self, cx: &App) -> Option<FullViewAt> {
        let chrome = self.services.chrome.read(cx);
        (chrome.full_view() == Some(self.view)).then(|| chrome.full_view_at())
    }

    /// The card of the item shown, or the add card with none.
    fn shown_cursor(&self, listing: &Listing, cx: &App) -> usize {
        let shown = self.items.shown(cx);
        shown
            .and_then(|shown| {
                ordered(&listing.items)
                    .iter()
                    .position(|item| item.id == shown)
            })
            .map_or(0, |at| at + 1)
    }

    /// The cursor as the view opens: the card of the item last shown; else
    /// the first item's; with none, the add card.
    fn opening_cursor(&self, cx: &App) -> usize {
        let listing = self.items.listing(cx);
        match self.shown_cursor(&listing, cx) {
            0 if !listing.items.is_empty() => 1,
            at => at,
        }
    }

    /// Follows a change of the chrome or of the items: moves the cursor and
    /// the keyboard as the view opens or goes between its cards and its
    /// page, and goes back to the cards when the page shows nothing.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now(cx);
        let before = std::mem::replace(&mut self.seen, now);
        if now != Some(FullViewAt::Page) {
            self.switcher_open = false;
        }
        let listed = self.items.listing(cx).items.len();
        let first_listed = std::mem::replace(&mut self.listed, listed) == 0 && listed > 0;
        match (before, now) {
            (None, Some(_)) => {
                self.cursor = self.opening_cursor(cx);
                self.cursor_at_opening = true;
            }
            // The items arrived after the view opened (read once it opens):
            // the opening's place is taken again, unless the person moved.
            (Some(FullViewAt::Cards), Some(FullViewAt::Cards))
                if first_listed && self.cursor_at_opening =>
            {
                self.cursor = self.opening_cursor(cx);
            }
            (Some(FullViewAt::Cards), Some(FullViewAt::Page)) => {
                // The feature showed its page by itself.
                let in_cards = self.cards_focus(cx).contains_focused(window, cx);
                if in_cards || window.focused(cx).is_none() {
                    self.page_focus.focus(window, cx);
                }
            }
            (Some(FullViewAt::Page), Some(FullViewAt::Cards)) => {
                let listing = self.items.listing(cx);
                self.cursor = self.shown_cursor(&listing, cx);
                if self.holds_focus(window, cx) || window.focused(cx).is_none() {
                    self.cards_focus(cx).focus(window, cx);
                }
            }
            _ => {}
        }
        if now == Some(FullViewAt::Page) && self.items.page_title(cx).is_none() {
            tracing::debug!(view = self.view, "full view page shows nothing");
            self.services
                .chrome
                .update(cx, |chrome, cx| chrome.show_full_view_cards(cx));
        }
        cx.notify();
    }

    /// Whether the keyboard is somewhere in the frame.
    fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        [&self.page_focus, &self.list_focus, &self.grid_focus]
            .into_iter()
            .any(|focus| focus.contains_focused(window, cx))
            || self.cards_focus(cx).contains_focused(window, cx)
    }

    /// Opens the item `id`, as its card's press does, and says what the
    /// feature answered.
    fn open_item(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> OpenAnswer {
        let items = self.items.clone();
        let answer = items.open(id, window, cx);
        self.answered(answer, window, cx);
        answer
    }

    /// The add card's press.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.items.clone();
        if !items.can_add(cx) {
            return;
        }
        let answer = items.add(window, cx);
        self.answered(answer, window, cx);
    }

    /// Shows the page when the feature has one, and gives it the keyboard
    /// unless the feature already did.
    fn answered(&mut self, answer: OpenAnswer, window: &mut Window, cx: &mut Context<Self>) {
        if answer == OpenAnswer::NoPage {
            return;
        }
        let view = self.view;
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.show_full_view_page(view, cx));
        self.seen = self.now(cx);
        self.list_cursor = None;
        if answer == OpenAnswer::Page {
            self.page_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Back to the cards, the shown item's card under the cursor and the
    /// keyboard on the grid.
    fn back_to_cards(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor_at_opening = false;
        self.switcher_open = false;
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.show_full_view_cards(cx));
        self.seen = self.now(cx);
        let listing = self.items.listing(cx);
        self.cursor = self.shown_cursor(&listing, cx);
        self.cards_focus(cx).focus(window, cx);
        cx.notify();
    }

    /// A step to the next or the previous item, on the page.
    fn step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.now(cx) != Some(FullViewAt::Page) || !self.items.steps(cx) {
            return;
        }
        let listing = self.items.listing(cx);
        let shown = self.items.shown(cx);
        let to = step_from(&listing.items, shown.as_deref(), step).map(str::to_owned);
        if let Some(id) = to {
            tracing::debug!(view = self.view, ?step, "full view step");
            self.open_item(&id, window, cx);
        }
    }

    fn on_next(&mut self, _: &NextItem, window: &mut Window, cx: &mut Context<Self>) {
        self.step(Step::Next, window, cx);
    }

    fn on_previous(&mut self, _: &PreviousItem, window: &mut Window, cx: &mut Context<Self>) {
        self.step(Step::Previous, window, cx);
    }

    /// Moves the grid's cursor on `key`.
    fn move_cursor(&mut self, key: GridKey, cx: &mut Context<Self>) {
        self.cursor_at_opening = false;
        let cards = self.items.listing(cx).items.len() + 1;
        let width = self.width.get().unwrap_or(f32::NAN);
        self.cursor = grid_move(self.cursor, cards, columns(width), key);
        cx.notify();
    }

    /// Presses the card under the cursor.
    fn press_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor_at_opening = false;
        let Some(at) = self.cursor.checked_sub(1) else {
            self.add(window, cx);
            return;
        };
        let listing = self.items.listing(cx);
        let id = ordered(&listing.items).get(at).map(|item| item.id.clone());
        if let Some(id) = id {
            self.open_item(&id, window, cx);
        }
    }

    /// The slim list's selection: its own, else the item shown.
    fn list_at(&self, listing: &Listing, cx: &App) -> Option<usize> {
        let count = listing.items.len();
        self.list_cursor
            .filter(|at| *at < count)
            .or_else(|| self.shown_cursor(listing, cx).checked_sub(1))
    }

    /// Moves the slim list's selection down or up, stopping at the ends.
    fn list_move(&mut self, down: bool, cx: &mut Context<Self>) {
        let listing = self.items.listing(cx);
        let Some(last) = listing.items.len().checked_sub(1) else {
            return;
        };
        self.list_cursor = Some(match self.list_at(&listing, cx) {
            None => 0,
            Some(at) if down => (at + 1).min(last),
            Some(at) => at.saturating_sub(1),
        });
        cx.notify();
    }

    /// Opens the item selected in the slim list.
    fn list_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listing = self.items.listing(cx);
        let id = self
            .list_at(&listing, cx)
            .and_then(|at| ordered(&listing.items).get(at).map(|item| item.id.clone()));
        if let Some(id) = id {
            self.open_item(&id, window, cx);
        }
    }

    /// Measures the width as painted, and asks for another frame when the
    /// view changes side or its grid's columns change.
    fn measure(&self) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let width = self.width.clone();
        move |bounds, window, _| {
            let now = f32::from(bounds.size.width);
            let before = width.replace(Some(now));
            let moved = before.is_none_or(|before| {
                breadth(before) != breadth(now) || columns(before) != columns(now)
            });
            if moved {
                window.refresh();
            }
        }
    }

    /// Takes the breadth as last measured. When the slim list goes while it
    /// has the keyboard, the page takes it.
    fn take_breadth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let measured = breadth(self.width.get().unwrap_or(f32::NAN));
        if measured == self.breadth {
            return;
        }
        self.breadth = measured;
        if measured == Breadth::Narrow && self.list_focus.contains_focused(window, cx) {
            cx.defer_in(window, |frame, window, cx| {
                frame.page_focus.focus(window, cx)
            });
        }
    }

    /// The page: the slim list beside it when wide, alone when narrow.
    fn page_body(&mut self, native: Option<&NativeTheme>, cx: &mut Context<Self>) -> AnyElement {
        let page = div()
            .id(ids::page_id(self.view))
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.page.clone());
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .w_full()
            .when(self.breadth == Breadth::Wide, |this| {
                this.child(slim_list::slim_list(self, native, cx))
            })
            .child(page)
            .into_any_element()
    }
}

impl Render for FullViewFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take_breadth(window, cx);
        let native = self.services.appearance.read(cx).shared_native_theme();
        let (surface, foreground) = region_paint(native.as_deref(), Region::Center, cx);
        let at = self.now(cx).unwrap_or_default();
        let steps = at == FullViewAt::Page && self.items.steps(cx);
        let header = header::header(self, at, native.as_deref(), window, cx);
        let body = match at {
            FullViewAt::Cards => cards::cards(self, native.as_deref(), window, cx),
            FullViewAt::Page => self.page_body(native.as_deref(), cx),
        };
        let switcher = (at == FullViewAt::Page)
            .then(|| self.switcher_list(native.as_deref(), cx))
            .flatten();
        div()
            .id(ids::frame_id(self.view))
            .test_support()
            .key_context(FULL_VIEW_KEY_CONTEXT)
            .when(steps, |this| {
                this.on_action(cx.listener(Self::on_next))
                    .on_action(cx.listener(Self::on_previous))
            })
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(surface)
            .text_color(foreground)
            .child(header)
            .child(body)
            .children(switcher)
            // Last, an absolute child over the whole frame.
            .on_prepaint(self.measure())
    }
}
