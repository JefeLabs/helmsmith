//! The app registers every feature with the shell in today's order: the
//! rail's entries, then Settings' sections, as they were drawn before the
//! shell knew no feature.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use common::ui::open_shell;
use gpui_kit::{AppContext as _, TestAppContext, WindowOptions};
use helmsmith_desktop_app::app::model::ShellModel;
use helmsmith_desktop_app::app::registry::{Registry, ShellHandle, ShellParts};
use helmsmith_desktop_app::app::shell::{Shell, ShellOptions};
use helmsmith_desktop_app::app::shell_state::Given;
use helmsmith_desktop_app::register::register_all;

/// The rail's entries, top to bottom, by the feature that registers each.
const TODAY_RAIL_ORDER: [&str; 5] = ["shell", "feedback", "intents", "plugins", "monitors"];

/// Settings' sections, top to bottom, by their ids.
const TODAY_SETTINGS_ORDER: [&str; 8] = [
    "appearance",
    "agent_defaults",
    "skill_packs",
    "sign_ins",
    "secrets",
    "repositories",
    "limits",
    "prompt_operations",
];

#[gpui_kit::test]
fn every_feature_registers_in_today_s_order(cx: &mut TestAppContext) {
    // A shell gives the services registration needs. Registering again on
    // them makes a second set of the features' keepers beside the shell's;
    // only the new registry's entries are read.
    let (window, shell) = open_shell(cx, ShellModel::default());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    let (rail, settings) = window
        .update(cx, |_, _, cx| {
            let nothing: ShellHandle = Rc::new(|_, _, _| {});
            let parts = ShellParts {
                focus: cx.focus_handle(),
                notifier: None,
                shell: nothing,
                given: Given::default(),
            };
            let mut registry = Registry::default();
            register_all(&mut registry, &services, parts, cx);
            let rail: Vec<&str> = registry
                .rail_entries()
                .iter()
                .map(|entry| entry.feature.0)
                .collect();
            let settings: Vec<&str> = registry
                .settings_entries()
                .iter()
                .map(|entry| entry.id)
                .collect();
            (rail, settings)
        })
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    assert_eq!(rail, TODAY_RAIL_ORDER);
    assert_eq!(settings, TODAY_SETTINGS_ORDER);
}

/// Settings' Data folder section is registered, last, only in an app given
/// its data folder ([`DataFolderMove`], which only `run` sets): never in a
/// test's app, so the order above is every test's.
#[gpui_kit::test]
fn the_data_folder_section_comes_last_in_an_app_given_its_data_folder(cx: &mut TestAppContext) {
    use helmsmith_desktop_app::app::data_folder::DataFolderMove;
    use helmsmith_desktop_model::data_folder::DataFolder;
    use helmsmith_protocol::daemon::HomeKind;
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (window, shell) = open_shell(cx, ShellModel::default());
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    let settings = window
        .update(cx, |_, _, cx| {
            cx.set_global(DataFolderMove {
                folder: DataFolder {
                    user_home: tmp.path().join("user"),
                    kind: HomeKind::New,
                },
                app_home: tmp.path().join("user").join(".helmsmith").join("runtime"),
                daemon_bin: tmp.path().join("no-helmsmithd"),
                root: None,
            });
            let nothing: ShellHandle = Rc::new(|_, _, _| {});
            let parts = ShellParts {
                focus: cx.focus_handle(),
                notifier: None,
                shell: nothing,
                given: Given::default(),
            };
            let mut registry = Registry::default();
            register_all(&mut registry, &services, parts, cx);
            let settings: Vec<&str> = registry
                .settings_entries()
                .iter()
                .map(|entry| entry.id)
                .collect();
            settings
        })
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    let today = TODAY_SETTINGS_ORDER.len();
    assert_eq!(settings[..today], TODAY_SETTINGS_ORDER);
    assert_eq!(settings[today..], ["data_folder"]);
}

/// The shell registers only what it is given: a shell made with no
/// features is a mistake, reported as soon as it is made (before it reads
/// anything of the system's). The report is a `debug_assert!`, so a
/// release build skips this test.
#[gpui_kit::test]
#[cfg_attr(not(debug_assertions), ignore = "the report is a debug_assert!")]
#[should_panic(expected = "a shell was made with no features to register")]
fn a_shell_made_with_no_features_is_a_mistake(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        helmsmith_desktop_app::init(cx);
        let _ = gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Shell::new(ShellOptions::default(), window, cx))
        });
    });
}

/// Settings' Data folder section, with nothing to offer after a restart:
/// Done's sentence while a sign-in still signs in from a folder kept in the
/// old folder, and only that the data is in Helmsmith's folder before the
/// sign-ins are known.
#[gpui_kit::test]
fn the_data_folder_section_keeps_done_s_sentence_while_a_kept_folder_is_stored(
    cx: &mut TestAppContext,
) {
    use common::sign_ins::{claude_row, overview};
    use helmsmith_desktop_app::accessors::SignInsOf as _;
    use helmsmith_desktop_app::app::data_folder::DataFolderMove;
    use helmsmith_desktop_app::app::model::Action;
    use helmsmith_desktop_app::app::views::workspaces::move_card::data_folder_section;
    use helmsmith_desktop_model::data_folder::{DataFolder, FORGOTTEN_TEXT, NOTHING_TEXT};
    use helmsmith_protocol::daemon::HomeKind;
    use helmsmith_protocol::sign_ins::{KeptFolder, SignInChoice, SignInsOverview};
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (window, shell) = open_shell(cx, ShellModel::default());
    let (services, state) = shell.read_with(cx, |shell, _| {
        (shell.services().clone(), shell.state().clone())
    });
    let section = window
        .update(cx, |_, _, cx| {
            cx.set_global(DataFolderMove {
                folder: DataFolder {
                    user_home: tmp.path().join("user"),
                    kind: HomeKind::New,
                },
                app_home: tmp.path().join("user").join(".helmsmith").join("runtime"),
                daemon_bin: tmp.path().join("no-helmsmithd"),
                root: None,
            });
            data_folder_section(
                services.appearance.downgrade(),
                services.sign_ins(),
                services.chrome.downgrade(),
                cx,
            )
        })
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();
    let settled = |cx: &mut TestAppContext| section.read_with(cx, |card, cx| card.settled(cx));
    assert_eq!(settled(cx), NOTHING_TEXT);
    let mut row = claude_row(SignInChoice::OwnFolder, &[]);
    if let Some(agents) = row.agents.as_mut() {
        agents.kept = Some(KeptFolder::There);
    }
    let kept = SignInsOverview {
        sign_ins: vec![row],
        ..overview(15)
    };
    state.update(cx, |state, cx| {
        state.dispatch(Action::SignInsLoaded(kept), cx)
    });
    cx.run_until_parked();
    assert_eq!(settled(cx), FORGOTTEN_TEXT);
}
