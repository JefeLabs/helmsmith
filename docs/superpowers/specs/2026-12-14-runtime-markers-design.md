# Runtime markers: the shape of an agent's status dot (Design)

Status: written 2026-12-14 for decision 358; rulings in decision 367 (accepted, with 313's cue
built here); the fill's colours revised to the owner's four, with blocked and without decision
368's warning triangle (decision 371 and its addendum); the coordinator's rulings on that
revision (line 1 words a warned program; an intent's own dots take the four meanings). Small: one plan,
`docs/superpowers/plans/2026-12-14-runtime-markers.md`. Amends decisions 313 and 368 and the
Workspace-runtimes design's D26 (`2026-11-30-workspace-runtimes-design.md`).

Legend: **[owner]** = the owner's words. **[my call]** = the designer's, collected at the end.

## Intent

The owner: "an agent should have its own color (already supported) but also think a marker for
each runtime should be reflected (maybe the shape of status icon?) circle, triangle, square, 5
side polygon, 6 star" **[owner, decision 358; 356 draws the color as an outline]**. So the **shape
of the status dot** is the runtime's, in that order, and no other mark is added to a row. The
dot's fill says the agent's state: "color of fill should show green active, yellow need human
feedback, red block or system, clear idle, the shape should display the runtime agent is on"
**[owner, decision 371]**.

## Goals, non-goals, anti-goals

- Goals: a shape per runtime that another's Add or removal never changes; every agent and
  runtime status dot in its runtime's shape; one runtime keeps circles; the fill's colour in the
  owner's four, with a fill per state as the second cue (decisions 313 and 371, section 6); an
  idle or done agent whose program is held or cannot run drawn blocked; an intent's own dots in
  the same four meanings; decision 368's warning triangle replaced by words on line 1; the
  selector, its menu, the popover and the start page as the legend; the runtime spoken.
- Non-goals: changing a shape in the app; B3 plans 3 and 4.
- Anti-goals: a shape never says a state, a color never says a runtime; no daemon, wire or
  database change.

## Constraints (what is built)

- **The dot.** `view_models.rs` `DotStyle { token, filled, dimmed }`, `state_dot` (~337-380);
  `views/agents/mod.rs` `status_dot(style, size, color) -> Div` (~905), a `rounded_full` div with
  a background or a 2 px border. Every caller draws 8 px: the row (`ROW_DOT`, also line 2's
  indent), the compact marker (in a 12 px surface disc, ~760), the chat header (in a 16 px ring of
  the agent's hue, `views/chat/header.rs`), the intent cards (`views/intents/list.rs` ~206), and
  `views/workspaces/card.rs` (the Workspace's button ~907, the selector ~1205, the compact runtime
  marker ~1145, all `card_dot`).
- **Programs** (merged with agent programs in the app, before this is built; decision 368). The
  agents pane builds `RowPrograms` (`view_models.rs`: the runtime's default program, and each
  program held or not usable with its `ProgramWarning`, `Held` or `CannotRun`) in its private
  `row_programs`, from the programs status, the agent defaults and the connection's clock. Line 1
  draws a warned program's name in `status-warn` after a `TriangleAlert` icon. The label is
  `"<name>, <program>, <state>"`, its program part `"<program> is held"` or `"<program> cannot
  run"` while warned (`agent_rows_with`, `agent_label`). The chat header and a Sent intent's card
  draw the agent's `state_dot` and read no programs.
- **Runtimes.** `workspaces.rs`: runtimes in order (`runtime`, then `more_runtimes`), unique ids,
  at most `MAX_RUNTIMES` (16) added; removing the first promotes the next. Unknown keys are kept
  in place; `isolation` is the model of a per-runtime key (`read` ~1827, `runtime_value` ~2137,
  `filled` ~2071). Launching writes nothing.
- **One runtime shown at a time** (B3 plans 3 and 4 unbuilt). `WorkspaceMeta`
  (`shell_state/domains.rs` ~186) holds the whole `Workspace` and the shown runtime; an `Agent`
  carries no runtime id. `selector_vm` makes the selector a menu while
  `workspace.usable().count() >= 2`; its rows are names only.
- **Tests read a dot's color as a quad** (`painted_at`, `tests/common/ui.rs` ~203); GPUI's test
  support reads no painted path. `text_scale.rs` expects two texts per row and only the initial in
  a compact marker, so a `test_alt_text` on the dot would break them.
- **Drawing.** gpui-pre has `canvas`, `PathBuilder::fill()` (even-odd) and `paint_path`, which
  applies the element's opacity. The icon catalog is stroke-only Lucide, with no six-point star.

## The design

### 1. The shape, stored per runtime [my call]

```rust
// crates/app/src/workspaces.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuntimeShape { Circle, Triangle, Square, Pentagon, Star }
impl RuntimeShape {
    pub const ORDER: [RuntimeShape; 5]; // the owner's order
    pub fn as_str(self) -> &'static str; // "circle" | "triangle" | "square" | "pentagon" | "star"
    pub fn parse(text: &str) -> Option<Self>;
}
/// The first shape of ORDER that no shape in `held` is; when all five are held, the one held
/// fewest times, ties in ORDER (as agent colors are given, architecture decision 23).
pub fn next_shape(held: impl IntoIterator<Item = RuntimeShape>) -> RuntimeShape;
pub struct Runtime { /* as today, and */ pub shape: RuntimeShape } // the shape it is drawn in
```

- **Stored** as the key `"shape"` of a runtime object in `app-workspaces.json`:
  `{ "id": "0d3f…", "name": "build box", "kind": "ssh", …, "shape": "triangle" }`, at the end of
  an object that lacked it.
- **Given at Add.** `add_runtime` gives `next_shape(held)`: `held` is the shape of every runtime
  of the Workspace, a kept runtime's raw `shape` included when it is one of the five texts.
  `WorkspaceList::add` gives the first runtime `Circle`.
- **Read.** One of the five texts is the runtime's shape. Absent, or any other value
  (`"hexagon"`, `3`): given at read, in the Workspace's order, `next_shape` of what is held so far
  (the readable values first), so the same file always reads the same shapes and a later Add
  counts it as held. An absent one is written at the list's next save; another value is kept as
  it came, as `isolation`'s are, and never written over.
- **Written** only while the Workspace has two or more runtimes (kept ones count): a Workspace
  nobody added a runtime to is written byte for byte as today.
- **Kept.** A removal changes no other runtime's shape, also when the next moves into `runtime`:
  the key travels with its object. A removal that leaves one runtime makes its shape the
  `Circle` (not written while alone; the next read would give the circle too), so a runtime added
  later never changes the look of the one already there. A usable runtime left beside a kept one
  keeps its own shape, in the file and at the next read: it is drawn as the circle while it is the
  only usable one, and in its own shape again once another is added, which may take the circle
  (a kept runtime's stored shape counts as held, so making the usable one the circle could give two
  runtimes one shape once the kept one can be used, and would rewrite a stored shape).
- **Past five** (6 to 16): shapes repeat, fewest first (the sixth is a circle). Two runtimes with
  one shape are legal, from Add or a hand edit; the spoken label and the agent's card name each.
- **Changing one:** not in the app [my call]; the guide says to edit `shape` with SmithAgents closed.

### 2. The shape shown

```rust
// crates/app/src/workspace_vm.rs
/// Circle while `workspace` has fewer than two usable runtimes (the test of `selector_vm`);
/// else the runtime's `shape`.
pub fn runtime_shape(workspace: &Workspace, id: &RuntimeId) -> RuntimeShape;
// shell_state/domains.rs
impl WorkspaceMeta { pub fn shown_shape(&self) -> RuntimeShape } // Circle before set_workspace
```

Shapes and the legend appear together, exactly when the selector is a menu. `AgentRowVm` and
`IntentCardVm` gain `shape: RuntimeShape`, today `shown_shape()` for every row; B3 plan 4 fills
each row from its own runtime with `runtime_shape` and changes nothing else. The agents pane, the
Intents pane and the chat redraw when `WorkspaceMeta` changes (none observes it today), so a
runtime added to or removed from the open Workspace changes their dots and labels at once.

### 3. Drawing [my call]

`status_dot(style: DotStyle, shape: RuntimeShape, size: f32, color: Hsla) -> Div` keeps its
`Div`, its box and its callers' ids and layout. The **circle is drawn with quads in every fill**
(solid and ring exactly as today), so one runtime's idle dot is unchanged pixel for pixel and its
working and quiet dots change in colour only; done, stopped and blocked change on every shape
(section 6). Every test that reads a
dot's color through `painted_at` today opens one runtime; none reads the selector's dot
(`RUNTIME_DOT_ID`), and the held-queue mark stays a circle. The other four shapes are a
`canvas`, one path through `PathBuilder::fill()` and `paint_path` (a path that fails to build
paints nothing; no `unwrap`). Each dot holds one child `div` that fills its box, with the new id
`dot_look_id(shape, fill)` ("dot-triangle-split", "dot-circle-ring"): the drawing's holder and
the tests' hook.

**Sizes** are in px, as today's dot is, so they do not follow the text size. A new module
`crates/app/src/dot_shapes.rs` has the pure geometry: `outline(shape, size) -> Vec<[f32; 2]>`,
one closed outline about the box's centre. With `d` the box (8 px), each shape is regular, set
by its circumradius `R` so its area matches the circle's where it fits:

| Shape | R | At 8 px | Area / circle's | Hollow edge |
|---|---|---|---|---|
| circle | 0.5 d | r 4 | 100% | 2 px (today) |
| triangle, point up | 0.7 d (capped) | side 9.7 | 81% | 1.4 px |
| square, top edge flat | 0.625 d | side 7.07 | 99% | 1.77 px |
| pentagon, point up | 0.575 d | R 4.6 | 100% | 1.86 px |
| six-point star, point up, one 12-vertex outline | 0.675 d | R 5.4 | 100% | 1.35 px |

Every vertex is within 0.7 d (5.6 px) of the centre: inside the compact marker's 12 px disc and
the chat header ring's 12 px opening. A shape overhangs its 8 px box by at most 1.6 px, into the
row's 6 px gap before the name; line 2's indent stays `ROW_DOT`.

**Fill** (section 6 gives each state's). Solid: the outline. **Ring:** the outline and, inside
it, the same shape at half the size as a hole (even-odd): today's ring is exactly that for the
circle (r 4, hole 2). **Dimmed:** the div's `opacity(0.5)`, which `paint_path` applies. Color:
the state's token (section 6).

### 4. Where it shows

| Surface | Verdict |
|---|---|
| Agent row, compact marker | the row's `shape`; the compact marker's 12 px backing disc stays round |
| Chat header | the dot takes the agent's runtime's shape; the ring (the agent's hue) stays round |
| Intent cards, every card | the shown runtime's shape: intents belong to their runtime as agents do |
| Runtime selector's dot, compact runtime marker's dot | the shown runtime's shape, in the connection's color |
| Runtime selector's menu | each usable row starts with its shape, filled, in `muted-foreground`, not dimmed; a kept row starts with an empty 8 px gap (`SelectorRowVm.shape: Option<RuntimeShape>`) |
| The runtime's popover (its info area) | its runtime line ("Runtime: \<shown name\>", after the Workspace's name in the compact pane) starts with the shown runtime's shape, as the menu draws it (`CardVm.shape: Option<RuntimeShape>`, `None` with one usable runtime) |
| Start page, a runtime's row | starts with its shape while its Workspace has two or more usable runtimes (`RuntimeRowVm.shape`) |
| The Workspace's own dot, alert chips, sign-in marks, rail and status bar dots, the held-queue mark | stay circles: none is a runtime's or an agent's status |

### 5. What a screen reader hears [my call on order; words from D26]

Only while the Workspace has two or more usable runtimes, `runtime_in_sentence` of the runtime
follows the state:

- An agent's row and compact marker: the label as built with agent programs (`"<name>, <program>,
  <state label>"`, its program part `"<program> is held"` or `"<program> cannot run"` while
  warned), then `", on <runtime>"`, then the marks and the intent's title as today: "Mercury,
  Claude Code, working, on build box, Fix the zoom"; "Venus, Codex cannot run, idle, on this
  computer". `agent_label` and `agent_rows_with` take `runtime: Option<&str>`.
- An intent card: `"<title>, <state>, on <runtime>"`: "Fix the zoom, Sent, on build box".
- The chat header's dot, as today, is not in the tree; the agent's card (hover) already names
  the runtime in words ("Runtime"), and the selector names the runtime shown.

No log line takes a label: `AgentRowVm`'s `Debug` prints its length, and no log prints an
`IntentCardVm`.

### 6. The state's fill colour, with decision 313's cue (decisions 367 and 371)

The fill's colour says the state in the owner's four: green while the agent works, yellow while
it waits for the person's input, red when it is blocked or the system failed, clear (the outline
only) when idle **[owner, 371]**. 313 gave done and stopped "dot shapes of their own"; the
outline is the runtime's **[owner, 358]**, so each state keeps a fill of its own inside it as the
second cue, built in this plan **[decision 367]**: green, yellow and red differ by hue alone for
people who cannot tell red from green. `DotStyle { token, fill: DotFill, dimmed }` replaces
`filled: bool`:

```rust
// crates/app/src/view_models.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DotFill { Solid, Ring, Half, Split } // as_str: "solid" | "ring" | "half" | "split"
```

| State | Token | Fill | Dimmed | What it looks like |
|---|---|---|---|---|
| idle | `muted-foreground` | Ring | no | clear: the outline with a half-size hole (today's ring) |
| working | `status-ok` | Solid | no | green, filled |
| quiet | `status-ok` | Solid | yes | green, filled, at half opacity |
| done (waiting for the person's input) | `status-warn` | Half | no | yellow, filled below the box's centre; above it, the ring with its hole |
| blocked: not working, and its program is held or cannot run | `status-error` | Split | no | red, filled, cut across by an unpainted band 0.25 d tall (2 px) centred on the middle of its height |
| stopped unexpectedly (dead) | `status-error` | Split | no | as blocked |

- **Done stays yellow until the next message starts a turn** **[owner, 371 addendum]**. The
  daemon leaves an agent `done` after every turn that ends normally, so yellow is that state's
  own colour; the next message makes the agent working (green). No "seen" mark is kept, and
  opening the agent's chat changes nothing.
- **Blocked is the app's, with no wire change.** An agent is blocked while its state is idle or
  done and `RowPrograms` warns of its program (`Held` or `CannotRun`): the same status that makes
  the label say "is held" or "cannot run", so the dot and the words never disagree, and nothing
  is blocked before the programs status is read. A working or quiet agent stays green while its
  program is warned of, since its turn is running; a stopped one stays stopped. The daemon's
  `Blocked`, `Waiting` and `Stopped` still read as idle, as today. Yellow for a question or an
  approval in the middle of a turn needs a signal the daemon does not send: not this design.
- **Blocked is the dot's, not a state of its own.** `agent_dot(kind, warning)` (`view_models.rs`)
  gives stopped's style to an idle or done kind with a warning, else `state_dot(kind)`. The
  state's kind and words stay the daemon's ("idle", "done"), on line 2, in the label and on the
  card; only the dot changes. It is drawn wherever an agent's dot is: the row and the compact
  marker, the chat header (which draws the agent's state as the agents pane draws it) and a Sent
  intent's card (whose dot is its agent's). The plan's "Decisions made while planning" says why.
- **Red twice, on purpose.** Blocked and stopped are one dot. A screen reader tells them apart by
  the label ("Venus, Codex cannot run, idle" against "Earth, Claude Code, stopped
  unexpectedly"), and the agent's card by its words: a blocked agent's card ends with its
  program's warning.
- **Decision 368's warning triangle goes, and line 1 says why in words.** The `TriangleAlert`
  icon before a warned program's name on line 1 is removed: a triangle is a runtime's shape, and
  the red fill says blocked. In its place, line 1 reads the program's name and then, in the same
  `status-warn` tone, " (held)" or " (cannot run)": "Claude Code (held)", "Codex (cannot run)",
  whatever the agent's state, so the tone is never the only cue (a working agent's dot stays
  green). A program that is fine shows its name alone, as built. The label keeps "<program> is
  held" and "<program> cannot run", and the card its sentence. As a row narrows, line 1's parts
  leave in a fixed order, none coming back and none passing the row's edge: the program's name
  (its "(held)" or "(cannot run)" stays alone), then the marks once the agent's name would be
  cut below min(its width, 4 rem), then the warning once it would be cut below min(its width,
  2 rem), the name going last.
- **The chat follows a hold at once.** The chat view keeps its header dot as it keeps its header
  detail, and its observer of the programs status compares the dot too, so a hold that begins or
  ends redraws the header without anything else changing.

An intent's own dots take the same four meanings **[coordinator's ruling on decision 371]**:
green while something runs for it, yellow while it waits on the person, red when it failed,
clear while nothing happens. Each uses the fill of its colour in the agents' table, so the two
tables together never differ by colour alone.

| Intent | Meaning | Token | Fill | Dimmed | Why |
|---|---|---|---|---|---|
| Draft, Polishing | active | `status-ok` | Solid | no | a polish pass is running for it |
| Draft, Questions | waiting on the person | `status-warn` | Half | no | the polish waits for the person's answers |
| Draft, Review | waiting on the person | `status-warn` | Half | no | the polished intent waits for the person to accept or change it |
| Draft, Polish failed | failed | `status-error` | Split | no | the pass failed, and only the person's run again moves it on |
| Complete | waiting on the person | `status-warn` | Half | no | it is ready and waits for the person's Send |
| Queued | nothing happening | `muted-foreground` | Ring | no | sent, it waits its turn: nothing runs for it yet, and the queue starts it without the person |
| Queued, its program held or cannot run | blocked | `status-error` | Split | no | it cannot start until its program is fixed; its program is its own, else the runtime's default, read from `RowPrograms` as the card's meta reads it; the meta names it as line 1 does ("Claude Code (held)"), default or not, first, then the intent's state, then the other parts in their order ("Claude Code (held) \| Queued \| \<created\> \| \<age\>"), so a meta cut from the right still says why; the label adds "Claude Code is held", and the opened intent's waiting sentence says the same **[decision 381]** |
| Sent, its agent in the app | its agent's | its agent's `agent_dot` | | | the agent's state is the intent's |
| Sent, its agent not in the app | nothing happening | `muted-foreground` | Ring | no | nothing the app can show runs for it (today's) |
| Resolved | nothing happening | `muted-foreground` | Ring | yes | finished: nothing more happens, and faded, it stays out of the way |

**Half is cut at the box's centre**, where the ring's half-size hole is centred, so the hole's
upper half always shows (cut at the middle of the triangle's height, about 1 px² of hole would be
left and a done triangle would read as filled). **Split's band is centred on the middle of the
height**, halfway between the outline's top and bottom: the centre for the circle, square and
star, 0.175 d above it for the triangle, 0.055 d for the pentagon. So no part is thin at 8 px:
Split's two pieces are each at least 2.5 px tall (the square's), Half's filled part at least
2.8 px (0.35 d, the triangle's base), and Ring's edges at least 1.35 px. Any two states differ in
fill or dimming, never in color alone, but blocked and stopped, which are one dot. Both themes:
an unpainted part shows the surface under the dot (the row, a selected row, the compact disc),
and a painted one is the state's token, as the theme gives it. `intent_dot` follows the intents'
table; `card_dot` is Solid.

**Drawing.** Paths: Half paints the ring's outlines with a content mask above the box's centre and
the solid outline with one below it (`window.with_content_mask`); Split paints the solid outline
twice, masked to above and below the band. The circle stays quads: Half is the ring div and the
disc div, each inside a box with `overflow_hidden` that keeps its half; Split is the disc in two
such boxes, one each side of the band. A test reading a dot's color reads a quarter of the box
below its centre, which is painted in every fill but Ring. Docs that call the fill a "shape"
(`agents/mod.rs` ~24, `DotStyle`'s doc) say "fill", and the agents pane's "a held program is told
by its name, never by the dot" says when an agent is blocked.

## Approaches considered

1. **A stored key in `app-workspaces.json` (chosen):** stable through removals and promotions,
   kept by older apps as an unknown key. (`app-state.json` was refused: an older app drops its
   `runtimes` on save.)
2. **The runtime's place in the list:** nothing stored, but a removal reshuffles every shape
   after it. Refused by the brief.
3. **A hash of the runtime's id:** stable, but two runtimes share a shape one time in five.

Drawing: canvas paths (chosen) over Lucide SVGs (stroke-only, no six-point star) and SVG files
of our own (the repo embeds no SVG copy; two files per shape).

## How it is tested (no real tools, no screen)

- `tests/dot_shapes.rs`: per shape, the vertex count (3, 4, 5, 12), every vertex within 0.7 d,
  the shoelace area within 80% to 101% of the circle's, the hole the outline halved, the
  square's top edge horizontal; the middle of each height; Split's band 0.25 d with two pieces at
  least 0.3 d tall, and Half's filled part at least 0.35 d with the hole's upper half above the cut.
- `tests/view_models.rs`: each state's token and fill (the table in section 6); any two of the
  five state kinds differ in fill or dimming; `agent_dot` gives stopped's dot to an idle or done
  agent whose program is warned of and the state's own dot to every other, and a blocked row
  keeps its state's kind and words; a warned program's line 1 text is "Claude Code (held)" or
  "Codex (cannot run)", and a fine one's its name alone. `tests/intent_vm.rs`: an intent's own
  dots are the intents' table, and a Sent intent's dot is its agent's `agent_dot`.
- `tests/workspace_runtimes.rs`, `tests/workspaces_older_app.rs`: `next_shape`; Add gives the
  next; a file without `shape` reads circle, triangle, square and writes them at the next save;
  removing the first keeps the second's shape; a pair's survivor becomes the circle; a sixth
  runtime is a circle; `"hexagon"` is kept, drawn as given at read and held by a later Add; a
  one-runtime Workspace's bytes are unchanged; a kept runtime's raw shape counts as held.
- `tests/workspace_vm.rs`, `tests/view_models.rs`, `tests/intent_vm.rs`: `runtime_shape`, the
  legend's `shape` fields, the labels with and without a runtime.
- UI (`agents_pane.rs`, `intents_pane.rs`, `chat_ui.rs`, `several_runtimes.rs` and its two-runtime
  fixture): `dot-triangle-solid` in the row, marker, header, card and selector with the second
  runtime shown; with one, `dot-circle-<fill>` per state, a done and a stopped dot painted in
  their tokens a quarter of the box below the centre (the four tests that read a done or stopped
  dot's centre today move there: `agents_pane.rs`'s `a_row_paints_its_agent_color_and_its_status_token`,
  `the_compact_strip_shows_a_marker_per_agent_and_nothing_overflows_it` and
  `a_held_programs_name_sits_after_the_agents_and_the_dot_keeps_its_state`, `intents_pane.rs`'s
  `a_card_shows_slug_title_meta_and_preview`; the tests that pin `status-info` for working take
  `status-ok`). An idle agent whose program cannot run and a done one whose program is held draw
  `dot-circle-split` in `status-error` in the row, the marker, the chat header and a Sent card; a
  working one stays `dot-circle-solid` in `status-ok`; nothing stands between the agent's name and
  its program's, which reads "agy (held)" or "Codex (cannot run)". As the pane narrows to its
  narrowest width (100 px), at 100% and 150% text, line 1's parts leave in their order (the
  program's name, then the marks, then the warning, the agent's name staying) at the widths the
  tests' own shaped widths give, each part drawn is whole, none returns, and every part
  of every kind of row (plain, a container, a container whose program is held or cannot run,
  Strands Box or Docker Sandboxes with a held program) lies inside the row. The chat's header
  dot follows a hold read with no frame drawn (the view's own dot, after
  its observer runs). An Add or a removal on the open Workspace redraws the open shell's dots and
  labels. `text_scale.rs`, smallest and largest text: a shape's extent (centre ± 0.7 d) lies
  inside its row, left of the name.
- A path's color is not read headlessly: it is the `color` argument the circle's quad gets.

## Compatibility

App only: no `PROTOCOL` change, no migration, no wire change; the file stays `"version": 1`.
An older SmithAgents keeps `shape` as a key it does not know; a runtime it adds has none, and
this version gives it one at its next read. Multi-runtime lists written before this version
gain `shape` on their runtimes at the next save (tests that pin those bytes are updated).

## The guides

`docs/workspaces.md`:
- After "The Runtime selector", `<a id="a-runtimes-shape"></a>`: "**A runtime's shape.** While
  the Workspace has two or more runtimes this version can use, each runtime has a shape, and its
  status dots are drawn in it: the agents' dots in the agents list and the compact pane, the dot
  in a chat's header, the intents' dots, and the Runtime selector's dot (in the compact pane, the
  runtime's marker). The shapes are a circle, a triangle, a square, a pentagon and a six-point
  star. A runtime added takes the first that no other runtime of its Workspace has, and after five
  the one fewest have; it keeps it when others are removed while two or more are left; the one
  left alone is a circle again. One left beside a runtime this version cannot use keeps its own
  shape: it is drawn as a circle while it is the only one this version can use, and in its own
  shape again once another is added. With one runtime every dot is a circle. Whatever its shape, the
  dot's colour and fill say the agent's state: green while it works, faded while its turn is quiet, yellow and
  half filled while it waits for your next message, red and cut across the middle when it stopped
  unexpectedly or its program is held or cannot run, hollow while idle. An agent at work stays
  green while its program is held or cannot run. The Runtime selector's menu, the runtime's
  popover and the runtime's row on the start page show each runtime's shape before its name, and
  a screen reader hears the runtime with each agent and intent: "Mercury, Claude Code, working, on
  build box"."
- The selector's first bullet: "Each row starts with the runtime's shape, then its name, and has
  nothing more: no count or word, since only the runtime shown has a connection."
- "The list's file", after `isolation`: "`shape`: `"circle"`, `"triangle"`, `"square"`,
  `"pentagon"` or `"star"`, written only while its Workspace has two or more runtimes. A runtime
  without one is given one when the list is read, in the Workspace's order, written at the next
  save. Any other value is kept as it came, and the runtime is drawn with the shape it would be
  given. To change a shape, edit it while SmithAgents is closed."
- "Not built / known gaps": "**A runtime's shape is changed only in the list's file.**" A manual
  check: "At 100% and 200% scale, in both themes, the five shapes read apart filled, hollow,
  faded, half-filled and cut (the pentagon from the circle too), a hollow triangle and star
  still show their hole, and a yellow half-filled dot reads on a row and on a selected row."

`docs/limits.md` ~131: the popover's runtime line is "drawn after the runtime's shape while the
Workspace has two or more runtimes".

`docs/agent-programs.md`, the app's part (written with agent programs in the app): the row's
sentence loses its warning mark, and says the program's name is followed, in the same tone, by
"(held)" or "(cannot run)"; where it says the dot keeps the agent's state it says: "An idle or
done agent's dot is red and cut across the middle while its program is held or cannot run; an
agent at work stays green."

`docs/workspaces.md`'s paragraph on a runtime's shape (above) adds, after "An agent at work stays
green while its program is held or cannot run.": "An intent's dot means the same: green while it is polished, yellow while it waits for your answers,
your review or your Send, red when its polish failed or, queued, its program is held or cannot
run, hollow while it waits its turn, and hollow and faded once resolved; a sent intent's dot is
its agent's."

## The plan, and what is left to the builder

One plan, eight tasks (the plan's file says them). Building waits for agent programs in the app
to merge, since both edit `view_models.rs` and `agents/mod.rs`, and blocked reads its
`RowPrograms` **[decisions 367, 371]**. Left to the
builder: names past those above, and the legend's gap after the shape (the menu's own item gap).

## Risks

- **Legibility at 8 px:** the hollow star's 1.35 px and triangle's 1.4 px edges may smear at 1x,
  and the pentagon (R 4.6) is within a pixel of the circle (r 4). Nothing headless sees it: the
  guide's manual check, run by the coordinator on the first bundle.
- **Path colors are not tested headlessly** (above).
- **Until B3 plan 4, every row of a shell shares the shown runtime's shape:** the shape tells
  runtimes apart across a switch, and in the legend, not yet row from row.
- **Merges:** B3 plan 4 and the multi-repository app plan touch `agents/mod.rs`,
  `view_models.rs` and `workspaces.rs`; whichever merges second takes `main`.
- **Yellow on the light theme:** half an 8 px dot in `status-warn` on a light row; the guide's
  manual check covers it.

## Calls made for the owner (to verify)

1. Stored per runtime in `app-workspaces.json`, given at Add as the first free in your order,
   kept through removals; a runtime left alone becomes the circle, and one left beside a kept
   runtime keeps its own shape.
2. Past five runtimes, shapes repeat, fewest first. 3. No change in the app; the file can.
4. Shapes show only with two or more usable runtimes, the test that makes the selector a menu.
5. Intent cards, the selector's dot, its menu, the popover and the start page's rows carry
   shapes; the Workspace's own dot stays a circle.
6. Sizes match the circle's area (the triangle 81%, capped to fit); hollow is a half-size hole.
7. Spoken: "<name>, <program>, <state>, on <runtime>", and "<title>, <state>, on <runtime>" for
   intents.
8. Decision 313 keeps its aim, not its shapes: the fill's colour is your four (decision 371), and
   done is yellow and half filled, blocked and stopped red and cut across the middle, on every
   shape (decision 367, revised by 371).
9. D26's text mark at the row's end is replaced by the shape; its accessible words stay
   (accepted, decision 367).
10. Blocked is the dot's, not a state of its own: an idle or done agent whose program is held or
    cannot run, drawn so in the row, the compact marker, the chat header and a Sent intent's
    card; a working one stays green; line 2, the label and the card keep the state's word.
11. An intent's own dots take the four meanings (the intents' table in section 6): Complete
    is yellow, as it waits for your Send; Queued is clear, as nothing runs for it yet, and red
    while its program is held or cannot run, as it cannot start until that is fixed.
