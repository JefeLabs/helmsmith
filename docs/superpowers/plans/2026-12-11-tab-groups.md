# Tab Groups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The center holds groups of chat tabs that the person splits, drags, stacks and closes, and the arrangement and the agents list's order come back per runtime. The side panels are untouched.

**Architecture:** `CenterPanel` keeps the connection banner and holds a second, unlocked `DockArea` (the tabs' area), which uses its center only. Each open tab is a `ChatPanel`, and our own `TabGroupRenderer` draws every group's strip. The model (`WorkspaceAgentsState`) keeps which tabs are open and which agent is active. The tabs' area keeps the arrangement. `TabsArea` makes the area follow the model, and makes the model follow the area when the person drops, splits or clicks into a chat. The arrangement and the order are saved into `app-state.json` under the shown runtime's keys.

**Tech Stack:** Rust; gpui-kit `=0.11.0` (gpui-base dock, gpui-component, gpui-fast 0.1.19); serde_json; the app's test windows (`gpui_kit::test`).

**Spec:** `docs/superpowers/specs/2026-12-11-tab-groups-design.md`. Read it whole. Decisions 304 to 306 with their "Added to" paragraphs are in `.superpowers/roadmap/decisions.md`, the trial is `.superpowers/roadmap/tab-groups-spike.md`, and its tests are `.worktrees/spike-tab-groups/crates/app/tests/spike_tab_groups.rs` (throwaway; read it, never merge it).

## Global Constraints

- No test launches the app, captures the screen, opens a native dialog or posts a notification; the app's tests draw in test windows. Tests never run a real claude, agy, codex, gh, mise, docker, sbx, box, ssh or work.
- The app's log holds counts and codes only: never an agent's name, a path or a saved layout. No test or assertion message prints a real path, id or account detail.
- No migration (nothing in the daemon changes). gpui-kit stays pinned at =0.11.0. Clippy's workspace warning count stays 2936. TDD: each test is seen failing on its subject before the code.
- Texts exactly as the spec's Texts table. Guides and code comments name no decision, plan, task, branch or review item. Say Workspace, never "Space".
- Builders run cargo under `nice -n 10`.
- Never two drop listeners of one type on one element (gpui panics). Never `DockArea::split_at`. Never a group's own `close`.
- Clippy counts `unwrap`/`expect` in an integration test file's helpers. Only the bodies of `#[gpui_kit::test]` functions are exempt: the gate's clippy log flags `tests/shell_ui.rs:265`, `:539`, `:852` and `:1069`, all in helpers, and nothing in its test bodies. New helpers fail with `let … else { panic!("…") }`. Every new function, tests included, stays under 100 lines (`too_many_lines` is forced on).
- The clippy count is the gate's command, over the whole workspace, counting unique `file:line`:
  `nice -n 10 cargo clippy --workspace --all-targets --message-format=short -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap 2>&1 | awk -f ../../.superpowers/roadmap/clippy-count.awk`
  Run it from the worktree's root: the counter is in the main checkout's `.superpowers/roadmap/`. Every "Clippy" step below means this command.

## Review Focus

1. **A saved `tab_layout` that is junk, or that names one agent twice.** Expected: nothing breaks; junk restores nothing, and a twice-named agent comes back once, where it is first named. Test in Task 5: `a_junk_or_twice_naming_layout_restores_each_agent_once`.
2. **Saved sizes wider than the window** (saved on a larger screen). Expected: every restored group is visible and has some width. Test in Task 5: `saved_sizes_wider_than_the_window_still_show_every_group`.
3. **An agent closing while its tab sits in a group that is not the last used.** Expected: its tab leaves, that group shows the tab before, and the active agent stays. Test in Task 3: `an_agent_closing_in_a_group_not_last_used_keeps_the_active_agent`.
4. **An `agent_order` naming unknown agents, non-ids or one agent twice** (hand-edited, or an older file). Expected: each present agent shows exactly once. Test in Task 6: `an_order_naming_unknown_or_twice_named_agents_shows_each_agent_once`.
5. **A save still pending when the shell shuts down** (a runtime switch, or quitting within the delay). Expected: the last arrangement is written. Test in Task 5: `a_pending_save_is_written_at_shut_down`.

## What the code holds today (pins)

- **The active agent is one function.** Today it is `WorkspaceAgentsState::active_tab()` (`crates/app/src/shell_state/domains.rs:1097`), mirrored for the facade by `ShellModel::active_tab()` (`crates/app/src/model.rs:262`). Its readers in `src` are:
  - `shell.rs:1713` (⌘W), `:1735` (Ctrl-Tab) and `:1943` (`has_active_tab`);
  - `shell_state/chats.rs:233` and `:356`;
  - `views/agent_bar.rs:80`;
  - `views/center.rs:243`.

  feat/agent-tools adds rail tools that call one such function. Its spec, `docs/superpowers/specs/2026-12-11-agent-tools-files-and-changes-design.md:34` on that branch, defines the active agent as this spec does.
  - **If that branch has merged into main when Task 3 starts**, Task 3 uses its function and routes every reader above through it.
  - **Otherwise** Task 3 renames `active_tab` to `active_agent(&self) -> Option<AgentId>`, so there is still one function, and routes the same readers through it.

  Either way the value is the model's active tab. Tasks 3 and 4 keep that equal to the shown tab of the last-used group. Tests keep reading the facade's `state.model().active_tab()`.
- **feat/agent-row-intent** changes the agents list's row: the status dot comes first and the intent title moves to line 2 (`view_models.rs`, `views/agents/mod.rs`, `workspace_vm.rs`). It merges into main before this branch is built. Task 1 merges main in, and Task 6 builds on that row. This plan does not describe the row's shape. Task 6 adds drag, drop and the landing line to whatever element `agent_row_id` and `agent_marker_id` name (`views/agents/mod.rs:169-177` today).
- **The tests that read the center rectangle or the strip.** All of them change in Task 3, and only their selectors change:
  - `tests/shell_ui.rs`:
    - imports at `:41`, `:44`;
    - `the_close_button_closes_the_tab` at `:93` (`close_button_id(0)` at `:102`);
    - `clicking_a_tab_activates_it` at `:229` (`within("center-tabs").click(0)`);
    - `painted_regions` at `:1306-1345` and `the_shell_regions_draw_no_divider` at `:1354` (`within("center-tabs").find(0usize)`).
  - `tests/tabs_ui.rs`:
    - imports at `:28-33`;
    - `:229` (`within("center-tabs").try_find_by_label`);
    - `closing_a_tab_from_the_strip` at `:315` (`close_button_id(0)` at `:323`);
    - `:337` (`click(0usize)`);
    - `:767` (`tab_title_id(0)`, `close_button_id(1)`);
    - `:795`.
  - `tests/text_scale.rs`:
    - imports at `:28-32`;
    - `:236` (`within("center-tabs").find(ix)`, `tab_title_id(ix)`);
    - `the_center_rect_is_the_content_area_at_the_largest_text` at `:249` (`CONTENT_ID` at `:261`).
  - `tests/status_bar.rs:166-180` reads the rectangle with no tab. It now gets the tabs' area, which also ends at the bar's top. If it names `CONTENT_ID`, that becomes `TABS_AREA_ID`.
  - Outside these four files, `CONTENT_ID` and `chat(agent)` also appear in:
    - `tests/agent_bar.rs:42`, `:442`;
    - `tests/chat_ui.rs:36`, `:172`, `:262`, `:275`;
    - `tests/chat_composer.rs:138-140`.
  - The three tests that pin closing without a question keep every assertion:
    - `tests/tabs_ui.rs:315`, which still expects `[HostCall::Close(id)]`;
    - `tests/shell_ui.rs:102`;
    - `tests/menu_and_keys.rs:266-269`, which is unchanged.

    The first two change only how they find the close button: `close_button_id(agent.id)`. `tabs_ui.rs:337` keeps `[Show(m)]`, then `[Close(m), Show(v)]`: in one group, the open order is the strip order, so the model's pick and the group's tab before agree.
- **`app_state.rs`'s per-runtime keys.** `AppStateKey` (`crates/app/src/app_state.rs:86-129`) gains `TabLayout` (Task 5) and `AgentOrder` (Task 6), both with `is_the_runtimes()` true.
  - **Where they sit.** The place is `runtimes.<id>` for every runtime but the one whose id is the Workspace's, whose values sit at the top of the file. See `for_runtime` (`:206-214`), `set_value` (`:405-423`) and `own` in `load` (`:247-253`).
  - **How they are written.** Only `AppStateHolder::save(key)` (`shell_state/domains.rs:157`) writes them, through `key_bytes`. `save_bytes` (`:363-375`) does not, so a file never gets them until one is saved.
  - **Unknown keys survive** because every write starts from `read_object` (`:443-456`) and sets only the key named. So `tests/app_state.rs:285`, `:305` and `:376` (exact keys and bytes) stay unchanged.
- **The gpui rules**:
  - The toolkit puts both drop listeners (`DragPanel` and any-drag) on a group's `content_frame` (gpui-base `dock/tab_group.rs:730-740`). Our `content_frame` adds none. Each strip element gets exactly one `on_drop::<DragPanel>`, and each agents-list row exactly one `on_drop::<AgentDrag>`.
  - `DockArea::split_at` (`dock_area.rs:603`) duplicates a panel. The split button uses `move_panel` with a `Split` target.
  - A group's own close refuses the last tab of the only group. Every close is the model's `CloseTab`, then `DockArea::remove_panel` (`:469`).
- **What the toolkit leaves shown.** After a tab leaves its group (`remove_panel`, or the detach inside `move_panel`), the group's index still points at the same slot (gpui-base `dock/layout/edit.rs:317-331`, clamped in `normalize.rs:126-129`). So the group shows the tab *after* the one that left, or the last tab. Every departure therefore ends with an explicit `select_panel` of the tab before.
- **What the toolkit does with focus.** When the focused panel is removed, the toolkit focuses another panel itself (`dock_area.rs:622-688`). So "a click into a chat" is a press inside the panel, never a bare focus change (Task 4).

## File Structure

| File | Responsibility |
|---|---|
| `crates/app/src/views/chat_panel.rs` (new) | `ChatPanel`: one open chat tab as a dock panel (its `ChatView`, its agent bar, its focus, its saved state, the press that marks its group last used) |
| `crates/app/src/views/tab_strip.rs` (new; Task 3 deletes `views/tabs.rs`) | `TabStrip` (our `TabGroupRenderer`), `TabsAreaSkin` (the tabs' area's `DockAreaRenderer`), the strip's ids, constants and actions |
| `crates/app/src/views/tab_layout.rs` (new) | Pure functions: the arrangement read from a tree, the tab before, what a drop settles, the saved tree pruned and turned into a `DockLayout`. Unit tests here |
| `crates/app/src/views/tabs_area.rs` (new) | `TabsArea`: the tabs' area and its edits (open into the last-used group, close, select, split), the area-to-model reactions, save scheduling, restore |
| `crates/app/src/views/center.rs` | The banner over the tabs' area, the empty center (toggle and hint), and the rectangle when no tab is open |
| `crates/app/src/views/agent_bar.rs` | One bar entity per shell, drawn by each panel for its own agent |
| `crates/app/src/shell_state/domains.rs` | `active_agent`, `SnapshotApplied`, the saved layout and order accessors, `agents()` in the person's order, `move_agent` |
| `crates/app/src/app_state.rs` | The `tab_layout` and `agent_order` keys |
| `crates/app/src/shell.rs` | Readers of the active agent, `LAYOUT_SAVE_DELAY` made `pub(crate)`, a pending tab-layout save flushed in `shut_down` |
| `crates/app/src/views/agents/mod.rs` | The row and marker drag, drop and line; `MoveAgentUp` / `MoveAgentDown` |
| `crates/app/tests/common/tab_groups.rs` (new) | `describe`, the strip scene, the shell openers these tests share |
| `crates/app/tests/tab_groups_toolkit.rs` (new) | Guards of the toolkit behaviour the design leans on, against `ChatPanel` |
| `crates/app/tests/tab_strip.rs` (new) | The strip's drawing, buttons, drags and overflow |
| `crates/app/tests/tab_groups.rs` (new) | The model and the area together in the real shell |
| `crates/app/tests/tab_groups_side_panels.rs` (new) | The real-shell guard: the side panels never change |
| `crates/app/tests/tab_layout_restore.rs`, `tab_layout_log.rs` (new) | Saving and restoring; the log line (a one-test binary, like `layout_log.rs`) |
| `crates/app/tests/agents_order.rs` (new) | The agents list's order |

`render_tab_bar` is split into `toggle`, `tab`, `close_button`, `list_button`, `split_button` and `strip_end` functions. The side-panel guard is split into `sides(..) -> Sides` and one helper per kind of edit.

Of the spike's 17 tests:
- **12 come in.** `q1` ×2 and `q4_tabs_reorder…` are in Task 2. `q3` ×2, `q4_opening…`, `q4` reorder/close and `q5` ×2 are in Tasks 1 and 5. `q2_a_second_area…` and `q2_in_the_shell…` are folded into one real-shell guard in Task 4.
- **5 stay out:**
  - `q2_one_unlocked_area…` and `q2_one_area_with_a_drop_filter…` test rejected designs.
  - `q7` ×2 test app-owned drags, which the spec does not use.
  - `q8` covers the later tab kinds.
- **2 are not ported:** `q4_the_only_tab…_refuses_the_groups_close` and `q4_a_groups_own_close_works…`. They need a test hook inside the renderer to reach a `TabGroup`, and the plan never calls a group's close: Task 3's close tests cover the path it does use.

---

### Task 1: Merge main; `ChatPanel`; the toolkit guards

**Files:**
- Create: `crates/app/src/views/chat_panel.rs`, `crates/app/tests/common/tab_groups.rs`, `crates/app/tests/tab_groups_toolkit.rs`
- Modify:
  - `crates/app/src/views/mod.rs` (add `pub mod chat_panel;`);
  - `crates/app/src/views/agent_bar.rs:78-83` and its `Render` (`:430`);
  - `crates/app/src/views/center.rs`, whose `bar_agent` call now passes the active tab;
  - `crates/app/tests/common/mod.rs`.

**Interfaces:**
- Consumes: `ShellServices` (`shell_state/domains.rs:2552`), `ChatView::new` (`views/chat/mod.rs:212`), `AgentBar::new` (`views/agent_bar.rs:97`).
- Produces:
```rust
// views/chat_panel.rs
pub struct ChatPanel { /* agent, chat: Entity<ChatView>, bar: Entity<AgentBar>, focus, services, subscriptions */ }
impl ChatPanel {
    pub const NAME: &'static str = "Chat";
    pub fn new(agent: AgentId, services: ShellServices, bar: Entity<AgentBar>, window: &mut Window, cx: &mut Context<Self>) -> Self;
    pub fn agent(&self) -> AgentId;
    pub fn chat(&self) -> &Entity<ChatView>;
    pub fn composer_text(&self, cx: &App) -> String;
}
// gpui-base Panel: panel_name() == "Chat"; zoomable() == false; closable() == true;
// dump() == PanelState { panel_name: "Chat", children: vec![], info: PanelInfo::Panel(json!({"agent": "<uuid>"})) }
pub fn chat_panel_id(agent: AgentId) -> ElementId;   // ElementId::Name("chat-panel-<uuid>")
pub fn chat_content_id(agent: AgentId) -> ElementId; // ElementId::Name("chat-content-<uuid>")
pub fn saved_agent(state: &PanelState) -> Option<AgentId>; // Some only for name "Chat" with info Panel({"agent": <uuid string>})

// views/agent_bar.rs
pub(crate) fn bar_agent(services: &ShellServices, agent: AgentId, cx: &App) -> Option<(Agent, bool)>;
impl AgentBar { pub fn element_for(&mut self, agent: AgentId, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement>; }

// tests/common/tab_groups.rs
pub fn describe(area: &Entity<DockArea>, cx: &App) -> String;
pub fn panel_id(panel: &Entity<ChatPanel>) -> PanelId;    // PanelId::from(panel.entity_id())
pub struct AreaScene { pub window: WindowHandle<Root>, pub shell: Entity<Shell>, pub area: Entity<DockArea>, pub panels: HashMap<AgentId, Entity<ChatPanel>> }
pub fn area_scene(cx: &mut TestAppContext, groups: &[&[&Agent]], size: (f32, f32)) -> AreaScene;
```
- `describe` notation:
  - a group is `[Mercury,Venus*]`, with the shown tab starred and names from the agents domain;
  - a horizontal split is `H(a | b)` and a vertical one is `V(a / b)`;
  - a split with one child prints as that child, and an empty center prints as `""`.

  So expectations never depend on the toolkit's root shape.
- `area_scene` opens an offline shell (`open_shell` with a model holding the agents and `Connected`, `common/ui.rs:76`). In a second test window it then builds an unlocked `DockArea` with the shell's `services()`, one shared `AgentBar`, and an `h_split` of one `tabs()` group per slice (first tab shown).

- [ ] **Step 1: Merge main**

```bash
# from the worktree's root
git merge-base --is-ancestor feat/agent-row-intent main; echo "row-intent in main: exit $?"
git merge-base --is-ancestor feat/agent-tools main; echo "agent-tools in main: exit $?"
git merge main; echo "exit $?"
```
- **row-intent check.** Expected `row-intent in main: exit 0`. If it is 1, stop and tell the coordinator: Task 6 builds on that row.
- **agent-tools check.** Write its result into the commit message of this task, because Task 3 decides by it.
- **Clippy.** Run it and record the count. If it is not 2936, the merged main's count is this branch's baseline: say so in the task's report.

- [ ] **Step 2: Write the failing guards** in `tests/tab_groups_toolkit.rs`. The agents are `agent("Mercury")`, `agent("Venus")`, `agent("Mars")` and `agent("Ceres")`, and the window is 900×500.

```rust
#[gpui_kit::test] fn a_chat_panel_saves_its_agent_under_chat(cx)
// [Mercury*,Venus]: area.dump(cx).center's leaves are two PanelStates with panel_name "Chat"
// and info PanelInfo::Panel(json!({"agent": mercury.id.0.to_string()})) / venus;
// saved_agent(leaf) == Some(mercury.id); a ChatPanel's zoomable(cx) == false.

#[gpui_kit::test] fn a_move_takes_the_panel_out_first_and_an_empty_group_closes(cx)
// H([Mercury*,Venus] | [Mars*]); move_panel(Mars, Tabs{node: group 0, ix: Some(0), activate: true})
// → describe == "[Mars*,Mercury,Venus]".

#[gpui_kit::test] fn a_move_ignores_a_panel_the_area_does_not_hold(cx)
// a ChatPanel never added: move_panel(its id, Tabs{..}) → describe unchanged, 0 LayoutChanged.

#[gpui_kit::test] fn a_move_with_a_split_target_is_the_split_button(cx)
// H([Mercury*,Venus] | [Mars*]); move_panel(Venus, Split{node: group 0, placement: Right, size: None})
// → "H([Mercury*] | [Venus*] | [Mars*])"; painted widths of chat_panel_id(..) are 225, 225, 450 (±1 px).

#[gpui_kit::test] fn split_at_puts_a_second_copy_of_a_panel_already_in_the_group(cx)
// [Mercury*,Venus]; split_at(Venus, Right) → describe contains "Venus" twice. (Why the app never calls it.)

#[gpui_kit::test] fn removing_or_moving_a_shown_tab_leaves_the_tab_after_shown(cx)
// [Mercury,Venus*,Mars]: remove_panel(Venus) → "[Mercury,Mars*]" (the tab after, not before);
// H([Mercury,Venus*,Mars] | [Ceres*]): move Venus into group 1 → "H([Mercury,Mars*] | [Ceres,Venus*])";
// [Mercury,Venus*]: remove_panel(Venus) → "[Mercury*]" (clamped to the last).

#[gpui_kit::test] fn opening_into_a_second_group_is_add_move_then_select(cx)
// H([Mercury*,Venus] | [Mars*]); add_panel_view(Ceres, Center) → "H([Mercury,Venus,Ceres*] | [Mars*])";
// move_panel(Ceres, Tabs{node: group 1, ix: None, activate: true}) → "H([Mercury,Venus*] | [Mars,Ceres*])";
// select_panel(Mercury) → "H([Mercury*,Venus] | [Mars,Ceres*])"; 3 LayoutChanged in all.
// Then add_panel_view(Mercury's panel again) → describe contains "Mercury" twice (why the app checks its map).
```
Count `LayoutChanged` with a `cx.subscribe(&area, …)` counter, as the spike's `count_layout_changes` did (`spike_tab_groups.rs:1037`).

- [ ] **Step 3: Run the guards and see them fail**

Run: `nice -n 10 cargo test -p smithagents-app --test tab_groups_toolkit`
Expected: it fails to compile because `smithagents_app::views::chat_panel` does not exist.

- [ ] **Step 4: Implement `ChatPanel`, the ids, `saved_agent` and the bar per agent**
  - **`ChatPanel::new`** makes its `ChatView` as `center.rs:148-150` does today. It observes `bar` and its agent (`cx.notify()`).
  - **`render`** draws, inside `chat_panel_id(agent)`: the bar's `element_for(agent)` above a content div `chat_content_id(agent)` holding the chat, with the root tracking `focus`.
  - **`bar_agent`** takes the agent in place of reading the active tab.
  - **`element_for`** returns what `render` draws today, for `agent`. `Render for AgentBar` stays until Task 3 and calls `element_for` with the active tab.

- [ ] **Step 5: Run the guards and the neighbours, and see them pass**

Run: `nice -n 10 cargo test -p smithagents-app --test tab_groups_toolkit --test agent_bar --test chat_ui --test chat_composer`
Expected: all pass. Then run Clippy and expect the count recorded in Step 1.

- [ ] **Step 6: Commit**

```bash
git add crates/app/src/views/chat_panel.rs crates/app/src/views/mod.rs crates/app/src/views/agent_bar.rs crates/app/tests/common crates/app/tests/tab_groups_toolkit.rs
git commit -m "feat(app): a chat panel for the tabs' area, and the toolkit's guards"
```

---

### Task 2: The strip, our `TabGroupRenderer`

**Files:**
- Create: `crates/app/src/views/tab_strip.rs`, with `pub mod tab_strip;` in `views/mod.rs`. `views/tabs.rs` and its callers stay untouched until Task 3, so every existing test still compiles.
- Modify: `crates/app/tests/common/tab_groups.rs` (a strip scene)
- Create: `crates/app/tests/tab_strip.rs`

**Interfaces:**
- Consumes: `ChatPanel`, `chat_panel_id` and `area_scene` (Task 1); `tab_title(agent)` and `agent_accent(native, agent.color.h)` as `center.rs:162-175` uses them today.
- Produces:
```rust
pub const TOGGLE_AGENTS_ID: &str = "toggle-agents-pane";      // unchanged, with today's icons, tooltips and label
pub const TAB_MAX_WIDTH: Pixels = px(240.);                    // unchanged
pub const TAB_ACCENT_HEIGHT: Pixels = px(2.);
pub const TAB_ACCENT_FADED: f32 = 0.35;                        // the builder may tune it
pub const SPLIT_RIGHT: &str = "Split right";                   // hover and label
pub const SPLIT_DISABLED: &str = "Open a second tab to split"; // hover while disabled
pub const ALL_TABS: &str = "All tabs in this group";           // list button's hover and label
pub const DROP_INDICATOR_ID: &str = "drop-indicator";
pub fn tab_id(agent: AgentId) -> ElementId;          // "tab-<uuid>"
pub fn tab_title_id(agent: AgentId) -> ElementId;    // "tab-title-<uuid>"
pub fn tab_accent_id(agent: AgentId) -> ElementId;   // "tab-accent-<uuid>"
pub fn close_button_id(agent: AgentId) -> ElementId; // "close-tab-<uuid>"
pub fn group_strip_id(group: NodeId) -> ElementId;   // ("tab-strip", group.as_u64())
pub fn strip_end_id(group: NodeId) -> ElementId;     // ("strip-end", ..)
pub fn list_button_id(group: NodeId) -> ElementId;   // ("all-tabs", ..)
pub fn split_button_id(group: NodeId) -> ElementId;  // ("split-right", ..)
#[derive(Clone)]
pub struct TabStripActions {
    pub select: Rc<dyn Fn(AgentId, &mut Window, &mut App)>,
    pub close: Rc<dyn Fn(AgentId, &mut Window, &mut App)>,
    pub split: Rc<dyn Fn(AgentId, NodeId, &mut Window, &mut App)>, // the group's shown agent, the group
    pub toggle_agents: Rc<dyn Fn(&mut Window, &mut App)>,
    pub drag_started: Rc<dyn Fn(AgentId, &mut App)>,
}
pub struct TabStrip; // TabStrip::new(area: WeakEntity<DockArea>, services: ShellServices, actions: TabStripActions) -> Self
pub struct TabsAreaSkin; // TabsAreaSkin::new(strip: TabStrip, cx: &mut App) -> Self
// DockAreaRenderer: frame, split_frame, center_frame and render_split_handle go to gpui-component's DockSkin (as views/dock_skin.rs does);
// tab_group_renderer() returns the TabStrip.
```
- `StripScene` (in `common/tab_groups.rs`) is `area_scene` with `TabsAreaSkin` installed. It holds `recorded: Rc<RefCell<Vec<Recorded>>>`, where `enum Recorded { Select(AgentId), Close(AgentId), Split(AgentId), Toggle, Drag(AgentId) }`, fed by recording `TabStripActions`.

The strip's rules, which the tests pin:

**Placement.**
- The toggle is drawn only in the left-most group, which is the first group depth-first. TabStrip reads it from `area`'s center tree.
- The tabs sit in a row clipped to the group (`overflow_hidden`) that scrolls sideways.
- The list button is shown only while the row overflows (`scroll.max_offset().width > px(0.)`). It sits left of the split button, which is pinned at the right end.

**Each tab.**
- The tab has `TAB_ACCENT_HEIGHT` of the agent's accent along its top. It is at full alpha on the group's shown tab and at `alpha * TAB_ACCENT_FADED` on the others.
- Then come the title (truncated, at most `TAB_MAX_WIDTH`) and the close button. The close button keeps today's tooltip and label, `Close {title}`.
- The tab's accessibility label is its title, as `tabs.rs:107` gives it today. A click calls `select` only.

**The split button.**
- Its icon is `gpui_kit::assets::IconName::Columns2`.
- It is disabled while the group holds fewer than two tabs. Its hover is `SPLIT_DISABLED` while disabled and `SPLIT_RIGHT` otherwise, and its label is `SPLIT_RIGHT`.
- If the disabled button shows no tooltip, the tooltip goes on a wrapper div.

**The list button** uses the `ChevronDown` icon. It opens a `dropdown_menu` with one `PopupMenuItem::new(title).on_click(...)` per tab, and the click calls `select`.

**Scrolling.** The group's `ScrollHandle` lives in a `RefCell<HashMap<u64, ScrollHandle>>` keyed by `NodeId::as_u64()`. A changed node id only resets the scroll. When a group's shown index changes, its scroll calls `scroll_to_item(shown_ix)`.

**Drags and drops.**
- A tab's `on_drag` uses `group.drag_panel(ix, cx)` and calls `drag_started(agent)`.
- A tab's one `on_drop::<DragPanel>` calls `group.drop_panel(drag, Some(ix), true, ..)`.
- The strip end's one `on_drop::<DragPanel>` calls `drop_panel(drag, (drag.source == group.node).then(|| count - 1), true, ..)`. Every drop shows the dropped tab.
- `content_frame` and `frame` add no listener.
- `render_drop_indicator` returns an absolute div `DROP_INDICATOR_ID` over `indicator.to()`, filled with `cx.theme().tokens.drop_target`. The toolkit's default draws nothing, and the spike's strip had to draw one (`spike_tab_groups.rs:630-660`).

**Paint.** The strip paints as today's strip does, through the region mapping (`region_paint(.., Region::TabStrip, ..)` for the strip; the shown tab through `Region::Center`), never a token named directly, and draws no bottom line, so `the_shell_regions_draw_no_divider` holds. (The Appearance work gives the tab strip its own Frame colour through that mapping.)

- [ ] **Step 1: Write the failing tests** in `tests/tab_strip.rs`. Use 900×500 unless a test says otherwise.

```rust
#[gpui_kit::test] fn each_group_draws_its_strip_with_the_split_button_pinned_right(cx)
// H([Mercury*,Venus] | [Mars*]): for each group, split_button_id(g).right() == group's chat_panel right() ±1 px;
// every tab_id(a) lies inside its own group_strip_id(g); TOGGLE_AGENTS_ID found once, inside group 0's strip.

#[gpui_kit::test] fn each_tab_carries_its_agents_colour_as_a_top_border(cx)
// tab_accent_id(a).bounds: top == tab top, width == tab width, height == TAB_ACCENT_HEIGHT;
// painted_at(tab.left + 2, tab.top + 1): Mercury (shown) == accent; Venus == accent with a *= TAB_ACCENT_FADED; Mars (shown) == accent.

#[gpui_kit::test] fn the_split_button_is_disabled_on_a_one_tab_group_and_says_why(cx)
// hover split_button_id(group 1), advance 1 s (agents_pane.rs:659-697) → texts contain "Open a second tab to split";
// group 0's → "Split right"; both labels "Split right"; clicking group 1's records nothing; group 0's records Split(Mercury).

#[gpui_kit::test] fn a_tab_click_a_close_and_the_toggle_reach_the_actions(cx)
// click tab_title_id(Venus) → [Select(Venus)]; click close_button_id(Venus) → [.., Close(Venus)] and no Select;
// click TOGGLE_AGENTS_ID → [.., Toggle]; describe unchanged by all three (the strip edits nothing itself).

#[gpui_kit::test] fn dragging_a_tab_reorders_it_and_moves_it_to_another_strip(cx)
// drag tab_title_id(Venus) onto tab_id(Mercury) → "H([Venus*,Mercury] | [Mars*])", recorded Drag(Venus);
// drag Mercury onto strip_end_id(group 1) → "H([Venus*] | [Mars,Mercury*])".

#[gpui_kit::test] fn dragging_a_tab_onto_a_content_edge_starts_a_group_beside_or_below(cx)
// from H([Mercury*,Venus] | [Mars*]): press on Venus's title and move to group 1's content at (0.9, 0.5) without releasing →
// DROP_INDICATOR_ID found and painted in tokens.drop_target over group 1's content (the spike's Scene::hover_to / release);
// release → "H([Mercury*] | [Mars*] | [Venus*])";
// Mars to group 0's content at (0.5, 0.9) → "H(V([Mercury*] / [Mars*]) | [Venus*])". No panic (one drop listener per type).

#[gpui_kit::test] fn a_narrow_group_clips_scrolls_and_lists_its_tabs(cx)
// 900 px, H([Mercury,Venus,Earth,Jupiter,Saturn,Uranus*] | [Mars*] | [Ceres*]) with equal thirds:
// list_button_id(group 0) found, list_button_id(group 1) absent; the shown tab's bounds lie inside group_strip_id(group 0);
// a click at the centre of group 1's tab records Select(Mars) only;
// hover the list button, advance 1 s → texts contain "All tabs in this group"; its label is "All tabs in this group";
// click the list button → texts contain all six titles; click "Venus" → recorded Select(Venus).
```

- [ ] **Step 2: Run them and see them fail**

Run: `nice -n 10 cargo test -p smithagents-app --test tab_strip`
Expected: it fails to compile because `TabStrip`, `TabsAreaSkin` and the new ids are undefined.

- [ ] **Step 3: Implement `TabStrip`, `TabsAreaSkin` and the ids in `views/tab_strip.rs`**, by the rules above. Until Task 3, `TOGGLE_AGENTS_ID` and `TAB_MAX_WIDTH` are re-exported from `views::tabs` (`pub use super::tabs::{TAB_MAX_WIDTH, TOGGLE_AGENTS_ID};`), so the value has one definition.

- [ ] **Step 4: Run the app's tests and see them pass**

Run: `nice -n 10 cargo test -p smithagents-app`
Expected: all pass, `tab_strip` and `tab_groups_toolkit` included. Then run Clippy and expect the count unchanged.

- [ ] **Step 5: Commit**

```bash
git add crates/app/src/views/tab_strip.rs crates/app/src/views/mod.rs crates/app/tests/common/tab_groups.rs crates/app/tests/tab_strip.rs
git commit -m "feat(app): the tab strip for each group, with its split and list buttons"
```

---

### Task 3: `CenterPanel` hosts the tabs' area; the model drives it

**Files:**
- Create: `crates/app/src/views/tabs_area.rs`, `crates/app/tests/tab_groups.rs`
- Modify:
  - `crates/app/src/views/center.rs` (the struct at `:65-77`, `new` at `:88-118`, `chat` at `:121`, `follow_tabs` at `:130-154`, `tab_items` and `strip_actions` at `:162-193`, `render` at `:237-311`);
  - `crates/app/src/views/tabs.rs` (deleted). `TOGGLE_AGENTS_ID` and `TAB_MAX_WIDTH` move into `tab_strip.rs`, and the tests' imports of `views::tabs` become `views::tab_strip`;
  - `crates/app/src/views/agent_bar.rs` (remove `Render`);
  - `crates/app/src/views/chat_panel.rs` (report the rectangle);
  - `crates/app/src/shell_state/domains.rs:1097`;
  - `crates/app/src/shell.rs:1713,1735,1943`;
  - `crates/app/src/shell_state/chats.rs:233,356`;
  - the test files listed under "pins".

**Interfaces:**
- Consumes: Tasks 1 and 2; `ShellDispatcher::dispatch` (`domains.rs:2573`); `report_agents_center_bounds` (`domains.rs:1493`).
- Produces:
```rust
// shell_state/domains.rs (unless feat/agent-tools' function exists: then that one, see the pins)
pub fn active_agent(&self) -> Option<AgentId>; // replaces active_tab()

// views/center.rs
pub const TABS_AREA_ID: &str = "tabs-area";   // the tabs' area's wrapper; the rectangle when no tab is open
// kept: CENTER_PANEL_ID, EMPTY_HINT_ID, EMPTY_HINT, CHAT_NOTICE_ID; removed: CONTENT_ID
impl CenterPanel {
    pub fn tabs_area(&self) -> &Entity<DockArea>;
    pub fn chat_panel(&self, agent: AgentId) -> Option<Entity<ChatPanel>>;
    pub fn chat(&self, agent: AgentId, cx: &App) -> Option<Entity<ChatView>>; // was chat(agent) -> Option<&Entity<ChatView>>
}

// views/tabs_area.rs
pub(crate) struct TabsArea { /* area, panels: HashMap<AgentId, Entity<ChatPanel>>, bar: Entity<AgentBar>,
                                followed: Option<AgentId>, arranged: Vec<GroupTabs>, dragged: Rc<Cell<Option<AgentId>>> */ }
impl TabsArea {
    pub(crate) fn new(services: &ShellServices, window: &mut Window, cx: &mut Context<CenterPanel>) -> Self;
    pub(crate) fn follow(&mut self, services: &ShellServices, window: &mut Window, cx: &mut Context<CenterPanel>);
}
// views/tab_layout.rs (the part Task 3 needs)
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupTabs { pub(crate) node: u64, pub(crate) tabs: Vec<AgentId>, pub(crate) shown: Option<AgentId> }
pub(crate) fn arrangement_of(tree: &PaneTree, agent_of: &dyn Fn(PanelId) -> Option<AgentId>) -> Vec<GroupTabs>; // depth-first
pub(crate) fn nearest_before(tabs: &[AgentId], left: AgentId, still: &[AgentId]) -> Option<AgentId>;
```

`follow` runs on every notify of the agents domain, outside its update, as `follow_tabs` does today. The order of its steps is the design:

1. `tabs = agents.tabs()` and `active = agents.active_agent()`.
2. **Closes.** Handle each panel whose agent is not in `tabs`. In this part an agent has one tab; `panels` is keyed by agent so that closing an agent closes its tabs in every group, and later kinds key it by `(TabKind, AgentId)`.
   - Hand its `composer_text` to `chats.close_tab(agent, text)` as today.
   - Note its group in `arranged` and whether it was shown there.
   - Call `area.remove_panel(panel)` and drop it from `panels`.
   - If it was shown and its group still has tabs, `select_panel(nearest_before(group.tabs, agent, remaining) or the group's first)`.
3. **The successor.** If `followed` was among the closed, the wanted active agent is that group's new shown tab. If the group closed, it is the first group's shown tab. If the wanted agent is `Some` and differs from `active`, `dispatch(OpenTab(wanted))` and return: the next notify finishes. The model picks by open order (`domains.rs:1456`), so this corrects it only when the two differ. That happens only with more than one group, and then the host gets one more `Show`.
4. **Opens.** For each agent in `tabs` (in order) with no panel:
   - Make a `ChatPanel` with the shared bar.
   - The target is the group holding `followed`'s panel.
   - If the area is empty, or the target is the first group, call `add_panel_view`.
   - Otherwise:
     - note the first group's shown tab `F`;
     - call `add_panel_view`;
     - call `move_panel(new, Tabs { node: target, ix: None, activate: true })`;
     - call `select_panel(F)`.
   - Never add a panel the map already holds.
5. **Show the active tab.** If `active`'s panel is not its group's shown tab, `select_panel` it.
6. **Focus.** Two things would otherwise leave the keyboard focus on a panel no longer drawn: a press on a strip focuses the group's old shown panel, and a removal makes the toolkit focus the tab after. So:
   - if the window's focus is inside the tabs' area or on `CenterPanel`'s own handle, focus the active agent's panel;
   - with no tab left, focus `CenterPanel`'s own handle.

   `split` and the drop reaction (Task 4) end with the same rule.
7. **Remember.** Set `followed = active` and `arranged = arrangement_of(area)`. Then notify the area and every panel, so a renamed or recoloured agent redraws its tab.

**The tabs' actions.**
- `select` dispatches `OpenTab(agent)` and `close` dispatches `CloseTab(agent)`.
- `toggle_agents` calls `chrome.toggle_left_pane`, as `center.rs:177-193` does.
- `split` and `drag_started` are no-ops until Task 4.

**The rectangle.**
- `ChatPanel`'s content div reports its bounds in `on_prepaint`, through `report_agents_center_bounds`, only while its agent is the active agent.
- With no tab open, `CenterPanel` draws the empty state in `TABS_AREA_ID`, which reports its own bounds. The empty state is today's toggle row and the `EMPTY_HINT`.
- The toggle row sits in the tabs' area's place, and the tabs' area is not drawn.

- [ ] **Step 1: Write the failing tests** in `tests/tab_groups.rs`. They run in the real shell, using a helper `open_tabs_shell(cx, agents: &[&Agent], open: &[&Agent])`: a `Snapshot`, then `Connected`, then `OpenTab` for each agent in `open`, with `connection_info: fake_connection()`. They arrange groups with `tabs_area().move_panel(..)` as a drop would, with `describe(shell.center_panel().tabs_area())`.

```rust
#[gpui_kit::test] fn opening_tabs_fills_one_group_and_shows_the_last_opened(cx)
// open Mercury, Venus → "[Mercury,Venus*]"; model().active_tab() == Some(venus.id)

#[gpui_kit::test] fn opening_an_open_agent_shows_its_tab_and_adds_nothing(cx)
// then OpenTab(Mercury) → "[Mercury*,Venus]"

#[gpui_kit::test] fn a_new_tab_opens_in_the_last_used_group_and_leaves_the_others_shown(cx)
// [Mercury,Venus*] → move Venus Split Right of group 0, OpenTab(Venus) → "H([Mercury*] | [Venus*])";
// OpenTab(Mars) → "H([Mercury*] | [Venus,Mars*])"; OpenTab(Mercury), OpenTab(Ceres) → "H([Mercury,Ceres*] | [Venus,Mars*])"

#[gpui_kit::test] fn closing_the_shown_tab_shows_the_tab_before_in_its_group(cx)
// "H([Mercury,Venus*,Mars] | [Ceres*])", active Venus; CloseTab(Venus) → "H([Mercury*,Mars] | [Ceres*])"; active Mercury

#[gpui_kit::test] fn closing_a_groups_last_tab_closes_it_and_the_first_groups_shown_tab_is_active(cx)
// "H([Mercury*] | [Venus*])", active Venus; press "cmd-w" → "[Mercury*]"; active Mercury

#[gpui_kit::test] fn an_agent_closing_in_a_group_not_last_used_keeps_the_active_agent(cx)
// "H([Mercury*] | [Venus,Mars*])", active Mercury; Snapshot without Mars → "H([Mercury*] | [Venus*])"; active Mercury

#[gpui_kit::test] fn the_last_close_leaves_the_empty_center_with_the_toggle_and_the_hint(cx)
// close every tab → describe == ""; EMPTY_HINT_ID visible; TOGGLE_AGENTS_ID found once;
// state.center_rect() == TABS_AREA_ID's painted bounds

#[gpui_kit::test] fn the_center_rect_is_the_active_chats_content(cx)
// "H([Mercury*] | [Venus*])", active Venus → center_rect == chat_content_id(Venus) bounds;
// OpenTab(Mercury) → center_rect == chat_content_id(Mercury) bounds

#[gpui_kit::test] fn the_toggle_sits_in_the_left_most_group_only(cx)
// "H([Mercury*] | [Venus*])": TOGGLE_AGENTS_ID inside group 0's strip; move Venus Split Left of group 0 → inside Venus's group

#[gpui_kit::test] fn a_renamed_agent_redraws_its_tab(cx)
// a Snapshot with Mercury renamed "Hermes" → tab_title_id(mercury.id) text == "Hermes", describe unchanged

#[gpui_kit::test] fn a_tab_click_then_cmd_w_closes_that_tab_and_the_next_cmd_w_the_next(cx)
// "[Mercury,Venus,Mars*]": click tab_title_id(Venus) → "[Mercury,Venus*,Mars]";
// "cmd-w" → "[Mercury*,Mars]"; "cmd-w" → "[Mars*]";
// Mars's panel's focus_handle(cx).contains_focused(window, cx)

#[gpui_kit::test] fn cmd_w_twice_from_inside_a_chat_closes_two_tabs(cx)
// "[Mercury,Venus,Mars*]": click inside chat_content_id(Mars) (the composer); "cmd-w" twice → "[Mercury*]"
```
In `tests/tabs_ui.rs`, which has the host-call harness, add the test that makes `follow`'s step 3 fail without it. Here the model's pick and the group's tab before differ:
```rust
#[gpui_kit::test] fn a_close_after_a_move_shows_the_tab_before_in_its_group(cx)
// open Mercury, Ceres, Venus (in that order); tabs_area().move_panel(Ceres, Split{node: group 0, Right, None})
// → "H([Mercury,Venus*] | [Ceres*])"; clear the calls; CloseTab(Venus) →
// "H([Mercury*] | [Ceres*])"; model().active_tab() == Some(mercury.id);
// host calls == [Close(venus), Show(ceres), Show(mercury)] (the model picks Ceres by open order; one OpenTab corrects it)
```

- [ ] **Step 2: Run them and see them fail**

Run: `nice -n 10 cargo test -p smithagents-app --test tab_groups`
Expected: it fails to compile because `tabs_area`, `chat_panel` and `TABS_AREA_ID` are undefined.

- [ ] **Step 3: Implement `TabsArea`, the new `CenterPanel`, `active_agent`, `arrangement_of` and `nearest_before`**
  - Route every reader in the pins through `active_agent`.
  - `TabsArea::new` creates the area inside `cx.new(|cx| DockArea::new("tabs-area", Some(1), window, cx).with_renderer(..))`, so the strip gets the area's own weak handle. The area is unlocked, with an empty center.
  - Delete the old strip, `CONTENT_ID`, `tab_items`, `strip_actions`, `drawn_offer` and `offer_may_have_changed`. The bar now redraws its panels itself.
  - Unit-test `nearest_before` in `tab_layout.rs`:
    - `[A,B,C,D]`, `C` left, `[A,D]` still there → `Some(A)`;
    - `A` left, `[B]` still there → `None`.

- [ ] **Step 4: Change the existing tests' imports and selectors** (the pins list each line). Imports of `views::tabs` become `views::tab_strip`. Then:
  - `within("center-tabs").find(ix)` and `.click(ix)` become `find(tab_id(agent.id))`;
  - `close_button_id(ix)` and `tab_title_id(ix)` become `close_button_id(agent.id)` and `tab_title_id(agent.id)`;
  - `CONTENT_ID` becomes `chat_content_id(shown.id)`, or `TABS_AREA_ID` with no tab;
  - `.chat(agent).cloned()` becomes `.chat(agent, cx)`.

  No assertion changes.

- [ ] **Step 5: Run the app's tests and see them pass**

Run: `nice -n 10 cargo test -p smithagents-app`
Expected: everything passes, including `tabs_ui`, `shell_ui`, `menu_and_keys`, `status_bar`, `text_scale`, `agent_bar`, `chat_ui`, `chat_composer`, `agents_pane`, `tools_pane` and `app_root`. Then run `nice -n 10 cargo test -p smithagents-app --lib tab_layout` and Clippy, and expect the count unchanged.

- [ ] **Step 6: Commit**

```bash
git add -A crates/app
git commit -m "feat(app): the center holds a tabs' area that follows the model"
```

---

### Task 4: The last-used group from the area: drops, the split button, a click into a chat; the side-panel guard

**Files:**
- Modify: `crates/app/src/views/tab_layout.rs`, `crates/app/src/views/tabs_area.rs`, `crates/app/src/views/chat_panel.rs`
- Test: `crates/app/tests/tab_groups.rs` (more tests), `crates/app/tests/tab_groups_side_panels.rs` (new)

**Interfaces:**
- Consumes: `GroupTabs`, `arrangement_of` and `nearest_before` (Task 3); `TabStripActions::{split, drag_started}` (Task 2).
- Produces:
```rust
// views/tab_layout.rs
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DropSettle { pub(crate) show: Option<AgentId>, pub(crate) active: AgentId }
pub(crate) fn settle_drop(before: &[GroupTabs], after: &[GroupTabs], moved: AgentId) -> Option<DropSettle>;
// views/tabs_area.rs
impl TabsArea {
    pub(crate) fn split(&mut self, agent: AgentId, group: NodeId, window: &mut Window, cx: &mut Context<CenterPanel>);
}
```

**`settle_drop`'s rule.**
- It returns `None` when `moved` has the same group-mates and index in `before` and `after`.
- Otherwise `active = moved`.
- Let the source be `moved`'s group in `before`. `show` is `Some` only when all of these hold:
  - `moved` was the source's shown tab;
  - the source's other tabs are together in one group of `after` that does not hold `moved`;
  - that group does not already show the tab picked.

  The tab picked is `nearest_before(source.tabs, moved, that group's tabs)`, or else that group's first tab.

**Wiring.**
- **The drag record.** `drag_started` records `dragged`.
- **On `LayoutChanged`.** The tabs' area's subscription reads `now = arrangement_of(area)`. If `now != arranged`:
  - `take()` the record;
  - if `settle_drop(&arranged, &now, moved)` is `Some(s)`, `select_panel(s.show)` when it is `Some`;
  - `dispatch(OpenTab(s.active))` when it is not the active agent;
  - set `arranged` from the area again.

  Changes the app makes itself are already in `arranged`, so they settle nothing.
- **The split button.** `split` moves the group's shown tab with `move_panel(pid, Split { node: group, placement: Right, size: None })`. The source then shows `nearest_before`. The new group is the last used: `OpenTab(agent)` when the agent is not active.
- **A press in a chat.** `ChatPanel`'s root gets a capture-phase mouse-down listener. A press inside the panel (transcript or composer) dispatches `OpenTab(agent)` when the agent is not the active one. A focus change alone never does (see the pins: the toolkit focuses the tab after a removed one).

- [ ] **Step 1: Write the failing unit tests** in `tab_layout.rs`, with `M`, `V`, `A` and `C` as agents and `*` marking the shown tab. The `node` values are arbitrary: `settle_drop` never reads them, because the toolkit can renumber groups.
```rust
#[test] fn a_shown_tab_dropped_elsewhere_leaves_its_source_showing_the_tab_before()
// before [[M,V*,A],[C*]], after [[M,A*],[C,V*]], moved V → Some(DropSettle { show: Some(M), active: V })
#[test] fn a_reorder_in_its_own_group_settles_only_the_active()
// before [[M*,V]], after [[V,M*]], moved M → Some(DropSettle { show: None, active: M })
#[test] fn a_tab_that_did_not_move_settles_nothing()
// before == after → None
#[test] fn a_hidden_tab_dropped_elsewhere_leaves_its_source_as_it_is()
// before [[M*,V],[C*]], after [[M*],[C,V*]], moved V → show None, active V
#[test] fn the_first_tab_leaving_shows_the_new_first()
// before [[M*,V,A]], after [[V,A*],[M*]] (the toolkit left A shown), moved M → show Some(V), active M
```
- [ ] **Step 2: Write the failing shell tests** in `tests/tab_groups.rs`:
```rust
#[gpui_kit::test] fn a_tab_dropped_on_another_strip_is_shown_there_and_its_group_is_last_used(cx)
// "H([Mercury,Venus*] | [Mars*])": drag tab_title_id(Venus) onto strip_end_id(group 1) → "H([Mercury*] | [Mars,Venus*])";
// active Venus; OpenTab(Ceres) → "H([Mercury*] | [Mars,Venus,Ceres*])"

#[gpui_kit::test] fn a_drop_on_a_content_edge_starts_a_group_and_stacking_is_allowed(cx)
// "[Mercury,Venus*,Mars]": drag Mars to group 0's content (0.5, 0.9) → "V([Mercury,Venus*] / [Mars*])"; active Mars

#[gpui_kit::test] fn the_split_button_moves_the_shown_tab_right_and_its_group_shows_the_tab_before(cx)
// "[Mercury,Venus,Mars*]": click split_button_id(group 0) → "H([Mercury,Venus*] | [Mars*])"; active Mars;
// both groups' widths half of the center's (±1 px)

#[gpui_kit::test] fn a_click_into_a_chat_marks_its_group_last_used(cx)
// "H([Mercury*] | [Venus*])", active Venus; click the centre of chat_content_id(Mercury) → active Mercury;
// OpenTab(Mars) → "H([Mercury,Mars*] | [Venus*])"

#[gpui_kit::test] fn closing_the_focused_tab_never_makes_the_tab_after_it_active(cx)
// "H([Mercury,Venus*,Mars] | [Ceres*])": click into Venus's chat, press "cmd-w" →
// "H([Mercury*,Mars] | [Ceres*])"; active Mercury after run_until_parked and two frames
```
- [ ] **Step 3: Write the failing side-panel guard** in `tests/tab_groups_side_panels.rs`. It brings in the trial's real-shell test, `q2_in_the_shell_the_side_panels_never_change_and_only_the_center_splits` with its `Sides` and `sides` (`spike_tab_groups.rs:1799-2157`). On the spike, a `spike_show` hook in `center.rs` put the chats' area into the shell; here the real `CenterPanel` holds it. Name it `the_side_panels_never_change_while_the_center_splits_stacks_and_closes`, and split it into `sides(..) -> Sides` plus one helper per numbered part below, each under 100 lines.
  - **`Sides`** holds:
    - the bounds of the left pane, the bottom pane, the right dock (`SETTINGS_PANEL`) and the rail;
    - the shell dock's regions;
    - the right dock's size and open state;
    - the left and bottom layouts;
    - the rail's active entry;
    - the shell dock's serialized dump.
  - **Setup:**
    - a shell with a `LayoutStore` in a temp home, the bottom pane opened, and four agents arranged `H([Mercury*,Venus,Mars] | [Ceres*])`;
    - a positive control: widen the right dock, then check that the layout file changed, and take its bytes;
    - check that the shell's dock is locked;
    - take `before = sides(..)`, and count the shell dock's `LayoutChanged` from here.

    After every part, `sides(..) == before` and that count is 0.
  - **The parts:**
    1. The split button makes a third group, inside the tabs' area's bounds.
    2. A drop on a group's right edge starts a group.
    3. A positive control mid-drag: over a group's edge, `DROP_INDICATOR_ID` is painted there and over no side panel. Then the drag is carried on to the rail and released: the indicator is gone and the arrangement is unchanged.
    4. A tab dropped on each side panel and the rail, at its middle and its four edges (20 drops): no indicator, nothing moves.
    5. A drag started in each side panel and the rail, dropped on the center: nothing moves.
    6. Stacking: a drop on a group's bottom band splits it top and bottom, inside the tabs' area's bounds.
    7. Closing a group's only tab closes the group, then every tab closes, leaving `describe == ""`.
    8. The layout file's bytes are those of the positive control, and they do not contain `"Chat"`.
- [ ] **Step 4: Run them and see them fail**

Run: `nice -n 10 cargo test -p smithagents-app --lib tab_layout`, then `nice -n 10 cargo test -p smithagents-app --test tab_groups --test tab_groups_side_panels`
Expected: the unit tests fail to compile (`settle_drop` is undefined). The shell tests fail on their assertions: the active agent does not follow, and the split does nothing. The side-panel guard may already pass; if it does, it is a guard and needs no failing run on its own.

- [ ] **Step 5: Implement `settle_drop`, the `LayoutChanged` reaction, `split` and the press**, by the rules above.
- [ ] **Step 6: Run them and see them pass**

Run: the commands of Step 4, then `nice -n 10 cargo test -p smithagents-app`
Expected: all pass. Then run Clippy and expect the count unchanged.

- [ ] **Step 7: Commit**

```bash
git add -A crates/app
git commit -m "feat(app): drops, the split button and a click into a chat choose the active agent"
```

---

### Task 5: Saving and restoring the arrangement per runtime

**Files:**
- Modify:
  - `crates/app/src/app_state.rs` (`AppState` at `:60-81`, `AppStateKey` at `:86-129`, `load` at `:228-312`);
  - `crates/app/src/shell_state/domains.rs` (`WorkspaceAgentsEvent` at `:997-1002`, the `Snapshot` arm at `:1217-1226`, accessors near `:1113`);
  - `crates/app/src/views/tab_layout.rs`, `crates/app/src/views/tabs_area.rs`, `crates/app/src/views/center.rs`;
  - `crates/app/src/shell.rs` (`LAYOUT_SAVE_DELAY` at `:178` becomes `pub(crate)`, `shut_down` at `:1161`).
- Test: `crates/app/tests/app_state.rs`, `crates/app/tests/tab_layout_restore.rs` (new), `crates/app/tests/tab_layout_log.rs` (new, one test), `crates/app/tests/tab_groups_toolkit.rs` (one more guard).

**Interfaces:**
- Consumes: `ChatPanel::NAME`, `saved_agent` (Task 1); `TabsArea` (Tasks 3 and 4).
- Produces:
```rust
// app_state.rs
pub struct AppState { /* … */ #[serde(skip_serializing_if = "Option::is_none")] pub tab_layout: Option<serde_json::Value> }
pub enum AppStateKey { /* … */ TabLayout }   // name "tab_layout"; is_the_runtimes() true; value_in: the value or Null
// load: "tab_layout" in the runtime's own object; an object → Some; null or absent → None;
//       anything else → None and tracing::warn!("ignoring a tab_layout that is not an object")

// shell_state/domains.rs
pub enum WorkspaceAgentsEvent { /* … */ SnapshotApplied }   // emitted by the Snapshot arm
impl WorkspaceAgentsState {
    pub fn tab_layout(&self) -> Option<serde_json::Value>;
    pub fn set_tab_layout(&mut self, layout: serde_json::Value); // saves AppStateKey::TabLayout when it changed
}

// views/tab_layout.rs
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SavedNode {
    Split { axis: Axis, children: Vec<SavedNode>, sizes: Option<Vec<Pixels>> },
    Tabs { tabs: Vec<(TabKind, AgentId)>, shown: usize },
}
pub(crate) fn prune_saved(state: &PanelState, present: &dyn Fn(AgentId) -> bool) -> Option<SavedNode>;
pub(crate) fn layout_of(node: &SavedNode, extent: Size<Pixels>, make: &mut dyn FnMut(TabKind, AgentId) -> Arc<dyn PanelView>, cx: &App) -> DockLayout;
pub(crate) fn restore_order(node: &SavedNode) -> Vec<AgentId>; // every hidden tab depth-first, then each group's shown tab, the first group's last

// views/center.rs
impl CenterPanel { pub(crate) fn save_pending_layout(&mut self, cx: &mut Context<Self>); }
```

**`prune_saved`'s rules.**
- **The builders.** The app's table of builders is keyed by tab kind: `pub(crate) enum TabKind { Chat }` and `pub(crate) fn tab_kind(panel_name: &str) -> Option<TabKind>`, where `"Chat"` maps to `TabKind::Chat` and anything else to `None`. Terminal, browser and document tabs add variants later.
- **Which leaves count.** A leaf counts only when its kind has a builder, `saved_agent(leaf)` is `Some`, and that agent is present. `SavedNode::Tabs` holds `(TabKind, AgentId)` pairs, and `layout_of`'s `make` takes the pair.
- An agent named a second time is dropped. The first place in depth-first order wins.
- A group left with no tab is dropped. Its `shown` is the saved `active_index` when that tab is kept. Otherwise it is the nearest earlier kept tab, or else 0.
- A split left with no child is dropped. A split with one child becomes that child.
- `sizes` stay only when every kept child had one.

**`layout_of`'s rules.** `DockLayout::h_split()` or `v_split()` (by axis) with `child(layout, size)` for each child, and `tabs()` with `panel_view(make(agent), cx)` for each tab and `active_index(shown)`. A split's sizes are dropped, leaving equal shares, when their sum exceeds `extent` along its axis. `extent` is `TABS_AREA_ID`'s last painted size, or the window's size before the first paint.

**When the restore runs.**
- `TabsArea` sets `snapshot_seen` on `SnapshotApplied` and calls `try_restore` on it and on `ConnectionEvent::Connected`.
- `try_restore` runs once: on the first call where `snapshot_seen` holds and the connection is `Connected`. The link sends `Snapshot` before `Connected` (`link.rs:1720-1768`), and a tab opened before `Connected` fails with `NotConnected` and reverts (`domains.rs:1336-1343`, `:1361-1398`).
- It sets `restored = true` first. If any tab is already open, it restores nothing.
- Otherwise it parses `tab_layout()` with `serde_json::from_value::<PanelState>`, then does all of this in one synchronous pass:
  - prune it;
  - fill `panels` and call `set_center(layout_of(..))`;
  - `dispatch` an `OpenTab` for each agent in `restore_order`, which leaves each group showing its saved tab and the first group's shown tab active;
  - refresh `arranged`.

  A `follow` run before the panels are in `panels` would remove the restored panels, so nothing may come between these steps.
- A second snapshot or a reconnect never restores again.

**Saving.**
- A `LayoutChanged` while `restored` holds sets `pending_save` to a task. The task waits `LAYOUT_SAVE_DELAY`, then calls `set_tab_layout(serde_json::to_value(area.dump(cx).center))`.
- Nothing is saved before `restored`.
- `Shell::shut_down` calls `center.update(cx, |c, cx| c.save_pending_layout(cx))` before `save_layout`. That writes at once if a save is pending.

**The log.** It holds counts only: `tracing::info!(groups, tabs, left_out, "restored the tab layout")`. A layout that cannot be read logs `tracing::warn!("ignoring a saved tab layout that cannot be read")`.

- [ ] **Step 1: Write the failing tests.**

`tests/app_state.rs`, using its helpers `studio()`, `runtime()`, `file()`:
```rust
#[test] fn a_tab_layout_is_kept_in_its_runtimes_place_and_every_other_key_stays()
// for_runtime(home, workspace, second runtime): save_key(TabLayout) with {"panel_name":"StackPanel"…} →
// file()["runtimes"][second]["tab_layout"] == value; every other key as before, in its place.
// For the runtime whose id is the Workspace's: file()["tab_layout"] == value at the top.
#[test] fn a_tab_layout_that_is_not_an_object_loads_as_none()
// "tab_layout": [1, 2] → load().tab_layout == None; last_repo_id still loads
```
`tests/tab_layout_restore.rs` uses a shell with an `AppStateStore` in a temp home, offline, with `connection_info: fake_connection()`. `connect(cx, &shell, agents)` dispatches `Snapshot` and then `ConnectionChanged(Connected)`. `reopen(cx, home)` shuts the first shell down and opens a second one on the same home.
```rust
#[gpui_kit::test] fn the_groups_tabs_shown_tabs_and_sizes_come_back(cx)
// arrange "H([Mercury,Venus*] | [Mars*])" with sizes 400/800 (set_split_sizes), advance LAYOUT_SAVE_DELAY × 2;
// reopen, connect → same describe; active Venus; group widths 400/800 ±1 px
#[gpui_kit::test] fn a_gone_agent_is_left_out_and_the_tab_before_it_is_shown(cx)
// saved "[Mercury,Venus*,Mars]"; connect without Venus → "[Mercury*,Mars]"
#[gpui_kit::test] fn nothing_is_saved_before_the_first_snapshot(cx)
// shell over a saved layout; no snapshot; advance LAYOUT_SAVE_DELAY × 4 → the file's bytes unchanged
#[gpui_kit::test] fn a_second_snapshot_never_restores_again(cx)
// restored, close every tab, advance; connect again → describe == ""; the saved layout is the empty one
#[gpui_kit::test] fn tabs_open_at_the_first_snapshot_are_kept_and_nothing_is_restored(cx)
// a model with Mercury's tab open; saved "[Venus*,Mars]"; connect → "[Mercury*]"
#[gpui_kit::test] fn a_junk_or_twice_naming_layout_restores_each_agent_once(cx)
// saved {"not": "a layout"} → ""; saved "H([Mercury*] | [Mercury,Venus*])" → "H([Mercury*] | [Venus*])"
#[gpui_kit::test] fn saved_sizes_wider_than_the_window_still_show_every_group(cx)
// saved sizes 3000/3000 in a 1200-px window → both chat_panel_id bounds have width > 0 and lie inside the window
#[gpui_kit::test] fn a_pending_save_is_written_at_shut_down(cx)
// restored; move Venus Split Right; shut_down before the delay → the file's tab_layout describes two groups
```
`tests/tab_groups_toolkit.rs` (the guard of why the walk is the app's own; spike `q5_load…`):
```rust
#[gpui_kit::test] fn load_keeps_an_unknown_panel_and_a_registered_builder_cannot_decline(cx)
// a saved state naming "Chat" for an agent that is gone: area.load(..) holds a placeholder panel for it
```
`tests/tab_layout_log.rs` has one test, using `smithagents_test_support::log_capture` as `layout_log.rs` does:
```rust
#[gpui_kit::test] fn the_restore_logs_counts_and_never_a_name_an_id_or_the_layout(cx)
// restore with one agent gone → captured text contains "restored the tab layout" and "left_out=1";
// contains none of: either agent's name, either agent's id, the home path, "panel_name"
```
Unit tests in `tab_layout.rs`:
```rust
#[test] fn prune_drops_gone_agents_and_shows_the_tab_before()
#[test] fn prune_keeps_the_first_place_of_an_agent_named_twice()
#[test] fn prune_drops_empty_groups_and_collapses_a_one_child_split()
#[test] fn prune_reads_nothing_from_a_panel_of_another_kind()   // panel_name "Terminal" with {"agent": present} → left out (no builder)
#[test] fn prune_drops_sizes_unless_every_child_has_one()
#[test] fn layout_of_drops_sizes_wider_than_the_extent()
#[test] fn restore_order_ends_with_the_first_groups_shown_tab()
```
- [ ] **Step 2: Run them and see them fail**

Run: `nice -n 10 cargo test -p smithagents-app --test app_state --test tab_layout_restore --test tab_layout_log --test tab_groups_toolkit`, then `nice -n 10 cargo test -p smithagents-app --lib tab_layout`
Expected: they fail to compile because `AppStateKey::TabLayout`, `prune_saved` and the others are undefined. The toolkit guard passes once it compiles; it is a guard.
- [ ] **Step 3: Implement the key, the event, the accessors, `prune_saved`, `layout_of`, `restore_order`, `try_restore`, the save scheduling and the shut-down flush**, by the rules above.
- [ ] **Step 4: Run them and see them pass**

Run: the commands of Step 2, then `nice -n 10 cargo test -p smithagents-app`
Expected: all pass, and `tests/app_state.rs:285`, `:305` and `:376` are unchanged and pass. Then run Clippy and expect the count unchanged.
- [ ] **Step 5: Commit**

```bash
git add -A crates/app
git commit -m "feat(app): the tabs' arrangement is saved per runtime and comes back"
```

---

### Task 6: The agents list's order

**Files:**
- Modify:
  - `crates/app/src/app_state.rs`;
  - `crates/app/src/shell_state/domains.rs` (`agents()` at `:1071-1075`);
  - `crates/app/src/views/agents/mod.rs`: the `actions!` at `:79-92`, `init` at `:159-166`, `close_focused` at `:299-327` (the way to find the focused agent), the row and the marker, which are feat/agent-row-intent's after the merge.
- Test: `crates/app/tests/app_state.rs`, `crates/app/tests/agents_order.rs` (new)

**Interfaces:**
- Consumes: the `AppStateHolder::save(key)` pattern (`domains.rs:1113-1120`); `agent_row_id` and `agent_marker_id`.
- Produces:
```rust
// app_state.rs
pub struct AppState { /* … */ #[serde(skip_serializing_if = "Option::is_none")] pub agent_order: Option<Vec<AgentId>> }
pub enum AppStateKey { /* … */ AgentOrder }  // name "agent_order"; is_the_runtimes() true; an array of uuid strings
// load: an array → its entries that parse as agent ids, each once (first kept); anything else → None (warn, no content)

// shell_state/domains.rs
impl WorkspaceAgentsState {
    pub fn agents(&self) -> Vec<&Agent>; // the saved order's present agents in its order, then the rest by (created_at, id)
    pub fn move_agent(&mut self, agent: AgentId, to: usize, cx: &mut Context<Self>); // saves AgentOrder; a no-op at its own index
}

// views/agents/mod.rs
actions!(…, [/* existing */, MoveAgentUp, MoveAgentDown]); // "alt-up" / "alt-down" in KEY_CONTEXT
#[derive(Clone)] pub struct AgentDrag { pub agent: AgentId, pub from: usize, pub name: SharedString } // Render: the name in a small chip
```
- **When the order is written.** Only `move_agent` writes it, as the full current list. It is never pruned at a snapshot: the list is empty before the first snapshot and would wipe the saved order. A closed agent leaves at the next move, and is never shown meanwhile.
- **The facade's mirror** (`ShellModel::agents`) keeps creation order; no view draws from it.
- **Each row and each compact marker** gets:
  - `on_drag(AgentDrag { .. })`;
  - one `on_drop::<AgentDrag>`, which calls `move_agent(drag.agent, this row's index)`;
  - `drag_over::<AgentDrag>`, which draws a 2 px line in the theme's accent on the row's top edge when `drag.from > index`, and on its bottom edge when `drag.from < index`.
- **The keys.** `MoveAgentUp` and `MoveAgentDown` move the focused row's agent by one. The focus stays on its row, which scrolls into view.

- [ ] **Step 1: Write the failing tests.**

`tests/app_state.rs`:
```rust
#[test] fn an_agent_order_is_kept_in_its_runtimes_place()
// save_key(AgentOrder) for a second runtime → file()["runtimes"][id]["agent_order"] == [uuid strings]; other keys unchanged
#[test] fn an_agent_order_skips_what_is_not_an_agent_id_and_names_each_once()
// ["<venus>", "junk", "<venus>", 7] → Some(vec![venus])
```
`tests/agents_order.rs` uses rows read top to bottom by the `y` of `agent_row_id`, and four agents created in order Mercury, Venus, Mars, Ceres:
```rust
#[gpui_kit::test] fn dragging_a_row_moves_the_agent_and_the_compact_strip_follows(cx)
// drag Mars's row onto Mercury's → [Mars, Mercury, Venus, Ceres]; compact the pane → markers in that order
#[gpui_kit::test] fn alt_up_and_alt_down_move_the_focused_row(cx)
// focus Venus's row; press "alt-up" → [Venus, Mercury, Mars, Ceres]; "alt-down" twice → [Mercury, Mars, Venus, Ceres];
// Venus's row still focused
#[gpui_kit::test] fn a_new_agent_joins_at_the_bottom_and_a_closed_one_leaves_the_order(cx)
// after a move, a Snapshot adding Pluto → Pluto last; a Snapshot without Mars → no Mars row; the next move's saved order has no Mars
#[gpui_kit::test] fn the_order_comes_back_for_its_runtime_only(cx)
// with an AppStateStore: move, reopen on the same runtime → same order; a store for another runtime → creation order
#[gpui_kit::test] fn an_order_naming_unknown_or_twice_named_agents_shows_each_agent_once(cx)
// app-state agent_order [venus, <unknown uuid>, venus] → rows [Venus, Mercury, Mars, Ceres]
```
- [ ] **Step 2: Run them and see them fail**

Run: `nice -n 10 cargo test -p smithagents-app --test app_state --test agents_order`
Expected: they fail to compile because `AppStateKey::AgentOrder`, `MoveAgentUp` and the others are undefined.
- [ ] **Step 3: Implement the key, `agents()` in order, `move_agent`, the drag, drop and line, and the two actions**, by the rules above.
- [ ] **Step 4: Run them and see them pass**

Run: the command of Step 2, then `nice -n 10 cargo test -p smithagents-app`
Expected: all pass, `agents_pane` included. Then run Clippy and expect the count unchanged.
- [ ] **Step 5: Commit**

```bash
git add -A crates/app
git commit -m "feat(app): the agents list keeps the order the person gives it"
```

---

## Self-review

- **Spec coverage.** Every section of the spec has a task:

  | Spec section | Task |
  |---|---|
  | Groups, the split button and its texts | 2 and 4 |
  | A narrow group: clip, scroll, the list button and its text | 2 |
  | Dragging: reorder, move, edge splits, stacking, an empty group closing | 1 (toolkit) and 2 (strip) |
  | Each tab's border, title and close; no question on close | 2 and 3 |
  | The toggle in the left-most group only; the empty center | 2 and 3 |
  | One place only; opening into the last-used group | 3 |
  | The tab before after a departure | 3 (close) and 4 (drop, split) |
  | Last used: strip actions and a click into a chat | 3 and 4 |
  | The active agent | 3 |
  | The side panels untouched | 4 |
  | The agents list's order | 6 |
  | Kept across restarts | 5 (layout) and 6 (order) |
  | How it is built: two areas, `ChatPanel`, renderer, model and area, saving, restoring, the center rectangle | 1 to 5 |
  | The constraints' guards | 1, 4 and 5 |
- **Types.** Two names are used under one signature throughout:
  - `GroupTabs`, `arrangement_of` and `nearest_before` are made in Task 3 and used in Tasks 4 and 5;
  - `TabStripActions::{split, drag_started}` are made in Task 2 and wired in Task 4.

  Note that `chat(agent, cx)` replaces `chat(agent)` in Task 3, together with its two test callers.
