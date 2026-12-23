//! What the tabs' area holds, read from its tree with no window: each group's tabs and the
//! tab it shows, and the tab shown in place of one that leaves a group. And the way back from
//! a saved arrangement: the saved tree pruned of what cannot come back, then made into a layout
//! for the area.

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::component::dock::{
    BasePanelView, DockLayout, PaneRef, PaneTree, PanelId, PanelInfo, PanelState,
};
use gpui_kit::{px, App, Axis, Pixels, Size};
use helmsmith_protocol::ids::{AgentId, TerminalId};
use helmsmith_protocol::terminal::TerminalKind;

use crate::model::CenterTab;

/// How far past its room a split's saved sizes may add up and still be kept: what measuring a
/// split in floating point leaves over.
const SIZES_SLACK: Pixels = px(1.);

/// What the tabs' area knows of the tab a feature registers: the name its panel saves itself
/// under, and how its agent is read back from what it saved.
#[derive(Clone, Copy)]
pub struct TabKindInfo {
    pub name: &'static str,
    pub agent_in: fn(&PanelInfo) -> Option<AgentId>,
}

/// What a saved terminal panel names: its agent, its slot, the terminal it had and what it
/// runs.
pub type SavedTerminal = (AgentId, u8, Option<TerminalId>, TerminalKind);

/// What the tabs' area knows of the terminal tab a feature registers.
#[derive(Clone, Copy)]
pub struct TerminalTabsInfo {
    /// The name its panels save themselves under.
    pub name: &'static str,
    /// The agent, the slot, the saved terminal and the kind a saved panel names.
    pub tab_in: fn(&PanelInfo) -> Option<SavedTerminal>,
}

/// The kinds of tab a saved arrangement brings back: the chats, and the terminals once a
/// feature registered them.
#[derive(Clone, Copy)]
pub(crate) struct SavedKinds<'a> {
    pub(crate) chat: &'a TabKindInfo,
    pub(crate) terminal: Option<&'a TerminalTabsInfo>,
}

/// A saved tab that comes back: the tab, and for a terminal the terminal it had and what it
/// runs (a shell for any other tab).
pub(crate) type SavedTab = (CenterTab, Option<TerminalId>, TerminalKind);

/// A saved arrangement, pruned to what can come back.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SavedNode {
    /// Groups side by side or stacked, with their saved sizes when each of them had one.
    Split {
        axis: Axis,
        children: Vec<SavedNode>,
        sizes: Option<Vec<Pixels>>,
    },
    /// A group of tabs, each with the terminal it had, and the tab it shows.
    Tabs { tabs: Vec<SavedTab>, shown: usize },
}

/// The saved tree `state` pruned to what can come back: a tab of a kind of `kinds` whose agent
/// is `present`, at the first place the tab is named, depth first. A group left
/// with no tab goes, as does a split left with none, and a split left with one is that one. A
/// group shows its saved tab when it is kept, else the nearest kept tab before it, else its
/// first.
pub(crate) fn prune_saved_in(
    kinds: SavedKinds<'_>,
    state: &PanelState,
    present: &dyn Fn(AgentId) -> bool,
) -> Option<SavedNode> {
    prune(kinds, state, present, &mut HashSet::new())
}

fn prune(
    kinds: SavedKinds<'_>,
    state: &PanelState,
    present: &dyn Fn(AgentId) -> bool,
    seen: &mut HashSet<CenterTab>,
) -> Option<SavedNode> {
    match &state.info {
        PanelInfo::Stack { sizes, .. } => {
            let axis = state.info.axis()?;
            prune_split(kinds, axis, &state.children, sizes, present, seen)
        }
        PanelInfo::Tabs { active_index } => {
            prune_group(kinds, &state.children, *active_index, present, seen)
        }
        // A tab where a group belongs is not what the tabs' area saves.
        PanelInfo::Panel(_) => None,
    }
}

fn prune_split(
    kinds: SavedKinds<'_>,
    axis: Axis,
    children: &[PanelState],
    sizes: &[Pixels],
    present: &dyn Fn(AgentId) -> bool,
    seen: &mut HashSet<CenterTab>,
) -> Option<SavedNode> {
    let mut kept = Vec::new();
    let mut kept_sizes = Vec::new();
    for (ix, child) in children.iter().enumerate() {
        if let Some(node) = prune(kinds, child, present, seen) {
            kept.push(node);
            // A size of 0 or less is the toolkit's "no size".
            kept_sizes.push(sizes.get(ix).copied().filter(|size| *size > Pixels::ZERO));
        }
    }
    if kept.len() < 2 {
        return kept.pop();
    }
    Some(SavedNode::Split {
        axis,
        children: kept,
        sizes: kept_sizes.into_iter().collect(),
    })
}

fn prune_group(
    kinds: SavedKinds<'_>,
    children: &[PanelState],
    active: usize,
    present: &dyn Fn(AgentId) -> bool,
    seen: &mut HashSet<CenterTab>,
) -> Option<SavedNode> {
    let mut tabs = Vec::new();
    let mut shown = 0;
    for (ix, child) in children.iter().enumerate() {
        let Some(tab) = kept_tab(kinds, child, present, seen) else {
            continue;
        };
        if ix <= active {
            shown = tabs.len();
        }
        tabs.push(tab);
    }
    (!tabs.is_empty()).then_some(SavedNode::Tabs { tabs, shown })
}

/// The saved tab `leaf`, when it comes back. Its kind is told by its name alone; its agent
/// (and a terminal's slot and terminal) is then read as that kind saves it.
fn kept_tab(
    kinds: SavedKinds<'_>,
    leaf: &PanelState,
    present: &dyn Fn(AgentId) -> bool,
    seen: &mut HashSet<CenterTab>,
) -> Option<SavedTab> {
    let (tab, terminal, kind) = if leaf.panel_name == kinds.chat.name {
        let agent = (kinds.chat.agent_in)(&leaf.info)?;
        (CenterTab::Chat(agent), None, TerminalKind::Shell)
    } else {
        let info = kinds.terminal.filter(|info| leaf.panel_name == info.name)?;
        let (agent, slot, terminal, kind) = (info.tab_in)(&leaf.info)?;
        (CenterTab::Terminal { agent, slot }, terminal, kind)
    };
    (present(tab.agent()) && seen.insert(tab)).then_some((tab, terminal, kind))
}

/// The layout for the area of `node`, each tab's panel made by `make`: `fitted` to `extent`,
/// so a split keeps its sizes only while they fit its room.
pub(crate) fn layout_of(
    node: &SavedNode,
    extent: Size<Pixels>,
    make: &mut dyn FnMut(CenterTab) -> Arc<dyn BasePanelView>,
    cx: &App,
) -> DockLayout {
    build(&fitted(node, extent), make, cx)
}

/// The layout of `node`, its sizes as they are.
fn build(
    node: &SavedNode,
    make: &mut dyn FnMut(CenterTab) -> Arc<dyn BasePanelView>,
    cx: &App,
) -> DockLayout {
    match node {
        SavedNode::Split {
            axis,
            children,
            sizes,
        } => {
            let mut split = match axis {
                Axis::Horizontal => DockLayout::h_split(),
                Axis::Vertical => DockLayout::v_split(),
            };
            for (ix, child) in children.iter().enumerate() {
                let size = sizes.as_ref().and_then(|sizes| sizes.get(ix).copied());
                split = split.child(build(child, make, cx), size);
            }
            split
        }
        SavedNode::Tabs { tabs, shown } => {
            let mut group = DockLayout::tabs();
            for (tab, _, _) in tabs {
                group = group.panel_view(make(*tab), cx);
            }
            group.active_index(*shown)
        }
    }
}

/// `node` in `extent`: a split keeps its sizes while their sum fits its room along its axis
/// (else its children share the room equally), and each child has its share of the room, its
/// size or an equal part, along that axis.
fn fitted(node: &SavedNode, extent: Size<Pixels>) -> SavedNode {
    let SavedNode::Split {
        axis,
        children,
        sizes,
    } = node
    else {
        return node.clone();
    };
    let room = match axis {
        Axis::Horizontal => extent.width,
        Axis::Vertical => extent.height,
    };
    let sizes = fitting_sizes(sizes.as_deref(), room).map(<[Pixels]>::to_vec);
    let equal = px(f32::from(room) / children.len().max(1) as f32);
    let children = children
        .iter()
        .enumerate()
        .map(|(ix, child)| {
            let share = sizes
                .as_ref()
                .and_then(|sizes| sizes.get(ix).copied())
                .unwrap_or(equal);
            let extent = match axis {
                Axis::Horizontal => Size::new(share, extent.height),
                Axis::Vertical => Size::new(extent.width, share),
            };
            fitted(child, extent)
        })
        .collect();
    SavedNode::Split {
        axis: *axis,
        children,
        sizes,
    }
}

/// `sizes` while their sum fits `room`; `None` when it is wider.
fn fitting_sizes(sizes: Option<&[Pixels]>, room: Pixels) -> Option<&[Pixels]> {
    sizes.filter(|sizes| {
        let sum: f32 = sizes.iter().map(|size| f32::from(*size)).sum();
        sum <= f32::from(room + SIZES_SLACK)
    })
}

/// `node`'s tabs as its strips show them, depth first, each with the terminal it had: the
/// order to open them in, so the model's list of open tabs is in the order they are drawn.
pub(crate) fn saved_tabs(node: &SavedNode) -> Vec<SavedTab> {
    let mut groups = Vec::new();
    groups_of(node, &mut groups);
    groups
        .iter()
        .flat_map(|(tabs, _)| tabs.iter().copied())
        .collect()
}

/// The tab the first group of `node` shows, depth first: the active one.
pub(crate) fn first_shown(node: &SavedNode) -> Option<CenterTab> {
    let mut groups = Vec::new();
    groups_of(node, &mut groups);
    let (tabs, shown) = groups.first()?;
    tabs.get(*shown).map(|(tab, _, _)| *tab)
}

/// The groups of `node`, depth first: each one's tabs and shown index.
fn groups_of<'a>(node: &'a SavedNode, out: &mut Vec<(&'a [SavedTab], usize)>) {
    match node {
        SavedNode::Split { children, .. } => {
            for child in children {
                groups_of(child, out);
            }
        }
        SavedNode::Tabs { tabs, shown } => out.push((tabs, *shown)),
    }
}

/// The number of groups of `node`.
pub(crate) fn group_count(node: &SavedNode) -> usize {
    let mut groups = Vec::new();
    groups_of(node, &mut groups);
    groups.len()
}

/// The number of tabs `state` saved, whatever their kind.
pub(crate) fn saved_tab_count(state: &PanelState) -> usize {
    match state.info {
        PanelInfo::Panel(_) => 1,
        PanelInfo::Stack { .. } | PanelInfo::Tabs { .. } => {
            state.children.iter().map(saved_tab_count).sum()
        }
    }
}

/// One group of tabs: the node the area knows it by, its tabs in order and the tab it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupTabs {
    pub(crate) node: u64,
    pub(crate) tabs: Vec<CenterTab>,
    pub(crate) shown: Option<CenterTab>,
}

impl GroupTabs {
    /// The node the area knows the group by.
    pub(crate) fn node(&self) -> u64 {
        self.node
    }

    /// The group's tabs, in order.
    pub(crate) fn tabs(&self) -> &[CenterTab] {
        &self.tabs
    }

    /// The tab the group shows.
    pub(crate) fn shown(&self) -> Option<CenterTab> {
        self.shown
    }
}

/// The groups of `tree`, depth first (the left-most first), each panel named by the agent
/// `agent_of` gives it. A panel with no tab is left out.
pub(crate) fn arrangement_of(
    tree: &PaneTree,
    agent_of: &dyn Fn(PanelId) -> Option<CenterTab>,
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
    tabs: &[CenterTab],
    left: CenterTab,
    still: &[CenterTab],
) -> Option<CenterTab> {
    let at = tabs.iter().position(|tab| *tab == left)?;
    tabs[..at]
        .iter()
        .rev()
        .find(|tab| still.contains(tab))
        .copied()
}

/// What a drop settles: the tab its source group shows in place of the dropped one, when the
/// app must choose it, and the tab made active.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DropSettle {
    pub(crate) show: Option<CenterTab>,
    pub(crate) active: CenterTab,
}

impl DropSettle {
    /// The tab the source group shows in place of the dropped one, when the app must choose
    /// it.
    pub(crate) fn shown_in_source(&self) -> Option<CenterTab> {
        self.show
    }

    /// The tab made active.
    pub(crate) fn active(&self) -> CenterTab {
        self.active
    }
}

/// What a drop of `moved`'s tab settles, from the groups `before` and `after` it. Nothing when
/// the tab kept its group's other tabs and its place among them. Otherwise its agent becomes
/// the active one; and when it was the tab its group showed, and the group's other tabs are
/// still together in one group without it, that group shows the nearest of them before it (else
/// its first), unless it shows that tab already.
pub(crate) fn settle_drop(
    before: &[GroupTabs],
    after: &[GroupTabs],
    moved: CenterTab,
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
fn group_of(groups: &[GroupTabs], agent: CenterTab) -> Option<&GroupTabs> {
    groups.iter().find(|group| group.tabs.contains(&agent))
}

/// The tabs of `group` other than `agent`'s, in order.
fn others(group: &GroupTabs, agent: CenterTab) -> Vec<CenterTab> {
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
fn shown_in_place(source: &GroupTabs, after: &[GroupTabs], moved: CenterTab) -> Option<CenterTab> {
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
    use helmsmith_protocol::ids::AgentId;

    use crate::model::CenterTab;

    use super::{nearest_before, settle_drop, DropSettle, GroupTabs};

    #[test]
    fn the_tab_before_is_the_nearest_one_still_there() {
        let [a, b, c, d] = [(); 4].map(|()| CenterTab::Chat(AgentId::new()));
        assert_eq!(nearest_before(&[a, b, c, d], c, &[a, d]), Some(a));
    }

    #[test]
    fn the_first_tab_has_none_before_it() {
        let [a, b] = [(); 2].map(|()| CenterTab::Chat(AgentId::new()));
        assert_eq!(nearest_before(&[a, b], a, &[b]), None);
    }

    /// The group `node` of `tabs`, showing `shown`. Nodes are arbitrary: the toolkit can
    /// renumber groups, so a drop is settled by tabs alone.
    fn group(node: u64, tabs: &[CenterTab], shown: CenterTab) -> GroupTabs {
        GroupTabs {
            node,
            tabs: tabs.to_vec(),
            shown: Some(shown),
        }
    }

    #[test]
    fn a_shown_tab_dropped_elsewhere_leaves_its_source_showing_the_tab_before() {
        let [m, v, a, c] = [(); 4].map(|()| CenterTab::Chat(AgentId::new()));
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
        let [m, v] = [(); 2].map(|()| CenterTab::Chat(AgentId::new()));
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
        let [m, v, c] = [(); 3].map(|()| CenterTab::Chat(AgentId::new()));
        let before = [group(1, &[m, v], v), group(2, &[c], c)];
        assert_eq!(settle_drop(&before, &before, v), None);
    }

    #[test]
    fn a_hidden_tab_dropped_elsewhere_leaves_its_source_as_it_is() {
        let [m, v, c] = [(); 3].map(|()| CenterTab::Chat(AgentId::new()));
        let before = [group(1, &[m, v], m), group(2, &[c], c)];
        let after = [group(1, &[m], m), group(2, &[c, v], v)];
        let settled = DropSettle {
            show: None,
            active: v,
        };
        assert_eq!(settle_drop(&before, &after, v), Some(settled));
    }

    #[test]
    fn a_source_already_showing_the_tab_before_is_left_as_it_is() {
        let [m, v, c] = [(); 3].map(|()| CenterTab::Chat(AgentId::new()));
        let before = [group(1, &[m, v], v), group(2, &[c], c)];
        // The toolkit showed Mercury, the tab before Venus, by itself.
        let after = [group(1, &[m], m), group(2, &[c, v], v)];
        let settled = DropSettle {
            show: None,
            active: v,
        };
        assert_eq!(settle_drop(&before, &after, v), Some(settled));
    }

    #[test]
    fn the_first_tab_leaving_shows_the_new_first() {
        let [m, v, a] = [(); 3].map(|()| CenterTab::Chat(AgentId::new()));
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

#[cfg(test)]
mod saved_tests {
    use gpui_kit::component::dock::{PanelInfo, PanelState};
    use gpui_kit::{px, Axis, Pixels, Size};
    use helmsmith_protocol::ids::AgentId;
    use serde_json::{json, Value};

    use super::{
        first_shown, fitted, fitting_sizes, prune_saved_in, saved_tabs, SavedKinds, SavedNode,
        TabKindInfo, TerminalTabsInfo,
    };
    use crate::model::CenterTab;
    use helmsmith_protocol::ids::TerminalId;
    use helmsmith_protocol::terminal::TerminalKind;
    /// A stand-in tab kind, saved as the chats' tabs are: a panel named
    /// "Chat" whose info names its agent. The tab layout knows no feature,
    /// so its tests bring their own kind.
    const CHAT_NAME: &str = "Chat";

    /// The agent a stand-in tab's saved info names.
    fn chat_agent_in(info: &PanelInfo) -> Option<AgentId> {
        let PanelInfo::Panel(info) = info else {
            return None;
        };
        info.get("agent")?.as_str()?.parse().ok()
    }

    /// The saved tree pruned as the app prunes it, its tabs the chats'.
    fn prune_saved(state: &PanelState, present: &dyn Fn(AgentId) -> bool) -> Option<SavedNode> {
        let chat = TabKindInfo {
            name: CHAT_NAME,
            agent_in: chat_agent_in,
        };
        let kinds = SavedKinds {
            chat: &chat,
            terminal: None,
        };
        prune_saved_in(kinds, state, present)
    }

    fn leaf(name: &str, info: Value) -> PanelState {
        let mut state = PanelState::new(name);
        state.info = PanelInfo::panel(info);
        state
    }

    /// A chat tab as the chat panel saves it.
    fn chat(agent: AgentId) -> PanelState {
        leaf(CHAT_NAME, json!({ "agent": agent.to_string() }))
    }

    /// A saved group of `children`, showing tab `active`.
    fn tabs(children: Vec<PanelState>, active: usize) -> PanelState {
        PanelState {
            panel_name: "TabPanel".into(),
            children,
            info: PanelInfo::tabs(active),
        }
    }

    /// A saved split along `axis` of `children`, with `sizes`.
    fn split(axis: Axis, children: Vec<PanelState>, sizes: &[f32]) -> PanelState {
        PanelState {
            panel_name: "StackPanel".into(),
            children,
            info: PanelInfo::stack(sizes.iter().map(|size| px(*size)).collect(), axis),
        }
    }

    fn row(children: Vec<PanelState>, sizes: &[f32]) -> PanelState {
        split(Axis::Horizontal, children, sizes)
    }

    /// The group of the chats of `agents`, showing tab `shown`, as pruned.
    fn kept(agents: &[AgentId], shown: usize) -> SavedNode {
        SavedNode::Tabs {
            tabs: agents
                .iter()
                .map(|agent| (CenterTab::Chat(*agent), None, TerminalKind::Shell))
                .collect(),
            shown,
        }
    }

    fn sizes(sizes: &[f32]) -> Option<Vec<Pixels>> {
        Some(sizes.iter().map(|size| px(*size)).collect())
    }

    #[test]
    fn prune_drops_gone_agents_and_shows_the_tab_before() {
        let [m, v, a] = [(); 3].map(|()| AgentId::new());
        let saved = |active| row(vec![tabs(vec![chat(m), chat(v), chat(a)], active)], &[900.]);
        let all = |_: AgentId| true;
        let no_v = |agent: AgentId| agent != v;
        let no_m = |agent: AgentId| agent != m;
        // The shown tab is kept: it stays shown, at its new place.
        assert_eq!(prune_saved(&saved(2), &no_v), Some(kept(&[m, a], 1)));
        // The shown tab is gone: the tab before it is shown.
        assert_eq!(prune_saved(&saved(1), &no_v), Some(kept(&[m, a], 0)));
        // The first tab, shown, is gone: nothing is before it, so the first kept.
        assert_eq!(prune_saved(&saved(0), &no_m), Some(kept(&[v, a], 0)));
        // A shown index past the end shows the last tab.
        assert_eq!(prune_saved(&saved(7), &all), Some(kept(&[m, v, a], 2)));
        // Nobody left: nothing to restore.
        assert_eq!(prune_saved(&saved(0), &|_| false), None);
    }

    #[test]
    fn prune_keeps_the_first_place_of_an_agent_named_twice() {
        let [m, v] = [(); 2].map(|()| AgentId::new());
        let saved = row(
            vec![tabs(vec![chat(m)], 0), tabs(vec![chat(m), chat(v)], 1)],
            &[300., 600.],
        );
        let pruned = SavedNode::Split {
            axis: Axis::Horizontal,
            children: vec![kept(&[m], 0), kept(&[v], 0)],
            sizes: sizes(&[300., 600.]),
        };
        assert_eq!(prune_saved(&saved, &|_| true), Some(pruned));
        // Twice in one group: its first place.
        let saved = row(vec![tabs(vec![chat(v), chat(m), chat(v)], 2)], &[900.]);
        assert_eq!(prune_saved(&saved, &|_| true), Some(kept(&[v, m], 1)));
    }

    #[test]
    fn prune_drops_empty_groups_and_collapses_a_one_child_split() {
        let [m, v, gone] = [(); 3].map(|()| AgentId::new());
        let present = |agent: AgentId| agent != gone;
        let saved = row(
            vec![tabs(vec![chat(gone)], 0), tabs(vec![chat(m), chat(v)], 1)],
            &[300., 600.],
        );
        assert_eq!(prune_saved(&saved, &present), Some(kept(&[m, v], 1)));
        // A stacked split left with one group becomes that group, in its parent's place.
        let column = split(
            Axis::Vertical,
            vec![tabs(vec![chat(v)], 0), tabs(vec![chat(gone)], 0)],
            &[200., 200.],
        );
        let saved = row(vec![tabs(vec![chat(m)], 0), column], &[300., 600.]);
        let pruned = SavedNode::Split {
            axis: Axis::Horizontal,
            children: vec![kept(&[m], 0), kept(&[v], 0)],
            sizes: sizes(&[300., 600.]),
        };
        assert_eq!(prune_saved(&saved, &present), Some(pruned));
        // A split with no group left is dropped.
        let saved = row(vec![tabs(vec![chat(gone)], 0)], &[900.]);
        assert_eq!(prune_saved(&saved, &present), None);
    }

    #[test]
    fn prune_reads_nothing_from_a_panel_of_another_kind() {
        let [m, v] = [(); 2].map(|()| AgentId::new());
        let terminal = leaf("Terminal", json!({ "agent": m.to_string() }));
        let saved = row(vec![tabs(vec![terminal.clone(), chat(v)], 1)], &[900.]);
        assert_eq!(prune_saved(&saved, &|_| true), Some(kept(&[v], 0)));
        let saved = row(vec![tabs(vec![terminal], 0)], &[900.]);
        assert_eq!(prune_saved(&saved, &|_| true), None);
    }

    #[test]
    fn prune_drops_sizes_unless_every_child_has_one() {
        let [m, v, a] = [(); 3].map(|()| AgentId::new());
        let groups = || {
            vec![
                tabs(vec![chat(m)], 0),
                tabs(vec![chat(v)], 0),
                tabs(vec![chat(a)], 0),
            ]
        };
        let pruned = |kept_sizes: Option<Vec<Pixels>>, agents: &[AgentId]| SavedNode::Split {
            axis: Axis::Horizontal,
            children: agents.iter().map(|agent| kept(&[*agent], 0)).collect(),
            sizes: kept_sizes,
        };
        let all = |_: AgentId| true;
        // A size of 0 is the toolkit's "no size".
        let saved = row(groups(), &[300., 0., 600.]);
        assert_eq!(prune_saved(&saved, &all), Some(pruned(None, &[m, v, a])));
        // Fewer sizes than children.
        let saved = row(groups(), &[300., 600.]);
        assert_eq!(prune_saved(&saved, &all), Some(pruned(None, &[m, v, a])));
        // The sizes of the children kept, when each of them had one.
        let saved = row(groups(), &[300., 0., 600.]);
        let no_v = |agent: AgentId| agent != v;
        let expected = pruned(sizes(&[300., 600.]), &[m, a]);
        assert_eq!(prune_saved(&saved, &no_v), Some(expected));
    }

    #[test]
    fn layout_of_drops_sizes_wider_than_the_extent() {
        let room = px(1200.);
        let wide = [px(3000.), px(3000.)];
        assert_eq!(fitting_sizes(Some(&wide), room), None);
        let fit = [px(400.), px(800.)];
        assert_eq!(fitting_sizes(Some(&fit), room), Some(&fit[..]));
        // A sum a rounding over the room, as a split measured in it saves, still fits.
        let measured = [px(400.000_06), px(800.000_1)];
        assert_eq!(fitting_sizes(Some(&measured), room), Some(&measured[..]));
        assert_eq!(fitting_sizes(None, room), None);
    }

    /// A split of `children` along `axis`, with `sizes`.
    fn node(axis: Axis, children: Vec<SavedNode>, sizes: Option<Vec<Pixels>>) -> SavedNode {
        SavedNode::Split {
            axis,
            children,
            sizes,
        }
    }

    /// The sizes the split `node` keeps.
    fn sizes_of(node: &SavedNode) -> Option<Vec<Pixels>> {
        match node {
            SavedNode::Split { sizes, .. } => sizes.clone(),
            SavedNode::Tabs { .. } => None,
        }
    }

    /// The child `ix` of the split `node`.
    fn child(node: &SavedNode, ix: usize) -> &SavedNode {
        match node {
            SavedNode::Split { children, .. } => &children[ix],
            SavedNode::Tabs { .. } => panic!("a group has no children"),
        }
    }

    #[test]
    fn a_split_keeps_its_sizes_only_while_they_fit_its_own_room() {
        let [a, b, c, d] = [(); 4].map(|()| AgentId::new());
        let area = Size::new(px(1200.), px(500.));
        let groups = || vec![kept(&[a], 0), kept(&[b], 0)];
        // Wider than the area: equal shares.
        let wide = node(Axis::Horizontal, groups(), sizes(&[3000., 1000.]));
        assert_eq!(sizes_of(&fitted(&wide, area)), None);
        // Taller than the area, though not wider: a column is held to the height.
        let tall = node(Axis::Vertical, groups(), sizes(&[300., 300.]));
        assert_eq!(sizes_of(&fitted(&tall, area)), None);
        let column = node(Axis::Vertical, groups(), sizes(&[200., 300.]));
        assert_eq!(sizes_of(&fitted(&column, area)), sizes(&[200., 300.]));
        // H([a] 400 | V([b] / H([c] | [d]))): the inner row has the column's 800 px, not the
        // area's 1200, so its 500 + 500 does not fit.
        let inner = node(
            Axis::Horizontal,
            vec![kept(&[c], 0), kept(&[d], 0)],
            sizes(&[500., 500.]),
        );
        let column = node(Axis::Vertical, vec![kept(&[b], 0), inner], None);
        let outer = node(
            Axis::Horizontal,
            vec![kept(&[a], 0), column],
            sizes(&[400., 800.]),
        );
        let fit = fitted(&outer, area);
        assert_eq!(sizes_of(&fit), sizes(&[400., 800.]));
        assert_eq!(sizes_of(child(child(&fit, 1), 1)), None);
        // With the outer row's sizes dropped, the column has an equal part of the area, 600 px,
        // where the inner row's 350 + 340 does not fit; 250 + 340 does.
        let nested = |inner_sizes: &[f32]| {
            let inner = node(
                Axis::Horizontal,
                vec![kept(&[c], 0), kept(&[d], 0)],
                sizes(inner_sizes),
            );
            let column = node(Axis::Vertical, vec![kept(&[b], 0), inner], None);
            let outer = node(
                Axis::Horizontal,
                vec![kept(&[a], 0), column],
                sizes(&[900., 900.]),
            );
            fitted(&outer, area)
        };
        assert_eq!(sizes_of(&nested(&[350., 340.])), None);
        assert_eq!(sizes_of(child(child(&nested(&[350., 340.]), 1), 1)), None);
        let fit = nested(&[250., 340.]);
        assert_eq!(sizes_of(child(child(&fit, 1), 1)), sizes(&[250., 340.]));
    }

    /// A stand-in terminal kind, saved as `{"agent", "slot", "terminal"}`.
    const TERMINAL_NAME: &str = "Terminal";

    fn terminal_tab_in(info: &PanelInfo) -> Option<super::SavedTerminal> {
        let PanelInfo::Panel(info) = info else {
            return None;
        };
        let agent = info.get("agent")?.as_str()?.parse().ok()?;
        let slot = u8::try_from(info.get("slot")?.as_u64()?).ok()?;
        let terminal = info.get("terminal").and_then(|t| t.as_str()?.parse().ok());
        let kind = match info.get("kind").and_then(|k| k.as_str()) {
            Some("sidekick") => TerminalKind::Sidekick,
            _ => TerminalKind::Shell,
        };
        Some((agent, slot, terminal, kind))
    }

    fn terminal(agent: AgentId, slot: u8, id: TerminalId) -> PanelState {
        leaf(
            TERMINAL_NAME,
            json!({ "agent": agent.to_string(), "slot": slot, "terminal": id.to_string() }),
        )
    }

    #[test]
    fn prune_keeps_a_terminal_with_its_saved_terminal_once_terminals_are_known() {
        let (a, b) = (AgentId::new(), AgentId::new());
        let (one, two) = (TerminalId::new(), TerminalId::new());
        let state = tabs(
            vec![
                chat(a),
                terminal(a, 0, one),
                terminal(b, 1, two),
                terminal(a, 0, two),
            ],
            1,
        );
        let chat_kind = TabKindInfo {
            name: CHAT_NAME,
            agent_in: chat_agent_in,
        };
        let terminal_kind = TerminalTabsInfo {
            name: TERMINAL_NAME,
            tab_in: terminal_tab_in,
        };
        let kinds = SavedKinds {
            chat: &chat_kind,
            terminal: Some(&terminal_kind),
        };
        let node = prune_saved_in(kinds, &state, &|agent| agent == a);
        let expected = SavedNode::Tabs {
            tabs: vec![
                (CenterTab::Chat(a), None, TerminalKind::Shell),
                (
                    CenterTab::Terminal { agent: a, slot: 0 },
                    Some(one),
                    TerminalKind::Shell,
                ),
            ],
            shown: 1,
        };
        assert_eq!(node, Some(expected), "b is absent; a's slot 0 is kept once");
        // With no terminal kind registered, only the chat comes back.
        assert_eq!(
            prune_saved(&state, &|agent| agent == a),
            Some(kept(&[a], 0))
        );
    }

    #[test]
    fn tabs_open_as_the_strips_show_them_and_the_first_groups_shown_tab_is_active() {
        let [a, b, c, d, e] = [(); 5].map(|()| AgentId::new());
        // H(V([a, b*] / [c*]) | [d*, e])
        let column = SavedNode::Split {
            axis: Axis::Vertical,
            children: vec![kept(&[a, b], 1), kept(&[c], 0)],
            sizes: None,
        };
        let node = SavedNode::Split {
            axis: Axis::Horizontal,
            children: vec![column, kept(&[d, e], 0)],
            sizes: None,
        };
        let chats = |agents: &[AgentId]| -> Vec<(CenterTab, Option<_>, TerminalKind)> {
            agents
                .iter()
                .map(|agent| (CenterTab::Chat(*agent), None, TerminalKind::Shell))
                .collect()
        };
        assert_eq!(saved_tabs(&node), chats(&[a, b, c, d, e]));
        assert_eq!(first_shown(&node), Some(CenterTab::Chat(b)));
        assert_eq!(saved_tabs(&kept(&[a, b], 0)), chats(&[a, b]));
        assert_eq!(first_shown(&kept(&[a, b], 0)), Some(CenterTab::Chat(a)));
    }
}
