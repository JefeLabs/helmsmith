# Runtime markers: the shape of an agent's status dot (Design)

Status: written 2026-12-14 for decision 358; rulings in decision 367 (accepted, with 313's cue
built here). Small: one plan, `docs/superpowers/plans/2026-12-14-runtime-markers.md`. Amends
decision 313 and the Workspace-runtimes design's D26 (`2026-11-30-workspace-runtimes-design.md`).

Legend: **[owner]** = the owner's words. **[my call]** = the designer's, collected at the end.

## Intent

The owner: "an agent should have its own color (already supported) but also think a marker for
each runtime should be reflected (maybe the shape of status icon?) circle, triangle, square, 5
side polygon, 6 star" **[owner, decision 358; 356 draws the color as an outline]**. So the **shape
of the status dot** is the runtime's, in that order, and no other mark is added to a row; the
dot's color and fill keep saying the agent's state.

## Goals, non-goals, anti-goals

- Goals: a shape per runtime that another's Add or removal never changes; every agent and
  runtime status dot in its runtime's shape; one runtime keeps circles; done and stopped get a
  fill of their own (decision 313, section 6); the selector, its menu, the popover and the start
  page as the legend; the runtime spoken.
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
  later never changes the look of the one already there.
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
(solid and ring exactly as today), so one runtime's idle, working and quiet dots are unchanged
pixel for pixel; done and stopped change on every shape (section 6). Every test that reads a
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
the state's token, as today.

### 4. Where it shows

| Surface | Verdict |
|---|---|
| Agent row, compact marker | the row's `shape`; the compact marker's 12 px backing disc stays round |
| Chat header | the dot takes the agent's runtime's shape; the ring (the agent's hue) stays round |
| Intent cards, every card | the shown runtime's shape: intents belong to their runtime as agents do |
| Runtime selector's dot, compact runtime marker's dot | the shown runtime's shape, in the connection's color |
| Runtime selector's menu | each usable row starts with its shape, filled, in `muted-foreground`, not dimmed; a kept row starts with an empty 8 px gap (`SelectorRowVm.shape: Option<RuntimeShape>`) |
| The runtime's popover (its info area) | its first line starts with the shown runtime's shape, as the menu draws it (`CardVm.shape: Option<RuntimeShape>`, `None` with one usable runtime) |
| Start page, a runtime's row | starts with its shape while its Workspace has two or more usable runtimes (`RuntimeRowVm.shape`) |
| The Workspace's own dot, alert chips, sign-in marks, rail and status bar dots, the held-queue mark | stay circles: none is a runtime's or an agent's status |

### 5. What a screen reader hears [my call on order; words from D26]

Only while the Workspace has two or more usable runtimes, `runtime_in_sentence` of the runtime
follows the state:

- An agent's row and compact marker: `"<name>, <state label>, on <runtime>"`, then the marks and
  the intent's title as today: "Mercury, working, on build box, Fix the zoom"; "Venus, idle, on
  this computer". `agent_label` and `agent_rows_from` take `runtime: Option<&str>`.
- An intent card: `"<title>, <state>, on <runtime>"`: "Fix the zoom, Sent, on build box".
- The chat header's dot, as today, is not in the tree; the agent's card (hover) already names
  the runtime in words ("Runtime"), and the selector names the runtime shown.

No log line takes a label: `AgentRowVm`'s `Debug` prints its length, and no log prints an
`IntentCardVm`.

### 6. The state's fill, with decision 313's cue (decision 367)

313 gave done and stopped "dot shapes of their own"; the outline is now the runtime's
**[owner, 358]**, so they get a fill of their own inside it, built in this plan **[decision 367]**.
`DotStyle { token, fill: DotFill, dimmed }` replaces `filled: bool`:

```rust
// crates/app/src/view_models.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DotFill { Solid, Ring, Half, Split } // as_str: "solid" | "ring" | "half" | "split"
```

| State | Token | Fill | Dimmed | What it looks like |
|---|---|---|---|---|
| idle | `muted-foreground` | Ring | no | hollow: the outline with a half-size hole (today) |
| working | `status-info` | Solid | no | filled (today) |
| quiet | `status-info` | Solid | yes | filled, at half opacity (today) |
| done | `status-ok` | Half | no | filled below the box's centre; above it, the ring with its hole |
| stopped unexpectedly | `status-error` | Split | no | filled, cut across by an unpainted band 0.25 d tall (2 px) centred on the middle of its height |

**Half is cut at the box's centre**, where the ring's half-size hole is centred, so the hole's
upper half always shows (cut at the middle of the triangle's height, about 1 px² of hole would be
left and a done triangle would read as filled). **Split's band is centred on the middle of the
height**, halfway between the outline's top and bottom: the centre for the circle, square and
star, 0.175 d above it for the triangle, 0.055 d for the pentagon. So no part is thin at 8 px:
Split's two pieces are each at least 2.5 px tall (the square's), Half's filled part at least
2.8 px (0.35 d, the triangle's base), and Ring's edges at least 1.35 px. Any two states differ in
fill or dimming, never in color alone. Both themes: an unpainted part shows the surface under the dot (the row, a
selected row, the compact disc), and a painted one is the state's token, as today, so the
contrast is today's. `intent_dot` maps its `filled` to Solid or Ring; a Sent intent's dot is still
its agent's; `card_dot` is Solid.

**Drawing.** Paths: Half paints the ring's outlines with a content mask above the box's centre and
the solid outline with one below it (`window.with_content_mask`); Split paints the solid outline
twice, masked to above and below the band. The circle stays quads: Half is the ring div and the
disc div, each inside a box with `overflow_hidden` that keeps its half; Split is the disc in two
such boxes, one each side of the band. A test reading a dot's color reads a quarter of the box
below its centre, which is painted in every fill but Ring. Docs that call the fill a "shape"
(`agents/mod.rs` ~24, `DotStyle`'s doc) say "fill".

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
- `tests/view_models.rs`: each state's fill (the table in section 6), and any two states differ in
  fill or dimming; `tests/intent_vm.rs`: an intent's own dots are Solid or Ring.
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
  their tokens a quarter of the box below the centre (the three tests that read a done or stopped
  dot's centre today move there: `agents_pane.rs`'s `a_row_paints_its_agent_color_and_its_status_token`
  and `the_compact_strip_shows_a_marker_per_agent_and_nothing_overflows_it`, `intents_pane.rs`'s
  `a_card_shows_slug_title_meta_and_preview`). An Add or a removal on the open Workspace redraws
  the open shell's dots and labels. `text_scale.rs`, smallest and
  largest text: a shape's extent (centre ± 0.7 d) lies inside its row, left of the name.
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
  in a chat's header, the intents' dots, and the Runtime selector's dot. The shapes are a circle,
  a triangle, a square, a pentagon and a six-point star. A runtime added takes the first that no
  other runtime of its Workspace has, and after five the one fewest have; it keeps it when others
  are removed. With one runtime every dot is a circle. Whatever its shape, the dot's colour and
  fill say the agent's state: filled while it works, faded while its turn is quiet, hollow while
  idle, filled below its centre and hollow above when done, and cut across the middle when it stopped
  unexpectedly. The Runtime selector's menu, the runtime's popover and the runtime's row on the
  start page show each runtime's shape before its name, and a screen reader hears the runtime
  with each agent and intent: "Mercury, working, on build box"."
- The selector's first bullet: "Each row starts with the runtime's shape, then its name, and has
  nothing more: no count or word, since only the runtime shown has a connection."
- "The list's file", after `isolation`: "`shape`: `"circle"`, `"triangle"`, `"square"`,
  `"pentagon"` or `"star"`, written only while its Workspace has two or more runtimes. A runtime
  without one is given one when the list is read, in the Workspace's order, written at the next
  save. Any other value is kept as it came, and the runtime is drawn with the shape it would be
  given. To change a shape, edit it while SmithAgents is closed."
- "Not built / known gaps": "**A runtime's shape is changed only in the list's file.**" A manual
  check: "At 100% and 200% scale, in both themes, the five shapes read apart filled, hollow,
  faded, half-filled and cut (the pentagon from the circle too), and a hollow triangle and star
  still show their hole."

`docs/limits.md` ~131: the popover's first line is "drawn after the runtime's shape while the
Workspace has two or more runtimes".

## The plan, and what is left to the builder

One plan, seven tasks (the plan's file says them). Building waits for agent programs in the app
to merge, since both edit `view_models.rs` and `agents/mod.rs` **[decision 367]**. Left to the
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

## Calls made for the owner (to verify)

1. Stored per runtime in `app-workspaces.json`, given at Add as the first free in your order,
   kept through removals; a runtime left alone becomes the circle.
2. Past five runtimes, shapes repeat, fewest first. 3. No change in the app; the file can.
4. Shapes show only with two or more usable runtimes, the test that makes the selector a menu.
5. Intent cards, the selector's dot, its menu, the popover and the start page's rows carry
   shapes; the Workspace's own dot stays a circle.
6. Sizes match the circle's area (the triangle 81%, capped to fit); hollow is a half-size hole.
7. Spoken: "<name>, <state>, on <runtime>", and the same for intents.
8. Decision 313 keeps its aim, not its shapes: done is filled below its centre and hollow above,
   and stopped is cut across the middle, on every shape (accepted and built here, decision 367).
9. D26's text mark at the row's end is replaced by the shape; its accessible words stay
   (accepted, decision 367).
