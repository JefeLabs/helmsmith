//! How a whole-app test builds a shell: [`ShellOptions`], every field the
//! shell's own options have, with the commands each feature is given in
//! place of the daemon link's named one by one, as the tests write them.
//! The app's composition root turns them into the shell's options
//! ([`From`]): the commands and the feedback's options go into what the
//! shell is given, by their types, so that the shell names no feature's.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::app::app_root::Features;
use crate::app::app_state::AppStateStore;
use crate::app::engine::Engine;
use crate::app::feedback::state::FeedbackOptions;
use crate::app::flows_keep::FlowFiles;
use crate::app::layout_store::LayoutStore;
use crate::app::link::{
    AgentCommands, AgentToolCommands, ChatCommands, FeedbackCommands, FlowCommands, HostCommands,
    IntentCommands, LinkConfig, MonitorCommands, OperationCommands, ProgramCommands,
    RoutineCommands, SandboxCommands, SecretCommands, SignInCommands, SkillPackCommands,
    ToolCommands, VocabularyCommands,
};
use crate::app::model::{Action, ShellModel};
use crate::app::notifier::Notifier;
use crate::app::persistence::PersistenceWorker;
use crate::app::settings::AppSettingsStore;
use crate::app::shell::TabHostFactory;
use crate::app::shell_state::{
    Clock, ConnectionInfoSource, Given, IsolationChosen, LinkFailureSource, SkillPacksChosen,
    SkillPacksElsewhere,
};
use crate::app::terminals::TerminalCommands;
use crate::app::theme_adapter::SystemAppearanceSource;
use crate::app::update::Updater;
use helmsmith_routines_desktop::app_zone::AppZone;
use helmsmith_routines_desktop::folder_show::FolderShow;
use helmsmith_theme::tokens::ThemeSet;

/// How a test builds a [`Shell`](crate::app::shell::Shell): the shell's
/// own options, each under its own name, and the commands that stand in
/// for the daemon link's, each feature's under its own name. The default
/// is an empty, offline shell. Each field is the shell's option of the same
/// name; a command left `None` is sent through the link.
#[derive(Default)]
pub struct ShellOptions {
    pub model: ShellModel,
    pub actions: Vec<Action>,
    pub link: Option<LinkConfig>,
    pub layout: Option<LayoutStore>,
    pub settings: Option<AppSettingsStore>,
    pub system_appearance: Option<Rc<dyn SystemAppearanceSource>>,
    pub theme_set: Option<&'static ThemeSet>,
    /// The agents' commands (create and close an agent, add a repository).
    pub commands: Option<Rc<dyn AgentCommands>>,
    pub app_state: Option<AppStateStore>,
    pub command_timeout: Option<Duration>,
    pub updater: Option<Rc<dyn Updater>>,
    pub info_status_duration: Option<Duration>,
    pub tab_host: Option<TabHostFactory>,
    pub page_origin: Option<String>,
    pub connection_info: Option<ConnectionInfoSource>,
    pub link_failure: Option<LinkFailureSource>,
    pub intent_commands: Option<Rc<dyn IntentCommands>>,
    pub feedback_commands: Option<Rc<dyn FeedbackCommands>>,
    pub tool_commands: Option<Rc<dyn ToolCommands>>,
    pub secret_commands: Option<Rc<dyn SecretCommands>>,
    pub sign_in_commands: Option<Rc<dyn SignInCommands>>,
    pub program_commands: Option<Rc<dyn ProgramCommands>>,
    pub monitor_commands: Option<Rc<dyn MonitorCommands>>,
    pub operation_commands: Option<Rc<dyn OperationCommands>>,
    /// The routines' commands (the list, a routine's changes, its runs).
    pub routine_commands: Option<Rc<dyn RoutineCommands>>,
    /// This computer's zone name, for the routines' form; tests give a fixed one.
    pub app_zone: Option<Rc<dyn AppZone>>,
    /// Shows a closed run's worktree; the app's `main` gives the system's.
    pub folder_show: Option<Rc<dyn FolderShow>>,
    pub vocabulary_commands: Option<Rc<dyn VocabularyCommands>>,
    pub chat_commands: Option<Rc<dyn ChatCommands>>,
    pub agent_tool_commands: Option<Rc<dyn AgentToolCommands>>,
    pub host_commands: Option<Rc<dyn HostCommands>>,
    pub sandbox_commands: Option<Rc<dyn SandboxCommands>>,
    pub flow_commands: Option<Rc<dyn FlowCommands>>,
    /// The flows' drafts and canvas positions on this computer; none: kept
    /// in memory only.
    pub flow_files: Option<FlowFiles>,
    /// The flows' file dialogs, as `main` gives the system's; none: Import and Export do
    /// nothing.
    pub flow_dialogs: Option<helmsmith_flows_desktop::FlowFileDialogs>,
    pub skill_pack_commands: Option<Rc<dyn SkillPackCommands>>,
    /// A terminal tab's commands (open, attach, close).
    pub terminal_commands: Option<Rc<dyn TerminalCommands>>,
    pub notifier: Option<Rc<dyn Notifier>>,
    pub clock: Option<Clock>,
    /// The feedback draft's directory, capturer, file picker and frame hop.
    pub feedback: Option<FeedbackOptions>,
    pub workspace_name: Option<String>,
    pub workspace_is_remote: bool,
    pub runtime_name: Option<String>,
    pub persistence: Option<Arc<PersistenceWorker>>,
    pub engine: Option<Engine>,
    pub isolation_chosen: Option<IsolationChosen>,
    pub skill_packs_chosen: Option<SkillPacksChosen>,
    pub skill_packs_elsewhere: Option<SkillPacksElsewhere>,
    pub features: Option<Features>,
}

impl From<ShellOptions> for crate::app::shell::ShellOptions {
    fn from(options: ShellOptions) -> Self {
        // Every field named, so that a field added to one struct and not the
        // other does not build.
        let ShellOptions {
            model,
            actions,
            link,
            layout,
            settings,
            system_appearance,
            theme_set,
            commands,
            app_state,
            command_timeout,
            updater,
            info_status_duration,
            tab_host,
            page_origin,
            connection_info,
            link_failure,
            intent_commands,
            feedback_commands,
            tool_commands,
            secret_commands,
            sign_in_commands,
            program_commands,
            monitor_commands,
            operation_commands,
            routine_commands,
            app_zone,
            folder_show,
            vocabulary_commands,
            chat_commands,
            agent_tool_commands,
            host_commands,
            sandbox_commands,
            flow_commands,
            flow_files,
            flow_dialogs,
            skill_pack_commands,
            terminal_commands,
            notifier,
            clock,
            feedback,
            workspace_name,
            workspace_is_remote,
            runtime_name,
            persistence,
            engine,
            isolation_chosen,
            skill_packs_chosen,
            skill_packs_elsewhere,
            features,
        } = options;
        // The commands and the feedback's options are given by their types.
        let mut given = Given::default();
        give(&mut given, commands);
        give(&mut given, intent_commands);
        give(&mut given, feedback_commands);
        give(&mut given, tool_commands);
        give(&mut given, secret_commands);
        give(&mut given, sign_in_commands);
        give(&mut given, program_commands);
        give(&mut given, monitor_commands);
        give(&mut given, operation_commands);
        give_three(&mut given, routine_commands, app_zone, folder_show);
        give(&mut given, vocabulary_commands);
        give(&mut given, chat_commands);
        give(&mut given, agent_tool_commands);
        give(&mut given, host_commands);
        give(&mut given, sandbox_commands);
        give_three(&mut given, flow_commands, flow_files, flow_dialogs);
        give(&mut given, skill_pack_commands);
        give(&mut given, terminal_commands);
        give(&mut given, feedback);
        Self {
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
        }
    }
}

/// Sets `part` in `given`, when there is one.
fn give<T: 'static>(given: &mut Given, part: Option<T>) {
    if let Some(part) = part {
        given.set(part);
    }
}

/// One feature's three parts, each given by its type ([`give`]).
fn give_three<A: 'static, B: 'static, C: 'static>(
    given: &mut Given,
    a: Option<A>,
    b: Option<B>,
    c: Option<C>,
) {
    give(given, a);
    give(given, b);
    give(given, c);
}
