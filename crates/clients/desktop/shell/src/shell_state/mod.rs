//! Domain-sliced shell state ([`ShellServices`] + 7 domain GPUI entities +
//! [`WorkspaceMeta`] + [`ShellDispatcher`]) and the backward-compatible
//! [`ShellState`] test facade.

use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use gpui_kit::App;
use helmsmith_center_host::PixelRect;
use helmsmith_protocol::daemon::DaemonToken;
use helmsmith_protocol::plugin::ResourceItem;

use crate::link::LinkFailure;
use crate::views::rail::RailEntry;

pub mod domains;
pub mod facade;
pub mod parts;
pub mod tabs;

pub use domains::{
    AppearanceEvent, AppearanceState, ChromeEvent, ChromeState, ConnectionEvent, ConnectionState,
    FullViewAt, IsolationChosen, LeftMenuConfigs, ShellDispatcher, ShellServices, SkillPacksChosen,
    SkillPacksElsewhere, SkillPacksElsewhereVm, WorkspaceMeta,
};
pub use facade::{ShellEvent, ShellState};
pub use parts::{FeatureParts, Given, HomeNotHeld};
pub use tabs::report_center_bounds;
pub use tabs::{TabAgents, TabsEvent, TabsState};

/// How long the views wait for the daemon to answer a command (create or
/// close an agent) before they give up on it and say so.
pub const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

/// How long an `Info` status message stays in the status bar.
pub const DEFAULT_INFO_STATUS_DURATION: Duration = Duration::from_secs(5);

/// Receives the center content area's rectangle.
pub type CenterBoundsListener = Rc<dyn Fn(PixelRect, &mut App)>;

/// Answers the daemon's port and token for new web tabs, or `None` while not
/// connected.
pub type ConnectionInfoSource = Rc<dyn Fn() -> Option<(u16, DaemonToken)>>;

/// Answers the link's last connect error, or `None`.
pub type LinkFailureSource = Rc<dyn Fn() -> Option<LinkFailure>>;

/// Answers the current time, with the offset the views show times in.
pub type Clock = Rc<dyn Fn() -> DateTime<FixedOffset>>;

/// What the right dock shows: one of the rail's built-in entries, a
/// plugin's tool placed on the right, by its full id, or the selected
/// record's detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RightView {
    Entry(RailEntry),
    Tool(String),
    Record,
}

/// The record a tool's table had selected last: a copy of it as the table
/// held it, of the tool `tool_id` (its full id), the plugin `plugin_id` and
/// the resource `resource` (the children's, for a child row).
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedRecord {
    pub tool_id: String,
    pub plugin_id: String,
    pub resource: String,
    pub item: ResourceItem,
}

/// What a feature makes its state with, as the shell's state is made: the
/// shell's own states it wires to (the connection, the chrome, the tabs),
/// the model it starts from, the app-state holder, the shared hooks, the
/// facade, and the parts store it provides its state in.
pub struct StateParts<'a> {
    pub(crate) model: &'a crate::model::ShellModel,
    pub(crate) connection: gpui_kit::Entity<ConnectionState>,
    pub(crate) chrome: gpui_kit::Entity<ChromeState>,
    pub(crate) tabs: gpui_kit::Entity<TabsState>,
    pub(crate) app_state: Rc<std::cell::RefCell<domains::AppStateHolder>>,
    pub(crate) hooks: Rc<domains::SharedHooks>,
    pub(crate) compat: gpui_kit::WeakEntity<ShellState>,
    pub(crate) parts: Rc<FeatureParts>,
}

impl StateParts<'_> {
    /// The model the states start from.
    pub fn model(&self) -> &crate::model::ShellModel {
        self.model
    }

    /// The shell's connection.
    pub fn connection(&self) -> &gpui_kit::Entity<ConnectionState> {
        &self.connection
    }

    /// The shell's chrome.
    pub fn chrome(&self) -> &gpui_kit::Entity<ChromeState> {
        &self.chrome
    }

    /// The shell's tabs.
    pub fn tabs(&self) -> &gpui_kit::Entity<TabsState> {
        &self.tabs
    }

    /// The holder of the runtime's `app-state.json`.
    pub fn app_state(&self) -> &Rc<std::cell::RefCell<domains::AppStateHolder>> {
        &self.app_state
    }

    /// The hooks the shell's states share.
    pub fn hooks(&self) -> &Rc<domains::SharedHooks> {
        &self.hooks
    }

    /// The facade the states keep in step.
    pub fn compat(&self) -> &gpui_kit::WeakEntity<ShellState> {
        &self.compat
    }

    /// The parts store a feature provides its state in.
    pub fn parts(&self) -> &FeatureParts {
        &self.parts
    }
}

/// Makes the features' states of a shell's state ([`StateParts`]), each
/// provided in the parts store: what the app's features give the shell
/// (`Features::states`).
pub type MakeStates = fn(&StateParts<'_>, &mut App);

/// Sends a Workspace's skill packs to the daemon of the shell whose
/// services are given, as its feature does: the list, its answer taken into
/// those services, and the fetch question asked from that answer in the
/// window. Nothing is sent while the shell has no commands.
pub type PushSkillPacks = Rc<
    dyn Fn(
        Vec<helmsmith_protocol::skill_packs::SkillPackChoice>,
        &ShellServices,
        &mut gpui_kit::Window,
        &mut App,
    ),
>;

/// Given the isolation a Workspace's list keeps for a runtime, the push of
/// the agent defaults that sends it to the runtime's daemon, if one is
/// needed and can be sent (the defaults read, the commands there): what the
/// feature that sends the agent defaults gives the app's root.
pub type PushIsolation = Rc<
    dyn Fn(
        Option<helmsmith_protocol::agent::Isolation>,
        &App,
    ) -> Option<
        futures::future::LocalBoxFuture<
            'static,
            Result<helmsmith_protocol::intent::AgentDefaults, crate::link::LinkError>,
        >,
    >,
>;
