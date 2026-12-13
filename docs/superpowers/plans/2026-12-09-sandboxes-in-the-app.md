# The Record in the App, Settings and the Guides (Sandboxes Plan 4) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-13: built.** Tasks 1 to 12 and the whole-branch review's fix wave are built on `feat/sandboxes-in-the-app`, which took `main` at `f5b8f909`. Four things differ from the text below, which is kept as it was written:
>
> - **`PROTOCOL` is 23, not 17.** At the take of `main` (which D7 plan 1 had raised to 22), the coordinator ruled that this branch's wire change raises it once more, with its history line beside the constant. Decision 19 and every "stays 17" below no longer hold.
> - **Task 11 is in the native chat** (`crates/app/src/shell_state/chats.rs`), not `web/src/Chat.tsx`, by decision 351. Its web test is void and owed no more. No web file changed but `web/src/generated/wire.ts`. Decision 14 no longer holds.
> - **The bar draws the last turn's record only**, by decision 347. It draws no line when the newest record is not newer than the one held before that turn ended, nor while its read is failed, stale or not yet answered.
> - **The sheet has two openers.** It opens from that line and, when the bar holds a record it draws no line for, from `Sandbox records` in the line's place.
>
> **Status, 2026-12-10.** Written against `main` at `c7f8aec8` and checked by two pre-flights against `545f90dc`, which changed nothing it names (`PROTOCOL` 17; state migrations up to `0019`; sandboxes plans 1 to 3 and B4 plan 3 merged). Each ruling on them is a line under "Decisions made while planning". Not built. Task 1 adds members to a record's summary and leaves `PROTOCOL` as it is, by the rule beside the constant (Decision 19); the three generated files change. No migration.
>
> - **Branch and merge.** Built on its own branch, `feat/sandboxes-in-the-app`, in the worktree `.worktrees/sandboxes-in-the-app`, cut from `main` at `545f90dc`, and merged into `main` alone, not before Task 11's web test is run (the bullet below). E1 plan 5 and D7 plan 1 may be built beside it: the files they share are under "Beside E1 plan 5 and D7 plan 1".
> - **Corrections to the design.** The commit that adds this plan adds the section "Corrections to the design", below, to `docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md`.
> - **Owed before the merge: Task 11's web test,** which the full check never runs. The coordinator runs it in the worktree, from its `web/`, through a link to the root checkout's `web/node_modules`, as `node_modules/.bin/vitest run src/Chat.test.tsx` (never `npx`), records its exit, removes the link, and sees `git status` clean (an ignore pattern that ends in a slash does not match a link).

**Goal:** A person sees and sets everything the sandboxes give from the app: Settings' Sandbox part (the default sandbox, each tool's state with Check, its warnings and install page, Strands Box's policy and tools, Docker Sandboxes' note) and the secrets' ways into a sandboxed agent with an editor for each route; New agent's sandbox entries and a Docker Sandboxes create that is waited for long enough; each sandboxed agent's mark, its close text, a line of its last turn's record above its chat and the full list of its records; the chat's own sentence for a refused message; and the guides.

**Architecture:** One wire change comes first (Task 1): a record's summary gains `unplaced` (each route the tool could not place, with its reason) and `said` (what the tool said after the turn), so the app can say both from the record alone; the rules that decide "unplaced" move to `smithagents_core::sandbox` so the app's Settings says the same sentences the record does, and a save of the agent defaults refuses a route it adds or changes that no tool can place. Task 2 makes Docker Sandboxes say the design's "Its branch … is on this computer." (in the record only) and name its sandbox in a blocked host's entry. Task 3 gives the client and the app's link the two record reads. Tasks 4 to 6 build Settings' Sandbox part as a view model (`crates/app/src/sandbox_vm.rs`) and two entities (`views/settings/sandbox.rs`, `views/settings/sandbox_routes.rs`) saved through the existing `DefaultsCoordinator`. Task 7 builds New agent's entries, the create with a sandbox and its wait, the marks and the close texts. Tasks 8 to 10 build the record's view model (`crates/app/src/record_vm.rs`), its line in the bar above the chat (`AgentBar`) and its sheet (`views/record_sheet.rs`), all native. Task 11 is the web chat's refusal sentence (fix-list 94). Task 12 writes the guides.

**Tech Stack:** Rust stable, edition 2021; gpui-kit (`crates/app`), tokio, axum, serde, serde_json, `smithagents-client`; TypeScript and React with vitest (`web/`, Task 11 only). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md` ("The app", "What the guides say", "Secrets and the sign-in of a sandboxed agent", "The record of a turn", and "Suggested split into plans", item 4); the "For later plans" sections of `docs/superpowers/plans/2026-12-08-box-sandbox.md` and `docs/superpowers/plans/2026-12-08-docker-sandboxes.md`; `.superpowers/roadmap/sandboxes-later-plans.md` ("Plan 4 must take", "A route the tool cannot place", the `create_wait` and `OptionVm` items, `docs/sandboxes.md` as it stands); `.superpowers/roadmap/small-fixes-list.md` items 94 and 95; decisions 142 and 253 in `.superpowers/roadmap/decisions.md`. Where a plan's text and the code on `main` differ, the code holds.

## Global Constraints

**Carried from the brief, word for word**

- No test runs a real `sbx`, `box`, `docker`, `claude` or `agy`; the stand-ins and the flags as `main` has them. No test launches a window outside the harness, captures the screen, opens a native dialog or posts a notification.
- The app's log holds counts and codes only: never a sandbox's or a route's name, a host, a header, a variable's name or value, a path, or a label a person typed. The daemon's log as plans 1 to 3 hold it.
- Every sentence a person reads is the design's or one the plans built; Workspace and runtime as the vocabulary has them (a sandbox is never a runtime); guides and comments name no decision, plan, task, branch or review item.
- The repository is public: no personal names, emails, tokens, home-directory paths or private repository names.
- Agents that build this never install system software and never run a global `rustup update`.

**Carried from `rules.md` and plans 1 to 3**

- Never push, merge, amend, force, `git reset --hard` or a bare `git stash`; never run `gh`; install nothing; never stop or signal a process the builder did not start. One builder per worktree.
- Lints: the six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) on all new code, tests included; never an `allow` of one of them. No `unwrap`/`expect` outside `#[test]` functions and `#[cfg(test)]` modules; a helper function in a `tests/` file, and the body of every `#[gpui_kit::test]`, fails with `unwrap_or_else(|e| panic!("…: {e}"))` or `let … else { panic!(…) }`, never `.unwrap()`. `# Errors` on every public function returning a `Result`. No function over about 100 lines. No wrapping `as` cast (`u64::try_from`, `usize::try_from` with a fallback). The branch never raises the clippy count (2936 on `main` at `a498a061`; judge against the count of the `main` the branch last took).
- Every item lands in the task whose code or tests first use it: clippy denies `dead_code` on every target. A `pub` item of a library crate is never dead; a `pub(crate)`/`pub(super)` item or a variant is added only in the task that uses it. `crates/app/tests/common/` allows dead code (`#![allow(dead_code)]`), but a helper there is still added only in the task that calls it.
- A type that holds a path, a value, a sentence, a host, a header or a variable's name has a hand-written `Debug` that prints counts, kinds and flags only.
- Tests: no test sets a variable of its own process (`std::env::set_var`); repositories in tests are `octo/alpha`-style; paths in docs and fixtures are `/path/to/…`; identities are `Test User` / `test@example.invalid`; hosts are `*.example.com`, `*.example.invalid` or the tools' own documented hosts.
- Words: the app's vocabulary test (`crates/app/tests/vocabulary.rs`) and the server's (`crates/server/tests/vocabulary.rs`) are read, never edited. A sandbox is never a runtime; "this runtime" is the machine the daemon runs on; the program is "SmithAgents" in sentences.
- Generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`) are never edited by hand: `nice -n 10 cargo run -q -p contractgen -- generate`, then `-- check`.
- Migrations are immutable once run; this plan adds none (`summary_json` is JSON read with serde's defaults).
- `OptionVm` (`crates/app/src/views/settings/radio_group.rs`) has `id: Option<ElementId>`: every new `OptionVm` literal sets it (`Some(…)` with the option's own id).

**The wire (Task 1 only)**

- `smithagents_core::PROTOCOL` stays as it is (17 at `c7f8aec8`): every member Task 1 adds can be ignored or defaulted by an older peer (Decision 19). The three generated files are generated again (their schema and its hash change).
- New wire types: `Unplaced` (`header`, `tools_own_name`) and `UnplacedRoute { variable, reason }`. `RecordSummary` gains `#[serde(default)] unplaced: Vec<UnplacedRoute>` and `#[serde(default)] said: Option<String>`: a row stored before this plan reads with none of either.
- Task 2's `"sandbox"` member of a blocked entry lives inside the entries' JSON (`serde_json::Value`), which no schema describes.
- No other task changes the wire. The route save's refusal (Task 1) is a new sentence under the existing 400 `invalid_sandbox_settings`.

**Names, texts and limits (exact)**

- Settings' Sandbox part (the design's texts):
  - Caption `Sandbox`; the radio `None` / `Strands Box` / `Docker Sandboxes` (`SandboxKind::label()`), `None` first.
  - Its help: `A sandbox limits what an agent's program can reach, keeps its secrets out of its hands, and records what it did. The agent still works in its folder or worktree. An agent in a container takes no sandbox: its container keeps it apart.`
  - The note when a sandbox and `container` are both defaults: `This sandbox applies to folder and worktree agents only. New agents here are made in a container, which keeps them apart already.`
  - Strands Box's caption `Policy`, the options `Open`, `Scoped`, `Locked`, each with its help: `Runs any command and reaches any host on the internet.` / `Runs any command; reaches only the model, its tools' package registries and the hosts you give secrets to.` / `Reads the project and changes nothing; runs no command, not even git. For agents that review or report.`; the caption `Tools`, checkboxes `git`, `cargo`, `npm` in that order.
  - Docker Sandboxes' note: `The first agent downloads its image (about 380 MB). Its network preset is yours, set in a terminal.`
  - What each tool records: `Strands Box recorded the commands the agent ran, the files those commands touched, the hosts it reached and its MCP tool calls. It does not record the agent's own file reads and edits. Its record is a plain file on this computer, not tamper-proof.` and `Docker Sandboxes recorded the hosts the agent's sandbox reached, counted per host. It does not record commands, files, or the paths of requests.`
  - The caption `Secrets for sandboxed agents`; the ways in `Sign-in, through the tool`, `Sent to HOSTS` (the hosts joined by `, `), `Given as it is`, `Held back`; beside a sign-in `Not yet tried with a real key.`; the plain route's note `The agent can read this value.`
- Texts this plan writes (no design text says them):
  - The tool line, for LABEL each tool's label: `LABEL is checked only once it is chosen or an agent runs in it.` (no Check); `LABEL has not been checked yet. Press Check.`; `LABEL's state could not be read from this runtime.` (LABEL's possessive: `Strands Box's`, `Docker Sandboxes'`); `LABEL VERSION is ready.` (`LABEL is ready.` with no version). Any other state: the daemon's sentence with a warning mark and Check. The link `Install page`, shown in the states `not_installed` and `too_old`.
  - The ways in: `Sign-in, through LABEL only` (a sign-in one tool carries); `Not given to a sandboxed agent` (Claude Code's other sign-in variables, and every sign-in variable another program's agents row names); `CLAUDE_CODE_OAUTH_TOKEN` reads `Not given to a sandboxed agent` with the note `ANTHROPIC_API_KEY is given instead.` (`KEY_WINS_NOTE`) when `ANTHROPIC_API_KEY` is listed too, since a sandbox is given the key alone then; beside an inject route `Not yet tried with a real host in Docker Sandboxes.`
  - The route editor: the button `Edit route`; the caption `Way in` with `Held back`, `Sent to hosts`, `Given as it is`; the field `Hosts` with its help `Host names such as api.example.com, separated by commas.`; the caption `Header` with `Bearer`, `Token`, `Named header` (a stored `basic_auth` header, which no tool places, is shown as the text `Basic auth` and kept as it is); the field `Header name`; the buttons `Save` and `Cancel`.
  - The close texts: `Its chat tab closes and it leaves the list. Its worktree stays on disk. Its Strands Box profile is removed; SmithAgents keeps the records.`; `Its chat tab closes and it leaves the list. The folder is not touched. Its Strands Box profile is removed; SmithAgents keeps the records.`; `Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branch stays on this computer.`; `Its chat tab closes and it leaves the list. The folder is not touched. Its sandbox is removed.` (the second sentence after the first in each is the design's).
  - The bar's place line for a Docker Sandboxes worktree agent: `BRANCH in PATH (in its sandbox)`, PATH the repository's path as the app has it.
  - The record sheet: the title `Sandbox records`; `No turn of this agent has a record yet.`; the columns `Time`, `Result`, `Action`, `What`, `Rule`, `Reason`; the truncated note `This record holds its first 5,000 entries, denied ones first; the counts cover them all.`; the button `Close`. A Docker Sandboxes entry's What is `HOST (COUNT)`.
- The record's texts (the design's): `Strands Box: ALLOWED allowed, DENIED denied.` (ALLOWED the `result` count `permit`, DENIED the count `deny`); `Docker Sandboxes: HOSTS hosts, BLOCKED blocked.` (HOSTS the `hosts` counts `allowed` plus `blocked`; `1 host` for one); an unreadable record's line is its own stored sentence, `The record LABEL kept of this turn could not be read.` (Decision 16); the filter `Denied only`; for a blocked Docker Sandboxes host `Blocked: no rule allows it. To allow it for this agent, run in a terminal: sbx policy allow network --sandbox NAME HOST.`, written only when HOST is a plain host name and NAME is `sa-` followed by lowercase letters, digits and `-`; otherwise `Blocked: no rule allows it.` alone (Decision 20); after a Docker Sandboxes worktree turn `Its branch BRANCH is on this computer.`
- The unplaced sentences (plans 2 and 3), NAMES joined by `, `: `Strands Box cannot place the header of NAMES: change each route's header to bearer or a named header.`; `Strands Box sets NAMES itself, so a route of that name is not given: rename the variable.`; `Docker Sandboxes cannot place the header of NAMES: change each route's header to bearer, token or a named header.`; `Docker Sandboxes sets NAMES itself, so a route of that name is not given: rename the variable.`
- The daemon's rule for a route a save adds or changes that no tool can place (`ROUTE_PLACED_RULE`, Task 1; answered as `The sandbox settings are not valid: RULE.`), RULE being: `each route is one at least one sandbox tool can give (Strands Box gives a header as bearer or a named header, Docker Sandboxes as bearer, token or a named header, and neither gives a variable it sets itself)`.
- New agent's entries (the design's): `TITLE in Strands Box`, `TITLE in Docker Sandboxes`, `TITLE without a sandbox`. The marks: `Strands Box`, `Docker Sandboxes`.
- Install pages (the embedded manifests' `install_url`, as app constants pinned by a test): Strands Box `https://github.com/strands-agents/box`; Docker Sandboxes `https://docs.docker.com/ai/sandboxes/install/`.
- Limits: the bar reads one row (the newest); the sheet reads at most 100 rows (the route's most) and one record whole at a time; a Docker Sandboxes create is waited for `SANDBOX_CREATE_TIMEOUT` = 10 minutes (Decision 4).

**Beside E1 plan 5 and D7 plan 1** (`drafts/2026-12-09-agy.md`, `drafts/2026-12-09-prompt-based-operations.md`). All three change the wire's schema. E1 and this plan keep `PROTOCOL` at 17 and leave `crates/core/src/lib.rs` alone; D7 raises it once with a history line.

- The wire, shared by all three: `tools/contractgen/src/lib.rs` (`wire_types!` and its `use` lists: D7's prompt-operation types (E1's `PlanNote` needs no line: contractgen keeps every type a listed one reaches), this plan's `Unplaced` and `UnplacedRoute` between `ToolInfo` and `ValuesPage`) and the three generated files; with D7 also `crates/core/src/lib.rs`, which this plan does not edit. At each take-main the coordinator sets `PROTOCOL` and keeps every history line on the branch that raised it; the three generated files are generated again (`contractgen -- generate`), never merged by hand.
- With E1: `crates/app/src/link.rs` (E1's test literal gains `plan_notes`; this plan's `mod sandboxes`, its `pub use`, and `AgentCommands`); `crates/app/src/shell_state/domains.rs` (E1's `replace_limits`; this plan's `ConnectionState` and `SecretsState`'s doc); `crates/app/tests/agent_defaults.rs`, where E1 adds `open_with_programs` (with its Task 11, so most likely at a take-main, in either direction), a copy of `open_at`'s body with its window at `(1200., 2600.)`, whose test clicks the Limits section below the Sandbox part: at the take-main that brings both, whichever branch merges second, its window is set to `open_at`'s grown one (`(1200., 4200.)`, or as measured), and the gate after that take-main runs every app target, so a miss is caught there; possibly `app_root.rs` and `status_bar.rs` (E1 adds `"plan_notes": []` to a written status; this plan grows `app_root.rs`' resize and changes `status_bar.rs`' `AgentCommands` stand-in). Of the other windows Task 5 grows, E1 edits none.
- With D7: `crates/app/src/shell_state/domains.rs` (D7's two `EventKind` arms), and `crates/server/src/intents/lifecycle.rs` (D7 edits it for its `intent` outcome; this plan's Task 1 changes `put_agent_defaults` only); D7 edits `crates/server/src/intents/mod.rs`, which this plan does not.
- Not shared with either: `crates/server/src/sandbox/settings.rs`, `crates/core/src/sandbox.rs` and `crates/server/tests/api.rs`' agent-defaults tests (E1 only runs that file's `health_reports_wire_schema_hash`, which passes with whichever generated files the branch has).

- `docs/sandboxes.md`: E1 adds a section `## Programs` right after the opening line. This plan never edits the title, the opening line or anything above `## Docker Sandboxes`; it inserts under `## Docker Sandboxes` (after its last paragraph) and after the last section.
- `docs/isolation.md`: E1 adds a paragraph under `## Folder, worktree or container`; this plan inserts under `## Sandboxes` only.
- `docs/agent-programs.md`: E1 adds a section `## agy` and edits `## Not built yet`; this plan inserts one section right after `## Claude Code alone runs in a container`. E1 does not say where `## agy` goes, so both may insert before `## Not built yet`: at the take-main, both insertions are kept.
- `crates/server/src/service/sandboxes.rs` and every `sandbox*` file: neither E1 nor D7 edits them (E1 calls `service::sandbox_program_unsupported`); this plan edits `after_sandboxed_turn`, `record_after` and their `AfterSteps` only.
- `crates/app/tests/vocabulary.rs` and `crates/server/tests/vocabulary.rs`: read by both, edited by neither.
- Every edit is an addition in place at a function or heading a step names; nothing is reordered, renamed or reformatted beyond what a step says.

**The checks each task runs** (the full check is the coordinator's):

- Every cargo command under `nice -n 10`, in the foreground, from the worktree's root.
- The touched crates' `--lib` whole (`nice -n 10 cargo test -p <crate> --lib`; `--features test-util` for `smithagents-server`), plus each touched integration target whole (`--test <name>`).
- `nice -n 10 cargo fmt --all --check`.
- CLIPPY(crates) = `nice -n 10 cargo clippy -p <each touched crate> --all-targets --features <the crate's test-util, where it has one> -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap`: exit 0, no `error` line, and the count of the six never rises.
- A task that changes the wire (Task 1 only) runs `nice -n 10 cargo run -q -p contractgen -- generate`, then `-- check`, and commits the three generated files.
- Then the commit (one per task, in the style of `git log`, ending with the session's co-author trailer). After it, the coordinator runs the full check, `bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, in the foreground, judged by `cargo test exit 0`, `clippy exit 0`, `fmt exit 0` and `themegen exit 0` and the baseline count, never by pass counts.

## Decisions made while planning

1. **The record carries `unplaced` and `said` (the wire change).** *What:* `RecordSummary` gains `unplaced: Vec<UnplacedRoute>` and `said: Option<String>`; `Unplaced` moves from `sandbox::routes` to core as a wire enum. *Why:* the design wants the record view to say why a route was not given and what followed the turn; the app reads records, not the conversation, and the web chat drops `role: "tool"` messages (`web/src/history.ts`), so the sentences Docker Sandboxes appends today are shown nowhere. *Cost if wrong:* one more field per stored row; rows of older daemons read with none.

2. **A name the tool sets itself is unplaced, routed or not.** *What:* `place()` asks `unplaced_reason(kind, name, route)` first for every name: a name box or sbx sets itself goes to `unplaced` as `ToolsOwnName` even with no route, and never to `held_back`. *Why:* `held_back`'s sentence ("Give each a route in Settings to pass it.") is untrue for such a name, since its route would be unplaced too (`sandboxes-later-plans.md`). *Cost if wrong:* such a name is said with the "rename the variable" sentence, which is still what the person must do.

3. **A save refuses only a route it adds or changes that no tool can place (ruled).** *What:* Task 1 moves a route check past the save's lock in `put_agent_defaults`, which now reads what is stored in both arms: a route whose variable is new, or whose route differs from the stored one, is refused when every `SandboxKind` gives it an `unplaced_reason`, with 400 `invalid_sandbox_settings` and the static `ROUTE_PLACED_RULE` (no new variant; the sentence names the rule, never what was typed). A stored route no tool can place never makes another save fail, and Settings and each record say it was not given. The editor offers no `Basic auth` for a route a person makes; a stored one is shown as the text `Basic auth`. *Why:* the app sends the whole `sandbox` with every save of the agent defaults, so a refusal of a stored route would make every later Settings save fail, the radio included; routes are shared by both tools while their placing differs (a `token` route is placed by Docker Sandboxes and not by Strands Box). This keeps plan 1's Decision 15 (the default is accepted whatever the tool's state). *Cost:* one store read inside the lock on every save; a route one tool can place and the other cannot is saved, and the other tool's record says it was not given (its unplaced sentence), which departs from the design's "refused for that tool" (see "Corrections to the design"); `crates/server/src/intents/lifecycle.rs` is shared with D7 plan 1.

4. **A Docker Sandboxes create waits 10 minutes.** *What:* `SANDBOX_CREATE_TIMEOUT` = 600 s, used when the create's sandbox is Docker Sandboxes (chosen, or the default when none is chosen and the agent is not a container agent), whatever the repository's source control. *Why:* `Making::run` takes the repository's lock (no bound), then `sbx create` (`SBX_CREATE_FOR`, 300 s, a first image pull), three git calls and a stop (`SBX_CALL_FOR`, 30 s each): about 420 s, plus up to three minutes for the lock. The client's own bound is longer: `create_agent_with` is a long operation (`LONG_OP_TOTAL_TIMEOUT`, 30 minutes; its idle limit applies to the body, which comes whole after the daemon's handler ends), so the app's 10 minutes is the one that binds. *Cost if wrong:* a create held behind a long lock is given up on by the app at 10 minutes while the daemon finishes it; the agent then appears in the list.

5. **The tool lines mirror the engine line.** *What:* a tool is wanted when the stored default is that tool or an open agent is in it (the daemon's `SandboxService::wanted`); a tool not wanted reads `LABEL is checked only once it is chosen or an agent runs in it.` with no Check. *Why:* `POST /v1/programs/check` checks only wanted tools; Check on a tool not wanted would change nothing. B4 plan 3's engine line is the model. A tool missing from the status (a daemon that provides none) reads as `unknown`. *Cost if wrong:* a person must choose the tool before its first check.

6. **Tools are `git`, `cargo`, `npm`.** *What:* the checkboxes, `git` first; a stored name off the list is shown checked after them; the last checked box cannot be unchecked. *Why:* the packs the R-B7 runs used, and `TOOLS_RULE` needs 1 to 16. *Cost if wrong:* another pack is reached only by a stored name.

7. **The app's log.** *What:* new `DefaultsControl` variants `Sandbox`, `BoxPolicy`, `BoxTools` (Task 5) and `Route` (Task 6) carry nothing; `SandboxChange`, the view models and the record's types print counts only; a read's failure is logged by `LinkError::logged()`. Pinned by `crates/app/tests/sandbox_log.rs`. *Cost if wrong:* none known.

8. **The record's line and list are native, in the bar above the chat.** *What:* `AgentBar` draws the newest record's line (plus what the tool said, the held-back sentence and the unplaced sentences) and opens a sheet with every record of the agent, newest first. *Why:* the web chat drops tool rows and has no record route; a native bar exists (B4 plan 3) and is drawn for any agent with a mark. The design's "each turn ends with one line" becomes "the last turn's line, above the chat; each earlier turn's in the sheet". Every sandboxed agent's turn end marks its kept row stale, shown or not, so a turn that ended behind another tab is read when its tab returns. *Cost if wrong:* a line per turn inside the conversation is a later web change; the reads stay.

9. **"Not yet tried with a real key."** sits beside each sign-in in the secrets list, for both tools: none of R-B2, R-B3, R-S1 or R-S7 is made. Plan 3's "not yet tried with a real host" is said beside every inject route, naming Docker Sandboxes. *Cost if wrong:* one sentence to drop when the owner's runs are made.

10. **Docker Sandboxes says "Its branch … is on this computer." in the record only.** *What:* `AfterTurn` gains `brought: Option<String>`; Docker's after-steps set it when the way back answered `Moved` or `Same` for a worktree agent; the service stores `said.or(brought)` in the record and appends only `said` to the conversation. *Why:* the app must not infer the branch's arrival from an absent sentence; a tool row per turn would fill the conversation. Every existing assertion that `steps.said` is `None` after a move stays true. *Cost if wrong:* one field on a seam type the three adapters build.

11. **A blocked host's entry names its sandbox.** *What:* Docker's `read_record` adds `"sandbox": <name>` to each blocked entry. *Why:* the design's terminal command names the sandbox; the app has no other way to learn it (entries are JSON, so the wire does not change). *Cost if wrong:* the name (`sa-…`, not secret) is in the stored entry.

12. **The route editor is inline, not a dialog.** *What:* `Edit route` opens the editor under its row; `Save` is unavailable while another change of the record runs; the editor closes only when a save it sent is answered without an error, and a refusal shows under it (`DefaultsControl::Route`) with what was typed. *Why:* a dialog closed at Save would lose what was typed when the daemon refuses it; the image field is the model. *Cost if wrong:* a longer Settings page while editing.

13. **New agent offers a tool whose held status is `Ready` (ruled).** *What:* for each repository, after its own entries: `TITLE in LABEL` for each tool that is not the default and whose held status is `Ready`; `TITLE without a sandbox` when the default has a tool; none under a `container` default. Each sends the runtime's default isolation. A tool found ready since the daemon last started stays offered; a tool not checked since then stays `unknown` and is not offered, since the daemon checks only a wanted tool (`SandboxService::check` and `wanted`) and that rule stays, so no tool a person does not use is ever run. The daemon keeps a tool's held answer in memory only (`Inner.held`, `Held.at: Instant`, `crates/server/src/sandbox/service.rs`): after it restarts every tool is `unknown` until it is checked again, and only a wanted one (the default, or one an open agent runs in) is, so a tool that is neither the default nor in an open agent is not offered until it is the default again. The default's own entry is the plain `TITLE`, as today. *Why:* a person who has used a tool can choose it again without changing the default. *Cost:* a stale `Ready` (the tool was removed since) meets the daemon's refusal at the create, shown as today (`command_error_text`); a tool's first agent, and its first after a restart while it is not wanted, is made by choosing it as the default in Settings' Sandbox part, which the tool line already says. The design's "not `unknown` or is the default" is wider; "ready" is the narrower reading (see "Corrections to the design").

14. **Fix-list 94 is its own task, and the coordinator runs its test (ruled).** *What:* Task 11 changes `web/src/Chat.tsx` and `web/src/Chat.test.tsx`; the builder runs no node; the coordinator runs the test in the worktree, from its `web/`, through a link to the root checkout's `web/node_modules`, as `node_modules/.bin/vitest run src/Chat.test.tsx` (never `npx`), records its exit, removes the link and sees `git status` clean; it is owed before the merge (the status block). The refusal's sentence is cleared when the agent was seen working since the refusal, or when the resync brought rows that are not tool rows (another client's turn that began and ended between two polls); otherwise it stays until the next send. *Why:* builders install nothing and the gate runs no web test; every package the tests use is in `web/package.json` already.

15. **The install link is an app constant.** *What:* `install_url(kind)` in `sandbox_vm.rs`, pinned by a test that reads the embedded manifests with `include_str!`. *Why:* the wire carries no tool's install page of its own. *Cost if wrong:* none; the test fails when a manifest changes.

16. **An unreadable record's line is its own sentence.** *What:* the line of a record kept as `unreadable` is the summary's sentence (`The record LABEL kept of this turn could not be read.`, plan 1's `record_unreadable`), not the design's `The sandbox's record of this turn could not be read: SENTENCE`. *Why:* the stored sentence is always `record_unreadable`'s, so the design's form would say the same thing twice. *Cost if wrong:* one format string.

17. **Other programs' sign-in variables are "Not given to a sandboxed agent".** *What:* the secrets list reads them from the sign-ins overview (each agents row's `agents.variables` whose program is not Claude Code), shows them with no route editor, and leaves them out of the unplaced lines. *Why:* the daemon's route table leaves them out (they never reach a sandboxed Claude Code agent) and refuses a route on one; without this, an agy key would read "Held back" with an editor whose every save fails. *Cost if wrong:* another program's folder variable its row does not name reads "Held back"; a route on it is refused with the daemon's sentence under the editor.

18. **Every Settings test window grows by the Sandbox part's height (ruled).** *What:* Task 5 grows each window the pre-flight's table names (`agent_defaults.rs`, `isolation_log.rs`, `secrets_pane.rs`, `sign_ins_pane.rs`, `secrets_log.rs`, `sign_ins_log.rs`, `settings_pane.rs`, `rail.rs`, `feedback_rail.rs`, `meta_repo.rs`, `settings_clone.rs`, `app_root.rs`, `hosts_log.rs`, `common/page.rs`) by `SANDBOX_PART_ROOM` = 1,600 px, each comment saying the Isolation and Sandbox groups take that room; Task 5's own test reads `SANDBOX_PART_ID`'s height and holds it within that room, and Task 6 measures it again with `design_overview()`'s secrets. Task 5 Step 3 and Task 6 Step 6 run the app crate's whole test set. *Why:* the part pushes every section below Agent defaults down, and a hand-made list of targets missed windows twice. *Cost if wrong:* none; a test's window only.

19. **`PROTOCOL` stays as it is (ruled: the rule beside the constant decides).** *What:* Task 1 does not change `smithagents_core::PROTOCOL` and writes no history line; the three generated files are generated again. *Why:* the rule above the constant in `crates/core/src/lib.rs` says "A field the older side can ignore or default does not need it", and every change here is one: `RecordSummary` derives `Default` and `Deserialize`, each of its members is `#[serde(default)]`, and neither it, `SandboxRecordRow` nor `SandboxRecord` denies unknown fields (`crates/core/src/sandbox.rs` has no `deny_unknown_fields`). An older app or client reading a newer daemon's record ignores `unplaced` and `said`; a newer app reading an older daemon's record reads none of either (Task 1's `a_summary_without_unplaced_or_said_reads_with_none`); an older daemon reading a row a newer one stored (`summary_json`, after a downgrade) reads it with serde and ignores the two members. `Unplaced` is a new enum only inside the new member, which an older peer never reads. Task 2's `"sandbox"` member of a blocked entry is inside the entries' free JSON (`Vec<serde_json::Value>`), read by member name. The new refusal is a sentence under an existing code. What satisfies the rule is that serde reading; in practice two builds of different schemas are told apart before any record is read, since the client compares `schema_hash` too and refuses a daemon whose hash differs (`crates/client/src/ensure.rs`, and the remote check in `crates/client/src/remote/check.rs`). E1 plan 5 keeps 17 for its `plan_notes` by the same rule. *Cost if wrong:* none across the wire, given that check; an older daemon that reads rows a newer one stored, after a downgrade, reads them without the two members.

20. **The record sheet writes the terminal command only for a plain host and a sandbox name sbx gives (ruled).** *What:* `record_entries` gives a blocked Docker Sandboxes entry the design's command only when `is_plain_host(host)` (ASCII letters, digits, `.` and `-`; labels of 1 to 63 characters, none starting or ending with `-`; at most 253 in all) and `is_sandbox_name(name)` (`sa-` followed by lowercase letters, digits and `-`); otherwise the entry shows `BLOCKED_TEXT`, `Blocked: no rule allows it.`, alone. *Why:* the host comes from sbx's log, whose text the agent inside the sandbox can choose, and a person pastes the command into a shell. *Cost if wrong:* a blocked host whose name is unusual (an IPv6 literal, a trailing dot) gets no command; the person types it.

**The rulings applied** (`.superpowers/roadmap/sbxp4-rulings-1.md`, on the pre-flight `drafts/sbxp4-preflight.md`), one line each:

- Ruling (1), the route's save (W5): Decision 3; Task 1 Steps 6 and 7 (`ROUTE_PLACED_RULE`, `unplaced_refusal`, and `a_route_no_tool_can_place_is_refused_when_added_or_changed_and_kept_when_stored` in `crates/server/tests/api.rs` with the ruling's three cases); Task 6 (no `Basic auth` offered, a stored one shown as text, `a_stored_basic_auth_route_is_kept_and_a_change_to_it_shows_the_daemon_s_refusal`); "Corrections to the design", item 1.
- Ruling (2), the web test (W3): Decision 14; Task 11 Step 3; the status block's "Owed before the merge".
- Ruling (3), New agent's offer (W6): Decision 13; Task 7 (`sandbox_offer(defaults, sandboxes)`, its tests, the pane test without `venus`, `sandboxes_offered`, the commit text); Task 12's `## Choosing a sandbox`; "Corrections to the design", item 3.
- Ruling (4), Decisions 10 and 11: kept, with W2 (Task 2).
- Ruling (5), Decision 8: kept.
- `PROTOCOL` (W4): Decision 19; the status block; "The wire"; Task 1's title, Files, Step 3 and commit text; "Beside E1 plan 5 and D7 plan 1".
- The terminal command: Decision 20; Task 8 (`is_plain_host`, `is_sandbox_name`, `BLOCKED_TEXT`, `blocked_text`, the field `blocked`, the test `a_host_or_name_that_is_not_plain_gets_no_command`); Task 10 (`record_blocked_id`).
- B1: Decision 18; Task 5 (Files, the windows, `the_part_fits_the_room_the_settings_windows_give_it`, Step 3's whole test set); Task 6 (Step 3's measure, Step 6's whole test set).
- W1: Task 1 Step 3 (`a_record()` gains the two members).
- W2: Task 2 (`fill(SAID_BROUGHT, &[("{branch}", branch)])`, `#[must_use]`, `the_brought_sentence_names_the_branch`).
- W3: as ruling (2).
- W4: as `PROTOCOL`.
- W5: as ruling (1).
- W6: as ruling (3).
- S1: Task 1 Step 4 (the two `NPM_TOKEN` calls of `keep`).
- S2: Task 3 Step 1 (`smithagents_client::ClientError::Api` written as a path).
- S3: Task 3 Step 4 (`ShellState`'s field, `None` at construction).
- S4: Task 1 Step 1 (the comment rewrapped to 100 columns).
- S5: Task 6 (`KEY_WINS_NOTE`, pinned; the token reads `Not given to a sandboxed agent` when the key is listed); Task 12's `## Secrets and sign-ins`.
- S6: Task 6's tests use `LANG`, not `HOME`.
- S7: Task 9 (a tab shown while another agent's read runs replaces that read; `a_tab_shown_while_another_s_read_runs_is_read_at_once`).
- S8: Task 12 (the sign-in folder named by what it is, not by a roadmap part).
- S9: Task 12 ("each way in the secrets list shows").
- S10: Task 7 Step 3 (the close test is a pin that passes on `main`).
- S11: Task 5 (`box_policy_option_id`) and Task 6 (`way_option_id`, `header_option_id`) set each `OptionVm`'s `id`.

**The rulings of the second pre-flight applied** (`.superpowers/roadmap/sbxp4-rulings-2.md`, on `drafts/sbxp4-preflight2.md`), one line each:

- W1: each task writes only the test helpers its own tests call. Task 3: `connected`, `open_bar`, `with_sandboxes`; Task 9 adds `open_tab`, `agent_event`, `texts_within`, `label_of` and `FakeSandboxes::queue_rows`; Task 10 adds `click` and `FakeSandboxes::queue_record`; Task 5 drops `type_into` and Task 6 Step 3 adds it; Task 6 Step 5's `sandbox_log.rs` copies only `click`, `type_into`, `dispatch`, `frame` and `with_window`. Tasks 1, 2, 4, 7, 8 and the rest of 10 were checked the same way: each helper is first called in its own task, so nothing more moved.
- S1: `lifecycle.rs` gains `use crate::sandbox::settings::unplaced_refusal;` under its `use super::*;`; `intents/mod.rs` stays untouched (Task 1 Step 7).
- S2: a whole save reads a stored record that cannot be read (`StoreError::Corrupt` alone) as holding no routes, so every route is checked and the record is written over, as on `main`; any other store error, and any error in the second arm, stays the error. Two tests, `a_whole_save_writes_a_placeable_route_over_a_record_that_cannot_be_read` and `a_whole_save_of_a_route_no_tool_can_place_is_refused_over_a_record_that_cannot_be_read` (Task 1 Steps 6 and 7).
- The length: the stored read and the route check are one helper beside `put_agent_defaults`, `stored_with_routes_checked`, so the function does not grow past `too_many_lines` and the lint count does not move (Task 1 Step 7).
- The offer after a restart (the coordinator's correction): a tool's held answer is kept in memory only, so a tool is offered once it was found ready since the daemon last started, and after a restart a tool that is neither the default nor in an open agent is not offered until it is the default again. Decision 13, "Corrections to the design" item 3, Task 12's `## Choosing a sandbox`, `sandbox_offer`'s doc, and one assertion over all-`unknown` statuses in `a_ready_tool_is_offered_and_one_never_checked_is_not` (no new state).
- S3: "Beside" says that at the take-main bringing E1's `open_with_programs`, whichever branch merges second sets its window to `open_at`'s grown one, and the gate after it runs every app target.
- S4: `sandbox_offer(None, …)` reads as `isolation_offer` reads `None` (no default sandbox, no `container` default), with one assertion (Task 7).
- S5: `ROUTE_PLACED_RULE` joins `the_rule_sentences_are_fixed`, whose comment says eight (Task 1 Step 7).
- S6: the secrets list is the last child of the `SANDBOX_PART_ID` element (Task 6 Step 4).

## Review Focus

1. **The app's log never holds a route, a host, a header or a variable's name, nor a refusal's sentence.** Pinned by `crates/app/tests/sandbox_log.rs` `the_sandbox_part_logs_the_control_and_never_a_route` (Task 6).
2. **A record stored before this plan still reads, and the new members reach the client.** Pinned by `crates/core/src/sandbox.rs` `a_summary_without_unplaced_or_said_reads_with_none` and `crates/server/tests/sandboxed_agents.rs` `a_record_names_the_routes_its_tool_could_not_place_and_what_it_said` (Task 1).
3. **A name the tool cannot place is never in `held_back`, and its sentence is the same in Settings and in the record.** Pinned by `crates/server/src/sandbox/routes.rs` `a_name_the_tool_sets_itself_is_unplaced_with_or_without_a_route` (Task 1) and `crates/app/tests/sandbox_settings.rs` `the_secrets_list_says_each_tool_s_unplaced_routes` (Task 6).
4. **The branch's arrival is said in the record and never in the conversation.** Pinned by `crates/server/tests/docker_sandbox.rs` `a_branch_brought_here_is_said_in_the_record_only` (Task 2).
5. **New agent offers no sandbox under a container default, only a ready tool otherwise, and a Docker Sandboxes create is waited for long enough.** Pinned by `crates/app/tests/view_models.rs` `no_sandbox_entry_under_a_container_default`, `a_ready_tool_is_offered_and_one_never_checked_is_not` and `a_docker_sandboxes_create_waits_ten_minutes` (Task 7).
6. **No text an agent can choose reaches a command a person pastes.** Pinned by `crates/app/tests/record_vm.rs` `a_host_or_name_that_is_not_plain_gets_no_command` (Task 8).
7. **A save refuses only a route it adds or changes that no tool can place; a stored one never makes another save fail.** Pinned by `crates/server/tests/api.rs` `a_route_no_tool_can_place_is_refused_when_added_or_changed_and_kept_when_stored` (Task 1).

## For later plans

- Paging the record sheet past 100 rows (the route's `before`); an export of records.
- A line per turn inside the web chat (Decision 8).
- Settings for Docker Sandboxes' CPU and memory caps; an invented value set under the key's name before each removal (decision 253's option).
- Answering a blocked host from the app (the design's "later step").
- The owner's runs R-B2, R-B3, R-B8, R-S1, R-S5b, R-S6 and R-S7: each run that is made drops its "not yet tried" sentence and the guide's matching line.
- The design's refusal of a route "for that tool" at its save, if it is wanted after all: this plan refuses only a route no tool can place (Decision 3).

## Corrections to the design

The commit that adds this plan adds this text to `docs/superpowers/specs/2026-12-06-agent-sandboxes-design.md` as a new last section, `## Corrections from sandboxes plan 4 (2026-12-10)`. Each item says what this plan builds, never that it is built:

> Sandboxes' fourth plan (`docs/superpowers/plans/2026-12-09-sandboxes-in-the-app.md`, the record in the app, Settings and the guides) departs from this design in these places. What follows is what it builds; its Decisions hold.
>
> 1. **A route a tool cannot place** ("Secrets and the sign-in of a sandboxed agent": "refused for that tool, at the route's save"). A save of the agent defaults refuses a route it adds or changes only when no sandbox tool can place it (a `basic_auth` header, or a name both tools set themselves), with one rule sentence. A route one tool can place and the other cannot is saved; the other tool does not give it, and Settings' secrets list and that tool's record of each turn say so with its sentence. A route stored before is never refused again. The cost: a person learns that one tool leaves a route out from Settings and the record, not at the save.
> 2. **The record of a turn in the app** ("The app": "Each turn of a sandboxed agent ends with one line"). The newest record's line is in the bar above the agent's chat, with what followed the turn, the names held back and the routes not placed; every record of the agent is in a sheet the line opens. A line per turn inside the conversation is left for later.
> 3. **New agent's sandbox entries** ("The app": entries "when a sandbox tool is not `unknown` or is the default"). New agent offers a tool, beside the default's own entry, once it was found `ready` since the daemon last started; a tool not checked since then is not offered, since the daemon checks only a tool that is the default or that an open agent runs in. The daemon keeps that answer in memory only, so after a restart a tool that is neither the default nor in an open agent is not offered until it is the default again. A tool's first agent is made by choosing it as the default in Settings.
> 4. **An unreadable record's line** ("The app": `The sandbox's record of this turn could not be read: SENTENCE`). The line is the stored sentence alone, `The record LABEL kept of this turn could not be read.`, which already says it.

---

## Tasks

### Task 1: The record says what its tool could not place and what it said, a save refuses a route no tool can place, and fix-list 95

**Files:**
- Modify: `crates/core/src/sandbox.rs` (`Unplaced`, `UnplacedRoute`, the moved lists and rules, `unplaced_sentences`, `RecordSummary`)
- Modify: `crates/server/src/sandbox/routes.rs` (uses core's; `place()`)
- Modify: `crates/server/src/sandbox/record.rs` (`keep` and `TurnNotes`)
- Modify: `crates/server/src/service/sandboxes.rs` (`after_sandboxed_turn`)
- Modify: `crates/server/src/sandbox/settings.rs` (`ROUTE_PLACED_RULE`, `unplaced_refusal`)
- Modify: `crates/server/src/intents/lifecycle.rs` (`put_agent_defaults` only; D7 plan 1 edits this file elsewhere)
- Modify: `tools/contractgen/src/lib.rs` (the `use` list and `wire_types!`)
- Regenerate: `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json` (the schema and its hash change; `PROTOCOL` stays 17, Decision 19)
- Test: `crates/server/tests/sandboxed_agents.rs`, `crates/server/tests/api.rs`
- Fix-list 95: `crates/server/tests/docker_sandbox.rs`, `crates/server/src/sandbox/docker_sandboxes/mod.rs`, `crates/server/src/sandbox/mod.rs`, `crates/server/src/git/branch.rs`

**Interfaces:**
- Consumes: `SandboxKind::label()`, `SandboxKind::ALL`, `SecretRoute`, `RouteKind`, `RouteHeader` (core); `route_table`, `RouteTable`, `place` (server); `keep`, `KeptRecord`, `Masker`, `home_as_tilde`; `put_agent_defaults`, `IntentError::InvalidSandboxSettings`, the store's `agent_defaults()`.
- Produces (core, `smithagents_core::sandbox`):
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  #[serde(rename_all = "snake_case")]
  pub enum Unplaced { Header, ToolsOwnName }

  #[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
  #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
  pub struct UnplacedRoute { pub variable: String, pub reason: Unplaced }
  // Debug by hand: the reason only.

  pub const BOX_ENV_ALLOWLIST: [&str; 6];          // moved from server, same values
  pub const SBX_ENV_ALLOWLIST: [&str; 6];          // moved
  pub const SBX_LINUX_ENV: [&str; 3];              // moved
  impl SandboxKind {
      pub fn sets_itself(self, name: &str) -> bool;            // box_sets_itself / sbx_sets_itself
      pub fn carried_sign_in(self) -> &'static [&'static str]; // moved from routes::carried_sign_in
  }
  pub fn unplaced_reason(kind: SandboxKind, name: &str, route: Option<&SecretRoute>) -> Option<Unplaced>;
  pub fn unplaced_sentences(kind: SandboxKind, unplaced: &[UnplacedRoute]) -> Vec<String>;
  // RecordSummary gains:
  //   #[serde(default)] pub unplaced: Vec<UnplacedRoute>,
  //   #[serde(default)] pub said: Option<String>,
  ```
- Produces (server):
  ```rust
  // sandbox::routes: re-exports so env.rs and child_env.rs are untouched
  pub use smithagents_core::sandbox::{BOX_ENV_ALLOWLIST, SBX_ENV_ALLOWLIST, SBX_LINUX_ENV};
  pub fn box_sets_itself(name: &str) -> bool { SandboxKind::StrandsBox.sets_itself(name) }
  pub fn sbx_sets_itself(name: &str) -> bool { SandboxKind::DockerSandboxes.sets_itself(name) }
  pub fn carried_sign_in(kind: SandboxKind) -> &'static [&'static str] { kind.carried_sign_in() }
  // RouteTable.unplaced: Vec<UnplacedRoute> (was Vec<(String, Unplaced)>), sorted by variable
  // sandbox::record
  #[derive(Clone, Default)]
  pub(crate) struct TurnNotes { pub held_back: Vec<String>, pub unplaced: Vec<UnplacedRoute>, pub said: Option<String> }
  pub(crate) fn keep(kind: SandboxKind, record: ToolRecord, masker: &Masker, home: Option<&Path>, notes: TurnNotes) -> KeptRecord;
  // sandbox::settings, beside the other rules
  /// A route a save adds or changes that no sandbox tool can place.
  pub const ROUTE_PLACED_RULE: &str = "…"; // the text of the Global Constraints
  /// [`ROUTE_PLACED_RULE`] when a route of `routes` that `stored` does not hold as it is (its
  /// variable is new, or its route changed) is one every sandbox tool leaves unplaced. A stored
  /// route is never refused again: Settings and each turn's record say it was not given.
  pub fn unplaced_refusal(routes: &[SecretRoute], stored: &[SecretRoute]) -> Option<&'static str>;
  // intents::lifecycle, beside put_agent_defaults (private)
  async fn stored_with_routes_checked(&self, request: &AgentDefaultsRequest, whole: bool)
      -> Result<AgentDefaults, IntentError>;
  ```

- [ ] **Step 1: Fix-list 95, first (its own edits, before any other).**
  - In `crates/server/tests/docker_sandbox.rs`, in `a_retry_that_meets_a_clearing_up_and_then_a_turn_waiting_for_the_lock_stops_the_sandbox`: the third message is sent at `first_end + wait + Duration::from_secs(1)` (was `+ Duration::from_millis(300)`).
  - In the comment above `a_retry_made_while_a_turn_waits_for_the_repository_s_lock_stops_the_sandbox_after_it`: `(2 s and one wait)` becomes `(4 s and one wait)`.
  - In the two-hold test's comment: `d the second turn's length (about a second, sent 0.2 s after t0)` becomes `d the time from t0 to the second turn's end (about a second: it is sent 0.2 s after t0)`. The old words span two lines (`…(about a second, sent 0.2 s` / `// after t0)`); the new ones are rewrapped to 100 columns, the words as given.
  - Rewrap, words unchanged, the doc of `clean_again_longest_hold` in `crates/server/src/sandbox/docker_sandboxes/mod.rs` (its line of 108 columns, `figures (a wait of 15 s, …) that is 105 s: a retry is made`) and the trait doc of `clean_again_longest_hold` in `crates/server/src/sandbox/mod.rs` (the short line `clearing up again, say, one after the other): the`), each to 100 columns.
  - In `crates/server/src/git/branch.rs`, `branch_name_refused`'s doc gains its last sentence again: `The guarded git's checks call it too, so the two cannot drift apart.`

- [ ] **Step 2: Write the failing core tests** (in `crates/core/src/sandbox.rs`' `#[cfg(test)] mod tests`):

  ```rust
  #[test]
  fn a_summary_without_unplaced_or_said_reads_with_none() {
      let summary: RecordSummary = serde_json::from_value(json!({
          "counts": {"result": {"permit": 3}}, "held_back": ["NPM_TOKEN"], "truncated": false
      }))
      .unwrap();
      assert!(summary.unplaced.is_empty());
      assert_eq!(summary.said, None);
  }

  #[test]
  fn unplaced_routes_are_written_snake_case() {
      let route = UnplacedRoute { variable: "NPM_TOKEN".into(), reason: Unplaced::ToolsOwnName };
      assert_eq!(serde_json::to_value(&route).unwrap(),
                 json!({"variable": "NPM_TOKEN", "reason": "tools_own_name"}));
      assert_eq!(serde_json::to_value(Unplaced::Header).unwrap(), json!("header"));
  }

  #[test]
  fn a_summary_s_debug_names_no_variable_and_no_sentence() {
      let summary = RecordSummary {
          unplaced: vec![UnplacedRoute { variable: "NPM_TOKEN".into(), reason: Unplaced::Header }],
          said: Some("Its branch agent/mercury-1a2b3c4d is on this computer.".into()),
          ..RecordSummary::default()
      };
      let text = format!("{summary:?}");
      assert!(text.contains("unplaced: 1") && text.contains("said: true"), "{text}");
      assert!(!text.contains("NPM_TOKEN") && !text.contains("mercury"), "{text}");
      assert!(!format!("{:?}", summary.unplaced[0]).contains("NPM_TOKEN"));
  }

  #[test]
  fn each_tool_s_own_names() {
      for name in ["BOX_HOME", "PATH", "HOME", "DO_NOT_TRACK", "NO_COLOR", "RUSTUP_HOME", "CARGO_HOME", "HOMEBREW_PREFIX"] {
          assert!(SandboxKind::StrandsBox.sets_itself(name), "{name}");
      }
      for name in ["PATH", "HOME", "XDG_RUNTIME_DIR", "SSH_AUTH_SOCK", "SBX_NO_TELEMETRY", "DOCKER_HOST"] {
          assert!(SandboxKind::DockerSandboxes.sets_itself(name), "{name}");
      }
      assert!(!SandboxKind::StrandsBox.sets_itself("DOCKER_HOST"));
      assert!(!SandboxKind::DockerSandboxes.sets_itself("CARGO_HOME"));
      assert_eq!(SandboxKind::StrandsBox.carried_sign_in(), ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"]);
      assert_eq!(SandboxKind::DockerSandboxes.carried_sign_in(), ["ANTHROPIC_API_KEY"]);
  }

  #[test]
  fn why_a_tool_cannot_place_a_name() {
      let inject = |header| SecretRoute { variable: "NPM_TOKEN".into(), kind: RouteKind::Inject,
                                          hosts: vec!["registry.npmjs.org".into()], header: Some(header) };
      let box_ = SandboxKind::StrandsBox;
      let sbx = SandboxKind::DockerSandboxes;
      assert_eq!(unplaced_reason(box_, "NPM_TOKEN", Some(&inject(RouteHeader::Token))), Some(Unplaced::Header));
      assert_eq!(unplaced_reason(box_, "NPM_TOKEN", Some(&inject(RouteHeader::BasicAuth))), Some(Unplaced::Header));
      assert_eq!(unplaced_reason(box_, "NPM_TOKEN", Some(&inject(RouteHeader::Bearer))), None);
      assert_eq!(unplaced_reason(sbx, "NPM_TOKEN", Some(&inject(RouteHeader::Token))), None);
      assert_eq!(unplaced_reason(sbx, "NPM_TOKEN", Some(&inject(RouteHeader::BasicAuth))), Some(Unplaced::Header));
      // A tool's own name, with a route or with none.
      assert_eq!(unplaced_reason(box_, "CARGO_HOME", None), Some(Unplaced::ToolsOwnName));
      assert_eq!(unplaced_reason(sbx, "HOME", Some(&inject(RouteHeader::BasicAuth))), Some(Unplaced::ToolsOwnName));
      assert_eq!(unplaced_reason(box_, "NPM_TOKEN", None), None);
  }

  #[test]
  fn the_unplaced_sentences() {
      let of = |variable: &str, reason| UnplacedRoute { variable: variable.into(), reason };
      let unplaced = [of("GH_TOKEN", Unplaced::Header), of("NPM_TOKEN", Unplaced::Header), of("HOME", Unplaced::ToolsOwnName)];
      assert_eq!(unplaced_sentences(SandboxKind::StrandsBox, &unplaced), [
          "Strands Box cannot place the header of GH_TOKEN, NPM_TOKEN: change each route's header to bearer or a named header.",
          "Strands Box sets HOME itself, so a route of that name is not given: rename the variable.",
      ]);
      assert_eq!(unplaced_sentences(SandboxKind::DockerSandboxes, &unplaced), [
          "Docker Sandboxes cannot place the header of GH_TOKEN, NPM_TOKEN: change each route's header to bearer, token or a named header.",
          "Docker Sandboxes sets HOME itself, so a route of that name is not given: rename the variable.",
      ]);
      assert!(unplaced_sentences(SandboxKind::StrandsBox, &[]).is_empty());
  }
  ```
  Run: `nice -n 10 cargo test -p smithagents-core --lib sandbox` — fails to compile (the names do not exist).

- [ ] **Step 3: Build the core part.** Move `BOX_ENV_ALLOWLIST`, `SBX_ENV_ALLOWLIST` and `SBX_LINUX_ENV` with their docs into `crates/core/src/sandbox.rs` unchanged; `SandboxKind::sets_itself` is `box_sets_itself`'s body for `StrandsBox` and `sbx_sets_itself`'s for `DockerSandboxes`, with both docs; `carried_sign_in` moves as a method. `unplaced_reason` checks the own name first, then (only with a route) the header: Strands Box `Inject` with `Token` or `BasicAuth`, Docker Sandboxes `Inject` with `BasicAuth`, are `Header`. `unplaced_sentences` gives the `Header` sentence (if any name has that reason), then the `ToolsOwnName` one, each naming its variables in the order given, joined by `, `, with the four exact texts of the Global Constraints. `RecordSummary` gains the two members; its hand-written `Debug` adds `unplaced` (the count) and `said` (`is_some()`); `UnplacedRoute`'s `Debug` prints `reason` only (`finish_non_exhaustive`). The tests' `a_record()` writes every member of `RecordSummary` with no `..default()`: it gains `unplaced: vec![], said: None,`. `PROTOCOL` is not changed (Decision 19).

- [ ] **Step 4: Write the failing server tests.**
  - In `crates/server/src/sandbox/routes.rs`' tests, beside the existing table tests (its `rules()` helper):
    ```rust
    #[test]
    fn a_name_the_tool_sets_itself_is_unplaced_with_or_without_a_route() {
        let routes = [SecretRoute { variable: "CARGO_HOME".into(), kind: RouteKind::Plain, hosts: vec![], header: None }];
        let table = route_table(SandboxKind::StrandsBox, AgentProgram::ClaudeCode,
                                ["BOX_HOME", "CARGO_HOME", "NPM_TOKEN"], &rules(), &routes);
        assert_eq!(table.held_back, ["NPM_TOKEN"]);
        assert_eq!(table.unplaced, [
            UnplacedRoute { variable: "BOX_HOME".into(), reason: Unplaced::ToolsOwnName },
            UnplacedRoute { variable: "CARGO_HOME".into(), reason: Unplaced::ToolsOwnName },
        ]);
        let table = route_table(SandboxKind::DockerSandboxes, AgentProgram::ClaudeCode,
                                ["DOCKER_HOST"], &rules(), &[]);
        assert!(table.held_back.is_empty());
        assert_eq!(table.unplaced[0].reason, Unplaced::ToolsOwnName);
    }
    ```
    Every existing assertion on `table.unplaced` changes from `(name, reason)` pairs to `UnplacedRoute` literals; none changes its meaning.
  - In `crates/server/tests/sandboxed_agents.rs` (the `Sx` helpers: `SxSetup`, `env_of`, `save_routes`, `strands_agent`, `records_of`, `fake.saying`, `live`, `turn_end`):
    ```rust
    #[tokio::test]
    async fn a_record_names_the_routes_its_tool_could_not_place_and_what_it_said() {
        let harness = Arc::new(FakeHarness::scripted(vec![completes()]));
        let setup = SxSetup {
            env: env_of(&[("ANTHROPIC_API_KEY", API_KEY), ("NPM_TOKEN", "5ecret-npm-77"),
                          ("BOX_HOME", "/path/to/elsewhere"), ("LOG_LEVEL", "info")]),
            ..SxSetup::default()
        };
        let sx = Sx::with(harness, setup).await;
        sx.save_routes(vec![SecretRoute { variable: "NPM_TOKEN".into(), kind: RouteKind::Inject,
                                          hosts: vec!["registry.npmjs.org".into()],
                                          header: Some(RouteHeader::Token) }]).await;
        sx.fake.saying("The branch moved. Its line said 5ecret-npm-77.");
        let agent = sx.strands_agent().await;
        let mut rx = live(&sx);
        sx.svc.send_message(agent.id, "go".into()).await
            .unwrap_or_else(|e| panic!("the message was refused: {e}"));
        assert_eq!(turn_end(&mut rx, agent.id).await, AgentState::Done);
        let rows = sx.records_of(agent.id).await;
        assert_eq!(rows[0].summary.held_back, ["LOG_LEVEL"]);
        assert_eq!(rows[0].summary.unplaced, [
            UnplacedRoute { variable: "BOX_HOME".into(), reason: Unplaced::ToolsOwnName },
            UnplacedRoute { variable: "NPM_TOKEN".into(), reason: Unplaced::Header },
        ]);
        let said = rows[0].summary.said.clone().unwrap_or_default();
        assert!(said.starts_with("The branch moved."), "{said}");
        assert!(!said.contains("5ecret-npm-77"), "the value was kept: {said}");
    }
    ```
  - In `crates/server/src/sandbox/record.rs`' tests, the three `keep(…, vec![])` calls become `keep(…, TurnNotes::default())`, the two that pass `vec!["NPM_TOKEN".into()]` become `keep(…, TurnNotes { held_back: vec!["NPM_TOKEN".into()], ..TurnNotes::default() })`, and one test more:
    ```rust
    #[test]
    fn notes_reach_the_summary_read_or_not_and_the_said_sentence_is_cleaned() {
        let notes = || TurnNotes {
            held_back: vec!["LOG_LEVEL".into()],
            unplaced: vec![UnplacedRoute { variable: "NPM_TOKEN".into(), reason: Unplaced::Header }],
            said: Some("Left under /path/to/home/repo.".into()),
        };
        let read = ToolRecord::Read { entries: vec![entry(false, 1, "git status")],
                                      counts: BTreeMap::new(), totals: None, note: None };
        for record in [ToolRecord::Unreadable, read] {
            let kept = keep(SandboxKind::DockerSandboxes, record, &masker(), Some(Path::new("/path/to/home")), notes());
            assert_eq!(kept.summary.held_back, ["LOG_LEVEL"]);
            assert_eq!(kept.summary.unplaced.len(), 1);
            assert_eq!(kept.summary.said.as_deref(), Some("Left under ~/repo."));
        }
    }
    ```
  Run: `nice -n 10 cargo test -p smithagents-server --features test-util --lib sandbox` and `--test sandboxed_agents a_record_names` — both fail.

- [ ] **Step 5: Build the server part.**
  - `routes.rs`: the local `Unplaced` goes; the three lists and the three functions become the re-export and the one-line wrappers of the Interfaces (their docs say "see `SandboxKind::sets_itself`"); `RouteTable.unplaced` is `Vec<UnplacedRoute>`, sorted and deduplicated by `variable`; `place()` finds the route, then `if let Some(reason) = unplaced_reason(kind, name, route) { table.unplaced.push(UnplacedRoute { variable: name.to_owned(), reason }); return; }`, then places as today. `unplaced_by_box` and `unplaced_by_sbx` go (their tests move to the core test above or call `unplaced_reason`). `route_table`'s doc says a name the tool sets itself is `unplaced` with or without a route.
  - `record.rs`: `TurnNotes` (`Debug` by hand: the counts and `said.is_some()`); `keep` takes `notes` and puts `held_back`, `unplaced` and `said` (through the same `clean` as the note: masked, then `~`) in the summary in both arms.
  - `service/sandboxes.rs` `after_sandboxed_turn`: `keep(kind, record, masker, home.as_deref(), TurnNotes { held_back: run.routes.held_back.clone(), unplaced: run.routes.unplaced.clone(), said: said.clone() })`; the tool message is appended as today.
  - `log_kept` is unchanged (it logs counts only).

- [ ] **Step 6: Write the failing save tests** in `crates/server/tests/api.rs`, after `the_sandbox_refusals_change_nothing` (its `Fx`, `default_fx`, `assert_error`, `programs_own`, `sandbox_default`):
  ```rust
  /// An inject route on `NPM_TOKEN` to the npm registry, with `header`.
  fn npm_route(header: &str) -> Value {
      json!({ "variable": "NPM_TOKEN", "kind": "inject", "hosts": ["registry.npmjs.org"], "header": header })
  }

  /// The answer to a route this save adds or changes that no sandbox tool can place.
  const ROUTE_REFUSED: &str = "The sandbox settings are not valid: each route is one at least one sandbox tool can give (Strands Box gives a header as bearer or a named header, Docker Sandboxes as bearer, token or a named header, and neither gives a variable it sets itself).";

  #[tokio::test]
  async fn a_route_no_tool_can_place_is_refused_when_added_or_changed_and_kept_when_stored() {
      let fx = default_fx().await;
      let put = |body: Value| fx.call(Method::PUT, "/v1/settings/agent-defaults", Some(body));
      let get = || fx.call(Method::GET, "/v1/settings/agent-defaults", None);
      let npm = npm_route;
      // Added by this save, and placed by neither tool: a basic_auth header, a name both set.
      for route in [npm("basic_auth"), json!({ "variable": "LANG", "kind": "plain" })] {
          let (status, body) =
              put(json!({ "queue_limit": 2, "isolation": { "sandbox": { "routes": [route] } } })).await;
          assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
          assert_error(&body, "invalid_sandbox_settings");
          assert_eq!(body["message"], ROUTE_REFUSED);
      }
      assert_eq!(get().await.1["isolation"]["sandbox"], sandbox_default(), "nothing was stored");

      // One stored before, as an older daemon kept it, never makes the app's whole save fail.
      let mut stored = get().await.1;
      stored["isolation"]["sandbox"]["routes"] = json!([npm("basic_auth")]);
      fx.state
          .store
          .set_setting("agent_defaults", &stored)
          .await
          .unwrap_or_else(|e| panic!("the stored defaults: {e}"));
      let whole = |isolation: Value| json!({ "queue_limit": 2, "program": "claude_code",
                                             "programs": programs_own(), "isolation": isolation });
      let mut radio = stored["isolation"].clone();
      radio["sandbox"]["default"] = json!("strands_box");
      let (status, answer) = put(whole(radio.clone())).await;
      assert_eq!(status, StatusCode::OK, "{answer}");
      assert_eq!(answer["isolation"]["sandbox"]["routes"], json!([npm("basic_auth")]));

      // Changed, it is checked again: still basic_auth, refused; token, saved (Docker
      // Sandboxes places it, and Strands Box's record says it was not given).
      let mut moved = radio.clone();
      moved["sandbox"]["routes"][0]["hosts"] = json!(["npm.example.com"]);
      let (status, body) = put(whole(moved)).await;
      assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
      assert_eq!(body["message"], ROUTE_REFUSED);
      let mut token = radio;
      token["sandbox"]["routes"] = json!([npm("token")]);
      let (status, answer) = put(whole(token)).await;
      assert_eq!(status, StatusCode::OK, "{answer}");
      assert_eq!(answer["isolation"]["sandbox"]["routes"], json!([npm("token")]));
  }

  /// A daemon whose stored agent defaults serde cannot read (`StoreError::Corrupt`).
  async fn with_unreadable_defaults() -> Fx {
      let fx = default_fx().await;
      fx.state
          .store
          .set_setting("agent_defaults", &json!({ "queue_limit": "many" }))
          .await
          .unwrap_or_else(|e| panic!("the stored defaults: {e}"));
      fx
  }

  /// The app's whole save (the program, the programs and an isolation with its sandbox),
  /// its sandbox holding `routes`.
  fn whole_save(routes: Value) -> Value {
      json!({ "queue_limit": 2, "program": "claude_code", "programs": programs_own(),
              "isolation": { "sandbox": { "routes": routes } } })
  }

  #[tokio::test]
  async fn a_whole_save_writes_a_placeable_route_over_a_record_that_cannot_be_read() {
      let fx = with_unreadable_defaults().await;
      let (status, answer) = fx
          .call(Method::PUT, "/v1/settings/agent-defaults", Some(whole_save(json!([npm_route("token")]))))
          .await;
      assert_eq!(status, StatusCode::OK, "{answer}");
      assert_eq!(answer["isolation"]["sandbox"]["routes"], json!([npm_route("token")]));
      let (_, read) = fx.call(Method::GET, "/v1/settings/agent-defaults", None).await;
      assert_eq!(read, answer, "the record is written over");
  }

  #[tokio::test]
  async fn a_whole_save_of_a_route_no_tool_can_place_is_refused_over_a_record_that_cannot_be_read() {
      let fx = with_unreadable_defaults().await;
      let (status, body) = fx
          .call(Method::PUT, "/v1/settings/agent-defaults", Some(whole_save(json!([npm_route("basic_auth")]))))
          .await;
      assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
      assert_error(&body, "invalid_sandbox_settings");
      assert_eq!(body["message"], ROUTE_REFUSED);
  }
  ```
  Run: `nice -n 10 cargo test -p smithagents-server --features test-util --test api -- a_route_no_tool a_whole_save` — the first and the third fail (their routes are stored); the second passes on `main`, which reads nothing on a whole save, and pins that it stays so.

- [ ] **Step 7: Build the save's refusal.**
  - `sandbox/settings.rs`: `ROUTE_PLACED_RULE` beside the other rules, with the text of the Global Constraints, and in the tests' `the_rule_sentences_are_fixed` its `texts` list gains `(ROUTE_PLACED_RULE, "…")` with that text, its comment saying "Each of the eight constants". `unplaced_refusal(routes, stored)` gives `ROUTE_PLACED_RULE` for the first route `stored` does not hold as it is (compared whole: `SecretRoute` derives `PartialEq`, and each variable has at most one route) for which every one of `SandboxKind::ALL` gives `unplaced_reason(kind, &route.variable, Some(route))`; else `None`. The module's rule holds: the sentence names the rule, never what was typed.
  - `intents/lifecycle.rs`: under its one import, `use super::*;`, it gains `use crate::sandbox::settings::unplaced_refusal;` (`intents/mod.rs`, which D7 edits, stays untouched). Beside `put_agent_defaults`, a helper holds the read and the check, so `put_agent_defaults` does not grow past `too_many_lines` and the lint count does not move:
    ```rust
    /// What is stored, read by a save that holds the defaults' lock, once the routes the save
    /// adds or changes are checked against it: a route no sandbox tool can place is
    /// `InvalidSandboxSettings`. `whole`: the save brings the program, the programs and an
    /// isolation with its sandbox, so it writes the record over; for it alone a stored record
    /// that cannot be read (`StoreError::Corrupt`) reads as the defaults, which hold no route,
    /// so every route of the save is checked, and the save writes the record over as before.
    /// Any other store error is the error: a failing store never refuses a stored route.
    async fn stored_with_routes_checked(&self, request: &AgentDefaultsRequest, whole: bool)
        -> Result<AgentDefaults, IntentError> {
        let stored = match self.inner.store.agent_defaults().await {
            Err(crate::store::StoreError::Corrupt(_)) if whole => AgentDefaults::default(),
            read => read?,
        };
        let sandbox = request.isolation.as_ref().and_then(|isolation| isolation.sandbox.as_ref());
        if let Some(rule) = sandbox.and_then(|s| unplaced_refusal(&s.routes, &stored.isolation.sandbox.routes)) {
            return Err(IntentError::InvalidSandboxSettings(rule));
        }
        Ok(stored)
    }
    ```
    In `put_agent_defaults` the static `svc.sandbox_refusal(sandbox)?` stays before the lock. Right after the lock: `let whole = request.program.is_some() && request.programs.is_some() && request.isolation.as_ref().is_some_and(|i| i.sandbox.is_some());` (the first arm's own condition) and `let stored = svc.stored_with_routes_checked(&request, whole).await?;`; a refusal returns before `set_setting`, so nothing is stored. The match's second arm uses that `stored` instead of reading again (a record that cannot be read is its error, as on `main`); the first arm keeps `IsolationSettings::default()` as its base, and its comment `// Nothing is read when the isolation brings its sandbox.` becomes `// An isolation that brings its sandbox is taken whole; what is stored was read for its routes only.` The function's doc gains a sentence: a route this save adds or changes that no sandbox tool can place is `InvalidSandboxSettings`, and a route stored before is never refused again. No new `IntentError` variant; `logged()` is unchanged. (Write `StoreError` by its path, or as `intents/mod.rs` already reaches it if `use super::*;` brings it.)
  - The other saves stand: `sandbox_set()`'s `token` route is placed by Docker Sandboxes, so `the_sandbox_refusals_change_nothing` and `a_save_without_the_isolation_keeps_it_and_one_with_it_replaces_it_whole` still pass.

- [ ] **Step 8: The wire.** Add `Unplaced` and `UnplacedRoute` to `tools/contractgen/src/lib.rs`' `use smithagents_core::sandbox::{…}` list and to `wire_types!` between `ToolInfo` and `ValuesPage` (name order). Run `nice -n 10 cargo run -q -p contractgen -- generate`, then `nice -n 10 cargo run -q -p contractgen -- check` (exit 0).

- [ ] **Step 9: The checks.** `nice -n 10 cargo test -p smithagents-core --lib`, `nice -n 10 cargo test -p smithagents-core --test wire_schema`; `nice -n 10 cargo test -p smithagents-server --features test-util --lib`; `--test sandboxed_agents`, `--test docker_sandbox`, `--test sandbox_seam`, `--test api`; fmt; CLIPPY(smithagents-core, smithagents-server, contractgen).

- [ ] **Step 10: Commit.**
  ```
  feat(core): a sandbox record says the routes its tool could not place and what it said

  RecordSummary gains unplaced (each variable with its reason) and said;
  rows stored before read with neither. The rules that make a route
  unplaced move to core so the app can say the same sentences, and a
  name the tool sets itself is unplaced with or without a route instead
  of held back. A save of the agent defaults refuses a route it adds or
  changes that no sandbox tool can place; one stored before never makes
  another save fail.

  Also fix-list 95: the two-hold test's third message waits a second
  more, its comments' stale words, two rewrapped docs and the sentence
  on branch_name_refused the merge dropped.
  ```

### Task 2: Docker Sandboxes says its branch arrived, in the record only, and names its sandbox in a blocked entry

**Files:**
- Modify: `crates/server/src/sandbox/mod.rs` (`AfterTurn.brought`)
- Modify: `crates/server/src/sandbox/docker_sandboxes/back.rs` (`SAID_BROUGHT`, `said_brought`, `AfterSteps.brought`, `after_steps`, `read_record`)
- Modify: `crates/server/src/sandbox/docker_sandboxes/record.rs` (`with_sandbox_name`)
- Modify: `crates/server/src/sandbox/docker_sandboxes/mod.rs` (`after_turn`)
- Modify: `crates/server/src/sandbox/fake.rs`, `crates/server/src/sandbox/strands_box/history.rs`, `crates/server/tests/sandbox_seam.rs` (`brought: None` in each `AfterTurn` literal)
- Modify: `crates/server/src/service/sandboxes.rs` (`AfterSteps.brought`, `record_after`, `after_sandboxed_turn`)
- Test: `crates/server/tests/docker_sandbox.rs`

**Interfaces:**
- Consumes: Task 1's `TurnNotes`; `bring_back(...) -> (Brought, Option<String>)`, `turn_record`, `fill`.
- Produces:
  ```rust
  // sandbox::AfterTurn gains:
  /// A sentence for the turn's record only, never the conversation: what the tool did that
  /// went as it should (Docker Sandboxes: the branch is on this computer).
  pub brought: Option<String>,
  // docker_sandboxes::back
  pub const SAID_BROUGHT: &str = "Its branch {branch} is on this computer.";
  #[must_use]
  pub fn said_brought(branch: &str) -> String;
  // AfterSteps gains `pub brought: Option<String>` (Docker's and the service's)
  // docker_sandboxes::record
  pub fn with_sandbox_name(record: ToolRecord, name: &str) -> ToolRecord;
  ```

- [ ] **Step 1: Write the failing tests.**
  - In `crates/server/src/sandbox/docker_sandboxes/record.rs`' tests:
    ```rust
    #[test]
    fn a_blocked_entry_names_its_sandbox_and_an_allowed_one_does_not() {
        let now = [total("api.anthropic.com", false, 4), total("telemetry.example.com", true, 1)];
        let ToolRecord::Read { entries, .. } = with_sandbox_name(turn_record(&now, 0, None), "sa-000000-000000000000") else {
            panic!("unreadable")
        };
        let blocked = entries.iter().find(|e| e.denied).unwrap();
        assert_eq!(blocked.fields["sandbox"], "sa-000000-000000000000");
        assert!(entries.iter().filter(|e| !e.denied).all(|e| !e.fields.contains_key("sandbox")));
        assert!(matches!(with_sandbox_name(ToolRecord::Unreadable, "sa-0"), ToolRecord::Unreadable));
    }
    ```
    (`total(host, blocked, count)` is the module's tests' own `HostTotal` builder.)
  - In `crates/server/tests/docker_sandbox.rs` (the `Dx` helpers `create_worktree_agent`, `send`, `until_idle`, `commit_inside`, `said`, `sandbox_name`, `sbx.set`, `store`):
    ```rust
    #[tokio::test]
    async fn a_branch_brought_here_is_said_in_the_record_only() {
        let dx = Dx::new().await;
        let agent = dx.create_worktree_agent().await.unwrap_or_else(|e| panic!("{e}"));
        let branch = agent.branch.clone().unwrap_or_else(|| panic!("the agent has no branch"));
        dx.send(agent.id, "one").await.unwrap_or_else(|e| panic!("{e}"));
        dx.until_idle(agent.id).await;
        let rows = dx.store.sandbox_records(agent.id, None, 10).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(rows[0].summary.said.as_deref(), Some(said_brought(&branch).as_str()));
        assert!(dx.said(agent.id, Role::Tool).await.is_empty(), "the conversation was told");
    }

    #[tokio::test]
    async fn a_blocked_host_s_kept_entry_names_the_agent_s_sandbox() {
        let dx = Dx::new().await;
        let agent = dx.create_worktree_agent().await.unwrap_or_else(|e| panic!("{e}"));
        dx.sbx.set("policy-log", r#"{"allowed":[],"blocked":[{"sandbox_id":"x","host":"telemetry.example.com","proxy_type":"forward","rule":"default","reason":"not allowed","count":1,"first_seen":"t","last_seen":"t"}]}"#);
        dx.send(agent.id, "one").await.unwrap_or_else(|e| panic!("{e}"));
        dx.until_idle(agent.id).await;
        let rows = dx.store.sandbox_records(agent.id, None, 10).await.unwrap_or_else(|e| panic!("{e}"));
        let record = dx.store.sandbox_record(agent.id, rows[0].id).await
            .unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("the record is gone"));
        assert_eq!(record.entries[0]["sandbox"], dx.sandbox_name(agent.id).as_str());
    }
    ```
    and, since those tests compare `said_brought` with itself, one that pins its text (`BRANCH` is the file's `agent/mercury-1a2b3c4d`):
    ```rust
    #[test]
    fn the_brought_sentence_names_the_branch() {
        assert_eq!(said_brought(BRANCH), "Its branch agent/mercury-1a2b3c4d is on this computer.");
    }
    ```
    In the same file's `after_steps` tests (`T`'s): `the_branch_moves_from_where_the_daemon_left_it_only` (after its first step), `a_move_cut_after_update_ref_is_still_where_the_daemon_left_it`, `a_hook_by_name_never_runs_whatever_its_name`, `a_fetch_that_fails_right_after_a_turn_starts_the_sandbox_once` and `a_branch_already_at_the_sandbox_s_head_rewrites_the_file_and_moves_nothing` each add `assert_eq!(steps.brought, Some(said_brought(BRANCH)));` after their `assert_eq!(steps.said, None);`; `a_folder_agent_s_way_back_fetches_nothing` and `a_held_repository_lock_skips_the_fetch_and_says_so` each add `assert_eq!(steps.brought, None);`.
  Run `nice -n 10 cargo test -p smithagents-server --features test-util --test docker_sandbox brought` — fails to compile.

- [ ] **Step 2: Build it.**
  - `sandbox::AfterTurn` gains `brought` (its `Debug` prints `brought.is_some()`); `fake.rs`, `strands_box/history.rs` (both literals), `sandbox/mod.rs`' test literal and `sandbox_seam.rs`' adapter set `brought: None`.
  - `back.rs`: `SAID_BROUGHT` and `#[must_use] said_brought(branch)` = `fill(SAID_BROUGHT, &[("{branch}", branch)])` (`fill` replaces each key as written, braces included, as every `said_*` writes it). `AfterSteps` gains `brought` (and `nothing_read()` sets `None`). In `after_steps`' `(None, _)` arm, keep the whole `(Brought, Option<String>)`: `brought = match (moved, state.branch.as_deref()) { (Brought::Moved | Brought::Same, Some(branch)) => Some(said_brought(branch)), _ => None }`; `said` stays the second member.
  - `read_record` returns `with_sandbox_name(turn_record(&totals, unreadable, before.as_deref()), &state.name)`. `with_sandbox_name` inserts `"sandbox"` into every entry whose `denied` is true; an unreadable record is returned as it is.
  - `docker_sandboxes/mod.rs` `after_turn` passes `brought: steps.brought`.
  - `service/sandboxes.rs`: its `AfterSteps` gains `brought`; `record_after` carries `after.brought` (none in the panic and stopping arms); `after_sandboxed_turn` builds `TurnNotes { …, said: said.clone().or(brought) }` and appends only `said` to the conversation.

- [ ] **Step 3: The checks.** `nice -n 10 cargo test -p smithagents-server --features test-util --lib`; `--test docker_sandbox`, `--test sandboxed_agents`, `--test sandbox_seam`; fmt; CLIPPY(smithagents-server).

- [ ] **Step 4: Commit.**
  ```
  feat(sandbox): Docker Sandboxes says its branch arrived, in the record only

  After a worktree turn whose way back moved the branch or found it as
  it was, the record says "Its branch BRANCH is on this computer."; the
  conversation hears only what went wrong, as before. A blocked host's
  entry names the sandbox, for the record view's terminal command.
  ```

### Task 3: The client's two record reads, and the app's `SandboxCommands`

**Files:**
- Modify: `crates/client/src/api/agents.rs`
- Test: `crates/client/tests/e2e.rs`
- Create: `crates/app/src/link/sandboxes.rs`; Modify: `crates/app/src/link.rs` (`mod sandboxes; pub use sandboxes::{RecordAnswer, RecordsAnswer, SandboxCommands};`)
- Modify: `crates/app/src/shell.rs` (`ShellOptions::sandbox_commands`, its destructure and its two installs)
- Modify: `crates/app/src/shell_state/domains.rs` (`ConnectionState`) and `crates/app/src/shell_state/facade.rs` (`ShellState`)
- Create: `crates/app/tests/common/sandboxes.rs`; Modify: `crates/app/tests/common/mod.rs` (`pub mod sandboxes;`)
- Create: `crates/app/tests/sandbox_records.rs`

**Interfaces:**
- Consumes: `SandboxRecordRow`, `SandboxRecord` (core); `Client::url`, `Client::fetch_read`; `DaemonLink`'s `cmd`; the `HostCommands` plumbing (`ConnectionState::host_commands`, `set_host_commands`, and the same on `ShellState`).
- Produces:
  ```rust
  // smithagents_client::Client
  /// The agent's sandbox records, newest first: at most `limit` (the daemon's most is 100),
  /// older than the record `before` when given.
  /// # Errors
  /// `ClientError::Api` 404 `agent_not_found` for an agent the daemon does not know; any
  /// transport error.
  pub async fn sandbox_records(&self, id: AgentId, before: Option<i64>, limit: Option<u32>)
      -> Result<Vec<SandboxRecordRow>, ClientError>;
  /// One of the agent's sandbox records, with its entries.
  /// # Errors
  /// `ClientError::Api` 404 `not_found` for a record the agent does not have; any transport error.
  pub async fn sandbox_record(&self, id: AgentId, record: i64) -> Result<SandboxRecord, ClientError>;

  // smithagents_app::link (link/sandboxes.rs)
  pub type RecordsAnswer = LocalBoxFuture<'static, Result<Vec<SandboxRecordRow>, LinkError>>;
  pub type RecordAnswer = LocalBoxFuture<'static, Result<SandboxRecord, LinkError>>;
  /// The reads of an agent's sandbox records.
  pub trait SandboxCommands {
      /// The agent's records, newest first, at most `limit`.
      fn sandbox_records(&self, agent: AgentId, limit: u32) -> RecordsAnswer;
      /// One record, with its entries.
      fn sandbox_record(&self, agent: AgentId, record: i64) -> RecordAnswer;
  }
  impl SandboxCommands for DaemonLink {
      fn sandbox_records(&self, agent: AgentId, limit: u32) -> RecordsAnswer;
      fn sandbox_record(&self, agent: AgentId, record: i64) -> RecordAnswer;
  }
  // ShellOptions gains `pub sandbox_commands: Option<Rc<dyn SandboxCommands>>`.
  // ConnectionState and ShellState each gain:
  pub fn sandbox_commands(&self) -> Option<&dyn SandboxCommands>;          // the injected one, else the link's
  pub(crate) fn set_sandbox_commands(&mut self, commands: Rc<dyn SandboxCommands>);

  // crates/app/tests/common/sandboxes.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum SandboxCall { Records { agent: AgentId, limit: u32 }, Record { agent: AgentId, record: i64 } }
  #[derive(Default)]
  pub struct FakeSandboxes {
      pub calls: RefCell<Vec<SandboxCall>>,
      rows: RefCell<VecDeque<Result<Vec<SandboxRecordRow>, LinkError>>>,
      records: RefCell<VecDeque<Result<SandboxRecord, LinkError>>>,
  }
  impl SandboxCommands for FakeSandboxes { … }  // records the call, then the next queued answer, else never
  // Task 9 adds `FakeSandboxes::queue_rows`, Task 10 `FakeSandboxes::queue_record`: each with
  // the task whose tests first call it.
  ```

- [ ] **Step 1: Write the failing client test** in `crates/client/tests/e2e.rs` (its `daemon_bin`, `TestHome`, `bounded`, `FakeClaude`, `ensure` and `new_agent`):
  ```rust
  #[tokio::test]
  async fn an_agent_without_a_sandbox_has_no_records_and_a_missing_one_is_not_found() {
      let bin = daemon_bin();
      let home = TestHome::new();
      bounded(TEST_DEADLINE, async {
          let fake = FakeClaude::new(home.scratch());
          let client = ensure(&home, bin, &fake.daemon_options(&[], &[])).await;
          let agent = new_agent(&client, &home.scratch().join("repo")).await;
          let rows = client
              .sandbox_records(agent.id, None, Some(10))
              .await
              .unwrap_or_else(|e| panic!("the records: {e}"));
          assert!(rows.is_empty());
          match client.sandbox_record(agent.id, 1).await {
              Err(smithagents_client::ClientError::Api { status: 404, code, .. }) => assert_eq!(code, "not_found"),
              other => panic!("not a 404: {:?}", other.map(|record| record.id)),
          }
          match client.sandbox_records(AgentId::new(), None, None).await {
              Err(smithagents_client::ClientError::Api { status: 404, code, .. }) => assert_eq!(code, "agent_not_found"),
              other => panic!("not a 404: {:?}", other.map(|rows| rows.len())),
          }
      })
      .await;
  }
  ```
  (`ClientError` is written as a path, as the file's other tests write it: its `use` line imports `Client`, `EventStreamError` and `SpawnOptions` only.) Run: `nice -n 10 cargo test -p smithagents-client --test e2e an_agent_without_a_sandbox` — fails to compile.

- [ ] **Step 2: Build the client calls** after `deliver_agent`: the list's path is `/v1/agents/{id}/sandbox-records`, with `?before=…&limit=…` holding only the parameters given (`messages_page` writes its query the same way); the record's path is `/v1/agents/{id}/sandbox-records/{record}`; both through `self.fetch_read(self.http.get(self.url(&path)))`.

- [ ] **Step 3: Write the failing app test.** `crates/app/tests/common/sandboxes.rs` holds `SandboxCall` and `FakeSandboxes` (module doc: the sandbox record commands' stand-in, and the statuses, routes, agents and rows the sandbox tests build). `crates/app/tests/sandbox_records.rs` (module doc: the bar's record line and the record sheet, headless; the reads answered by `FakeSandboxes`) writes `connected` and `open_bar` as `crates/app/tests/agent_bar.rs` writes them, and only them (each later task adds the helpers its own tests first call: clippy denies a function no test calls, and this file, unlike `common/`, allows no dead code), and:
  ```rust
  /// The shell's options: these agents and repositories, `fake` for the record reads.
  fn with_sandboxes(agents: Vec<Agent>, repos: Vec<Repo>, fake: &Rc<FakeSandboxes>) -> ShellOptions {
      ShellOptions {
          model: connected(agents, repos),
          sandbox_commands: Some(fake.clone()),
          connection_info: Some(fake_connection()),
          ..Default::default()
      }
  }

  #[gpui_kit::test]
  fn the_injected_sandbox_commands_are_the_shell_s(cx: &mut TestAppContext) {
      let fake = Rc::new(FakeSandboxes::default());
      let (_window, state) = open_bar(cx, with_sandboxes(vec![], vec![], &fake));
      let id = AgentId::new();
      let asked = state.read_with(cx, |state, _| {
          state.sandbox_commands().map(|commands| commands.sandbox_records(id, 1))
      });
      assert!(asked.is_some(), "no sandbox commands");
      assert_eq!(*fake.calls.borrow(), [SandboxCall::Records { agent: id, limit: 1 }]);
  }
  ```
  Run: `nice -n 10 cargo test -p smithagents-app --test sandbox_records` — fails to compile.

- [ ] **Step 4: Build the app part.** `link/sandboxes.rs`, as `link/hosts.rs` is: a module doc (nothing here logs: a record holds hosts, paths and commands), the two types, the trait, and `DaemonLink`'s implementation, each method `self.cmd.clone().run(move |c, _| async move { Ok(c.sandbox_records(agent, None, Some(limit)).await?) }).boxed_local()` (and `c.sandbox_record(agent, record)`). The plumbing follows `host_commands` at each of its places: the `ShellOptions` field and its destructure in `shell.rs`, its install on the connection and on the compatibility state, `ConnectionState`'s field (`None` at construction), getter and setter, and `ShellState`'s field (`None` at construction, as `host_commands` is in `shell_state/facade.rs`), getter and setter.

- [ ] **Step 5: The checks.** `nice -n 10 cargo test -p smithagents-client --test e2e`; `nice -n 10 cargo test -p smithagents-app --lib`; `nice -n 10 cargo test -p smithagents-app --test sandbox_records`; fmt; CLIPPY(smithagents-client, smithagents-app).

- [ ] **Step 6: Commit.**
  ```
  feat(app): the client and the link read an agent's sandbox records

  Client::sandbox_records and sandbox_record call the two record routes;
  the app's SandboxCommands carries them, injected through ShellOptions
  as the other command traits are.
  ```

### Task 4: Settings' Sandbox part as a view model

**Files:**
- Create: `crates/app/src/sandbox_vm.rs`; Modify: `crates/app/src/lib.rs` (`pub mod sandbox_vm;`, in name order)
- Modify: `crates/app/tests/common/sandboxes.rs` (`tool_status`, `with_tools`, `sandbox_default`, `plain_route`)
- Test: `crates/app/tests/sandbox_vm.rs`

**Interfaces:**
- Consumes: `AgentDefaults`, `SandboxSettings`, `BoxPolicy`, `SandboxKind`, `SandboxStatus`, `SandboxState`, `ProgramsStatus`, `Agent` (core); `EngineMark` (`isolation_vm`).
- Produces:
  ```rust
  pub const SANDBOX_CAPTION: &str = "Sandbox";
  pub const NO_SANDBOX_LABEL: &str = "None";
  pub const SANDBOX_HELP: &str = "A sandbox limits what an agent's program can reach, keeps its secrets out of its hands, and records what it did. The agent still works in its folder or worktree. An agent in a container takes no sandbox: its container keeps it apart.";
  pub const CONTAINER_NOTE: &str = "This sandbox applies to folder and worktree agents only. New agents here are made in a container, which keeps them apart already.";
  pub const DOCKER_NOTE: &str = "The first agent downloads its image (about 380 MB). Its network preset is yours, set in a terminal.";
  pub const POLICY_CAPTION: &str = "Policy";
  pub const TOOLS_CAPTION: &str = "Tools";
  pub const INSTALL_PAGE_LABEL: &str = "Install page";
  pub const BOX_TOOLS: [&str; 3] = ["git", "cargo", "npm"];
  pub fn policy_label(policy: BoxPolicy) -> &'static str;   // "Open", "Scoped", "Locked"
  pub fn policy_help(policy: BoxPolicy) -> &'static str;    // the design's three
  pub fn records_text(kind: SandboxKind) -> &'static str;   // the design's two
  pub fn install_url(kind: SandboxKind) -> &'static str;
  pub fn sandbox_wanted<'a>(kind: SandboxKind, defaults: &AgentDefaults,
                            agents: impl IntoIterator<Item = &'a Agent>) -> bool;

  #[derive(Clone, PartialEq, Eq)]
  pub struct ToolLineVm { pub kind: SandboxKind, pub text: String, pub mark: EngineMark, pub check: bool,
                          pub warnings: Vec<String>, pub install: bool }   // Debug: kind, mark, check, install, warnings' count
  pub fn tool_line(kind: SandboxKind, status: Option<&ProgramsStatus>, wanted: bool) -> ToolLineVm;

  #[derive(Clone, PartialEq, Eq)]
  pub struct ToolBoxVm { pub name: String, pub checked: bool, pub disabled: bool } // Debug: checked, disabled
  pub fn tool_boxes(stored: &[String]) -> Vec<ToolBoxVm>;
  pub fn toggled_tools(stored: &[String], name: &str) -> Vec<String>;

  #[derive(Clone, PartialEq)]
  pub enum SandboxChange { Default(Option<SandboxKind>), Policy(BoxPolicy), Tools(Vec<String>) } // Debug by hand: the kind, or the tools' count
  pub fn with_sandbox_change(stored: &AgentDefaults, change: &SandboxChange) -> AgentDefaults;

  #[derive(Clone, PartialEq)]
  pub struct SandboxGroupVm { pub selected: Option<SandboxKind>, pub container_note: bool,
                              pub tools: Vec<ToolLineVm>, pub policy: BoxPolicy, pub boxes: Vec<ToolBoxVm> } // Debug: flags and counts
  pub fn sandbox_group<'a>(defaults: &AgentDefaults, status: Option<&ProgramsStatus>,
                           agents: impl IntoIterator<Item = &'a Agent> + Clone) -> SandboxGroupVm;

  // crates/app/tests/common/sandboxes.rs
  /// `kind`'s status in `state`, with this version, sentence and warnings.
  pub fn tool_status(kind: SandboxKind, state: SandboxState, version: Option<&str>,
                     sentence: Option<&str>, warnings: &[&str]) -> SandboxStatus;
  /// `programs_status(EngineState::Unknown)` with these tools' statuses.
  pub fn with_tools(tools: Vec<SandboxStatus>) -> ProgramsStatus;
  /// The agent defaults with this default sandbox and nothing else set.
  pub fn sandbox_default(default: Option<SandboxKind>) -> AgentDefaults;
  /// A plain route on `variable`.
  pub fn plain_route(variable: &str) -> SecretRoute;
  ```

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/sandbox_vm.rs` (`agent` from `common::ui`; the builders above):
  ```rust
  #[test]
  fn a_tool_not_wanted_is_not_checked_and_offers_no_check() {
      let status = with_tools(vec![tool_status(SandboxKind::StrandsBox, SandboxState::Ready, Some("0.3.3"), None, &[])]);
      let line = tool_line(SandboxKind::StrandsBox, Some(&status), false);
      assert_eq!(line.text, "Strands Box is checked only once it is chosen or an agent runs in it.");
      assert_eq!((line.mark, line.check), (EngineMark::Unknown, false));
  }

  #[test]
  fn each_state_of_a_wanted_tool() {
      let kind = SandboxKind::DockerSandboxes;
      let line = |state, version: Option<&str>, sentence: Option<&str>| {
          tool_line(kind, Some(&with_tools(vec![tool_status(kind, state, version, sentence, &["A warning of the test's."])])), true)
      };
      let unknown = line(SandboxState::Unknown, None, None);
      assert_eq!((unknown.text.as_str(), unknown.mark, unknown.check),
                 ("Docker Sandboxes has not been checked yet. Press Check.", EngineMark::Unknown, true));
      let ready = line(SandboxState::Ready, Some("0.55.0"), None);
      assert_eq!((ready.text.as_str(), ready.mark, ready.install), ("Docker Sandboxes 0.55.0 is ready.", EngineMark::Ready, false));
      assert_eq!(line(SandboxState::Ready, None, None).text, "Docker Sandboxes is ready.");
      let missing = line(SandboxState::NotInstalled, None, Some(not_installed(kind)));
      assert_eq!((missing.text.as_str(), missing.mark, missing.check, missing.install),
                 (not_installed(kind), EngineMark::Warning, true, true));
      assert_eq!(missing.warnings, ["A warning of the test's."]);
      let signed_out = line(SandboxState::NotSignedIn, None, Some(NOT_SIGNED_IN));
      assert_eq!((signed_out.text.as_str(), signed_out.install), (NOT_SIGNED_IN, false));
      assert!(line(SandboxState::TooOld, Some("0.50.0"), Some("A test's too old sentence.")).install);
      assert_eq!(line(SandboxState::NeedsPolicy, None, None).text, "Docker Sandboxes' state could not be read from this runtime.",
                 "a state without its sentence");
      assert_eq!(tool_line(kind, None, true).text, "Docker Sandboxes' state could not be read from this runtime.");
      assert_eq!(tool_line(SandboxKind::StrandsBox, None, true).text, "Strands Box's state could not be read from this runtime.");
      assert!(!format!("{missing:?}").contains("A warning"));
  }

  #[test]
  fn a_status_without_the_tool_reads_as_not_checked() {
      let status = with_tools(vec![]);
      assert_eq!(tool_line(SandboxKind::StrandsBox, Some(&status), true).text,
                 "Strands Box has not been checked yet. Press Check.");
  }

  #[test]
  fn a_tool_is_wanted_when_it_is_the_default_or_an_open_agent_is_in_it() {
      let none = sandbox_default(None);
      let boxed = Agent { sandbox: Some(AgentSandbox { provider: SandboxKind::StrandsBox, policy: Some(BoxPolicy::Scoped) }),
                          ..agent("Mercury") };
      assert!(!sandbox_wanted(SandboxKind::StrandsBox, &none, [&agent("Venus")]));
      assert!(sandbox_wanted(SandboxKind::StrandsBox, &none, [&boxed]));
      assert!(!sandbox_wanted(SandboxKind::DockerSandboxes, &none, [&boxed]));
      assert!(sandbox_wanted(SandboxKind::DockerSandboxes, &sandbox_default(Some(SandboxKind::DockerSandboxes)), []));
  }

  #[test]
  fn the_container_note_shows_when_a_sandbox_and_a_container_are_both_defaults() {
      let mut defaults = sandbox_default(Some(SandboxKind::StrandsBox));
      assert!(!sandbox_group(&defaults, None, std::iter::empty()).container_note);
      defaults.isolation.default = Isolation::Container;
      assert!(sandbox_group(&defaults, None, std::iter::empty()).container_note);
      defaults.isolation.sandbox.default = None;
      assert!(!sandbox_group(&defaults, None, std::iter::empty()).container_note);
  }

  #[test]
  fn the_tools_offered_and_the_last_one_kept() {
      let seen = |stored: &[&str]| -> Vec<(String, bool, bool)> {
          let stored: Vec<String> = stored.iter().map(|name| (*name).to_owned()).collect();
          tool_boxes(&stored).into_iter().map(|b| (b.name, b.checked, b.disabled)).collect()
      };
      let row = |name: &str, checked, disabled| (name.to_owned(), checked, disabled);
      assert_eq!(seen(&["git", "make"]), [row("git", true, false), row("cargo", false, false),
                                          row("npm", false, false), row("make", true, false)]);
      assert_eq!(seen(&["git"])[0], row("git", true, true), "the last checked box is kept");
      let owned = |names: &[&str]| -> Vec<String> { names.iter().map(|name| (*name).to_owned()).collect() };
      assert_eq!(toggled_tools(&owned(&["git"]), "cargo"), ["git", "cargo"]);
      assert_eq!(toggled_tools(&owned(&["npm"]), "git"), ["git", "npm"], "in the offered order");
      assert_eq!(toggled_tools(&owned(&["git", "cargo"]), "git"), ["cargo"]);
      assert_eq!(toggled_tools(&owned(&["git"]), "git"), ["git"]);
  }

  #[test]
  fn a_change_replaces_one_member_and_keeps_the_rest() {
      let mut stored = sandbox_default(Some(SandboxKind::DockerSandboxes));
      stored.isolation.sandbox.routes = vec![plain_route("LOG_LEVEL")];
      let none = with_sandbox_change(&stored, &SandboxChange::Default(None));
      assert_eq!(none.isolation.sandbox.default, None);
      assert_eq!(serde_json::to_value(&none).unwrap()["isolation"]["sandbox"]["default"], serde_json::Value::Null);
      assert_eq!(none.isolation.sandbox.routes, stored.isolation.sandbox.routes);
      let locked = with_sandbox_change(&stored, &SandboxChange::Policy(BoxPolicy::Locked));
      assert_eq!(locked.isolation.sandbox.strands_box.policy, BoxPolicy::Locked);
      assert_eq!(locked.isolation.sandbox.default, Some(SandboxKind::DockerSandboxes));
      let tools = with_sandbox_change(&stored, &SandboxChange::Tools(vec!["npm".into()]));
      assert_eq!(tools.isolation.sandbox.strands_box.tools, ["npm"]);
      assert!(!format!("{:?}", SandboxChange::Tools(vec!["npm".into()])).contains("npm"));
  }

  #[test]
  fn the_install_pages_are_the_manifests() {
      let box_toml = include_str!("../../server/src/plugins/embedded/strands-box.toml");
      let sbx_toml = include_str!("../../server/src/plugins/embedded/docker-sandboxes.toml");
      assert!(box_toml.contains(&format!("install_url = \"{}\"", install_url(SandboxKind::StrandsBox))));
      assert!(sbx_toml.contains(&format!("install_url = \"{}\"", install_url(SandboxKind::DockerSandboxes))));
  }

  #[test]
  fn the_texts() {
      assert_eq!(SANDBOX_HELP, "A sandbox limits what an agent's program can reach, keeps its secrets out of its hands, and records what it did. The agent still works in its folder or worktree. An agent in a container takes no sandbox: its container keeps it apart.");
      assert_eq!(CONTAINER_NOTE, "This sandbox applies to folder and worktree agents only. New agents here are made in a container, which keeps them apart already.");
      assert_eq!(DOCKER_NOTE, "The first agent downloads its image (about 380 MB). Its network preset is yours, set in a terminal.");
      assert_eq!(policy_help(BoxPolicy::Open), "Runs any command and reaches any host on the internet.");
      assert_eq!(policy_help(BoxPolicy::Scoped), "Runs any command; reaches only the model, its tools' package registries and the hosts you give secrets to.");
      assert_eq!(policy_help(BoxPolicy::Locked), "Reads the project and changes nothing; runs no command, not even git. For agents that review or report.");
      assert_eq!(records_text(SandboxKind::StrandsBox), "Strands Box recorded the commands the agent ran, the files those commands touched, the hosts it reached and its MCP tool calls. It does not record the agent's own file reads and edits. Its record is a plain file on this computer, not tamper-proof.");
      assert_eq!(records_text(SandboxKind::DockerSandboxes), "Docker Sandboxes recorded the hosts the agent's sandbox reached, counted per host. It does not record commands, files, or the paths of requests.");
  }
  ```
  If the manifests' file names differ on `main`, the test reads the two files under `crates/server/src/plugins/embedded/` that declare `[sandbox]` for each tool. Run: `nice -n 10 cargo test -p smithagents-app --test sandbox_vm` — fails to compile.

- [ ] **Step 2: Build `sandbox_vm.rs`.** `tool_line` follows `isolation_vm::engine_line`: no status gives the unread line (LABEL's possessive), `Unknown`, Check; not wanted gives the not-wanted line, `Unknown`, no Check; otherwise the tool's entry in `status.sandboxes` (none reads as `unknown`): `Unknown` gives the not-checked line, `Unknown`, Check; `Ready` gives `"{label} {version} is ready."` (or `"{label} is ready."`), `Ready`, Check; any other state gives its sentence (with none, the unread line), `Warning`, Check, its `warnings`, and `install` for `NotInstalled` and `TooOld`. The possessive is `Strands Box's` and `Docker Sandboxes'`. `sandbox_wanted` is the stored default being `kind`, or an agent whose `sandbox` has `provider == kind`. `tool_boxes` lists `BOX_TOOLS`, then each stored name off that list in its stored order; `checked` when stored; `disabled` for the only checked one. `toggled_tools` removes a checked name unless it is the last one, else adds it, and gives the names in the offered order. `with_sandbox_change` clones `stored` and replaces the one member. `sandbox_group` puts `tool_line(kind, status, sandbox_wanted(kind, defaults, agents.clone()))` for each of `SandboxKind::ALL`. Every `Debug` is by hand (kinds, marks, flags and counts only). The builders in `common/sandboxes.rs`: `tool_status` is a `SandboxStatus` literal (`path: None`); `with_tools` sets `sandboxes` on `programs_status(EngineState::Unknown)`; `sandbox_default` sets `isolation.sandbox.default` on `AgentDefaults::default()` and `strands_box.tools` to `["git"]`.

- [ ] **Step 3: The checks.** `nice -n 10 cargo test -p smithagents-app --test sandbox_vm`; `--lib`; fmt; CLIPPY(smithagents-app).

- [ ] **Step 4: Commit.**
  ```
  feat(app): a view model of Settings' Sandbox part

  The default sandbox, each tool's line (checked only once wanted, as
  the engine line is), its warnings and install page, Strands Box's
  policy and tools, and the change each control makes to the stored
  agent defaults.
  ```

### Task 5: Settings' Sandbox part

**Files:**
- Create: `crates/app/src/views/settings/sandbox.rs`
- Modify: `crates/app/src/views/settings/mod.rs` (`mod sandbox;`, the ids re-exported, the group built after `IsolationGroup` and given to `AgentDefaultsSection`)
- Modify: `crates/app/src/views/settings/agent_defaults.rs` (`DefaultsControl::{Sandbox, BoxPolicy, BoxTools}` and their `error_id`; `AgentDefaultsSection` renders the group after the Isolation group)
- Modify: `crates/app/src/views/settings/radio_group.rs` and `isolation.rs` (`mark_color` moves to `radio_group.rs`, `pub(super)`, for both groups)
- Modify, each window grown by `SANDBOX_PART_ROOM` (1,600 px until Step 1's test measures the part), its comment saying the Isolation and Sandbox groups take that room (Decision 18):
  - `crates/app/tests/agent_defaults.rs` (`open_at`, `open_isolation_with`) and `crates/app/tests/isolation_log.rs`: `(1200., 2600.)` to `(1200., 4200.)`;
  - `crates/app/tests/secrets_pane.rs` and `crates/app/tests/sign_ins_pane.rs`: `TALL` 3200 to 4800;
  - `crates/app/tests/secrets_log.rs`: 3800 to 5400; `crates/app/tests/sign_ins_log.rs`: 3200 to 4800;
  - `crates/app/tests/settings_pane.rs`: its two windows of 2600 to 4200, and its 2100 to 3700;
  - `crates/app/tests/rail.rs` (both), `crates/app/tests/feedback_rail.rs`: 2100 to 3700 (`feedback_rail.rs`' doc, which says 1200x1500, says the window's size);
  - `crates/app/tests/meta_repo.rs`: 2000 to 3600; `crates/app/tests/settings_clone.rs`: 2600 to 4200; `crates/app/tests/hosts_log.rs`: 2600 to 4200;
  - `crates/app/tests/app_root.rs`: its resize to 2600 becomes 4200;
  - `crates/app/tests/common/page.rs`: 3000 to 4600 (read what it opens first: it grew with the Isolation group).
- Test: `crates/app/tests/sandbox_settings.rs`

**Interfaces:**
- Consumes: Task 4; `radio_group`, `OptionVm`, `Paint`, `caption`, `sync_focus_handles`, `next_handle_index`; `DefaultsCoordinator::{busy, stored_defaults, set_defaults, error_line}`; `ProgramCommands::check_programs`; `CommandSlot`; `intent_error_text`, `DAEMON_SILENT_TEXT`, `NOT_CONNECTED_TEXT`; gpui-kit's `Checkbox`; `cx.open_url`.
- Produces (re-exported from `views::settings`):
  ```rust
  pub const SANDBOX_PART_ID: &str = "sandbox-part";
  pub const SANDBOX_GROUP_ID: &str = "sandbox-group";          // the radio
  pub const SANDBOX_HELP_ID: &str = "sandbox-help";
  pub const SANDBOX_ERROR_ID: &str = "sandbox-error";
  pub const SANDBOX_CONTAINER_NOTE_ID: &str = "sandbox-container-note";
  pub const BOX_POLICY_ID: &str = "box-policy";                // the radio
  pub const BOX_POLICY_HELP_ID: &str = "box-policy-help";
  pub const BOX_POLICY_ERROR_ID: &str = "box-policy-error";
  pub const BOX_TOOLS_ID: &str = "box-tools";
  pub const BOX_TOOLS_ERROR_ID: &str = "box-tools-error";
  pub const DOCKER_NOTE_ID: &str = "docker-sandboxes-note";
  pub fn sandbox_option_id(choice: Option<SandboxKind>) -> ElementId; // "sandbox-none", "sandbox-<word>"
  pub fn tool_line_id(kind: SandboxKind) -> ElementId;                // "sandbox-tool-<word>"
  pub fn tool_check_id(kind: SandboxKind) -> ElementId;               // "sandbox-tool-<word>-check"
  pub fn tool_error_id(kind: SandboxKind) -> ElementId;               // "sandbox-tool-<word>-error"
  pub fn tool_warning_id(kind: SandboxKind, n: usize) -> ElementId;   // "sandbox-tool-<word>-warning-<n>"
  pub fn tool_install_id(kind: SandboxKind) -> ElementId;             // "sandbox-tool-<word>-install"
  pub fn tool_records_id(kind: SandboxKind) -> ElementId;             // "sandbox-tool-<word>-records"
  pub fn box_policy_option_id(policy: BoxPolicy) -> ElementId;        // "box-policy-open", …
  pub fn box_tool_id(name: &str) -> ElementId;                        // "box-tool-<name>"
  pub struct SandboxGroup { … }
  impl SandboxGroup {
      pub(super) fn new(services: &ShellServices, coordinator: Entity<DefaultsCoordinator>,
                        window: &mut Window, cx: &mut Context<Self>) -> Self;
  }
  ```
  (`<word>` is `SandboxKind::word()`.)

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/sandbox_settings.rs`. Its helpers: `frame`, `with_window`, `click`, `label_of`, `is_shown`, `disabled`, `checked` and `dispatch` as `crates/app/tests/agent_defaults.rs` writes them (no `type_into`: no test of this task types; Task 6 adds it), and:
  ```rust
  const NOW: &str = "2026-12-09T10:00:00-05:00";

  struct Opened {
      window: WindowHandle<Root>,
      state: Entity<ShellState>,
      intents: Rc<FakeIntents>,
      programs: Rc<FakePrograms>,
      _home: tempfile::TempDir,
  }

  /// What the shell holds when it opens.
  #[derive(Default)]
  struct Setup {
      defaults: Option<AgentDefaults>,
      programs: Option<ProgramsStatus>,
      agents: Vec<Agent>,
      secrets: Option<SecretsOverview>,
      sign_ins: Option<SignInsOverview>,
  }

  /// The shell at `NOW`, connected, with `setup` loaded, Settings on screen, `FakeIntents` and
  /// `FakePrograms` for its commands (`agent_defaults.rs`' `open_isolation_with`, taller).
  fn open_with(cx: &mut TestAppContext, setup: Setup) -> Opened {
      let intents = Rc::new(FakeIntents::default());
      let programs = Rc::new(FakePrograms::default());
      let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
      let mut model = model_with(vec![], setup.agents, vec![]);
      if let Some(defaults) = setup.defaults {
          model.apply(Action::AgentDefaultsLoaded(defaults));
      }
      if let Some(status) = setup.programs {
          model.apply(Action::ProgramsLoaded(status));
      }
      if let Some(overview) = setup.secrets {
          model.apply(Action::SecretsLoaded(overview));
      }
      if let Some(overview) = setup.sign_ins {
          model.apply(Action::SignInsLoaded(overview));
      }
      let (window, shell) = open_shell_options(
          cx,
          ShellOptions {
              model,
              intent_commands: Some(intents.clone()),
              program_commands: Some(programs.clone()),
              app_state: Some(AppStateStore::new(home.path())),
              clock: Some(fixed_clock(NOW)),
              ..Default::default()
          },
          (1200., 4200.),
      );
      let state = shell.read_with(cx, |shell, _| shell.state().clone());
      frame(cx, window);
      Opened { window, state, intents, programs, _home: home }
  }

  /// The height every Settings test window gives the Sandbox part beyond what it gave before
  /// (Decision 18); the windows the Files name grow by it.
  const SANDBOX_PART_ROOM: f32 = 1600.;

  /// The record the last change sent.
  fn sent(opened: &Opened) -> AgentDefaults {
      match opened.intents.calls.borrow().last() {
          Some(IntentCall::SetDefaults(defaults)) => defaults.clone(),
          other => panic!("the last call is not a save: {}", other.is_some()),
      }
  }

  /// The daemon stores `defaults`: the change in flight is answered, and the record reaches the
  /// model through the link (`agent_defaults.rs`' `store`).
  fn answered(cx: &mut TestAppContext, opened: &Opened, defaults: AgentDefaults) {
      opened.intents.answer(Ok(intent("x", IntentState::Draft, Phase::Review)));
      dispatch(cx, opened, Action::AgentDefaultsLoaded(defaults));
  }
  ```
  The tests:
  ```rust
  #[gpui_kit::test]
  fn the_part_shows_the_help_and_the_stored_default(cx: &mut TestAppContext) {
      let opened = open_with(cx, Setup { defaults: Some(sandbox_default(Some(SandboxKind::StrandsBox))), ..Setup::default() });
      let window = opened.window;
      assert_eq!(label_of(cx, window, SANDBOX_HELP_ID).as_deref(), Some(SANDBOX_HELP));
      assert!(checked(cx, window, SANDBOX_GROUP_ID, "Strands Box"));
      assert!(!checked(cx, window, SANDBOX_GROUP_ID, NO_SANDBOX_LABEL));
      assert!(!is_shown(cx, window, SANDBOX_CONTAINER_NOTE_ID));
  }

  #[gpui_kit::test]
  fn choosing_none_saves_null_and_keeps_the_routes(cx: &mut TestAppContext) {
      let mut stored = sandbox_default(Some(SandboxKind::StrandsBox));
      stored.isolation.sandbox.routes = vec![plain_route("LOG_LEVEL")];
      let opened = open_with(cx, Setup { defaults: Some(stored.clone()), ..Setup::default() });
      click(cx, opened.window, sandbox_option_id(None));
      let mut expected = stored;
      expected.isolation.sandbox.default = None;
      assert_eq!(*opened.intents.calls.borrow(), [IntentCall::SetDefaults(expected)]);
  }

  #[gpui_kit::test]
  fn choosing_what_is_stored_sends_nothing(cx: &mut TestAppContext) {
      let opened = open_with(cx, Setup { defaults: Some(sandbox_default(Some(SandboxKind::StrandsBox))), ..Setup::default() });
      click(cx, opened.window, sandbox_option_id(Some(SandboxKind::StrandsBox)));
      assert!(opened.intents.calls.borrow().is_empty());
  }

  #[gpui_kit::test]
  fn the_container_note_shows_under_a_container_default(cx: &mut TestAppContext) {
      let mut stored = sandbox_default(Some(SandboxKind::DockerSandboxes));
      stored.isolation.default = Isolation::Container;
      let opened = open_with(cx, Setup { defaults: Some(stored), ..Setup::default() });
      assert_eq!(label_of(cx, opened.window, SANDBOX_CONTAINER_NOTE_ID).as_deref(), Some(CONTAINER_NOTE));
  }

  #[gpui_kit::test]
  fn a_refused_save_says_why_under_the_radio_and_the_stored_choice_stays(cx: &mut TestAppContext) {
      let opened = open_with(cx, Setup { defaults: Some(sandbox_default(None)), ..Setup::default() });
      let window = opened.window;
      opened.intents.queue(Err(FakeIntents::api_error(400, "invalid_sandbox_settings",
          "The sandbox settings are not valid: a test's rule")));
      click(cx, window, sandbox_option_id(Some(SandboxKind::StrandsBox)));
      assert_eq!(label_of(cx, window, SANDBOX_ERROR_ID).as_deref(), Some("The sandbox settings are not valid: a test's rule"));
      assert!(checked(cx, window, SANDBOX_GROUP_ID, NO_SANDBOX_LABEL), "the stored choice stays");
  }

  #[gpui_kit::test]
  fn nothing_can_be_chosen_before_the_defaults_load(cx: &mut TestAppContext) {
      let opened = open_with(cx, Setup::default());
      let window = opened.window;
      for id in [sandbox_option_id(None), sandbox_option_id(Some(SandboxKind::StrandsBox)),
                 box_policy_option_id(BoxPolicy::Locked), box_tool_id("git")] {
          assert!(disabled(cx, window, id), "a control is available before the defaults load");
      }
  }

  #[gpui_kit::test]
  fn a_wanted_tool_is_checked_on_request_and_a_failure_shows_under_its_line(cx: &mut TestAppContext) {
      let opened = open_with(cx, Setup {
          defaults: Some(sandbox_default(Some(SandboxKind::StrandsBox))),
          programs: Some(with_tools(vec![tool_status(SandboxKind::StrandsBox, SandboxState::Unknown, None, None, &[])])),
          ..Setup::default()
      });
      let window = opened.window;
      assert_eq!(label_of(cx, window, tool_line_id(SandboxKind::StrandsBox)).as_deref(),
                 Some("Strands Box has not been checked yet. Press Check."));
      assert_eq!(label_of(cx, window, tool_line_id(SandboxKind::DockerSandboxes)).as_deref(),
                 Some("Docker Sandboxes is checked only once it is chosen or an agent runs in it."));
      assert!(!is_shown(cx, window, tool_check_id(SandboxKind::DockerSandboxes)));
      opened.programs.queue(Err(FakeIntents::api_error(503, "programs_unavailable",
          "the programs' status cannot be read on this runtime")));
      click(cx, window, tool_check_id(SandboxKind::StrandsBox));
      assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::Check]);
      assert_eq!(label_of(cx, window, tool_error_id(SandboxKind::StrandsBox)).as_deref(),
                 Some("The programs' status cannot be read on this runtime"));
      dispatch(cx, &opened, Action::ProgramsLoaded(with_tools(vec![
          tool_status(SandboxKind::StrandsBox, SandboxState::Ready, Some("0.3.3"), None, &[]),
      ])));
      assert_eq!(label_of(cx, window, tool_line_id(SandboxKind::StrandsBox)).as_deref(), Some("Strands Box 0.3.3 is ready."));
  }

  #[gpui_kit::test]
  fn a_tool_not_installed_says_its_sentence_its_warnings_and_opens_its_install_page(cx: &mut TestAppContext) {
      let kind = SandboxKind::StrandsBox;
      let opened = open_with(cx, Setup {
          defaults: Some(sandbox_default(Some(kind))),
          programs: Some(with_tools(vec![tool_status(kind, SandboxState::NotInstalled, None,
                                                     Some(not_installed(kind)), &["A warning of the test's."])])),
          ..Setup::default()
      });
      let window = opened.window;
      assert_eq!(label_of(cx, window, tool_line_id(kind)).as_deref(), Some(not_installed(kind)));
      assert_eq!(label_of(cx, window, tool_warning_id(kind, 0)).as_deref(), Some("A warning of the test's."));
      click(cx, window, tool_install_id(kind));
      assert_eq!(cx.opened_url().as_deref(), Some(install_url(kind)));
  }

  #[gpui_kit::test]
  fn the_policy_and_the_tools_are_saved_and_the_last_tool_is_kept(cx: &mut TestAppContext) {
      let stored = sandbox_default(Some(SandboxKind::StrandsBox));
      let opened = open_with(cx, Setup { defaults: Some(stored.clone()), ..Setup::default() });
      let window = opened.window;
      assert_eq!(label_of(cx, window, BOX_POLICY_HELP_ID).as_deref(), Some(policy_help(BoxPolicy::Scoped)));
      assert!(disabled(cx, window, box_tool_id("git")), "the last tool is kept");
      click(cx, window, box_policy_option_id(BoxPolicy::Locked));
      let mut locked = stored;
      locked.isolation.sandbox.strands_box.policy = BoxPolicy::Locked;
      assert_eq!(sent(&opened), locked);
      answered(cx, &opened, locked.clone());
      assert_eq!(label_of(cx, window, BOX_POLICY_HELP_ID).as_deref(), Some(policy_help(BoxPolicy::Locked)));
      click(cx, window, box_tool_id("npm"));
      let mut tools = locked;
      tools.isolation.sandbox.strands_box.tools = vec!["git".into(), "npm".into()];
      assert_eq!(sent(&opened), tools);
  }

  #[gpui_kit::test]
  fn the_part_fits_the_room_the_settings_windows_give_it(cx: &mut TestAppContext) {
      let kind = SandboxKind::StrandsBox;
      let opened = open_with(cx, Setup {
          defaults: Some(sandbox_default(Some(kind))),
          programs: Some(with_tools(vec![tool_status(kind, SandboxState::NotInstalled, None,
                                                     Some(not_installed(kind)), &["A warning of the test's."])])),
          ..Setup::default()
      });
      let height = with_window(cx, opened.window, |window, _| window.find(SANDBOX_PART_ID).bounds().size.height);
      assert!(height <= Pixels::from(SANDBOX_PART_ROOM), "the part is {height:?}: grow SANDBOX_PART_ROOM and every window by it");
  }

  #[gpui_kit::test]
  fn docker_sandboxes_says_its_note_and_each_tool_what_it_records(cx: &mut TestAppContext) {
      let opened = open_with(cx, Setup { defaults: Some(sandbox_default(None)), ..Setup::default() });
      let window = opened.window;
      assert_eq!(label_of(cx, window, DOCKER_NOTE_ID).as_deref(), Some(DOCKER_NOTE));
      for kind in SandboxKind::ALL {
          assert_eq!(label_of(cx, window, tool_records_id(kind)).as_deref(), Some(records_text(kind)));
      }
  }
  ```
  Run: `nice -n 10 cargo test -p smithagents-app --test sandbox_settings` — fails to compile.

- [ ] **Step 2: Build `SandboxGroup`.** It holds the services it reads (appearance, intents, agents, connection), the coordinator, focus handles for its two radios (`None` and `SandboxKind::ALL`; the three policies), `check: CommandSlot<SandboxKind>` and `check_error: Option<(SandboxKind, String)>`. It observes appearance, intents (the defaults and the programs status), agents and the coordinator, and gives up its Check on the connection's `Dropped` (as `IsolationGroup`). Its render reads `sandbox_group(defaults, intents.programs(), agents.agents())` and draws, inside `SANDBOX_PART_ID`, under the caption: the help; the radio (`radio_group` with id `SANDBOX_GROUP_ID` and `OptionVm { label, selected, id: Some(sandbox_option_id(choice)) }`); the coordinator's error line for `DefaultsControl::Sandbox`; the container note when `container_note`; then a block per tool: its label as a caption, the line with its mark (`mark_color`), Check when `check` (busy while its slot runs), the check's error, each warning, `Install page` when `install` (a link button whose click runs `cx.open_url(install_url(kind))`), and `records_text(kind)`. Strands Box's block adds `Policy` (the radio `BOX_POLICY_ID`, its options `OptionVm { label, selected, id: Some(box_policy_option_id(policy)) }`, then the chosen policy's help) and `Tools` (a `Checkbox` per `ToolBoxVm`, disabled when `disabled`), each with its coordinator error line; Docker Sandboxes' block adds its note. Every control is disabled while the defaults are not loaded or the coordinator is busy. A radio choice equal to what is stored sends nothing. `save(control, change)` calls `with_sandbox_change` on the coordinator's stored record and `set_defaults(control, …)`. Check calls `check_programs()` with the shell's command timeout; its answer reaches the model as a `ProgramsLoaded` the link sends, so only a failure is kept (`intent_error_text`, else `DAEMON_SILENT_TEXT` when none came in time, else `NOT_CONNECTED_TEXT`). Logs: `tracing::debug!(choice = ?choice, "sandbox chosen")`, `tracing::debug!(?policy, "box policy chosen")`, `tracing::debug!(tools = n, "box tools changed")` (a count), and a Check's end as `IsolationGroup`'s `log_program_end` writes it.
  - `DefaultsControl` gains `Sandbox`, `BoxPolicy`, `BoxTools`, with `error_id` `SANDBOX_ERROR_ID`, `BOX_POLICY_ERROR_ID`, `BOX_TOOLS_ERROR_ID`.
  - `settings/mod.rs` builds `let sandbox = cx.new(|cx| SandboxGroup::new(&services, coordinator.clone(), window, cx));` after `isolation` and passes it to `AgentDefaultsSection::new`, which renders `.child(self.sandbox.clone())` right after `.child(self.isolation.clone())`.
  - Every window the Files name grows as they say. When Step 1's measuring test reads a part taller than `SANDBOX_PART_ROOM`, the room and every window grow by the difference, rounded up to the next 100 px, and the commit says by how much.

- [ ] **Step 3: The checks.** The app crate's whole test set, `nice -n 10 cargo test -p smithagents-app` (every target: a window a list missed fails here, not in the full check); fmt; CLIPPY(smithagents-app). A test that still clicks a control the taller section pushed out of its window grows by the same room, said in the commit.

- [ ] **Step 4: Commit.**
  ```
  feat(app): Settings' Sandbox part

  Under the Isolation group: the default sandbox (None clears it), the
  container note, each tool's state with Check, its warnings, its
  install page and what it records, Strands Box's policy and tools, and
  Docker Sandboxes' note, saved through the agent defaults.
  ```

### Task 6: Secrets for sandboxed agents: each variable's way in and its route's editor

**Files:**
- Modify: `crates/app/src/sandbox_vm.rs` (ways in, the editor's model, `SandboxChange::Route`)
- Create: `crates/app/src/views/settings/sandbox_routes.rs`; Modify: `crates/app/src/views/settings/sandbox.rs` (it builds and renders `SandboxRoutes`), `crates/app/src/views/settings/mod.rs` (ids), `crates/app/src/views/settings/agent_defaults.rs` (`DefaultsControl::Route`, `DefaultsCoordinator::error_of`)
- Modify: `crates/app/src/shell_state/domains.rs` (`SecretsState`'s doc: observed by `SecretsSection` and by Settings' sandbox routes)
- Modify: `crates/app/tests/common/sandboxes.rs` (`inject`)
- Test: `crates/app/tests/sandbox_vm.rs`, `crates/app/tests/sandbox_settings.rs` (and its measuring test, Step 3)
- Create: `crates/app/tests/sandbox_log.rs`
- Modify, only if Step 3's measure says so: the windows Task 5 grew, by the same rule

**Interfaces:**
- Consumes: Task 1's `unplaced_reason`, `unplaced_sentences`, `SandboxKind::carried_sign_in`; `assigns_sign_in`, `CLAUDE_CODE_SIGN_IN`, `AgentVariable`, `SecretsOverview`, `SignInsOverview` (core); `SignInsState::sign_ins`, `SecretsState::secrets`; Task 5's group.
- Produces:
  ```rust
  pub const SECRETS_CAPTION: &str = "Secrets for sandboxed agents";
  pub const WAY_SIGN_IN: &str = "Sign-in, through the tool";
  pub const WAY_NOT_CARRIED: &str = "Not given to a sandboxed agent";
  pub const WAY_GIVEN: &str = "Given as it is";
  pub const WAY_HELD_BACK: &str = "Held back";
  pub const NOT_TRIED_KEY_TEXT: &str = "Not yet tried with a real key.";
  pub const NOT_TRIED_HOST_TEXT: &str = "Not yet tried with a real host in Docker Sandboxes.";
  pub const PLAIN_NOTE: &str = "The agent can read this value.";
  /// Beside a sign-in a tool carries, other than the key, while the key is listed too: a
  /// sandbox is then given the key alone.
  pub const KEY_WINS_NOTE: &str = "ANTHROPIC_API_KEY is given instead.";
  pub const EDIT_ROUTE_LABEL: &str = "Edit route";
  pub const WAY_IN_CAPTION: &str = "Way in";
  pub const SENT_TO_HOSTS_LABEL: &str = "Sent to hosts";
  pub const HOSTS_CAPTION: &str = "Hosts";
  pub const HOSTS_HELP: &str = "Host names such as api.example.com, separated by commas.";
  pub const HEADER_CAPTION: &str = "Header";
  pub const HEADER_NAME_CAPTION: &str = "Header name";
  #[derive(Clone, Copy, PartialEq, Eq, Debug)] pub enum WayChoice { HeldBack, Sent, Given }
  #[derive(Clone, Copy, PartialEq, Eq, Debug)] pub enum HeaderChoice { Bearer, Token, BasicAuth, Named }
  /// The headers the editor offers: no tool places `BasicAuth`, which only a stored route has.
  pub const HEADER_CHOICES: [HeaderChoice; 3] = [HeaderChoice::Bearer, HeaderChoice::Token, HeaderChoice::Named];
  pub fn way_label(way: WayChoice) -> &'static str;          // "Held back", "Sent to hosts", "Given as it is"
  pub fn header_label(header: HeaderChoice) -> &'static str; // "Bearer", "Token", "Basic auth", "Named header"
  /// The sign-in variables of programs other than Claude Code that the sign-ins overview's
  /// agents rows name: none reaches a sandboxed agent.
  pub fn other_sign_ins(overview: Option<&SignInsOverview>) -> Vec<String>;
  #[derive(Clone, PartialEq, Eq)]
  pub struct SecretWayVm { pub name: String, pub way: String, pub note: Option<&'static str>, pub editable: bool } // Debug: editable, has note
  pub fn secret_ways(names: &[AgentVariable], routes: &[SecretRoute], other_sign_ins: &[String]) -> Vec<SecretWayVm>;
  pub fn unplaced_lines(names: &[AgentVariable], routes: &[SecretRoute], other_sign_ins: &[String]) -> Vec<String>;
  #[derive(Clone, PartialEq, Eq)]
  pub struct RouteForm { pub way: WayChoice, pub hosts: String, pub header: HeaderChoice, pub header_name: String } // Debug: way, header
  pub fn route_form(route: Option<&SecretRoute>) -> RouteForm;
  pub fn route_of(variable: &str, form: &RouteForm) -> Option<SecretRoute>;
  // SandboxChange gains Route { variable: String, route: Option<SecretRoute> } (Debug: "Route(..)").

  // views::settings (re-exported)
  pub const SECRETS_LIST_ID: &str = "sandbox-secrets";
  pub fn secret_way_id(n: usize) -> ElementId;      // "sandbox-secret-<n>-way", by the row's position
  pub fn secret_note_id(n: usize) -> ElementId;     // "sandbox-secret-<n>-note"
  pub fn edit_route_id(n: usize) -> ElementId;      // "sandbox-secret-<n>-edit"
  pub fn unplaced_line_id(n: usize) -> ElementId;   // "sandbox-unplaced-<n>"
  pub const ROUTE_EDITOR_ID: &str = "route-editor";
  pub fn way_option_id(way: WayChoice) -> ElementId;        // "route-way-held-back", "route-way-sent", "route-way-given"
  pub const ROUTE_HOSTS_ID: &str = "route-hosts";
  pub const ROUTE_HOSTS_HELP_ID: &str = "route-hosts-help";
  pub fn header_option_id(header: HeaderChoice) -> ElementId; // "route-header-bearer", "route-header-token", "route-header-named"
  pub const ROUTE_HEADER_STORED_ID: &str = "route-header-stored"; // a stored `basic_auth` header, as text
  pub const ROUTE_HEADER_NAME_ID: &str = "route-header-name";
  pub const ROUTE_PLAIN_NOTE_ID: &str = "route-plain-note";
  pub const ROUTE_SAVE_ID: &str = "route-save";
  pub const ROUTE_CANCEL_ID: &str = "route-cancel";
  pub const ROUTE_ERROR_ID: &str = "route-error";

  // crates/app/tests/common/sandboxes.rs
  /// An inject route on `variable` to `hosts` with `header`.
  pub fn inject(variable: &str, hosts: &[&str], header: RouteHeader) -> SecretRoute;
  ```

- [ ] **Step 1: Write the failing view-model tests** in `crates/app/tests/sandbox_vm.rs` (`variable` and `env` from `common::secrets`, `claude_row` from `common::sign_ins`):
  ```rust
  #[test]
  fn each_variable_s_way_in() {
      let names: Vec<AgentVariable> = ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_BASE_URL",
                                        "GEMINI_API_KEY", "GH_TOKEN", "LOG_LEVEL", "NPM_TOKEN"]
          .into_iter().map(|name| variable(name, env(name))).collect();
      let routes = [inject("GH_TOKEN", &["api.github.com", "uploads.github.com"], RouteHeader::Bearer), plain_route("LOG_LEVEL")];
      let ways = secret_ways(&names, &routes, &["GEMINI_API_KEY".to_owned()]);
      let seen: Vec<(&str, &str, Option<&str>, bool)> =
          ways.iter().map(|w| (w.name.as_str(), w.way.as_str(), w.note, w.editable)).collect();
      assert_eq!(seen, [
          ("ANTHROPIC_API_KEY", "Sign-in, through the tool", Some(NOT_TRIED_KEY_TEXT), false),
          ("CLAUDE_CODE_OAUTH_TOKEN", "Not given to a sandboxed agent", Some(KEY_WINS_NOTE), false),
          ("ANTHROPIC_BASE_URL", "Not given to a sandboxed agent", None, false),
          ("GEMINI_API_KEY", "Not given to a sandboxed agent", None, false),
          ("GH_TOKEN", "Sent to api.github.com, uploads.github.com", Some(NOT_TRIED_HOST_TEXT), true),
          ("LOG_LEVEL", "Given as it is", Some(PLAIN_NOTE), true),
          ("NPM_TOKEN", "Held back", None, true),
      ]);
      assert!(!format!("{:?}", ways[4]).contains("GH_TOKEN"));
      // Without the key, the token is Strands Box's sign-in.
      let token = [variable("CLAUDE_CODE_OAUTH_TOKEN", env("CLAUDE_CODE_OAUTH_TOKEN"))];
      let ways = secret_ways(&token, &[], &[]);
      assert_eq!((ways[0].way.as_str(), ways[0].note), ("Sign-in, through Strands Box only", Some(NOT_TRIED_KEY_TEXT)));
      assert_eq!(KEY_WINS_NOTE, "ANTHROPIC_API_KEY is given instead.");
      assert_eq!(HEADER_CHOICES, [HeaderChoice::Bearer, HeaderChoice::Token, HeaderChoice::Named]);
  }

  #[test]
  fn the_other_programs_sign_ins_come_from_their_agents_rows() {
      let agy = SignIn { id: "agents:agy".into(), program: Some(AgentProgram::Agy), name: "agy".into(),
                         ..claude_row(SignInChoice::Secrets, &["GEMINI_API_KEY"]) };
      let overview = SignInsOverview { interval_mins: None,
                                       sign_ins: vec![claude_row(SignInChoice::Secrets, &["ANTHROPIC_API_KEY"]), agy] };
      assert_eq!(other_sign_ins(Some(&overview)), ["GEMINI_API_KEY"]);
      assert!(other_sign_ins(None).is_empty());
  }

  #[test]
  fn the_unplaced_lines_are_each_tool_s_sentences_for_what_is_stored() {
      // LANG, which both tools set: `[agent_env]` refuses PATH and HOME.
      let names: Vec<AgentVariable> = ["NPM_TOKEN", "LANG", "GH_TOKEN", "ANTHROPIC_API_KEY"]
          .into_iter().map(|name| variable(name, env(name))).collect();
      let routes = [inject("NPM_TOKEN", &["registry.npmjs.org"], RouteHeader::Token), plain_route("LANG"),
                    inject("GH_TOKEN", &["api.github.com"], RouteHeader::Bearer)];
      assert_eq!(unplaced_lines(&names, &routes, &[]), [
          "Strands Box cannot place the header of NPM_TOKEN: change each route's header to bearer or a named header.",
          "Strands Box sets LANG itself, so a route of that name is not given: rename the variable.",
          "Docker Sandboxes sets LANG itself, so a route of that name is not given: rename the variable.",
      ]);
  }

  #[test]
  fn the_editor_s_form_and_the_route_it_saves() {
      let form = RouteForm { way: WayChoice::Sent, hosts: " api.example.com, ,uploads.example.com ".into(),
                             header: HeaderChoice::Named, header_name: " X-Octo-Token ".into() };
      assert_eq!(route_of("OCTO_TOKEN", &form), Some(SecretRoute {
          variable: "OCTO_TOKEN".into(), kind: RouteKind::Inject,
          hosts: vec!["api.example.com".into(), "uploads.example.com".into()],
          header: Some(RouteHeader::Name("X-Octo-Token".into())),
      }));
      assert_eq!(route_of("OCTO_TOKEN", &RouteForm { way: WayChoice::Given, ..form.clone() }), Some(plain_route("OCTO_TOKEN")));
      assert_eq!(route_of("OCTO_TOKEN", &RouteForm { way: WayChoice::HeldBack, ..form.clone() }), None);
      let back = route_form(route_of("OCTO_TOKEN", &form).as_ref());
      assert_eq!((back.way, back.header, back.hosts.as_str(), back.header_name.as_str()),
                 (WayChoice::Sent, HeaderChoice::Named, "api.example.com, uploads.example.com", "X-Octo-Token"));
      let held = route_form(None);
      assert_eq!((held.way, held.header, held.hosts.as_str()), (WayChoice::HeldBack, HeaderChoice::Bearer, ""));
      let shown = format!("{form:?}");
      assert!(!shown.contains("api.example.com") && !shown.contains("X-Octo"), "{shown}");
  }

  #[test]
  fn a_route_change_replaces_its_variable_s_route_only() {
      let mut stored = sandbox_default(Some(SandboxKind::StrandsBox));
      stored.isolation.sandbox.routes = vec![plain_route("LOG_LEVEL"), plain_route("NPM_TOKEN")];
      let npm = inject("NPM_TOKEN", &["registry.npmjs.org"], RouteHeader::Bearer);
      let replaced = with_sandbox_change(&stored, &SandboxChange::Route { variable: "NPM_TOKEN".into(), route: Some(npm.clone()) });
      assert_eq!(replaced.isolation.sandbox.routes, [plain_route("LOG_LEVEL"), npm.clone()]);
      let added = with_sandbox_change(&stored, &SandboxChange::Route { variable: "GH_TOKEN".into(), route: Some(plain_route("GH_TOKEN")) });
      assert_eq!(added.isolation.sandbox.routes, [plain_route("LOG_LEVEL"), plain_route("NPM_TOKEN"), plain_route("GH_TOKEN")]);
      let removed = with_sandbox_change(&stored, &SandboxChange::Route { variable: "LOG_LEVEL".into(), route: None });
      assert_eq!(removed.isolation.sandbox.routes, [plain_route("NPM_TOKEN")]);
      assert_eq!(removed.isolation.sandbox.default, Some(SandboxKind::StrandsBox));
      let shown = format!("{:?}", SandboxChange::Route { variable: "NPM_TOKEN".into(), route: Some(npm) });
      assert!(!shown.contains("NPM_TOKEN") && !shown.contains("registry"), "{shown}");
  }
  ```

- [ ] **Step 2: Build the view model.** `other_sign_ins` gives every name in `agents.variables` of a row whose `program` is not Claude Code, sorted and deduplicated. `secret_ways` lists `names` in their order. A Claude Code sign-in variable (`assigns_sign_in(&CLAUDE_CODE_SIGN_IN, name)`) carried by both tools (`SandboxKind::carried_sign_in`) is `WAY_SIGN_IN`, by one tool `format!("Sign-in, through {} only", kind.label())`, each with `NOT_TRIED_KEY_TEXT`; one a tool carries, other than `ANTHROPIC_API_KEY`, while `ANTHROPIC_API_KEY` is in `names` too, is `WAY_NOT_CARRIED` with `KEY_WINS_NOTE` (the daemon's route table then gives a sandbox the key alone); carried by neither, or named by `other_sign_ins`, it is `WAY_NOT_CARRIED`; none of these is `editable`. Any other name is editable: an `Inject` route is `format!("Sent to {}", hosts.join(", "))` with `NOT_TRIED_HOST_TEXT`; a `Plain` route `WAY_GIVEN` with `PLAIN_NOTE`; none `WAY_HELD_BACK`. `unplaced_lines` takes, for each of `SandboxKind::ALL` in turn, the names that are neither a Claude Code sign-in variable nor in `other_sign_ins`, finds each one's reason with `unplaced_reason(kind, name, its route)`, and gives `unplaced_sentences` of them. `route_of` trims; the hosts split on commas, each trimmed, empty ones dropped; `Named` takes the trimmed header name. `route_form` is the reverse (hosts joined by `, `; a stored `basic_auth` header is `HeaderChoice::BasicAuth`, kept as it is until a person chooses another); with no route it is `HeldBack`, no hosts, `Bearer`, no name. Nothing here checks a host or a header: the daemon's refusal says its rule. `with_sandbox_change`'s `Route` replaces the variable's route in place, appends it when there was none, and removes it for `None`.

- [ ] **Step 3: Write the failing view tests** in `crates/app/tests/sandbox_settings.rs` (`variable`, `env` and `design_overview` from `common::secrets`; `claude_row` from `common::sign_ins`). The file gains `type_into`, as `crates/app/tests/agent_defaults.rs` writes it, beside `replace_text` below:
  ```rust
  /// `design_overview()` with these `[agent_env]` names, each from a variable of the same name.
  fn secrets_of(names: &[&str]) -> SecretsOverview {
      SecretsOverview { agent_env: names.iter().map(|name| variable(name, env(name))).collect(), ..design_overview() }
  }

  #[gpui_kit::test]
  fn the_secrets_list_says_each_variable_s_way_in(cx: &mut TestAppContext) {
      let mut stored = sandbox_default(Some(SandboxKind::StrandsBox));
      stored.isolation.sandbox.routes = vec![inject("GH_TOKEN", &["api.github.com"], RouteHeader::Bearer)];
      let opened = open_with(cx, Setup {
          defaults: Some(stored),
          secrets: Some(secrets_of(&["ANTHROPIC_API_KEY", "GH_TOKEN", "NPM_TOKEN"])),
          ..Setup::default()
      });
      let window = opened.window;
      assert_eq!(label_of(cx, window, secret_way_id(0)).as_deref(), Some(WAY_SIGN_IN));
      assert_eq!(label_of(cx, window, secret_note_id(0)).as_deref(), Some(NOT_TRIED_KEY_TEXT));
      assert!(!is_shown(cx, window, edit_route_id(0)), "a sign-in has no route");
      assert_eq!(label_of(cx, window, secret_way_id(1)).as_deref(), Some("Sent to api.github.com"));
      assert_eq!(label_of(cx, window, secret_note_id(1)).as_deref(), Some(NOT_TRIED_HOST_TEXT));
      assert_eq!(label_of(cx, window, secret_way_id(2)).as_deref(), Some(WAY_HELD_BACK));
      assert!(is_shown(cx, window, edit_route_id(2)));
  }

  #[gpui_kit::test]
  fn another_program_s_sign_in_is_not_given_and_has_no_route(cx: &mut TestAppContext) {
      let agy = SignIn { id: "agents:agy".into(), program: Some(AgentProgram::Agy), name: "agy".into(),
                         ..claude_row(SignInChoice::Secrets, &["GEMINI_API_KEY"]) };
      let opened = open_with(cx, Setup {
          defaults: Some(sandbox_default(None)),
          secrets: Some(secrets_of(&["GEMINI_API_KEY"])),
          sign_ins: Some(SignInsOverview { interval_mins: None, sign_ins: vec![agy] }),
          ..Setup::default()
      });
      assert_eq!(label_of(cx, opened.window, secret_way_id(0)).as_deref(), Some(WAY_NOT_CARRIED));
      assert!(!is_shown(cx, opened.window, edit_route_id(0)));
  }

  #[gpui_kit::test]
  fn the_secrets_list_says_each_tool_s_unplaced_routes(cx: &mut TestAppContext) {
      let mut stored = sandbox_default(None);
      stored.isolation.sandbox.routes = vec![inject("NPM_TOKEN", &["registry.npmjs.org"], RouteHeader::Token)];
      let opened = open_with(cx, Setup { defaults: Some(stored), secrets: Some(secrets_of(&["NPM_TOKEN"])), ..Setup::default() });
      let window = opened.window;
      assert_eq!(label_of(cx, window, unplaced_line_id(0)).as_deref(),
                 Some("Strands Box cannot place the header of NPM_TOKEN: change each route's header to bearer or a named header."));
      assert!(!is_shown(cx, window, unplaced_line_id(1)), "Docker Sandboxes places a token header");
  }

  #[gpui_kit::test]
  fn a_route_is_edited_in_place_and_a_refusal_keeps_what_was_typed(cx: &mut TestAppContext) {
      let stored = sandbox_default(None);
      let opened = open_with(cx, Setup { defaults: Some(stored.clone()), secrets: Some(secrets_of(&["NPM_TOKEN"])), ..Setup::default() });
      let window = opened.window;
      click(cx, window, edit_route_id(0));
      click(cx, window, way_option_id(WayChoice::Sent));
      type_into(cx, window, ROUTE_HOSTS_ID, "registry.npmjs.org");
      click(cx, window, header_option_id(HeaderChoice::Bearer));
      opened.intents.queue(Err(FakeIntents::api_error(400, "invalid_sandbox_settings",
          "The sandbox settings are not valid: a test's rule")));
      click(cx, window, ROUTE_SAVE_ID);
      let mut expected = stored;
      expected.isolation.sandbox.routes = vec![inject("NPM_TOKEN", &["registry.npmjs.org"], RouteHeader::Bearer)];
      assert_eq!(sent(&opened), expected);
      assert!(is_shown(cx, window, ROUTE_EDITOR_ID), "a refusal keeps the editor");
      assert_eq!(label_of(cx, window, ROUTE_ERROR_ID).as_deref(), Some("The sandbox settings are not valid: a test's rule"));
      assert_eq!(label_of(cx, window, ROUTE_HOSTS_ID).as_deref(), Some("registry.npmjs.org"), "what was typed stays");
      click(cx, window, ROUTE_SAVE_ID);
      assert!(is_shown(cx, window, ROUTE_EDITOR_ID), "open while the save runs");
      answered(cx, &opened, expected);
      assert!(!is_shown(cx, window, ROUTE_EDITOR_ID), "a stored route closes the editor");
      assert_eq!(label_of(cx, window, secret_way_id(0)).as_deref(), Some("Sent to registry.npmjs.org"));
  }

  /// Clears the field `id` and types `typed`, as `agent_defaults.rs` clears its image field.
  fn replace_text(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>, typed: &str) {
      let id = id.into();
      with_window(cx, window, |window, cx| {
          window.click(id, cx);
          window.press("cmd-a", cx);
          window.press("backspace", cx);
          window.input(typed, cx);
      });
      frame(cx, window);
  }

  #[gpui_kit::test]
  fn a_stored_basic_auth_route_is_kept_and_a_change_to_it_shows_the_daemon_s_refusal(cx: &mut TestAppContext) {
      // The daemon's answer to a route a save changes that no tool can place.
      const REFUSED: &str = "The sandbox settings are not valid: each route is one at least one sandbox tool can give (Strands Box gives a header as bearer or a named header, Docker Sandboxes as bearer, token or a named header, and neither gives a variable it sets itself).";
      let mut stored = sandbox_default(None);
      stored.isolation.sandbox.routes = vec![inject("NPM_TOKEN", &["registry.npmjs.org"], RouteHeader::BasicAuth)];
      let opened = open_with(cx, Setup { defaults: Some(stored.clone()), secrets: Some(secrets_of(&["NPM_TOKEN"])), ..Setup::default() });
      let window = opened.window;
      assert_eq!(label_of(cx, window, unplaced_line_id(1)).as_deref(),
                 Some("Docker Sandboxes cannot place the header of NPM_TOKEN: change each route's header to bearer, token or a named header."));
      click(cx, window, edit_route_id(0));
      assert_eq!(label_of(cx, window, ROUTE_HEADER_STORED_ID).as_deref(), Some("Basic auth"));
      replace_text(cx, window, ROUTE_HOSTS_ID, "registry.npmjs.org, npm.example.com");
      opened.intents.queue(Err(FakeIntents::api_error(400, "invalid_sandbox_settings", REFUSED)));
      click(cx, window, ROUTE_SAVE_ID);
      let mut expected = stored;
      expected.isolation.sandbox.routes =
          vec![inject("NPM_TOKEN", &["registry.npmjs.org", "npm.example.com"], RouteHeader::BasicAuth)];
      assert_eq!(sent(&opened), expected, "the stored header is sent as it is");
      assert_eq!(label_of(cx, window, ROUTE_ERROR_ID).as_deref(), Some(REFUSED));
      assert!(is_shown(cx, window, ROUTE_EDITOR_ID), "a refusal keeps the editor");
  }

  #[gpui_kit::test]
  fn cancel_sends_nothing_and_save_waits_while_another_change_runs(cx: &mut TestAppContext) {
      let opened = open_with(cx, Setup {
          defaults: Some(sandbox_default(Some(SandboxKind::StrandsBox))),
          secrets: Some(secrets_of(&["NPM_TOKEN"])),
          ..Setup::default()
      });
      let window = opened.window;
      click(cx, window, edit_route_id(0));
      click(cx, window, ROUTE_CANCEL_ID);
      assert!(!is_shown(cx, window, ROUTE_EDITOR_ID));
      assert!(opened.intents.calls.borrow().is_empty());
      click(cx, window, box_policy_option_id(BoxPolicy::Locked)); // no answer queued: in flight
      click(cx, window, edit_route_id(0));
      assert!(disabled(cx, window, ROUTE_SAVE_ID), "one change of the record at a time");
  }
  ```
  And measure the part again with the list drawn: Task 5's `the_part_fits_the_room_the_settings_windows_give_it` loads `secrets: Some(design_overview())` too. When it then reads a part taller than `SANDBOX_PART_ROOM`, the room and every window Task 5 grew grow by the difference, rounded up to the next 100 px, as Task 5 Step 2 says, and the commit says by how much.

- [ ] **Step 4: Build `SandboxRoutes`** (`views/settings/sandbox_routes.rs`), built by `SandboxGroup::new` and rendered after the tools' blocks as the last child of the `SANDBOX_PART_ID` element, never its sibling, so that the measure of Step 3 counts the list. It observes `services.secrets`, `services.sign_ins`, `services.intents` and the coordinator. It draws `SECRETS_CAPTION`, one row per `SecretWayVm` (the name, the way, the note, and `Edit route` when `editable`), then the `unplaced_lines`. `Edit route` opens the editor under its row (one at a time; opening another closes the first), filled with `route_form` of the stored route: the `Way in` radio (`OptionVm { label: way_label(way), selected, id: Some(way_option_id(way)) }`); when `Sent`, the `Hosts` field with its help and the `Header` radio over `HEADER_CHOICES` (`OptionVm { label: header_label(header), selected, id: Some(header_option_id(header)) }`), above it, when the form's header is `BasicAuth`, the text `Basic auth` (`ROUTE_HEADER_STORED_ID`) with no option chosen, and when `Named` the `Header name` field; when `Given`, the plain note; then `Save` and `Cancel`. `Save` is disabled while the coordinator is busy or the defaults are not loaded. It sends `SandboxChange::Route { variable, route: route_of(…) }` under `DefaultsControl::Route`, and the editor is marked `saving` only when the coordinator is busy right after the call (a change it did not send leaves the editor as it was). When the coordinator is no longer busy and the editor is `saving`, the editor closes if `error_of(DefaultsControl::Route)` is none, else stays open with the error under it (`ROUTE_ERROR_ID`) and what was typed. `Cancel` closes it. The only log line is `tracing::debug!(way = ?form.way, header = ?form.header, "route saved")`.
  - `DefaultsControl::Route` (`error_id` `ROUTE_ERROR_ID`); `DefaultsCoordinator::error_of(&self, control: DefaultsControl) -> Option<&str>`.
  - Rows are named by position, never by a variable's name, so no id carries one.

- [ ] **Step 5: The log test** `crates/app/tests/sandbox_log.rs`, one test in its own binary, written as `crates/app/tests/isolation_log.rs` (its `Captured` writer and the global subscriber at TRACE), with `open_with` (its `Setup` and `Opened`) and `secrets_of` as `sandbox_settings.rs` writes them, and of the other helpers only those it calls: `click`, `type_into` and `dispatch`, and `frame` and `with_window`, which they and `open_with` call:
  ```rust
  const CHECK_REFUSAL: &str = "a check refusal marker 7f3a";
  const ROUTE_REFUSAL: &str = "The sandbox settings are not valid: a route refusal marker 9c2e";

  #[gpui_kit::test]
  fn the_sandbox_part_logs_the_control_and_never_a_route(cx: &mut TestAppContext) {
      let captured = capture();
      let opened = open_with(cx, Setup {
          defaults: Some(sandbox_default(None)),
          programs: Some(with_tools(vec![tool_status(SandboxKind::StrandsBox, SandboxState::Unknown, None, None, &[])])),
          secrets: Some(secrets_of(&["OCTO_TOKEN"])),
          ..Setup::default()
      });
      let window = opened.window;
      let stored = || Ok(intent("x", IntentState::Draft, Phase::Review));
      opened.intents.queue(stored());
      click(cx, window, sandbox_option_id(Some(SandboxKind::StrandsBox)));
      dispatch(cx, &opened, Action::AgentDefaultsLoaded(sandbox_default(Some(SandboxKind::StrandsBox))));
      opened.programs.queue(Err(FakeIntents::api_error(500, "internal", CHECK_REFUSAL)));
      click(cx, window, tool_check_id(SandboxKind::StrandsBox));
      opened.intents.queue(stored());
      click(cx, window, box_policy_option_id(BoxPolicy::Locked));
      opened.intents.queue(stored());
      click(cx, window, box_tool_id("npm"));
      click(cx, window, edit_route_id(0));
      click(cx, window, way_option_id(WayChoice::Sent));
      type_into(cx, window, ROUTE_HOSTS_ID, "octo.example.invalid");
      click(cx, window, header_option_id(HeaderChoice::Named));
      type_into(cx, window, ROUTE_HEADER_NAME_ID, "X-Octo-Marker");
      opened.intents.queue(Err(FakeIntents::api_error(400, "invalid_sandbox_settings", ROUTE_REFUSAL)));
      click(cx, window, ROUTE_SAVE_ID);
      opened.intents.queue(stored());
      click(cx, window, ROUTE_SAVE_ID);
      let log = captured.text();
      for control in ["Sandbox", "BoxPolicy", "BoxTools", "Route"] {
          assert!(log.contains(&format!("control={control}")), "no line for {control}");
      }
      for marker in ["OCTO_TOKEN", "octo.example.invalid", "X-Octo-Marker", "7f3a", "9c2e", "npm"] {
          assert!(!log.contains(marker), "the log holds a marker it must not");
      }
  }
  ```
  (`capture()` installs the subscriber and gives the `Captured` buffer, as `isolation_log.rs` does; no failure message prints the log or a marker.)

- [ ] **Step 6: The checks.** The app crate's whole test set, `nice -n 10 cargo test -p smithagents-app` (the secrets list makes the part taller in every window that loads `design_overview()`); fmt; CLIPPY(smithagents-app).

- [ ] **Step 7: Commit.**
  ```
  feat(app): each secret's way into a sandboxed agent, and its route's editor

  Settings lists every [agent_env] variable with its way in (the sign-in
  through the tool, sent to its hosts, given as it is, held back), says
  each tool's unplaced routes as the record does, and edits a route in
  place: a refusal keeps the editor and what was typed. Basic auth is not
  offered; a stored one is shown as text and kept. The log holds the
  control and the choice's kind only.
  ```

### Task 7: New agent's sandbox entries and their wait, the marks, and the close texts

**Files:**
- Modify: `crates/app/src/view_models.rs` (`AgentMark`, `agent_marks`, `NewAgentEntryVm.sandbox`, `sandbox_offer`, `new_agent_entries_with`, `new_agent_plan_with`, `create_wait_placed`, `SANDBOX_CREATE_TIMEOUT`, the four close texts, `close_description`)
- Modify: `crates/app/src/link.rs` (`AgentCommands::create_agent` takes the sandbox; `DaemonLink::create_agent_placed`)
- Modify: `crates/app/src/views/agents/new_agent.rs` (the entries and the create)
- Modify: the `AgentCommands` stand-ins in `crates/app/tests/` (each `impl AgentCommands for` takes the new argument; `agents_pane.rs`' `FakeCommands` records it in `sandboxes`)
- Modify: `crates/app/tests/common/sandboxes.rs` (`in_sandbox`)
- Test: `crates/app/tests/view_models.rs`, `crates/app/tests/agents_pane.rs`

**Interfaces:**
- Consumes: `SandboxChoice`, `SandboxKind`, `SandboxStatus`, `AgentSandbox`, `CreateAgentRequest` (core); `isolation_offer`, `new_agent_entries`, `new_agent_plan_offering`, `create_wait`, `CONTAINER_COMMAND_TIMEOUT`.
- Produces:
  ```rust
  pub enum AgentMark { Container, StrandsBox, DockerSandboxes }
  // labels "Container", "Strands Box", "Docker Sandboxes"; words "container", "strands-box", "docker-sandboxes"
  /// How long the app waits for a create in Docker Sandboxes: its create (a first image pull),
  /// the git calls and the stop, and the repository's lock.
  pub const SANDBOX_CREATE_TIMEOUT: Duration = Duration::from_secs(600);
  pub const CLOSE_BOX_WORKTREE_TEXT: &str;      // the four close texts of the Global Constraints
  pub const CLOSE_BOX_IN_PLACE_TEXT: &str;
  pub const CLOSE_SANDBOX_WORKTREE_TEXT: &str;
  pub const CLOSE_SANDBOX_IN_PLACE_TEXT: &str;
  // NewAgentEntryVm gains `pub sandbox: Option<SandboxChoice>` (None: the runtime's default);
  // its Debug prints it.
  /// The sandboxes New agent offers beside the default's own entry: none under a `container`
  /// default; each tool that is not the default and whose held status is `Ready` (a tool not
  /// checked since the daemon last started is `unknown`: the daemon checks only a tool that is
  /// wanted, and holds its answer in memory); and "without a sandbox" when the default has a
  /// tool. Defaults not yet loaded (`None`) read as no default sandbox and no `container`
  /// default, as `isolation_offer` reads them.
  pub fn sandbox_offer(defaults: Option<&AgentDefaults>, sandboxes: &[SandboxStatus]) -> Vec<SandboxChoice>;
  pub fn new_agent_entries_with(repos: &[Repo], order: &[RepoId], preselected: RepoId,
                                offer: Option<Isolation>, sandboxes: &[SandboxChoice]) -> Vec<NewAgentEntryVm>;
  pub fn new_agent_plan_with(repos: &[Repo], last_used: Option<RepoId>, offer: Option<Isolation>,
                             sandboxes: &[SandboxChoice]) -> NewAgentPlan;
  pub fn create_wait_placed(isolation: Option<Isolation>, sandbox: Option<SandboxChoice>, has_source_control: bool,
                            defaults: Option<&AgentDefaults>, command_timeout: Duration) -> Duration;
  // link:
  // trait AgentCommands { fn create_agent(&self, repo_id: RepoId, isolation: Option<Isolation>,
  //     sandbox: Option<SandboxChoice>) -> LocalBoxFuture<'static, Result<Agent, LinkError>>; … }
  pub fn create_agent_placed(&self, repo_id: RepoId, isolation: Option<Isolation>, sandbox: Option<SandboxChoice>)
      -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static;   // DaemonLink
  // crates/app/tests/common/sandboxes.rs
  /// `common::ui::agent(name)` in `state`, in `kind`'s sandbox (Strands Box's with the scoped policy).
  pub fn in_sandbox(name: &str, kind: SandboxKind, state: AgentState) -> Agent;
  ```
  `new_agent_entries`, `new_agent_plan_offering` and `create_wait` keep their signatures and call the new ones with no sandbox, so their tests stand.

- [ ] **Step 1: Write the failing view-model tests** in `crates/app/tests/view_models.rs` (its `agent`, `repo_with_git`, `plain_repo`; `tool_status`, `sandbox_default`, `in_sandbox` from `common::sandboxes`):
  ```rust
  fn status_of(kind: SandboxKind, state: SandboxState) -> SandboxStatus {
      tool_status(kind, state, None, None, &[])
  }

  #[test]
  fn no_sandbox_entry_under_a_container_default() {
      let mut defaults = sandbox_default(Some(SandboxKind::StrandsBox));
      defaults.isolation.default = Isolation::Container;
      let ready = [status_of(SandboxKind::StrandsBox, SandboxState::Ready), status_of(SandboxKind::DockerSandboxes, SandboxState::Ready)];
      assert!(sandbox_offer(Some(&defaults), &ready).is_empty());
  }

  #[test]
  fn a_ready_tool_is_offered_and_one_never_checked_is_not() {
      let defaults = sandbox_default(None);
      let statuses = [status_of(SandboxKind::StrandsBox, SandboxState::Ready), status_of(SandboxKind::DockerSandboxes, SandboxState::Unknown)];
      assert_eq!(sandbox_offer(Some(&defaults), &statuses), [SandboxChoice::StrandsBox]);
      let missing = [status_of(SandboxKind::StrandsBox, SandboxState::NotInstalled)];
      assert!(sandbox_offer(Some(&defaults), &missing).is_empty(), "only a ready tool is offered");
      assert!(sandbox_offer(Some(&defaults), &[]).is_empty(), "a daemon that says nothing of its tools");
      let restarted = [status_of(SandboxKind::StrandsBox, SandboxState::Unknown), status_of(SandboxKind::DockerSandboxes, SandboxState::Unknown)];
      assert!(sandbox_offer(Some(&defaults), &restarted).is_empty(), "after a restart no tool is offered until it is checked again");
      assert_eq!(sandbox_offer(None, &statuses), [SandboxChoice::StrandsBox], "defaults not loaded read as no default");
  }

  #[test]
  fn under_a_sandbox_default_its_own_entry_is_the_plain_one_and_without_a_sandbox_is_offered() {
      let defaults = sandbox_default(Some(SandboxKind::StrandsBox));
      let ready = [status_of(SandboxKind::StrandsBox, SandboxState::Ready), status_of(SandboxKind::DockerSandboxes, SandboxState::Ready)];
      assert_eq!(sandbox_offer(Some(&defaults), &ready), [SandboxChoice::DockerSandboxes, SandboxChoice::None]);
      let not_installed = [status_of(SandboxKind::StrandsBox, SandboxState::Ready), status_of(SandboxKind::DockerSandboxes, SandboxState::NotInstalled)];
      assert_eq!(sandbox_offer(Some(&defaults), &not_installed), [SandboxChoice::None]);
  }

  #[test]
  fn the_sandbox_entries_follow_each_repository_s_own() {
      let (git, plain) = (repo_with_git("/path/to/alpha"), plain_repo("/path/to/notes"));
      let entries = new_agent_entries_with(&[git.clone(), plain.clone()], &[git.id, plain.id], git.id,
                                           Some(Isolation::Container),
                                           &[SandboxChoice::DockerSandboxes, SandboxChoice::None]);
      let seen: Vec<(&str, Option<Isolation>, Option<SandboxChoice>)> =
          entries.iter().map(|e| (e.title.as_str(), e.isolation, e.sandbox)).collect();
      assert_eq!(seen, [
          ("alpha", None, None),
          ("alpha in a container", Some(Isolation::Container), None),
          ("alpha in Docker Sandboxes", None, Some(SandboxChoice::DockerSandboxes)),
          ("alpha without a sandbox", None, Some(SandboxChoice::None)),
          ("notes", None, None),
          ("notes in Docker Sandboxes", None, Some(SandboxChoice::DockerSandboxes)),
          ("notes without a sandbox", None, Some(SandboxChoice::None)),
      ]);
      assert!(matches!(new_agent_plan_with(&[git.clone()], None, None, &[SandboxChoice::None]), NewAgentPlan::Pick { .. }));
      assert!(!matches!(new_agent_plan_with(&[git], None, None, &[]), NewAgentPlan::Pick { .. }), "one entry creates at once");
  }

  #[test]
  fn a_docker_sandboxes_create_waits_ten_minutes() {
      let wait = |isolation, sandbox, scm, d: &AgentDefaults| {
          create_wait_placed(isolation, sandbox, scm, Some(d), Duration::from_secs(60))
      };
      let none = sandbox_default(None);
      assert_eq!(wait(None, Some(SandboxChoice::DockerSandboxes), false, &none), SANDBOX_CREATE_TIMEOUT);
      assert_eq!(wait(None, Some(SandboxChoice::StrandsBox), true, &none), Duration::from_secs(60));
      let docker = sandbox_default(Some(SandboxKind::DockerSandboxes));
      assert_eq!(wait(None, None, true, &docker), SANDBOX_CREATE_TIMEOUT);
      assert_eq!(wait(None, Some(SandboxChoice::None), true, &docker), Duration::from_secs(60));
      assert_eq!(wait(Some(Isolation::Container), None, true, &docker), CONTAINER_COMMAND_TIMEOUT);
      assert_eq!(SANDBOX_CREATE_TIMEOUT, Duration::from_secs(600));
  }

  #[test]
  fn a_sandboxed_agent_s_mark_and_close_text() {
      let boxed = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
      assert_eq!(agent_marks(&boxed), [AgentMark::StrandsBox]);
      assert_eq!((AgentMark::StrandsBox.label(), AgentMark::StrandsBox.word()), ("Strands Box", "strands-box"));
      assert_eq!((AgentMark::DockerSandboxes.label(), AgentMark::DockerSandboxes.word()), ("Docker Sandboxes", "docker-sandboxes"));
      assert_eq!(close_description(&boxed), "Its chat tab closes and it leaves the list. Its worktree stays on disk. Its Strands Box profile is removed; SmithAgents keeps the records.");
      let boxed_here = Agent { isolation: Isolation::Folder, branch: None, ..boxed.clone() };
      assert_eq!(close_description(&boxed_here), "Its chat tab closes and it leaves the list. The folder is not touched. Its Strands Box profile is removed; SmithAgents keeps the records.");
      let in_sbx = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
      assert_eq!(close_description(&in_sbx), "Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branch stays on this computer.");
      let in_sbx_here = Agent { isolation: Isolation::Folder, branch: None, ..in_sbx.clone() };
      assert_eq!(close_description(&in_sbx_here), "Its chat tab closes and it leaves the list. The folder is not touched. Its sandbox is removed.");
      let rows = agent_rows_from([&in_sbx], None, &[]);
      assert_eq!(rows[0].a11y_label, format!("Venus, {}, Docker Sandboxes", rows[0].state_label));
  }
  ```
  Run: `nice -n 10 cargo test -p smithagents-app --test view_models` — fails to compile.

- [ ] **Step 2: Build the view models.** `sandbox_offer`: `None` reads as `isolation_offer` reads it (no default sandbox, no `container` default); none under a `container` default; otherwise each of `SandboxKind::ALL` that is not the default and has a status in `sandboxes` whose state is `Ready`, as its `SandboxChoice`; then `SandboxChoice::None` when the default has a tool. `new_agent_entries_with` pushes, after each repository's own entries, one entry per offered choice titled `"{title} in {label}"` or `"{title} without a sandbox"`, `isolation: None`, not preselected, for every repository. `new_agent_plan_with` picks (never creates at once) when there is more than one entry. `create_wait_placed`: a container create as `create_wait` has it; otherwise, when the sandbox is `DockerSandboxes`, or no sandbox is chosen and the stored default is Docker Sandboxes, `SANDBOX_CREATE_TIMEOUT.max(command_timeout)`; otherwise `command_timeout`. `agent_marks`: `Container` for a container agent, else the sandbox's mark, else none. `close_description`: a container agent's text as today; then by the sandbox's provider, in place (`works_in_place()`) or not; then today's texts.

- [ ] **Step 3: Write the pane tests** in `crates/app/tests/agents_pane.rs` (its `repo`, `agent_with`, `connected`, `defaults_with`, `open_pane`, `open_with_commands`, `choose_entry`, `ask_to_close`, `notice`; `FakeCommands` gains `sandboxes: RefCell<Vec<Option<SandboxChoice>>>`, pushed beside `isolations`). The first fails until Step 4; the second passes on `main` already (`finish_close` shows a 409's message through `command_error_text`, and `Agent.sandbox` exists): it is kept as a pin of the daemon's sentence for a sandboxed agent, not as one of the failing tests.
  ```rust
  #[gpui_kit::test]
  fn new_agent_in_docker_sandboxes_sends_its_sandbox_and_waits_ten_minutes(cx: &mut TestAppContext) {
      let alpha = repo("/path/to/alpha", 0);
      let fake = Rc::new(FakeCommands::default());
      // Docker Sandboxes' held status is ready: its entry is offered, with no agent in it.
      let mut model = connected(vec![], vec![alpha.clone()]);
      model.apply(Action::AgentDefaultsLoaded(defaults_with(Isolation::Worktree)));
      model.apply(Action::ProgramsLoaded(with_tools(vec![
          tool_status(SandboxKind::DockerSandboxes, SandboxState::Ready, Some("0.55.0"), None, &[]),
      ])));
      let (window, _state) = open_pane(cx, ShellOptions {
          model,
          commands: Some(fake.clone()),
          command_timeout: Some(Duration::from_secs(5)),
          ..Default::default()
      });
      choose_entry(cx, window, 1, "alpha in Docker Sandboxes, /path/to/alpha");
      assert_eq!(*fake.isolations.borrow(), [None]);
      assert_eq!(*fake.sandboxes.borrow(), [Some(SandboxChoice::DockerSandboxes)]);
      cx.executor().advance_clock(SANDBOX_CREATE_TIMEOUT - Duration::from_secs(1));
      cx.run_until_parked();
      assert_eq!(notice(cx, window), None, "still waited for a second before ten minutes");
      cx.executor().advance_clock(Duration::from_secs(1));
      cx.run_until_parked();
      assert_eq!(notice(cx, window).as_deref(), Some(DAEMON_SILENT_TEXT));
  }

  #[gpui_kit::test]
  fn a_close_refused_while_its_sandbox_is_cleared_up_says_the_daemon_s_sentence(cx: &mut TestAppContext) {
      const CLEARING: &str = "This agent's sandbox is being cleared up after its last turn; try again in a moment.";
      let mercury = Agent {
          sandbox: Some(AgentSandbox { provider: SandboxKind::DockerSandboxes, policy: None }),
          ..agent_with("Mercury", 0, 200.0, AgentState::Done)
      };
      let fake = Rc::new(FakeCommands::default());
      fake.close_results.borrow_mut().push_back(Err(LinkError::Client(ClientError::Api {
          status: 409,
          code: "turn_in_progress".into(),
          message: CLEARING.into(),
      })));
      let (window, _state) = open_with_commands(cx, connected(vec![mercury.clone()], vec![]), &fake, None);
      ask_to_close(cx, window, agent_row_id(mercury.id));
      cx.update_window(window.into(), |_, window, cx| window.click(CONFIRM_CLOSE_ID, cx))
          .unwrap_or_else(|e| panic!("the window: {e}"));
      cx.run_until_parked();
      assert_eq!(notice(cx, window).as_deref(), Some(CLEARING));
  }
  ```

- [ ] **Step 4: Build the create.** `AgentCommands::create_agent` takes `sandbox`; `DaemonLink`'s implementation calls `create_agent_placed`, which builds `CreateAgentRequest { repo_id, base: None, program: None, isolation, sandbox }` (`create_agent_isolated` calls it with `None`). Each stand-in in `crates/app/tests/` takes the new argument (the ones that panic still panic). `AgentsPane` keeps an entry's sandbox: beside `isolation_offered(cx)`, `sandboxes_offered(cx) -> Vec<SandboxChoice>` gives `sandbox_offer` of the stored defaults and `programs().sandboxes` (it reads no agent); the entries come from `new_agent_entries_with`, the plan from `new_agent_plan_with`; `pick_repo` and `start_create` take `sandbox: Option<SandboxChoice>`, and `start_create`'s wait is `create_wait_placed`. The create's log line is unchanged.

- [ ] **Step 5: The checks.** `nice -n 10 cargo test -p smithagents-app --test view_models --test agents_pane`, and every target whose stand-in changed (`agent_bar`, `hosts_log`, `settings_pane`, `status_bar` and any other `git grep -l "impl AgentCommands for" crates/app/tests` names); `--lib`; fmt; CLIPPY(smithagents-app).

- [ ] **Step 6: Commit.**
  ```
  feat(app): New agent offers each sandbox, and a sandboxed agent wears its mark

  For each repository, after its own entries: each tool whose held
  status is ready, when it is not the default, and "without a sandbox"
  when the default has one; none under a container default. A Docker
  Sandboxes create is waited for ten minutes. A sandboxed agent's row
  and bar carry its tool's mark, and its close question says what is
  removed and what stays.
  ```

### Task 8: The record as a view model

**Files:**
- Create: `crates/app/src/record_vm.rs`; Modify: `crates/app/src/lib.rs` (`pub mod record_vm;`, in name order)
- Modify: `crates/app/tests/common/sandboxes.rs` (`row`, `box_row`, `docker_row`)
- Test: `crates/app/tests/record_vm.rs`; `crates/app/tests/view_models.rs` (the place line)

**Interfaces:**
- Consumes: `SandboxRecordRow`, `RecordState`, `RecordSummary`, `held_back_sentence`, `record_unreadable`, Task 1's `unplaced_sentences` (core); `records_text` (Task 4); `created_text` (`intent_vm`); `Agent`, `Repo`.
- Produces:
  ```rust
  pub const DENIED_ONLY_LABEL: &str = "Denied only";
  pub const SHEET_TITLE: &str = "Sandbox records";
  pub const NO_RECORDS_TEXT: &str = "No turn of this agent has a record yet.";
  pub const TRUNCATED_TEXT: &str = "This record holds its first 5,000 entries, denied ones first; the counts cover them all.";
  pub const COLUMNS: [&str; 6] = ["Time", "Result", "Action", "What", "Rule", "Reason"];
  pub fn record_line(row: &SandboxRecordRow) -> String;
  #[derive(Clone, PartialEq, Eq)]
  pub struct RecordNotesVm { pub said: Option<String>, pub held_back: Option<String>, pub unplaced: Vec<String> } // Debug: flags, count
  pub fn record_notes(row: &SandboxRecordRow) -> RecordNotesVm;
  #[derive(Clone, PartialEq, Eq)]
  pub struct RecordHeaderVm { pub records: &'static str, pub notes: RecordNotesVm, pub truncated: bool, pub note: Option<String> } // Debug: flags
  pub fn record_header(row: &SandboxRecordRow) -> RecordHeaderVm;
  #[derive(Clone, PartialEq, Eq)]
  pub struct EntryVm { pub time: String, pub result: String, pub action: String, pub what: String,
                       pub rule: String, pub reason: String, pub denied: bool,
                       /// Under a blocked Docker Sandboxes entry: the design's command that allows its
                       /// host, or `BLOCKED_TEXT` alone (Decision 20).
                       pub blocked: Option<String> } // Debug: denied, has blocked
  pub fn record_entries(kind: SandboxKind, entries: &[serde_json::Value], denied_only: bool) -> Vec<EntryVm>;
  pub const BLOCKED_TEXT: &str = "Blocked: no rule allows it.";
  /// ASCII letters, digits, `.` and `-`; labels of 1 to 63 characters, none starting or ending
  /// with `-`; at most 253 characters in all.
  pub fn is_plain_host(host: &str) -> bool;
  /// `sa-` followed by one or more lowercase letters, digits and `-`: a name sbx gives.
  pub fn is_sandbox_name(name: &str) -> bool;
  /// The design's command when `host` is a plain host name and `sandbox` a sandbox's name,
  /// else `BLOCKED_TEXT`: the host comes from a log the agent can write to, and a person pastes
  /// the command into a shell.
  pub fn blocked_text(sandbox: Option<&str>, host: &str) -> String;
  pub fn row_label(row: &SandboxRecordRow, offset: FixedOffset) -> String; // "{created_text(ended_at, offset)} · {record_line}"
  pub fn place_line(agent: &Agent, repo: Option<&Repo>) -> Option<String>;

  // crates/app/tests/common/sandboxes.rs
  /// Record `id` of `kind`, kept in `state` for a turn that ended at 10:00 UTC on 2026-12-09,
  /// its summary read from `summary`.
  pub fn row(id: i64, kind: SandboxKind, state: RecordState, summary: serde_json::Value) -> SandboxRecordRow;
  /// A Strands Box row of a read record: `permit` allowed, `deny` denied.
  pub fn box_row(id: i64, permit: u64, deny: u64) -> SandboxRecordRow;
  /// A Docker Sandboxes row of a read record: `allowed` hosts allowed, `blocked` blocked.
  pub fn docker_row(id: i64, allowed: u64, blocked: u64) -> SandboxRecordRow;
  ```

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/record_vm.rs`:
  ```rust
  #[test]
  fn each_tool_s_line() {
      assert_eq!(record_line(&box_row(1, 31, 2)), "Strands Box: 31 allowed, 2 denied.");
      assert_eq!(record_line(&docker_row(2, 2, 1)), "Docker Sandboxes: 3 hosts, 1 blocked.");
      assert_eq!(record_line(&docker_row(3, 1, 0)), "Docker Sandboxes: 1 host, 0 blocked.");
      assert_eq!(record_line(&row(4, SandboxKind::StrandsBox, RecordState::Read, json!({}))), "Strands Box: 0 allowed, 0 denied.");
  }

  #[test]
  fn an_unreadable_record_says_its_own_sentence() {
      let lost = row(5, SandboxKind::StrandsBox, RecordState::Unreadable,
                     json!({"sentence": "The record Strands Box kept of this turn could not be read."}));
      assert_eq!(record_line(&lost), "The record Strands Box kept of this turn could not be read.");
      let bare = row(6, SandboxKind::DockerSandboxes, RecordState::Unreadable, json!({}));
      assert_eq!(record_line(&bare), record_unreadable(SandboxKind::DockerSandboxes));
  }

  #[test]
  fn the_notes_say_what_followed_what_was_held_back_and_what_was_not_placed() {
      let r = row(7, SandboxKind::StrandsBox, RecordState::Read, json!({
          "held_back": ["LOG_LEVEL"],
          "said": "Its branch agent/mercury-1a2b3c4d is on this computer.",
          "unplaced": [{"variable": "NPM_TOKEN", "reason": "header"}],
      }));
      let notes = record_notes(&r);
      assert_eq!(notes.said.as_deref(), Some("Its branch agent/mercury-1a2b3c4d is on this computer."));
      assert_eq!(notes.held_back.as_deref(), Some("Not given to this sandboxed agent: LOG_LEVEL. Give each a route in Settings to pass it."));
      assert_eq!(notes.unplaced, ["Strands Box cannot place the header of NPM_TOKEN: change each route's header to bearer or a named header."]);
      assert!(!format!("{notes:?}").contains("LOG_LEVEL"));
      let plain = record_notes(&box_row(8, 1, 0));
      assert_eq!((plain.said, plain.held_back, plain.unplaced.len()), (None, None, 0));
  }

  #[test]
  fn the_header_says_what_the_tool_records_the_truncation_and_the_note() {
      let r = row(9, SandboxKind::DockerSandboxes, RecordState::Read,
                  json!({"truncated": true, "note": "Counted since this sandbox was made, not for this turn alone."}));
      let header = record_header(&r);
      assert_eq!(header.records, records_text(SandboxKind::DockerSandboxes));
      assert!(header.truncated);
      assert_eq!(header.note.as_deref(), Some("Counted since this sandbox was made, not for this turn alone."));
      assert_eq!(TRUNCATED_TEXT, "This record holds its first 5,000 entries, denied ones first; the counts cover them all.");
  }

  #[test]
  fn strands_box_entries_and_the_denied_only_filter() {
      let entries = [
          json!({"time": "2026-12-09T10:00:01Z", "result": "deny", "action": "net:connect",
                 "resource": "blocked.example.com:443", "rule": "egress", "reason": "not allowed"}),
          json!({"time": "2026-12-09T10:00:00Z", "result": "permit", "action": "shell:exec", "resource": "git status"}),
      ];
      let all = record_entries(SandboxKind::StrandsBox, &entries, false);
      assert_eq!(all.len(), 2);
      assert_eq!((all[0].what.as_str(), all[0].rule.as_str(), all[0].denied), ("blocked.example.com:443", "egress", true));
      assert_eq!((all[1].what.as_str(), all[1].rule.as_str(), all[1].denied), ("git status", "", false));
      assert_eq!(record_entries(SandboxKind::StrandsBox, &entries, true).len(), 1);
      assert!(all.iter().all(|e| e.blocked.is_none()));
  }

  #[test]
  fn a_blocked_docker_host_carries_the_command_that_allows_it() {
      let entries = [
          json!({"host": "telemetry.example.com", "count": 3, "result": "blocked", "proxy_type": "forward",
                 "rule": "default", "reason": "not allowed", "sandbox": "sa-000000-000000000000"}),
          json!({"host": "api.anthropic.com", "count": 4, "result": "allowed"}),
          json!({"host": "old.example.com", "count": 1, "result": "blocked"}),
      ];
      let shown = record_entries(SandboxKind::DockerSandboxes, &entries, false);
      assert_eq!((shown[0].what.as_str(), shown[0].action.as_str(), shown[0].denied), ("telemetry.example.com (3)", "forward", true));
      assert_eq!(shown[0].blocked.as_deref(), Some("Blocked: no rule allows it. To allow it for this agent, run in a terminal: sbx policy allow network --sandbox sa-000000-000000000000 telemetry.example.com."));
      assert_eq!((shown[1].time.as_str(), shown[1].denied, shown[1].blocked.as_deref()), ("", false, None));
      assert_eq!(shown[2].blocked.as_deref(), Some(BLOCKED_TEXT), "a blocked entry kept without its sandbox's name");
  }

  #[test]
  fn a_host_or_name_that_is_not_plain_gets_no_command() {
      let blocked = |host: &str, sandbox: &str| json!({"host": host, "count": 1, "result": "blocked", "sandbox": sandbox});
      let name = "sa-000000-000000000000";
      let long = vec!["a".repeat(63); 4].join(".") + ".example.com";
      for host in ["telemetry example.com", "a.example.com;touch", "$(touch).example.com", "a'b.example.com",
                   "a\"b.example.com", "a\u{200b}b.example.com", "-a.example.com", "a..example.com", "", long.as_str()] {
          let shown = record_entries(SandboxKind::DockerSandboxes, &[blocked(host, name)], false);
          assert_eq!(shown[0].blocked.as_deref(), Some(BLOCKED_TEXT), "{host:?}");
      }
      for sandbox in ["sa-0 x", "sb-000", "sa-;touch", "SA-000", "sa-"] {
          let shown = record_entries(SandboxKind::DockerSandboxes, &[blocked("telemetry.example.com", sandbox)], false);
          assert_eq!(shown[0].blocked.as_deref(), Some(BLOCKED_TEXT), "{sandbox:?}");
      }
      assert!(is_plain_host("api.github.com") && is_plain_host("10.0.0.1") && is_plain_host("a-b.Example.com"));
      assert!(!is_plain_host(&format!("{}.example.com", "a".repeat(64))), "a label of 64");
      assert!(is_sandbox_name(name));
      assert_eq!(BLOCKED_TEXT, "Blocked: no rule allows it.");
  }
  ```
  In `crates/app/tests/view_models.rs`:
  ```rust
  #[test]
  fn the_place_line_is_a_docker_sandboxes_worktree_agent_s_only() {
      let alpha = repo_with_git("/path/to/alpha");
      let in_sbx = Agent { repo_id: alpha.id, ..in_sandbox("Mercury", SandboxKind::DockerSandboxes, AgentState::Idle) };
      assert_eq!(place_line(&in_sbx, Some(&alpha)).as_deref(), Some("agent/Mercury in /path/to/alpha (in its sandbox)"));
      assert_eq!(place_line(&Agent { branch: None, ..in_sbx.clone() }, Some(&alpha)), None);
      let boxed = Agent { repo_id: alpha.id, ..in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Idle) };
      assert_eq!(place_line(&boxed, Some(&alpha)), None);
      assert_eq!(place_line(&in_sbx, None), None);
  }
  ```
  Run: `nice -n 10 cargo test -p smithagents-app --test record_vm --test view_models` — fails to compile.

- [ ] **Step 2: Build `record_vm.rs`.** `record_line`: an unreadable row is its summary's `sentence`, else `record_unreadable(kind)`; Strands Box counts `result`'s `permit` and `deny`; Docker Sandboxes adds `hosts`' `allowed` and `blocked` (`1 host`, otherwise `N hosts`); a missing count is 0. `record_notes`: `said` as stored; `held_back_sentence(&summary.held_back)`; `unplaced_sentences(kind, &summary.unplaced)`. `record_entries` reads each entry's members by name (`time`, `result`, `action`, `resource`, `rule`, `reason`; a member missing or not a string is the empty text): Strands Box's What is `resource`, `denied` when `result` is `deny`; Docker Sandboxes' What is `"{host} ({count})"`, its Action `proxy_type`, `denied` when `result` is `blocked`, and, when blocked, its `blocked` `blocked_text(sandbox, host)` (`sandbox` the entry's member when it is a string): the design's command only when `is_plain_host(host)` and `is_sandbox_name(sandbox)`, else `BLOCKED_TEXT` (Decision 20); `denied_only` keeps the denied ones. Values are shown as stored (the daemon masked them and wrote the home folder as `~`). `place_line`: a Docker Sandboxes agent with a branch and its repository gives `"{branch} in {path} (in its sandbox)"`. The builders in `common/sandboxes.rs` build `SandboxRecordRow` literals (`message_id: MessageId::new()`, `started_at` a minute before `ended_at`, the summary from `serde_json::from_value(…).unwrap_or_else(|e| panic!(…))`).

- [ ] **Step 3: The checks.** `nice -n 10 cargo test -p smithagents-app --test record_vm --test view_models`; `--lib`; fmt; CLIPPY(smithagents-app).

- [ ] **Step 4: Commit.**
  ```
  feat(app): a view model of a sandbox's record

  The line each tool's record gives a turn, what followed it, what was
  held back and not placed, what each tool records, the entries with the
  Denied only filter, a blocked host's terminal command, and the place
  line of a Docker Sandboxes worktree agent.
  ```

### Task 9: The bar above a sandboxed agent's chat says its last turn's record

**Files:**
- Modify: `crates/app/src/views/agent_bar.rs`
- Modify: `crates/app/tests/common/sandboxes.rs` (`FakeSandboxes::queue_rows`: `pub fn queue_rows(&self, answer: Result<Vec<SandboxRecordRow>, LinkError>)`, pushed on `rows`)
- Test: `crates/app/tests/sandbox_records.rs` (it adds `open_tab`, `agent_event`, `texts_within` and `label_of`, as `crates/app/tests/agent_bar.rs` writes them)

**Interfaces:**
- Consumes: Task 3's `SandboxCommands`; Task 7's marks (the bar is drawn for a sandboxed agent); Task 8's `record_line`, `record_notes`, `place_line`; `CommandSlot::spawn` (windowless).
- Produces:
  ```rust
  pub const AGENT_BAR_PLACE_ID: &str = "agent-bar-place";
  pub const AGENT_BAR_RECORD_LINE_ID: &str = "agent-bar-record-line";
  pub const AGENT_BAR_RECORD_SAID_ID: &str = "agent-bar-record-said";
  pub const AGENT_BAR_HELD_BACK_ID: &str = "agent-bar-held-back";
  pub fn agent_bar_unplaced_id(n: usize) -> ElementId;   // "agent-bar-unplaced-<n>"
  ```

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/sandbox_records.rs` (Task 3's `connected`, `open_bar` and `with_sandboxes`, and this task's `open_tab`, `agent_event`, `texts_within` and `label_of`; `FakeSandboxes::queue_rows`; `in_sandbox`, `box_row`, `docker_row`, `row` from `common::sandboxes`; `git_repo` from `common::hosts`):
  ```rust
  #[gpui_kit::test]
  fn the_bar_reads_the_newest_record_when_it_first_shows_a_sandboxed_agent(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
      let fake = Rc::new(FakeSandboxes::default());
      fake.queue_rows(Ok(vec![box_row(7, 31, 2)]));
      let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
      assert!(fake.calls.borrow().is_empty(), "nothing is read before the agent is shown");
      open_tab(cx, &state, mercury.id);
      assert_eq!(*fake.calls.borrow(), [SandboxCall::Records { agent: mercury.id, limit: 1 }]);
      assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(), Some("Strands Box: 31 allowed, 2 denied."));
  }

  #[gpui_kit::test]
  fn a_turn_s_end_reads_the_record_again_and_a_running_turn_does_not(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::DockerSandboxes, AgentState::Working);
      let fake = Rc::new(FakeSandboxes::default());
      fake.queue_rows(Ok(vec![]));
      let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
      open_tab(cx, &state, mercury.id);
      assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None, "no record yet");
      agent_event(cx, &state, EventKind::AgentUpdated(Agent { state: AgentState::Quiet, ..mercury.clone() }), 2);
      assert_eq!(fake.calls.borrow().len(), 1, "a turn still running is not read");
      fake.queue_rows(Ok(vec![docker_row(8, 2, 1)]));
      agent_event(cx, &state, EventKind::AgentUpdated(Agent { state: AgentState::Done, ..mercury.clone() }), 3);
      assert_eq!(fake.calls.borrow().len(), 2);
      assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(), Some("Docker Sandboxes: 3 hosts, 1 blocked."));
  }

  #[gpui_kit::test]
  fn a_turn_that_ends_behind_another_tab_is_read_when_its_tab_returns(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Working);
      let venus = in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Idle);
      let fake = Rc::new(FakeSandboxes::default());
      let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone(), venus.clone()], vec![], &fake));
      fake.queue_rows(Ok(vec![box_row(1, 1, 0)]));
      open_tab(cx, &state, mercury.id);
      fake.queue_rows(Ok(vec![box_row(2, 2, 0)]));
      open_tab(cx, &state, venus.id);
      agent_event(cx, &state, EventKind::AgentUpdated(Agent { state: AgentState::Done, ..mercury.clone() }), 2);
      assert_eq!(fake.calls.borrow().len(), 2, "an agent not shown is read when it is shown");
      fake.queue_rows(Ok(vec![box_row(3, 5, 1)]));
      open_tab(cx, &state, mercury.id);
      assert_eq!(fake.calls.borrow().last(), Some(&SandboxCall::Records { agent: mercury.id, limit: 1 }));
      assert_eq!(fake.calls.borrow().len(), 3);
      assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(), Some("Strands Box: 5 allowed, 1 denied."));
  }

  #[gpui_kit::test]
  fn a_tab_shown_while_another_s_read_runs_is_read_at_once(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
      let venus = in_sandbox("Venus", SandboxKind::StrandsBox, AgentState::Idle);
      let fake = Rc::new(FakeSandboxes::default());
      let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone(), venus.clone()], vec![], &fake));
      open_tab(cx, &state, mercury.id); // nothing queued: its read runs on
      fake.queue_rows(Ok(vec![box_row(2, 2, 0)]));
      open_tab(cx, &state, venus.id);
      assert_eq!(fake.calls.borrow().last(), Some(&SandboxCall::Records { agent: venus.id, limit: 1 }));
      assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(), Some("Strands Box: 2 allowed, 0 denied."));
      fake.queue_rows(Ok(vec![box_row(3, 5, 1)]));
      open_tab(cx, &state, mercury.id);
      assert_eq!(fake.calls.borrow().len(), 3, "the read given up is made again");
      assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID).as_deref(), Some("Strands Box: 5 allowed, 1 denied."));
  }

  #[gpui_kit::test]
  fn the_notes_and_the_place_line(cx: &mut TestAppContext) {
      let alpha = git_repo(RepoId::new(), "/path/to/alpha");
      let mercury = Agent { repo_id: alpha.id, ..in_sandbox("Mercury", SandboxKind::DockerSandboxes, AgentState::Idle) };
      let fake = Rc::new(FakeSandboxes::default());
      fake.queue_rows(Ok(vec![row(9, SandboxKind::DockerSandboxes, RecordState::Read, json!({
          "counts": {"hosts": {"allowed": 1, "blocked": 0}},
          "held_back": ["LOG_LEVEL"],
          "said": "Its branch agent/Mercury is on this computer.",
          "unplaced": [{"variable": "NPM_TOKEN", "reason": "header"}],
      }))]));
      let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![alpha], &fake));
      open_tab(cx, &state, mercury.id);
      assert_eq!(label_of(cx, window, AGENT_BAR_PLACE_ID).as_deref(), Some("agent/Mercury in /path/to/alpha (in its sandbox)"));
      assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_SAID_ID).as_deref(), Some("Its branch agent/Mercury is on this computer."));
      assert_eq!(label_of(cx, window, AGENT_BAR_HELD_BACK_ID).as_deref(),
                 Some("Not given to this sandboxed agent: LOG_LEVEL. Give each a route in Settings to pass it."));
      assert_eq!(label_of(cx, window, agent_bar_unplaced_id(0)).as_deref(),
                 Some("Docker Sandboxes cannot place the header of NPM_TOKEN: change each route's header to bearer, token or a named header."));
  }

  #[gpui_kit::test]
  fn a_read_that_fails_shows_no_line(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
      let fake = Rc::new(FakeSandboxes::default());
      fake.queue_rows(Err(FakeIntents::api_error(500, "internal", "no records here")));
      let (window, state) = open_bar(cx, with_sandboxes(vec![mercury.clone()], vec![], &fake));
      open_tab(cx, &state, mercury.id);
      assert_eq!(label_of(cx, window, AGENT_BAR_RECORD_LINE_ID), None);
  }
  ```
  Run: `nice -n 10 cargo test -p smithagents-app --test sandbox_records` — fails.

- [ ] **Step 2: Build it.** `AgentBar` gains `record_read: CommandSlot<AgentId>`, `records: HashMap<AgentId, SandboxRecordRow>`, `fresh: HashSet<AgentId>` and `working: HashMap<AgentId, bool>`. Its agents observer (after the `answers` retain) runs `sync_records(cx)`: for every agent the model holds that has a sandbox, it notes whether it is working (`Working` or `Quiet`); one that was working and no longer is leaves `fresh` (the daemon keeps the row before it publishes the turn's end); the three maps keep only agents the model holds. Then, when the active tab's agent has a sandbox, is not in `fresh` and no read of that agent is running (`record_read.key() != Some(&id)`), it reads `sandbox_records(id, 1)` through `CommandSlot::spawn` keyed by the agent, with the shell's command timeout; the spawn replaces a read of another agent still running, and that agent, not added to `fresh`, is read again when its tab returns: an answer puts the row (none when empty) and adds the agent to `fresh`; a failure is logged `tracing::debug!(error = %e.logged(), "sandbox record not read")` and changes nothing. The connection's `Dropped` gives the read up. The bar draws, for an agent with a sandbox, under its top row and before the delivery lines: the place line, the record line, the said sentence, the held-back sentence and each unplaced sentence, each in the muted foreground with its id.

- [ ] **Step 3: The checks.** `nice -n 10 cargo test -p smithagents-app --test sandbox_records --test agent_bar`; `--lib`; fmt; CLIPPY(smithagents-app).

- [ ] **Step 4: Commit.**
  ```
  feat(app): the bar above a sandboxed agent's chat says its last turn's record

  The bar reads the newest record when it first shows the agent and
  after each turn's end, also one that ended behind another tab, and
  says its line, what followed the turn, what was held back and not
  placed, and for a Docker Sandboxes worktree agent where its branch is.
  ```

### Task 10: The record sheet

**Files:**
- Create: `crates/app/src/views/record_sheet.rs`; Modify: `crates/app/src/views/mod.rs` (`pub mod record_sheet;`)
- Modify: `crates/app/src/views/agent_bar.rs` (the record line becomes a button that opens the sheet)
- Modify: `crates/app/tests/common/sandboxes.rs` (`record_of`; `FakeSandboxes::queue_record`: `pub fn queue_record(&self, answer: Result<SandboxRecord, LinkError>)`, pushed on `records`)
- Test: `crates/app/tests/sandbox_records.rs` (it adds `click`, as `crates/app/tests/agent_bar.rs` writes it: no test before this task clicks)

**Interfaces:**
- Consumes: Tasks 3 and 8; `crate::views::overlay::open_dialog` (as `run_sheet::open` uses it); `ConnectionState::now()` for the offset; `command_error_text`, `DAEMON_SILENT_TEXT`, `NOT_CONNECTED_TEXT`; gpui-kit's `Checkbox`.
- Produces:
  ```rust
  pub const RECORD_SHEET_ID: &str = "record-sheet";
  pub const RECORD_SHEET_TITLE_ID: &str = "record-sheet-title";
  pub const RECORD_SHEET_EMPTY_ID: &str = "record-sheet-empty";
  pub const RECORD_SHEET_ERROR_ID: &str = "record-sheet-error";
  pub const RECORD_SHEET_RECORDS_ID: &str = "record-sheet-records";      // what the tool records
  pub const RECORD_SHEET_TRUNCATED_ID: &str = "record-sheet-truncated";
  pub const RECORD_SHEET_NOTE_ID: &str = "record-sheet-note";
  pub const DENIED_ONLY_ID: &str = "record-sheet-denied-only";
  pub const RECORD_SHEET_CLOSE_ID: &str = "record-sheet-close";
  pub fn record_row_id(id: i64) -> ElementId;                 // "record-sheet-row-<id>"
  pub fn record_entry_id(n: usize) -> ElementId;              // "record-sheet-entry-<n>"
  pub fn record_blocked_id(n: usize) -> ElementId;            // "record-sheet-blocked-<n>"
  pub fn open(services: ShellServices, agent: AgentId, window: &mut Window, cx: &mut App);
  // crates/app/tests/common/sandboxes.rs
  /// The record of `row`, with these entries.
  pub fn record_of(row: SandboxRecordRow, entries: Vec<serde_json::Value>) -> SandboxRecord;
  ```

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/sandbox_records.rs`:
  ```rust
  /// Opens `agent`'s tab (its bar reading `first`), then its sheet, whose list reads `rows` and
  /// whose newest record reads `record`.
  fn open_sheet(cx: &mut TestAppContext, agent: &Agent, first: SandboxRecordRow, rows: Vec<SandboxRecordRow>,
                record: Result<SandboxRecord, LinkError>) -> (WindowHandle<Root>, Rc<FakeSandboxes>) {
      let fake = Rc::new(FakeSandboxes::default());
      fake.queue_rows(Ok(vec![first]));
      let (window, state) = open_bar(cx, with_sandboxes(vec![agent.clone()], vec![], &fake));
      open_tab(cx, &state, agent.id);
      fake.queue_rows(Ok(rows));
      fake.queue_record(record);
      click(cx, window, AGENT_BAR_RECORD_LINE_ID);
      (window, fake)
  }

  fn box_entries() -> Vec<serde_json::Value> {
      vec![
          json!({"time": "2026-12-09T10:00:01Z", "result": "deny", "action": "net:connect", "resource": "blocked.example.com:443"}),
          json!({"time": "2026-12-09T10:00:00Z", "result": "permit", "action": "shell:exec", "resource": "git status"}),
      ]
  }

  #[gpui_kit::test]
  fn the_line_opens_the_sheet_with_every_record_and_the_newest_read_whole(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
      let (window, fake) = open_sheet(cx, &mercury, box_row(9, 1, 1), vec![box_row(9, 1, 1), box_row(8, 4, 0)],
                                      Ok(record_of(box_row(9, 1, 1), box_entries())));
      assert_eq!(fake.calls.borrow()[1..], [SandboxCall::Records { agent: mercury.id, limit: 100 },
                                            SandboxCall::Record { agent: mercury.id, record: 9 }]);
      assert_eq!(label_of(cx, window, RECORD_SHEET_TITLE_ID).as_deref(), Some(SHEET_TITLE));
      assert!(label_of(cx, window, record_row_id(9)).unwrap_or_default().ends_with("Strands Box: 1 allowed, 1 denied."));
      assert!(label_of(cx, window, record_row_id(8)).is_some());
      assert_eq!(label_of(cx, window, RECORD_SHEET_RECORDS_ID).as_deref(), Some(records_text(SandboxKind::StrandsBox)));
      assert!(label_of(cx, window, record_entry_id(1)).is_some());
      click(cx, window, DENIED_ONLY_ID);
      assert!(label_of(cx, window, record_entry_id(0)).is_some());
      assert_eq!(label_of(cx, window, record_entry_id(1)), None, "the allowed entry is hidden");
  }

  #[gpui_kit::test]
  fn another_row_is_read_when_chosen(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
      let (window, fake) = open_sheet(cx, &mercury, box_row(9, 1, 1), vec![box_row(9, 1, 1), box_row(8, 4, 0)],
                                      Ok(record_of(box_row(9, 1, 1), box_entries())));
      fake.queue_record(Ok(record_of(box_row(8, 4, 0), vec![])));
      click(cx, window, record_row_id(8));
      assert_eq!(fake.calls.borrow().last(), Some(&SandboxCall::Record { agent: mercury.id, record: 8 }));
      assert_eq!(label_of(cx, window, record_entry_id(0)), None);
  }

  #[gpui_kit::test]
  fn a_blocked_docker_host_shows_the_command_that_allows_it(cx: &mut TestAppContext) {
      let venus = in_sandbox("Venus", SandboxKind::DockerSandboxes, AgentState::Idle);
      let blocked = json!({"host": "telemetry.example.com", "count": 3, "result": "blocked", "proxy_type": "forward",
                           "rule": "default", "reason": "not allowed", "sandbox": "sa-000000-000000000000"});
      let (window, _fake) = open_sheet(cx, &venus, docker_row(5, 1, 1), vec![docker_row(5, 1, 1)],
                                       Ok(record_of(docker_row(5, 1, 1), vec![blocked])));
      assert_eq!(label_of(cx, window, record_blocked_id(0)).as_deref(),
                 Some("Blocked: no rule allows it. To allow it for this agent, run in a terminal: sbx policy allow network --sandbox sa-000000-000000000000 telemetry.example.com."));
  }

  #[gpui_kit::test]
  fn an_empty_list_says_so(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
      let (window, fake) = open_sheet(cx, &mercury, box_row(9, 1, 1), vec![],
                                      Ok(record_of(box_row(9, 1, 1), vec![])));
      assert_eq!(label_of(cx, window, RECORD_SHEET_EMPTY_ID).as_deref(), Some(NO_RECORDS_TEXT));
      assert_eq!(fake.calls.borrow().len(), 2, "no record is read from an empty list");
  }

  #[gpui_kit::test]
  fn a_failed_read_says_the_daemon_s_sentence(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
      let (window, _fake) = open_sheet(cx, &mercury, box_row(4, 1, 0), vec![box_row(4, 1, 0)],
                                       Err(FakeIntents::api_error(404, "not_found", "the record was not found")));
      assert_eq!(label_of(cx, window, RECORD_SHEET_ERROR_ID).as_deref(), Some("the record was not found"));
  }

  #[gpui_kit::test]
  fn the_sheet_closes(cx: &mut TestAppContext) {
      let mercury = in_sandbox("Mercury", SandboxKind::StrandsBox, AgentState::Idle);
      let (window, _fake) = open_sheet(cx, &mercury, box_row(9, 1, 1), vec![box_row(9, 1, 1)],
                                       Ok(record_of(box_row(9, 1, 1), vec![])));
      click(cx, window, RECORD_SHEET_CLOSE_ID);
      assert_eq!(label_of(cx, window, RECORD_SHEET_TITLE_ID), None);
  }
  ```
  Run: `nice -n 10 cargo test -p smithagents-app --test sandbox_records` — fails.

- [ ] **Step 2: Build the sheet.** `open` builds a `RecordSheet` entity and opens it through `open_dialog` at `run_sheet`'s width, its Close button focused first, Escape closing it. On open it reads the rows (`sandbox_records(agent, 100)`), then the newest row whole (`sandbox_record(agent, id)`); a chosen row is read the same way (one read at a time; a new choice replaces the last). It draws the title; each row as a button labelled `row_label` (the chosen one marked); for the chosen record, `record_header`'s lines (what the tool records, said, held back, unplaced, `TRUNCATED_TEXT` when truncated, the note), the `Denied only` checkbox, the columns' captions, and one line per `EntryVm` (its six values, a denied one in the destructive color), with its `blocked` sentence under a blocked Docker Sandboxes entry (`record_blocked_id`; the command only when Task 8's checks pass, else `BLOCKED_TEXT`). With no rows it says `NO_RECORDS_TEXT`. A failure says `command_error_text` (`DAEMON_SILENT_TEXT` when none came in time; `NOT_CONNECTED_TEXT` without a link). Logs: `tracing::debug!(rows = n, "sandbox records read")` and a failure's `e.logged()`, never a row's text. In `agent_bar.rs` the record line is a ghost button labelled with the line, whose click runs `record_sheet::open(services, id, window, cx)`.

- [ ] **Step 3: The checks.** `nice -n 10 cargo test -p smithagents-app --test sandbox_records --test agent_bar`; `--lib`; fmt; CLIPPY(smithagents-app).

- [ ] **Step 4: Commit.**
  ```
  feat(app): the sheet of an agent's sandbox records

  The bar's record line opens every record of the agent, newest first;
  the chosen one is read whole: what the tool records, what followed
  the turn, held back and not placed, the truncation and the tool's
  note, and its entries with Denied only and a blocked host's command.
  ```

### Task 11: The chat says the daemon's own sentence for a refused message (fix-list 94)

**Files:**
- Modify: `web/src/Chat.tsx`
- Test: `web/src/Chat.test.tsx`

**Interfaces:**
- Consumes: `ApiError` (`code`, `message`), `isWorking`, `agentWorking`, `reconcileHistory`, the poll's and the events' handlers.
- Produces: `errorText(error: Error, waiting: boolean): string`; a ref `sawWorking` (the agent was seen working since the last refusal).

- [ ] **Step 1: Write the failing tests** in `describe("resync after an abnormal end")`, after the `409 turn_in_progress` test, in its style (`fetchMock.mockImplementation`, `j`, `row`, `BANNER`, `mount`):
  ```ts
  it("409 turn_in_progress while the agent stays done: the daemon's sentence, kept until the next send", async () => {
    const SENTENCE = "This agent's sandbox is being cleared up after its last turn; try again in a moment.";
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === "POST") return j({ error: "turn_in_progress", message: SENTENCE }, 409);
      if (url.includes("/v1/agents/ag1") && !url.includes("/messages")) return j({ ...agent, state: "done" });
      return j([]);
    });
    mount([]);
    const box = screen.getByRole("textbox") as HTMLTextAreaElement;
    await userEvent.type(box, "mine{Enter}");
    expect(await screen.findByText(SENTENCE)).toBeTruthy();
    await waitFor(() => expect(box.disabled).toBe(false));
    expect(screen.getByText(SENTENCE)).toBeTruthy();
    expect(screen.queryByText(BANNER)).toBeNull();
    expect(box.value).toBe("mine");
  });

  it("409 turn_in_progress and another client's turn that ran between polls: its rows clear the banner", async () => {
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === "POST") return j({ error: "turn_in_progress", message: "busy" }, 409);
      if (url.includes("/v1/agents/ag1") && !url.includes("/messages")) return j({ ...agent, state: "idle" });
      return j([row(1, "user", "other client"), row(2, "assistant", "other reply")]);
    });
    mount([]);
    const box = screen.getByRole("textbox") as HTMLTextAreaElement;
    await userEvent.type(box, "mine{Enter}");
    await screen.findByText("other reply");
    await waitFor(() => expect(screen.queryByText("busy")).toBeNull());
    expect(screen.queryByText(BANNER)).toBeNull();
    expect(box.value).toBe("mine");
  });
  ```
  The existing test ("409 turn_in_progress: banner, poll, the other turn appears, banner clears, draft kept") stays as it is and passes.

- [ ] **Step 2: Build it.** `errorText(error, waiting)`: a `turn_in_progress` refusal reads `This agent is still working on the last message` while `waiting` (the component's `agentWorking`: the agent is seen working, or the refusal's first poll has not yet answered); once a poll found the agent not working, it reads `error.message`, the daemon's sentence. `LOST` and the rest are as today. `sawWorking` is set false at each send and at a `turn_in_progress` refusal, and true when a poll or an `agent_updated` event shows the agent working. `reconcileHistory` clears a `turn_in_progress` error only when `sawWorking` is set or its delta brought a row that is not a tool row; otherwise the sentence stays until the next send (`submit` already calls `clearError`) or a later `agent_updated` that shows the agent working and then not. The draft is restored as today.

- [ ] **Step 3: The checks.** The builder runs no node and installs nothing; `nice -n 10 cargo fmt --all --check` (no Rust changes). The coordinator runs the test before the review and before the merge (Decision 14): in the worktree, from its `web/`, through a link to the root checkout's `web/node_modules`, `node_modules/.bin/vitest run src/Chat.test.tsx` (never `npx`); it records the exit, removes the link and sees `git status` clean.

- [ ] **Step 4: Commit.**
  ```
  fix(web): the chat says the daemon's sentence when a message is refused and no turn runs

  A turn_in_progress refusal while the agent is not seen working (a
  sandbox's clearing up, a delivery) shows the daemon's own sentence and
  keeps it until the next send, instead of "still working on the last
  message" cleared by the first poll. Rows of another client's turn that
  ran between two polls still clear it.
  ```

### Task 12: The guides

**Files:**
- Modify: `docs/sandboxes.md`, `docs/isolation.md`, `docs/agent-programs.md`

**Interfaces:** none (prose). Every sentence of the app quoted in a guide is the constant's text, word for word.

- [ ] **Step 1: `docs/sandboxes.md`, under `## Docker Sandboxes`, after its last paragraph** (the key sentence stays word for word; nothing above `## Docker Sandboxes` is touched). In the guide's voice, these parts:
  - **Setting it up**: Docker Sandboxes runs on Apple silicon Macs with macOS 14 or later (and on Ubuntu 24.04 or later with KVM, which SmithAgents does not yet bring a branch back from); install it in a terminal (`brew trust docker/tap`, then `brew install docker/tap/sbx`); sign in (`sbx login`); choose a network preset (`sbx policy init balanced`, or `allow-all`, or `deny-all`; the three presets: Open, every host; Balanced, a default deny with AI providers, package managers, code hosts and registries allowed; Locked Down, only what kits allow; Balanced recommended); then Check in Settings. The first agent downloads its image (about 380 MB). Each sandbox has at most 4 CPUs and 8 GiB of memory, never more than this computer's CPUs or half its memory. "could not be checked" for a signed-out machine with a running sbx daemon, or one with no network preset, is not yet tried.
  - **Its sandbox and your branch**: a worktree agent works in its sandbox's own copy of the repository; its branch `agent/<name>` is made on this computer when the agent is made, and after each turn the sandbox's commits are put on it, even after an amend or a rebase, unless the branch moved here or is checked out here; then the agent says so and the commits wait under `refs/sandboxes/NAME/BRANCH` until the agent is closed. A folder agent works in the folder itself; a linked worktree's folder is refused. A sandboxed agent commits as the repository's `user.name` and `user.email` (else your global ones) when it was made. sbx adds a `sandbox-NAME` remote to the repository's `.git/config` while the sandbox runs and removes it when it stops (`git fetch --all` meets it then). Nothing is pushed from a sandbox. The objects rule, word for word: "While an agent's sandbox is open, do not delete its branch on this computer and then prune the repository (`git gc --prune=now`): the sandbox's copy borrows this computer's objects. git's ordinary `gc` keeps them."
  - **The key and the routes**: what sbx is and what the key is; each turn gives sbx the agent's Anthropic key (`ANTHROPIC_API_KEY` from Secrets; "Not yet tried with a real key."), and the key sentence already in this part follows. Inject routes: `bearer`, `token` and a named header are given as a placeholder the agent passes; a `basic_auth` route stored before is not given, and a route named one of sbx's own names is not given, each with the app's sentence (quoted); "Not yet tried with a real host in Docker Sandboxes."
  - **Its record**: the tool's sentence of what it records; a blocked host and the terminal command the record view gives, which it writes only for a plain host name (otherwise "Blocked: no rule allows it." alone); a reset of sbx's log is said with "Counted since this sandbox was made, not for this turn alone."
  - **Closing**: the close asks the sandbox first and refuses while it holds uncommitted changes or commits this computer lacks on the agent's branch (commits on other branches inside the sandbox, and stashes, are not asked about); Close and discard closes it anyway and removes `refs/sandboxes/NAME/`. A message or a close can be refused with "This agent's sandbox is being cleared up after its last turn; try again in a moment." for up to 45 seconds, until about three minutes after a turn's end.

- [ ] **Step 2: `docs/sandboxes.md`, after its last section** (`## Agents that work in a folder`, whose sentences stay), new sections:
  - `## Choosing a sandbox`: what a sandbox adds to an isolation (the Settings help, quoted); the default in Settings and the container note; New agent's entries: beside the default's own, a tool once a check since the daemon last started found it ready, and "without a sandbox" when the default has one; a tool is checked only once it is the default or an agent runs in it, so a tool's first agent comes from choosing it as the default in Settings; the daemon keeps a check's answer only while it runs, so after it restarts a tool that is neither the default nor used by an open agent is not offered until it is the default again; an agent in a container takes no sandbox; a sandbox is chosen when the agent is made and kept for its life; the agent's mark.
  - `## Strands Box`: its machines (Apple silicon Macs with macOS 15 or later, and Linux), its install step as text, its policy (the three helps, quoted) and tools (`git`, `cargo`, `npm`); a boxed worktree agent's branch sits in a folder of its own (`agent/<hex8>/<name>`, `intent/<hex8>/<slug>`), so it can move its own branch and no other; "In Strands Box, git prints an error about `packed-refs.lock` after each commit or branch change; the change is made. A boxed agent cannot delete a branch or fetch."; Strands Box guards a worktree of a repository whose branches are files (not a reftable); `cargo` works in a box made after Rust was installed, and a toolchain installed later reaches only agents made after it; after a Claude Code update removes the version an agent was made with, its turns fail with box's error: make a new agent; closing removes its profile and SmithAgents keeps the records.
  - `## Secrets and sign-ins`: each way in the secrets list shows (the app's words); "held back" and its sentence; why the sign-in folder the daemon gives Claude Code (Sign-ins' Assign) cannot reach a sandbox: the sign-in must be a variable; the sign-ins each tool carries: `ANTHROPIC_API_KEY` for both, `CLAUDE_CODE_OAUTH_TOKEN` for Strands Box only, each "Not yet tried with a real key."; when both are in Secrets the key wins and the token is not given ("ANTHROPIC_API_KEY is given instead.", quoted); a route no sandbox tool can give (a `basic_auth` header, a name both tools set themselves) is refused when it is saved, with the daemon's sentence, and a route one tool gives and the other cannot is saved and said in the secrets list and in that tool's records; `ANTHROPIC_BASE_URL` and Claude Code's other sign-in variables do not reach a sandbox, nor does any other program's sign-in (agy's, Codex's), and the secrets list says so; the subscription pack adds the token to every request to `api.anthropic.com` from any program in the box; a `token` or `basic_auth` route is not given to Strands Box, `bearer` and a named header are; a plain route's value stays in box's run folder in the daemon's home until that turn's box is cleaned, right after its record, or at the daemon's next start, and closing the agent removes all of it; a key in Secrets reaches every Claude Code agent of the runtime.
  - `## The record of a turn`: the line above the chat and the sheet (Denied only); each tool's sentence of what it records and does not; the names held back and not placed; entries masked, a path under the home folder written `~/…`, at most 5,000 entries with the denied first; kept 90 days after the turn ends, also after the agent is closed; a refused or before-it-began sandboxed run holds nothing; its usage limit holds Claude Code as any run's does.
  - `## What Strands Box does not cover`: the agent's own file reads and edits are not recorded; its record is a plain file on this computer, not tamper-proof.
  - `## Real runs needed`: a real key through each tool (both sign-ins), a real host through an inject route, and "could not be checked" are not yet tried; each sentence that says so goes when its run is made.

- [ ] **Step 3: `docs/isolation.md`, under `## Sandboxes`, after its sentence:** one paragraph: a sandbox adds to a folder or worktree agent's isolation a limit on what its program can reach, its secrets kept out of its hands and a record of what it did; choose it in Settings or in New agent; then `See [sandboxes](sandboxes.md).`

- [ ] **Step 4: `docs/agent-programs.md`, right after `## Claude Code alone runs in a container` and its text:** a section `## Claude Code alone runs in a sandbox`: a sandbox runs Claude Code only; its sign-in must be a variable (`ANTHROPIC_API_KEY`, or for Strands Box `CLAUDE_CODE_OAUTH_TOKEN`); see [sandboxes](sandboxes.md).

- [ ] **Step 5: The checks.** `nice -n 10 cargo test -p smithagents-app --test vocabulary`; `nice -n 10 cargo test -p smithagents-server --features test-util --test vocabulary`; a read that every sentence quoted from the app is its constant's text; no decision, plan, task, branch or review item is named; no home path; fmt.

- [ ] **Step 6: Commit.**
  ```
  docs: sandboxes in the app, each tool's setup, secrets, records and close

  docs/sandboxes.md grows: setting each tool up, the branch's way back,
  the key and the routes, the record of a turn, closing, what Strands
  Box does not cover and the runs still needed. isolation.md points to
  it; agent-programs.md says Claude Code alone runs in a sandbox.
  ```
