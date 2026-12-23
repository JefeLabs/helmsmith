//! The intents, the feedback settings, the limits status and the programs
//! status: [`IntentsState`].

use std::rc::Rc;

use chrono::Utc;
use gpui_kit::{App, AppContext as _, Entity};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::intent::{AgentDefaults, Intent};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::queue::QueueGroups;
use helmsmith_protocol::sign_ins::SignInsOverview;

use crate::desktop_model::runtime_info::{given_lines, RuntimeInfoPart};
use crate::limits_vm::{runtime_info, RuntimeInfoVm};
use crate::link::intents::IntentCommandsOf;
use crate::model::{Action, ShellModel};
use crate::registry::{ActionTaker, EventSubscriber, ViewWatch};
use crate::shell::Shell;
use crate::views::intents::parts::IntentsPaneParts;
use crate::workspace_vm::isolation_push;

use super::agents::WorkspaceAgentsState;
use super::domains::ConnectionState;
use super::{PushIsolation, ShellServices, StateParts};

#[derive(Default)]
pub struct IntentsState {
    intents: Vec<Intent>,
    intents_loaded: bool,
    feedback_settings: Option<FeedbackSettings>,
    limits: Option<LimitsStatus>,
    /// The daemon's programs status, beside the agent defaults it explains
    /// (the container engine's state and the agent image's).
    programs: Option<ProgramsStatus>,
    /// The queue's groups and caps, which say why a grouped intent waits.
    queue_groups: Option<QueueGroups>,
}

impl IntentsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intents(&self) -> Vec<&Intent> {
        use std::cmp::Reverse;
        let mut intents: Vec<&Intent> = self.intents.iter().collect();
        intents.sort_by_key(|i| (Reverse(i.updated_at), i.id.0));
        intents
    }

    pub fn intent(&self, id: IntentId) -> Option<&Intent> {
        self.intents.iter().find(|i| i.id == id)
    }

    pub fn intents_loaded(&self) -> bool {
        self.intents_loaded
    }

    /// The intents in the order they were read: for a reader to whom the
    /// order means nothing.
    pub fn intent_list(&self) -> &[Intent] {
        &self.intents
    }

    pub fn feedback_settings(&self) -> Option<&FeedbackSettings> {
        self.feedback_settings.as_ref()
    }

    pub fn limits(&self) -> Option<&LimitsStatus> {
        self.limits.as_ref()
    }

    /// The daemon's programs status: `None` until the connect's read answers
    /// and after one that failed.
    pub fn programs(&self) -> Option<&ProgramsStatus> {
        self.programs.as_ref()
    }

    /// The queue's groups and caps: `None` until a read answers and after one that
    /// failed at connect; empty for a daemon older than them.
    pub fn queue_groups(&self) -> Option<&QueueGroups> {
        self.queue_groups.as_ref()
    }

    /// Computes [`RuntimeInfoVm`] from current limits, the programs status,
    /// the agent defaults and the sign-ins' overview (the other domains', as
    /// the caller reads them) + connection's daemon host/path, with the lines
    /// the features' `parts` give, all read at one time.
    pub fn runtime_info(
        &self,
        conn: &ConnectionState,
        agent_defaults: Option<&AgentDefaults>,
        sign_ins: Option<&SignInsOverview>,
        parts: &[RuntimeInfoPart],
        more: Vec<Action>,
    ) -> Option<RuntimeInfoVm> {
        let mut model = ShellModel::new();
        model.apply(Action::ConnectionChanged(conn.connection()));
        if let Some(overview) = sign_ins {
            model.apply(Action::SignInsLoaded(overview.clone()));
        }
        if !self.intents.is_empty() {
            model.apply(Action::IntentsLoaded(self.intents.clone()));
        }
        if let Some(defaults) = agent_defaults {
            model.apply(Action::AgentDefaultsLoaded(defaults.clone()));
        }
        if let Some(limits) = &self.limits {
            model.apply(Action::LimitsLoaded(limits.clone()));
        }
        if let Some(programs) = &self.programs {
            model.apply(Action::ProgramsLoaded(programs.clone()));
        }
        model.apply(Action::DaemonHostLoaded(conn.daemon_host().cloned()));
        model.apply(Action::DataPathChanged(conn.data_path().cloned()));
        // What higher features keep for the info area's parts.
        for action in more {
            model.apply(action);
        }
        let now = conn.now().with_timezone(&Utc);
        let zone = conn.zone();
        let given = given_lines(parts, &model, now, &*zone);
        runtime_info(&model, now, &*zone, &given)
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.intents = model.intents().into_iter().cloned().collect();
        self.intents_loaded = model.intents_loaded();
        self.feedback_settings = model.feedback_settings().cloned();
        self.limits = model.limits().cloned();
        self.programs = model.programs().cloned();
        self.queue_groups = model.queue_groups().cloned();
    }

    pub(crate) fn apply_action(&mut self, action: Action) -> bool {
        match action {
            Action::IntentsLoaded(intents) => {
                let changed = !self.intents_loaded || self.intents != intents;
                self.intents = intents;
                self.intents_loaded = true;
                changed
            }
            Action::IntentUpserted(intent) => self.upsert_intent(intent),
            Action::FeedbackSettingsLoaded(settings) => {
                let changed = self.feedback_settings.as_ref() != Some(&settings);
                self.feedback_settings = Some(settings);
                changed
            }
            Action::LimitsLoaded(status) => self.replace_limits(status),
            Action::LimitsUnknown => self.limits.take().is_some(),
            Action::ProgramsLoaded(status) => {
                let changed = self.programs.as_ref() != Some(&status);
                self.programs = Some(status);
                changed
            }
            Action::ProgramsUnknown => self.programs.take().is_some(),
            Action::QueueGroupsLoaded(groups) => {
                self.queue_groups.replace(groups.clone()) != Some(groups)
            }
            Action::QueueGroupsOlder => {
                let none = QueueGroups::default();
                self.queue_groups.replace(none.clone()) != Some(none)
            }
            Action::QueueGroupsUnknown => self.queue_groups.take().is_some(),
            Action::Event(event) => match event.kind {
                EventKind::IntentCreated(intent) | EventKind::IntentUpdated(intent) => {
                    self.upsert_intent(intent)
                }
                EventKind::LimitsUpdated(status) => self.replace_limits(status),
                _ => false,
            },
            _ => false,
        }
    }

    fn upsert_intent(&mut self, intent: Intent) -> bool {
        match self.intents.iter_mut().find(|i| i.id == intent.id) {
            Some(stored) if stored.updated_at > intent.updated_at || *stored == intent => false,
            Some(stored) => {
                *stored = intent;
                true
            }
            None => {
                self.intents.push(intent);
                true
            }
        }
    }

    fn replace_limits(&mut self, status: LimitsStatus) -> bool {
        let changed = self.limits.as_ref().is_none_or(|old| {
            let LimitsStatus {
                at: _,
                machine,
                usage,
                plan,
                holds,
                plan_notes,
            } = old;
            *machine != status.machine
                || *usage != status.usage
                || *plan != status.plan
                || *holds != status.holds
                || *plan_notes != status.plan_notes
        });
        self.limits = Some(status);
        changed
    }
}

/// The intents' subscriber to the daemon's events: an intent created or
/// updated, and the limits' status.
pub fn event_subscriber(intents: &Entity<IntentsState>) -> EventSubscriber {
    let (apply, notify) = (intents.downgrade(), intents.downgrade());
    EventSubscriber {
        owner: intents.entity_id(),
        apply: Box::new(move |event, cx| {
            let ours = matches!(
                event.kind,
                EventKind::IntentCreated(_)
                    | EventKind::IntentUpdated(_)
                    | EventKind::LimitsUpdated(_)
            );
            ours && apply
                .update(cx, |intents, _| {
                    intents.apply_action(Action::Event(event.clone()))
                })
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// The intents, the feedback settings, the limits and the programs status as a shell's services hold them.
pub trait IntentsOf {
    /// The state.
    fn intents(&self) -> Entity<IntentsState>;
}

impl IntentsOf for ShellServices {
    fn intents(&self) -> Entity<IntentsState> {
        self.state::<IntentsState>()
    }
}

/// What the intents watch for the shell: the Intent tool on the rail
/// follows the intents list.
pub fn shell_watch() -> ViewWatch<Shell> {
    Box::new(|services, _, cx| vec![cx.observe(&services.intents(), |_, _, cx| cx.notify())])
}

/// The intents' taker of the shell's own actions: the intents loaded or
/// upserted, the feedback settings, the limits, the programs status and the
/// queue's groups.
pub fn action_taker(state: &Entity<IntentsState>) -> ActionTaker {
    let (take, notify) = (state.downgrade(), state.downgrade());
    ActionTaker {
        owner: state.entity_id(),
        owns: |action| {
            matches!(
                action,
                Action::IntentsLoaded(_)
                    | Action::IntentUpserted(_)
                    | Action::FeedbackSettingsLoaded(_)
                    | Action::LimitsLoaded(_)
                    | Action::LimitsUnknown
                    | Action::ProgramsLoaded(_)
                    | Action::ProgramsUnknown
                    | Action::QueueGroupsLoaded(_)
                    | Action::QueueGroupsUnknown
                    | Action::QueueGroupsOlder
            )
        },
        take: Box::new(move |action, cx| {
            take.update(cx, |intents, _| intents.apply_action(action))
                .unwrap_or(false)
        }),
        notify: Box::new(move |cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        }),
    }
}

/// Makes the intents' state of a shell's state, seeds it from the model and
/// provides it, with what other features add to the Intents pane
/// ([`IntentsPaneParts`]).
pub fn provide(parts: &StateParts<'_>, cx: &mut App) {
    let intents = cx.new(|_| IntentsState::new());
    intents.update(cx, |intents, _| intents.seed_from_model(parts.model()));
    parts.parts().provide(intents);
    parts.parts().provide(push_isolation(parts, cx));
    parts.parts().provide(Rc::new(IntentsPaneParts::default()));
}

/// The push of the isolation a Workspace's list keeps: the runtime's agent
/// defaults (the agents' state's) with that isolation, sent with the
/// intents' commands.
fn push_isolation(parts: &StateParts<'_>, _: &App) -> PushIsolation {
    let agents = parts
        .parts()
        .expect::<Entity<WorkspaceAgentsState>>()
        .map(|agents| agents.downgrade());
    let connection = parts.connection().downgrade();
    Rc::new(move |kept, cx| {
        let agents = agents.as_ref()?.upgrade()?;
        let defaults = isolation_push(kept, agents.read(cx).agent_defaults())?;
        connection
            .upgrade()?
            .read(cx)
            .intent_commands()
            .map(|commands| commands.set_agent_defaults(defaults))
    })
}
