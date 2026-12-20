//! What three Settings sections are told of: each when only one of the
//! states it draws changes. Made with the services of a shell the app's
//! features made, as the sections are in the app. And Agent defaults, as
//! the app's Settings made it: told when a group it draws is.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use common::panes::operations_watch;
use common::ui::open_shell;
use gpui_kit::{AppContext as _, Entity, Subscription, TestAppContext};
use helmsmith_desktop_app::accessors::{AgentsOf, IntentsOf, SignInsOf};
use helmsmith_desktop_app::app::model::ShellModel;
use helmsmith_desktop_app::app::registry::{Call, Read};
use helmsmith_desktop_app::app::shell_state::ShellServices;
use helmsmith_desktop_app::app::views::settings::{
    AgentDefaultsSection, AgentProgramsGroup, DefaultsCoordinator, ProgramsReads,
    RepositoriesReads, RepositoriesSection, SandboxRoutes, WriteDefaults,
};
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::limits::LimitsStatus;

/// The services of an offline shell, with nothing loaded.
fn services(cx: &mut TestAppContext) -> ShellServices {
    let (_window, shell) = open_shell(cx, ShellModel::new());
    cx.run_until_parked();
    shell.read_with(cx, |shell, _| shell.services().clone())
}

/// Counts the notifications of `view` for as long as the subscription is
/// kept.
fn notifications<V: 'static>(
    cx: &mut TestAppContext,
    view: &Entity<V>,
) -> (Rc<Cell<u32>>, Subscription) {
    let told = Rc::new(Cell::new(0));
    let counted = told.clone();
    let subscription = cx.update(|cx| cx.observe(view, move |_, _| counted.set(counted.get() + 1)));
    (told, subscription)
}

/// A limits status in a state of its own, so that a change of it is the
/// only change.
struct OwnLimits(Option<LimitsStatus>);

/// Agent defaults in a state of their own, so that a change of them is the
/// only change.
struct OwnDefaults(Option<AgentDefaults>);

/// A writer for a coordinator whose section never changes the defaults
/// here: it has no command to send them with.
fn sends_nothing() -> WriteDefaults {
    Rc::new(|_, _| None)
}

#[gpui_kit::test]
fn the_group_is_told_when_only_the_limits_it_draws_change(cx: &mut TestAppContext) {
    let services = services(cx);
    let limits = cx.update(|cx| cx.new(|_| OwnLimits(None)));
    let cx = cx.add_empty_window();
    let group = cx.update(|window, cx| {
        let reads = ProgramsReads {
            programs: Read::new(&services.intents(), |intents| intents.programs(), cx),
            defaults: Read::new(&services.agents(), |agents| agents.agent_defaults(), cx),
            limits: Read::new(&limits, |own| own.0.as_ref(), cx),
            sign_ins: Read::new(&services.sign_ins(), |sign_ins| sign_ins.sign_ins(), cx),
            // Here only what the group is told counts: its Try again sends nothing.
            try_again: Call::new(|_, _| None),
        };
        let defaults = reads.defaults.clone();
        let connection = services.connection.clone();
        let coordinator =
            cx.new(|cx| DefaultsCoordinator::new(defaults, connection, sends_nothing(), cx));
        cx.new(|cx| AgentProgramsGroup::new(&services, reads, coordinator, window, cx))
    });
    let (told, _told) = notifications(cx, &group);
    limits.update(cx, |_, cx| cx.notify());
    assert!(told.get() > 0, "a change of the limits drawn was not told");
}

/// The routes' defaults half: new defaults may hold other routes, or have
/// dropped the one the editor is open on, so the list is told.
#[gpui_kit::test]
fn the_routes_are_told_when_only_the_defaults_change(cx: &mut TestAppContext) {
    let services = services(cx);
    let defaults = cx.update(|cx| cx.new(|_| OwnDefaults(None)));
    let cx = cx.add_empty_window();
    let routes = cx.update(|window, cx| {
        let programs = Read::new(&services.intents(), |intents| intents.programs(), cx);
        let own = Read::new(&defaults, |own| own.0.as_ref(), cx);
        let sign_ins = Read::new(&services.sign_ins(), |sign_ins| sign_ins.sign_ins(), cx);
        let connection = services.connection.clone();
        let coordinator =
            cx.new(|cx| DefaultsCoordinator::new(own.clone(), connection, sends_nothing(), cx));
        cx.new(|cx| {
            SandboxRoutes::new(
                &services,
                (programs, own),
                sign_ins,
                coordinator,
                window,
                cx,
            )
        })
    });
    let (told, _told) = notifications(cx, &routes);
    defaults.update(cx, |_, cx| cx.notify());
    assert!(told.get() > 0, "a change of the defaults was not told");
}

#[gpui_kit::test]
fn the_section_is_told_when_only_the_defaults_it_draws_change(cx: &mut TestAppContext) {
    let services = services(cx);
    let defaults = cx.update(|cx| cx.new(|_| OwnDefaults(None)));
    let cx = cx.add_empty_window();
    let section = cx.update(|window, cx| {
        let reads = RepositoriesReads {
            repos: Read::new(&services.agents(), |agents| Some(agents.repos()), cx),
            feedback: Read::new(
                &services.intents(),
                |intents| intents.feedback_settings(),
                cx,
            ),
            defaults: Read::new(&defaults, |own| own.0.as_ref(), cx),
            set_feedback_settings: Call::new(|_, _| None),
            add_repo: Call::new(|_, _| None),
            set_source_control: Call::new(|_, _| None),
        };
        cx.new(|cx| RepositoriesSection::new(&services, reads, window, cx))
    });
    let (told, _told) = notifications(cx, &section);
    defaults.update(cx, |_, cx| cx.notify());
    assert!(
        told.get() > 0,
        "a change of the defaults drawn was not told"
    );
}

/// The operations' caps group, which Agent defaults draws, follows the
/// operations' watch; the section follows none of it but the group. So a
/// change of the watch alone reaches the section only by the group.
#[gpui_kit::test]
fn agent_defaults_is_told_when_its_caps_group_is(cx: &mut TestAppContext) {
    let (_window, shell) = open_shell(cx, ShellModel::new());
    cx.run_until_parked();
    let (section, watch) = shell.read_with(cx, |shell, cx| {
        let section = shell
            .settings_pane()
            .read(cx)
            .section_view::<AgentDefaultsSection>()
            .unwrap_or_else(|| panic!("Settings registers its Agent defaults section"));
        (section, operations_watch(shell))
    });
    let (told, _told) = notifications(cx, &section);
    watch.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(
        told.get() > 0,
        "a change of the caps group was not told to Agent defaults"
    );
}
