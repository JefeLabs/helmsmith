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

/// What a drop settles: the tab its source group shows in place of the dropped one, when the
/// app must choose it, and the agent made active.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DropSettle {
    pub(crate) show: Option<AgentId>,
    pub(crate) active: AgentId,
}

/// What a drop of `moved`'s tab settles, from the groups `before` and `after` it. Nothing when
/// the tab kept its group's other tabs and its place among them. Otherwise its agent becomes
/// the active one; and when it was the tab its group showed, and the group's other tabs are
/// still together in one group without it, that group shows the nearest of them before it (else
/// its first), unless it shows that tab already.
pub(crate) fn settle_drop(
    before: &[GroupTabs],
    after: &[GroupTabs],
    moved: AgentId,
) -> Option<DropSettle> {
    let source = group_of(before, moved)?;
    let target = group_of(after, moved)?;
    let place = |group: &GroupTabs| group.tabs.iter().position(|tab| *tab == moved);
    if others(source, moved) == others(target, moved) && place(source) == place(target) {
        return None;
    }
    let show = if source.shown == Some(moved) {
        shown_in_place(source, after, moved)
    } else {
        None
    };
    Some(DropSettle {
        show,
        active: moved,
    })
}

/// The group of `groups` that holds `agent`'s tab.
fn group_of(groups: &[GroupTabs], agent: AgentId) -> Option<&GroupTabs> {
    groups.iter().find(|group| group.tabs.contains(&agent))
}

/// The tabs of `group` other than `agent`'s, in order.
fn others(group: &GroupTabs, agent: AgentId) -> Vec<AgentId> {
    group
        .tabs
        .iter()
        .filter(|tab| **tab != agent)
        .copied()
        .collect()
}

/// The tab to show in place of `moved`, the tab `source` showed, among `source`'s other tabs
/// once they are together in one group of `after` without it: `None` when they are not, or
/// when that group shows the tab already.
fn shown_in_place(source: &GroupTabs, after: &[GroupTabs], moved: AgentId) -> Option<AgentId> {
    let rest = others(source, moved);
    let group = group_of(after, *rest.first()?)?;
    if group.tabs.contains(&moved) || !rest.iter().all(|tab| group.tabs.contains(tab)) {
        return None;
    }
    let picked =
        nearest_before(&source.tabs, moved, &group.tabs).or(group.tabs.first().copied())?;
    (group.shown != Some(picked)).then_some(picked)
}

#[cfg(test)]
mod tests {
    use smithagents_core::ids::AgentId;

    use super::{nearest_before, settle_drop, DropSettle, GroupTabs};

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

    /// The group `node` of `tabs`, showing `shown`. Nodes are arbitrary: the toolkit can
    /// renumber groups, so a drop is settled by tabs alone.
    fn group(node: u64, tabs: &[AgentId], shown: AgentId) -> GroupTabs {
        GroupTabs {
            node,
            tabs: tabs.to_vec(),
            shown: Some(shown),
        }
    }

    #[test]
    fn a_shown_tab_dropped_elsewhere_leaves_its_source_showing_the_tab_before() {
        let [m, v, a, c] = [(); 4].map(|()| AgentId::new());
        let before = [group(1, &[m, v, a], v), group(2, &[c], c)];
        let after = [group(5, &[m, a], a), group(6, &[c, v], v)];
        let settled = DropSettle {
            show: Some(m),
            active: v,
        };
        assert_eq!(settle_drop(&before, &after, v), Some(settled));
    }

    #[test]
    fn a_reorder_in_its_own_group_settles_only_the_active() {
        let [m, v] = [(); 2].map(|()| AgentId::new());
        let before = [group(1, &[m, v], m)];
        let after = [group(1, &[v, m], m)];
        let settled = DropSettle {
            show: None,
            active: m,
        };
        assert_eq!(settle_drop(&before, &after, m), Some(settled));
    }

    #[test]
    fn a_tab_that_did_not_move_settles_nothing() {
        let [m, v, c] = [(); 3].map(|()| AgentId::new());
        let before = [group(1, &[m, v], v), group(2, &[c], c)];
        assert_eq!(settle_drop(&before, &before, v), None);
    }

    #[test]
    fn a_hidden_tab_dropped_elsewhere_leaves_its_source_as_it_is() {
        let [m, v, c] = [(); 3].map(|()| AgentId::new());
        let before = [group(1, &[m, v], m), group(2, &[c], c)];
        let after = [group(1, &[m], m), group(2, &[c, v], v)];
        let settled = DropSettle {
            show: None,
            active: v,
        };
        assert_eq!(settle_drop(&before, &after, v), Some(settled));
    }

    #[test]
    fn the_first_tab_leaving_shows_the_new_first() {
        let [m, v, a] = [(); 3].map(|()| AgentId::new());
        let before = [group(1, &[m, v, a], m)];
        // The toolkit left the tab after the one that left shown.
        let after = [group(1, &[v, a], a), group(2, &[m], m)];
        let settled = DropSettle {
            show: Some(v),
            active: m,
        };
        assert_eq!(settle_drop(&before, &after, m), Some(settled));
    }
}
