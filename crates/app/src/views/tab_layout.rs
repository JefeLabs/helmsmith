//! What the tabs' area holds, read from its tree with no window: each group's tabs and the
//! tab it shows, and the tab shown in place of one that leaves a group.

use gpui_kit::component::dock::{PaneRef, PaneTree, PanelId};
use smithagents_core::ids::AgentId;

/// One group of tabs: the node the area knows it by, its tabs in order and the tab it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupTabs {
    pub(crate) node: u64,
    pub(crate) tabs: Vec<AgentId>,
    pub(crate) shown: Option<AgentId>,
}

/// The groups of `tree`, depth first (the left-most first), each panel named by the agent
/// `agent_of` gives it. A panel with no agent is left out.
pub(crate) fn arrangement_of(
    tree: &PaneTree,
    agent_of: &dyn Fn(PanelId) -> Option<AgentId>,
) -> Vec<GroupTabs> {
    let mut groups = Vec::new();
    tree.root().walk(&mut |node| {
        if let PaneRef::Tabs { panels, active_ix } = node.kind() {
            groups.push(GroupTabs {
                node: node.id().as_u64(),
                tabs: panels.iter().filter_map(|panel| agent_of(*panel)).collect(),
                shown: panels.get(active_ix).and_then(|panel| agent_of(*panel)),
            });
        }
    });
    groups
}

/// The tab shown in place of `left` once it has left `tabs` (a group's tabs, in order): the
/// nearest tab before it that is `still` there, or `None` when no tab before it is.
pub(crate) fn nearest_before(
    tabs: &[AgentId],
    left: AgentId,
    still: &[AgentId],
) -> Option<AgentId> {
    let at = tabs.iter().position(|tab| *tab == left)?;
    tabs[..at]
        .iter()
        .rev()
        .find(|tab| still.contains(tab))
        .copied()
}

#[cfg(test)]
mod tests {
    use smithagents_core::ids::AgentId;

    use super::nearest_before;

    #[test]
    fn the_tab_before_is_the_nearest_one_still_there() {
        let [a, b, c, d] = [(); 4].map(|()| AgentId::new());
        assert_eq!(nearest_before(&[a, b, c, d], c, &[a, d]), Some(a));
    }

    #[test]
    fn the_first_tab_has_none_before_it() {
        let [a, b] = [(); 2].map(|()| AgentId::new());
        assert_eq!(nearest_before(&[a, b], a, &[b]), None);
    }
}
