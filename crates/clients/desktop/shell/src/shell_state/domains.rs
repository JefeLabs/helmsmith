//! Domain-sliced GPUI entities behind [`ShellServices`], [`WorkspaceMeta`],
//! and [`ShellDispatcher`].
//!
//! Each entity owns a single coherent slice of shell state and wakes only the
//! views observing that slice. [`ShellState`](super::ShellState) mirrors state
//! only as a backward-compatible facade for integration tests; no production
//! view observes [`ShellState`].

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use gpui_kit::{App, Context, Entity, EventEmitter, Pixels, Task, WeakEntity, Window};
use helmsmith_protocol::daemon::{DaemonToken, HostInfo};
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::plugin::ResourceItem;
use helmsmith_runtime_ssh::PathInUse;
use helmsmith_theme::native::NativeTheme;
use helmsmith_theme::state::{AppearanceSettings, ThemeState};
use helmsmith_theme::tokens::{Appearance, ThemeSet};
use tokio::sync::mpsc;

use crate::app_state::{AppState, AppStateKey, AppStateStore, SavedLeftMenu, APP_STATE_FILE_NAME};
use crate::appearance::AppearanceRuntime;
use crate::desktop_model::times::LocalZone;
use crate::layout_store::{
    BottomPaneLayout, LeftPaneLayout, MAX_LEFT_PANE_WIDTH, MIN_LEFT_PANE_WIDTH,
};
use crate::left_menu_state::{Kept, LeftMenu, MenuList};
use crate::link::{CommandSource, DaemonLink, LinkFailure};
use crate::model::{Action, Connection, ShellModel};
use crate::persistence::PersistenceWorker;
use crate::registry::{
    ActionRoutes, ActionTaker, BatchHook, EventBatch, EventRoutes, EventSubscriber, FeatureRoutes,
    RuntimeInfoPart, Settled, Slots,
};
use crate::theme_adapter::{apply_framework_theme, native_theme_for};
use crate::update::{NoUpdater, UpdateState, Updater};
use crate::view_models::{
    connection_banner, default_text_scale, repository_added_text, status_to_show,
    stepped_text_scale, text_scale_steps, BannerVm, LeftPaneMode, SettingsSection, StatusKind,
    StatusMessage,
};
use crate::views::command_slot::ShellCommandHost;
use crate::views::full_views::FullViewButton;
use crate::views::rail::RailEntry;
use crate::workspace_vm::{
    runtime_shape, runtime_spoken, shown_name_or_id, THIS_COMPUTER_IN_SENTENCE,
};
use crate::workspaces::{Place, Runtime, RuntimeId, RuntimeShape, Workspace, BUILT_IN_NAME};

use super::facade::ShellState;
use super::parts::{FeatureParts, Given};
use super::tabs::TabsState;
use super::{
    Clock, ConnectionInfoSource, LinkFailureSource, RightView, SelectedRecord, ShellEvent,
    DEFAULT_COMMAND_TIMEOUT, DEFAULT_INFO_STATUS_DURATION,
};

const LINK_ERROR_POLL: Duration = Duration::from_secs(1);

/// Shared UI-thread config/test timings accessible from both [`ConnectionState`],
/// [`ChromeState`], and the [`ShellState`] facade (some tests call `&mut self`
/// setters without `cx`).
pub struct SharedHooks {
    pub(crate) command_timeout: Cell<Duration>,
    pub(crate) info_status_duration: Cell<Duration>,
    in_facade_depth: Cell<usize>,
    pub(crate) bottom: Cell<BottomPaneLayout>,
    pub(crate) changes_shown: Cell<bool>,
    /// The Alerts entry is the bottom pane's view (exclusive with Changes).
    pub(crate) alerts_shown: Cell<bool>,
}

impl SharedHooks {
    pub(crate) fn new() -> Self {
        Self {
            command_timeout: Cell::new(DEFAULT_COMMAND_TIMEOUT),
            info_status_duration: Cell::new(DEFAULT_INFO_STATUS_DURATION),
            in_facade_depth: Cell::new(0),
            bottom: Cell::new(BottomPaneLayout::default()),
            changes_shown: Cell::new(false),
            alerts_shown: Cell::new(false),
        }
    }

    /// Whether a facade call is under way: its states tell their watchers
    /// once, at its end.
    pub fn in_facade(&self) -> bool {
        self.in_facade_depth.get() > 0
    }

    /// The bottom pane's layout.
    pub fn bottom_layout(&self) -> BottomPaneLayout {
        self.bottom.get()
    }

    /// Whether Changes is the bottom pane's view.
    pub fn changes_shown(&self) -> bool {
        self.changes_shown.get()
    }

    /// Whether Alerts is the bottom pane's view.
    pub fn alerts_shown(&self) -> bool {
        self.alerts_shown.get()
    }
}

pub(crate) struct FacadeGuard(pub(crate) Rc<SharedHooks>);

impl FacadeGuard {
    pub(crate) fn enter(hooks: &Rc<SharedHooks>) -> Self {
        hooks.in_facade_depth.set(hooks.in_facade_depth.get() + 1);
        Self(hooks.clone())
    }
}

impl Drop for FacadeGuard {
    fn drop(&mut self) {
        self.0
            .in_facade_depth
            .set(self.0.in_facade_depth.get().saturating_sub(1));
    }
}

/// Authoritative [`AppState`] holder shared by [`ChromeState`],
/// `WorkspaceAgentsState`, and the [`ShellState`] facade so mutations to
/// its keys (`last_repo_id`, `last_agent_repo_id`,
/// `collapsed_settings_sections`, `right_pane`, `bottom_tool`, `tab_layout`
/// and `agent_order`, as [`AppStateKey`] names them) never overwrite each
/// other when persisting `app-state.json`.
pub struct AppStateHolder {
    pub(crate) store: Option<AppStateStore>,
    pub(crate) state: AppState,
    pub(crate) persistence: Option<Arc<PersistenceWorker>>,
}

impl AppStateHolder {
    pub(crate) fn new(
        store: Option<AppStateStore>,
        persistence: Option<Arc<PersistenceWorker>>,
    ) -> Self {
        let state = store.as_ref().map(AppStateStore::load).unwrap_or_default();
        Self {
            store,
            state,
            persistence,
        }
    }

    /// Saves `key`, the value that just changed, and no other: a value this
    /// holder read before another shell's or an earlier change landed in
    /// the file is never written back over it.
    /// The state as held.
    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// Changes the state with `change`, and saves `key` alone: the key
    /// `change` changed, so that keys others hold are never overwritten.
    pub fn change(&mut self, key: AppStateKey, change: impl FnOnce(&mut AppState)) {
        change(&mut self.state);
        self.save(key);
    }

    pub(crate) fn save(&self, key: AppStateKey) {
        let Some(store) = &self.store else {
            return;
        };
        if let Some(worker) = &self.persistence {
            // Made over what the file holds when the write's turn comes, so
            // that the keys another write left there (`shown_runtime`, the
            // other runtimes' values, a newer app's) are kept. A failure to
            // make it or to write it is the worker's to say.
            let (writer, state) = (store.clone(), self.state.clone());
            worker.enqueue_update(
                store.home().to_path_buf(),
                APP_STATE_FILE_NAME.to_string(),
                Box::new(move || writer.key_bytes(&state, key)),
                Some(Box::new(move |err| {
                    tracing::warn!(kind = ?err.kind(), "cannot save the app's state");
                })),
            );
        } else if let Err(e) = store.save_key(&self.state, key) {
            tracing::warn!(kind = ?e.kind(), "cannot save the app's state");
        }
    }
}

/// Single source of truth for the open Workspace metadata (`name`, `is_remote`,
/// full `Workspace` record, and active `runtime_name`). Observed by
/// the Workspace card (`WorkspaceCard`) and shell header.
pub struct WorkspaceMeta {
    workspace: Option<Workspace>,
    workspace_name: String,
    workspace_is_remote: bool,
    runtime_name: String,
    /// The runtime `set_workspace` was given; `None` before it is called.
    shown: Option<RuntimeId>,
    /// Another Workspace of the app's list has a usable runtime on this
    /// computer, as the root last told it.
    others_here: bool,
    hooks: Rc<SharedHooks>,
    compat: Option<WeakEntity<ShellState>>,
}

impl WorkspaceMeta {
    pub(crate) fn new(hooks: Rc<SharedHooks>, compat: Option<WeakEntity<ShellState>>) -> Self {
        Self {
            workspace: None,
            workspace_name: BUILT_IN_NAME.to_owned(),
            workspace_is_remote: false,
            runtime_name: THIS_COMPUTER_IN_SENTENCE.to_owned(),
            shown: None,
            others_here: false,
            hooks,
            compat,
        }
    }

    pub fn workspace(&self) -> Option<&Workspace> {
        self.workspace.as_ref()
    }

    /// The runtime `set_workspace` was given, as the Workspace holds it;
    /// `None` before then, or when the Workspace no longer has a usable
    /// runtime of that id.
    pub fn shown_runtime(&self) -> Option<&Runtime> {
        let shown = self.shown.as_ref()?;
        self.workspace.as_ref()?.find(shown)
    }

    /// The shape the shown runtime's dots are drawn in ([`runtime_shape`]):
    /// the circle before `set_workspace`, or while the Workspace has fewer
    /// than two usable runtimes.
    pub fn shown_shape(&self) -> RuntimeShape {
        match (&self.workspace, &self.shown) {
            (Some(workspace), Some(shown)) => runtime_shape(workspace, shown),
            _ => RuntimeShape::Circle,
        }
    }

    /// How the agents' and intents' labels name the shown runtime
    /// ([`runtime_spoken`]): `None` before `set_workspace`, or while the
    /// Workspace has fewer than two usable runtimes.
    pub fn shown_in_sentence(&self) -> Option<String> {
        runtime_spoken(self.workspace.as_ref()?, self.shown.as_ref()?)
    }

    /// The open Workspace is now `workspace`, as the list holds it, shown at
    /// its runtime `shown`: whether it is remote is that runtime's place
    /// (the first runtime's, should `shown` not be one it can use).
    pub fn set_workspace(
        &mut self,
        workspace: Workspace,
        shown: &RuntimeId,
        cx: &mut Context<Self>,
    ) {
        let name = shown_name_or_id(&workspace.name, &workspace.id);
        let is_remote = workspace.find(shown).map_or_else(
            || workspace.is_remote(),
            |runtime| matches!(runtime.place, Place::Ssh(_)),
        );
        let changed = self.workspace.as_ref() != Some(&workspace)
            || self.workspace_name != name
            || self.workspace_is_remote != is_remote
            || self.shown.as_ref() != Some(shown);
        self.workspace = Some(workspace);
        self.shown = Some(shown.clone());
        self.workspace_name = name.clone();
        self.workspace_is_remote = is_remote;
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_meta_from_domain(
                        self.workspace_name.clone(),
                        self.workspace_is_remote,
                        self.runtime_name.clone(),
                    );
                    cx.notify();
                });
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Whether another Workspace of the app's list has a usable runtime on
    /// this computer; `false` until the root says so.
    pub fn others_here(&self) -> bool {
        self.others_here
    }

    /// Notifies on a change only.
    pub fn set_others_here(&mut self, others: bool, cx: &mut Context<Self>) {
        if self.others_here == others {
            return;
        }
        self.others_here = others;
        cx.notify();
    }

    pub fn workspace_name(&self) -> &str {
        &self.workspace_name
    }

    pub fn set_workspace_name(&mut self, name: String, cx: &mut Context<Self>) {
        if self.workspace_name == name {
            return;
        }
        self.workspace_name = name.clone();
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_meta_from_domain(
                        self.workspace_name.clone(),
                        self.workspace_is_remote,
                        self.runtime_name.clone(),
                    );
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn workspace_is_remote(&self) -> bool {
        self.workspace_is_remote
    }

    pub fn set_workspace_is_remote(&mut self, remote: bool, cx: &mut Context<Self>) {
        if self.workspace_is_remote == remote {
            return;
        }
        self.workspace_is_remote = remote;
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_meta_from_domain(
                        self.workspace_name.clone(),
                        self.workspace_is_remote,
                        self.runtime_name.clone(),
                    );
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    pub fn runtime_name(&self) -> &str {
        &self.runtime_name
    }

    pub fn set_runtime_name(&mut self, name: String, cx: &mut Context<Self>) {
        if self.runtime_name == name {
            return;
        }
        self.runtime_name = name;
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_meta_from_domain(
                        self.workspace_name.clone(),
                        self.workspace_is_remote,
                        self.runtime_name.clone(),
                    );
                    cx.notify();
                });
            }
        }
        cx.notify();
    }
}

/// Connection lifecycle events emitted by [`ConnectionState`] for
/// [`CommandSlot`](crate::views::command_slot::CommandSlot)s and observers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionEvent {
    Connected,
    Dropped,
}

/// Called when this shell's Settings sends an Isolation choice: the app
/// forgets the isolation kept with the runtime that shell was built for (the
/// one runtime its saves are sent to), whatever the daemon answers, so a push
/// that failed earlier never undoes the choice.
pub type IsolationChosen = Rc<dyn Fn(&mut App)>;

/// What a shell's Settings say of its Workspace's runtimes not shown: each
/// side push's last outcome (the runtime's name in a sentence, and how it
/// ended), and each runtime another Workspace may share (the runtime's
/// name, and that Workspace's).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillPacksElsewhereVm {
    pub outcomes: Vec<(String, crate::link::SideOutcome)>,
    pub shared: Vec<(String, String)>,
}

/// Reads [`SkillPacksElsewhereVm`] from the app's root.
pub type SkillPacksElsewhere = Rc<dyn Fn(&App) -> SkillPacksElsewhereVm>;

/// Called when this shell's Settings chooses the Workspace's skill packs
/// (`None`: back to the defaults): the app keeps the list with the Workspace,
/// saves it and pushes it to the runtime shown.
pub type SkillPacksChosen = Rc<
    dyn Fn(Option<Vec<helmsmith_protocol::skill_packs::SkillPackChoice>>, &mut Window, &mut App),
>;

pub struct ConnectionState {
    connection: Connection,
    /// How many times the link became connected ([`ConnectionState::connects`]).
    connects: u64,
    last_seq: Option<u64>,
    link: Option<Arc<DaemonLink>>,
    link_error: Option<LinkFailure>,
    link_failure: Option<LinkFailureSource>,
    connection_info: Option<ConnectionInfoSource>,
    daemon_host: Option<HostInfo>,
    data_path: Option<PathInUse>,
    held: Option<String>,
    /// What the shell was given, the command overrides among it.
    given: Given,
    isolation_chosen: Option<IsolationChosen>,
    skill_packs_chosen: Option<SkillPacksChosen>,
    skill_packs_elsewhere: Option<SkillPacksElsewhere>,
    clock: Option<Clock>,
    hooks: Rc<SharedHooks>,
    _pump: Option<Task<()>>,
    error_watch: Option<Task<()>>,
    meta: Entity<WorkspaceMeta>,
    compat: Option<WeakEntity<ShellState>>,
    /// The person answered a restart's question "Not now": the banner keeps
    /// Restart alone until the Workspace is opened again.
    not_now: bool,
}

impl EventEmitter<ConnectionEvent> for ConnectionState {}

impl CommandSource for ConnectionState {
    fn given(&self) -> &Given {
        &self.given
    }

    fn given_mut(&mut self) -> &mut Given {
        &mut self.given
    }

    fn daemon_link(&self) -> Option<&DaemonLink> {
        self.link.as_deref()
    }
}

impl ConnectionState {
    pub(crate) fn new(
        link: Option<Arc<DaemonLink>>,
        given: Given,
        hooks: Rc<SharedHooks>,
        meta: Entity<WorkspaceMeta>,
        compat: Option<WeakEntity<ShellState>>,
    ) -> Self {
        let mut state = Self {
            connection: Connection::default(),
            connects: 0,
            last_seq: None,
            link,
            link_error: None,
            link_failure: None,
            connection_info: None,
            daemon_host: None,
            data_path: None,
            held: None,
            given,
            isolation_chosen: None,
            skill_packs_chosen: None,
            skill_packs_elsewhere: None,
            clock: None,
            hooks,
            _pump: None,
            error_watch: None,
            meta,
            compat,
            not_now: false,
        };
        state.link_error = state.current_link_error();
        state
    }

    /// Restart (or Retry) in the banner: the link tries again with one stop
    /// of the local daemon allowed, the person's own.
    pub fn restart_daemon(&mut self, cx: &mut Context<Self>) {
        self.not_now = false;
        if let Some(link) = &self.link {
            link.press_restart();
        }
        // The question is gone while the restart goes.
        self.link_error = self.current_link_error();
        cx.notify();
    }

    /// Not now in the banner: nothing is stopped, and the banner keeps
    /// Restart alone.
    pub fn not_now(&mut self, cx: &mut Context<Self>) {
        self.not_now = true;
        cx.notify();
    }

    pub fn compat_weak(&self) -> Option<WeakEntity<ShellState>> {
        self.compat.clone()
    }

    pub(crate) fn start_background(
        &mut self,
        actions: Option<mpsc::Receiver<Action>>,
        services: ShellServices,
        cx: &mut Context<Self>,
    ) {
        if let Some(rx) = actions {
            self._pump = Some(pump_actions(rx, services.clone(), cx));
        }
        self.sync_error_watch(services, cx);
    }

    pub fn connection(&self) -> Connection {
        self.connection
    }

    /// How many times the link became connected since the shell was made. Counted as each
    /// change arrives, so a connection lost and back told together still moves it.
    pub fn connects(&self) -> u64 {
        self.connects
    }

    pub fn last_seq(&self) -> Option<u64> {
        self.last_seq
    }

    pub fn link(&self) -> Option<&DaemonLink> {
        self.link.as_deref()
    }

    pub fn daemon_host(&self) -> Option<&HostInfo> {
        self.daemon_host.as_ref()
    }

    pub fn data_path(&self) -> Option<&PathInUse> {
        self.data_path.as_ref()
    }

    pub fn held(&self) -> Option<&str> {
        self.held.as_deref()
    }

    pub fn link_error(&self) -> Option<&LinkFailure> {
        self.link_error.as_ref()
    }

    pub fn is_polling_link_error(&self) -> bool {
        self.error_watch.is_some()
    }

    pub fn command_timeout(&self) -> Duration {
        self.hooks.command_timeout.get()
    }

    pub fn set_command_timeout(&mut self, timeout: Duration) {
        self.hooks.command_timeout.set(timeout);
    }

    pub fn now(&self) -> DateTime<FixedOffset> {
        match &self.clock {
            Some(clock) => clock(),
            None => chrono::Local::now().fixed_offset(),
        }
    }

    pub fn zone(&self) -> Box<dyn LocalZone> {
        match &self.clock {
            Some(clock) => Box::new(*clock().offset()),
            None => Box::new(chrono::Local),
        }
    }

    pub(crate) fn set_clock(&mut self, clock: Clock) {
        self.clock = Some(clock);
    }

    pub fn connection_info(&self) -> Option<(u16, DaemonToken)> {
        match &self.connection_info {
            Some(source) => source(),
            None => self.link.as_deref().and_then(DaemonLink::connection_info),
        }
    }

    pub(crate) fn set_connection_info(&mut self, source: ConnectionInfoSource) {
        self.connection_info = Some(source);
    }

    /// A clone of the hook the app gave this shell, called when its Settings
    /// sends an Isolation choice ([`IsolationChosen`]); `None` when the shell
    /// was given none.
    pub fn isolation_chosen(&self) -> Option<IsolationChosen> {
        self.isolation_chosen.clone()
    }

    pub(crate) fn set_isolation_chosen(&mut self, hook: IsolationChosen) {
        self.isolation_chosen = Some(hook);
    }

    /// A clone of the hook the app gave this shell, called when its Settings
    /// chooses the skill packs ([`SkillPacksChosen`]); `None` when the shell
    /// was given none.
    pub fn skill_packs_chosen(&self) -> Option<SkillPacksChosen> {
        self.skill_packs_chosen.clone()
    }

    pub(crate) fn set_skill_packs_chosen(&mut self, hook: SkillPacksChosen) {
        self.skill_packs_chosen = Some(hook);
    }

    /// What Settings say of the Workspace's runtimes not shown, as the app
    /// tells it; empty when the shell was given no hook.
    pub fn skill_packs_elsewhere(&self, cx: &App) -> SkillPacksElsewhereVm {
        self.skill_packs_elsewhere
            .as_ref()
            .map(|hook| hook(cx))
            .unwrap_or_default()
    }

    pub(crate) fn set_skill_packs_elsewhere(&mut self, hook: SkillPacksElsewhere) {
        self.skill_packs_elsewhere = Some(hook);
    }

    pub fn repo_path_home(&self, cx: &App) -> Option<PathBuf> {
        let said = self
            .daemon_host
            .as_ref()
            .and_then(|host| host.user_home.as_ref());
        let is_remote = self.meta.read(cx).workspace_is_remote();
        match said {
            Some(home) => Some(PathBuf::from(home)),
            None if is_remote => None,
            None => std::env::home_dir(),
        }
    }

    pub fn banner(&self, cx: &App) -> Option<BannerVm> {
        if let Some(note) = &self.held {
            return Some(BannerVm {
                text: note.clone(),
                severity: crate::view_models::BannerSeverity::Warning,
                hint: None,
                actions: Vec::new(),
            });
        }
        if let (
            true,
            Some(LinkFailure::RestartAsked {
                running_agents,
                busy,
                order,
            }),
        ) = (self.not_now, &self.link_error)
        {
            return Some(crate::desktop_model::banners::restart_banner(
                *running_agents,
                *busy,
                *order,
                true,
            ));
        }
        let runtime_name = self.meta.read(cx).runtime_name();
        connection_banner(runtime_name, &self.connection, self.link_error.as_ref())
    }

    pub fn status_message(&self, chrome: &ChromeState, cx: &App) -> Option<StatusMessage> {
        if let Some(note) = &self.held {
            return Some(StatusMessage::info(note));
        }
        let runtime_name = self.meta.read(cx).runtime_name();
        status_to_show(
            runtime_name,
            &self.connection,
            self.link_error.as_ref(),
            chrome.status(),
        )
    }

    pub(crate) fn current_link_error(&self) -> Option<LinkFailure> {
        match &self.link_failure {
            Some(source) => source(),
            None => self.link.as_deref().and_then(DaemonLink::last_failure),
        }
    }

    pub(crate) fn set_link_failure_source(
        &mut self,
        source: LinkFailureSource,
        services: &ShellServices,
        cx: &mut Context<Self>,
    ) {
        self.link_failure = Some(source);
        self.refresh_link_error(cx);
        self.sync_error_watch(services.clone(), cx);
    }

    fn refresh_link_error(&mut self, cx: &mut Context<Self>) {
        let latest = self.current_link_error();
        if latest != self.link_error {
            self.link_error = latest.clone();
            if !self.hooks.in_facade() {
                if let Some(compat) = &self.compat {
                    let polling = self.error_watch.is_some();
                    let _ = compat.update(cx, |s, cx| {
                        s.sync_link_error_from_domain(latest, polling);
                        cx.notify();
                    });
                }
            }
            cx.notify();
        }
    }

    fn sync_error_watch(&mut self, services: ShellServices, cx: &mut Context<Self>) {
        let has_source = self.link.is_some() || self.link_failure.is_some();
        let wanted = has_source && self.connection != Connection::Connected;
        match (wanted, self.error_watch.is_some()) {
            (true, false) => {
                tracing::debug!("polling the daemon link's error while disconnected");
                self.error_watch = Some(watch_link_error(services, cx));
            }
            (false, true) => {
                tracing::debug!("stopped polling the daemon link's error");
                self.error_watch = None;
            }
            _ => {}
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let polling = self.error_watch.is_some();
                let _ = compat.update(cx, |s, _| {
                    s.sync_error_watch_flag(polling);
                });
            }
        }
    }

    /// Stops the link without blocking the UI thread; joins the worker thread
    /// asynchronously on GPUI's background executor.
    pub fn stop_link(&mut self, cx: &mut Context<Self>) {
        if self.link.is_some() {
            tracing::debug!("stopping the daemon link");
        }
        self._pump = None;
        self.error_watch = None;
        if let Some(link) = self.link.take() {
            if let Some(thread) = link.begin_shutdown() {
                cx.background_executor()
                    .spawn(async move {
                        let _ = thread.join();
                    })
                    .detach();
            }
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, _| {
                    s.clear_link_compat();
                });
            }
        }
    }

    /// Stops the link as [`ConnectionState::stop_link`] does, and returns a
    /// background task that ends once the link's thread has: from then on
    /// no connect of this link is under way, so none can start a daemon.
    /// `None` when there was no link.
    pub fn stop_link_joined(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        tracing::debug!("stopping the daemon link, and waiting for its thread");
        self._pump = None;
        self.error_watch = None;
        let joined = self.link.take().and_then(|link| {
            link.begin_shutdown().map(|thread| {
                cx.background_executor().spawn(async move {
                    let _ = thread.join();
                })
            })
        });
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, _| {
                    s.clear_link_compat();
                });
            }
        }
        joined
    }

    /// Non-blocking hold-link-off: signals stop and returns a background join
    /// task that completes once the link thread has fully exited (preserving S1
    /// before SSH checks start, without stalling the GPUI main thread).
    pub fn hold_link_off(
        &mut self,
        note: String,
        services: &ShellServices,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        tracing::debug!("holding the daemon link off while steps run");
        self._pump = None;
        self.error_watch = None;
        let join_task = self.link.take().and_then(|link| {
            link.begin_shutdown().map(|thread| {
                cx.background_executor().spawn(async move {
                    let _ = thread.join();
                })
            })
        });
        let was_connected = self.connection == Connection::Connected;
        self.held = Some(note.clone());
        let conn_changed = std::mem::replace(&mut self.connection, Connection::Reconnecting)
            != Connection::Reconnecting;
        self.sync_error_watch(services.clone(), cx);
        if was_connected {
            cx.emit(ConnectionEvent::Dropped);
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_hold_link_off_from_domain(note, cx);
                });
            }
        }
        if conn_changed || self.held.is_some() {
            cx.notify();
        }
        join_task
    }

    /// Note: `DaemonLink` is always `Arc<DaemonLink>`; exposing `Arc` allows
    /// `AgentCommands` etc. without locking or lifetime issues.
    pub(crate) fn set_connection(
        &mut self,
        connection: Connection,
        cx: &mut Context<Self>,
    ) -> bool {
        let was_connected = self.connection == Connection::Connected;
        let changed = std::mem::replace(&mut self.connection, connection) != connection;
        if changed {
            if connection == Connection::Connected {
                self.connects += 1;
                cx.emit(ConnectionEvent::Connected);
            } else if was_connected {
                cx.emit(ConnectionEvent::Dropped);
            }
            cx.notify();
        }
        changed
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.connection = model.connection();
        self.last_seq = model.last_seq();
        self.daemon_host = model.daemon_host().cloned();
        self.data_path = model.data_path().cloned();
        self.link_error = self.current_link_error();
    }
}

/// Appearance event emitted once after gpui-component and native theme update
/// (after the native theme alone for a side pane text change).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceEvent {
    ThemeChanged,
}

pub struct AppearanceState {
    appearance: AppearanceRuntime,
    theme_state: ThemeState,
    native_theme: Option<Rc<NativeTheme>>,
    hooks: Rc<SharedHooks>,
    chrome: WeakEntity<ChromeState>,
    tabs: WeakEntity<TabsState>,
    compat: Option<WeakEntity<ShellState>>,
}

impl EventEmitter<AppearanceEvent> for AppearanceState {}

impl AppearanceState {
    pub(crate) fn new(
        appearance: AppearanceRuntime,
        hooks: Rc<SharedHooks>,
        cx: &mut Context<Self>,
    ) -> Self {
        let theme_state = appearance.state();
        let side_pane_text = appearance.settings().side_pane_text;
        let native_theme =
            apply_framework_theme(appearance.set(), &theme_state, side_pane_text, cx).map(Rc::new);
        tracing::debug!(?theme_state, "starting theme");
        Self {
            appearance,
            theme_state,
            native_theme,
            hooks,
            chrome: WeakEntity::new_invalid(),
            tabs: WeakEntity::new_invalid(),
            compat: None,
        }
    }

    pub(crate) fn wire(
        &mut self,
        chrome: WeakEntity<ChromeState>,
        tabs: WeakEntity<TabsState>,
        compat: WeakEntity<ShellState>,
    ) {
        self.chrome = chrome;
        self.tabs = tabs;
        self.compat = Some(compat);
    }

    pub fn native_theme(&self) -> Option<&NativeTheme> {
        self.native_theme.as_deref()
    }

    pub fn shared_native_theme(&self) -> Option<Rc<NativeTheme>> {
        self.native_theme.clone()
    }

    pub fn theme_state(&self) -> &ThemeState {
        &self.theme_state
    }

    pub fn theme_set(&self) -> &'static ThemeSet {
        self.appearance.set()
    }

    pub fn appearance_settings(&self) -> &AppearanceSettings {
        self.appearance.settings()
    }

    pub fn set_appearance(&mut self, settings: AppearanceSettings, cx: &mut Context<Self>) {
        tracing::debug!(?settings, "appearance settings");
        let side_pane_text = self.appearance.settings().side_pane_text;
        let change = self.appearance.update_settings(settings.clone());
        if let Some(e) = change.save_error {
            tracing::warn!(kind = ?e.kind(), "cannot save the app settings");
            let _ = self.chrome.update(cx, |chrome, cx| {
                chrome.set_status(
                    StatusMessage::error(format!("Could not save settings: {e}")),
                    false,
                    cx,
                );
            });
        }
        if let Some(state) = change.state {
            self.apply_theme_state(state, cx);
        } else if self.appearance.settings().side_pane_text != side_pane_text {
            self.apply_side_pane_text(cx);
        } else if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |s, cx| {
                    s.sync_appearance_from_domain(
                        settings,
                        self.theme_state.clone(),
                        self.native_theme.clone(),
                        false,
                        cx,
                    );
                });
            }
        }
        cx.notify();
    }

    /// Makes the text one of the keys' 5% steps larger (`up`) or smaller,
    /// applied and saved as [`Self::set_appearance`] applies and saves any
    /// change. Returns the new scale, or `None` at either end, where nothing
    /// changes and nothing is saved.
    pub fn step_text_scale(&mut self, up: bool, cx: &mut Context<Self>) -> Option<f64> {
        let steps = text_scale_steps(&self.theme_set().base.text_scale);
        let next = stepped_text_scale(&steps, self.theme_state.text_scale, up)?;
        tracing::debug!(next, "text size stepped");
        self.set_text_scale(next, cx);
        Some(next)
    }

    /// Returns the text to the theme set's default size, as the keys' steps
    /// hold it ([`default_text_scale`]), applied and saved as
    /// [`Self::step_text_scale`] does. Returns the new scale, or `None` when
    /// the text is at that size already, where nothing is saved.
    pub fn reset_text_scale(&mut self, cx: &mut Context<Self>) -> Option<f64> {
        let next = default_text_scale(&self.theme_set().base.text_scale);
        if self.theme_state.text_scale == next {
            return None;
        }
        tracing::debug!(next, "text size stepped");
        self.set_text_scale(next, cx);
        Some(next)
    }

    /// Sets the text to `scale`, a Settings preset's, applied and saved as
    /// [`Self::step_text_scale`] does. Returns the new scale, or `None` when
    /// the text is at that size already, where nothing is saved.
    pub fn choose_text_scale(&mut self, scale: f64, cx: &mut Context<Self>) -> Option<f64> {
        if self.theme_state.text_scale == scale {
            return None;
        }
        tracing::debug!(scale, "text size chosen");
        self.set_text_scale(scale, cx);
        Some(scale)
    }

    fn set_text_scale(&mut self, next: f64, cx: &mut Context<Self>) {
        let settings = AppearanceSettings {
            text_scale: next,
            ..self.appearance_settings().clone()
        };
        self.set_appearance(settings, cx);
    }

    pub fn set_system_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        tracing::debug!(?appearance, "system appearance");
        if let Some(state) = self.appearance.set_system_appearance(appearance) {
            self.apply_theme_state(state, cx);
        }
    }

    fn apply_theme_state(&mut self, state: ThemeState, cx: &mut Context<Self>) {
        let side_pane_text = self.appearance.settings().side_pane_text;
        let native = apply_framework_theme(self.appearance.set(), &state, side_pane_text, cx);
        tracing::debug!(?state, "theme changed");
        if let Some(native) = native {
            self.native_theme = Some(Rc::new(native));
        }
        self.theme_state = state.clone();
        let _ = self.tabs.update(cx, |tabs, _| {
            tabs.tabs.set_theme(state);
        });
        self.theme_changed(cx);
    }

    /// Rebuilds the native theme for the side pane text now saved. The theme
    /// state is unchanged, so gpui-component's theme and the tabs' are left
    /// as they are.
    fn apply_side_pane_text(&mut self, cx: &mut Context<Self>) {
        let side_pane_text = self.appearance.settings().side_pane_text;
        tracing::debug!(level = %side_pane_text.code(), "side pane text changed");
        if let Some(native) = native_theme_for(self.appearance.set(), &self.theme_state) {
            self.native_theme = Some(Rc::new(native.with_side_pane_text(side_pane_text)));
        }
        self.theme_changed(cx);
    }

    /// Tells the views, and the shell state unless it made the change, that
    /// the theme they paint with changed.
    fn theme_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(AppearanceEvent::ThemeChanged);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let settings = self.appearance.settings().clone();
                let state = self.theme_state.clone();
                let native_theme = self.native_theme.clone();
                let _ = compat.update(cx, |s, cx| {
                    s.sync_appearance_from_domain(settings, state, native_theme, true, cx);
                });
            }
        }
        cx.notify();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChromeEvent {
    LeftPaneChanged,
    Reveal(RailEntry),
    FocusSettings(SettingsSection),
    OpenIntent(IntentId),
    RightDockChanged,
    BottomPaneChanged,
}

/// Whether the open full view shows its cards or the page a card opened.
/// A view without cards is drawn as it is, whichever this says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FullViewAt {
    #[default]
    Cards,
    Page,
}

pub struct ChromeState {
    left_pane: LeftPaneLayout,
    /// The left menu's state; `left_pane`'s mode and hidden flag are drawn
    /// from it.
    left_menu: LeftMenu,
    left_menu_configs: Option<Rc<dyn LeftMenuConfigs>>,
    right_dock_open: bool,
    right_tool: Option<String>,
    right_record: bool,
    bottom: BottomPaneLayout,
    changes_shown: bool,
    app_state: Rc<RefCell<AppStateHolder>>,
    status: Option<StatusMessage>,
    status_timer: Option<Task<()>>,
    status_set_offline: bool,
    hooks: Rc<SharedHooks>,
    updater: Rc<dyn Updater>,
    update: UpdateState,
    update_task: Option<Task<()>>,
    connection: WeakEntity<ConnectionState>,
    right_reads: Option<Rc<dyn RightDockReads>>,
    compat: Option<WeakEntity<ShellState>>,
    full_view: Option<&'static str>,
    full_view_at: FullViewAt,
}

/// The record selection of the feature whose records the right dock shows,
/// as the shell's facade keeps it in step: a part that feature provides.
pub trait RecordSelection {
    /// Selects `record`, if its tool is listed.
    fn select(&self, record: SelectedRecord, cx: &mut App);
    /// Gives the selected record `item`, if it is that record, read again.
    fn refresh(&self, plugin_id: &str, resource: &str, item: &ResourceItem, cx: &mut App);
    /// Whether a record is selected.
    fn selected(&self, cx: &App) -> bool;
}

/// What the left menu's Configs list shows (the full views' buttons, in
/// their order) and what a press on one does: the shell's, given to the
/// agents pane, which draws the list in its own rows.
pub trait LeftMenuConfigs {
    /// The buttons, in the Configs order.
    fn buttons(&self, cx: &App) -> Vec<FullViewButton>;
    /// A press on the button of the full view `id`.
    fn press(&self, id: &'static str, window: &mut Window, cx: &mut App);
}

/// What the right dock reads of the feature whose tools and records it
/// shows: none until that feature gives them.
pub trait RightDockReads {
    /// Whether a record is selected, of a tool that is listed.
    fn record_shown(&self, cx: &App) -> bool;
    /// Whether `record` is of a tool that is listed.
    fn record_listed(&self, record: &SelectedRecord, cx: &App) -> bool;
    /// Whether the tool `id` is listed and placed on the right.
    fn tool_on_right(&self, id: &str, cx: &App) -> bool;
}

impl EventEmitter<ChromeEvent> for ChromeState {}

impl ChromeState {
    pub(crate) fn new(
        left_pane: LeftPaneLayout,
        app_state: Rc<RefCell<AppStateHolder>>,
        hooks: Rc<SharedHooks>,
    ) -> Self {
        // The Workspace's kept menu; without one, the layout file's mode,
        // shown.
        let kept = app_state.borrow().state.left_menu;
        let left_menu = kept.map_or_else(
            || LeftMenu::new(left_pane.mode, false),
            |kept| LeftMenu::new(kept.mode, kept.hidden).with_list(kept.list),
        );
        let left_pane = LeftPaneLayout {
            mode: left_menu.mode(),
            hidden: left_menu.drawn_hidden(),
            ..left_pane
        };
        Self {
            left_pane,
            left_menu,
            left_menu_configs: None,
            right_dock_open: true,
            right_tool: None,
            right_record: false,
            bottom: BottomPaneLayout::default(),
            changes_shown: false,
            app_state,
            status: None,
            status_timer: None,
            status_set_offline: false,
            hooks,
            updater: Rc::new(NoUpdater),
            update: UpdateState::UpToDate,
            update_task: None,
            connection: WeakEntity::new_invalid(),
            right_reads: None,
            compat: None,
            full_view: None,
            full_view_at: FullViewAt::Cards,
        }
    }

    /// The full view open over the center, by its id: none while the center
    /// is shown.
    pub fn full_view(&self) -> Option<&'static str> {
        self.full_view
    }

    /// Whether the open full view shows its cards or its page; the cards
    /// with none open.
    pub fn full_view_at(&self) -> FullViewAt {
        if self.full_view.is_some() {
            self.full_view_at
        } else {
            FullViewAt::Cards
        }
    }

    /// Opens the full view `id` over the center, in place of one open, on
    /// its cards. Nothing when `id` is open, on its cards or its page.
    pub fn show_full_view(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if self.full_view == Some(id) {
            return;
        }
        tracing::debug!(view = id, at = ?FullViewAt::Cards, "full view shown");
        self.full_view = Some(id);
        self.full_view_at = FullViewAt::Cards;
        self.full_view_opened(cx);
        cx.notify();
    }

    /// Shows the full view `id`'s page, opening the view first when it is
    /// not open: what a feature does when it shows an item by itself.
    pub fn show_full_view_page(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if self.full_view == Some(id) && self.full_view_at == FullViewAt::Page {
            return;
        }
        tracing::debug!(view = id, at = ?FullViewAt::Page, "full view page");
        let opened = self.full_view != Some(id);
        self.full_view = Some(id);
        self.full_view_at = FullViewAt::Page;
        if opened {
            self.full_view_opened(cx);
        }
        cx.notify();
    }

    /// The open full view back to its cards; nothing with none open.
    pub fn show_full_view_cards(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.full_view else {
            return;
        };
        if self.full_view_at == FullViewAt::Cards {
            return;
        }
        tracing::debug!(view = id, at = ?FullViewAt::Cards, "full view cards");
        self.full_view_at = FullViewAt::Cards;
        cx.notify();
    }

    /// Leaves the full view: the center, the rail, the right dock and the
    /// bottom pane are drawn again as they were. Nothing with none open.
    pub fn leave_full_view(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.full_view.take() {
            self.full_view_at = FullViewAt::Cards;
            tracing::debug!(view = id, "full view left");
            // Leaving brings back the person's choice.
            self.set_left_menu_hidden_by_view(false, cx);
            cx.notify();
        }
    }

    /// A full view was opened (from none or another): the left menu hides
    /// while the view's option is on, once for this opening. Steps inside
    /// the view never hide it again.
    fn full_view_opened(&mut self, cx: &mut Context<Self>) {
        let hides = self.full_view.is_some_and(|id| self.hides_left_menu(id));
        self.set_left_menu_hidden_by_view(hides, cx);
    }

    /// Whether the full view `view` hides the left menu when it opens.
    pub fn hides_left_menu(&self, view: &str) -> bool {
        self.app_state
            .borrow()
            .state
            .hide_left_menu_in
            .iter()
            .any(|kept| kept == view)
    }

    /// Turns the full view `view`'s option on or off, and keeps it for the
    /// Workspace. On, the menu hides now when `view` is open; off, the
    /// view's hiding stops (a menu the person hid stays hidden).
    pub fn set_hides_left_menu(&mut self, view: &'static str, hides: bool, cx: &mut Context<Self>) {
        if self.hides_left_menu(view) == hides {
            return;
        }
        self.app_state
            .borrow_mut()
            .change(AppStateKey::HideLeftMenuIn, |state| {
                if hides {
                    state.hide_left_menu_in.push(view.to_owned());
                } else {
                    state.hide_left_menu_in.retain(|kept| kept != view);
                }
            });
        if self.full_view == Some(view) {
            self.set_left_menu_hidden_by_view(hides, cx);
        }
        cx.notify();
    }

    pub(crate) fn wire(
        &mut self,
        connection: WeakEntity<ConnectionState>,
        compat: WeakEntity<ShellState>,
    ) {
        self.connection = connection;
        self.compat = Some(compat);
    }

    /// Takes `reads` as what the right dock reads of the tools and records
    /// it shows.
    pub fn set_right_reads(&mut self, reads: Rc<dyn RightDockReads>) {
        self.right_reads = Some(reads);
    }

    /// What the right dock reads of the tools and records it shows, once
    /// given.
    pub fn right_reads(&self) -> Option<Rc<dyn RightDockReads>> {
        self.right_reads.clone()
    }

    pub fn left_pane_layout(&self) -> LeftPaneLayout {
        self.left_pane
    }

    pub fn left_pane_mode(&self) -> LeftPaneMode {
        self.left_pane.mode
    }

    /// ⌘B and the tab strip's toggle: a hidden menu shows as it was;
    /// otherwise open and icons only switch.
    pub fn toggle_left_pane(&mut self, cx: &mut Context<Self>) {
        let kept = self.left_menu.toggle_mode();
        self.left_menu_changed(kept, cx);
    }

    /// Sets open or icons only, leaving a hidden menu hidden.
    pub fn set_left_pane_mode(&mut self, mode: LeftPaneMode, cx: &mut Context<Self>) {
        let kept = self.left_menu.set_mode(mode);
        self.left_menu_changed(kept, cx);
    }

    /// Whether the left menu is drawn hidden, by the person or a view.
    pub fn left_menu_hidden(&self) -> bool {
        self.left_menu.drawn_hidden()
    }

    /// ⌘\: hides the menu, or shows it as the mode it had.
    pub fn toggle_left_menu(&mut self, cx: &mut Context<Self>) {
        let kept = self.left_menu.toggle_hidden();
        self.left_menu_changed(kept, cx);
    }

    /// The menu's edge button: open, icons only, hidden.
    pub fn cycle_left_menu(&mut self, cx: &mut Context<Self>) {
        let kept = self.left_menu.cycle();
        self.left_menu_changed(kept, cx);
    }

    /// The hidden menu's handle: shown, open.
    pub fn open_left_menu(&mut self, cx: &mut Context<Self>) {
        let kept = self.left_menu.open();
        self.left_menu_changed(kept, cx);
    }

    /// A full view's own hiding of the menu, as it opens (true) or is left
    /// (false); never kept as the person's choice.
    pub fn set_left_menu_hidden_by_view(&mut self, hides: bool, cx: &mut Context<Self>) {
        self.left_menu.view_hides(hides);
        self.left_menu_changed(Kept::Unchanged, cx);
    }

    /// The left menu's list under the Workspace card: the agents or the
    /// Configs.
    pub fn left_menu_list(&self) -> MenuList {
        self.left_menu.list()
    }

    /// The Configs toggle: the other list, kept for the Workspace.
    pub fn toggle_left_menu_list(&mut self, cx: &mut Context<Self>) {
        let kept = self.left_menu.toggle_list();
        tracing::debug!(list = ?self.left_menu.list(), "left menu list");
        self.left_menu_changed(kept, cx);
    }

    /// What the Configs list shows and opens, once the shell gives it (a
    /// shell with a Workspace card): with none, no toggle is drawn.
    pub fn left_menu_configs(&self) -> Option<Rc<dyn LeftMenuConfigs>> {
        self.left_menu_configs.clone()
    }

    /// Takes `configs` as what the Configs list shows and opens.
    pub fn set_left_menu_configs(
        &mut self,
        configs: Rc<dyn LeftMenuConfigs>,
        cx: &mut Context<Self>,
    ) {
        self.left_menu_configs = Some(configs);
        cx.notify();
    }

    /// Draws the menu as its state now says, tells the facade and the
    /// shell when that changed, and keeps the person's choice when it did.
    fn left_menu_changed(&mut self, kept: Kept, cx: &mut Context<Self>) {
        if kept == Kept::Changed {
            let menu = self.left_menu;
            self.app_state
                .borrow_mut()
                .change(AppStateKey::LeftMenu, |state| {
                    state.left_menu = Some(SavedLeftMenu {
                        mode: menu.mode(),
                        hidden: menu.hidden(),
                        list: menu.list(),
                    });
                });
        }
        let drawn = LeftPaneLayout {
            mode: self.left_menu.mode(),
            hidden: self.left_menu.drawn_hidden(),
            ..self.left_pane
        };
        if drawn == self.left_pane {
            cx.notify();
            return;
        }
        tracing::debug!(mode = ?drawn.mode, hidden = drawn.hidden, "left menu");
        self.left_pane = drawn;
        cx.emit(ChromeEvent::LeftPaneChanged);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let layout = self.left_pane;
                let _ = compat.update(cx, |s, cx| s.sync_left_pane_from_domain(layout, cx));
            }
        }
        cx.notify();
    }

    pub fn set_left_expanded_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        if !f32::from(width).is_finite() {
            return;
        }
        let width = width.clamp(MIN_LEFT_PANE_WIDTH, MAX_LEFT_PANE_WIDTH);
        if self.left_pane.expanded_width == width {
            return;
        }
        tracing::trace!(?width, "left pane expanded width");
        self.left_pane.expanded_width = width;
        cx.emit(ChromeEvent::LeftPaneChanged);
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let layout = self.left_pane;
                let _ = compat.update(cx, |s, cx| s.sync_left_pane_from_domain(layout, cx));
            }
        }
        cx.notify();
    }

    pub fn right_entry(&self) -> RailEntry {
        self.app_state
            .borrow()
            .state
            .right_pane
            .unwrap_or(RailEntry::Settings)
    }

    pub fn set_right_entry(&mut self, entry: RailEntry, cx: &mut Context<Self>) {
        {
            let mut holder = self.app_state.borrow_mut();
            if holder.state.right_pane == Some(entry) {
                return;
            }
            tracing::debug!(?entry, "right pane");
            holder.state.right_pane = Some(entry);
            holder.save(AppStateKey::RightPane);
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let app_state = self.app_state.borrow().state.clone();
                let _ = compat.update(cx, |s, cx| {
                    s.sync_right_from_domain(
                        app_state,
                        self.right_tool.clone(),
                        self.right_record,
                        self.right_dock_open,
                        cx,
                    );
                });
            }
        }
        cx.emit(ChromeEvent::RightDockChanged);
        cx.notify();
    }

    pub fn right_view(&self, cx: &App) -> RightView {
        let Some(reads) = &self.right_reads else {
            return RightView::Entry(self.right_entry());
        };
        if self.right_record && reads.record_shown(cx) {
            return RightView::Record;
        }
        match &self.right_tool {
            Some(id) if reads.tool_on_right(id, cx) => RightView::Tool(id.clone()),
            _ => RightView::Entry(self.right_entry()),
        }
    }

    pub fn set_right_view(&mut self, view: RightView, cx: &mut Context<Self>) {
        match view {
            RightView::Entry(entry) => {
                let record = std::mem::take(&mut self.right_record);
                let tool = self.right_tool.take().is_some();
                if tool || record {
                    cx.emit(ChromeEvent::RightDockChanged);
                    cx.notify();
                }
                self.set_right_entry(entry, cx);
                self.sync_right_to_compat(cx);
            }
            RightView::Tool(id) => {
                let record = std::mem::take(&mut self.right_record);
                if self.right_tool.as_deref() != Some(id.as_str()) || record {
                    tracing::debug!("right pane: a tool");
                    self.right_tool = Some(id);
                    self.sync_right_to_compat(cx);
                    cx.emit(ChromeEvent::RightDockChanged);
                    cx.notify();
                }
            }
            RightView::Record => {
                if self.right_tool.take().is_some() || !self.right_record {
                    tracing::debug!("right pane: the selected record");
                    self.right_record = true;
                    self.sync_right_to_compat(cx);
                    cx.emit(ChromeEvent::RightDockChanged);
                    cx.notify();
                }
            }
        }
    }

    pub fn right_dock_open(&self) -> bool {
        self.right_dock_open
    }

    pub(crate) fn set_right_dock_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.right_dock_open == open {
            return;
        }
        tracing::debug!(open, "right dock");
        self.right_dock_open = open;
        self.sync_right_to_compat(cx);
        cx.emit(ChromeEvent::RightDockChanged);
        cx.notify();
    }

    pub fn clear_right_record(&mut self, cx: &mut Context<Self>) {
        if self.right_record {
            self.right_record = false;
            self.sync_right_to_compat(cx);
            cx.emit(ChromeEvent::RightDockChanged);
            cx.notify();
        }
    }

    fn sync_right_to_compat(&self, cx: &mut Context<Self>) {
        if self.hooks.in_facade() {
            return;
        }
        if let Some(compat) = &self.compat {
            let app_state = self.app_state.borrow().state.clone();
            let tool = self.right_tool.clone();
            let record = self.right_record;
            let open = self.right_dock_open;
            let _ = compat.update(cx, |s, cx| {
                s.sync_right_from_domain(app_state, tool, record, open, cx);
            });
        }
    }

    pub fn bottom_layout(&self) -> BottomPaneLayout {
        self.hooks.bottom.get()
    }

    pub fn set_bottom_layout(&mut self, bottom: BottomPaneLayout, cx: &mut Context<Self>) {
        if self.hooks.bottom.get() == bottom {
            return;
        }
        self.hooks.bottom.set(bottom);
        self.bottom = bottom;
        cx.emit(ChromeEvent::BottomPaneChanged);
        cx.notify();
    }

    pub fn changes_shown(&self) -> bool {
        self.hooks.changes_shown.get()
    }

    /// Shows Changes in the bottom pane (which drops Alerts) or stops showing it.
    pub fn set_changes_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        let dropped_alerts = shown && self.hooks.alerts_shown.replace(false);
        if self.hooks.changes_shown.get() == shown && !dropped_alerts {
            return;
        }
        self.hooks.changes_shown.set(shown);
        self.changes_shown = shown;
        cx.emit(ChromeEvent::BottomPaneChanged);
        cx.notify();
    }

    pub fn alerts_shown(&self) -> bool {
        self.hooks.alerts_shown.get()
    }

    /// Shows Alerts in the bottom pane (which drops Changes) or stops showing
    /// it. Not saved, as Changes is not.
    pub fn set_alerts_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        let dropped_changes = shown && self.hooks.changes_shown.replace(false);
        if self.hooks.alerts_shown.get() == shown && !dropped_changes {
            return;
        }
        if dropped_changes {
            self.changes_shown = false;
        }
        self.hooks.alerts_shown.set(shown);
        cx.emit(ChromeEvent::BottomPaneChanged);
        cx.notify();
    }

    pub fn bottom_tool(&self) -> Option<String> {
        self.app_state.borrow().state.bottom_tool.clone()
    }

    pub fn set_bottom_tool(&mut self, id: String, cx: &mut Context<Self>) {
        {
            let mut holder = self.app_state.borrow_mut();
            if holder.state.bottom_tool.as_deref() == Some(id.as_str()) {
                return;
            }
            tracing::debug!("bottom pane");
            holder.state.bottom_tool = Some(id);
            holder.save(AppStateKey::BottomTool);
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let app_state = self.app_state.borrow().state.clone();
                let _ = compat.update(cx, |s, cx| {
                    s.sync_app_state_from_domain(app_state, cx);
                });
            }
        }
        cx.emit(ChromeEvent::BottomPaneChanged);
        cx.notify();
    }

    pub fn settings_section_expanded(&self, section: SettingsSection) -> bool {
        !self
            .app_state
            .borrow()
            .state
            .collapsed_sections
            .contains(&section)
    }

    pub fn set_settings_section_expanded(
        &mut self,
        section: SettingsSection,
        expanded: bool,
        cx: &mut Context<Self>,
    ) {
        if self.settings_section_expanded(section) == expanded {
            return;
        }
        tracing::debug!(?section, expanded, "settings section");
        {
            let mut holder = self.app_state.borrow_mut();
            let collapsed = &mut holder.state.collapsed_sections;
            if expanded {
                collapsed.retain(|s| *s != section);
            } else {
                collapsed.push(section);
            }
            holder.save(AppStateKey::CollapsedSections);
        }
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let app_state = self.app_state.borrow().state.clone();
                let _ = compat.update(cx, |s, cx| {
                    s.sync_app_state_from_domain(app_state, cx);
                });
            }
        }
        cx.notify();
    }

    pub fn request_settings_focus(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        tracing::debug!(?section, "settings focus requested");
        self.set_settings_section_expanded(section, true, cx);
        self.reveal(RailEntry::Settings, cx);
        cx.emit(ChromeEvent::FocusSettings(section));
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |_, cx| {
                    cx.emit(ShellEvent::FocusSettings(section));
                });
            }
        }
    }

    /// Scrolls Settings to `section`, only while Settings is the pane on
    /// screen. Unlike [`ChromeState::request_settings_focus`], it never
    /// shows Settings, opens the dock or expands the section, so work that
    /// ends later (a data folder's move) does not pull the person back from
    /// wherever they went. Settings moves the keyboard focus to the header
    /// of Secrets and of Sign-ins only, as it does on any request.
    pub fn keep_settings_section_in_view(
        &mut self,
        section: SettingsSection,
        cx: &mut Context<Self>,
    ) {
        if !self.right_dock_open || self.right_view(cx) != RightView::Entry(RailEntry::Settings) {
            return;
        }
        tracing::debug!(?section, "settings section kept in view");
        cx.emit(ChromeEvent::FocusSettings(section));
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |_, cx| {
                    cx.emit(ShellEvent::FocusSettings(section));
                });
            }
        }
    }

    pub fn reveal(&mut self, entry: RailEntry, cx: &mut Context<Self>) {
        tracing::debug!(?entry, "reveal requested");
        cx.emit(ChromeEvent::Reveal(entry));
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |_, cx| {
                    cx.emit(ShellEvent::Reveal(entry));
                });
            }
        }
    }

    pub fn open_intent(&mut self, id: IntentId, cx: &mut Context<Self>) {
        tracing::debug!(intent = %id, "open intent requested");
        cx.emit(ChromeEvent::OpenIntent(id));
        if !self.hooks.in_facade() {
            if let Some(compat) = &self.compat {
                let _ = compat.update(cx, |_, cx| {
                    cx.emit(ShellEvent::OpenIntent(id));
                });
            }
        }
    }

    pub fn status(&self) -> Option<&StatusMessage> {
        self.status.as_ref()
    }

    pub fn set_info_status_duration(&mut self, duration: Duration) {
        self.hooks.info_status_duration.set(duration);
    }

    pub fn set_status(
        &mut self,
        message: StatusMessage,
        offline_override: bool,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(kind = ?message.kind, "status message");
        self.status_timer = (message.kind == StatusKind::Info).then(|| {
            let duration = self.hooks.info_status_duration.get();
            cx.spawn(async move |chrome, cx| {
                cx.background_executor().timer(duration).await;
                let _ = chrome.update(cx, |chrome, cx| {
                    chrome.status = None;
                    chrome.status_timer = None;
                    chrome.sync_status_to_compat(cx);
                    cx.notify();
                });
            })
        });
        let disconnected = self
            .connection
            .upgrade()
            .is_some_and(|c| c.read(cx).connection() != Connection::Connected);
        self.status_set_offline = offline_override || disconnected;
        self.status = Some(message);
        self.sync_status_to_compat(cx);
        cx.notify();
    }

    pub fn set_lasting_status(&mut self, message: StatusMessage, cx: &mut Context<Self>) {
        self.set_status(message, false, cx);
        self.status_set_offline = false;
    }

    pub fn clear_status(&mut self, cx: &mut Context<Self>) {
        self.status_timer = None;
        if self.status.take().is_some() {
            self.sync_status_to_compat(cx);
            cx.notify();
        }
    }

    fn clear_offline_error(&mut self, cx: &mut Context<Self>) {
        if self.status_set_offline
            && self
                .status
                .as_ref()
                .is_some_and(|s| s.kind == StatusKind::Error)
        {
            tracing::debug!("clearing a status error set while disconnected");
            self.clear_status(cx);
        }
    }

    fn sync_status_to_compat(&self, cx: &mut Context<Self>) {
        if self.hooks.in_facade() {
            return;
        }
        if let Some(compat) = &self.compat {
            let status = self.status.clone();
            let _ = compat.update(cx, |s, cx| {
                s.sync_status_from_domain(status, cx);
            });
        }
    }

    pub fn set_updater(&mut self, updater: Rc<dyn Updater>, cx: &mut Context<Self>) {
        self.updater = updater;
        self.update_task = None;
        self.update = UpdateState::UpToDate;
        self.sync_update_to_compat(cx);
        self.check_for_updates(cx);
    }

    pub fn update_state(&self) -> &UpdateState {
        &self.update
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.update_task.is_some() || matches!(self.update, UpdateState::RestartRequired { .. })
        {
            return;
        }
        let check = self.updater.check();
        self.update_task = Some(cx.spawn(async move |chrome, cx| {
            let found = check.await;
            let _ = chrome.update(cx, |chrome, cx| {
                chrome.update_task = None;
                if chrome.update != found {
                    tracing::debug!(?found, "update state");
                    chrome.update = found;
                    chrome.sync_update_to_compat(cx);
                    cx.notify();
                }
            });
        }));
    }

    pub fn install_update(&mut self, cx: &mut Context<Self>) {
        let version = match &self.update {
            UpdateState::Available { version } | UpdateState::Failed { version, .. } => {
                version.clone()
            }
            UpdateState::UpToDate
            | UpdateState::Installing { .. }
            | UpdateState::RestartRequired { .. } => return,
        };
        tracing::debug!(%version, "installing an update");
        self.update = UpdateState::Installing {
            version: version.clone(),
        };
        let install = self.updater.install(version.clone());
        self.update_task = Some(cx.spawn(async move |chrome, cx| {
            let result = install.await;
            let _ = chrome.update(cx, |chrome, cx| {
                chrome.update_task = None;
                match result {
                    Ok(()) => {
                        chrome.update = UpdateState::RestartRequired {
                            version: version.clone(),
                        };
                        chrome.set_status(
                            StatusMessage::info(format!(
                                "Update v{version} installed. Restart Helmsmith to finish."
                            )),
                            false,
                            cx,
                        );
                    }
                    Err(message) => {
                        tracing::warn!(%version, "the update failed");
                        chrome.update = UpdateState::Failed {
                            version,
                            message: message.clone(),
                        };
                        chrome.set_status(
                            StatusMessage::error(format!("Update failed: {message}")),
                            false,
                            cx,
                        );
                    }
                }
                chrome.sync_update_to_compat(cx);
                cx.notify();
            });
        }));
        self.sync_update_to_compat(cx);
        cx.notify();
    }

    fn sync_update_to_compat(&self, cx: &mut Context<Self>) {
        if self.hooks.in_facade() {
            return;
        }
        if let Some(compat) = &self.compat {
            let update = self.update.clone();
            let _ = compat.update(cx, |s, cx| {
                s.sync_update_from_domain(update, cx);
            });
        }
    }
}

/// Narrow domain-sliced handle bundle cloned into views. Never holds a strong
/// reference to [`ShellState`].
#[derive(Clone)]
pub struct ShellServices {
    pub meta: Entity<WorkspaceMeta>,
    pub connection: Entity<ConnectionState>,
    pub appearance: Entity<AppearanceState>,
    pub chrome: Entity<ChromeState>,
    /// The center's tabs and the selection, the shell's own.
    pub tabs: Entity<TabsState>,
    pub command_host: Entity<ShellCommandHost>,
    pub(crate) hooks: Rc<SharedHooks>,
    /// The parts the features provided, by their types.
    pub(crate) parts: Rc<FeatureParts>,
    /// Where the features' actions go, by the routes the shell installs.
    pub(crate) feature_routes: Rc<FeatureRoutes>,
    /// Who the daemon's events go to, as the shell installs them.
    pub(crate) event_routes: Rc<EventRoutes>,
    /// The batches dispatched before the shell installed the routes and the
    /// subscribers, whole and in order, each with the facade it came with.
    pub(crate) held: Rc<RefCell<Vec<HeldBatch>>>,
    /// The features' parts of a runtime's info area, as registered; none
    /// until the shell installs them.
    pub(crate) runtime_info_parts: Rc<RefCell<Vec<RuntimeInfoPart>>>,
    /// What the features put in each other's views' slots; none until the
    /// shell installs them.
    pub(crate) slots: Slots,
}

impl ShellServices {
    /// The part of type `T` a feature provided, if one did.
    pub fn part<T: Clone + 'static>(&self) -> Option<T> {
        self.parts.get::<T>()
    }

    /// The part of type `T` the app's features always provide; one missing
    /// is the mistake [`FeatureParts::expect`] reports.
    pub fn expect_part<T: Clone + 'static>(&self) -> Option<T> {
        self.parts.expect::<T>()
    }

    /// The hooks the shell's states share.
    pub fn hooks(&self) -> &Rc<SharedHooks> {
        &self.hooks
    }

    /// What the features put in each other's views' slots.
    pub fn slots(&self) -> &Slots {
        &self.slots
    }

    /// The features' parts of a runtime's info area, as the shell installs
    /// them.
    pub fn runtime_info_parts(&self) -> Rc<RefCell<Vec<RuntimeInfoPart>>> {
        self.runtime_info_parts.clone()
    }

    /// The state of type `T` a feature provided, for its accessor. The
    /// app's features provide each state the shell is made with; one missing
    /// is the mistake [`FeatureParts::expect`] reports, then a panic naming
    /// it.
    pub fn state<T: 'static>(&self) -> Entity<T> {
        self.parts.expect::<Entity<T>>().unwrap_or_else(|| {
            panic!(
                "a shell was made with no {} state",
                std::any::type_name::<T>()
            )
        })
    }

    /// Installs `parts` as the features' parts of a runtime's info area.
    pub(crate) fn install_runtime_info(&self, parts: &[RuntimeInfoPart]) {
        *self.runtime_info_parts.borrow_mut() = parts.to_vec();
    }

    /// How many batches are held until the shell installs the routes and the
    /// subscribers: none once it has.
    pub fn held_batches(&self) -> usize {
        self.held.borrow().len()
    }
}

/// A batch of actions held until the shell installs the routes and the
/// subscribers, and the facade it was dispatched with.
pub(crate) type HeldBatch = (Vec<Action>, Option<WeakEntity<ShellState>>);

/// Routes `Action` batches strictly to owning domain entities and calls
/// `cx.notify()` only on entities whose domain state changed.
pub struct ShellDispatcher;

impl ShellDispatcher {
    /// Installs the features' action `routes`, the `subscribers` to the
    /// daemon's events, the `takers` of the shell's own actions and the
    /// `hooks` around each batch, then dispatches the batches held until
    /// now, whole and in the order they came.
    pub fn install_routes(
        services: &ShellServices,
        routes: ActionRoutes,
        subscribers: Vec<Rc<EventSubscriber>>,
        takers: Vec<Rc<ActionTaker>>,
        hooks: Vec<Rc<BatchHook>>,
        cx: &mut App,
    ) {
        services.event_routes.install_hooks(hooks);
        services.event_routes.install_takers(takers);
        services.event_routes.install(subscribers);
        // Nothing is routed before this: every batch was held whole.
        services.feature_routes.install(routes);
        let held = std::mem::take(&mut *services.held.borrow_mut());
        for (actions, compat) in held {
            Self::dispatch_all(services, actions, compat.as_ref(), cx);
        }
    }

    pub fn dispatch(services: &ShellServices, action: Action, cx: &mut App) {
        let compat = services.connection.read(cx).compat_weak();
        Self::dispatch_all(services, vec![action], compat.as_ref(), cx);
    }

    /// Hands `actions` to the domains that hold what each changes, in order,
    /// and tells each domain that changed once; whether any of them changed,
    /// the shell's own or a feature's. The test facade is told exactly then,
    /// whether the actions came through it or through the link's pump.
    pub fn dispatch_all(
        services: &ShellServices,
        actions: Vec<Action>,
        compat: Option<&WeakEntity<ShellState>>,
        cx: &mut App,
    ) -> bool {
        // Until the shell installs the routes and the subscribers, a batch is
        // held whole, so that nothing in it passes anything else.
        let Some(subscribers) = services.event_routes.subscribers() else {
            services.held.borrow_mut().push((actions, compat.cloned()));
            return false;
        };
        let mut events = EventBatch::new(&subscribers);
        let takers = services.event_routes.takers();
        let mut taken_changed = vec![false; takers.len()];
        let was_connected = services.connection.read(cx).connection() == Connection::Connected;
        let mut conn_changed = false;
        let mut became_connected = false;
        let mut routed_changed = false;
        let mut tabs_changed = false;
        let hooks = services.event_routes.hooks();
        let mut added_statuses: Vec<String> = Vec::new();
        let compat_actions = compat.is_some().then(|| actions.clone());

        for action in actions {
            if !matches!(action, Action::Event(_)) {
                for hook in &hooks {
                    (hook.before)(&action, cx);
                }
            }
            if let Action::RepoAdded(repo) = &action {
                added_statuses.push(repository_added_text(&repo.path));
            }
            if let Action::Snapshot { latest_seq, .. } = &action {
                services.connection.update(cx, |c, _| {
                    c.last_seq = Some(*latest_seq);
                });
            }
            if let Action::Event(ref event) = action {
                let stale = services
                    .connection
                    .read(cx)
                    .last_seq
                    .is_some_and(|last| event.seq <= last);
                if stale {
                    continue;
                }
                let seq = event.seq;
                services.connection.update(cx, |c, _| {
                    c.last_seq = Some(seq);
                });
                // Seen before any subscriber has the event.
                for hook in &hooks {
                    (hook.before)(&action, cx);
                }
                events.apply(event, cx);
                continue;
            }

            match action {
                Action::ConnectionChanged(conn) => {
                    tracing::debug!(connection = ?conn, "daemon connection changed");
                    let changed = services
                        .connection
                        .update(cx, |c, cx| c.set_connection(conn, cx));
                    if changed {
                        conn_changed = true;
                    }
                    if conn == Connection::Connected {
                        became_connected = true;
                    }
                }
                Action::DaemonHostLoaded(host) => {
                    let changed = services.connection.update(cx, |c, _| {
                        std::mem::replace(&mut c.daemon_host, host) != c.daemon_host
                    });
                    if changed {
                        conn_changed = true;
                    }
                }
                Action::DataPathChanged(path) => {
                    let changed = services.connection.update(cx, |c, _| {
                        std::mem::replace(&mut c.data_path, path) != c.data_path
                    });
                    if changed {
                        conn_changed = true;
                    }
                }
                // The tabs are the shell's own.
                Action::SelectAgent(_)
                | Action::OpenTab(_)
                | Action::CloseTab(_)
                | Action::RevertOpen { .. }
                | Action::OpenDocument { .. }
                | Action::DocumentOpened { .. }
                | Action::OpenTerminal { .. } => {
                    tabs_changed |= services
                        .tabs
                        .update(cx, |tabs, cx| tabs.apply_action(action, cx));
                }
                // Every feature routed today keeps its model in the plugins
                // domain, which is told once for the lot, as its batch hook
                // settles.
                Action::Feature(action) => {
                    routed_changed |= services.feature_routes.route(action, cx);
                }
                Action::Event(_) => {}
                // Every other action is a feature's: the first taker whose
                // own it is takes it in.
                other => {
                    let owner = takers.iter().position(|taker| (taker.owns)(&other));
                    match owner {
                        Some(at) => taken_changed[at] |= (takers[at].take)(other, cx),
                        None => tracing::error!(kind = other.kind(), "an action no feature takes"),
                    }
                }
            }
        }

        if became_connected {
            services
                .tabs
                .update(cx, |tabs, cx| tabs.refresh_tab_connections(cx));
            if !was_connected {
                services.chrome.update(cx, |chrome, cx| {
                    chrome.clear_offline_error(cx);
                });
            }
        }

        for text in added_statuses {
            services.chrome.update(cx, |chrome, cx| {
                chrome.set_status(StatusMessage::info(text), false, cx);
            });
        }

        let settled: Vec<Settled> = hooks.iter().map(|hook| (hook.settle)(cx)).collect();
        let record_cleared = settled.iter().any(|settled| settled.record_let_go);

        let link_changed = services.connection.update(cx, |conn, cx| {
            let latest = conn.current_link_error();
            let changed = latest != conn.link_error;
            conn.link_error = latest;
            conn.sync_error_watch(services.clone(), cx);
            changed
        });

        if conn_changed || link_changed {
            services.connection.update(cx, |_, cx| cx.notify());
        }
        // The tabs are the shell's own: told right after the connection,
        // before the features' states, when a tab action or what the agents
        // told them changed them.
        tabs_changed |= services.tabs.update(cx, |tabs, _| tabs.take_changed());
        if tabs_changed {
            services.tabs.update(cx, |_, cx| cx.notify());
        }
        // A state the other actions changed is told in its subscriber's place,
        // so each is told once, in the order the features registered:
        // agents, intents, plugins. One no subscriber follows (secrets,
        // sign-ins, hosts) is told after them, in the takers' order.
        let mut unmarked = Vec::new();
        for (taker, changed) in takers.iter().zip(&taken_changed) {
            if *changed && !events.mark(taker.owner) {
                unmarked.push(taker);
            }
        }
        for (hook, settled) in hooks.iter().zip(&settled) {
            if settled.changed && !events.mark(hook.owner) {
                tracing::error!("a batch hook's state that no subscriber follows");
                debug_assert!(false, "a batch hook's state that no subscriber follows");
            }
        }
        let events_changed = events.finish(cx);
        for taker in unmarked {
            (taker.notify)(cx);
        }
        for hook in &hooks {
            (hook.after)(cx);
        }

        let any_changed = conn_changed
            || link_changed
            || events_changed
            || taken_changed.contains(&true)
            || tabs_changed
            || routed_changed
            || settled.iter().any(|settled| settled.changed);
        if !services.hooks.in_facade() {
            if let (Some(compat), Some(mut compat_actions)) = (compat, compat_actions) {
                compat_actions.extend(
                    services
                        .tabs
                        .update(cx, |tabs, _| tabs.take_compat_actions()),
                );
                let tab_ids = services.tabs.read(cx).tab_ids_snapshot();
                let link_error = services.connection.read(cx).link_error.clone();
                let polling = services.connection.read(cx).error_watch.is_some();
                let _ = compat.update(cx, |s, cx| {
                    s.sync_dispatch_from_domain(
                        compat_actions,
                        tab_ids,
                        link_error,
                        polling,
                        record_cleared,
                        any_changed,
                        cx,
                    );
                });
            }
        }
        any_changed
    }
}

fn pump_actions(
    mut actions: mpsc::Receiver<Action>,
    services: ShellServices,
    cx: &mut Context<ConnectionState>,
) -> Task<()> {
    cx.spawn(async move |conn, cx| {
        while let Some(first) = actions.recv().await {
            let mut batch = vec![first];
            while let Ok(next) = actions.try_recv() {
                batch.push(next);
            }
            let compat = conn.read_with(cx, |c, _| c.compat.clone()).ok().flatten();
            cx.update(|cx| {
                ShellDispatcher::dispatch_all(&services, batch, compat.as_ref(), cx);
            });
        }
        tracing::debug!("daemon link channel closed");
    })
}

fn watch_link_error(services: ShellServices, cx: &mut Context<ConnectionState>) -> Task<()> {
    cx.spawn(async move |conn, cx| loop {
        cx.background_executor().timer(LINK_ERROR_POLL).await;
        if conn
            .update(cx, |conn, cx| {
                let compat = conn.compat.clone();
                conn.refresh_link_error(cx);
                let _ = compat;
                let _ = &services;
            })
            .is_err()
        {
            break;
        }
    })
}
