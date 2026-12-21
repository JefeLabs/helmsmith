//! One ordered queue per run, and its one worker: every report of a run's
//! steps goes through it, so no report is ever made under a lock, and a
//! turn's beginning is never applied after its end.
//!
//! A queue is made at its run's first item, with a worker on the flows'
//! task scope, and goes when it is empty: the worker takes its sender out of
//! the map under the map's mutex, after looking once more for an item, so
//! an item put on it meanwhile is never lost, and the next item makes a new
//! queue and worker.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use helmsmith_protocol::ids::{AgentId, FlowRunId, IntentId, MessageId};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::Mutex as AsyncMutex;

use helmsmith_protocol::flow_run::StepDecision;

use crate::engine::StepEvent;

/// What a run's queue carries.
#[derive(Debug)]
pub(crate) enum QueueItem {
    /// A step intent's start sent its first message under `message`.
    Started {
        step: String,
        intent: IntentId,
        agent: AgentId,
        message: MessageId,
    },
    /// A step intent's start of the brief `message` failed with `sentence`.
    StartFailed {
        step: String,
        message: MessageId,
        sentence: String,
    },
    /// A turn of the step's agent began.
    TurnBegan { step: String, message: MessageId },
    /// A turn of the step's agent ended (`dead` when it died).
    TurnEnded {
        step: String,
        agent: AgentId,
        message: MessageId,
        dead: bool,
    },
    /// The step's agent was closed.
    Closed { step: String, agent: AgentId },
    /// The finisher of an attempt a restart found idle.
    Finish { step: String, attempt: u32 },
    /// The merge owed of an attempt.
    Merge { step: String, attempt: u32 },
    /// A publish step's attempt delivered, with the person's answer to its
    /// public question when it was asked.
    Publish {
        step: String,
        attempt: u32,
        decision: Option<StepDecision>,
    },
    /// A report made ready by the runner itself.
    Report {
        step: String,
        attempt: u32,
        event: StepEvent,
    },
}

/// The runs' queues.
#[derive(Default)]
pub(crate) struct RunQueues {
    senders: Mutex<HashMap<FlowRunId, UnboundedSender<QueueItem>>>,
    /// Held by a test to hold a run's worker before its next item.
    holds: Mutex<HashMap<FlowRunId, Arc<AsyncMutex<()>>>>,
}

impl RunQueues {
    /// Puts `item` on `run`'s queue; when there was none, makes it and
    /// answers its receiver, for the caller to start the worker on. Never
    /// waits, and takes only the map's mutex.
    pub(crate) fn push(
        &self,
        run: FlowRunId,
        item: QueueItem,
    ) -> Option<UnboundedReceiver<QueueItem>> {
        let mut senders = self.senders.lock().unwrap_or_else(PoisonError::into_inner);
        let item = match senders.get(&run) {
            Some(sender) => match sender.send(item) {
                Ok(()) => return None,
                // Its worker has gone: a new queue takes the item.
                Err(refused) => refused.0,
            },
            None => item,
        };
        let (sender, receiver) = unbounded_channel();
        // The receiver is held right here, so the send cannot fail.
        let _ = sender.send(item);
        senders.insert(run, sender);
        Some(receiver)
    }

    /// The next item of `run`'s queue, or, when it is empty, the queue
    /// taken out of the map under the map's mutex and `None`.
    pub(crate) fn next_or_close(
        &self,
        run: FlowRunId,
        receiver: &mut UnboundedReceiver<QueueItem>,
    ) -> Option<QueueItem> {
        if let Ok(item) = receiver.try_recv() {
            return Some(item);
        }
        let mut senders = self.senders.lock().unwrap_or_else(PoisonError::into_inner);
        // Pushed under this mutex: anything sent before it was taken is here.
        if let Ok(item) = receiver.try_recv() {
            return Some(item);
        }
        senders.remove(&run);
        None
    }

    /// The hold of `run`'s worker, which it takes before each item.
    pub(crate) fn hold_of(&self, run: FlowRunId) -> Arc<AsyncMutex<()>> {
        let mut holds = self.holds.lock().unwrap_or_else(PoisonError::into_inner);
        holds.retain(|id, hold| *id == run || Arc::strong_count(hold) > 1);
        Arc::clone(holds.entry(run).or_default())
    }

    /// How many runs have a queue now.
    #[cfg(feature = "test-util")]
    pub(crate) fn queues(&self) -> usize {
        self.senders
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}
