# Working copies across repositories, plan 2: the app — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-15: a draft, not built.** Pre-flighted against `main` at `f6b56738` (plan 1, `docs/superpowers/plans/2026-12-14-working-copies-across-repositories.md`, and runtime markers merged, beside the agent programs branch), and revised for that pre-flight's rulings (fourth round: the wait while a set is made and New agent's line meanwhile, decision 383, A24; a META the intent names, decision 384, A10 and A11; and the smaller findings). Earlier rounds: the first (A3, A4 and A13 accepted, A10 changed), the second (A18 a key of its own, the compact strip's New agent enabled in A19), the third (decision 376's fourth copy state, `unreadable`, in Tasks 1, 2 and 11), and decision 375 with its addendum, which released the hold that decision 373 put on this plan: New agent makes an agent in one click with the runtime's defaults, and today's menu becomes the chooser behind its caret (Tasks 5 and 6). First written against `main` at `ce7d055f`. Task 1's first step checks that the base has what this plan consumes, and stops if it does not.

**Goal:** The app shows and edits what plan 1's daemon does with working copies, and New agent becomes one click (decision 375). New agent makes an agent at once with the runtime's defaults. Its caret opens today's menu as the chooser, whose last line says that new agents get a working copy of every repository. An intent's editor chooses the other repositories it works in. Files marks each working copy's folder, and Changed files draws one section per working copy. Settings and the close question say where the copies are, and the guides say all of it.

**Architecture:** Pure functions in the view models carry every rule, and the views draw what they answer:
- `agent_tools_vm.rs`: Files and Changed files.
- A new `working_copies_vm.rs`: the rule "new agents get a set", the texts, and the intent editor's list.
- `view_models.rs`, beside `new_agent_plan_with`: New agent's one click (which repository; when it is disabled, and why).

Changed files holds the daemon's `AgentChanges` answer as it comes (plan 1's interim fold goes). It draws today's list for an agent with no set, and one section per copy for an agent with one. `ChangesListing` then leaves the wire types; the generated contract is made again, and `PROTOCOL` does not change.

**Tech Stack:** Rust stable, edition 2021; the app's `gpui-kit` 0.11 (its `gpui-component` widgets, `gpui-kit-assets` Lucide icons), `tracing`; `tools/contractgen` for the three generated wire files. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-12-14-working-copies-across-repositories-design.md` (on `main` with plan 1): section 8.10 whole, and 8.2 (which repositories), 8.7 (when new agents get a set) and 8.12 with decision 366 (Files and Changed files follow the agent and browse its set) as 8.10 reads them. Read with it plan 1's Interfaces blocks (Tasks 2 and 3), its Decisions P2, P20, P25, P26 and P33, and `docs/isolation.md`'s section "Working copies of several repositories" as plan 1 wrote it. For New agent, decision 375 and its addendum (`.superpowers/roadmap/decisions.md`): it overtakes 8.10's "the flow does not change" and 8.2's "that choice still chooses the runtime, D37", and keeps decision 372 (no check mark in New agent's menu). Task 5 amends the design in both places, with the sentences of its Step 7.

## Global Constraints

- **Words.** A **Workspace** is the app's grouping of runtimes, never a "Space", and it never "runs" anywhere; a **runtime** is where a daemon runs and manages its agents (`cargo test -p smithagents-app --test vocabulary`). A **set** is a unit's working copies; a **working copy** (a "copy") is one git worktree of one repository in the agent's folder. The product is SmithAgents.
- **Texts.** Every sentence a person reads, a screen reader's included, is in the Texts table below, already in the app, or quoted from the daemon. Guides and comments name no decision, plan, task, branch or review item.
- **The repository is public:** no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs. Use the design's made-up names (`shop-web`, `shop-api`, `shop-meta`, and `shop-docs` where a fourth is needed); paths are `/path/to/...`.
- **The app's log holds counts and codes only** (agent ids allowed): never a path, a repository or copy name, a branch or a base, a file's path, or a sentence of the daemon's.
- **Tests never touch real programs or the screen.** No test runs a real `claude`, `agy`, `codex`, `gh`, `mise`, `work`, `workbrokr`, `docker`, `sbx` or `box`; a test daemon (none is needed here) passes `--claude-bin`, `--agy-bin` and `--codex-bin`. Git only in scratch repositories under a temporary folder, with `GIT_CONFIG_NOSYSTEM=1` and no global configuration. No test captures the screen, opens a native dialog, posts a notification or launches the app outside the harness: the app's tests are headless (`#[gpui_kit::test]`) and answer commands with the fakes in `crates/app/tests/common/`.
- **App views.** Every task that changes a view also runs `--test region_colors` and `--test text_scale`. A colour a view reads outside its region gets its `READS_OUTSIDE_REGIONS` row in `crates/app/tests/region_colors.rs` (this plan adds none: the Changed files and Files panels paint through `RowPaint`, the Intents pane through its `Paint`, Settings through its `Paint`, the agents pane's line under its header through its `Paint`, and New agent's menu through the `muted` its menus already read). Colour is never the only cue: each state is told by words, and a working copy's folder by its icon and its accessible description. A disabled control draws its text and icon in the region's muted tone (the kit's `Checkbox` draws its label in the global theme's colours: give it the tone with `.text_color(tone)` and its text as a `Label` child, with `accessibility_label`). Menu entries with a line under them use `menu_entry_with_line` (`views/input_form.rs`); menus in tests use `menu_entry` and `menu_open` from `crates/app/tests/common/steps.rs`. A test window this plan makes taller grows by a named room constant, as the Settings tests do.
- **No migration; the wire.** `smithagents_core::PROTOCOL` stays at plan 1's number (24, or what the coordinator set it to at plan 1's rebase). Task 3 removes `ChangesListing` from the wire types; it runs `cargo run -p contractgen -- generate`, commits the three generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`) and sees `cargo run -p contractgen -- check` exit 0. Never edit a generated file by hand, never merge one by hand (after a rebase, generate again), never run `node`.
- **Hard rules.** Never push, open a pull request, run `gh`, merge, force anything, amend, `git reset --hard` or run a bare `git stash`. One commit per task, message in the style of `git log`, with the session's co-author trailer. `unsafe_code` is forbidden. Agents never install system software and never run a global `rustup update`. A stand-in program is a guarded script warmed only through `smithagents_test_support::warm` (this plan writes none).
- **Lints.** New and changed code meets the six counted clippy lints: no `.unwrap()`/`.expect()` outside tests (a helper in a `tests/` file is not a test: it fails with `unwrap_or_else(|e| panic!("…: {e}"))`), `# Errors` on a public function returning a `Result`, no `cast_possible_wrap`, and no function over about 100 lines (split `ChangedFilesPanel::body`, `IntentsPane::detail_screen` and `create_screen`, and `AgentsPane`'s `render`, rather than grow them past it). `#[allow]` on one of the six does not help. The branch never raises the count.
- **The full check**, the last step before each commit: `bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, in the foreground with the longest timeout, judged by `cargo test exit 0` and the three other exits (clippy, fmt, themegen), never by pass counts. On `GATE BUSY` (exit 75) run the same command again.

## Texts

| Where | Text | Source |
|---|---|---|
| New agent's chooser (its caret's menu), its last line | `New agents get a working copy of every repository with source control on this runtime.` | Design 8.10; decision 375 (A5) |
| New agent cannot make an agent, not connected: in the expanded pane, its tooltip, its accessible description and the line under its header; in the compact strip, the notice its click shows | `Not connected to the daemon` (today's `NOT_CONNECTED_TEXT`) | Decision 375; A19 |
| New agent cannot make an agent, no repository: the same places; the expanded pane's line opens Settings → Source repositories, and so does the compact strip's click | `Add a source repository first` (today's `NEED_REPO_TEXT`) | Decision 375; A19 |
| New agent's caret, its accessible name | `Choose the program and repository for a new agent` (today `Choose the program for a new agent`) | A22 |
| New agent's create, while it makes working copies of two or more repositories: in the expanded pane, the line under its header; in the compact strip, its tooltip | `Making a working copy of each repository…` (U+2026; no count, since the daemon may leave some out) | Decision 383; A24 |
| The intent editor's list, its label | `Also works in` | Design 8.10 |
| Its META row, while the runtime's new agents get a set and the intent does not name it | `{name} (META, always included)`; otherwise META's row reads `{name}`, as the others do | Design 8.10; A10; decision 384 |
| The intent's detail, above the list | `In {name}` (the create screen's words for its repository) | A3 |
| Changed files, a copy's heading | `{name} · Against {base}` (U+00B7 between spaces); `{name}` alone for a copy with no base | Design 8.10; A6 |
| Under a copy's heading: no changes | `No changes yet.` (today's `NO_CHANGES`) | Design 8.10 |
| Under a copy's heading: read past its time | `Took too long to read. Press ↻ to try again.` | Design 8.10 |
| Under a copy's heading: its folder is gone | `This working copy is no longer on disk.` | Design 8.10 |
| Under a copy's heading: git could not read it | `This working copy could not be read.` | Design 8.10; decision 376 |
| Under a copy's heading: cut at the bound | `Only the first 1,000 changed files are shown.` (today's `CHANGES_CUT`) | Design 8.10 ("its own cut line") |
| Under a copy's heading: no source control | `This repository was added without source control.` (today's `NO_SOURCE_CONTROL`) | A6 |
| Files, a working copy's folder, its accessible description | `Working copy` | A8 |
| Settings, Source repositories, META's row | `Every agent's folder holds a working copy of it.` | Design 8.10 |
| The close question, an agent with a set | `Its chat tab closes and it leaves the list. Its working copies stay on disk.` | Design 8.10 |

The panel's title stays `Changed files` and `Changed files {count}` (`changed_files_title`), its count now the sum of the copies'.

## Review Focus

1. **A copy read past its time, gone, or unreadable, among copies that were read.** The others draw their files; the slow one says `Took too long to read. Press ↻ to try again.` under its own heading, the gone one `This working copy is no longer on disk.` and the one git could not read `This working copy could not be read.`; the title counts only the files drawn. Pinned in Task 2 (`an_agent_with_a_set_has_a_section_per_copy_in_the_set_s_order`, `an_unreadable_copy_says_so_beside_a_read_one`).
2. **The same path changed in two copies.** Clicking `src/lib.rs` in `shop-api` selects that row alone, not `shop-web`'s `src/lib.rs`. Pinned in Task 2 (`a_path_changed_in_two_copies_is_selected_in_one`).
3. **A tick on an intent whose stored list holds META, or a repository no longer on this runtime.** A META the intent names is an ordinary ticked row. The patch keeps META's id while it is ticked, drops only ids no row holds, and adds the ticked one at the end. Unticking META sends the list without it, after which its row is fixed again while new agents get a set. Nothing moves on screen until the daemon's copy arrives. While the runtime's new agents get no set, META's row is not fixed, and its tick adds or removes its id as any other row's does. Pinned in Tasks 8 and 9 (`a_tick_adds_at_the_end_or_takes_out_and_drops_only_ids_no_row_holds`, `a_tick_sends_the_list_with_that_repository_and_moves_on_the_daemon_s_copy`, `while_new_agents_get_no_set_meta_is_a_row_as_any_other`).
4. **A container default, a sandbox default, or defaults not loaded yet.** New agent's chooser line and Settings' META line are not shown, and META's row is not fixed, since a new agent gets no set then. A worktree entry chosen under a container default still waits as for a set. Pinned in Tasks 6, 7 and 9 (`gets_a_set_follows_the_isolation_and_the_sandbox_chosen_else_the_defaults`, `the_chooser_says_nothing_of_working_copies_when_new_agents_get_none`, `the_meta_line_shows_only_while_new_agents_get_working_copies`, `while_new_agents_get_no_set_meta_is_a_row_as_any_other`).
5. **A long name at the largest text, in the dock's width.** A copy's heading stays on one line inside the Changed files panel. A long META row wraps inside the Intents pane, and New agent's line wraps inside the agents pane. Pinned in Tasks 2, 5 and 9 (`text_scale`: `a_long_copy_heading_stays_in_its_panel_at_the_largest_text`, `new_agent_s_line_stays_in_the_agents_pane_at_the_largest_text`, `a_long_meta_row_stays_in_the_intents_pane_at_the_largest_text`).
6. **One click sends the repository alone, and makes the agent at once.** Take several repositories, a held default program, a container default and nothing chosen yet. New agent's click then creates in the oldest repository with source control. It sends no isolation, sandbox or program, and opens no menu. The chooser's first entry under each heading is that repository, and a choice there moves the next click to it; a repository that feedback or a new intent used does not. Pinned in Task 5 (`new_agent_makes_the_agent_at_once_with_the_runtime_s_defaults`, `new_agent_uses_the_repository_last_chosen_in_its_menu_on_this_runtime`, `new_agent_does_not_follow_feedback_or_a_new_intent_s_repository`, `without_a_last_used_one_new_agent_s_repository_comes_first`, `the_last_agent_repo_is_a_runtime_s_own_and_an_older_file_has_none`).
7. **New agent when it cannot make an agent.** Not connected, or no repository. In the expanded pane, New agent and its caret are disabled: the button's description and the line under the header say why, a click sends nothing, and the button comes back with the connection. In the compact strip, New agent stays enabled and its click says why with today's notification, and the caret is disabled. The focus never lands on a disabled button. Pinned in Task 5 (`without_a_repository_new_agent_is_disabled_and_its_line_opens_source_repositories`, `new_agent_follows_the_connection`, `in_the_compact_strip_new_agent_stays_enabled_and_its_click_says_why`, `when_new_agent_is_disabled_the_focus_falls_to_the_pane`).
8. **A create that makes a set of two or more copies.** It waits by the set's size: 1,260 s for two copies, the client's 30 minutes for three or more, and 660 s for one, as today. That holds in all three places that start a chat agent. While New agent's create makes such a set, the line under the expanded pane's header (the compact strip's tooltip) says `Making a working copy of each repository…`, and the answer takes it away. A container or sandbox create says nothing of copies. Pinned in Tasks 5 and 6 (`while_new_agent_makes_working_copies_its_line_says_so`, `a_worktree_agent_waits_as_long_as_a_container`, `start_waits_as_a_create_does`, `a_start_waits_for_each_working_copy_up_to_the_client_s_bound`, `new_agent_waits_for_each_working_copy`).

No waiting sentence is built here. A later `Holds` passes the card's warnings (decision 381).

## Decisions made while planning

- **A1. The scope is plan 1's eight items, none moved, and New agent's one click (decision 375).**
  - The eight items:
    1. the sentence, now the chooser's last line: Task 6;
    2. `Also works in`: Tasks 8, 9 and 10, on the intent's detail and on the create screen (both, since the design sends the list "on create and patch");
    3. Files: Task 4;
    4. Changed files: Tasks 1 and 2, and `ChangesListing` off the wire: Task 3;
    5. Settings' META line: Task 7;
    6. the close question: Task 7;
    7. the log: inside Tasks 2, 9 and 10 (Task 2's log test is extended);
    8. the guides: Task 11.
  - Decision 375's New agent and its addendum: Task 5, with its own guides, the new app-state key and the design's amendment.
  - Decision 366's app part for worktree agents is items 3 and 4: the panels already follow the selected agent, and the daemon's Files root lists the copies since plan 1. Its container and Strands Box part comes with the guard in later projects, and `folder_is_readable` is unchanged here.
  - *If wrong:* the create screen's list (Task 10) can be left out with no other task changed.
- **A2. `ChangesListing` leaves the wire; `PROTOCOL` does not change.** No route has answered it since plan 1 (`GET /v1/agents/{id}/changes` answers `AgentChanges`), so peers read each other as before. The type stays in core, where the daemon's reader builds one folder's changes into it, and loses only its `schemars::JsonSchema` derive: no route's code names it (contractgen's `ROUTE_CODE`), and only the daemon's reader and the app use it. The derive goes so that no schema nobody reads is kept, and Task 3's test pins that it is no longer a core schema type. Two doc strings of `CopyChanges` that name it are reworded, so the wire names no type that is off it. The generated contract changes: `wire-schema.json` loses the `ChangesListing` definition, so `WIRE_SCHEMA_HASH` changes, and `wire.ts` and `wire_golden.json`, which carry the hash, change with it. An app and a daemon built from either side of Task 3 at the same version refuse each other at `ensure` (`VersionMismatch`, naming both schema hashes), as after any schema change; builds released together are unaffected. *If wrong:* nothing a person sees; one regenerated commit.
- **A3. The detail screen gains `In {name}` above `Also works in`.** The design puts the list "under `Repository`"; the create screen has that line (`In {name}`, `repo_line`), the detail has none. The detail draws the create screen's words, muted, only while it draws the list, so a runtime with one repository with source control sees no change. *If wrong:* one label removed. **Accepted by the coordinator.**
- **A4. One rule for "new agents get a set".** `working_copies_vm::gets_a_set` is plan 1's P25 rule, moved out of `create_wait_placed`, so that the wait, the chooser's sentence, Settings' META line and META's fixed row cannot disagree. A new agent gets a set when all of these hold:
  - the repository has source control;
  - the isolation is a worktree: the one chosen, else the loaded default, a stored `folder` read as `worktree` (as the daemon's `new_agent_isolation` reads it);
  - there is no sandbox: the one chosen, else the loaded default;
  - defaults are loaded.

  The sentence, the META line and META's fixed row use `new_agents_get_a_set(defaults)` (nothing chosen); the wait and New agent's line while a set is made (A24) use `gets_a_set` of what the create sends. Container, Strands Box and Docker Sandboxes defaults show none of them today, since such agents get no set yet. *If wrong:* they are not shown where they would be true. **Accepted by the coordinator.** `gets_a_set` is plan 1's `in_a_set` (P25) moved with no change to its body: a hand-stored `folder` default already waits as long as a worktree's on `main`. Plan 1's own text is not changed.
- **A5. The sentence is the chooser's last line** (re-ruled with decision 375). It is the last item of New agent's chooser (`program_menu`), after a separator, disabled, drawn in the menu's `muted`, and it wraps. It shows when `new_agents_get_a_set` and a repository of the runtime has source control, whatever the menu's shape: program items alone, or program headings over the repository entries. It is drawn once, not under each heading. The chooser opens only while its caret is enabled (A19, A20). *If wrong:* one item moved.
- **A6. A Changed files section, exactly.** For an agent with `has_set` (a set of one copy too): in the answer's order, a heading `{name} · Against {base}` (`{name}` alone when `base` is none), then one line or the copy's rows: `Took too long to read. Press ↻ to try again.` (`timed_out`), `This working copy is no longer on disk.` (`gone`), `This working copy could not be read.` (`unreadable`: its place is there, but git could not read it as a working copy, decision 376), `This repository was added without source control.` (`git: false`, which a set's copy never has today), `No changes yet.` (no files), else its rows and, when cut, `Only the first 1,000 changed files are shown.`. An answer with no copies draws `No changes yet.` alone. The title's count is the sum of the files of the copies read (none read, or none changed: `Changed files` alone). A read that fails as a whole (no connection, a refusal, a git error) draws today's `Could not read the agent's files. Press ↻ to try again.`.
- **A7. An agent with no set draws as today.** Its one copy's `Against {base}` line, rows and cut line, with no heading; its copy `timed_out`, `gone` or `unreadable` draws today's `Could not read the agent's files. Press ↻ to try again.` (as plan 1's fold made it; the fold answered `unreadable` with 500 `git_error`), and `git: false` today's `This repository was added without source control.`. The existing Changed files tests pass one-copy answers and are otherwise untouched: they pin it.
- **A8. Files marks a working copy's folder** by `IconName::FolderGit2` (open or closed) and the accessible description `Working copy`, for a folder at the root whose name is one of the agent's `working_copies` names, for an agent with `has_set` only. Names in a set are unique (plan 1's `copy_names`), so the name is the key.
- **A9. Rows, ids and selection across copies.** Row ids run across the whole panel, `("changed-files-row", n)` as today, so an agent with no set keeps its ids. A copy's heading is `("changed-files-copy", i)` (`Role::Heading`, its text as `aria_label`) and its one line `("changed-files-copy-note", i)`. The selection is `(copy name, path, status)`, so a path changed in two copies is selected in one.
- **A10. The intent editor's list** (META's row changed by the coordinator's rulings, and by decision 384). Rows: each repository of the shown runtime with source control other than the intent's own, in the runtime's order, labelled by `repo_title`, ticked when `more_repo_ids` names it.
  - **META's row, while new agents get a set and the intent does not name it.** META is `effective_meta_repo` of the loaded feedback settings. Its row is ticked, disabled and labelled `{name} (META, always included)` only while the runtime's new agents get a set (`new_agents_get_a_set` of the loaded defaults, A4), the condition of the chooser's sentence and Settings' META line, and while the intent does not name META.
  - **A META the intent names** (named through the API, or ticked under a container default) is an ordinary ticked row labelled `{name}` (decision 384). Unticking it un-names it, after which its row is fixed again while new agents get a set: the planner adds META to every intent, left out rather than refused when it cannot be used (decision 379's addendum). Why: a named META is held to the strict rule and refuses a start when it cannot be used, and a fixed row would leave no way to un-name it, not even when META is the only other repository.
  - **Otherwise, a row as any other.** While new agents get no set, META's row reads `{name}`, is ticked when the intent names it, and its tick adds or removes its id.
  - **The label is the design's** (8.10). `always included` holds for every start where META can be used. META is left out of a set when its folder is gone, its row cannot be read, its default branch names no commit, or an agent in a sandbox holds it (`docs/isolation.md`, "Left out, or refused"), and the guide says so (Task 11: "when it can be used").
  - **Decision 374 R2** ("the editor sends no META row") holds for the fixed row; under a container or sandbox default META's row is a row like any other, and ticking it sends META's id, which plan 1's P19 allows (accepted by the coordinator).
  - **Why it is listed, not left out.** The design's list is "the intent's runtime's other repositories with source control", META among them: 8.10 makes META's row special only by its being always included. The daemon accepts META's id in the list (plan 1's P19: META may be named and is in the set once). Left out, META would hide from a list that names it in every other case, and a stored META id would be dropped at the next tick, since A11 keeps only the ids a row holds.

  Shown whenever the shown runtime holds the intent's repository and there is a row, whatever that repository is (the design gives no condition; a plain primary's agent is told the names, plan 1's P15); an intent whose repository the runtime does not hold shows no list and no `In {name}`, so the detail of such an intent (the tests' fixed `INTENT_REPO` among them) draws as today. Before the feedback settings load, META is the runtime's only repository with source control, if any, as everywhere in the app. *If wrong:* the row still says "always included" where an intent's own start makes no set (a plain primary), until such starts make sets. And if META should leave the list under a no-set default, that is one condition in `also_works_in_rows_for`, and a stored META id is then dropped at the next tick.
- **A11. What a tick sends.** On the detail: `Patch { more_repo_ids: Some(list), ..Default::default() }` through `update_intent`, where `list` is the stored `more_repo_ids` in its order, without the ids no row holds (a repository no longer on this runtime or no longer with source control, which the daemon refuses in a list; decision 374 R1 finds no way to reach either today, since no route removes a repository and source control cannot be turned off while an unresolved intent names it, so this is a guard), with the ticked one added at the end or taken out. META's id is kept while the intent names it, and its row is then an ordinary ticked row whose tick takes the id out (decision 384). A fixed row (META while new agents get a set and the intent does not name it) sends nothing on a tick, so a fixed META is never added (decision 374 R2: "the editor sends no META row"). While new agents get no set (A10), META's tick adds or removes its id as any row's does; the daemon accepts it (P19). The box moves only when the daemon's copy reaches the model, as the title and kind do; one command at a time (`Busy::Repos`); editable while `header_editable(intent)`, the title's and kind's rule, which is the daemon's own: `update_now` (`crates/server/src/intents/lifecycle.rs`) takes a patch of a draft not being polished or of a complete intent and refuses any other with `invalid_state`. A complete intent is one "between starts"; a queued or sent one cannot be patched, so its boxes are drawn disabled. On the create screen the ticks are the pane's own until the create; a repository picked as the primary leaves them (plan 1's P20 on the daemon's side). *If wrong:* a stale id is dropped by a tick, which is what the daemon's refusal asks for.
- **A12. No limit in the app.** Past 30 ticked repositories the daemon refuses with its own sentence (`invalid_repositories`, plan 1's Texts), which the pane's error line shows (`intent_error_text` shows the daemon's message for a code it has no sentence of). *If wrong:* a person learns the limit only at the 31st tick.
- **A13. Settings' META line** is drawn under the META tag while `new_agents_get_a_set` (A4), since under a container or sandbox default it would be false today. Its text is the design's (8.10), kept though a set leaves META out when it cannot be used; the guide says when (A10, Task 11). The close question's `has_set` arm applies to an agent with no sandbox that is not in a container (the only agents with a set today). **Accepted by the coordinator:** the chooser's sentence, the META line and META's fixed row (A10) show only while the runtime's new agents get a set.
- **A15. Which plan 1 code was read.** Plan 1 is merged into `main` (`755ffedc`), and the pre-flight read every plan 1 name this plan consumes on `main` at `f6b56738`, where the built code holds:
  - the wire of plan 1's Task 2: `AgentCopy`, `Agent.working_copies`, `Agent.has_set`, `MAX_SET_COPIES`, `CopyState`, `CopyChanges`, `AgentChanges`, `Client::agent_changes`, and the app's interim `fold_changes` (`crates/app/src/link/agent_tools.rs`);
  - plan 1's Task 3: `Intent.more_repo_ids: Vec<RepoId>`, `CreateIntentRequest.more_repo_ids: Vec<RepoId>`, `Patch.more_repo_ids: Option<Vec<RepoId>>` (replaced whole), `MAX_MORE_REPOS = 30` and the code `invalid_repositories`, as this plan names them;
  - decision 376's fourth `CopyState`, `Unreadable` (wire `unreadable`, `PROTOCOL` unchanged, `crates/core/src/agent_files.rs`), and the fold's mapping of it to 500 `git_error` with `This working copy could not be read.`;
  - plan 1's P25 rule, `in_a_set` (`crates/app/src/view_models.rs`), which `create_wait_placed` calls with the container check, and which Task 6 moves as `gets_a_set` (A4).

  Task 1's first step checks each of them again on the base the build starts from.
- **A14. Files shared with the other branches.**
  - **With `feat/agent-programs-in-the-app`** (merged into `main` at `c32f75a3`, so on this plan's base): its New agent menu is what Task 5 makes the chooser, and Task 6 adds that menu's last line. Its files here: `crates/app/src/views/agents/new_agent.rs` (`program_menu` gains the line; `picker_menu` goes), `crates/app/src/views/agents/mod.rs`, `crates/app/src/programs_vm.rs` (one constant's text), `crates/app/src/view_models.rs`, `crates/app/src/views/intents/mod.rs`, `crates/app/tests/agents_pane.rs`, `crates/app/tests/view_models.rs`, `crates/app/tests/meta_repo.rs` (its window's room comment), `docs/agent-programs.md`.
  - **With plan 1:** `crates/app/src/link/agent_tools.rs` (its interim fold goes), `crates/app/tests/common/agent_tools.rs`, `crates/app/tests/agent_tools.rs`, `crates/app/tests/agent_tools_log.rs`, `crates/app/src/view_models.rs` and `crates/app/tests/view_models.rs` (`create_wait_placed`), `crates/core/src/agent_files.rs`, `tools/contractgen/src/lib.rs`, the three generated files, `docs/isolation.md`, `docs/plugins.md`, `docs/workspaces.md` (plan 1: what the remote home holds; Task 5: "app-state.json"), and the design, which plan 1 brings to `main` and Task 5 and Task 11 amend.
  - **With runtime markers** (merged at `31bf1fe7`; it added `new`'s `meta` observe):
    - Its side: `crates/app/src/view_models.rs` (`DotFill` and the rows' view models); `crates/app/src/programs_vm.rs` (a program's warning, around the constant whose text Task 5 changes); `crates/app/src/views/agents/mod.rs` (the rows, the status dot moved to `views/status_dot.rs`, the imports, and in `new` the `services.meta` observe that draws the dots in the shown runtime's shape); `crates/app/src/views/intents/list.rs`; `crates/app/tests/agents_pane.rs` (the rows' and dots' tests, the imports); `crates/app/tests/view_models.rs`; and files this plan does not touch.
    - This plan's side: Task 5 changes `mod.rs`' New agent constants, `new`, `keep_focus_in_the_list`, `new_agent_buttons` and `Render`'s header, and `agents_pane.rs`' New agent tests. Of these, runtime markers touched only `new`, whose `meta` observe Task 5 keeps beside its new `connection` observe. Neither touches `new_agent.rs`, `app_state.rs`, `shell_state/` or their tests.
    - Both sides change the same files in other functions; the pre-flight read the merged files at `f6b56738`.
- **A16. New agent is a split button: its label makes the agent, its caret chooses** (decision 375).
  - **The label.** Its click sends `create_agent(repo, None, None, None)`: no isolation, sandbox or program, so the runtime's defaults apply. The app sends no model or effort on a create, as today.
  - **The runtime is the shown one.** The app shows, and is connected to, exactly one runtime at a time (`AppRoot::shown_runtime`, `crates/app/src/app_root.rs`), and the Runtime selector changes it. One click makes the agent on that runtime, and "the runtime" everywhere in this plan is that one (decision 375's addendum). The pre-flight found it so on `main` at `f6b56738`, with runtime markers merged: `AppRoot::shown_runtime` answers one `RuntimeId`, "the runtime of the open Workspace the shell shows, and is connected to", and runtime markers changed no window this plan relies on. Task 1's first step checks that `AppRoot::shown_runtime` is still there.
  - **The caret.** It is today's program menu button (`NEW_AGENT_PROGRAM_ID`). Its menu, today's `program_menu` with its entries unchanged, is the chooser: program headings over the repository entries (the isolation and sandbox entries among them) where there is a choice, program items alone where there is none.
  - **Why not the kit's `DropdownButton`.** The pair already is a split button on `main` (the label, then the caret, `gap_0p5`; stacked when compact), and the tests know its two ids. The kit's `DropdownButton` would bring its own ids and its own menu, past the app's `overlay::dropdown_menu`.
  - **The plain picker goes.** `picker_menu`, its `New agent in` heading and `repo_choice_id` go, and with them the one check mark decision 372 left to it: no entry of New agent's menu is checked now.
  - *If wrong:* the label opens the chooser again where there is a choice.
- **A17. Which repository one click uses.** `new_agent_repo` gives, in order:
  1. the one last chosen in New agent's menu on that runtime, while it is still there (A18);
  2. else the oldest with source control;
  3. else the oldest.

  "Oldest" is by `created_at`: the daemon lists repositories `ORDER BY created_at, id` and the app keeps that order, so on a tie the earlier listed wins. Decision 375's "the runtime's first repository" is read so, in the order repositories were added, as the design orders a set. Case 3, a runtime whose repositories are all plain folders, is not "no repository": one click makes the agent in the oldest folder, which the runtime's default isolation places as usual, and the button is disabled only with no repository at all (ruled in decision 375's addendum).

  The chooser follows: its first entry under each heading is `new_agent_repo`'s, and the rest stay newest first as today. So the chooser and the label never disagree (accepted by the coordinator). Until now the newest came first when nothing had been used yet; three view-model tests and one pane test change with it. *If wrong:* `new_agent_plan_with` keeps the newest first, and the chooser's first entry differs from what the label makes until a repository is chosen.
- **A18. "Last used on that runtime" is a key of its own, `last_agent_repo_id`** (the coordinator's ruling, which took this decision's first *If wrong*).
  - **Why not `last_repo_id`.** Feedback writes `last_repo_id` with the repository the daemon names (`views/feedback/submit.rs`), and feedback goes to the META repository by default (`chosen_repo`), so after a submission the shared key would send the next click into META.
  - **Where it lives.** `AppState.last_agent_repo_id`, saved as `AppStateKey::LastAgentRepoId`, one of `is_the_runtimes`: at the top of the Workspace's `app-state.json` for the runtime whose id is the Workspace's, and in `runtimes.<runtime id>.last_agent_repo_id` for every other (`AppStateStore::for_runtime`). Only `save_key` writes it, as `tab_layout` and `agent_order`: `save` keeps writing the four keys an older app knows, so an older file saved whole is written as before.
  - **Its one writer** is an entry chosen in New agent's menu (`pick_repo`), which keeps writing `last_repo_id` too. That key and its three writers (`pick_repo`, a new intent's repository, feedback's) stay as they are for what reads them today: the New intent screen's default repository, feedback's, and a record's. One click and the chooser's order read `last_agent_repo_id`; one click never writes it.
  - **An older file** has no `last_agent_repo_id`, and `last_repo_id` is not copied into it, since it may be feedback's META: one click starts from the oldest repository with source control until a repository is chosen in the menu.
  - *If wrong:* one click reads `last_repo_id` again, and follows feedback into META.
- **A19. When New agent cannot make an agent, and how it says why** (its compact strip changed by the coordinator's ruling).
  - **When, in order.** The shell's connection is not `Connected` (`Not connected to the daemon`, today's `NOT_CONNECTED_TEXT`). Else, the runtime has no repository (`Add a source repository first`, today's `NEED_REPO_TEXT`). `NewAgentClick::why_not` gives the sentence, and `button_disabled(compact)` whether the button is drawn disabled.
  - **The connection alone.** It is read from `ConnectionState::connection` only: a shell of the product reads `Connected` only once its link has connected. A shell whose model says `Connected` with no link exists only in tests, and its click still ends in today's notice, through `start_create` (`an_offline_shell_says_it_is_not_connected` pins it, unchanged). The pane now observes `services.connection` (it subscribed only to `Dropped`), so the button follows the connection; `ConnectionChanged` notifies that entity's observers.
  - **The expanded pane disables the label.** Its tooltip is the sentence, which the kit also gives as the accessible description. The kit attaches a tooltip whatever `disabled` is (read in 0.11.0: `Button::render` adds its managed tooltip in every case, and a disabled base button stops only the mouse-down and the click, not the hover); the tests read it as the description. A line under the header (`NEW_AGENT_NOTE_ID`, muted, `text_xs`, wrapping) says it too, and moves the list down by its height while it shows.
  - **The line without a repository** is a button that opens Settings → Source repositories with the path field focused, where New agent's click went until now, and it pushes no notification: the line is the hint.
  - **The compact strip keeps New agent enabled.** Its tooltip stays `New agent` (but for `Making a working copy of each repository…` while its create makes a set of two or more copies, A24), and its click says why. While not connected, it shows `notify_unreachable("Could not create the agent", NOT_CONNECTED_TEXT)`, the notice `start_create` gives without a link. That is now decided by the connection's state, so no create is sent while connecting (on `main` such a click, with a link present, sent one, which could only fail later; accepted by the coordinator). Without a repository, it opens Settings → Source repositories with the `NEED_REPO_TEXT` notification, as on `main`. Why: a disabled button's only cue there would be its tooltip, which no test can see (a managed tooltip paints no text the harness records), and a look at it would need a launched app with New agent disabled, which the launch rules do not give. Tests pin both modes.
  - **Tones.** The disabled label and its icon draw in the region's muted tone, since the kit draws a caller's colours over its disabled style. While a create runs, they keep today's look.
  - **The caret** is disabled in both modes while one click cannot make an agent, since nothing could be made; in the compact strip the label beside it says why when clicked.
  - **A held program never disables it.** Neither does a default program that cannot run (decision 375). The daemon makes the agent, or refuses with its sentence in the notice "Could not create the agent", as today. A repository that cannot be used is refused 409 `repository_unusable` with a sentence that names it (`shop-web cannot be used: its folder is gone.`, decision 382), shown as it comes in that notice; Task 5 pins it (`one_click_shows_the_daemon_s_sentence_for_a_repository_it_cannot_use`).
  - *If wrong:* the line moves or goes; the expanded tooltip stays. The compact strip can be disabled as the expanded pane is, once a test or a look can see its tooltip.
- **A20. Choosing waits for the programs status, as today.** The caret stays disabled while the programs status is not read (`program_choices` is empty then). Until it is read, no repository, isolation or sandbox can be chosen; the label works meanwhile. The status is read at each connection, so this lasts the connection's first moment. Once it is read with no program that can run agents, the chooser lists each program as one disabled item with its status line, as today, so nothing can be chosen there either; the label still sends, and the daemon refuses with its sentence. *If wrong:* while the status is unknown, the chooser lists the repository entries alone, sent with no program.
- **A21. The focus when the last agent leaves the list.** While the button is enabled (always in the compact strip), the focus goes to New agent, as today. While it is disabled (the expanded pane, when one click cannot make an agent), it goes to the pane's root, which keeps the pane's keys: a disabled kit button takes no keyboard focus (the kit's own test), and the pane does not rely on what a handle's focus does to one. `when_the_focused_agent_goes_the_focus_moves_to_a_neighbour_then_to_new_agent` gains a repository, so New agent is enabled, as the test means.
- **A22. The caret's accessible name** becomes `Choose the program and repository for a new agent`, since it is now the only place to choose a repository, an isolation or a sandbox. *If wrong:* one constant back.
- **A23. Parked, not in this plan** (decision 375): choosing the model, choosing fewer repositories, and adding a repository to a live agent. So is decision 373's daemon side (a create with chosen repositories, an addition to a live set). Nothing in the daemon or the wire changes for New agent. Also parked, each needing a change in the daemon:
  - **Stopping a create** (decision 383): no route stops one, so a create that makes a set is waited for (A24). The record pane's and the call sheet's Start keep their spinner only while it runs, with no line of their own.
  - **Which repositories a set left out** (decision 383): the agent's answer has no left-out list (`Agent.working_copies` holds the live copies), and the brief counts only those past 32. Files and Changed files show the set as made, and the guide's "Left out, or refused" says when a repository is left out.
  - **Which `CLAUDE.md` or `AGENTS.md` an agent program loads by itself** when it runs in `worktree/`: the recordings R-M1 and R-M2, which need the owner's word for a real run. The brief tells the agent to read a repository's instructions before changing it, as plan 1 does.
- **A24. The wait while a set is made, and what New agent says meanwhile** (decision 383).
  - **The wait follows the set's size.** The daemon makes a set's copies one after another (`make_and_save`), allows each checkout 600 s (`CHECKOUT_TIMEOUT`, `crates/server/src/git/exec.rs`), and makes at most 32 (`MAX_SET_COPIES`); no event reports a copy made. A create that makes a set (`gets_a_set`, A4) waits `max(command_timeout, min(copies × SET_COPY_TIMEOUT + 60 s, LONG_OP_TOTAL_TIMEOUT))`:
    - `copies` is `new_set_copies` of the shown runtime's repositories: those with source control, at least 1 and at most `MAX_SET_COPIES`;
    - `SET_COPY_TIMEOUT` is a new app constant of 600 s, whose doc names the daemon's `CHECKOUT_TIMEOUT` as what it mirrors;
    - `LONG_OP_TOTAL_TIMEOUT` is the client's 30 minutes (`crates/client/src/api/mod.rs`), which cut every create anyway.

    One copy waits 660 s, `CONTAINER_COMMAND_TIMEOUT`, as plan 1's wait does; two copies 1,260 s; three or more the client's 30 minutes, so the cap at 32 shows only in `new_set_copies`. The container and Docker Sandboxes waits do not change.
  - **All three places that start a chat agent pass the count** (Task 6): New agent (`start_create`), the record pane's start from a branch (`RecordPanel::start_agent`), and an operation's chat (`start_wait`, from the call sheet). `create_wait`, which only the tests call, passes 1.
  - **What New agent says.** While its create runs and makes a set of two or more copies, the line under the expanded pane's header (`NEW_AGENT_NOTE_ID`'s place, free during a create) reads `Making a working copy of each repository…`. It gives no count, since the daemon may leave some out. In the compact strip, New agent's tooltip says the same. New agent stays disabled while its create runs, as today: accepted, since a hung checkout is rare and bounded, and the line says what is happening.
  - **Read so in this revision:** the ruling names the count alone ("the shown runtime has two or more repositories with source control"), but a create under a container or sandbox default, or for a container entry chosen in the chooser, makes no set, and the line would be false there. So the line also needs `gets_a_set` of what the create sends (its isolation, sandbox and repository, with the loaded defaults), read once at `start_create`, the condition the wait itself uses. *If wrong:* the count alone decides, which is one condition removed.

## File Structure

- Create `crates/app/src/working_copies_vm.rs`: `gets_a_set`, `new_agents_get_a_set`, the texts `NEW_AGENTS_GET_A_SET`, `META_HOLDS_A_COPY`, `ALSO_WORKS_IN`, and the intent editor's list (`AlsoWorksInRow`, `also_works_in_rows`, `still_chosen`, `with_toggled`, `meta_row_label`). Its tests: `crates/app/tests/working_copies_vm.rs`.
- Modify `crates/app/src/agent_tools_vm.rs`: Changed files' sections (`COPY_TIMED_OUT`, `COPY_GONE`, `copy_heading`, `copy_note`, `ChangesView`, `changes_view`, `changes_count`) and Files' copies (`COPY_FOLDER`, `copy_folder_names`, `is_copy_folder`).
- Modify `crates/app/src/link/agent_tools.rs`, `crates/app/src/views/agent_tools/{mod.rs, changed_files.rs, files.rs}`.
- Modify `crates/app/src/app_state.rs` and `crates/app/src/shell_state/{domains.rs, facade.rs}` (`last_agent_repo_id`).
- Modify `crates/app/src/view_models.rs` (`new_agent_repo`, `NewAgentClick`, `new_agent_click`, `new_set_copies`, `MAKING_COPIES_TEXT`, `new_agent_plan_with`'s first entry; `SET_COPY_TIMEOUT`, `create_wait_placed`, `create_wait`; `CLOSE_SET_TEXT`, `close_description`), `crates/app/src/programs_vm.rs` (`NEW_AGENT_PROGRAM_LABEL`), `crates/app/src/views/agents/{mod.rs, new_agent.rs}`, `crates/app/src/views/settings/{mod.rs, repositories.rs}`.
- Modify `crates/app/src/call_vm.rs` (`start_wait` gains `copies`), `crates/app/src/views/call_sheet.rs` and `crates/app/src/views/record_pane/actions.rs` (each passes the count, Task 6).
- Create `crates/app/src/views/intents/repos.rs`: the list's drawing, shared by the detail and the create screen. Modify `crates/app/src/views/intents/{mod.rs, detail.rs, create.rs}`.
- Modify `crates/core/src/agent_files.rs`, `tools/contractgen/src/lib.rs`, the three generated files.
- Modify `docs/agent-programs.md`, `docs/sandboxes.md`, `docs/workspaces.md` (Task 5), `docs/isolation.md` (Tasks 5 and 11; Task 11 adds the anchors `working-copies-in-the-app` and `left-out-or-refused`), `docs/plugins.md`, and the design `docs/superpowers/specs/2026-12-14-working-copies-across-repositories-design.md` (8.2 and 8.10's New agent in Task 5; 8.10's META row, its `unreadable` copy and New agent's line while a set is made in Task 11).
- Tests beyond each task's own file: `crates/app/tests/app_state.rs` and `crates/app/tests/app_state_log.rs` (Task 5: the new key), `crates/app/tests/app_root.rs` and `crates/app/tests/settings_pane.rs` (Task 5: each clicked the expanded New agent with no repository), `crates/app/tests/call_vm.rs` and `crates/app/tests/record_pane.rs` (Task 6: the wait by the set's size).

---

### Task 1: Changed files per copy, the view model

**Files:**
- Modify: `crates/app/src/agent_tools_vm.rs`
- Test: `crates/app/tests/agent_tools_vm.rs`

**Interfaces:**
- Consumes: plan 1's `smithagents_core::agent_files::{AgentChanges, CopyChanges, CopyState, ChangedFile}`, `CopyState` with decision 376's `Unreadable`; today's `NO_CHANGES`, `NO_SOURCE_CONTROL`, `READ_FAILED`, `changed_files_title`.
- Produces:

```rust
// crates/app/src/agent_tools_vm.rs
/// Under a copy's heading: its read ran past its time.
pub const COPY_TIMED_OUT: &str = "Took too long to read. Press ↻ to try again.";
/// Under a copy's heading: its folder is not there.
pub const COPY_GONE: &str = "This working copy is no longer on disk.";
/// Under a copy's heading: its place is there, but git could not read it as a working copy.
pub const COPY_UNREADABLE: &str = "This working copy could not be read.";
/// A copy's heading: `{name} · Against {base}`, or `{name}` with no base.
pub fn copy_heading(name: &str, base: Option<&str>) -> String;
/// The one line a copy's section draws in place of its rows; `None` for a copy read with files.
pub fn copy_note(copy: &CopyChanges) -> Option<&'static str>;
/// What Changed files draws of an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangesView<'a> {
    /// One line alone.
    Line(&'static str),
    /// An agent with no set: today's list, of its one copy.
    One(&'a CopyChanges),
    /// An agent with a set: a section per copy, in the answer's order.
    Sections(&'a [CopyChanges]),
}
pub fn changes_view(answer: &AgentChanges, has_set: bool) -> ChangesView<'_>;
/// The title's count: the files of every copy read, summed.
pub fn changes_count(answer: &AgentChanges) -> usize;
```

- [ ] **Step 1: Check the base.** From the worktree's root, three commands (a pathspec applies to every `-e` of its command):
  - `git grep -n -e 'pub struct AgentChanges' -e 'pub has_set' -e 'pub fn fold_changes' -e 'pub more_repo_ids' -e 'pub fn create_wait_placed' -e 'fn in_a_set' -e 'fn menu_entry_with_line' -e 'pub enum RuntimeShape' -e 'pub fn shown_runtime(&self) -> &RuntimeId' -e 'pub const MAX_SET_COPIES' -e 'pub const LONG_OP_TOTAL_TIMEOUT' -- crates`;
  - `git grep -n -e 'Unreadable' -- crates/core/src/agent_files.rs`;
  - `git grep -n -e 'fn program_menu' -- crates/app/src/views/agents/new_agent.rs`.

  Expected: each found (`Unreadable` in `CopyState`, decision 376; `more_repo_ids` in `Intent`, `CreateIntentRequest` and `Patch`; `in_a_set`, plan 1's P25 rule, in `crates/app/src/view_models.rs`; `RuntimeShape`, runtime markers', in `crates/app/src/workspaces.rs`; `AppRoot::shown_runtime` in `crates/app/src/app_root.rs`, still one runtime shown at a time, as A16 reads it; `MAX_SET_COPIES` in `crates/core/src/agent.rs`; `LONG_OP_TOTAL_TIMEOUT` in `crates/client/src/api/mod.rs`). If one is missing, stop and tell the coordinator: this plan is built on a `main` that holds plan 1, the agent programs branch and runtime markers.

- [ ] **Step 2: Write the failing tests** in `crates/app/tests/agent_tools_vm.rs`, with a helper `copy(name: &str, state: CopyState, files: Vec<ChangedFile>) -> CopyChanges` (`repo_id: RepoId::new()`, `git: true`, `base: Some("main")`, `truncated: false`) and `file(path: &str) -> ChangedFile` (modified, counts `(1, 0)`):

```rust
#[test]
fn a_copy_s_heading_names_it_and_its_base() {
    assert_eq!(copy_heading("shop-web", Some("main")), "shop-web \u{b7} Against main");
    assert_eq!(copy_heading("shop-web", None), "shop-web");
}

#[test]
fn a_copy_says_why_it_draws_no_rows() {
    assert_eq!(copy_note(&copy("shop-web", CopyState::TimedOut, vec![])), Some(COPY_TIMED_OUT));
    assert_eq!(copy_note(&copy("shop-web", CopyState::Gone, vec![])), Some(COPY_GONE));
    assert_eq!(copy_note(&copy("shop-web", CopyState::Unreadable, vec![])), Some(COPY_UNREADABLE));
    let plain = CopyChanges { git: false, base: None, ..copy("notes", CopyState::Read, vec![]) };
    assert_eq!(copy_note(&plain), Some(NO_SOURCE_CONTROL));
    assert_eq!(copy_note(&copy("shop-api", CopyState::Read, vec![])), Some(NO_CHANGES));
    assert_eq!(copy_note(&copy("shop-api", CopyState::Read, vec![file("a.rs")])), None);
    assert_eq!(COPY_TIMED_OUT, "Took too long to read. Press ↻ to try again.");
    assert_eq!(COPY_GONE, "This working copy is no longer on disk.");
    assert_eq!(COPY_UNREADABLE, "This working copy could not be read.");
}

#[test]
fn an_agent_with_a_set_draws_a_section_per_copy_and_one_without_draws_as_before() {
    let two = AgentChanges { copies: vec![
        copy("shop-web", CopyState::Read, vec![file("a.rs")]),
        copy("shop-api", CopyState::TimedOut, vec![]),
    ] };
    assert_eq!(changes_view(&two, true), ChangesView::Sections(&two.copies));
    let one = AgentChanges { copies: vec![copy("shop-web", CopyState::Read, vec![file("a.rs")])] };
    assert_eq!(changes_view(&one, false), ChangesView::One(&one.copies[0]));
    assert_eq!(changes_view(&one, true), ChangesView::Sections(&one.copies), "a set of one is a set");
    for state in [CopyState::TimedOut, CopyState::Gone, CopyState::Unreadable] {
        let failed = AgentChanges { copies: vec![copy("shop-web", state, vec![])] };
        assert_eq!(changes_view(&failed, false), ChangesView::Line(READ_FAILED), "{state:?}");
    }
    let plain = AgentChanges { copies: vec![CopyChanges { git: false, base: None, ..copy("notes", CopyState::Read, vec![]) }] };
    assert_eq!(changes_view(&plain, false), ChangesView::Line(NO_SOURCE_CONTROL));
    let none = AgentChanges { copies: vec![] };
    assert_eq!(changes_view(&none, false), ChangesView::Line(NO_CHANGES));
    assert_eq!(changes_view(&none, true), ChangesView::Line(NO_CHANGES));
}

#[test]
fn the_title_counts_the_files_of_every_copy_read() {
    let answer = AgentChanges { copies: vec![
        copy("shop-web", CopyState::Read, vec![file("a.rs"), file("b.rs")]),
        copy("shop-api", CopyState::Read, vec![file("c.rs")]),
        copy("shop-meta", CopyState::TimedOut, vec![file("d.rs")]),
    ] };
    assert_eq!(changes_count(&answer), 3);
    assert_eq!(changed_files_title(Some(changes_count(&answer))), "Changed files 3");
    assert_eq!(changes_count(&AgentChanges { copies: vec![] }), 0);
}
```

- [ ] **Step 3: Run them.** `nice -n 10 cargo test -p smithagents-app --test agent_tools_vm`. Expected: FAIL to compile (`copy_heading` not found).
- [ ] **Step 4: Implement** the constants and functions above in `agent_tools_vm.rs`, beside `against_line`. `copy_note` checks, in order, `timed_out`, `gone`, `unreadable`, `git: false`, no files. `changes_view`: with `has_set`, `Line(NO_CHANGES)` for no copies, else `Sections`; without, the first copy decides: none, `Line(NO_CHANGES)`; not `read`, `Line(READ_FAILED)`; `git: false`, `Line(NO_SOURCE_CONTROL)`; else `One`. `changes_count` sums `files.len()` of the copies whose `state` is `read`.
- [ ] **Step 5: Run them.** Same command. Expected: PASS.
- [ ] **Step 6: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 7: Commit.** `feat(app): the Changed files view model draws a section per working copy`

### Task 2: Changed files draws each working copy

**Files:**
- Modify: `crates/app/src/link/agent_tools.rs` (`AgentToolCommands::changes`, `DaemonLink::changes`; `fold_changes`, `not_read` and their tests removed)
- Modify: `crates/app/src/views/agent_tools/mod.rs` (two element-id constants)
- Modify: `crates/app/src/views/agent_tools/changed_files.rs` (`Held`, `selected`, `finish`, `keep`, `body`, a new `section`, `row`, `Render`)
- Test: `crates/app/tests/common/agent_tools.rs` (`FakeAgentTools`), `crates/app/tests/agent_tools.rs`, `crates/app/tests/agent_tools_log.rs`, `crates/app/tests/text_scale.rs`

**Interfaces:**
- Consumes: Task 1's `ChangesView`, `changes_view`, `changes_count`, `copy_heading`, `copy_note`, `COPY_UNREADABLE`; plan 1's `Client::agent_changes -> Result<AgentChanges, ClientError>`, `Agent.has_set`, `AgentCopy`.
- Produces:

```rust
// crates/app/src/link/agent_tools.rs
pub trait AgentToolCommands {
    fn files(&self, agent: AgentId, path: String) -> LocalBoxFuture<'static, Result<FolderListing, LinkError>>;
    /// `GET /v1/agents/{id}/changes`: what each working copy of the agent changes since its base.
    fn changes(&self, agent: AgentId) -> LocalBoxFuture<'static, Result<AgentChanges, LinkError>>;
}
// crates/app/src/views/agent_tools/mod.rs
/// Element id prefix of a copy's heading in Changed files, `(CHANGED_FILES_COPY_ID, copy index)`.
pub const CHANGED_FILES_COPY_ID: &str = "changed-files-copy";
/// Element id prefix of the one line under a copy's heading, `(CHANGED_FILES_COPY_NOTE_ID, copy index)`.
pub const CHANGED_FILES_COPY_NOTE_ID: &str = "changed-files-copy-note";
// crates/app/tests/common/agent_tools.rs
pub fn answer_changes(&self, agent: AgentId, answer: Result<AgentChanges, LinkError>);
pub fn release_changes(&self, agent: AgentId, answer: Result<AgentChanges, LinkError>);
```

- [ ] **Step 1: Move the test helpers to the new answer.** In `crates/app/tests/common/agent_tools.rs`, `FakeAgentTools` deals in `AgentChanges` (`changes`, `answer_changes`, `release_changes`); its answer when none is queued is one copy, `read`, `name: "repo"`, `git: true`, `base: None`, no files, not cut (today's empty answer, drawn the same). In `crates/app/tests/agent_tools.rs`, `changes(files)` answers `AgentChanges` with one such copy named `repo`, `base: Some("main")`; `three_changes()` keeps its three files through it; the cut test's literal and the `ChangesListing::plain()` answer become one-copy answers (`git: false, base: None` for the latter). Add `one_copy(listing parts) -> AgentChanges` if it reads better. No assertion of an existing test changes: they pin A7.
- [ ] **Step 2: Write the failing tests** in `crates/app/tests/agent_tools.rs`. `World::open_with` builds `git` and `plain` inside itself and keeps neither, so it gains `more: impl FnOnce(&Repo) -> Vec<Agent>`, called with `&git` before the model is built, whose agents join the model's after Venus (its two callers, `open_in` and `open_remembering`, pass `|_| vec![]`). `World::open_with_set(cx) -> (World, Agent)` passes a closure that builds Earth from the model's `git` repository, keeps a clone in a local `Option<Agent>`, and returns `vec![earth]`; once `open_with` returns, it hands that Earth back (`unwrap_or_else(|| panic!("Earth is built"))`). Earth is `Agent { has_set: true, working_copies: ["shop-web", "shop-api", "shop-meta", "shop-docs"].map(set_copy).into(), ..agent_in("Earth", 120., git) }`, with `set_copy(name) = AgentCopy { repo_id: RepoId::new(), name: name.into(), branch: Some("agent/earth-0a1b2c3d".into()), base: Some("main".into()) }`; its `repo_id` is the model's `git` repository, so Changed files and Files draw it with source control. New `World` helpers: `copy_heading_of(cx, i) -> Option<String>` and `copy_note_of(cx, i) -> Option<String>` answer the accessible label (`try_find(..).and_then(|e| e.label())`) of `(CHANGED_FILES_COPY_ID, i)` and `(CHANGED_FILES_COPY_NOTE_ID, i)`, `None` when not drawn; the title is read with the existing `text_of`.

```rust
#[gpui_kit::test]
fn an_agent_with_a_set_has_a_section_per_copy_in_the_set_s_order(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    let answer = AgentChanges { copies: vec![
        set_changes("shop-web", CopyState::Read, vec![changed("src/app.ts", ChangeStatus::Modified, Some((3, 1)), false)]),
        set_changes("shop-api", CopyState::Read, vec![]),
        set_changes("shop-meta", CopyState::TimedOut, vec![]),
        CopyChanges { base: None, ..set_changes("shop-docs", CopyState::Gone, vec![]) },
    ] };
    w.show_set_changes(cx, &earth, answer);
    let headings: Vec<_> = (0..4).map(|i| w.copy_heading_of(cx, i)).collect();
    assert_eq!(headings, [Some("shop-web \u{b7} Against main".into()), Some("shop-api \u{b7} Against main".into()),
        Some("shop-meta \u{b7} Against main".into()), Some("shop-docs".into())]);
    assert_eq!(w.changed_rows(cx), [["M", "src/app.ts", "+3 \u{2212}1"]]);
    assert_eq!(w.copy_note_of(cx, 0), None);
    assert_eq!(w.copy_note_of(cx, 1).as_deref(), Some(NO_CHANGES));
    assert_eq!(w.copy_note_of(cx, 2).as_deref(), Some(COPY_TIMED_OUT));
    assert_eq!(w.copy_note_of(cx, 3).as_deref(), Some(COPY_GONE));
    assert_eq!(w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(), Some("Changed files 1"));
    assert!(!w.changed_draws(cx, "Against main"), "no line of its own: the headings name the base");
}

#[gpui_kit::test]
fn an_unreadable_copy_says_so_beside_a_read_one(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    w.show_set_changes(cx, &earth, AgentChanges { copies: vec![
        set_changes("shop-web", CopyState::Read, vec![changed("src/app.ts", ChangeStatus::Modified, Some((3, 1)), false)]),
        set_changes("shop-api", CopyState::Unreadable, vec![]),
    ] });
    assert_eq!(w.copy_heading_of(cx, 1).as_deref(), Some("shop-api \u{b7} Against main"));
    assert_eq!(w.copy_note_of(cx, 1).as_deref(), Some(COPY_UNREADABLE));
    assert_eq!(w.copy_note_of(cx, 0), None);
    assert_eq!(w.changed_rows(cx), [["M", "src/app.ts", "+3 \u{2212}1"]], "the read copy draws its files");
    assert_eq!(w.text_of(cx, CHANGED_FILES_TITLE_ID).as_deref(), Some("Changed files 1"));
}

#[gpui_kit::test]
fn each_copy_has_its_own_cut_line_and_the_title_sums_the_copies(cx: &mut TestAppContext) {
    // shop-web: two files, truncated; shop-api: one file. CHANGES_CUT is drawn once, above
    // shop-api's heading (its text's bottom <= heading 1's top), and the title is "Changed files 3".
}

#[gpui_kit::test]
fn a_path_changed_in_two_copies_is_selected_in_one(cx: &mut TestAppContext) {
    let (w, earth) = World::open_with_set(cx);
    let lib = || changed("src/lib.rs", ChangeStatus::Modified, Some((1, 0)), false);
    w.show_set_changes(cx, &earth, AgentChanges { copies: vec![
        set_changes("shop-web", CopyState::Read, vec![lib()]),
        set_changes("shop-api", CopyState::Read, vec![lib()]),
    ] });
    w.click(cx, changed_row(1));
    let selected = |cx: &mut TestAppContext, ix| w.with_window(cx, |window, _| window.find(changed_row(ix)).selected());
    assert_eq!(selected(cx, 1), Some(true), "shop-api's src/lib.rs");
    assert_eq!(selected(cx, 0), Some(false), "shop-web's src/lib.rs is another file");
}

#[gpui_kit::test]
fn an_agent_without_a_set_whose_copy_was_not_read_says_so_as_before(cx: &mut TestAppContext) {
    // Venus (no set), one copy timed_out: READ_FAILED is drawn, (CHANGED_FILES_COPY_ID, 0) is not,
    // and the title is "Changed files".
}
```

`set_changes(name, state, files)` is a `CopyChanges` with `git: true`, `base: Some("main")`, not cut; `show_set_changes` is `show_changed` for an `AgentChanges`. Write the two bodies from their comments. In `an_agent_without_a_set_whose_copy_was_not_read_says_so_as_before`, loop over `timed_out`, `gone` and `unreadable`.

In `crates/app/tests/agent_tools_log.rs` (one test, by design), Mercury gets `has_set: true` and two copies, `format!("shop-web-{MARK}")` and `"shop-api"`; its changes answer is the marked file in the first copy, with `base: Some(format!("{MARK}-base"))`, and the second copy `gone`. The assertions become `["entries=1", "copies=2", "files=1", "gone=1", "invalid_path"]`, and no line holds `MARK`.

In `crates/app/tests/text_scale.rs`, `a_long_copy_heading_stays_in_its_panel_at_the_largest_text`: a helper `open_changes_at(cx, scale, agent, repo, answer) -> WindowHandle<Root>` opens the shell with `model_with(vec![], vec![agent], vec![repo])`, a `FakeAgentTools` answering `answer`, the agent's tab open and the scale set as `open_at` sets it, then shows Changed files (`RailEntry::Agent(AgentTool::ChangedFiles)`). With a set agent whose one copy is named `"shop-web-".repeat(12)` at `LARGEST`, the heading's painted text (`texts_within` of `(CHANGED_FILES_COPY_ID, 0)`) lies inside `CHANGED_FILES_PANEL`'s bounds (`assert_inside`), and the heading is one line (its bounds' height under twice the window's `rem_size`).

- [ ] **Step 3: Run them.** `nice -n 10 cargo test -p smithagents-app --test agent_tools --test agent_tools_log --test text_scale`. Expected: FAIL to compile (`AgentToolCommands::changes` still answers `ChangesListing`).
- [ ] **Step 4: Implement.**
  - `DaemonLink::changes` answers `c.agent_changes(agent).await` as the other calls do; `fold_changes`, `not_read` (with its mappings of `timed_out`, `gone` and `unreadable` to the daemon's refusals, `unreadable`'s being 500 `git_error`) and their tests go, and no app code names `ChangesListing`.
  - `ChangedFilesPanel`: `Held::Read(AgentChanges)`; `selected: Option<(String, String, ChangeStatus)>` (copy name, path, status). `keep` logs `tracing::debug!(copies, files, truncated, timed_out, gone, unreadable, "agent changes read")`, every field a count (`files` the sum of the copies' rows, `truncated` the copies cut). `fail` is unchanged.
  - `body` reads the agent's `has_set` from `services.agents` (`false` when the agent is not there) and draws `changes_view`: `Line` as today's `note`; `One` as today (`Against {base}`, the rows, the cut line inside `LIST_ID`); `Sections` inside one scrolling `LIST_ID` (`Role::List`), each copy by a new `section(i, copy, first_row, paint, cx)`: the heading (`(CHANGED_FILES_COPY_ID, i)`, `Role::Heading`, `test_support()`, `aria_label` its text, `text_sm`, medium weight, `truncate`, the panel's own text colour), then its `copy_note` line (`(CHANGED_FILES_COPY_NOTE_ID, i)`, its text as `aria_label`, `paint.muted`) or its rows, then `CHANGES_CUT` when cut. Rows are numbered across the panel (`first_row` plus the file's index), and `row` takes the copy's name for the selection.
  - `Render` titles the panel `changed_files_title(Some(changes_count(answer)))` for a held answer, `None` otherwise.
  - The module's doc says that each working copy of an agent with a set has its own section, and that the log holds counts only.
- [ ] **Step 5: Run them.** Same command, then `nice -n 10 cargo test -p smithagents-app --test region_colors`. Expected: PASS.
- [ ] **Step 6: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 7: Commit.** `feat(app): Changed files draws a section per working copy`

### Task 3: `ChangesListing` leaves the wire

**Files:**
- Modify: `crates/core/src/agent_files.rs` (`ChangesListing`: the schema derive and one line of its doc; `CopyChanges`: its doc and its `base` doc, which name `ChangesListing`)
- Modify: `tools/contractgen/src/lib.rs` (`wire_types!`, the import, one test)
- Regenerate: `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`

**Interfaces:**
- Consumes: Task 2 (no app code names `ChangesListing`).
- Produces: no new name. `ChangesListing` is core's and the daemon's alone, with no `schemars::JsonSchema`; `PROTOCOL` unchanged (A2).

- [ ] **Step 1: Write the failing test** in `tools/contractgen/src/lib.rs`'s `tests` module:

```rust
/// One folder's changes are read into `ChangesListing` by the daemon; the wire carries
/// each copy's in `AgentChanges`, and names no type that is off it.
#[test]
fn changes_listing_is_off_the_wire() {
    let schemas = collect_schemas().unwrap();
    assert!(!schemas.contains_key("ChangesListing"));
    assert!(schemas.contains_key("AgentChanges"));
    assert!(!core_schema_types(&workspace_root()).contains("ChangesListing"));
    let files = render_all(&workspace_root()).unwrap();
    assert!(!files.wire_schema.contains("ChangesListing"), "not even in a doc string");
}
```

`crates/core/wire-schema.json` names `ChangesListing` six times on `main` (its definition's key and title, and the two `CopyChanges` doc strings, each in two places); `web/src/generated/wire.ts` names it nowhere and changes through the schema hash alone.

- [ ] **Step 2: Run it.** `nice -n 10 cargo test -p contractgen changes_listing_is_off_the_wire`. Expected: FAIL (`ChangesListing` is in the schemas).
- [ ] **Step 3: Implement.** Remove `ChangesListing` from `wire_types!` and from the `use smithagents_core::agent_files::{…}` line. In `agent_files.rs`, drop `#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]` from `ChangesListing` alone (its serde derives stay) and end its doc with: "The daemon reads one folder into it; the wire carries each copy's as a [`CopyChanges`]." Reword the two doc strings of `CopyChanges` that reach the wire:
  - its own: "What one working copy's branch changes since it left its base, as one folder's changes are read, with the copy's folder name, its repository and whether it was read. Paths are from the copy's folder.";
  - its `base`: "The branch the changes are counted against; named also when it no longer resolves, and they are counted from the copy's `HEAD`."

  Then `cargo run -p contractgen -- generate`.
- [ ] **Step 4: Run the checks.** `cargo run -p contractgen -- check` exits 0; `nice -n 10 cargo test -p contractgen`, `nice -n 10 cargo test -p smithagents-core`, `nice -n 10 cargo test -p smithagents-server --test agent_files`: PASS. `git diff --stat` shows the three generated files changed and `crates/core/src/lib.rs` unchanged (`PROTOCOL` is not touched).
- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 6: Commit.** `chore(wire): ChangesListing leaves the wire types` (the three generated files with it).

### Task 4: Files marks each working copy's folder

**Files:**
- Modify: `crates/app/src/agent_tools_vm.rs`
- Modify: `crates/app/src/views/agent_tools/files.rs` (`FilesPanel`'s lines: `line` gains `is_copy: bool`)
- Test: `crates/app/tests/agent_tools_vm.rs`, `crates/app/tests/agent_tools.rs`

**Interfaces:**
- Consumes: `TreeLine` (today), plan 1's `Agent.has_set` and `Agent.working_copies` (`AgentCopy.name`); Task 2's `World::open_with_set`.
- Produces:

```rust
// crates/app/src/agent_tools_vm.rs
/// A working copy's folder in Files, for a screen reader.
pub const COPY_FOLDER: &str = "Working copy";
/// The folder names of `agent`'s working copies, in the set's order; none for an agent with no set.
pub fn copy_folder_names(agent: &Agent) -> Vec<String>;
/// Whether `line` is a folder at the root named as one of `copies`.
pub fn is_copy_folder(copies: &[String], line: &TreeLine) -> bool;
```

- [ ] **Step 1: Write the failing tests.** In `crates/app/tests/agent_tools_vm.rs`:

```rust
#[test]
fn a_working_copy_s_folder_is_a_root_folder_named_as_one_of_the_set() {
    let entry = |name: &str, kind: EntryKind, depth: usize| TreeLine::Entry {
        path: name.into(), name: name.into(), kind, depth, open: false };
    let copies = vec!["shop-web".to_owned(), "shop-api".to_owned()];
    assert!(is_copy_folder(&copies, &entry("shop-web", EntryKind::Folder, 0)));
    assert!(!is_copy_folder(&copies, &entry("notes", EntryKind::Folder, 0)));
    assert!(!is_copy_folder(&copies, &entry("shop-web", EntryKind::File, 0)));
    assert!(!is_copy_folder(&copies, &entry("shop-web", EntryKind::Folder, 1)), "below the root");
    assert!(!is_copy_folder(&copies, &TreeLine::Cut { depth: 0 }));
    assert_eq!(COPY_FOLDER, "Working copy");
}

#[test]
fn an_agent_without_a_set_has_no_copy_folders() {
    // A worktree agent whose `working_copies` holds the one entry built from its row and
    // `has_set: false`: copy_folder_names is empty. With `has_set: true` and copies
    // shop-web and shop-api: ["shop-web", "shop-api"].
}
```

In `crates/app/tests/agent_tools.rs`, `a_working_copy_s_folder_is_described_as_one`: through the existing `show_files`, Earth's root answers the folders `shop-web`, `shop-api` and `notes` and the file `README.md`; after Files is shown, `("files-row", 0)` and `("files-row", 1)` have `description() == Some(COPY_FOLDER)`, `("files-row", 2)` and `("files-row", 3)` have none. Venus (no set), whose root answers a folder `shop-web`, draws it with no description.

- [ ] **Step 2: Run them.** `nice -n 10 cargo test -p smithagents-app --test agent_tools_vm --test agent_tools`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** The functions above. In `FilesPanel`, the lines' loop reads the agent's `copy_folder_names` once (from `services.agents`, none when it is not there) and passes `is_copy_folder(&copies, &line)` to `line`; such a row draws `IconName::FolderGit2` (open or closed) in `paint.muted` and has `aria_description(COPY_FOLDER)`. Nothing else in the panel changes.
- [ ] **Step 4: Run them.** Same command, then `--test region_colors` and `--test text_scale`. Expected: PASS.
- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 6: Commit.** `feat(app): Files draws a working copy's folder with a repository icon`

### Task 5: New agent is one click, and its caret is the chooser

**Files:**
- Modify: `crates/app/src/app_state.rs` (`AppState.last_agent_repo_id`, `AppStateKey::LastAgentRepoId`, `load`; the module doc), `crates/app/src/shell_state/domains.rs` (`WorkspaceAgentsState`; the `AppStateHolder` doc's list of keys) and `crates/app/src/shell_state/facade.rs` (`ShellState`): `last_agent_repo_id` and `set_last_agent_repo_id`, beside `last_repo_id`
- Modify: `crates/app/src/view_models.rs` (`new_agent_repo`, `NewAgentClick`, `new_agent_click`, `new_set_copies`, `MAKING_COPIES_TEXT`; `in_a_set` made `pub(crate)`; `new_agent_plan_with`'s first entry and its doc; `NewAgentPlan`'s doc)
- Modify: `crates/app/src/programs_vm.rs` (`NEW_AGENT_PROGRAM_LABEL`'s text)
- Modify: `crates/app/src/views/agents/mod.rs` (`NEW_AGENT_NOTE_ID`; `repo_choice_id` removed; `AgentsPane.making_copies`; `new`, `keep_focus_in_the_list`, `new_agent_buttons`, `Render` and a new `new_agent_note`; the module doc), `crates/app/src/views/agents/new_agent.rs` (`new_agent_click`, `on_new_agent_with`, `open_source_repositories`, `pick_repo`, `start_create`, `new_agent_button`, `new_agent_program_button`, `repo_entry`; `picker_menu` removed; the module doc)
- Modify: `docs/agent-programs.md` ("New agent"), `docs/isolation.md` (New agent's mentions), `docs/sandboxes.md` (New agent's entries), `docs/workspaces.md` ("app-state.json"), and the design, `docs/superpowers/specs/2026-12-14-working-copies-across-repositories-design.md` (8.2 and 8.10, with the sentences of Step 7)
- Test: `crates/app/tests/app_state.rs`, `crates/app/tests/app_state_log.rs`, `crates/app/tests/view_models.rs`, `crates/app/tests/agents_pane.rs`, `crates/app/tests/app_root.rs` (`push_both_notices`), `crates/app/tests/settings_pane.rs` (one test), `crates/app/tests/text_scale.rs`

**Interfaces:**
- Consumes: `Repo`, `RepoId`, `MAX_SET_COPIES` (core), `NOT_CONNECTED_TEXT`, `NEED_REPO_TEXT`, `new_agent_plan_with`, plan 1's `in_a_set`, `ConnectionState::connection`, `WorkspaceAgentsState::{repos, set_last_repo_id}`, `ChromeState::request_settings_focus`, `notify_unreachable`, `AppStateStore::{for_runtime, save_key}`; `program_menu` and its entry ids (`new_agent_program_item_id`, `program_repo_choice_id`), with decision 372 (no check mark); the shown runtime (`AppRoot::shown_runtime`, A16); in tests `common::programs::{held, program_entry, status_of, programs_status}` and `common::steps::{click, disabled, drawn, frame, label_of, menu_entry, menu_open, with_window, ask_to_close}`.
- Produces:

```rust
// crates/app/src/app_state.rs
pub struct AppState {
    // … beside `last_repo_id`:
    /// The repository last chosen in New agent's menu on this runtime: New agent makes its agent
    /// there while it still exists. Written by that menu alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_agent_repo_id: Option<RepoId>,
}
pub enum AppStateKey {
    // … the others as they are, and:
    /// `last_agent_repo_id`, a runtime's own value (one of `is_the_runtimes`).
    LastAgentRepoId,
}
// crates/app/src/shell_state/domains.rs (`WorkspaceAgentsState`) and facade.rs (`ShellState`)
pub fn last_agent_repo_id(&self) -> Option<RepoId>;
/// Remembers `id` and saves `AppStateKey::LastAgentRepoId` alone, as `set_last_repo_id` does its key.
pub fn set_last_agent_repo_id(&mut self, id: RepoId);
// crates/app/src/view_models.rs
/// The repository New agent makes its agent in: `last_chosen` while it is one of `repos`, else the
/// oldest with source control (by `created_at`; on a tie, the earlier in `repos`), else the
/// oldest. `None` without a repository.
pub fn new_agent_repo(repos: &[Repo], last_chosen: Option<RepoId>) -> Option<RepoId>;
/// What a click on New agent's label does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewAgentClick {
    /// Makes an agent at once in this repository; the runtime's defaults do the rest.
    Create(RepoId),
    /// The runtime's daemon is not connected.
    NotConnected,
    /// The runtime has no repository.
    NeedRepo,
}
impl NewAgentClick {
    /// Why one click cannot make an agent: [`NOT_CONNECTED_TEXT`] or [`NEED_REPO_TEXT`]; `None` when it can.
    pub fn why_not(self) -> Option<&'static str>;
    /// Whether the button is drawn disabled: in the expanded pane when one click cannot make an
    /// agent; never in the compact strip, where its click says why.
    pub fn button_disabled(self, compact: bool) -> bool;
}
/// Not `connected` first, then no repository; else [`NewAgentClick::Create`] in [`new_agent_repo`].
pub fn new_agent_click(connected: bool, repos: &[Repo], last_chosen: Option<RepoId>) -> NewAgentClick;
/// How many working copies a new agent's set is made of, as far as the app can tell: the
/// repositories of `repos` with source control, at least 1 and at most [`MAX_SET_COPIES`].
pub fn new_set_copies(repos: &[Repo]) -> usize;
/// What New agent says while its create makes working copies of two or more repositories.
pub const MAKING_COPIES_TEXT: &str = "Making a working copy of each repository…";
// crates/app/src/programs_vm.rs (its text changes; the name stays)
pub const NEW_AGENT_PROGRAM_LABEL: &str = "Choose the program and repository for a new agent";
// crates/app/src/views/agents/mod.rs
/// Element id of the line under the expanded pane's header: why New agent is disabled, or,
/// while its create makes working copies of two or more repositories, that it makes them.
pub const NEW_AGENT_NOTE_ID: &str = "new-agent-note";
```

`repo_choice_id` goes with the plain picker (A16). `new_agent_plan_with`'s `Pick` lists `new_agent_repo`'s first, as `preselected`, then the rest newest first as today (A17); its `Create` and `NeedRepo` now only tell whether the chooser lists repository entries. New agent's label, its chooser's order and `pick_repo` read and write `last_agent_repo_id`; `last_repo_id` keeps its three writers and its other readers (A18). `in_a_set` becomes `pub(crate)`, its body unchanged, so that `start_create` can tell whether its create makes a set (A24); Task 6 moves it to `working_copies_vm.rs` as `gets_a_set`.

- [ ] **Step 1: Write the failing app-state tests** in `crates/app/tests/app_state.rs` (its `STUDIO`, `GPU`, `REPO`, `studio`, `runtime`, `first`, `file`, `keys`):

```rust
#[test]
fn the_last_agent_repo_is_a_runtime_s_own_and_an_older_file_has_none() {
    let home = tempfile::tempdir().unwrap();
    // An older file: `last_repo_id` at the top and in GPU's place, and no `last_agent_repo_id`.
    fs::write(
        home.path().join("app-state.json"),
        format!(r#"{{"last_repo_id": "{REPO}", "runtimes": {{"{GPU}": {{"last_repo_id": "{REPO}"}}}}}}"#),
    )
    .unwrap();
    let gpu = AppStateStore::for_runtime(home.path(), &studio(), &runtime(GPU));
    let first_store = AppStateStore::for_runtime(home.path(), &studio(), &first());
    assert_eq!(gpu.load().last_agent_repo_id, None, "an older file has none");
    assert_eq!(first_store.load().last_agent_repo_id, None, "nor is it read from last_repo_id");

    // A runtime of its own: under its id in `runtimes`, beside its `last_repo_id`.
    let (web, api) = (RepoId::new(), RepoId::new());
    let state = AppState { last_agent_repo_id: Some(web), ..gpu.load() };
    gpu.save_key(&state, AppStateKey::LastAgentRepoId).unwrap();
    let written = file(home.path());
    assert_eq!(written["runtimes"][GPU]["last_agent_repo_id"], web.to_string());
    assert_eq!(keys(&written["runtimes"][GPU]), ["last_repo_id", "last_agent_repo_id"]);
    assert_eq!(written["runtimes"][GPU]["last_repo_id"], REPO, "last_repo_id stays");
    assert_eq!(written.get("last_agent_repo_id"), None, "nothing at the top");
    assert_eq!(gpu.load().last_agent_repo_id, Some(web));
    assert_eq!(first_store.load().last_agent_repo_id, None, "not the other's");

    // The runtime whose id is the Workspace's: at the top.
    let state = AppState { last_agent_repo_id: Some(api), ..first_store.load() };
    first_store.save_key(&state, AppStateKey::LastAgentRepoId).unwrap();
    let written = file(home.path());
    assert_eq!(written["last_agent_repo_id"], api.to_string());
    assert_eq!(written["last_repo_id"], REPO);
    assert_eq!(written["runtimes"][GPU]["last_agent_repo_id"], web.to_string(), "the other runtime's stays");
    assert_eq!(first_store.load().last_agent_repo_id, Some(api));
}

#[test]
fn a_last_agent_repo_that_is_not_an_id_is_forgotten_and_a_whole_save_keeps_it() {
    // `{"last_agent_repo_id": "junk"}`, `{"last_agent_repo_id": 3}` and `{"last_agent_repo_id": null}`
    // load as `last_agent_repo_id == None`, each with `last_repo_id` read as before.
    // A file holding a good one at the top, saved whole (`store.save(&AppState::default())`), still holds
    // it, unchanged: `save` writes the four keys an older app knows, and this key only `save_key` writes,
    // as `tab_layout` and `agent_order`.
}
```

Write the second body from its comment. In `crates/app/tests/app_state_log.rs`, `loading_a_file_of_junk_values_logs_no_value`: the junk file gains `"last_agent_repo_id": "junk-value"` at the top and in GPU's object, and the keys a line names gain `"last_agent_repo_id"`.

- [ ] **Step 2: Write the failing view-model tests** in `crates/app/tests/view_models.rs` (its `repo(path, minutes)`):

```rust
#[test]
fn new_agent_makes_its_agent_in_the_last_chosen_else_the_oldest_with_source_control() {
    let (web, api) = (repo("/path/to/shop-web", 10), repo("/path/to/shop-api", 0));
    let notes = Repo { source_control: None, ..repo("/path/to/notes", -10) };
    let repos = [web.clone(), notes.clone(), api.clone()];
    assert_eq!(new_agent_repo(&repos, Some(web.id)), Some(web.id));
    assert_eq!(new_agent_repo(&repos, Some(notes.id)), Some(notes.id), "the last chosen, a plain folder too");
    assert_eq!(new_agent_repo(&repos, None), Some(api.id), "the oldest with source control");
    assert_eq!(new_agent_repo(&repos, Some(RepoId::new())), Some(api.id), "a last chosen one gone");
    assert_eq!(new_agent_repo(std::slice::from_ref(&notes), None), Some(notes.id), "plain folders only");
    let (first, second) = (repo("/path/to/shop-a", 7), repo("/path/to/shop-b", 7));
    assert_eq!(new_agent_repo(&[first.clone(), second], None), Some(first.id), "a tie: the earlier listed");
    assert_eq!(new_agent_repo(&[], Some(web.id)), None);
}

#[test]
fn new_agent_says_why_it_cannot_make_an_agent_and_is_disabled_only_when_expanded() {
    let web = repo("/path/to/shop-web", 0);
    let one = std::slice::from_ref(&web);
    assert_eq!(new_agent_click(false, one, None), NewAgentClick::NotConnected);
    assert_eq!(new_agent_click(false, &[], None), NewAgentClick::NotConnected, "the connection first");
    assert_eq!(new_agent_click(true, &[], None), NewAgentClick::NeedRepo);
    assert_eq!(new_agent_click(true, one, None), NewAgentClick::Create(web.id));
    assert_eq!(NewAgentClick::NotConnected.why_not(), Some(NOT_CONNECTED_TEXT));
    assert_eq!(NewAgentClick::NeedRepo.why_not(), Some(NEED_REPO_TEXT));
    assert_eq!(NewAgentClick::Create(web.id).why_not(), None);
    for click in [NewAgentClick::NotConnected, NewAgentClick::NeedRepo] {
        assert!(click.button_disabled(false), "{click:?}: expanded, disabled");
        assert!(!click.button_disabled(true), "{click:?}: compact, its click says why");
    }
    assert!(!NewAgentClick::Create(web.id).button_disabled(false));
    assert!(!NewAgentClick::Create(web.id).button_disabled(true));
}

#[test]
fn a_new_set_counts_the_repositories_with_source_control_from_one_to_thirty_two() {
    let notes = Repo { source_control: None, ..repo("/path/to/notes", 0) };
    let (web, api) = (repo("/path/to/shop-web", 1), repo("/path/to/shop-api", 2));
    assert_eq!(new_set_copies(&[]), 1, "at least one");
    assert_eq!(new_set_copies(std::slice::from_ref(&notes)), 1, "plain folders only");
    assert_eq!(new_set_copies(&[web, notes, api]), 2, "a plain folder has no copy");
    let thirty_three: Vec<Repo> = (0..33).map(|i| repo(&format!("/path/to/shop-{i}"), i)).collect();
    assert_eq!(new_set_copies(&thirty_three), MAX_SET_COPIES, "at most a set's");
    assert_eq!(MAKING_COPIES_TEXT, "Making a working copy of each repository\u{2026}");
}
```

Three existing tests follow the chooser's new first entry (A17):
- `without_a_last_used_one_the_newest_repository_is_preselected` becomes `without_a_last_used_one_new_agent_s_repository_comes_first`, expecting `repos: vec![older.id, newer.id], preselected: older.id`.
- `a_last_used_repository_that_is_gone_falls_back_to_the_newest` becomes `a_last_used_repository_that_is_gone_falls_back_to_new_agent_s`, expecting `repos: vec![a.id, b.id, c.id], preselected: a.id` (`a` first, then the rest newest first).
- `repositories_added_at_the_same_time_prefer_the_later_one` becomes `repositories_added_at_the_same_time_prefer_the_earlier_one`, expecting `preselected == first.id`.

Then `grep -n newest crates/app/tests/view_models.rs` for any other assertion on `new_agent_plan_with`'s `preselected` when nothing was used, and change it the same way. An assertion with a last used repository does not change, nor does any assertion on `default_repo`, `starting_repo` or `ticket_repo`: the New intent screen, feedback and a record keep their own rules, which read `last_repo_id` as before (A18).

- [ ] **Step 3: Move the pane's tests to the split button** in `crates/app/tests/agents_pane.rs`. `choose_entry` now opens the chooser and chooses under the default program:

```rust
/// Opens New agent's chooser, checks the label of the default program's entry `ix`, and chooses it.
fn choose_entry(cx: &mut TestAppContext, window: WindowHandle<Root>, ix: usize, label: &str) {
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    let id = program_repo_choice_id(AgentProgram::ClaudeCode, ix);
    assert_eq!(menu_entry(cx, window, id.clone()).map(|e| e.0).as_deref(), Some(label));
    click(cx, window, id);
}
```

A helper `claude_ok(status: ProgramsStatus) -> ProgramsStatus` pushes `program_entry(AgentProgram::ClaudeCode, ProgramState::Ok)` into `status.programs`. The chooser opens only with a programs status that lists a program that can run (A20). Each test that chooses below loads its status through `claude_ok`; where a test loads no status, it loads `claude_ok(programs_status(EngineState::Unknown))`.

- `choose_entry`'s four callers keep their assertions, their statuses wrapped in `claude_ok`: `a_container_create_is_not_given_up_at_the_command_timeout`, `new_agent_in_docker_sandboxes_sends_its_sandbox_and_waits_ten_minutes`, `a_refused_container_create_shows_the_daemon_s_sentence`, `a_container_clone_refused_with_a_row_s_words_shows_them_on_one_line`.
- `a_container_default_offers_the_worktree_entry_and_sends_it`: through `choose_entry(cx, window, 1, "alpha in a worktree, /path/to/alpha")`, after `menu_entry` finds entry 0 labelled `alpha, /path/to/alpha`; `isolations == [Some(Isolation::Worktree)]` as before.
- `a_default_changed_after_the_pane_opened_reaches_new_agent`: after the default changes to Container, the chooser lists `program_repo_choice_id(AgentProgram::ClaudeCode, 1)` labelled `alpha in a worktree, /path/to/alpha`, and opening it creates nothing.
- `with_several_repositories_each_program_lists_them`: with nothing chosen yet, entry 0 is now alpha, the oldest with source control. `menu_labels` reads Claude Code's item, `alpha, /path/to/alpha`, `beta, /path/to/beta`, agy's item, the same two, then Codex's line. A click on `program_repo_choice_id(AgentProgram::Agy, 0)` creates in alpha.
- `the_program_menu_ticks_no_entry_and_the_picker_ticks_its_preselected_one` becomes `the_chooser_ticks_no_entry`. Its first half, the plain picker's check mark, goes with the picker (A16); the half that opens `NEW_AGENT_PROGRAM_ID` and finds no entry ticked stays.
- `one_repository_with_a_sandbox_offered_lists_its_entries_under_each_program`: its comment says that New agent's own click still makes the agent at once; its assertions stay.
- `several_repositories_open_a_picker_with_the_last_used_first` becomes `new_agent_uses_the_repository_last_chosen_in_its_menu_on_this_runtime` (below).
- `new_agent_without_a_repository_shows_the_settings_dock` becomes `without_a_repository_new_agent_is_disabled_and_its_line_opens_source_repositories` (below).
- `new_agent_without_a_repository_keeps_an_open_settings_dock_open` becomes `new_agent_s_line_keeps_an_open_settings_dock_open`. It clicks `NEW_AGENT_NOTE_ID` twice: the dock stays open, and `window.notifications(cx)` stays empty, since the line is the hint.
- `when_the_focused_agent_goes_the_focus_moves_to_a_neighbour_then_to_new_agent`: its model gains `repo("/path/to/shop-web", 0)`, so New agent is enabled in the expanded pane, as the test means (A21).
- `a_create_waiting_when_the_connection_drops_is_given_up`: after `Connection::Reconnecting`, New agent is now disabled in the expanded pane, so its `assert_ne!(…disabled(), Some(true))` becomes: the notice is `DAEMON_SILENT_TEXT` and `description_of(NEW_AGENT_ID)` is `NOT_CONNECTED_TEXT`. Then `Action::ConnectionChanged(Connection::Connected)`: New agent is enabled (the create was given up, not left running), and a click makes `fake.creates.borrow().len() == 2`.
- These do not change, and pin what one click keeps. Each has a repository and a connected model, or is compact: `an_offline_shell_says_it_is_not_connected`, `one_repository_creates_once_even_when_clicked_twice_quickly`, `a_created_agent_does_not_take_the_selection_from_the_users_choice`, `new_agent_opens_the_created_agent_s_tab`, `new_agent_leaves_the_tabs_when_another_agent_was_chosen_meanwhile`, `a_failed_create_shows_the_daemons_message`, `a_create_the_daemon_never_answers_is_given_up_after_the_timeout`, `a_worktree_default_with_docker_unknown_creates_at_once_as_today`, `a_worktree_default_with_a_ready_engine_and_no_container_agent_creates_at_once`, `new_agents_own_click_leaves_the_program_to_the_daemon`, `no_status_no_program_menu`, `while_a_create_runs_a_press_on_the_program_menu_opens_nothing`, and `a_long_compact_list_scrolls_and_new_agent_stays_reachable` (no repository, compact: its click still ends in `NEED_REPO_TEXT`, A19).
- Before Step 4, `grep -n NEW_AGENT_ID crates/app/tests/agents_pane.rs`: every hit is in a test named in this step, or in one of Step 4's.

Elsewhere:
- `crates/app/tests/app_root.rs`, `push_both_notices`: it pushes the agents pane's notice by closing `agent`, not by New agent. It calls `common::steps::ask_to_close(cx, window, agent_row_id(agent.id))`, then clicks `CONFIRM_CLOSE_ID`. The offline shell has no link, so the close's notice says `Not connected to the daemon`. Its doc says so.
- `crates/app/tests/settings_pane.rs`: `new_agent_without_a_repository_opens_settings_on_the_path_field` becomes `new_agent_s_line_without_a_repository_opens_settings_on_the_path_field`. Its `Setup` opens a connected model with no repository, expanded. It clicks `NEW_AGENT_NOTE_ID` in place of `NEW_AGENT_ID`, and its assertions stay.

- [ ] **Step 4: Write the failing pane tests** in `crates/app/tests/agents_pane.rs`. `description_of(cx, window, id) -> Option<String>` reads `window.find(id).description()`.

```rust
#[gpui_kit::test]
fn new_agent_makes_the_agent_at_once_with_the_runtime_s_defaults(cx: &mut TestAppContext) {
    let (web, api) = (repo("/path/to/shop-web", 10), repo("/path/to/shop-api", 0));
    let notes = Repo { source_control: None, ..repo("/path/to/notes", -10) };
    let status = status_of(vec![
        held(program_entry(AgentProgram::ClaudeCode, ProgramState::Ok), HoldReason::Limit, None),
        program_entry(AgentProgram::Agy, ProgramState::Ok),
    ]);
    let fake = Rc::new(FakeCommands::default());
    // A container default: until now New agent opened its picker here.
    let model = connected_with(vec![web, notes, api.clone()], defaults_with(Isolation::Container), Some(status));
    let (window, _) = open_with_commands(cx, model, &fake, None);
    assert!(!disabled(cx, window, NEW_AGENT_ID), "a held default program does not disable it");
    click(cx, window, NEW_AGENT_ID);
    assert!(!menu_open(cx, window), "one click: no menu");
    assert_eq!(*fake.creates.borrow(), [api.id], "the oldest with source control");
    assert_eq!(*fake.isolations.borrow(), [None]);
    assert_eq!(*fake.sandboxes.borrow(), [None]);
    assert_eq!(*fake.programs.borrow(), [None]);
}

#[gpui_kit::test]
fn new_agent_uses_the_repository_last_chosen_in_its_menu_on_this_runtime(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap();
    let store = AppStateStore::new(home.path());
    let (older, newer) = (repo("/path/to/shop-api", 0), repo("/path/to/shop-web", 10));
    let chosen = AppState { last_agent_repo_id: Some(older.id), ..Default::default() };
    store.save_key(&chosen, AppStateKey::LastAgentRepoId).unwrap();
    let fake = Rc::new(FakeCommands::default());
    let model = with_programs(connected(vec![], vec![newer.clone(), older.clone()]));
    let (window, state) = open_with_commands(cx, model, &fake, Some(store.clone()));
    click(cx, window, NEW_AGENT_PROGRAM_ID);
    with_window(cx, window, |window, _| {
        let first = window.within("popup-menu").find(program_repo_choice_id(AgentProgram::ClaudeCode, 0));
        assert_eq!((first.role(), first.label()), (Some(Role::Group), Some("shop-api, /path/to/shop-api")),
            "the last chosen first, as a named node");
    });
    click(cx, window, program_repo_choice_id(AgentProgram::ClaudeCode, 1));
    assert_eq!(*fake.creates.borrow(), [newer.id]);
    assert_eq!(state.read_with(cx, |state, _| state.last_agent_repo_id()), Some(newer.id));
    assert_eq!(state.read_with(cx, |state, _| state.last_repo_id()), Some(newer.id),
        "the key its other readers read is written as before");
    assert_eq!(store.load().last_agent_repo_id, Some(newer.id), "saved");
    assert!(!menu_open(cx, window), "the chooser closed");
    fake.answer_create(Ok(agent_with("Mercury", 5, 200.0, AgentState::Idle)));
    cx.run_until_parked();
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(*fake.creates.borrow(), [newer.id, newer.id], "the label follows the last choice, not the oldest");
}

#[gpui_kit::test]
fn new_agent_does_not_follow_feedback_or_a_new_intent_s_repository(cx: &mut TestAppContext) {
    let (web, meta, api) = (repo("/path/to/shop-web", 0), repo("/path/to/shop-meta", 5), repo("/path/to/shop-api", 10));
    let fake = Rc::new(FakeCommands::default());
    let model = with_programs(connected(vec![], vec![api, meta.clone(), web.clone()]));
    let (window, state) = open_with_commands(cx, model, &fake, None);
    // What a feedback's submission does: it remembers the repository the daemon named, META by default.
    state.update(cx, |state, _| state.set_last_repo_id(meta.id));
    click(cx, window, NEW_AGENT_ID);
    assert_eq!(*fake.creates.borrow(), [web.id], "the oldest with source control, not META");
    assert_eq!(state.read_with(cx, |state, _| state.last_agent_repo_id()), None, "one click writes nothing");
}

#[gpui_kit::test]
fn without_a_repository_new_agent_is_disabled_and_its_line_opens_source_repositories(cx: &mut TestAppContext) {
    // As the test it replaces: connected, no repository, `with_programs`, expanded, the right dock
    // hidden first. NEW_AGENT_ID and NEW_AGENT_PROGRAM_ID are disabled; NEW_AGENT_ID's label() is
    // "New agent" and its description NEED_REPO_TEXT; label_of(NEW_AGENT_NOTE_ID) is NEED_REPO_TEXT.
    // A click on NEW_AGENT_ID creates nothing and pushes no notification (notice == None), and the
    // dock stays hidden. A click on NEW_AGENT_NOTE_ID shows the Settings dock, still with no notification.
}

#[gpui_kit::test]
fn new_agent_follows_the_connection(cx: &mut TestAppContext) {
    let web = repo("/path/to/shop-web", 0);
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot { agents: vec![], repos: vec![web], latest_seq: 1 }); // still Connecting
    let fake = Rc::new(FakeCommands::default());
    let (window, state) = open_with_commands(cx, model, &fake, None);
    assert!(disabled(cx, window, NEW_AGENT_ID));
    assert!(disabled(cx, window, NEW_AGENT_PROGRAM_ID));
    assert_eq!(description_of(cx, window, NEW_AGENT_ID).as_deref(), Some(NOT_CONNECTED_TEXT));
    assert_eq!(label_of(cx, window, NEW_AGENT_NOTE_ID).as_deref(), Some(NOT_CONNECTED_TEXT));
    state.update(cx, |state, cx| state.dispatch(Action::ConnectionChanged(Connection::Connected), cx));
    frame(cx, window);
    assert!(!disabled(cx, window, NEW_AGENT_ID), "enabled once connected");
    assert!(!drawn(cx, window, NEW_AGENT_NOTE_ID));
    assert_eq!(description_of(cx, window, NEW_AGENT_ID), None);
}

#[gpui_kit::test]
fn in_the_compact_strip_new_agent_stays_enabled_and_its_click_says_why(cx: &mut TestAppContext) {
    // Compact (the file's `compact`). Connected, no repository: NEW_AGENT_ID is not disabled and
    // its description is "New agent", its tooltip as today while no create runs; NEW_AGENT_NOTE_ID is not drawn;
    // NEW_AGENT_PROGRAM_ID is disabled. A click on NEW_AGENT_ID shows the notice NEED_REPO_TEXT and
    // the Settings dock, as before this change, and creates nothing.
    // Still connecting (as `new_agent_follows_the_connection`), with a repository: NEW_AGENT_ID is
    // not disabled, and a click shows the notice NOT_CONNECTED_TEXT and creates nothing.
}

#[gpui_kit::test]
fn when_new_agent_is_disabled_the_focus_falls_to_the_pane(cx: &mut TestAppContext) {
    // As `when_the_focused_agent_goes_...`, with Mercury alone and no repository, expanded:
    // Mercury's row is clicked, then Mercury closes (an AgentClosed event): LEFT_PANE_CONTENT_ID's
    // focused() is Some(true), and NEW_AGENT_ID's is not.
}

#[gpui_kit::test]
fn one_click_shows_the_daemon_s_sentence_for_a_repository_it_cannot_use(cx: &mut TestAppContext) {
    // As `a_failed_create_shows_the_daemons_message`: one repository, shop-web, connected. The fake's
    // next create answers Err(LinkError::Client(ClientError::Api { status: 409,
    // code: "repository_unusable".into(), message: "shop-web cannot be used: its folder is gone.".into() })).
    // A click on NEW_AGENT_ID: the notice is "shop-web cannot be used: its folder is gone.", and the
    // status is (StatusKind::Error, "Could not create the agent: shop-web cannot be used: its folder is gone.").
}

#[gpui_kit::test]
fn while_new_agent_makes_working_copies_its_line_says_so(cx: &mut TestAppContext) {
    // Connected, `defaults_with(Isolation::Worktree)`, shop-web and shop-api with source control,
    // expanded. A click on NEW_AGENT_ID, the create held by the fake: label_of(NEW_AGENT_NOTE_ID) is
    // MAKING_COPIES_TEXT. fake.answer_create(Ok(agent_with("Mercury", 5, 200.0, AgentState::Idle))),
    // run until parked: NEW_AGENT_NOTE_ID is not drawn.
    // No line while a held create makes no set, or a set of one copy: the same click with
    // `defaults_with(Isolation::Container)`; and with shop-web beside a plain folder (notes).
    // Compact, as the first case: while the create is held, description_of(NEW_AGENT_ID) is
    // MAKING_COPIES_TEXT; once it is answered, NEW_AGENT_LABEL.
}
```

Write each body given as comments from its comments. In `crates/app/tests/text_scale.rs`, `new_agent_s_line_stays_in_the_agents_pane_at_the_largest_text`: `open_at(cx, &[], LARGEST)` holds no repository, so the expanded New agent is disabled with `NEED_REPO_TEXT`. Every painted text of `NEW_AGENT_NOTE_ID` (`texts_within`) lies inside `LEFT_PANE_CONTENT_ID`'s bounds (`assert_inside`).

- [ ] **Step 5: Run them.** `nice -n 10 cargo test -p smithagents-app --test app_state --test app_state_log --test view_models --test agents_pane --test app_root --test settings_pane --test text_scale`. Expected: FAIL to compile (`last_agent_repo_id`, `new_agent_repo`, `NewAgentClick`, `new_set_copies`, `MAKING_COPIES_TEXT` and `NEW_AGENT_NOTE_ID` not found).
- [ ] **Step 6: Implement.**
  - `app_state.rs`:
    - The field and the key: `name` is `"last_agent_repo_id"`, it is one of `is_the_runtimes`, and `value_in` writes it as `last_repo_id`'s.
    - `load` reads it from the runtime's own values, as `last_repo_id`: one reader for both, `repo_id_in(own, key)`, whose warning names the key ("ignoring a last_agent_repo_id that is not a repository's id"), never the value.
    - `save_bytes` does not write it: its two key lists stay the four an older app knows, as for `tab_layout` and `agent_order`.
    - The module doc's list of a runtime's values names it: the repository last chosen in New agent's menu, where New agent makes the runtime's next agent.
  - `domains.rs` and `facade.rs`: the two functions beside `last_repo_id`'s, as those are written, saving `AppStateKey::LastAgentRepoId`; the facade's also sets its own `app_state` copy, as `set_last_repo_id` does. The `AppStateHolder` doc's list of keys (`last_repo_id`, `collapsed_settings_sections`, …) names `last_agent_repo_id` after `last_repo_id`.
  - `view_models.rs`: the functions above, beside `new_agent_plan_with`. `new_agent_repo` uses `min_by_key(|r| r.created_at)` over the repositories with source control, then over all; `min_by_key` keeps the first of a tie. `new_agent_plan_with`'s several-repositories arm takes `new_agent_repo(repos, last_used)` as `preselected` (`unwrap_or` the newest, which no input reaches), followed by the rest newest first as today. Its doc and `NewAgentPlan`'s say what the chooser lists. `new_set_copies` is `repos.iter().filter(|r| !r.is_plain()).count().clamp(1, MAX_SET_COPIES)`, and `MAKING_COPIES_TEXT` sits beside `NEED_REPO_TEXT`. `in_a_set` becomes `pub(crate)`, unchanged.
  - `programs_vm.rs`: `NEW_AGENT_PROGRAM_LABEL`'s new text.
  - `new_agent.rs`:
    - `pub(super) fn new_agent_click(&self, cx: &App) -> NewAgentClick` reads `connection() == Connection::Connected`, the repositories and `last_agent_repo_id()`. The chooser's plan (`new_agent_plan_with`, here and in `mod.rs`) reads `last_agent_repo_id()` too, in place of `last_repo_id()`.
    - `on_new_agent_with(program)` does nothing while a create runs, and logs `tracing::debug!(?click, ?program, "new agent")`. On `Create(repo)` it calls `start_create(repo, None, None, program, window, cx)`. On `NotConnected` it shows `notify_unreachable("Could not create the agent", NOT_CONNECTED_TEXT, window, cx)`, the notice `start_create` gives without a link. On `NeedRepo` it does what it does today: Settings opens on Source repositories, then the `NEED_REPO_TEXT` notification. Only the compact strip's click reaches these two: the expanded pane's button is disabled then.
    - `open_source_repositories(&mut self, cx)`: the Settings route (`chrome.request_settings_focus(SettingsSection::Repositories, cx)`), shared by the `NeedRepo` branch and the line's click.
    - `pick_repo` calls `set_last_agent_repo_id(repo)` beside `set_last_repo_id(repo)`, which it keeps for the readers of `last_repo_id` (A18).
    - `start_create`, before it spawns the create, sets `self.making_copies = in_a_set(isolation, sandbox, has_source_control, defaults) && new_set_copies(repos) >= 2`, from the same repositories and loaded defaults its wait reads (A24). The flag is read only while `self.creating()`, so a finished or given-up create needs no reset. Its doc says that the line under the header reads it.
    - `new_agent_button(compact, click, paint, cx)` always clicks into `on_new_agent_with(None)`, and draws no `dropdown_menu`. It is disabled while a create runs or when `click.button_disabled(compact)`. Its text and icon take `paint.muted_foreground` when `click.button_disabled(compact)`, and `paint.foreground` otherwise (today's look while loading). Its tooltip, when compact, is `MAKING_COPIES_TEXT` while `self.creating() && self.making_copies`, else `NEW_AGENT_LABEL` as today; when expanded, the sentence when `click.button_disabled(false)`, else none.
    - `new_agent_program_button(picker, enabled, paint, cx)` is disabled also when `!enabled`, where `enabled` is `click.why_not().is_none()`, in both modes: nothing could be made.
    - `picker_menu` goes. `repo_entry` loses `ticked`: no entry is checked now.
    - The module doc tells the label, the chooser, the line, the line while working copies are made, and the compact strip's click.
  - `mod.rs`:
    - `new` also observes `services.connection` (`cx.observe(&services.connection, |_, _, cx| cx.notify())`), beside runtime markers' `services.meta` observe, and keeps the `ConnectionEvent::Dropped` subscription; `ConnectionChanged` notifies the observers.
    - `AgentsPane` gains `making_copies: bool` (`false` in `new`), whose doc says: whether the create in flight makes working copies of two or more repositories.
    - `keep_focus_in_the_list`: with no agent left, New agent's handle while its button is enabled (`!click.button_disabled(compact)`), else `self.focus` (A21).
    - `new_agent_buttons(compact, click, repos_plan, paint, cx)`.
    - `Render` computes the click once. In the expanded mode, under the header, it draws a new `new_agent_note(click, paint, cx) -> Option<AnyElement>`:
      - while `click.why_not()` is some: for `NeedRepo`, a ghost `Button::new(NEW_AGENT_NOTE_ID)`, `.xsmall()`, `.h_auto()`, `accessibility_label(NEED_REPO_TEXT)`, `.text_color(paint.muted_foreground)`, whose child is a wrapping `Label` of the sentence in the same tone, and whose click calls `open_source_repositories`; for `NotConnected`, `Label::new(NOT_CONNECTED_TEXT).id(NEW_AGENT_NOTE_ID)`, `text_xs`, `paint.muted_foreground`, wrapping;
      - else, while `self.creating() && self.making_copies`: `Label::new(MAKING_COPIES_TEXT).id(NEW_AGENT_NOTE_ID)`, `text_xs`, `paint.muted_foreground`, wrapping (A24);
      - else none;
      - each in `px_3` and `pb_2`.

      The expanded header moves into a function of its own, so `render` stays under the lint's length.
    - `repo_choice_id` goes.
    - The module doc's New agent paragraph says: one click with the defaults; the caret's chooser; disabled in the expanded pane, and why; the compact strip's click. Its "so the button never stays disabled" becomes "so a create never keeps the button disabled": the expanded pane disables it while not connected now.
    - The line moves the expanded list down by its height while it shows, without a repository or a connection (or while a create makes working copies). A test in `agents_pane.rs`, `shell_ui.rs`, `region_colors.rs` or `text_scale.rs` that measures the expanded rows of such a model and fails on a position gets a repository in its model (`repo("/path/to/shop-web", 0)`), not new numbers; Step 10 names each one changed so in its commit's body. In `text_scale.rs`, a test that needs a repository gets one through a new `repos` parameter of `open_at` (its other callers pass `&[]`), or through a model of its own; `connected_with_tabs` stays without one, which `new_agent_s_line_stays_in_the_agents_pane_at_the_largest_text` relies on.
- [ ] **Step 7: The guides and the design.**
  - `docs/agent-programs.md`, "New agent": the paragraph says, in the guide's voice:
    - **New agent** makes an agent at once with the runtime's defaults, its program, model, effort, isolation and sandbox, none of them sent (`POST /v1/agents` names only the repository).
    - It makes it on the runtime shown in the Runtime selector, in the repository last chosen in New agent's menu on that runtime, else the runtime's oldest repository with source control, else its oldest repository.
    - When it cannot make an agent, it says why: `Not connected to the daemon` while the app is not connected to the runtime's daemon, `Add a source repository first` while the runtime has no repository. In the expanded pane it is disabled then, with the sentence in its tooltip and on a line under the header; without a repository, that line opens Settings → Source repositories. In the compact pane it stays enabled, and its click shows the sentence (and, without a repository, opens Settings → Source repositories).
    - A held program, or one that cannot run, does not disable it: the daemon makes the agent or says why it cannot.
    - Beside it (under it in the compact pane), a small menu button named `Choose the program and repository for a new agent` opens the menu that chooses. Its items are `New agent with Claude Code`, `New agent with agy` and `New agent with Codex`, the default's ending ` (default)`.
    - A program that can run agents creates under that program (`program` on `POST /v1/agents`). Where there is a choice of repository (several repositories, or the entries [isolation](isolation.md) and [sandboxes](sandboxes.md) add), each such program heads the entries: New agent's repository first, the rest newest first, none of them checked. A choice there is remembered: New agent's next agent is made in that repository.
    - A program that cannot run agents is one disabled item, with its status line under its name and at the end of its accessible name, and is never sent.
    - The menu button is disabled while a new agent is being made, while New agent cannot make one, and while the programs status is not read.
  - `docs/isolation.md`:
    - The opening's "from what you pick in New agent" becomes "from what you pick in New agent's menu", and the sandbox paragraph's "Choose it in Settings or in New agent." becomes "Choose it in Settings or in New agent's menu.".
    - The manual check's "New agent, `<repository>` (Container is the default since check 1)" becomes "New agent's menu, `<repository>` (Container is the default since check 1)".
    - "From then on **New agent** offers the other isolation as a second entry" becomes "From then on New agent's menu (the button beside **New agent**) offers the other isolation as a second entry". The sentence ends with "; **New agent** itself makes the agent with the default". "**New agent** still offers a container" (Docker not ready) becomes "New agent's menu still offers a container".
    - In "Working copies of several repositories", the chat agent's bullet: "the repository chosen in New agent" becomes "the repository New agent makes it in ([New agent](agent-programs.md#new-agent))", and "Past 32 the chosen one and META come first" becomes "Past 32 that one and META come first".
  - `docs/sandboxes.md`: "**New agent** makes each repository's agent with the default's own sandbox. Beside that entry it offers:" becomes "**New agent** makes its agent with the default's own sandbox. Its menu (the button beside it) offers, after each repository's own entry:". "New agent offers none under a Container default" becomes "New agent's menu offers none under a Container default".
  - `docs/workspaces.md`, "app-state.json": after the bullet on `last_repo_id` and `bottom_tool`, a bullet: "`last_agent_repo_id`, the repository last chosen in New agent's menu, where New agent makes the runtime's next agent, is a runtime's value as `last_repo_id` is, in the same places. A file without it starts New agent at the runtime's oldest repository with source control."
  - The design (`docs/superpowers/specs/2026-12-14-working-copies-across-repositories-design.md`), in its own marks; each block replaces the lines quoted before it, as they stand on `main`:
    - In 8.2, "A session's set", item 1: `1. the primary: the repository chosen at New agent (that choice still chooses the runtime, D37);` becomes:

      ```markdown
      1. the primary: the repository New agent makes the agent in. New agent is one click with the runtime's defaults
         [owner, decision 375: "as simple as one click create agent using defaults"], on the runtime shown in the
         Runtime selector: the shown runtime decides and the repository follows from it, so here choosing the
         repository no longer chooses the runtime as D37 has it (coordinator's call). The repository is the one last
         chosen in New agent's menu on that runtime, else the runtime's oldest repository with source control, else its
         oldest repository, which the runtime's default isolation places as usual (coordinator's call, decision 375);
         the menu still chooses another;
      ```
    - In 8.10, the New agent bullet and its one sub-bullet (from `- **New agent:** the flow does not change.` to `(section 8.7) (coordinator's call).`) become:

      ```markdown
      - **New agent:** one click makes the agent at once with the runtime's defaults [owner, decision 375: "as simple as
        one click create agent using defaults"], on the shown runtime and in the repository section 8.2 names. It asks
        nothing.
        - Beside it, a menu chooses the program, the repository, and the isolation or sandbox the runtime offers [owner,
          decision 375: "a nice to have would be allowing user to select runtime/program/model/repos"]: the menu built
          before, behind a caret, as a split button; the runtime stays the Runtime selector's, and the model is later
          work (coordinator's call). No entry is checked [owner, decision 372: "the check is confusing"].
        - The menu's last line says once: `New agents get a working copy of every repository with source control on this
          runtime.` It says so only while the runtime's new agents get a set (section 8.7) (coordinator's call).
        - When it cannot make an agent (not connected to the runtime's daemon, or no repository on the runtime), the
          expanded agents pane draws it disabled with a line saying why, and the compact strip keeps it enabled and says
          why when it is clicked. A held default program does not block it (coordinator's call, decision 375).
      ```
    - In 8.10's table, the row `| New agent picker, under the list | …` becomes `| New agent's menu, its last line | …`, its text unchanged.
- [ ] **Step 8: Run them.** The command of Step 5, then `--test region_colors` and `--test vocabulary`. Expected: PASS.
- [ ] **Step 9: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 10: Commit.** `feat(app): New agent makes an agent in one click, and the menu beside it chooses`

### Task 6: One rule for a new agent's set, the wait by its size, and the chooser's last line

**Files:**
- Create: `crates/app/src/working_copies_vm.rs`; modify `crates/app/src/lib.rs` (`pub mod working_copies_vm;`, in name order)
- Modify: `crates/app/src/view_models.rs` (`in_a_set` moves out as `gets_a_set`; `SET_COPY_TIMEOUT`; `create_wait_placed` gains `copies` and calls `gets_a_set`; `create_wait` passes 1)
- Modify: `crates/app/src/call_vm.rs` (`start_wait` gains `copies`), `crates/app/src/views/call_sheet.rs` (`start` passes `new_set_copies` of the shown runtime's repositories), `crates/app/src/views/record_pane/actions.rs` (`start_agent` passes it too)
- Modify: `crates/app/src/views/agents/mod.rs` (`NEW_AGENT_SET_NOTE_ID`, beside `NEW_AGENT_PROGRAM_ID`), `crates/app/src/views/agents/new_agent.rs` (`start_create`, `new_agent_program_button`, `program_menu`)
- Test: create `crates/app/tests/working_copies_vm.rs`; `crates/app/tests/view_models.rs`, `crates/app/tests/call_vm.rs`, `crates/app/tests/record_pane.rs`, `crates/app/tests/agents_pane.rs`

**Interfaces:**
- Consumes: `AgentDefaults`, `Isolation`, `SandboxChoice`, `SandboxKind`, `MAX_SET_COPIES` (core); `smithagents_client::LONG_OP_TOTAL_TIMEOUT`; `create_wait_placed` with plan 1's P25 branch (`in_a_set`); Task 5's `new_set_copies`, its `start_create` (which calls `in_a_set`), and its chooser (`program_menu` behind `NEW_AGENT_PROGRAM_ID`) with its tests' `with_programs`, `defaults_with`, `connected_with` and `menu_labels`.
- Produces:

```rust
// crates/app/src/working_copies_vm.rs
/// The last line of New agent's chooser.
pub const NEW_AGENTS_GET_A_SET: &str =
    "New agents get a working copy of every repository with source control on this runtime.";
/// Whether a new agent gets a working copy of each repository: its repository has source control,
/// the isolation (`isolation`, else the default; a stored default of `folder` read as `worktree`,
/// a chosen `folder` not) is a worktree, no sandbox (`sandbox`, else the default) is used, and the
/// defaults are loaded.
pub fn gets_a_set(
    isolation: Option<Isolation>,
    sandbox: Option<SandboxChoice>,
    has_source_control: bool,
    defaults: Option<&AgentDefaults>,
) -> bool;
/// [`gets_a_set`] of a new agent made with the runtime's defaults in a repository with source control.
pub fn new_agents_get_a_set(defaults: Option<&AgentDefaults>) -> bool;
// crates/app/src/view_models.rs
/// How long a create allows each working copy of its set: as long as the daemon allows each
/// copy's checkout (its `CHECKOUT_TIMEOUT`), since it makes the copies one after another.
pub const SET_COPY_TIMEOUT: Duration = Duration::from_secs(600);
/// How long New agent waits for a create: `CONTAINER_COMMAND_TIMEOUT` when the agent will be in
/// a container (as today); when it gets a set ([`gets_a_set`]), `copies` × [`SET_COPY_TIMEOUT`]
/// and a minute more, never past the client's `LONG_OP_TOTAL_TIMEOUT`, which cuts every create;
/// `SANDBOX_CREATE_TIMEOUT` when it will be in Docker Sandboxes (as today); else
/// `command_timeout`. Never less than `command_timeout`. `copies` is [`new_set_copies`] of the
/// shown runtime's repositories; below 1 it counts as 1.
pub fn create_wait_placed(
    isolation: Option<Isolation>,
    sandbox: Option<SandboxChoice>,
    has_source_control: bool,
    copies: usize,
    defaults: Option<&AgentDefaults>,
    command_timeout: Duration,
) -> Duration;
// crates/app/src/call_vm.rs
/// How long Start is waited for: a create's wait for `chat`, its set of `copies` with it; the
/// command timeout for `intent`.
pub fn start_wait(
    outcome: OperationOutcome,
    copies: usize,
    defaults: Option<&AgentDefaults>,
    command_timeout: Duration,
) -> Duration;
// crates/app/src/views/agents/mod.rs
pub const NEW_AGENT_SET_NOTE_ID: &str = "new-agent-set-note";
```

`create_wait`, which only the tests call, keeps its signature and passes 1 (its doc says: a set of one copy).

- [ ] **Step 1: Write the failing tests.** In `crates/app/tests/working_copies_vm.rs` (helpers `defaults(isolation, sandbox: Option<SandboxKind>) -> AgentDefaults`, built as `view_models.rs`' `defaults_with`):

```rust
#[test]
fn gets_a_set_follows_the_isolation_and_the_sandbox_chosen_else_the_defaults() {
    let worktree = defaults(Isolation::Worktree, None);
    let folder = defaults(Isolation::Folder, None);
    let container = defaults(Isolation::Container, None);
    let boxed = defaults(Isolation::Worktree, Some(SandboxKind::StrandsBox));
    let docker = defaults(Isolation::Worktree, Some(SandboxKind::DockerSandboxes));
    assert!(gets_a_set(None, None, true, Some(&worktree)));
    assert!(gets_a_set(None, None, true, Some(&folder)), "a stored folder reads as a worktree");
    assert!(!gets_a_set(None, None, true, Some(&container)));
    assert!(gets_a_set(Some(Isolation::Worktree), None, true, Some(&container)), "the worktree entry");
    assert!(!gets_a_set(Some(Isolation::Folder), None, true, Some(&worktree)), "a folder chosen: the daemon refuses it");
    assert!(!gets_a_set(None, None, true, Some(&boxed)));
    assert!(!gets_a_set(None, None, true, Some(&docker)));
    assert!(gets_a_set(None, Some(SandboxChoice::None), true, Some(&docker)));
    assert!(!gets_a_set(None, Some(SandboxChoice::StrandsBox), true, Some(&worktree)));
    assert!(!gets_a_set(None, None, false, Some(&worktree)), "a plain repository");
    assert!(!gets_a_set(Some(Isolation::Worktree), Some(SandboxChoice::None), true, None), "no defaults loaded");
}

#[test]
fn new_agents_get_a_set_under_a_worktree_default_with_no_sandbox() {
    assert!(new_agents_get_a_set(Some(&defaults(Isolation::Worktree, None))));
    assert!(new_agents_get_a_set(Some(&defaults(Isolation::Folder, None))));
    assert!(!new_agents_get_a_set(Some(&defaults(Isolation::Container, None))));
    assert!(!new_agents_get_a_set(Some(&defaults(Isolation::Worktree, Some(SandboxKind::DockerSandboxes)))));
    assert!(!new_agents_get_a_set(None));
    assert_eq!(NEW_AGENTS_GET_A_SET,
        "New agents get a working copy of every repository with source control on this runtime.");
}
```

In `crates/app/tests/view_models.rs`, every call of `create_wait_placed` gains `1` after `has_source_control` (in `a_worktree_agent_waits_as_long_as_a_container`, `a_docker_sandboxes_create_waits_ten_minutes` and its `wait` closure); `create_wait`'s calls do not change. Their assertions stay: a set of one copy waits 660 s, `CONTAINER_COMMAND_TIMEOUT`, as plan 1's wait did. Then plan 1's two pins gain the set's size (A24):

```rust
// in a_worktree_agent_waits_as_long_as_a_container, after its assertions:
    // A stored `folder` default reads as a worktree, as the daemon reads it.
    assert_eq!(
        create_wait_placed(None, None, true, 1, Some(&defaults_with(Isolation::Folder)), t),
        CONTAINER_COMMAND_TIMEOUT
    );
    assert_eq!(SET_COPY_TIMEOUT, Duration::from_secs(600));
    assert_eq!(create_wait_placed(None, None, true, 2, Some(&worktree), t), Duration::from_secs(1260),
        "two copies, one after the other");
    let thirty_three: Vec<Repo> = (0..33).map(|i| repo(&format!("/path/to/shop-{i}"), i)).collect();
    assert_eq!(create_wait_placed(None, None, true, new_set_copies(&thirty_three), Some(&worktree), t),
        LONG_OP_TOTAL_TIMEOUT, "32 copies, and never past the client's bound");
    assert_eq!(create_wait_placed(None, None, true, 3, Some(&worktree), t), LONG_OP_TOTAL_TIMEOUT,
        "the bound already holds at three");
    assert_eq!(create_wait_placed(None, None, true, 0, Some(&worktree), t), CONTAINER_COMMAND_TIMEOUT,
        "at least one copy");
    assert_eq!(create_wait_placed(None, None, true, 2, Some(&worktree), Duration::from_secs(2000)),
        Duration::from_secs(2000), "never less than the command's own timeout");
// in a_create_of_a_container_agent_waits_the_container_timeout:
    assert_eq!(create_wait_placed(Some(Isolation::Container), None, true, 2, Some(&worktree), short),
        CONTAINER_COMMAND_TIMEOUT, "a container's wait does not follow the count");
```

In `crates/app/tests/call_vm.rs`, `start_waits_as_a_create_does` passes `1` to its three calls, its assertions unchanged, and gains (`AgentDefaults::default()` is a worktree with no sandbox):

```rust
    let worktree = AgentDefaults::default();
    assert_eq!(start_wait(OperationOutcome::Chat, 1, Some(&worktree), t), CONTAINER_COMMAND_TIMEOUT);
    assert_eq!(start_wait(OperationOutcome::Chat, 2, Some(&worktree), t), Duration::from_secs(1260));
    assert_eq!(start_wait(OperationOutcome::Chat, MAX_SET_COPIES, Some(&worktree), t), LONG_OP_TOTAL_TIMEOUT);
    assert_eq!(start_wait(OperationOutcome::Intent, MAX_SET_COPIES, Some(&worktree), t), t, "an intent's start makes no agent");
```

In `crates/app/tests/record_pane.rs`, beside `a_start_that_makes_working_copies_waits_as_long_as_new_agent_does` (whose model holds no repository, so its count is 1 and it is unchanged):

```rust
#[gpui_kit::test]
fn a_start_waits_for_each_working_copy_up_to_the_client_s_bound(cx: &mut TestAppContext) {
    // For (2, Duration::from_secs(1260)) and (33, LONG_OP_TOTAL_TIMEOUT): as the test beside it
    // (`start_offered`, a command timeout of 5 s, AgentDefaults::default() loaded), with that many
    // repositories with source control added by Action::RepoAdded (`/path/to/shop-{i}`, as `alpha()`
    // builds one). After start_agent: no notice and the start button still disabled at the wait
    // less 1 s; START_AGENT_SILENT_TEXT at the wait and 1 s more; one agent start.
}
```

In `crates/app/tests/agents_pane.rs`, New agent's own caller:

```rust
#[gpui_kit::test]
fn new_agent_waits_for_each_working_copy(cx: &mut TestAppContext) {
    // Connected, `defaults_with(Isolation::Worktree)`, shop-web and shop-api with source control,
    // a command timeout of 5 s (as `a_container_create_is_not_given_up_at_the_command_timeout`).
    // A click on NEW_AGENT_ID, the create held: still waiting (NEW_AGENT_ID disabled, no notice) at
    // 1,259 s; given up with DAEMON_SILENT_TEXT at 1,261 s.
}
```

In `crates/app/tests/agents_pane.rs` (the chooser opens only with a programs status, so each model is given `with_programs`):

```rust
#[gpui_kit::test]
fn the_chooser_s_last_line_says_new_agents_get_a_working_copy_of_every_repository(cx: &mut TestAppContext) {
    let (web, api) = (repo("/path/to/shop-web", 0), repo("/path/to/shop-api", 1));
    // One repository: program items alone; two: program headings over the entries.
    for (what, repos) in [("one repository", vec![web.clone()]), ("two", vec![web.clone(), api.clone()])] {
        let fake = Rc::new(FakeCommands::default());
        let model = with_programs(connected_with(repos, defaults_with(Isolation::Worktree), None));
        let (window, _state) = open_with_commands(cx, model, &fake, None);
        click(cx, window, NEW_AGENT_PROGRAM_ID); // common::steps' click, menu_entry and menu_open
        assert_eq!(menu_entry(cx, window, NEW_AGENT_SET_NOTE_ID),
            Some((NEW_AGENTS_GET_A_SET.to_owned(), false)), "{what}");
        assert_eq!(menu_labels(cx, window).last().map(String::as_str), Some(NEW_AGENTS_GET_A_SET),
            "{what}: the last line, once");
        click(cx, window, NEW_AGENT_SET_NOTE_ID);
        assert!(menu_open(cx, window), "{what}: the sentence is not an entry");
        assert!(fake.creates.borrow().is_empty(), "{what}");
    }
}

#[gpui_kit::test]
fn the_chooser_says_nothing_of_working_copies_when_new_agents_get_none(cx: &mut TestAppContext) {
    let git = || vec![repo("/path/to/shop-web", 0), repo("/path/to/shop-api", 1)];
    let plain = || git().into_iter().map(|r| Repo { source_control: None, ..r }).collect::<Vec<_>>();
    let docker = AgentDefaults { isolation: IsolationSettings { sandbox: SandboxSettings {
        default: Some(SandboxKind::DockerSandboxes), ..Default::default() },
        ..defaults_with(Isolation::Worktree).isolation }, ..Default::default() };
    for (what, model) in [
        ("a container default", connected_with(git(), defaults_with(Isolation::Container), None)),
        ("a Docker Sandboxes default", connected_with(git(), docker, None)),
        ("no defaults loaded", connected(vec![], git())),
        ("no source control", connected_with(plain(), defaults_with(Isolation::Worktree), None)),
    ] {
        let fake = Rc::new(FakeCommands::default());
        let (window, _state) = open_with_commands(cx, with_programs(model), &fake, None);
        click(cx, window, NEW_AGENT_PROGRAM_ID);
        assert!(menu_open(cx, window), "{what}: the chooser opens");
        assert_eq!(menu_entry(cx, window, NEW_AGENT_SET_NOTE_ID), None, "{what}");
        assert!(menu_entry(cx, window, program_repo_choice_id(AgentProgram::ClaudeCode, 0)).is_some(),
            "{what}: the entries as before");
    }
}
```

- [ ] **Step 2: Run them.** `nice -n 10 cargo test -p smithagents-app --test working_copies_vm --test view_models --test call_vm --test record_pane --test agents_pane`. Expected: FAIL to compile (`working_copies_vm` and `SET_COPY_TIMEOUT` not found; `create_wait_placed` and `start_wait` take one argument more). The `folder` assertion is a pin of plan 1's behaviour, not a failing step: it holds on `main`.
- [ ] **Step 3: Implement.**
  - `working_copies_vm.rs`, with a module doc: "What the app says and sends of an agent's working copies of several repositories".
  - `gets_a_set` is `in_a_set` moved into `working_copies_vm.rs` and made `pub`, with no change to its body; its doc is the one above. Its two callers, `create_wait_placed` and Task 5's `start_create`, call it by its new name.
  - `create_wait_placed` keeps its container and Docker Sandboxes branches, and splits the set from the container, which share one branch on `main`: when in a container, `CONTAINER_COMMAND_TIMEOUT.max(command_timeout)`; else when `gets_a_set(isolation, sandbox, has_source_control, defaults)`, `SET_COPY_TIMEOUT.saturating_mul(u32::try_from(copies.max(1)).unwrap_or(u32::MAX)).saturating_add(Duration::from_secs(60)).min(LONG_OP_TOTAL_TIMEOUT).max(command_timeout)`; else when in Docker Sandboxes, `SANDBOX_CREATE_TIMEOUT.max(command_timeout)`; else `command_timeout`. The cap at 32 is `new_set_copies`' alone. Its doc is the one above. `create_wait` passes 1.
  - The three places that start a chat agent pass the count (A24):
    - `start_create` (`new_agent.rs`) passes `new_set_copies` of the repositories it already reads;
    - `RecordPanel::start_agent` (`views/record_pane/actions.rs`) passes `new_set_copies(self.services.agents.read(cx).repos())`, and its doc says that the wait follows the number of working copies;
    - `start_wait` (`call_vm.rs`) passes `copies` to `create_wait_placed` for `chat`, and the call sheet's `start` (`views/call_sheet.rs`) passes `new_set_copies(self.services.agents.read(cx).repos())`.
  - `new_agent_program_button` computes `set_note = new_agents_get_a_set(intents.agent_defaults()) && agents.repos().iter().any(|r| !r.is_plain())`, and passes it to `program_menu(menu, &choices, default, picker, set_note, &pane, cx)`.
  - `program_menu`, after the programs, adds `.separator()` and a `PopupMenuItem::element` that is `.disabled(true)`. It holds the sentence in a `div` with the id `NEW_AGENT_SET_NOTE_ID`, `Role::Label`, `test_support()`, `aria_label(NEW_AGENTS_GET_A_SET)`, `text_xs`, the menu's `muted`, and wrapping (no `truncate`).
- [ ] **Step 4: Run them.** Same command, then `--test call_sheet`, `--test region_colors` and `--test text_scale`. Expected: PASS (`menu_muted` stays the one counted read; the call sheet's `a_chat_s_start_waits_as_a_create_does` loads a container default, so its wait does not change).
- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 6: Commit.** `feat(app): a create waits by its set's size, and New agent's menu says new agents get a working copy of every repository`

### Task 7: Settings' META line and the close question of an agent with a set

**Files:**
- Modify: `crates/app/src/working_copies_vm.rs` (`META_HOLDS_A_COPY`)
- Modify: `crates/app/src/views/settings/repositories.rs` (`repo_meta_copy_id`; `repo_row` gains `sets_on: bool`), `crates/app/src/views/settings/mod.rs` (re-export `repo_meta_copy_id` beside `repo_meta_tag_id`)
- Modify: `crates/app/src/view_models.rs` (`CLOSE_SET_TEXT`, `close_description`)
- Test: `crates/app/tests/meta_repo.rs`, `crates/app/tests/view_models.rs`

**Interfaces:**
- Consumes: Task 6's `new_agents_get_a_set`; `IntentsState::agent_defaults`.
- Produces:

```rust
// crates/app/src/working_copies_vm.rs
/// Under META's tag in Settings, Source repositories, while new agents get working copies.
pub const META_HOLDS_A_COPY: &str = "Every agent's folder holds a working copy of it.";
// crates/app/src/views/settings/repositories.rs
pub fn repo_meta_copy_id(id: RepoId) -> ElementId; // "repo-meta-copy-{id}"
// crates/app/src/view_models.rs
/// What the close question says of an agent with working copies of several repositories.
pub const CLOSE_SET_TEXT: &str =
    "Its chat tab closes and it leaves the list. Its working copies stay on disk.";
```

- [ ] **Step 1: Write the failing tests.** In `crates/app/tests/meta_repo.rs`, `open_with` takes `defaults: Option<AgentDefaults>` (applied as `Action::AgentDefaultsLoaded`; its callers pass `None`, so every existing test reads as before), and `defaults(isolation)` is built as `view_models.rs`' `defaults_with`:

```rust
#[gpui_kit::test]
fn the_meta_line_shows_only_while_new_agents_get_working_copies(cx: &mut TestAppContext) {
    let repos = vec![repo("/path/to/shop-web"), repo("/path/to/shop-meta")];
    let opened = open_with(cx, repos.clone(), Some(Some(1)), Some(defaults(Isolation::Worktree)));
    assert_eq!(label_of(cx, opened.window, repo_meta_copy_id(repos[1].id)).as_deref(), Some(META_HOLDS_A_COPY));
    assert_eq!(label_of(cx, opened.window, repo_meta_copy_id(repos[0].id)), None, "META's row alone");
    // The same under a container default, and with no defaults loaded: not drawn.
}
```

In `crates/app/tests/view_models.rs`, `the_close_question_says_what_closing_does_to_each_agent` gains:

```rust
let set = Agent { has_set: true, ..worktree_agent(AgentState::Idle) };
assert_eq!(close_description(&set), CLOSE_SET_TEXT);
assert_eq!(CLOSE_SET_TEXT, "Its chat tab closes and it leaves the list. Its working copies stay on disk.");
assert_eq!(META_HOLDS_A_COPY, "Every agent's folder holds a working copy of it.");
```

- [ ] **Step 2: Run them.** `nice -n 10 cargo test -p smithagents-app --test meta_repo --test view_models`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** `close_description`'s no-sandbox arm answers `CLOSE_SET_TEXT` first when `agent.has_set` (a container agent keeps its own text). The Settings section passes `sets_on = new_agents_get_a_set(self.intents.read(cx).agent_defaults())` to `repo_row`, which, under the META tag, draws `Label::new(META_HOLDS_A_COPY)` with the id `repo_meta_copy_id(id)`, `text_xs`, `paint.muted_foreground`, wrapping, when `row.is_meta && sets_on`. If `meta_repo.rs`' window must grow, it grows by a named `META_COPY_LINE_ROOM`, added to every window of the file, with a test that the line fits it, as `operations_settings.rs` does. The line draws in any Settings view whose model has a META row (one repository with source control is META, `effective_meta_repo`) and a worktree default loaded, so a Settings test that measures below Source repositories may move: the full check finds it.
- [ ] **Step 4: Run them.** Same command, then `--test settings_pane`, `--test agent_defaults`, `--test region_colors` and `--test text_scale`. Expected: PASS.
- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 6: Commit.** `feat(app): Settings and the close question say where the working copies are`

### Task 8: The intent editor's list, the view model

**Files:**
- Modify: `crates/app/src/working_copies_vm.rs`
- Test: `crates/app/tests/working_copies_vm.rs`

**Interfaces:**
- Consumes: `Repo`, `RepoId`, `repo_title` (`view_models.rs`).
- Produces:

```rust
// crates/app/src/working_copies_vm.rs
/// The intent editor's list's label.
pub const ALSO_WORKS_IN: &str = "Also works in";
/// META's fixed row: `{name} (META, always included)`.
pub fn meta_row_label(name: &str) -> String;
/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlsoWorksInRow {
    pub repo: RepoId,
    pub label: String,
    pub ticked: bool,
    /// META's row while new agents get a set and the intent does not name it: ticked, and it
    /// cannot be changed.
    pub fixed: bool,
}
/// Each repository of `repos` with source control other than `primary`, in `repos`' order, by
/// `repo_title`, ticked when `chosen` names it. The row of `fixed` (META while the runtime's new
/// agents get a set, else `None`) is ticked and fixed, labelled [`meta_row_label`], while `chosen`
/// does not name it; named, it is an ordinary ticked row, whose tick un-names it.
pub fn also_works_in_rows(primary: RepoId, chosen: &[RepoId], repos: &[Repo], fixed: Option<RepoId>) -> Vec<AlsoWorksInRow>;
/// `chosen` in its order, less every id no row holds.
pub fn still_chosen(chosen: &[RepoId], rows: &[AlsoWorksInRow]) -> Vec<RepoId>;
/// What a tick of `repo` sends: [`still_chosen`], then `repo` added at the end when it was not
/// chosen, or taken out when it was; a fixed row's tick (or no row's) changes nothing.
pub fn with_toggled(chosen: &[RepoId], rows: &[AlsoWorksInRow], repo: RepoId) -> Vec<RepoId>;
```

- [ ] **Step 1: Write the failing tests** (helpers `git_repo(path)` and `plain_repo(path)` with made-up `/path/to/...` paths):

```rust
#[test]
fn the_list_is_the_other_repositories_with_source_control_with_meta_fixed() {
    let (web, api, docs, meta) = (git_repo("/path/to/shop-web"), git_repo("/path/to/shop-api"),
        plain_repo("/path/to/shop-docs"), git_repo("/path/to/shop-meta"));
    let repos = [web.clone(), api.clone(), docs, meta.clone()];
    let rows = also_works_in_rows(web.id, &[], &repos, Some(meta.id));
    assert_eq!(rows, [
        AlsoWorksInRow { repo: api.id, label: "shop-api".into(), ticked: false, fixed: false },
        AlsoWorksInRow { repo: meta.id, label: "shop-meta (META, always included)".into(), ticked: true, fixed: true },
    ]);
    let ticked = also_works_in_rows(web.id, &[api.id], &repos, Some(meta.id));
    assert!(ticked[0].ticked);
    assert!(also_works_in_rows(meta.id, &[], &repos, Some(meta.id)).iter().all(|row| !row.fixed),
        "META as the primary has no row");
    let unfixed = also_works_in_rows(web.id, &[], &repos, None);
    assert_eq!(unfixed[1], AlsoWorksInRow { repo: meta.id, label: "shop-meta".into(), ticked: false, fixed: false },
        "while new agents get no set, META's row is as any other");
    assert!(also_works_in_rows(web.id, &[meta.id], &repos, None)[1].ticked, "ticked when the intent names it");
    assert_eq!(also_works_in_rows(web.id, &[meta.id], &repos, Some(meta.id))[1],
        AlsoWorksInRow { repo: meta.id, label: "shop-meta".into(), ticked: true, fixed: false },
        "a META the intent names is an ordinary ticked row, even while new agents get a set");
    assert_eq!(ALSO_WORKS_IN, "Also works in");
}

#[test]
fn a_tick_adds_at_the_end_or_takes_out_and_drops_only_ids_no_row_holds() {
    // Rows are built from the same `chosen` the tick reads: rows(chosen) =
    // also_works_in_rows(web.id, chosen, &repos, Some(meta.id)), the rows of web's intent: api,
    // docs2 (git), meta, META fixed while `chosen` does not name it. gone = RepoId::new() (no repository).
    // with_toggled(&[meta, gone, api], &rows(&[meta, gone, api]), docs2) == [meta, api, docs2]
    // with_toggled(&[meta, api], &rows(&[meta, api]), api) == [meta]
    // with_toggled(&[meta, api], &rows(&[meta, api]), meta) == [api]   (a named META is unticked)
    // with_toggled(&[api], &rows(&[api]), meta) == [api]               (a fixed row changes nothing)
    // still_chosen(&[gone, api], &rows(&[gone, api])) == [api]
    // The same with META not fixed, unfixed(chosen) = also_works_in_rows(web.id, chosen, &repos, None):
    // with_toggled(&[api], &unfixed(&[api]), meta) == [api, meta]      (META's row ticks as any other)
    // with_toggled(&[meta, api], &unfixed(&[meta, api]), meta) == [api]
}
```

- [ ] **Step 2: Run them.** `nice -n 10 cargo test -p smithagents-app --test working_copies_vm`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** the functions; `repos` with no source control are `Repo::is_plain`. A row is fixed when its repository is `fixed` and `chosen` does not name it (decision 384); `with_toggled` changes nothing for a fixed row's tick, and treats every other row's alike.
- [ ] **Step 4: Run them.** Same command. Expected: PASS.
- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 6: Commit.** `feat(app): the view model of an intent's other repositories`

### Task 9: `Also works in` on the intent's detail

**Files:**
- Create: `crates/app/src/views/intents/repos.rs`
- Modify: `crates/app/src/views/intents/mod.rs` (`mod repos;`, `Busy::Repos`, re-exports of the new ids), `crates/app/src/views/intents/detail.rs` (`detail_screen`)
- Test: `crates/app/tests/intent_detail.rs`, `crates/app/tests/text_scale.rs`

**Interfaces:**
- Consumes: Task 8's `ALSO_WORKS_IN`, `AlsoWorksInRow`, `also_works_in_rows`, `with_toggled`; Task 6's `new_agents_get_a_set`; `effective_meta_repo`, `IntentsState::{feedback_settings, agent_defaults}`, `header_editable`, `IntentCommands::update_intent`, plan 1's `Intent.more_repo_ids` and `Patch.more_repo_ids`.
- Produces:

```rust
// crates/app/src/views/intents/repos.rs (ids re-exported from views::intents)
/// The detail's `In {name}` line.
pub const DETAIL_REPO_ID: &str = "intent-detail-repo";
/// The list's label.
pub const ALSO_WORKS_IN_ID: &str = "intent-also-works-in";
/// A row's box: ("intent-also-works-in-item", the repository's id).
pub fn also_works_in_item_id(repo: RepoId) -> ElementId;
impl IntentsPane {
    /// The rows for an intent in `primary` with `chosen`, from the shown runtime's repositories; META
    /// fixed while the runtime's new agents get a set and `chosen` does not name it.
    pub(super) fn also_works_in_rows_for(&self, primary: RepoId, chosen: &[RepoId], cx: &App) -> Vec<AlsoWorksInRow>;
    /// The label and a box per row; `None` without rows. `tick` runs on a click of an enabled box.
    pub(super) fn also_works_in(&self, rows: Vec<AlsoWorksInRow>, enabled: bool, tick: fn(&mut IntentsPane, RepoId, &mut Window, &mut Context<IntentsPane>), paint: &Paint, cx: &Context<Self>) -> Option<AnyElement>;
}
// crates/app/src/views/intents/mod.rs
pub enum Busy { /* … */ Repos }
```

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/intent_detail.rs` (its own `click`, `label_of`, `is_drawn`, `calls`, `busy`, `changed` and `upsert`; `is_drawn` takes an `ElementId` if it does not yet), with `shop_repos()` (`shop-web`, `shop-api` and `shop-meta` with source control, `shop-docs` a plain folder, at `/path/to/<name>`), `open_detail_in(cx, intent, repos, meta: Option<RepoId>, defaults: Option<AgentDefaults>) -> Opened` (as `open_detail`, with the repositories in the model and, when given, `Action::FeedbackSettingsLoaded(FeedbackSettings { meta_repo_id: meta })` and `Action::AgentDefaultsLoaded(defaults)`; the tests below pass `Some(worktree())`, a worktree default with no sandbox built as `agents_pane.rs`' `defaults_with`, unless they say otherwise, since META is fixed only while new agents get a set and the intent does not name it), and `boxes(cx, window, rows: &[RepoId]) -> Vec<(Option<String>, bool, bool)>` (each box's label, `checked() == Some(true)`, `disabled() == Some(true)`):

```rust
#[gpui_kit::test]
fn the_detail_lists_the_other_repositories_with_meta_ticked_and_fixed(cx: &mut TestAppContext) {
    let (web, api, docs, meta) = shop_repos(); // docs is a plain folder
    let draft = Intent { repo_id: web.id, ..intent("fix-login", IntentState::Draft, Phase::Review) };
    let opened = open_detail_in(cx, &draft, vec![web.clone(), api.clone(), docs.clone(), meta.clone()],
        Some(meta.id), Some(worktree()));
    let window = opened.window;
    assert_eq!(label_of(cx, window, DETAIL_REPO_ID).as_deref(), Some("In shop-web"));
    assert_eq!(label_of(cx, window, ALSO_WORKS_IN_ID).as_deref(), Some(ALSO_WORKS_IN));
    assert_eq!(boxes(cx, window, &[api.id, meta.id]), [
        (Some("shop-api".into()), false, false),
        (Some("shop-meta (META, always included)".into()), true, true),
    ]);
    assert!(!is_drawn(cx, window, also_works_in_item_id(docs.id)));
    assert!(!is_drawn(cx, window, also_works_in_item_id(web.id)));
}

#[gpui_kit::test]
fn a_tick_sends_the_list_with_that_repository_and_moves_on_the_daemon_s_copy(cx: &mut TestAppContext) {
    let (web, api, docs, meta) = shop_repos();
    let gone = RepoId::new();
    let draft = Intent { repo_id: web.id, more_repo_ids: vec![meta.id, gone],
        ..intent("fix-login", IntentState::Draft, Phase::Review) };
    let opened = open_detail_in(cx, &draft, vec![web, api.clone(), docs, meta.clone()], Some(meta.id), Some(worktree()));
    assert_eq!(boxes(cx, opened.window, &[api.id, meta.id]), [
        (Some("shop-api".into()), false, false),
        (Some("shop-meta".into()), true, false),
    ], "a META the intent names is an ordinary ticked row");
    click(cx, opened.window, also_works_in_item_id(api.id));
    assert_eq!(calls(&opened), [IntentCall::Update(draft.id,
        Patch { more_repo_ids: Some(vec![meta.id, api.id]), ..Default::default() })]);
    assert_eq!(busy(cx, &opened), Some(Busy::Repos));
    assert_eq!(boxes(cx, opened.window, &[api.id])[0].1, false, "nothing moves before the daemon's copy");
    let next = changed(&draft, |i| i.more_repo_ids = vec![meta.id, api.id]);
    opened.fake.answer(Ok(next.clone()));
    upsert(cx, &opened, &next);
    assert_eq!(boxes(cx, opened.window, &[api.id])[0].1, true);
    // Unticking the named META un-names it; the planner then adds it as it does to every intent.
    click(cx, opened.window, also_works_in_item_id(meta.id));
    assert_eq!(calls(&opened)[1], IntentCall::Update(draft.id,
        Patch { more_repo_ids: Some(vec![api.id]), ..Default::default() }), "the list without META");
    let last = changed(&next, |i| i.more_repo_ids = vec![api.id]);
    opened.fake.answer(Ok(last.clone()));
    upsert(cx, &opened, &last);
    assert_eq!(boxes(cx, opened.window, &[meta.id]),
        [(Some("shop-meta (META, always included)".into()), true, true)], "fixed again");
    click(cx, opened.window, also_works_in_item_id(meta.id));
    assert_eq!(calls(&opened).len(), 2, "the fixed row's box sends nothing");
}

#[gpui_kit::test]
fn while_new_agents_get_no_set_meta_is_a_row_as_any_other(cx: &mut TestAppContext) {
    let (web, api, docs, meta) = shop_repos();
    let draft = Intent { repo_id: web.id, ..intent("fix-login", IntentState::Draft, Phase::Review) };
    let container = AgentDefaults { isolation: IsolationSettings { default: Isolation::Container,
        ..Default::default() }, ..Default::default() };
    let opened = open_detail_in(cx, &draft, vec![web, api, docs, meta.clone()], Some(meta.id), Some(container));
    assert_eq!(boxes(cx, opened.window, &[meta.id]), [(Some("shop-meta".into()), false, false)]);
    click(cx, opened.window, also_works_in_item_id(meta.id));
    assert_eq!(calls(&opened), [IntentCall::Update(draft.id,
        Patch { more_repo_ids: Some(vec![meta.id]), ..Default::default() })], "its tick sends its id");
    // With no defaults loaded (`None`), META's row reads "shop-meta" too.
}

#[gpui_kit::test]
fn the_list_cannot_be_changed_while_the_intent_cannot(cx: &mut TestAppContext) {
    // A Sent intent naming api: api's box is drawn ticked and disabled; a click sends nothing.
}

#[gpui_kit::test]
fn a_refused_list_says_the_daemon_s_sentence(cx: &mut TestAppContext) {
    // The fake answers FakeIntents::api_error(400, "invalid_repositories", SENTENCE) with plan 1's
    // fixed sentence; label_of(INTENT_ERROR_ID) is that sentence, and the box is not ticked.
}

#[gpui_kit::test]
fn a_runtime_with_no_other_repository_shows_no_list(cx: &mut TestAppContext) {
    // Repositories: web only. Neither DETAIL_REPO_ID nor ALSO_WORKS_IN_ID is drawn. The same for
    // an intent whose repository the runtime does not hold (`intent(..)`'s own `INTENT_REPO`,
    // with web, api and meta in the model).
}
```

In `crates/app/tests/text_scale.rs`, `a_long_meta_row_stays_in_the_intents_pane_at_the_largest_text`: the shell opened as `open_at` opens it, with `intent_commands: Some(Rc::new(FakeIntents::default()))`, a draft intent of `shop-web`, the repositories `shop-web`, `shop-api` and META, whose path ends in `"shop-meta-".repeat(12)`, the feedback settings naming META, and a worktree default loaded (`Action::AgentDefaultsLoaded`), so that META's row is the long fixed one; at `LARGEST`, after `RailEntry::Intents` and the intent's card (`intent_card_id`) are clicked, every painted text of `also_works_in_item_id(meta.id)` lies inside `DETAIL_SCROLL_ID`'s bounds horizontally.

- [ ] **Step 2: Run them.** `nice -n 10 cargo test -p smithagents-app --test intent_detail --test text_scale`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
  - `repos.rs`: `also_works_in_rows_for` reads `services.agents`' `repos()` and META as `effective_meta_repo(feedback_settings().and_then(|s| s.meta_repo_id), repos)`, and passes META as `fixed` only while `new_agents_get_a_set(intents.agent_defaults())` (A10), else `None`; `also_works_in_rows` leaves a META that `chosen` names unfixed (decision 384). `also_works_in` draws a `v_flex` (`gap_1`) holding the label (`ALSO_WORKS_IN_ID`, `text_xs`, `paint.muted_foreground`) and, per row, a `Checkbox::new(also_works_in_item_id(row.repo))`, `.small()`, `.checked(row.ticked)`, `.disabled(!enabled || row.fixed)`, `.text_color(muted when disabled, else paint.foreground)`, `.accessibility_label(row.label)`, with a `Label` of `row.label` as its child (it wraps), and, when enabled and not fixed, `.on_click` calling `tick`.
  - `detail.rs`: a `detail_repos(intent, paint, cx) -> Option<AnyElement>` drawn in the scrolling column after `polish_state`, before the body: `None` when the shown runtime does not hold the intent's repository or there is no row (A10); else `In {name}` (`DETAIL_REPO_ID`, `text_xs`, muted, `truncate`; the name `repo_title` of the intent's repository) over `also_works_in(rows, header_editable(intent) && self.busy().is_none(), IntentsPane::tick_more_repo, …)`. `tick_more_repo(repo, window, cx)` finds the detail's intent, computes `with_toggled(&intent.more_repo_ids, &rows, repo)`, does nothing when it equals `still_chosen(&intent.more_repo_ids, &rows)` (a fixed row), logs `tracing::debug!(count = list.len(), "an intent's other repositories sent")`, and sends `Patch { more_repo_ids: Some(list), ..Default::default() }` with `self.command(Busy::Repos, …, |_, _, _, _| {}, window, cx)`.
  - `mod.rs`: `Busy::Repos` (doc: "the intent's other repositories"). The two `match key` in `mod.rs` (the timeout in `command`, the error's text in `finish`) fall to `_`, which is what `Repos` needs: the command timeout, and `intent_error_text`, which shows the daemon's sentence for `invalid_repositories` (`intent_code_text` has no row for that code), as `a_refused_list_says_the_daemon_s_sentence` expects.
- [ ] **Step 4: Run them.** Same command, then `--test region_colors`. Expected: PASS.
- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 6: Commit.** `feat(app): an intent's detail chooses the other repositories it works in`

### Task 10: `Also works in` on the create screen

**Files:**
- Modify: `crates/app/src/views/intents/mod.rs` (`IntentsPane.picked_more`), `crates/app/src/views/intents/create.rs` (`pick_repo`, `choose_kind`, `created`, `create_screen`, a new `tick_new_repo`)
- Test: `crates/app/tests/intent_create.rs`

**Interfaces:**
- Consumes: Task 9's `also_works_in_rows_for`, `also_works_in`, `also_works_in_item_id`; Task 8's `still_chosen`, `with_toggled`; plan 1's `CreateIntentRequest.more_repo_ids`.
- Produces: `IntentsPane.picked_more: Vec<RepoId>` (the other repositories ticked on the create screen, in the order ticked; cleared with `picked_repo`).

- [ ] **Step 1: Write the failing tests** in `crates/app/tests/intent_create.rs` (with `open_in(cx, repos, meta)` as `open`, loading the feedback settings when `meta` is given, and a worktree default with no sandbox, so that META's row is the fixed one):

```rust
#[gpui_kit::test]
fn a_new_intent_is_sent_with_the_repositories_ticked(cx: &mut TestAppContext) {
    // web (the repository the screen starts on), api, meta stored as META. The list shows api
    // unticked and meta ticked and fixed. Tick api, type "make it faster", choose Bug:
    // calls == [IntentCall::Create(CreateIntentRequest { repo_id: Some(web.id),
    //     kind: Some(IntentKind::Bug), seed: SeedInput::Text("make it faster".into()),
    //     more_repo_ids: vec![api.id] })].
}

#[gpui_kit::test]
fn a_repository_picked_as_the_intent_s_own_leaves_the_ticked_ones(cx: &mut TestAppContext) {
    // Tick api, then pick api in the repository menu (create_repo_item_id): api's box is not drawn,
    // web's is, unticked. Pick web again: api's box is drawn unticked. A create sends
    // more_repo_ids: vec![].
}

#[gpui_kit::test]
fn the_ticks_are_cleared_with_the_text_after_a_create(cx: &mut TestAppContext) {
    // Tick api, create, answer the create: back on the create screen, api's box is unticked.
}
```

- [ ] **Step 2: Run them.** `nice -n 10 cargo test -p smithagents-app --test intent_create`. Expected: FAIL at run time (no box is drawn on the create screen): `CreateIntentRequest.more_repo_ids` is on `main` already, `also_works_in_item_id` is Task 9's, and `open_in` is test code built from what exists.
- [ ] **Step 3: Implement.** `create_screen` draws, after the repository line, `also_works_in(rows, self.busy().is_none(), IntentsPane::tick_new_repo, …)` for `create_repo(cx)` with `picked_more` (nothing without a repository). `tick_new_repo` sets `picked_more = with_toggled(&picked_more, &rows, repo)` and logs `tracing::debug!(count, "a new intent's other repositories")`. `pick_repo` removes the picked repository from `picked_more`. `choose_kind` sends `more_repo_ids: still_chosen(&picked_more, &rows)` and adds `more = n` to its `creating an intent` line. `created` clears `picked_more` where it clears `picked_repo`.
- [ ] **Step 4: Run them.** Same command, then `--test region_colors` and `--test text_scale`. Expected: PASS.
- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 6: Commit.** `feat(app): a new intent chooses the other repositories it works in`

### Task 11: The guides

**Files:**
- Modify: `docs/isolation.md` (the section "Working copies of several repositories", with an anchor on its "Left out, or refused" paragraph and that paragraph's "The chosen repository"), `docs/plugins.md` ("An agent's files and changes"), the design `docs/superpowers/specs/2026-12-14-working-copies-across-repositories-design.md` (8.10's META row, its `unreadable` copy, and New agent's line while a set is made)

**Interfaces:**
- Consumes: what Tasks 1 to 10 built. The quoted texts are the Texts table's. Task 5 already wrote New agent's one click into `docs/agent-programs.md`, `docs/isolation.md`, `docs/sandboxes.md`, `docs/workspaces.md` and the design.

- [ ] **Step 1: `docs/isolation.md`.** In the section's bullet on which repositories, "the other repositories the intent names (at most 30)" becomes "the other repositories the intent names (its **Also works in** list in the app; at most 30)" (`more_repo_ids` is already named in the next sentence). The paragraph that begins "**Left out, or refused.**" gains `<a id="left-out-or-refused"></a>` before its bold words, and its "The chosen repository is never left out: its own trouble refuses the agent." becomes "The repository New agent makes it in is never left out: its own trouble refuses the agent." (as Task 5 rewords the chat agent's bullet above it). The section ends with `<a id="working-copies-in-the-app"></a>**In the app.**` and, in the guide's voice, with the made-up names:
  - New agent's menu (the button beside **New agent**) ends with "New agents get a working copy of every repository with source control on this runtime." while the runtime's new agents get them (its default isolation is a worktree, with no sandbox), and not otherwise; **New agent** itself makes its agent with them, each that can join ([Left out, or refused](#left-out-or-refused)). While its agent's working copies of two or more repositories are being made, the line under the pane's header (in the compact pane, New agent's tooltip) says "Making a working copy of each repository…";
  - an intent's New intent screen and its detail show, under its repository, **Also works in**: each other repository with source control on this runtime, with a box. Ticking one adds it to the intent's working copies at its next start. While the runtime's new agents get working copies and the intent does not name it, the META repository's row reads "shop-meta (META, always included)", is ticked and cannot be changed: META joins each start when it can be used ([Left out, or refused](#left-out-or-refused)). A META the intent names shows as an ordinary row that can be unticked, which leaves META to join as it does for every intent. While new agents get no working copies, it is a row like the others. The list can be changed whenever the intent's title and kind can, between starts too, and the daemon's answer moves the box. Past 30, the daemon's sentence says so;
  - Files shows each working copy's folder at the top with a repository icon;
  - Changed files has one section per working copy, in the set's order, headed like "shop-web · Against main", each with its files and its own "Only the first 1,000 changed files are shown."; a copy with none says "No changes yet.", one read past its time "Took too long to read. Press ↻ to try again.", one whose folder is gone "This working copy is no longer on disk.", one git could not read "This working copy could not be read."; the panel's title counts the files of all of them;
  - Settings → Source repositories adds, under the META repository's tag, "Every agent's folder holds a working copy of it." while new agents get working copies; it holds one when it can be used ([Left out, or refused](#left-out-or-refused));
  - closing such an agent asks with "Its chat tab closes and it leaves the list. Its working copies stay on disk.".
- [ ] **Step 2: `docs/plugins.md`.** "When the app reads" keeps its sentences; a new bullet after it, `**What the app draws:**`, says that Changed files draws one section per entry of `copies` for an agent with working copies of several repositories, headed by its name and base, with its `timed_out`, `gone` and `unreadable` sentences, and an agent's one copy as one list otherwise; that Files marks each working copy's folder at the top; and links [the isolation guide](isolation.md#working-copies-in-the-app).
- [ ] **Step 3: The design's META row, its `unreadable` copy, and New agent's line while a set is made** (A10, A6, A24), in the design's own marks; each block replaces, or follows, the text quoted before it, as it stands after Task 5:
  - In 8.10's table, after the row Task 5 made, ``| New agent's menu, its last line | `New agents get a working copy of every repository with source control on this runtime.` |``, the row ``| New agent, while its create makes working copies of two or more repositories (the line under the pane's header; the compact strip's tooltip) | `Making a working copy of each repository…` |``.
  - In 8.10's intent editor, the sub-bullet ``META's row is ticked and cannot be changed: `shop-meta (META, always included)`.`` becomes:

    ```markdown
      - META's row is ticked and cannot be changed, `shop-meta (META, always included)`, while the runtime's new agents
        get a set (section 8.7) and the intent does not name it; otherwise it is a row like the others. Ticking it names
        META in the list, where it is in the set once (section 8.2); unticking a META the intent names un-names it, and
        META then joins as it does for every intent, left out when it cannot be used (coordinator's call).
    ```
  - In 8.10's table, `| Its META row |` becomes `| Its META row, while new agents get a set and the intent does not name it |`, its text unchanged.
  - In 8.10's Changed files, after the bullet ``A copy with no changes shows `No changes yet.` under its heading.``, a bullet: ``A copy git could not read (`unreadable`, section 8.9) shows `This working copy could not be read.` under its heading (coordinator's call, decision 376).``
  - In 8.10's table, after the row ``| A copy whose folder is gone | `This working copy is no longer on disk.` |``, the row ``| A copy git could not read | `This working copy could not be read.` |``.
- [ ] **Step 4: Check the words.** `nice -n 10 cargo test -p smithagents-app --test vocabulary`, and the app's tests that read the guides (`--test fields_guide --test monitors_guide`). Expected: PASS. No test reads `docs/isolation.md`'s anchors or `docs/plugins.md`'s link to it (`monitors_guide`'s `links` reads only `](#…)` in its three guides), so check by hand that `docs/isolation.md` holds `<a id="working-copies-in-the-app"></a>` once and `<a id="left-out-or-refused"></a>` once (`grep -c`). The guides name no decision, plan, task, branch or review item (the design keeps its own marks); no home path.
- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.
- [ ] **Step 6: Commit.** `docs: working copies in the app, in the isolation and plugins guides, and the design's META row, unreadable copy and New agent's line`

## Coverage of the design

- 8.10, by part:
  - **New agent.** Decision 375 overtakes "the flow does not change": Task 5 makes it one click, with today's menu as the chooser behind its caret, and amends the design's 8.2 and 8.10 to say so; Task 6 puts the sentence on the chooser's last line. Decision 383's wait by the set's size and New agent's line while a set is made: Tasks 5 and 6 (A24).
  - **The intent editor:** Tasks 8, 9 and 10 (the list, META's row, editable whenever the intent is; a META the intent names can be unticked, decision 384).
  - **Files:** Task 4.
  - **Changed files:** Tasks 1 and 2: a section per copy in the set's order, its heading, its files and cut line, `No changes yet.`, the title's sum; the four occasions of reading unchanged.
  - **Settings, and the close question:** Task 7.
  - **The texts table:** the Texts above, each in a test.
  - **The guides:** Task 11, and Task 5 for New agent (`docs/workspaces.md` needs nothing more than plan 1's sentence).
- 8.2's editing "between starts too": Task 9 (`header_editable` covers a complete intent). 8.7's "new agents get a set": Task 6's `gets_a_set`, used by the wait, the chooser's sentence, Settings and META's fixed row.
- Decision 375's must-have and its addendum (one click with the defaults on the shown runtime; its repository the last chosen in the menu, else the oldest with source control, else the oldest; disabled with a sentence when not connected or without a repository, the compact strip saying it on click; a held default program never blocks it): Task 5. Its nice-to-haves (choosing the model, fewer repositories, adding one to a live agent) are parked (A23).
- Decision 366, for a worktree agent with a set: Files browses the set (the daemon's root lists the copies; Task 4 marks them) and Changed files has a section per copy (Task 2); both follow the selected agent as today. Container and Strands Box agents keep `Not available yet for an agent in a container or a sandbox.` here.
- Plan 1's P26 (the interim fold) ends in Task 2, and P33 (`ChangesListing` off the wire) in Task 3.

## After the last task

- `git diff --stat main...HEAD` shows no migration, no change to `PROTOCOL` (`crates/core/src/lib.rs` untouched), and no daemon or client code changed but `crates/core/src/agent_files.rs`' derive and doc strings (`ChangesListing`'s doc line, `CopyChanges`' two).
- The coordinator looks at the first bundle, at 100% and 150% text, in both themes:
  - New agent's one click, its line while it makes working copies of two repositories, and its chooser with two repositories;
  - New agent with no repository: disabled with its line in the expanded pane; enabled in the compact strip, its click showing the notification (A19);
  - an intent's detail with three repositories;
  - an agent with a set in both panels.
