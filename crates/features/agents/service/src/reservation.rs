//! What a reservation claims: an agent, for one slot, and for a turn of an
//! agent that works in place its folder too. Public only to the tests
//! (`test-util`), through the service's tests' world.

use std::sync::Arc;

use helmsmith_protocol::chat::ChatFrame;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, MessageId, RepoId};

use crate::{Inner, ServiceError};

/// What an agent is reserved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Turn,
    Closing,
    /// The agent's program is having its sign-in folder changed
    /// ([`AgentService::quiet_program`](crate::AgentService::quiet_program)):
    /// a message to it or a close of it is refused as for a turn in flight,
    /// but it is no turn, so nothing that counts turns counts it.
    SignInChange,
    /// A container agent's push: no turn, no close and no second push meanwhile.
    Delivering,
    /// A sandbox tool's clearing up again after a turn
    /// ([`AgentService::clean_again_later`](crate::AgentService::clean_again_later)):
    /// a message to the agent or a close of it is refused as for a turn in
    /// flight, but it is no turn, so nothing that counts turns counts it.
    Cleaning,
    /// The agent's CLI is open, or its end is being brought into the chat
    /// ([`AgentService::open_cli`](crate::AgentService::open_cli)): a message to it
    /// or a close of it is refused as for a turn in flight, each with its own sentence,
    /// but it is no turn, so nothing that counts turns counts it.
    Cli,
}

/// Exclusive claim on one agent, and for a turn of an agent that works in
/// place on its folder too; both are released when it is dropped.
pub struct Reservation {
    pub(crate) inner: Arc<Inner>,
    pub(crate) id: AgentId,
    /// The plain repository whose folder this claim holds.
    pub(crate) folder: Option<RepoId>,
    pub(crate) armed: bool,
}

impl Reservation {
    /// The name a refusal says the agent in CLI has: `name`, read after the slot was taken.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn rename_cli(&self, name: &str) {
        self.inner
            .reserved()
            .cli_names
            .insert(self.id, name.to_owned());
    }

    /// Releases, and publishes `kind` on the bus under the reservations' lock: a new
    /// reservation of this agent or its folder (and everything it publishes) comes after it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn release_with(mut self, kind: EventKind) {
        self.armed = false;
        let mut reserved = self.inner.reserved();
        reserved.release(self.id, self.folder);
        self.inner.bus.publish(kind);
        #[cfg(test)]
        tests::pause_before_the_end();
    }

    /// Claims the folder of plain repository `repo` as well; `FolderBusy`
    /// while another agent's turn holds it.
    pub(crate) fn claim_folder(&mut self, repo: RepoId) -> Result<(), ServiceError> {
        // A second claim would overwrite the first, which then never frees.
        debug_assert!(self.folder.is_none(), "a reservation holds one folder");
        if !self.inner.reserved().folders.insert(repo) {
            return Err(ServiceError::FolderBusy);
        }
        self.folder = Some(repo);
        Ok(())
    }

    /// A turn's release: releases, and publishes `kind` on the bus then
    /// `end` on the hub under the turn `turn`, all under the reservations'
    /// lock. So a new reservation of this agent or its folder (and
    /// everything it publishes) comes after both, and the turn's end is on
    /// the hub before the agent reads as free.
    pub(crate) fn release_turn(mut self, kind: EventKind, turn: MessageId, end: ChatFrame) {
        self.armed = false;
        let mut reserved = self.inner.reserved();
        reserved.release(self.id, self.folder);
        self.inner.bus.publish(kind);
        #[cfg(test)]
        tests::pause_before_the_end();
        self.inner.deltas.publish(self.id, Some(turn), end);
    }

    /// The release of a turn whose end state could not be stored: releases
    /// and publishes only `end` on the hub, under the reservations' lock.
    pub(crate) fn release_turn_ending(mut self, turn: MessageId, end: ChatFrame) {
        self.armed = false;
        let mut reserved = self.inner.reserved();
        reserved.release(self.id, self.folder);
        self.inner.deltas.publish(self.id, Some(turn), end);
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.armed {
            self.inner.reserved().release(self.id, self.folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use helmsmith_agent_run::fake::FakeHarness;
    use helmsmith_protocol::chat::{ChatFrame, TurnOutcome};
    use helmsmith_protocol::event::EventKind;
    use helmsmith_protocol::ids::MessageId;

    use crate::fixtures::{agents_only_users, fixture_with, NEVER_QUIET};
    use crate::reservation::Slot;

    thread_local! {
        /// How long a turn's release waits, on this thread, between freeing
        /// the slot and publishing the end: a test widens that window so a
        /// release that published outside the lock is seen every run.
        static END_PAUSE: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
    }

    /// The pause a test set on this thread, if any.
    pub(super) fn pause_before_the_end() {
        let pause = END_PAUSE.with(std::cell::Cell::get);
        if !pause.is_zero() {
            std::thread::sleep(pause);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_s_end_is_published_before_its_slot_is_free() {
        let fx = fixture_with(
            FakeHarness::scripted(vec![]),
            NEVER_QUIET,
            agents_only_users,
        )
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        let turn = MessageId::new();
        // The release below runs on this thread: between freeing the slot
        // and publishing the end it waits 100 ms, so the watcher would read
        // the slot free with no end on the hub unless the lock covers both.
        END_PAUSE.with(|pause| pause.set(Duration::from_millis(100)));
        for _ in 0..3 {
            let reservation = fx.svc.reserve(agent.id, Slot::Turn).unwrap();
            let mut drx = fx.deltas(agent.id);
            let svc = fx.svc.clone();
            let id = agent.id;
            // Another thread watches the slot; the first time it reads free,
            // the end must already be on the hub it subscribed to before.
            let watcher = std::thread::spawn(move || {
                while svc.turn_in_flight(id) {
                    std::hint::spin_loop();
                }
                drx.try_recv().map(|delta| delta.frame)
            });
            std::thread::sleep(Duration::from_millis(1));
            let end = ChatFrame::TurnEnded {
                turn,
                outcome: TurnOutcome::Completed,
                error: None,
            };
            reservation.release_turn(EventKind::AgentClosed { agent_id: id }, turn, end.clone());
            let seen = watcher.join().unwrap();
            assert_eq!(seen.ok(), Some(end));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn release_with_publishes_before_the_slot_is_free() {
        let fx = fixture_with(
            FakeHarness::scripted(vec![]),
            NEVER_QUIET,
            agents_only_users,
        )
        .await;
        let agent = fx.svc.create_agent(fx.repo.id).await.unwrap();
        // Between freeing the slot and publishing, the release waits 100 ms on this thread:
        // the watcher would read the slot free with nothing on the bus unless the lock
        // covers both.
        END_PAUSE.with(|pause| pause.set(Duration::from_millis(100)));
        for _ in 0..3 {
            let reservation = fx.svc.reserve_cli(agent.id, "Mercury").unwrap();
            let mut rx = fx.live();
            let svc = fx.svc.clone();
            let id = agent.id;
            let watcher = std::thread::spawn(move || {
                while svc.in_cli(id) {
                    std::hint::spin_loop();
                }
                rx.try_recv().map(|event| event.kind)
            });
            std::thread::sleep(Duration::from_millis(1));
            reservation.release_with(EventKind::AgentClosed { agent_id: id });
            let seen = watcher.join().unwrap();
            assert_eq!(seen.ok(), Some(EventKind::AgentClosed { agent_id: id }));
        }
    }
}
