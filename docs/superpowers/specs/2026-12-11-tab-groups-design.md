# Arranging tabs: groups in the center, and the agents list's order

The owner's requests, answers and the coordinator's calls are decisions 304 and 305 (with their additions) in
`.superpowers/roadmap/decisions.md`. The trial behind this design is `.superpowers/roadmap/tab-groups-spike.md`
(branch `spike/tab-groups`, throwaway; its 17 headless tests are the evidence cited below).

## Why

The owner wants to work with several agents at once: see two chats side by side, later a chat beside its terminal
or its browser, and keep the agents and tabs in the order they choose. In the owner's words: "drag order or the
agents list and the tabs"; "a button that allow to split chat pane so a chat can be present side by side"; "caht or
any tab can be placed side by side with another set of tabs"; "this icon button should be on the right of tabs";
"the side panel should not be affected by this splitting of center pane"; "i want the center to only be splitable".

## What the person sees

```
┌ Agents ──┐┌ ◧ Mercury │ Venus          ⫿ ┐┌ Mars │ Ceres          ⫿ ┐
│ ▌● Merc  ││                              ││                         │
│ ▌● Mars  ││  Mercury's chat              ││  Mars's chat            │
│ ▌○ Venus ││                              ││                         │
│ ▌○ Ceres │├ Terminal·Mercury           ⫿ ┤│                         │
│          ││  (stacked below, part 2)     ││                         │
└──────────┘└──────────────────────────────┘└─────────────────────────┘
```

**Groups.** The center holds one or more groups of tabs. Each group has its own strip and shows one of its tabs.
- **The split button** (`⫿`) is pinned at the right end of every strip and stays visible when the tabs overflow. It
  moves the group's shown tab into a new group to its right, which takes half the group's width. It is disabled on a
  group of one tab, with the hover text `Open a second tab to split`; otherwise its hover text is `Split right`.
- **A narrow group** never hides a tab out of reach. Its strip is clipped to the group (a press inside one group's
  strip never reaches a neighbour's tab), scrolls sideways, and keeps its shown tab scrolled into view. While its tabs
  do not all fit, a list button (`⌄`) sits just left of the split button; it lists every tab of the group by title,
  and picking one shows it.
- **Dragging a tab** onto another tab or the empty end of a strip reorders it or moves it to that group; onto any
  edge of a group's content it starts a new group there: left or right side by side, top or bottom stacked (the
  owner chose to allow stacking). A group left empty closes.
- **Each tab** shows its agent's colour as a 2 px top border, full on the shown tab of each group and faded on the
  others, then its title and a close button. Today's dot goes. A close never asks, as today (only closing an agent asks).
- **The agents toggle** (`◧`) sits at the left of the left-most group's strip only. With no tab open there is no
  group: the center draws the toggle and today's empty hint itself.
- **One place only.** An agent's chat is in one group at a time. Opening an agent whose chat is open shows that tab.
  Opening a new one puts it in the group the person last used, as its shown tab, and leaves the other groups' shown
  tabs as they were.
- **After a tab leaves a group** (by the split button, a drag or a close), the group shows the tab that was before it,
  as today's strip does after a close. (The toolkit itself leaves the tab after it shown, so every departure is
  followed by the app selecting the tab before.)
- **The group the person last used** is the one whose strip they last acted on (a tab click, an open, a drop, a
  split) or whose chat they last clicked into (its transcript or its composer). New tabs open there and ⌘W closes its
  shown tab, so ⌘W closes the chat being typed in.
- **Which agent is "the active one"** (for the agent bar's actions, the rail's agent tools, and the agents list's
  selection): the shown tab of the group the person last used.

**The side panels are untouched.** The left agents pane, the right dock and the bottom pane keep their places,
sizes, open states and contents whatever the center does. Nothing dropped from the center lands in them, nothing in
them can be dragged out, no drop marker shows over them, and only the center ever splits.

**The agents list's order.** A row (or a compact marker) is dragged to a new place; a line shows where it will land.
The focused row also moves with `⌥↑` and `⌥↓` (Alt on other systems). New agents join at the bottom, as today; a
closed agent leaves the order. The compact strip shows the same order.

**Kept across restarts.** The groups, their tabs, each group's shown tab, the groups' sizes and the agents list's
order come back when the app opens again or the person switches back to the runtime. An agent that is gone is left
out; the tab before it is shown in its place.

## How it is built

The trial's shape, proven:
- **The shell's `DockArea` stays exactly as it is:** locked, with `CenterPanel` in its center and the panes in its
  right dock, saved to `app-layout.json` as today.
- **`CenterPanel` becomes the connection banner over a second, unlocked `DockArea`**, the tabs' area, which uses its
  center only. A single unlocked area lets a chat drop into the right dock (trial, Q2); a drop filter on one area
  is the more fragile choice. The two areas never exchange a panel.
- **One panel per open tab.** In this part the only kind is the chat: `ChatPanel` wraps today's `ChatView` and its own
  agent bar, reads its own agent, owns its focus, is not zoomable, and saves `{"agent": "<uuid>"}` under the panel
  name `Chat`. Later kinds (terminal, browser, document; decision 305) are panels with their own names and saved
  fields, each naming its agent.
- **Our own `TabGroupRenderer`** (the toolkit's is not extendable) draws every strip, and draws its own tabs: the
  toolkit's `Tab` paints its borders after ours, so it cannot carry the top border, and a panel's title cannot reach
  the tab's edge (the trial measured both). The strip holds the agents toggle (left-most group only), the tabs (top
  border, title, close), the list button while the tabs overflow, and the split button. It wires the toolkit's own
  tab drags and drops (`drag_panel`, `drop_panel`).
- **The model keeps which tabs are open; the area keeps how they are arranged.** `OpenTab` of an open tab selects it;
  of a new one adds it to the last-used group, moves it there and restores the first group's shown tab; `CloseTab`
  removes the panel with `remove_panel`. Never `split_at` (it duplicates a panel) and never
  a group's own `close` (it refuses the last tab). Every way a tab closes, by button, shortcut or the agent closing,
  goes through the model first. All of an agent's tabs close when the agent closes.
- **Saving.** On the tabs' area's `LayoutChanged` (every edit, a tab click included), the shell saves after the same
  delay its own layout uses. The tabs' area's dump (agent ids, sizes, axes, shown indexes and panel names; never a panel id or a node id) goes
  into the Workspace's `app-state.json` as the shown runtime's `tab_layout`, and the agents list's order beside it as
  its `agent_order` (agent ids), where the file keeps that runtime's other keys: at the top for the Workspace's own
  runtime, under `runtimes.<runtime id>` for the others (`app_state.rs`'s `for_runtime`). One layout per runtime: a shell shows one runtime at a time, and
  a Workspace-level layout would be overwritten by saving another runtime's. Never a panel id or a node id: both
  change from run to run.
- **Restoring** happens at the shell's first snapshot from the daemon, and nothing is saved before it. It walks the saved tree into a `DockLayout` with the app's own code (about 40 lines in the trial),
  asking the app's own table of builders, keyed by tab kind (`Chat` in this part; terminal, browser and document
  later), for each saved tab, and leaving out a tab whose agent is gone or whose kind has no builder. Not through the
  toolkit's panel registry: a registered builder cannot decline a gone agent, and the registry is global.
- **What moves out of `CenterPanel`:** the strip (now the renderer, once per group), the agent bar and the focus (now
  each panel's own; a press inside a chat, in its transcript or its composer, marks its group last used. A press, not
  a focus subscription: the toolkit moves focus by itself when a focused panel is removed, which would make the wrong
  tab active), the shown chat (each
  group's own).
- **The center rectangle** (the one the web engine's host is given) stays one per shell: the shown tab of the
  last-used group, or the whole tabs' area with no tab open. `TabManager` and the center host are unchanged; the host
  is still the placeholder, so nothing is drawn by it. A rectangle per tab comes with the first tab kind that draws
  over it.

## Texts

| Where | Text |
|---|---|
| Split button's hover | `Split right` |
| Split button's hover, disabled | `Open a second tab to split` |
| Split button's accessibility label | `Split right` |
| List button's hover and accessibility label | `All tabs in this group` |
| A tab's accessibility label | its title, as today |
| The empty center | today's hint, unchanged |

## Approaches

1. **The toolkit's tab groups in a second dock area (chosen by the owner: "A").** The toolkit already reorders,
   moves between groups, splits on an edge drop and closes empty groups, with its own tests.
2. Our own groups inside `CenterPanel`: a second docking system inside the first; rejected.
3. One unlocked dock area for the whole window: a chat can be dropped into the right dock; rejected (trial, Q2).
4. One area with a drop filter on the side panels: holds, but needs the shell's skin to branch per region and a guard
   on any future right-dock tab bar; rejected.

## Non-goals

Terminal, browser and document tabs (decision 305's parts 2 to 4; this part only makes room for them); dragging a
tab out into its own window; splitting the side panels; a layout shared between runtimes or computers.

## Constraints

- `gpui-kit` stays pinned at `=0.11.0`. The design leans on the toolkit's behaviour, not only its API: a move takes
  the panel out before inserting it, a panel the area does not hold is ignored, empty groups close themselves, the
  dump holds what the panels save. The trial's tests come into the branch as guards of exactly these.
- Never two drop listeners of one type on one element (gpui panics): the panels' content frames add none of their
  own; the toolkit adds both.
- No test launches the app or captures the screen; all tests draw in test windows. The tests that read the center's
  rectangle (`shell_ui.rs`, `tabs_ui.rs`, `status_bar.rs`, `text_scale.rs`) change with it.
- The app's log holds counts and codes only: never an agent's name, a path or a saved layout.

## Risks

- **Two sources of truth.** The model's open tabs and the area's tree must not drift. Every close goes through the
  model; a drag never closes a tab.
- **What headless tests cannot show:** the real look, smooth scrolling of an overflowing strip, cursor feedback
  during a drag, focus moving between the two areas. (The trial proved in the real shell, in a test window, that the
  side panels keep their bounds, states and dock tree through splits, stacking, 20 drops on them and closes, and that
  `app-layout.json` does not change.)
  The owner sees these in the launched build.

## Left to the builder

The faded border's exact opacity; the drop line's look in the agents list; the delay before a save (the shell's
own); how the restore walk is split into functions; where `ChatPanel` lives.
