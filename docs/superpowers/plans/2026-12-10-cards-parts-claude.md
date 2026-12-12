# Response Cards, Plan 1: A Reply's Parts in the Daemon (Parts 1 and 2) — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The daemon keeps a reply as typed parts in ACP's shapes (a thought, a tool call with its diffs, a plan, the to-do list, an artifact, a notice), one stored message per part with a revision; it masks and bounds every part, closes the parts a turn leaves open, serves a part whole by its `seq`, streams the parts on `/chat`, and reads them from Claude Code's lines.

**Architecture:** Part 1 (Tasks 1 to 10) builds everything from the harness's events onward. Core gains the part types (`crates/core/src/parts.rs`) and five fields on `ChatMessage`. The store gains the design's five columns (migration `0021`), writes a part row under an id made beforehand, changes it with `rev + 1`, and folds a part to at most 4 KiB when a list or an event carries it. A harness reports parts with one new event, `HarnessEvent::Part`; the turn's masking masks each part, the service bounds it, stores it as a `tool` row with a plain line, publishes `message_appended` or `message_updated`, and puts it on the per-agent delta hub, from which `/chat` sends `reasoning-*`, `data-part` and `data-thinking` chunks. Every turn's end, and the daemon's start, close the rows left open. Part 1 is driven by `FakeHarness` scripts and the sandbox's notice. Part 2 (Tasks 11 to 17) maps Claude Code's lines to those events: a mapper the line reader keeps for the turn, fixtures made from the recordings, and the two options a known version gets.

**Tech Stack:** Rust stable, edition 2021; tokio, axum, sqlx/SQLite (bundled: JSON functions, `RETURNING`), serde, serde_json, schemars (core's `schema` feature). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-10-chat-response-cards-design.md` on `feat/chat-cards`, at `f30d0ddb` and the commit after it that adds `_meta.diffsFolded`. Sections 1, 2, 4, 7 and 9 for part 1; section 3 for part 2. Read sections 1, 2 and 4 before any task, and section 3 before Task 11. Rulings: decisions 274 to 280 in the coordination folder.

## Status, numbers and neighbours

- **The split** (decision 279, item 6). The design's cards plan 1 is more than twelve tasks, so it is built in two parts on `feat/chat-cards`: part 1 is Tasks 1 to 10, part 2 Tasks 11 to 17. Nothing in part 1 depends on part 2. "Cards plan 2" and "cards plan 3" keep the design's meanings (the cards in the native chat; agy's parts).
- **ACP's four names** (design, section 2) were confirmed on 2026-12-10 against the protocol's documentation pages and the release `schema.json` of `schema-v1.37.0` (`PlanUpdateContent`'s fields from the pages only; `schema.unstable.json` not read): `diff.oldText` may be null or absent (`path` and `newText` are required); `ToolCallLocation.line` counts from 1; `plan_update`'s `"markdown"` form is `{type, planId, content, path?}` and its `"items"` form `{type, planId, entries}`; `notice` is `{title (required, not empty), severity (info, warning, error or other), description?, _meta?}`.
- **The branch** is `feat/chat-cards`, from `main` at `4d45436a`. It merges after the first native chat (`feat/chat-native`). The take-main is a named step of its own (below, before Task 1).
- **`PROTOCOL`** becomes `19` in Task 1 and nowhere else (`main` has 17; D7 on `feat/prompt-operations` holds 18). The coordinator sets it again after the rebase. The wire schema's hash changes in Task 1 and again in Task 9 (its route), both under 19.
- **The migration** is `crates/server/migrations/0021_message_parts.sql` (`0016` reserved, `0017` retired, `0020` is D7's). The coordinator checks the number against `main` at the take-main and renumbers if the merge order changes.
- **Files shared with other open branches** (each a likely conflict at a take-main):
  - `feat/chat-native`: `crates/app/src/model.rs` and `crates/app/src/shell_state/domains.rs` (the event matches Task 1 extends). Its `ChatMessage` literals need the five new fields: `crates/app/tests/chat_vm.rs`, `crates/app/tests/common/chat.rs` (`message`), `crates/client/src/api/chat.rs` (its test `message`). Its `/chat` reader (`crates/client/src/api/chat.rs`, `read_event`) is not changed: it skips the new chunks. `crates/server/src/service/mod.rs` and `crates/server/src/service/turn.rs`: its Task 6's first commit makes `Reply::push` return what it appended and `drive_turn` publish that (decision 280, item 8); Task 6 here changes the same function to return its id as well (decision 25).
  - `feat/prompt-operations` (D7): `crates/core/src/lib.rs` (`PROTOCOL`), `crates/core/src/event.rs` (`TYPES`, new kinds), `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`, `tools/contractgen/src/lib.rs`, `crates/server/src/store/mod.rs` (its migration test), `crates/server/src/lib.rs` (Task 2's `pub mod parts;`), `crates/app/src/model.rs`, `crates/app/src/shell_state/domains.rs`.
  - `feat/agy` (E1 plan 5): `crates/server/src/harness/mod.rs` (it adds `HarnessEvent::Stopped`), `crates/server/src/secrets/mask.rs` (`TurnMasking::take`, `mask_json`), `crates/server/src/service/turn.rs` (`drive_turn`), `crates/server/src/program_hold.rs` (it adds `Stopped` and a `stopped` field; Task 6 changes `RunWatch::see`).
  - `feat/sandboxes-in-the-app` (sandboxes plan 4): `crates/server/src/service/sandboxes.rs` (`after_sandboxed_turn`, which gains `brought`, a sentence for the record only: Task 10's notice takes `said` and never `brought`), `crates/server/tests/api.rs` and `crates/server/tests/sandboxed_agents.rs` (Tasks 8, 9 and 10 add tests there), `crates/core/wire-schema.json`, `crates/server/tests/fixtures/wire_golden.json`, `tools/contractgen/src/lib.rs`, `web/src/generated/wire.ts`. Part 2's Task 16 reads `SandboxRun` and `MadeWith` and changes no sandbox file.
- **Owed recordings:** only the version floors of older Claude Code (which version first takes `--thinking-display`, and which first has the to-do switch). Until recorded both stay at 2.1.341 (Task 16). A sub-agent's edits are settled: its nested results carry no `tool_use_result`, so they give no diff.

## Global Constraints

**The brief's rules:**
- A real run of `claude`, `agy` or `codex` spends the owner's money: no test, check or step runs one. Every test daemon passes `--claude-bin`, `--agy-bin` and `--codex-bin`; never clear `SMITHAGENTS_NO_PROGRAM_LOOKUP` or `SMITHAGENTS_NO_MISE_INSTALL`; no `#[ignore]` test that would run a real program. No test runs a real `gh`, `mise`, `work`, `docker`, `sbx` or `box`.
- The daemon's log never holds a part's text, a tool's input or output, a diff, a plan, a to-do entry, a path, a secret's value or a label a person typed: kinds, counts, sizes and codes only. In a Plan turn with the configuration folder known, the seven file tools keep `<config>/plans/` (a home path) out of the daemon's own fields (a part's `path`, `locations`, `rawInput`, `_meta`): a `Write`, `Edit`, `MultiEdit` or `Read` whose `file_path`, and a `Grep`, `Glob` or `LS` whose `path`, is that folder or inside it. The `Write` there is the plan only; each of the other six makes no card (decision 325). Any other text that names the folder (a `Glob`'s or `Grep`'s `pattern`, a `Bash` command, a sub-agent's prompt, a tool's output, the model's own reply) is shown as written, never rewritten (decisions 278 and 279). Outside a Plan turn, a Write into that folder is a card as any Write is. Any other Markdown `Write` of a Plan turn, and every one when the configuration folder is unknown, is the Plan part AND a normal Write card with its path and diff (decision 319); with the folder unknown, the other six are cards too.
- Masking: every stored part text (tool input and output, diff texts and patches, plan, to-do) goes through the daemon's existing masking, before it is bounded, stored, streamed or published.
- `--thinking-display summarized` and `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` go only to a Claude Code whose version the daemon has read at 2.1.341 or later; never to an unknown version (a container, any sandbox: a Strands Box turn does not know the version its program runs at, decision 282). Both go together, to a host turn only. Only Task 16 passes either.
- A migration file is immutable once committed. Every sentence a person reads is the design's or one this plan's decisions write; Workspace and runtime as the vocabulary has them; guides and comments name no decision, plan, task, branch or review item.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names, in code, tests, fixtures or comments. The raw recordings are never committed; only the scrubbed fixtures of Task 11 are.
- Agents that build this never install system software and never run a global `rustup update`.

**The project's rules:**
- Each task: `cargo fmt --all`, clippy with the workspace's lints, and the touched crates' tests while working; the full check as the last step before the commit. The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) are never raised and never allowed. No `unwrap` or `expect` outside tests; every public function that returns a `Result` has a `# Errors` section; functions stay under about 100 lines. `unsafe_code` stays forbidden.
- **The full check**, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. It is judged by `cargo test exit 0` and each other `… exit` line it prints (clippy, fmt, themegen and contractgen), never by pass counts.
- Tests use no network beyond loopback, capture no screen, open no window and launch no app. A stand-in script is warmed only through `smithagents_test_support::warm`.
- One commit per task, its message in the style of `git log` (`feat(server): …`), ending with the session's co-author trailer.

**The design's names, texts and limits (exact):**
- Kinds on the wire: `text`, `thought`, `tool_call`, `plan`, `todo`, `artifact`, `notice`. A user's and an assistant's message is `kind: text`; every other kind is `role: tool`. A row stored before this plan has `kind: null`.
- ACP's field names, camelCase, with ours under `_meta`: `toolCallId`, `title`, `kind` (`read | edit | delete | move | search | execute | think | fetch | switch_mode | other`), `status` (`pending | in_progress | completed | failed`), `rawInput`, `rawOutput`, `content` (`{"type":"content","content":{"type":"text","text":…}}` or `{"type":"diff","path","oldText","newText"}`), `locations` (`{path, line?}`, `line` counted from 1); `_meta: {tool, endedWithTurn?, more, diffs?, moreFiles?, diffsFolded?}`; `PlanEntry {content, priority: high|medium|low, status: pending|in_progress|completed, _meta: {activeForm?, taskId?}}`; the plan `{"type":"markdown","planId","content","path"}`; `ResourceLink {"type":"resource_link", uri, name, mimeType?, title?, size?, _meta: {relativePath}}`; the notice `{title, severity}`. `oldText` is `null` for a new file; `newText` is never cut, emptied or nulled. `_meta.diffs` may be on any tool call, an execute one too.
- Plain lines (a part row's `text`): a tool call `"Name: summary"` as today; a thought `"Thought for 6 s"`; a to-do `"To-do: 3 of 7 done"`; a plan `"Plan"`; an artifact `"Artifact: report.md"`; a notice its sentence.
- The text item of a change too large to show: `The change is too large to show here.`
- The mark of a cut: a line `[… 1.2 MB cut …]`.
- Bounds: a text output 32 KiB (first 8 KiB and last 24 KiB, the mark between; Read's output its first 16 KiB only); a string in `rawInput` 8 KiB (the first 8 KiB and the mark; Write's `content`, Edit's `old_string` and `new_string`, MultiEdit's `edits` dropped); a `FilePatch` 2,000 patch lines per file and 4,000 per tool call (`cut: true`, counts whole); a `Diff` kept only when both texts are under 16 KiB; a notice's sentence 1 KiB (an ellipsis); a plan 64 KiB (the mark); a to-do 100 entries of at most 1 KiB; a title 1 KiB (an ellipsis); 20 locations; an artifact's `uri` and `name` 1 KiB each (no artifact past it); a thought's text 64 KiB (the mark); a whole part 128 KiB (`rawInput`, then `rawOutput` dropped, the title kept); a folded part 4 KiB.
- The folded form (lists, events, stream chunks): the whole with `_meta.more: false` when it fits in 4 KiB, else, with `_meta.more: true`: a tool call's title cut to 256 characters, its kind, status, first 5 locations, the diffs' paths and counts that fit (no texts, no patch) with the rest summed in `_meta.diffsFolded: {files, added, removed}`, `_meta.moreFiles` kept, and the last 5 lines of a text output, each cut to 200 characters; a thought's `durationMs` and `estimatedTokens`, no text; a plan's `planId`, `path` and its Markdown's first 3 KiB cut at a line's end; a to-do's counts (done, in progress, all) and the first entries that fit, each `content` cut to 200 characters; an artifact and a notice whole.
- A row's `rev` starts at 0 and goes up by one with each change of its part; a part is replaced only by the same row's part with a higher `rev`. `open` is 1 for a tool call that is `pending` or `in_progress`, and for the to-do list and the artifacts of a running turn; 0 for every other row. A part that changes often is stored at most once every 500 ms, and its last change always.
- A turn's end (completed, `record_failure`, `abort_turn`, the shutdown arm) closes its open rows before the end state is published: a running tool call becomes `failed` with `_meta.endedWithTurn: true`; the to-do list and the artifacts are kept as they are, closed. Each close is a change. At the daemon's start no row stays open.
- The stream: text keeps `text-start`/`text-delta`/`text-end` with the part's id in place of `"t1"`; a thought is `reasoning-start`/`reasoning-delta`/`reasoning-end`; the running thought's count is `{"type":"data-thinking","id":"<thought's id>","data":{"estimatedTokens":240},"transient":true}` at most every 500 ms; a structured part is `{"type":"data-part","id":"<message id>","data":{"seq":7,"rev":0,"kind":"tool_call","part":{…folded…}}}`, sent again whole (folded) with each change. `start`, `finish`, `error`, `[DONE]`, the keep-alive and the lag rule do not change.
- The event `message_updated` (a changed row, folded); the route `GET /v1/agents/{id}/messages/{seq}` (one row, whole).

- **No `{:?}` of a message or an event outside tests** (decision 283): never format a `ChatMessage`, `Event`, `EventKind`, `Action::Event`, `TurnDelta` or `DeltaItem` with `{:?}` outside tests; their derived `Debug`s print a message's text and its whole part. A log line names kinds, ids and counts only.

## Review Focus

1. **A turn that ends while a thought or a tool call runs** (it fails, the daemon shuts down, its stream is cut, it panics): the thought is kept as it stands and stored before the failure line, as partial text is, and no row stays open; every running tool call reads `failed` with `_meta.endedWithTurn: true`. Pinned in Task 6: `every_end_of_a_turn_closes_its_open_rows`, `a_thought_cut_off_by_a_failure_is_kept`, `a_panic_stores_the_running_thought_before_the_failure_line`.
2. **Text in any script at every byte bound, and text of control characters** (a coloured terminal's output): a cut never splits a character, so nothing panics inside a turn, and a part of characters JSON writes as six bytes each still ends under its bound. Pinned in Task 2: `every_cut_falls_on_a_character_boundary`, `a_part_of_control_characters_stays_under_its_bound`.
3. **A secret where the daemon never looked for one before:** split across two thinking deltas, inside a patch line, or of several lines inside a diff's texts. Each is masked, and the patch's hunk counts and the texts' line counts stay true. Pinned in Task 5 (`a_patch_is_masked_line_by_line_and_keeps_its_counts`, `diff_texts_keep_their_line_count_when_masked`) and Task 6 (`a_value_split_across_two_thought_deltas_is_masked`).
4. **A reload during or after a turn** gets what the stream sent: for every part row, the last `data-part` chunk's `rev` and part equal the stored row's, and `rev` went up by exactly one per change; each text's deltas equal its row, a reply of two text blocks included. Pinned in Task 9 (`a_reload_equals_what_the_stream_sent`) and, from Claude Code's recorded lines, Task 17 (`each_recorded_turn_reloads_as_it_streamed`).
5. **A row a newer build wrote** (a kind, a tool kind or a status this build's enums lack), read by this build: the list, the whole-row route and the closing at a turn's end and at the start all go on; the row reads as its plain line. Pinned in Task 4 (`a_part_that_does_not_read_is_served_as_its_line_and_kept`) and Task 7 (`parts_left_open_by_a_previous_daemon_are_closed_at_its_start`).

## Decisions made while planning

Each: what, why, and what it costs if wrong.

1. **One event for every part a harness reports**, `HarnessEvent::Part(PartEvent)`. `TurnMasking::take` and `drive_turn` match `HarnessEvent` exhaustively; one variant keeps each to one new arm and keeps agy's `Stopped` (on `feat/agy`) apart. `RunWatch::see` and `wait_for_exit` have a catch-all: Task 6 gives `RunWatch::see` the arm anyway, and `wait_for_exit` drops a part that comes after the result line, as it drops every event there. Cost: a part after the result is lost (Claude Code writes none).
2. **A harness sends a tool call whole each time it changes** (`PartEvent::ToolCall`); the service replaces the row it keeps for that `toolCallId`. The design's stream sends whole folded forms and the merge belongs where the program's lines are read. Cost: a tool call is cloned a few times per call.
3. **The design's five columns, exactly; the fold is done when a row is read for a list or an event**, from the stored whole part. Every read decodes the stored part and folds it when it is over 4 KiB. A part that does not decode (a newer build's word that this build's enums lack) is served as its row's plain line with `kind` and `part` absent, never written over, and logged by kind and count only (decision 280, item 3). No column beyond the design's goes into a file that is immutable once run. Cost: a list page reads and decodes each part row's whole part (at most 128 KiB each); a later migration can add a folded column.
4. **The tool call's plain line is today's text exactly:** `{tool}: {the title's first 80 characters}`, with `…` when the title is longer (today's `summarize_input` cuts the same value at 80 characters), or the tool's name alone when the title is empty or is the name. Cost: none.
5. **A thought's duration** is the program's own when its event gives one (Claude Code's `assistant` thinking line carries `thinking_duration_ms`), else the daemon's clock from the thought's start to its end. The plain line rounds to whole seconds, at least 1 (`Thought for 1 s`). Cost: a short thought reads "1 s".
6. **A running thought is stored as it stands** before any text, tool call, to-do, plan or artifact that follows it, before the failure line of a failure, a shutdown or a panic (`abort_turn` stores it first), and at the turn's end. The design keeps partial text on a failure and says nothing of a thought; the same reading keeps more of what the person saw. Cost: a thought cut off mid-sentence is stored.
7. **A text part's id** is made at the reply's first delta after it was last taken, and its stored row is written under it, on a failure too (`record_failure` takes the reply's id with its text). A result text that never streamed gets a new id. Cost: none; `"t1"` is gone from the stream.
8. **The tool call's fold works by bytes** (decision 280, item 2). It always keeps the head (`toolCallId`, the title cut to 256 characters, `kind`, `status`, `_meta.tool`, `endedWithTurn`, `subAgent`, `moreFiles`, `diffsFolded`), then adds, while the folded part stays at most 4 KiB, each list on its own (a location or text item that does not fit stops its own list only; decision 286): each text item's last 5 lines (or, when those do not fit, its last 4, 3, 2 or 1; decision 288), then the first 5 locations (paths cut to 200 characters; text first because the card draws a failed call's error line and never draws a location, whose path the title carries), then, as the last step (the design's order), the `FilePatch`es in order (each without its patch, its path cut to 200 characters). The `FilePatch`es left out are summed into `_meta.diffsFolded: {files, added, removed}` (with any the whole part already had), so every count survives in sum; it is apart from `moreFiles` (files the program did not report). The fold is given stored parts, which `bound` has already cut, so the head is at most 1,880 bytes (Task 3) and the fold ends under 4 KiB for any number of files and any paths. Cost: a call of many files shows the first that fit, and the card says "and N more files, +a −r".
9. **A whole part still over 128 KiB** drops, in this order and only while over: `rawInput`; `rawOutput`; every `Diff` (its `FilePatch` given `textsOmitted: true`, its path added to `locations`, and one "too large" sentence for the call, however many `Diff`s went); the `FilePatch`es past the first that fit, summed into `_meta.diffsFolded` (decision 280, item 2); the locations past the first. A `Diff` is never cut. The worst case after the last step is 71,797 bytes (Task 2). Cost: such a card shows fewer files and one location.
10. **The hunk that crosses a patch's bound** is kept up to the bound, its header's counts rewritten to the lines kept; the hunks after it are dropped, and so is a hunk that would keep no body line (the bound right after its `@@` line). A Write of 3,000 new lines is one hunk, which "hunks after the bound are dropped" would leave empty. Cost: a cut hunk shows fewer lines; `cut: true` says so.
11. **The size in the mark** is decimal with one decimal place: `999 bytes`, `1.0 KB`, `67.2 KB`, `1.2 MB`, as the design's example spells it. The unit is chosen from the rounded value, so 999,950 bytes read `1.0 MB`, never `1000.0 KB`.
12. **The notice's sentence is ACP's `title`** (the update's one required text), with `severity: "info"`, no `description`, and `_meta.source: "sandbox"`. Cost if ACP's card wants a short title: the sentence is at most 1 KiB.
13. **A sub-agent's folded detail** is `_meta.subAgent: {toolUses, durationMs}` on its tool call, kept in the folded form, since the folded form drops `rawOutput`. The to-do list's counts are `_meta.counts: {done, inProgress, all}` beside `_meta.sessionId`. Cost: names of ours, in `_meta`.
14. **The 500 ms rule** is per row: a change within 500 ms of the row's last write is held, a newer change replaces the held one, and the held one is written 500 ms after the last write (a timer arm in `drive_turn`) or at the turn's end. A row's first write and its close are never held. The thinking count's chunk goes at most once per 500 ms per thought, its first at once; the stored thought keeps the last count.
15. **The closing at a turn's end** is in `run_turn`, after the turn's outcome (`abort_turn` included) and before the sandbox's after-steps, so the sandbox's notice follows the closed rows and both come before the end state. It reads the open rows from the store, so it closes what a panic left too. `run_turn` (about 77 lines today) gains only a few lines: the setup and the call. Cost: none.
16. **At the daemon's start** every row with `open = 1` is closed (one update per row; no event, since nothing is connected yet), right after `mark_stale_running_agents_dead`. A row that decodes is closed by `close`; one that does not is closed by SQL alone (`open = 0`, `rev + 1`, `updated_at`), its part left as stored. `close_all_open` returns how many of each and fails only on a store error. Cost: a newer build's running tool call, read by an older one, stays `in_progress` in its part though closed.
17. **The whole-row route** answers as `get_sandbox_record` does: a `seq` that is empty or not digits is `400 bad_request` with the sentence `a message's number is a whole number`; digits that name no row of the agent (too many digits included) are `404 not_found`; an unknown agent is `404 agent_not_found`. `seq` 0 names no row, so it is a 404.
18. **`wire_golden.json` keeps its three messages and four events.** The web contract test, outside the full check, reads it, and this plan cannot run it. `message_updated` and a part row are pinned by core's JSON tests, and the chunks by a new Rust golden, `crates/server/tests/fixtures/ui_stream_cards_golden.sse`.
19. **`ChatMessage.part` is `Option<serde_json::Value>`**, read typed through `ChatMessage::decoded_part()`, since a part's type follows its `kind`. Cost: the wire schema says "any JSON" for `part`.
20. **A stored part that does not decode is never an error** (decision 280, item 3, replacing this draft's earlier `StoreError::Corrupt`): decision 3 says how it is read and decision 16 how it is closed. A kind word this build does not know reads the same way. Its log line names the kind word, cut to 32 characters, and a count, never the JSON or serde's message.
21. **The plan row is not open** (the design's rule), though a second plan write in the same turn changes it. Cost: a reader whose link dropped during that turn keeps the first plan until it reads the row again.
22. **`_meta.moreFiles`** (`Option<u32>`, skipped when `None`) is in Task 1's types, kept by the fold and the bound (decision 280, item 4).
23. **A to-do resync** (`TodoChange::Resync`) replaces the list by task id: each entry takes `activeForm` and `priority` from the current list's entry with the same id; when the result equals the current list nothing is written (no row is started, `rev` does not rise). Part 2 maps `TaskList` to it.
24. **Every byte bound counts the bytes as the part is written in JSON:** a quote, a backslash or a control character counts as JSON writes it (2 or 6 bytes), so a coloured terminal's output cannot pass a bound by its escapes. The mark still reports the bytes of text left out. To give each bound a worst case, `bound` also cuts, with an ellipsis: `toolCallId` and `_meta.tool` to 256 bytes, every path (`locations`, `Diff`, `FilePatch`, a plan's `path`) to 4,096 bytes (no file system takes a longer one), a to-do's `sessionId` to 256, an entry's `activeForm` to 128 and its `taskId` to 32, an artifact's `title` and `mimeType` to 256; it keeps an artifact only when its `_meta.relativePath` is at most 1 KiB too, and a tool call's first two text items (a program gives its output and, at most, the "too large" sentence). The fold cuts a plan's `path` to 512 bytes. Cost: none for any program recorded.
25. **`Reply::push` returns the text part's id and what it appended, the separator included** (`Pushed { id, text }`); `drive_turn` publishes that text. This is the native chat's fix (decision 280, item 8) together with this plan's id, so the cards branch carries the fix whichever merges first, and the take-main keeps this version. Cost: a conflict at the take-main, resolved to this version.
26. **A delta over 64 KiB** (`text-delta` or `reasoning-delta`) is sent as several chunks of the same id, cut at character boundaries, so no chunk nears the native client's 1 MiB event bound (a thought whose whole text arrives on one line can be large).

## Rulings this plan follows (decision 279, on this draft's six questions)

1. The model's reply text is not rewritten (277 item 3 as amended). Part 2's fixture for C4 puts the configuration folder at an invented `/config`, outside `/work/`, so the plan-file recognition test proves something.
2. Shell edits: as 277 item 6 amended. Part 1's types allow `_meta.diffs` on any tool call; part 2 maps `bashEditDiff`.
3. `TaskList`: a whole-list resync (277 item 2 amended), in part 2 (`TodoChange::Resync`, decision 23).
4. The React page is not a merge gate: nothing in the app serves `web/`'s build, and the shipped reader is the native client, which skips unknown chunk types. The web contract test stays outside the full check.
5. One version rule for both switches: both where the daemon has read the version at 2.1.341 or later and can set the turn's environment. Amended by decision 282: a Strands Box turn gets neither (below).
6. "Cards plan 1, part 1" and "part 2" on `feat/chat-cards`; part 2 is planned once part 1's pre-flight rulings land, while part 1 is built.

## Rulings on this draft's last two questions (decision 281)

1. **Strands Box gets the thinking option alone.** Its program is this computer's Claude Code at the version read
   when the agent was made, so `--thinking-display summarized` reaches it; the to-do switch could reach it only
   through the profile's `[agent.env]` entries, which sandboxes plan 4 owns, so Task 16 leaves it out and that
   turn has no to-do card (`.superpowers/roadmap/small-fixes-list.md` item 103 carries it). **Amended by decision 282:**
   a Strands Box turn gets neither option (below).
2. **In a Plan turn, any `.md` `Write` outside the agent's folder is the plan**, whether or not the configuration
   folder is known: the program may spell that folder differently (a link, `/private`), and Plan mode lets the
   model write nothing else. Its path is in no daemon field or log. **Amended by decision 319** (which amends
   decision 297 item 9, "wherever it lands"): a `Write` inside `<config>/plans/`, the configuration folder known, is
   the plan only, its path in no daemon field or log; any other successful Plan-turn Markdown `Write`, the agent's
   folder included, and every one when the folder is unknown, is the Plan part AND a normal `Write` card with its
   path and diff (never an artifact), so no file a Plan turn changes is hidden.

## Rulings on part 2's pre-flight (decision 282)

1. **A Strands Box turn gets neither option.** `sandbox_place` builds a turn's run with `made_with: None`, so no box
   turn knows the version its program runs at, and the harness's own version is the host's, which a box pinned by
   mise does not follow. `turn_options` gives every sandboxed place no option (Task 16). Small-fixes item 103 carries
   both switches for a box, and what they need: the version an agent was made with, kept and given to its turns.
2. **The scrub joins every block's deltas** (text, thinking and `input_json_delta`) before it replaces, and Task 11
   stops before `git add` until the coordinator's scan of the fixtures is clean.
3. **The `Agent` card's output is the sub-agent's report** (`tool_use_result.content`), never the hand-back frame.
4. **One id map across the eight fixtures**, of ids of 12 characters or more, in compact JSON; the test walks each
   line's keys.
5. **A thought's kept block index is cleared at its stop** (Task 12), and a `ThoughtEnded` with no thought running
   stores nothing (Task 6).

---

## The take-main (a named step, decision 280, item 9)

When the first native chat (`feat/chat-native`) has merged into `main`, this branch takes `main`: before Task 1 if Task 1 has not started, else after Task 10 and before Task 11. Never in the middle of a task.

- [ ] **Merge `main`** into `feat/chat-cards` (a merge commit; no rebase of built tasks).
- [ ] **Resolve `Reply::push`** (`crates/server/src/service/mod.rs`) and its caller in `drive_turn` to this branch's version once Task 6 is built (decision 25): it returns `Pushed { id, text }` and the published text is `pushed.text`. Before Task 6, take `main`'s.
- [ ] **Sweep every `ChatMessage` literal and every exhaustive `EventKind` match** the chat added: `grep -rn "ChatMessage {" crates tools` and `grep -rn "EventKind::MessageAppended" crates` (each match that names `MessageAppended` without `_ =>` gains `MessageUpdated` beside it, as Task 1 Step 5 does); each literal gains `kind: None, part: None, open: false, rev: 0, updated_at: None` (or, after Task 4, what its row is).
- [ ] **Check the numbers:** `PROTOCOL` and its history line, `TYPES`' count, and the migration's number against `main`; renumber only what is not yet in `main`.
- [ ] **Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.
- [ ] **Commit** the merge with the message `Merge branch 'main' into feat/chat-cards: the first native chat`.

---

### Task 1: Parts on the wire

A message can carry a part, and the wire says so; nothing makes a part yet, so every message reads as before.

**Files:**
- Create: `crates/core/src/parts.rs`
- Modify: `crates/core/src/lib.rs` (`pub mod parts;`; `PROTOCOL` to `19` with its history line), `crates/core/src/agent.rs` (`ChatMessage`), `crates/core/src/event.rs` (`EventKind::MessageUpdated`, `TYPES`, `type_name`, the `every_kind` test)
- Modify: `tools/contractgen/src/lib.rs` (the TypeScript template's `ChatMessage`, `PartKind` and `message_updated`; `ALL_PART_KINDS`), then regenerate `crates/core/wire-schema.json`, `web/src/generated/wire.ts` and `crates/server/tests/fixtures/wire_golden.json` with `cargo run -q -p contractgen -- generate`
- Modify: `crates/server/src/store/messages.rs` (`message_from_row` and `append_message` give the new fields their empty values; the columns come in Task 4)
- Modify (a `ChatMessage` literal gains `kind: None, part: None, open: false, rev: 0, updated_at: None`): `crates/app/tests/model.rs`, `crates/app/tests/tabs_ui.rs`, `crates/client/tests/ensure.rs`, `crates/server/src/api/tests.rs`, `crates/server/src/store/messages.rs`, `crates/server/tests/polish.rs`, `crates/smithagentsd/tests/daemon_process.rs`, `tools/contractgen/src/lib.rs` (`build_golden_messages`)
- Modify: `crates/app/src/model.rs` (`MessageUpdated` beside `MessageAppended` in the arm that returns `false`), `crates/app/src/shell_state/domains.rs` (`MessageUpdated` in the arm with `TurnDelta`, `SecretsUpdated`, `SignInsUpdated`, `ProgramsUpdated`): the app changes nothing for it yet
- Test: `crates/core/src/parts.rs`, `crates/core/src/agent.rs`, `crates/core/src/event.rs`, `crates/core/tests/wire_schema.rs`

**Interfaces:**
- Produces (`smithagents_core::parts`; every type but `Part` and `PartError` derives `Clone, PartialEq, Serialize, Deserialize` and, under the `schema` feature, `schemars::JsonSchema`; structs are `#[serde(rename_all = "camelCase")]`, each `meta` field is `#[serde(rename = "_meta")]`; "skipped" means `skip_serializing_if` with `#[serde(default)]`):
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
  #[serde(rename_all = "snake_case")]
  pub enum PartKind { Text, Thought, ToolCall, Plan, Todo, Artifact, Notice }
  impl PartKind {
      pub const ALL: [PartKind; 7];
      pub fn as_str(self) -> &'static str;          // the wire word
  }

  pub struct FoldMeta { pub more: bool }            // the `_meta` of a thought and a plan

  pub struct Thought {
      pub text: Option<String>,                     // skipped when None (the folded form); Some("") when no text came
      pub duration_ms: u64,
      pub estimated_tokens: Option<u64>,            // skipped when None
      pub meta: FoldMeta,
  }

  pub struct ToolCall {
      pub tool_call_id: String,
      pub title: String,
      pub kind: ToolKind,
      pub status: ToolStatus,
      pub raw_input: Option<serde_json::Value>,     // skipped when None
      pub raw_output: Option<serde_json::Value>,    // skipped when None
      pub content: Vec<ToolCallContent>,
      pub locations: Vec<Location>,
      pub meta: ToolCallMeta,
  }
  #[serde(rename_all = "snake_case")]
  pub enum ToolKind { Read, Edit, Delete, Move, Search, Execute, Think, Fetch, SwitchMode, Other }
  #[serde(rename_all = "snake_case")]
  pub enum ToolStatus { Pending, InProgress, Completed, Failed }
  impl ToolStatus { pub fn is_running(self) -> bool; }   // Pending | InProgress

  #[serde(tag = "type", rename_all = "snake_case")]
  pub enum ToolCallContent { Content { content: ContentBlock }, Diff(Diff) }
  #[serde(tag = "type", rename_all = "snake_case")]
  pub enum ContentBlock { Text { text: String } }
  pub struct Diff {
      pub path: String,
      pub old_text: Option<String>,                 // always written: null for a new file
      pub new_text: String,
  }
  pub struct Location { pub path: String, pub line: Option<u32> }   // `line` skipped when None
  pub struct ToolCallMeta {
      pub tool: String,
      pub more: bool,
      pub ended_with_turn: bool,                    // skipped when false
      pub diffs: Vec<FilePatch>,                    // skipped when empty; on any tool call, an execute one too
      pub more_files: Option<u32>,                  // skipped when None: files the program changed but did not report
      pub diffs_folded: Option<DiffsFolded>,        // skipped when None: the FilePatches a bound or the fold left out, summed
      pub sub_agent: Option<SubAgent>,              // skipped when None
  }
  pub struct DiffsFolded { pub files: u32, pub added: u32, pub removed: u32 }
  pub struct SubAgent { pub tool_uses: u64, pub duration_ms: u64 }
  pub struct FilePatch {
      pub path: String,
      pub patch: String,                            // skipped when empty: the folded form drops it
      pub added: u32,
      pub removed: u32,
      pub cut: bool,
      pub positions: bool,
      pub texts_omitted: bool,                      // skipped when false
  }

  pub struct PlanPart {
      #[serde(rename = "type")] pub form: PlanForm, // "markdown"
      pub plan_id: String,
      pub content: String,
      pub path: Option<String>,                     // always written; null for Claude Code
      pub meta: FoldMeta,
  }
  #[serde(rename_all = "snake_case")]
  pub enum PlanForm { Markdown }

  pub struct TodoList { pub entries: Vec<PlanEntry>, pub meta: TodoMeta }
  impl TodoList { pub fn counts(&self) -> TodoCounts; }   // from the entries
  pub struct TodoMeta { pub session_id: Option<String>, pub counts: TodoCounts, pub more: bool }
  pub struct TodoCounts { pub done: u32, pub in_progress: u32, pub all: u32 }
  pub struct PlanEntry { pub content: String, pub priority: Priority, pub status: EntryStatus, pub meta: EntryMeta }
  #[serde(rename_all = "snake_case")]
  pub enum Priority { High, Medium, Low }
  #[serde(rename_all = "snake_case")]
  pub enum EntryStatus { Pending, InProgress, Completed }
  pub struct EntryMeta { pub active_form: Option<String>, pub task_id: Option<String> }  // each skipped when None

  pub struct ResourceLink {
      #[serde(rename = "type")] pub link: LinkType, // "resource_link"
      pub uri: String,
      pub name: String,
      pub mime_type: Option<String>,                // skipped when None
      pub title: Option<String>,                    // skipped when None
      pub size: Option<u64>,                        // skipped when None
      pub meta: LinkMeta,
  }
  #[serde(rename_all = "snake_case")]
  pub enum LinkType { ResourceLink }
  pub struct LinkMeta { pub relative_path: String, pub more: bool }

  pub struct Notice { pub title: String, pub severity: NoticeSeverity, pub meta: NoticeMeta }
  #[serde(rename_all = "snake_case")]
  pub enum NoticeSeverity { Info, Warning, Error, Other }
  pub struct NoticeMeta { pub source: String, pub more: bool }   // source: "sandbox"

  pub enum Part {                                   // not serialized as an enum: the row's `kind` says which
      Thought(Thought), ToolCall(ToolCall), Plan(PlanPart),
      Todo(TodoList), Artifact(ResourceLink), Notice(Notice),
  }
  impl Part {
      pub fn kind(&self) -> PartKind;
      /// # Errors
      /// [`PartError::Shape`] when serde cannot write it.
      pub fn to_value(&self) -> Result<serde_json::Value, PartError>;
      /// # Errors
      /// [`PartError::TextHasNoPart`] for `PartKind::Text`; [`PartError::Shape`] when `value` is not that kind's shape.
      pub fn from_value(kind: PartKind, value: serde_json::Value) -> Result<Part, PartError>;
  }
  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]   // core already depends on thiserror
  pub enum PartError {
      #[error("a text message has no part")] TextHasNoPart,
      #[error("a stored {0} part is not in its shape")] Shape(&'static str),   // the kind's word only, never the JSON
  }
  ```
  `Debug` for `Part`, `Thought`, `ToolCall`, `ToolCallContent`, `ContentBlock`, `Diff`, `Location`, `FilePatch`, `PlanPart`, `TodoList`, `PlanEntry`, `ResourceLink` and `Notice` is written by hand (`ChatMessage` keeps its derived `Debug`, decision 280 item 6): the type's name, then only ids (`toolCallId`, `planId`, `taskId`), kinds, statuses, priorities and counts (lengths, line counts). The enums of fixed words derive it.
- Produces (`smithagents_core::agent::ChatMessage`, each new field `#[serde(default)]`):
  ```rust
  pub kind: Option<PartKind>,                 // None for a row stored before parts
  pub part: Option<serde_json::Value>,        // folded in lists and events, whole from the whole-row route
  pub open: bool,
  pub rev: u64,
  pub updated_at: Option<DateTime<Utc>>,      // schema_with = "crate::schema_helpers::opt_date_time"
  impl ChatMessage { pub fn decoded_part(&self) -> Option<Result<Part, PartError>>; }  // None when `kind` or `part` is None
  ```
- Produces (`smithagents_core::event`): `EventKind::MessageUpdated(ChatMessage)`, wire `"message_updated"`; `TYPES` gains it (18 entries).
- Produces (`smithagents_core`): `PROTOCOL = 19`.

- [ ] **Step 1: Write the failing tests** in `crates/core/src/parts.rs`:

  ```rust
  #[test]
  fn a_tool_call_is_written_in_acp_s_names() {
      let call = ToolCall {
          tool_call_id: "toolu_01".into(), title: "cargo test".into(),
          kind: ToolKind::Execute, status: ToolStatus::InProgress,
          raw_input: Some(json!({"command": "cargo test"})), raw_output: None,
          content: vec![
              ToolCallContent::Diff(Diff { path: "/work/a.txt".into(), old_text: None, new_text: "x\n".into() }),
              ToolCallContent::Content { content: ContentBlock::Text { text: "ok".into() } },
          ],
          locations: vec![Location { path: "/work/a.txt".into(), line: Some(1) }],
          meta: ToolCallMeta { tool: "Bash".into(), more: false, ended_with_turn: false, diffs: vec![],
                               more_files: None, diffs_folded: None, sub_agent: None },
      };
      let value = serde_json::to_value(&call).unwrap();
      assert_eq!(value, json!({
          "toolCallId": "toolu_01", "title": "cargo test", "kind": "execute", "status": "in_progress",
          "rawInput": {"command": "cargo test"},
          "content": [
              {"type": "diff", "path": "/work/a.txt", "oldText": null, "newText": "x\n"},
              {"type": "content", "content": {"type": "text", "text": "ok"}}
          ],
          "locations": [{"path": "/work/a.txt", "line": 1}],
          "_meta": {"tool": "Bash", "more": false}
      }));
      assert_eq!(serde_json::from_value::<ToolCall>(value).unwrap(), call);
  }

  #[test]
  fn an_execute_call_may_carry_diffs_more_files_and_a_folded_sum() {
      let call = ToolCall { kind: ToolKind::Execute, status: ToolStatus::Completed, content: vec![], locations: vec![],
          raw_input: None, raw_output: None, tool_call_id: "toolu_02".into(), title: "cat >> calc.py".into(),
          meta: ToolCallMeta { tool: "Bash".into(), more: false, ended_with_turn: false,
              diffs: vec![file_patch(false)], more_files: Some(2),
              diffs_folded: Some(DiffsFolded { files: 3, added: 40, removed: 1 }), sub_agent: None } };
      let value = serde_json::to_value(&call).unwrap();
      assert_eq!(value["_meta"], json!({"tool": "Bash", "more": false,
          "diffs": [{"path": "/work/a.txt", "patch": "--- /work/a.txt\n+++ /work/a.txt\n@@ -1,1 +1,1 @@\n-a\n+b\n",
                     "added": 1, "removed": 1, "cut": false, "positions": true}],
          "moreFiles": 2, "diffsFolded": {"files": 3, "added": 40, "removed": 1}}));
      assert_eq!(serde_json::from_value::<ToolCall>(value).unwrap(), call);
  }

  #[test]
  fn each_part_kind_is_written_as_the_design_shows() {
      // One literal per kind; each JSON compared whole, and each read back equal.
      assert_eq!(serde_json::to_value(&file_patch(true)).unwrap(), json!({
          "path": "/work/a.txt", "patch": "--- /work/a.txt\n+++ /work/a.txt\n@@ -1,1 +1,1 @@\n-a\n+b\n",
          "added": 1, "removed": 1, "cut": false, "positions": true, "textsOmitted": true}));
      assert_eq!(serde_json::to_value(&thought()).unwrap(), json!({
          "text": "Because the test fails.", "durationMs": 6000, "estimatedTokens": 240, "_meta": {"more": false}}));
      assert_eq!(serde_json::to_value(&plan()).unwrap(), json!({
          "type": "markdown", "planId": "toolu_09", "content": "# Plan\n", "path": null, "_meta": {"more": false}}));
      assert_eq!(serde_json::to_value(&todo()).unwrap(), json!({
          "entries": [{"content": "Write the test", "priority": "medium", "status": "pending",
                       "_meta": {"activeForm": "Writing the test", "taskId": "1"}}],
          "_meta": {"sessionId": "session-1", "counts": {"done": 0, "inProgress": 0, "all": 1}, "more": false}}));
      assert_eq!(serde_json::to_value(&link()).unwrap(), json!({
          "type": "resource_link", "uri": "file:///work/report.md", "name": "report.md",
          "mimeType": "text/markdown", "size": 12, "_meta": {"relativePath": "report.md", "more": false}}));
      assert_eq!(serde_json::to_value(&notice()).unwrap(), json!({
          "title": "The branch is behind.", "severity": "info", "_meta": {"source": "sandbox", "more": false}}));
  }

  #[test]
  fn the_kinds_have_the_design_s_words() {
      let words: Vec<&str> = PartKind::ALL.iter().map(|k| k.as_str()).collect();
      assert_eq!(words, ["text", "thought", "tool_call", "plan", "todo", "artifact", "notice"]);
      for kind in PartKind::ALL {
          assert_eq!(serde_json::to_value(kind).unwrap(), json!(kind.as_str()));
      }
  }

  #[test]
  fn a_part_reads_back_by_its_kind() {
      for part in [Part::Thought(thought()), Part::Plan(plan()), Part::Todo(todo()),
                   Part::Artifact(link()), Part::Notice(notice())] {
          let value = part.to_value().unwrap();
          assert_eq!(Part::from_value(part.kind(), value).unwrap(), part);
      }
      assert_eq!(Part::from_value(PartKind::Text, json!({})), Err(PartError::TextHasNoPart));
      let wrong = Part::from_value(PartKind::Plan, json!({"title": "s3cr3t-text"})).unwrap_err();
      assert_eq!(wrong, PartError::Shape("plan"));
      assert!(!wrong.to_string().contains("s3cr3t"));
  }

  #[test]
  fn a_part_s_debug_holds_no_text() {
      // Every string a program could write is "s3cr3t-…" in these literals.
      for part in every_part_with_secret_strings() {
          let shown = format!("{part:?}");
          assert!(!shown.contains("s3cr3t"), "{shown}");
      }
      let shown = format!("{:?}", Part::ToolCall(tool_call_with_secret_strings()));
      assert!(shown.contains("toolu_01") && shown.contains("completed"), "{shown}");
  }
  ```
  In `crates/core/src/agent.rs`:
  ```rust
  #[test]
  fn a_message_from_an_older_daemon_reads_as_a_row_with_no_part() {
      let json = format!(r#"{{"id":"{}","agent_id":"{}","seq":3,"role":"tool","text":"Bash: ls","created_at":"2026-12-10T10:00:00Z"}}"#,
                         MessageId::new(), AgentId::new());
      let m: ChatMessage = serde_json::from_str(&json).unwrap();
      assert_eq!((m.kind, m.part, m.open, m.rev, m.updated_at), (None, None, false, 0, None));
  }

  #[test]
  fn a_message_s_part_is_decoded_by_its_kind() {
      // a tool row with kind Some(ToolCall) and the JSON of a ToolCall
      assert!(matches!(message.decoded_part(), Some(Ok(Part::ToolCall(_)))));
      // a text row
      assert_eq!(text_row.decoded_part(), None);
  }
  ```
  In `crates/core/src/event.rs`, `every_kind` gains `MessageUpdated` with its exact JSON: `{"seq":…,"at":…,"kind":{"type":"message_updated","data":{…,"kind":"tool_call","part":{…},"open":true,"rev":1,"updated_at":"…"}}}`, and the existing `MessageAppended` JSON gains `"kind":null,"part":null,"open":false,"rev":0,"updated_at":null`.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-core 2>&1 | head -30`. Expected: `could not find parts in smithagents_core` / `no field kind`.

- [ ] **Step 3: Write `crates/core/src/parts.rs`** as under Interfaces. `PartError` follows the error style of core's other modules. The hand-written `Debug`s print, for example, `ToolCall { toolCallId: "toolu_01", kind: execute, status: completed, content: 2, locations: 1, diffs: 1 }`.

- [ ] **Step 4: Add the fields to `ChatMessage`, the event, and `PROTOCOL`.** `EventKind::MessageUpdated(ChatMessage)` goes after `MessageAppended`; `TYPES` and `type_name` gain `"message_updated"`. `PROTOCOL` becomes `19`, with the history line:
  `/// 19: a chat message's part: kind, part (folded), open, rev and updated_at; the event message_updated; GET /v1/agents/{id}/messages/{seq}; the chat stream's reasoning, data-part and data-thinking chunks, and each text's id its message's.`

- [ ] **Step 5: Make the rest compile, behaviour unchanged.** Every `ChatMessage` literal listed under Files gains the five empty values; `message_from_row` and `append_message` set them (no column is read yet). The two app matches name `MessageUpdated` where `TurnDelta` is. In contractgen: `ALL_PART_KINDS: [PartKind; 7]` and a `__PART_KINDS__` union written as `__ROLES__` is; the template's `ChatMessage` gains
  ```ts
    kind?: PartKind | null;
    part?: unknown;
    open?: boolean;
    rev?: number;
    updated_at?: string | null;
  ```
  and `EventKind` gains `| { type: "message_updated"; data: ChatMessage }`. `build_golden_messages` and `build_wire_golden` keep their three messages and four events, with the empty values. Run `cargo run -q -p contractgen -- generate`, then `cargo run -q -p contractgen -- check`.

- [ ] **Step 6: Run the core tests** — `cargo test -p smithagents-core`. Expected: PASS, the wire-schema hash test included.

- [ ] **Step 7: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 8: Commit** — `feat(core): a chat message carries a part in ACP's shapes`.

---

### Task 2: A part's bounds

The store's size bounds, as pure functions over a part.

**Files:**
- Create: `crates/server/src/parts/mod.rs` (`pub mod bound;`), `crates/server/src/parts/bound.rs`
- Modify: `crates/server/src/lib.rs` (`pub mod parts;`)
- Test: `crates/server/src/parts/bound.rs`

**Interfaces:**
- Consumes: Task 1's `Part` and its types.
- Produces (`smithagents_server::parts::bound`):
  ```rust
  pub const TEXT_OUTPUT_HEAD: usize = 8 * 1024;
  pub const TEXT_OUTPUT_TAIL: usize = 24 * 1024;
  pub const READ_OUTPUT_MAX: usize = 16 * 1024;
  pub const RAW_INPUT_STRING_MAX: usize = 8 * 1024;
  pub const PATCH_LINES_PER_FILE: usize = 2_000;
  pub const PATCH_LINES_PER_CALL: usize = 4_000;
  pub const DIFF_TEXT_LIMIT: usize = 16 * 1024;   // a text this long or longer is too large
  pub const NOTICE_MAX: usize = 1024;
  pub const PLAN_MAX: usize = 64 * 1024;
  pub const TODO_ENTRIES_MAX: usize = 100;
  pub const TODO_ENTRY_MAX: usize = 1024;
  pub const TITLE_MAX: usize = 1024;
  pub const LOCATIONS_MAX: usize = 20;
  pub const LINK_FIELD_MAX: usize = 1024;
  pub const THOUGHT_MAX: usize = 64 * 1024;
  pub const PART_MAX: usize = 128 * 1024;
  pub const ID_MAX: usize = 256;            // toolCallId, _meta.tool, a to-do's sessionId
  pub const PATH_MAX: usize = 4_096;        // every path
  pub const ACTIVE_FORM_MAX: usize = 128;
  pub const TASK_ID_MAX: usize = 32;
  pub const LINK_LABEL_MAX: usize = 256;    // an artifact's title and mimeType
  pub const TEXT_ITEMS_MAX: usize = 2;      // a tool call's text items kept
  pub const TOO_LARGE: &str = "The change is too large to show here.";

  pub fn bound(part: Part) -> Option<Part>;            // None only for an artifact past its bound
  pub fn human_size(bytes: usize) -> String;           // "999 bytes", "1.0 KB", "67.2 KB", "1.2 MB"
  pub fn cut_mark(cut_bytes: usize) -> String;         // "[… 67.2 KB cut …]"
  pub fn cut_middle(text: &str, head: usize, tail: usize) -> String;  // head + "\n" + mark + "\n" + tail
  pub fn cut_head(text: &str, keep: usize) -> String;  // first `keep` bytes + "\n" + mark
  pub fn cut_ellipsis(text: &str, max: usize) -> String; // at most `max` bytes, ending "…" when cut
  pub fn written_len(text: &str) -> usize;             // the bytes `text` takes inside a JSON string
  ```
  Every byte count is `written_len`'s (decision 24): a character takes its UTF-8 length, except `"` and `\` and `\n`, `\r`, `\t`, U+0008 and U+000C (2 bytes each) and every other character below U+0020 (6 bytes, `\u00XX`), as `serde_json` writes them. Every cut is at a character boundary, the longest prefix (or suffix) whose written length fits; the mark's size is the text's bytes left out (`str::len`). A text that fits is returned unchanged.

  `bound` applies, in this order:
  - a tool call: `toolCallId` and `_meta.tool` by `cut_ellipsis(ID_MAX)`; the title by `cut_ellipsis(TITLE_MAX)`; every path (in `locations`, each `Diff` and each `FilePatch`) by `cut_ellipsis(PATH_MAX)`; `locations` past 20 dropped; text items past the first `TEXT_ITEMS_MAX` dropped; `rawInput` without `content` when `_meta.tool` is `Write`, without `old_string` and `new_string` for `Edit`, without `edits` for `MultiEdit`, then every string in it (recursively) by `cut_head(RAW_INPUT_STRING_MAX)`; each text content item by `cut_middle(TEXT_OUTPUT_HEAD, TEXT_OUTPUT_TAIL)`, or `cut_head(READ_OUTPUT_MAX)` when `_meta.tool` is `Read`; each `Diff` whose `oldText` or `newText` is `DIFF_TEXT_LIMIT` bytes or more left out, its `FilePatch` (same path) given `textsOmitted: true` and its path added to `locations` when absent, and the text item `TOO_LARGE` put where the first one was (one sentence per call, however many `Diff`s go); each `FilePatch` cut to its share of the patch lines (below); then, while the whole written part is over `PART_MAX`: `rawInput` dropped, then `rawOutput`, then every `Diff` left out as above, then the `FilePatch`es past the first that fit whole are taken out and summed into `_meta.diffsFolded` (`files`, `added`, `removed`, added to any sum already there), then the locations past the first dropped.
  - a patch's lines: every line of `patch` counts. A file keeps at most `PATCH_LINES_PER_FILE`, and the files of one call share `PATCH_LINES_PER_CALL` in order. The hunk that crosses the bound is kept up to it, its `@@ -a,b +c,d @@` counts rewritten to the lines kept; a hunk that would keep no body line is dropped whole; later hunks are dropped; `cut: true`; `added` and `removed` stay as they were.
  - a thought: `text` by `cut_head(THOUGHT_MAX)`.
  - a plan: `planId` by `cut_ellipsis(ID_MAX)`, `path` by `cut_ellipsis(PATH_MAX)`, `content` by `cut_head(PLAN_MAX)`.
  - a to-do: entries past 100 dropped, each `content` by `cut_ellipsis(TODO_ENTRY_MAX)`, `_meta.activeForm` by `cut_ellipsis(ACTIVE_FORM_MAX)`, `_meta.taskId` by `cut_ellipsis(TASK_ID_MAX)`; `_meta.sessionId` by `cut_ellipsis(ID_MAX)`; `_meta.counts` set from the entries kept.
  - an artifact: `None` when `uri`, `name` or `_meta.relativePath` is over `LINK_FIELD_MAX` written bytes; `title` and `mimeType` by `cut_ellipsis(LINK_LABEL_MAX)`.
  - a notice: `title` by `cut_ellipsis(NOTICE_MAX)`.

  **The worst cases** (written bytes; each test below names its own): a part's fixed JSON, with every number at its largest, is 341 bytes for a tool call's head, 30 per location, 55 per text item, 111 per `FilePatch` beside its path and patch, 121 for a to-do's head and 96 per entry, 76 for a plan, 106 for a thought, 136 for an artifact and 67 for a notice; a mark is at most 24.
  - A tool call after the last step: 341 + 256 (id) + 1,024 (title) + 256 (tool) + 4,126 (one location) + 2 × 32,851 (two text items) + 92 (the sentence) = 71,797, under 131,072 (a newline written as 2 bytes; decision 285); before the locations went, 20 of them could add 78,394 more, which is why they go last. `FilePatch`es are kept only while they fit.
  - A to-do: 121 + 256 + 100 × (96 + 1,024 + 128 + 32) = 128,377. A plan: 76 + 256 + 4,096 + 65,536 + 24 = 69,988. A thought: 106 + 65,536 + 24 = 65,666. An artifact: 136 + 3 × 1,024 + 2 × 256 = 3,720. A notice: 67 + 1,024 + 7 = 1,098.

- [ ] **Step 1: Write the failing tests** in `crates/server/src/parts/bound.rs`:

  ```rust
  #[test]
  // worst case: 55 + 8,192 + 1 + 24 + 1 + 24,576 = 32,849 written bytes for the item
  fn a_text_output_keeps_its_first_8_kib_and_last_24_kib() {
      let out = format!("{}{}", "h".repeat(50_000), "t".repeat(50_000));
      let kept = text_of(bound(Part::ToolCall(bash_with_output(&out))).unwrap());
      assert!(kept.starts_with(&out[..8 * 1024]));
      assert!(kept.ends_with(&out[100_000 - 24 * 1024..]));
      assert!(kept.contains("\n[… 67.2 KB cut …]\n"), "100,000 - 32,768 = 67,232 bytes left out");
  }

  #[test]
  // worst case: 55 + 16,384 + 1 + 24 = 16,464
  fn read_s_output_keeps_its_first_16_kib_only() {
      let kept = text_of(bound(Part::ToolCall(read_with_output(&"r".repeat(20_000)))).unwrap());
      assert_eq!(kept, format!("{}\n[… 3.6 KB cut …]", "r".repeat(16 * 1024)));
  }

  #[test]
  // worst case per string: 8,192 + 1 + 24 = 8,217 (any number of strings: the 128 KiB rule drops rawInput first)
  fn raw_input_strings_keep_8_kib_and_the_texts_a_diff_holds_are_dropped() {
      let bash = raw_input_of(bound(Part::ToolCall(bash_with_command(&"c".repeat(10_000)))).unwrap());
      assert_eq!(bash["command"], json!(format!("{}\n[… 1.8 KB cut …]", "c".repeat(8 * 1024))));
      let write = raw_input_of(bound(Part::ToolCall(write_call("/work/a.md", "body"))).unwrap());
      assert_eq!(write, json!({"file_path": "/work/a.md"}));
      let edit = raw_input_of(bound(Part::ToolCall(edit_call("/work/a.rs", "old", "new"))).unwrap());
      assert_eq!(edit, json!({"file_path": "/work/a.rs", "replace_all": false}));
  }

  #[test]
  fn a_diff_is_kept_whole_only_while_both_texts_are_under_16_kib() {
      let small = edit_with_diff(Some("a".repeat(16 * 1024 - 1)), "b".repeat(16 * 1024 - 1));
      let kept = tool_call_of(bound(Part::ToolCall(small.clone())).unwrap());
      assert_eq!(kept.content, small.content, "both texts whole");
      let large = edit_with_diff(Some("a".repeat(16 * 1024)), "b\n".into());
      let kept = tool_call_of(bound(Part::ToolCall(large)).unwrap());
      assert!(!kept.content.iter().any(|c| matches!(c, ToolCallContent::Diff(_))));
      assert!(kept.content.contains(&text_item("The change is too large to show here.")));
      assert!(kept.meta.diffs[0].texts_omitted);
      assert!(!kept.meta.diffs[0].patch.is_empty() && kept.meta.diffs[0].added > 0);
      assert!(kept.locations.iter().any(|l| l.path == kept.meta.diffs[0].path));
      let two = tool_call_of(bound(Part::ToolCall(edit_with_two_large_diffs())).unwrap());
      let sentences = two.content.iter().filter(|c| **c == text_item("The change is too large to show here.")).count();
      assert_eq!(sentences, 1, "one sentence per call");
      assert!(two.meta.diffs.iter().all(|d| d.texts_omitted));
  }

  #[test]
  fn a_new_file_s_diff_keeps_old_text_null_and_its_new_text_whole() {
      let kept = tool_call_of(bound(Part::ToolCall(edit_with_diff(None, "x\n".repeat(100)))).unwrap());
      assert_eq!(diff_of(&kept), Diff { path: "/work/a.rs".into(), old_text: None, new_text: "x\n".repeat(100) });
  }

  #[test]
  fn a_patch_past_2000_lines_is_cut_and_its_counts_stay_whole() {
      // one hunk of 3,000 added lines: "--- /dev/null", "+++ /work/big.txt", "@@ -0,0 +1,3000 @@", 3,000 "+" lines
      let kept = tool_call_of(bound(Part::ToolCall(write_create_of_lines(3_000))).unwrap());
      let patch = &kept.meta.diffs[0];
      assert!(patch.cut);
      assert_eq!((patch.added, patch.removed), (3_000, 0));
      assert_eq!(patch.patch.lines().count(), 2_000);
      assert_eq!(patch.patch.lines().nth(2), Some("@@ -0,0 +1,1997 @@"), "the header counts the lines kept");
  }

  #[test]
  fn a_hunk_that_would_keep_no_body_line_is_dropped() {
      // two hunks: headers (2 lines), hunk A's "@@" and 1,996 body lines, then hunk B's "@@" at line 2,000
      let kept = tool_call_of(bound(Part::ToolCall(two_hunks_with_b_at_line_2000())).unwrap());
      let patch = &kept.meta.diffs[0];
      assert!(patch.cut);
      assert_eq!(patch.patch.lines().count(), 1_999);
      assert!(!patch.patch.lines().skip(3).any(|l| l.starts_with("@@")), "hunk B is gone, not kept empty");
  }

  #[test]
  fn the_files_of_one_call_share_4000_patch_lines() {
      // three files of 1,800 patch lines each, each hunk 100 lines: the first two whole, the third cut at 400
      let kept = tool_call_of(bound(Part::ToolCall(three_file_call(1_800))).unwrap());
      let lines: Vec<usize> = kept.meta.diffs.iter().map(|d| d.patch.lines().count()).collect();
      assert_eq!(lines, [1_800, 1_800, 400]);
      assert_eq!(kept.meta.diffs.iter().map(|d| d.cut).collect::<Vec<_>>(), [false, false, true]);
  }

  #[test]
  // worst cases: a title 1,024, a notice 1,098, a to-do 128,377, a plan 69,988, a thought 65,666
  fn titles_notices_to_dos_plans_and_thoughts_keep_their_bounds() {
      let title = tool_call_of(bound(Part::ToolCall(bash_titled(&"t".repeat(2_000)))).unwrap()).title;
      assert!(title.len() <= 1024 && title.ends_with('…'));
      let notice = notice_of(bound(Part::Notice(notice_saying(&"n".repeat(2_000)))).unwrap());
      assert!(notice.title.len() <= 1024 && notice.title.ends_with('…'));
      let todo = todo_of(bound(Part::Todo(todo_of_entries(150, &"e".repeat(2_000)))).unwrap());
      assert_eq!(todo.entries.len(), 100);
      assert!(todo.entries.iter().all(|e| e.content.len() <= 1024));
      assert_eq!(todo.meta.counts.all, 100);
      let plan = plan_of(bound(Part::Plan(plan_with(&"p".repeat(70_000)))).unwrap());
      assert_eq!(plan.content, format!("{}\n[… 4.5 KB cut …]", "p".repeat(64 * 1024)));
      let thought = thought_of(bound(Part::Thought(thought_with(&"w".repeat(70_000)))).unwrap());
      assert!(thought.text.unwrap().ends_with("\n[… 4.5 KB cut …]"));
      let call = tool_call_of(bound(Part::ToolCall(with_locations(30))).unwrap());
      assert_eq!(call.locations.len(), 20);
      let worst = todo_of(bound(Part::Todo(todo_of_entries_with(150, &"\u{1}".repeat(2_000), &"a".repeat(500), &"9".repeat(100)))).unwrap());
      assert!(serde_json::to_vec(&worst).unwrap().len() <= 128_377);
      let ids = tool_call_of(bound(Part::ToolCall(bash_with_id_and_tool(&"i".repeat(1_000), &"t".repeat(1_000)))).unwrap());
      assert!(ids.tool_call_id.len() <= 256 && ids.meta.tool.len() <= 256);
  }

  #[test]
  // worst case kept: 3,720, so an artifact always folds whole
  fn an_artifact_past_its_bound_is_not_kept() {
      assert_eq!(bound(Part::Artifact(link_named(&"a".repeat(1_025)))), None);
      assert!(bound(Part::Artifact(link_named(&"a".repeat(1_024)))).is_some());
      assert_eq!(bound(Part::Artifact(link_with_relative_path(&"r".repeat(1_025)))), None);
      let labelled = link_of(bound(Part::Artifact(link_titled(&"t".repeat(2_000)))).unwrap());
      assert!(labelled.title.unwrap().len() <= 256);
  }

  #[test]
  // worst case after the last step: 71,797 (the Interfaces' sum)
  fn a_part_past_128_kib_loses_raw_input_then_raw_output_then_its_diffs() {
      // raw_input 200 KiB of many short strings, raw_output 200 KiB, two Diffs of 15 KiB texts, two patches of 1,500 long lines
      let kept = tool_call_of(bound(Part::ToolCall(huge_call())).unwrap());
      assert_eq!((kept.raw_input, kept.raw_output), (None, None));
      assert!(serde_json::to_vec(&kept).unwrap().len() <= 128 * 1024);
      assert_eq!(kept.title, huge_call().title);
  }

  #[test]
  fn any_number_of_files_with_long_paths_ends_under_128_kib_and_keeps_every_count() {
      // 2,000 FilePatches of 5 lines each, every path 5,000 bytes, 20 such locations, two 40,000-byte outputs
      let whole = many_files_call(2_000);
      let kept = tool_call_of(bound(Part::ToolCall(whole.clone())).unwrap());
      assert!(serde_json::to_vec(&kept).unwrap().len() <= 71_713);
      let folded = kept.meta.diffs_folded.unwrap();
      assert_eq!(u32::try_from(kept.meta.diffs.len()).unwrap() + folded.files, 2_000);
      let added: u32 = kept.meta.diffs.iter().map(|d| d.added).sum::<u32>() + folded.added;
      assert_eq!(added, whole.meta.diffs.iter().map(|d| d.added).sum::<u32>());
      assert_eq!(kept.locations.len(), 1);
      assert!(kept.locations[0].path.len() <= 4_096);
  }

  #[test]
  fn a_part_of_control_characters_stays_under_its_bound() {
      // 40,000 U+0001: each written as six bytes
      let item = written_len(&text_of(bound(Part::ToolCall(bash_with_output(&"\u{1}".repeat(40_000)))).unwrap()));
      assert!(item <= 8 * 1024 + 24 * 1024 + 26, "{item}");
      assert_eq!(written_len("a\"\\\n\u{1}é"), 1 + 2 + 2 + 2 + 6 + 2);
  }

  #[test]
  fn every_cut_falls_on_a_character_boundary() {
      // "é" (2 bytes), "€" (3) and "🦀" (4) repeated so each bound falls inside a character
      for unit in ["é", "€", "🦀", "a€🦀é"] {
          let text = unit.repeat(40_000);
          for part in parts_holding(&text) {   // a Bash output, a Read output, a rawInput string, a title,
              let kept = bound(part).unwrap(); // a notice, a to-do entry, a plan and a thought: no panic
              assert!(kept.to_value().is_ok(), "{unit}");
          }
          assert!(cut_ellipsis(&text, 1_024).len() <= 1_024);
          assert!(cut_head(&text, 8 * 1024).starts_with(unit));
      }
  }

  #[test]
  fn sizes_read_in_bytes_kb_and_mb() {
      assert_eq!(human_size(999), "999 bytes");
      assert_eq!(human_size(1_000), "1.0 KB");
      assert_eq!(human_size(67_232), "67.2 KB");
      assert_eq!(human_size(1_200_000), "1.2 MB");
      assert_eq!(human_size(999_949), "999.9 KB");
      assert_eq!(human_size(999_950), "1.0 MB", "the unit follows the rounded value");
      assert_eq!(cut_mark(1_200_000), "[… 1.2 MB cut …]");
  }
  ```
  The helpers (`bash_with_output`, `edit_with_diff`, …) are this test module's, building parts with `/work/…` paths.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib parts::bound`. Expected: compile errors for the missing functions.

- [ ] **Step 3: Write `crates/server/src/parts/bound.rs`** as under Interfaces. `human_size`: under 1,000 bytes `"{n} bytes"`; else the tenths of a KB, `(n + 50) / 100`, written `"{t / 10}.{t % 10} KB"` while under 10,000 tenths; else the tenths of an MB, `(n + 50_000) / 100_000`, written the same way with `MB` (integer arithmetic, so no float cast lint fires, and the unit comes from the rounded value).

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --lib parts::bound`. Expected: PASS.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): a part's size bounds`.

---

### Task 3: A part's folded form, plain line and close

**Files:**
- Create: `crates/server/src/parts/fold.rs`
- Modify: `crates/server/src/parts/mod.rs` (`pub mod fold;`, `plain_line`, `close`, `open_while_running`)
- Test: `crates/server/src/parts/fold.rs`, `crates/server/src/parts/mod.rs`

**Interfaces:**
- Consumes: Task 1's types; Task 2's `cut_ellipsis`.
- Produces (`smithagents_server::parts`):
  ```rust
  pub const FOLDED_MAX: usize = 4 * 1024;
  /// # Errors
  /// [`PartError::Shape`] when the part cannot be written as JSON.
  pub fn fold(part: &Part) -> Result<serde_json::Value, PartError>;  // at most FOLDED_MAX bytes written
  pub fn plain_line(part: &Part) -> String;
  pub fn close(part: Part) -> Part;
  pub fn open_while_running(part: &Part) -> bool;
  ```
  `fold`: when the part written whole is at most `FOLDED_MAX` bytes, it is that JSON with `_meta.more: false`. Otherwise, with `_meta.more: true`:
  - a tool call, by bytes (decision 8): first the head, always kept: `toolCallId`; the title's first 256 characters, then `…` when cut; `kind`; `status`; `_meta.tool`, `_meta.more`, `_meta.endedWithTurn`, `_meta.subAgent`, `_meta.moreFiles` and room for `_meta.diffsFolded`; no `rawInput`, no `rawOutput`, no `Diff` item. Then, each added only while the written part stays at most `FOLDED_MAX`: the first 5 `locations`, each path cut to 200 characters with `…`; each text item as its last 5 lines, each line cut to its first 200 characters with `…`; last, the `FilePatch`es of `_meta.diffs` in order, each with its `patch` emptied (so not written) and its path cut to 200 characters with `…`. A location or a text item that does not fit is left out, and so is every one after it; the first `FilePatch` that does not fit and every one after it are summed into `_meta.diffsFolded` (`files`, `added`, `removed`), added to the sum the whole part had. `fold` is given a stored part, which `bound` has cut (Task 2), so the head is at most 341 + 256 (id) + 1,027 (a title of at most 1,024 written bytes cut to 256 characters and `…`) + 256 (tool) = 1,880 written bytes.
  - a thought: `durationMs`, `estimatedTokens`, no `text`.
  - a plan: `type`, `planId`, `path` by `cut_ellipsis(512)`, and `content` cut at the end of the last line whose written length up to there (`written_len`) is at most 3,072 bytes (at the last character boundary within 3,072 written bytes when no line ends there). Every count here is written bytes, the `…` included. Worst case: 76 + 256 + 512 + 3,072 = 3,916 bytes.
  - a to-do: `_meta` (`sessionId`, `counts`) and the first entries that fit in `FOLDED_MAX` written, each `content` cut to 200 characters with `…`.
  - an artifact and a notice: always whole.

  `plain_line`:
  - a tool call: `_meta.tool` alone when the title is empty or equals it; else `"{tool}: {summary}"`, the summary being the title's first 80 characters, then `…` when the title is longer;
  - a thought: `"Thought for {n} s"`, `n` = `durationMs` rounded to the nearest second, at least 1;
  - a to-do: `"To-do: {done} of {all} done"` from its counts;
  - a plan: `"Plan"`;
  - an artifact: `"Artifact: {name}"`;
  - a notice: its `title`.

  `close`: a tool call that `is_running` becomes `Failed` with `_meta.endedWithTurn: true`; every other part is returned as it is. `open_while_running`: a running tool call, a to-do and an artifact are true; the rest false.

- [ ] **Step 1: Write the failing tests:**

  ```rust
  // crates/server/src/parts/fold.rs
  #[test]
  fn a_part_that_fits_folds_to_itself() {
      let part = Part::ToolCall(bash_with_output("ok\n"));
      assert_eq!(fold(&part).unwrap(), part.to_value().unwrap());
      assert_eq!(fold(&part).unwrap()["_meta"]["more"], json!(false));
  }

  #[test]
  fn a_long_tool_call_folds_to_its_title_locations_counts_and_last_lines() {
      // a 300-character title, 8 locations, 2 diffs (each with texts and a 500-line patch),
      // a 40,000-byte output whose last 5 lines are 300 characters each, rawInput and rawOutput
      let folded = fold(&Part::ToolCall(long_call())).unwrap();
      assert!(serde_json::to_vec(&folded).unwrap().len() <= 4096);
      assert_eq!(folded["_meta"]["more"], json!(true));
      assert_eq!(folded["title"].as_str().unwrap().chars().count(), 257, "256 and the ellipsis");
      assert_eq!(folded["locations"].as_array().unwrap().len(), 5);
      assert_eq!(folded["_meta"]["diffs"][0], json!({"path": "/work/a.rs", "added": 12, "removed": 3,
                                                     "cut": false, "positions": true}));
      assert!(folded.get("rawInput").is_none() && folded.get("rawOutput").is_none());
      let text = folded["content"][0]["content"]["text"].as_str().unwrap();
      assert_eq!(text.lines().count(), 5);
      assert!(text.lines().all(|l| l.chars().count() <= 201));
      assert!(!folded["content"].as_array().unwrap().iter().any(|c| c["type"] == "diff"));
  }

  #[test]
  // worst case: the head is at most 1,880 bytes; everything after it is added only while it fits in 4,096
  fn a_tool_call_with_many_long_paths_folds_under_4_kib_and_keeps_every_count_in_sum() {
      // 20 locations and 50 diffs, each path 1,000 characters, a 1,024-byte title of "é",
      // a 256-byte id and tool name, moreFiles 3, and a diffsFolded {files: 2, added: 7, removed: 1} from the bound
      let whole = call_with_long_paths(50);
      let folded = fold(&Part::ToolCall(whole.clone())).unwrap();
      assert!(serde_json::to_vec(&folded).unwrap().len() <= 4096);
      let shown = folded["_meta"]["diffs"].as_array().unwrap();
      let summed = &folded["_meta"]["diffsFolded"];
      let files = u64::try_from(shown.len()).unwrap() + summed["files"].as_u64().unwrap();
      assert_eq!(files, 50 + 2);
      let added = shown.iter().map(|d| d["added"].as_u64().unwrap()).sum::<u64>() + summed["added"].as_u64().unwrap();
      assert_eq!(added, whole.meta.diffs.iter().map(|d| u64::from(d.added)).sum::<u64>() + 7);
      assert_eq!(folded["_meta"]["moreFiles"], json!(3));
      assert!(shown.iter().all(|d| d["path"].as_str().unwrap().chars().count() <= 201));
  }

  #[test]
  fn a_long_plan_path_folds_under_4_kib() {
      let folded = fold(&Part::Plan(plan_with_path(&"p".repeat(4_096), &"line\n".repeat(2_000)))).unwrap();
      assert!(serde_json::to_vec(&folded).unwrap().len() <= 3_916);
  }

  #[test]
  fn a_thought_a_plan_and_a_to_do_fold_as_the_design_says() {
      let thought = fold(&Part::Thought(thought_with(&"w".repeat(10_000)))).unwrap();
      assert_eq!(thought, json!({"durationMs": 6000, "estimatedTokens": 240, "_meta": {"more": true}}));
      let plan = fold(&Part::Plan(plan_of_lines(400))).unwrap();   // 400 lines of 20 bytes
      let content = plan["content"].as_str().unwrap();
      assert!(content.len() <= 3 * 1024 && content.ends_with('\n'));
      assert_eq!((plan["planId"].clone(), plan["path"].clone()), (json!("toolu_09"), json!(null)));
      let todo = fold(&Part::Todo(todo_of_entries(100, &"e".repeat(900)))).unwrap();
      assert_eq!(todo["_meta"]["counts"], json!({"done": 0, "inProgress": 0, "all": 100}));
      let entries = todo["entries"].as_array().unwrap();
      assert!(!entries.is_empty() && entries.len() < 100);
      assert!(entries.iter().all(|e| e["content"].as_str().unwrap().chars().count() <= 201));
      assert!(serde_json::to_vec(&todo).unwrap().len() <= 4096);
  }

  #[test]
  fn an_artifact_and_a_notice_fold_whole() {
      for part in [Part::Artifact(link()), Part::Notice(notice())] {
          assert_eq!(fold(&part).unwrap(), part.to_value().unwrap());
      }
  }

  // crates/server/src/parts/mod.rs
  #[test]
  fn plain_lines_are_the_design_s() {
      assert_eq!(plain_line(&tool("Bash", "cargo test")), "Bash: cargo test");
      assert_eq!(plain_line(&tool("Bash", &"x".repeat(100))), format!("Bash: {}…", "x".repeat(80)));
      assert_eq!(plain_line(&tool("Read", "")), "Read");
      assert_eq!(plain_line(&tool("ToolSearch", "ToolSearch")), "ToolSearch");
      assert_eq!(plain_line(&thought_lasting(6_000)), "Thought for 6 s");
      assert_eq!(plain_line(&thought_lasting(300)), "Thought for 1 s");
      assert_eq!(plain_line(&todo_done(3, 7)), "To-do: 3 of 7 done");
      assert_eq!(plain_line(&Part::Plan(plan())), "Plan");
      assert_eq!(plain_line(&Part::Artifact(link())), "Artifact: report.md");
      assert_eq!(plain_line(&Part::Notice(notice())), "The branch is behind.");
  }

  #[test]
  fn closing_fails_a_running_tool_call_and_keeps_the_rest() {
      for status in [ToolStatus::Pending, ToolStatus::InProgress] {
          let Part::ToolCall(closed) = close(tool_with_status(status)) else { panic!() };
          assert_eq!((closed.status, closed.meta.ended_with_turn), (ToolStatus::Failed, true));
      }
      assert_eq!(close(tool_with_status(ToolStatus::Completed)), tool_with_status(ToolStatus::Completed));
      assert_eq!(close(Part::Todo(todo())), Part::Todo(todo()));
  }

  #[test]
  fn what_stays_open_while_a_turn_runs() {
      assert!(open_while_running(&tool_with_status(ToolStatus::Pending)));
      assert!(!open_while_running(&tool_with_status(ToolStatus::Completed)));
      assert!(open_while_running(&Part::Todo(todo())) && open_while_running(&Part::Artifact(link())));
      assert!(!open_while_running(&Part::Plan(plan())) && !open_while_running(&Part::Notice(notice())));
      assert!(!open_while_running(&thought_lasting(1)));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib parts::`. Expected: compile errors for `fold`, `plain_line`, `close`.

- [ ] **Step 3: Write `fold.rs` and the three functions** as under Interfaces. `fold` builds the folded part as a typed `Part` and writes it with `to_value`, so a folded form reads back with `Part::from_value`.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --lib parts::`. Expected: PASS.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): a part's folded form, plain line and close`.

---

### Task 4: The store keeps a message's part

**Files:**
- Create: `crates/server/migrations/0021_message_parts.sql`
- Modify: `crates/server/src/store/messages.rs` (`message_from_row`, `append_message`, `list_messages`, `list_messages_range`; new `NewMessage`, `OpenPart`, `insert_message`, `update_part`, `close_row`, `get_message`, `open_part_rows`, `agents_with_open_parts`, `newest_todo`)
- Modify: `crates/server/src/store/mod.rs` (re-export `NewMessage` and `OpenPart` beside the store's other row types; the test of a database from before `0021`)
- Test: `crates/server/src/store/messages.rs`, `crates/server/src/store/mod.rs`, `crates/server/tests/store_scaling.rs`

**Interfaces:**
- Consumes: Task 1's `PartKind`, `Part`; Task 3's `fold`, `FOLDED_MAX`.
- Produces (`smithagents_server::store`):
  ```rust
  pub struct NewMessage {
      pub id: MessageId,          // made by the caller before the part began
      pub role: Role,
      pub text: String,           // the plain line, or the text of a text row
      pub kind: PartKind,
      pub part: Option<String>,   // the whole part's JSON, bounded and masked; None for text
      pub open: bool,
  }
  /// An open row as closing reads it: its part decoded on its own, `None` when it does not decode.
  pub struct OpenPart { pub id: MessageId, pub kind: String, pub part: Option<Part> }
  impl Store {
      /// The next `seq` of the agent, inside `BEGIN IMMEDIATE`, as `append_message` does. The row
      /// returned carries the folded part.
      /// # Errors
      /// [`StoreError::Sqlx`] (a taken id included).
      pub async fn insert_message(&self, agent_id: AgentId, new: NewMessage) -> Result<ChatMessage, StoreError>;
      /// One statement: `text`, `part`, `open`, `rev = rev + 1`, `updated_at = now`. `seq` never changes.
      /// The row returned carries the folded part; `None` when the agent has no such row.
      /// # Errors
      /// [`StoreError::Sqlx`].
      pub async fn update_part(&self, agent_id: AgentId, id: MessageId, text: &str, part: &str, open: bool)
          -> Result<Option<ChatMessage>, StoreError>;
      /// Closes a row by SQL alone: `open = 0`, `rev = rev + 1`, `updated_at = now`; `text` and `part` as stored.
      /// For a row whose part does not decode. `None` when the agent has no such row.
      pub async fn close_row(&self, agent_id: AgentId, id: MessageId) -> Result<Option<ChatMessage>, StoreError>;
      /// One row with its whole part.
      pub async fn get_message(&self, agent_id: AgentId, seq: u64) -> Result<Option<ChatMessage>, StoreError>;
      /// The agent's rows with `open = 1`, in `seq` order, each part decoded on its own.
      pub async fn open_part_rows(&self, agent_id: AgentId) -> Result<Vec<OpenPart>, StoreError>;
      /// Every agent with a row where `open = 1`.
      pub async fn agents_with_open_parts(&self) -> Result<Vec<AgentId>, StoreError>;
      /// The agent's newest `todo` row whose part's `_meta.sessionId` is `session_id`, whole.
      pub async fn newest_todo(&self, agent_id: AgentId, session_id: &str) -> Result<Option<ChatMessage>, StoreError>;
  }
  ```
  (each with its `# Errors` section in the code). `append_message` keeps its signature: a `User` or `Assistant` row is stored with `kind = 'text'`, a `Tool` row with `kind` NULL (the legacy `Name: summary` rows that agy's and, until part 2, Claude Code's tool lines still make).

- [ ] **Step 1: Write the migration**, exactly:

  ```sql
  -- A message is one part of a reply: what kind of part, the part itself (JSON), whether it may
  -- still change, how many times it has changed, and when it last did.
  ALTER TABLE messages ADD COLUMN kind TEXT;
  ALTER TABLE messages ADD COLUMN part TEXT;
  ALTER TABLE messages ADD COLUMN open INTEGER NOT NULL DEFAULT 0;
  ALTER TABLE messages ADD COLUMN rev INTEGER NOT NULL DEFAULT 0;
  ALTER TABLE messages ADD COLUMN updated_at TEXT;
  CREATE INDEX messages_open ON messages (agent_id, seq) WHERE open = 1;
  CREATE INDEX messages_todo ON messages (agent_id, seq) WHERE kind = 'todo';
  ```

- [ ] **Step 2: Write the failing tests** in `crates/server/src/store/messages.rs`:

  ```rust
  #[tokio::test]
  async fn a_part_row_is_stored_under_its_id_and_read_whole_and_folded() {
      // a tool call whose whole JSON is 40,000 bytes
      let id = MessageId::new();
      let row = store.insert_message(agent, NewMessage { id, role: Role::Tool, text: "Bash: cargo test".into(),
          kind: PartKind::ToolCall, part: Some(whole.clone()), open: true }).await.unwrap();
      assert_eq!((row.id, row.seq, row.rev, row.open, row.kind), (id, 2, 0, true, Some(PartKind::ToolCall)));
      assert_eq!(row.part.as_ref().unwrap()["_meta"]["more"], json!(true));
      let listed = store.list_messages(agent, 0, 100).await.unwrap();
      assert_eq!(listed[1].part, row.part, "a list carries the folded form");
      let read = store.get_message(agent, 2).await.unwrap().unwrap();
      assert_eq!(read.part.unwrap(), serde_json::from_str::<Value>(&whole).unwrap(), "the route's read is whole");
  }

  #[tokio::test]
  async fn a_change_raises_rev_by_one_and_keeps_its_seq() {
      // insert (rev 0), update twice with new plain lines and parts
      let first = store.update_part(agent, id, "To-do: 1 of 2 done", &todo_json(1, 2), true).await.unwrap().unwrap();
      let second = store.update_part(agent, id, "To-do: 2 of 2 done", &todo_json(2, 2), false).await.unwrap().unwrap();
      assert_eq!((first.rev, second.rev), (1, 2));
      assert_eq!((first.seq, second.seq), (row.seq, row.seq));
      assert_eq!((second.text.as_str(), second.open), ("To-do: 2 of 2 done", false));
      assert!(second.updated_at.is_some());
      assert_eq!(store.update_part(agent, MessageId::new(), "x", "{}", false).await.unwrap(), None);
      assert_eq!(store.update_part(other_agent, id, "x", "{}", false).await.unwrap(), None);
  }

  #[tokio::test]
  async fn text_rows_are_text_and_legacy_tool_rows_have_no_kind() {
      let user = store.append_message(agent, Role::User, "hi").await.unwrap();
      let tool = store.append_message(agent, Role::Tool, "Bash: ls").await.unwrap();
      assert_eq!((user.kind, tool.kind), (Some(PartKind::Text), None));
      let listed = store.list_messages(agent, 0, 10).await.unwrap();
      assert_eq!(listed.iter().map(|m| m.kind).collect::<Vec<_>>(), [Some(PartKind::Text), None]);
  }

  #[tokio::test]
  async fn open_rows_are_read_by_agent_in_seq_order() {
      // agent A: open tool call (seq 1), closed tool call (2), open to-do (3); agent B: open artifact
      assert_eq!(seqs(store.open_part_rows(a).await.unwrap()), [1, 3]);
      let mut agents = store.agents_with_open_parts().await.unwrap();
      agents.sort();
      assert_eq!(agents, sorted([a, b]));
  }

  #[tokio::test]
  async fn the_newest_to_do_of_a_session_is_read() {
      // to-do rows: session s1 (seq 2), s2 (seq 4), s1 again (seq 6)
      assert_eq!(store.newest_todo(agent, "s1").await.unwrap().unwrap().seq, 6);
      assert_eq!(store.newest_todo(agent, "s2").await.unwrap().unwrap().seq, 4);
      assert_eq!(store.newest_todo(agent, "s3").await.unwrap(), None);
  }

  #[tokio::test]
  async fn a_part_that_does_not_read_is_served_as_its_line_and_kept() {
      let (log, _capturing) = Log::capture();
      // after a user row (seq 1), written by raw SQL as a newer build could: a tool_call row whose part is {"title":"s3cr3t-text"}
      // (seq 2, open), a "widget" row (a kind this build lacks, seq 3), and a good tool call (seq 4)
      let listed = store.list_messages(agent, 0, 10).await.unwrap();
      assert_eq!(listed.iter().map(|m| (m.seq, m.kind, m.part.is_some())).collect::<Vec<_>>(),
                 [(1, Some(PartKind::Text), false), (2, None, false), (3, None, false), (4, Some(PartKind::ToolCall), true)]);
      assert_eq!(listed[1].text, "Bash: ls", "its plain line");
      assert_eq!(store.get_message(agent, 2).await.unwrap().unwrap().part, None);
      let open = store.open_part_rows(agent).await.unwrap();
      assert_eq!(open.iter().map(|o| (o.kind.as_str(), o.part.is_some())).collect::<Vec<_>>(), [("tool_call", false)]);
      let closed = store.close_row(agent, open[0].id).await.unwrap().unwrap();
      assert_eq!((closed.open, closed.rev), (false, 1));
      assert_eq!(raw_part(&store, 2).await, r#"{"title":"s3cr3t-text"}"#, "never written over");
      assert!(log.lines("s3cr3t").is_empty());
      assert!(!log.lines("kind=tool_call count=1").is_empty() && !log.lines("kind=widget count=1").is_empty());
  }
  ```
  In `crates/server/src/store/mod.rs`, in the style of `a_database_from_before_0019_reads_its_agents_unsandboxed_and_loses_nothing`:
  ```rust
  #[tokio::test]
  async fn a_database_from_before_0021_reads_its_messages_and_loses_nothing() {
      // every migration below 21; a repository, an agent, and a user, an assistant and a tool row
      // inserted as the build before wrote them (id, agent_id, seq, role, text, created_at)
      let messages = store.list_messages(agent.id, 0, 10).await.unwrap();
      assert_eq!(texts(&messages), [(Role::User, "hi"), (Role::Assistant, "hello"), (Role::Tool, "Bash: ls")]);
      assert!(messages.iter().all(|m| (m.kind, &m.part, m.open, m.rev, m.updated_at) == (None, &None, false, 0, None)));
  }
  ```
  In `crates/server/tests/store_scaling.rs`, beside the other `assert_uses_index` calls, with the store's own SQL:
  ```rust
  assert_uses_index(&explain(&mut conn, "SELECT id, agent_id, seq, role, text, created_at, kind, part, open, rev, updated_at FROM messages WHERE agent_id = 'a' AND open = 1 ORDER BY seq").await,
      "messages", "messages_open", "open_part_rows");
  assert_uses_index(&explain(&mut conn, "SELECT DISTINCT agent_id FROM messages WHERE open = 1").await,
      "messages", "messages_open", "agents_with_open_parts");
  assert_uses_index(&explain(&mut conn, "SELECT id, agent_id, seq, role, text, created_at, kind, part, open, rev, updated_at FROM messages WHERE agent_id = 'a' AND kind = 'todo' AND json_extract(part, '$._meta.sessionId') = 's1' ORDER BY seq DESC LIMIT 1").await,
      "messages", "messages_todo", "newest_todo");
  ```

- [ ] **Step 3: Run them and see them fail** — `cargo test -p smithagents-server --lib store::` and `cargo test -p smithagents-server --test store_scaling`. Expected: compile errors, then the index asserts.

- [ ] **Step 4: Write the store's functions.** Every read names its columns (`id, agent_id, seq, role, text, created_at, kind, part, open, rev, updated_at`), never `*`. `message_from_row` takes whether the row is read whole or folded. Every part is decoded (`Part::from_value`) as it is read; read folded, a part whose JSON is over `FOLDED_MAX` bytes is given as `fold`'s value, and any other as stored. A row whose `kind` is not a word this build knows, or whose part does not decode, is given with `kind` and `part` `None` and its stored `text`, `open`, `rev` and `updated_at` (decision 3); each read counts them by their kind word and logs, at warn, `tracing::warn!(kind = %word, count, "stored parts that do not read were served as their lines")`, the word cut to 32 characters, never the JSON or serde's message. `open_part_rows` reads `id`, `kind` and `part` raw and decodes each row apart, so one row never fails the rest. `update_part` is one `UPDATE … WHERE agent_id = ? AND id = ? RETURNING <the columns>`. The terms `open = 1` and `kind = 'todo'` are written into the SQL, never bound, so SQLite can use the partial indexes. If SQLite picks the `UNIQUE (agent_id, seq)` autoindex for `open_part_rows` (the same columns), the `store_scaling` assert for it accepts either that index or `messages_open`; the other two stay as written.

- [ ] **Step 5: Run the tests** — `cargo test -p smithagents-server --lib store::` and `cargo test -p smithagents-server --test store_scaling`. Expected: PASS, with `messages_after_a_seq_no_message_can_have_are_none`, `message_seq_is_monotonic_per_agent`, `concurrent_appends_get_unique_seqs` and `list_messages_range_filters_seq_and_roles` unchanged.

- [ ] **Step 6: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 7: Commit** — `feat(server): the store keeps a message's part, its revision and whether it is open`.

---

### Task 5: Masking a part

**Files:**
- Create: `crates/server/src/secrets/mask/parts.rs` (a child of `mask.rs`, so it reads the `Masker`'s private line rule)
- Modify: `crates/server/src/secrets/mask.rs` (`mod parts;`; its tests' `env_of` becomes `pub(super)` for the child's tests)
- Test: `crates/server/src/secrets/mask/parts.rs`

**Interfaces:**
- Consumes: Task 1's types; the existing `Masker::mask`, `Masker::mask_json`, `MIN_MASKED_BYTES` and the multi-line rule (`Masker::line_at` over `multiline_lines`).
- Produces (`impl Masker`, `pub(crate)`):
  ```rust
  pub(crate) fn mask_part(&self, part: &mut Part);
  pub(crate) fn mask_tool_call(&self, call: &mut ToolCall);
  pub(crate) fn mask_plan(&self, plan: &mut PlanPart);
  pub(crate) fn mask_entries(&self, entries: &mut [PlanEntry]);
  pub(crate) fn mask_link(&self, link: &mut ResourceLink);
  pub(crate) fn mask_lines(&self, text: &str) -> String;
  pub(crate) fn mask_patch(&self, patch: &str) -> String;
  ```
  What each masks (with `mask` unless said):
  - a tool call: `title`; `rawInput` and `rawOutput` with `mask_json`; each text content item; each `Diff`'s `path`, and its `oldText` and `newText` with `mask_lines`; each location's `path`; `_meta.tool`; each `FilePatch`'s `path`, and its `patch` with `mask_patch`. `toolCallId` is the program's own and is left, as a session id is.
  - a thought: `text`. A plan: `content` and `path`. To-do entries: `content` and `_meta.activeForm` (`taskId` and `sessionId` left). A link: `uri`, `name`, `title`, `_meta.relativePath`. A notice: `title`.
  - `mask_lines`: each line (to and with its `\n`) masked on its own, and a line that is a whole line, of `MIN_MASKED_BYTES` or more, of a value of several lines, replaced by that value's mark, as a failure's stderr tail is read. The text keeps its number of lines.
  - `mask_patch`: the lines before the first `@@` are headers: each keeps its first four characters (`--- `, `+++ `) and the rest (a path) is masked. A line beginning `@@` keeps everything through its second `@@`, and what follows is masked. Every other line keeps its first character (` `, `+`, `-` or `\`) and the rest is masked as a line of `mask_lines`. The patch keeps its lines and its hunk counts.
  - With an empty `Masker` each is a no-op.

- [ ] **Step 1: Write the failing tests** in `crates/server/src/secrets/mask/parts.rs`, with `env_of(&[("API_KEY", "s3cr3t-value-99"), ("PEM", "BEGIN-KEY-LINE-ONE\nSECOND-KEY-LINE-TWO")])`:

  ```rust
  #[test]
  fn every_string_of_a_tool_call_is_masked() {
      // "s3cr3t-value-99" in the title, rawInput.command, rawOutput.stdout and a nested array,
      // a text item, a location's path, a Diff's path and texts, a FilePatch's path and patch,
      // and _meta.tool; toolCallId "toolu_s3cr3t-value-99"
      let mut call = call_holding("s3cr3t-value-99");
      masker.mask_tool_call(&mut call);
      let json = serde_json::to_string(&call).unwrap();
      let left = json.matches("s3cr3t-value-99").count();
      assert_eq!(left, 1, "only the program's own id is left, found {left}");
      assert!(json.contains("[API_KEY]"));
  }

  #[test]
  fn a_patch_is_masked_line_by_line_and_keeps_its_counts() {
      let patch = "--- /work/s3cr3t-value-99.rs\n+++ /work/s3cr3t-value-99.rs\n@@ -1,2 +1,2 @@ fn s3cr3t-value-99()\n let a = 1;\n-let key = \"old\";\n+let key = \"s3cr3t-value-99\";\n";
      assert_eq!(masker.mask_patch(patch),
          "--- /work/[API_KEY].rs\n+++ /work/[API_KEY].rs\n@@ -1,2 +1,2 @@ fn [API_KEY]()\n let a = 1;\n-let key = \"old\";\n+let key = \"[API_KEY]\";\n");
  }

  #[test]
  fn a_value_of_several_lines_is_masked_on_each_of_its_lines() {
      let patch = "--- /work/k.pem\n+++ /work/k.pem\n@@ -0,0 +1,3 @@\n+BEGIN-KEY-LINE-ONE\n+SECOND-KEY-LINE-TWO\n+end\n";
      assert_eq!(masker.mask_patch(patch),
          "--- /work/k.pem\n+++ /work/k.pem\n@@ -0,0 +1,3 @@\n+[PEM]\n+[PEM]\n+end\n");
  }

  #[test]
  fn diff_texts_keep_their_line_count_when_masked() {
      let text = "a\nBEGIN-KEY-LINE-ONE\nSECOND-KEY-LINE-TWO\nkey = s3cr3t-value-99\nz\n";
      let masked = masker.mask_lines(text);
      assert_eq!(masked, "a\n[PEM]\n[PEM]\nkey = [API_KEY]\nz\n");
      assert_eq!(masked.lines().count(), text.lines().count());
  }

  #[test]
  fn a_plan_a_to_do_a_link_a_thought_and_a_notice_are_masked() {
      for mut part in parts_holding("s3cr3t-value-99") {   // one of each kind
          masker.mask_part(&mut part);
          let json = part.to_value().unwrap().to_string();
          assert!(!json.contains("s3cr3t-value-99"), "a {} part kept the value", part.kind().as_str());
      }
  }

  #[test]
  fn an_empty_masker_changes_nothing() {
      let empty = Masker::new(&AgentEnv::new(vec![]));
      let mut call = call_holding("s3cr3t-value-99");
      empty.mask_tool_call(&mut call);
      assert_eq!(call, call_holding("s3cr3t-value-99"));
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib secrets::mask::parts`. Expected: compile errors for the missing methods.

- [ ] **Step 3: Write the methods** as under Interfaces. `mask_lines` and `mask_patch` reuse the line rule the stderr tail uses (`line_at` and `multiline_lines`); they never call `mask` on more than one line at once.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --lib secrets::`. Expected: PASS, the existing masking tests unchanged.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): masking a part, its patch and texts line by line`.

---

### Task 6: A turn's parts become rows

A harness can report parts; the turn masks them, and the service stores each as a `tool` row with its plain line and publishes it. Every end of the turn closes the rows it left open. Nothing on the stream changes yet.

**Files:**
- Modify: `crates/server/src/harness/mod.rs` (`HarnessEvent::Part`, `PartEvent`, `TodoChange`)
- Modify: `crates/server/src/secrets/mask.rs` (`TurnMasking::take`'s new arm; the held text knows which stream it is)
- Modify: `crates/server/src/program_hold.rs` (`RunWatch::see`)
- Create: `crates/server/src/service/parts.rs` (`TurnParts`, `AgentService::take_part`, `write_part`, `store_thought`, `end_turn_parts`, `close_open_rows`)
- Modify: `crates/server/src/service/mod.rs` (`mod parts;`; `Reply` keeps its text's id; `Pushed`, `ReplyText`), `crates/server/src/service/turn.rs` (`run_turn` makes the turn's `TurnParts` and calls `end_turn_parts`; `drive_turn` takes it, gains the `Part` arm and stores a running thought before each failure; `save_reply` and `record_failure` store a reply under its id)
- Create: `crates/server/src/service/tests/parts.rs`; Modify: `crates/server/src/service/tests.rs` (`mod parts;`)
- Test: `crates/server/src/secrets/mask.rs`, `crates/server/src/program_hold.rs`, `crates/server/src/service/tests/parts.rs`

**Interfaces:**
- Consumes: Task 1's types; Task 2's `bound`; Task 3's `plain_line`, `open_while_running`, `close`; Task 4's `NewMessage`, `insert_message`, `update_part`, `newest_todo`, `open_part_rows`; Task 5's `Masker` methods.
- Produces (`smithagents_server::harness`):
  ```rust
  pub enum HarnessEvent { /* as before */ Part(PartEvent) }

  #[derive(Clone, PartialEq)]          // Debug by hand: the variant and ids only, never text
  pub enum PartEvent {
      ThoughtStarted,
      ThoughtText { text: String },
      ThinkingTokens { estimated: u64 },
      ThoughtEnded { duration_ms: Option<u64> },   // the program's own measure, when it gives one
      ToolCall(Box<ToolCall>),                     // the whole call, each time it changes
      Todo(TodoChange),
      Plan(Box<PlanPart>),                         // each plan write of the turn
      Artifact(Box<ResourceLink>),                 // each write of an artifact's path in the turn
  }
  #[derive(Clone, PartialEq)]          // Debug by hand
  pub enum TodoChange {
      Added { task_id: String, content: String, active_form: Option<String> },
      Status { task_id: String, status: EntryStatus },
      Replaced(Vec<PlanEntry>),
      Resync(Vec<PlanEntry>),        // the program's whole list, keyed by `_meta.taskId`
  }
  ```
- Produces (`crate::service`, `pub(super)`):
  ```rust
  pub(super) struct ReplyText { pub(super) id: MessageId, pub(super) text: String }
  pub(super) struct Pushed { pub(super) id: MessageId, pub(super) text: String }   // decision 25
  impl Reply {
      /// The text part's id and what was appended, the blank line before a new block included; None for "".
      pub(super) fn push(&mut self, text: &str) -> Option<Pushed>;
      pub(super) fn take(&mut self) -> Option<ReplyText>;             // the id goes with the text
  }
  pub(super) struct TurnParts { /* the running thought; rows by toolCallId; the to-do row and list; the plan row; artifact rows by uri */ }
  impl TurnParts {
      pub(super) fn new() -> TurnParts;
      pub(super) fn set_session(&mut self, session: Option<String>);
  }
  impl AgentService {
      /// # Errors
      /// A store error.
      pub(super) async fn take_part(&self, agent: AgentId, parts: &mut TurnParts, reply: &mut Reply, event: PartEvent)
          -> Result<(), ServiceError>;
      /// Bounds `part`, then inserts it (`row` None, a new id) or changes that row, and publishes
      /// `MessageAppended` or `MessageUpdated` with the row returned. `Ok(None)`: the bound refused it.
      pub(super) async fn write_part(&self, agent: AgentId, row: Option<MessageId>, part: Part)
          -> Result<Option<ChatMessage>, ServiceError>;
      /// Stores the running thought, if any, as it stands.
      pub(super) async fn store_thought(&self, agent: AgentId, parts: &mut TurnParts) -> Result<(), ServiceError>;
      pub(super) async fn record_failure(&self, id: AgentId, partial: Option<ReplyText>, reason: &str)
          -> Result<TurnEnd, ServiceError>;
      /// Stores a running thought, then closes the agent's open rows.
      /// Never fails: an error is logged by its class, masked for the log.
      pub(super) async fn end_turn_parts(&self, agent: AgentId, parts: &mut TurnParts, masker: &Masker);
      /// Each open row: decoded, `close`, its plain line again, `open = false`, `rev + 1` (`update_part`,
      /// never `write_part`: a stored part is never bounded again, decision 285);
      /// not decoded, `close_row` (SQL alone). `MessageUpdated` published for each. Logs the rows that did
      /// not decode by kind and count only.
      pub(super) async fn close_open_rows(&self, agent: AgentId) -> Result<usize, ServiceError>;
      /// Stores a running thought, then the failure line, as today otherwise (decision 6).
      pub(super) async fn abort_turn(&self, id: AgentId, parts: &mut TurnParts, cause: &str, logged: &str,
          masker: &Masker) -> TurnEnd;
  }
  ```
  `drive_turn` gains the parameter `parts: &mut TurnParts`; `run_turn` makes it with `TurnParts::new()` and lends it.

  `run_turn` calls `end_turn_parts` right after the turn's outcome is known (after `abort_turn`, when it ran) and before the sandbox's after-steps. `drive_turn` stores a running thought (`store_thought`) before each `record_failure` it makes (the `Failed` arm, an error completion, the stream's end and the two shutdown arms), and `abort_turn` (a store error or a panic) stores it before its failure line, so the thought always keeps its place before the failure line (decision 6). `run_turn` makes `TurnParts` before the `catch_unwind` and lends it to `drive_turn`, then to `abort_turn` and `end_turn_parts`; the setup and the calls add only a few lines to `run_turn` (about 77 lines today), which stays under the line limit.

**What a part event does** (`take_part`):
- Before a `ThoughtStarted`, `ToolCall`, `Todo`, `Plan` or `Artifact`, a running thought is stored (`store_thought`). Before a thought begins (a `ThoughtStarted`, or a `ThoughtText` with none running) and before a `ToolCall`, `Todo`, `Plan` or `Artifact`, the pending reply is saved (`save_reply`), so the text before it keeps its place in `seq` order. `drive_turn`'s `AssistantText` arm also stores a running thought before it pushes.
- `ThoughtStarted` (and a `ThoughtText` with no thought running): a thought begins, its `MessageId` made now and its start time read from `tokio::time::Instant::now()`.
- `ThoughtText`: appended to the thought's text. `ThinkingTokens`: kept as the thought's count; with no thought running, nothing.
- `ThoughtEnded`: the thought is stored: `Thought { text: Some(text), duration_ms: the event's or the clock's, estimated_tokens: the last count, meta: more false }`, one insert, never open. With no thought running, it stores nothing and publishes nothing.
- `ToolCall`: the row kept for its `toolCallId` is changed, or a row is inserted and kept.
- `Todo`: the turn's to-do list. At its first change in the turn, the list starts from the newest `todo` row of the same session (`newest_todo`; empty with no session or none found); the row is inserted at that change and changed after. `Added` puts or replaces the entry with that `taskId` (`content`, `status: pending`, `priority: medium`, `_meta.activeForm`, `_meta.taskId`); `Status` sets an entry's status; `Replaced` replaces the entries; `Resync` replaces them by task id, each entry taking `_meta.activeForm` and `priority` from the current list's entry with the same `taskId` (decision 23). A change that leaves the list as it was writes nothing: no row is started and `rev` does not rise (a `Status` of a `taskId` the list does not hold, a `Resync` of the same list). `_meta.sessionId` is the session; `_meta.counts` are counted again.
- `Plan`: the turn's plan row is inserted at the first, and changed by each later one (one plan per turn).
- `Artifact`: the row kept for its `uri` is changed (a later write: its size), or one is inserted.
- Every write of a part made in this turn: `bound` (a stored part read back is never bounded again, decision 285: the closes use `update_part` alone; the one exception is the to-do list started from `newest_todo`, whose bound is stable under a second run); then the row's `text` is `plain_line`, its `open` is `open_while_running` (a plan and a thought: false), its role `Tool`, and the part's JSON (`Part::to_value`) goes to `insert_message` or `update_part`. A write the bound refuses stores nothing. Each write logs at `debug` only `part stored kind={kind} status={status or -} bytes={whole JSON length}`.
- `save_reply` inserts the reply under its `ReplyText::id` (`kind: Text`, role `Assistant`); `record_failure` stores the partial text the same way, then the failure line with `append_message` as today. The result text used when nothing streamed is appended with a new id, as today.
- `drive_turn` reads the agent's `harness_session_id` into `parts.set_session` before the turn's request, and again at each `SessionStarted`.

**Masking** (`TurnMasking::take`'s arm for `HarnessEvent::Part(event)`): `ThoughtText` is a text stream of its own, held and masked as assistant text is (the held text knows whether it is the reply's or the thought's, and `put_text` and the `emit_*` functions give out `AssistantText` or `Part(PartEvent::ThoughtText)` by it). Text of one stream arriving while the other's is held first gives out all that is held. `ThinkingTokens` is beside the text. `ThoughtStarted` and `ThoughtEnded` end the text. `ToolCall`, `Plan`, `Artifact` and `Todo` are masked whole (`mask_tool_call`, `mask_plan`, `mask_link`; a `Todo`'s `content`, `active_form` and replaced entries with `mask` and `mask_entries`) and end the text. `RunWatch::see` treats every `Part` event as the program having begun, as `ToolUse` is.

- [ ] **Step 1: Write the failing tests.** In `crates/server/src/secrets/mask.rs`'s tests, through `masked_events`:

  ```rust
  #[test]
  fn a_value_split_across_two_thought_deltas_is_masked() {
      let out = masked(vec![thought_start(), thought_text("key ghx-123"), thought_text("45-5ecret ok"), thought_end()]);
      assert_eq!(thought_texts(&out), "key [GH_TOKEN] ok");
      assert!(out.iter().all(|e| !format!("{e:?}").contains("5ecret")));
  }

  #[test]
  fn thought_text_and_reply_text_are_held_apart() {
      // "a " goes out at once; "ghx-12" may start a value and is held, and the thought's start
      // gives it out as the reply's text, before itself
      let out = masked(vec![text("a ghx-12"), thought_start(), thought_text("b")]);
      assert_eq!(out, [text("a "), text("ghx-12"), thought_start(), thought_text("b")]);
  }

  #[test]
  fn a_tool_call_is_masked_whole_and_ends_the_text() {
      let out = masked(vec![text("before "), part_tool_call_holding("ghx-12345-5ecret")]);
      assert_eq!(out[0], text("before "));
      assert!(!format!("{:?}", tool_call_json(&out[1])).contains("5ecret"));
  }
  ```
  In `crates/server/src/program_hold.rs`'s tests: `a_turn_whose_only_events_are_parts_began`, a `RunWatch` that saw only `Part(ToolCall(…))` and a `Failed` reads as began, as one that saw `ToolUse` does.

  In `crates/server/src/service/tests/parts.rs` (with the `fixture` and `until_turn_ends` of `service/tests.rs`; `part(PartEvent)` wraps an event; `call(id, status)` is a `Bash` call titled `cargo test`):
  ```rust
  #[tokio::test]
  async fn a_turn_s_parts_are_tool_rows_with_plain_lines_in_order() {
      let fx = fixture(vec![vec![
          session("s1"), text("Let me look."),
          part(PartEvent::ThoughtStarted), part(PartEvent::ThoughtText { text: "Why".into() }),
          part(PartEvent::ThinkingTokens { estimated: 240 }), part(PartEvent::ThoughtEnded { duration_ms: Some(6_000) }),
          part(tool(call("toolu_1", ToolStatus::Pending))), part(tool(call("toolu_1", ToolStatus::InProgress))),
          part(tool(call("toolu_1", ToolStatus::Completed))),
          part(PartEvent::Todo(added("1", "Write the test"))), part(PartEvent::Plan(Box::new(plan("# Plan\n")))),
          part(PartEvent::Artifact(Box::new(link("report.md", 12)))),
          text("Done."), completed("s1", None),
      ]]).await;
      // send "hi", wait for the turn's end
      assert_eq!(fx.messages(agent.id).await, [
          (Role::User, "hi".into()), (Role::Assistant, "Let me look.".into()),
          (Role::Tool, "Thought for 6 s".into()), (Role::Tool, "Bash: cargo test".into()),
          (Role::Tool, "To-do: 0 of 1 done".into()), (Role::Tool, "Plan".into()),
          (Role::Tool, "Artifact: report.md".into()), (Role::Assistant, "Done.".into()),
      ]);
      let kinds: Vec<_> = rows(&fx, agent.id).await.iter().map(|m| m.kind).collect();
      assert_eq!(kinds, [Some(Text), Some(Text), Some(Thought), Some(ToolCall), Some(Todo), Some(Plan), Some(Artifact), Some(Text)]);
      let thought = whole_part(&fx, agent.id, 3).await;
      assert_eq!(thought, json!({"text": "Why", "durationMs": 6000, "estimatedTokens": 240, "_meta": {"more": false}}));
  }

  #[tokio::test]
  async fn each_change_of_a_row_is_published_with_rev_one_higher() {
      // the tool call of the test above: its MessageAppended (rev 0), then each MessageUpdated
      let revs = revs_published_for(&events, tool_row_id);
      assert_eq!(revs, (0..revs.len() as u64).collect::<Vec<_>>());
      assert_eq!(last_status(&events, tool_row_id), "completed");
  }

  #[tokio::test]
  async fn a_thought_end_with_no_thought_running_stores_nothing() {
      // ThoughtStarted, ThoughtText "Why", ThoughtEnded { duration_ms: Some(2_000) }, then ThoughtEnded again
      // (as a second block stop of the same index would give), a text and the completion
      assert_eq!(rows_of_kind(&fx, agent.id, PartKind::Thought).await.len(), 1);
      assert_eq!(texts_after_user, [(Role::Tool, "Thought for 2 s"), (Role::Assistant, "Done.")]);
  }

  #[tokio::test]
  async fn a_thought_with_no_text_keeps_its_count() {
      // ThoughtStarted, ThinkingTokens 120, ThinkingTokens 240, ThoughtEnded { duration_ms: Some(4_000) }
      assert_eq!(thought, json!({"text": "", "durationMs": 4000, "estimatedTokens": 240, "_meta": {"more": false}}));
  }

  #[tokio::test]
  async fn parts_are_absent_from_polish_s_seed_and_the_intents_reads() {
      // after the turn of the first test
      let seed = crate::polish::seed_from_transcript(&rows, None, None, crate::polish::MAX_SEED_BYTES).unwrap();
      assert_eq!(seed, "User: hi\n\nAssistant: Let me look.\n\nAssistant: Done.");
      let read = fx.store.list_messages_range(agent.id, None, None, Some(&[Role::User, Role::Assistant]), None).await.unwrap();
      assert!(read.iter().all(|m| m.kind == Some(PartKind::Text)));
  }

  #[tokio::test]
  async fn a_to_do_row_starts_from_the_same_session_s_newest_list() {
      // turn 1 (session s1): Added 1, Added 2, Status 1 completed. turn 2 (s1): Added 3.
      // turn 3 (session s2): Added 1.
      assert_eq!(todo_rows_texts, ["To-do: 1 of 2 done", "To-do: 1 of 3 done", "To-do: 0 of 1 done"]);
      assert_eq!(entries_of(second_row), ["one", "two", "three"]);
      assert_eq!(first_row_rev_after_turn_2, first_row_rev_after_turn_1, "a later turn never changes an earlier row");
  }

  #[tokio::test]
  async fn a_to_do_change_of_a_task_it_does_not_hold_changes_nothing_and_a_replace_replaces() {
      // a turn whose only to-do change is Status of "9": no to-do row at all;
      // then a turn with Added 1 (inserted, rev 0), Status "9" (writes nothing), Replaced([a, b]) (rev 1),
      // and the turn's end, which closes it (rev 2): entries a, b at rev 2
  }

  #[tokio::test]
  async fn a_resync_keeps_each_entry_s_active_form_and_writes_nothing_when_nothing_changed() {
      // turn 1 (s1): Added {1, "one", Some("Doing one")}, Added {2, "two", Some("Doing two")}
      // turn 2 (s1): Resync([1 completed, 2 pending]) with no activeForm and priority medium,
      //              then Resync of the same list again
      let rows = todo_rows(&fx, agent.id).await;
      assert_eq!(rows.len(), 2);
      assert_eq!(rows[1].rev, 1, "inserted at the first resync, closed at the turn's end; the second wrote nothing");
      assert_eq!(active_forms(&rows[1]), [Some("Doing one"), Some("Doing two")]);
      assert_eq!(rows[1].text, "To-do: 1 of 2 done");
      // turn 3 (s1): Resync of the list turn 2 left: no row at all
      assert_eq!(todo_rows(&fx, agent.id).await.len(), 2);
  }

  #[tokio::test]
  async fn a_second_plan_in_a_turn_changes_the_first_row() {
      // two Plan events: one plan row, its content the second's, rev 1
  }

  #[tokio::test]
  async fn a_later_write_of_an_artifact_changes_its_size_and_one_past_its_bound_is_not_kept() {
      // Artifact report.md size 12, then size 40: one row, size 40, rev 1 at the change and rev 2 once the
      // turn's end closes it;
      // an artifact whose name is 1,025 bytes: no row
  }

  #[tokio::test]
  async fn the_log_holds_no_part_text() {
      let (log, _capturing) = Log::capture();
      // the first test's turn, every string in it "s3cr3t-…", one write refused by the bound
      assert!(log.lines("s3cr3t").is_empty());
  }

  #[tokio::test]
  async fn every_end_of_a_turn_closes_its_open_rows() {
      // the same opening each time: a tool call `pending`, a to-do Added, an artifact; then the end
      for end in [vec![completed("s1", None)], vec![failed("boom")], vec![/* the stream just ends */]] {
          // a fresh fixture and agent per end; send, wait for the turn's end
          let call = part_of(&rows, PartKind::ToolCall);
          assert_eq!((call["status"].clone(), call["_meta"]["endedWithTurn"].clone()), (json!("failed"), json!(true)));
          assert!(rows.iter().all(|m| !m.open));
          assert_eq!(part_of(&rows, PartKind::Todo)["entries"][0]["content"], json!("Write the test"));
          // each row's last event is a MessageUpdated whose rev is one above the one before
      }
  }

  #[tokio::test]
  async fn a_shutdown_closes_the_turn_s_open_rows() {
      // FakeHarness::with_delay(200 ms): a tool call `pending`, then ten texts; on its MessageAppended,
      // the daemon's task scope is cancelled (`tasks.cancel()`, as crates/server/tests/api.rs does)
      assert_eq!(tool_status_after_end, "failed");
      assert!(rows.iter().all(|m| !m.open));
  }

  #[tokio::test]
  async fn a_thought_cut_off_by_a_failure_is_kept() {
      // ThoughtStarted, ThoughtText "Half a th", ThinkingTokens 90, then failed("boom")
      assert_eq!(texts, [(Role::User, "hi"), (Role::Tool, "Thought for 1 s"),
                         (Role::Assistant, "Agent process failed: boom")]);
      assert_eq!(thought_part["text"], json!("Half a th"));
      assert_eq!(thought_part["estimatedTokens"], json!(90));
  }

  #[tokio::test]
  async fn a_panic_stores_the_running_thought_before_the_failure_line() {
      // a harness that streams ThoughtStarted, ThoughtText "Half", then panics (as PanickingHarness
      // does, after two events)
      assert_eq!(texts, [(Role::User, "hi"), (Role::Tool, "Thought for 1 s"), (Role::Assistant, failure_line)]);
      assert!(rows.iter().all(|m| !m.open));
  }

  #[tokio::test]
  async fn a_row_that_does_not_read_is_closed_by_sql_and_the_rest_are_closed_too() {
      // an open row whose part is {"nonsense":1}, inserted by raw SQL for the agent, then a turn with an
      // open tool call that ends: both rows closed, the good one `failed` with `endedWithTurn`,
      // the other's part as stored, and the log names `kind=tool_call count=1` and no JSON
  }

  #[tokio::test]
  async fn rows_are_closed_before_the_end_state_is_published() {
      let events = until_turn_ends(&mut rx, agent.id).await;
      let closed = events.iter().position(|e| matches!(e, EventKind::MessageUpdated(m) if !m.open && m.kind == Some(PartKind::ToolCall)));
      let done = events.iter().position(|e| matches!(e, EventKind::AgentUpdated(a) if a.state == AgentState::Done));
      assert!(closed.unwrap() < done.unwrap());
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib`. Expected: compile errors for `PartEvent` and `TurnParts`.

- [ ] **Step 3: Add the event**, its hand-written `Debug`s, and the masking arm, as above.

- [ ] **Step 4: Add `ReplyText`, `TurnParts`, the service functions and the closing**, and wire `drive_turn` and `run_turn`. `take_part` dispatches to one small function per event, each under the line limit.

- [ ] **Step 5: Run the tests** — `cargo test -p smithagents-server --lib` and `cargo test -p smithagents-server --test api`. Expected: PASS; every existing turn test unchanged, since `FakeHarness` scripts without `Part` events store what they stored before.

- [ ] **Step 6: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 7: Commit** — `feat(server): a turn's parts are stored as tool rows and close at its end`.

---

### Task 7: A part that changes often waits, and the daemon's start closes what was left open

**Files:**
- Modify: `crates/server/src/service/parts.rs` (held writes per row; `TurnParts::next_due`; `AgentService::flush_due`; `end_turn_parts` writes the held changes first)
- Modify: `crates/server/src/service/turn.rs` (`drive_turn`'s two `select!`s gain the timer arm)
- Modify: `crates/server/src/parts/mod.rs` (`UPDATE_EVERY`, `close_all_open`)
- Modify: `crates/smithagentsd/src/main.rs` (`run` calls `close_all_open` after `mark_stale_running_agents_dead`)
- Test: `crates/server/src/service/parts.rs`, `crates/server/src/service/tests/parts.rs`, `crates/smithagentsd/tests/daemon_process.rs`

**Interfaces:**
- Consumes: Task 3's `close`, `plain_line`; Task 4's `open_part_rows`, `agents_with_open_parts`, `update_part`, `close_row`; Task 6's `TurnParts`, `write_part`, `end_turn_parts`.
- Produces:
  ```rust
  // smithagents_server::parts
  pub const UPDATE_EVERY: std::time::Duration = std::time::Duration::from_millis(500);
  /// Closes every row left open (at the daemon's start: no turn runs): one that decodes by `close` and
  /// `update_part` (never bounded again, decision 285),
  /// one that does not by `Store::close_row`. Returns (closed, closed without decoding).
  /// # Errors
  /// A store error only.
  pub async fn close_all_open(store: &Store) -> Result<(usize, usize), StoreError>;

  // crate::service (pub(super))
  #[derive(Default)]
  struct RowWrites { last_write: Option<Instant>, held: Option<Part> }   // tokio::time::Instant
  impl RowWrites {
      fn offer(&mut self, part: Part, now: Instant) -> Option<Part>;     // Some: write it now; None: held
      fn due(&self) -> Option<Instant>;                                  // last_write + UPDATE_EVERY while held
      fn take_due(&mut self, now: Instant) -> Option<Part>;
      fn take_held(&mut self) -> Option<Part>;
      fn wrote(&mut self, now: Instant);
  }
  impl TurnParts { pub(super) fn next_due(&self) -> Option<Instant>; }
  impl AgentService {
      /// Writes every held change whose time has come.
      pub(super) async fn flush_due(&self, agent: AgentId, parts: &mut TurnParts) -> Result<(), ServiceError>;
  }
  ```
  A change goes through `RowWrites::offer`: a row's first write (the insert) and a change 500 ms or more after the row's last write are written at once; a change sooner is held, a newer change replacing it, until `due`. Closes are never held. `drive_turn` reads `let due = parts.next_due();` before each `select!` and adds the arm `() = sleep_until(due), if due.is_some() => { self.flush_due(id, parts).await?; continue; }` (a helper that sleeps until `due`) to both, after the cancel arm. `end_turn_parts` (Task 6) now first writes every held change (`take_held` on each row), so a change held at the turn's end is stored before the rows are closed.

- [ ] **Step 1: Write the failing tests.** In `crates/server/src/service/parts.rs`:

  ```rust
  #[test]
  fn a_change_within_500_ms_of_the_last_write_waits_and_the_newest_is_written() {
      let t0 = Instant::now();
      let mut row = RowWrites::default();
      assert_eq!(row.offer(call(Pending), t0), Some(call(Pending)));
      row.wrote(t0);
      assert_eq!(row.offer(call(InProgress), t0 + ms(100)), None);
      assert_eq!(row.offer(call(Completed), t0 + ms(200)), None);
      assert_eq!(row.due(), Some(t0 + ms(500)));
      assert_eq!(row.take_due(t0 + ms(499)), None);
      assert_eq!(row.take_due(t0 + ms(500)), Some(call(Completed)));
      row.wrote(t0 + ms(500));
      assert_eq!(row.offer(call(Failed), t0 + ms(1_000)), Some(call(Failed)), "500 ms after: at once");
  }
  ```
  In `crates/server/src/service/tests/parts.rs`:
  ```rust
  #[tokio::test]
  async fn a_held_change_is_written_while_the_program_is_silent() {
      // FakeHarness::with_delay(300 ms): tool call pending, in_progress (held until 800 ms),
      // then texts at 900 … 2,400 ms and the completion: the held write comes from the timer,
      // so its MessageUpdated is published before the reply's text row is appended.
      // events: Vec<(tokio::time::Instant, EventKind)>, each stamped as the test takes it from the hub
      let appended = position(&events, |e| matches!(e, EventKind::MessageAppended(m) if m.kind == Some(PartKind::ToolCall)));
      let updated = position(&events, |e| matches!(e, EventKind::MessageUpdated(m) if m.rev == 1));
      let reply = position(&events, |e| matches!(e, EventKind::MessageAppended(m) if m.role == Role::Assistant));
      assert!(updated < reply);
      // holding and a busy machine can only lengthen the gap; without holding it is about 300 ms
      assert!(events[updated].0 - events[appended].0 >= Duration::from_millis(450));
  }

  #[tokio::test]
  async fn changes_held_at_the_turn_s_end_are_written() {
      // pending, in_progress, completed back to back, then completed("s1"): the row ends `completed`
      // at rev 1, and was never closed as failed
  }
  ```
  In `crates/server/src/parts/mod.rs`'s tests: `close_all_open_closes_every_agent_s_open_rows` (two agents, an open tool call each, a closed one, and an open row whose part is `{"nonsense":1}` written by raw SQL: `(2, 1)` returned; the two `failed` with `endedWithTurn`, `rev` 1; the nonsense row closed at `rev` 1 with its part as stored; the closed one unchanged).
  In `crates/smithagentsd/tests/daemon_process.rs`, beside `agents_left_running_by_a_previous_daemon_start_dead`:
  ```rust
  #[tokio::test]
  async fn parts_left_open_by_a_previous_daemon_are_closed_at_its_start() {
      // the repository and the working agent of that test, an open `pending` tool call row
      // inserted with `Store::insert_message`, and an open `tool_call` row whose part is {"nonsense":1}
      // written by raw SQL; then
      let mut daemon = Daemon::spawn(tmp.path(), "daemon", &home,
          &["--agy-bin", no_agy.to_str().unwrap(), "--codex-bin", no_codex.to_str().unwrap()], None);
      // GET /v1/agents/{id}/messages; `row` is the good tool call's, `other` the nonsense row's
      assert_eq!((row["open"].clone(), row["rev"].clone()), (json!(false), json!(1)));
      assert_eq!(row["part"]["status"], json!("failed"));
      assert_eq!(row["part"]["_meta"]["endedWithTurn"], json!(true));
      assert_eq!((other["open"].clone(), other["rev"].clone(), other["part"].clone()), (json!(false), json!(1), json!(null)));
      assert!(daemon.log_text().contains("closed the parts a previous daemon left open"));
  }
  ```
  `no_agy` and `no_codex` are files that do not exist in the test's folder (`smithagents_test_support::no_agy_or_codex` gives the two options).

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib service::` and `cargo test -p smithagentsd --test daemon_process parts_left_open`. Expected: compile errors, then failures.

- [ ] **Step 3: Write the held writes and the start's sweep** as under Interfaces. The start logs `tracing::info!(closed, undecoded, "closed the parts a previous daemon left open")`; a store error ends the start as `mark_stale_running_agents_dead`'s does.

- [ ] **Step 4: Run the tests** — the two commands of Step 2. Expected: PASS.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): a part that changes often waits, and the daemon's start closes open parts`.

---

### Task 8: The chat stream sends thoughts and parts

**Files:**
- Modify: `crates/server/src/events.rs` (`TurnDelta`, `DeltaItem`, `DeltaHub::publish`)
- Modify: `crates/server/src/ui_stream.rs` (the new `Chunk`s, `PartData`, `ThinkingData`, `cards_transcript`)
- Modify: `crates/server/src/api/repos_agents.rs` (`ChatStream`: what is open, the new items; `TEXT_ID` removed)
- Modify: `crates/server/src/service/turn.rs`, `crates/server/src/service/parts.rs` (each text, thought and part goes on the delta hub; `fence: MessageId` added to `take_part`, `write_part`, `store_thought`, `flush_due`, `end_turn_parts`, `close_open_rows`, `save_reply`, `record_failure` and `abort_turn`, which `run_turn` gives its `message_id`)
- Create: `crates/server/tests/fixtures/ui_stream_cards_golden.sse`
- Test: `crates/server/src/api/tests.rs`, `crates/server/tests/api.rs`, `crates/server/tests/ui_stream.rs`, `crates/server/src/service/tests/parts.rs`

**Interfaces:**
- Consumes: Tasks 6 and 7's service functions.
- Produces:
  ```rust
  // smithagents_server::events
  #[derive(Debug, Clone, PartialEq)]   // no longer Eq: ChatMessage has none
  pub struct TurnDelta { pub agent_id: AgentId, pub message_id: MessageId, pub item: DeltaItem }  // message_id: the turn's fence
  #[derive(Debug, Clone, PartialEq)]
  pub enum DeltaItem {
      Text { id: MessageId, text: String },
      ThoughtStarted { id: MessageId },
      Thought { id: MessageId, text: String },
      ThoughtTokens { id: MessageId, estimated: u64 },
      Ended { id: MessageId },          // that text or thought is stored
      Part(Box<ChatMessage>),           // a part row inserted, changed or closed, folded; never text or thought
  }
  impl DeltaHub { pub fn publish(&self, agent_id: AgentId, message_id: MessageId, item: DeltaItem); }

  // smithagents_server::ui_stream (Chunk keeps its serde: tag "type", kebab-case)
  Chunk::ReasoningStart { id: String },
  Chunk::ReasoningDelta { id: String, delta: String },
  Chunk::ReasoningEnd { id: String },
  Chunk::DataPart { id: String, data: PartData },
  Chunk::DataThinking { id: String, data: ThinkingData, transient: bool },
  pub struct PartData { pub seq: u64, pub rev: u64, pub kind: PartKind, pub part: serde_json::Value }
  pub struct ThinkingData { #[serde(rename = "estimatedTokens")] pub estimated_tokens: u64 }
  pub fn cards_transcript() -> String;
  ```
  Who publishes what: `drive_turn`'s `AssistantText` arm publishes `Text` with the id and the text `Reply::push` gave (`Pushed`, the blank line before a new block included, decision 25); a stored reply or partial reply publishes `Ended`; a thought publishes `ThoughtStarted` when it begins, `Thought` for each text, `ThoughtTokens` at most once per 500 ms per thought (its first at once), and `Ended` when stored; `write_part` and `close_open_rows` publish `Part` with the row they wrote, for every kind but `text` and `thought`.

  `ChatStream` keeps what is open (`None`, a text's id or a thought's id) in place of `text_open`, and, for an item of its own fence: `Text` (not empty) ends what else is open and sends `text-start` once for its id, then `text-delta`; `ThoughtStarted` ends what is open and sends `reasoning-start`; `Thought` (not empty) sends `reasoning-start` first when that thought is not open, then `reasoning-delta`; `ThoughtTokens` sends `{"type":"data-thinking","id":…,"data":{"estimatedTokens":n},"transient":true}`; `Ended` ends that id when it is open; `Part` ends what is open and sends `{"type":"data-part","id":<row id>,"data":{"seq","rev","kind","part"}}`. `finish` ends what is open before `finish-step`. Ids are the `MessageId`s as strings. A `Text` or `Thought` of more than 64 KiB is sent as several deltas of the same id, each at most 64 KiB, cut at character boundaries (decision 26).

- [ ] **Step 1: Write the failing tests.** In `crates/server/src/api/tests.rs` (the existing `hub.publish(…, "text".into())` calls become `DeltaItem::Text { id: text_id, text: … }`; their assertions stay):

  ```rust
  #[tokio::test]
  async fn chat_stream_sends_a_thought_then_text_each_under_its_id() {
      // fence; ThoughtStarted t, Thought t "Why", ThoughtTokens t 240, Ended t, Text r "Hi", Ended r; Done
      let events = sse_json(&out);
      assert_eq!(types(&events), ["start", "start-step", "reasoning-start", "reasoning-delta", "data-thinking",
          "reasoning-end", "text-start", "text-delta", "text-end", "finish-step", "finish", "[DONE]"]);
      assert_eq!(events[2]["id"], json!(t.to_string()));
      assert_eq!(events[4], json!({"type": "data-thinking", "id": t.to_string(), "data": {"estimatedTokens": 240}, "transient": true}));
      assert_eq!(events[6]["id"], json!(r.to_string()));
  }

  #[tokio::test]
  async fn chat_stream_sends_a_part_as_one_data_chunk_with_its_seq_rev_and_kind() {
      // Part(row: seq 7, rev 1, kind tool_call, part {…}) after an open text
      assert_eq!(types(&events)[2..6], ["text-start", "text-delta", "text-end", "data-part"]);
      assert_eq!(events[5], json!({"type": "data-part", "id": row.id.to_string(),
          "data": {"seq": 7, "rev": 1, "kind": "tool_call", "part": row.part}}));
  }

  #[tokio::test]
  async fn chat_stream_ends_what_is_open_at_its_finish() {
      // ThoughtStarted, Thought "x", then Done with no Ended: reasoning-end comes before finish-step
  }

  #[tokio::test]
  async fn a_delta_over_64_kib_is_sent_in_pieces_of_one_id() {
      // Text r of 150,000 bytes: "€" (3 bytes) repeated, so a cut at 65,536 bytes would fall inside a character
      let deltas: Vec<&Value> = events.iter().filter(|e| e["type"] == "text-delta").collect();
      let sizes: Vec<usize> = deltas.iter().map(|d| d["delta"].as_str().unwrap().len()).collect();
      assert_eq!(sizes, [65_535, 65_535, 18_930], "21,845 characters, twice, then the rest");
      assert!(deltas.iter().all(|d| d["id"] == json!(r.to_string())));
      assert_eq!(deltas.iter().map(|d| d["delta"].as_str().unwrap()).collect::<String>(), "€".repeat(50_000));
  }
  ```
  In `crates/server/src/service/tests/parts.rs`: `the_thinking_count_reaches_the_stream_at_most_every_500_ms` (five `ThinkingTokens` back to back: one `ThoughtTokens` item on the hub, and the stored thought's `estimatedTokens` is the fifth's).
  In `crates/server/tests/api.rs`: `chat_streams_a_normal_turn`'s last assertion becomes `assert_eq!(events[2]["id"], json!(stored_assistant_row.id.to_string()))`, the row read with `GET /v1/agents/{id}/messages`; and:
  ```rust
  #[tokio::test]
  async fn a_partial_reply_is_stored_under_the_id_its_stream_used() {
      let harness = FakeHarness::scripted(vec![vec![text("Half"), HarnessEvent::TextBlockStarted, text("a rep"), failed("boom")]]);
      // post_chat, parse_sse
      let started = events.iter().find(|e| e["type"] == "text-start").unwrap();
      let rows = list(&fx, agent.id).await;
      let partial = rows.iter().find(|m| m.text == "Half\n\na rep").unwrap();
      assert_eq!(started["id"], json!(partial.id.to_string()));
      assert_eq!(joined_text_deltas(&events), partial.text, "the blank line between blocks streamed too");
  }

  #[tokio::test]
  async fn chat_streams_a_turn_s_cards() {
      // a thought, a text of two blocks (a TextBlockStarted inside the reply), a tool call pending → completed,
      // a to-do: the types in order, every data-part's part at most 4 KiB, no chunk naming "t1", and the
      // text's deltas joined equal its stored row
  }
  ```
  In `crates/server/tests/ui_stream.rs`: `cards_golden_matches_fixture`, as `golden_matches_fixture` is (with `UPDATE_GOLDEN`), over `cards_transcript()`: `start`, `start-step`, `reasoning-start` `m1`, `reasoning-delta`, `data-thinking` `m1`, `reasoning-end`, `text-start` `m2`, `text-delta`, `text-end`, `data-part` `m3` rev 0 `pending`, `data-part` `m3` rev 1 `completed`, `finish-step`, `finish`, `[DONE]`.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib api::` and `cargo test -p smithagents-server --test api chat_`. Expected: compile errors for `DeltaItem`.

- [ ] **Step 3: Change the hub, the chunks, `ChatStream` and the publishers** as under Interfaces. `golden_transcript()` and `ui_stream_golden.sse` stay as they are. Write the cards golden with `UPDATE_GOLDEN=1 cargo test -p smithagents-server --test ui_stream`, read it, and keep it.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server`. Expected: PASS.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): the chat stream sends thoughts and parts`.

---

### Task 9: A message read whole by its seq

**Files:**
- Modify: `crates/server/src/api/repos_agents.rs` (`get_message`, `MESSAGE_NOT_A_NUMBER`), `crates/server/src/api/mod.rs` (the route)
- Modify: `crates/core/wire-schema.json`, regenerated by `cargo run -q -p contractgen -- generate` (its `routes` list every `.route(` of `api/mod.rs`); `wire.ts` and `wire_golden.json` do not change
- Test: `crates/server/tests/api.rs`

**Interfaces:**
- Consumes: Task 4's `get_message`.
- Produces: `GET /v1/agents/{id}/messages/{seq}` → `200` with the `ChatMessage` and its whole part;
  ```rust
  pub(super) async fn get_message(State(s): State<AppState>, ApiPath((id, seq)): ApiPath<(String, String)>)
      -> Result<Json<ChatMessage>, ApiError>;
  ```
  As `get_sandbox_record` answers (decision 17): a `seq` that is empty or not all ASCII digits is `ApiError::bad_request(MESSAGE_NOT_A_NUMBER)` (`400 bad_request`), `const MESSAGE_NOT_A_NUMBER: &str = "a message's number is a whole number";`; digits that do not fit a `u64`, or name no row of the agent (`0` included), are `not_found()` (`404 not_found`); an unknown agent is `ServiceError::AgentNotFound` (`404 agent_not_found`). The store converts with `i64::try_from`, never `as`: a `u64` past `i64::MAX` names no row.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/api.rs`:

  ```rust
  #[tokio::test]
  async fn a_message_reads_whole_by_its_seq() {
      // a turn whose tool call has a 40,000-byte output
      let listed = list_row_of_kind(&fx, agent.id, "tool_call").await;
      assert_eq!(listed["part"]["_meta"]["more"], json!(true));
      let (status, whole) = fx.call(Method::GET, &format!("/v1/agents/{}/messages/{}", agent.id, listed["seq"]), None).await;
      assert_eq!(status, StatusCode::OK);
      assert_eq!(whole["part"]["_meta"]["more"], json!(false));
      assert_eq!(whole["rev"], listed["rev"]);
      assert!(whole["part"]["content"][0]["content"]["text"].as_str().unwrap().len() > 4096);
  }

  #[tokio::test]
  async fn a_message_that_is_not_there_is_not_found_and_one_that_is_not_a_number_is_refused() {
      for seq in ["999", "0", "99999999999999999999999"] {
          let (status, body) = fx.call(Method::GET, &format!("/v1/agents/{}/messages/{seq}", agent.id), None).await;
          assert_eq!(status, StatusCode::NOT_FOUND, "{seq}");
          assert_error(&body, "not_found");
      }
      for seq in ["x", "-1", "1.0", "%20"] {
          let (status, body) = fx.call(Method::GET, &format!("/v1/agents/{}/messages/{seq}", agent.id), None).await;
          assert_eq!(status, StatusCode::BAD_REQUEST, "{seq}");
          assert_error(&body, "bad_request");
          assert_eq!(body["message"], "a message's number is a whole number");
      }
      let (status, body) = fx.call(Method::GET, &format!("/v1/agents/{}/messages/1", AgentId::new()), None).await;
      assert_eq!(status, StatusCode::NOT_FOUND);
      assert_error(&body, "agent_not_found");
  }

  #[tokio::test]
  async fn a_reload_equals_what_the_stream_sent() {
      // a thought, a text of two blocks (a TextBlockStarted inside the reply), a tool call pending →
      // in_progress → completed with a 40,000-byte output, a to-do Added then Status completed, an artifact,
      // then the completion
      let events = parse_sse(&chat_body(post_chat(&fx, agent.id, json!({"text": "hi"})).await).await);
      let rows = list(&fx, agent.id).await;
      for row in rows.iter().filter(|m| !matches!(m.kind, Some(PartKind::Text | PartKind::Thought) | None)) {
          let chunks: Vec<&Value> = events.iter()
              .filter(|e| e["type"] == "data-part" && e["id"] == json!(row.id.to_string())).collect();
          let revs: Vec<u64> = chunks.iter().map(|c| c["data"]["rev"].as_u64().unwrap()).collect();
          assert_eq!(revs, (0..=row.rev).collect::<Vec<_>>(), "rev one up per change");
          let last = chunks.last().unwrap();
          assert_eq!((last["data"]["seq"].as_u64(), &last["data"]["part"]), (Some(row.seq), row.part.as_ref().unwrap()));
      }
      // each text's deltas joined equal its row's text, and each thought's deltas its whole text (read by seq)
  }
  ```
  A change the 500 ms rule held and then replaced was never written, so it has no `rev`: the chunks still carry every `rev` from 0 to the row's.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --test api -- a_message_ a_reload`. Expected: `404` for the route.

- [ ] **Step 3: Add the handler and the route** beside `/v1/agents/{id}/messages`, then run `cargo run -q -p contractgen -- generate` and `cargo run -q -p contractgen -- check`, and commit the regenerated `crates/core/wire-schema.json` with the task (core's hash test reads it).

- [ ] **Step 4: Run the tests** — the command of Step 2. Expected: PASS.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): a message read whole by its seq`.

---

### Task 10: A sandbox's sentence is a notice

**Files:**
- Modify: `crates/server/src/service/parts.rs` (`append_notice`), `crates/server/src/service/sandboxes.rs` (`after_sandboxed_turn` calls it)
- Test: `crates/server/tests/sandboxed_agents.rs`

**Interfaces:**
- Consumes: Task 6's `write_part`; Task 8's `fence`.
- Produces:
  ```rust
  impl AgentService {
      /// The daemon's own sentence, masked already, as a `notice` row: `Notice { title: sentence,
      /// severity: Info, meta: { source: "sandbox", more: false } }`, bounded, never open.
      pub(super) async fn append_notice(&self, agent: AgentId, fence: MessageId, sentence: &str)
          -> Result<ChatMessage, ServiceError>;
  }
  ```
  `after_sandboxed_turn` replaces its `self.append(agent, Role::Tool, &masker.mask(&said))` with `self.append_notice(agent, message_id, &masker.mask(&said))`, at the same place and with the same error log. The notice takes `said` only: when sandboxes plan 4's `brought` (a sentence for the record) reaches this function at a take-main, it never becomes a notice.

- [ ] **Step 1: Write the failing test** in `crates/server/tests/sandboxed_agents.rs`, beside `what_the_tool_says_after_a_turn_is_a_tool_message_of_the_conversation`:

  ```rust
  #[tokio::test]
  async fn what_the_tool_says_after_a_turn_is_a_notice() {
      // the same turn and sentence
      let last = sx.store.list_messages(agent.id, 0, 1000).await.unwrap().pop().unwrap();
      assert_eq!((last.role, last.kind, last.text.as_str(), last.open), (Role::Tool, Some(PartKind::Notice), said, false));
      assert_eq!(last.part, Some(json!({"title": said, "severity": "info", "_meta": {"source": "sandbox", "more": false}})));
  }
  ```
  The two existing tests of the sentence (kept as a `tool` message; masked before it is kept) stay as they are and pass.

- [ ] **Step 2: Run it and see it fail** — `cargo test -p smithagents-server --test sandboxed_agents what_the_tool_says`. Expected: `kind` is `None`.

- [ ] **Step 3: Write `append_notice`** and call it from `after_sandboxed_turn`.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --test sandboxed_agents` and `cargo test -p smithagents-server --test docker_sandbox`. Expected: PASS.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): a sandbox's sentence after a turn is a notice`.

---

## After Task 10: the end of part 1

- The take-main step (above, before Task 1) runs here if the first native chat merged while part 1 was built.
- At the take-main with D7 or sandboxes plan 4: `PROTOCOL`, `TYPES` and the migration's number against `main`; `after_sandboxed_turn` against sandboxes plan 4 (the notice takes `said`, never `brought`); `TurnMasking::take`, `drive_turn` and `RunWatch::see` against agy's `Stopped`.
- Whether `ai` 7.0.181's reader keeps an unknown `data-*` chunk, replaces one by id and honours `transient` is not a merge gate (decision 279, item 4). `ui_stream_cards_golden.sse` is the transcript to try it on when the React page is next served.

---

# Part 2: Claude Code's lines become parts (Tasks 11 to 17)

Part 2 changes nothing in the store, the stream or the service: it makes the `HarnessEvent::Part` events of Task 6 from Claude Code's lines, with the types of Task 1 exactly. It follows design section 3, decision 277 as amended in 278, and 279.

**What a reader of part 2 needs from part 1:** `PartEvent` (`ThoughtStarted`, `ThoughtText`, `ThinkingTokens`, `ThoughtEnded { duration_ms }`, `ToolCall`, `Todo`, `Plan`, `Artifact`), `TodoChange` (`Added`, `Status`, `Replaced`, `Resync`), and the core types `ToolCall`, `ToolCallMeta` (`more_files`, `diffs_folded`, `sub_agent`), `FilePatch`, `Diff`, `PlanPart`, `PlanEntry`, `ResourceLink`. The service bounds and masks every part, so the mapper gives each part whole.

**Its own review focus** (each pinned in its task): a result that comes before the next call's input, and results out of order (Task 13); a sub-agent's lines making no card, and its card showing its report rather than the hand-back frame (Task 13); a block index that starts again in each message, so a thought ends once (Task 12); the agent's folder tested by path component, so `/work/app2/x.md` is not inside `/work/app` (Task 15); the configuration folder's path in no part field, chunk field, event field or log line, while the reply's text keeps it (Tasks 15 and 17).

### Task 11: Fixtures from the recordings

The eight recorded turns the mapper is tested against, scrubbed, and a test that holds them to it.

**Files:**
- Create (each from whole lines of the run named, scrubbed):

  | Fixture (`crates/server/tests/fixtures/`) | The run (`recordings/cards/claude/<run>.out`) | What it carries |
  |---|---|---|
  | `claude_cards_thinking.jsonl` | `C1-thinking` | summarized thinking deltas, `thinking_tokens`, the `assistant` line's `thinking_duration_ms` (1809) before the block's stop, then text |
  | `claude_cards_thinking_omitted.jsonl` | `C1-nothinkflag` | a thinking block with empty deltas (its signature only), the count only |
  | `claude_cards_edits.jsonl` | `C2-edits` | Read of `a.txt` and `existing.md`, two Edits of `a.txt`, a Write `create` of `notes.md` and a Write `update` of `existing.md`, two Bash calls whose results come out of order (the second failed, its `tool_use_result` a string), a Read of the 3,001-line `big.txt` returned whole; a result arriving before the next call's `assistant` line |
  | `claude_cards_subagent.jsonl` | `C3-subagent` | the `Agent` tool (`totalToolUseCount` 1, `totalDurationMs` 5324), the sub-agent's Bash under `parent_tool_use_id`, `task_started` … `task_notification` |
  | `claude_cards_plan.jsonl` | `C4-plan` | `permissionMode: "plan"`, a Bash, the plan's Write into `<config>/plans/`, a ToolSearch that finds no `ExitPlanMode`, the summary text naming the plan file |
  | `claude_cards_todo.jsonl` | `T4-asked` | ToolSearch, `TaskCreate` ×2 (ids `"1"` and `"2"`), `TaskUpdate` ×4, Bash ×3 (one with `bashEditDiff` of one file) |
  | `claude_cards_todo_resume.jsonl` | `T4-resume` | the same session resumed: `TaskList` (a structured result of tasks `1` and `2`, both completed), `TaskCreate` ×2 (`"3"`, `"4"`), `TaskUpdate` ×4, Bash ×2 (one with `bashEditDiff`) |
  | `claude_cards_shell_edits.jsonl` | `T3-unprompted` | Bash heredocs that write files: one `bashEditDiff` of two files, `calc.py` changed and `test_calc.py` created (`created: true`), `moreFiles` 0 |
- Create: `crates/server/tests/claude_cards_fixtures.rs`
- Not committed: the scrub script and the raw recordings. The implementer writes the script in the session's scratch folder and runs it with `python3 -I`; it reads the runs from `../../.superpowers/roadmap/recordings/cards/claude/` (the coordination folder, beside the worktree).

**The scrub** (every rule applies to every line of every run; a line is kept or left out, never split or merged):
- **How a replacement is made.** Every replacement below is made on the whole line: every key and every string value, prose inside a value included. A block's deltas are first joined: the deltas of one block (`text_delta`'s `text`, `thinking_delta`'s `thinking`, `input_json_delta`'s `partial_json`), keyed by the message (from its `message_start` to its `message_stop`) and the block's `index`, are joined, replaced on the joined text, and split again at the same boundaries. A replacement whose original straddles a boundary goes whole into the fragment where the original ends, and the original's earlier pieces are trimmed from the fragments before it (a fragment left empty keeps its line, with `""`): so a later fragment that names a plan's path reads `/config/plans/…`, which the plan fixture's test asks of every line. Both folders stream split across `input_json_delta` fragments in every run that names them, so a fragment-by-fragment scrub would leave pieces.
- **The run's folder** (the init line's `cwd`, which is also `original_cwd`, and its spellings with and without `/private`) becomes `/work/app`; `messaging_socket_path` becomes `/work/tmp/cc.sock`; `task_notification`'s `output_file` becomes `/work/tmp/task.out`.
- **The configuration folder** (C4: what comes before `/plans/` in the plan's `Write`) becomes `/config`, in every string of every line, keys included: among them the `Write`'s input and its streamed input, `wire_tool_inputs.<id>.file_path`, the `tool_result` text, the result's `filePath`, the init line, the `assistant` text, its text deltas and the `result`'s `result`.
- **The dash-spelled forms** of both folders (each `/` and `.` as `-`, as Claude Code names a project's folder) become `-work-app` and `-config`.
- **The home folder** (`$HOME`, in any spelling the runs hold) becomes `/work/user` wherever it is left after the two folders. The longer original is always replaced first.
- **Ids: one map** from each original to its invented one, built over all eight files (in the table's order) before any is written, and applied as above, so the same original is the same invented id wherever it is: in a value, a key (`wire_tool_inputs`, `wire_ingest_context`, `safeguard_results[].status.tool_uses`) or prose (the `Agent` result's text names the sub-agent). Only originals of 12 characters or more are in it, so the to-do tools' task ids (`"1"` to `"4"`) stay. The map holds:
  - session ids: T4-asked and T4-resume share `session-fx-t4`; the others are `session-fx-c1`, `session-fx-c1n`, `session-fx-c2`, `session-fx-c3`, `session-fx-c4` and `session-fx-t3`;
  - `uuid`, `report_message_uuids` and every other uuid-shaped string: `00000000-0000-4000-8000-` and twelve digits counted from 1;
  - message ids (`message.id`, `api_message_id`, `begun_message_ids`, every `msg_…`): `msg_fx_01` …;
  - tool use ids (every `toolu_…`, `tool_result_meta[].id` among them): `toolu_fx_01` …;
  - `request_id` (every `req_…`): `req_fx_01` …;
  - the sub-agent's one id, which is the sub-agent lines' `agent_id`, the `Agent` result's `agentId` and the `system` `task_*` lines' `task_id`: `agent-fx-01`;
  - `run_id`: `run-fx-01` …; `harnessSectionHash`: `hash-fx-01` ….
  Each kind is numbered in the order its originals first appear.
- **Signatures:** every `signature` (blocks and `signature_delta`), an empty one too, becomes `"sig"`.
- **The init line:** `slash_commands`, `terminal_slash_commands`, `agents`, `skills`, `plugins`, `mcp_servers`, `capabilities`, `additional_directories` and `memory_paths` become empty; `tools`, `model`, `permissionMode` and `claude_code_version` are kept.
- **Times:** `credential_expires_at`, `written_at` and `timestamp` become `2026-12-10T10:00:00.000Z`; `task_updated`'s `patch.end_time` becomes `1796896800000`, the same time in milliseconds.
- **Left out:** `rate_limit_event` lines.
- **Written** as compact JSON, one object per line, as Claude Code writes it (`json.dumps(v, separators=(",", ":"), ensure_ascii=False)`).
- **The script's last check** (never committed): no line, no joined block and no decoded string holds either folder (each spelling, the dash forms included), `$HOME`, `$HOME`'s last component, or any original in the id map; it prints counts only, never a value.

**Interfaces:**
- Produces: the eight files, each line one JSON object; `const CARDS_FIXTURES: [&str; 8]` (the file names) in `crates/server/tests/claude_cards_fixtures.rs`, which Task 17 copies.

- [ ] **Step 1: Write the failing test** in `crates/server/tests/claude_cards_fixtures.rs`:

  ```rust
  const WORDS: [&str; 7] = ["/Users/", "/home/", "/private/", "/var/folders/", "sa-rec", "/.claude", "claude-501"];

  #[test]
  fn cards_fixtures_hold_no_private_detail() {
      for name in CARDS_FIXTURES {
          let text = std::fs::read_to_string(fixture(name)).unwrap();
          assert!(text.lines().count() > 10, "{name}");
          let lines: Vec<Value> = text.lines().enumerate()
              .map(|(n, line)| serde_json::from_str(line).unwrap_or_else(|_| panic!("{name}:{n} is not JSON")))
              .collect();
          assert!(lines.iter().all(|v| v["type"] != "rate_limit_event"), "{name}");
          // the lines, and each block's deltas joined, so a path split across fragments is seen whole
          for (what, hay) in std::iter::once(("lines".to_owned(), text.clone())).chain(joined_blocks(&lines)) {
              for word in WORDS {
                  assert!(!hay.contains(word), "{name}: {what} holds {word}");
              }
              assert!(!has_email(&hay), "{name}: {what} holds an address");
          }
          for prefix in ["toolu_", "msg_", "req_"] {
              assert!(every_after(&text, prefix, "fx_"), "{name}: a {prefix} id that is not invented");
          }
          assert!(uuids(&text).iter().all(|u| u.starts_with("00000000-0000-4000-8000-")), "{name}: a uuid");
          for (key, value) in string_values(&lines) {        // every key of every line, at any depth
              assert!(is_invented(&key, &value), "{name}: the value under {key} is not invented");
          }
      }
  }

  #[test]
  fn every_plans_path_in_the_plan_fixture_is_under_the_invented_folder() {
      let text = std::fs::read_to_string(fixture("claude_cards_plan.jsonl")).unwrap();
      let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
      for (what, hay) in std::iter::once(("lines".to_owned(), text.clone())).chain(joined_blocks(&lines)) {
          let at: Vec<usize> = hay.match_indices("/plans/").map(|(i, _)| i).collect();
          assert!(at.iter().all(|&i| hay[..i].ends_with("/config")), "{what}: a /plans/ not under /config");
      }
      assert!(text.contains("/config/plans/"));
  }

  #[test]
  fn the_two_to_do_turns_share_one_session_and_the_plan_names_the_invented_folder() {
      assert_eq!(session_of("claude_cards_todo.jsonl"), "session-fx-t4");
      assert_eq!(session_of("claude_cards_todo_resume.jsonl"), "session-fx-t4");
      let plan = std::fs::read_to_string(fixture("claude_cards_plan.jsonl")).unwrap();
      assert!(plan.contains("/config/plans/"));
      assert!(init_line("claude_cards_plan.jsonl")["permissionMode"] == "plan");
      assert!(init_line("claude_cards_edits.jsonl")["cwd"] == "/work/app");
  }
  ```
  The helpers scan with `str::find` and `serde_json` (no new dependency):
  - `joined_blocks(&lines) -> Vec<(String, String)>`: for each block of each message (from a `message_start` to its `message_stop`, by the block's `index`), its deltas' strings (`text`, `thinking`, `partial_json`) joined, named `"message M block I"`;
  - `string_values(&lines) -> Vec<(String, String)>`: every string under the keys `session_id`, `request_id`, `agent_id`, `agentId`, `task_id`, `run_id`, `harnessSectionHash` and `signature`, at any depth;
  - `is_invented(key, value)`: `session_id` starts `session-fx-`; `request_id` starts `req_fx_`; `agent_id`, `agentId` and `task_id` start `agent-fx-`; `run_id` starts `run-fx-`; `harnessSectionHash` starts `hash-fx-`; `signature` is `sig`;
  - `has_email` looks for an `@` with a letter before it and a dot after it in the same word; `every_after(text, prefix, then)` checks that every occurrence of `prefix` is followed by `then`; `uuids` finds every 36-character run of hex digits and hyphens in the 8-4-4-4-12 shape.

  The home's last component and the login are not checked here: a word such as "user" or "work" is in the fixtures, and another machine's home could end in one. The scrub's own last check and the coordinator's scan cover them.

- [ ] **Step 2: Run it and see it fail** — `cargo test -p smithagents-server --test claude_cards_fixtures`. Expected: FAIL, the files are missing.

- [ ] **Step 3: Write and run the scrub,** until its last check passes, then read each fixture's first and last lines and one line of each kind by eye. Do not commit the script or the raw runs.

- [ ] **Step 4: Run the test** — the command of Step 2. Expected: PASS.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Stop before `git add`, and report.** Report the eight files' names and line counts and the scrub's last check (counts only). The coordinator scans the fixtures (their lines, their joined blocks and their decoded strings) for the home, the login, the short host name, the account's full name and the dash-spelled forms of both folders, read at run time and reported as counts only. Nothing is staged until the coordinator reports the scan clean; a finding goes back to Step 3.

- [ ] **Step 7: Commit, after the clean scan** — `test(server): Claude Code's recorded card turns, scrubbed`.

---

### Task 12: The turn's mapper, and thinking

The line reader keeps a mapper for the turn; this task gives it thinking.

**Files:**
- Create: `crates/server/src/harness/claude_cards.rs`
- Modify: `crates/server/src/harness/mod.rs` (`pub mod claude_cards;`), `crates/server/src/harness/claude.rs` (`ClaudeLines` holds a `Cards`; each spawn makes one), `crates/server/src/harness/claude_parser.rs` (`parse_value`, which `parse_events` calls after parsing)
- Test: `crates/server/src/harness/claude_cards.rs`, `crates/server/tests/claude_harness.rs`

**Interfaces:**
- Consumes: Task 6's `PartEvent`.
- Produces:
  ```rust
  // smithagents_server::harness::claude_parser
  /// The events of one parsed line that need no turn state (all of today's but the tool calls, which
  /// stay here until Task 13 moves them to the mapper).
  pub fn parse_value(line: &Value) -> Vec<HarnessEvent>;

  // smithagents_server::harness::claude_cards
  /// What the daemon knows of a turn before its first line. `Debug` prints whether a folder is known, never it.
  #[derive(Clone, Default)]
  pub struct TurnFacts { pub config_dir: Option<PathBuf> }
  /// A turn's cards: the part events Claude Code's lines make, in order. `Debug` prints counts only.
  pub struct Cards { /* the facts; the init line's folder and plan mode; the running thought's index and
                        duration; the calls by tool use id; the creates' inputs; the turn's plan id; the
                        turn's artifact paths */ }
  impl Cards {
      pub fn new(facts: TurnFacts) -> Cards;
      /// The part events of `line`, given after the line's other events.
      pub fn line(&mut self, line: &Value) -> Vec<HarnessEvent>;
  }
  ```
  `ClaudeLines` becomes `struct ClaudeLines { cards: Cards }`: `line` parses once, then gives `parse_value(&v)` followed by `self.cards.line(&v)`. It is made with `ClaudeLines::new(facts: TurnFacts)`, one per spawn; every one gets `TurnFacts::default()` in this task (Task 16 gives a host turn its folder).

  **Thinking** (main agent only: a line whose `parent_tool_use_id` is set gives nothing):
  - `stream_event` `content_block_start` whose `content_block.type` is `thinking`: `ThoughtStarted`; its `index` is kept.
  - `content_block_delta` whose `delta.type` is `thinking_delta`: `ThoughtText { text: delta.thinking }` when not empty. A `signature_delta` gives nothing.
  - `system` `thinking_tokens`: `ThinkingTokens { estimated: estimated_tokens }`.
  - `assistant` with a `thinking` block: its `thinking_duration_ms` is kept for the running thought; when no `ThoughtText` came for that thought and the block's `thinking` is not empty, it gives `ThoughtText` with that whole text (a version whose text comes only on this line).
  - `content_block_stop` of the kept index: `ThoughtEnded { duration_ms: the kept thinking_duration_ms }` (the `assistant` line comes before the stop in all ten recorded thoughts; when none came, `None`, and the service's clock measures it). The kept index and duration are then cleared: block indexes start again at 0 in each message, so a later message's tool call at index 0 must not end a thought again.

- [ ] **Step 1: Write the failing tests** in `crates/server/src/harness/claude_cards.rs` (`cards_of(fixture)` runs every line of a fixture through one `Cards` and keeps the part events; `parts_of` keeps them from `ClaudeLines`, so the other events can be seen in place):

  ```rust
  #[test]
  fn a_summarized_thought_starts_streams_counts_and_ends_with_its_duration() {
      let events = cards_of("claude_cards_thinking.jsonl");
      assert_eq!(events.first(), Some(&part(PartEvent::ThoughtStarted)));
      let text: String = thought_texts(&events);
      assert_eq!(text.len(), 232, "the deltas once, not the assistant line's copy too");
      assert!(events.iter().filter(|e| matches!(e, HarnessEvent::Part(PartEvent::ThinkingTokens { .. }))).count() >= 2);
      assert_eq!(ended(&events), [Some(1809)]);
      let at_end = events.iter().position(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtEnded { .. }))).unwrap();
      assert!(!events[at_end..].iter().any(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtText { .. }))));
  }

  #[test]
  fn a_thought_with_no_text_keeps_its_count_and_duration() {
      let events = cards_of("claude_cards_thinking_omitted.jsonl");
      assert_eq!(thought_texts(&events), "");
      assert_eq!(ended(&events), [Some(880)]);
      assert!(events.iter().any(|e| matches!(e, HarnessEvent::Part(PartEvent::ThinkingTokens { .. }))));
  }

  #[test]
  fn unrecorded_a_thought_whose_text_comes_only_on_the_assistant_line() {
      // written here: a thinking start, no deltas, an assistant line with {"type":"thinking","thinking":"Why",
      // "signature":"sig"} and thinking_duration_ms 1200, then the stop
      assert_eq!(cards_of_lines(&lines), [part(PartEvent::ThoughtStarted), part(PartEvent::ThoughtText { text: "Why".into() }),
                                          part(PartEvent::ThoughtEnded { duration_ms: Some(1200) })]);
  }

  #[test]
  fn each_message_s_thought_ends_once_though_indexes_start_again() {
      // C2: three of its six messages open with a thought at index 0; the other three open with an Edit,
      // a text and a Read at index 0, after a thought at index 0 has stopped
      let marks: Vec<&str> = cards_of("claude_cards_edits.jsonl").iter().filter_map(|e| match e {
          HarnessEvent::Part(PartEvent::ThoughtStarted) => Some("start"),
          HarnessEvent::Part(PartEvent::ThoughtEnded { .. }) => Some("end"),
          _ => None,
      }).collect();
      assert_eq!(marks, ["start", "end", "start", "end", "start", "end"]);
  }

  #[test]
  fn a_sub_agent_s_thinking_gives_nothing() {
      // the first test's thinking lines with "parent_tool_use_id": "toolu_fx_09"
      assert!(cards_of_lines(&as_sub_agent(&thinking_lines())).is_empty());
  }

  #[test]
  fn text_and_thought_events_keep_the_order_of_their_lines() {
      let events = parts_of("claude_cards_thinking.jsonl");   // through ClaudeLines
      let ended = events.iter().position(|e| matches!(e, HarnessEvent::Part(PartEvent::ThoughtEnded { .. }))).unwrap();
      let text = events.iter().position(|e| matches!(e, HarnessEvent::AssistantText { .. })).unwrap();
      assert!(ended < text);
  }
  ```
  In `crates/server/tests/claude_harness.rs`, `a_turn_gives_the_parser_s_events_of_each_line_in_order` builds what it wants with one `Cards::new(TurnFacts::default())` beside `parse_value`, and gains `claude_cards_thinking.jsonl` in its list.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib harness::claude_cards`. Expected: compile errors for `Cards`.

- [ ] **Step 3: Write `parse_value`, `Cards` with thinking, and `ClaudeLines`' new shape** as under Interfaces. `parse_events(line)` stays for its tests: `parse_value(&serde_json::from_str(line)?)`.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --lib harness::` and `cargo test -p smithagents-server --test claude_harness`. Expected: PASS, every parser test unchanged.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): Claude Code's thinking becomes a thought part`.

---

### Task 13: Tool calls

**Files:**
- Modify: `crates/server/src/harness/claude_cards.rs` (tool calls), `crates/server/src/harness/claude_parser.rs` (`parse_value` no longer gives `ToolUse`; `summarize_input` moves to the mapper as `title_of`; its tests become the mapper's)
- Modify: `crates/server/tests/claude_harness.rs` (`a_turn_gives_the_parser_s_events_of_each_line_in_order` keeps `TOOL_USE` in its list)
- Test: `crates/server/src/harness/claude_cards.rs`, `crates/server/src/harness/claude_parser.rs`

**Interfaces:**
- Produces (in `claude_cards`, private): `fn kind_of(tool: &str) -> ToolKind`, `fn title_of(tool: &str, input: &Value) -> String`, `fn output_of(result: &Value, tool_use_result: Option<&Value>) -> Option<String>`, `fn raw_output_of(tool: &str, tool_use_result: Option<&Value>) -> Option<Value>`.
- The rules (main agent only; a `tool_use` or `tool_result` with `parent_tool_use_id` set, and the `system` `task_*` and `status` lines, give nothing):
  - **No card** for `ToolSearch`, `TaskGet`, `TaskList`, `TaskCreate`, `TaskUpdate`, `TodoWrite` and `ExitPlanMode` (Task 15 maps the to-do and plan tools).
  - **Start:** `stream_event` `content_block_start` of a `tool_use` block `{id, name}`: `ToolCall { toolCallId: id, title: name, kind: kind_of(name), status: Pending, meta.tool: name }`, the call kept by `id`.
  - **Input:** an `assistant` line's `tool_use { id, name, input }`: the kept call (made now when no start came) gets `title: title_of(name, input)`, `locations` (`[{path: file_path or path}]` when the input has one as a string), `rawInput: input`, `status: InProgress`; the whole call is given again.
  - **Result:** a `user` line's `tool_result { tool_use_id, content, is_error }`, with the line's top-level `tool_use_result` when the line holds one `tool_result` (else none): the kept call gets `Failed` when `is_error` is true, else `Completed`; one text item `output_of`; `rawOutput: raw_output_of`; given again. A result whose id is not kept gives nothing. Results are matched by id, whatever their order.
  - `kind_of`: `Read` read; `Edit`, `Write`, `NotebookEdit`, `MultiEdit` edit; `Bash`, `BashOutput`, `KillShell` execute; `Grep`, `Glob` search; `WebFetch`, `WebSearch` fetch; `Agent`, `Task` think; anything else (an `mcp__…` tool too) other.
  - `title_of`: for `Agent` and `Task`, the input's `description`; else the first string of `command`, `file_path`, `path`, `pattern`, `url`, `description`, whole (the service's bound cuts it at 1 KiB and the plain line at 80 characters, so the row's text is today's `Name: summary`); else the tool's name.
  - `output_of`: `content` as a string, or its `text` blocks joined by a newline; when that is empty and `tool_use_result` is a string (a failed Bash), that string; `None` when both are empty. A `tool_use_result` is never assumed an object: a string, `null` (never recorded) and an absent key (a sub-agent's nested result) are read as such.
  - `raw_output_of`: `None` for a string or `null`; else the object without `originalFile`, `content`, `structuredPatch`, `oldString`, `newString`, `edits` (`Edit`, `Write`, `MultiEdit`), without `file.content` (`Read`), without `stdout`, `stderr`, `bashEditDiff` (`Bash`), without `content`, `prompt` (`Agent`).
  - **The `Agent` (and `Task`) card** (the result rule picks by the kept call's tool name; `output_of` is for every other tool): its output is `tool_use_result.content`'s `text` blocks joined by a newline, the sub-agent's report; the `tool_result`'s own text only when that is absent or empty, since that text is the harness's hand-back frame to the model (a `[Subagent hand-back]` paragraph, the sub-agent's id and a usage block). `_meta.subAgent` is `{toolUses: totalToolUseCount, durationMs: totalDurationMs}` when both are numbers.

- [ ] **Step 1: Write the failing tests** in `crates/server/src/harness/claude_cards.rs`:

  ```rust
  #[test]
  fn each_call_of_the_edits_turn_starts_pending_then_runs_then_ends() {
      let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
      let seen: Vec<(&str, ToolKind, ToolStatus)> = calls.iter().map(|c| (c.meta.tool.as_str(), c.kind, c.status)).collect();
      assert_eq!(seen, [("Read", Read, Completed), ("Read", Read, Completed), ("Edit", Edit, Completed), ("Edit", Edit, Completed),
                        ("Write", Edit, Completed), ("Write", Edit, Completed), ("Bash", Execute, Completed),
                        ("Bash", Execute, Failed), ("Read", Read, Completed)]);
      assert_eq!(calls[0].title, "/work/app/a.txt");
      assert_eq!(calls[0].locations, [Location { path: "/work/app/a.txt".into(), line: None }]);
      assert_eq!(calls[6].title, "ls");
      for id in ids(&calls) {
          assert_eq!(statuses_of(&cards_of("claude_cards_edits.jsonl"), &id)[..2], [Pending, InProgress], "{id}");
      }
  }

  #[test]
  fn results_out_of_order_find_their_calls() {
      // the two Bash calls: the failed one's result comes first
      let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
      assert_eq!(text_of(&calls[7]).lines().next(), Some("Exit code 1"));
      assert!(text_of(&calls[6]).len() > 0);
      assert_eq!(calls[7].raw_output, None, "its tool_use_result is a string");
      assert_eq!(calls[6].raw_output.as_ref().unwrap().get("stdout"), None);
  }

  #[test]
  fn read_s_rest_and_a_result_before_the_next_input() {
      let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
      assert_eq!(calls[8].raw_output.as_ref().unwrap()["file"]["numLines"], json!(3001));
      assert!(calls[8].raw_output.as_ref().unwrap()["file"].get("content").is_none());
      // the first Read's result came before the second Read's assistant line: both end completed (above)
  }

  #[test]
  fn the_agent_card_thinks_and_carries_its_sub_agent_s_detail_and_its_steps_make_no_card() {
      let calls = last_call_by_id(&cards_of("claude_cards_subagent.jsonl"));
      assert_eq!(calls.len(), 1, "the sub-agent's Bash makes no card");
      assert_eq!((calls[0].kind, calls[0].status), (ToolKind::Think, ToolStatus::Completed));
      assert_eq!(calls[0].meta.sub_agent, Some(SubAgent { tool_uses: 1, duration_ms: 5324 }));
      assert!(!text_of(&calls[0]).is_empty());
      assert!(!text_of(&calls[0]).contains("[Subagent hand-back]"), "the report, not the frame");
      assert!(!text_of(&calls[0]).contains("agent-fx-01"));
      let raw = calls[0].raw_output.as_ref().unwrap();
      assert!(raw.get("content").is_none() && raw.get("prompt").is_none());
  }

  #[test]
  fn tools_that_read_or_load_make_no_card() {
      let tools: Vec<String> = last_call_by_id(&cards_of("claude_cards_todo.jsonl")).iter().map(|c| c.meta.tool.clone()).collect();
      assert_eq!(tools, ["Bash", "Bash", "Bash"]);
  }

  #[test]
  fn titles_and_kinds_by_tool_name() {
      assert_eq!(title_of("Bash", &json!({"command": "cargo test", "description": "Run"})), "cargo test");
      assert_eq!(title_of("Agent", &json!({"description": "Look around", "prompt": "…"})), "Look around");
      assert_eq!(title_of("Glob", &json!({})), "Glob");
      assert_eq!(kind_of("mcp__github__list"), ToolKind::Other);
      assert_eq!(kind_of("NotebookEdit"), ToolKind::Edit);
      assert_eq!(kind_of("WebSearch"), ToolKind::Fetch);
  }

  #[test]
  fn an_absent_or_null_tool_use_result_is_no_output_object() {
      // recorded: the sub-agent's nested Bash result in C3 has no tool_use_result key; its content is a string
      let nested = nested_result_of("claude_cards_subagent.jsonl");
      assert!(output_of(&nested, None).is_some_and(|t| !t.is_empty()));
      assert_eq!(raw_output_of("Bash", None), None);
      // unrecorded, written here: "tool_use_result": null with an empty content
      assert_eq!((output_of(&result_with_content(""), Some(&Value::Null)), raw_output_of("Bash", Some(&Value::Null))), (None, None));
  }
  ```
  In `crates/server/src/harness/claude_parser.rs`: `parses_tool_use_block_to_tool_use`, `tool_use_summary_is_truncated` and `tool_use_without_input_has_empty_summary` become one, `a_tool_use_block_is_left_to_the_cards` (`parse_events` of an `assistant` line with two `tool_use` blocks gives no event; a refusal on the same line still comes); the cut at 80 characters is part 1's plain line now (Task 3). `tool_use_fixture_keeps_text_blocks_and_tool_call_in_order` stays, its `ToolUse` entry removed: it is the parser's only check that text blocks keep their order around a call.

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib harness::`. Expected: FAIL, no `ToolCall` events.

- [ ] **Step 3: Write the tool call rules** as under Interfaces, one small function per line type, each under the line limit.

- [ ] **Step 4: Run the tests** — `cargo test -p smithagents-server --lib harness::`, `cargo test -p smithagents-server --test claude_harness`, and `cargo test -p smithagents-client --test e2e tool_using_turn`. Expected: PASS; the client's `tool_using_turn_is_saved_in_the_order_it_happened` passes unchanged, since the card's plain line is the old row's text (`Read: README.md`).

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): Claude Code's tool calls become tool call parts`.

---

### Task 14: Diffs

**Files:**
- Modify: `crates/server/src/harness/claude_cards.rs` (`patch_of_hunks`, `patch_of_new_file`, `edited`, and the result rule's diffs)
- Test: `crates/server/src/harness/claude_cards.rs`

**Interfaces:**
- Produces (private): `fn patch_of_hunks(path: &str, hunks: &[Value], created: bool) -> FilePatch`, `fn patch_of_new_file(path: &str, content: &str) -> FilePatch`, `fn edited(original: &str, old: &str, new: &str, all: bool) -> Option<String>`.
- The rules, applied at a successful result (`is_error` not true; a failed edit gets its error text and no diff):
  - **An `Edit`** (`tool_use_result` with `filePath`, `originalFile`, `oldString`, `newString`, `replaceAll`, `structuredPatch`): `_meta.diffs = [patch_of_hunks(filePath, structuredPatch, false)]`, and in `content`, after the output, `Diff { path: filePath, oldText: Some(originalFile), newText }` where `newText` is `edited(originalFile, oldString, newString, replaceAll)`, the first match replaced (every match when `replaceAll`); when `oldString` is not found, no `Diff` (the `FilePatch` stays).
  - **A `Write` of `type: "create"`:** `patch_of_new_file(filePath, content)` (`--- /dev/null`, `+++ <path>`, `@@ -0,0 +1,<n> @@`, each line of `content` with `+`; `n` its lines, a last newline adding none) and `Diff { path, oldText: None, newText: content }`.
  - **A `Write` of `type: "update"`:** `patch_of_hunks(filePath, structuredPatch, false)` and `Diff { path, oldText: Some(originalFile), newText: content }`.
  - **A `MultiEdit`** (where a version offers it): its input's `edits` applied in order to `originalFile` with `edited`, the `Diff` only when every one is found; the patch from `structuredPatch`.
  - **A `Bash` whose `tool_use_result` holds `bashEditDiff`** (read only when present): one `patch_of_hunks(filePath, hunks, created)` per entry of `files`, in order, in `_meta.diffs` (`created: true` gives `--- /dev/null`); `_meta.moreFiles = Some(moreFiles)` when above 0; no `Diff` and no "too large" item; `changedFiles`, `createdFiles` and `screened` are not read. A Bash result without it has no diff.
  - `patch_of_hunks`: `--- <path>` (or `--- /dev/null`), `+++ <path>`, then each hunk's `@@ -oldStart,oldLines +newStart,newLines @@` and its `lines`, each ending `\n`; `added` and `removed` counted from the lines beginning `+` and `-`; `positions: true`, `cut: false`.
  - A sub-agent's results carry no `tool_use_result`, so its edits give no diff.

- [ ] **Step 1: Write the failing tests** in `crates/server/src/harness/claude_cards.rs`:

  ```rust
  #[test]
  fn an_edit_carries_its_patch_and_the_whole_file_before_and_after() {
      let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
      let edit = &calls[2];
      assert_eq!(edit.meta.diffs.len(), 1);
      let patch = &edit.meta.diffs[0];
      assert!(patch.patch.starts_with("--- /work/app/a.txt\n+++ /work/app/a.txt\n@@ -2,7 +2,7 @@\n"));
      assert_eq!((patch.added, patch.removed, patch.positions), (1, 1, true));
      let diff = diff_of(edit);
      assert_eq!(diff.path, "/work/app/a.txt");
      assert_eq!(diff.old_text.as_deref().map(str::len), Some(71), "originalFile, whole");
      assert_ne!(Some(diff.new_text.as_str()), diff.old_text.as_deref());
  }

  #[test]
  fn a_new_file_s_diff_has_no_old_text_and_one_hunk_of_every_line() {
      let calls = last_call_by_id(&cards_of("claude_cards_edits.jsonl"));
      let create = &calls[4];
      let patch = &create.meta.diffs[0];
      assert!(patch.patch.starts_with("--- /dev/null\n+++ /work/app/notes.md\n@@ -0,0 +1,"));
      assert_eq!(patch.removed, 0);
      assert_eq!(diff_of(create).old_text, None);
      let update = &calls[5];
      assert_eq!(diff_of(update).old_text.as_deref().map(str::len), Some(4));
  }

  #[test]
  fn a_shell_edit_carries_one_patch_per_file_and_no_acp_diff() {
      let calls = last_call_by_id(&cards_of("claude_cards_shell_edits.jsonl"));
      let shell = calls.iter().find(|c| !c.meta.diffs.is_empty()).unwrap();
      assert_eq!(shell.kind, ToolKind::Execute);
      assert_eq!(shell.meta.diffs.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(), ["/work/app/calc.py", "/work/app/test_calc.py"]);
      assert!(shell.meta.diffs[1].patch.starts_with("--- /dev/null\n"));
      assert_eq!(shell.meta.diffs[1].added, 33);
      assert!(!shell.content.iter().any(|c| matches!(c, ToolCallContent::Diff(_))));
      assert_eq!(shell.meta.more_files, None, "moreFiles 0 is not kept");
      assert!(shell.raw_output.as_ref().unwrap().get("bashEditDiff").is_none());
      assert_eq!(calls.iter().filter(|c| c.meta.diffs.is_empty()).count(), calls.len() - 1, "the other Bash has no diff");
  }

  #[test]
  fn unrecorded_more_files_is_kept_and_a_failed_edit_has_no_diff() {
      // written here: the shell edit's result with "moreFiles": 2; an Edit result with is_error true
      assert_eq!(shell_with_more_files(2).meta.more_files, Some(2));
      let failed = failed_edit();
      assert!(failed.meta.diffs.is_empty() && !failed.content.iter().any(|c| matches!(c, ToolCallContent::Diff(_))));
  }

  #[test]
  fn unrecorded_a_multi_edit_applies_its_edits_in_order() {
      // written here, in a MultiEdit result's recorded Edit shape: two edits of one file
      assert_eq!(diff_of(&multi_edit()).new_text, "a = 2\nb = 3\n");
  }

  #[test]
  fn edited_replaces_the_first_or_every_match_and_says_when_none() {
      assert_eq!(edited("x x", "x", "y", false), Some("y x".into()));
      assert_eq!(edited("x x", "x", "y", true), Some("y y".into()));
      assert_eq!(edited("x x", "z", "y", false), None);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib harness::claude_cards`. Expected: FAIL, no diffs.

- [ ] **Step 3: Write the diff rules** as under Interfaces.

- [ ] **Step 4: Run the tests** — the command of Step 2. Expected: PASS.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): Claude Code's edits and shell edits carry their diffs`.

---

### Task 15: The to-do list, the plan and artifacts

**Files:**
- Modify: `crates/server/src/harness/claude_cards.rs` (the init line's facts; to-do, plan and artifact rules; `is_inside`)
- Test: `crates/server/src/harness/claude_cards.rs`

**Interfaces:**
- Produces (private): `fn is_inside(path: &Path, folder: &Path) -> bool` (by component; a path with a `..` component is never inside); `fn mime_of(path: &Path) -> Option<&'static str>`.
- **The init line** (`system` `init`): `cwd` is the agent's folder; `permissionMode` `"plan"` makes it a Plan turn.
- **The to-do list:**
  - `TaskCreate`: its `assistant` input (`subject`, `activeForm`) is kept by tool use id; a successful result's `tool_use_result.task.id` gives `Todo(Added { task_id, content: subject, active_form })`.
  - `TaskUpdate`: a result with `success: true` and `statusChange.to` of `pending`, `in_progress` or `completed` gives `Todo(Status { task_id: taskId, status })`; anything else gives nothing.
  - `TaskList`: a result whose `tool_use_result.tasks` is an array gives `Todo(Resync(entries))`, each task with a known `status` an entry `{content: subject, status, priority: medium, _meta.taskId: id}` (`blockedBy` not kept); the service keeps each entry's `activeForm` and writes nothing when nothing changed (decision 23).
  - `TodoWrite` (a version that offers it): its `assistant` input's `todos` gives `Todo(Replaced(entries))` (`content`, `status`, `priority: medium`, `_meta.activeForm`).
  - None of them makes a card.
- **The plan** (a Plan turn only):
  - A `Write` inside `<config>/plans/` (when the facts know `<config>`) is the plan only: no card, its path in no part. Any other Markdown `Write` (`.md` or `.markdown`) of a Plan turn, wherever it lands, the agent's folder included, and every one when `<config>` is not known, is the plan AND a normal `Write` card with its path and diff, made at its `assistant` line, and never an artifact (decision 319: no file a Plan turn changes is hidden).
  - In a Plan turn, a `Write`'s `content_block_start` makes no card (Task 13's start rule waits, since the path is not known until the input is read). The plan's `Write` inside `<config>/plans/`, at its `assistant` line, is kept (its `content`) and gives nothing; at a successful result it gives `Plan(PlanPart { form: Markdown, plan_id: the turn's first plan write's tool use id, content, path: None, meta.more: false })`. Its path is in no part, and its `rawInput`, `locations` and result are not kept.
  - Another `Write` of a Plan turn is a tool call, made at its `assistant` line.
  - `ExitPlanMode` (a version that offers it in `-p`): its input's `plan` gives the same `Plan` at its `assistant` line.
- **Artifacts:** a successful `Write` whose `tool_use_result.type` is `create`, whose `filePath` is inside the agent's folder, with no `..`, and whose extension is a document's (`.md`, `.markdown`, `.html`, `.htm`, `.pdf`, `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.svg`, `.csv`), gives `Artifact(ResourceLink { uri: "file://" + path, name: the file name, mime_type: mime_of, size: content's bytes, meta.relative_path: the path within the folder })`, after its tool call; the path is kept. A later successful `Write` to a kept path in the turn gives it again with the new size. `mime_of`: `text/markdown`, `text/html`, `application/pdf`, `image/png`, `image/jpeg`, `image/gif`, `image/webp`, `image/svg+xml`, `text/csv`.

- [ ] **Step 1: Write the failing tests** in `crates/server/src/harness/claude_cards.rs`:

  ```rust
  #[test]
  fn the_to_do_turn_adds_two_tasks_and_moves_them_to_done() {
      let todos = todo_changes(&cards_of("claude_cards_todo.jsonl"));
      assert_eq!(todos.len(), 6);
      assert!(matches!(&todos[0], TodoChange::Added { task_id, active_form: Some(_), .. } if task_id == "1"));
      assert!(matches!(&todos[1], TodoChange::Added { task_id, .. } if task_id == "2"));
      assert_eq!(statuses(&todos[2..]), [("1", InProgress), ("1", Completed), ("2", InProgress), ("2", Completed)]);
  }

  #[test]
  fn a_resumed_turn_resyncs_its_list_then_adds_to_it() {
      let todos = todo_changes(&cards_of("claude_cards_todo_resume.jsonl"));
      let TodoChange::Resync(entries) = &todos[0] else { panic!("the TaskList first") };
      assert_eq!(entries.iter().map(|e| (e.meta.task_id.as_deref(), e.status)).collect::<Vec<_>>(),
                 [(Some("1"), Completed), (Some("2"), Completed)]);
      assert!(entries.iter().all(|e| e.meta.active_form.is_none() && e.priority == Priority::Medium));
      assert!(matches!(&todos[1], TodoChange::Added { task_id, .. } if task_id == "3"));
  }

  #[test]
  fn unrecorded_todo_write_replaces_the_list() {
      // written here: an assistant line with TodoWrite {todos: [{content, status: "in_progress", activeForm}]}
      assert!(matches!(&todo_changes(&cards_of_lines(&lines))[..], [TodoChange::Replaced(e)] if e.len() == 1));
  }

  #[test]
  fn a_plan_turn_s_plan_write_is_the_plan_and_its_path_is_in_no_part() {
      let events = cards_of_with("claude_cards_plan.jsonl", TurnFacts { config_dir: Some("/config".into()) });
      let plans: Vec<&PlanPart> = plans_of(&events);
      assert_eq!(plans.len(), 1);
      assert_eq!((plans[0].path.clone(), plans[0].plan_id.clone()), (None, tool_use_id_of("claude_cards_plan.jsonl", "Write")));
      assert!(plans[0].content.starts_with('#'));
      assert_eq!(tools_of(&events), ["Bash"], "no card for the plan's Write or the ToolSearch");
      assert!(events.iter().all(|e| !format!("{:?}", part_json(e)).contains("/config")));
  }

  #[test]
  fn where_the_folder_is_unknown_or_spelled_otherwise_the_plan_s_write_is_a_card_too() {
      // the recorded plan: the plan, and its Write shown with its path
      for facts in [TurnFacts::default(), TurnFacts { config_dir: Some("/elsewhere/config".into()) }] {
          let events = cards_of_with("claude_cards_plan.jsonl", facts);
          assert_eq!(plans_of(&events).len(), 1);
          assert_eq!(tools_of(&events), ["Bash", "Write"]);
      }
  }

  #[test]
  fn a_plan_turn_s_markdown_write_in_the_agent_s_folder_is_the_plan_and_a_card() {
      // written here: a Plan turn's Write of Markdown inside the agent's folder, whether the
      // configuration folder is known or not: the plan, and a card with its path and diff
      for facts in [TurnFacts::default(), config()] {
          let inside = cards_of_with_lines(&plan_turn_write_inside(), facts);
          assert_eq!(plans_of(&inside).len(), 1);
          assert_eq!(tools_of(&inside), ["Write"]);
          assert!(artifacts_of(&inside).is_empty(), "no artifact");
      }
  }

  #[test]
  fn outside_a_plan_turn_a_write_into_the_plans_folder_is_a_card() {
      // the plan fixture's lines with permissionMode "bypassPermissions"
      let events = cards_of_with_lines(&not_plan_mode(), TurnFacts { config_dir: Some("/config".into()) });
      assert!(plans_of(&events).is_empty());
      assert_eq!(tools_of(&events), ["Bash", "Write"]);
  }

  #[test]
  fn a_new_document_in_the_folder_is_an_artifact_and_an_overwrite_is_not() {
      let links = artifacts_of(&cards_of("claude_cards_edits.jsonl"));
      assert_eq!(links.len(), 1, "notes.md is new; existing.md was there");
      assert_eq!((links[0].name.as_str(), links[0].uri.as_str(), links[0].mime_type.as_deref()),
                 ("notes.md", "file:///work/app/notes.md", Some("text/markdown")));
      assert_eq!(links[0].meta.relative_path, "notes.md");
  }

  #[test]
  fn a_heredoc_s_new_file_is_no_artifact() {
      assert!(artifacts_of(&cards_of("claude_cards_shell_edits.jsonl")).is_empty());
  }

  #[test]
  fn the_folder_is_tested_by_component() {
      assert!(is_inside(Path::new("/work/app/docs/x.md"), Path::new("/work/app")));
      assert!(!is_inside(Path::new("/work/app2/x.md"), Path::new("/work/app")));
      assert!(!is_inside(Path::new("/work/app/../x.md"), Path::new("/work/app")));
      assert!(!is_inside(Path::new("/config/plans/p.md"), Path::new("/config/plans/..")));
  }

  #[test]
  fn unrecorded_a_later_write_of_an_artifact_sends_its_new_size() {
      // written here from C2's create and update shapes: notes.md created (12 bytes), then updated (40)
      assert_eq!(artifacts_of(&events).iter().map(|l| l.size).collect::<Vec<_>>(), [Some(12), Some(40)]);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib harness::claude_cards`. Expected: FAIL.

- [ ] **Step 3: Write the rules** as under Interfaces.

- [ ] **Step 4: Run the tests** — the command of Step 2. Expected: PASS.

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): Claude Code's to-do tools, plan file and new documents become parts`.

---

### Task 16: Two options for a known host Claude Code, and the configuration folder

**Files:**
- Modify: `crates/server/src/harness/claude.rs` (`MIN_THINKING_DISPLAY_VERSION`, `MIN_TODO_TOOLS_VERSION`, `TurnOptions`, `turn_options`, `turn_line`, `config_folder_of`; `run_turn`'s host path builds its command with `self.command(..)` and starts it with `run::spawn`, in place of `self.spawn(..)`; `run_structured` keeps `spawn`)
- Test: `crates/server/src/harness/claude.rs`, `crates/server/tests/claude_harness.rs`, `crates/server/tests/sandbox_seam.rs`

**Interfaces:**
- Produces (`smithagents_server::harness::claude`):
  ```rust
  pub const MIN_THINKING_DISPLAY_VERSION: semver::Version = semver::Version::new(2, 1, 341);  // a const fn
  pub const MIN_TODO_TOOLS_VERSION: semver::Version = semver::Version::new(2, 1, 341);
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
  pub struct TurnOptions { pub thinking_display: bool, pub todo_tools: bool }
  impl ClaudeCodeHarness {
      /// What a turn at `place` gets: on the host, each option whose floor `self.version` is at or above;
      /// nothing in a container or any sandbox (a Strands Box turn does not know the version its program
      /// runs at), or when the version is unknown.
      pub fn turn_options(&self, place: &TurnPlace) -> TurnOptions;
  }
  /// `build_args(req)`, then `--thinking-display summarized` when `options.thinking_display`.
  fn turn_line(req: &TurnRequest, options: TurnOptions) -> Vec<String>;
  /// The configuration folder of a host turn's command: `CLAUDE_CONFIG_DIR` when the command sets it
  /// and it is not empty, else `HOME` joined with `.claude`, else `None`. Read from the command's own
  /// variables (`Command::as_std().get_envs()`: the command clears its environment and sets each one).
  fn config_folder_of(cmd: &Command) -> Option<PathBuf>;
  ```
  The floors are compared as `version >= &MIN_…`, never through `Version::parse(..).expect(..)`, which would add counted `expect_used` warnings.

  `run_turn`'s host path: `let options = self.turn_options(&req.place);`, `let mut cmd = self.command(turn_line(&req, options), &req.cwd, &req.env);`, then, when `options.todo_tools`, `cmd.env("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1")` (never through `fixed_env`, which `container_command_from` and `run_structured` read too); then `let facts = TurnFacts { config_dir: config_folder_of(&cmd) };` and `run::spawn(cmd, &req.cwd, WORD)`, the reader made with `ClaudeLines::new(facts)`. The container's and the sandbox's lines stay `build_args(&req)` and their readers get `TurnFacts::default()`: `turn_options` gives them nothing, and its test pins that. `build_args`, `build_structured_args` and `run_structured` do not change. A version below a floor and one not read are the same: no option.

  **Strands Box gets neither** (decision 282, amending 279 item 5 and 281 item 1). `sandbox_place` (`crates/server/src/service/sandboxes.rs`) builds a turn's run with `made_with: None`, so a box turn does not know the version its program runs at; the harness's own version is the host's, which a box pinned by mise to the version it was made with does not follow, and an older Claude Code may refuse an option it does not know, failing every turn. Small-fixes item 103 carries both switches for a box.

- [ ] **Step 1: Write the failing tests.** In `crates/server/src/harness/claude.rs`:

  ```rust
  #[test]
  fn a_host_turn_of_2_1_341_gets_both_and_an_older_or_unknown_version_neither() {
      for (version, want) in [(Some(Version::new(2, 1, 341)), TurnOptions { thinking_display: true, todo_tools: true }),
                              (Some(Version::new(2, 2, 0)), TurnOptions { thinking_display: true, todo_tools: true }),
                              (Some(Version::new(2, 1, 340)), TurnOptions::default()),
                              (None, TurnOptions::default())] {
          assert_eq!(harness_at(version.clone()).turn_options(&TurnPlace::Host), want, "{version:?}");
      }
  }

  #[test]
  fn a_container_and_every_sandbox_get_neither() {   // the box's own test, by its ruled name, is the seam test below
      // each sandboxed run built as `sandbox_place` builds it: `made_with: None`
      let h = harness_at(Some(Version::new(2, 1, 341)));
      assert_eq!(h.turn_options(&container_place()), TurnOptions::default());
      for kind in [SandboxKind::StrandsBox, SandboxKind::DockerSandboxes] {
          assert_eq!(h.turn_options(&sandbox_place(kind)), TurnOptions::default(), "{kind:?}");
      }
  }

  #[test]
  fn the_option_ends_the_turn_line_and_the_structured_line_is_unchanged() {
      let line = turn_line(&turn(None, None, None), TurnOptions { thinking_display: true, todo_tools: true });
      assert_eq!(line[line.len() - 2..], ["--thinking-display", "summarized"]);
      assert_eq!(turn_line(&turn(None, None, None), TurnOptions::default()), build_args(&turn(None, None, None)));
      // a_structured_command_line_is_what_it_was stays as it is
  }

  #[test]
  fn the_configuration_folder_is_read_from_the_command() {
      assert_eq!(config_folder_of(&command_with(&[("CLAUDE_CONFIG_DIR", "/config"), ("HOME", "/home/user")])), Some("/config".into()));
      assert_eq!(config_folder_of(&command_with(&[("CLAUDE_CONFIG_DIR", ""), ("HOME", "/home/user")])), Some("/home/user/.claude".into()));
      assert_eq!(config_folder_of(&command_with(&[])), None);
  }
  ```
  In `crates/server/tests/claude_harness.rs` (fake-claude with `FAKE_CLAUDE_ARGS_FILE`, `FAKE_CLAUDE_ENV_VALUES=CLAUDE_CODE_ENABLE_TODO_TOOLS` and `FAKE_CLAUDE_ENV_VALUES_FILE`):
  ```rust
  #[tokio::test]
  async fn a_turn_of_a_version_read_at_the_floor_is_given_both_and_one_unread_neither() {
      // ClaudeCodeHarness { version: Some(2.1.341), .. } over the wrapper: the args file ends with the option,
      // and the values file reads "CLAUDE_CODE_ENABLE_TODO_TOOLS=1\n"; ClaudeCodeHarness::new (no version): neither
  }

  #[tokio::test]
  async fn a_plan_turn_s_plan_reaches_the_events_without_its_folder() {
      // the plan fixture replayed, the request's env holding CLAUDE_CONFIG_DIR=/config
      let parts = parts_of(&collect(&env, req_with_env(env.dir.path(), &[("CLAUDE_CONFIG_DIR", "/config")])).await);
      assert!(parts.iter().any(|p| matches!(p, PartEvent::Plan(_))));
      assert!(parts.iter().all(|p| !format!("{}", part_json(p)).contains("/config")));
  }
  ```
  In `crates/server/tests/sandbox_seam.rs`:
  ```rust
  #[tokio::test]
  async fn a_box_turn_is_given_neither_option() {
      // `seam(&[])`: a Strands Box run with `made_with: None`, as `sandbox_place` builds it, and a harness
      // that has read 2.1.341, so the host's version is there to be misused
      let mut seam = seam(&[]);
      seam.harness = ClaudeCodeHarness { version: Some(Version::new(2, 1, 341)), ..ClaudeCodeHarness::new(fake_claude()) };
      collect(&seam).await;
      let calls = seam.fake.calls();
      let [FakeCall::TurnCommand { args, .. }] = calls.as_slice() else { panic!("one turn command was expected") };
      assert!(!args.iter().any(|a| a == "--thinking-display"));
      assert_eq!(lines_of(&seam.file("seam-env")), ["ONLY_THIS"], "no CLAUDE_CODE_ENABLE_TODO_TOOLS");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `cargo test -p smithagents-server --lib harness::claude` and `cargo test -p smithagents-server --test claude_harness`. Expected: compile errors, then failures. `cargo test -p smithagents-server --test sandbox_seam a_box_turn` passes from the start (no sandboxed line changes); it pins that none will.

- [ ] **Step 3: Write the options, the line and the folder** as under Interfaces.

- [ ] **Step 4: Run the tests** — the commands of Step 2 and `cargo test -p smithagents-server --test sandbox_seam`. Expected: PASS, every existing command-line test unchanged (their harnesses read no version).

- [ ] **Step 5: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 6: Commit** — `feat(server): a known Claude Code on the host is given the thinking text and the to-do tools`.

---

### Task 17: Each recorded turn, end to end

A daemon with fake-claude replaying each fixture: what `/chat` streamed is what a reload reads, and the configuration folder is in none of the daemon's fields.

**Files:**
- Create: `crates/client/tests/cards_e2e.rs` (its own `FakeClaude`, as `crates/client/tests/e2e.rs` has, with `FAKE_CLAUDE_CONTROL_DIR`'s `fixture` file to change the fixture between turns)
- Test: `crates/client/tests/cards_e2e.rs`

**Interfaces:**
- Consumes: Tasks 11 to 16; Task 9's route; the client's `messages`.

- [ ] **Step 1: Write the tests** (every daemon started with `FAKE_CLAUDE_VERSION=2.1.341 (Claude Code)` and `CLAUDE_CONFIG_DIR=/config` in its environment, `--claude-bin` fake-claude and `no_agy_or_codex`):

  ```rust
  #[tokio::test]
  async fn each_recorded_turn_reloads_as_it_streamed() {
      for name in CARDS_FIXTURES {
          // a fresh agent; the fixture set in the control dir; POST /chat {"text": "go"}; the SSE read whole
          let chunks = sse_json(&body);
          let rows = client.messages(agent.id).await.unwrap();
          for row in rows.iter().filter(|m| m.part.is_some()) {
              let mine: Vec<&Value> = chunks.iter().filter(|c| c["type"] == "data-part" && c["id"] == json!(row.id.to_string())).collect();
              if row.kind != Some(PartKind::Thought) {
                  assert_eq!(mine.iter().map(|c| c["data"]["rev"].as_u64().unwrap()).collect::<Vec<_>>(), (0..=row.rev).collect::<Vec<_>>(), "{name}");
                  assert_eq!(&mine.last().unwrap()["data"]["part"], row.part.as_ref().unwrap(), "{name}");
              }
          }
          for row in rows.iter().filter(|m| m.role == Role::Assistant) {
              assert_eq!(deltas_of(&chunks, "text-delta", row.id), row.text, "{name}");
          }
          for row in rows.iter().filter(|m| m.kind == Some(PartKind::Thought)) {
              let whole = get_whole(&client, agent.id, row.seq).await;
              assert_eq!(deltas_of(&chunks, "reasoning-delta", row.id), whole.part.unwrap()["text"].as_str().unwrap(), "{name}");
          }
          assert!(rows.iter().all(|m| !m.open), "{name}: nothing left open");
      }
  }

  #[tokio::test]
  async fn each_recorded_turn_makes_the_cards_the_design_draws() {
      // per fixture, the rows' (role, kind, text) in order:
      // thinking: user, thought "Thought for 2 s", the reply's text
      // thinking_omitted: user, thought "Thought for 1 s" whose whole part's text is "", the reply
      // edits (a sketch from the run's block order): user, thought, text, "Read: /work/app/a.txt",
      //        "Read: /work/app/existing.md", "Edit: /work/app/a.txt", thought, text, "Edit: /work/app/a.txt",
      //        "Write: /work/app/notes.md", "Write: /work/app/existing.md", "Artifact: notes.md" (the second
      //        Write starts before the first's result), text, "Bash: ls", "Bash: cat no-such-file" (failed),
      //        "Read: /work/app/big.txt", thought, the reply
      // subagent: user, "Agent: <description>", the reply: no row for the sub-agent's Bash
      // plan: user, thought, "Bash: …", "Plan", thought, the reply
      // todo then todo_resume on one agent: the second turn's to-do row starts from the first's two
      //        done tasks and ends "To-do: 4 of 4 done"; each Bash with bashEditDiff has one diff
      // shell_edits: Bash rows, one with two diffs and no artifact row
  }

  #[tokio::test]
  async fn the_plan_file_s_folder_is_in_none_of_the_daemon_s_fields() {
      // the plan fixture: in every data-part and data-thinking chunk, every part row (listed and whole)
      // and every message_updated event of a part row, no JSON string value starts with "/config";
      // the reply's text row keeps the model's own words, "/config/plans/" among them
      assert!(reply.text.contains("/config/plans/"));
      // the log is checked for the leak itself: a bare "/config" is in any git folder's ".git/config"
      assert!(!daemon_log.contains("/config/plans"));
  }
  ```
  The exact lists in `each_recorded_turn_makes_the_cards_the_design_draws` are read from the fixtures once Tasks 12 to 15 pass, and written into the test then.

- [ ] **Step 2: Run them** — `cargo test -p smithagents-client --test cards_e2e`. Expected: PASS once the lists are written; a failure is a mapping bug to fix in its task's module, with a test there.

- [ ] **Step 3: Run the full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`. Expected: `cargo test exit 0` and every other `… exit 0`.

- [ ] **Step 4: Commit** — `test(client): each recorded Claude Code turn streams and reloads as the same cards`.

---

## After the last task

- At the take-main with D7 and sandboxes plan 4, as after Task 10.
- The version floors stay 2.1.341 until a recording of an older Claude Code moves them; the constants are the only change then.
- A Strands Box turn gets neither option until a later plan keeps the version an agent was made with and gives a box turn that version (small-fixes item 103); nothing here depends on it.
