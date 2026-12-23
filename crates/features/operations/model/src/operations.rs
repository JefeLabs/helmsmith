//! What the operations' feature holds of the prompt-based operations of the
//! daemon the shell is connected to, which is the shown runtime's: the
//! operations, the monitors' follow-ups and the caps' defaults as a read
//! gives them, the calls a connect's read and the events bring, and the news
//! of the automatic calls that ended live. GPUI-free; its own actions
//! ([`OperationsAction`]) and the daemon's events drive it.
//!
//! A list whose read was refused or got no answer is unknown, never empty.
//! An event marks the lists to be read again
//! ([`OperationsModel::reread_wanted`]), and a read that began before an event
//! never undoes a call the event changed: the calls events changed since the
//! read began are kept over the answer's.
//!
//! The operations are current from the answer of a read begun after the last
//! [`OperationsModel::mark_stale`] until the next one: a read already out at
//! the mark may answer with the list as it was before the change.
//!
//! Nothing here logs a label, a prompt, a record, a reason, a note or a
//! refusal's sentence: ids and counts only.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashSet};
use std::mem::discriminant;

use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, AlertId, OperationCallId};
use helmsmith_protocol::plugin::PluginStatus;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, MonitorFollowUp, OperationCall, OperationCaps, PromptOperation,
    PromptOperationOrigin,
};

use helmsmith_desktop_model::shell_model::{FeatureAction, FeatureId};

/// The prompt-based operations' feature, as its actions name it.
pub const FEATURE: FeatureId = FeatureId("operations");

/// What happened to the prompt-based operations, the follow-ups, the caps
/// and the calls: from the watch, a sheet, Settings or a command's answer.
#[derive(Debug, Clone, PartialEq)]
pub enum OperationsAction {
    /// The watch began its read of the prompt-based operations numbered so;
    /// see [`OperationsModel::read_started`].
    ReadStarted(u64),
    /// The operations' lists may be wrong (the connection dropped): asks for
    /// a read and makes the operations not current until one begun after it
    /// answers.
    Stale,
    /// The follow-ups may be wrong (`mark_follow_ups_stale`): the watch's agent-defaults observer and a monitor's
    /// operation sheet that got no answer send it.
    FollowUpsStale,
    /// The lists one read of the operations brought; see [`OperationsModel::load`].
    Read(OperationsRead),
    /// A person's operation as a save's answer has it.
    Upserted(PromptOperation),
    /// The id of an operation a delete's answer says is gone.
    Removed(String),
    /// A monitor's follow-up as a command's answer has it.
    FollowUpSet(MonitorFollowUp),
    /// The id of a monitor whose operation a command's answer says was taken off.
    FollowUpRemoved(String),
    /// The caps' defaults as a change's answer has them.
    CapsSet(OperationCaps),
}

impl From<OperationsAction> for FeatureAction {
    fn from(action: OperationsAction) -> Self {
        FeatureAction::new(FEATURE, action)
    }
}

/// The most calls the model holds, newest first.
pub const MAX_CALLS_HELD: usize = 500;
/// The most news held for the watch; older news is dropped once told or not.
pub const MAX_CALL_NEWS: usize = 64;

/// A live end of an automatic call, numbered as it came.
#[derive(Debug, Clone, PartialEq)]
pub struct CallNews {
    pub serial: u64,
    pub call: OperationCall,
}

/// What one read of the watch brought: each list, or `None` when its read
/// was refused or got no answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OperationsRead {
    /// The watch's number of this read, counted from 1 ([`OperationsAction::ReadStarted`] carries the same).
    pub number: u64,
    pub operations: Option<Vec<PromptOperation>>,
    pub follow_ups: Option<Vec<MonitorFollowUp>>,
    pub caps: Option<OperationCaps>,
    /// Read from a connect until they answer; `None` when the read left them
    /// out or could not get them, which keeps the calls held.
    pub calls: Option<Vec<OperationCall>>,
    /// Why the operations' read failed, as a person reads it, when `operations` is `None`.
    pub failure: Option<String>,
}

/// The prompt-based operations of one daemon, as the model has them.
#[derive(Debug, Clone, Default)]
pub struct OperationsModel {
    /// In the daemon's order; empty while not known.
    operations: Vec<PromptOperation>,
    known: bool,
    /// Empty while not known.
    follow_ups: Vec<MonitorFollowUp>,
    follow_ups_known: bool,
    caps: Option<OperationCaps>,
    /// Newest first, at most [`MAX_CALLS_HELD`].
    calls: Vec<OperationCall>,
    /// Calls an event changed since the last read began.
    touched: HashSet<OperationCallId>,
    /// The calls made news, while held.
    told: BTreeSet<OperationCallId>,
    /// The last [`MAX_CALL_NEWS`], oldest first.
    news: Vec<CallNews>,
    /// The serial of the last news made.
    serial: u64,
    reread: bool,
    current: bool,
    /// The number `read_started` was given last.
    last_begun: u64,
    /// `last_begun` at the last `mark_stale`: only a read numbered after it makes the operations current.
    stale_at: u64,
    /// The highest number loaded.
    last_loaded: u64,
    /// Why the operations' last read failed, while they are not known.
    failure: Option<String>,
}

impl OperationsModel {
    /// The operations' list was read, and not forgotten since.
    pub fn known(&self) -> bool {
        self.known
    }

    /// In the daemon's order (a person's own by label, then each plugin's); empty while not known.
    pub fn operations(&self) -> &[PromptOperation] {
        &self.operations
    }

    /// The operation `id`, if the model holds it.
    pub fn operation(&self, id: &str) -> Option<&PromptOperation> {
        self.operations.iter().find(|operation| operation.id == id)
    }

    /// The follow-ups' list was read, and not forgotten since.
    pub fn follow_ups_known(&self) -> bool {
        self.follow_ups_known
    }

    /// Monitor `monitor_id`'s follow-up, if the model holds one.
    pub fn follow_up(&self, monitor_id: &str) -> Option<&MonitorFollowUp> {
        self.follow_ups
            .iter()
            .find(|follow_up| follow_up.monitor_id == monitor_id)
    }

    /// `None` while not read.
    pub fn caps(&self) -> Option<OperationCaps> {
        self.caps
    }

    /// Newest first (by `created_at`, then id), at most `MAX_CALLS_HELD`.
    pub fn calls(&self) -> &[OperationCall] {
        &self.calls
    }

    /// The newest call whose `agent_id` is `agent`.
    pub fn call_of_agent(&self, agent: AgentId) -> Option<&OperationCall> {
        self.calls.iter().find(|call| call.agent_id == Some(agent))
    }

    /// The newest call started from `alert`, by hand or automatically.
    pub fn newest_call_of_alert(&self, alert: AlertId) -> Option<&OperationCall> {
        self.calls.iter().find(|call| {
            matches!(call.started_by, CallStarter::Alert { alert_id, .. } if alert_id == alert)
        })
    }

    /// The last [`MAX_CALL_NEWS`] live ends of automatic calls, oldest first.
    pub fn news(&self) -> &[CallNews] {
        &self.news
    }

    /// The newest serial given, held or dropped, so a burst past
    /// [`MAX_CALL_NEWS`] is still counted.
    pub fn last_serial(&self) -> u64 {
        self.serial
    }

    /// A list may be wrong: the watch should read again.
    pub fn reread_wanted(&self) -> bool {
        self.reread
    }

    /// The watch began read `number`: the marks are cleared, and the calls
    /// events change from now on are kept over the answer's.
    pub fn read_started(&mut self, number: u64) {
        self.reread = false;
        self.touched.clear();
        self.last_begun = number;
    }

    /// The operations as held are the daemon's as far as the app can know: false from a mark until
    /// the answer of a read begun after that mark.
    pub fn operations_current(&self) -> bool {
        self.current
    }

    /// A read began and its answer has not been loaded.
    pub fn reading(&self) -> bool {
        self.last_begun > self.last_loaded
    }

    /// Why the operations' last read failed, while they are not known (the last load's `failure`).
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Marks the lists to be read again and makes the operations not current; whether the mark or
    /// `operations_current()` changed, so a call sheet is told whenever `current` flips.
    pub fn mark_stale(&mut self) -> bool {
        let newly = !std::mem::replace(&mut self.reread, true);
        let was_current = std::mem::replace(&mut self.current, false);
        // Every mark, even one that changes nothing else: a read begun since
        // the last mark may be out now.
        self.stale_at = self.last_begun;
        newly || was_current
    }

    /// Marks the lists to be read again for the follow-ups' sake and leaves `operations_current()` as it is
    /// (the operations depend on neither a monitor nor the agent defaults); whether the mark changed.
    pub fn mark_follow_ups_stale(&mut self) -> bool {
        !std::mem::replace(&mut self.reread, true)
    }

    /// Applies `action`; returns whether anything held changed (for a mark,
    /// what the mark did; for a read's start, whether a read is now out where
    /// none was).
    pub fn apply(&mut self, action: OperationsAction) -> bool {
        match action {
            // A call sheet draws whether a read is out.
            OperationsAction::ReadStarted(number) => {
                let was = self.reading();
                self.read_started(number);
                was != self.reading()
            }
            // A call sheet draws whether the operations are current.
            OperationsAction::Stale => self.mark_stale(),
            OperationsAction::FollowUpsStale => self.mark_follow_ups_stale(),
            OperationsAction::Read(read) => self.load(read),
            OperationsAction::Upserted(operation) => self.upsert_operation(operation),
            OperationsAction::Removed(id) => self.remove_operation(&id),
            OperationsAction::FollowUpSet(follow_up) => self.set_follow_up(follow_up),
            OperationsAction::FollowUpRemoved(monitor_id) => self.remove_follow_up(&monitor_id),
            OperationsAction::CapsSet(caps) => self.set_caps(caps),
        }
    }

    /// Takes a read's lists; a list that is `None` becomes unknown, the calls (`None`) stay. Never news.
    /// The operations become current only when they were read and the read
    /// began after the last mark. The answer of a read numbered below the
    /// last one loaded changes nothing: its lists are older. Returns whether
    /// anything held changed.
    pub fn load(&mut self, read: OperationsRead) -> bool {
        let OperationsRead {
            number,
            operations,
            follow_ups,
            caps,
            calls,
            failure,
        } = read;
        if number < self.last_loaded {
            tracing::debug!(
                number,
                last_loaded = self.last_loaded,
                "an older read's answer is not loaded"
            );
            return false;
        }
        let was_reading = self.reading();
        let mut changed = self.load_operations(number, operations, failure);
        changed |= self.load_follow_ups(follow_ups);
        changed |= std::mem::replace(&mut self.caps, caps) != caps;
        if let Some(calls) = calls {
            changed |= self.load_calls(calls);
        }
        // The calls events changed since a newer read began are kept over
        // that read's answer too.
        if number >= self.last_begun {
            self.touched.clear();
        }
        self.last_loaded = number;
        changed |= was_reading != self.reading();
        tracing::debug!(
            number,
            operations = self.operations.len(),
            known = self.known,
            current = self.current,
            follow_ups = self.follow_ups.len(),
            follow_ups_known = self.follow_ups_known,
            calls = self.calls.len(),
            "prompt-based operations loaded"
        );
        changed
    }

    fn load_operations(
        &mut self,
        number: u64,
        operations: Option<Vec<PromptOperation>>,
        failure: Option<String>,
    ) -> bool {
        let (list, known, current, failure) = match operations {
            Some(list) => (list, true, number > self.stale_at, None),
            None => (Vec::new(), false, false, failure),
        };
        let changed = self.operations != list
            || self.known != known
            || self.current != current
            || self.failure != failure;
        self.operations = list;
        self.known = known;
        self.current = current;
        self.failure = failure;
        changed
    }

    fn load_follow_ups(&mut self, follow_ups: Option<Vec<MonitorFollowUp>>) -> bool {
        let known = follow_ups.is_some();
        let list = follow_ups.unwrap_or_default();
        let changed = self.follow_ups_known != known || self.follow_ups != list;
        self.follow_ups = list;
        self.follow_ups_known = known;
        changed
    }

    /// The answer's calls, but a call an event changed since the read began
    /// keeps the model's copy, and one the answer lacks is kept.
    fn load_calls(&mut self, answer: Vec<OperationCall>) -> bool {
        let answered: HashSet<OperationCallId> = answer.iter().map(|call| call.id).collect();
        let mut merged: Vec<OperationCall> = answer
            .into_iter()
            .map(|call| {
                let held = self
                    .touched
                    .contains(&call.id)
                    .then(|| self.calls.iter().find(|held| held.id == call.id))
                    .flatten();
                held.cloned().unwrap_or(call)
            })
            .collect();
        merged.extend(
            self.calls
                .iter()
                .filter(|held| self.touched.contains(&held.id) && !answered.contains(&held.id))
                .cloned(),
        );
        merged.sort_by_key(|call| Reverse((call.created_at, call.id)));
        merged.truncate(MAX_CALLS_HELD);
        let changed = merged != self.calls;
        self.calls = merged;
        self.prune_told();
        changed
    }

    /// A person's operation as a save's answer has it, in its place in the
    /// daemon's order. Nothing while the list is not known. Returns whether
    /// anything held changed.
    pub fn upsert_operation(&mut self, operation: PromptOperation) -> bool {
        if !self.known {
            return false;
        }
        let held_at = self
            .operations
            .iter()
            .position(|held| held.id == operation.id);
        if let Some(at) = held_at {
            if self.operations[at] == operation {
                return false;
            }
            self.operations.remove(at);
        }
        let at = match operation.origin {
            PromptOperationOrigin::User => self
                .operations
                .iter()
                .position(|held| comes_after(held, &operation)),
            PromptOperationOrigin::Plugin { .. } => held_at,
        };
        self.operations
            .insert(at.unwrap_or(self.operations.len()), operation);
        true
    }

    /// An operation a delete's answer says is gone. Returns whether the model held it.
    pub fn remove_operation(&mut self, id: &str) -> bool {
        let before = self.operations.len();
        self.operations.retain(|operation| operation.id != id);
        before != self.operations.len()
    }

    /// A monitor's follow-up as a command's answer has it. Nothing while the
    /// follow-ups are not known. Returns whether anything held changed.
    pub fn set_follow_up(&mut self, follow_up: MonitorFollowUp) -> bool {
        if !self.follow_ups_known {
            return false;
        }
        match self
            .follow_ups
            .iter_mut()
            .find(|held| held.monitor_id == follow_up.monitor_id)
        {
            Some(held) if *held == follow_up => false,
            Some(held) => {
                *held = follow_up;
                true
            }
            None => {
                self.follow_ups.push(follow_up);
                true
            }
        }
    }

    /// The follow-up of a monitor whose operation was taken off. Returns whether the model held it.
    pub fn remove_follow_up(&mut self, monitor_id: &str) -> bool {
        let before = self.follow_ups.len();
        self.follow_ups
            .retain(|follow_up| follow_up.monitor_id != monitor_id);
        before != self.follow_ups.len()
    }

    /// The caps' defaults as a change's answer has them. Returns whether they changed.
    pub fn set_caps(&mut self, caps: OperationCaps) -> bool {
        self.caps.replace(caps) != Some(caps)
    }

    /// `PromptOperationsUpdated` calls `mark_stale`; `MonitorUpdated` calls `mark_follow_ups_stale`;
    /// `OperationCallUpdated` holds the call and makes it news when the list
    /// is known, it is an automatic call's end and it was not news before.
    /// Any other kind is `false`. Returns whether anything held changed.
    pub fn apply_event(&mut self, kind: &EventKind) -> bool {
        match kind {
            EventKind::PromptOperationsUpdated {} => self.mark_stale(),
            EventKind::MonitorUpdated(_) => self.mark_follow_ups_stale(),
            EventKind::OperationCallUpdated(call) => self.call_updated(call),
            _ => false,
        }
    }

    /// Holds the call. It is news when the list is known, it is an automatic
    /// call's end (`started`, `not_run` or `failed`) and no news was made for
    /// it before; its monitor's run count moved, so the follow-ups are read
    /// again, which leaves the operations current.
    fn call_updated(&mut self, call: &OperationCall) -> bool {
        let news = self.known && automatic_end(call) && !self.told.contains(&call.id);
        let changed = self.put_call(call.clone());
        if !news {
            return changed;
        }
        self.told.insert(call.id);
        self.tell(call.clone());
        self.mark_follow_ups_stale();
        true
    }

    /// Holds `call` in place of its older copy, in the order of the calls
    /// held, and drops the oldest past [`MAX_CALLS_HELD`]. Returns whether
    /// anything held changed.
    fn put_call(&mut self, call: OperationCall) -> bool {
        self.touched.insert(call.id);
        if let Some(at) = self.calls.iter().position(|held| held.id == call.id) {
            if self.calls[at] == call {
                return false;
            }
            self.calls.remove(at);
        }
        let at = self
            .calls
            .iter()
            .position(|held| (call.created_at, call.id) > (held.created_at, held.id))
            .unwrap_or(self.calls.len());
        if at >= MAX_CALLS_HELD {
            // Older than every call held, with the list full: not held.
            return false;
        }
        self.calls.insert(at, call);
        if self.calls.len() > MAX_CALLS_HELD {
            self.calls.truncate(MAX_CALLS_HELD);
            self.prune_told();
        }
        true
    }

    /// Keeps the ids made news only for the calls held.
    fn prune_told(&mut self) {
        let held: HashSet<OperationCallId> = self.calls.iter().map(|call| call.id).collect();
        self.told.retain(|id| held.contains(id));
    }

    fn tell(&mut self, call: OperationCall) {
        self.serial += 1;
        if self.news.len() == MAX_CALL_NEWS {
            self.news.remove(0);
        }
        tracing::trace!(serial = self.serial, call = %call.id, "an automatic call's end is news");
        self.news.push(CallNews {
            serial: self.serial,
            call,
        });
    }
}

/// An automatic call that started, did not run or failed: one starting, or
/// waiting for a free slot, has not ended.
fn automatic_end(call: &OperationCall) -> bool {
    matches!(
        call.started_by,
        CallStarter::Alert {
            automatic: true,
            ..
        }
    ) && matches!(
        call.state,
        CallState::Started | CallState::NotRun | CallState::Failed
    )
}

/// Whether `held` comes after a person's `own` in the daemon's order: a
/// plugin's does, and a person's with a later label (case ignored, then id).
fn comes_after(held: &PromptOperation, own: &PromptOperation) -> bool {
    match held.origin {
        PromptOperationOrigin::Plugin { .. } => true,
        PromptOperationOrigin::User => {
            (held.label.to_lowercase(), &held.id) > (own.label.to_lowercase(), &own.id)
        }
    }
}

/// Whether a `plugin_updated` of `new` may change the operations listed: a
/// plugin not held before, or a change of `enabled`, of the state's kind or of `version`.
/// A change of a resource's count alone does not.
pub fn moves_operations(old: Option<&PluginStatus>, new: &PluginStatus) -> bool {
    old.is_none_or(|old| {
        old.enabled != new.enabled
            || discriminant(&old.state) != discriminant(&new.state)
            || old.version != new.version
    })
}
