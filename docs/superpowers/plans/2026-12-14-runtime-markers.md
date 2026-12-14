# Runtime Markers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-14.** Written against `main` at `7b08f28d`; revised for decision 371 (the owner's fill colours) against `feat/agent-programs-in-the-app` at `c104d04e`, then for the coordinator's rulings on that revision (line 1 words a warned program; an intent's own dots take the four meanings; the chat's observer compares its dot); not built.
> - **Building waits for `feat/agent-programs-in-the-app` to merge.** Both plans edit `crates/app/src/view_models.rs` and `crates/app/src/views/agents/mod.rs`, and Task 3 reads that branch's `RowPrograms`. Its tasks also change `views/workspaces/card.rs` (`vm.held` becomes `vm.marked()`, and `Marker`), `workspace_vm.rs`, `intent_vm.rs` and `workspaces.rs`.
> - The builder starts from `main` after that merge and finds code by the names given here. Line numbers are `7b08f28d`'s, except where a line says `c104d04e`.
> - What that branch built and this plan changes is named as it has it: `agent_rows_with` (the pane's; `agent_rows_from` is its wrapper with no programs), `agent_label(name, program, warning, kind, marks, title)`, `intent_cards_for(…, default_program)`, `RowPrograms`, `ProgramWarning`, `row_programs`, `agent_program_warning_id`.
> - The builder reads the clippy count on its starting commit.
> - This is the one plan of the runtime markers design (decisions 358, 367 and 371). It builds decision 313's cue and the owner's four fill colours, and removes decision 368's warning triangle.

**Goal:** While a Workspace has two or more usable runtimes, every status dot of an agent, an intent and a runtime is drawn in its runtime's shape (circle, triangle, square, pentagon, six-point star). The selector, its menu, the popover and the start page show the shapes as a legend, and a screen reader hears the runtime. The dot's fill colour says the agent's state in the owner's four: green while it works, yellow while it waits for the person's next message, red when it stopped unexpectedly or is blocked (idle or done while its program is held or cannot run), clear while idle. Each state's fill (Solid, Ring, Half, Split) is the second cue, so no state differs from another by colour alone. An intent's own dots take the same four meanings. Decision 368's warning triangle goes, and line 1 says why in words: "Claude Code (held)", "Codex (cannot run)".

**Architecture:**
- **The shape is stored per runtime.** A runtime's shape is a `shape` key of its object in `app-workspaces.json` (`workspaces.rs`). It is given at Add and at read, kept through removals, and written only while the Workspace has two or more runtimes.
- **The shape shown.** A pure function (`workspace_vm::runtime_shape`) gives the shape shown: the circle below two usable runtimes. `WorkspaceMeta` gives the shown runtime's shape and spoken words to the panes.
- **The state's fill.** `DotFill` (Solid, Ring, Half, Split) replaces `DotStyle.filled`, and the tokens are the owner's four.
- **Blocked.** `agent_dot(kind, warning)` gives an idle or done agent whose program `RowPrograms` warns of the stopped agent's dot. The row, the compact marker, the chat header and a Sent intent's card all draw it. Line 1 loses its warning triangle and reads the program's name with " (held)" or " (cannot run)" in the warning tone.
- **Drawing.** One `status_dot` (moved to `views/status_dot.rs`) draws the circle with quads, as today, and the four other shapes as canvas paths from the pure geometry in `dot_shapes.rs`.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` `=0.11.0`. `canvas`, `PathBuilder`, `Path`, `ContentMask` and `Window::paint_path` all come through `gpui_kit::`, which re-exports gpui. serde_json. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-12-14-runtime-markers-design.md`, as amended by decisions 367 and 371 in `.superpowers/roadmap/decisions.md`. Read with it: `docs/workspaces.md` ("The Runtime selector", "The list's file").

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
- **The fills** (`DotStyle { token, fill, dimmed }`), the owner's four colours (decision 371):

  | State | Token | Fill | Dimmed |
  |---|---|---|---|
  | idle | `muted-foreground` | Ring | no |
  | working | `status-ok` | Solid | no |
  | quiet | `status-ok` | Solid | yes |
  | done (waiting for the person's input) | `status-warn` | Half | no |
  | blocked: not working, and its program is held or cannot run | `status-error` | Split | no |
  | stopped unexpectedly (dead) | `status-error` | Split | no |

  - **Done stays yellow until the next message starts a turn**, when the daemon makes the agent working. No "seen" mark is kept.
  - **Blocked is no `StateKind`** (Decision 10). `agent_dot(kind, warning)` gives it to `Idle` or `Done` with `Some(warning)` from `RowPrograms::warning_kind_of(agent.program)`; it is `state_dot(StateKind::Dead)`'s style. Working and quiet stay green with a warning, and stopped stays stopped. The daemon's `Blocked`, `Waiting` and `Stopped` still read as idle.
  - Any two of the five `StateKind`s differ in fill or dimming. Blocked and stopped are one dot on purpose, told apart by the label and the card.
  - Ring is the outline with its hole.
  - Half is the solid outline below the box's centre (`d / 2`), with the ring above it.
  - Split is the solid outline, minus an unpainted band `SPLIT_BAND` × d tall (0.25 d, 2 px), centred on the middle of the outline's height.
  - Dimmed is the dot's `opacity(0.5)`.
  - `card_dot` is Solid.
  - `intent_dot` follows the intents' table (Decision 14): an intent's own dots take the same four meanings and the same token-and-fill pairs. A Sent intent's dot is its agent's dot (`state_dot` in Task 2, `agent_dot` from Task 3).
- **A warned program on line 1** reads its name, then in the same `status-warn` tone ` (held)` or ` (cannot run)`: `Claude Code (held)`, `Codex (cannot run)`, whatever the agent's state (Decision 15). A program that is fine shows its name alone. The spoken label is unchanged: `Mercury, Claude Code is held, working`.
- **One usable runtime: every dot is a circle.** Idle is drawn exactly as today; working and quiet keep today's drawing in `status-ok`. The Workspace's own dot, alert chips, sign-in marks, rail and status-bar dots and the held-queue mark stay circles always.
- **The spoken words.** These apply only while the Workspace has two or more usable runtimes, and use `runtime_in_sentence` of the shown runtime.
  - An agent's label is the one agent programs built, `"<name>, <program>, <state label>"` (its program part `"<program> is held"` or `"<program> cannot run"` while warned), then `", on <runtime>"`, then the marks and the intent's title as today: "Mercury, Claude Code, working, on build box, Fix the zoom"; "Venus, Codex cannot run, idle, on this computer".
  - An intent card's label is `"<title>, <state>, on <runtime>"`: "Fix the zoom, Sent, on build box".
- **The guide's texts** are Task 8's, copied from the design.
- **No function takes more than seven arguments:** the full check runs clippy with `-D warnings`, and `too_many_arguments` fires at eight (Decision 12).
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

1. **A runtime removed from the open Workspace.** With the second of two shown, its first is removed. The survivor becomes the circle and its file object loses `shape`. The open shell's dots and labels change with no switch: the panes observe `WorkspaceMeta` (Decision 2). Pinned in Task 1 (`a_removal_that_leaves_one_runtime_makes_it_the_circle`), Task 5 (`the_open_shell_s_dots_follow_the_workspace_s_runtimes`) and Task 7 (`the_label_follows_the_workspace_s_runtimes`).
2. **A hand-edited or older file.** Cases: `"shape": "hexagon"` or `3`, two runtimes with one shape, a runtime an older app added without `shape`.
   - Nothing is set aside.
   - An unreadable value is kept as it came and never written over.
   - Its runtime is drawn with the shape given at read, and a later Add counts that shape as held.
   - Pinned in Task 1 (`an_unreadable_shape_is_kept_as_it_came_and_counted`, `two_runtimes_may_share_a_shape`, `an_older_app_keeps_each_runtime_s_shape_key`).
3. **No two states differ by colour alone** (green, yellow and red included), an intent's own dots too: on every shape, in the compact marker's disc and in the light theme. Pinned in Task 2 (`no_two_states_share_a_fill_and_dimming`, `dots_by_state`, `each_state_draws_its_own_fill_on_a_circle`) and Task 4 (`no_part_of_a_fill_is_too_thin`).
4. **The largest text and the compact pane.** A shape overhangs its box by up to 1.6 px. It never reaches the name, never leaves its row, and fits the compact marker's 12 px disc and the chat header's 12 px ring opening. Pinned in Task 4 (`every_vertex_is_within_seven_tenths_of_the_box_from_its_centre`) and Task 5 (`a_shape_lies_inside_its_row_at_every_text_size`).
5. **A runtime's name in labels.** It never reaches a log or a `Debug` line. It is spoken only with two or more usable runtimes, and a kept runtime does not count toward the two. Pinned in Task 7 (`a_row_s_debug_line_holds_no_runtime_name`, `a_runtime_is_spoken_only_with_two_usable_runtimes`).
6. **Blocked.**
   - Only an idle or done agent, or a Queued intent, whose program `RowPrograms` warns of is red (a Queued intent's program is its own, else the default). A working or quiet agent stays green, a stopped one stays stopped, and nothing is blocked before the programs status is read.
   - The row, the marker, the chat header and a Sent intent's card agree, and follow the programs status as it changes. The chat's header follows it through its own observer, read with no frame drawn.
   - The state's words (line 2, the label, the card's meta) stay the daemon's.
   - No warning triangle is left on line 1. A warned program reads `agy (held)` or `Codex (cannot run)` there, and is cut before it pushes the dot or a mark out of a narrow row.
   - Pinned in Task 3 (`a_blocked_agent_is_red_and_split_while_not_working`, `a_blocked_row_keeps_its_state_s_words`, `a_warned_program_s_line_1_text_says_why`, `a_warned_program_is_named_in_its_label_and_blocks_an_idle_agent`, `a_warned_program_s_words_are_cut_before_the_dot_or_a_mark_moves`, `the_header_dot_follows_a_hold_with_no_frame_drawn`, `a_sent_card_of_a_blocked_agent_is_split`, `a_queued_intent_whose_program_is_held_is_blocked`, `a_queued_card_reads_its_program_s_warning`).

## Decisions made while planning

Each says what is built and what it costs if wrong.

1. **`status_dot` moves out of `views/agents/mod.rs`** into a new `views/status_dot.rs`, with `DIMMED` and the new `dot_look_id`. All callers import it from there.
   - Why: it is drawn by five views; it grows a canvas and two quad layouts; and `agents/mod.rs` is also edited by agent programs in the app.
   - If wrong: one import path.
2. **The agents pane, the Intents pane and the chat view observe `WorkspaceMeta`** (`cx.observe(&services.meta, |_, _, cx| cx.notify())`), as each already observes every other service it reads in render.
   - GPUI may also redraw a window when an entity it read notifies, but the panes sit inside the Kit's dock and tab panels, which this plan did not read. So the observes are built rather than relied on.
   - Task 5's test pins the outcome only: the tests force each frame with `render_frame`.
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
10. **The blocked rule lives in the dot's input, not in a `StateKind` of its own** (decision 371 left the choice to the plan): `agent_dot(kind: StateKind, warning: Option<ProgramWarning>) -> DotStyle` in `view_models.rs`, beside `state_dot`.
    - **The state's words stay true.** `state_label` feeds line 2, the label and an intent card's meta, so a blocked agent still reads "idle" or "done". The label already says "Codex cannot run", so a person hears both why and in what state, and the label tells blocked from stopped as decision 371 asks.
    - **The word is taken.** The daemon's own `AgentState::Blocked` reads as `StateKind::Idle`. A `StateKind::Blocked` would give the same word a second meaning, and every `match` on `StateKind` (`state_label`, `state_dot`, `intent_vm`, the tests that walk the kinds) would grow an arm.
    - **One source.** `agent_dot` reads only `RowPrograms::warning_kind_of`, the source of the label's "is held" and "cannot run", so the dot and the words cannot disagree.
    - **One dot, shared on purpose.** Blocked's style is `state_dot(StateKind::Dead)`'s by construction, so the two cannot drift apart, and `no_two_states_share_a_fill_and_dimming` stays a rule over the five kinds with no exception.
    - If wrong: the rule moves into a kind, and the four callers of `agent_dot` change.
11. **Blocked shows wherever an agent's dot does:** the row and the compact marker (`AgentRowVm.dot`, read by `Paint::dot`), the chat header (its module says it draws "the agent's state as the agents pane draws it") and a Sent intent's card (its dot is its agent's).
    - `row_programs` (`views/agents/mod.rs`, private at `c104d04e`) becomes `pub(crate)`, and the chat view and the Intents pane call it with their own `services`.
    - The Intents pane's observer of `intents` (the programs status) notifies on every change. The chat's notifies only when its header detail, offered modes or menus change, so a hold alone would not redraw the header. The chat view therefore keeps its header dot as it keeps its detail, and that observer compares the dot too (Task 3).
    - If wrong: the agents pane alone draws blocked, and the other two keep `state_dot`.
12. **`intent_cards_for` takes `programs: &RowPrograms` in place of `default_program: AgentProgram`**.
    - With Tasks 5 and 7 adding `shape` and `runtime`, an eighth argument would fail the full check (`-D warnings`, `too_many_arguments`).
    - `programs.default.unwrap_or_default()` is `IntentsState::default_program()` (both read the agent defaults' program, else the default `AgentProgram`).
    - `intent_cards(model, ..)` builds `RowPrograms { default: model.agent_defaults().map(|defaults| defaults.program), ..RowPrograms::default() }`.
    - If wrong: a small struct for the shown runtime's shape and words instead.
13. **`agent_rows_with` takes `shape` (Task 5) and `runtime` (Task 7), and `agent_rows_from` keeps its four arguments**, passing `RuntimeShape::Circle` and `None`, as it passes `RowPrograms::default()`. So the eight `agent_rows_from` calls in `tests/view_models.rs` stay as they are, and the nine `agent_rows_with` calls gain the two. The agents pane calls `agent_rows_with` (`rows`, ~630 at `c104d04e`). If wrong: seventeen call sites instead of nine.
14. **An intent's own dots take the owner's four meanings** (the coordinator's ruling on decision 371): green while something runs for it, yellow while it waits on the person, red when it failed, clear while nothing happens. Each uses the fill its colour has among the agents' (green Solid, yellow Half, red Split, clear Ring), so the two tables never differ by colour alone, and the same look means the same thing in the agents pane and the Intents pane.

    | Intent | Meaning | Token | Fill | Dimmed | Why |
    |---|---|---|---|---|---|
    | Draft, Polishing | active | `status-ok` | Solid | no | a polish pass is running for it |
    | Draft, Questions | waiting on the person | `status-warn` | Half | no | the polish waits for the person's answers |
    | Draft, Review | waiting on the person | `status-warn` | Half | no | the polished intent waits for the person to accept or change it |
    | Draft, Polish failed | failed | `status-error` | Split | no | the pass failed, and only the person's run again moves it on |
    | Complete | waiting on the person | `status-warn` | Half | no | it is ready and waits for the person's Send |
    | Queued | nothing happening | `muted-foreground` | Ring | no | sent, it waits its turn: nothing runs for it yet, and the queue starts it without the person |
    | Queued, its program held or cannot run | blocked | `status-error` | Split | no | it cannot start until its program is fixed (Task 3) |
    | Sent, its agent in the app | its agent's | its agent's dot | | | the agent's state is the intent's (`state_dot` in Task 2, `agent_dot` from Task 3) |
    | Sent, its agent not in the app | nothing happening | `muted-foreground` | Ring | no | nothing the app can show runs for it (as built) |
    | Resolved | nothing happening | `muted-foreground` | Ring | yes | finished: nothing more happens, and faded, it stays out of the way |

    - **A Queued intent whose program is held or cannot run is blocked**, red Split, as an agent is (the coordinator's ruling: the owner's "red block"). Its program is its own, else the runtime's default (`intent.program.unwrap_or(programs.default.unwrap_or_default())`), read from `RowPrograms` as the card's meta reads it. Task 2 draws every Queued intent clear; Task 3, which brings `RowPrograms` to the cards, adds the red.
    - If wrong: one row of the table, and `dots_by_state`.
15. **A warned program's words on line 1** come from the row's view model: `RowProgramVm` gains `warning: Option<ProgramWarning>` and `text()`, `"<name> (held)"`, `"<name> (cannot run)"` or the name alone (`ProgramWarning::word`: `"held"` or `"cannot run"`).
    - `warned()` reads `warning.is_some()`.
    - The program's `div` on line 1 loses `flex_none` for `min_w_0`, and its `Label` truncates as the name's does. So on a narrow row the name and the program's text are cut, and the dot and the marks (`flex_none`) stay inside it.
    - If wrong: the words move into the view, and one test's literal changes.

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

### Task 2: The state's fill and colour, on the circle

**Files:**
- Create `crates/app/src/views/status_dot.rs`: `status_dot` moved from `views/agents/mod.rs` (~905-921), with `DIMMED`; `dot_look_id`.
- Modify `crates/app/src/views/mod.rs`: add `pub mod status_dot;`.
- Modify `crates/app/src/view_models.rs` (~337-380):
  - add `DotFill` and `SPLIT_BAND`; `DotStyle.fill` replaces `filled`;
  - `state_dot` follows the fills table's five states (blocked is Task 3's), and its doc lists their colours;
  - `DotStyle`'s doc says "fill", not "shape".
- Modify `crates/app/src/intent_vm.rs` (`intent_dot` ~319: Decision 14's table, and its doc) and `crates/app/src/workspace_vm.rs` (`card_dot` ~1115).
- Modify the importers of `status_dot`:
  - `views/agents/mod.rs`, whose module doc (~24) says "The status dot's fill is a second cue next to its color", and lists the five fills with their colours;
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
    - `each_state_has_its_fill` replaces today's table test (`each_state_has_a_dot_shape_so_color_is_not_the_only_cue`): the fills table's five states exactly, e.g. `state_dot(StateKind::Done) == DotStyle { token: "status-warn", fill: DotFill::Half, dimmed: false }`.
    - `each_state_uses_its_status_token` takes the owner's colours: Working and Quiet `status-ok`, Done `status-warn`, Dead `status-error`, Idle `muted-foreground`.
    - `no_two_states_share_a_fill_and_dimming` replaces the `hollow` check: over all pairs of the five kinds, `(fill, dimmed)` differ.
  - **In `intent_vm.rs`:** the `dot` helper takes a `DotFill`. `dots_by_state` (~425 at `c104d04e`) expects Decision 14's table in `one_of_each`'s order:
    - Polishing `("status-ok", Solid)`;
    - Questions and Review `("status-warn", Half)`;
    - Polish failed `("status-error", Split)`;
    - Complete `("status-warn", Half)`;
    - Queued and Sent without an agent `("muted-foreground", Ring)`;
    - Resolved `("muted-foreground", Ring)`, dimmed.
    - Sent with a Done agent is `state_dot(Done)` (`status-warn`, Half), and with a Working agent `state_dot(Working)` (`status-ok`, Solid).
    - It adds that no two of these, the five states' dots among them, share a fill with a different token.
    - `cards_are_filtered_and_ordered`'s two Ring dots (~485-490) keep their expectation in the new shape.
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
  - **Read `below_centre(dot)`, not `dot.center()`,** in the four tests that read a done or stopped dot's centre:
    - `agents_pane.rs`'s `a_row_paints_its_agent_color_and_its_status_token`;
    - `agents_pane.rs`'s `the_compact_strip_shows_a_marker_per_agent_and_nothing_overflows_it`;
    - `agents_pane.rs`'s `a_held_programs_name_sits_after_the_agents_and_the_dot_keeps_its_state` (it reads the centre through `dot_quads`; ~1069 at `c104d04e`);
    - `intents_pane.rs`'s `a_card_shows_slug_title_meta_and_preview`.
  - **The tests whose expected token changes** to the owner's colours (the drawing is unchanged for working and quiet):
    - `agents_pane.rs`'s `a_row_paints_its_agent_color_and_its_status_token`: Working, Done, Dead, Quiet read `status-ok`, `status-warn`, `status-error`, `status-ok` (`status-info`, `status-ok`, `status-error`, `status-info` today).
    - `agents_pane.rs`'s `idle_is_a_hollow_ring_and_working_a_filled_dot`: working is `status-ok`.
    - `agents_pane.rs`'s `a_theme_switch_recolors_the_row_accents`: a working dot in the light theme is `status-ok`.
    - `agents_pane.rs`'s `a_held_programs_name_sits_after_the_agents_and_the_dot_keeps_its_state`: the done dot is `status-warn` (Task 3 makes it blocked).
    - `intents_pane.rs`'s `a_card_shows_slug_title_meta_and_preview`: a done agent's card dot is `status-warn`.
    - The compact strip's stopped dot keeps `status-error`.
- [ ] **Step 2: Run:** `nice -n 10 cargo test -p smithagents-app --test view_models --test intent_vm --test workspace_vm --test agents_pane --test intents_pane --test chat_ui`. Expected: the new tests fail on fills, tokens and points.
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
- [ ] **Step 4: Run** the binaries of Step 2, then `nice -n 10 cargo test -p smithagents-app` (`idle_is_a_hollow_ring_and_working_a_filled_dot` passes with only its working token changed: the ring and the disc are today's quads).
- [ ] **Step 5: Check and commit.** Run the check. Commit: `feat(app): the status dot's colour says the state, and done and stopped get fills of their own`.

### Task 3: Blocked, and line 1 says why in words

**Files** (line numbers at `c104d04e`):
- Modify `crates/app/src/view_models.rs`:
  - `agent_dot` beside `state_dot` (~360), whose doc names it;
  - `AgentRowVm.dot` (~382-410), with its doc and its `Debug` field, set in `agent_rows_with` (~625-665);
  - `RowProgramVm` (~412-424) gains `warning` and `text()`, and `warned()` reads `warning.is_some()`; their docs drop "after the warning mark"; `ProgramWarning::word` (~436) beside `words` (Decision 15);
  - `row_program` (~513) sets `warning` from `programs.warning_kind_of(program)`.
- Modify `crates/app/src/views/agents/mod.rs`:
  - `Paint::dot` (~1282) returns `row.dot` and its token's colour;
  - `row_programs` (~1020) becomes `pub(crate)`;
  - `row_first_line` (~1175-1215) draws no `TriangleAlert`, and draws `program.text()` in a `min_w_0` `div` whose `Label` truncates (Decision 15); its doc says so;
  - `agent_program_warning_id` (~272) goes;
  - the module doc: line 1's program is "in `status-warn`, followed by "(held)" or "(cannot run)", while the program is held or cannot run" (no mark), and the dot's paragraph (~29-32: "It tells the agent's state alone: a held program is told by its name, never by the dot") says an idle or done agent whose program is held or cannot run is blocked, red and cut across as a stopped one, while a working one stays green.
- Modify `crates/app/src/views/chat/mod.rs` (`ChatView`'s fields ~150-170, its observers ~340-368, `Paint::new` ~205-225, `render` ~685-711) and `views/chat/header.rs` (`header` ~23).
- Modify `crates/app/src/intent_vm.rs`: `intent_dot` (~321: the agent's dot, and a Queued intent's program's warning), `card` (~360-400), `intent_cards` (~404), `intent_cards_for` (~417).
- Modify `crates/app/src/views/intents/list.rs` (~52-62): passes `row_programs`.
- Test: `crates/app/tests/view_models.rs` (`a_rows_program_name_is_warned_muted_or_left_out`'s `RowProgramVm` literals, ~747-772, gain `warning`), `crates/app/tests/intent_vm.rs` (its two `intent_cards_for` calls and three `intent_dot` calls), `crates/app/tests/agents_pane.rs` (the import of `agent_program_warning_id` goes), `crates/app/tests/intents_pane.rs`, `crates/app/tests/chat_ui.rs`.

**Interfaces:**
- Consumes: Task 2 (`DotFill`, `dot_look_id`, `paint_at`, `below_centre`); agent programs' `RowPrograms`, `ProgramWarning` and `row_programs`.
- Produces:

```rust
// crates/app/src/view_models.rs
/// An agent's status dot: while `kind` is idle or done and `warning` says its program is held or
/// cannot run, the agent is blocked and its dot is the stopped one's; else `state_dot(kind)`.
pub fn agent_dot(kind: StateKind, warning: Option<ProgramWarning>) -> DotStyle;
pub struct AgentRowVm { /* as built, and */ pub dot: DotStyle }
pub struct RowProgramVm { /* as built, and */ pub warning: Option<ProgramWarning> }
impl RowProgramVm {
    /// What line 1 draws: "<name> (held)", "<name> (cannot run)", or the name alone.
    pub fn text(&self) -> String;
}
impl ProgramWarning {
    /// The word line 1 puts in brackets after the program's name: "held" or "cannot run".
    pub fn word(self) -> &'static str;
}
// crates/app/src/views/agents/mod.rs
pub(crate) fn row_programs(meta: &WorkspaceMeta, intents: &IntentsState, connection: &ConnectionState) -> RowPrograms;
// crates/app/src/views/chat/mod.rs
impl ChatView {
    /// The header's dot as last stored by the view's observers: what the next frame draws.
    pub fn header_dot(&self) -> DotStyle;
}
// crates/app/src/views/chat/header.rs
pub(super) fn header(agent: &Agent, detail: &str, dot: DotStyle, paint: &Paint) -> impl IntoElement;
// crates/app/src/intent_vm.rs
/// A Sent intent's dot is `agent`, its agent's dot, when there is one. A Queued intent whose
/// program `warning` says is held or cannot run is blocked (the stopped agent's dot).
pub fn intent_dot(intent: &Intent, agent: Option<DotStyle>, warning: Option<ProgramWarning>) -> DotStyle;
pub fn intent_cards_for(intents: &[&Intent], agents: &[&Agent], filter: IntentFilterChoice,
    now: DateTime<FixedOffset>, programs: &RowPrograms) -> Vec<IntentCardVm>;
```

- [ ] **Step 1: Write the failing tests.**
  - **In `view_models.rs`, `a_blocked_agent_is_red_and_split_while_not_working`:**
    - For each of the five kinds and each of `None`, `Some(ProgramWarning::Held)` and `Some(ProgramWarning::CannotRun)`:
      - Idle and Done with a warning give `DotStyle { token: "status-error", fill: DotFill::Split, dimmed: false }`, which equals `state_dot(StateKind::Dead)`.
      - Every other pair gives `state_dot(kind)`: Working and Quiet stay green with a warning, and Dead stays Dead.
  - **In `view_models.rs`, `a_blocked_row_keeps_its_state_s_words`.** `agent_rows_with` of a done Mercury whose program (Claude Code) `RowPrograms` warns of as held:
    - `row.dot` is blocked's; `row.state_kind` is `Done`, `row.state_label` is `"done"`, and the label is `"Mercury, Claude Code is held, done"`.
    - A working Mercury with the same programs has `row.dot == state_dot(StateKind::Working)`.
    - With `RowPrograms::default()` (the status not read), a done Mercury's `row.dot` is `state_dot(StateKind::Done)`.
  - **In `view_models.rs`, `a_warned_program_s_line_1_text_says_why`:**
    - A row whose Claude Code is held has `program.text() == "Claude Code (held)"`.
    - A row whose Codex cannot run has `"Codex (cannot run)"`.
    - A row of agy, fine and not the default, has `"agy"` and `warning == None`.
    - The text is the same whatever the agent's state (working and done).
  - **In `intent_vm.rs`:**
    - The three `intent_dot` calls pass the agent's dot (`Some(state_dot(StateKind::Done))`) or `None`, and `None` for the warning, with Task 2's expectations.
    - `a_queued_intent_whose_program_is_held_is_blocked`, beside `dots_by_state`: a Queued intent with `Some(ProgramWarning::Held)` or `Some(ProgramWarning::CannotRun)` is `("status-error", Split)`, equal to `state_dot(StateKind::Dead)`; the same intent with `None` (its program fine) is `("muted-foreground", Ring)`. A warning changes no other state's dot (each of `one_of_each` but Queued keeps Task 2's).
    - `a_queued_card_reads_its_program_s_warning`, through `intent_cards_for`: a Queued intent of agy, with `RowPrograms` warning of agy as held, has blocked's dot; with Claude Code held instead, clear Ring. A Queued intent with no program of its own takes the default's: `programs.default` `Some(Agy)` and agy held gives blocked's dot.
    - The two `intent_cards_for` calls pass `&RowPrograms { default: Some(<their default program>), ..RowPrograms::default() }`, with their expectations as they are.
    - `a_sent_card_s_dot_is_its_agent_s_blocked_too`: a Sent intent of a done agent whose program the given `RowPrograms` warns of has blocked's dot; with `RowPrograms::default()`, `state_dot(StateKind::Done)`.
    - `a_queued_card_names_its_program_against_the_programs_default`: a Queued intent of agy reads "agy" in its meta when `programs.default` is `Some(ClaudeCode)` or `None`, and not when it is `Some(Agy)` (what Task 9 of agent programs pinned with `default_program`).
  - **In `agents_pane.rs`, `a_warned_program_is_marked_on_its_row_and_its_label_says_why` becomes `a_warned_program_is_named_in_its_label_and_blocks_an_idle_agent`.** Same set-up: Mercury working with agy held, and Venus idle with Codex unsupported.
    - Mercury's row holds `dot_look_id(Circle, Solid)`, and `paint_at(below_centre(dot))` is `status-ok`. The texts within `agent_program_id` are `["agy (held)"]`. Its label is unchanged: `"Mercury, agy is held, working"`.
    - Venus's row holds `dot_look_id(Circle, Split)`, and `paint_at(below_centre(dot))` is `status-error`. Its program's texts are `["Codex (cannot run)"]`, and its label is unchanged: `"Venus, Codex cannot run, idle"`. Its compact marker's dot is the same.
    - No mark on either row: the program's text (`agent_program_id`) starts one line-1 gap (`gap_1p5`, 6 px, within 0.5 px) after the agent's name (`agent_name_id`) ends.
    - After agy runs again, Mercury's program's texts are `["agy"]` (as the test has them), its label is `"Mercury, agy, working"`, and its dot is unchanged.
  - **In `agents_pane.rs`, `a_held_programs_name_sits_after_the_agents_and_the_dot_keeps_its_state` becomes `a_held_programs_name_sits_after_the_agents_and_a_done_agent_is_blocked`:**
    - The row holds `dot_look_id(Circle, Split)`, and `paint_at(below_centre(dot))` is `status-error`.
    - Its program's texts are `["agy (held)"]` (`["agy"]` today).
    - Its order and its card's last line are unchanged.
  - **In `agents_pane.rs`, `a_warned_program_s_words_are_cut_before_the_dot_or_a_mark_moves`.** The agents pane tests draw at the default width (240 px), so this one sets the pane to its narrowest, `MIN_LEFT_PANE_WIDTH` (100 px), as `shell_ui.rs`'s `dragging_the_edge_stops_at_both_limits_and_saves_the_final_width` reaches it (a drag far left). The row is an idle container agent with a long name ("Mercury of the long afternoon") whose Codex cannot run:
    - its dot and its Container mark lie inside the row;
    - the program's text starts after the name ends, and ends before the mark starts;
    - the name and the program's text are each narrower than their runs, so both are cut.
  - **In `chat_ui.rs`, `the_header_dot_follows_a_hold_with_no_frame_drawn`.** A done Earth's tab is open (`reading`).
    - `h.dispatch` (no frame) a `ProgramsLoaded` holding Claude Code. Then `h.view(cx, earth.id).read_with(cx, |view, _| view.header_dot())` is blocked's, as this pane's other observer tests read the view (`live_state`).
    - Dispatch a status with Claude Code fine, with no frame: the dot is `state_dot(StateKind::Done)`.
    - Then a frame: inside `CHAT_RING_ID`, `dot_look_id(Circle, Half)`. After the hold again and a frame: `dot_look_id(Circle, Split)`.
  - **In `intents_pane.rs`, `a_sent_card_of_a_blocked_agent_is_split`:** a Sent intent's card, whose agent is done and its program held, holds `dot_look_id(Circle, Split)`.
  - (`held`, `program_entry` and `status_of` are `tests/common/programs.rs`', as the agent programs' tests use them.)
- [ ] **Step 2: Run:** `nice -n 10 cargo test -p smithagents-app --test view_models --test intent_vm --test agents_pane --test intents_pane --test chat_ui`. Expected: the new tests fail on their assertions.
- [ ] **Step 3: Implement.**
  - **`agent_dot`:** `Idle` or `Done` with `Some(_)` gives `state_dot(StateKind::Dead)`; anything else gives `state_dot(kind)`.
  - **`agent_rows_with`** sets `dot: agent_dot(kind, programs.warning_kind_of(agent.program))`. `Paint::dot(row)` is `(row.dot, self.token(row.dot.token, cx))`.
  - **`row_program`** sets `warning: programs.warning_kind_of(program)`. `text()` is `format!("{} ({})", name, warning.word())` with a warning, else the name.
  - **`row_first_line`:**
    - The `when(program.warned(), ..)` child goes.
    - The program's `div` drops `flex_none` for `min_w_0`, and its `Label::new(program.text())` keeps its token's colour and truncates.
  - **The chat:**
    - `ChatView` keeps `dot: DotStyle` beside `detail`, from `dot_of(services, agent, cx)`: `agent_dot(state_kind(agent.state), row_programs(meta, intents, connection).warning_kind_of(agent.program))`.
    - It is set at construction and in the agents observer, which already notifies on every change.
    - The intents observer computes it with detail, offered and menus, and stores all four and notifies when any of them differs: `|| dot != this.dot`.
    - `header_dot()` returns it. `render` draws `self.dot`: `Paint::new` takes it and paints `dot.token`, and `header(agent, &self.detail, self.dot, &paint)` draws it.
    - **Then see the red:** leave `dot` out of the intents observer's comparison (stored only when detail, offered or menus differ), run `the_header_dot_follows_a_hold_with_no_frame_drawn`, and quote its failure in the report. Put the comparison back.
  - **The intents:**
    - `card` takes `programs` where it took `default_program`, and begins `let default_program = programs.default.unwrap_or_default();`, which is `IntentsState::default_program()` (Decision 12). The meta's program part then reads as Task 9 of agent programs built it: a Queued intent names its own program when it is not that default, and a Sent intent names its agent's program and state words.
    - It gives `intent_dot(intent, agent.map(|a| agent_dot(state_kind(a.state), programs.warning_kind_of(a.program))), programs.warning_kind_of(intent.program.unwrap_or(default_program)))`.
    - **`intent_dot`:** a Queued intent with `Some(_)` gives `state_dot(StateKind::Dead)`; with `None`, Decision 14's clear Ring. Every other state ignores the warning.
    - `intent_cards` builds its `RowPrograms` from the model's agent defaults (Decision 12).
    - The list passes `row_programs(meta, intents_state, conn)` from its `services`.
- [ ] **Step 4: Run** Step 2's binaries, then `nice -n 10 cargo test -p smithagents-app`.
- [ ] **Step 5: Check and commit.** Run the check. Commit: `feat(app): an idle or done agent whose program is held or cannot run is drawn blocked, and line 1 says why in words`.

### Task 4: The shapes' geometry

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

### Task 5: The runtime's shape on the agents', chat's and intents' dots

**Files:**
- Modify `crates/app/src/views/status_dot.rs`: `status_dot` takes `shape`; the four shapes on a canvas.
- Modify `crates/app/src/workspace_vm.rs`: `runtime_shape`.
- Modify `crates/app/src/shell_state/domains.rs`: `WorkspaceMeta::shown_shape` (~186-262).
- Modify `crates/app/src/view_models.rs`: `AgentRowVm.shape`; `agent_rows_with` takes `shape`; `agent_rows_from` (and so `agent_rows`) passes `Circle` (Decision 13).
- Modify `crates/app/src/intent_vm.rs`: `IntentCardVm.shape`; `intent_cards_for` takes `shape` after `programs`; `intent_cards` passes `Circle`.
- Modify the views:
  - `views/agents/mod.rs`: rows ~649 and markers ~757 pass `row.shape`; `rows`' `agent_rows_with` call (~639 at `c104d04e`) passes `services.meta.read(cx).shown_shape()`; its constructor (~307) observes `services.meta`.
  - `views/intents/list.rs` (~55, ~206); `views/intents/mod.rs` (~236-248) observes `services.meta`.
  - `views/chat/header.rs` (`header` gains `shape` after `dot`) and `views/chat/mod.rs` (its caller passes `shown_shape()`; ~340-367 observes `services.meta`).
  - `views/workspaces/card.rs`: its three `status_dot` calls pass `RuntimeShape::Circle` until Task 6.
- Test:
  - `crates/app/tests/common/ui.rs`: `studio_of_two`.
  - `crates/app/tests/workspace_vm.rs`; `crates/app/tests/view_models.rs` (the nine `agent_rows_with` calls gain `RuntimeShape::Circle`; the eight `agent_rows_from` calls stay); `crates/app/tests/intent_vm.rs` (the two `intent_cards_for` calls gain `RuntimeShape::Circle`).
  - `crates/app/tests/agents_pane.rs`, `crates/app/tests/intents_pane.rs`, `crates/app/tests/chat_ui.rs`, `crates/app/tests/text_scale.rs`.

**Interfaces:**
- Consumes: Task 1 (`RuntimeShape`, `Runtime.shape`, `Workspace::usable`, `WorkspaceList::remove_runtime`, `RuntimeEntry::reference`); Task 2 (`DotFill`, `dot_look_id`, `SPLIT_BAND`, `paint_at`); Task 3 (`AgentRowVm.dot`, `header`'s `dot`, `intent_cards_for`'s `programs`); Task 4 (`outline`, `hole`, `extent`, `band`).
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
pub fn agent_rows_with<'a>(agents: impl IntoIterator<Item = &'a Agent>, selected: Option<AgentId>,
    tabs: &[AgentId], intent_title: impl Fn(IntentId) -> Option<String>, programs: &RowPrograms,
    shape: RuntimeShape) -> Vec<AgentRowVm>;
// crates/app/src/intent_vm.rs
pub struct IntentCardVm { /* as today, and */ pub shape: RuntimeShape }
pub fn intent_cards_for(intents: &[&Intent], agents: &[&Agent], filter: IntentFilterChoice,
    now: DateTime<FixedOffset>, programs: &RowPrograms, shape: RuntimeShape) -> Vec<IntentCardVm>;
// crates/app/src/views/chat/header.rs
pub(super) fn header(agent: &Agent, detail: &str, dot: DotStyle, shape: RuntimeShape, paint: &Paint) -> impl IntoElement;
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
    - Showing this computer instead gives `dot_look_id(Circle, Solid)` and `status-ok` at the centre.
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
  - **`agent_rows_with` and `intent_cards_for`** put `shape` on every row and card.
  - **The views** read `WorkspaceMeta` in render, and each of the three observes it: `cx.observe(&services.meta, |_, _, cx| cx.notify())` beside its other observes (Decision 2).
- [ ] **Step 4: Run** Step 2's binaries, then `nice -n 10 cargo test -p smithagents-app`.
- [ ] **Step 5: Check and commit.** Run the check. Commit: `feat(app): an agent's and an intent's dot takes its runtime's shape`.

### Task 6: The legend: the selector, its menu, the popover and the start page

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
- Consumes: Task 5 (`status_dot` with a shape, `runtime_shape`); Task 2 (`DotStyle`, `DotFill`, `dot_look_id`).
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

### Task 7: The runtime, spoken

The label is the one agent programs built (decision 368): `agent_label(name, program, warning, kind, marks, title)` writes `"<name>, <program>"`, then `" is held"` or `" cannot run"` while warned, then `", <state>"`, the marks and the title.

**Files:**
- Modify `crates/app/src/workspace_vm.rs`: `runtime_spoken`.
- Modify `crates/app/src/shell_state/domains.rs`: `WorkspaceMeta::shown_in_sentence`.
- Modify `crates/app/src/view_models.rs`: `agent_rows_with` takes `runtime`, `agent_rows_from` passes `None` (Decision 13), and `agent_label` (~677 at `c104d04e`) takes it; the docs of `AgentRowVm::a11y_label` and `agent_label` add `", on <runtime>"`.
- Modify `crates/app/src/intent_vm.rs`: `intent_cards_for` and `card` (the label).
- Modify `views/agents/mod.rs` and `views/intents/list.rs`: they pass `meta.shown_in_sentence().as_deref()`.
- Test: `crates/app/tests/workspace_vm.rs`, `crates/app/tests/view_models.rs` (the nine `agent_rows_with` calls gain `None`), `crates/app/tests/intent_vm.rs` (the two `intent_cards_for` calls gain `None`), `crates/app/tests/agents_pane.rs`, `crates/app/tests/intents_pane.rs`.

**Interfaces:**
- Consumes: Task 5 (`agent_rows_with`, `intent_cards_for` with `shape`, `studio_of_two`); Task 3 (`intent_cards_for`'s `programs`); `runtime_in_sentence` (`workspace_vm.rs` ~625).
- Produces:

```rust
// crates/app/src/workspace_vm.rs
/// `runtime_in_sentence` of the runtime while `workspace` has two or more usable runtimes; else None.
pub fn runtime_spoken(workspace: &Workspace, id: &RuntimeId) -> Option<String>;
// crates/app/src/shell_state/domains.rs
impl WorkspaceMeta { pub fn shown_in_sentence(&self) -> Option<String> } // None before set_workspace
// crates/app/src/view_models.rs
pub fn agent_rows_with<'a>(agents: impl IntoIterator<Item = &'a Agent>, selected: Option<AgentId>,
    tabs: &[AgentId], intent_title: impl Fn(IntentId) -> Option<String>, programs: &RowPrograms,
    shape: RuntimeShape, runtime: Option<&str>) -> Vec<AgentRowVm>;
fn agent_label(name: &str, program: AgentProgram, warning: Option<ProgramWarning>, kind: StateKind,
    runtime: Option<&str>, marks: &[AgentMark], title: Option<&str>) -> String;
// crates/app/src/intent_vm.rs
pub fn intent_cards_for(intents: &[&Intent], agents: &[&Agent], filter: IntentFilterChoice,
    now: DateTime<FixedOffset>, programs: &RowPrograms, shape: RuntimeShape, runtime: Option<&str>)
    -> Vec<IntentCardVm>;
```

- [ ] **Step 1: Write the failing tests.**
  - **In `workspace_vm.rs`, `a_runtime_is_spoken_only_with_two_usable_runtimes`:**
    - With `studio_of_two`, this computer is `Some("this computer")` and build box is `Some("build box")`.
    - One usable runtime beside a kept one is `None`.
  - **In `view_models.rs`, `the_runtime_follows_the_state_in_a_row_s_label`.** Mercury (Claude Code), working, with the intent "Fix the zoom":
    - `Some("build box")` gives `"Mercury, Claude Code, working, on build box, Fix the zoom"`.
    - `None` gives the built `"Mercury, Claude Code, working, Fix the zoom"`.
    - With Claude Code warned of as held: `"Mercury, Claude Code is held, working, on build box, Fix the zoom"`.
    - With a container agent, the mark's label follows "on build box": `"Mercury, Claude Code, working, on build box, Container, Fix the zoom"`.
  - **In `view_models.rs`, `a_row_s_debug_line_holds_no_runtime_name`:** `format!("{row:?}")` does not contain `"build box"`.
  - **In `intent_vm.rs`, `the_runtime_follows_the_state_in_a_card_s_label`:** `"Fix the zoom, Sent, on build box"`; with `None`, `"Fix the zoom, Sent"`.
  - **In `agents_pane.rs`, `the_label_follows_the_workspace_s_runtimes`.** With `studio_of_two` showing build box:
    - The row's accessibility label (`find(agent_row_id(..)).label()`) is `"Mercury, Claude Code, working, on build box"`, and so is the compact marker's.
    - After the same removal as Task 5's `the_open_shell_s_dots_follow_the_workspace_s_runtimes`, it is `"Mercury, Claude Code, working"`.
  - **In `intents_pane.rs`:** the card's label with build box shown.
- [ ] **Step 2: Run:** `nice -n 10 cargo test -p smithagents-app --test workspace_vm --test view_models --test intent_vm --test agents_pane --test intents_pane`. Expected: fail.
- [ ] **Step 3: Implement:** `", on {runtime}"` goes right after the state, before the marks and the title, in both labels. The program part is unchanged.
- [ ] **Step 4: Run** Step 2's binaries, then `nice -n 10 cargo test -p smithagents-app`.
- [ ] **Step 5: Check and commit.** Run the check. Commit: `feat(app): a screen reader hears the runtime with each agent and intent`.

### Task 8: The guides

**Files:**
- Modify `docs/workspaces.md`:
  - a new paragraph after "The Runtime selector" (~38-44);
  - the selector menu's first bullet;
  - "The list's file", after the `isolation` bullet (~484);
  - "Not built / known gaps" (~512);
  - a new last section and its Contents entry.
- Modify `docs/limits.md` (~131).
- Modify `docs/agent-programs.md`: the app's part, the agent row's sentence. Agent programs in the app writes it in its last task, after this plan was revised, so find it by its words ("warning mark", "the dot keeps the agent's state").

**Interfaces:**
- Consumes: what Tasks 1 to 7 built. The texts below are the design's.

- [ ] **Step 1: Write the texts.**
  - **In `docs/workspaces.md`, after the menu's paragraph** ("The menu is made as it opens…"), add `<a id="a-runtimes-shape"></a>**A runtime's shape.**` followed by: "While the Workspace has two or more runtimes this version can use, each runtime has a shape, and its status dots are drawn in it: the agents' dots in the agents list and the compact pane, the dot in a chat's header, the intents' dots, and the Runtime selector's dot. The shapes are a circle, a triangle, a square, a pentagon and a six-point star. A runtime added takes the first that no other runtime of its Workspace has, and after five the one fewest have; it keeps it when others are removed. With one runtime every dot is a circle. Whatever its shape, the dot's colour and fill say the agent's state: green while it works, faded while its turn is quiet, yellow and half filled while it waits for your next message, red and cut across the middle when it stopped unexpectedly or its program is held or cannot run, hollow while idle. An agent at work stays green while its program is held or cannot run. An intent's dot means the same: green while it is polished, yellow while it waits for your answers, your review or your Send, red when its polish failed or, queued, its program is held or cannot run, hollow while it waits its turn, and hollow and faded once resolved; a sent intent's dot is its agent's. The Runtime selector's menu, the runtime's popover and the runtime's row on the start page show each runtime's shape before its name, and a screen reader hears the runtime with each agent and intent: "Mercury, Claude Code, working, on build box"."
  - **The menu's first bullet** keeps its first sentence. The sentence "A row has a name and nothing more: no dot, count or word, since only the runtime shown has a connection, and the dot, the mark and the popover are its alone." becomes: "Each row starts with the runtime's shape, then its name, and has nothing more: no count or word, since only the runtime shown has a connection."
  - **After the `isolation` bullet:** "`shape`: `"circle"`, `"triangle"`, `"square"`, `"pentagon"` or `"star"`, written only while its Workspace has two or more runtimes. A runtime without one is given one when the list is read, in the Workspace's order, written at the next save. Any other value is kept as it came, and the runtime is drawn with the shape it would be given. To change a shape, edit it while SmithAgents is closed."
  - **In "Not built / known gaps":** "**A runtime's shape is changed only in the list's file.**"
  - **The new last section** is `## Manual check before release (for testers)`, added to the Contents line. It says: "No automated test sees a drawn shape: the tests check which shape and fill each dot is given, and the circle's paint. After a build, with a Workspace of two runtimes or more, check:" and then "1. At 100% and 200% scale, in both themes, the five shapes read apart filled, hollow, faded, half-filled and cut (the pentagon from the circle too), a hollow triangle and star still show their hole, and a yellow half-filled dot reads on a row and on a selected row."
  - **In `docs/limits.md`**, the popover's sentence "It says, top to bottom: "Runtime: \<shown name\>"," becomes "It says, top to bottom: "Runtime: \<shown name\>" (drawn after the runtime's shape while the Workspace has two or more runtimes this version can use),".
  - **In `docs/agent-programs.md`, the agent row's sentence:**
    - Its warning mark goes: while the program cannot run or is held, the program's name is in the warning tone with nothing before it, and is followed in the same tone by "(held)" or "(cannot run)", as in "Claude Code (held)".
    - Where it says the dot keeps the agent's state, it says: "An idle or done agent's dot is red and cut across the middle while its program is held or cannot run; an agent at work stays green ([a runtime's shape](workspaces.md#a-runtimes-shape))."
    - What a screen reader hears ("is held", "cannot run") is unchanged.
- [ ] **Step 2: Run** `nice -n 10 cargo test -p smithagents-app --test vocabulary` and every app test that reads the guides. Expected: pass.
- [ ] **Step 3: Check and commit.** Run the check. Commit: `docs: a runtime's shape and the state's colours in the guides`.

## After the last task

- No daemon, client, core or wire file changed, and no migration was added (`git diff --stat main...HEAD`).
- No warning mark is left on an agent's row: `agent_program_warning_id` is gone, and `git grep -n TriangleAlert crates/app/src/views/agents` finds nothing.
- The coordinator runs the guide's manual check on the first bundle: at 8 px, the pentagon against the circle and the hollow star are the risks the design names.
