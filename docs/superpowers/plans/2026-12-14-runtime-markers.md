# Runtime Markers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-14.** Written against `main` at `7b08f28d`; not built.
> - **Building waits for `feat/agent-programs-in-the-app` to merge.** Both plans edit `crates/app/src/view_models.rs` and `crates/app/src/views/agents/mod.rs`, the second in its later tasks. Its built tasks already change `views/workspaces/card.rs` (`vm.held` becomes `vm.marked()`, and `Marker`), `workspace_vm.rs`, `intent_vm.rs` and `workspaces.rs`.
> - The builder starts from `main` after that merge and finds code by the names given here; line numbers are `7b08f28d`'s.
> - The builder reads the clippy count on its starting commit.
> - This is the one plan of the runtime markers design (decisions 358 and 367). It builds decision 313's cue: done and stopped get fills of their own.

**Goal:** While a Workspace has two or more usable runtimes, every status dot of an agent, an intent and a runtime is drawn in its runtime's shape (circle, triangle, square, pentagon, six-point star). The selector, its menu, the popover and the start page show the shapes as a legend, and a screen reader hears the runtime. Done and stopped get fills of their own, so no state differs from another by colour alone.

**Architecture:**
- **The shape is stored per runtime.** A runtime's shape is a `shape` key of its object in `app-workspaces.json` (`workspaces.rs`). It is given at Add and at read, kept through removals, and written only while the Workspace has two or more runtimes.
- **The shape shown.** A pure function (`workspace_vm::runtime_shape`) gives the shape shown: the circle below two usable runtimes. `WorkspaceMeta` gives the shown runtime's shape and spoken words to the panes.
- **The state's fill.** `DotFill` (Solid, Ring, Half, Split) replaces `DotStyle.filled`.
- **Drawing.** One `status_dot` (moved to `views/status_dot.rs`) draws the circle with quads, as today, and the four other shapes as canvas paths from the pure geometry in `dot_shapes.rs`.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` `=0.11.0`. `canvas`, `PathBuilder`, `Path`, `ContentMask` and `Window::paint_path` all come through `gpui_kit::`, which re-exports gpui. serde_json. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-12-14-runtime-markers-design.md`, as amended by decision 367 in `.superpowers/roadmap/decisions.md`. Read with it: `docs/workspaces.md` ("The Runtime selector", "The list's file").

## Global Constraints

- **Words.** A **Workspace** groups runtimes; it is never a "Space" and never "runs" anywhere: its runtimes do. A container is never a runtime. The product's older name is never used. `crates/app/tests/vocabulary.rs` reads every sentence of the app and the guides.
- **Comments and guides** name no decision, plan, task, branch or review item.
- **The shapes, in the owner's order:** `RuntimeShape::{Circle, Triangle, Square, Pentagon, Star}`. Their texts, in the file and in ids, are `"circle"`, `"triangle"`, `"square"`, `"pentagon"` and `"star"`.
- **The geometry, for a box of `d` px** (every caller draws `d` = 8), about the box's centre, y downwards:

  | Shape | Form | Size |
  |---|---|---|
  | circle | today's quads | r = 0.5 d |
  | triangle | regular, point up | R = 0.7 d |
  | square | axis-aligned, flat top | R = 0.625 d (side 0.884 d) |
  | pentagon | regular, point up | R = 0.575 d |
  | star | 12 vertices, point up | outer R = 0.675 d at −90° + k·60°; inner R/√3 at −60° + k·60° |

  - A hole is the outline at half the size, about the box's centre.
  - Sizes are px. They do not follow the text size.
- **The fills** (`DotStyle { token, fill, dimmed }`):

  | State | Token | Fill | Dimmed |
  |---|---|---|---|
  | idle | `muted-foreground` | Ring | no |
  | working | `status-info` | Solid | no |
  | quiet | `status-info` | Solid | yes |
  | done | `status-ok` | Half | no |
  | stopped unexpectedly | `status-error` | Split | no |

  - Ring is the outline with its hole.
  - Half is the solid outline below the box's centre (`d / 2`), with the ring above it.
  - Split is the solid outline, minus an unpainted band `SPLIT_BAND` × d tall (0.25 d, 2 px), centred on the middle of the outline's height.
  - Dimmed is the dot's `opacity(0.5)`.
  - `card_dot` is Solid.
  - `intent_dot` maps its old `filled: true` to Solid and `false` to Ring. A Sent intent's dot is still its agent's `state_dot`.
- **One usable runtime: every dot is a circle**, and idle, working and quiet are drawn exactly as today. The Workspace's own dot, alert chips, sign-in marks, rail and status-bar dots and the held-queue mark stay circles always.
- **The spoken words.** These apply only while the Workspace has two or more usable runtimes, and use `runtime_in_sentence` of the shown runtime.
  - An agent's label is `"<name>, <state label>, on <runtime>"`, then the marks and the intent's title as today: "Mercury, working, on build box, Fix the zoom"; "Venus, idle, on this computer".
  - An intent card's label is `"<title>, <state>, on <runtime>"`: "Fix the zoom, Sent, on build box".
- **The guide's texts** are Task 7's, copied from the design.
- **No log and no `Debug` line holds a runtime's name or a label.** `AgentRowVm`'s `Debug` prints lengths; `Runtime`'s prints the id and kind only.
- **No change** to the daemon, the client, the core, the wire or the database. `smithagents_core::PROTOCOL` is unchanged, there is no migration, and `app-workspaces.json` stays version 1. Launching writes nothing.
- **Tests never** run a real `claude`, `agy`, `codex`, `gh`, `mise`, `ssh` or network, capture the screen, list windows, open a native dialog or launch the app. They drive the model, the view models and headless windows (`common::ui`), and no test opens the real `~/.smithagents`.
- **Kit names in tests** are imported one by one: with test-support on, a glob import brings in GPUI's `test` attribute and shadows `#[test]`.
- **The repository is public.** Use made-up values: "Studio", "build box", `build@box.example`, "Fix the zoom". No personal name, email, token, home-directory path or private repository name anywhere.
- **The six counted lints** are `unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines` and `cognitive_complexity`. No commit raises the count from the one read on the starting commit.
  - No `.unwrap()` or `.expect()` outside tests. A helper in a `tests/` file returns a `Result`, uses `unwrap_or_else(|e| panic!("…: {e}"))`, or sits in a `#[cfg(test)]` module.
  - Public functions returning a `Result` have `# Errors`.
  - No function is over about 100 lines.
  - `unsafe` stays forbidden.
- **TDD.** Each new test is seen failing on its assertion (not on a missing name: stub to compile) before the code.
- **The check before each commit**, from the worktree's root:
  - `nice -n 10 cargo fmt --all --check`.
  - Clippy with the six lints: `nice -n 10 cargo clippy --workspace --all-targets --message-format=short -- --force-warn clippy::unwrap_used --force-warn clippy::expect_used --force-warn clippy::cast_possible_wrap --force-warn clippy::missing_errors_doc --force-warn clippy::too_many_lines --force-warn clippy::cognitive_complexity`. Report the count before and after.
  - `nice -n 10 cargo test -p smithagents-app`.
  - Then the full check, `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout. Judge it by `cargo test exit 0` and the other exits it prints, never by pass counts. Run it again on `GATE BUSY`. Three unclean runs in a row: stop and report BLOCKED.
  - Where the coordinator's dispatch says the coordinator runs the full check (decision 136), the builder stops after the three commands above.
- **One commit per task**, in `git log`'s style, ending with the co-author trailer your session gives. Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or a bare `git stash`.

## Review Focus

1. **A runtime removed from the open Workspace.** With the second of two shown, its first is removed. The survivor becomes the circle and its file object loses `shape`. The open shell's dots and labels change with no switch: the panes observe `WorkspaceMeta` (Decision 2). Pinned in Task 1 (`a_removal_that_leaves_one_runtime_makes_it_the_circle`), Task 4 (`the_open_shell_s_dots_follow_the_workspace_s_runtimes`) and Task 6 (`the_label_follows_the_workspace_s_runtimes`).
2. **A hand-edited or older file.** Cases: `"shape": "hexagon"` or `3`, two runtimes with one shape, a runtime an older app added without `shape`.
   - Nothing is set aside.
   - An unreadable value is kept as it came and never written over.
   - Its runtime is drawn with the shape given at read, and a later Add counts that shape as held.
   - Pinned in Task 1 (`an_unreadable_shape_is_kept_as_it_came_and_counted`, `two_runtimes_may_share_a_shape`, `an_older_app_keeps_each_runtime_s_shape_key`).
3. **Done and stopped never differ from working by colour alone**: on every shape, in the compact marker's disc and in the light theme. Pinned in Task 2 (`no_two_states_share_a_fill_and_dimming`, `each_state_draws_its_own_fill_on_a_circle`) and Task 3 (`no_part_of_a_fill_is_too_thin`).
4. **The largest text and the compact pane.** A shape overhangs its box by up to 1.6 px. It never reaches the name, never leaves its row, and fits the compact marker's 12 px disc and the chat header's 12 px ring opening. Pinned in Task 3 (`every_vertex_is_within_seven_tenths_of_the_box_from_its_centre`) and Task 4 (`a_shape_lies_inside_its_row_at_every_text_size`).
5. **A runtime's name in labels.** It never reaches a log or a `Debug` line. It is spoken only with two or more usable runtimes, and a kept runtime does not count toward the two. Pinned in Task 6 (`a_row_s_debug_line_holds_no_runtime_name`, `a_runtime_is_spoken_only_with_two_usable_runtimes`).

## Decisions made while planning

Each says what is built and what it costs if wrong.

1. **`status_dot` moves out of `views/agents/mod.rs`** into a new `views/status_dot.rs`, with `DIMMED` and the new `dot_look_id`. All callers import it from there.
   - Why: it is drawn by five views; it grows a canvas and two quad layouts; and `agents/mod.rs` is also edited by agent programs in the app.
   - If wrong: one import path.
2. **The agents pane, the Intents pane and the chat view observe `WorkspaceMeta`** (`cx.observe(&services.meta, |_, _, cx| cx.notify())`), as each already observes every other service it reads in render.
   - GPUI may also redraw a window when an entity it read notifies, but the panes sit inside the Kit's dock and tab panels, which this plan did not read. So the observes are built rather than relied on.
   - Task 4's test pins the outcome only: the tests force each frame with `render_frame`.
   - If wrong: three lines that cost one notify each.
3. **How the tests read a fill.** gpui's `Window::insert_quad` splits a rounded quad into its largest interior rectangle and four strips around it, each strip the whole quad masked to the strip. So a ring's band is read by its border colour and its hole reads the surface, as `agents_pane.rs`'s `dot_quads` does. Task 2 adds `paint_at` (a quad's border colour where it has a border, else its background) and reads five points of each 8 px dot. Each point lies clearly inside a strip or inside the interior.
   - A path's colour is not readable headlessly. The four other shapes are tested by their hook id (`dot_look_id`) and by no quad being painted where the circle's would be.
   - If wrong: a painted-path reader in the Kit's test support, not available in 0.11.0.
4. **`outline(Circle, _)` is empty**: the circle is quads. If wrong: none.
5. **The spoken words come from a new `WorkspaceMeta::shown_in_sentence()`** (`Some` only with two or more usable runtimes), beside the design's `shown_shape()`. If wrong: one accessor.
6. **The first save after this version writes `shape`** for each runtime of every Workspace with two or more runtimes; the design says so. An existing test fails only because a saved object of such a Workspace now ends with `"shape"`: it takes the key in its expected value. Any other failure is real.
7. **A removal that leaves one runtime** makes it `Circle` when that runtime is usable. When the one left is kept, nothing changes, since its object is kept as read. If wrong: none, since a kept runtime draws no dot.
8. **The legend's hooks.**
   - A selector menu row's shape is a `status_dot` with id `runtime_choice_dot_id(key)` (`"runtime-choice-dot-<key>"`), before its label.
   - The page's runtime row and the popover's first line hold theirs inside their own ids.
   - A kept row in the menu starts with an empty 8 px box, so the names line up. A kept row on the page has no box.
9. **The manual check goes in a new `## Manual check before release (for testers)`** at the end of `docs/workspaces.md`, listed in its Contents, as `docs/limits.md` has one. The design named the check, not its place.

---

### Task 1: The shape stored per runtime

**Files:**
- Modify `crates/app/src/workspaces.rs`:
  - the module doc (~36-50: a runtime's keys of every kind);
  - the key constants (~160-190): `RUNTIME_SHAPE: &str = "shape"`;
  - the new `RuntimeShape`, `next_shape`, `Runtime.shape` and `RuntimeEntry::shape`, and `Runtime::first_of`;
  - `WorkspaceList::add`, `add_runtime`, `remove_runtime`;
  - `RuntimeReader::read` (~1827) and `RuntimeReader::workspace`;
  - `list_file` and `runtime_value` (~2091-2172).
- Modify `crates/app/src/workspace_vm.rs`: the `Runtime` literal in `shown_name_at` (~614) takes `shape: RuntimeShape::Circle`.
- Test: `crates/app/tests/workspace_runtimes.rs` (its `load`, `saved`, `studio_with`, `build_box` and `ssh_json` helpers) and `crates/app/tests/workspaces_older_app.rs` (its frozen `older_app`).
- Modify: `crates/app/tests/sign_ins_vm.rs` (the `Runtime` literal ~972), and existing expectations as Decision 6 says.

**Interfaces:**
- Produces:

```rust
// crates/app/src/workspaces.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuntimeShape { Circle, Triangle, Square, Pentagon, Star }
impl RuntimeShape {
    pub const ORDER: [RuntimeShape; 5]; // Circle, Triangle, Square, Pentagon, Star
    pub fn as_str(self) -> &'static str; // "circle" | "triangle" | "square" | "pentagon" | "star"
    pub fn parse(text: &str) -> Option<Self>; // exactly those five texts
}
/// The shape of ORDER held fewest times in `held`, the first in ORDER among ties
/// (so the first not held while one is free).
pub fn next_shape(held: impl IntoIterator<Item = RuntimeShape>) -> RuntimeShape;
pub struct Runtime { /* as today, then */ pub shape: RuntimeShape }
impl RuntimeEntry {
    /// Known: its shape. Kept: its raw object's `shape` when one of the five texts.
    pub fn shape(&self) -> Option<RuntimeShape>;
}
```

- [ ] **Step 1: Write the failing tests** in `workspace_runtimes.rs`. The file already has a helper named `shape`, so name new helpers `shape_of` and `shapes_of`.
  - `the_shapes_are_given_in_the_owners_order`:
    - `next_shape([])` is `Circle`, `next_shape([Circle])` is `Triangle`, and `next_shape([Circle, Square])` is `Triangle`.
    - All five held gives `Circle`; all five plus `Circle` gives `Triangle`.
    - `[Triangle, Triangle, Circle, Square, Pentagon, Star]` gives `Circle`.
    - `parse(s.as_str()) == Some(s)` for each shape; `parse("hexagon")`, `parse("Circle")` and `parse("")` are `None`.
  - `an_added_runtime_takes_the_next_shape`:
    - On `load(file(vec![studio()]))`, two `add_runtime` calls give `Triangle` then `Square`.
    - In `saved(&list)`, the `runtime` object's last key is `"shape": "circle"`, and the `more_runtimes` items end with `"triangle"` and `"square"`.
  - `a_file_without_shapes_reads_them_in_order_and_writes_them_at_the_next_save`:
    - Studio with three usable runtimes and no `shape` reads `[Circle, Triangle, Square]`.
    - `saved` puts `"shape"` last in each runtime object.
    - `load(saved)` reads the same shapes.
  - `a_one_runtime_workspace_is_written_without_a_shape`:
    - `saved(&load(f))` equals `f` for a file of `studio()` alone.
    - `WorkspaceList::add` gives its runtime `Circle`, and the saved entry has no `shape`.
    - A lone runtime whose object says `"shape": "star"` reads `Circle` and is saved without `shape`. One saying `"hexagon"` reads `Circle` and keeps `"hexagon"`.
    - Then `add_runtime` gives `Triangle`, so an Add never changes the look of the runtime already there.
  - `removing_the_first_runtime_keeps_every_other_shape`: three runtimes read as circle, triangle and square. After `remove_runtime` of the first, the runtime now in `runtime` keeps `"triangle"` and the next keeps `"square"`.
  - `a_removal_that_leaves_one_runtime_makes_it_the_circle`:
    - Two runtimes (circle, triangle); remove the first. The survivor's `shape` is `Circle`, and its saved object has no `shape`.
    - Then `add_runtime` gives `Triangle`.
  - `a_sixth_runtime_repeats_the_shapes_fewest_first`: five `add_runtime` calls on one runtime give `[Circle, Triangle, Square, Pentagon, Star, Circle]`.
  - `an_unreadable_shape_is_kept_as_it_came_and_counted`:
    - The runtimes in order are: no `shape`, `"shape": "hexagon"`, `"shape": "triangle"`.
    - Read: `[Circle, Square, Triangle]`. The readable values are held first; then the others are given in order.
    - Saved: the first gains `"circle"`, the second keeps `"hexagon"` byte for byte, and the third keeps `"triangle"`.
    - `add_runtime` then gives `Pentagon`.
    - The same with `"shape": 3` in the second place.
  - `a_kept_runtimes_shape_counts_as_held`:
    - A first runtime with no `shape`, then a runtime of kind `"orbital"` with `"shape": "circle"`. The first reads `Triangle`, and `RuntimeEntry::shape` of the kept one is `Some(Circle)`.
    - `add_runtime` then gives `Square`. The kept object is saved exactly as read.
  - `two_runtimes_may_share_a_shape`: two runtimes both `"star"` read `[Star, Star]` and are saved as they came.

  In `workspaces_older_app.rs`:
  - `an_older_app_keeps_each_runtime_s_shape_key`: this version saves Studio with two runtimes (with shapes). `older_app` reads it, edits a name, removes the first and writes.
    - The survivor's object still holds its `"triangle"`, at its place.
    - This version reads that lone survivor as `Circle`, and an `add_runtime` then gives `Triangle`.
  - A runtime the older app adds has no `shape`; this version reads it as `next_shape` of the others.
- [ ] **Step 2: Run them:** `nice -n 10 cargo test -p smithagents-app --test workspace_runtimes --test workspaces_older_app`. Expected: the new tests fail on their assertions.
- [ ] **Step 3: Implement.**
  - **`next_shape`:** count each shape of `held`; return the first of `ORDER` with the least count.
  - **`Runtime::first_of`** gives `Circle`.
  - **`add`** keeps `first_of`'s `Circle`.
  - **`add_runtime`** gives `next_shape(listed.runtimes.iter().filter_map(RuntimeEntry::shape))`.
  - **`remove_runtime`:** when the runtimes left are exactly one usable runtime, its `shape` becomes `Circle`.
  - **`RuntimeReader::read`:**
    - A `shape` that is one of the five texts is the runtime's, and `RUNTIME_SHAPE` is pushed to `own`.
    - An absent or other value is not own, so `kept_layout` keeps another value in place.
    - Mark the runtime as needing a shape.
  - **`RuntimeReader::workspace`**, after all runtimes are read:
    - When the Workspace's runtimes are exactly one usable runtime (the condition of `remove_runtime`'s rule), its shape is `Circle`, whatever its object says.
    - Else `held` = every readable shape of the Workspace, Known and Kept (`RuntimeEntry::shape`).
    - Then, for each usable runtime that needs one, in order: give it `next_shape(held)` and push that to `held`.
  - **`list_file`** passes `several = workspace.runtimes().len() >= 2` to `runtime_value`.
  - **`runtime_value`** appends `(RUNTIME_SHAPE, value)` last in both orders. Its value is `Some(shape.as_str())` only when `several` is true and the runtime's kept layout does not hold `shape` as a key it does not own; else `None`.
    - Why: `filled` writes a `Some` over an unknown key.
    - With `None`, `filled` removes an own key and leaves an unknown one.
  - **The module doc:** five keys of every kind; `shape` is written only while its Workspace has two or more runtimes; any other value is kept as it came.
- [ ] **Step 4: Run** the two test binaries, then `nice -n 10 cargo test -p smithagents-app`. Apply Decision 6 to expectations, and only that.
- [ ] **Step 5: Check and commit.** Run the check (Global Constraints). Commit: `feat(app): each runtime keeps a shape in the list of Workspaces`.

### Task 2: The state's fill, on the circle

**Files:**
- Create `crates/app/src/views/status_dot.rs`: `status_dot` moved from `views/agents/mod.rs` (~905-921), with `DIMMED`; `dot_look_id`.
- Modify `crates/app/src/views/mod.rs`: add `pub mod status_dot;`.
- Modify `crates/app/src/view_models.rs` (~337-380):
  - add `DotFill` and `SPLIT_BAND`; `DotStyle.fill` replaces `filled`;
  - `state_dot` follows the fills table;
  - `DotStyle`'s doc says "fill", not "shape".
- Modify `crates/app/src/intent_vm.rs` (`intent_dot` ~319) and `crates/app/src/workspace_vm.rs` (`card_dot` ~1115).
- Modify the importers of `status_dot`:
  - `views/agents/mod.rs`, whose module doc (~24) says "The status dot's fill is a second cue next to its color", and lists the five fills;
  - `views/chat/header.rs`, `views/intents/list.rs`, `views/workspaces/card.rs`.
- Test:
  - `crates/app/tests/common/ui.rs`: `paint_at`, `below_centre`.
  - `crates/app/tests/view_models.rs` (~550-584), `crates/app/tests/intent_vm.rs` (`dot` helper ~24), `crates/app/tests/workspace_vm.rs` (~1284).
  - `crates/app/tests/agents_pane.rs`, `crates/app/tests/intents_pane.rs`, `crates/app/tests/chat_ui.rs`.

**Interfaces:**
- Consumes: `RuntimeShape` (Task 1).
- Produces:

```rust
// crates/app/src/view_models.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DotFill { Solid, Ring, Half, Split }
impl DotFill { pub fn as_str(self) -> &'static str } // "solid" | "ring" | "half" | "split"
/// Split's unpainted band, as a share of the dot's box.
pub const SPLIT_BAND: f32 = 0.25;
pub struct DotStyle { pub token: &'static str, pub fill: DotFill, pub dimmed: bool }
// crates/app/src/views/status_dot.rs
pub(crate) fn status_dot(style: DotStyle, size: f32, color: Hsla) -> Div; // same signature as today
/// "dot-<shape>-<fill>", e.g. "dot-circle-half": the id of the child that draws the dot.
pub fn dot_look_id(shape: RuntimeShape, fill: DotFill) -> ElementId;
// crates/app/tests/common/ui.rs
/// The topmost quad over `at`: its border colour when it has a border, else its background.
pub fn paint_at(window: &gpui_kit::Window, at: Point<Pixels>) -> Background;
/// A quarter of `dot`'s height below its centre: painted in every fill but Ring.
pub fn below_centre(dot: Bounds<Pixels>) -> Point<Pixels>;
```

- [ ] **Step 1: Write the failing tests.**
  - **In `view_models.rs`:**
    - `each_state_has_its_fill` replaces today's table test: the fills table exactly, e.g. `state_dot(StateKind::Done) == DotStyle { token: "status-ok", fill: DotFill::Half, dimmed: false }`.
    - `no_two_states_share_a_fill_and_dimming` replaces the `hollow` check: over all pairs of the five kinds, `(fill, dimmed)` differ.
  - **In `intent_vm.rs`:** the `dot` helper takes a `DotFill`. Complete is Ring, Queued and Resolved are Solid and dimmed, the three Draft phases are Solid, and Sent without an agent is Ring. Sent with a Done agent is `state_dot(Done)` (Half).
  - **In `workspace_vm.rs` ~1284:** `dot.fill == DotFill::Solid && !dot.dimmed`.
  - **In `agents_pane.rs`, `each_state_draws_its_own_fill_on_a_circle`:**
    - Set up one runtime, five unselected agents (Idle, Working, Quiet, Done, Dead).
    - Each row's dot holds `dot_look_id(RuntimeShape::Circle, fill)`.
    - Read `paint_at` at five points of its 8 px box: top (4, 1), upper (4, 3.5), lower (4, 4.5), bottom (4, 7) and side (1, 3.5), in px from the box's top-left.
    - Expected, where T is the state's token (quiet: `token.opacity(0.5)`) and S is the surface (`todays_surface(&native, Region::LeftPane)`):

      | Fill | top | upper | lower | bottom | side |
      |---|---|---|---|---|---|
      | Solid | T | T | T | T | T |
      | Ring | T | S | S | T | T |
      | Half | T | S | T | T | T |
      | Split | T | S | S | T | S |

    - The same in the compact pane: each marker's dot, with S the marker's disc colour.
    - The same again for Done and Dead after switching to the light theme, as `a_theme_switch_recolors_the_row_accents` switches.
  - **In `intents_pane.rs`, `a_done_agent_s_card_dot_is_half_filled`:** the card holds `dot_look_id(Circle, Half)`.
  - **In `chat_ui.rs`, `a_stopped_agent_s_header_dot_is_split`:** inside `CHAT_RING_ID`, `dot_look_id(Circle, Split)`.
  - **Read `below_centre(dot)`, not `dot.center()`,** in the three tests that read a done or stopped dot's centre:
    - `agents_pane.rs`'s `a_row_paints_its_agent_color_and_its_status_token`;
    - `agents_pane.rs`'s `the_compact_strip_shows_a_marker_per_agent_and_nothing_overflows_it`;
    - `intents_pane.rs`'s `a_card_shows_slug_title_meta_and_preview`.
- [ ] **Step 2: Run:** `nice -n 10 cargo test -p smithagents-app --test view_models --test intent_vm --test workspace_vm --test agents_pane --test intents_pane --test chat_ui`. Expected: the new tests fail on fills and points.
- [ ] **Step 3: Implement.**
  - **`state_dot`, `intent_dot` and `card_dot`** follow the tables.
  - **`status_dot`** keeps its outer `div` (`flex_none`, the box, `opacity(DIMMED)` when dimmed). It holds one child with `.id(dot_look_id(RuntimeShape::Circle, style.fill)).test_support()`, which fills the box:
    - **Solid:** the child is `rounded_full().bg(color)`. Today's quad.
    - **Ring:** the child is `rounded_full().border_2().border_color(color)`. Today's ring.
    - **Half:** the child is `relative()` with two `absolute`, `overflow_hidden`, full-width boxes:
      - one over the top `size / 2`, holding the ring div at top 0;
      - one over the bottom `size / 2`, holding the disc div at top `−size / 2`.
      - Each div is full size and `absolute`.
    - **Split:** the same with the disc in both boxes. Let `band = SPLIT_BAND * size`.
      - The top box is `size / 2 − band / 2` tall, with the disc at top 0.
      - The bottom box starts at `size / 2 + band / 2`, with the disc at top `−(size / 2 + band / 2)`.
  - **`paint_at`:** `quad_at`, then `Background::from(quad.border_color)` when any of `quad.border_widths` is over 0, else `quad.background`.
- [ ] **Step 4: Run** the binaries of Step 2, then `nice -n 10 cargo test -p smithagents-app` (the existing `idle_is_a_hollow_ring_and_working_a_filled_dot` passes unchanged).
- [ ] **Step 5: Check and commit.** Run the check. Commit: `feat(app): done and stopped get fills of their own in the status dot`.

### Task 3: The shapes' geometry

**Files:**
- Create `crates/app/src/dot_shapes.rs` (pure: no GPUI); Modify `crates/app/src/lib.rs` (`pub mod dot_shapes;`).
- Test: Create `crates/app/tests/dot_shapes.rs`.

**Interfaces:**
- Consumes: `RuntimeShape` (Task 1), `SPLIT_BAND` (Task 2).
- Produces:

```rust
// crates/app/src/dot_shapes.rs: points are [x, y] in px from the box's top-left, y downwards.
/// The closed outline of `shape` in a box of `size` px, about the box's centre; empty for the circle.
pub fn outline(shape: RuntimeShape, size: f32) -> Vec<[f32; 2]>;
/// The outline at half the size, about the box's centre (the ring's hole); empty for the circle.
pub fn hole(shape: RuntimeShape, size: f32) -> Vec<[f32; 2]>;
/// The outline's top and bottom (the circle's: 0 and `size`).
pub fn extent(shape: RuntimeShape, size: f32) -> (f32, f32);
/// Split's unpainted band, top and bottom: SPLIT_BAND × size tall, centred on the middle of the extent.
pub fn band(shape: RuntimeShape, size: f32) -> (f32, f32);
```

The vertices, with `c = size / 2`:
- **Triangle, pentagon:** vertex k of n is at `c + R(cos θ, sin θ)`, θ = −90° + k·360°/n, with the R of the geometry table.
- **Square:** corners at θ = −135° + k·90°, with R = 0.625 size.
- **Star:** outer points at θ = −90° + k·60° (R = 0.675 size), alternating with inner points at θ = −60° + k·60° (R/√3).

- [ ] **Step 1: Write the failing tests** (`d = 8.0`, `c = [4.0, 4.0]`, tolerance 1e-3 d):
  - `each_shape_has_its_vertices`: the lengths are `[0, 3, 4, 5, 12]` in `ORDER`.
  - `every_vertex_is_within_seven_tenths_of_the_box_from_its_centre`: every vertex has `dist(p, c) <= 0.7 * d`.
  - `each_shape_is_about_the_circle_s_area`: the shoelace area over `π (d/2)²` is in `0.80..=1.01` for each non-circle (triangle ≈ 0.81).
  - `the_square_has_a_flat_top_and_the_others_a_point_up`:
    - The square's two least-y vertices share y.
    - The triangle, pentagon and star each have exactly one least-y vertex, at x = c.
  - `the_hole_is_the_outline_halved_about_the_centre`: `hole[i] == c + (outline[i] − c) / 2`.
  - `split_s_band_is_a_quarter_of_the_box_on_the_middle_of_the_height`:
    - `bottom − top == 0.25 d`.
    - The band's middle is the extent's middle: `d/2` for the square and star, `d/2 − 0.175 d` for the triangle, `d/2 − 0.055 d` for the pentagon (±0.01 d).
  - `no_part_of_a_fill_is_too_thin`. For each non-circle:
    - `band.top − extent.top >= 0.3 d` and `extent.bottom − band.bottom >= 0.3 d`;
    - `extent.bottom − d/2 >= 0.35 d` (Half's filled part; the triangle's is exactly 0.35 d);
    - `d/2 − hole's least y >= 0.2 d` (the hole's upper part shows above Half's cut).
- [ ] **Step 2: Run:** `nice -n 10 cargo test -p smithagents-app --test dot_shapes`. Expected: fail.
- [ ] **Step 3: Implement** the four functions.
- [ ] **Step 4: Run** it again: pass.
- [ ] **Step 5: Check and commit.** Run the check. Commit: `feat(app): the geometry of the runtimes' dot shapes`.

### Task 4: The runtime's shape on the agents', chat's and intents' dots

**Files:**
- Modify `crates/app/src/views/status_dot.rs`: `status_dot` takes `shape`; the four shapes on a canvas.
- Modify `crates/app/src/workspace_vm.rs`: `runtime_shape`.
- Modify `crates/app/src/shell_state/domains.rs`: `WorkspaceMeta::shown_shape` (~186-262).
- Modify `crates/app/src/view_models.rs`: `AgentRowVm.shape`; `agent_rows_from` (~484); `agent_rows` (~476) passes `Circle`.
- Modify `crates/app/src/intent_vm.rs`: `IntentCardVm.shape`; `intent_cards_for` (~398); `intent_cards` passes `Circle`.
- Modify the views:
  - `views/agents/mod.rs`: rows ~649 and markers ~757 pass `row.shape`; `agent_rows_from`'s call ~813 passes `services.meta.read(cx).shown_shape()`; its constructor (~307) observes `services.meta`.
  - `views/intents/list.rs` (~55, ~206); `views/intents/mod.rs` (~236-248) observes `services.meta`.
  - `views/chat/header.rs` (`header` gains `shape`) and `views/chat/mod.rs` (its caller passes `shown_shape()`; ~340-367 observes `services.meta`).
  - `views/workspaces/card.rs`: its three `status_dot` calls pass `RuntimeShape::Circle` until Task 5.
- Test:
  - `crates/app/tests/common/ui.rs`: `studio_of_two`.
  - `crates/app/tests/workspace_vm.rs`; `crates/app/tests/view_models.rs` (eight `agent_rows_from` calls gain `RuntimeShape::Circle`); `crates/app/tests/intent_vm.rs`.
  - `crates/app/tests/agents_pane.rs`, `crates/app/tests/intents_pane.rs`, `crates/app/tests/chat_ui.rs`, `crates/app/tests/text_scale.rs`.

**Interfaces:**
- Consumes: Task 1 (`RuntimeShape`, `Runtime.shape`, `Workspace::usable`, `WorkspaceList::remove_runtime`, `RuntimeEntry::reference`); Task 2 (`DotFill`, `dot_look_id`, `SPLIT_BAND`, `paint_at`); Task 3 (`outline`, `hole`, `extent`, `band`).
- Produces:

```rust
// crates/app/src/views/status_dot.rs
pub(crate) fn status_dot(style: DotStyle, shape: RuntimeShape, size: f32, color: Hsla) -> Div;
// crates/app/src/workspace_vm.rs
/// Circle while `workspace` has fewer than two usable runtimes (`selector_vm`'s test), else that runtime's shape.
pub fn runtime_shape(workspace: &Workspace, id: &RuntimeId) -> RuntimeShape;
// crates/app/src/shell_state/domains.rs
impl WorkspaceMeta { pub fn shown_shape(&self) -> RuntimeShape } // Circle before set_workspace
// crates/app/src/view_models.rs
pub struct AgentRowVm { /* as today, and */ pub shape: RuntimeShape }
pub fn agent_rows_from<'a>(agents: impl IntoIterator<Item = &'a Agent>, selected: Option<AgentId>,
    tabs: &[AgentId], intent_title: impl Fn(IntentId) -> Option<String>, shape: RuntimeShape) -> Vec<AgentRowVm>;
// crates/app/src/intent_vm.rs
pub struct IntentCardVm { /* as today, and */ pub shape: RuntimeShape }
pub fn intent_cards_for(intents: &[&Intent], agents: &[&Agent], filter: IntentFilterChoice,
    now: DateTime<FixedOffset>, shape: RuntimeShape) -> Vec<IntentCardVm>;
// crates/app/tests/common/ui.rs
/// Studio, loaded from a scratch file as workspace_runtimes.rs's `load` does: this computer, then
/// "build box" (ssh, build@box.example), neither with a shape, so the circle and the triangle.
pub fn studio_of_two() -> (WorkspaceList, WorkspaceId, RuntimeId, RuntimeId);
```

- [ ] **Step 1: Write the failing tests.**
  - **In `workspace_vm.rs`, `a_runtime_s_shape_shows_only_with_two_usable_runtimes`:**
    - With one runtime, `Circle`.
    - With `studio_of_two`'s runtimes, `[Circle, Triangle]`.
    - One usable runtime stored as `"square"` beside a kept `"orbital"` one is `Circle`.
  - **In `view_models.rs` and `intent_vm.rs`:** `a_row_carries_the_shape_it_is_given` and `a_card_carries_the_shape_it_is_given`, with `Triangle`.
  - **In `agents_pane.rs`, `the_second_runtime_s_dots_are_its_shape`.** Set `studio_of_two`'s Workspace on `services().meta`, showing build box, as `hovering_a_row_shows_its_runtime_s_name` sets one.
    - A working agent's row holds `dot_look_id(Triangle, Solid)`; a done agent's holds `dot_look_id(Triangle, Half)`; the compact markers hold the same.
    - `paint_at(dot.center())` is the surface: no circle's quad is painted.
    - Showing this computer instead gives `dot_look_id(Circle, Solid)` and `status-info` at the centre.
  - **In `agents_pane.rs`, `the_open_shell_s_dots_follow_the_workspace_s_runtimes`:**
    - With build box shown, the row holds `dot-triangle-solid`.
    - Remove the first runtime from the list (`WorkspaceList::remove_runtime`, `RuntimeEntry::reference(0)`) and `set_workspace` the result. After a frame, the row holds `dot-circle-solid`.
  - **In `intents_pane.rs` and `chat_ui.rs`:** with build box shown, a card holds `dot_look_id(Triangle, …)`, and so does the chat header's ring (`CHAT_RING_ID`).
  - **In `text_scale.rs`, `a_shape_lies_inside_its_row_at_every_text_size`.** At the smallest and the largest text size, with build box shown:
    - the region `dot.center() ± 5.6 px` (0.7 × 8 px) lies inside the row;
    - that region's right edge is left of the name's left edge.
- [ ] **Step 2: Run:** `nice -n 10 cargo test -p smithagents-app --test workspace_vm --test view_models --test intent_vm --test agents_pane --test intents_pane --test chat_ui --test text_scale`. Expected: fail.
- [ ] **Step 3: Implement.**
  - **The circle** keeps Task 2's quads.
  - **Another shape:** the child `dot_look_id(shape, fill)` is `relative`. It holds `canvas(|_, _, _| (), paint).absolute().inset_0()`, which paints in its bounds' coordinates:
    - **Solid:** one path of `outline`.
    - **Ring:** `outline` and `hole` as two closed sub-paths of one `PathBuilder::fill()` (even-odd).
    - **Half:** the Ring path under `window.with_content_mask(Some(ContentMask { bounds: above }), …)`, and the Solid path under one for `below`. `above` spans from `extent.top` to `size / 2`, and `below` from `size / 2` to `extent.bottom`.
    - **Split:** the Solid path twice, under masks above and below `band`.
    - Every mask spans `c ± 0.7 size` across, so the overhang is never cut.
    - A path that fails to `build()` paints nothing; there is no `unwrap`.
    - The colour is `color`. The outer div's `opacity(DIMMED)` reaches `paint_path`.
  - **`agent_rows_from` and `intent_cards_for`** put `shape` on every row and card.
  - **The views** read `WorkspaceMeta` in render, and each of the three observes it: `cx.observe(&services.meta, |_, _, cx| cx.notify())` beside its other observes (Decision 2).
- [ ] **Step 4: Run** Step 2's binaries, then `nice -n 10 cargo test -p smithagents-app`.
- [ ] **Step 5: Check and commit.** Run the check. Commit: `feat(app): an agent's and an intent's dot takes its runtime's shape`.

### Task 5: The legend: the selector, its menu, the popover and the start page

**Files:**
- Modify `crates/app/src/workspace_vm.rs`:
  - `CardVm.shape` (~1133), filled by `card_vm` (~1310);
  - `SelectorRowVm.shape` (~1198), filled by `selector_vm` (~1220);
  - `RuntimeRowVm.shape` (~772), filled by `runtime_row` (~982) from its caller.
- Modify `crates/app/src/views/workspaces/card.rs`:
  - `runtime_selector`'s dot takes `vm.shape`;
  - `Marker` gains `shape` (its `runtime` constructor `vm.shape`, the other two `Circle`), used for its dot;
  - `build_selector_menu` takes the muted colour and draws each row's shape;
  - `InfoLine` gains `shape`, set by `info_lines` and drawn by `info_popover`;
  - the new `runtime_choice_dot_id`.
- Modify `crates/app/src/views/workspaces/mod.rs`: `runtime_row` (~1123) draws `runtime.shape` before the line.
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/several_runtimes.rs` (its `two_runtimes()` fixture: Laptop on this computer, build box, a kept `orbital` runtime).

**Interfaces:**
- Consumes: Task 4 (`status_dot` with a shape, `runtime_shape`); Task 2 (`DotStyle`, `DotFill`, `dot_look_id`).
- Produces:

```rust
// crates/app/src/workspace_vm.rs
pub struct CardVm { /* as today, and */ pub shape: Option<RuntimeShape> }        // Some(runtime_shape) with 2+ usable
pub struct SelectorRowVm { /* as today, and */ pub shape: Option<RuntimeShape> } // Some for a usable row, None for a kept one
pub struct RuntimeRowVm { /* as today, and */ pub shape: Option<RuntimeShape> }  // Some for a usable runtime of a Workspace with 2+ usable
// crates/app/src/views/workspaces/card.rs
pub fn runtime_choice_dot_id(key: &str) -> ElementId; // "runtime-choice-dot-<key>"
```

The legend's dot is 8 px, `DotStyle { token: "muted-foreground", fill: DotFill::Solid, dimmed: false }`, in the muted colour. Its gap to the text is the line's own (`gap_2`, as the card's line has).

- [ ] **Step 1: Write the failing tests.**
  - **In `workspace_vm.rs`, `the_legend_carries_shapes_only_with_two_usable_runtimes`:**
    - With one runtime: `card_vm(..).shape == None`, `selector_vm` is `None`, and every page row's `shape` is `None`.
    - With `two_runtimes()`'s Studio showing build box: the card's shape is `Some(Triangle)`, the selector rows' shapes are `[Some(Circle), Some(Triangle), None]`, and the page rows' are `[Some(Circle), Some(Triangle), None]`.
    - One usable runtime beside a kept one gives `None` everywhere.
  - **In `several_runtimes.rs`, `the_selector_its_menu_and_the_popover_show_the_runtime_s_shape`.** With build box shown:
    - Inside `CARD_RUNTIME_ID`, `dot_look_id(Triangle, Solid)`.
    - Inside the Workspace's button (`CARD_DOT_ID`), `dot_look_id(Circle, Solid)`.
    - The menu open: inside `runtime_choice_dot_id(<laptop's key>)`, `dot-circle-solid`; inside build box's, `dot-triangle-solid`. The kept row's label (`runtime_choice_id`) starts at the same x as build box's.
    - The popover open: inside `RUNTIME_INFO_ID`, `dot-triangle-solid`; its accessible description is the same text as before.
  - **In `several_runtimes.rs`, `the_compact_card_s_runtime_marker_shows_the_runtime_s_shape`:** inside `CARD_RUNTIME_MARKER_ID`, `dot-triangle-solid`; inside `CARD_MARKER_ID`, `dot-circle-solid`.
  - **In `several_runtimes.rs`, `the_page_s_runtime_rows_start_with_their_shapes`:** inside `runtime_row_id(studio, key)`, the row's `dot_look_id(shape, Solid)`. Main's one row holds none.
- [ ] **Step 2: Run:** `nice -n 10 cargo test -p smithagents-app --test workspace_vm --test several_runtimes`. Expected: fail.
- [ ] **Step 3: Implement** as the Files list says.
  - A menu row's element is an `h_flex` holding the shape (`status_dot(..).id(runtime_choice_dot_id(key)).test_support()`) or, for a kept row, an empty `div().flex_none().size(px(8.))`, then today's `Label` with `runtime_choice_id(key)`.
  - The popover's first line is the shape then its text, when `vm.shape` is `Some`.
  - `info_description` is unchanged: the shape has no words.
- [ ] **Step 4: Run** Step 2's binaries, then `nice -n 10 cargo test -p smithagents-app`.
- [ ] **Step 5: Check and commit.** Run the check. Commit: `feat(app): the runtime selector, its menu, the popover and the start page show each runtime's shape`.

### Task 6: The runtime, spoken

**Files:**
- Modify `crates/app/src/workspace_vm.rs`: `runtime_spoken`.
- Modify `crates/app/src/shell_state/domains.rs`: `WorkspaceMeta::shown_in_sentence`.
- Modify `crates/app/src/view_models.rs`: `agent_rows_from` and `agent_label` (~524).
- Modify `crates/app/src/intent_vm.rs`: `intent_cards_for` and `card` (the label).
- Modify `views/agents/mod.rs` and `views/intents/list.rs`: they pass `meta.shown_in_sentence().as_deref()`.
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/view_models.rs` (the eight calls gain `None`), `crates/app/tests/intent_vm.rs`, `crates/app/tests/agents_pane.rs`, `crates/app/tests/intents_pane.rs`.

**Interfaces:**
- Consumes: Task 4 (`agent_rows_from`, `intent_cards_for` with `shape`, `studio_of_two`); `runtime_in_sentence` (`workspace_vm.rs` ~625).
- Produces:

```rust
// crates/app/src/workspace_vm.rs
/// `runtime_in_sentence` of the runtime while `workspace` has two or more usable runtimes; else None.
pub fn runtime_spoken(workspace: &Workspace, id: &RuntimeId) -> Option<String>;
// crates/app/src/shell_state/domains.rs
impl WorkspaceMeta { pub fn shown_in_sentence(&self) -> Option<String> } // None before set_workspace
// crates/app/src/view_models.rs
pub fn agent_rows_from<'a>(agents: impl IntoIterator<Item = &'a Agent>, selected: Option<AgentId>,
    tabs: &[AgentId], intent_title: impl Fn(IntentId) -> Option<String>, shape: RuntimeShape,
    runtime: Option<&str>) -> Vec<AgentRowVm>;
fn agent_label(name: &str, kind: StateKind, runtime: Option<&str>, marks: &[AgentMark], title: Option<&str>) -> String;
// crates/app/src/intent_vm.rs
pub fn intent_cards_for(intents: &[&Intent], agents: &[&Agent], filter: IntentFilterChoice,
    now: DateTime<FixedOffset>, shape: RuntimeShape, runtime: Option<&str>) -> Vec<IntentCardVm>;
```

- [ ] **Step 1: Write the failing tests.**
  - **In `workspace_vm.rs`, `a_runtime_is_spoken_only_with_two_usable_runtimes`:**
    - With `studio_of_two`, this computer is `Some("this computer")` and build box is `Some("build box")`.
    - One usable runtime beside a kept one is `None`.
  - **In `view_models.rs`, `the_runtime_follows_the_state_in_a_row_s_label`.** Mercury, working, with the intent "Fix the zoom":
    - `Some("build box")` gives `"Mercury, working, on build box, Fix the zoom"`.
    - `None` gives today's `"Mercury, working, Fix the zoom"`.
    - With a container agent, the mark's label follows "on build box".
  - **In `view_models.rs`, `a_row_s_debug_line_holds_no_runtime_name`:** `format!("{row:?}")` does not contain `"build box"`.
  - **In `intent_vm.rs`, `the_runtime_follows_the_state_in_a_card_s_label`:** `"Fix the zoom, Sent, on build box"`; with `None`, `"Fix the zoom, Sent"`.
  - **In `agents_pane.rs`, `the_label_follows_the_workspace_s_runtimes`.** With `studio_of_two` showing build box:
    - The row's accessibility label (`find(agent_row_id(..)).label()`) is `"Mercury, working, on build box"`, and so is the compact marker's.
    - After the same removal as Task 4's `the_open_shell_s_dots_follow_the_workspace_s_runtimes`, it is `"Mercury, working"`.
  - **In `intents_pane.rs`:** the card's label with build box shown.
- [ ] **Step 2: Run:** `nice -n 10 cargo test -p smithagents-app --test workspace_vm --test view_models --test intent_vm --test agents_pane --test intents_pane`. Expected: fail.
- [ ] **Step 3: Implement:** `", on {runtime}"` goes right after the state, before the marks and the title, in both labels.
- [ ] **Step 4: Run** Step 2's binaries, then `nice -n 10 cargo test -p smithagents-app`.
- [ ] **Step 5: Check and commit.** Run the check. Commit: `feat(app): a screen reader hears the runtime with each agent and intent`.

### Task 7: The guide

**Files:**
- Modify `docs/workspaces.md`:
  - a new paragraph after "The Runtime selector" (~38-44);
  - the selector menu's first bullet;
  - "The list's file", after the `isolation` bullet (~484);
  - "Not built / known gaps" (~512);
  - a new last section and its Contents entry.
- Modify `docs/limits.md` (~131).

**Interfaces:**
- Consumes: what Tasks 1 to 6 built. The texts below are the design's.

- [ ] **Step 1: Write the texts.**
  - **In `docs/workspaces.md`, after the menu's paragraph** ("The menu is made as it opens…"), add `<a id="a-runtimes-shape"></a>**A runtime's shape.**` followed by: "While the Workspace has two or more runtimes this version can use, each runtime has a shape, and its status dots are drawn in it: the agents' dots in the agents list and the compact pane, the dot in a chat's header, the intents' dots, and the Runtime selector's dot. The shapes are a circle, a triangle, a square, a pentagon and a six-point star. A runtime added takes the first that no other runtime of its Workspace has, and after five the one fewest have; it keeps it when others are removed. With one runtime every dot is a circle. Whatever its shape, the dot's colour and fill say the agent's state: filled while it works, faded while its turn is quiet, hollow while idle, filled below its centre and hollow above when done, and cut across the middle when it stopped unexpectedly. The Runtime selector's menu, the runtime's popover and the runtime's row on the start page show each runtime's shape before its name, and a screen reader hears the runtime with each agent and intent: "Mercury, working, on build box"."
  - **The menu's first bullet** keeps its first sentence. The sentence "A row has a name and nothing more: no dot, count or word, since only the runtime shown has a connection, and the dot, the mark and the popover are its alone." becomes: "Each row starts with the runtime's shape, then its name, and has nothing more: no count or word, since only the runtime shown has a connection."
  - **After the `isolation` bullet:** "`shape`: `"circle"`, `"triangle"`, `"square"`, `"pentagon"` or `"star"`, written only while its Workspace has two or more runtimes. A runtime without one is given one when the list is read, in the Workspace's order, written at the next save. Any other value is kept as it came, and the runtime is drawn with the shape it would be given. To change a shape, edit it while SmithAgents is closed."
  - **In "Not built / known gaps":** "**A runtime's shape is changed only in the list's file.**"
  - **The new last section** is `## Manual check before release (for testers)`, added to the Contents line. It says: "No automated test sees a drawn shape: the tests check which shape and fill each dot is given, and the circle's paint. After a build, with a Workspace of two runtimes or more, check:" and then "1. At 100% and 200% scale, in both themes, the five shapes read apart filled, hollow, faded, half-filled and cut (the pentagon from the circle too), and a hollow triangle and star still show their hole."
  - **In `docs/limits.md`**, the popover's sentence "It says, top to bottom: "Runtime: \<shown name\>"," becomes "It says, top to bottom: "Runtime: \<shown name\>" (drawn after the runtime's shape while the Workspace has two or more runtimes this version can use),".
- [ ] **Step 2: Run** `nice -n 10 cargo test -p smithagents-app --test vocabulary` and every app test that reads the guides. Expected: pass.
- [ ] **Step 3: Check and commit.** Run the check. Commit: `docs: a runtime's shape in the Workspaces guide`.

## After the last task

- No daemon, client, core or wire file changed, and no migration was added (`git diff --stat main...HEAD`).
- The coordinator runs the guide's manual check on the first bundle: at 8 px, the pentagon against the circle and the hollow star are the risks the design names.
