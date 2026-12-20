//! What the Agent programs group of Settings, Agent defaults logs: never a
//! path, a machine's name, a model chosen, an install's item or spec, or a
//! sentence the daemon said, through Check again (refused), a model chosen
//! (refused), an install asked, confirmed and answered, and Try again
//! (answered). Headless (`#[gpui_kit::test]`): no daemon, no real window,
//! nothing installed.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread. The
//! capture is the process's global subscriber at TRACE, as the app sets its
//! own. No failure message here prints the log: it is what is searched.

mod common;

use std::io;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use common::intents::{fixed_clock, model_with, FakeIntents};
use common::programs::{held, probing, program_entry, status_of, FakePrograms, ProgramCall};
use common::sign_ins::{FakeSignIns, SignInCall, SignInReply};
use common::steps::{click, frame};
use common::ui::open_shell_options;
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::app_state::AppStateStore;
use helmsmith_desktop_app::app::model::Action;
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::views::settings::{
    model_item_id, program_part_id, ProgramPart, INSTALL_CONFIRM_ID, PROGRAMS_CHECK_ID,
};
use helmsmith_desktop_app::app::workspaces::{Place, Runtime, SshRuntime, Workspace, WorkspaceId};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::plugin::{InstallAnswer, InstallItem, InstallPlan, PluginStatus};
use helmsmith_protocol::program::{HoldReason, ModelOption, ProgramState, ProgramsStatus};
use helmsmith_runtime_ssh::Destination;

/// The height every Settings test window gives the Program menu and the
/// Agent programs group beyond what it gave before (`agent_programs.rs`').
const AGENT_PROGRAMS_ROOM: f32 = 1600.;
/// The tallest window `agent_defaults.rs` opens, and the group's room; it
/// holds the room agy's shared sign-in sentence takes (`sign_ins_pane.rs`'
/// `AGY_SHARED_ROOM`) too.
const WINDOW_HEIGHT: f32 = 5550. + AGENT_PROGRAMS_ROOM;

/// Where the status says each program and git are: made up, holding
/// "5ecret".
const PATH: &str = "/path/to/5ecret";
/// The shown runtime's machine.
const DESTINATION: &str = "dev@build.example";
/// What the log may never hold.
const NEVER_LOGGED: [&str; 3] = ["5ecret", "/path/to/", "build.example"];

/// A log writer that keeps everything written to it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        match self.0.lock() {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(_) => panic!("the log's lock was poisoned"),
        }
    }
}

impl io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.0.lock() {
            Ok(mut kept) => kept.extend_from_slice(bytes),
            Err(_) => return Err(io::Error::other("the log's lock was poisoned")),
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Claude Code at [`PATH`], listing the one model `model-5ecret` and held
/// for failing runs; agy missing, which the daemon can install; git at
/// [`PATH`].
fn status() -> ProgramsStatus {
    let mut claude = program_entry(AgentProgram::ClaudeCode, ProgramState::Ok);
    claude.path = Some(PATH.into());
    claude.models = vec![ModelOption {
        id: "model-5ecret".into(),
        label: "Model 5ecret".into(),
        note: None,
    }];
    let claude = held(
        claude,
        HoldReason::Failing,
        Some(
            "2026-11-28T19:40:00Z"
                .parse()
                .unwrap_or_else(|e| panic!("not a time: {e}")),
        ),
    );
    let mut status = status_of(vec![
        claude,
        program_entry(AgentProgram::Agy, ProgramState::Missing),
    ]);
    status.git.path = Some(PATH.into());
    status
}

/// What the daemon would install of agy: mise, then agy by a made-up spec.
fn agy_plan() -> InstallPlan {
    InstallPlan {
        will_install: vec![
            InstallItem::mise("2026.11.9", "~/.local/bin/mise"),
            InstallItem::command("agy", "5ecret-spec"),
        ],
    }
}

/// agy's plugin as the install route answers it: a built-in command plugin,
/// ready.
fn agy_plugin() -> PluginStatus {
    serde_json::from_value(serde_json::json!({
        "id": "agy", "name": "agy", "version": "1.0.0", "host": "command", "builtin": true,
        "enabled": true, "state": {"kind": "ready"}, "hosts": [], "secrets": [],
        "settings": [], "resources": []
    }))
    .unwrap_or_else(|e| panic!("a plugin's status: {e}"))
}

#[gpui_kit::test]
fn the_agent_programs_log_holds_no_path_machine_model_spec_or_sentence(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .unwrap_or_else(|e| panic!("the one subscriber: {e}"));
    // A question closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));

    let intents = Rc::new(FakeIntents::default());
    let programs = Rc::new(FakePrograms::default());
    let sign_ins = Rc::new(FakeSignIns::default());
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("no home: {e}"));
    let mut model = model_with(vec![], vec![], vec![]);
    model.apply(Action::AgentDefaultsLoaded(AgentDefaults::default()));
    model.apply(Action::ProgramsLoaded(status()));
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            intent_commands: Some(intents.clone()),
            program_commands: Some(programs.clone()),
            sign_in_commands: Some(sign_ins.clone()),
            app_state: Some(AppStateStore::new(home.path())),
            clock: Some(fixed_clock("2026-11-28T10:04:05-05:00")),
            ..Default::default()
        },
        (1200., WINDOW_HEIGHT),
    );
    // The shown runtime is a machine reached over SSH.
    let destination =
        Destination::parse(DESTINATION).unwrap_or_else(|e| panic!("not a destination: {e}"));
    let id = WorkspaceId::random();
    let runtime = Runtime::first_of(&id, Place::Ssh(SshRuntime::new(destination)));
    let workspace = Workspace::new(id, "Studio".into(), runtime.clone());
    let meta = shell.read_with(cx, |shell: &Shell, _| shell.services().meta.clone());
    meta.update(cx, |meta, cx| {
        meta.set_workspace(workspace, &runtime.id, cx)
    });
    frame(cx, window);
    let claude = |part| program_part_id(AgentProgram::ClaudeCode, part);

    // Check again, refused with a sentence of the daemon's.
    programs.queue(Err(FakeIntents::api_error(
        409,
        "some_code",
        "the check said 5ecret",
    )));
    click(cx, window, PROGRAMS_CHECK_ID);

    // A model chosen from Claude Code's menu, refused.
    intents.queue(Err(FakeIntents::api_error(
        400,
        "invalid_model",
        "invalid 5ecret",
    )));
    click(cx, window, claude(ProgramPart::Model));
    click(cx, window, model_item_id(AgentProgram::ClaudeCode, 1));

    // agy's install asked, confirmed and answered.
    programs.queue_plan(Ok(agy_plan()));
    programs.queue_install(Ok(InstallAnswer {
        plugin: agy_plugin(),
        installed: agy_plan().will_install,
    }));
    click(
        cx,
        window,
        program_part_id(AgentProgram::Agy, ProgramPart::Install),
    );
    click(cx, window, INSTALL_CONFIRM_ID);

    // Try again, answered with a probe.
    let mut trying = status();
    trying.programs[0] = probing(trying.programs[0].clone());
    sign_ins.queue(SignInReply::Programs(Box::new(trying)));
    click(cx, window, claude(ProgramPart::TryAgain));

    assert_eq!(
        *programs.calls.borrow(),
        [
            ProgramCall::Check,
            ProgramCall::InstallPlan,
            ProgramCall::Install
        ]
    );
    assert_eq!(intents.calls.borrow().len(), 1, "the model was sent");
    assert_eq!(
        *sign_ins.calls.borrow(),
        [SignInCall::TryAgain(AgentProgram::ClaudeCode)]
    );

    let log = captured.text();
    assert!(log.contains("agy"), "the capture holds the program's word");
    for text in NEVER_LOGGED {
        assert!(!log.contains(text), "the log holds {text:?}");
    }
}
