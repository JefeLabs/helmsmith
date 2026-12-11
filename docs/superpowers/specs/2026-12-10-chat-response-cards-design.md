# The chat's response cards: a reply as typed parts in ACP's shapes (design)

**Status, 2026-12-10: approved by the owner (at `7bbae9e6`).** Written against `main` at `4d45436a`, on `feat/chat-cards`. It carries out
decision 274 and its amendment: the daemon keeps each reply as typed parts in the Agent Client Protocol's (ACP's)
shapes, streams them live and stores them, and the native chat draws one card per part kind. There are seven cards
the owner named (text, tool call, diff, thinking, plan, to-do and artifact) and an eighth, the daemon's notice
(decision 275).

The coordinator's rulings are decision 275 and the owner's answers decision 276; section 9 sums them up. The two
recordings (Claude Code 2.1.341 and agy 1.5.25, `.superpowers/roadmap/recordings/cards/FINDINGS.md`) are folded in, as
decision 277 rules, with its amendment after two fields the first summary missed (in decision 278). The owner
approved the design (decision 278); cards plan 1 is planned in two parts (decision 279).

**Changed since the owner's answers, from the recordings:**
- **agy shows no diff cards.** Its stream names only the file it edits, never the text, so its edits are tool cards.
- **The to-do card needs a switch the daemon turns on.** Claude Code offers no to-do tool unless the daemon sets
  `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` for the turn.
- **The plan comes from the plan file.** In Plan mode Claude Code writes its plan to a file in its own configuration
  folder; that write becomes the plan card. There is no plan-approval tool in this mode.
- **Edits made through shell commands show a diff too, when Claude Code reports one.** When the agent changes a file
  with a shell command (`cat >> file`) instead of its edit tools, Claude Code's result can carry the change, and the
  command card then shows it as a diff. When it does not, the card is a command card with no diff.

It builds on the native chat design (`docs/superpowers/specs/2026-12-10-native-chat-design.md`, on `feat/chat-native`)
and its first plan, which a builder is carrying out. It replaces that design's minimal tool rows (its section 6),
narrows its artifacts (section 7) to the document tab, and takes ExitPlanMode's plan from it (section 3 here). Calls
the designer made are marked **[designer's call]** and listed in section 10, so the owner can check them.

The owner's words, in order: "we also need different display cards for chat responses"; "tool calls, diffs, thinking
and plans as separate cards, artifacts"; "use ACP shapes, add Copilot as a fourth program"; "we need to check Codex,
Copilot, Claude, and AGY"; "Shouldn't we supoprt todo card as well?".

## 0. What is true today

**What a turn produces.** The harness turns each program's lines into `HarnessEvent`s (`crates/server/src/harness/mod.rs`):
- text (`TextBlockStarted`, `AssistantText`);
- `ToolUse { name, summary }`;
- the turn's end, failure, usage, rate-limit readings, a refusal and sign-in readings.

There is no thinking event, no tool result, no diff, no to-do and no plan.

**What the Claude Code parser skips** (`harness/claude_parser.rs`):
- `thinking` blocks and `thinking_delta`;
- the `input_json_delta` of a tool's input;
- every `user` line, so `tool_result` and `tool_use_result` are never read;
- the stream events of sub-agents (`parent_tool_use_id` set).

A `tool_use` keeps only its name and a summary: the first of `command`, `file_path`, `path`, `pattern`, `url` and
`description` in its input, cut at 80 characters.

**What is stored** (`service/turn.rs`):
- The text before each tool call is saved as one `assistant` message.
- Each tool call is a `tool` message, `"Name: summary"`.
- What a sandbox says after a turn (for example that its commits were not put on the person's branch) is a `tool`
  message too, masked whole (`service/sandboxes.rs`, after the turn's own messages and before its end state).
- The `messages` table (`migrations/0001_init.sql`) has `id`, `agent_id`, `seq`, `role`, `text` and `created_at`.
- `ChatMessage` (`crates/core/src/agent.rs`) has the same fields.
- A message is never changed after it is stored. `message_appended` is the only event about messages.

**The chat stream** (`POST /v1/agents/{id}/chat`, `api/repos_agents.rs`, `ui_stream.rs`):
- It is the Vercel AI SDK's UI message stream over SSE: `start`, `start-step`, `text-start`, `text-delta`,
  `text-end`, `finish-step`, `finish`, `error`, then `[DONE]`, with `: keep-alive` every 15 s.
- Every text has the one id `"t1"`.
- Text reaches it through the per-agent `DeltaHub` (`crates/server/src/events.rs`, a broadcast of the daemon's own
  `TurnDelta { agent_id, message_id, text }`). A receiver that falls behind ends the stream with "The stream fell
  behind; the full reply will appear when the agent finishes."
- Core's `EventKind::TurnDelta` exists, but the daemon publishes it nowhere (only tests build it), so no delta
  reaches the events socket.

**Who reads stored messages, and how:**
- `GET /v1/agents/{id}/messages` (the app, the React page, the TypeScript sibling).
- Polish's transcript seed (`polish.rs`, `seed_from_transcript`) and the intents' `load_messages`
  (`intents/lifecycle.rs`) take only `user` and `assistant` rows, as the conversation.
- The React page's history (`web/src/history.ts`) drops `tool` rows. The first native chat holds `tool` rows and
  draws none of them (its plan, rule 7).

**Masking** (`secrets/mask.rs`, `masked_events`):
- Every event is masked before anything reads it.
- Assistant text streams through a held suffix, so a value split across two deltas is still masked.
- Tool names and summaries, result text and failure messages are masked whole.
- The masker's `take` names every event kind with no catch-all arm, so a new kind does not compile until it is
  decided whether it holds text an agent wrote.

**Readers of the chat stream:**
- the native chat's reader (`Client::chat`, the first native chat plan's Task 1), which skips any chunk `type` it
  does not know;
- the React page in `web/`, through the `ai` package's `useChat` (`ai` 7.0.181 in `web/package.json`), pinned by
  `web/src/contract.test.ts` against `crates/server/tests/fixtures/ui_stream_golden.sse`.

**Agent programs:**
- **Claude Code** is the only program on `main`.
- **agy's adapter** is on `feat/agy` (not merged). Its parser (`harness/agy_parser.rs` there) maps a `tool` step's
  first line to `ToolUse` with a summary of its `parameters`, and nothing else of the step.
- **Codex** is parked. **Copilot** is not a program yet (decision 274).

**What the UI kit offers** (gpui-component 0.11.0, as pinned):
- `diff`: a read-only, virtualized view of a unified patch. `DiffFile::parse_with(patch, DiffParseOptions)` needs
  `---` and `+++` headers (or `diff --git`) and numbered hunk headers. `truncated_hunks(true)` accepts hunks cut at a
  size limit.
- `Attachment`: an icon or media, a name, actions and a click.
- `Collapsible`, `Accordion`, `Spinner`, `Shimmer`, `Checkbox`, `Tag`, `Badge`.
- `TextView` with code highlighting.

**Other facts:**
- `similar` 2.7.0 is already in `Cargo.lock`, pulled in by another crate.
- Claude Code's `--thinking-display <display>` is a hidden option: `claude --help` (2.1.341) does not list it, but
  2.1.341 takes it (recorded, section 3).
- A container turn's Claude Code has no version the daemon read (`ClaudeCodeHarness::for_binding` sets
  `version: None`), nor does a sandbox that brings its own program (`runs_its_own_program`).
- The daemon builds each turn's environment (`child_env.rs`), with `CLAUDE_CONFIG_DIR` when the runtime's sign-in
  names a configuration folder, so it knows the folder Claude Code writes its plan files into.

**What the recordings showed** (`.superpowers/roadmap/recordings/cards/FINDINGS.md`, with its correction at the end;
Claude Code 2.1.341 on Opus, 17 runs; agy 1.5.25, one run; decision 277 and its amendment). The runs left out user
settings and MCP servers, which the daemon's own turn line loads, so "not offered" below holds for those runs; a
person's settings may change it.
- **Thinking:** with `--thinking-display summarized`, `thinking_delta` carries text; without it the block is empty
  (only its signature). The cost is the same, and it works with `--resume` and `--effort high`. A
  `{"type":"system","subtype":"thinking_tokens","estimated_tokens":N,"estimated_tokens_delta":n}` event streams while
  the model thinks, text or not. An `assistant` line with a thinking block carries `thinking_duration_ms`. Which older
  version first takes the option was not tested.
- **Edits:** `Edit`'s result carries `structuredPatch` (3 lines of context) and `originalFile`, the whole file before.
  `Write`'s result is `{type: "create" | "update", filePath, content, structuredPatch, originalFile}`, with
  `originalFile: null` and no hunks for a create. 2.1.341 offers no `MultiEdit`.
- **Bash:** a success's result is `{stdout, stderr, interrupted, isImage, noOutputExpected}`; a failure's
  `tool_result` has `is_error: true` and its `tool_use_result` is a string (`"Error: Exit code 1\n…"`). Two calls in
  one message returned their results out of order. One `tool_use_result` was `null` (a sub-agent's call seen from the
  parent), so none may be assumed an object.
- **A Bash call that changed files** carries `bashEditDiff`: `{files: [{filePath, hunks: [{oldStart, oldLines,
  newStart, newLines, lines}]}], moreFiles, changedFiles, screened}`. The hunks have `structuredPatch`'s shape, with no
  whole texts. The program's strings say these come only when a `bashEditDiffEnabled` user setting is on, yet these
  runs got them with user settings left out, so they may come or not. `moreFiles` above 0 and `screened: true` were
  never recorded.
- **Read:** `{type: "text", file: {filePath, content, numLines, startLine, totalLines}}`; a 3,000-line file came back
  whole.
- **The tool list** had no Glob, Grep, TodoWrite, ExitPlanMode or WebFetch; `ToolSearch` loads deferred tools.
- **To-do:** no to-do tool exists by default. `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` adds `TaskCreate`, `TaskGet`,
  `TaskList` and `TaskUpdate` as deferred tools. `CLAUDE_CODE_ENABLE_TASKS=1` adds nothing visible. TodoWrite was not
  offered. Unasked, the model used no to-do tool even with the switch on (T3), so the switch costs nothing unused.
  `TaskList`'s `tool_use_result` is structured, `{tasks: [{id, subject, status, blockedBy}]}`; only its
  `tool_result` content is text.
- **Plan mode:** no ExitPlanMode. The model writes its plan with `Write` into `<configuration folder>/plans/<slug>.md`
  (a `create`, the whole Markdown in `content`), changes nothing in the agent's folder, and ends with a summary.
- **Sub-agents:** the tool is `Agent`; the sub-agent's calls carry `parent_tool_use_id`; `system` events
  `task_started`, `task_progress`, `task_updated` and `task_notification` tell its progress.
- **Shell edits:** asked for code and a test, the model wrote the files with Bash heredocs (`cat >> calc.py`), not
  `Edit` or `Write` (T3), and each such result carried `bashEditDiff`.
- **agy:** the step lines name the tools `read_file`, `edit_file` and `write_file` (not the init list's names);
  `tool_info.parameters` holds only `{"Path": "<absolute path>"}` on every edit and write; `tool_info.output` exists
  only for `read_file` (`"10 lines, 71 bytes"`); a failed edit is `state: "ERROR"` with `tool_info.error {type,
  message}`; DONE lines add `duration_seconds`. Two edits asked "in one call" were two `edit_file` steps.

## 1. The parts vocabulary

**One stored message per card** [designer's call]. A reply is still a series of messages in `seq` order, but each
message is one part, with a `kind` and, where the kind has structure, a `part` in ACP's shape.
- A card stays where it started, and a reply's order is the order of its `seq`s.
- The first chat's reads, its per-agent `seq` and its `whole_through` rule keep working.
- A part that changes after it is stored (a tool call's status and output, the to-do list) changes its own row
  (section 4).

| Card | `kind` | `role` | ACP shape | `part` holds |
|---|---|---|---|---|
| Text | `text` | `assistant` | `agent_message_chunk` with a `text` block | nothing: the text is the message's `text` |
| Thinking | `thought` | `tool` | `agent_thought_chunk` with a `text` block | `{ text, durationMs, estimatedTokens? }` |
| Tool call | `tool_call` | `tool` | `tool_call`, kept current by `tool_call_update` | the whole `ToolCall` (below) |
| Diff | `tool_call` | `tool` | a `tool_call` whose `content` holds `diff` items | the same `ToolCall` |
| Plan (a proposal) | `plan` | `tool` | `plan_update` with `plan.type: "markdown"` (`planId`, `content`, `path`) | that `plan` object, with `path: null` for Claude Code (section 3) |
| To-do (the live checklist) | `todo` | `tool` | `plan { entries }` | `{ entries: [PlanEntry] }` |
| Artifact | `artifact` | `tool` | a `resource_link` content block | the `ResourceLink` |
| Notice (the daemon's own sentence) | `notice` | `tool` | `notice` (decision 275) | the sentence, in ACP's field for it, and `_meta.source: "sandbox"` |

**The notice** is not a program's output: it is what the daemon itself tells the person during a turn. Today the only
one is a sandbox's sentence after a turn; it becomes a `notice` row in place of its plain `tool` row. ACP's `notice`
update's own fields are confirmed with the other names below; what the card needs is the sentence.

**The rule for a reader that knows no kinds** [designer's call]. Only `kind: text` rows are `user` or `assistant`, and
their `text` is the conversation, as today. Every other kind is stored as `role: tool`, and its `text` holds a plain
line (section 4), never the thought, the plan or the output. So polish's seed, the intents' `load_messages`, the React
page and the first native chat see exactly what they see today: the answer's text, and `tool` rows they skip. A
reader that wants a plan or a thought reads the kinds: the native chat's modes plan reads the `plan` part (decision
275). The cost: a Create intent or a polish seeded from a Plan-mode reply gets the reply's text and not the plan's
Markdown, until that reader is taught the `plan` kind (a later choice, not this design's).

**The diff is drawn from a tool call, not stored apart.** ACP puts a diff inside the tool call that made it, so a
`tool_call` with `_meta.diffs` (it changed a file and its change is known) is drawn as a diff card; any other is drawn
as a tool card. `_meta.diffs` may be on any tool call, an execute one too (a shell edit, section 3; decision 279). The
owner's "diffs as separate cards" is met in the drawing, and the store keeps ACP's nesting.

**The user's messages** stay `kind: text`, `role: user`.

**The shapes.** Field names are ACP's own (camelCase); `_meta` holds what is ours.

```text
ToolCall {
  toolCallId,                  // the program's id (Claude Code's tool_use id; agy's step index; Codex's item id)
  title,                       // one line: the command, the path, the pattern (today's summary, at most 1 KiB)
  kind,                        // read | edit | delete | move | search | execute | think | fetch | switch_mode | other
  status,                      // pending | in_progress | completed | failed
  rawInput?, rawOutput?,       // bounded and masked (section 4)
  content: [ { type: "content", content: ContentBlock }   // text output
           | Diff ],                                       // one per changed file whose texts both fit (below)
  locations: [ { path, line? } ],                          // at most 20
  _meta: { tool: "Bash", endedWithTurn?: true, more: bool,
           diffs?: [ FilePatch ],                          // one per changed file whose change is known; what the card draws
           moreFiles?,                                     // files the program changed but did not report (a shell edit)
           diffsFolded?: { files, added, removed } }       // FilePatches folded away to fit a bound, summed (below)
}
Diff {                         // ACP's own shape, with nothing of ours in it (decisions 275 and 277)
  type: "diff",
  path,                        // absolute, as ACP asks
  oldText,                     // the whole text before; null for a new file
  newText                      // the whole text after; always present and never cut
}
FilePatch {                    // ours, in the tool call's _meta
  path,
  patch,                       // a unified diff of this one file, as the kit's Diff parses it
  added, removed,              // the counts, always whole
  cut,                         // the patch was cut at its bound (section 4)
  positions,                   // false when the hunks' line numbers are not the file's (texts that are only a region)
  textsOmitted?                // true when the file's Diff was left out because a text was too large
}
PlanEntry { content, priority: high | medium | low, status: pending | in_progress | completed,
            _meta: { activeForm?, taskId? } }
ResourceLink { type: "resource_link", uri, name, mimeType?, title?, size?, _meta: { relativePath } }
```

**The diff's texts** (decision 275, item 2, and the coordinator's ruling on texts over 16 KiB):
- **When both texts are under 16 KiB,** the tool call's `content` carries ACP's `diff` item `{path, oldText,
  newText}`, whole.
- **When either text is 16 KiB or more,** there is no `diff` item for that file. The tool call keeps the path in its
  `locations`, carries a `content` text item "The change is too large to show here.", and its `FilePatch` has
  `textsOmitted: true`.
- **A text is never cut, emptied or nulled to fit.** An ACP client may apply or accept a diff, and a cut `newText`
  taken as the file's whole new text would cut the file. An empty `newText` means the file was emptied, and a null
  `oldText` means a new file.
- **The card draws from `_meta.diffs` in both cases,** so the folded card looks the same, with its counts.
- A new file has `oldText: null`.
- What the texts hold for each program is in section 3.
- A program that reports a change as hunks with no whole texts (Claude Code's `bashEditDiff`, section 3) gets a
  `FilePatch` per file and no `Diff`, since ACP's `Diff` needs the whole texts.
- A program that reports a changed file with neither texts nor hunks (Codex's `file_change`, agy's `edit_file` and
  `write_file`) gets neither a `Diff` nor a `FilePatch`: its tool call carries the paths in `locations` (and, for
  Codex, the change kinds in `_meta.changes`).
- When a program gives two texts and no patch (an ACP program), the daemon makes the patch and the counts from the
  texts, whatever their size, before it decides whether to keep the `Diff`, with `similar` (already in the lock, as a
  direct dependency).
- The kept texts are masked as the patch is (section 4).

**Four names to confirm at the plan's pre-flight** against ACP's release `schema.json`:
- that `diff.oldText` may be null, which decision 275 relies on;
- whether `ToolCallLocation.line` is counted from 1;
- the exact fields of `plan_update`'s `"markdown"` and `"items"` forms;
- the fields of the `notice` update.

The documentation pages, read on 2026-12-10, say:
- `plan_update` exists (gated by the client's `plan` capability);
- a `plan` update replaces the whole list;
- `ToolCall` requires only `toolCallId` and `title`;
- `_meta` is allowed on every object.

**`terminal` content is never stored** [designer's call]. ACP's `{ type: "terminal", terminalId }` points at a terminal the
client made for the agent (`terminal/create`); the daemon makes none and, as an ACP client, advertises no `terminal`
capability, so an agent sends its output as `content`. Claude Code's Bash output is mapped to a `content` text block.
If a program sends a `terminal` item anyway, the mapper drops it and sets `_meta.terminalDropped: true`, and the card
says "Output was shown in a terminal and is not kept".

**Ids.**
- Each part's id is the `MessageId` it is stored under. The daemon makes the id when the part begins, so a live part
  and its stored row share it [designer's call].
- `toolCallId` stays the program's own, used to match its later updates.

**A revision per row** [designer's call]. A row's `rev` starts at 0 and goes up by one with each change of its part. Every
carrier of a part carries its `rev`: the stream chunk, `message_appended`, `message_updated`, a list row and the
whole-row read. One rule for every reader: **a part is replaced only by the same row's part with a higher `rev`**. An
equal `rev` is the same state, and a lower one is dropped. So a late `message_appended` (rev 0, running) never puts a
completed card (rev 2) back to running, whatever order the stream, the events and a read arrive in. `updated_at` is
for the card's duration only, never for order.

**Two forms of a part** [designer's call]:
- **The whole form** is the stored part, within the store's bounds (section 4).
- **The folded form** is what a list row, an event and a stream chunk carry: at most 4 KiB. When the whole fits, the
  folded form is the whole, with `_meta.more: false`. Otherwise it is cut as below, with `_meta.more: true`:

  | Kind | Its folded form when the whole is over 4 KiB |
  |---|---|
  | Tool call | the title cut to 256 characters, the kind, the status, the first 5 locations, the diffs' paths and counts (no texts, no patch) as many as fit and the rest summed (below), and the last 5 lines of a text output, each cut to 200 characters |
  | Thought | `durationMs`, `estimatedTokens` and no text |
  | Plan | `planId`, `path`, and the Markdown's first 3 KiB, cut at a line's end |
  | To-do | the counts (done, in progress, all) and the first entries that fit, each `content` cut to 200 characters |
  | Artifact | always whole: `uri` and `name` are at most 1 KiB each when stored |
  | Notice | always whole: the sentence is the daemon's, at most 1 KiB |

  A folded diff still shows its counts on its line: the counts are never left out (decision 276).

  **A tool call's diffs, when they do not all fit** (decision 280, item 2). A call may change many files (a shell edit
  can report dozens), so the fold's last step keeps the first `FilePatch`es that fit, measured in bytes, and sums the
  rest into one summary, `_meta.diffsFolded: {files, added, removed}`. The card draws it as "and N more files, +a −r",
  so every count survives in sum: the kept diffs' counts plus the summary's equal the whole's. The summary is apart
  from `moreFiles`, which counts files that came with no counts at all. With it, the folded form stays under 4 KiB for
  any number of files, whatever their paths.

- A card drawn open whose folded form has `more: true` reads the whole row once from a new route,
  `GET /v1/agents/{id}/messages/{seq}`, and keeps it by `seq` and `rev`. A plan or to-do card is open by default, so
  a long one reads its whole row when it is first drawn.

## 2. The wire: how parts travel on `/chat`

**Ruled (decision 275, item 1, the designer's pick): the parts travel inside the UI message stream.**
- Text keeps `text-start`/`text-delta`/`text-end`, with the part's id in place of `"t1"`.
- Thinking uses the same stream's `reasoning-start`/`reasoning-delta`/`reasoning-end`. While a thought runs, its
  token count from `thinking_tokens` comes as `{"type":"data-thinking","id":"<thought's id>","data":
  {"estimatedTokens":240},"transient":true}`, at most every 500 ms [designer's call]. It is drawn and never kept by
  the reader; the stored thought keeps the last count. Whether `ai` 7.0.181 honours `transient` is checked with the
  `data-*` question below.
- Every structured part (a tool call, the to-do list, a plan, an artifact, a notice) is one data chunk,
  `{"type":"data-part","id":"<message id>","data":{"seq":7,"rev":0,"kind":"tool_call","part":{…folded…}}}`.
- Each change of a part sends its folded form again under the same id with its new `rev`, and the reader replaces
  what it holds for that id by the rule of section 1. The stream never sends ACP's partial `tool_call_update`: the
  daemon merges each update into the whole and sends the result, so a reader needs no history.
- `start`, `finish`, `error`, `[DONE]`, the keep-alive and the lag rule do not change.

```text
data: {"type":"reasoning-start","id":"m1"}
data: {"type":"reasoning-delta","id":"m1","delta":"The test fails on a leap day..."}
data: {"type":"reasoning-end","id":"m1"}
data: {"type":"text-start","id":"m2"}
data: {"type":"text-delta","id":"m2","delta":"Let me run the tests."}
data: {"type":"text-end","id":"m2"}
data: {"type":"data-part","id":"m3","data":{"seq":7,"rev":1,"kind":"tool_call","part":{"toolCallId":"toolu_01","title":"cargo test","kind":"execute","status":"in_progress",…}}}
data: {"type":"data-part","id":"m3","data":{"seq":7,"rev":2,"kind":"tool_call","part":{…,"status":"completed",…}}}
```

Text and thought deltas carry no `rev`: they are the live form of a row that is stored once, whole, when it ends, and
the stored row replaces the live text by the swap rule (section 5).

Each chunk stays far under the client's 1 MiB event bound: the folded form is at most 4 KiB.

**Why this rather than ACP's own `session/update` notifications on the wire:**
- **The readers keep working on the day the daemon changes.** The native reader skips types it does not know, so
  the first native chat draws text as before until the cards plan teaches it the new chunks. The React page and its
  contract test keep their framing.
  - Unverified: whether `ai` 7.0.181's reader keeps a `data-*` chunk it was not told about, and replaces one by id.
    It is not a merge gate (decision 279): nothing in the app serves `web/`'s build, the shipped reader is the native
    client, and the web contract test stays outside the full check.
  - The native reader replaces by id because this design defines it so.
- **ACP's envelope does not fit a daemon route.** ACP is JSON-RPC between a client and an agent over a pipe: a turn
  is a `session/prompt` request whose response carries the `stopReason`, and its updates are notifications in
  between. `/chat` is an HTTP POST answered by a stream. Carrying ACP's envelope would need its framing for the end,
  the error and the keep-alive invented anyway.
- **The payloads are ACP's either way.** What a card reads is the same `ToolCall`, `PlanEntry` and `ResourceLink`,
  so an ACP program (Copilot, `agy acp`) maps across field by field, and the app's types are ACP's.

**The cost:** two vocabularies on one wire, the SDK's envelope and ACP's payloads. ACP's `agent_thought_chunk` is
spelled the SDK's way (`reasoning-delta`), since both are streamed text.

**The alternative, not taken:** the stream becomes NDJSON or SSE of ACP `SessionUpdate` objects (`{"sessionUpdate":
"tool_call", …}`), with our own lines for the end and the error. One vocabulary, but a breaking change for both
readers on the same day.

**Events for every other reader** [designer's call]:
- A turn the chat did not start (an intent's run, another window) has no stream. Its cards arrive by events.
- `message_appended` carries the new row in its folded form.
- A new `message_updated` carries a changed row: a tool call's status or output, the to-do list, an artifact's size,
  or a row closed at the turn's end.
- Thinking and text deltas stay off the events socket: the daemon publishes no delta there today (section 0).

## 3. Mapping each program's output

### Claude Code (stream-json), in this design's first daemon plan

| Program line | Part |
|---|---|
| `stream_event` `content_block_start` of a `thinking` block | a thought begins (its id made) |
| `thinking_delta` | the thought's text, streamed as `reasoning-delta` |
| `content_block_stop` of that block | the thought is stored (`kind: thought`), with its duration and its last token count; the duration is the `assistant` line's `thinking_duration_ms` when present, else the time between the block's start and stop |
| `system` `thinking_tokens` (`estimated_tokens`) | the running thought's counter ("Thinking… ~240 tokens"), sent as a transient chunk (section 2); it comes whether or not text does |
| `assistant` `thinking` block with text, when no deltas came | the thought, stored whole |
| a thinking block with empty text (display omitted, only a signature) | a thought with no text: the card says "Thought for 4 s · ~240 tokens" and cannot open |
| `content_block_start` of a `tool_use` block (main agent only) | a tool call, `pending`, titled with the tool's name, stored at once [designer's call: a long Write streams its input for a minute, and the card shows it]. Not for a `Write` in a Plan turn, which waits for its input (the plan, below) |
| `assistant` `tool_use { id, name, input }` | that tool call gets its `title`, `kind`, `locations` and `rawInput`, `in_progress` (the turn skips permissions, so it runs at once) |
| `user` `tool_result { tool_use_id, content, is_error }` with `tool_use_result` | `completed` or `failed`, matched by `tool_use_id` (results come out of order); `content` and `rawOutput` from them. A `tool_use_result` is never assumed an object: a failed Bash's is a string, kept as the output text, and one may be `null` |
| `Edit`/`Write` result (`filePath`, `originalFile`, `structuredPatch` with hunks `oldStart`, `oldLines`, `newStart`, `newLines`, `lines`) | one `FilePatch` for `filePath`, and its `Diff` when both texts are under 16 KiB (below) |
| `Bash` result with `bashEditDiff` (a heredoc, `cat >> file`, `sed -i` that changed files) | an execute tool card with the command and its output, and one `FilePatch` per reported file in its `_meta.diffs`, so it is drawn as a diff card (below). No ACP `Diff` |
| `Bash` result without `bashEditDiff` | an execute tool card with no diff: the daemon does not read commands for edits |
| `TaskCreate`, `TaskUpdate` (2.1.341 with the to-do switch) | the to-do part, one entry added or changed (below). No tool card |
| `TaskList` | the to-do part resynced from its structured result (below). No tool card |
| `TaskGet`, `ToolSearch` | nothing: they read or load tools and change nothing [designer's call] |
| `TodoWrite` (a version that offers it) | the to-do part, the whole list replaced: `content`, `status` as given, `priority: medium`, `activeForm` in `_meta`. No tool card |
| a Plan turn's `Write` of its plan file (below) | the plan part. No tool card, no diff, no artifact |
| `ExitPlanMode` (a version that offers it in `-p`; 2.1.341 does not) | the plan part from its plan text. No tool card |
| `Agent` (the sub-agent tool) | a tool card, kind think, titled with its `description`; its result's `content` (the sub-agent's report) is its output, and `totalToolUseCount` and `totalDurationMs` its folded detail |
| a `tool_use` or `tool_result` with `parent_tool_use_id` set | nothing: a sub-agent's steps are not this agent's cards. Its nested results carry no `tool_use_result`, so a sub-agent's edits give no diff |
| `system` `task_started`, `task_progress`, `task_updated`, `task_notification` | nothing in cards plan 1: the `Agent` card's own call and result say when it starts and ends [designer's call]. `task_notification`'s `output_file` is never stored |
| `system` `status` (`requesting`) | nothing |
| text, `result`, failures | as today |

**Kinds by tool name** [designer's call]:
- `Read` → read;
- `Edit`, `Write`, `NotebookEdit` (and `MultiEdit` where a version offers it) → edit;
- `Bash`, `BashOutput`, `KillShell` → execute;
- `Grep`, `Glob` → search;
- `WebFetch`, `WebSearch` → fetch;
- `Agent` (and `Task` in older versions) → think;
- an `mcp__…` tool and anything else → other.

`locations` come from `file_path` or `path`.

**The diff of an Edit or a Write** (as recorded; what the texts hold is the designer's call):
- **A Write of `type: create`** maps straight to `{ path: filePath, oldText: null, newText: content }`. Its patch is
  one hunk of all lines added, from `content` (its `structuredPatch` is empty).
- **A Write of `type: update`:** `oldText` is `originalFile`, `newText` is `content`.
- **An Edit:** `oldText` is `originalFile`, the whole file before. `newText` is `originalFile` with the input's
  `old_string` replaced by its `new_string` (every match when `replace_all`). The whole file, not the region, because
  Claude Code reports the file before, and a whole file is what ACP's "content after modification" reads as.
- **A MultiEdit,** where an older version offers it, applies its edits in order the same way. 2.1.341 has none; asked
  for two changes in one call, the model made one Edit.
- The `Diff` is kept only when both texts are under 16 KiB (section 1); a larger change carries the "too large"
  text item instead.
- The `FilePatch`'s `patch` is `structuredPatch` written as a unified diff (3 lines of context), with `---` and `+++`
  headers for `filePath`. `positions` is true. It is made whatever the texts' size.
**The diff of a shell edit** (decision 277, item 6, as amended in decision 278). Asked for code and a test, the model
wrote both with Bash heredocs, and each such result carried `bashEditDiff`.
- **Each file in `files`** becomes one `FilePatch` in the Bash call's `_meta.diffs`: its `hunks` written as a unified
  diff with `---` and `+++` headers for `filePath`, the counts from the hunks' lines, masked and bounded as any patch
  (section 4). `positions` is true.
- **No ACP `Diff`:** no whole texts come, so the call carries none, and no "too large" text item either.
- **`moreFiles` above 0** is kept as `_meta.moreFiles`, and the card adds "and N more files". `screened: true` draws
  nothing special. Neither was recorded.
- **Read only when present.** The program's strings tie these diffs to a `bashEditDiffEnabled` user setting, yet the
  runs got them with user settings left out; a Bash result without the field is an execute card with no diff. So shell
  edits show a diff when Claude Code reports one.
- **The card** is still the command's: its line says Run and the command, with the counts at the right; opened, it
  shows the command and its output, then the patches.
- A file a shell command creates is still no artifact (decision 276).

**The to-do list** (decision 277, item 2, amending 275, and its amendment in decision 278).
- **The switch.** Claude Code 2.1.341 offers no to-do tool by default. The daemon sets `CLAUDE_CODE_ENABLE_TODO_TOOLS=1`
  in the environment of Agent and Plan turns for Claude Code 2.1.341 or later, never for an older or unknown version.
  Unused, it costs nothing. Ask turns name their tools (`--tools Read,Grep,Glob`), so they get none.
- **One version rule for both switches** (decision 279): the thinking option and the to-do switch go together where
  the daemon has read the version at 2.1.341 or later and can set the turn's environment.
- **A Strands Box turn gets neither** (decision 282, amending 279 item 5 and 281 item 1): no box turn knows the version
  its program runs at. `sandbox_place` builds the turn's run with `made_with: None`, and the box's profile pins the
  version it was made with, which the host's version does not follow. So a box turn has no thinking text and no to-do
  card. Small-fixes item 103 carries the fix: keep the version an agent was made with, and give a box turn that
  version, so both switches can follow it.
- **`TaskCreate`** (`{subject, description, activeForm}`, result `{task: {id, subject, description}}`; ids are strings
  counted from "1") adds an entry: `content` is `subject`, `status` is `pending`, `priority` is `medium`, and `_meta`
  holds `taskId` and `activeForm`. The `description` is not kept [designer's call].
- **`TaskUpdate`** (`{taskId, status}`, result `{success, taskId, updatedFields, statusChange: {from, to}}`) sets the
  entry's `status` to `statusChange.to`. Statuses are `pending`, `in_progress` and `completed`. A failed update changes
  nothing.
- **The list belongs to the session.** Ids carry on across a resume (a resumed turn's new tasks were `#3` and `#4`), so
  the daemon keys the list by the session and the task id. The to-do part holds `_meta.sessionId` [designer's call].
- **One row per turn** [designer's call]: each turn that changes the list gets its own `todo` row. Its first change
  starts the row from the entries of the agent's newest `todo` row of the same session (read from the store), so a list
  kept across turns is drawn whole, and one turn's row is never changed by a later turn. A new session starts empty.
  The rules of section 4 (one to-do row per turn, closed at its end) and section 5 (the newest to-do card open) hold.
- **`TaskList` resyncs the whole list.** Its `tool_use_result` is structured, `{tasks: [{id, subject, status,
  blockedBy}]}` (only its `tool_result` content is text, and that text is not parsed). The daemon replaces the
  session's list with it: each task an entry keyed by its id, `content` its `subject`, `status` its `status`, an entry
  keeping the `activeForm` an earlier `TaskCreate` gave the same id. `blockedBy` is not kept [designer's call]. When
  the resync changes the list, the turn's to-do row takes it (starting the row if the turn has none); when it changes
  nothing, nothing is stored [designer's call]. The call draws no card.
- **`TodoWrite`** stays mapped for versions that offer it: each call replaces the turn's to-do part.

**The plan** (decision 277, item 3, amending 275; cards plan 1 owns this parser change, and the native chat's modes
plan reads the `plan` part and does not make the plan the reply's text. This replaces what the native chat design says
of it: its sections 6, 8 and 10's row for plan 2.)
- **In `-p`, 2.1.341 has no ExitPlanMode.** In a Plan turn the model writes its plan with `Write` into its
  configuration folder's `plans/` (`<slug>.md`, a `create`, the whole Markdown in `content`), changes nothing in the
  agent's folder, and ends with a summary in its text.
- **Which write is the plan:** in a Plan turn, a `Write` whose path is inside the turn's configuration folder's
  `plans/` (`CLAUDE_CONFIG_DIR` when the daemon sets it, else `.claude` in the turn's home). Where the daemon does not
  know that folder (a container's or a sandbox's own program), a Plan turn's `Write` of a `.md` file outside the
  agent's folder [designer's call]: Plan mode lets the model write nothing else.
- **The part:** `plan_update` with `type: "markdown"`, `planId` the tool use id, `content` the `Write`'s `content`.
  `path` is null.
- **The path is a home path: it is never stored, shown or logged** (decision 277). That covers the daemon's own
  fields (a part's `path`, `locations`, `rawInput`, `_meta`) and its log: the call makes no tool card, no diff, no
  artifact, no `rawInput` and no `locations`, and its result is read for success only. **The model's own reply text is
  never rewritten,** even when it names the plan file (decisions 278 and 279). A second plan write in the same turn
  replaces the plan part's content (one plan per turn) [designer's call].
- **`plansDirectory` is not used:** it must lie inside the project, so it would add files to the agent's folder.
- **ExitPlanMode stays mapped** for versions that offer it in `-p`: its plan text becomes the plan part the same way.
- The reply's summary stays the turn's text part.

**Thinking text** (decision 276: shown, folded; decision 277, item 1).
- `--thinking-display summarized` is a hidden option: absent from `claude --help` (2.1.341), taken by 2.1.341. With
  it, `thinking_delta` carries the text; without it, the block holds only its signature. The cost is the same.
- **The floor is 2.1.341,** the only version recorded: a constant beside `MIN_STRUCTURED_VERSION`. The daemon passes
  the option only to a Claude Code whose version it has read and found at or above it. It never passes it to an older
  version or where the version is unknown (a container turn, `for_binding`, `version: None`; a sandbox's own program).
  There is no probe by refusal.
- **The counter:** the `system` `thinking_tokens` event drives the card's "~240 tokens" whether or not text comes, so
  a version or a turn with no thinking text still shows that the model thought, and how much.
- **The duration:** "Thought for N s" comes from the `assistant` line's `thinking_duration_ms` when present, else from
  the time between the block's start and stop.

**Still owed to recordings** (the rest of section 3's questions were answered by decision 276's runs): the version
floors of older Claude Code, that is which version first takes `--thinking-display` and first has the to-do switch.
Until recorded, both stay at 2.1.341. (A sub-agent's edits are settled: its nested results carry no
`tool_use_result`, so they give no diff.)

The fixtures made from the recordings are scrubbed of names, paths and ids before they are committed; the plan
file's path is replaced in them too.

### agy (stream-json), in a daemon plan after agy's adapter merges

| Program line | Part |
|---|---|
As recorded with agy 1.5.25 (decision 277, item 5):

| Program line | Part |
|---|---|
| `step_update` `agent_response` with `text_delta` | text, as today |
| the first line of a `tool` step (a new `step_index`, `state: ACTIVE`) | a tool call, `in_progress`; `toolCallId` is the step index; `title` from today's summary; `rawInput` is `tool_info.parameters` |
| the `DONE` line of that step | `completed`, with `tool_info.output` when there is one (only `read_file` has it: `"10 lines, 71 bytes"`) |
| the `ERROR` line of that step | `failed`, with `tool_info.error.message` as its output (`"target content not found in the file; …"`) |
| `edit_file`, `write_file` (`parameters: {"Path": "<absolute path>"}` only) | an edit tool card with the path as its title and its one `location`, and **no diff**: the stream carries no text, old or new, and no output |
| `read_file` | a read tool card with the path |
| `run_command` (`{CommandLine}`) | an execute tool card with the command |

**Kinds by step name** [designer's call]. The step lines name tools `read_file`, `edit_file` and `write_file`, not
the init list's names (`view_file`, `replace_file_content`, `multi_replace_file_content`, `write_to_file`); the
mapping uses the step names.
- `read_file` → read;
- `edit_file`, `write_file` → edit;
- `run_command` → execute;
- any other step name → other, until a recording shows the step names of agy's search and fetch tools.

**agy shows no diff cards.** Its stream gives an edit only its path, on both the `ACTIVE` and `DONE` lines, and
`agy --help` offers no more detail. The daemon never reads the agent's files to make a diff. Two edits asked for "in
one call" were two `edit_file` steps, so each is its own card. Whether `agy acp` gives diffs is for agy's own design and
its own recording.

agy gives no thinking text (a token count only), no plan and no to-do, so it has none of those cards. Its reply text
links files as Markdown links with absolute `file://` paths; what a click on one does is the text card's, not this
design's.

### Codex and Copilot: only the room the parts must leave

**Codex** (`codex exec --json`; its own design maps it):
- **Text and reasoning arrive whole** (`agent_message`, `reasoning`), with no deltas. The stream sends one delta with
  the whole text.
- **`command_execution`:** execute, with `aggregated_output` updated while it runs (`item.updated`), `exit_code`, and
  `declined` as a status. `declined` is stored as `failed` with `_meta.declined`.
- **`file_change`:** edit with paths and `add|delete|update` but **no diff text**. ACP's `Diff` needs `newText`, so it
  is no `Diff`: the tool call carries the paths in `locations` and the kinds in `_meta.changes`, and its card shows
  each file and its kind with nothing to open.
- **`mcp_tool_call`** → other; **`web_search`** → fetch.
- **`todo_list { items: [{ text, completed }] }`** → to-do entries with only `pending` and `completed`.
- **No plan.** **Artifacts** from a `file_change` of kind `add` with a document type.
- **Output that changes often:** a part that updates often is stored at most once every 500 ms, and its last change
  always [designer's call]. The same holds for Claude Code's Task tools.

**Copilot CLI** (an E1 plan of its own decides between `--acp` and its undocumented `-p` JSON):
- Through `--acp`, its `session/update` notifications are the parts already. The daemon merges `tool_call_update`
  into the whole, bounds and masks it, and makes each `Diff`'s `FilePatch` from its two texts, dropping a `Diff` whose
  texts are too large (section 1).
- As an ACP client the daemon would advertise:
  - no `terminal` capability, so the agent sends output as `content`, and a `terminal` item is never stored;
  - no `fs` capability;
  - the `plan` capability, so a Markdown plan can arrive.
- Its `session/request_permission` is answered by the mode: allow in Agent, refuse in Ask and Plan. That is
  Copilot's design to confirm.
- `current_mode_update`, `usage_update` and `available_commands_update` are no card.

## 4. Storage and reading back

**Columns** (one migration) [designer's call]:

```sql
ALTER TABLE messages ADD COLUMN kind TEXT;          -- text | thought | tool_call | plan | todo | artifact | notice; NULL before it
ALTER TABLE messages ADD COLUMN part TEXT;          -- the whole part as JSON, bounded and masked; NULL for text
ALTER TABLE messages ADD COLUMN open INTEGER NOT NULL DEFAULT 0;  -- 1 while the row may still change
ALTER TABLE messages ADD COLUMN rev INTEGER NOT NULL DEFAULT 0;   -- the part's revision (section 1)
ALTER TABLE messages ADD COLUMN updated_at TEXT;    -- when the row last changed
```

`ChatMessage` gains `kind`, `part` (the folded form, in lists and events), `open`, `rev` and `updated_at`. `text`
stays. For every kind but `text` the row is `role: tool` (section 1) and `text` holds a plain line [designer's call]:
- a tool call: `"Name: summary"`, as today;
- a thought: `"Thought for 6 s"`;
- a to-do: `"To-do: 3 of 7 done"`;
- a plan: `"Plan"`;
- an artifact: `"Artifact: report.md"`;
- a notice: its sentence, as today's sandbox row has it.

So a reader that knows no kinds (the React page, the TypeScript sibling, polish, the intents, a search) sees the
conversation it sees today, and `tool` rows with a line of today's sort, which it skips as today. The generated wire
files and the web contract fixture are made again.

**The migration's number.**
- `0016` is reserved (B2), `0017` is retired, and `0020` is D7's on `feat/prompt-operations` (not merged). So this
  branch's plan takes the lowest number above every number on `main` and on open branches when its plan is written:
  `0021` today.
- The number is recorded in the decisions file, and checked by hand against `main` again at the plan's take-main. The
  branch that merges second renumbers (decision 191). A feature branch's build never opens the real home, so
  renumbering before the merge is safe.
- The native chat's modes plan also adds a column to `messages` (`mode`) in its own migration. Each `ADD COLUMN`
  stands alone, so neither assumes the other runs first: sqlx applies an unapplied lower version after a higher one.

**Rows that change after they are stored.**
- A tool call is stored when it begins and changed as it runs. The to-do list is changed by each `TodoWrite`,
  `TaskCreate` or `TaskUpdate` in its turn. An artifact's size is changed by a later write to its path in the turn.
  A notice is stored once and never changes.
- Each change updates the row's `part`, `open`, `rev` (one up) and `updated_at` in one statement, and publishes
  `message_updated`. The `seq` never changes.
- `open` is 1 for a tool call that is `pending` or `in_progress`, and for the to-do list and the artifacts of a turn
  that runs. It is 0 for every other row. Text and thought rows are stored once, whole, and never open.

**Reading a changed row again** (decision 275, item 3: accepted for cards plan 2, subject to its pre-flight; it
changes decision 271's read rule, and the first native chat is built as ruled). The first chat's reads ask for the
rows after `whole_through`, and events older than a snapshot are dropped. So a tool call drawn running before a
dropped link would be drawn running for good. The rule:
- **What a read asks for:** the rows after `min(whole_through, lowest open seq − 1)`, where "lowest open seq" is the
  lowest `seq` the chat holds with `open`.
- **What a read's answer does:** a row the chat holds already is replaced when the answer's `rev` is higher (section
  1's one rule).
- **Why it stays small:** open rows are few and recent, and every open row is closed in the end (below). The route
  does not change.

**Who closes an unfinished part.** Every turn's end closes the open rows of its turn before the turn's final state is
published:
- a completed turn;
- a failure (`record_failure`);
- an abort (`abort_turn`);
- the daemon shutting down (the cancel arm).

A tool call still `pending` or `in_progress` becomes `failed` with `_meta.endedWithTurn: true`, and its card says
"Stopped with the turn". The to-do list and the artifacts are kept as their last write left them, closed. Each close
is a change: `rev` goes up and `message_updated` is published.

At daemon start, the agents a restart left `dead` have their open rows closed the same way: one update per agent where
`open = 1`. No row stays open across a restart.

**The existing `Role::Tool` rows.** They stay as they are: no data is rewritten [designer's call]. A row with `kind`
NULL reads as:
- `text` for `user` and `assistant`;
- a legacy row for `tool`: one folded line with the row's first line (an old `"Name: summary"`, or an old sandbox
  sentence), no status mark. When the text is longer than the line, it opens to show the whole text.

New turns store tool calls with parts, and a sandbox's sentence as a `notice`.

**A stored part that does not decode** (decision 280, item 3). A build may meet a part it cannot read, for example one
a newer build wrote. That row is served as its plain line with no part (`kind` and `part` absent), so it reads as a
legacy row. The part is never written over, and the event is logged by kind and count only. Reads never fail on it,
and closing an open row never depends on decoding its part. So a newer build's rows stay readable by an older one.

**Size bounds, per reader** [designer's call]. A file's contents and a tool's output can be huge, and each reader has a cap
of its own: a list page holds 1,000 rows within the client's 32 MiB answer bound, and the native reader takes one
stream event of at most 1 MiB.

| What | Bound | How it is cut |
|---|---|---|
| A text output in a stored part (Bash's stdout, a tool result) | 32 KiB | the first 8 KiB and the last 24 KiB, with a line `[… 1.2 MB cut …]` between; Read's output keeps its first 16 KiB only |
| A string in `rawInput` | 8 KiB | the first 8 KiB and the mark; a Write's `content` and an Edit's old and new strings are dropped from `rawInput`, since the diff holds them |
| One `FilePatch`'s `patch` | 2,000 patch lines per file, 4,000 per tool call | hunks after the bound are dropped, `cut: true`; the added and removed counts stay whole |
| One `Diff`'s `oldText` and `newText` | both under 16 KiB (decision 275 and the ruling on larger texts) | otherwise no `Diff` for that file, a "The change is too large to show here." text item, and `textsOmitted: true`; a text is never cut (section 1) |
| A notice's sentence | 1 KiB | cut with an ellipsis |
| A plan's Markdown | 64 KiB | cut with the mark |
| A to-do list | 100 entries of at most 1 KiB | the rest dropped |
| A tool call's title; its locations | 1 KiB; 20 | cut with an ellipsis; the rest dropped |
| An artifact's `uri` and `name` | 1 KiB each | no artifact card past it |
| A thought's stored text | 64 KiB | cut with the mark; the live stream showed it whole |
| A stored part, whole | 128 KiB | past it, `rawInput` and then `rawOutput` are dropped, the title kept; the last step keeps the first `FilePatch`es that fit, measured in bytes, and sums the rest into `_meta.diffsFolded`, the fold's rule (section 1, decision 280), so the part ends under 128 KiB for any number of files |
| A list row's or an event's part (folded) | 4 KiB | the folded form (section 1) |
| A stream chunk | the folded form, 4 KiB | text and thinking deltas are as small as today's |

The client's tail read (pages of 100) keeps working for a transcript whose pages are large.

**Secret masking of every part.** Everything a program wrote is masked with the turn's one `Masker` before it is
stored, streamed or published, and masked before it is cut, so a cut never splits a value out of reach. The masker's
`take` gains an arm per new event kind:
- **Thinking text** is a text stream of its own, held and masked as assistant text is. Any event of another kind ends
  it, as a tool line ends the text.
- **A tool call, a to-do list, a plan and an artifact** are masked whole: every string in them, recursively through
  `rawInput`, `rawOutput`, `content`, `locations`, entries, the plan's Markdown, the link's `uri`, `name` and path.
- **A diff's patch is masked line by line, keeping each line's first character** (` `, `+`, `-`). A value of several
  lines is masked with the existing line rule (each whole line of it masked on its own line). So the counts in each
  hunk's header stay true, and the kit's parser takes the patch.
- **A diff's kept `oldText` and `newText` are masked as the patch is** (decision 275): line by line with the same
  rule, so a value masked in the patch is masked the same way in the texts, and the texts keep their line count.
- **A notice** is masked whole, as the sandbox's sentence is today.

**Nothing new in logs.**
- A part, a patch, a thought or an output never reaches a log line.
- `Part`'s `Debug` prints its kind and ids only, written by hand.
- New log lines carry a kind, a status, a count or a size (`part stored kind=tool_call status=completed bytes=2048`).
- The app's chat keeps its rule: kinds and codes only.

**`PROTOCOL`** goes up with the daemon plan: `ChatMessage`'s fields, the new event, the new route and the new stream
chunks. It is renumbered at the take-main, as every branch's is.

## 5. The cards in the native chat (after the first native chat plan merges)

**The surfaces** [designer's call; on the owner's checklist]:
- The center stays `center-pane` (dark L 0.22, light 0.985).
- The person's messages stay muted bubbles (`muted`, 0.26). The agent's text stays bare on the center.
- **Tool, diff, plan and to-do cards** sit on an inset of `card` (dark 0.15, light 1.0): the near-black of the side
  panes in the dark theme, read as "what the machine did". There is no border, and the theme's radius.
- **Thinking** has no surface: `muted-foreground` text behind a thin rule in `border`.
- **The artifact card** is the kit's `Attachment` on `card`.
- **A notice** has no surface: an info mark in `status-info` and its sentence in `muted-foreground`, wrapped.
- **The pinned plan** sits above the composer on `card`, like the composer's own card.
- Status colours are tokens: `status-info` while running, `status-ok` when done, `status-error` when failed.
- Every colour is a token. The kit's `Diff` takes its colours through the theme adapter: added and removed lines in
  `status-ok` and `status-error` at a low alpha.

**One line per folded card.** It holds the status mark, the kind's verb, the title in a code font cut with an
ellipsis, and at the right a detail (a duration, `+12 −3`, `3 of 7`) and a chevron. A click or Enter on the line opens
or folds it. Opening a card whose folded form has `more: true` reads its whole row once and keeps it by `seq` and
`rev`.

**What is folded by default** (thinking: the owner, decision 276; diffs: the coordinator's default, decision 276; the
rest: the designer's call):

| Card | Default |
|---|---|
| Text | always open (it is the reply) |
| Thinking | folded ("Thought for 4 s"), opened by a click |
| Tool call | folded; a failed one shows its error's first line under its line |
| Diff | folded, with its counts on its line |
| Plan | open |
| To-do | open while it is the chat's newest to-do card; older ones folded |
| Artifact | one row, nothing to fold |
| Notice | one line, wrapped, nothing to fold |

**The sketches.** Each shows the card folded, then open.

Text (unchanged from the first chat):

```text
I found the cause: the parser counts February from 0.
```

Thinking, folded, live and open:

```text
▸ Thought for 6 s · ~240 tokens
▸ Thinking… ~180 tokens  the test fails on a leap day, so the day count…     (shimmer while it streams)
▸ Thinking… ~180 tokens                                     (a version or turn with no thinking text)
▾ Thought for 6 s · ~240 tokens
│ The test fails on a leap day, so the day count is off by one
│ after February. The parser builds the month from a 0-based…
```

Tool call, running, done, open and failed:

```text
◌  Run   cargo test -p smithagents-core                      Running 12 s
✓  Run   cargo test -p smithagents-core                      2.4 s  ▸
✓  Run   cargo test -p smithagents-core                      2.4 s  ▾
   $ cargo test -p smithagents-core
   running 41 tests
   …
   test result: ok. 41 passed; 0 failed
   exit 0 · output cut, 1.2 MB in all                          Show all
✕  Read  docs/missing.md                                     0.1 s  ▸
   File does not exist.
```

- **Verbs by kind:** Read, Edit, Delete, Move, Search, Run, Think, Fetch, Mode, and for `other` the program's tool
  name (`_meta.tool`).
- **Opened:** the input (a command as `$ …`, else the parameters as short `name: value` lines) and the output in the
  code font, its last 40 lines with "Show all".
- **The status marks:** `○` waiting, a `Spinner` running, `✓` done, `✕` failed, `■` "Stopped with the turn".

Diff, folded, open, and a Codex file change (no `Diff`, section 3):

```text
✓  Edit  src/date.rs                                        +12 −3  ▸
✓  Edit  src/date.rs                                        +12 −3  ▾
   ┌ src/date.rs ───────────────────────────────────────────────────┐
   │ 41   let month = parts[1] - 1;                                 │
   │ 42 - let days = DAYS[month];                                   │
   │ 42 + let days = days_in(month, year);                          │
   └────────────────────────────────────────────────────────── (kit Diff, at most 400 px, scrolls)
✓  Edit  src/a.rs  updated · src/b.rs  added                           (nothing to open)
✓  Run   cat >> calc.py <<'EOF' …                            +24 −0  ▸   (a shell edit Claude Code reported)
✓  Run   ./scripts/rename-all.sh                            +310 −290  ▸
   src/a.rs  +4 −4 · src/b.rs  +4 −4 · … and 37 more files, +302 −282       (folded: diffsFolded summed)
```

- The open card draws `_meta.diffs`' patches, never the two texts, so a change too large for ACP's `Diff` looks the
  same. A tool call that touched several files has one section per file.
- A cut patch ends with "Cut: 6,100 lines changed in all."
- **Folded, many files:** the line's counts are the whole call's. Under it, the kept diffs' paths and counts, then
  "and N more files, +a −r" from `_meta.diffsFolded` (decision 280). `moreFiles` adds its own "and N more files",
  with no counts. Opened, the card reads the whole row and draws each file it holds; files the whole part itself
  folded away to stay under 128 KiB appear only in that summary line.

Plan, in a Plan-mode reply:

```text
┌ Plan ──────────────────────────────────────────────────────────────┐
│ ## Fix the leap-day count                                          │
│ 1. Make `days_in(month, year)` the one source of month lengths.    │
│ 2. Add a test for 29 February 2028.                                │
│ …                                                                  │
│                                                       [ Go ahead ] │
└────────────────────────────────────────────────────────────────────┘
```

The pinned plan, above the composer while the agent works after "Go ahead", folded and open:

```text
┌ Plan · Fix the leap-day count ─────────────────────────────── ▸ ┐
└─────────────────────────────────────────────────────────────────┘
┌ Plan · Fix the leap-day count ─────────────────────────────── ▾ ┐
│ ## Fix the leap-day count                                       │
│ 1. Make `days_in(month, year)` the one source of month lengths. │
│ …                                          (scrolls, at most 40% of the chat's height)
└─────────────────────────────────────────────────────────────────┘
┌ Agent ▾ ─────────────────────────────────────────────────────────┐
│ Message…                                                         │
└──────────────────────────────────────────────────────────────────┘
```

To-do, open and folded:

```text
┌ To-do · 3 of 5 ────────────────────────────────────────────────────┐
│ ✓ Read the failing test                                            │
│ ✓ Find where the month is counted                                  │
│ ◌ Fixing the day count                                             │
│ ○ Run the tests                                                    │
│ ○ Update the changelog                                             │
└────────────────────────────────────────────────────────────────────┘
▸ To-do · 5 of 5 done
```

- The item in progress shows its `activeForm` ("Fixing the day count").
- The list is read-only: the agent keeps it, not the person.

Artifact, before document tabs exist:

```text
┌────┐ report.md
│ MD │ Markdown · 4.2 KB · docs/report.md          [Reveal in Finder] [Copy path]
└────┘
```

Notice:

```text
ⓘ  This computer's main has changed or is checked out, so the sandbox's commits were not put on it.
   They are under refs/sandboxes/review/main.
```

**A running tool's status** [designer's call]:
- `pending` is `○` "Waiting", and `in_progress` is a `Spinner` with "Running" and the seconds since the row began,
  ticking once a second only while the card is on screen.
- `completed` and `failed` show the time from `created_at` to `updated_at`.
- A turn started elsewhere moves its cards by `message_updated`.

**Live parts and stored rows** (decision 275, item 3: accepted for cards plan 2, subject to its pre-flight; it changes
the first chat's swap, decision 271):
- During the chat's own turn, the live parts are drawn in the order they came, each under its id.
- The stored row with the same id replaces its live part where it stands, once the row's text states have parsed,
  and a structured part only by a higher `rev`. This is the first chat's swap rule, made per part.
- A stored row with no live counterpart (the stream fell behind, a turn elsewhere) is drawn at its `seq`.
- This replaces the first chat's rule that holds every reply row until the turn settles
  (`stored_replies_of_the_running_turn_are_held_until_it_settles`). Why: a tool card stored and changed during the
  turn must be drawn while the turn runs, and a turn that the chat did not start has only its rows. The read that
  settles a turn, the owed reads and the `whole_through` rule (with the open rows above) stay.

**The plan card's action** (decision 276):
- In a reply to a Plan message, the newest plan card has one action, "Go ahead". It switches the chat to Agent mode
  and sends "Go ahead with the plan.", which resumes the same session, so the agent has the plan in its context.
- This is the action the native chat design (section 8) put under a Plan reply, moved onto the card. The modes plan
  reads the `plan` part to draw it (decision 275).
- The button shows only while no later message of the person's exists and the agent is not working [designer's
  call].
- A plan card in a reply to an Agent message has no action.
- "Keep planning" needs no button: the person types in Plan mode.

**The pinned plan** (decision 276: the plan stays pinned above the composer while the agent works):
- "Go ahead" pins that plan above the composer. It stays while the turn that "Go ahead" started runs, and goes when
  that turn ends, however it ends. The plan card stays in the transcript.
- It is folded to one line by default (the plan's first heading, or its first line), so the transcript keeps its
  room; a click opens it to the Markdown, at most 40% of the chat's height, scrolling [designer's call].
- It is the app's state, kept in memory by agent for the app's run, as drafts are; nothing is stored for it
  [designer's call]. An app opened while that turn runs shows no pin.

**The artifact card** (decision 276: new documents only):
- **What becomes an artifact:** a file **created** by a write tool (a new file: a Write of `type:
  create`, an ACP program's new file; or a Codex `add`), inside the agent's folder, with a document type: `.md`,
  `.markdown`, `.html`, `.htm`, `.pdf`, `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.svg` or `.csv` [the list is the
  designer's reading of the owner's "documents"].
  - An edit of an existing file is a diff card, never an artifact. A file made by a command (`pandoc -o report.pdf`,
    or a heredoc) is not an artifact (decision 276).
  - agy's `write_file` names only its path, the same for a new file and an overwrite, so agy makes no artifact card
    [designer's call].
  - A Plan turn's plan file is the plan card, never an artifact (it is outside the agent's folder).
  - The rule is the daemon's, one for every program, read from the structured tool data and never from display text.
  - One card per path per turn; a later write to the same path in the turn changes its size.
- **The link:** `uri` is `file://` and the path as the program saw it. `name` is the file name. `_meta.relativePath`
  is the path within the agent's folder, which the document tab's read route will take.
- **Until the document-tabs plan** (the coordinator's default, decision 276):
  - The card shows the file's kind, size and relative path.
  - "Reveal in Finder" appears only for an agent on this computer whose files are the host's (folder or worktree
    isolation). An agent in a container, a sandbox or on another runtime gets none.
  - "Copy path" appears for every agent.
  - A click on the card opens nothing.
- **With the document-tabs plan:** a click opens the file in a document tab (a web view, decision 269), read through a
  daemon route scoped to the agent's folder, container or sandbox. A file gone since then says so in the tab.

**Selection and copy.** Each card's text is selectable, as messages are. Copy from a folded card copies its line.

## 6. Plans and their order

No cards plan is written until the owner approves this design (decision 275, item 5).

1. **Cards plan 1: the parts, in the daemon, for Claude Code.**
   - Its recordings are made (section 0); its fixtures come from them, scrubbed.
   - It builds:
     - the core types (`PartKind`, `Part`, `ToolCall`, `Diff`, `FilePatch`, `PlanEntry`, `ResourceLink`, the notice);
     - the migration;
     - the store's insert-with-id, update and close of rows;
     - masking and bounds, with the `Diff` kept only when both texts are under 16 KiB;
     - Claude Code's mapping: thinking and its token counter, tool calls and their diffs, the to-do list from
       `TaskCreate`/`TaskUpdate` (and `TodoWrite`), and the plan from a Plan turn's plan file (and ExitPlanMode) as a
       `plan` part (this plan owns that parser change, decisions 275 and 277);
     - for Claude Code 2.1.341 or later: `--thinking-display summarized` on the turn line, and
       `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` in the environment of Agent and Plan turns;
     - the sandbox's sentence as a `notice`;
     - the artifact rule;
     - the stream's new chunks;
     - `message_updated`;
     - `GET /v1/agents/{id}/messages/{seq}`;
     - `PROTOCOL`.
   - Daemon only. It can be built while the native chat is built, and merges after the first native chat plan: it
     touches that plan's test helpers that make a `ChatMessage`.
   - Between this plan and cards plan 2, the first native chat and the React page draw only the answer's text: their
     reader skips the new chunks, and every new kind is a `tool` row, which both skip (section 1). Polish's seed and
     the intents read only `user` and `assistant` rows, so they see no thought, plan or output either.
2. **Cards plan 2: the cards in the native chat.**
   - After cards plan 1 and the first native chat.
   - It builds:
     - the transcript's per-part replacement by `rev`;
     - the read rule with open rows, and the swap per part (decision 275, item 3, through this plan's pre-flight);
     - the eight cards and their folded and open states, and the legacy row;
     - the whole-row read.
   - The plan card's "Go ahead" and the pinned plan need the modes plan (the native chat's plan 2), which reads the
     `plan` part. A plan part only comes from a Plan turn, so no plan card appears before modes exists. Whichever of
     the two merges second wires the action and the pin.
3. **Cards plan 3: agy's parts,** after agy's adapter merges (E1 plan 5): tool cards from its steps, with no diffs. It
   is small, since agy gives no diff, thinking, plan or to-do.
4. **Waiting on other designs:**
   - Codex's mapping, in Codex's design when Codex is unparked.
   - Copilot's mapping, in Copilot's E1 plan (decision 274: this design first, Copilot's second).
   - The artifact card's opening, in the document-tabs plan (the native chat's last plan).

The native chat design's plan list changes: its "tool and plan items" plan is replaced by cards plans 1 and 2, its
artifacts plan becomes the document-tabs plan's opening of a file, and its modes plan no longer touches the stream
parser for ExitPlanMode.

## 7. Tests the plans will need (for their writers)

- **Daemon:**
  - fake-claude fixtures made from the scrubbed recording, for every row of section 3's Claude Code table;
  - masking across a split thought delta, inside `rawInput`, `rawOutput`, a patch line and a plan;
  - each bound; a tool call with many long-pathed diffs folding under 4 KiB and its whole part under 128 KiB, with
    the kept diffs' counts plus `diffsFolded`'s equal to the whole's;
  - a part that does not decode served as its plain line with no part, left as stored, and still closed;
  - the closing of open rows at each turn end and at start;
  - `rev` up by one with each change and each close;
  - a thought, plan, to-do, artifact and notice stored as `role: tool` with a plain line, and absent from polish's
    seed and the intents' `load_messages`;
  - a `Diff` with both texts whole when both are under 16 KiB; when either is 16 KiB or more, no `Diff`, the path in
    `locations`, the "too large" text item, and a `FilePatch` with its patch, counts and `textsOmitted: true`; no
    `newText` ever cut or empty for a file that was not emptied; `oldText: null` for a new file;
  - `TaskCreate` then `TaskUpdate` merged into one entry; a resumed turn's row starting from the same session's entries
    and a new session's row starting empty; `TaskList`'s structured result resyncing the list (and storing nothing
    when it changes nothing), its text ignored; `TodoWrite` replacing the list;
  - `--thinking-display` on the line and `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` in the environment only for 2.1.341 or
    later (the switch only on Agent and Plan turns), and neither for an older version or a container binding
    (`version: None`); a box turn, its run built as `sandbox_place` builds it, gets neither;
  - the `thinking_tokens` counter kept on a thought with no text; the duration from `thinking_duration_ms`;
  - a Plan turn's `Write` into the configuration folder's `plans/` stored as a `plan` part with `path: null`, and the
    folder's path in none of the daemon's fields (no row field, chunk field, event field or log line), with the
    reply's text left as the model wrote it; the fixture's configuration folder is invented and outside the work
    folder (decision 279);
  - a failed Bash whose `tool_use_result` is a string, one whose is `null`; two results out of order matched by id;
  - a Bash result with `bashEditDiff` stored as an execute card with one masked, bounded `FilePatch` per file and no
    `Diff`, `moreFiles` kept; a Bash result without it stored with no diff;
  - the sandbox's sentence stored as a `notice`;
  - a reload (`messages` read) that equals what the stream sent, part by part.
- **App:**
  - each card folded and open, and a legacy `tool` row;
  - the live-to-stored replacement with no empty frame;
  - a part never replaced by a lower or equal `rev`: a late `message_appended` after a completed chunk;
  - a dropped link with a running tool card, closed on reconnect by the read rule;
  - the plan action, and the pin shown from "Go ahead" until that turn ends;
  - the artifact card's actions by isolation.

The existing rules hold: no real program, no window, no screen.

## 8. What the owner checks by hand (added to the native chat's list)

1. The surfaces: cards on the inset against the center, in both themes.
2. A long Bash output: folded and open, and "Show all".
3. A large Edit: the diff card opens without the window stalling.
4. Thinking: the shimmer and the token counter while it streams, then "Thought for N s".
5. A Plan reply's card, "Go ahead", and the pinned plan while the agent works.
6. An artifact's "Reveal in Finder".
7. A sandbox's notice after a turn.

## 9. Rulings and answers (decisions 275 to 280, and 282)

The coordinator ruled (decision 275):
1. **The wire:** ACP-shaped payloads as typed data parts inside today's `/chat` stream, the designer's pick
   (section 2).
2. **The diff:** ACP's own `{ path, oldText, newText }`; `oldText` null for a new file; each text kept only under
   16 KiB, else `_meta.textsOmitted: true` and never an empty `newText`; the patch and counts in `_meta`; the kept
   texts masked as the patch is (sections 1 and 4). The designer's first proposal, a patch in place of the texts, was
   not taken. **Refined by the coordinator's later ruling:** when either text is 16 KiB or more there is no `diff`
   item at all, only the path in `locations`, a "The change is too large to show here." text item and the patch in
   `_meta`; a cut `newText` is never kept, since an ACP client may apply it as the file's whole new text. The
   designer's cut-text call was not taken.
3. **The read and swap rules:** cards plan 2 changes them, subject to its own pre-flight (sections 4 and 5). The first
   native chat is built as ruled in decision 271.
4. **The builder check's four items:** the to-do card maps `TodoWrite` and the Task tools; `--thinking-display` is
   hidden and passed only to a version read at or above the floor; the sandbox's sentence is a `notice`; cards plan 1
   owns ExitPlanMode's plan as a `plan` part, and the modes plan reads it (section 3). Amended by decision 277.
5. No cards plan is written until the owner approves this design.

What the recordings settle (decision 277, amending 275 item 4):
1. **Thinking:** `--thinking-display summarized` for Claude Code 2.1.341 or later only; the `thinking_tokens` event is
   the counter when no text comes.
2. **To-do:** the daemon sets `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` on Agent and Plan turns for 2.1.341 or later; the list
   is folded from `TaskCreate`/`TaskUpdate`, keyed by the session and the task id; TodoWrite stays for versions that
   offer it. **Amended (decision 278):** `TaskList`'s structured result resyncs the session's whole list.
3. **Plan:** a Plan turn's `Write` into the configuration folder's `plans/` is the plan part; its home path is never
   stored, shown or logged; ExitPlanMode stays for versions that offer it; `plansDirectory` is not used. **Amended
   (decision 278):** that covers the daemon's own fields and log; the model's reply text is never rewritten.
4. **Ask's command line** is the modes plan's (the native chat design), not this one's.
5. **agy:** edits are tool cards with the path and no diff; the step names are `read_file`, `edit_file`, `write_file`.
6. **Reversed (decision 278):** a Bash result carrying `bashEditDiff` gives its tool call a `FilePatch` per file and
   no ACP `Diff`; without it, a shell edit has no diff. A sub-agent's edits give no diff.
7. **Also amended (decision 278):** a thought's duration comes from `thinking_duration_ms` when present.

The owner approved the design (decision 278). Cards plan 1's draft was ruled (decision 279): the reply text is never
rewritten; `_meta.diffs` may be on any tool call; `TaskList` resyncs; the React page is not a merge gate; one version
rule for both switches; cards plan 1 is built in two parts. (Its "a box gets the thinking option alone" is replaced by
decision 282: a box turn gets neither option until small-fixes item 103 gives it its version.) Its part 1's
pre-flight was ruled (decision 280): diffs that do not fit a bound are summed into `_meta.diffsFolded`, and a stored
part that does not decode is served as its row's plain line, never written over (sections 1 and 4).

The owner answered (decision 276):
- **Artifacts:** new documents only. An edit is a diff card; a file made by a command is no artifact.
- **Thinking:** shown, folded ("Thought for 4 s"), opened by a click.
- **The plan card:** "Go ahead" switches the chat to Agent mode and sends "Go ahead with the plan."; the plan stays
  pinned above the composer while the agent works.
- **The two recordings** (Claude Code on Opus, agy on a Gemini model) are allowed, made by the coordinator.
- **The coordinator's defaults, stated to the owner:** diffs folded with their counts shown; before document tabs, the
  artifact card offers "Reveal in Finder" and "Copy path".

## 10. Calls the designer made

Each is marked **[designer's call]** where it stands, for the owner to check:
1. One stored message per card, in `seq` order (section 1).
2. Every kind but text stored as a `tool` row with a plain line, so readers that know no kinds see today's
   conversation; a Create intent or polish from a Plan-mode reply does not get the plan's Markdown until taught the
   `plan` kind (sections 1 and 4).
3. A revision number per row, and one rule: a part is replaced only by a higher revision (section 1).
4. The folded form of each kind, at most 4 KiB, and a route that reads one whole row (section 1).
5. Each changed file's patch and counts live in one place, the tool call's `_meta.diffs` (`FilePatch`), whether or
   not its ACP `Diff` was kept, and the `Diff` carries nothing of ours (section 1).
6. Claude Code's diff texts are the whole file before and after: an Edit's `newText` is `originalFile` with the edit
   applied (section 3).
7. `terminal` content is never stored (section 1).
8. Events for turns the chat did not start: `message_updated` beside `message_appended` (section 2).
9. A tool card stored as soon as the program starts writing its input, except a Plan turn's `Write` (section 3).
10. Kinds by tool name for Claude Code, and by step name for agy, with agy's unrecorded step names as `other`
    (section 3); `TaskGet`, `TaskList` and `ToolSearch` draw nothing; a `TaskList` resync keeps an entry's earlier
    `activeForm`, drops `blockedBy`, and stores nothing when it changes nothing.
11. A to-do list kept across turns gets one row per turn, starting from the same session's newest row; the part holds
    `_meta.sessionId`; a task's `description` is not kept (section 3).
12. The thinking token counter sent as a transient chunk, at most every 500 ms, and its last count kept on the thought
    (section 2).
13. The plan write recognised, where the configuration folder is unknown, as a Plan turn's `Write` of a `.md` file
    outside the agent's folder; one plan part per turn (section 3).
14. A part that changes often is stored at most every 500 ms, and always its last change (section 3).
15. The `Agent` card from its own call and result; the sub-agent `system` task events unused (section 3).
16. agy makes no artifact cards, since its `write_file` cannot tell a new file from an overwrite (section 5).
17. The columns, the plain lines, the legacy rows' drawing, and every size bound (section 4).
18. The surfaces, the folded defaults other than thinking and diffs, the status marks and the sketches (section 5).
19. "Go ahead" shown only while no later message of the person's exists and the agent is not working (section 5).
20. The pinned plan folded to one line by default, at most 40% of the chat's height when open, kept in memory only
    (section 5).
21. The list of document types an artifact may have (section 5).
