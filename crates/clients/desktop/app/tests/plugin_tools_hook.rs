//! The rail's plugin tools come through the registry's hook
//! (`Registry::on_plugin_tools`), and nowhere else: a stand-in hook,
//! registered after the app's own, gives the rail a tool no plugin lists,
//! and a click on it opens it where the stand-in places it (the bottom
//! pane).
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::app_root::Features;
use helmsmith_desktop_app::app::registry::{PluginTools, Registry, ShellParts, ToolPlace};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellServices;
use helmsmith_desktop_app::app::tool_icons::ToolIcon;
use helmsmith_desktop_app::app::views::rail::RailTool;
use helmsmith_desktop_app::{ShellOptions, FEATURES};

/// The stand-in tool's full id; no plugin lists it.
const STAND_IN: &str = "stand-in:tool";
/// The element id of its rail button.
const STAND_IN_BUTTON: &str = "stand-in-tool-button";

/// The app's features, with a stand-in plugin-tools hook registered after
/// them: one tool on the rail, opened in the bottom pane.
fn with_stand_in_tools(
    registry: &mut Registry,
    services: &ShellServices,
    parts: ShellParts,
    cx: &mut App,
) {
    (FEATURES.all)(registry, services, parts, cx);
    registry.on_plugin_tools(PluginTools {
        rail: Box::new(|_, shown, _| {
            vec![RailTool {
                id: STAND_IN.into(),
                button_id: STAND_IN_BUTTON.into(),
                dot_id: "stand-in-tool-dot".into(),
                label: "Stand-in tool".into(),
                icon: ToolIcon::Generic,
                mark: None,
                selected: shown.iter().any(|id| id == STAND_IN),
            }]
        }),
        placement: Box::new(|id, _| (id == STAND_IN).then_some(ToolPlace::Bottom)),
    });
}

/// Opens a shell with `features`, offline, and draws a frame.
fn open(cx: &mut TestAppContext, features: Features) -> (WindowHandle<Root>, Entity<Shell>) {
    let options = ShellOptions {
        features: Some(features),
        ..Default::default()
    };
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    frame(cx, window);
    (window, shell)
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
}

/// Whether the element `id` was drawn in the last frame.
fn drawn(cx: &mut TestAppContext, window: WindowHandle<Root>, id: &str) -> bool {
    let id = ElementId::from(id.to_owned());
    let mut seen = false;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        seen = window.try_find(id).is_some_and(|button| button.visible());
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    seen
}

#[gpui_kit::test]
fn the_rail_draws_the_tools_the_hook_gives(cx: &mut TestAppContext) {
    let (window, _shell) = open(cx, FEATURES);
    assert!(
        !drawn(cx, window, STAND_IN_BUTTON),
        "with the app's own hook, no plugin lists the stand-in"
    );

    let mut features = FEATURES;
    features.all = with_stand_in_tools;
    let (window, _shell) = open(cx, features);
    assert!(
        drawn(cx, window, STAND_IN_BUTTON),
        "the rail draws the tool the hook gives"
    );
}

#[gpui_kit::test]
fn a_tool_opens_where_the_hook_places_it(cx: &mut TestAppContext) {
    let mut features = FEATURES;
    features.all = with_stand_in_tools;
    let (window, shell) = open(cx, features);
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(ElementId::from(STAND_IN_BUTTON.to_owned()), cx);
    })
    .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    frame(cx, window);
    let chrome = shell.read_with(cx, |shell, _| shell.services().chrome.clone());
    assert_eq!(
        chrome.read_with(cx, |chrome, _| chrome.bottom_tool()),
        Some(STAND_IN.to_owned()),
        "the click opened the tool in the bottom pane, where the hook places it"
    );
}
