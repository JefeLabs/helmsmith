//! Helpers shared by the headless shell tests (`shell_ui`, `agents_pane`,
//! `status_bar`, `settings_pane`): opening the shell in a test window, test
//! agents, a Workspace of two runtimes, a fake OS appearance, reading the
//! colors the last frame painted, and whether a text is drawn wrapped.

use std::cell::{Cell, RefCell};
use std::fs;
use std::rc::Rc;

use chrono::{DateTime, Utc};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, App, AppContext as _, Background, Bounds, ElementId, Entity, Pixels, Point, Quad,
    Role, ScaledPixels, Subscription, TestAppContext, Window, WindowBounds, WindowHandle,
    WindowOptions,
};
use helmsmith_desktop_app::app::model::ShellModel;
use helmsmith_desktop_app::app::shell::{Shell, ShellOptions};
use helmsmith_desktop_app::app::shell_state::{ConnectionInfoSource, ShellState};
use helmsmith_desktop_app::app::theme_adapter::{
    srgb_to_hsla, AppearanceListener, Region, SystemAppearanceSource,
};
use helmsmith_desktop_app::app::views::settings::TEXT_SIZE_ID;
use helmsmith_desktop_app::app::workspaces::{
    RuntimeId, WorkspaceId, WorkspaceList, WorkspacesStore, WORKSPACES_FILE,
};
use helmsmith_protocol::agent::{Agent, AgentProgram, AgentState, Isolation};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::palette::AgentColor;
use helmsmith_theme::native::NativeTheme;
use helmsmith_theme::regions::Part;
use helmsmith_theme::state::{AppearanceSettings, ThemeController, ThemeState};
use helmsmith_theme::tokens::{Appearance, ThemeSet};
use serde_json::json;

/// The Smith theme `appearance` resolves to.
pub fn theme_state(appearance: Appearance) -> ThemeState {
    ThemeController::new(
        ThemeSet::embedded().clone(),
        AppearanceSettings::default(),
        appearance,
    )
    .state()
}

pub fn agent(name: &str) -> Agent {
    let at: DateTime<Utc> = "2026-11-24T09:00:00Z".parse().unwrap();
    Agent {
        id: AgentId::new(),
        name: name.into(),
        color: AgentColor {
            l: 0.5,
            c: 0.2,
            h: 100.0,
        },
        repo_id: RepoId::new(),
        worktree_path: "/tmp/wt".into(),
        branch: Some(format!("agent/{name}")),
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: at,
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
        delivery: None,
        sandbox: None,
        model: None,
        effort: None,
        work_session_id: None,
        working_copies: Vec::new(),
        has_set: false,
        in_cli: None,
        role: None,
    }
}

/// The daemon port the fake connection seam answers.
pub const TEST_PORT: u16 = 4321;
/// The daemon token the fake connection seam answers.
pub const TEST_TOKEN: &str = "test-token-not-a-real-one";

/// A connection seam (`ShellOptions::connection_info`) answering
/// [`TEST_PORT`] and [`TEST_TOKEN`], as a connected link would, so tabs open
/// without a daemon.
pub fn fake_connection() -> ConnectionInfoSource {
    Rc::new(|| Some((TEST_PORT, TEST_TOKEN.into())))
}

/// Opens the shell, offline (no daemon link, no layout file), in a
/// 1200x800 window.
pub fn open_shell(
    cx: &mut TestAppContext,
    model: ShellModel,
) -> (WindowHandle<Root>, Entity<Shell>) {
    open_shell_options(
        cx,
        ShellOptions {
            model,
            ..Default::default()
        },
        (1200., 800.),
    )
}

type SharedListener = Rc<RefCell<AppearanceListener>>;

/// The OS appearance as a test sets it: [`FakeAppearance::set`] calls every
/// listener the shell registered, as the OS would.
pub struct FakeAppearance {
    current: Cell<Appearance>,
    next_id: Cell<usize>,
    listeners: Rc<RefCell<Vec<(usize, SharedListener)>>>,
}

impl FakeAppearance {
    pub fn new(appearance: Appearance) -> Rc<Self> {
        Rc::new(Self {
            current: Cell::new(appearance),
            next_id: Cell::new(0),
            listeners: Rc::default(),
        })
    }

    /// Flips the OS appearance (listeners run even when it is unchanged, as
    /// the OS may report a change of another kind).
    pub fn set(&self, appearance: Appearance, cx: &mut App) {
        self.current.set(appearance);
        let listeners: Vec<_> = self
            .listeners
            .borrow()
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect();
        for listener in listeners {
            (listener.borrow_mut())(appearance, cx);
        }
    }

    /// How many listeners are registered (dropped subscriptions are gone).
    pub fn listener_count(&self) -> usize {
        self.listeners.borrow().len()
    }
}

impl SystemAppearanceSource for FakeAppearance {
    fn current(&self, _: &App) -> Appearance {
        self.current.get()
    }

    fn observe(&self, _: &Window, listener: AppearanceListener) -> Subscription {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.listeners
            .borrow_mut()
            .push((id, Rc::new(RefCell::new(listener))));
        let listeners = self.listeners.clone();
        Subscription::new(move || listeners.borrow_mut().retain(|(other, _)| *other != id))
    }
}

/// Opens the shell from `options`. Unless `options` brings its own, the OS
/// appearance is a fake set to dark, so the default "System" theme is the
/// dark Smith theme, and the features registered are the app's.
pub fn open_shell_options(
    cx: &mut TestAppContext,
    options: impl Into<ShellOptions>,
    (width, height): (f32, f32),
) -> (WindowHandle<Root>, Entity<Shell>) {
    let mut options: ShellOptions = options.into();
    if options.system_appearance.is_none() {
        options.system_appearance = Some(FakeAppearance::new(Appearance::Dark));
    }
    if options.features.is_none() {
        options.features = Some(helmsmith_desktop_app::FEATURES);
    }
    cx.update(|cx| {
        gpui_kit::init(cx);
        helmsmith_desktop_app::init(cx);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(width), px(height)),
        };
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let (window, shell) = gpui_kit::open_window(window_options, cx, |window, cx| {
            cx.new(|cx| Shell::new(options, window, cx))
        })
        .expect("open the shell window");
        (window.downcast::<Root>().expect("Base Root"), shell)
    })
}

/// The topmost quad painted over `at` in the last frame.
pub fn quad_at(window: &gpui_kit::Window, at: Point<Pixels>) -> Quad {
    let scale = window.scale_factor();
    let (x, y) = (f32::from(at.x) * scale, f32::from(at.y) * scale);
    window
        .painted_quads()
        .into_iter()
        // Borders are painted as full-size quads masked to their edge.
        .filter(|quad| holds(quad.bounds, x, y) && holds(quad.content_mask.bounds, x, y))
        .max_by_key(|quad| quad.order)
        .expect("a quad is painted there")
}

/// The color of the topmost quad painted over `at`, in the last frame.
pub fn painted_at(window: &gpui_kit::Window, at: Point<Pixels>) -> Background {
    quad_at(window, at).background
}

/// What the topmost quad that paints over `at` paints there, in the last
/// frame: its border colour where `at` lies within its border's width of an
/// edge, else its background. A rounded quad with a border is painted as
/// strips, each the whole quad masked to its strip, so a strip is read only
/// where its border is; a quad that paints nothing at `at` (the inside of a
/// transparent outline, such as a ring's hole or a marker's border over its
/// status dot) is looked through.
///
/// It has two limits. A border is read as a straight band of its width, so
/// corner radii are ignored: read a rounded quad only on its axes or inside
/// its interior. And it reads quads only: a path, such as a status dot drawn
/// in a shape other than the circle, is not seen and is looked through.
pub fn paint_at(window: &gpui_kit::Window, at: Point<Pixels>) -> Background {
    let scale = window.scale_factor();
    let (x, y) = (f32::from(at.x) * scale, f32::from(at.y) * scale);
    window
        .painted_quads()
        .into_iter()
        .filter(|quad| holds(quad.bounds, x, y) && holds(quad.content_mask.bounds, x, y))
        .filter_map(|quad| {
            let (b, widths) = (quad.bounds, quad.border_widths);
            let on_border = x < b.origin.x.0 + widths.left.0
                || x >= b.origin.x.0 + b.size.width.0 - widths.right.0
                || y < b.origin.y.0 + widths.top.0
                || y >= b.origin.y.0 + b.size.height.0 - widths.bottom.0;
            let paint = if on_border && !quad.border_color.is_transparent() {
                Background::from(quad.border_color)
            } else if !quad.background.is_transparent() {
                quad.background
            } else {
                return None;
            };
            Some((quad.order, paint))
        })
        .max_by_key(|(order, _)| *order)
        .map(|(_, paint)| paint)
        .unwrap_or_else(|| panic!("nothing is painted at {at:?}"))
}

/// Whether `bounds` holds the point (`x`, `y`), in scaled pixels.
fn holds(bounds: Bounds<ScaledPixels>, x: f32, y: f32) -> bool {
    x >= bounds.origin.x.0
        && x < bounds.origin.x.0 + bounds.size.width.0
        && y >= bounds.origin.y.0
        && y < bounds.origin.y.0 + bounds.size.height.0
}

/// A quarter of `dot`'s height below its centre: painted in every fill but
/// Ring.
pub fn below_centre(dot: Bounds<Pixels>) -> Point<Pixels> {
    let centre = dot.center();
    Point {
        x: centre.x,
        y: centre.y + dot.size.height * 0.25,
    }
}

/// The Settings text size presets as a fresh frame draws them, in reading
/// order: each one's name and whether it is checked.
pub fn presets(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, bool)> {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window
            .within(TEXT_SIZE_ID)
            .find_all_by_role(Role::RadioButton)
            .into_iter()
            .map(|radio| {
                (
                    radio.label().unwrap_or_default().to_owned(),
                    radio.checked() == Some(true),
                )
            })
            .collect()
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"))
}

/// The four text size presets with only `label` checked (none for `None`).
pub fn only(label: Option<&str>) -> Vec<(String, bool)> {
    ["Small", "Default", "Large", "Larger"]
        .map(|preset| (preset.to_owned(), Some(preset) == label))
        .into()
}

/// What a fresh frame paints at the centre of the element `id`: for a rail
/// button, its fill (its icon is no quad).
pub fn painted_at_centre_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Background {
    let id = id.into();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let centre = window.find(id).bounds().center();
        painted_at(window, centre)
    })
    .unwrap_or_else(|e| panic!("draw the shell: {e}"))
}

/// The Selected tile part of the theme the shell applied, as a fill.
pub fn applied_selected_tile(cx: &mut TestAppContext, shell: &Entity<Shell>) -> Background {
    let tile = shell.read_with(cx, |shell, cx| {
        shell
            .state()
            .read(cx)
            .native_theme()
            .and_then(|native| native.regions.get(Part::RailSelectedTile))
    });
    let Some(tile) = tile else {
        panic!("the applied theme has a Selected tile");
    };
    srgb_to_hsla(tile).into()
}

pub fn token_background(native: &NativeTheme, token: &str) -> Background {
    srgb_to_hsla(native.colors[token]).into()
}

/// The surface `region` painted before each part of the window had a color
/// of its own, its token named here rather than read through the mapping.
pub fn todays_surface(native: &NativeTheme, region: Region) -> Background {
    let token = match region {
        Region::Center => "center-pane",
        Region::LeftPane | Region::RightPane | Region::Settings => "card",
        Region::TitleBar | Region::Rail | Region::TabStrip | Region::BottomBar => "card-2",
    };
    token_background(native, token)
}

/// The dark Smith theme the tests open the shell in.
pub fn dark_native() -> NativeTheme {
    ThemeSet::embedded()
        .native(&theme_state(Appearance::Dark).theme)
        .unwrap()
        .unwrap()
}

/// Studio's id in [`studio_of_two`].
const STUDIO_ID: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
/// build box's runtime id in [`studio_of_two`].
const BUILD_BOX_ID: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";

/// Studio, loaded from a scratch file as workspace_runtimes.rs's `load` does:
/// this computer, then "build box" (ssh, build@box.example), neither with a
/// shape, so the circle and the triangle. It is the list, Studio's id, then
/// this computer's runtime id and build box's.
pub fn studio_of_two() -> (WorkspaceList, WorkspaceId, RuntimeId, RuntimeId) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch app home: {e}"));
    let build_box = json!({"id": BUILD_BOX_ID, "name": "build box", "kind": "ssh",
        "destination": "build@box.example", "port": null, "home": "~/.helmsmith/runtime",
        "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
        "https_address": null});
    let file = json!({"version": 1, "last_opened": null, "workspaces": [
        {"id": STUDIO_ID, "name": "Studio", "runtime": {"kind": "local"},
            "more_runtimes": [build_box]},
    ]});
    fs::write(home.path().join(WORKSPACES_FILE), file.to_string())
        .unwrap_or_else(|e| panic!("write the list: {e}"));
    let loaded = WorkspacesStore::new(home.path()).load();
    assert_eq!(loaded.notice, None, "the list is read");
    let studio =
        WorkspaceId::parse(STUDIO_ID).unwrap_or_else(|| panic!("{STUDIO_ID} is a Workspace id"));
    let build_box =
        RuntimeId::parse(BUILD_BOX_ID).unwrap_or_else(|| panic!("{BUILD_BOX_ID} is a runtime id"));
    let here = RuntimeId::of_workspace(&studio);
    (loaded.list, studio, here, build_box)
}

/// Makes Workspace `workspace` of `list` the shell's open one, shown at its
/// runtime `shown`, as the root does when it opens or switches; no frame is
/// drawn.
pub fn show_runtime(
    cx: &mut TestAppContext,
    state: &Entity<ShellState>,
    list: &WorkspaceList,
    workspace: &WorkspaceId,
    shown: &RuntimeId,
) {
    let workspace = list
        .get(workspace)
        .cloned()
        .unwrap_or_else(|| panic!("the list holds Workspace {}", workspace.as_str()));
    let meta = state.read_with(cx, |state, _| state.services().meta.clone());
    meta.update(cx, |meta, cx| meta.set_workspace(workspace, shown, cx));
}

/// A row of Changes is tall and its pane is low: this scrolls the list of
/// rows down by 500 px (it stops at the end), so a row below the first is
/// drawn and can be clicked. Renders a frame before and leaves the next
/// frame to the caller.
pub fn scroll_changes_to_a_row(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.scroll(
            "changes-rows",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-500.))),
            cx,
        );
    })
    .unwrap();
}

/// That a text `needed` wide, drawn in `painted`, needs two lines or more at that width, and is
/// drawn on as many: `painted` is a whole number of lines of `line` tall (within `px(0.5)`), and
/// no fewer than the text needs. `what` names it in the messages.
pub fn assert_wraps(needed: Pixels, painted: Bounds<Pixels>, line: Pixels, what: &str) {
    let lines = ((needed - px(0.5)) / painted.size.width).ceil().max(1.);
    assert!(
        lines >= 2.,
        "the {what} needs {lines} lines ({needed:?} in {painted:?}): it does not test a wrap"
    );
    let drawn = (painted.size.height / line).round();
    assert!(
        (painted.size.height - line * drawn).abs() <= px(0.5),
        "the {what}'s box is not a whole number of lines of {line:?}: {painted:?}"
    );
    assert!(
        drawn >= lines,
        "the {what} needs {lines} lines of {line:?} ({needed:?} in {painted:?}) and is drawn on \
         {drawn}: it is cut, not wrapped"
    );
}

/// For a test whose shell has a link with a thread of its own: the thread
/// hands the shell's task its actions (a failed start, a connection) from
/// outside the test's scheduler, at a time of its own, which GPUI would
/// otherwise report as a test that is not deterministic.
pub fn allow_link_threads(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
}
