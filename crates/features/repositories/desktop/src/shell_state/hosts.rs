//! Each repository's host, as the daemon last answered: [`HostsState`].

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{App, AppContext as _, Entity, EventEmitter};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::hosts::RepoHost;
use helmsmith_protocol::ids::RepoId;

use crate::model::{Action, ShellModel};
use crate::plugins_model::lists_plugins;
use crate::registry::{ActionTaker, BatchHook, Settled};

use super::plugins::PluginsState;
use super::{ShellServices, StateParts};

/// What a repository's host depends on may have changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostsEvent {
    /// What a repository's host depends on may have changed: read them again.
    ReadWanted,
}

/// Owned ONLY by [`HostsState`]: `GET /v1/repos/hosts`' answer, which
/// [`HostsWatch`](crate::views::hosts_watch::HostsWatch) keeps.
#[derive(Default)]
pub struct HostsState {
    repo_hosts: Option<Vec<RepoHost>>,
}

impl EventEmitter<HostsEvent> for HostsState {}

impl HostsState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Each repository's host, once read; gone when a read failed or was not answered in
    /// time. A dropped connection keeps them until the next read.
    pub fn repo_hosts(&self) -> Option<&[RepoHost]> {
        self.repo_hosts.as_deref()
    }

    /// The host of repository `id`, when the hosts are known and list it.
    pub fn host_of(&self, id: RepoId) -> Option<&RepoHost> {
        self.repo_hosts()?.iter().find(|host| host.repo_id == id)
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.repo_hosts = model.repo_hosts().map(<[RepoHost]>::to_vec);
    }

    /// Whether `action` (`RepoHostsLoaded`, `RepoHostsUnknown`) changed what the state holds.
    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::RepoHostsLoaded(hosts) => {
                let changed = self.repo_hosts.as_deref() != Some(hosts.as_slice());
                self.repo_hosts = Some(hosts);
                changed
            }
            Action::RepoHostsUnknown => self.repo_hosts.take().is_some(),
            _ => false,
        }
    }
}

/// The repositories' hosts as a shell's services hold them.
pub trait HostsOf {
    /// The hosts' state.
    fn hosts(&self) -> Entity<HostsState>;
}

impl HostsOf for ShellServices {
    fn hosts(&self) -> Entity<HostsState> {
        self.state::<HostsState>()
    }
}

/// The repositories' taker of the shell's own actions: the hosts loaded, or
/// unknown.
pub fn action_taker(state: &Entity<HostsState>) -> ActionTaker {
    let (take, notify) = (state.downgrade(), state.downgrade());
    ActionTaker {
        owner: state.entity_id(),
        owns: |action| {
            matches!(
                action,
                Action::RepoHostsLoaded(_) | Action::RepoHostsUnknown
            )
        },
        take: Box::new(move |action, cx| {
            take.update(cx, |hosts, _| hosts.apply_action(action))
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// The repositories' hook around each batch: the hosts' read, asked for once
/// at a batch's end when the batch added or updated a repository, loaded
/// the plugins, or updated a plugin that serves hosts. That last is judged
/// before any subscriber has the event, so from the plugins as they were;
/// no event changes what a plugin provides in any case.
pub fn batch_hook(hosts: &Entity<HostsState>, plugins: &Entity<PluginsState>) -> BatchHook {
    let wanted = Rc::new(Cell::new(false));
    let (asks, tells) = (wanted.clone(), wanted);
    let (plugins, hosts) = (plugins.downgrade(), hosts.downgrade());
    BatchHook {
        owner: hosts.entity_id(),
        before: Box::new(move |action, cx| {
            let wants = match action {
                Action::RepoAdded(_) | Action::RepoUpdated(_) => true,
                Action::Feature(action) => lists_plugins(action),
                Action::Event(event) => match &event.kind {
                    EventKind::PluginUpdated(status) => plugins.upgrade().is_some_and(|plugins| {
                        plugins
                            .read(cx)
                            .plugins()
                            .plugin(&status.id)
                            .is_some_and(|plugin| plugin.provides.iter().any(|c| c == "host"))
                    }),
                    _ => false,
                },
                _ => false,
            };
            if wants {
                asks.set(true);
            }
        }),
        settle: Box::new(|_| Settled::default()),
        after: Box::new(move |cx| {
            if tells.take() {
                // Asks the hosts watch; no view observes this.
                let _ = hosts.update(cx, |_, cx| cx.emit(HostsEvent::ReadWanted));
            }
        }),
    }
}

/// Makes the hosts' state of a shell's state, seeds it from the model and
/// provides it.
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let hosts = cx.new(|_| HostsState::new());
    hosts.update(cx, |hosts, _| hosts.seed_from_model(parts.model()));
    parts.parts().provide(hosts);
}
