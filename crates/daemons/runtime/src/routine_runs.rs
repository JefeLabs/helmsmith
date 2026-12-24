//! A routine's Solo runs over the daemon's intents and agents: the port the
//! routines service starts its runs through.

use async_trait::async_trait;
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_operations_service::GateRefusal;
use helmsmith_protocol::agent::Isolation;
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::intent::{
    Content, Intent, IntentFilter, IntentOrigin, IntentState, Phase, RoutineRunOrigin, Seed,
    SeedSource,
};
use helmsmith_routines_service::rows::StoredRoutine;
use helmsmith_routines_service::run::{FolderHolder, RunIntent, SoloRuns, SoloStart};

use crate::agents::rows::agents::AgentRows;
use crate::intents::rows::intents::IntentRows;
use crate::intents::{IntentError, IntentService, NewRoutineIntent, StartCheck, Withdrawn};
use crate::repositories::rows::repos::RepoRows;
use crate::service::AgentService;

const FOLDER_BUSY: &str = "this repository's folder is busy";
const QUEUE_FIRST: &str = "this daemon's queue starts other intents first";

/// [`SoloRuns`] over the daemon's intents and agents.
pub struct RuntimeSoloRuns {
    pub intents: IntentService,
    pub agents: AgentService,
    pub store: Store,
}

/// An intents error that is not the store's, as one: a routine's own
/// intent is never refused by its owned calls but by a fault.
fn store_error(e: IntentError) -> StoreError {
    match e {
        IntentError::Store(e) => e,
        other => StoreError::Corrupt(other.code().to_owned()),
    }
}

impl RuntimeSoloRuns {
    async fn agent_open(&self, agent: Option<AgentId>) -> Result<bool, StoreError> {
        let Some(agent) = agent else {
            return Ok(false);
        };
        Ok(self
            .store
            .get_agent(agent)
            .await?
            .is_some_and(|a| a.closed_at.is_none()))
    }

    /// The intent a run of `routine` would make, queued now: never written.
    fn candidate(routine: &StoredRoutine, repo: RepoId) -> Intent {
        let now = chrono::Utc::now();
        Intent {
            id: IntentId::new(),
            repo_id: repo,
            more_repo_ids: routine.spec.more_repositories.clone(),
            slug: "routine-candidate".into(),
            state: IntentState::Queued,
            phase: Phase::Review,
            seed: Seed {
                source: SeedSource::Text,
                text: String::new(),
                kind: Some(routine.spec.kind),
            },
            content: Content {
                title: routine.spec.label.clone(),
                kind: routine.spec.kind,
                current_behavior: String::new(),
                questions: vec![],
                preconditions: vec![],
                criteria: vec![],
                stories: vec![],
                depends_on: vec![],
            },
            agent_id: None,
            created_at: now,
            updated_at: now,
            queued_at: Some(now),
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: None,
            origin: Some(IntentOrigin::Routine(RoutineRunOrigin {
                run_id: Default::default(),
                routine_id: routine.id,
                label: String::new(),
                automatic: true,
                records: vec![],
                record_count: 0,
                model: None,
                effort: None,
            })),
            program: routine.spec.program,
            flow_run_id: None,
            parent_intent_id: None,
            group_id: None,
            role: None,
            references: vec![],
            skills: vec![],
        }
    }
}

#[async_trait]
impl SoloRuns for RuntimeSoloRuns {
    async fn intent_of(&self, id: IntentId) -> Result<Option<RunIntent>, StoreError> {
        let Some(intent) = self.store.get_intent(id).await? else {
            return Ok(None);
        };
        Ok(Some(RunIntent {
            state: intent.state,
            agent: intent.agent_id,
            agent_open: self.agent_open(intent.agent_id).await?,
        }))
    }

    fn turn_in_flight(&self, agent: AgentId) -> bool {
        self.agents.turn_in_flight(agent)
    }

    fn waits_for_person(&self, agent: AgentId) -> bool {
        // A person works in the agent in CLI mode. Nothing in the daemon says yet that an
        // agent waits on a question or an approval.
        self.agents.in_cli(agent)
    }

    async fn folder_holder(&self, repo: RepoId) -> Result<Option<FolderHolder>, StoreError> {
        let sent = self
            .store
            .list_intents(IntentFilter {
                state: Some(IntentState::Sent),
                repo_id: Some(repo),
            })
            .await?;
        for intent in sent {
            if !self.agent_open(intent.agent_id).await? {
                continue;
            }
            return Ok(Some(match intent.routine_origin() {
                Some(run) => FolderHolder::Routine {
                    routine: run.routine_id,
                    intent: intent.id,
                    agent: intent.agent_id,
                },
                None => FolderHolder::Person,
            }));
        }
        Ok(None)
    }

    async fn queue_refusal(
        &self,
        routine: &StoredRoutine,
        freeing: Option<IntentId>,
    ) -> Result<Option<GateRefusal>, StoreError> {
        let Some(repo) = routine.spec.repository else {
            return Ok(None);
        };
        let candidate = Self::candidate(routine, repo);
        let checked = self
            .intents
            .would_start_now(&candidate, freeing)
            .await
            .map_err(store_error)?;
        Ok(match checked {
            StartCheck::Now => None,
            StartCheck::Waits { folder } => Some(GateRefusal {
                code: "queue_waits",
                sentence: (if folder { FOLDER_BUSY } else { QUEUE_FIRST }).to_owned(),
                daemon_wide: !folder,
            }),
        })
    }

    async fn make_and_send(&self, new: NewRoutineIntent) -> SoloStart {
        let made = match self.intents.make_routine_intent(new).await {
            Ok(made) => made,
            Err(e) => {
                tracing::warn!(
                    reason = e.code(),
                    "a routine's run's intent could not be made"
                );
                return SoloStart::NotMade;
            }
        };
        match self.intents.send_routine_intent(made.id).await {
            Ok(sent) if sent.state == IntentState::Sent => SoloStart::Sent(sent),
            Ok(queued) if queued.state == IntentState::Queued => SoloStart::Queued(queued),
            Ok(other) => SoloStart::Refused(other),
            Err(e) => {
                tracing::info!(intent = %made.id, reason = e.code(), "a routine's run's intent was not started");
                SoloStart::Refused(made)
            }
        }
    }

    async fn withdraw_and_resolve(&self, id: IntentId) -> Result<Withdrawn, StoreError> {
        self.intents
            .withdraw_and_resolve_owned(id)
            .await
            .map_err(store_error)
    }

    async fn resolve_made(&self, id: IntentId) -> Result<(), StoreError> {
        self.intents
            .resolve_owned(id)
            .await
            .map(|_| ())
            .map_err(store_error)
    }

    async fn resolve_and_close(
        &self,
        id: IntentId,
        agent: Option<AgentId>,
    ) -> Result<(), &'static str> {
        let resolved = match self.intents.resolve(id).await {
            Ok(_) => true,
            // Resolved already: only its agent is left to close.
            Err(IntentError::InvalidState {
                actual: IntentState::Resolved,
                ..
            }) => true,
            Err(e) => return Err(e.code()),
        };
        if let (true, Some(agent)) = (resolved, agent) {
            if let Err(e) = self.agents.close_agent(agent).await {
                // An agent the person closed already is no refusal.
                let open = self.agent_open(Some(agent)).await.unwrap_or(true);
                if open {
                    return Err(e.status_and_code().1);
                }
            }
        }
        Ok(())
    }

    async fn place_of(&self, routine: &StoredRoutine) -> Result<Isolation, StoreError> {
        let Some(repo) = routine.spec.repository else {
            return Ok(Isolation::Worktree);
        };
        let Some(repo) = self.store.get_repo(repo).await? else {
            return Ok(Isolation::Worktree);
        };
        match self.agents.new_agent_place(&repo).await {
            Ok((isolation, _)) => Ok(isolation),
            Err(e) => Err(StoreError::Corrupt(e.status_and_code().1.to_owned())),
        }
    }
}

/// The routines' work read over the agents' copies: what an agent's copies
/// hold that is not pushed or merged, read as the changes route reads them.
pub struct RuntimeWorkReads {
    pub store: Store,
    pub intents: std::sync::Arc<dyn crate::agents::routes::agent_files::AgentIntents>,
}

#[async_trait]
impl helmsmith_routines_service::run::WorkReads for RuntimeWorkReads {
    async fn work_of(&self, agent: AgentId) -> helmsmith_routines_service::run::WorkSeen {
        use crate::agents::routes::agent_files::{work_of, AgentWork, FolderReads};
        use helmsmith_routines_service::run::WorkSeen;
        let reads = FolderReads {
            store: &self.store,
            intents: &*self.intents,
        };
        match work_of(&reads, agent).await {
            AgentWork::Waiting => WorkSeen::Waiting,
            AgentWork::Clean => WorkSeen::Clean,
            AgentWork::Unread => WorkSeen::Unread,
            AgentWork::LeftOut => WorkSeen::LeftOut,
        }
    }
}
