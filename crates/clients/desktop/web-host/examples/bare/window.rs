//! The window: a column of what GPUI draws over a page, and a dock of pages.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::base::ResizeHandleContext;
use gpui_kit::component::button::Button;
use gpui_kit::component::dock::{
    panel_handle, DockArea, DockAreaRenderer, DockLayout, DockSkin, NodeId, PanelStyle,
    TabGroupRenderer,
};
use gpui_kit::component::input::{Copy, Cut, Input, InputState, Paste, Redo, SelectAll, Undo};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Placement, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, size, AnyElement, App, AppContext as _, Axis, Bounds, Context, DismissEvent, Div,
    Entity, InteractiveElement as _, IntoElement, KeyBinding, Menu, MenuItem, MouseButton,
    OsAction, ParentElement as _, QuitMode, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, TitlebarOptions, Window,
    WindowBounds, WindowOptions,
};

use helmsmith_desktop::views::page_drop::DropsOverPages;
use helmsmith_theme::tokens::Appearance;

use crate::document::{diff_script, file_script, PageTheme};
use crate::flow::{init_script as flow_init_script, FlowState};
use crate::page::{Overlay, PagePanel, PageSpec, Place};
use crate::{CloseWindow, Quit};

/// What the window shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Two pages beneath GPUI's content.
    Pages,
    /// The built document page, and the other page, beneath GPUI's content.
    Document,
    /// The built flow page, and the other page, beneath GPUI's content.
    Flow,
    /// The first page above GPUI's content, hidden under what opens.
    Above,
}

/// The dropdown's made-up items.
const FRUIT: [&str; 12] = [
    "Apple", "Apricot", "Cherry", "Fig", "Grape", "Lemon", "Mango", "Orange", "Peach", "Pear",
    "Plum", "Quince",
];

/// The context menu's made-up items.
const TASKS: [&str; 6] = ["Open", "Rename", "Duplicate", "Archive", "Print", "Share"];

const LONG_HINT: &str = "A long hint that reaches out of the column and over the edge of the page";

/// Said where the document page would show, when it was never built.
const NO_PAGE: &str = "Build the page first: npm run build in web/.";

/// Said where the flow page would show, when it was never built.
const NO_FLOW_PAGE: &str = "Build the page first: pnpm --filter @helmsmith/flow-designer run \
    build:lib at the repository's root, then npm run build in web/.";

/// Runs the window until it is closed.
pub fn run(mode: Mode) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.bind_keys([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("cmd-w", CloseWindow, None),
            ]);
            cx.on_action(|_: &Quit, cx| quit(cx));
            cx.on_action(|_: &CloseWindow, cx| close_windows(cx));
            cx.set_menus(menus());
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(780.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Web view proof".into()),
                    ..TitlebarOptions::default()
                }),
                ..WindowOptions::default()
            };
            let opened = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Proof::new(mode, window, cx))
            });
            if let Err(e) = opened {
                eprintln!("the window could not be opened: {e:#}");
                cx.quit();
                return;
            }
            cx.activate(true);
        });
}

/// Closes every window after the action that asked, so each page ends with
/// its window.
fn close_windows(cx: &mut App) {
    cx.defer(|cx| {
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    });
}

fn quit(cx: &mut App) {
    close_windows(cx);
    cx.defer(|cx| cx.quit());
}

/// The Edit menu's items also carry the system's own commands, which a page
/// with the keyboard takes.
fn menus() -> Vec<Menu> {
    vec![
        Menu::new("Web view proof").items([MenuItem::action("Quit", Quit)]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("Window").items([MenuItem::action("Close Window", CloseWindow)]),
    ]
}

/// The popover's content: more rows than fit, each lit under the pointer and
/// counting its clicks, so a scroll, a hover or a click that went to the
/// page instead is seen.
struct Rows {
    clicks: usize,
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hover = cx.theme().accent;
        v_flex()
            .size_full()
            .child(format!("Clicks here: {}", self.clicks))
            .child(
                div()
                    .id("rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children((1..=40_usize).map(|row| {
                        div()
                            .id(("row", row))
                            .px_2()
                            .py_1()
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(|rows, _, _, cx| {
                                rows.clicks += 1;
                                cx.notify();
                            }))
                            .child(format!("Row {row} of the popover"))
                    })),
            )
    }
}

/// The toolkit's own dock skin, whose groups take a tab dropped over a page.
struct PagesSkin(Rc<DockSkin>);

impl DockAreaRenderer for PagesSkin {
    fn frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.0.frame(window, cx)
    }

    fn split_frame(
        &self,
        node: NodeId,
        axis: Axis,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.0.split_frame(node, axis, window, cx)
    }

    fn center_frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.0.center_frame(window, cx)
    }

    fn render_split_handle(
        &self,
        handle: &ResizeHandleContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.0.render_split_handle(handle, window, cx)
    }

    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        DropsOverPages::new(self.0.tab_group_renderer())
    }
}

struct Proof {
    dock: Entity<DockArea>,
    page: Entity<PagePanel>,
    field: Entity<InputState>,
    dialog_field: Entity<InputState>,
    fruit: Entity<SelectState<Vec<&'static str>>>,
    rows: Entity<Rows>,
    /// What was last chosen in the context menu.
    chosen: SharedString,
    /// The document or flow page's theme, in those modes.
    theme: Option<PageTheme>,
    mode: Mode,
    _dropdown_closed: Subscription,
    _page_changed: Subscription,
}

impl Proof {
    fn new(mode: Mode, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme =
            matches!(mode, Mode::Document | Mode::Flow).then(|| PageTheme::new(Appearance::Dark));
        let (page, other) = pages(mode, theme.as_ref(), window, cx);
        if mode == Mode::Document {
            page.update(cx, |page, _| page.push_document(file_script()));
        }
        if mode == Mode::Flow {
            page.update(cx, |page, _| page.hold_flow());
        }
        // The column lists what the flow page says.
        let page_changed = cx.observe(&page, |_, _, cx| cx.notify());
        let mut skin = None;
        let dock = cx.new(|cx| {
            let own = DockSkin::new(cx);
            skin = Some(own.clone());
            DockArea::new("bare", None, window, cx).with_renderer(Rc::new(PagesSkin(own)))
        });
        // A tab bar for one tab too, so a group of one can be dragged back.
        if let Some(skin) = skin {
            skin.set_panel_style(PanelStyle::TabBar, cx);
        }
        let layout = DockLayout::tabs()
            .panel_view(panel_handle(page.clone()), cx)
            .panel_view(panel_handle(other), cx);
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        let fruit = cx.new(|cx| SelectState::new(FRUIT.to_vec(), None, window, cx));
        let closed = cx.subscribe(&fruit, |proof, _, _: &DismissEvent, cx| {
            proof.cover(Overlay::Dropdown, false, cx);
        });
        Self {
            dock,
            page,
            field: cx.new(|cx| InputState::new(window, cx).placeholder("A GPUI text field")),
            dialog_field: cx.new(|cx| InputState::new(window, cx).placeholder("Type here")),
            fruit,
            rows: cx.new(|_| Rows { clicks: 0 }),
            chosen: "nothing".into(),
            theme,
            mode,
            _dropdown_closed: closed,
            _page_changed: page_changed,
        }
    }

    fn cover(&self, overlay: Overlay, open: bool, cx: &mut App) {
        self.page.update(cx, |page, _| page.cover(overlay, open));
    }

    fn popover(&self) -> impl IntoElement {
        let (rows, page) = (self.rows.clone(), self.page.clone());
        Popover::new("popover")
            .trigger(Button::new("open-popover").label("Popover"))
            .on_open_change(move |open, _, cx| {
                page.update(cx, |page, _| page.cover(Overlay::Popover, *open));
            })
            .content(move |_, _, _| div().w(px(360.)).h(px(220.)).child(rows.clone()))
    }

    fn dropdown(&self) -> impl IntoElement {
        let page = self.page.clone();
        div()
            .w(px(120.))
            // The list opens on this click. Where the click closes it, the
            // list says so after.
            .capture_any_mouse_down(move |event, _, cx| {
                if event.button == MouseButton::Left {
                    page.update(cx, |page, _| page.cover(Overlay::Dropdown, true));
                }
            })
            .child(
                Select::new(&self.fruit)
                    .placeholder("Dropdown")
                    .menu_width(px(300.))
                    .menu_max_h(px(220.)),
            )
    }

    fn context_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (proof, page) = (cx.weak_entity(), self.page.clone());
        div()
            .id("context-menu-target")
            .child(Button::new("context-menu").label("Right click"))
            .context_menu(move |menu, _, cx| {
                page.update(cx, |page, _| page.cover(Overlay::ContextMenu, true));
                let covered = page.clone();
                cx.subscribe(&cx.entity(), move |_, _, _: &DismissEvent, cx| {
                    covered.update(cx, |page, _| page.cover(Overlay::ContextMenu, false));
                })
                .detach();
                TASKS.into_iter().fold(menu.min_w(px(260.)), |menu, task| {
                    let proof = proof.clone();
                    menu.item(PopupMenuItem::new(task).on_click(move |_, _, cx| {
                        let _ = proof.update(cx, |proof, cx| {
                            proof.chosen = task.into();
                            cx.notify();
                        });
                    }))
                })
            })
    }

    fn dialog(&self) -> impl IntoElement {
        let (field, page) = (self.dialog_field.clone(), self.page.clone());
        Button::new("open-dialog")
            .label("Dialog")
            .on_click(move |_, window, cx| {
                page.update(cx, |page, _| page.cover(Overlay::Dialog, true));
                let (field, page) = (field.clone(), page.clone());
                let first_build = Cell::new(true);
                window.open_dialog(cx, move |dialog, window, cx| {
                    // The dialog is built again as it is redrawn: its field
                    // takes the keyboard as it opens, and only then.
                    if first_build.replace(false) {
                        field.update(cx, |field, cx| field.focus(window, cx));
                    }
                    let page = page.clone();
                    dialog
                        .title("A dialog over the page")
                        .w(px(480.))
                        .child(Input::new(&field))
                        .on_close(move |_, _, cx| {
                            page.update(cx, |page, _| page.cover(Overlay::Dialog, false));
                        })
                });
            })
    }

    fn notification() -> impl IntoElement {
        Button::new("notify")
            .label("Notification")
            .on_click(|_, window, cx| {
                // It stays until it is closed by hand.
                window.push_notification(
                    Notification::info("It is drawn over the page until it is closed.")
                        .title("A notification")
                        .autohide(false),
                    cx,
                );
            })
    }

    /// What the document page is asked to show.
    fn document_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let show = |id: &'static str, label: &'static str, script: fn() -> String| {
            Button::new(id)
                .label(label)
                .on_click(cx.listener(move |proof, _, _, cx| {
                    proof
                        .page
                        .update(cx, |page, _| page.push_document(script()));
                }))
        };
        v_flex()
            .gap_3()
            .child(show("show-file", "Show a file", file_script))
            .child(show("show-diff", "Show a diff", diff_script))
            .child(
                Button::new("switch-theme")
                    .label("Switch theme")
                    .on_click(cx.listener(|proof, _, _, cx| {
                        let Some(theme) = proof.theme.as_ref().map(PageTheme::other) else {
                            return;
                        };
                        proof.page.update(cx, |page, cx| {
                            page.push_theme(theme.script(), theme.background, cx);
                        });
                        proof.theme = Some(theme);
                    })),
            )
    }

    /// What the flow page is sent, and the kind and size of what it said.
    fn flow_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let send = |id: &'static str, label: &'static str, event: fn(&mut FlowState) -> String| {
            Button::new(id)
                .label(label)
                .on_click(cx.listener(move |proof, _, _, cx| {
                    proof.page.update(cx, |page, _| page.send_flow(event));
                }))
        };
        let log = self.page.read(cx).flow_log();
        v_flex()
            .gap_3()
            .child(send("flow-ask", "Ask", FlowState::ask))
            .child(send("flow-compare", "Compare", |flow| flow.compare()))
            .child(
                Button::new("flow-read-only")
                    .label("Read only")
                    .on_click(cx.listener(|proof, _, _, cx| {
                        proof.page.update(cx, |page, _| page.toggle_read_only());
                    })),
            )
            .child(
                Button::new("switch-theme")
                    .label("Switch theme")
                    .on_click(cx.listener(|proof, _, _, cx| {
                        let Some(theme) = proof.theme.as_ref().map(PageTheme::other) else {
                            return;
                        };
                        proof.page.update(cx, |page, cx| {
                            page.push_theme(theme.script(), theme.background, cx);
                        });
                        proof.theme = Some(theme);
                    })),
            )
            .child("Messages, newest last:")
            .children(log)
    }

    /// The column. Each button sits at its right edge, so that what it opens
    /// reaches over the pages.
    fn column(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let at_the_edge = |child: AnyElement| h_flex().w_full().justify_end().child(child);
        v_flex()
            .w(px(260.))
            .flex_none()
            .h_full()
            .p_2()
            .gap_3()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(Input::new(&self.field))
            .when(self.mode == Mode::Document, |column| {
                column.child(self.document_buttons(cx))
            })
            .when(self.mode == Mode::Flow, |column| {
                column.child(self.flow_buttons(cx))
            })
            .child(at_the_edge(self.popover().into_any_element()))
            .child(at_the_edge(self.dropdown().into_any_element()))
            .child(at_the_edge(self.context_menu(cx).into_any_element()))
            .child(format!("Chosen there: {}", self.chosen))
            .child(at_the_edge(self.dialog().into_any_element()))
            .child(at_the_edge(Self::notification().into_any_element()))
            .child(at_the_edge(
                Button::new("hint")
                    .label("Tooltip")
                    .tooltip(LONG_HINT)
                    .tooltip_placement(Placement::Right)
                    .into_any_element(),
            ))
    }
}

/// The two pages' panels: the first is built with the window, the other at
/// its tab's first paint. `theme` is the document page's, where that is the
/// first page.
fn pages(
    mode: Mode,
    theme: Option<&PageTheme>,
    window: &mut Window,
    cx: &mut Context<Proof>,
) -> (Entity<PagePanel>, Entity<PagePanel>) {
    let own: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/bare");
    let background = cx.theme().background;
    let place = match mode {
        Mode::Pages | Mode::Document | Mode::Flow => Place::Beneath,
        Mode::Above => Place::Above,
    };
    let bare = |title, url| PageSpec {
        title,
        root: own.clone(),
        url,
        background,
        place,
        init: None,
    };
    let dist = helmsmith_test_support::repo_root().join("web").join("dist");
    let (first, file, missing) = match (mode, theme) {
        (Mode::Flow, Some(theme)) => (
            PageSpec {
                title: "Flow",
                root: dist,
                url: "helmsmith://app/flow.html",
                background: theme.background,
                place,
                init: Some(flow_init_script(theme)),
            },
            Some("flow.html"),
            NO_FLOW_PAGE,
        ),
        (_, Some(theme)) => (
            PageSpec {
                title: "Page",
                root: dist,
                url: "helmsmith://app/document.html",
                background: theme.background,
                place,
                init: Some(theme.init_script()),
            },
            Some("document.html"),
            NO_PAGE,
        ),
        (_, None) => (bare("Page", "helmsmith://app/index.html"), None, NO_PAGE),
    };
    let built = file.is_none_or(|file| first.root.join(file).is_file());
    let page = cx.new(|cx| {
        if built {
            PagePanel::built(first, window, cx)
        } else {
            PagePanel::saying("Page", missing, window, cx)
        }
    });
    let other = cx.new(|cx| match mode {
        Mode::Pages | Mode::Document | Mode::Flow => {
            PagePanel::new(bare("Other", "helmsmith://app/other.html"), window, cx)
        }
        Mode::Above => PagePanel::saying("Other", "W1 shows one page at a time.", window, cx),
    });
    (page, other)
}

impl Render for Proof {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .size_full()
            .items_start()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.column(cx))
            .child(div().flex_1().min_w_0().h_full().child(self.dock.clone()))
    }
}
