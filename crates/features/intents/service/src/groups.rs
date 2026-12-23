//! The queue's groups and caps, written by the daemon's own coordination
//! and read by the queue alone: what the service writes and reads of them.
//! Nothing here logs a hold or a label.

use std::collections::HashMap;

use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::GroupId;
use helmsmith_protocol::queue::{
    check_cap, check_group, QueueCap, QueueGroup, QueueGroups, MAX_CAPS, MAX_GROUPS,
};

use crate::queue::GroupGate;
use crate::rows::queue_groups::QueueGroupRows;
use crate::{IntentError, IntentService};

impl IntentService {
    /// The queue's groups, by rank then id, and caps, by name.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn queue_groups(&self) -> Result<QueueGroups, IntentError> {
        let store = &self.inner.store;
        Ok(QueueGroups {
            groups: store.queue_group_rows().await?,
            caps: store.queue_cap_rows().await?,
        })
    }

    /// Writes `group` (replacing one of its id), publishes
    /// `queue_groups_updated` and wakes the scheduler.
    ///
    /// # Errors
    ///
    /// `Invalid` for a group that breaks a rule, or past [`MAX_GROUPS`]; the
    /// store's.
    pub async fn put_queue_group(&self, group: QueueGroup) -> Result<(), IntentError> {
        check_group(&group).map_err(|e| IntentError::Invalid(e.to_owned()))?;
        if !self
            .inner
            .store
            .put_queue_group_row(&group, MAX_GROUPS)
            .await?
        {
            return Err(IntentError::Invalid(format!(
                "The queue holds at most {MAX_GROUPS} groups."
            )));
        }
        self.groups_changed();
        Ok(())
    }

    /// Removes group `id`; its intents are ungrouped from then on.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn remove_queue_group(&self, id: GroupId) -> Result<(), IntentError> {
        self.inner.store.remove_queue_group_row(id).await?;
        self.groups_changed();
        Ok(())
    }

    /// Writes `cap` (replacing one of its name), publishes and wakes the
    /// scheduler.
    ///
    /// # Errors
    ///
    /// `Invalid` for a cap that breaks a rule, or past [`MAX_CAPS`]; the
    /// store's.
    pub async fn put_queue_cap(&self, cap: QueueCap) -> Result<(), IntentError> {
        check_cap(&cap).map_err(|e| IntentError::Invalid(e.to_owned()))?;
        if !self.inner.store.put_queue_cap_row(&cap, MAX_CAPS).await? {
            return Err(IntentError::Invalid(format!(
                "The queue holds at most {MAX_CAPS} caps."
            )));
        }
        self.groups_changed();
        Ok(())
    }

    /// Removes cap `name`; the groups that name it are uncapped.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn remove_queue_cap(&self, name: &str) -> Result<(), IntentError> {
        self.inner.store.remove_queue_cap_row(name).await?;
        self.groups_changed();
        Ok(())
    }

    fn groups_changed(&self) {
        self.inner.bus.publish(EventKind::QueueGroupsUpdated {});
        self.kick_scheduler();
    }

    /// The groups and caps as one decision of the queue reads them, with
    /// each cap's agents that have a turn in flight now: the turns the
    /// agents service holds, joined to the grouped intents' agents.
    ///
    /// # Errors
    ///
    /// The store's.
    pub(crate) async fn group_gate(&self) -> Result<GroupGate, IntentError> {
        let QueueGroups { groups, caps } = self.queue_groups().await?;
        let groups: HashMap<GroupId, QueueGroup> = groups.into_iter().map(|g| (g.id, g)).collect();
        let caps: HashMap<String, QueueCap> =
            caps.into_iter().map(|c| (c.name.clone(), c)).collect();
        let mut in_flight: HashMap<String, usize> = HashMap::new();
        if groups.values().any(|g| g.cap.is_some()) {
            let working = self.inner.agents.agents_with_turns();
            for (agent, group) in self.inner.store.grouped_agents().await? {
                let cap = groups.get(&group).and_then(|g| g.cap.clone());
                if let (Some(cap), true) = (cap, working.contains(&agent)) {
                    *in_flight.entry(cap).or_insert(0) += 1;
                }
            }
        }
        Ok(GroupGate {
            groups,
            caps,
            in_flight,
        })
    }
}
