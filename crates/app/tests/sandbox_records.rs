//! Headless checks of the bar's record line and the record sheet, through gpui-kit's
//! `test-support`. The reads of an agent's sandbox records are answered by `FakeSandboxes`,
//! so no daemon runs.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import would bring in
//! GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;

use common::sandboxes::{FakeSandboxes, SandboxCall};
use common::ui::{fake_connection, open_shell_options};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_core::agent::{Agent, Repo};
use smithagents_core::ids::AgentId;

fn connected(agents: Vec<Agent>, repos: Vec<Repo>) -> ShellModel {
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents,
        repos,
        latest_seq: 1,
    });
    model.apply(Action::ConnectionChanged(Connection::Connected));
    model
}

/// The shell's options: these agents and repositories, `fake` for the record reads.
fn with_sandboxes(agents: Vec<Agent>, repos: Vec<Repo>, fake: &Rc<FakeSandboxes>) -> ShellOptions {
    ShellOptions {
        model: connected(agents, repos),
        sandbox_commands: Some(fake.clone()),
        connection_info: Some(fake_connection()),
        ..Default::default()
    }
}

/// Opens the shell from `options` in a 1200x800 window and draws a frame.
fn open_bar(
    cx: &mut TestAppContext,
    options: ShellOptions,
) -> (WindowHandle<Root>, Entity<ShellState>) {
    // A dialog closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, shell) = open_shell_options(cx, options, (1200., 800.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap_or_else(|e| panic!("the window: {e}"));
    (window, state)
}

#[gpui_kit::test]
fn the_injected_sandbox_commands_are_the_shell_s(cx: &mut TestAppContext) {
    let fake = Rc::new(FakeSandboxes::default());
    let (_window, state) = open_bar(cx, with_sandboxes(vec![], vec![], &fake));
    let id = AgentId::new();
    let asked = state.read_with(cx, |state, _| {
        state
            .sandbox_commands()
            .map(|commands| commands.sandbox_records(id, 1))
    });
    assert!(asked.is_some(), "no sandbox commands");
    assert_eq!(
        *fake.calls.borrow(),
        [SandboxCall::Records {
            agent: id,
            limit: 1
        }]
    );
}
