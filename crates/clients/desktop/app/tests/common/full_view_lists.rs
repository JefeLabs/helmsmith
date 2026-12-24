//! A stand-in full view, "Lists", that opens on cards: its items, its page
//! (a box with a one-line and a multi-line field), a landing and a header
//! end, registered through the app's features; and the steps the frame's
//! tests share.

use std::cell::RefCell;
use std::rc::Rc;

use super::steps::{click, frame, with_window};
use super::tab_groups::{open_tabs_shell_with, TabsShell};
use super::ui::agent;
use gpui_kit::assets::IconName;
use gpui_kit::base::Root;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Bounds, Context, ElementId, Entity, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    Styled as _, Subscription, TestAppContext, TestSupportExt as _, Window, WindowHandle,
};
use helmsmith_desktop_app::app::app_root::Features;
use helmsmith_desktop_app::app::desktop_model::full_view_vm::{ItemCard, Listing};
use helmsmith_desktop_app::app::registry::{
    CardsCopy, FullView, FullViewCards, FullViewItems, FullViewLanding, FullViewPane, OpenAnswer,
    Registry,
};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::{ChromeState, FullViewAt, ShellServices};
use helmsmith_desktop_app::app::views::full_view_frame::ids::{card_id, switcher_id};
use helmsmith_desktop_app::app::views::full_view_frame::FullViewFrame;
use helmsmith_desktop_app::{ShellOptions, FEATURES};

/// The stand-in view's id and name.
pub const LISTS: &str = "lists";
pub const LISTS_NAME: &str = "Lists";
/// The stand-in page's box, its one-line field and its multi-line field.
pub const PAGE_BODY: &str = "lists-page-body";
pub const LINE_FIELD: &str = "lists-page-line";
pub const AREA_FIELD: &str = "lists-page-area";
/// The landing hook's view and the header's end.
pub const LANDING_BODY: &str = "lists-landing";
pub const END_BODY: &str = "lists-end";
pub const EXPLAINER: &str = "A list holds things to do.";

/// What the frame gave the stand-in to call on a change.
pub type Changed = Rc<dyn Fn(&mut App)>;

/// What the stand-in lists, shows and was asked.
#[derive(Default)]
pub struct Stand {
    pub items: Vec<ItemCard>,
    pub notes: Vec<String>,
    pub read: bool,
    pub failed: bool,
    pub shown: Option<String>,
    pub opened: Vec<String>,
    pub added: usize,
    pub tried: usize,
    pub landing: bool,
    pub end: bool,
    /// The add card opens a dialog, as New flow's sheet does.
    pub add_opens_dialog: bool,
    /// The page may not step now (a form being filled in).
    pub no_steps: bool,
    pub changed: Vec<Changed>,
    pub landing_view: Option<(gpui_kit::AnyView, FocusHandle)>,
}

thread_local! {
    pub static STAND: RefCell<Stand> = RefCell::new(Stand::default());
}

pub fn stand<R>(f: impl FnOnce(&mut Stand) -> R) -> R {
    STAND.with(|stand| f(&mut stand.borrow_mut()))
}

/// The item `id`, named for it with a capital.
pub fn item(id: &str, opens: bool) -> ItemCard {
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
pub fn four() -> Vec<ItemCard> {
    vec![
        item("alpha", true),
        item("beta", true),
        item("gamma", true),
        item("delta", false),
    ]
}

/// The stand-in's items.
pub struct Items;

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

    fn add(&self, window: &mut Window, cx: &mut App) -> OpenAnswer {
        let dialog = stand(|stand| {
            stand.added += 1;
            stand.add_opens_dialog
        });
        if dialog {
            window.open_dialog(cx, |dialog, _, _| dialog.title("New list"));
        }
        OpenAnswer::NoPage
    }

    fn steps(&self, _: &App) -> bool {
        !stand(|stand| stand.no_steps)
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
pub struct Page {
    pub focus: FocusHandle,
    pub line: Entity<InputState>,
    pub area: Entity<TextareaState>,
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
pub struct Landing {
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
pub fn lists_view(registry: &mut Registry, _: &ShellServices) {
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
    pub static PAGES: RefCell<Option<Entity<Page>>> = const { RefCell::new(None) };
}

pub fn with_lists() -> Features {
    Features {
        full_views: lists_view,
        ..FEATURES
    }
}

/// A shell `size` wide and high with the stand-in holding `items` (read).
pub fn open(cx: &mut TestAppContext, items: Vec<ItemCard>, size: (f32, f32)) -> TabsShell {
    open_with(cx, items, size, ShellOptions::default())
}

/// [`open`], from `options`.
pub fn open_with(
    cx: &mut TestAppContext,
    items: Vec<ItemCard>,
    size: (f32, f32),
    options: ShellOptions,
) -> TabsShell {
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
        ..options
    };
    let shell = open_tabs_shell_with(cx, options, size, &[&mercury], &[&mercury]);
    frame(cx, shell.window);
    shell
}

/// The stand-in view's button in the left pane.
pub fn button() -> ElementId {
    ElementId::Name(format!("full-view-{LISTS}").into())
}

/// Opens the view by its button.
pub fn open_view(cx: &mut TestAppContext, shell: &TabsShell) {
    click(cx, shell.window, button());
}

pub fn chrome(cx: &TestAppContext, shell: &TabsShell) -> Entity<ChromeState> {
    shell
        .shell
        .read_with(cx, |shell, _| shell.services().chrome.clone())
}

/// Where the open view is.
pub fn at(cx: &TestAppContext, shell: &TabsShell) -> (Option<&'static str>, FullViewAt) {
    chrome(cx, shell).read_with(cx, |chrome, _| (chrome.full_view(), chrome.full_view_at()))
}

pub fn frame_of(cx: &TestAppContext, shell: &TabsShell) -> Entity<FullViewFrame> {
    shell
        .shell
        .read_with(cx, |shell: &Shell, _| shell.full_view_frame(LISTS))
        .unwrap_or_else(|| panic!("the view has a frame"))
}

pub fn cursor(cx: &TestAppContext, shell: &TabsShell) -> usize {
    frame_of(cx, shell).read_with(cx, |frame, _| frame.cursor())
}

/// Presses `key` in the window and lets what it started run.
pub fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// Whether the keyboard is inside `id`.
pub fn has_focus(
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

pub fn bounds(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    with_window(cx, window, |window, _| window.find(id).bounds())
}

/// The accessible name of `id`.
pub fn name(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> String {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).label().unwrap_or_default().to_owned()
    })
}

/// The texts drawn inside `id`.
pub fn texts(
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
pub fn switcher_title(cx: &mut TestAppContext, window: WindowHandle<Root>) -> String {
    let label = name(cx, window, switcher_id(LISTS));
    label
        .strip_suffix(", choose another list")
        .unwrap_or_else(|| panic!("the switcher is named for its page: {label}"))
        .to_owned()
}

pub fn opened() -> Vec<String> {
    stand(|stand| stand.opened.clone())
}

/// Changes the stand-in, then tells the frame, as a feature's state would.
pub fn change(cx: &mut TestAppContext, window: WindowHandle<Root>, f: impl FnOnce(&mut Stand)) {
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
pub fn open_page(cx: &mut TestAppContext, shell: &TabsShell, id: &str) {
    open_view(cx, shell);
    click(cx, shell.window, card_id(LISTS, id));
}

/// Focuses the page's field `which` (one-line or multi-line).
pub fn focus_field(cx: &mut TestAppContext, window: WindowHandle<Root>, multi: bool) {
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
