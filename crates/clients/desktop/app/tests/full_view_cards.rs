//! A full view that opens on cards: the shell's frame draws the add card and
//! a card per item, a card opens its page, the header says where the page
//! is, and ⌘[ and ⌘] step through the items. Headless
//! (`#[gpui_kit::test]`), with a stand-in view "Lists" registered through
//! the app's features, so no feature's own view is needed.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::steps::{click, drawn, frame, with_window};
use common::tab_groups::{open_tabs_shell_with, TabsShell};
use common::ui::agent;
use gpui_kit::assets::IconName;
use gpui_kit::base::Root;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    div, px, size, AnyElement, App, AppContext as _, Bounds, Context, ElementId, Entity,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, Styled as _, Subscription, TestAppContext, TestSupportExt as _, VisualTestContext,
    Window, WindowHandle,
};
use helmsmith_desktop_app::app::app_root::Features;
use helmsmith_desktop_app::app::desktop_model::full_view_vm::{ItemCard, Listing};
use helmsmith_desktop_app::app::registry::{
    CardsCopy, FullView, FullViewCards, FullViewItems, FullViewLanding, FullViewPane, OpenAnswer,
    Registry,
};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::{ChromeState, FullViewAt, ShellServices};
use helmsmith_desktop_app::app::views::full_view_frame::ids::{
    add_card_id, back_id, card_id, cards_id, crumb_id, explainer_id, header_end_id, notes_id,
    page_id, slim_item_id, slim_list_id, switcher_id, try_again_id,
};
use helmsmith_desktop_app::app::views::full_view_frame::FullViewFrame;
use helmsmith_desktop_app::{ShellOptions, FEATURES};

/// The stand-in view's id and name.
const LISTS: &str = "lists";
const LISTS_NAME: &str = "Lists";
/// The stand-in page's box, its one-line field and its multi-line field.
const PAGE_BODY: &str = "lists-page-body";
const LINE_FIELD: &str = "lists-page-line";
const AREA_FIELD: &str = "lists-page-area";
/// The landing hook's view and the header's end.
const LANDING_BODY: &str = "lists-landing";
const END_BODY: &str = "lists-end";
const EXPLAINER: &str = "A list holds things to do.";

/// What the frame gave the stand-in to call on a change.
type Changed = Rc<dyn Fn(&mut App)>;

/// What the stand-in lists, shows and was asked.
#[derive(Default)]
struct Stand {
    items: Vec<ItemCard>,
    notes: Vec<String>,
    read: bool,
    failed: bool,
    shown: Option<String>,
    opened: Vec<String>,
    added: usize,
    tried: usize,
    landing: bool,
    end: bool,
    changed: Vec<Changed>,
    page_focus: Option<FocusHandle>,
    landing_view: Option<(gpui_kit::AnyView, FocusHandle)>,
}

thread_local! {
    static STAND: RefCell<Stand> = RefCell::new(Stand::default());
}

fn stand<R>(f: impl FnOnce(&mut Stand) -> R) -> R {
    STAND.with(|stand| f(&mut stand.borrow_mut()))
}

/// The item `id`, named for it with a capital.
fn item(id: &str, opens: bool) -> ItemCard {
    let mut name = id.to_owned();
    name[..1].make_ascii_uppercase();
    ItemCard {
        id: id.to_owned(),
        name,
        status: None,
        lines: vec![format!("{id} line")],
        opens,
        muted: !opens,
        pinned: false,
    }
}

/// `alpha`, `beta`, `gamma`, and `delta` with no page.
fn four() -> Vec<ItemCard> {
    vec![
        item("alpha", true),
        item("beta", true),
        item("gamma", true),
        item("delta", false),
    ]
}

/// The stand-in's items.
struct Items;

impl FullViewItems for Items {
    fn listing(&self, _: &App) -> Listing {
        stand(|stand| Listing {
            items: stand.items.clone(),
            notes: stand.notes.clone(),
            read: stand.read,
            failed: stand.failed,
        })
    }

    fn shown(&self, _: &App) -> Option<String> {
        stand(|stand| stand.shown.clone())
    }

    fn page_title(&self, _: &App) -> Option<String> {
        stand(|stand| {
            let shown = stand.shown.as_ref()?;
            stand
                .items
                .iter()
                .find(|item| &item.id == shown)
                .map(|item| item.name.clone())
        })
    }

    fn open(&self, id: &str, _: &mut Window, _: &mut App) -> OpenAnswer {
        stand(|stand| {
            stand.opened.push(id.to_owned());
            let opens = stand.items.iter().any(|item| item.id == id && item.opens);
            if opens {
                stand.shown = Some(id.to_owned());
                OpenAnswer::Page
            } else {
                OpenAnswer::NoPage
            }
        })
    }

    fn add(&self, _: &mut Window, _: &mut App) -> OpenAnswer {
        stand(|stand| stand.added += 1);
        OpenAnswer::NoPage
    }

    fn can_add(&self, _: &App) -> bool {
        true
    }

    fn try_again(&self, _: &mut App) {
        stand(|stand| stand.tried += 1);
    }

    fn watch(&self, changed: Rc<dyn Fn(&mut App)>, _: &mut App) -> Vec<Subscription> {
        stand(|stand| stand.changed.push(changed));
        Vec::new()
    }

    fn landing(&self, _: &App) -> Option<FullViewLanding> {
        stand(|stand| {
            stand.landing.then(|| {
                let (view, focus) = stand.landing_view.clone()?;
                Some(FullViewLanding { view, focus })
            })?
        })
    }

    fn header_end(&self, _: FullViewAt, _: &mut Window, _: &mut App) -> Option<AnyElement> {
        stand(|stand| stand.end).then(|| {
            div()
                .id(END_BODY)
                .test_support()
                .child("end")
                .into_any_element()
        })
    }
}

/// The stand-in page: a box that takes the keyboard, with a one-line field
/// and a plain multi-line field (which indents).
struct Page {
    focus: FocusHandle,
    line: Entity<InputState>,
    area: Entity<TextareaState>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let shown = stand(|stand| stand.shown.clone()).unwrap_or_default();
        div()
            .id(PAGE_BODY)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .child(shown)
            .child(div().id(LINE_FIELD).child(Input::new(&self.line)))
            .child(div().id(AREA_FIELD).child(Textarea::new(&self.area)))
    }
}

impl Focusable for Page {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A view in the grid's place.
struct Landing {
    focus: FocusHandle,
}

impl Render for Landing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(LANDING_BODY)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .child("landing")
    }
}

/// Registers the stand-in view.
fn lists_view(registry: &mut Registry, _: &ShellServices) {
    registry.full_view(FullView {
        id: LISTS,
        name: LISTS_NAME,
        icon: IconName::ListChecks,
        mark: None,
        view: Box::new(|window, cx| {
            let page = cx.new(|cx| Page {
                focus: cx.focus_handle().tab_stop(true),
                line: cx.new(|cx| InputState::new(window, cx)),
                area: cx.new(|cx| TextareaState::new(window, cx)),
            });
            let focus = page.read(cx).focus.clone();
            let landing = cx.new(|cx| Landing {
                focus: cx.focus_handle().tab_stop(true),
            });
            let landing_focus = landing.read(cx).focus.clone();
            stand(|stand| {
                stand.page_focus = Some(focus.clone());
                stand.landing_view = Some((landing.into(), landing_focus));
            });
            PAGES.with(|pages| *pages.borrow_mut() = Some(page.clone()));
            FullViewPane {
                view: page.into(),
                focus,
                cards: Some(FullViewCards {
                    copy: CardsCopy {
                        noun: "list",
                        add_label: "New list",
                        explainer: EXPLAINER,
                    },
                    items: Rc::new(Items),
                }),
            }
        }),
    });
}

thread_local! {
    static PAGES: RefCell<Option<Entity<Page>>> = const { RefCell::new(None) };
}

fn with_lists() -> Features {
    Features {
        full_views: lists_view,
        ..FEATURES
    }
}

/// A shell `size` wide and high with the stand-in holding `items` (read).
fn open(cx: &mut TestAppContext, items: Vec<ItemCard>, size: (f32, f32)) -> TabsShell {
    stand(|stand| {
        *stand = Stand {
            items,
            read: true,
            ..Stand::default()
        };
    });
    let mercury = agent("Mercury");
    let options = ShellOptions {
        features: Some(with_lists()),
        ..ShellOptions::default()
    };
    let shell = open_tabs_shell_with(cx, options, size, &[&mercury], &[&mercury]);
    frame(cx, shell.window);
    shell
}

/// The stand-in view's button in the left pane.
fn button() -> ElementId {
    ElementId::Name(format!("full-view-{LISTS}").into())
}

/// Opens the view by its button.
fn open_view(cx: &mut TestAppContext, shell: &TabsShell) {
    click(cx, shell.window, button());
}

fn chrome(cx: &TestAppContext, shell: &TabsShell) -> Entity<ChromeState> {
    shell
        .shell
        .read_with(cx, |shell, _| shell.services().chrome.clone())
}

/// Where the open view is.
fn at(cx: &TestAppContext, shell: &TabsShell) -> (Option<&'static str>, FullViewAt) {
    chrome(cx, shell).read_with(cx, |chrome, _| (chrome.full_view(), chrome.full_view_at()))
}

fn frame_of(cx: &TestAppContext, shell: &TabsShell) -> Entity<FullViewFrame> {
    shell
        .shell
        .read_with(cx, |shell: &Shell, _| shell.full_view_frame(LISTS))
        .unwrap_or_else(|| panic!("the view has a frame"))
}

fn cursor(cx: &TestAppContext, shell: &TabsShell) -> usize {
    frame_of(cx, shell).read_with(cx, |frame, _| frame.cursor())
}

/// Presses `key` in the window and lets what it started run.
fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Whether the keyboard is inside `id`.
fn has_focus(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|element| element.focused() == Some(true))
    })
}

fn bounds(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    with_window(cx, window, |window, _| window.find(id).bounds())
}

/// The accessible name of `id`.
fn name(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> String {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).label().unwrap_or_default().to_owned()
    })
}

/// The texts drawn inside `id`.
fn texts(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Vec<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        gpui_kit::base::test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&id))
            .map(|text| text.text().to_owned())
            .collect()
    })
}

/// The page named by the switcher button: its accessible name's start.
fn switcher_title(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    let label = name(cx, window, switcher_id(LISTS));
    label
        .strip_suffix(", choose another list")
        .unwrap_or_else(|| panic!("the switcher is named for its page: {label}"))
        .to_owned()
}

fn opened() -> Vec<String> {
    stand(|stand| stand.opened.clone())
}

/// Changes the stand-in, then tells the frame, as a feature's state would.
fn change(cx: &mut TestAppContext, window: WindowHandle<Root>, f: impl FnOnce(&mut Stand)) {
    let changed = stand(|stand| {
        f(stand);
        stand.changed.clone()
    });
    cx.update(|cx| {
        for changed in &changed {
            changed(cx);
        }
    });
    frame(cx, window);
}

/// Opens the view and the page of `id` by its card.
fn open_page(cx: &mut TestAppContext, shell: &TabsShell, id: &str) {
    open_view(cx, shell);
    click(cx, shell.window, card_id(LISTS, id));
}

/// Focuses the page's field `which` (one-line or multi-line).
fn focus_field(cx: &mut TestAppContext, window: WindowHandle<Root>, multi: bool) {
    let page = PAGES
        .with(|pages| pages.borrow().clone())
        .unwrap_or_else(|| panic!("the page is made"));
    with_window(cx, window, |window, cx| {
        let handle = if multi {
            page.read(cx).area.read(cx).focus_handle(cx)
        } else {
            page.read(cx).line.read(cx).focus_handle(cx)
        };
        handle.focus(window, cx);
    });
    frame(cx, window);
}

#[gpui_kit::test]
fn opening_shows_the_add_card_first_then_the_cards(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_view(cx, &shell);
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    let order = [
        add_card_id(LISTS),
        card_id(LISTS, "alpha"),
        card_id(LISTS, "beta"),
        card_id(LISTS, "gamma"),
        card_id(LISTS, "delta"),
    ];
    let placed: Vec<Bounds<Pixels>> = order
        .iter()
        .map(|id| bounds(cx, shell.window, id.clone()))
        .collect();
    for pair in placed.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (a_row, b_row) = (a.center().y, b.center().y);
        assert!(
            b_row > a_row + px(8.) || (b_row - a_row).abs() < px(8.) && b.left() > a.left(),
            "cards in reading order: {a:?} then {b:?}"
        );
    }
    assert!(
        has_focus(cx, shell.window, cards_id(LISTS)),
        "the grid has the keyboard"
    );
    assert_eq!(cursor(cx, &shell), 1, "the cursor is on the first item");
    assert_eq!(name(cx, shell.window, card_id(LISTS, "beta")), "Beta");
}

#[gpui_kit::test]
fn with_no_items_the_add_card_and_the_explainer_show(cx: &mut TestAppContext) {
    let shell = open(cx, Vec::new(), (1200., 800.));
    open_view(cx, &shell);
    assert!(drawn(cx, shell.window, add_card_id(LISTS)));
    assert_eq!(texts(cx, shell.window, explainer_id(LISTS)), [EXPLAINER]);
    assert_eq!(cursor(cx, &shell), 0, "the cursor is on the add card");
}

#[gpui_kit::test]
fn reading_and_a_failed_read_say_so_and_try_again_asks_again(cx: &mut TestAppContext) {
    let shell = open(cx, Vec::new(), (1200., 800.));
    change(cx, shell.window, |stand| {
        stand.read = false;
        stand.notes = vec!["Reading…".to_owned()];
    });
    open_view(cx, &shell);
    assert_eq!(texts(cx, shell.window, notes_id(LISTS)), ["Reading…"]);
    assert!(
        !drawn(cx, shell.window, explainer_id(LISTS)),
        "no explainer while reading"
    );
    assert!(!drawn(cx, shell.window, try_again_id(LISTS)));

    change(cx, shell.window, |stand| {
        stand.failed = true;
        stand.notes = vec!["The lists could not be read.".to_owned()];
    });
    assert_eq!(
        texts(cx, shell.window, notes_id(LISTS)),
        ["The lists could not be read."]
    );
    click(cx, shell.window, try_again_id(LISTS));
    assert_eq!(stand(|stand| stand.tried), 1);
}

#[gpui_kit::test]
fn a_card_opens_its_page_and_the_header_names_it(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    assert_eq!(opened(), ["beta"]);
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Page));
    assert!(drawn(cx, shell.window, page_id(LISTS)));
    assert!(!drawn(cx, shell.window, cards_id(LISTS)), "the cards go");
    assert_eq!(name(cx, shell.window, crumb_id(LISTS)), "Back to Lists");
    assert_eq!(switcher_title(cx, shell.window), "Beta");
    assert_eq!(
        name(cx, shell.window, switcher_id(LISTS)),
        "Beta, choose another list"
    );
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );
}

#[gpui_kit::test]
fn an_item_with_no_page_keeps_the_cards(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "delta");
    assert_eq!(opened(), ["delta"]);
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert!(drawn(cx, shell.window, cards_id(LISTS)));
}

#[gpui_kit::test]
fn the_crumb_goes_back_with_the_shown_card_under_the_cursor(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    click(cx, shell.window, crumb_id(LISTS));
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert_eq!(cursor(cx, &shell), 2, "beta's card");
    assert!(has_focus(cx, shell.window, cards_id(LISTS)));
}

#[gpui_kit::test]
fn a_wide_page_lists_the_items_and_a_click_switches(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    assert!(drawn(cx, shell.window, slim_list_id(LISTS)));
    let selected = |cx: &mut TestAppContext, id: &str| {
        let id = slim_item_id(LISTS, id);
        with_window(cx, shell.window, |window, _| window.find(id).selected())
    };
    assert_eq!(selected(cx, "beta"), Some(true));
    assert_eq!(selected(cx, "alpha"), Some(false));
    click(cx, shell.window, slim_item_id(LISTS, "gamma"));
    assert_eq!(opened(), ["beta", "gamma"]);
    assert_eq!(selected(cx, "gamma"), Some(true));
    assert_eq!(switcher_title(cx, shell.window), "Gamma");
}

#[gpui_kit::test]
fn a_narrow_page_shows_the_page_alone_with_back(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (900., 700.));
    open_page(cx, &shell, "beta");
    assert!(drawn(cx, shell.window, page_id(LISTS)));
    assert!(
        !drawn(cx, shell.window, slim_list_id(LISTS)),
        "no slim list"
    );
    assert!(!drawn(cx, shell.window, crumb_id(LISTS)), "no crumb");
    assert_eq!(name(cx, shell.window, back_id(LISTS)), "Back to Lists");
    click(cx, shell.window, back_id(LISTS));
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert!(has_focus(cx, shell.window, cards_id(LISTS)));
}

#[gpui_kit::test]
fn crossing_the_width_line_moves_the_slim_list_and_keeps_the_keyboard(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    focus_switcher(cx, &shell);
    press(cx, shell.window, "tab");
    assert!(
        has_focus(cx, shell.window, slim_list_id(LISTS)),
        "the slim list has the keyboard"
    );

    let visual = VisualTestContext::from_window(shell.window.into(), cx);
    visual.simulate_resize(size(px(900.), px(800.)));
    frame(cx, shell.window);
    frame(cx, shell.window);
    assert!(
        !drawn(cx, shell.window, slim_list_id(LISTS)),
        "narrow: no slim list"
    );
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );

    let visual = VisualTestContext::from_window(shell.window.into(), cx);
    visual.simulate_resize(size(px(1200.), px(800.)));
    frame(cx, shell.window);
    frame(cx, shell.window);
    assert!(drawn(cx, shell.window, slim_list_id(LISTS)), "wide again");
}

#[gpui_kit::test]
fn the_grid_moves_with_the_arrows_by_rows_and_enter_opens(cx: &mut TestAppContext) {
    // Five cards (the add card and four items), three to a row.
    let shell = open(cx, four(), (1200., 800.));
    open_view(cx, &shell);
    assert_eq!(cursor(cx, &shell), 1);
    let steps = [
        ("right", 2),
        ("down", 2),
        ("left", 1),
        ("down", 4),
        ("up", 1),
        ("end", 4),
        ("home", 0),
    ];
    for (key, want) in steps {
        press(cx, shell.window, key);
        assert_eq!(cursor(cx, &shell), want, "after {key}");
    }
    press(cx, shell.window, "enter");
    assert_eq!(stand(|stand| stand.added), 1, "Enter on the add card adds");
    press(cx, shell.window, "escape");
    assert_eq!(
        at(cx, &shell),
        (Some(LISTS), FullViewAt::Cards),
        "Escape does nothing"
    );
    press(cx, shell.window, "right");
    press(cx, shell.window, "space");
    assert_eq!(opened(), ["alpha"], "Space opens the card under the cursor");
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Page));
}

#[gpui_kit::test]
fn cmd_brackets_step_through_the_pages_wrapping_and_skipping_delta(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_view(cx, &shell);
    press(cx, shell.window, "cmd-]");
    assert!(opened().is_empty(), "on the cards, ⌘] opens nothing");
    assert_eq!(cursor(cx, &shell), 1, "and the cursor stays");
    click(cx, shell.window, card_id(LISTS, "alpha"));
    for want in ["beta", "gamma", "alpha"] {
        press(cx, shell.window, "cmd-]");
        assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some(want));
    }
    press(cx, shell.window, "cmd-[");
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("gamma"));
    assert_eq!(opened(), ["alpha", "beta", "gamma", "alpha", "gamma"]);
    assert!(has_focus(cx, shell.window, PAGE_BODY));
}

#[gpui_kit::test]
fn cmd_brackets_from_a_single_line_field_still_step_and_a_plain_multi_line_one_keeps_them(
    cx: &mut TestAppContext,
) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "alpha");
    focus_field(cx, shell.window, false);
    press(cx, shell.window, "cmd-]");
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("beta"));

    focus_field(cx, shell.window, true);
    with_window(cx, shell.window, |window, cx| window.input("x", cx));
    frame(cx, shell.window);
    press(cx, shell.window, "cmd-]");
    let page = PAGES
        .with(|pages| pages.borrow().clone())
        .unwrap_or_else(|| panic!("the page is made"));
    let text = cx.read(|cx| page.read(cx).area.read(cx).value().to_string());
    assert_ne!(text, "x", "the field indented its line");
    assert!(text.ends_with('x'));
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("beta"));
}

#[gpui_kit::test]
fn the_page_returns_to_the_cards_when_it_shows_nothing(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    assert!(has_focus(cx, shell.window, PAGE_BODY));
    change(cx, shell.window, |stand| {
        stand.shown = None;
        stand.items.retain(|item| item.id != "beta");
    });
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert!(
        has_focus(cx, shell.window, cards_id(LISTS)),
        "the grid has the keyboard"
    );
    assert_eq!(cursor(cx, &shell), 0, "nothing shown: the add card");
}

#[gpui_kit::test]
fn a_feature_s_own_act_shows_its_page(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    // From outside the view, never opened yet.
    stand(|stand| stand.shown = Some("gamma".to_owned()));
    chrome(cx, &shell).update(cx, |chrome, cx| chrome.show_full_view_page(LISTS, cx));
    frame(cx, shell.window);
    assert!(drawn(cx, shell.window, page_id(LISTS)), "the page is drawn");
    assert_eq!(switcher_title(cx, shell.window), "Gamma");
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );

    // From the cards, with the keyboard on the grid.
    click(cx, shell.window, crumb_id(LISTS));
    assert!(has_focus(cx, shell.window, cards_id(LISTS)));
    stand(|stand| stand.shown = Some("alpha".to_owned()));
    chrome(cx, &shell).update(cx, |chrome, cx| chrome.show_full_view_page(LISTS, cx));
    frame(cx, shell.window);
    assert_eq!(switcher_title(cx, shell.window), "Alpha");
    assert!(
        has_focus(cx, shell.window, PAGE_BODY),
        "the page has the keyboard"
    );
}

#[gpui_kit::test]
fn the_button_opens_the_view_on_its_cards_again(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "gamma");
    open_view(cx, &shell);
    assert_eq!(
        at(cx, &shell),
        (None, FullViewAt::Cards),
        "the button closes it"
    );
    open_view(cx, &shell);
    assert_eq!(at(cx, &shell), (Some(LISTS), FullViewAt::Cards));
    assert_eq!(cursor(cx, &shell), 3, "gamma's card");
    assert!(has_focus(cx, shell.window, cards_id(LISTS)));
    press(cx, shell.window, "enter");
    assert_eq!(stand(|stand| stand.shown.clone()).as_deref(), Some("gamma"));
}

#[gpui_kit::test]
fn a_landing_hook_takes_the_grid_s_place(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    stand(|stand| {
        stand.landing = true;
        stand.end = true;
    });
    open_view(cx, &shell);
    assert!(drawn(cx, shell.window, LANDING_BODY));
    assert!(drawn(cx, shell.window, header_end_id(LISTS)));
    assert!(drawn(cx, shell.window, END_BODY));
    assert!(!drawn(cx, shell.window, cards_id(LISTS)), "no grid");
    assert!(
        has_focus(cx, shell.window, LANDING_BODY),
        "the landing has the keyboard"
    );
}

#[gpui_kit::test]
fn tab_goes_from_the_header_to_the_slim_list_to_the_page(cx: &mut TestAppContext) {
    let shell = open(cx, four(), (1200., 800.));
    open_page(cx, &shell, "beta");
    click(cx, shell.window, crumb_id(LISTS));
    click(cx, shell.window, card_id(LISTS, "beta"));
    // The switcher button, then the slim list, then the page.
    focus_switcher(cx, &shell);
    press(cx, shell.window, "tab");
    assert!(
        has_focus(cx, shell.window, slim_list_id(LISTS)),
        "the slim list"
    );
    press(cx, shell.window, "tab");
    assert!(has_focus(cx, shell.window, PAGE_BODY), "the page");
}

/// Gives the switcher button the keyboard, as Tab from the crumb does.
fn focus_switcher(cx: &mut TestAppContext, shell: &TabsShell) {
    let frame_entity = frame_of(cx, shell);
    with_window(cx, shell.window, |window, cx| {
        frame_entity.read(cx).switcher_focus().focus(window, cx);
    });
    frame(cx, shell.window);
    assert!(
        has_focus(cx, shell.window, switcher_id(LISTS)),
        "the switcher button"
    );
}
