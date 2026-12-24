//! What another feature is told of every agent's turns: each turn's
//! beginning and end, and each close, told inline and awaited after the
//! agent's state is kept. And a turn stopped from outside, by the daemon's
//! own stop path, which ends it as any turn ends.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError};

use async_trait::async_trait;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::{AgentId, MessageId};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::{AgentService, NamedSkills, ServiceError};
use crate::rows::agents::AgentRows;

/// The line a turn stopped through [`AgentService::stop_turn`] ends with: a
/// notice of its own (nothing failed), never a failure line.
pub const STOPPED_BY_THE_FLOW: &str = "The flow stopped this step.";

/// How a turn ended, as the watch is told. `Stopped` (a turn
/// [`AgentService::stop_turn`] stopped) is told to the watch only: the
/// agent's state is `Done`, as after any ended turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnOver {
    Done,
    Dead,
    Stopped,
}

/// Told inline and awaited, after the agent's state is kept: `began` before
/// the turn runs, so a turn's `ended` is never told before its `began` has
/// returned.
#[async_trait]
pub trait TurnWatch: Send + Sync {
    /// A turn of `agent` began: its message (`message`, the user message that
    /// began it) kept, the agent `Working`.
    async fn began(&self, agent: &Agent, message: MessageId);
    /// The turn `message` began ended, after its end state was kept and
    /// published.
    async fn ended(&self, agent: &Agent, message: MessageId, over: TurnOver);
    /// `agent` was closed.
    async fn closed(&self, agent: &Agent);
}

/// A running turn's stop: cancelled to stop it, and `ended` true once its
/// end is kept. `serial` tells one turn's from the next.
#[derive(Clone)]
pub(crate) struct TurnStop {
    serial: u64,
    token: CancellationToken,
    ended: watch::Receiver<bool>,
}

/// The running turn's side of its stop: says the end was kept when dropped,
/// however the turn ended, and takes its own entry out of the map.
pub(crate) struct TurnStopping {
    pub(crate) token: CancellationToken,
    serial: u64,
    ended: watch::Sender<bool>,
    agent: AgentId,
    service: AgentService,
}

impl Drop for TurnStopping {
    fn drop(&mut self) {
        let mut stops = self
            .service
            .inner
            .turn_stops
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if stops
            .get(&self.agent)
            .is_some_and(|stop| stop.serial == self.serial)
        {
            stops.remove(&self.agent);
        }
        drop(stops);
        self.ended.send_replace(true);
    }
}

/// The serial of the next turn's stop.
static NEXT_STOP: AtomicU64 = AtomicU64::new(1);

impl AgentService {
    /// Sets the watch every turn and close is told to; `None` removes it.
    pub fn set_turn_watch(&self, watch: Option<Arc<dyn TurnWatch>>) {
        *self
            .inner
            .turn_watch
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = watch;
    }

    /// Sets the skill packs a Claude Code turn is given; `None` gives none.
    /// The daemon sets it right after it makes the service, before any turn.
    /// What CLI's end calls to have Claude Code's sign-in checked again: a `/login` or a
    /// `/logout` in CLI changes it for every agent of it.
    pub fn set_sign_in_check(&self, check: Arc<dyn Fn() + Send + Sync>) {
        *self
            .inner
            .sign_in_check
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(check);
    }

    /// Asks the sign-in service to check Claude Code's sign-in again, when one was set.
    pub(crate) fn check_sign_in_again(&self) {
        let check = self
            .inner
            .sign_in_check
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(check) = check {
            check();
        }
    }

    pub fn set_skill_packs(&self, packs: Option<helmsmith_skill_packs_service::SkillPacksService>) {
        *self
            .inner
            .skill_packs
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = packs;
    }

    pub(crate) fn skill_packs(&self) -> Option<helmsmith_skill_packs_service::SkillPacksService> {
        self.inner
            .skill_packs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The skills an agent of `role` is pointed at, named `named`: with
    /// names, each `<pack>:<skill>` looked up in that pack alone, among the
    /// packs that are on and fetched, a name found nowhere `missing`; with no
    /// names, the role's own skills; else none. With no skill packs here,
    /// every named one is missing.
    pub fn skills_of(
        &self,
        role: Option<helmsmith_protocol::skill_packs::WorkRole>,
        named: &[String],
    ) -> NamedSkills {
        let packs = self.skill_packs();
        if !named.is_empty() {
            return match packs {
                Some(packs) => {
                    let (found, missing) = packs.named_skills(named);
                    NamedSkills { found, missing }
                }
                None => NamedSkills {
                    found: Vec::new(),
                    missing: named.to_vec(),
                },
            };
        }
        let found = match (role, packs) {
            (Some(role), Some(packs)) => packs.skills_for(role),
            _ => Vec::new(),
        };
        NamedSkills {
            found,
            missing: Vec::new(),
        }
    }

    pub(crate) fn turn_watch(&self) -> Option<Arc<dyn TurnWatch>> {
        self.inner
            .turn_watch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The stop of the turn about to start for `agent`, registered before the
    /// turn is spawned, so a stop asked as soon as the message is kept finds
    /// it.
    pub(crate) fn register_turn_stop(&self, agent: AgentId) -> TurnStopping {
        let token = CancellationToken::new();
        let serial = NEXT_STOP.fetch_add(1, Ordering::Relaxed);
        let (ended, receiver) = watch::channel(false);
        self.inner
            .turn_stops
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                agent,
                TurnStop {
                    serial,
                    token: token.clone(),
                    ended: receiver,
                },
            );
        TurnStopping {
            token,
            serial,
            ended,
            agent,
            service: self.clone(),
        }
    }

    /// Stops the turn agent `id` runs through the turn wait's own stop (as
    /// the daemon's stop ends a turn): its stream dropped, the turn ended by
    /// the notice [`STOPPED_BY_THE_FLOW`], the agent `Done`, the watch
    /// told [`TurnOver::Stopped`], nothing counted for the program's hold or
    /// the agents' source. Returns once that end is kept. `Ok(false)` when no
    /// turn runs. Idempotent.
    ///
    /// # Errors
    ///
    /// `agent_not_found`.
    pub async fn stop_turn(&self, id: AgentId) -> Result<bool, ServiceError> {
        let stop = self
            .inner
            .turn_stops
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned();
        let Some(mut stop) = stop else {
            self.inner
                .store
                .get_agent(id)
                .await?
                .ok_or(ServiceError::AgentNotFound)?;
            return Ok(false);
        };
        stop.token.cancel();
        // A sender dropped without saying so also ends the wait.
        let _ = stop.ended.wait_for(|ended| *ended).await;
        Ok(true)
    }

    /// Tells the watch, when one is set, that `agent`'s turn of `message`
    /// began.
    pub(crate) async fn tell_began(&self, agent: &Agent, message: MessageId) {
        if let Some(watch) = self.turn_watch() {
            watch.began(agent, message).await;
        }
    }

    /// Tells the watch, when one is set, that the turn of `message` ended.
    pub(crate) async fn tell_ended(&self, agent: &Agent, message: MessageId, over: TurnOver) {
        if let Some(watch) = self.turn_watch() {
            watch.ended(agent, message, over).await;
        }
    }

    /// Tells the watch, when one is set, that agent `id` was closed.
    pub(crate) async fn tell_closed(&self, id: AgentId) {
        let Some(watch) = self.turn_watch() else {
            return;
        };
        match self.inner.store.get_agent(id).await {
            Ok(Some(agent)) => watch.closed(&agent).await,
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(agent_id = %id, class = e.class(), "a close could not be told");
            }
        }
    }
}
