//! What the app's features provide a shell, as the composition root wires
//! them: every feature state's accessor (with the monitors' and the
//! operations' models the plugins' state hosts) and every command accessor
//! resolves, on the connection and on the test facade, and the isolation
//! push, the record selection, the record fields' choices, the tool views'
//! parts, the Record panel's parts, the Intents pane's parts, the agents'
//! views' reads and a pull request form's reads are provided; a closed shell lets go
//! of the states the parts store and the shell's tabs hold, and of the
//! views' parts.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::path::Path;
use std::rc::Rc;

use common::agent_tools::FakeAgentTools;
use common::chat::FakeChat;
use common::feedback_submit::FakeFeedback;
use common::hosts::FakeHosts;
use common::intents::FakeIntents;
use common::monitors::FakeMonitors;
use common::operations::FakeOperations;
use common::programs::FakePrograms;
use common::sandboxes::FakeSandboxes;
use common::secrets::FakeSecrets;
use common::sign_ins::FakeSignIns;
use common::tools::FakeTools;
use common::ui::{open_shell, open_shell_options};
use common::vocabulary::FakeVocabulary;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::{AppContext as _, TestAppContext};
use helmsmith_desktop_app::accessors::{
    AgentsOf, ChatsOf, HostsOf, IntentsOf, MonitorsIn, OperationsIn, PluginsOf, SecretsOf,
    SignInsOf,
};
use helmsmith_desktop_app::app::link::CommandSource;
use helmsmith_desktop_app::app::link::{
    AgentCommands, AgentCommandsOf, AgentToolCommandsOf, ChatCommandsOf, FeedbackCommandsOf,
    HostCommandsOf, IntentCommandsOf, LinkError, MonitorCommandsOf, OperationCommandsOf,
    ProgramCommandsOf, SandboxCommandsOf, SecretCommandsOf, SignInCommandsOf, ToolCommandsOf,
    VocabularyCommandsOf,
};
use helmsmith_desktop_app::app::model::ShellModel;
use helmsmith_desktop_app::app::shell_state::agents::AgentViewReads;
use helmsmith_desktop_app::app::shell_state::domains::RecordSelection;
use helmsmith_desktop_app::app::shell_state::PushIsolation;
use helmsmith_desktop_app::app::views::input_form::RecordChoices;
use helmsmith_desktop_app::app::views::intents::parts::IntentsPaneParts;
use helmsmith_desktop_app::app::views::pull_request_form::PullRequestReads;
use helmsmith_desktop_app::app::views::record_pane::parts::RecordPaneParts;
use helmsmith_desktop_app::app::views::tool_view::parts::ToolViewParts;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::agent::{
    AddSourceControl, Agent, AgentProgram, DeliverAnswer, Isolation, Repo,
};
use helmsmith_protocol::ids::{AgentId, RepoId};
use helmsmith_protocol::sandbox::SandboxChoice;

/// Agent commands that answer nothing: here only their being given counts.
struct NoAgents;

impl AgentCommands for NoAgents {
    fn create_agent(
        &self,
        _: RepoId,
        _: Option<Isolation>,
        _: Option<SandboxChoice>,
        _: Option<AgentProgram>,
    ) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        futures::future::pending().boxed_local()
    }
    fn close_agent(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        futures::future::pending().boxed_local()
    }
    fn close_agent_discarding(&self, _: AgentId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        futures::future::pending().boxed_local()
    }
    fn deliver_agent(
        &self,
        _: AgentId,
    ) -> LocalBoxFuture<'static, Result<DeliverAnswer, LinkError>> {
        futures::future::pending().boxed_local()
    }
    fn add_repo(
        &self,
        _: &Path,
        _: AddSourceControl,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        futures::future::pending().boxed_local()
    }
    fn set_source_control(
        &self,
        _: RepoId,
        _: bool,
    ) -> LocalBoxFuture<'static, Result<Repo, LinkError>> {
        futures::future::pending().boxed_local()
    }
}

/// Which of the 14 command accessors of `source` answer, by name.
fn commands_given(source: &impl CommandSource) -> Vec<(&'static str, bool)> {
    vec![
        ("agents", source.agent_commands().is_some()),
        ("intents", source.intent_commands().is_some()),
        ("feedback", source.feedback_commands().is_some()),
        ("tools", source.tool_commands().is_some()),
        ("secrets", source.secret_commands().is_some()),
        ("sign-ins", source.sign_in_commands().is_some()),
        ("programs", source.program_commands().is_some()),
        ("monitors", source.monitor_commands().is_some()),
        ("operations", source.operation_commands().is_some()),
        ("vocabulary", source.vocabulary_commands().is_some()),
        ("chat", source.chat_commands().is_some()),
        ("agent tools", source.agent_tool_commands().is_some()),
        ("hosts", source.host_commands().is_some()),
        ("sandboxes", source.sandbox_commands().is_some()),
    ]
}

#[gpui_kit::test]
fn every_state_the_shell_is_made_with_is_provided(cx: &mut TestAppContext) {
    let (_window, shell) = open_shell(cx, ShellModel::new());
    cx.run_until_parked();
    let services = shell.read_with(cx, |shell, _| shell.services().clone());
    // Each accessor panics, naming its state, when no feature provided it.
    let _ = (
        services.agents(),
        services.chats(),
        services.intents(),
        services.plugins(),
        services.secrets(),
        services.sign_ins(),
        services.hosts(),
    );
    // The models the plugins' state hosts for the monitors and the
    // operations: each read logs and `debug_assert!`s when its model was not
    // hosted.
    let plugins = services.plugins();
    plugins.read_with(cx, |plugins, _| {
        let _ = (plugins.monitors(), plugins.operations());
    });
    assert!(
        services.part::<PushIsolation>().is_some(),
        "the isolation push is provided"
    );
    assert!(
        services.part::<Rc<dyn RecordSelection>>().is_some(),
        "the record selection is provided"
    );
    assert!(
        services.part::<Rc<dyn RecordChoices>>().is_some(),
        "the record fields' choices are provided"
    );
    assert!(
        services.part::<Rc<ToolViewParts>>().is_some(),
        "the tool views' parts are provided"
    );
    assert!(
        services.part::<Rc<RecordPaneParts>>().is_some(),
        "the Record panel's parts are provided"
    );
    assert!(
        services.part::<Rc<IntentsPaneParts>>().is_some(),
        "the Intents pane's parts are provided"
    );
    assert!(
        services.part::<AgentViewReads>().is_some(),
        "the agents' views' reads are provided"
    );
    assert!(
        services.part::<PullRequestReads>().is_some(),
        "a pull request form's reads are provided"
    );
}

#[gpui_kit::test]
fn every_command_the_options_give_reaches_the_connection_and_the_facade(cx: &mut TestAppContext) {
    let options = ShellOptions {
        commands: Some(Rc::new(NoAgents)),
        intent_commands: Some(Rc::new(FakeIntents::default())),
        feedback_commands: Some(Rc::new(FakeFeedback::default())),
        tool_commands: Some(Rc::new(FakeTools::default())),
        secret_commands: Some(Rc::new(FakeSecrets::default())),
        sign_in_commands: Some(Rc::new(FakeSignIns::default())),
        program_commands: Some(Rc::new(FakePrograms::default())),
        monitor_commands: Some(Rc::new(FakeMonitors::default())),
        operation_commands: Some(Rc::new(FakeOperations::default())),
        vocabulary_commands: Some(Rc::new(FakeVocabulary::default())),
        chat_commands: Some(Rc::new(FakeChat::default())),
        agent_tool_commands: Some(Rc::new(FakeAgentTools::default())),
        host_commands: Some(Rc::new(FakeHosts::default())),
        sandbox_commands: Some(Rc::new(FakeSandboxes::default())),
        ..Default::default()
    };
    let (_window, shell) = open_shell_options(cx, options, (1200., 800.));
    cx.run_until_parked();
    let (connection, state) = shell.read_with(cx, |shell, _| {
        (shell.services().connection.clone(), shell.state().clone())
    });
    let on_connection = connection.read_with(cx, |connection, _| commands_given(connection));
    let on_facade = state.read_with(cx, |state, _| commands_given(state));
    for (name, given) in on_connection.into_iter().chain(on_facade) {
        assert!(given, "the {name} commands were not given");
    }
}

#[gpui_kit::test]
fn a_closed_shell_lets_go_of_its_parts_and_its_tabs(cx: &mut TestAppContext) {
    let (window, shell) = open_shell(cx, ShellModel::default());
    let (agents, chats, hosts, tabs) = shell.read_with(cx, |shell, _| {
        let services = shell.services();
        (
            services.agents().downgrade(),
            services.chats().downgrade(),
            services.hosts().downgrade(),
            services.tabs.downgrade(),
        )
    });
    let (intents, plugins) = shell.read_with(cx, |shell, _| {
        let services = shell.services();
        (
            services.intents().downgrade(),
            services.plugins().downgrade(),
        )
    });
    let (tool_view_parts, record_pane_parts, intents_pane_parts) =
        shell.read_with(cx, |shell, _| {
            let services = shell.services();
            (
                services
                    .part::<Rc<ToolViewParts>>()
                    .map(|parts| Rc::downgrade(&parts)),
                services
                    .part::<Rc<RecordPaneParts>>()
                    .map(|parts| Rc::downgrade(&parts)),
                services
                    .part::<Rc<IntentsPaneParts>>()
                    .map(|parts| Rc::downgrade(&parts)),
            )
        });
    drop(shell);

    cx.update_window(window.into(), |_, window, _| window.remove_window())
        .unwrap_or_else(|e| panic!("the window is gone: {e}"));
    cx.run_until_parked();

    assert!(agents.upgrade().is_none(), "the agents' state is kept");
    assert!(chats.upgrade().is_none(), "the chats' state is kept");
    assert!(hosts.upgrade().is_none(), "the hosts' state is kept");
    assert!(tabs.upgrade().is_none(), "the shell's tabs are kept");
    assert!(intents.upgrade().is_none(), "the intents' state is kept");
    assert!(plugins.upgrade().is_none(), "the plugins' state is kept");
    assert!(
        tool_view_parts.is_some_and(|parts| parts.upgrade().is_none()),
        "the tool views' parts are kept"
    );
    assert!(
        record_pane_parts.is_some_and(|parts| parts.upgrade().is_none()),
        "the Record panel's parts are kept"
    );
    assert!(
        intents_pane_parts.is_some_and(|parts| parts.upgrade().is_none()),
        "the Intents pane's parts are kept"
    );
}
