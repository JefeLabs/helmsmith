//! The intents, the agent defaults, the feedback settings, the limits status
//! and the programs status: [`IntentsState`].

use chrono::Utc;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::feedback::FeedbackSettings;
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::intent::{AgentDefaults, Intent};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::sign_ins::SignInsOverview;

use crate::limits_vm::{runtime_info, RuntimeInfoVm};
use crate::model::{Action, ShellModel};

use super::domains::ConnectionState;

#[derive(Default)]
pub struct IntentsState {
    intents: Vec<Intent>,
    intents_loaded: bool,
    agent_defaults: Option<AgentDefaults>,
    feedback_settings: Option<FeedbackSettings>,
    limits: Option<LimitsStatus>,
    /// The daemon's programs status, beside the agent defaults it explains
    /// (the container engine's state and the agent image's).
    programs: Option<ProgramsStatus>,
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

    pub fn agent_defaults(&self) -> Option<&AgentDefaults> {
        self.agent_defaults.as_ref()
    }

    /// [`ShellCore::default_program`](crate::desktop_model::shell_model::ShellCore::default_program)
    /// for this slice.
    pub fn default_program(&self) -> AgentProgram {
        self.agent_defaults()
            .map(|defaults| defaults.program)
            .unwrap_or_default()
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

    /// Computes [`RuntimeInfoVm`] from current limits, the programs status,
    /// the sign-ins' overview (the other domain's, as the caller reads it) +
    /// connection's daemon host/path.
    pub fn runtime_info(
        &self,
        conn: &ConnectionState,
        sign_ins: Option<&SignInsOverview>,
    ) -> Option<RuntimeInfoVm> {
        let mut model = ShellModel::new();
        model.apply(Action::ConnectionChanged(conn.connection()));
        if let Some(overview) = sign_ins {
            model.apply(Action::SignInsLoaded(overview.clone()));
        }
        if !self.intents.is_empty() {
            model.apply(Action::IntentsLoaded(self.intents.clone()));
        }
        if let Some(defaults) = &self.agent_defaults {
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
        runtime_info(&model, conn.now().with_timezone(&Utc), &*conn.zone())
    }

    pub(crate) fn seed_from_model(&mut self, model: &ShellModel) {
        self.intents = model.intents().into_iter().cloned().collect();
        self.intents_loaded = model.intents_loaded();
        self.agent_defaults = model.agent_defaults().cloned();
        self.feedback_settings = model.feedback_settings().cloned();
        self.limits = model.limits().cloned();
        self.programs = model.programs().cloned();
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
            Action::AgentDefaultsLoaded(defaults) => {
                let changed = self.agent_defaults.as_ref() != Some(&defaults);
                self.agent_defaults = Some(defaults);
                changed
            }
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
