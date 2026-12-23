//! The main window's shell, under its root view
//! ([`AppRoot`](crate::app_root::AppRoot)).
//!
//! Layout, top to bottom: the title bar, the main row, and the status bar
//! ([`status_bar`](crate::views::status_bar)) across the full width. The main
//! row, left to right: the left pane, a gpui-component
//! [`DockArea`] (the center and the right dock; no left or bottom dock) over
//! the bottom pane, and the icon rail at the far right edge. The center panel
//! ([`CenterPanel`]) stacks the connection banner, the tab strip and the
//! content area the web engine will cover.
//!
//! The left pane is never hidden. It is expanded (resizable from its trailing
//! edge) or compact (a fixed
//! [`COMPACT_LEFT_PANE_WIDTH`](crate::layout_store::COMPACT_LEFT_PANE_WIDTH) strip). It is the
//! shell's own flex child rather than a dock: gpui-base floors every dock at
//! 100 px (`Dock::set_size`), its skin always draws a resize handle, and a
//! dock can be closed, so a dock cannot express a fixed narrow strip that
//! never hides. The right pane is a dock and hides as before.
//!
//! The rail's entries share the right dock: each entry's pane is a panel of
//! the dock's one tab group, and only the entry the state holds
//! ([`ShellState::right_entry`]) answers `visible`, so one pane is drawn and
//! the group draws no tab bar. [`Shell::show_rail_entry`] switches it.
//!
//! A plugin's tools follow the entries on the rail ([`Shell::select_tool`]).
//! A right-placed tool shows in the same group, in the `Tool` panel, which
//! answers `visible` in the entries' place while the state's
//! [`ShellState::right_view`] is that tool. A bottom-placed tool shows in
//! the bottom pane ([`bottom_pane`](crate::views::bottom_pane)), the shell's
//! own flex child below the dock area, so it runs under the center and the
//! right dock between the left pane and the rail: gpui-base draws a dock
//! area's bottom dock inside the center's column instead. Its open state and
//! height go in the layout file, as the left pane's do; its tool goes in the
//! Workspace's `app-state.json`. A row selected in a tool's table shows its
//! record in the same group too, in the `Record` panel
//! ([`ShellEvent::ShowRecord`]), while the right view is the record.
//!
//! State lives in a separate [`ShellState`] entity, which the panes observe,
//! so no view holds a handle back to its owner.
//!
//! While a screenshot is annotated, the annotator Feedback opens
//! ([`ShellRequest::OpenOverlay`]) covers the whole window (title bar,
//! panes, dock and rail) as the root's last child. When it closes, the
//! Feedback pane is shown.
//!
//! The center tabs go to a [`CenterTabHost`] ([`ShellOptions::tab_host`],
//! [`PlaceholderHost`] by default). In the app the root view owns the web
//! engine ([`Engine`](crate::engine::Engine)), which outlives the shell: the
//! shell's host is its [`ShellTabs`](crate::engine::ShellTabs) on that
//! engine, whose attach answers the engine's one attach and whose shutdown
//! ([`Shell::shut_down`]) closes only this shell's tabs. A shell built alone
//! (the tests) owns its host and shuts it down. The state feeds the host the
//! center's rectangle and every theme change itself; the shell shows a
//! notification when a tab does not open ([`ShellEvent::TabOpenFailed`]).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::HandleEdge;
use gpui_kit::component::dock::{
    panel_handle, DockArea, DockAreaState, DockEvent, DockLayout, DockPlacement, DockSkin,
    DockToggleEvent, NodeId, PaneRef, PaneTree, PanelId,
};
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::component::{h_flex, resize_handle, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AnyEntity, AnyView, App, AppContext as _, Axis, Context, DragMoveEvent,
    Empty, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyBinding, Menu, MenuItem,
    MouseButton, OsAction, ParentElement as _, Pixels, Render, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, TestSupportExt as _, WeakEntity, WeakFocusHandle, Window,
};
use helmsmith_center_host::{CenterTabHost, TabId};
use helmsmith_protocol::terminal::{TerminalKind, MAX_TERMINALS_PER_AGENT};
use helmsmith_theme::native::NativeTheme;
use helmsmith_theme::tokens::ThemeSet;

use crate::app_root::Features;
use crate::app_state::AppStateStore;
use crate::appearance::AppearanceRuntime;
use crate::desktop_model::rail::AgentTool;
use crate::engine::{Engine, OcclusionGuard, OverlayLayer};
use crate::layout_store::{
    bottom_pane_extent, fitted_right_width, left_pane_extent, saved_bottom_pane, saved_dock,
    saved_left_pane, saved_window, status_bar_height, title_bar_height, with_bottom_pane,
    with_left_pane, with_right_preferred, BottomPaneLayout, LayoutStore, LeftPaneLayout,
    SavedWindow, DEFAULT_RIGHT_DOCK_SIZE, LAYOUT_FILE_NAME, LAYOUT_VERSION, MIN_BOTTOM_PANE_HEIGHT,
    MIN_DOCK_SIZE, WINDOW_FILE_NAME,
};
use crate::left_menu_state::{waiting_on_you, MenuTab};
use crate::link::{DaemonLink, LinkConfig};
use crate::model::{Action, CenterTab, ShellModel};
use crate::notifier::Notifier;
use crate::persistence::PersistenceWorker;
use crate::registry::{
    BottomView, CloseBottom, DockPane, FullViewPane, MakeOverlay, Overlay, OwnButton, PaneId,
    Registry, ShellHandle, ShellParts, ShellRequest, SlotFillers, ToolPlace, WatchId,
};
use crate::settings::AppSettingsStore;
use crate::shell_state::Given;
use crate::shell_state::{
    ChromeEvent, Clock, ConnectionInfoSource, IsolationChosen, LinkFailureSource, RightView,
    ShellDispatcher, ShellServices, ShellState, SkillPacksChosen, SkillPacksElsewhere, TabsEvent,
};
use crate::tabs::{PlaceholderHost, DEFAULT_PAGE_ORIGIN};
use crate::theme_adapter::{region_paint, OsAppearance, Region, SystemAppearanceSource};
use crate::update::{NoUpdater, Updater};
use crate::view_models::{update_button, LeftPaneMode};
use crate::views::bottom_pane::{bottom_pane, BottomPane, BottomPaneEvent, BottomPaneResize};
use crate::views::center::{connection_banner, notify_tab_failure, CenterPanel};
use crate::views::dock_skin::{unpainted_handle, ShellDockSkin, SurfaceOf};
use crate::views::full_view_frame::{FrameParts, FullViewFrame};
pub use crate::views::full_view_frame::{NextItem, PreviousItem};
use crate::views::full_views::{full_view_buttons, FullViewButton, OnFullView};
use crate::views::left_menu::{
    left_menu_foot, left_menu_handle, left_menu_tabs, ChooseTab, MenuAction,
};
use crate::views::rail::{rail, AgentToolButton, RailEntries, RailEntry, RAIL_WIDTH};
use crate::views::settings::SettingsPane;
use crate::views::status_bar::status_bar;
use crate::views::tabs_area::LAYOUT_SAVE_DELAY;
use crate::views::title_bar::title_bar;
use crate::views::title_bar::WINDOW_TITLE;

gpui_kit::actions!(
    helmsmith_shell,
    [
        /// Switch the left (agents) pane between expanded and compact.
        ToggleAgentsPane,
        /// Hide the left menu, or show it again as it was.
        ToggleLeftMenu,
        /// Show the left menu's Agents tab.
        ShowAgentsTab,
        /// Show the left menu's Configs tab: the full views.
        ShowConfigsTab,
        /// Show the Settings view in the right dock (opening the dock, or
        /// switching it from the pane it shows), or close the dock when
        /// Settings is on screen.
        ToggleSettingsPane,
        /// Show the Feedback view in the right dock (opening the dock, or
        /// switching it from the pane it shows), or close the dock when
        /// Feedback is on screen.
        ToggleFeedbackPane,
        /// Show the Intents view in the right dock (opening the dock, or
        /// switching it from the pane it shows), or close the dock when
        /// Intents is on screen.
        ToggleIntentsPane,
        /// Close the active center tab (nothing without one; the window
        /// stays open).
        CloseActiveTab,
        /// Activate the center tab after the active one (the first after
        /// the last).
        NextTab,
        /// Activate the center tab before the active one (the last before
        /// the first).
        PreviousTab,
        /// Quit the app the way closing its window does: the layout is
        /// saved and the tab host shut down; the daemon keeps running.
        Quit,
        /// Show Settings, Sign-ins, expanded, closing the Workspaces page
        /// when it shows: where each kept sign-in is moved.
        ShowSignIns,
        /// Make the text one 5% step larger (nothing at the largest size).
        LargerText,
        /// Make the text one 5% step smaller (nothing at the smallest
        /// size).
        SmallerText,
        /// Return the text to the theme set's default size (nothing when it
        /// is at that size).
        ActualTextSize,
        /// Zoom the active tab to fill the window: the agents pane, the
        /// other groups, the right dock, the bottom pane and the rail are
        /// not drawn. Again, the layout comes back as it was.
        ToggleZoomTab,
        /// End a zoom (Escape); with none, the key goes on to what else
        /// takes it.
        UnzoomTab,
    ]
);

/// Key context of the shell, for its key bindings.
pub const KEY_CONTEXT: &str = "HelmsmithShell";
pub use crate::views::settings::SETTINGS_PANEL;
/// The Feedback pane's persisted panel name. Never change it once shipped.
pub const FEEDBACK_PANEL: &str = "Feedback";
/// The Intents pane's persisted panel name. Never change it once shipped.
pub const INTENTS_PANEL: &str = "Intents";
/// The persisted name of the right dock's panel of right-placed tools.
/// Never change it once shipped.
pub const TOOL_PANEL: &str = "Tool";
/// The persisted name of the right dock's panel of the selected record's
/// detail. Never change it once shipped.
pub const RECORD_PANEL: &str = "Record";
/// The persisted name of the active agent's Intent panel. Never change it
/// once shipped.
pub const AGENT_INTENT_PANEL: &str = "Intent";
/// The persisted name of the active agent's Files panel. Never change it
/// once shipped.
pub const FILES_PANEL: &str = "Files";
/// The persisted name of the active agent's Changed files panel. Never
/// change it once shipped.
pub const CHANGED_FILES_PANEL: &str = "Changed files";
/// Element id of the left pane's frame.
pub const LEFT_PANE_ID: &str = "left-pane";
/// Element id of the left pane's resize handle (expanded only).
pub const LEFT_PANE_RESIZE_ID: &str = "left-pane-resize";

const DOCK_AREA_ID: &str = "helmsmith-shell";

/// Registers the shell's key bindings and the app-wide [`Quit`]:
/// - `cmd-q` quits (anywhere, also with no window focused);
/// - `cmd-b` switches the agents pane between expanded and compact,
///   `cmd-alt-b`, `cmd-alt-f` and `cmd-alt-i` show the Settings, the Feedback
///   and the Intents pane, or hide the right dock when that pane is already
///   on screen (as the rail does);
/// - `cmd-w` closes the active tab, `ctrl-tab` and `ctrl-shift-tab` cycle
///   the tabs in the order they are drawn;
/// - `cmd-shift-enter` zooms the active tab to fill the window, and again
///   restores the layout; Escape restores it too, except in a terminal or a
///   chat's composer, which keep Escape;
/// - `cmd-+` (also `cmd-=`, the same key without Shift), `cmd--` and
///   `cmd-0` make the text larger, smaller and its default size, bound
///   without a context so they act wherever the focus is in the window, a
///   text field and the start page too (the root view takes them there),
///   except over a sheet or a dialog (`cmd-+` first: the menu shows an
///   action's first binding);
///
/// and the features' own come after, through [`Features::init`], which the
/// app calls right after this. (v1 is
/// macOS only. `KeyBinding::new` does not resolve the portable `secondary-`
/// modifier and panics on it.) The menu bar ([`app_menus`]) shows these
/// keys as its items' key equivalents.
///
/// Call it after `gpui_kit::init`. In debug builds gpui-component binds
/// `cmd-alt-i` without a context to its inspector. GPUI ranks a binding
/// without a context as deep as the focus goes, above the shell's context
/// whenever a view with its own context (the agents pane, a text field) has
/// the focus, and between equal ranks the later binding wins. So
/// `cmd-alt-i` is bound without a context too, after the inspector's; its
/// handler is on the shell, so it acts only while the focus is in the shell.
pub fn init(cx: &mut App) {
    let quit_key = if cfg!(target_os = "macos") {
        "cmd-q"
    } else if cfg!(target_os = "windows") {
        "alt-f4"
    } else {
        "ctrl-q"
    };
    let toggle_agents_key = if cfg!(target_os = "macos") {
        "cmd-b"
    } else {
        "ctrl-b"
    };
    let toggle_settings_key = if cfg!(target_os = "macos") {
        "cmd-alt-b"
    } else {
        "ctrl-alt-b"
    };
    let toggle_feedback_key = if cfg!(target_os = "macos") {
        "cmd-alt-f"
    } else {
        "ctrl-alt-f"
    };
    let toggle_intents_key = if cfg!(target_os = "macos") {
        "cmd-alt-i"
    } else {
        "ctrl-alt-i"
    };
    let toggle_menu_key = if cfg!(target_os = "macos") {
        "cmd-\\"
    } else {
        "ctrl-\\"
    };
    let [agents_tab_key, configs_tab_key] = if cfg!(target_os = "macos") {
        ["cmd-1", "cmd-2"]
    } else {
        ["ctrl-1", "ctrl-2"]
    };
    let close_tab_key = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    let zoom_key = if cfg!(target_os = "macos") {
        "cmd-shift-enter"
    } else {
        "ctrl-shift-enter"
    };
    let [larger_key, larger_unshifted_key, smaller_key, actual_size_key] =
        if cfg!(target_os = "macos") {
            ["cmd-+", "cmd-=", "cmd--", "cmd-0"]
        } else {
            ["ctrl-+", "ctrl-=", "ctrl--", "ctrl-0"]
        };
    cx.bind_keys([
        KeyBinding::new(quit_key, Quit, None),
        KeyBinding::new(toggle_agents_key, ToggleAgentsPane, Some(KEY_CONTEXT)),
        KeyBinding::new(toggle_menu_key, ToggleLeftMenu, Some(KEY_CONTEXT)),
        KeyBinding::new(agents_tab_key, ShowAgentsTab, Some(KEY_CONTEXT)),
        KeyBinding::new(configs_tab_key, ShowConfigsTab, Some(KEY_CONTEXT)),
        KeyBinding::new(toggle_settings_key, ToggleSettingsPane, Some(KEY_CONTEXT)),
        KeyBinding::new(toggle_feedback_key, ToggleFeedbackPane, Some(KEY_CONTEXT)),
        KeyBinding::new(toggle_intents_key, ToggleIntentsPane, None),
        KeyBinding::new(close_tab_key, CloseActiveTab, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-tab", NextTab, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, Some(KEY_CONTEXT)),
        KeyBinding::new(larger_key, LargerText, None),
        KeyBinding::new(larger_unshifted_key, LargerText, None),
        KeyBinding::new(smaller_key, SmallerText, None),
        KeyBinding::new(actual_size_key, ActualTextSize, None),
        KeyBinding::new(zoom_key, ToggleZoomTab, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", UnzoomTab, Some(KEY_CONTEXT)),
    ]);
    cx.bind_keys(crate::views::full_view_frame::key_bindings());
    cx.on_action(quit);
}

/// The first tab group of `tree`, depth first: the center's one group.
fn first_group_of(tree: &PaneTree) -> Option<NodeId> {
    let mut first = None;
    tree.root().walk(&mut |node| {
        if first.is_none() && matches!(node.kind(), PaneRef::Tabs { .. }) {
            first = Some(node.id());
        }
    });
    first
}

/// A press or the keyboard going into a page is seen by the page alone: the tab host tells
/// it, and the shell makes that page's tab the active one ([`Shell::page_activated`]). Told
/// through a channel, so the host's hook holds no shell; the task ends with the shell.
fn follow_page_activations(services: &ShellServices, cx: &mut Context<Shell>) {
    let (activated, mut pages) = futures::channel::mpsc::unbounded();
    services.tabs.update(cx, |tabs, _| {
        tabs.on_page_activated(Box::new(move |id| {
            let _ = activated.unbounded_send(id);
        }));
    });
    cx.spawn(async move |this, cx| {
        while let Some(id) = futures::StreamExt::next(&mut pages).await {
            if this
                .update(cx, |shell, cx| shell.page_activated(id, cx))
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

/// The macOS menu bar: the app menu ("Workspaces…", the start page, which
/// the root view handles; then "Quit Helmsmith"), View (the pane toggles,
/// then, after a separator, the text size) and Window (Close Tab, enabled
/// only while a tab is active: the shell handles [`CloseActiveTab`] only
/// then; and Zoom Tab). Set once with `App::set_menus`; each item shows its
/// key binding.
pub fn app_menus() -> Vec<Menu> {
    vec![
        Menu::new(WINDOW_TITLE).items([
            MenuItem::action("Workspaces…", crate::app_root::ShowWorkspaces),
            MenuItem::separator(),
            MenuItem::action(format!("Quit {}", WINDOW_TITLE), Quit),
        ]),
        // The text commands, for a page or a field with the keyboard.
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Toggle Agents Pane", ToggleAgentsPane),
            MenuItem::action("Toggle Left Menu", ToggleLeftMenu),
            MenuItem::action("Next Item", NextItem),
            MenuItem::action("Previous Item", PreviousItem),
            MenuItem::action("Toggle Settings", ToggleSettingsPane),
            MenuItem::action("Toggle Feedback", ToggleFeedbackPane),
            MenuItem::action("Toggle Intents", ToggleIntentsPane),
            MenuItem::separator(),
            MenuItem::action("Larger Text", LargerText),
            MenuItem::action("Smaller Text", SmallerText),
            MenuItem::action("Actual Size", ActualTextSize),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Close Tab", CloseActiveTab),
            MenuItem::action("Zoom Tab", ToggleZoomTab),
        ]),
    ]
}

/// [`Quit`]: closes every window first, after the action that asked (which
/// may run inside a window), so each shell takes the same path as a closed
/// window (saves its layout, shuts its tab host down), then quits. The
/// daemon link is dropped with the shell, which never stops the daemon.
fn quit(_: &Quit, cx: &mut App) {
    tracing::info!("quit requested");
    quit_app(cx);
}

/// What [`Quit`] does; the termination signals take the same path.
pub(crate) fn quit_app(cx: &mut App) {
    cx.defer(|cx| {
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        cx.quit();
    });
}

/// Builds the center tabs' web engine. It runs once, in [`Shell::new`] or,
/// for the app's engine, in [`AppRoot::new`](crate::app_root::AppRoot::new),
/// after the GPUI app exists (an engine such as CEF must be created then).
pub type TabHostFactory = Box<dyn FnOnce(&mut App) -> Box<dyn CenterTabHost>>;

/// How to build a [`Shell`]. The default is an empty, offline shell.
#[derive(Default)]
pub struct ShellOptions {
    /// The starting model (empty in the app; tests pre-fill it).
    pub model: ShellModel,
    /// Actions applied after the starting model, before any view is made
    /// (none in the app; tests pre-fill the features' state with them).
    pub actions: Vec<Action>,
    /// Starts a [`DaemonLink`] with this configuration; `None` runs offline.
    pub link: Option<LinkConfig>,
    /// Where the dock layout and window bounds persist; `None` keeps them
    /// in memory only.
    pub layout: Option<LayoutStore>,
    /// Where the appearance settings persist (`app-settings.json`); `None`
    /// starts from the defaults and keeps changes in memory only.
    pub settings: Option<AppSettingsStore>,
    /// Where the OS light/dark appearance comes from; `None` is the real one
    /// ([`OsAppearance`]). Headless tests inject a fake they can flip.
    pub system_appearance: Option<Rc<dyn SystemAppearanceSource>>,
    /// The design tokens the themes come from; `None` is the embedded set
    /// ([`ThemeSet::embedded`]). Tests pass a set with distinct tokens.
    pub theme_set: Option<&'static ThemeSet>,
    /// Where the app remembers small state such as the last repository
    /// chosen (`app-state.json`); `None` keeps it in memory only.
    pub app_state: Option<AppStateStore>,
    /// How long a command may go unanswered; `None` is
    /// [`DEFAULT_COMMAND_TIMEOUT`](crate::shell_state::DEFAULT_COMMAND_TIMEOUT).
    pub command_timeout: Option<Duration>,
    /// Detects and installs updates; `None` is [`NoUpdater`](crate::update::NoUpdater),
    /// which never finds one.
    pub updater: Option<Rc<dyn Updater>>,
    /// How long an `Info` status message stays; `None` is
    /// [`DEFAULT_INFO_STATUS_DURATION`](crate::shell_state::DEFAULT_INFO_STATUS_DURATION).
    pub info_status_duration: Option<Duration>,
    /// Builds the web engine that draws the center tabs (once, while the
    /// shell is built); `None` is [`PlaceholderHost`], which draws nothing
    /// and logs. Tests inject a recording host (through
    /// [`SharedHost`](crate::tabs::SharedHost) to keep a handle on it).
    /// Under the root view it is the shell's host on the window's engine
    /// ([`Engine::shell_host`](crate::engine::Engine::shell_host)).
    pub tab_host: Option<TabHostFactory>,
    /// Where chat pages load from; `None` is [`DEFAULT_PAGE_ORIGIN`]. The app
    /// passes `HELMSMITH_WEB_ORIGIN` when set, in debug builds only (see
    /// [`page_origin_from`](crate::tabs::page_origin_from)). An invalid one
    /// is an Error status at startup and fails every open.
    pub page_origin: Option<String>,
    /// Answers the daemon's port and token for new tabs; `None` asks the
    /// daemon link (and, offline, there is none). Headless tests inject a
    /// fake.
    pub connection_info: Option<ConnectionInfoSource>,
    /// Answers the link's last connect error (the banner's and the status
    /// bar's wording); `None` asks the daemon link. Headless tests inject a
    /// fake.
    pub link_failure: Option<LinkFailureSource>,
    /// Where a raised alert is also told outside the app; `None` tells no
    /// one (the status bar still says it). Only the production notifier of
    /// the shell factory reaches the operating system; tests bring a fake.
    pub notifier: Option<Rc<dyn Notifier>>,
    /// The clock the views read ([`ShellState::now`]); `None` is the local
    /// clock. Headless tests inject a fixed one.
    pub clock: Option<Clock>,
    /// The open Workspace's name; `None` is
    /// [`BUILT_IN_NAME`](crate::workspaces::BUILT_IN_NAME).
    pub workspace_name: Option<String>,
    /// The open Workspace's runtime is on another machine: Settings reads a
    /// repository's path as one on that machine
    /// ([`ShellState::repo_path_home`]).
    pub workspace_is_remote: bool,
    /// The open runtime's name in a sentence, as its link starts with it
    /// ([`runtime_in_sentence`](crate::workspace_vm::runtime_in_sentence)):
    /// the banner and the status bar say it. `None` is
    /// [`THIS_COMPUTER_IN_SENTENCE`](crate::workspace_vm::THIS_COMPUTER_IN_SENTENCE).
    pub runtime_name: Option<String>,
    /// Shared background coalescing writer; `None` uses synchronous atomic file
    /// writes (standalone test mode).
    pub persistence: Option<Arc<PersistenceWorker>>,
    /// The window's shared web engine, used for annotator occlusion guards.
    pub engine: Option<Engine>,
    /// Called when this shell's Settings sends an Isolation choice; the app
    /// root hands it in so that the isolation kept with this shell's runtime
    /// is forgotten ([`IsolationChosen`]). `None`: nothing is told.
    pub isolation_chosen: Option<IsolationChosen>,
    /// Called when this shell's Settings chooses the skill packs; the app
    /// root hands it in to keep, save and push the list
    /// ([`SkillPacksChosen`]). `None`: nothing is told.
    pub skill_packs_chosen: Option<SkillPacksChosen>,
    /// Reads what Settings say of the Workspace's runtimes not shown
    /// ([`SkillPacksElsewhere`]). `None`: nothing.
    pub skill_packs_elsewhere: Option<SkillPacksElsewhere>,
    /// What the app registers its features with ([`Features`]).
    pub features: Option<Features>,
    /// What the shell is given for its features, by type: the commands that
    /// stand in for the daemon link's (tests bring fakes), and the feedback
    /// draft's directory, capturer, file picker and frame hop.
    pub given: Given,
}

/// The drag payload of the left pane's resize handle; draws nothing.
#[derive(Clone)]
struct LeftPaneResize;

impl Render for LeftPaneResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The bottom pane's Changes view, which the rail's Changes entry opens.
pub const CHANGES_PANE: PaneId = PaneId("changes");
/// The bottom pane's Alerts view, which the rail's Alerts entry opens.
pub const ALERTS_PANE: PaneId = PaneId("alerts");
/// The left pane's view: the Workspace's agents.
pub const AGENTS_PANE: PaneId = PaneId("agents");
/// The right dock's pane of the record a tool's table selected.
pub const RECORD_PANE: PaneId = PaneId("record");
/// The right dock's pane of a right-placed plugin tool.
pub const TOOL_PANE: PaneId = PaneId("tool");
/// The watch of the runs of plugins' actions.
pub const RUNS_WATCH: WatchId = WatchId("runs");
/// The watch of the daemon's monitors and open alerts.
pub const ALERTS_WATCH: WatchId = WatchId("alerts");
/// The watch of each repository's host.
pub const HOSTS_WATCH: WatchId = WatchId("hosts");
/// The watch of the daemon's prompt-based operations.
pub const OPERATIONS_WATCH: WatchId = WatchId("operations");

/// The main window's shell, under its root view.
pub struct Shell {
    state: Entity<ShellState>,
    services: ShellServices,
    /// What the features registered: the rail's entries and Settings'
    /// sections.
    registry: Registry,
    /// The slots' fillers its services draw from, which the shell owns: the
    /// services hold them only weakly.
    _slot_fillers: Rc<SlotFillers>,
    persistence: Option<Arc<PersistenceWorker>>,
    dock: Entity<DockArea>,
    /// Each right-dock rail entry's pane, as a panel of the dock's one tab
    /// group.
    right_panels: Vec<(RailEntry, PanelId)>,
    /// The left pane's content, in either mode: the view registered as
    /// [`AGENTS_PANE`].
    left_pane: Option<AnyView>,
    /// The center panel: the tab strip and the shown tab's chat.
    center: Entity<CenterPanel>,
    /// The Settings pane in the right dock.
    settings: Entity<SettingsPane>,
    /// Drawn above the agents pane: the Workspace card the root gives the
    /// shell ([`Shell::set_workspace_card`]).
    workspace_card: Option<AnyView>,
    /// The right dock's panes the features registered, by their ids: the
    /// intents, the agent's tools and the record.
    dock_panes: Vec<(PaneId, DockPane)>,
    /// The right dock's Tool panel, and its panel in the dock's group.
    tool_panel_id: Option<PanelId>,
    /// The record pane's panel in the dock's group.
    record_panel_id: Option<PanelId>,
    /// The bottom pane's tool views.
    bottom_pane: Entity<BottomPane>,
    /// The features' watches, which read the daemon in the background, by
    /// their ids; the shell keeps them and tells two of them the plugins'
    /// news ([`Registry::tell_news`]).
    watches: Vec<(WatchId, AnyEntity)>,
    /// The views the bottom pane draws in a tool's place: Changes
    /// ([`CHANGES_PANE`]) and Alerts ([`ALERTS_PANE`]).
    bottom_views: Vec<(PaneId, BottomView)>,
    /// This shell, for the saves a click asks for.
    this: WeakEntity<Shell>,
    /// What features draw in place of rail entries' plain buttons, by the
    /// pane the entry opens: the Feedback entry's hold button.
    own_buttons: Vec<(PaneId, OwnButton)>,
    /// The view covering the window (a screenshot being annotated).
    overlay: Option<Overlay>,
    engine: Option<Engine>,
    overlay_occlusion: Option<OcclusionGuard>,
    layout: Option<LayoutStore>,
    /// The right dock's width the user chose (a drag of its handle, or the
    /// saved layout).
    preferred_right: Pixels,
    /// Guard set around programmatic `DockArea::set_dock_size` calls so
    /// `on_dock_notified` distinguishes user drags cleanly.
    applying_layout: bool,
    /// The window's place and size as last observed (not updated while
    /// fullscreen).
    window_place: Option<SavedWindow>,
    /// What this shell last wrote, so an unchanged layout is not rewritten.
    last_saved_layout: Option<DockAreaState>,
    last_saved_window: Option<SavedWindow>,
    pending_save: Option<Task<()>>,
    focus: FocusHandle,
    /// Tracked by the left menu, never a tab stop: whether the keyboard is
    /// somewhere in it.
    left_focus: FocusHandle,
    /// The left menu's "Agents | Configs" switch, one keyboard stop.
    tabs_focus: FocusHandle,
    focus_before_right: Option<WeakFocusHandle>,
    focus_before_bottom: Option<WeakFocusHandle>,
    /// The full views made so far, by their ids: each is made at its first
    /// opening and kept for the shell's life.
    full_panes: Vec<(&'static str, FullViewPane)>,
    /// The frames of the full views made so far that open on cards, by
    /// their ids, beside their panes.
    full_frames: Vec<(&'static str, Entity<FullViewFrame>)>,
    /// The full view open as the shell last saw it, so a view a feature
    /// opens by itself is told from one the shell opened.
    full_seen: Option<&'static str>,
    /// Where the focus was when a full view opened over the center, for
    /// its button and ⌘W to give it back.
    focus_before_full: Option<WeakFocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(options: ShellOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ShellOptions {
            model,
            actions,
            link,
            layout,
            settings,
            system_appearance,
            theme_set,
            app_state,
            command_timeout,
            updater,
            info_status_duration,
            tab_host,
            page_origin,
            connection_info,
            link_failure,
            notifier,
            clock,
            workspace_name,
            workspace_is_remote,
            runtime_name,
            persistence,
            engine,
            isolation_chosen,
            skill_packs_chosen,
            skill_packs_elsewhere,
            features,
            given,
        } = options;
        let features = features.unwrap_or_else(|| {
            tracing::error!("a shell was made with no features to register");
            debug_assert!(false, "a shell was made with no features to register");
            Features::NONE
        });
        let link = link.and_then(|cfg| {
            let cfg = if cfg.reads_nothing_more() {
                cfg.with_reads((features.connect_reads)())
            } else {
                cfg
            };
            DaemonLink::start(cfg)
                .inspect_err(|err| tracing::warn!(kind = ?err.kind(), "cannot start daemon link"))
                .ok()
        });
        let tab_host = match tab_host {
            Some(factory) => factory(cx),
            None => Box::new(PlaceholderHost),
        };

        let saved = layout.as_ref().and_then(LayoutStore::load);
        let saved_right = saved
            .as_ref()
            .and_then(|saved| saved_dock(saved, DockPlacement::Right));
        let left = saved.as_ref().and_then(saved_left_pane).unwrap_or_default();
        let bottom = saved
            .as_ref()
            .and_then(saved_bottom_pane)
            .unwrap_or_default();
        let preferred_right = saved_right.map_or(DEFAULT_RIGHT_DOCK_SIZE, |right| right.size);
        let right_size = fit_right(left, preferred_right, window);
        if saved.is_some() {
            tracing::debug!(
                mode = ?left.mode,
                expanded_width = ?left.expanded_width,
                right = ?saved_right,
                ?right_size,
                ?bottom,
                "restoring the layout"
            );
        }
        let system_appearance = system_appearance.unwrap_or_else(|| Rc::new(OsAppearance));
        let appearance = AppearanceRuntime::new(
            theme_set.unwrap_or_else(ThemeSet::embedded),
            settings,
            system_appearance.current(cx),
        )
        .with_persistence(persistence.clone());
        let state = cx.new(|cx| {
            ShellState::new_with_persistence(
                model,
                actions,
                appearance,
                link,
                left,
                given.clone(),
                app_state,
                persistence.clone(),
                features.states,
                cx,
            )
        });
        let services = state.read(cx).services().clone();
        // The features' actions go to their routes, and the daemon's events
        // to the features' subscribers, from here on; what came before is
        // applied now, before any view is made.
        let mut registry = Registry::default();
        (features.actions)(&mut registry, &services);
        ShellDispatcher::install_routes(
            &services,
            registry.action_routes(),
            registry.event_subscribers().to_vec(),
            registry.action_takers().to_vec(),
            registry.batch_hooks().to_vec(),
            cx,
        );
        services.meta.update(cx, |meta, cx| {
            if let Some(name) = workspace_name {
                meta.set_workspace_name(name, cx);
            }
            meta.set_workspace_is_remote(workspace_is_remote, cx);
            if let Some(name) = runtime_name {
                meta.set_runtime_name(name, cx);
            }
        });
        let clock_compat = clock.clone();
        services.connection.update(cx, |conn, cx| {
            if let Some(timeout) = command_timeout {
                conn.set_command_timeout(timeout);
            }
            if let Some(source) = connection_info {
                conn.set_connection_info(source);
            }
            if let Some(source) = link_failure {
                conn.set_link_failure_source(source, &services, cx);
            }
            if let Some(hook) = isolation_chosen {
                conn.set_isolation_chosen(hook);
            }
            if let Some(hook) = skill_packs_chosen {
                conn.set_skill_packs_chosen(hook);
            }
            if let Some(hook) = skill_packs_elsewhere {
                conn.set_skill_packs_elsewhere(hook);
            }
            if let Some(clock) = clock {
                conn.set_clock(clock);
            }
        });
        state.update(cx, |compat, _| {
            if let Some(timeout) = command_timeout {
                compat.set_command_timeout(timeout);
            }
            if let Some(clock) = clock_compat {
                compat.set_clock(clock);
            }
        });
        services.chrome.update(cx, |chrome, cx| {
            chrome.set_updater(updater.unwrap_or_else(|| Rc::new(NoUpdater)), cx);
            if let Some(duration) = info_status_duration {
                chrome.set_info_status_duration(duration);
            }
            chrome.set_bottom_layout(bottom, cx);
        });
        let theme_state = services.appearance.read(cx).theme_state().clone();
        services.tabs.update(cx, |tabs, cx| {
            tabs.set_tab_host(
                tab_host,
                page_origin.unwrap_or_else(|| DEFAULT_PAGE_ORIGIN.to_owned()),
                theme_state,
                cx,
            );
            tabs.attach_tab_host(&*window, cx);
        });
        follow_page_activations(&services, cx);

        let appearance = services.appearance.clone();
        let right_surface: SurfaceOf = Rc::new(move |cx| {
            let native = appearance.read(cx).shared_native_theme();
            region_paint(native.as_deref(), Region::RightPane, cx).0
        });
        let mut skin = None;
        let dock = cx.new(|cx| {
            let own = DockSkin::new(cx);
            skin = Some(own.clone());
            DockArea::new(DOCK_AREA_ID, Some(LAYOUT_VERSION), window, cx)
                .with_renderer(Rc::new(ShellDockSkin::new(own, right_surface)))
        });
        if let Some(skin) = skin {
            skin.set_toggle_button_visible(false, cx);
        }
        (features.center)(&mut registry, &services);
        let center_tabs = registry.center_tabs_of();
        let center =
            cx.new(|cx| CenterPanel::new(services.clone(), center_tabs, &registry, window, cx));
        let settings_focus = cx.focus_handle();
        let this = cx.weak_entity();
        let shell_handle: ShellHandle = Rc::new(move |request, window, cx| {
            let _ = this.update(cx, |shell, cx| shell.request(request, window, cx));
        });
        let parts = ShellParts {
            focus: settings_focus.clone(),
            notifier,
            shell: shell_handle,
            given: given.clone(),
        };
        (features.all)(&mut registry, &services, parts, cx);
        (features.full_views)(&mut registry, &services);
        services.install_runtime_info(registry.runtime_info_parts());
        let slot_fillers = Rc::new(registry.slot_fillers());
        services.slots().install(&slot_fillers);
        let settings = cx.new(|cx| {
            SettingsPane::new(
                services.clone(),
                registry.settings_entries(),
                settings_focus,
                window,
                cx,
            )
        });
        check_callbacks(&registry);
        let mut dock_panes = Vec::new();
        made_dock_pane(
            &registry,
            RailEntry::Intents.pane(),
            &mut dock_panes,
            window,
            cx,
        );
        let left_pane = registry.make_pane(AGENTS_PANE, window, cx);
        made_dock_pane(
            &registry,
            RailEntry::Feedback.pane(),
            &mut dock_panes,
            window,
            cx,
        );
        let own_buttons = made_own_buttons(&registry, window, cx);
        made_dock_pane(&registry, TOOL_PANE, &mut dock_panes, window, cx);
        let tool_panel_id =
            dock_pane_of(&dock_panes, TOOL_PANE).map(|pane| pane.panel.panel_id(cx));
        made_dock_pane(&registry, RECORD_PANE, &mut dock_panes, window, cx);
        let bottom_tool = registry.bottom_tool();
        let bottom_pane = cx.new(|_| BottomPane::new(bottom_tool));
        let watches = registry.make_watches(cx);
        let bottom_views = made_bottom_views(&registry, window, cx);
        // A tool that opens a center tab has no pane in the dock.
        for tool in docked_tools() {
            made_dock_pane(
                &registry,
                RailEntry::Agent(tool).pane(),
                &mut dock_panes,
                window,
                cx,
            );
        }
        let mut right_panels = vec![(RailEntry::Settings, PanelId::from(settings.entity_id()))];
        let registered = [RailEntry::Feedback, RailEntry::Intents]
            .into_iter()
            .chain(docked_tools().map(RailEntry::Agent))
            .filter_map(|entry| {
                let pane = dock_pane_of(&dock_panes, entry.pane())?;
                Some((entry, pane.panel.panel_id(cx)))
            });
        right_panels.extend(registered.collect::<Vec<_>>());
        let record_panel_id =
            dock_pane_of(&dock_panes, RECORD_PANE).map(|pane| pane.panel.panel_id(cx));
        let shown = panel_of(&right_panels, services.chrome.read(cx).right_entry());
        let in_right_dock = [RailEntry::Feedback.pane(), RailEntry::Intents.pane()]
            .into_iter()
            .chain(docked_tools().map(|tool| RailEntry::Agent(tool).pane()))
            .filter_map(|id| dock_pane_of(&dock_panes, id).map(|pane| pane.panel.clone()))
            .collect::<Vec<_>>();
        let tool_in_dock = dock_pane_of(&dock_panes, TOOL_PANE).map(|pane| pane.panel.clone());
        let record_in_dock = dock_pane_of(&dock_panes, RECORD_PANE).map(|pane| pane.panel.clone());
        dock.update(cx, |area, cx| {
            let center = DockLayout::tabs().panel_view(panel_handle(center.clone()), cx);
            let mut right = DockLayout::tabs().panel_view(panel_handle(settings.clone()), cx);
            for panel in in_right_dock {
                right = right.panel_view(panel, cx);
            }
            if let Some(panel) = tool_in_dock {
                right = right.panel_view(panel, cx);
            }
            if let Some(panel) = record_in_dock {
                right = right.panel_view(panel, cx);
            }
            area.set_center(center, window, cx);
            area.set_dock(DockPlacement::Right, right, window, cx);
            area.set_dock_size(DockPlacement::Right, right_size, window, cx);
            area.set_locked(true, window, cx);
            if let Some(shown) = shown {
                area.select_panel(shown, window, cx);
            }
            if saved_right.is_some_and(|right| !right.open) {
                area.toggle_dock(DockPlacement::Right, window, cx);
            }
            let open = area.is_dock_open(DockPlacement::Right);
            services
                .chrome
                .update(cx, |chrome, cx| chrome.set_right_dock_open(open, cx));
        });

        let weak_appearance = services.appearance.downgrade();
        let follow_os = system_appearance.observe(
            window,
            Box::new(move |appearance, cx| {
                let _ = weak_appearance.update(cx, |state, cx| {
                    state.set_system_appearance(appearance, cx);
                });
            }),
        );
        let mut subscriptions = vec![
            follow_os,
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            // The rail's agent tools follow the active agent, and the dock the zoom.
            cx.observe_in(&services.tabs, window, |this, _, window, cx| {
                this.follow_zoom(window, cx);
                cx.notify();
            }),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe_in(&services.chrome, window, |this, _, window, cx| {
                this.follow_full_view(window, cx);
                this.materialize_bottom_tool(window, cx);
                this.materialize_right_tool(window, cx);
                cx.notify();
            }),
            cx.subscribe(&dock, |this, _, event: &DockEvent, cx| {
                if matches!(event, DockEvent::LayoutChanged) {
                    tracing::trace!("dock layout changed");
                    this.schedule_layout_save(cx);
                    cx.notify();
                }
            }),
            cx.observe_in(&dock, window, |this, _, window, cx| {
                this.on_dock_notified(window, cx);
            }),
            cx.subscribe_in(
                &services.chrome,
                window,
                |this, _, event: &ChromeEvent, window, cx| match event {
                    ChromeEvent::LeftPaneChanged => {
                        this.refit_right_dock(window, cx);
                        this.schedule_layout_save(cx);
                        cx.notify();
                    }
                    ChromeEvent::Reveal(entry) => {
                        tracing::debug!(source = "reveal", ?entry, "rail show");
                        this.show_rail_entry(*entry, window, cx);
                        cx.notify();
                    }
                    ChromeEvent::OpenIntent(id) => {
                        tracing::debug!(source = "open intent", intent = %id, "rail show");
                        this.show_rail_entry(RailEntry::Intents, window, cx);
                        if let Some(open) = this.registry.open_intent() {
                            open(*id, window, cx);
                        }
                        cx.notify();
                    }
                    ChromeEvent::FocusSettings(_) => {}
                    ChromeEvent::RightDockChanged | ChromeEvent::BottomPaneChanged => {
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &services.tabs,
                window,
                |_, _, event: &TabsEvent, window, cx| match event {
                    TabsEvent::TabOpenFailed(text) => {
                        notify_tab_failure(text.clone(), window, cx);
                    }
                },
            ),
            // A bottom tool's Close.
            cx.subscribe_in(
                &bottom_pane,
                window,
                |this, _, event: &BottomPaneEvent, window, cx| match event {
                    BottomPaneEvent::Close => this.close_bottom_pane(window, cx),
                },
            ),
            // Toggles made by the dock skin itself; the shell's own entry
            // points log theirs.
            cx.subscribe(&dock, |this, _, event: &DockToggleEvent, cx| {
                tracing::debug!(
                    source = "dock",
                    placement = ?event.placement(),
                    open = event.is_open(),
                    "dock toggled"
                );
                this.tell_right_dock_open(cx);
                cx.notify();
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                // The dock's room changed with the window.
                this.refit_right_dock(window, cx);
                let place = window_place(window, cx);
                if place.is_some() && place != this.window_place {
                    this.window_place = place;
                    this.schedule_layout_save(cx);
                }
            }),
            // A hidden right dock is no longer drawn (and a compact left pane
            // may drop a focused child), so if it held focus the window has
            // none and keys dispatch from the Kit's `Root`, above the shell's
            // key context: the shortcuts would stop working. Take focus back.
            // While the annotator covers the window, the focus goes back
            // to it: the shell under it handles none of its keys then.
            cx.on_focus_lost(window, |this, window, cx| {
                if let Some(overlay) = &this.overlay {
                    tracing::debug!("focus lost; returning it to the annotator");
                    overlay.focus.focus(window, cx);
                    return;
                }
                // Over a full view with cards, its entry (a page shown while
                // the keyboard was in a dialog, say) rather than the shell's.
                let framed = this
                    .full_view(cx)
                    .filter(|id| this.full_view_frame(id).is_some())
                    .and_then(|id| this.full_view_focus(id, cx));
                if let Some(entry) = framed {
                    tracing::debug!("focus lost; giving it to the full view");
                    entry.focus(window, cx);
                    return;
                }
                tracing::debug!("focus lost; returning it to the shell");
                this.focus.focus(window, cx);
            }),
            // The app quits (a signal, or the system's own Quit) with the
            // window still open.
            cx.on_app_quit(|this, cx| {
                this.shut_down(None, cx);
                let persistence = this.persistence.clone();
                async move {
                    if let Some(persistence) = persistence {
                        let _ = persistence.flush_async(Duration::from_secs(2)).await;
                    }
                }
            }),
            // Closing the window (and Quit, which closes it first) releases
            // the shell before the app quits.
            cx.on_release(|this, cx| this.shut_down(None, cx)),
            // Every opening and closing of the right dock (the rail, a
            // shortcut, a reveal, a drag of its edge) ends with a layout
            // event: the state hears whether it is open.
            cx.subscribe(&dock, |this, _, _: &DockEvent, cx| {
                this.tell_right_dock_open(cx)
            }),
        ];
        // The features' watches of their own states: the agents, the
        // intents list, and the plugins' news and their record asked to be
        // shown.
        subscriptions.extend(registry.view_watch::<Self>(&services, window, cx));
        // Changes' and Alerts' Close.
        for (_, view) in &bottom_views {
            let this = cx.weak_entity();
            let close: CloseBottom = Rc::new(move |window, cx| {
                let _ = this.update(cx, |this, cx| this.close_bottom_pane(window, cx));
            });
            subscriptions.push((view.on_close)(close, window, cx));
        }

        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut shell = Self {
            state,
            services,
            registry,
            _slot_fillers: slot_fillers,
            persistence,
            dock,
            right_panels,
            left_pane,
            center,
            settings,
            workspace_card: None,
            dock_panes,
            tool_panel_id,
            record_panel_id,
            bottom_pane,
            watches,
            bottom_views,
            this: cx.weak_entity(),
            own_buttons,
            overlay: None,
            engine,
            overlay_occlusion: None,
            layout,
            preferred_right,
            applying_layout: false,
            window_place: window_place(window, cx),
            last_saved_layout: None,
            last_saved_window: None,
            pending_save: None,
            focus,
            left_focus: cx.focus_handle(),
            tabs_focus: cx.focus_handle().tab_stop(true),
            focus_before_right: None,
            focus_before_bottom: None,
            full_panes: Vec::new(),
            full_frames: Vec::new(),
            full_seen: None,
            focus_before_full: None,
            _subscriptions: subscriptions,
        };
        shell.materialize_bottom_tool(window, cx);
        shell.materialize_right_tool(window, cx);
        shell
    }

    pub fn state(&self) -> &Entity<ShellState> {
        &self.state
    }

    pub fn services(&self) -> &ShellServices {
        &self.services
    }

    /// What the features registered with this shell.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The view of the pane `id` this shell shows, once made: the left
    /// pane's ([`AGENTS_PANE`]) or a right-dock entry's (its
    /// [`RailEntry::pane`]).
    pub fn pane(&self, id: PaneId) -> Option<AnyView> {
        if id == AGENTS_PANE {
            return self.left_pane.clone();
        }
        if id == RailEntry::Settings.pane() {
            return Some(self.settings.clone().into());
        }
        dock_pane_of(&self.dock_panes, id).map(|pane| pane.panel.view())
    }

    /// The watch `id` this shell keeps, once made.
    pub fn watch(&self, id: WatchId) -> Option<AnyEntity> {
        self.watches
            .iter()
            .find(|(watch, _)| *watch == id)
            .map(|(_, watch)| watch.clone())
    }

    /// The bottom view `id` (Changes or Alerts), once made.
    fn bottom_view(&self, id: PaneId) -> Option<&BottomView> {
        self.bottom_views
            .iter()
            .find(|(view, _)| *view == id)
            .map(|(_, view)| view)
    }

    pub fn center_panel(&self) -> &Entity<CenterPanel> {
        &self.center
    }

    pub fn settings_pane(&self) -> &Entity<SettingsPane> {
        &self.settings
    }

    /// Attaches observers to child entities (each rail button a feature
    /// draws itself, the record pane, `BottomPane`, and all `SettingsPane`
    /// child sections) to verify pure `render()` emits zero child
    /// `cx.notify()` calls.
    pub fn observe_render_children(
        &self,
        on_notify: impl Fn() + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut subs = self
            .settings
            .update(cx, |s, cx| s.observe_child_sections(on_notify.clone(), cx));
        for (_, button) in &self.own_buttons {
            let f1 = on_notify.clone();
            subs.push(button.observe(f1, cx));
        }
        if let Some(record) = dock_pane_of(&self.dock_panes, RECORD_PANE) {
            let f2 = on_notify.clone();
            subs.push(record.observe(f2, cx));
        }
        let f3 = on_notify;
        subs.push(cx.observe(&self.bottom_pane, move |_, _, _| f3()));
        subs
    }

    /// Draws `card` at the top of the left pane, above the agents, in both modes.
    pub fn set_workspace_card(&mut self, card: AnyView, cx: &mut Context<Self>) {
        self.workspace_card = Some(card);
        cx.notify();
    }

    /// Gives the shell the focus, as it takes it when built: its keys act
    /// again (the start page closed over it).
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    /// The view a feature draws in place of the plain rail button of the
    /// entry that opens the pane `id`, once made.
    pub fn own_button(&self, id: PaneId) -> Option<AnyView> {
        self.own_buttons
            .iter()
            .find(|(pane, _)| *pane == id)
            .map(|(_, button)| button.view.clone())
    }

    /// The overlay covering the window, while one is open.
    pub fn overlay(&self) -> Option<AnyView> {
        self.overlay.as_ref().map(|overlay| overlay.view.clone())
    }

    /// Does what a feature asks of the shell.
    fn request(&mut self, request: ShellRequest, window: &mut Window, cx: &mut Context<Self>) {
        match request {
            ShellRequest::Select(pane) => {
                let Some(entry) = rail_entry_of(pane) else {
                    return;
                };
                tracing::debug!(source = "rail", ?entry, "rail select");
                self.select_rail_entry(entry, window, cx);
            }
            ShellRequest::Show(pane) => {
                let Some(entry) = rail_entry_of(pane) else {
                    return;
                };
                tracing::debug!(source = "feedback", "rail show");
                self.show_rail_entry(entry, window, cx);
                cx.notify();
            }
            ShellRequest::OpenOverlay(make) => self.open_overlay(make, window, cx),
            ShellRequest::CloseOverlayTo(pane) => {
                // What the pane gives the focus back to is where it was
                // before the overlay, not the shell, which only holds it on
                // the way.
                let before = self.focus_before_right.take();
                self.close_overlay(window, cx);
                // Back to the pane, where the screenshot's card is.
                tracing::debug!(source = "feedback", "rail show");
                if let Some(entry) = rail_entry_of(pane) {
                    self.show_rail_entry(entry, window, cx);
                }
                self.focus_before_right = before;
                cx.notify();
            }
        }
    }

    /// Covers the window with the overlay `make` makes, focused. Where the
    /// focus was, when that is outside the right panes, is remembered as
    /// [`Shell::show_rail_entry`] does: the overlay ends on a right pane, and
    /// closing that pane afterwards gives it back.
    fn open_overlay(&mut self, make: MakeOverlay, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_none() && !self.right_pane_has_focus(window, cx) {
            self.focus_before_right = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.close_overlay(window, cx);
        let overlay = make(window, cx);
        overlay.focus.focus(window, cx);
        self.overlay = Some(overlay);
        self.overlay_occlusion = self
            .engine
            .as_ref()
            .map(|engine| engine.occlude(OverlayLayer::Annotator));
        cx.notify();
    }

    /// Takes the overlay away, letting go of what it holds in the window,
    /// and gives the focus back to the shell.
    fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay_occlusion = None;
        let Some(overlay) = self.overlay.take() else {
            return;
        };
        (overlay.release)(window, cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Ends this shell's work; harmless to call again. Saves the layout now
    /// (a debounced save is dropped), and the tabs' arrangement when a save
    /// of it is waiting, shuts its tabs down (on
    /// [`ShellTabs`](crate::engine::ShellTabs): closes them on the engine)
    /// and stops its daemon link (the daemon keeps running).
    ///
    /// `window` is the window the shell leaves while it stays open (a switch
    /// of Workspaces): this shell's pictures leave its atlas, the annotator's
    /// and the feedback draft's thumbnails. A window that closes takes them
    /// with it, so quitting and closing pass `None`.
    pub fn shut_down(&mut self, window: Option<&mut Window>, cx: &mut App) {
        self.overlay_occlusion = None;
        self.center
            .update(cx, |center, cx| center.save_pending_layout(cx));
        self.pending_save = None;
        self.save_layout(cx);
        self.services
            .command_host
            .update(cx, |host, _| host.clear());
        if let Some(window) = window {
            if let Some(overlay) = self.overlay.take() {
                (overlay.release)(window, cx);
            }
            self.registry.shut_down(window, cx);
        }
        self.shut_down_tabs(cx);
        self.services
            .connection
            .update(cx, |conn, cx| conn.stop_link(cx));
    }

    /// Stops the shell's link to its daemon, which is left running, and
    /// returns a task that ends once the link's thread has: what a move of
    /// the data folder does first, before it stops the daemon.
    pub fn stop_link_joined(&self, cx: &mut App) -> Option<gpui_kit::Task<()>> {
        self.services
            .connection
            .update(cx, |conn, cx| conn.stop_link_joined(cx))
    }

    /// Shuts the tab host down (once, whichever of quit and close comes
    /// first).
    fn shut_down_tabs(&self, cx: &mut App) {
        self.services
            .tabs
            .update(cx, |tabs, _| tabs.shut_down_tabs());
    }

    /// The full view `id`'s view, once it was made (at its first opening).
    pub fn full_view_made(&self, id: &str) -> Option<AnyView> {
        self.full_panes
            .iter()
            .find(|(made, _)| *made == id)
            .map(|(_, pane)| pane.view.clone())
    }

    /// What the open full view `id` draws: its frame, or its pane's view.
    fn full_view_drawn(&self, id: &str) -> Option<AnyView> {
        if let Some(frame) = self.full_view_frame(id) {
            return Some(frame.into());
        }
        self.full_view_made(id)
    }

    /// The frame of the full view `id`, once made, when it opens on cards.
    pub fn full_view_frame(&self, id: &str) -> Option<Entity<FullViewFrame>> {
        self.full_frames
            .iter()
            .find(|(made, _)| *made == id)
            .map(|(_, frame)| frame.clone())
    }

    /// The full view open over the center, by its id.
    pub fn full_view(&self, cx: &App) -> Option<&'static str> {
        self.services.chrome.read(cx).full_view()
    }

    /// A full view's button: it opens its view over everything right of the
    /// left pane (made at its first opening), in place of another open one,
    /// and gives it the keyboard, remembering where the keyboard was; on the
    /// view already open, it closes it ([`Shell::close_full_view`]).
    pub fn press_full_view(&mut self, id: &'static str, window: &mut Window, cx: &mut App) {
        let open = self.full_view(cx);
        if open == Some(id) {
            self.close_full_view(window, cx);
            return;
        }
        if !self.make_full_view(id, window, cx) {
            tracing::error!(view = id, "no full view registered");
            return;
        }
        if open.is_none() {
            self.focus_before_full = window.focused(cx).map(|focus| focus.downgrade());
        }
        tracing::debug!(source = "left pane", view = id, "full view open");
        self.full_seen = Some(id);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.show_full_view(id, cx));
        // After the chrome is shown: a view that showed its page while it
        // was made gives the keyboard to its page.
        if let Some(focus) = self.full_view_focus(id, cx) {
            focus.focus(window, cx);
        }
        self.notify(cx);
    }

    /// Closes the full view open and gives the keyboard back to where it was
    /// when it opened. What was under the view was not drawn in the last
    /// frame, so it is focused without asking whether it is drawn; gone, the
    /// shell's focus-lost hook takes it back.
    fn close_full_view(&mut self, window: &mut Window, cx: &mut App) {
        if self.full_view(cx).is_none() {
            return;
        }
        self.full_seen = None;
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.leave_full_view(cx));
        let before = self
            .focus_before_full
            .take()
            .and_then(|weak| weak.upgrade());
        tracing::debug!(restored = before.is_some(), "full view closed");
        before
            .unwrap_or_else(|| self.focus.clone())
            .focus(window, cx);
        self.notify(cx);
    }

    /// Leaves the full view for something the person showed, which takes
    /// the keyboard by its own rule.
    fn leave_full_view(&mut self, cx: &mut App) {
        if self.full_view(cx).is_none() {
            return;
        }
        self.focus_before_full = None;
        self.full_seen = None;
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.leave_full_view(cx));
        self.notify(cx);
    }

    /// Makes the full view `id` if it is not made yet, with its frame when
    /// it opens on cards; false when no feature registered it.
    fn make_full_view(&mut self, id: &'static str, window: &mut Window, cx: &mut App) -> bool {
        if self.full_panes.iter().any(|(made, _)| *made == id) {
            return true;
        }
        let Some(view) = self.registry.full_views().iter().find(|view| view.id == id) else {
            return false;
        };
        let name = view.name;
        let mut pane = (view.view)(window, cx);
        if let Some(cards) = pane.cards.take() {
            let parts = FrameParts {
                view: id,
                name,
                page: pane.view.clone(),
                page_focus: pane.focus.clone(),
                cards,
            };
            let services = self.services.clone();
            let frame = cx.new(|cx| FullViewFrame::new(parts, services, window, cx));
            self.full_frames.push((id, frame));
        }
        self.full_panes.push((id, pane));
        true
    }

    /// Where the keyboard goes as the made full view `id` shows: its
    /// frame's entry, or its pane's focus.
    fn full_view_focus(&self, id: &str, cx: &App) -> Option<FocusHandle> {
        if let Some(frame) = self.full_view_frame(id) {
            return Some(frame.read(cx).entry_focus(cx));
        }
        self.full_panes
            .iter()
            .find(|(made, _)| *made == id)
            .map(|(_, pane)| pane.focus.clone())
    }

    /// Follows a full view a feature opened or showed by itself: it is
    /// made, and a view with cards takes the keyboard as its button gives
    /// it. Where the keyboard was is kept for its closing.
    fn follow_full_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.full_view(cx);
        let before = std::mem::replace(&mut self.full_seen, now);
        let Some(id) = now.filter(|id| before != Some(*id)) else {
            return;
        };
        if before.is_none() {
            self.focus_before_full = window.focused(cx).map(|focus| focus.downgrade());
        }
        tracing::debug!(view = id, "full view opened by its feature");
        if !self.make_full_view(id, window, cx) {
            tracing::error!(view = id, "no full view registered");
            return;
        }
        if let Some(frame) = self.full_view_frame(id) {
            let focus = frame.read(cx).entry_focus(cx);
            focus.focus(window, cx);
        }
    }

    /// The full views' buttons, as the left pane draws them now.
    fn full_view_buttons(&self, cx: &App) -> Vec<FullViewButton> {
        let open = self.full_view(cx);
        self.registry
            .full_views()
            .iter()
            .map(|view| FullViewButton {
                id: view.id,
                name: view.name,
                icon: view.icon,
                mark: view.mark.as_ref().and_then(|mark| mark(cx)),
                open: open == Some(view.id),
            })
            .collect()
    }

    pub fn dock(&self) -> &Entity<DockArea> {
        &self.dock
    }

    /// The rail entry whose view is on screen: the state's right entry while
    /// the right dock is open and shows it, else `None` (the dock is closed,
    /// or shows a right tool).
    pub fn rail_active(&self, cx: &App) -> Option<RailEntry> {
        let RightView::Entry(entry) = self.services.chrome.read(cx).right_view(cx) else {
            return None;
        };
        self.dock
            .read(cx)
            .is_dock_open(entry.placement())
            .then_some(entry)
    }

    /// The rail's buttons of the active agent's tools, in their order: each
    /// bright or muted by its own rule, a bright one bordered in the agent's
    /// colour.
    fn agent_tool_buttons(&self, native: Option<&NativeTheme>, cx: &App) -> Vec<AgentToolButton> {
        self.registry
            .agent_tool_buttons()
            .map(|buttons| buttons(native, cx))
            .unwrap_or_default()
    }

    /// The rail's click: selecting the entry on screen closes its dock;
    /// selecting another shows it ([`Shell::show_rail_entry`]). A closed
    /// pane that held the focus gives it back to where it was before the
    /// pane took it, or to the shell when that is no longer drawn.
    pub fn select_rail_entry(&mut self, entry: RailEntry, window: &mut Window, cx: &mut App) {
        if let RailEntry::Agent(tool) = entry {
            if tool.opens_a_tab() {
                self.open_terminal_tab(cx);
                return;
            }
        }
        // Over a full view the rail's keys show and never close.
        if self.rail_active(cx) == Some(entry) && self.full_view(cx).is_none() {
            self.close_rail_entry(entry, window, cx);
        } else {
            self.show_rail_entry(entry, window, cx);
        }
    }

    /// The rail's Terminal: the active agent's open shell tab with the lowest slot is made the
    /// active tab, else a shell is opened in its lowest free slot (with none free, its lowest
    /// terminal tab is shown). A sidekick is never what the rail opens. The dock is left as it
    /// is.
    fn open_terminal_tab(&mut self, cx: &mut App) {
        let tabs = self.services.tabs.read(cx);
        let Some(agent) = tabs.active_agent() else {
            return;
        };
        let open: Vec<(u8, TerminalKind)> = tabs
            .tabs_of(agent)
            .into_iter()
            .filter_map(|tab| match tab {
                CenterTab::Terminal { slot, .. } => Some((slot, tabs.terminal_kind(tab))),
                CenterTab::Chat(_) | CenterTab::Document { .. } => None,
            })
            .collect();
        let shell = open
            .iter()
            .filter(|(_, kind)| *kind == TerminalKind::Shell)
            .map(|(slot, _)| *slot)
            .min();
        let most = u8::try_from(MAX_TERMINALS_PER_AGENT).unwrap_or(u8::MAX);
        let free = (0..most).find(|slot| open.iter().all(|(taken, _)| taken != slot));
        let lowest = open.iter().map(|(slot, _)| *slot).min();
        let slot = shell.or(free).or(lowest).unwrap_or(0);
        tracing::debug!(%agent, slot, "the rail opens a terminal tab");
        let kind = TerminalKind::Shell;
        ShellDispatcher::dispatch(
            &self.services,
            Action::OpenTerminal { agent, slot, kind },
            cx,
        );
    }

    /// Closes the dock `entry` is shown in, while it is on screen; otherwise does nothing,
    /// so it never shows anything (a muted agent tool's click). A closed pane that held the
    /// focus gives it back as [`Shell::select_rail_entry`] does.
    pub fn close_rail_entry(&mut self, entry: RailEntry, window: &mut Window, cx: &mut App) {
        if self.rail_active(cx) != Some(entry) {
            tracing::debug!(?entry, "not on screen; nothing to close");
            return;
        }
        let had_focus = self.right_pane_has_focus(window, cx);
        self.dock.update(cx, |area, cx| {
            area.toggle_dock(entry.placement(), window, cx)
        });
        if had_focus {
            self.restore_focus_after_right_pane(window, cx);
        }
    }

    /// Whether the focus is inside one of the right panes, the Tool and the
    /// Record panel among them.
    fn right_pane_has_focus(&self, window: &Window, cx: &App) -> bool {
        let dock = self.dock.read(cx);
        let panels = self.right_panels.iter().map(|(_, panel)| *panel);
        let others = self.tool_panel_id.into_iter().chain(self.record_panel_id);
        panels.chain(others).any(|panel| {
            dock.panel(panel)
                .is_some_and(|pane| pane.focus_handle(cx).contains_focused(window, cx))
        })
    }

    /// Puts the focus back where it was before a right pane took it; on the
    /// shell when that element is gone or no longer drawn.
    fn restore_focus_after_right_pane(&mut self, window: &mut Window, cx: &mut App) {
        let before = self
            .focus_before_right
            .take()
            .and_then(|weak| weak.upgrade())
            .filter(|focus| focus.is_rendered(window));
        tracing::debug!(
            restored = before.is_some(),
            "the right pane closed with the focus"
        );
        before
            .unwrap_or_else(|| self.focus.clone())
            .focus(window, cx);
    }

    /// Shows `entry`'s pane: makes it the state's right entry, displays its
    /// panel in the dock's group, opens the dock if it is closed, fits the
    /// dock to the window and focuses the pane (remembering where the focus
    /// was, when that is outside the right panes). Never closes the dock.
    pub fn show_rail_entry(&mut self, entry: RailEntry, window: &mut Window, cx: &mut App) {
        let Some(panel) = panel_of(&self.right_panels, entry) else {
            tracing::error!(?entry, "no pane for this rail entry");
            return;
        };
        self.leave_full_view(cx);
        // Switching from one right pane to another keeps what was
        // remembered when the first took the focus.
        if !self.right_pane_has_focus(window, cx) {
            self.focus_before_right = window.focused(cx).map(|focus| focus.downgrade());
        }
        let placement = entry.placement();
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_right_view(RightView::Entry(entry), cx)
        });
        self.dock.update(cx, |area, cx| {
            // The panel's `visible` follows the state; selecting it also
            // redraws the group, which the state change alone does not.
            area.select_panel(panel, window, cx);
            if !area.is_dock_open(placement) {
                area.toggle_dock(placement, window, cx);
            }
        });
        self.refit_right_dock(window, cx);
        let focus = self
            .dock
            .read(cx)
            .panel(panel)
            .map(|pane| pane.focus_handle(cx));
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
    }

    /// The rail's click on a plugin tool. A tool the model does not list
    /// (its plugin went away since the rail was drawn) does nothing. A bottom
    /// tool shown in the bottom pane already closes the pane (not while
    /// Changes is drawn over it: the tool is shown then); another becomes
    /// the bottom tool, the pane opens on it and its view takes the focus. A
    /// right tool shown in the right dock already closes the dock; another
    /// is shown there as [`Shell::show_rail_entry`] shows an entry. Closing
    /// either with the focus inside gives the focus back to where it was
    /// before, or to the shell.
    pub fn select_tool(&mut self, id: &str, window: &mut Window, cx: &mut App) {
        let Some(place) = self.tool_place(id, cx) else {
            tracing::debug!("the tool is not listed; nothing to show");
            return;
        };
        match place {
            ToolPlace::Bottom => {
                let chrome = self.services.chrome.read(cx);
                let shown = !chrome.changes_shown()
                    && !chrome.alerts_shown()
                    && self.bottom_pane_shown(cx)
                    && chrome.bottom_tool().as_deref() == Some(id)
                    && chrome.full_view().is_none();
                if shown {
                    self.close_bottom_pane(window, cx);
                } else {
                    self.show_bottom_tool(id, window, cx);
                }
            }
            ToolPlace::Right => {
                let shown = self.services.chrome.read(cx).right_view(cx)
                    == RightView::Tool(id.to_owned())
                    && self.dock.read(cx).is_dock_open(DockPlacement::Right)
                    && self.full_view(cx).is_none();
                if shown {
                    let had_focus = self.right_pane_has_focus(window, cx);
                    self.dock.update(cx, |area, cx| {
                        area.toggle_dock(DockPlacement::Right, window, cx)
                    });
                    if had_focus {
                        self.restore_focus_after_right_pane(window, cx);
                    }
                } else {
                    self.show_right_tool(id, window, cx);
                }
            }
        }
    }

    pub fn bottom_pane_shown(&self, cx: &App) -> bool {
        let chrome = self.services.chrome.read(cx);
        let bottom = chrome.bottom_layout();
        bottom.open
            && (chrome.changes_shown()
                || chrome.alerts_shown()
                || self.shown_bottom_tool(cx).is_some())
    }

    pub fn changes_shown(&self) -> bool {
        self.services.hooks().bottom_layout().open && self.services.hooks().changes_shown()
    }

    /// The bottom pane is open on the Alerts entry.
    pub fn alerts_shown(&self) -> bool {
        self.services.hooks().bottom_layout().open && self.services.hooks().alerts_shown()
    }

    /// Whether the focus is inside the bottom pane: a tool's view, Changes
    /// or Alerts.
    fn bottom_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.bottom_pane.read(cx).contains_focus(window, cx)
            || self
                .bottom_views
                .iter()
                .any(|(_, view)| view.focus.contains_focused(window, cx))
    }

    pub fn select_changes(&mut self, window: &mut Window, cx: &mut App) {
        if self.changes_shown() && self.full_view(cx).is_none() {
            self.close_bottom_pane(window, cx);
            return;
        }
        self.leave_full_view(cx);
        if !self.bottom_has_focus(window, cx) {
            self.focus_before_bottom = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_changes_shown(true, cx);
            let mut bottom = chrome.bottom_layout();
            if !bottom.open {
                bottom.open = true;
                chrome.set_bottom_layout(bottom, cx);
            }
        });
        self.request_layout_save(cx);
        if let Some(view) = self.bottom_view(CHANGES_PANE) {
            view.focus.focus(window, cx);
        }
        self.notify(cx);
    }

    /// The rail's click on Alerts: it closes the pane while Alerts is shown;
    /// otherwise Alerts takes the bottom pane (from Changes or a tool), opens
    /// it and its view takes the focus.
    pub fn select_alerts(&mut self, window: &mut Window, cx: &mut App) {
        if self.alerts_shown() && self.full_view(cx).is_none() {
            self.close_bottom_pane(window, cx);
            return;
        }
        self.leave_full_view(cx);
        if !self.bottom_has_focus(window, cx) {
            self.focus_before_bottom = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_alerts_shown(true, cx);
            let mut bottom = chrome.bottom_layout();
            if !bottom.open {
                bottom.open = true;
                chrome.set_bottom_layout(bottom, cx);
            }
        });
        self.request_layout_save(cx);
        if let Some(view) = self.bottom_view(ALERTS_PANE) {
            view.focus.focus(window, cx);
        }
        self.notify(cx);
    }

    fn shown_bottom_tool(&self, cx: &App) -> Option<String> {
        let id = self.services.chrome.read(cx).bottom_tool()?;
        (self.tool_place(&id, cx)? == ToolPlace::Bottom).then_some(id)
    }

    /// Where the listed plugin tool `id` opens, as the plugins say; `None`
    /// while it is not listed, or with no plugins registered.
    fn tool_place(&self, id: &str, cx: &App) -> Option<ToolPlace> {
        let tools = self.registry.plugin_tools()?;
        (tools.placement)(id, cx)
    }

    fn materialize_bottom_tool(&mut self, window: &mut Window, cx: &mut App) {
        let chrome = self.services.chrome.read(cx);
        let open = chrome.bottom_layout().open && !chrome.changes_shown() && !chrome.alerts_shown();
        if !open {
            return;
        }
        let Some(id) = self.shown_bottom_tool(cx) else {
            return;
        };
        if self.bottom_pane.read(cx).existing(&id).is_none() {
            let _ = self
                .bottom_pane
                .update(cx, |pane, cx| pane.view(&id, window, cx));
        }
    }

    fn materialize_right_tool(&mut self, window: &mut Window, cx: &mut App) {
        let RightView::Tool(id) = self.services.chrome.read(cx).right_view(cx) else {
            return;
        };
        if let Some(show) = self.registry.right_tool() {
            show(&id, window, cx);
        }
    }

    pub fn bottom_layout(&self) -> BottomPaneLayout {
        self.services.hooks().bottom_layout()
    }

    pub fn shown_tools(&self, cx: &App) -> Vec<String> {
        let mut shown = Vec::new();
        let chrome = self.services.chrome.read(cx);
        if chrome.bottom_layout().open && !chrome.changes_shown() && !chrome.alerts_shown() {
            shown.extend(self.shown_bottom_tool(cx));
        }
        if let RightView::Tool(id) = chrome.right_view(cx) {
            if self.dock.read(cx).is_dock_open(DockPlacement::Right) {
                shown.push(id);
            }
        }
        shown
    }

    /// The view of the tool `id` this shell keeps, in the bottom pane or in
    /// the right dock's tool pane.
    pub fn tool_pane(&self, id: &str, cx: &App) -> Option<AnyView> {
        self.bottom_pane.read(cx).existing(id).or_else(|| {
            self.registry
                .right_tool_view()
                .and_then(|existing| existing(id, cx))
        })
    }
    fn show_bottom_tool(&mut self, id: &str, window: &mut Window, cx: &mut App) {
        self.leave_full_view(cx);
        if !self.bottom_has_focus(window, cx) {
            self.focus_before_bottom = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_changes_shown(false, cx);
            chrome.set_alerts_shown(false, cx);
            chrome.set_bottom_tool(id.to_owned(), cx);
            let mut bottom = chrome.bottom_layout();
            if !bottom.open {
                bottom.open = true;
                chrome.set_bottom_layout(bottom, cx);
            }
        });
        self.request_layout_save(cx);
        let view = self
            .bottom_pane
            .update(cx, |pane, cx| pane.view(id, window, cx));
        if let Some((_, focus)) = view {
            focus.focus(window, cx);
        }
        self.notify(cx);
    }

    fn close_bottom_pane(&mut self, window: &mut Window, cx: &mut App) {
        let mut bottom = self.services.chrome.read(cx).bottom_layout();
        if !bottom.open {
            return;
        }
        let had_focus = self.bottom_has_focus(window, cx);
        bottom.open = false;
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_bottom_layout(bottom, cx));
        self.request_layout_save(cx);
        if had_focus {
            let before = self
                .focus_before_bottom
                .take()
                .and_then(|weak| weak.upgrade())
                .filter(|focus| focus.is_rendered(window));
            tracing::debug!(
                restored = before.is_some(),
                "the bottom pane closed with the focus"
            );
            before
                .unwrap_or_else(|| self.focus.clone())
                .focus(window, cx);
        }
        self.notify(cx);
    }

    /// Shows the right tool `id` in the right dock's Tool panel, as
    /// [`Shell::show_rail_entry`] shows an entry's pane.
    fn show_right_tool(&mut self, id: &str, window: &mut Window, cx: &mut App) {
        self.leave_full_view(cx);
        if !self.right_pane_has_focus(window, cx) {
            self.focus_before_right = window.focused(cx).map(|focus| focus.downgrade());
        }
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_right_view(RightView::Tool(id.to_owned()), cx)
        });
        if let Some(show) = self.registry.right_tool() {
            show(id, window, cx);
        }
        let Some(panel) = self.tool_panel_id else {
            return;
        };
        self.dock.update(cx, |area, cx| {
            area.select_panel(panel, window, cx);
            if !area.is_dock_open(DockPlacement::Right) {
                area.toggle_dock(DockPlacement::Right, window, cx);
            }
        });
        self.refit_right_dock(window, cx);
        if let Some(tool) = dock_pane_of(&self.dock_panes, TOOL_PANE) {
            tool.panel.focus_handle(cx).focus(window, cx);
        }
    }

    /// The plugins' news: the bottom pane lets go of the tool views that no
    /// longer show their tool, the watches are told, and the shown tools'
    /// views are made, in that order.
    pub fn plugins_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bottom_pane.update(cx, |pane, cx| pane.prune(cx));
        self.registry.tell_news(window, cx);
        self.materialize_bottom_tool(window, cx);
        self.materialize_right_tool(window, cx);
        cx.notify();
    }

    /// A record asked to be shown: the right dock shows it.
    pub fn record_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_record(window, cx);
        cx.notify();
    }

    fn show_record(&mut self, window: &mut Window, cx: &mut App) {
        self.leave_full_view(cx);
        let had_focus = self.right_pane_has_focus(window, cx);
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_right_view(RightView::Record, cx)
        });
        let Some(panel) = self.record_panel_id else {
            return;
        };
        self.dock.update(cx, |area, cx| {
            area.select_panel(panel, window, cx);
            if !area.is_dock_open(DockPlacement::Right) {
                area.toggle_dock(DockPlacement::Right, window, cx);
            }
        });
        self.refit_right_dock(window, cx);
        if had_focus {
            if let Some(record) = dock_pane_of(&self.dock_panes, RECORD_PANE) {
                record.panel.focus_handle(cx).focus(window, cx);
            }
        }
    }

    /// Redraws this shell, from a call that has only the app (and may run
    /// inside this shell's own update).
    fn notify(&self, cx: &mut App) {
        cx.notify(self.this.entity_id());
    }

    /// Asks for [`Shell::schedule_layout_save`] from a call that has only
    /// the app: after the current update, which holds this shell.
    fn request_layout_save(&self, cx: &mut App) {
        let this = self.this.clone();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| this.schedule_layout_save(cx));
        });
    }

    /// Follows a drag of the bottom pane's top edge. `event.bounds` is the
    /// column of the dock area and the pane, whose bottom is the pane's. A
    /// move without the left button held ends the drag, as the left pane's
    /// does.
    fn on_bottom_pane_drag(
        &mut self,
        event: &DragMoveEvent<BottomPaneResize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.event.pressed_button != Some(MouseButton::Left) {
            tracing::debug!("bottom pane resize ended without a mouse-up");
            cx.stop_active_drag(window);
            return;
        }
        let wanted = event.bounds.bottom() - event.event.position.y;
        // The same fit as drawing: the dock area keeps its minimum.
        let mut bottom = self.services.chrome.read(cx).bottom_layout();
        let height =
            bottom_pane_extent(wanted, event.bounds.size.height).max(MIN_BOTTOM_PANE_HEIGHT);
        if height != bottom.height {
            tracing::trace!(?height, "bottom pane height");
            bottom.height = height;
            self.services
                .chrome
                .update(cx, |chrome, cx| chrome.set_bottom_layout(bottom, cx));
            self.schedule_layout_save(cx);
            cx.notify();
        }
    }

    fn refit_right_dock(&mut self, window: &mut Window, cx: &mut App) {
        let left = self.services.chrome.read(cx).left_pane_layout();
        let fitted = fit_right(left, self.preferred_right, window);
        self.applying_layout = true;
        self.dock.update(cx, |area, cx| {
            let Some(right) = area.dock_size(DockPlacement::Right) else {
                return;
            };
            if fitted != right {
                tracing::debug!(
                    ?right,
                    ?fitted,
                    "fitting the right dock beside the left pane"
                );
                area.set_dock_size(DockPlacement::Right, fitted, window, cx);
            }
        });
        self.applying_layout = false;
    }

    fn on_dock_notified(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.applying_layout {
            return;
        }
        let dock = self.dock.read(cx);
        if !dock.is_dock_open(DockPlacement::Right) {
            return;
        }
        let Some(size) = dock.dock_size(DockPlacement::Right) else {
            return;
        };
        let left = self.services.chrome.read(cx).left_pane_layout();
        let expected = fit_right(left, self.preferred_right, window);
        if size == expected || size == self.preferred_right {
            return;
        }
        let fitted = fit_right(left, size, window);
        tracing::debug!(?size, ?fitted, "the right dock was resized by the user");
        self.preferred_right = fitted;
        if fitted != size {
            self.applying_layout = true;
            self.dock.update(cx, |area, cx| {
                area.set_dock_size(DockPlacement::Right, fitted, window, cx)
            });
            self.applying_layout = false;
        }
        self.schedule_layout_save(cx);
    }

    /// ⌘\: hides the left menu, or shows it as it was. Hidden with the
    /// keyboard in it, the keyboard goes to the open full view, or else the
    /// shell, so the shell's keys still act.
    fn on_toggle_left_menu(
        &mut self,
        _: &ToggleLeftMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(source = "shortcut", "left menu toggle");
        let held = self.left_focus.contains_focused(window, cx);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.toggle_left_menu(cx));
        if held && self.services.chrome.read(cx).left_menu_hidden() {
            self.keyboard_off_the_menu(window, cx);
        }
    }

    /// The left menu's body: the Workspace card; under it the "Agents |
    /// Configs" switch and the chosen tab's list (with no card, as in a
    /// shell without a Workspace, the full views' buttons over the agents);
    /// then the foot.
    fn left_menu_body(
        &self,
        full_buttons: Option<AnyElement>,
        mode: LeftPaneMode,
        native: Option<&NativeTheme>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tabbed = self.workspace_card.is_some();
        let tab = self.services.chrome.read(cx).left_menu_tab();
        let tabs = tabbed.then(|| {
            let waiting = waiting_on_you(
                self.state
                    .read(cx)
                    .model()
                    .agents()
                    .iter()
                    .map(|agent| agent.state),
            );
            let chrome = self.services.chrome.downgrade();
            let focus = self.tabs_focus.clone();
            let choose: ChooseTab = Rc::new(move |tab, window, cx| {
                let _ = chrome.update(cx, |chrome, cx| chrome.set_left_menu_tab(tab, cx));
                focus.focus(window, cx);
            });
            left_menu_tabs((tab, waiting, mode), native, &self.tabs_focus, choose, cx)
        });
        let configs = tabbed && tab == MenuTab::Configs;
        let (full_buttons, full_buttons_flat) = if tabbed {
            (full_buttons, None)
        } else {
            (None, full_buttons)
        };
        let list = div().flex_1().min_h_0().w_full().map(|list| {
            if configs {
                list.id("left-menu-configs")
                    .overflow_y_scroll()
                    .children(full_buttons)
                    .into_any_element()
            } else {
                list.children(self.left_pane.clone()).into_any_element()
            }
        });
        v_flex()
            .size_full()
            .children(self.workspace_card.clone())
            .children(tabs)
            .when(!tabbed, |this| this.children(full_buttons_flat))
            .child(list)
            .child(self.left_menu_foot(mode, native, cx))
    }

    /// ⌘1 and ⌘2: the left menu's Agents and Configs tabs.
    fn on_show_agents_tab(&mut self, _: &ShowAgentsTab, _: &mut Window, cx: &mut Context<Self>) {
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_left_menu_tab(MenuTab::Agents, cx)
        });
    }

    fn on_show_configs_tab(&mut self, _: &ShowConfigsTab, _: &mut Window, cx: &mut Context<Self>) {
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_left_menu_tab(MenuTab::Configs, cx)
        });
    }

    /// The left menu's foot, with its edge button.
    fn left_menu_foot(
        &self,
        mode: LeftPaneMode,
        native: Option<&NativeTheme>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shell = cx.weak_entity();
        let cycle: MenuAction = Rc::new(move |window, cx| {
            tracing::debug!(source = "edge button", "left menu cycle");
            let _ = shell.update(cx, |shell, cx| shell.cycle_left_menu(window, cx));
        });
        left_menu_foot(mode, native, cycle, cx)
    }

    /// The handle a hidden left menu leaves.
    fn left_menu_handle(&self, native: Option<&NativeTheme>, cx: &App) -> impl IntoElement {
        let chrome = self.services.chrome.downgrade();
        let open: MenuAction = Rc::new(move |_, cx| {
            tracing::debug!(source = "handle", "left menu open");
            let _ = chrome.update(cx, |chrome, cx| chrome.open_left_menu(cx));
        });
        left_menu_handle(native, open, cx)
    }

    /// The edge button: open, icons only, hidden. Hidden with the keyboard
    /// in the menu, the keyboard goes as with ⌘\.
    fn cycle_left_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.left_focus.contains_focused(window, cx);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.cycle_left_menu(cx));
        if held && self.services.chrome.read(cx).left_menu_hidden() {
            self.keyboard_off_the_menu(window, cx);
        }
    }

    /// Gives the keyboard to the open full view's entry, or the shell.
    fn keyboard_off_the_menu(&self, window: &mut Window, cx: &mut App) {
        let open = self.full_view(cx);
        let focus = open
            .and_then(|id| self.full_view_focus(id, cx))
            .unwrap_or_else(|| self.focus.clone());
        focus.focus(window, cx);
    }

    fn on_toggle_agents(&mut self, _: &ToggleAgentsPane, _: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(source = "shortcut", "left pane toggle");
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.toggle_left_pane(cx));
    }

    /// The width `left` is drawn at in `window`: fitted beside the right
    /// dock so the center keeps its minimum, never zero.
    fn fitted_left_width(&self, left: LeftPaneLayout, window: &Window, cx: &App) -> Pixels {
        let dock = self.dock.read(cx);
        let right_extent = if dock.is_dock_open(DockPlacement::Right) {
            dock.dock_size(DockPlacement::Right).unwrap_or(px(0.))
        } else {
            px(0.)
        };
        let available = window.viewport_size().width - px(RAIL_WIDTH);
        left_pane_extent(left, right_extent, available)
    }

    /// Follows a drag of the left pane's edge (expanded only). A move without
    /// the left button held means the mouse-up was missed: the drag ends
    /// there, so the pane never keeps following the pointer.
    fn on_left_pane_drag(
        &mut self,
        event: &DragMoveEvent<LeftPaneResize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.event.pressed_button != Some(MouseButton::Left) {
            tracing::debug!("left pane resize ended without a mouse-up");
            cx.stop_active_drag(window);
            return;
        }
        let mut layout = self.services.chrome.read(cx).left_pane_layout();
        if layout.mode != LeftPaneMode::Expanded {
            return;
        }
        layout.expanded_width = event.event.position.x - event.bounds.left();
        // The same fit as drawing: the center keeps its minimum width.
        let width = self.fitted_left_width(layout, window, cx);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_left_expanded_width(width, cx));
    }

    /// The page of the tab the host knows by `id` took the pointer or the keyboard: its tab
    /// becomes the active one, and its group the group last used.
    fn page_activated(&mut self, id: TabId, cx: &mut Context<Self>) {
        tracing::debug!(tab = id.0, "the shell was told a page was activated");
        let tabs = self.services.tabs.read(cx);
        let Some(tab) = tabs.tab_for(id) else {
            return;
        };
        if tabs.active_tab() != Some(tab) {
            tracing::debug!(tab = id.0, "a page made its tab the active one");
            crate::views::tabs_area::activate(&self.services, tab, cx);
        }
    }

    fn on_close_active_tab(
        &mut self,
        _: &CloseActiveTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Over a full view ⌘W closes the view, and no tab.
        if self.full_view(cx).is_some() {
            tracing::debug!(source = "shortcut", "close full view");
            self.close_full_view(window, cx);
            return;
        }
        let Some(active) = self.services.tabs.read(cx).active_tab() else {
            return;
        };
        tracing::debug!(source = "shortcut", agent = %active.agent(), "close tab");
        ShellDispatcher::dispatch(&self.services, Action::CloseTab(active), cx);
    }

    fn on_toggle_zoom(&mut self, _: &ToggleZoomTab, _: &mut Window, cx: &mut Context<Self>) {
        self.services
            .tabs
            .update(cx, |tabs, cx| tabs.toggle_zoom(cx));
    }

    /// Escape ends a zoom; with none, it goes on. A terminal and a chat's composer keep
    /// Escape for themselves (each binds it to `NoAction`), so it never reaches here from them.
    fn on_unzoom(&mut self, _: &UnzoomTab, _: &mut Window, cx: &mut Context<Self>) {
        let ended = self.services.tabs.update(cx, |tabs, cx| tabs.unzoom(cx));
        if !ended {
            cx.propagate();
        }
    }

    /// Whether a tab fills the window.
    pub fn zoomed(&self, cx: &App) -> bool {
        self.services.tabs.read(cx).zoomed().is_some()
    }

    /// Makes the dock follow the tabs' zoom: zoomed on the center's group while a tab is
    /// zoomed, which leaves the right dock out, and as it was otherwise. The layout is never
    /// touched, so it comes back exactly.
    fn follow_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.zoomed(cx);
        let zoomed = self.dock.read(cx).is_zoomed();
        if wanted == zoomed {
            return;
        }
        if wanted {
            let center = self
                .dock
                .read(cx)
                .layout(DockPlacement::Center)
                .and_then(first_group_of);
            if let Some(node) = center {
                self.dock
                    .update(cx, |dock, cx| dock.set_zoomed_in(node, window, cx));
            }
        } else {
            self.dock
                .update(cx, |dock, cx| dock.set_zoomed_out(window, cx));
        }
    }

    fn on_next_tab(&mut self, _: &NextTab, _: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(true, cx);
    }

    fn on_previous_tab(&mut self, _: &PreviousTab, _: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(false, cx);
    }

    /// Activates the tab after (or before) the active one in the order the
    /// tabs are drawn (each group's strip, the groups in turn), wrapping
    /// around; the model's order of the open tabs while the tabs' area holds
    /// none. Nothing without a tab.
    fn cycle_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = {
            let drawn = self.center.read(cx).tab_order(cx);
            let open = self.services.tabs.read(cx);
            let tabs = if drawn.is_empty() {
                open.tabs()
            } else {
                drawn.as_slice()
            };
            let at = open
                .active_tab()
                .and_then(|active| tabs.iter().position(|tab| *tab == active));
            match (tabs.len(), at) {
                (0, _) => None,
                (len, Some(at)) if forward => Some(tabs[(at + 1) % len]),
                (len, Some(at)) => Some(tabs[(at + len - 1) % len]),
                (len, None) => Some(tabs[if forward { 0 } else { len - 1 }]),
            }
        };
        if let Some(next) = next {
            self.leave_full_view(cx);
            tracing::debug!(source = "shortcut", agent = %next.agent(), "switch tab");
            crate::views::tabs_area::activate(&self.services, next, cx);
        }
    }

    fn on_toggle_settings(
        &mut self,
        _: &ToggleSettingsPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(source = "shortcut", entry = ?RailEntry::Settings, "rail select");
        self.select_rail_entry(RailEntry::Settings, window, cx);
    }

    fn on_toggle_feedback(
        &mut self,
        _: &ToggleFeedbackPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(source = "shortcut", entry = ?RailEntry::Feedback, "rail select");
        self.select_rail_entry(RailEntry::Feedback, window, cx);
    }

    fn on_toggle_intents(
        &mut self,
        _: &ToggleIntentsPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(source = "shortcut", entry = ?RailEntry::Intents, "rail select");
        self.select_rail_entry(RailEntry::Intents, window, cx);
    }

    fn on_larger_text(&mut self, _: &LargerText, _: &mut Window, cx: &mut Context<Self>) {
        self.services
            .appearance
            .update(cx, |appearance, cx| appearance.step_text_scale(true, cx));
    }

    fn on_smaller_text(&mut self, _: &SmallerText, _: &mut Window, cx: &mut Context<Self>) {
        self.services
            .appearance
            .update(cx, |appearance, cx| appearance.step_text_scale(false, cx));
    }

    fn on_actual_text_size(&mut self, _: &ActualTextSize, _: &mut Window, cx: &mut Context<Self>) {
        self.services
            .appearance
            .update(cx, |appearance, cx| appearance.reset_text_scale(cx));
    }

    fn schedule_layout_save(&mut self, cx: &mut Context<Self>) {
        if self.layout.is_none() {
            return;
        }
        // Replacing the task cancels the previous wait: a debounce.
        self.pending_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LAYOUT_SAVE_DELAY).await;
            let _ = this.update(cx, |this, cx| this.save_layout(cx));
        }));
    }

    /// Writes the dock layout and the window bounds, each unless it equals
    /// what was last written. Uses background coalesced persistence when active.
    fn save_layout(&mut self, cx: &App) {
        let Some(store) = &self.layout else {
            return;
        };
        let chrome = self.services.chrome.read(cx);
        let state = with_bottom_pane(
            with_left_pane(
                with_right_preferred(self.dock.read(cx).dump(cx), self.preferred_right),
                chrome.left_pane_layout(),
            ),
            chrome.bottom_layout(),
        );
        if self.last_saved_layout.as_ref() != Some(&state) {
            if let Some(worker) = &self.persistence {
                match store.save_bytes(&state) {
                    Ok(bytes) => {
                        worker.enqueue(
                            store.home().to_path_buf(),
                            LAYOUT_FILE_NAME.to_string(),
                            bytes,
                            Some(Box::new(move |err| {
                                tracing::warn!(kind = ?err.kind(), "cannot save the dock layout");
                            })),
                        );
                        self.last_saved_layout = Some(state);
                    }
                    Err(e) => {
                        tracing::warn!(kind = ?e.kind(), "cannot serialize the dock layout");
                    }
                }
            } else {
                match store.save(&state) {
                    Ok(()) => {
                        tracing::debug!("saved the dock layout");
                        self.last_saved_layout = Some(state);
                    }
                    Err(e) => tracing::warn!(kind = ?e.kind(), "cannot save the dock layout"),
                }
            }
        }
        let Some(place) = &self.window_place else {
            return;
        };
        if self.last_saved_window.as_ref() != Some(place) {
            if let Some(worker) = &self.persistence {
                match store.save_window_bytes(place) {
                    Ok(bytes) => {
                        worker.enqueue(
                            store.home().to_path_buf(),
                            WINDOW_FILE_NAME.to_string(),
                            bytes,
                            Some(Box::new(move |err| {
                                tracing::warn!(kind = ?err.kind(), "cannot save the window bounds");
                            })),
                        );
                        self.last_saved_window = Some(place.clone());
                    }
                    Err(e) => {
                        tracing::warn!(kind = ?e.kind(), "cannot serialize the window bounds");
                    }
                }
            } else {
                match store.save_window(place) {
                    Ok(()) => {
                        tracing::debug!("saved the window bounds");
                        self.last_saved_window = Some(place.clone());
                    }
                    Err(e) => tracing::warn!(kind = ?e.kind(), "cannot save the window bounds"),
                }
            }
        }
    }

    fn tell_right_dock_open(&self, cx: &mut App) {
        let open = self.dock.read(cx).is_dock_open(DockPlacement::Right);
        self.services
            .chrome
            .update(cx, |chrome, cx| chrome.set_right_dock_open(open, cx));
    }
}

/// Makes the dock pane `id` the features registered and adds it to `made`.
/// A pane the shell needs that no feature registered is a mistake: logged
/// as an error, and a failure in a debug build.
fn made_dock_pane(
    registry: &Registry,
    id: PaneId,
    made: &mut Vec<(PaneId, DockPane)>,
    window: &mut Window,
    cx: &mut App,
) {
    match registry.dock_pane_view(id) {
        Some(make) => made.push((id, make(window, cx))),
        None => {
            tracing::error!(pane = id.0, "no dock pane registered");
            debug_assert!(false, "no dock pane registered: {}", id.0);
        }
    }
}

/// Makes the rail buttons the features draw themselves. The Feedback entry
/// needs one: none registered is a mistake, logged as an error, and a
/// failure in a debug build.
fn made_own_buttons(
    registry: &Registry,
    window: &mut Window,
    cx: &mut App,
) -> Vec<(PaneId, OwnButton)> {
    let own_buttons = registry.make_own_buttons(window, cx);
    if !own_buttons
        .iter()
        .any(|(pane, _)| *pane == RailEntry::Feedback.pane())
    {
        tracing::error!("no button of its own for the Feedback entry");
        debug_assert!(false, "no button of its own for the Feedback entry");
    }
    own_buttons
}

/// Makes the bottom pane's views, Changes and Alerts, in that order. One no
/// feature registered is a mistake, logged as an error, and a failure in a
/// debug build.
fn made_bottom_views(
    registry: &Registry,
    window: &mut Window,
    cx: &mut App,
) -> Vec<(PaneId, BottomView)> {
    let mut bottom_views = Vec::new();
    for id in [CHANGES_PANE, ALERTS_PANE] {
        match registry
            .bottom_view_of(id)
            .and_then(|make| make(window, cx))
        {
            Some(view) => bottom_views.push((id, view)),
            None => {
                tracing::error!(pane = id.0, "no bottom view registered");
                debug_assert!(false, "no bottom view registered: {}", id.0);
            }
        }
    }
    bottom_views
}

/// The dock pane `id` among `panes`.
fn dock_pane_of(panes: &[(PaneId, DockPane)], id: PaneId) -> Option<&DockPane> {
    panes
        .iter()
        .find(|(pane, _)| *pane == id)
        .map(|(_, pane)| pane)
}

/// Logs as an error, and fails a debug build, each callback the shell calls
/// that no feature registered.
fn check_callbacks(registry: &Registry) {
    let missing = [
        ("open intent", registry.open_intent().is_none()),
        (
            "agent tool buttons",
            registry.agent_tool_buttons().is_none(),
        ),
        ("bottom tool", registry.bottom_tool().is_none()),
        ("center tabs", registry.center_tabs_of().is_none()),
        ("right tool", registry.right_tool().is_none()),
        ("rail marks", registry.rail_marks().is_none()),
    ];
    for (callback, _) in missing.iter().filter(|(_, missing)| *missing) {
        tracing::error!(callback, "no callback registered");
        debug_assert!(false, "no callback registered: {callback}");
    }
    let (made, told) = (registry.watch_ids(), registry.news_ids());
    let watches = [OPERATIONS_WATCH, RUNS_WATCH, ALERTS_WATCH, HOSTS_WATCH];
    let missing = watches.iter().filter(|id| !made.contains(id));
    let news = [RUNS_WATCH, OPERATIONS_WATCH];
    let untold = news.iter().filter(|id| !told.contains(id));
    for id in missing.chain(untold) {
        tracing::error!(watch = id.0, "a watch or its news not registered");
        debug_assert!(false, "a watch or its news not registered: {}", id.0);
    }
}

/// The agent's tools that live in the right dock, in the rail's order: every tool but those
/// that open a center tab.
fn docked_tools() -> impl Iterator<Item = AgentTool> {
    AgentTool::ALL
        .into_iter()
        .filter(|tool| !tool.opens_a_tab())
}

/// The right-dock rail entry that opens the pane `pane`; a pane no entry
/// opens is a mistake, logged as an error (and a failure in a debug build).
fn rail_entry_of(pane: PaneId) -> Option<RailEntry> {
    let entry = RailEntry::ALL
        .iter()
        .copied()
        .chain(AgentTool::ALL.map(RailEntry::Agent))
        .find(|entry| entry.pane() == pane);
    if entry.is_none() {
        tracing::error!(pane = pane.0, "no rail entry opens this pane");
        debug_assert!(false, "no rail entry opens this pane: {}", pane.0);
    }
    entry
}

/// The panel of `entry`'s pane in `panels`.
fn panel_of(panels: &[(RailEntry, PanelId)], entry: RailEntry) -> Option<PanelId> {
    panels
        .iter()
        .find(|(held, _)| *held == entry)
        .map(|(_, panel)| *panel)
}

/// The right dock's width for `preferred` beside the left pane `left` in
/// `window`. The left pane counts as drawn with the right dock at its minimum,
/// which is its remembered width unless the window is too small for both.
fn fit_right(left: LeftPaneLayout, preferred: Pixels, window: &Window) -> Pixels {
    let width = window.viewport_size().width;
    let left_drawn = left_pane_extent(left, MIN_DOCK_SIZE, width - px(RAIL_WIDTH));
    fitted_right_width(preferred, width, left_drawn)
}

/// The window's place and content size on its display, as saved (`None`
/// while fullscreen).
fn window_place(window: &Window, cx: &App) -> Option<SavedWindow> {
    let display = window
        .display(cx)
        .and_then(|display| display.uuid().ok())
        .map(|uuid| uuid.to_string());
    saved_window(window.window_bounds(), window.viewport_size(), display)
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shell = cx.entity().downgrade();
        let on_select = move |entry, window: &mut Window, cx: &mut App| {
            tracing::debug!(source = "rail", ?entry, "rail select");
            let _ = shell.update(cx, |this, cx| this.select_rail_entry(entry, window, cx));
        };
        let on_close = {
            let shell = cx.entity().downgrade();
            move |entry, window: &mut Window, cx: &mut App| {
                tracing::debug!(source = "rail", ?entry, "rail close");
                let _ = shell.update(cx, |this, cx| this.close_rail_entry(entry, window, cx));
            }
        };
        let shell = cx.entity().downgrade();
        let on_open = {
            let shell = cx.entity().downgrade();
            move |pane: PaneId, window: &mut Window, cx: &mut App| {
                if pane == CHANGES_PANE {
                    tracing::debug!(source = "rail", "changes select");
                    let _ = shell.update(cx, |this, cx| this.select_changes(window, cx));
                } else if pane == ALERTS_PANE {
                    tracing::debug!(source = "rail", "alerts select");
                    let _ = shell.update(cx, |this, cx| this.select_alerts(window, cx));
                } else if let Some(entry) = RailEntry::parse(pane.0) {
                    tracing::debug!(source = "rail", ?entry, "rail select");
                    let _ = shell.update(cx, |this, cx| this.select_rail_entry(entry, window, cx));
                }
            }
        };
        let on_tool = move |id: &str, window: &mut Window, cx: &mut App| {
            tracing::debug!(source = "rail", "rail select");
            let _ = shell.update(cx, |this, cx| this.select_tool(id, window, cx));
        };
        let chrome_weak = self.services.chrome.downgrade();
        let on_update = move |_: &mut Window, cx: &mut App| {
            tracing::debug!(source = "title bar", "update chip");
            let _ = chrome_weak.update(cx, |chrome, cx| chrome.install_update(cx));
        };
        let (expanded, left_layout, bottom, changes_shown, alerts_shown, update_state) = {
            let chrome = self.services.chrome.read(cx);
            (
                chrome.left_pane_mode() == LeftPaneMode::Expanded,
                chrome.left_pane_layout(),
                chrome.bottom_layout(),
                chrome.changes_shown(),
                chrome.alerts_shown(),
                chrome.update_state().clone(),
            )
        };
        let has_active_tab = self.services.tabs.read(cx).active_agent().is_some();
        // A zoomed tab fills the window: the panes around the dock are not drawn.
        let zoomed = self.zoomed(cx);
        let annotating = self.overlay.is_some();
        let left_width = self.fitted_left_width(left_layout, window, cx);
        let native = self.services.appearance.read(cx).shared_native_theme();
        // A full view open takes everything right of the left pane.
        let full_open = self.full_view(cx);
        let full_pane = full_open.and_then(|id| self.full_view_drawn(id));
        let on_full_view: OnFullView = {
            let shell = cx.entity().downgrade();
            Rc::new(move |id, window: &mut Window, cx: &mut App| {
                let _ = shell.update(cx, |this, cx| this.press_full_view(id, window, cx));
            })
        };
        let full_buttons = full_view_buttons(
            self.full_view_buttons(cx),
            !expanded,
            native.as_deref(),
            &on_full_view,
            cx,
        );
        let rail_active = self.rail_active(cx);
        let shown = self.shown_tools(cx);
        let marks = self
            .registry
            .rail_marks()
            .map(|marks| marks(cx))
            .unwrap_or_default();
        let tools = self
            .registry
            .plugin_tools()
            .map(|tools| (tools.rail)(&marks, &shown, cx))
            .unwrap_or_default();
        // Pure read: BottomPane views are materialized eagerly on show / plugin sync.
        let bottom_view: Option<AnyView> = if bottom.open && changes_shown {
            self.bottom_view(CHANGES_PANE).map(|view| view.view.clone())
        } else if bottom.open && alerts_shown {
            self.bottom_view(ALERTS_PANE).map(|view| view.view.clone())
        } else {
            bottom
                .open
                .then(|| self.shown_bottom_tool(cx))
                .flatten()
                .and_then(|id| self.bottom_pane.read(cx).existing(&id))
        };
        let rem = window.rem_size();
        let main_row =
            window.viewport_size().height - title_bar_height(rem) - status_bar_height(rem);
        let bottom_height = bottom_pane_extent(bottom.height, main_row);
        let (left_surface, _) = region_paint(native.as_deref(), Region::LeftPane, cx);
        let left_hidden = left_layout.hidden;
        let left_pane = div()
            .id(LEFT_PANE_ID)
            .test_support()
            .track_focus(&self.left_focus)
            .relative()
            .flex_none()
            .h_full()
            .w(left_width)
            .overflow_hidden()
            .bg(left_surface)
            // The card, when set, the full views' buttons, then the agents
            // pane in the rest.
            .child(self.left_menu_body(full_buttons, left_layout.mode, native.as_deref(), cx))
            // Only an expanded pane resizes; a compact one is a fixed strip.
            .when(expanded, |this| {
                this.child(
                    resize_handle(LEFT_PANE_RESIZE_ID, Axis::Horizontal)
                        .inside(HandleEdge::Trailing)
                        // No hairline between the pane and the center.
                        .with_appearance(unpainted_handle())
                        .on_drag(LeftPaneResize, |drag, _, _, cx| {
                            cx.stop_propagation();
                            cx.new(|_| drag.clone())
                        }),
                )
            });
        // Hidden, the menu leaves its handle; zoomed, neither is drawn.
        let left_pane = if left_hidden {
            self.left_menu_handle(native.as_deref(), cx)
                .into_any_element()
        } else {
            left_pane.into_any_element()
        };
        let body = match full_pane {
            Some(view) => {
                let banner = self.services.connection.read(cx).banner(cx);
                h_flex().flex_1().min_h_0().w_full().child(left_pane).child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .children(banner.map(|vm| connection_banner(&self.services, &vm, cx)))
                        .child(div().flex_1().min_h_0().w_full().child(view)),
                )
            }
            None => h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .when(!zoomed, |body| body.child(left_pane))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .on_drag_move(cx.listener(Self::on_bottom_pane_drag))
                        .child(div().flex_1().min_h_0().w_full().child(self.dock.clone()))
                        .when_some(bottom_view.filter(|_| !zoomed), |this, view| {
                            this.child(bottom_pane(view, bottom_height))
                        }),
                )
                .when(!zoomed, |body| {
                    body.child(rail(
                        RailEntries {
                            entries: self.registry.rail_entries(),
                            shown: |pane| {
                                if pane == CHANGES_PANE {
                                    changes_shown && bottom.open
                                } else if pane == ALERTS_PANE {
                                    alerts_shown && bottom.open
                                } else {
                                    rail_active.is_some_and(|entry| entry.pane() == pane)
                                }
                            },
                            on_open,
                            own_buttons: self
                                .own_buttons
                                .iter()
                                .map(|(pane, button)| {
                                    (*pane, button.view.clone().into_any_element())
                                })
                                .collect(),
                        },
                        rail_active,
                        (on_select, on_close),
                        self.agent_tool_buttons(native.as_deref(), cx),
                        tools,
                        on_tool,
                        native.as_deref(),
                        cx,
                    ))
                }),
        };
        let status_msg = {
            let chrome = self.services.chrome.read(cx);
            self.services.connection.read(cx).status_message(chrome, cx)
        };
        crate::views::overlay::sync_dialog_occlusion(window, cx);
        v_flex()
            .id("shell")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            // Not while the annotator covers the window: its keys and menu
            // items would act on what is hidden under it (macOS greys out an
            // item whose action has no handler). Quit is the app's.
            .when(!annotating, |this| {
                this.on_action(cx.listener(Self::on_toggle_agents))
                    .on_action(cx.listener(Self::on_toggle_left_menu))
                    .on_action(cx.listener(Self::on_show_agents_tab))
                    .on_action(cx.listener(Self::on_show_configs_tab))
                    .on_action(cx.listener(Self::on_toggle_settings))
                    .on_action(cx.listener(Self::on_toggle_feedback))
                    .on_action(cx.listener(Self::on_toggle_intents))
                    .on_action(cx.listener(Self::on_next_tab))
                    .on_action(cx.listener(Self::on_previous_tab))
                    .on_action(cx.listener(Self::on_toggle_zoom))
                    .on_action(cx.listener(Self::on_unzoom))
            })
            // Only with a tab to close, so the menu's Close Tab is disabled
            // otherwise (macOS asks whether the action is available).
            .when(
                (has_active_tab || full_open.is_some()) && !annotating,
                |this| this.on_action(cx.listener(Self::on_close_active_tab)),
            )
            // The text size is the whole window's, the annotator's too, so
            // its keys act while it is open.
            .on_action(cx.listener(Self::on_larger_text))
            .on_action(cx.listener(Self::on_smaller_text))
            .on_action(cx.listener(Self::on_actual_text_size))
            .on_drag_move(cx.listener(Self::on_left_pane_drag))
            .relative()
            .size_full()
            .child(title_bar(
                native.as_deref(),
                update_button(&update_state),
                on_update,
                cx,
            ))
            .child(body)
            .child(status_bar(status_msg, native.as_deref(), cx))
            // Last, so it covers everything above.
            .when_some(self.overlay(), |this, overlay| {
                this.child(div().absolute().inset_0().occlude().child(overlay))
            })
    }
}
