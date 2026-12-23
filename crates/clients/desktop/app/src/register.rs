//! What the app registers with the shell ([`Registry`]), feature by feature:
//! the features' action routes and subscribers to the daemon's events; the
//! rail's entries in today's order, each with the badge its feature's state
//! gives; Settings' sections in today's order; the runtime info area's
//! parts; the panes, the center's tabs, the watches and the bottom views;
//! what the shell asks of the features (an intent opened, a tool shown, the
//! agent's tool buttons, the shut-down); Feedback's pane, hold button and
//! annotator; what features put in each other's slots; and the root's start
//! page, its keys and the Workspace card of each shell. The shell draws what
//! is registered and names no feature.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use chrono::{DateTime, Utc};
use gpui_kit::assets::IconName;
use gpui_kit::{
    App, AppContext as _, Entity, EventEmitter, FocusHandle, Focusable, Render, Subscription,
    WeakEntity, Window,
};
use helmsmith_protocol::agent::{AddSourceControl, Agent, Repo};
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::sign_ins::SignInsOverview;

use crate::app::action_runs_vm::{changes_button_label, CHANGES_LABEL};
use crate::app::alert_marks::alert_marks;
use crate::app::alerts_vm::{alerts_button_label, level_token, open_not_muted, ALERTS_LABEL};
use crate::app::app_root::Features;
use crate::app::app_root::RootPersistence;
use crate::app::desktop_model::rail::{AgentTool, AlertMark};
use crate::app::desktop_model::shell_model::ShellCore;
use crate::app::desktop_model::times::LocalZone;
use crate::app::feedback::state::{Feedback, FeedbackEvent, FeedbackOptions};
use crate::app::limits_vm::{runtime_info, RuntimeInfoVm};
use crate::app::link::intents::agent_defaults_writer;
use crate::app::link::{
    AgentCommandsOf, ConnectReads, FeedbackCommandsOf, Known, ProgramCommandsOf, SignInCommandsOf,
};
use crate::app::notifier::Notifier;
use crate::app::plugins_elements::{rail_tool, rail_tools, tool_place};
use crate::app::registry::{
    given_lines, BottomView, Call, CenterTabs, DockPane, FeatureId, MakeOverlay, Overlay,
    OwnButton, PluginTools, RailBadge, RailEntry, Read, Registry, RuntimeInfoPart, SectionView,
    SettingsEntry, ShellHandle, ShellParts, ShellRequest, TabKindInfo, TabPane, ToolPane,
};
use crate::app::shell::{
    Shell, AGENTS_PANE, ALERTS_PANE, ALERTS_WATCH, CHANGES_PANE, HOSTS_WATCH, OPERATIONS_WATCH,
    RECORD_PANE, RUNS_WATCH, TOOL_PANE,
};
use crate::app::shell_state::agents::{
    action_taker as agents_actions, center_watch as agents_center_watch,
    event_subscriber as agents_events, shell_watch as agents_shell_watch, AgentViewReads,
};
use crate::app::shell_state::flows::FlowsOf;
use crate::app::shell_state::hosts::{
    action_taker as hosts_actions, batch_hook as hosts_batch, HostsOf,
};
use crate::app::shell_state::intents::{
    action_taker as intents_actions, event_subscriber as intents_events,
    shell_watch as intents_shell_watch,
};
use crate::app::shell_state::monitors::action_route as monitors_action_route;
use crate::app::shell_state::monitors::MonitorsIn;
use crate::app::shell_state::operations::action_route as operations_action_route;
use crate::app::shell_state::operations::OperationsIn;
use crate::app::shell_state::plugins::{
    action_routes as plugins_action_routes, batch_hook as plugins_batch,
    event_subscriber as plugins_events, shell_watch as plugins_shell_watch,
};
use crate::app::shell_state::routines::{
    action_route as routines_action_route, events as routines_events, RoutinesOf as _,
};
use crate::app::shell_state::secrets::{action_taker as secrets_actions, SecretsOf};
use crate::app::shell_state::sign_ins::action_taker as sign_ins_actions;
use crate::app::shell_state::skill_packs::{action_taker as skill_packs_actions, SkillPacksOf};
use crate::app::shell_state::{
    Given, IntentsState, ShellServices, StateParts, WorkspaceAgentsState,
};
use crate::app::terminals::{terminal_tabs_info, TerminalCommandsOf as _, TerminalPanel};
use crate::app::tools_vm::{placement, Placement};
use crate::app::view_models::SettingsSection;
use crate::app::views::action_runs_watch::ActionRunsWatch;
use crate::app::views::agent_bar::AgentBar;
use crate::app::views::agent_tools::{
    active_agent_of, active_tool_light, agent_colour, ChangedFilesPanel, FilesPanel,
    IntentToolPanel,
};
use crate::app::views::agents::{AgentsPane, AgentsPaneReads};
use crate::app::views::alerts::AlertsView;
use crate::app::views::alerts_watch::AlertsWatch;
use crate::app::views::center::CenterPanel;
use crate::app::views::changes::ChangesView;
use crate::app::views::chat_panel::{chat_agent_in, ChatPanel};
use crate::app::views::document_panel::DocumentPanel;
use crate::app::views::feedback::idea_actions::fill_intents_pane as fill_idea_actions;
use crate::app::views::feedback::{Annotator, FeedbackPane, HoldButton, HoldEvent};
use crate::app::views::hosts_watch::HostsWatch;
use crate::app::views::intents::tool_card::fill_tool_card_slot;
use crate::app::views::intents::{IntentsPane, Screen as IntentScreen};
use crate::app::views::monitor_sheet::from_filter::fill_tool_view as fill_monitors_tool_view;
use crate::app::views::operation_buttons::alerts::fill_alert_slots;
use crate::app::views::operation_buttons::record::fill_record_slot;
use crate::app::views::operation_buttons::tool::{
    fill_tool_slot, fill_tool_view as fill_operations_tool_view,
};
use crate::app::views::operations_watch::OperationsWatch;
use crate::app::views::pull_request_form::PullRequestReads;
use crate::app::views::rail::AgentToolButton;
use crate::app::views::rail::RailEntry as RightDockEntry;
use crate::app::views::record_clone::fill_record_pane as fill_record_clone;
use crate::app::views::record_pane::{RecordPaneReads, RecordPanel};
use crate::app::views::routines_watch::{RoutinesWatch, ROUTINES_WATCH};
use crate::app::views::settings::skill_packs::SkillPacksSection;
use crate::app::views::settings::{
    AgentDefaultsSection, AgentProgramsGroup, AppearanceSection, DefaultsCoordinator,
    DefaultsGroup, DefaultsGroups, DefaultsReads, IsolationGroup, LimitsSection,
    OperationCapsGroup, OperationsSection, ProgramsReads, RepositoriesReads, RepositoriesSection,
    SandboxGroup, SecretsSection, SignInsSection,
};
use crate::app::views::tool_view::{ToolPanel, ToolView, ToolViewEvent};
use crate::app::{programs_vm, sign_ins_vm};

/// What the app registers its features with, in today's order.
pub const FEATURES: Features = Features {
    init,
    states,
    actions: register_actions,
    center: register_center,
    all: register_all,
    full_views: register_full_views,
    start_page_init: crate::app::views::workspaces::init,
    start_page: crate::app::views::workspaces::start_page,
    workspace_card: crate::app::views::workspaces::workspace_card,
    connect_reads,
    given,
    // The platform's capturer and file dialog are given by `main` alone
    // (`with_platform`), so no shell a test opens with these features gets
    // them.
    with_platform: |_| {},
};

/// What the features give the shell of runtime `runtime`, whose Workspace's
/// folder on this computer is `folder`: feedback's draft store and the
/// flows' files, in that folder.
fn given(folder: &std::path::Path, runtime: &crate::app::workspaces::RuntimeId) -> Given {
    let given = crate::app::feedback::state::shell_given(folder);
    helmsmith_flows_desktop::shell_given(given, folder, runtime)
}

/// The full views, in the order the left menu's Configs list draws them:
/// Skills, Flows, then Routines (a Runtimes view would come first, and
/// Views and Boards after Routines).
pub fn register_full_views(registry: &mut Registry, services: &ShellServices) {
    helmsmith_skill_packs_desktop::register_full_view(registry, services);
    helmsmith_flows_desktop::register_full_view(registry, services);
    registry.full_view(crate::app::views::routines_view::full_view(services));
}

/// What each feature's link reads besides what a connect needs, in the
/// order the link sends them: the plugins', then the secrets', sign-ins'
/// and programs' overviews, the skill packs and the queue's groups.
pub fn connect_reads() -> ConnectReads {
    ConnectReads::default()
        .with_plugins(crate::app::link::tools::connect_reads())
        .with_overview(Known::Secrets, crate::app::link::secrets::connect_reads())
        .with_overview(Known::SignIns, crate::app::link::sign_ins::connect_reads())
        .with_overview(Known::Programs, crate::app::link::programs::connect_reads())
        .with_overview(
            Known::SkillPacks,
            crate::app::link::skill_packs::connect_reads(),
        )
        .with_overview(
            Known::QueueGroups,
            crate::app::link::intents::queue_groups_connect_reads(),
        )
}
use crate::app::shell_state::agents::AgentsOf;
use crate::app::shell_state::chats::ChatsOf;
use crate::app::shell_state::intents::IntentsOf;
use crate::app::shell_state::plugins::PluginsOf;
use crate::app::shell_state::sign_ins::SignInsOf;

/// What Settings' sections are made with besides the shell's services: the
/// watch of the daemon's prompt-based operations, and the Settings pane's
/// own focus.
struct SettingsParts {
    operations_watch: Entity<OperationsWatch>,
    focus: FocusHandle,
}

/// Sets the app up for one feature: its key bindings and its actions.
pub type FeatureInit = fn(&mut App);

/// Each feature's own setup of the app, by the feature's name, in the order
/// [`init`] runs them.
pub const FEATURE_INITS: [(&str, FeatureInit); 7] = [
    ("agents", crate::app::views::agents::init),
    ("settings", crate::app::views::settings::init),
    ("intents", crate::app::views::intents::init),
    ("feedback", crate::app::views::feedback::init),
    ("terminals", crate::app::terminals::init),
    ("flows", helmsmith_flows_desktop::init),
    ("routines", crate::app::views::routines_view::init),
];

/// Sets the app up for the features, each in turn: the shell's own
/// `init` calls it after its own bindings.
pub fn init(cx: &mut App) {
    for (_, init) in FEATURE_INITS {
        init(cx);
    }
}

/// Registers the center's tabs: an agent's chat, saved under its name and
/// brought back by the agent its saved info names, and the agents' bar the
/// chats share, made with the tabs' area; and a document's panel. The shell calls it before it
/// makes its center.
pub fn register_center(registry: &mut Registry, services: &ShellServices) {
    // The center's tabs follow the agents, and come back after their first
    // snapshot.
    registry.on_view_watch::<CenterPanel>(agents_center_watch());
    let s = services.clone();
    registry.center_tabs(
        TabKindInfo {
            name: ChatPanel::NAME,
            agent_in: chat_agent_in,
        },
        Box::new(move |cx| {
            let bar = cx.new(|cx| AgentBar::new(s.clone(), cx));
            let (made, shown) = (s.clone(), bar.clone());
            CenterTabs {
                make: Box::new(move |agent, window, cx| {
                    let (services, bar) = (made.clone(), bar.clone());
                    let panel = cx.new(|cx| ChatPanel::new(agent, services, bar, window, cx));
                    let (closed, services) = (panel.clone(), made.clone());
                    TabPane::new(
                        panel,
                        Box::new(move |cx| {
                            let text = closed.read(cx).composer_text(cx);
                            services
                                .chats()
                                .update(cx, |chats, cx| chats.close_tab(agent, text, cx));
                        }),
                    )
                }),
                shown: Box::new(move |agents, cx| {
                    shown.update(cx, |bar, cx| bar.set_shown(agents, cx));
                }),
            }
        }),
    );
    let s = services.clone();
    registry.document_tabs(Box::new(move |agent, id, document, window, cx| {
        let services = s.clone();
        let panel = cx.new(|cx| DocumentPanel::new(agent, id, document, services, window, cx));
        TabPane::new(panel, Box::new(|_| {}))
    }));
    let s = services.clone();
    registry.terminal_tabs(
        terminal_tabs_info(),
        Box::new(move |agent, slot, saved, kind, window, cx| {
            let services = s.clone();
            let panel = cx.new(|cx| {
                TerminalPanel::new(agent, slot, saved, kind, services.clone(), window, cx)
            });
            let closed = panel.downgrade();
            TabPane::new(
                panel,
                Box::new(move |cx| close_terminal(&services, &closed, cx)),
            )
        }),
    );
}

/// The tab of a terminal closed: the daemon is asked to end the terminal it had, and its
/// answer is dropped. A close that fails leaves the daemon's own wait to end it.
fn close_terminal(services: &ShellServices, panel: &WeakEntity<TerminalPanel>, cx: &mut App) {
    let Some(panel) = panel.upgrade() else {
        return;
    };
    let (agent, terminal) = {
        let panel = panel.read(cx);
        (panel.agent(), panel.view().read(cx).terminal())
    };
    let Some(terminal) = terminal else {
        return;
    };
    let closing = services
        .connection
        .read(cx)
        .terminal_commands()
        .map(|commands| commands.close(agent, terminal));
    if let Some(closing) = closing {
        cx.spawn(async move |_| {
            if let Err(error) = closing.await {
                tracing::warn!(%agent, error = %error.logged(), "a terminal could not be closed");
            }
        })
        .detach();
    }
}

/// Makes each feature's state of a shell's state, in today's order: the
/// agents', the intents', the plugins', the secrets', the sign-ins', the
/// hosts', then the chats', which follow the agents. What a feature's views
/// read of a higher feature's state is provided once that state is.
pub fn states(parts: &StateParts<'_>, cx: &mut App) {
    crate::app::shell_state::agents::provide(parts, cx);
    provide_pull_request_reads(parts, cx);
    crate::app::shell_state::intents::provide(parts, cx);
    provide_agent_view_reads(parts, cx);
    provide_skills_view_reads(parts, cx);
    crate::app::shell_state::plugins::provide(parts, cx);
    crate::app::shell_state::monitors::host(parts, cx);
    crate::app::shell_state::operations::host(parts, cx);
    crate::app::shell_state::routines::provide(parts, cx);
    crate::app::shell_state::secrets::provide(parts, cx);
    crate::app::shell_state::sign_ins::provide(parts, cx);
    crate::app::shell_state::skill_packs::provide(parts, cx);
    crate::app::shell_state::hosts::provide(parts, cx);
    crate::app::shell_state::flows::provide(parts, cx);
    crate::app::shell_state::chats::provide(parts, cx);
}

/// What a pull request's form reads of the agents' state: the open agents.
fn provide_pull_request_reads(parts: &StateParts<'_>, cx: &mut App) {
    let Some(agents) = parts.parts().expect::<Entity<WorkspaceAgentsState>>() else {
        return;
    };
    parts.parts().provide(PullRequestReads {
        agents: Read::new(&agents, |agents| Some(agents.open_agents()), cx),
    });
}

/// What the agents' views (the bar, the agent's tools and the chat) read of
/// the intents' state: the intents, whether they are loaded, and the
/// runtime's programs status and limits status.
fn provide_agent_view_reads(parts: &StateParts<'_>, cx: &mut App) {
    let Some(intents) = parts.parts().expect::<Entity<IntentsState>>() else {
        return;
    };
    let loaded = intents.downgrade();
    parts.parts().provide(AgentViewReads {
        intents: Read::new(&intents, |intents| Some(intents.intent_list()), cx),
        intents_loaded: Rc::new(move |cx| {
            loaded
                .upgrade()
                .is_some_and(|intents| intents.read(cx).intents_loaded())
        }),
        programs: Read::new(&intents, |intents| intents.programs(), cx),
    });
}

/// What the Skills view reads of the agents' and the intents' states: the
/// open agents and the intents, for where a pack is used.
fn provide_skills_view_reads(parts: &StateParts<'_>, cx: &mut App) {
    let Some(agents) = parts.parts().expect::<Entity<WorkspaceAgentsState>>() else {
        return;
    };
    let Some(intents) = parts.parts().expect::<Entity<IntentsState>>() else {
        return;
    };
    parts
        .parts()
        .provide(helmsmith_skill_packs_desktop::SkillsViewReads {
            agents: Read::new(&agents, |agents| Some(agents.open_agents()), cx),
            intents: Read::new(&intents, |intents| Some(intents.intent_list()), cx),
        });
}

/// Registers the route of each feature's actions, each feature's
/// subscriber to the daemon's events and each feature's taker of the shell's
/// own actions. The shell installs them as soon as its services exist,
/// before [`register_all`] and before any view is made, so it is kept apart
/// from the rest.
///
/// The subscribers are told of a batch's changes in this order, which is the
/// order the shell told the agents', the intents' and the plugins' states in
/// before they subscribed; the secrets', the sign-ins' and the hosts' states,
/// which follow no event, are told after them, in the takers' order.
pub fn register_actions(registry: &mut Registry, services: &ShellServices) {
    for (feature, route) in plugins_action_routes(&services.plugins()) {
        registry.on_action(feature, route);
    }
    for (feature, route) in [
        monitors_action_route(&services.plugins()),
        operations_action_route(&services.plugins()),
        routines_action_route(&services.routines()),
    ] {
        registry.on_action(feature, route);
    }
    registry.on_event(agents_events(&services.agents()));
    registry.on_event(intents_events(&services.intents()));
    registry.on_event(plugins_events(&services.plugins()));
    registry.on_event(crate::app::shell_state::flows::event_subscriber(
        &services.flows(),
    ));
    registry.on_event(routines_events(&services.routines()));
    registry.on_shell_actions(agents_actions(&services.agents()));
    registry.on_shell_actions(intents_actions(&services.intents()));
    registry.on_shell_actions(secrets_actions(&services.secrets()));
    registry.on_shell_actions(sign_ins_actions(&services.sign_ins()));
    registry.on_shell_actions(skill_packs_actions(&services.skill_packs()));
    registry.on_shell_actions(hosts_actions(&services.hosts()));
    registry.on_batch(plugins_batch(&services.plugins()));
    registry.on_batch(hosts_batch(&services.hosts(), &services.plugins()));
}

/// Registers everything else the app's features add to the shell built on
/// `services`, in today's order; the actions' routes are
/// [`register_actions`]'.
///
/// The operations' watch is made first, at the point of the shell's making
/// it was before; the other watches and the bottom views are made when the
/// shell makes them ([`Registry::make_watches`]).
pub fn register_all(
    registry: &mut Registry,
    services: &ShellServices,
    parts: ShellParts,
    cx: &mut App,
) {
    let operations_watch = cx.new(|cx| OperationsWatch::new(services.clone(), cx));
    let settings = SettingsParts {
        operations_watch: operations_watch.clone(),
        focus: parts.focus.clone(),
    };
    register_rail(registry, services);
    register_settings(registry, services, &settings, cx);
    for part in runtime_info_parts() {
        registry.runtime_info(part);
    }
    register_panes(registry, services);
    fill_alert_slots(registry, services, cx);
    fill_record_slot(registry, services, cx);
    fill_tool_slot(registry, services);
    // The tool views' parts, each at its point of the view: the operations'
    // buttons, then the monitors' action on the filter.
    fill_operations_tool_view(services);
    fill_monitors_tool_view(services);
    // The Record panel's parts: the repositories' clone.
    fill_record_clone(services);
    // The Intents pane's parts: Feedback's idea actions.
    fill_idea_actions(services);
    fill_tool_card_slot(registry, services);
    register_watches(registry, services, operations_watch, parts.notifier.clone());
    let feedback = feedback_options(&parts.given);
    register_feedback(registry, services, parts.shell, feedback);
}

/// The feedback draft's options the shell was given, written by the app
/// root's persistence worker when the shell was built by the root.
fn feedback_options(given: &Given) -> Option<FeedbackOptions> {
    let mut options = given.get::<FeedbackOptions>().cloned();
    if let (Some(options), Some(RootPersistence(persistence))) =
        (options.as_mut(), given.get::<RootPersistence>())
    {
        options.persistence = persistence.clone();
    }
    options
}

/// Feedback: its pane in the right dock (made with the draft it shows), the
/// rail's hold button in place of the Feedback entry's plain one (a click
/// toggles the pane, a hold captures), the annotator it covers the window
/// with, and the thumbnails it lets go of when the shell leaves a window.
fn register_feedback(
    registry: &mut Registry,
    services: &ShellServices,
    shell: ShellHandle,
    options: Option<FeedbackOptions>,
) {
    let draft: Rc<RefCell<Option<Entity<Feedback>>>> = Rc::default();
    let options = RefCell::new(options);
    let (s, made) = (services.clone(), draft.clone());
    registry.dock_pane(
        RightDockEntry::Feedback.pane(),
        Box::new(move |window, cx| {
            let options = options.borrow_mut().take().unwrap_or_default();
            let feedback = cx.new(|cx| Feedback::new(options, cx));
            *made.borrow_mut() = Some(feedback.clone());
            DockPane::new(cx.new(|cx| FeedbackPane::new(s.clone(), feedback, window, cx)))
        }),
    );
    let (s, shown) = (services.clone(), draft.clone());
    registry.own_button(
        RightDockEntry::Feedback.pane(),
        Box::new(move |window, cx| {
            let hold =
                cx.new(|cx| HoldButton::new(s.chrome.clone(), s.appearance.clone(), window, cx));
            let Some(feedback) = shown.borrow().clone() else {
                tracing::error!("no feedback draft for the hold button");
                debug_assert!(false, "no feedback draft for the hold button");
                return OwnButton::new(hold, Vec::new());
            };
            let subscriptions = vec![
                hold_events(&hold, &feedback, shell.clone(), window, cx),
                feedback_events(&feedback, &s, shell.clone(), window, cx),
            ];
            OwnButton::new(hold, subscriptions)
        }),
    );
    registry.on_shut_down(Box::new(move |window, cx| {
        let Some(feedback) = draft.borrow().clone() else {
            // The draft is made with the Feedback pane, which every shell
            // makes before it can shut down.
            tracing::error!("no feedback draft to let go of at shut-down");
            debug_assert!(false, "no feedback draft to let go of at shut-down");
            return;
        };
        let images = feedback.update(cx, |feedback, _| feedback.take_images());
        for image in images {
            // `Some(window)`: the window being updated is skipped otherwise.
            cx.drop_image(image, Some(window));
        }
    }));
}

/// The hold button's click (the Feedback pane toggled) and hold (a
/// capture).
fn hold_events(
    hold: &Entity<HoldButton>,
    feedback: &Entity<Feedback>,
    shell: ShellHandle,
    window: &mut Window,
    cx: &mut App,
) -> Subscription {
    let feedback = feedback.clone();
    window.subscribe(
        hold,
        cx,
        move |_, event: &HoldEvent, window, cx| match event {
            HoldEvent::Clicked => shell(
                ShellRequest::Select(RightDockEntry::Feedback.pane()),
                window,
                cx,
            ),
            HoldEvent::Completed => {
                tracing::debug!(source = "rail", "feedback capture");
                feedback.update(cx, |feedback, cx| feedback.capture(window, cx));
            }
        },
    )
}

/// What the feedback draft asks of the shell: its pane shown, and the
/// annotator opened and closed.
fn feedback_events(
    feedback: &Entity<Feedback>,
    services: &ShellServices,
    shell: ShellHandle,
    window: &mut Window,
    cx: &mut App,
) -> Subscription {
    let (draft, appearance) = (feedback.clone(), services.appearance.clone());
    window.subscribe(
        feedback,
        cx,
        move |_, event: &FeedbackEvent, window, cx| match event {
            FeedbackEvent::RevealPane => {
                shell(
                    ShellRequest::Show(RightDockEntry::Feedback.pane()),
                    window,
                    cx,
                );
            }
            FeedbackEvent::OpenAnnotator(id) => {
                let (draft, appearance, id) = (draft.clone(), appearance.clone(), id.clone());
                let make: MakeOverlay = Box::new(move |window, cx| {
                    let annotator = cx.new(|cx| Annotator::new(draft, appearance, id, window, cx));
                    let focus = annotator.read(cx).focus_handle(cx);
                    let released = annotator.clone();
                    Overlay {
                        view: annotator.into(),
                        focus,
                        release: Box::new(move |window, cx| {
                            released.update(cx, |annotator, cx| annotator.release(window, cx));
                        }),
                    }
                });
                shell(ShellRequest::OpenOverlay(make), window, cx);
            }
            FeedbackEvent::CloseAnnotator => shell(
                ShellRequest::CloseOverlayTo(RightDockEntry::Feedback.pane()),
                window,
                cx,
            ),
        },
    )
}

/// The plugins' tools: the right dock's tool pane and what shows a tool in
/// it, and the bottom pane's tool views.
fn register_tools(registry: &mut Registry, services: &ShellServices) {
    let panel: Rc<RefCell<Option<WeakEntity<ToolPanel>>>> = Rc::default();
    let (s, made) = (services.clone(), panel.clone());
    registry.dock_pane(
        TOOL_PANE,
        Box::new(move |_, cx| {
            let pane = cx.new(|cx| ToolPanel::new(s.clone(), cx));
            *made.borrow_mut() = Some(pane.downgrade());
            DockPane::new(pane)
        }),
    );
    let (shown, kept) = (panel.clone(), panel);
    registry.on_right_tool(
        Box::new(move |id, window, cx| {
            let panel = shown.borrow().as_ref().and_then(WeakEntity::upgrade);
            match panel {
                Some(panel) => {
                    panel.update(cx, |panel, cx| panel.view(id, window, cx));
                }
                None => {
                    tracing::error!("no tool pane to show a tool in");
                    debug_assert!(false, "no tool pane to show a tool in");
                }
            }
        }),
        Box::new(move |id, cx| {
            let panel = kept.borrow().as_ref().and_then(WeakEntity::upgrade)?;
            panel.read(cx).existing(id).map(Into::into)
        }),
    );
    let s = services.clone();
    registry.on_bottom_tool(Rc::new(move |id, window, cx| {
        let view =
            cx.new(|cx| ToolView::new(s.clone(), id.to_owned(), Placement::Bottom, window, cx));
        let BottomView {
            view: shown,
            focus,
            on_close,
        } = bottom_view(view.clone(), cx);
        let (plugins, id) = (s.plugins().clone(), id.to_owned());
        ToolPane {
            view: shown,
            focus,
            on_close,
            shows_its_tool: Box::new(move |cx| {
                plugins.read(cx).plugins().tool(&id).is_some_and(|tool| {
                    placement(tool) == Placement::Bottom && view.read(cx).shows(tool, cx)
                })
            }),
        }
    }));
}

/// The watches, in the order they are made (the operations' one, made
/// already, then the runs', the alerts' and the hosts'), the order they are
/// told the plugins' news in (the runs', then the operations'), and the
/// bottom views two of them feed: Changes and Alerts.
fn register_watches(
    registry: &mut Registry,
    services: &ShellServices,
    operations: Entity<OperationsWatch>,
    notifier: Option<Rc<dyn Notifier>>,
) {
    let routines_told = notifier.clone();
    let runs: Rc<RefCell<Option<Entity<ActionRunsWatch>>>> = Rc::default();
    let alerts: Rc<RefCell<Option<Entity<AlertsWatch>>>> = Rc::default();
    let made = operations.clone();
    registry.watch(OPERATIONS_WATCH, Box::new(move |_| made.clone().into()));
    let (s, made) = (services.clone(), runs.clone());
    registry.watch(
        RUNS_WATCH,
        Box::new(move |cx| {
            let watch = cx.new(|cx| ActionRunsWatch::new(s.clone(), cx));
            *made.borrow_mut() = Some(watch.clone());
            watch.into()
        }),
    );
    let (s, made) = (services.clone(), alerts.clone());
    registry.watch(
        ALERTS_WATCH,
        Box::new(move |cx| {
            let watch = cx.new(|cx| AlertsWatch::new(s.clone(), notifier.clone(), cx));
            *made.borrow_mut() = Some(watch.clone());
            watch.into()
        }),
    );
    let s = services.clone();
    registry.watch(
        HOSTS_WATCH,
        Box::new(move |cx| cx.new(|cx| HostsWatch::new(s.clone(), cx)).into()),
    );
    let (s, told) = (services.clone(), routines_told);
    registry.watch(
        ROUTINES_WATCH,
        Box::new(move |cx| {
            cx.new(|cx| RoutinesWatch::new(s.clone(), told.clone(), cx))
                .into()
        }),
    );
    let told = runs.clone();
    registry.on_news(
        RUNS_WATCH,
        Box::new(move |window, cx| {
            let watch = told.borrow().clone();
            match watch {
                Some(watch) => watch.update(cx, |watch, cx| watch.tell_news(window, cx)),
                None => {
                    tracing::error!("no runs' watch to tell the news");
                    debug_assert!(false, "no runs' watch to tell the news");
                }
            }
        }),
    );
    registry.on_news(
        OPERATIONS_WATCH,
        Box::new(move |window, cx| {
            operations.update(cx, |watch, cx| watch.tell_news(window, cx));
        }),
    );
    let s = services.clone();
    registry.bottom_view(
        CHANGES_PANE,
        Box::new(move |_, cx| {
            let watch = runs.borrow().clone()?;
            let view = cx.new(|cx| ChangesView::new(s.clone(), watch, cx));
            Some(bottom_view(view, cx))
        }),
    );
    let s = services.clone();
    registry.bottom_view(
        ALERTS_PANE,
        Box::new(move |_, cx| {
            let watch = alerts.borrow().clone()?;
            let view = cx.new(|cx| AlertsView::new(s.clone(), watch, cx));
            Some(bottom_view(view, cx))
        }),
    );
}

/// The bottom view `view`: its focus, and its Close.
fn bottom_view<V>(view: Entity<V>, cx: &mut App) -> BottomView
where
    V: Render + Focusable + EventEmitter<ToolViewEvent>,
{
    let focus = view.read(cx).focus_handle(cx);
    let closed = view.clone();
    BottomView {
        view: view.into(),
        focus,
        on_close: Box::new(move |close, window, cx| {
            window.subscribe(
                &closed,
                cx,
                move |_, event: &ToolViewEvent, window, cx| match event {
                    ToolViewEvent::Close => close(window, cx),
                },
            )
        }),
    }
}

/// The panes the features' views fill: the left pane's agents; in the right
/// dock, the intents, the selected record and the active agent's three
/// tools; and what the shell asks of them: opening an intent, and the rail's
/// buttons of the agent's tools.
fn register_panes(registry: &mut Registry, services: &ShellServices) {
    let s = services.clone();
    registry.pane(
        AGENTS_PANE,
        Box::new(move |window, cx| {
            let reads = agents_pane_reads(&s, cx);
            cx.new(|cx| AgentsPane::new(s.clone(), reads, window, cx))
                .into()
        }),
    );
    let intents: Rc<RefCell<Option<WeakEntity<IntentsPane>>>> = Rc::default();
    let (s, made) = (services.clone(), intents.clone());
    registry.dock_pane(
        RightDockEntry::Intents.pane(),
        Box::new(move |window, cx| {
            let pane = cx.new(|cx| IntentsPane::new(s.clone(), window, cx));
            *made.borrow_mut() = Some(pane.downgrade());
            DockPane::new(pane)
        }),
    );
    registry.on_open_intent(Box::new(move |id, window, cx| {
        let pane = intents.borrow().as_ref().and_then(WeakEntity::upgrade);
        match pane {
            Some(pane) => pane.update(cx, |pane, cx| {
                pane.open_screen(IntentScreen::Detail(id), window, cx)
            }),
            None => {
                tracing::error!("no intents pane to open an intent in");
                debug_assert!(false, "no intents pane to open an intent in");
            }
        }
    }));
    let s = services.clone();
    registry.dock_pane(
        RECORD_PANE,
        Box::new(move |window, cx| {
            let reads = record_pane_reads(&s, cx);
            DockPane::new(cx.new(|cx| RecordPanel::new(s.clone(), reads, window, cx)))
        }),
    );
    let s = services.clone();
    registry.dock_pane(
        RightDockEntry::Agent(AgentTool::Intent).pane(),
        Box::new(move |_, cx| DockPane::new(cx.new(|cx| IntentToolPanel::new(s.clone(), cx)))),
    );
    let s = services.clone();
    registry.dock_pane(
        RightDockEntry::Agent(AgentTool::Files).pane(),
        Box::new(move |_, cx| DockPane::new(cx.new(|cx| FilesPanel::new(s.clone(), cx)))),
    );
    let s = services.clone();
    registry.dock_pane(
        RightDockEntry::Agent(AgentTool::ChangedFiles).pane(),
        Box::new(move |_, cx| DockPane::new(cx.new(|cx| ChangedFilesPanel::new(s.clone(), cx)))),
    );
    register_tools(registry, services);
    let s = services.clone();
    registry.on_agent_tool_buttons(Box::new(move |native, cx| {
        let accent = active_agent_of(s.tabs.read(cx), s.agents().read(cx))
            .and_then(|agent| agent_colour(agent, native));
        AgentTool::ALL
            .into_iter()
            .map(|tool| AgentToolButton {
                entry: RightDockEntry::Agent(tool),
                light: active_tool_light(tool, &s, cx),
                accent,
            })
            .collect()
    }));
}

/// The features' parts of a runtime's info area besides the limits', in
/// their order: the programs' lines, then the sign-ins' hold.
pub fn runtime_info_parts() -> [RuntimeInfoPart; 3] {
    [
        programs_vm::runtime_info_part,
        sign_ins_vm::runtime_info_part,
        crate::app::skill_packs_vm::runtime_info_part,
    ]
}

/// What a runtime's popover says of `core` at `now`, its times in `zone`,
/// with the features' parts as [`register_all`] registers them, put together
/// by the shell's one [`given_lines`].
pub fn runtime_info_of(
    core: &ShellCore,
    now: DateTime<Utc>,
    zone: &dyn LocalZone,
) -> Option<RuntimeInfoVm> {
    let given = given_lines(&runtime_info_parts(), core, now, zone);
    runtime_info(core, now, zone, &given)
}

/// Agent defaults: the Program menu and the programs, the queue limit, the
/// operations' caps, Isolation and Sandbox, each group given the reads it
/// shows.
fn agent_defaults_entry(
    services: &ShellServices,
    reads: &Reads,
    coordinator: &Entity<DefaultsCoordinator>,
    settings: &SettingsParts,
) -> SettingsEntry {
    let (s, coordinator, watch) = (
        services.clone(),
        coordinator.clone(),
        settings.operations_watch.clone(),
    );
    let connection = services.connection.clone();
    let programs_reads = ProgramsReads {
        programs: reads.programs.clone(),
        defaults: reads.defaults.clone(),
        limits: reads.limits.clone(),
        sign_ins: reads.sign_ins.clone(),
        try_again: Call::new(move |program, cx| {
            connection
                .read(cx)
                .sign_in_commands()
                .map(|commands| commands.try_again(program))
        }),
    };
    let defaults_reads = DefaultsReads {
        programs: reads.programs.clone(),
        defaults: reads.defaults.clone(),
        agents: reads.agents.clone(),
        check_programs: check_programs(services),
        build_image: build_image(services),
    };
    let sign_ins = reads.sign_ins.clone();
    settings_entry(SettingsSection::AgentDefaults, move |window, cx| {
        let programs = cx.new(|cx| {
            AgentProgramsGroup::new(&s, programs_reads.clone(), coordinator.clone(), window, cx)
        });
        let isolation = cx.new(|cx| {
            IsolationGroup::new(&s, defaults_reads.clone(), coordinator.clone(), window, cx)
        });
        let sandbox = cx.new(|cx| {
            SandboxGroup::new(
                &s,
                (defaults_reads.clone(), sign_ins.clone()),
                coordinator.clone(),
                window,
                cx,
            )
        });
        let caps = cx.new(|cx| OperationCapsGroup::new(&s, watch.clone(), window, cx));
        let groups = DefaultsGroups {
            isolation,
            sandbox,
            caps: DefaultsGroup::new(caps),
            programs,
        };
        SectionView::new(cx.new(|cx| {
            AgentDefaultsSection::new(
                s.appearance.clone(),
                s.agents().clone(),
                coordinator.clone(),
                groups,
                cx,
            )
        }))
    })
}

/// The entry of `section`, whose view `view` makes.
fn settings_entry(
    section: SettingsSection,
    view: impl Fn(&mut Window, &mut App) -> SectionView + 'static,
) -> SettingsEntry {
    SettingsEntry {
        id: section.as_str(),
        title: section.title(),
        view: Box::new(view),
    }
}

/// What the features read of each other's state, each read made once: the
/// runtime's programs status, agent defaults, limits status, sign-ins, open
/// agents, repositories and feedback settings. A section is given only the
/// reads it shows.
struct Reads {
    programs: Read<ProgramsStatus>,
    defaults: Read<AgentDefaults>,
    limits: Read<LimitsStatus>,
    sign_ins: Read<SignInsOverview>,
    agents: Read<[Agent]>,
    repos: Read<[Repo]>,
    feedback: Read<FeedbackSettings>,
}

impl Reads {
    fn new(services: &ShellServices, cx: &mut App) -> Self {
        Self {
            programs: Read::new(&services.intents(), |intents| intents.programs(), cx),
            defaults: Read::new(&services.agents(), |agents| agents.agent_defaults(), cx),
            limits: Read::new(&services.intents(), |intents| intents.limits(), cx),
            sign_ins: Read::new(&services.sign_ins(), |sign_ins| sign_ins.sign_ins(), cx),
            agents: Read::new(&services.agents(), |agents| Some(agents.open_agents()), cx),
            repos: Read::new(&services.agents(), |agents| Some(agents.repos()), cx),
            feedback: Read::new(
                &services.intents(),
                |intents| intents.feedback_settings(),
                cx,
            ),
        }
    }
}

/// The programs' Check, sent through the connection's program commands.
fn check_programs(services: &ShellServices) -> Call<(), ProgramsStatus> {
    let connection = services.connection.clone();
    Call::new(move |(), cx| {
        connection
            .read(cx)
            .program_commands()
            .map(|commands| commands.check_programs())
    })
}

/// The agent image's Build, sent through the connection's program commands.
fn build_image(services: &ShellServices) -> Call<(), ProgramsStatus> {
    let connection = services.connection.clone();
    Call::new(move |(), cx| {
        connection
            .read(cx)
            .program_commands()
            .map(|commands| commands.build_container_image())
    })
}

/// The feedback's settings, sent through the connection's feedback commands:
/// Source repositories' choice of META.
fn set_feedback_settings(services: &ShellServices) -> Call<FeedbackSettings, FeedbackSettings> {
    let connection = services.connection.clone();
    Call::new(move |settings, cx| {
        connection
            .read(cx)
            .feedback_commands()
            .map(|commands| commands.set_feedback_settings(settings))
    })
}

/// The add of a repository, sent through the connection's agent commands.
fn add_repo(services: &ShellServices) -> Call<(PathBuf, AddSourceControl), Repo> {
    let connection = services.connection.clone();
    Call::new(move |(path, choice): (PathBuf, AddSourceControl), cx| {
        connection
            .read(cx)
            .agent_commands()
            .map(|commands| commands.add_repo(&path, choice))
    })
}

/// The switch of a repository's source control, sent through the
/// connection's agent commands.
fn set_source_control(services: &ShellServices) -> Call<(RepoId, bool), Repo> {
    let connection = services.connection.clone();
    Call::new(move |(id, on), cx| {
        connection
            .read(cx)
            .agent_commands()
            .map(|commands| commands.set_source_control(id, on))
    })
}

/// What the Record panel reads of the agents', the intents' and the hosts'
/// states.
fn record_pane_reads(services: &ShellServices, cx: &mut App) -> RecordPaneReads {
    let agents = services.agents();
    let last = agents.downgrade();
    RecordPaneReads {
        agents: Read::new(&agents, |agents| Some(agents.open_agents()), cx),
        repos: Read::new(&agents, |agents| Some(agents.repos()), cx),
        defaults: Read::new(&agents, |agents| agents.agent_defaults(), cx),
        last_repo: Rc::new(move |cx| {
            last.upgrade()
                .and_then(|agents| agents.read(cx).last_repo_id())
        }),
        intents: Read::new(
            &services.intents(),
            |intents| Some(intents.intent_list()),
            cx,
        ),
        hosts: Read::new(&services.hosts(), |hosts| hosts.repo_hosts(), cx),
    }
}

/// What the agents pane reads of the intents' state: the runtime's
/// programs status and limits status, and the intents; and of the
/// operations', the call that made an agent.
fn agents_pane_reads(services: &ShellServices, cx: &mut App) -> AgentsPaneReads {
    let plugins = services.plugins();
    AgentsPaneReads {
        operation_call: Rc::new(move |agent, cx| {
            plugins.read(cx).operations().call_of_agent(agent).cloned()
        }),
        programs: Read::new(&services.intents(), |intents| intents.programs(), cx),
        limits: Read::new(&services.intents(), |intents| intents.limits(), cx),
        intents: Read::new(
            &services.intents(),
            |intents| Some(intents.intent_list()),
            cx,
        ),
    }
}

/// Settings' sections, top to bottom, in [`SettingsSection::ALL`]'s order.
/// Agent defaults, its groups and Limits share one coordinator of the
/// runtime's agent defaults.
fn register_settings(
    registry: &mut Registry,
    services: &ShellServices,
    settings: &SettingsParts,
    cx: &mut App,
) {
    let reads = Reads::new(services, cx);
    let coordinator = cx.new(|cx| {
        DefaultsCoordinator::new(
            reads.defaults.clone(),
            services.connection.clone(),
            agent_defaults_writer(),
            cx,
        )
    });
    let s = services.clone();
    registry.settings_section(settings_entry(SettingsSection::Appearance, move |_, cx| {
        SectionView::new(cx.new(|cx| AppearanceSection::new(s.appearance.clone(), cx)))
    }));
    registry.settings_section(agent_defaults_entry(
        services,
        &reads,
        &coordinator,
        settings,
    ));
    let s = services.clone();
    registry.settings_section(settings_entry(
        SettingsSection::SkillPacks,
        move |window, cx| SectionView::new(cx.new(|cx| SkillPacksSection::new(&s, window, cx))),
    ));
    let s = services.clone();
    registry.settings_section(settings_entry(
        SettingsSection::SignIns,
        move |window, cx| SectionView::new(cx.new(|cx| SignInsSection::new(&s, window, cx))),
    ));
    let (s, sign_ins, focus) = (
        services.clone(),
        reads.sign_ins.clone(),
        settings.focus.clone(),
    );
    registry.settings_section(settings_entry(
        SettingsSection::Secrets,
        move |window, cx| {
            SectionView::new(
                cx.new(|cx| SecretsSection::new(&s, sign_ins.clone(), focus.clone(), window, cx)),
            )
        },
    ));
    let s = services.clone();
    let repositories = RepositoriesReads {
        repos: reads.repos.clone(),
        feedback: reads.feedback.clone(),
        defaults: reads.defaults.clone(),
        set_feedback_settings: set_feedback_settings(services),
        add_repo: add_repo(services),
        set_source_control: set_source_control(services),
    };
    registry.settings_section(settings_entry(
        SettingsSection::Repositories,
        move |window, cx| {
            SectionView::new(
                cx.new(|cx| RepositoriesSection::new(&s, repositories.clone(), window, cx)),
            )
        },
    ));
    let s = services.clone();
    let limits = (
        reads.limits.clone(),
        reads.defaults.clone(),
        check_programs(services),
    );
    registry.settings_section(settings_entry(SettingsSection::Limits, move |_, cx| {
        SectionView::new(cx.new(|cx| {
            LimitsSection::new(
                s.appearance.clone(),
                limits.clone(),
                s.connection.clone(),
                coordinator.clone(),
                cx,
            )
        }))
    }));
    let (s, watch) = (services.clone(), settings.operations_watch.clone());
    registry.settings_section(settings_entry(
        SettingsSection::PromptOperations,
        move |_, cx| {
            SectionView::new(cx.new(|cx| OperationsSection::new(s.clone(), watch.clone(), cx)))
        },
    ));
    // Only in an app that found its data folder by default: never a test's.
    if cx.has_global::<helmsmith_desktop::data_folder::DataFolderMove>() {
        let s = services.clone();
        registry.settings_section(settings_entry(SettingsSection::DataFolder, move |_, cx| {
            SectionView::new(
                crate::app::views::workspaces::move_card::data_folder_section(
                    s.appearance.downgrade(),
                    s.sign_ins(),
                    s.chrome.downgrade(),
                    cx,
                ),
            )
        }));
    }
}

/// The rail's entries, top to bottom: Settings, Feedback and Intents in the
/// right dock, then Changes and Alerts in the bottom pane; and the marks the
/// monitors' open alerts put on the plugins' tools.
fn register_rail(registry: &mut Registry, services: &ShellServices) {
    registry.rail(right_dock_entry("shell", RightDockEntry::Settings));
    registry.rail(right_dock_entry("feedback", RightDockEntry::Feedback));
    registry.rail(right_dock_entry("intents", RightDockEntry::Intents));
    registry.rail(changes_entry(services));
    registry.rail(alerts_entry(services));
    let plugins = services.plugins().clone();
    registry.on_rail_marks(Box::new(move |cx| {
        let state = plugins.read(cx);
        alert_marks(state.plugins(), state.monitors())
    }));
    registry.on_plugin_tools(plugin_tools(services));
    // The shell follows the agents, the intents list (the Intent tool) and
    // the plugins' news and records, as each feature watches its own state.
    registry.on_view_watch::<Shell>(agents_shell_watch());
    registry.on_view_watch::<Shell>(intents_shell_watch());
    registry.on_view_watch::<Shell>(plugins_shell_watch());
}

/// The plugins' tools on the rail, each with the marks and whether its pane
/// is shown, and where each opens.
fn plugin_tools(services: &ShellServices) -> PluginTools {
    let plugins = services.plugins().clone();
    let rail = {
        let plugins = plugins.clone();
        Box::new(
            move |marks: &HashMap<String, AlertMark>, shown: &[String], cx: &App| {
                let state = plugins.read(cx);
                rail_tools(state.plugins(), marks, state.tool_icons(), shown)
                    .into_iter()
                    .map(rail_tool)
                    .collect()
            },
        )
    };
    let placement =
        Box::new(move |id: &str, cx: &App| plugins.read(cx).plugins().tool(id).map(tool_place));
    PluginTools { rail, placement }
}

/// The rail entry of `feature` that shows `entry`'s pane in the right dock,
/// with that entry's icon and label and no badge.
fn right_dock_entry(feature: &'static str, entry: RightDockEntry) -> RailEntry {
    RailEntry {
        feature: FeatureId(feature),
        icon: entry.icon(),
        label: entry.label(),
        badge: None,
        opens: entry.pane(),
    }
}

/// Changes: a dot in `status-warn` while runs await a decision, as far as
/// they are known, and a label that says how many.
fn changes_entry(services: &ShellServices) -> RailEntry {
    let plugins = services.plugins().clone();
    RailEntry {
        feature: FeatureId("plugins"),
        icon: IconName::ListChecks,
        label: CHANGES_LABEL,
        badge: Some(Box::new(move |cx| {
            let runs = plugins.read(cx).action_runs();
            let awaiting = if runs.known() { runs.awaiting() } else { 0 };
            (awaiting > 0).then(|| RailBadge {
                token: "status-warn",
                label: Some(changes_button_label(awaiting)),
            })
        })),
        opens: CHANGES_PANE,
    }
}

/// Alerts: a dot in the token of the worst open alert that is not muted,
/// while there is one, and a label that says how many there are.
fn alerts_entry(services: &ShellServices) -> RailEntry {
    let plugins = services.plugins().clone();
    RailEntry {
        feature: FeatureId("monitors"),
        icon: IconName::Bell,
        label: ALERTS_LABEL,
        badge: Some(Box::new(move |cx| {
            let (open, tone) = open_not_muted(plugins.read(cx).monitors());
            tone.filter(|_| open > 0).map(|tone| RailBadge {
                token: level_token(tone),
                label: Some(alerts_button_label(open)),
            })
        })),
        opens: ALERTS_PANE,
    }
}
