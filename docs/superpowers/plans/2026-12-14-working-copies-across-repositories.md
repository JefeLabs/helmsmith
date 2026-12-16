# Working Copies Across Repositories, Plan 1: the Daemon's Sets for Worktree Agents, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-14.** Written against `main` at `a336d024`, and both pre-flights read `main` at `7b08f28d` (automatic intents merged; `PROTOCOL` and the migrations unchanged) (`PROTOCOL` 23; migrations up to `0023_prompt_operations.sql`). Not built. Migration `0024`; `PROTOCOL` goes to the number on `main` plus one, which the coordinator sets again after the rebase (Task 2). This is the FIRST of four plans for project 1 of the multi-repository work, "working copies across repositories". It is the daemon's side for worktree agents with no sandbox: the store, the layout on disk, which repositories, the session, the names, making a set, where the program runs and its brief, every reader of an agent's one repository, the wire, and closing as it is today. It changes the app only where the wire forces it (Task 2: the Changed files panel reads the new answer folded into today's) and where a set's making takes longer (Task 9: New agent waits for a worktree agent as long as for a container's).
>
> **Plan 2, the app (design section 8.10), holds:** (1) New agent's sentence under the picker's list, `New agents get a working copy of every repository with source control on this runtime.`, shown only while the runtime's new agents get a set; (2) the intent editor's `Also works in` list under `Repository` (the runtime's other repositories with source control, each with a box; META's row ticked and fixed, `{name} (META, always included)`), editable whenever the intent is, between starts too, sent as `more_repo_ids` on create and patch; (3) Files: a root folder that names one of the agent's `working_copies` drawn with a repository icon, for an agent with `has_set` only; (4) Changed files: one section per copy in the set's order, headed `{name} · Against {base}`, its files and its own cut line, `No changes yet.` for a copy with none, `Took too long to read. Press ↻ to try again.` for `timed_out`, `This working copy is no longer on disk.` for `gone`, the title's count the sum of the copies'; it replaces Task 2's fold and its model, `ChangesListing`, leaves the wire then; (5) Settings, Source repositories: META's row adds `Every agent's folder holds a working copy of it.`; (6) the close question of an agent with `has_set`: `Its chat tab closes and it leaves the list. Its working copies stay on disk.`; (7) the app's log for these (counts and codes); (8) the guides' "In the app" sentences for all of it, the list's label `Also works in` among them (plan 1's guide says "the other repositories the intent names").
>
> **Plan 3, the sandboxes' sets (design section 8.12), holds:** (1) Docker Sandboxes worktree agents get the whole set: the primary in clone mode as built, each other repository an extra workspace `PATH:/sources/<name>:ro`, cloned inside at `~/repos/<name>` and switched to the unit's branch, a lost clone made again from `refs/sandboxes/<name>/<branch>` or the branch, each other clone's branch brought back after each turn by a thin bundle (verified, fetched, moved under the primary's rules), the adapter's file keeping `last_fetch` and `moving_to` per repository, rows with no path and no entry, `removed_at` when the sandbox is removed, the removal deleting `refs/sandboxes/<name>/` in every repository of the set, and the refusal `This intent has working copies on this computer that hold its branches, so a sandbox's commits could not be put on them. Start it without Docker Sandboxes, or make a new intent.`; (2) Strands Box agents get the set the same way once R-M5 is recorded: the box's project is the unit's `worktree/`, `git_grant` once per copy from the rows, the branch in a folder of its own (`intent/<8 hex>/<slug>`, `agent/<8 hex>/<name>`), the refusal `This intent's working copies are on {branch}, a branch a container or sandboxed agent cannot be limited to. Start it as a worktree agent, or make a new intent.`, the refusal of `extensions.worktreeConfig` and `extensions.refStorage`, and the daemon's guarded git (`GIT_DIR`, `GIT_COMMON_DIR`, `GIT_WORK_TREE` from the rows) in a unit any boxed agent worked in; (3) the briefs that name each copy for those agents; (4) the guard of the two panels (design 8.12, decision 366): in a copy any container or Strands Box agent has worked in, the daemon's git for Files and Changed files reads no attributes from the copy and runs no filter, diff driver or text conversion, with a test that a driver planted through the copy's `.gitattributes` never runs; (5) Files and Changed files opened for Strands Box agents on that guard, following the selected agent and browsing its whole set as a worktree agent's do (in plan 1 they stay unavailable for sandboxed agents, as today).
>
> **Plan 4, container sets (design section 8.12), after R-M6, holds:** a new container agent's `mounts` form (a column naming `clone` or `mounts`; every reader that forks on `is_container` reads it), its copies made on this computer as a worktree agent's, its turn mounting `worktree/` at `/work` and each repository's git folder read-only with the four grant folders over it read-write, every mount from the rows, the user `1000:1000` and its Linux refusal, Deliver and the status one-shot once per copy with commits past its base, the refusal of a later worktree agent without a sandbox in such a unit (`This intent's working copies were worked on in a container, so only a container or sandboxed agent can take them up. Make a new intent to work without one.`), the daemon's guarded git in such copies, `works_on_host` true for a `mounts` agent, its brief naming `/work/<repo>`, Files and Changed files opened for container agents on plan 3's guard, browsing the agent's whole set (design 8.12, decision 366); or, if R-M6 fails, the fallback the design names (read-only main checkouts, a clone of each inside, commits fetched back after each turn), with the design back to the owner.
>
> **Not in any of the four:** decision 355's removal at close and the cleanup routine (section 8.11): its own plan, which needs no migration (`last_used_at`, `kept_json` and `removed_at` are in `0024`). Nor is design 8.6's refusal of a switch of isolation, sandbox or runtime for an agent with a set: no such switch exists on `main` (`AgentPatch` holds the model and the thinking level), so the plan that adds the switch carries its refusal.
>
> **Beside the two branches being built.** `feat/automatic-intents` (merged into `main` after `a336d024`, at `7b08f28d`: a build from today's `main` already has its side of these files) edits `docs/plugins.md` (Task 6 here rewrites the "An agent's files and changes" part and the routes table's `changes` row; that branch edits the operation editor's parts). `feat/agent-programs-in-the-app` (app-only) edits `crates/app/src/shell_state/domains.rs` (its `Agent` literal gains the three members in Task 2) and `crates/app/tests/intent_vm.rs` and `crates/app/tests/common/intents.rs` (their `Intent` literals gain `more_repo_ids` in Task 3). Neither changes `PROTOCOL`, a migration or a generated wire file. Each later merge keeps both sides of each file; a literal the other branch added is given the new members after the merge (the compiler names it); the generated files are generated again after the merge, never merged by hand.

**Goal:** Every new worktree agent with no sandbox, of an intent or of a chat, works in one folder per unit of work (`<home>/worktrees/intent-<id>/worktree/` or `session-<id>/worktree/`) holding one git worktree of each repository of its set, on one branch name, with every reader of an agent's repository reading the set, while every agent that gets no set (folder, container and sandboxed agents, and every agent made before) works exactly as today.

**Architecture:** One migration (`0024_working_copies.sql`) adds `work_sessions`, `working_copies` and four columns. The core gains two ids, `AgentCopy`, the members `Agent.work_session_id`, `Agent.working_copies`, `Agent.has_set` and `Intent.more_repo_ids`, and the per-copy changes answer. The store fills `Agent.working_copies` on every read of an agent (its unit's live rows, or one entry built from its row), so every answer and event agrees. A new module, `crates/server/src/working_copies/`, holds the pure rules (which repositories, in what order, the copies' names, the unit's branch, the refusals and their sentences); a new service file, `crates/server/src/service/sets.rs`, decides a set, reserves the name, makes the copies one repository at a time under each repository's git lock, takes back what it made on a failure, and saves the agent, its session and its copies in one transaction. `create_agent_at` sends a chat agent of a repository with source control there (Task 9); an intent's start plans the set, composes the brief from it, and makes it (Task 10). The readers (Files, Changed files, record links, `repo_in_use`, the container branch choice, the disk floor, the turn's end) learn the rows before any agent has one (Tasks 6 and 7).

**Tech Stack:** Rust stable, edition 2021; tokio, futures, sqlx/SQLite (JSON1), serde, serde_json, schemars (core's `schema` feature), axum, thiserror, tracing, uuid, chrono, all already in the crates that use them; `tools/contractgen` for the generated wire files. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-12-14-working-copies-across-repositories-design.md` (committed beside this plan on `feat/working-copies-across-repositories`, from the design branch's `5496da95`): sections 8.1 to 8.9 and 8.11 whole, 8.12's "Plain (non-git) repositories", "An intent whose agent gets no set" and "Remote runtimes", 8.13's constraints, and 11. Read with it: `docs/isolation.md`, `docs/workspaces.md`, `docs/plugins.md` ("An agent's files and changes"), `docs/superpowers/specs/2026-11-27-folder-mode-design.md` (a plain repository's agent).

## Global Constraints

- **Words.** A **Workspace** is the app's grouping of runtimes, never a "Space", and it never "runs" anywhere; a **runtime** is where a daemon runs and manages its agents. The daemon and the core never name a Workspace: `crates/server/tests/vocabulary.rs` fails on any line of `crates/server/src` or `crates/core/src` that says "workspace" (except "Cargo workspace"), so the daemon's META sentence says "this runtime's META repository" (Decision P3). A **unit of work** is an intent or a session; a **set** is the unit's working copies; a **working copy** (a "copy") is one git worktree of one repository in the unit's `worktree/` folder. The product is SmithAgents.
- **No real-program runs.** A real run of `claude`, `agy` or `codex` spends the owner's money, so no test, check or step runs one.
  - Every test daemon passes `--claude-bin`, `--agy-bin` and `--codex-bin`.
  - Never clear `SMITHAGENTS_NO_PROGRAM_LOOKUP` or `SMITHAGENTS_NO_MISE_INSTALL`.
  - No `#[ignore]` test would run a real program.
  - No test runs a real `gh`, `mise`, `work`, `workbrokr`, `docker`, `sbx` or `box`.
  - Tests may run git in scratch repositories under a temporary folder, with `GIT_CONFIG_NOSYSTEM=1` and no global configuration. The tests' own git runs through `common::scratch_git` and `common::git` (Task 2), which set that. The daemon's git in every new test binary of this plan (`agent_copies.rs`, `working_copy_git.rs`, `set_files.rs`, `session_sets.rs`, `intent_sets.rs`) is the wrapper of `common::sets::daemon_git()` (Task 2), which every fixture there calls first: World's export line, then `exec` of the real git, set once per binary with `git::set_program` so that detached tasks run it too, and a loud panic when something set the program first. Where a test runs the daemon's git in its own task, `common::agent_files::World`'s stand-in (`git::with_git_program`) still overrides it. A test this plan adds to, or changes in, an existing binary keeps that binary's git as it is on `main` (Decision P21).
  - Agents in tests run on the tests' fake harnesses. A stand-in program a test writes starts with `#!` and has its guard line (one line holding both `STAND_IN_WARM_UP` and `exit`) within its first five lines, and is warmed only through `smithagents_test_support::warm`.
- **Never move or rename a folder an agent uses.** Never delete a working copy except as the design says (a failed creation takes back only what it made; the folder of a `New` or `Remake` copy it made, free before it began, goes whole, as a stopped checkout's folder does today; the branch git made for a copy whose add then failed is deleted too). No code walks a unit folder to find copies, and no code deletes a unit folder recursively.
- **A set never crosses runtimes**, and a person's own folder (a plain repository or a main checkout) is never put in a set.
- **The daemon's log, and any error sent on the wire,** holds no path, no repository's remote URL, no token and no branch name a person typed beyond what the design's sentences show. A set's refusal is logged as `refused: {code}`, its code alone; its sentence names a repository by its folder's name and a place by `worktrees/<unit>/worktree/<folder>`, never a full path. The app's log holds counts and codes only.
- **Migrations are immutable once run.** This plan adds `crates/server/migrations/0024_working_copies.sql` and no other, written once in Task 1, and never edits an earlier one.
- **Every sentence a person reads is the design's, or one the plan's decisions write** (the Texts table below, quoted exactly). Use Workspace and runtime as the vocabulary has them. Guides and comments name no decision, plan, task, branch or review item.
- **The repository is public:** no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs. Use the design's made-up names (`shop-web`, `shop-api`, `shop-meta`); paths in docs are `/path/to/...` or `<home>/...`.
- **Agents that build this never install system software** (no `brew`, Xcode or global `rustup update`) and never run a global tool install. `unsafe` stays forbidden.
- **What gets no set stays as it is.** A folder agent (a plain repository), a container agent, a sandboxed agent (Strands Box or Docker Sandboxes) and every agent made before `0024` keep today's folder, branch, brief (but for Task 8's one added sentence, only for an intent that names other repositories), turn, Files, Changed files (one copy, read as today), close and Deliver. They gain only a session row (an agent with no intent) and one `working_copies` entry built from their row.
- **The layout** (design 8.1): a unit's folder is `<home>/worktrees/intent-<IntentId>` or `<home>/worktrees/session-<WorkSessionId>`, the id written with hyphens as `containers/<agent id>` writes it; `worktree/` in it holds the copies; a copy's folder is `worktree/<name>`. `agents.worktree_path` of an agent with a set is the unit's `worktree/` folder; its `repo_id` and `branch` are the primary copy's.
- **Limits.** At most 32 copies in a set (`MAX_SET_COPIES`); at most 30 repositories named in `more_repo_ids` (`MAX_MORE_REPOS`). An intent's copies are on `intent/<slug>`, or `intent/<slug>-<first 6 hex of the IntentId>` when any repository of the set has that branch or any agent row of one of them (closed ones included) holds it; a session's on `agent/<name-slug>-<first 8 hex of the AgentId>`. A copy's name is its repository folder's last name ("repo" when the path has none); of two in one set equal without case, the one added later (by `created_at`, then id) gets `-<first 8 hex of its RepoId>`; a stored name never changes.
- **Lock order** stays: a repository's git lock, then the repositories' lock, then the creation lock. A set takes no two repositories' git locks at once and never holds the creation lock while a checkout runs. A failure under the creation lock returns its error out of `with_create_lock` first; the set's take-back runs after that lock is dropped, taking one repository's git lock at a time.
- **The wire.** `smithagents_core::PROTOCOL` rises once, in Task 2, to the number on `main` plus one, which the coordinator sets again after the rebase, with a history line beside the constant. A new wire type is ONE line in `wire_types!` (`tools/contractgen/src/lib.rs`), in name order; the TypeScript template there is edited by hand beside its neighbours. A task that changes a wire type or a route runs `cargo run -p contractgen -- generate`, commits the three generated files (`crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`) and sees `cargo run -p contractgen -- check` exit 0. Never edit a generated file by hand; never run `node`.
- **Literal sweeps.** `Agent` gains three members (Task 2), `Intent` one, `CreateIntentRequest` one and `Patch` one (Task 3). Every struct literal gains them: `work_session_id: None, working_copies: Vec::new(), has_set: false`; `more_repo_ids: Vec::new()`; `more_repo_ids: Vec::new()` (create); `more_repo_ids: None` (patch; a literal with `..Default::default()` needs nothing). The compiler names every one, those the two branches above add included. A test that compares an agent read back from the store with a literal it wrote expects the literal with `working_copies` filled as Task 2's `expected_copies` helper fills it.
- **The lints.** The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) are kept as warnings and counted; this plan never raises the count (the builder reads it on the commit it starts from), and each task's report gives it before and after. Code outside tests has no `.unwrap()` and no `.expect()`; a helper in a `tests/` file never calls them (it returns a `Result` the test unwraps, uses `unwrap_or_else(|e| panic!("…: {e}"))`, or sits in a `#[cfg(test)]` module); every public function returning a `Result` has a `# Errors` section; no new function is over about 100 lines (split it into named helpers).
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, run in the foreground with the longest timeout available and judged by `cargo test exit 0` and the three other exits it prints (clippy, fmt, themegen), never by adding up pass counts. If it prints `GATE BUSY` (exit 75), run the very same command again, as often as it says so. Three unclean runs in a row: stop and report BLOCKED. No test `smithagentsd` may be left running. (Where the coordinator's dispatch says the builder does not run the full check, the builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates it touched, and the coordinator runs the gate on the commit.)
- **One commit per task**, message in the style of `git log` (`feat(server): …`, `fix(app): …`, `docs: …`), with a body that says what changed and why, ending with the co-author trailer your session gives. Never push, never open a pull request, never run `gh`, never merge, never force, never amend, never `git reset --hard`, never a bare `git stash`.

## Texts

Every sentence below is quoted exactly where it is used. "Design" marks the design's words; "Plan" marks a sentence this plan writes (its decision is named).

| Where | Text | From |
|---|---|---|
| An intent's agent with a set, its system append (`brief::set_append`) | `You work in a folder that holds one working copy of each repository of this intent. Each is a git worktree on a branch of its own: {list}. {meta_sentence} Each repository may have its own instructions (CLAUDE.md, AGENTS.md): read a repository's before you change it. Run git inside a repository's folder. Satisfy every acceptance criterion in the intent you are given. In each repository you change, commit your work on its branch, and open its pull request when you are done; leave the repositories you did not change as they are. Check `git remote` in each: a GitHub remote is not required, and where a repository has none, leave the commits on its branch, skip its pull request, and say so.` | Design 8.6 |
| `{list}`, one entry per live copy, joined by `, ` | `{name} (branch {branch}, from {base})`, e.g. `shop-web (branch intent/fix-login, from main)` | Design 8.6; the joining, Plan (P12) |
| `{meta_sentence}` for an intent, when META is in the set and is not the primary; nothing (and no space) otherwise | `` `{meta}` is this runtime's META repository: it holds intents and feedback. Change it only when the intent asks you to.`` | Design 8.6, "Workspace's" said "runtime's" (P3) |
| `{meta_sentence}` for a session | `` `{meta}` is this runtime's META repository: it holds intents and feedback. Change it only when the person asks you to.`` | Design 8.6 (P3) |
| A session's agent, its system append (`brief::session_append`) | `You work in a folder that holds a working copy of each repository with source control on this runtime. Each is a git worktree on a branch of its own: {list}. {meta_sentence} Each repository may have its own instructions (CLAUDE.md, AGENTS.md): read a repository's before you change it. Run git inside a repository's folder.` | Design 8.6; the first sentence's end, Plan (P13) |
| Added to a session's append when repositories were left out (more than 32) | `{n} other repositories of this runtime have no working copy here: a folder holds at most 32.` (for one: `1 other repository of this runtime has no working copy here: a folder holds at most 32.`) | Plan (P13) |
| An intent's dependencies, an agent with a set (`REBASE_IN_EACH`) | `Before you start: in each repository that has a remote, fetch it and rebase its branch onto the remote's default branch, so the merged work of these dependencies is present.` | Design 8.6 in today's sentence |
| An idea intent's agent with a set, its system append | `{IDEA_SYSTEM_APPEND} This folder holds a working copy of each repository of this intent, each a git worktree on a branch of its own: {list}. The issue folder is in {primary}: run git inside that repository's folder.` | Plan (P14) |
| A feedback or idea intent with a set: its folder in the Evidence and Idea package sections | today's sentences with the folder written `{primary}/{folder}` (`shop-web/.smithagents/feedback/x`) | Plan (P14) |
| Added to the system append of an intent's agent that gets no set, when the intent names other repositories | `This intent also names other repositories ({names}). They are not in this folder: work here only, and say what each of them would need.` | Plan (P15) |
| Added to both polish prompts when the intent's set has other repositories | `This intent also concerns other repositories ({names}): they are not in this folder, so do not judge a criterion about them impossible because their files are not here.` | Plan (P16) |
| 409 `repository_unusable`, an intent's set | `{name} cannot be used for this intent: its folder is gone.` / `{name} cannot be used for this intent: it has no source control.` / `{name} cannot be used for this intent: it is not on this runtime.` | Design 8.10 |
| 409 `repository_unusable`, a chat agent's set (`unusable` takes the unit's kind) | `{name} cannot be used: its folder is gone.` / `{name} cannot be used: it has no source control.` / `{name} cannot be used: it is not on this runtime.` | Decision 382 (the whole-branch review; departs from P28's "a missing primary fails as it does today") |
| 409 `repository_unusable`, a repository id this runtime does not know | `One of the repositories this intent names cannot be used: it is not on this runtime.` | Plan (P17) |
| 409 `worktree_exists`, a copy's place | `{name} cannot be set up: worktrees/{unit}/worktree/{folder} is in the way. Move or delete that folder, then start again.` | Design 8.10 |
| 409 `branch_exists`, a copy whose repository holds the unit's branch for other work | `{name} cannot be set up: its branch {branch} is already there for other work. Make a new intent to work on another branch.` | Plan (P18) |
| 500 `git_error`, a copy git could not make (any other git failure while a set is made, but for the two primary copies P9 names) | `{name} cannot be set up: git could not make its working copy.` | Plan (P36) |
| 400 `invalid_repositories` | `The other repositories of an intent must be repositories of this runtime with source control, other than its own, each named once, at most 30.` | Plan (P19) |

`{name}` and `{folder}` are a copy's folder name (`shop-web`), `{unit}` the unit's folder (`intent-6f1c…`), `{names}` folder names joined by `, `, `{primary}` the primary copy's name.

## Review Focus

1. **A failed creation takes back only what it made.** A set refused part-way (a repository whose copy git cannot make, after an earlier copy was made; a place taken is refused before anything is made) removes the copies this creation made, newest first (the worktree, then its branch while it still points at the commit it was made at; a copy's own folder, free before the creation began, goes whole, as a stopped checkout's does today), never a copy it reused or adopted, then `worktree/` and the unit folder only when empty, never recursively; a file the agent left beside the copies keeps both folders; the person's main checkout and other worktrees are untouched; no agent row or copy row is left (pinned), and no session row (by construction: a session is written only in its agent's own transaction); the refusal names the repository and the place under the daemon's home, never a full path. Pinned in Task 9 (`a_session_set_refused_part_way_takes_back_what_it_made`) and Task 10 (`a_failed_second_start_never_takes_back_a_reused_or_adopted_copy`, `a_file_beside_the_copies_keeps_the_unit_folder`, `a_folder_in_the_way_is_refused_with_the_place`).
2. **The second start's four cases at a copy's place.** A live row whose folder is there is used as it is (a detached HEAD or another branch included); a live row whose folder is gone is marked removed and made again on its branch, nothing deleted; a worktree with no row at exactly that place on the unit's branch is adopted with its git entry read from the repository's side; anything else (a plain folder, a worktree of another repository, one on another branch) is refused with the design's sentence and no other folder name is tried. Pinned in Task 10 (`a_second_start_reuses_a_copy_as_it_is`, `a_copy_whose_folder_is_gone_is_made_again_on_its_branch`, `a_worktree_left_at_the_place_on_the_branch_is_adopted`, `a_folder_in_the_way_is_refused_with_the_place`, `a_worktree_on_another_branch_is_refused`).
3. **One branch name across repositories, past container agents.** The unit's branch is stored at the first start before anything is made and kept after a slug change; it takes the suffix when any repository of the set has `intent/<slug>` or any agent row of one of them, a closed container agent's included, holds it; both taken is `branch_exists`; a container intent's branch choice passes over every live copy's branch of its repository. Pinned in Task 10 (`the_unit_branch_is_stored_at_the_first_start_and_kept`, `a_branch_in_any_repository_of_the_set_takes_the_suffix`, `a_closed_container_agent_s_branch_takes_the_suffix`, `both_names_taken_is_branch_exists`) and Task 7 (`a_container_intent_passes_over_a_set_s_branch`).
4. **What gets no set works as today.** A folder agent, a container agent, a sandboxed agent and an agent made before `0024` keep their folder, branch and brief, answer one `working_copies` entry built from their row (name, branch, base; base null for a plain folder), and read Files and Changed files as before; an intent that names no other repository gets today's brief byte for byte. Pinned in Task 2 (`an_agent_made_before_answers_one_copy_from_its_row`, `a_folder_agent_answers_one_copy_with_no_base`), Task 8 (`an_intent_with_no_other_repository_keeps_today_s_brief`, and the existing tests of `crates/server/tests/brief.rs`, `first_message_golden` among them, with their expected texts unchanged), Task 9 (`a_folder_agent_and_a_sandboxed_agent_get_no_set`) and Task 10 (`an_intent_under_a_container_default_starts_a_container_agent` and `an_intent_s_agent_takes_the_default_sandbox`, each with the assertions Task 10 adds).
5. **Changed files with a slow and a gone copy.** Every copy is read at once, each within its own time; one whose git runs past it answers `timed_out` and one whose folder is gone answers `gone` without running git, while the others are answered in full, in the set's order; Files lists the root with no git and runs git only inside the copy a path names. Pinned in Task 6 (`a_slow_copy_times_out_and_the_others_are_answered`, `a_gone_copy_is_gone_and_runs_no_git`, `files_lists_the_root_without_git`, `files_below_a_copy_leaves_out_what_it_ignores`).

## Decisions made while planning

Each says what was settled, why, and what it costs if wrong.

- **P1. The split.** As decision 365 gives it, with two app changes moved into plan 1 because the daemon's change forces them: Task 2 folds the new `changes` answer into today's `ChangesListing` so the panel draws as today (plan 2 replaces it), and Task 9 makes New agent wait for a worktree agent as for a container (P25). Container and sandboxed starts keep today's behaviour in plan 1, on a unit that already has live copies too: the refusals of 8.4 and 8.12 for them come with plans 3 and 4. The container intent's branch choice passing over a set's branches (8.8, "required") is built here, since sets exist from this plan on. *If wrong:* a container or sandboxed start on an intent whose set already exists works on its own branch beside the set until plans 3 and 4, as such a start does today.
- **P2. `more_repo_ids` is a JSON column, not the sketch's `intent_repos` table.** `intents.more_repo_ids_json` (`'[]'` by default) is read by `intent_from_row`, so every `SELECT * FROM intents` reader (lists, pages, the queue, polishing, records) has it with no join, and written by `insert_intent` and `update_intent` like `content_json`; `repo_in_use` reads it with `json_each`. The design leaves the names and SQL to the builder. *If wrong:* no foreign key: an id whose repository later goes stays in the list, and the start answers `repository_unusable` (`not on this runtime`) until its folder is back or the intent is resolved; a Draft or Complete intent's list may be edited.
- **P3. The daemon says "this runtime's META repository".** The design's "this Workspace's" cannot be in `crates/server/src` (the vocabulary test fails), and META is the runtime's (design section 2, D17). *If wrong:* one word of a brief; the app's own sentences (plan 2) may say Workspace.
- **P4. `agents.has_set` and `Agent.has_set`.** A set of one copy cannot otherwise be told from an agent with no set, and an intent's copies are shared by its successive agents: an agent made before `0024` of an intent later restarted with a set must not answer the set. Plan 2 reads it for the repository icon and the close question. *If wrong:* one wire member more than the design names.
- **P5. The store fills `Agent.working_copies` on every read.** `Store::agents_with_copies` runs after `agent_from_row` in `get_agent`, `list_agents`, `list_agents_page` and `open_agents_of`, with a fixed number of queries per call (never one per agent); every creator publishes and answers the agent read back through it. So the create answer, `agent_created`, `agent_updated`, `GET /v1/agents/{id}` and the lists agree (pinned by `the_create_answer_the_event_and_a_read_agree`). *If wrong:* reads cost two more queries; tests that compare a read agent with a literal fill the expected entry (`expected_copies`).
- **P6. `work_branch` is the store's alone.** Never on the wire, never written by `update_intent` (which writes a struct read before the start, so it would erase the column); written once by `Store::fix_intent_work_branch` (`UPDATE … WHERE work_branch IS NULL`, then read back: the first writer wins), before any copy is made, so a start cut short is adopted under the same name next time. A copy whose add fails after git made its branch deletes that branch (Task 9 Step 4.3), so the stored name is never held by the unit's own leftover, which would make every later start `branch_taken`. *If wrong:* nothing a person sees.
- **P7. `working_copies.ord` orders the set on the wire.** A row's `ord` is its place in the set when it is made; a copy added later gets one more than the unit's largest. The primary copy is found by its repository (`Agent::primary_copy_folder`), never by its place, since a patch may change the primary between starts. The brief lists the set's members first (the primary first), then the unit's other live copies. *If wrong:* reordering `more_repo_ids`, or changing the primary, does not reorder the copies on the wire.
- **P8. Every new agent with no intent gets a session row,** folder, container and sandboxed agents too (design 8.3), written in the agent's own transaction by `insert_agent_with_append`; only an agent with a set has a session folder. Agents made before get none. *If wrong:* a row per chat agent that nothing reads yet.
- **P9. A set's refusals are `ServiceError::Set(SetRefusal)`.** It carries its code and sentence: `repository_unusable` (409, new), `worktree_exists` and `branch_exists` (409, the codes `GitError` answers today, with the design's or this plan's sentences instead of git's) and `git_error` (500, P36's sentence), logged as `refused: {code}` as the other refusals are. An intent keeps the sentence alone in `last_start_error`, without today's `could not start the agent: ` prefix, since the design's sentences are whole; it is not turned into `BaseBranchFailed` (that mapping matches `ServiceError::Git` only). A queued intent waits with it as one whose base branch is gone waits. Two kinds of primary copy keep today's answers instead, because a git error while the primary copy is made passes through as `ServiceError::Git(..)`, as a single worktree's did: an intent with a base branch, whose start still answers `base_branch_failed` with today's fixed sentence and prefix (on `main`, the closing `match created` of `create_intent_agent` maps any `ServiceError::Git` of such an intent to it, and nothing else answers that code; Task 10 Step 5 puts `make_set_agent` there, so its result is that `created`); and an agent made from a branch (Decision P29), for which `create_agent_from_branch_with` still answers `NotFetched` as `branch_not_fetched`, `NotSafe` as `checkout_not_safe`, and `Command` with its fixed sentence `the agent's worktree could not be made from that branch`. Every other copy of either takes P36's sentence. The existing tests whose expectations change are listed in Task 10's Files. *If wrong:* one prefix fewer on those start errors.
- **P10. A set is made in its caller's task.** The creation route (`detached`) and the intent starts (`detached`, `run_detached`, the scheduler's own task) already run apart from the request, so a dropped request cannot stop it half-way, and no `tokio::spawn` is added. *If wrong:* a daemon stopped mid-creation can leave copies with no row: a session's are never touched again (no code walks a unit folder); an intent's are adopted at its next start.
- **P11. Changed files reads every copy at once, each within `min(git::local_timeout(), 20 s)`.** All copies are read together (`futures::future::join_all` in the route's own task), so the answer takes no longer than its slowest copy, and a copy past its time answers `timed_out` before the client's 30-second read gives up (the 60 seconds of today's whole read could never reach the app). A copy's untracked files share the answer's 64 MiB budget, divided evenly among the copies. An agent with no set answers one copy the same way (a plain folder: `git: false`, `state: read`). A copy whose place is gone during the read answers `gone`, one that is there but git cannot read as a working copy answers `unreadable` (git never looks for a repository above the copy), and only git not installed or a fault of the daemon or the machine fails the whole answer. `docs/plugins.md` is changed to say so (Task 6). *If wrong:* a copy that needs 20 to 30 seconds reads as `timed_out`.
- **P12. `{list}`'s entries are joined by `, `.**
- **P13. A session's brief.** Its first sentence ends "of each repository with source control on this runtime" in place of "of this intent", and a session that left repositories out says how many (Texts). *If wrong:* wording.
- **P14. A feedback or idea intent with a set.** Its Evidence and Idea package sections name the issue folder under the primary copy (`shop-web/<folder>`); an idea agent's append is `IDEA_SYSTEM_APPEND` with the list and where the issue folder is added (Texts). *If wrong:* wording.
- **P15. An intent's agent that gets no set** (a plain primary; in plan 1 also a container or sandboxed one) and whose intent names other repositories gets one sentence naming them (Texts); META is not named, since it is not the intent's choice. An intent that names none gets today's brief byte for byte. *If wrong:* wording.
- **P16. The polish prompt** names the set's other repositories (`more_repo_ids`, and META when it is not the primary) for an intent whose primary has source control; with none, nothing is added. Reading them (`--add-dir`) waits on R-M3 and is not in this plan. *If wrong:* one sentence of a prompt no person reads.
- **P17. A repository id this runtime does not know** has no name to give, so its refusal is the sentence in the Texts.
- **P18. `branch_exists` for a copy added to a unit** (the repository holds the unit's branch for other work) has the sentence in the Texts.
- **P19. `invalid_repositories`** answers one fixed sentence (Texts) for every case of design 8.9, on create and on patch; META may be named and is in the set once.
- **P20. A change of the primary** (`Patch.repo_id`) drops the new primary from `more_repo_ids` and keeps the rest, rather than refusing the patch. *If wrong:* a person's choice of that repository is dropped silently (it is the primary now, so it is in the set anyway).
- **P21. The tests' git.** The tests' own git runs through `common::scratch_git` (`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`). The daemon's own git does not keep the developer's configuration out: a `Checkout::Configured` checkout keeps `HOME` and the XDG folders, and an isolated command takes `GIT_CONFIG_NOSYSTEM` out, so a hook or filter of the developer's could run in a test. So `common::sets::daemon_git()` (Task 2) sets, once per test binary with `git::set_program`, a wrapper: World's export line (`HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`), then `exec` of the real git, with its guard line within its first five lines and warmed through `smithagents_test_support::warm`. It exports after the daemon's own environment rules, so neither the system's nor the user's configuration reaches any command, and the program is process-wide, so the detached tasks of `TaskScope` run it too (a task-local stand-in does not reach them). On `main` the program is a `OnceLock` read with `git` as its fallback, and `set_program` ignores a later call, so `daemon_git()` then checks that `git::program_file()` names its wrapper, and panics with a fixed message when it does not. Every fixture of every new test binary calls it first, unconditionally: `agent_copies.rs`, `working_copy_git.rs`, `set_files.rs`, `session_sets.rs` and `intent_sets.rs`, `SetFx::new` included. A test this plan adds to, or changes in, an existing binary (among them Task 7's disk test in `intents.rs`, Task 7's container test in `containers.rs`, Task 10's new test in `queue.rs` and its five changed tests in `intents.rs` and `queue.rs`) keeps that binary's git as on `main`, since calling the wrapper there would change the git of every other test in the binary; the existing binaries are a change of their own, outside this plan. *If wrong:* one wrapper per new binary, which must keep the guard-line rule; the first call wins for the whole binary.
- **P22. The disk floor** holds an intent whose agent would get a set (its primary has source control, its isolation is a worktree, no sandbox) when any repository of its set (`more_repo_ids`, META) is under the floor; every other intent is held by its primary alone, as today. *If wrong:* a container intent is not held by another repository's disk.
- **P23. `repo_in_use`** (turning source control off) also counts an open agent with a live copy of the repository and an intent whose `resolved_at` is null naming it in `more_repo_ids` (`Store::repo_in_use`).
- **P24. Record links** match an agent with a set on any copy's folder (`worktree_path` joined with the copy's name) or its `worktree/` folder, and on any copy's repository and branch.
- **P25. New agent waits for a worktree agent of a repository with source control as long as for a container's** (`CONTAINER_COMMAND_TIMEOUT`, design 11): when the repository has source control, the isolation (the one chosen, else the loaded default) is Worktree, there is no sandbox of either kind (the one chosen, else the loaded default), and defaults are loaded. With no defaults loaded, the wait is today's. `start_wait` (`crates/app/src/call_vm.rs`), which calls `create_wait_placed` for an operation's chat outcome, gets the longer wait the same way, through the loaded defaults. The daemon goes on making it if the app stops waiting, and `agent_created` shows it.
- **P26. The app's interim fold of `changes`** (Task 2, `fold_changes`): one copy read is today's listing; several are one listing with each copy's paths prefixed `name/` (a rename's `from` too), `base` the first copy's, `git` if any copy's is, and `truncated` if any copy's is; a copy `timed_out` makes the read fail with the 504 `agent_files_timeout` today's route answered, and one `gone` with the 400 `invalid_path` today's route answered for a missing folder, and one `unreadable` with a 500 `git_error` and the sentence `This working copy could not be read.`. The panel says its one sentence for each, as today. Plan 2 replaces it.
- **P27. Recordings owed.** R-M1 and R-M2 decide what the guide may say about which `CLAUDE.md` or `AGENTS.md` a program loads by itself in `worktree/`: Task 11's guide says only what the brief tells the agent (to read a repository's instructions before changing it) and nothing about what the program loads, as the design's sentence does. R-M3 is for a later polish pass: polish reads only the primary, as today (P16).
- **P28. A session's other repository is "there"** when its path is a directory; one that is not is left out silently. One that cannot join the set is left out the same way (decision 379): when the sandboxed folder agents' test refuses it (P30), or when git says its default branch names no commit (a repository with no commit yet, a default renamed: `git::rev_parse` answers `None`), which the planner reads outside the creation lock and only after that test passed; each is logged by its id and a class (`folder_agent`, `no_commit`), never named in the brief, and any other git outcome (a time-out, git not installed, an unsafe name) keeps it, its copy then made or refused as any other. The primary is never left out: one that cannot be used refuses the agent with 409 `repository_unusable`, naming it (decision 382; the Texts table).
- **P29. An agent made from a branch** (`create_agent_from_branch`, New agent with `base`) gets a set: its primary copy is cut from that branch's commit in the untrusted checkout, the others from their defaults in the normal checkout; the primary row's `base` is the repository's default, as `hosts::base_branch` gives it with no intent.
- **P30. The checks of a new agent's repository** (`refuse_repo_under_folder_agents`, source control, the folder) run for every repository of the set under the creation lock, as that function's contract asks: when the name is reserved, before anything is made, and again just before the rows are saved, as `create_agent_at` and the container path read their one repository again. The source control and folder checks also run when the set is decided. The sentences are those `create_agent_at` passes. A session's planner also puts each repository but the primary to `refuse_repo_under_folder_agents` when the set is decided, under the creation lock taken for those tests alone, and leaves out one it refuses (P28, decision 379); the maker's two checks stay whole-set refusals, shared with an intent's set, so a sandboxed folder agent opened after the planner's test refuses the set as before.
- **P31. A copy's `git_entry`** is read the same way for a copy made and one adopted: from the repository's side (`git::worktree_entry_of`: the entry under `<common dir>/worktrees/` whose `gitdir` names the copy's `.git`), compared on canonical paths, once, before any agent works there.
- **P32. Files for an agent with a set** lists the root with no git; below it, when the path's first part names a copy, git's ignores are read in the folder listed (inside that copy, as today); any other first part (a file the agent left beside the copies) is listed with no git.
- **P33. `ChangesListing` stays in core and in `wire_types!`** until plan 2 removes the panel's old model, though no route answers it after Task 2.
- **P34. A unit folder, or its `worktree/`, that is there and is not a folder** is refused with the `worktree_exists` sentence of the set's first copy.
- **P35. Files shared with the two branches being built:** `docs/plugins.md` (`feat/automatic-intents`; Task 6), `crates/app/src/shell_state/domains.rs` (`feat/agent-programs-in-the-app`; Task 2), `crates/app/tests/intent_vm.rs` and `crates/app/tests/common/intents.rs` (`feat/agent-programs-in-the-app`; Task 3), `crates/app/src/view_models.rs` and `crates/app/tests/view_models.rs` (`feat/agent-programs-in-the-app`; Task 9). The other branch's new literals of `Agent` or `Intent` are found by the compiler after the merge.
- **P36. A copy git cannot make** for any other reason (a base that does not resolve, a time-out, git's own failure), but for the two primary copies P9 names (of an agent made from a branch, and of an intent with a base branch), refuses the set with a sentence naming the repository (Texts), the 500 `git_error` code today's git failures answer, and a log line with the git error's code: the design says the error names the repository that failed, and git's words can quote paths. *If wrong:* wording.

## File Structure

- Create `crates/server/migrations/0024_working_copies.sql`: the two tables, four columns and four indexes (Task 1).
- Create `crates/server/src/store/working_copies.rs`: `UnitKey`, `NewCopy`, `CopyRow` and the store's reads and writes of copies, sessions and the unit branch (Task 1); `agents_with_copies` and `insert_agent_with_copies` (Task 2); `repo_in_use` (Task 7).
- Create `crates/server/src/working_copies/mod.rs` (pure rules: members, order, names, the unit's branch) and `crates/server/src/working_copies/refusal.rs` (`SetCode`, `SetRefusal`, the sentences) (Task 4).
- Create `crates/server/src/service/sets.rs`: planning, making, taking back and saving a set (Tasks 9 and 10).
- Modify `crates/core/src/{ids.rs, agent.rs, agent_files.rs, intent.rs, lib.rs}`; `crates/server/src/{store/agents.rs, store/intents.rs, store/mod.rs, paths.rs, git/worktree.rs, agent_files.rs, api/agent_files.rs, record_links.rs, repo_coord.rs, brief.rs, polish.rs, intents/*.rs, service/*.rs}`; `crates/client/src/api/agents.rs`; `crates/app/src/{link/agent_tools.rs, view_models.rs}`; `tools/contractgen/src/lib.rs`; `docs/{isolation.md, workspaces.md, plugins.md}`.
- Create tests: `crates/server/tests/working_copies_store.rs` (Task 1), `crates/server/tests/working_copy_git.rs` (Task 5), `crates/server/tests/set_files.rs` (Task 6), `crates/server/tests/session_sets.rs` (Task 9), `crates/server/tests/intent_sets.rs` (Task 10), and `crates/server/tests/common/sets.rs` (Task 2's `daemon_git`, then the fixture of Tasks 9 and 10).

## Task 1: The store: migration 0024 and the rows of working copies

**Files:**
- Create: `crates/server/migrations/0024_working_copies.sql`
- Create: `crates/server/src/store/working_copies.rs`
- Modify: `crates/core/src/ids.rs` (two ids), `crates/server/src/store/mod.rs` (`mod working_copies;`, its `pub use`, and the before-0024 test in its `tests` module)
- Test: `crates/server/tests/working_copies_store.rs`

**Interfaces:**
- Consumes: `Store` (`state.reader()`, `state.writer()`), `parse_id`, `parse_ts`, `ts`, `StoreError`, `insert_repo_as_before`, `insert_agent_as_before`, `insert_intent_as_before` (the store's test helpers).
- Produces:
```rust
// crates/core/src/ids.rs, after IntentId, with id_type!:
id_type!(/// Identifies a work session: the unit of work of an agent with no intent.
    WorkSessionId);
id_type!(/// Identifies one working copy of a unit of work.
    WorkingCopyId);

// crates/server/src/store/working_copies.rs (re-exported from store):
/// A unit of work: an intent, or a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnitKey { Intent(IntentId), Session(WorkSessionId) }
impl UnitKey {
    /// `intent-<id>` or `session-<id>`, the id with hyphens: the unit's folder name.
    pub fn folder_name(&self) -> String;
}
/// A copy to be stored.
pub struct NewCopy { pub id: WorkingCopyId, pub repo_id: RepoId, pub name: String,
    pub path: PathBuf, pub branch: String, pub base: String,
    pub git_entry: Option<String>, pub ord: i64 }
/// A stored copy.
pub struct CopyRow { pub id: WorkingCopyId, pub unit: UnitKey, pub repo_id: RepoId,
    pub name: String, pub path: Option<PathBuf>, pub branch: String, pub base: String,
    pub created_at: DateTime<Utc>, pub last_used_at: DateTime<Utc>,
    pub git_entry: Option<String>, pub ord: i64, pub removed_at: Option<DateTime<Utc>> }
impl Store {
    pub async fn insert_copies(&self, unit: UnitKey, copies: &[NewCopy], at: DateTime<Utc>) -> Result<(), StoreError>;
    pub async fn live_copies(&self, unit: UnitKey) -> Result<Vec<CopyRow>, StoreError>;
    pub async fn copies_of_unit(&self, unit: UnitKey) -> Result<Vec<CopyRow>, StoreError>;
    pub async fn mark_copies_removed(&self, ids: &[WorkingCopyId], at: DateTime<Utc>) -> Result<(), StoreError>;
    pub async fn touch_copies(&self, unit: UnitKey, at: DateTime<Utc>) -> Result<u64, StoreError>;
    pub async fn live_copy_branches(&self, repo_id: RepoId) -> Result<Vec<String>, StoreError>;
    pub async fn intent_work_branch(&self, id: IntentId) -> Result<Option<String>, StoreError>;
    /// The unit's branch as stored after the first writer; `None` when there is no such intent.
    pub async fn fix_intent_work_branch(&self, id: IntentId, branch: &str) -> Result<Option<String>, StoreError>;
    /// The session's `created_at`; `None` when there is no such session.
    pub async fn get_work_session(&self, id: WorkSessionId) -> Result<Option<DateTime<Utc>>, StoreError>;
}
pub(crate) async fn insert_copies_in(conn: &mut SqliteConnection, unit: UnitKey, copies: &[NewCopy], at: DateTime<Utc>) -> Result<(), StoreError>;
```

- [ ] **Step 1: Write the migration.** `crates/server/migrations/0024_working_copies.sql`, exactly this (the design's sketch with `ord`, `has_set` and the JSON column of Decisions P2, P4 and P7):

```sql
-- Work with no intent: one row per session, made with its agent.
CREATE TABLE work_sessions (
    id         TEXT PRIMARY KEY NOT NULL,
    created_at TEXT NOT NULL
);
-- The session of an agent with no intent (none for an agent made before this migration),
-- and whether the agent works in its unit's working copies.
ALTER TABLE agents ADD COLUMN work_session_id TEXT REFERENCES work_sessions(id);
ALTER TABLE agents ADD COLUMN has_set INTEGER NOT NULL DEFAULT 0;

-- The repositories an intent works in beside its own (intents.repo_id), in the order chosen,
-- as a JSON array of ids.
ALTER TABLE intents ADD COLUMN more_repo_ids_json TEXT NOT NULL DEFAULT '[]';
-- The unit's branch name, fixed at the intent's first start with working copies.
ALTER TABLE intents ADD COLUMN work_branch TEXT;

-- Each working copy of a unit of work: an intent's or a session's.
CREATE TABLE working_copies (
    id              TEXT PRIMARY KEY NOT NULL,
    intent_id       TEXT REFERENCES intents(id),
    work_session_id TEXT REFERENCES work_sessions(id),
    repo_id         TEXT NOT NULL REFERENCES repos(id),
    name            TEXT NOT NULL,   -- its folder's name in worktree/
    path            TEXT,            -- as made; null for a copy inside a sandbox
    branch          TEXT NOT NULL,
    base            TEXT NOT NULL,   -- the branch its changes are counted against
    ord             INTEGER NOT NULL, -- its place in the unit's set
    created_at      TEXT NOT NULL,
    last_used_at    TEXT NOT NULL,   -- the end of the last turn run in its unit
    git_entry       TEXT,            -- its entry in the repository's git folder, read when made
    kept_json       TEXT,            -- the last refusal of its removal: code and sentence
    removed_at      TEXT,            -- when its folder was removed, or found gone
    CHECK ((intent_id IS NULL) <> (work_session_id IS NULL))
);
CREATE UNIQUE INDEX working_copies_intent ON working_copies (intent_id, repo_id)
    WHERE intent_id IS NOT NULL AND removed_at IS NULL;
CREATE UNIQUE INDEX working_copies_session ON working_copies (work_session_id, repo_id)
    WHERE work_session_id IS NOT NULL AND removed_at IS NULL;
CREATE UNIQUE INDEX working_copies_path ON working_copies (path) WHERE removed_at IS NULL;
CREATE INDEX working_copies_repo ON working_copies (repo_id);
```

- [ ] **Step 2: Write the failing tests.** In `crates/server/tests/working_copies_store.rs`; no git runs. The world of each: `Store::open_in_memory()`; repositories `web_repo` (`/path/to/shop-web`) and `api_repo` (`/path/to/shop-api`) and an intent `intent` of `web_repo`, inserted through the store's public calls; `unit` is `UnitKey::Session(ws)` and `other_unit` another session's; `at` and `later` are two times a minute apart; `copy_of(repo, name, ord)` is a `NewCopy` with a fresh id at `/path/to/home/worktrees/<unit>/worktree/<name>`, branch `agent/mercury-1a2b3c4d`, base `main`, no entry, and `copy_at(repo, name, path, ord)` the same at `path`; unless a test says otherwise, `web = copy_of(&web_repo, "shop-web", 0)` and `api = copy_of(&api_repo, "shop-api", 1)` are stored in `unit` at `at`, and one copy of `web_repo` in `other_unit`:

```rust
#[tokio::test]
async fn copies_are_stored_and_read_in_their_order() {
    // stored in the other order: the order read is ord's; insert_copies made the session row too
    store.insert_copies(UnitKey::Session(ws), &[api, web], at).await.unwrap();
    let live = store.live_copies(UnitKey::Session(ws)).await.unwrap();
    assert_eq!(live.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["shop-web", "shop-api"]);
    assert_eq!(live[0].last_used_at, at);
    assert_eq!(live[0].removed_at, None);
    assert_eq!(store.get_work_session(ws).await.unwrap(), Some(at));
    assert_eq!(store.get_work_session(WorkSessionId::new()).await.unwrap(), None);
}

#[tokio::test]
async fn a_removed_copy_leaves_the_live_ones_and_frees_its_place() {
    store.mark_copies_removed(&[web.id], later).await.unwrap();
    assert_eq!(names(store.live_copies(unit).await.unwrap()), ["shop-api"]);
    assert_eq!(store.copies_of_unit(unit).await.unwrap().len(), 2);
    // Its repository and path may hold a live copy again.
    store.insert_copies(unit, &[copy_at(&web_repo, "shop-web", same_path, 2)], later).await.unwrap();
}

#[tokio::test]
async fn two_live_copies_of_one_repository_in_a_unit_are_refused() {
    let second = store.insert_copies(unit, &[copy_of(&web_repo, "shop-web-2", 1)], at).await;
    assert!(matches!(second, Err(StoreError::Sqlx(_))), "{second:?}");
}

#[tokio::test]
async fn touching_a_unit_moves_every_live_copy_and_no_other() {
    assert_eq!(store.touch_copies(unit, later).await.unwrap(), 2);
    assert!(store.live_copies(other_unit).await.unwrap().iter().all(|c| c.last_used_at == at));
}

#[tokio::test]
async fn the_unit_branch_is_fixed_by_the_first_writer() {
    assert_eq!(store.intent_work_branch(intent.id).await.unwrap(), None);
    assert_eq!(store.fix_intent_work_branch(intent.id, "intent/fix-login").await.unwrap().as_deref(), Some("intent/fix-login"));
    assert_eq!(store.fix_intent_work_branch(intent.id, "intent/other").await.unwrap().as_deref(), Some("intent/fix-login"));
    assert_eq!(store.fix_intent_work_branch(IntentId::new(), "intent/x").await.unwrap(), None);
}

#[tokio::test]
async fn saving_an_intent_keeps_its_unit_branch() {
    store.fix_intent_work_branch(intent.id, "intent/fix-login").await.unwrap();
    store.save_intent(&intent).await.unwrap(); // the struct was read before the branch was fixed
    assert_eq!(store.intent_work_branch(intent.id).await.unwrap().as_deref(), Some("intent/fix-login"));
}

#[tokio::test]
async fn live_copy_branches_of_a_repository() {
    // web_repo's live copies: unit's on agent/mercury-1a2b3c4d, and one on intent/fix-login in the
    // intent's unit; a removed one on intent/gone in a third unit
    let mut got = store.live_copy_branches(web_repo.id).await.unwrap();
    got.sort();
    assert_eq!(got, ["agent/mercury-1a2b3c4d", "intent/fix-login"]);
}

#[test]
fn a_unit_s_folder_name_writes_its_id_with_hyphens() {
    let id: IntentId = "6f1c2d3e-0000-4000-8000-000000000001".parse().unwrap();
    assert_eq!(UnitKey::Intent(id).folder_name(), "intent-6f1c2d3e-0000-4000-8000-000000000001");
}
```

And in `crates/server/src/store/mod.rs`'s `tests` module, `a_database_from_before_0024_gains_the_tables_and_loses_nothing`, in the shape of `a_database_from_before_0023_gains_the_tables_and_loses_nothing`: migrations `< 24` run on a file, a repository, an agent and an intent written as before; the filter held (`SELECT has_set FROM agents` fails with `no such column: has_set`); after `Store::open`, the agent and the intent read back equal, `SELECT work_session_id, has_set FROM agents` gives `(None, 0)`, `SELECT more_repo_ids_json, work_branch FROM intents` gives `("[]", None)`, and `live_copies(UnitKey::Intent(intent.id))` is empty.

- [ ] **Step 3: Run them to see them fail.** `cargo test -p smithagents-server --test working_copies_store` and `cargo test -p smithagents-server --lib a_database_from_before_0024`: compile errors (the module and the ids are missing).

- [ ] **Step 4: Implement.** The two ids with `id_type!`. `store/working_copies.rs`: `insert_copies` runs `insert_copies_in` in one `BEGIN IMMEDIATE` transaction; `insert_copies_in` writes `INSERT OR IGNORE INTO work_sessions (id, created_at)` for a session unit, then each copy (`created_at` and `last_used_at` both `at`). `live_copies` reads `removed_at IS NULL` rows of the unit ordered by `ord, created_at, id`; `copies_of_unit` all of them in the same order. `mark_copies_removed` sets `removed_at` where it is null. `touch_copies` sets `last_used_at` of the unit's live rows and answers how many. `live_copy_branches` reads the live rows of the repository, any unit. `intent_work_branch` reads the column; `fix_intent_work_branch` runs `UPDATE intents SET work_branch = ? WHERE id = ? AND work_branch IS NULL`, then reads the column back and answers it (`None` when there is no such intent, as the store's other reads of a missing intent answer). `get_work_session` reads the session's `created_at`. `update_intent` in `store/intents.rs` is NOT changed: it never names `work_branch` (Decision P6). Doc comments on each, `# Errors` on each.

- [ ] **Step 5: Run the tests.** The same two commands: all pass.

- [ ] **Step 6: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0; the counted lints not raised.

- [ ] **Step 7: Commit.** `feat(server): store the working copies of a unit of work and its sessions`

## Task 2: The wire: an agent's working copies, its session, and the changes answer

**Files:**
- Modify: `crates/core/src/agent.rs` (`AgentCopy`, three members of `Agent`, `MAX_SET_COPIES`, `Agent::copy_folders`, `Agent::primary_copy_folder`), `crates/core/src/agent_files.rs` (`CopyState`, `CopyChanges`, `AgentChanges`), `crates/core/src/lib.rs` (`PROTOCOL` and its history line), `crates/core/src/event.rs` (its tests' literals)
- Modify: `crates/server/src/store/agents.rs` (`agent_from_row`, `insert_agent_with_append`, every public reader), `crates/server/src/store/working_copies.rs` (`agents_with_copies`, `agent_with_copies`, `insert_agent_with_copies`), `crates/server/src/paths.rs` (`repo_folder_name`), `crates/server/src/service/agents.rs` (`create_agent_at`), `crates/server/src/service/containers.rs` (its creator), `crates/server/src/service/sandboxes.rs` (`make_sandboxed_agent`), `crates/server/src/api/agent_files.rs` (`agent_changes` answers `AgentChanges`)
- Modify: `crates/server/tests/common/mod.rs` (`scratch_git`, `scratch_repo`, `agent_row`; `git` without the system's or the user's configuration; `pub mod sets;`)
- Create: `crates/server/tests/common/sets.rs` (`daemon_git`, Decision P21; Tasks 9 and 10 add `SetFx` to it)
- Modify: `crates/client/src/api/agents.rs` (`agent_changes`), `crates/app/src/link/agent_tools.rs` (`DaemonLink::changes` folds), `tools/contractgen/src/lib.rs` (`wire_types!`, the TypeScript template's `Agent` and the new interfaces, `build_golden_agents`, and the template's test `the_wire_ts_names_every_isolation_and_the_agent_s_later_members`, Step 7); the three generated files
- Modify: `crates/smithagentsd/tests/daemon_process.rs` (`a_daemon_runs_no_git_until_git_is_asked_for`, Step 6)
- Modify (literal sweep, Global Constraints): every `Agent { … }` literal the compiler names, `crates/app/src/shell_state/domains.rs` among them
- Test: `crates/server/tests/agent_copies.rs`, the store's `tests` module, `crates/app/src/link/agent_tools.rs`'s `tests` module

**Interfaces:**
- Consumes: Task 1's ids, `UnitKey`, `live_copies`, `insert_copies_in`; `hosts::base_branch`; `Repo::default_branch`, `Repo::is_plain`.
- Produces:
```rust
// crates/core/src/agent.rs
/// The most working copies in one set.
pub const MAX_SET_COPIES: usize = 32;
/// One working copy of an agent as the wire gives it: never its path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentCopy { pub repo_id: RepoId, pub name: String,
    pub branch: Option<String>, pub base: Option<String> }
// Agent gains, after `effort`, each #[serde(default)]:
pub work_session_id: Option<WorkSessionId>,
pub working_copies: Vec<AgentCopy>,
pub has_set: bool,
impl Agent {
    /// The folders of its copies (`worktree_path` joined with each name) for an agent
    /// with a set; `[worktree_path]` otherwise.
    pub fn copy_folders(&self) -> Vec<PathBuf>;
    /// The folder of the copy of the agent's own repository (`repo_id`), found by its
    /// repository and not by its place; `worktree_path` for an agent with no set.
    pub fn primary_copy_folder(&self) -> PathBuf;
}
// crates/core/src/agent_files.rs
#[serde(rename_all = "snake_case")] pub enum CopyState { Read, TimedOut, Gone }
pub struct CopyChanges { pub name: String, pub repo_id: RepoId, pub git: bool,
    pub base: Option<String>, pub files: Vec<ChangedFile>, pub truncated: bool, pub state: CopyState }
pub struct AgentChanges { pub copies: Vec<CopyChanges> }
// crates/server/src/paths.rs
/// A repository folder's last name, "repo" when its path has none.
pub fn repo_folder_name(path: &Path) -> String; // repo_worktrees_dir uses it
// crates/server/src/store/working_copies.rs
impl Store {
    pub async fn agents_with_copies(&self, agents: Vec<Agent>) -> Result<Vec<Agent>, StoreError>;
    pub async fn agent_with_copies(&self, agent: Agent) -> Result<Agent, StoreError>;
    pub async fn insert_agent_with_copies(&self, agent: &Agent, system_prompt_append: Option<&str>,
        copies: &[NewCopy], removed: &[WorkingCopyId]) -> Result<(), StoreError>;
}
// crates/client/src/api/agents.rs
pub async fn agent_changes(&self, id: AgentId) -> Result<AgentChanges, ClientError>;
// crates/app/src/link/agent_tools.rs
pub fn fold_changes(answer: AgentChanges) -> Result<ChangesListing, LinkError>;
// crates/server/tests/common/mod.rs
/// git in a scratch repository with no system or global configuration
/// (`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`), an invented identity, no
/// signing and the C locale, without `GIT_DIR` and `GIT_WORK_TREE`; answers its stdout;
/// panics naming no path.
pub fn scratch_git(cwd: &Path, args: &[&str]) -> String;
/// `dir` made a repository on `main` with one empty commit, through `scratch_git`.
pub fn scratch_repo(dir: &Path);
/// An agent row of `repo` for a test to store: open, idle, worktree isolation, no set, its
/// folder the repository's, branch `agent/mercury-1a2b3c4d` (none for a plain repository).
pub fn agent_row(repo: &Repo, intent: Option<IntentId>) -> Agent;
// `common::git` (and so `common::init_repo`) gains the same two variables.
// crates/server/tests/common/sets.rs
/// Makes the daemon's git, for this whole test binary, a wrapper that keeps git from the
/// system's and the user's configuration. Called first, outside any `with_git_program`.
pub fn daemon_git();
```

`daemon_git` (Decision P21): once per binary (a `std::sync::OnceLock` holding the wrapper's path), it makes a folder of its own under `CARGO_TARGET_TMPDIR` named for the binary (`daemon-git-<CARGO_CRATE_NAME>`, as `agy_fixtures.rs` names its wrapper's folder, with an empty `home/.config` in it), writes the wrapper there with `smithagents_test_support::shell_script` (which puts the guard line on its second line and warms it through `warm`): World's export line with that folder's `home` (`export HOME='<dir>/home' XDG_CONFIG_HOME='<dir>/home/.config' GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null`), then `exec '<real git>' "$@"`, the real git being the first of `git::programs_to_test()`, as World's; and it sets it with `git::set_program`. On every call it then checks that `git::program_file()` is `Some` of the wrapper's path, and otherwise panics with the fixed message `the daemon's git is not the tests' wrapper: something set it first`.

- [ ] **Step 1: Write the failing tests.** In `crates/server/tests/agent_copies.rs` (the `Fx`-like service fixture of `crates/server/tests/intents.rs`'s `build`, whose builder calls `common::sets::daemon_git()` first, a repository made with `common::init_repo` and one plain folder):

```rust
#[tokio::test]
async fn a_new_agent_without_an_intent_gets_a_session_of_its_own() {
    let a = fx.agents.create_agent(git_repo.id).await.unwrap();
    let b = fx.agents.create_agent(plain_repo.id).await.unwrap();
    assert!(a.work_session_id.is_some() && b.work_session_id.is_some());
    assert_ne!(a.work_session_id, b.work_session_id);
    for session in [a.work_session_id.unwrap(), b.work_session_id.unwrap()] {
        assert!(fx.store.get_work_session(session).await.unwrap().is_some());
    }
}

#[tokio::test]
async fn the_create_answer_the_event_and_a_read_agree() {
    let mut events = fx.bus.subscribe(None).unwrap().live;
    let made = fx.agents.create_agent(git_repo.id).await.unwrap();
    let created = next_agent_created(&mut events).await;
    let read = fx.store.get_agent(made.id).await.unwrap().unwrap();
    assert_eq!(made, created);
    assert_eq!(made, read);
    assert_eq!(read.working_copies, [AgentCopy { repo_id: git_repo.id,
        name: "shop-web".into(), branch: made.branch.clone(), base: Some("main".into()) }]);
    assert!(!read.has_set);
}

#[tokio::test]
async fn a_folder_agent_answers_one_copy_with_no_base() {
    let a = fx.agents.create_agent(plain_repo.id).await.unwrap();
    assert_eq!(a.working_copies, [AgentCopy { repo_id: plain_repo.id,
        name: "notes".into(), branch: None, base: None }]);
}

#[tokio::test]
async fn an_intent_agent_s_copy_counts_against_its_intent_s_base() {
    let mut intent = intent_on(&fx, git_repo.id).await; // made through fx.intents.create
    intent.base_branch = Some("release".into());
    fx.store.save_intent(&intent).await.unwrap();
    let agent = agent_row(&git_repo, Some(intent.id)); // an Agent literal in the repository's folder
    fx.store.insert_agent_with_append(&agent, None).await.unwrap();
    let read = fx.store.get_agent(agent.id).await.unwrap().unwrap();
    assert_eq!(read.working_copies[0].base.as_deref(), Some("release"));
}

#[tokio::test]
async fn an_agent_with_a_set_answers_its_unit_s_live_copies_in_order() {
    let ws = WorkSessionId::new();
    let unit_dir = fx.tmp.path().join(format!("worktrees/session-{ws}/worktree"));
    let agent = Agent { has_set: true, work_session_id: Some(ws), worktree_path: unit_dir.clone(), ..agent_row(&web, None) };
    // new_copy(repo, name, ord): path unit_dir/name, branch agent/mercury-1a2b3c4d, base main
    let copies = [new_copy(&web, "shop-web", 0), new_copy(&api, "shop-api", 1), new_copy(&meta, "shop-meta", 2)];
    fx.store.insert_agent_with_copies(&agent, None, &copies, &[]).await.unwrap();
    let read = fx.store.get_agent(agent.id).await.unwrap().unwrap();
    assert_eq!(names(&read.working_copies), ["shop-web", "shop-api", "shop-meta"]);
    fx.store.mark_copies_removed(&[copies[1].id], Utc::now()).await.unwrap();
    let read = fx.store.get_agent(agent.id).await.unwrap().unwrap();
    assert_eq!(names(&read.working_copies), ["shop-web", "shop-meta"]);
    assert_eq!(read.primary_copy_folder(), agent.worktree_path.join("shop-web"));
}

#[tokio::test]
async fn the_changes_route_answers_one_copy_for_an_agent_without_a_set() {
    // through the API (common::hosts::api), a worktree agent with one changed file
    let (status, body) = api.get(&format!("/v1/agents/{}/changes", agent.id)).await;
    assert_eq!(status, 200);
    assert_eq!(body["copies"].as_array().unwrap().len(), 1);
    assert_eq!(body["copies"][0]["name"], "shop-web");
    assert_eq!(body["copies"][0]["state"], "read");
}
```

In the store's `tests` module: `an_agent_made_before_answers_one_copy_from_its_row` (the before-0024 database of Task 1: the agent reads with one entry, its repository's folder name, its branch, base `main`, `work_session_id` none, `has_set` false). Add there `fn expected_copies(agent: &Agent, repo: &Repo, intent_base: Option<&str>) -> Agent`, which returns `agent` with the one entry the store fills, and make every existing comparison of a read agent with a literal in that module, `store/agents.rs`' and `service/tests.rs` use it (they fail at run time, not at compile time: run the crate's tests to find them).

In `crates/app/src/link/agent_tools.rs`, a `#[cfg(test)] mod tests`:

```rust
#[test]
fn one_copy_folds_to_today_s_listing() {
    let folded = fold_changes(answer(vec![copy("shop-web", CopyState::Read, &["a.txt"])])).unwrap();
    assert_eq!(folded.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.txt"]);
    assert_eq!(folded.base.as_deref(), Some("main"));
}
#[test]
fn several_copies_fold_with_their_names_before_their_paths() {
    let folded = fold_changes(answer(vec![copy("shop-web", Read, &["a.txt"]), copy("shop-api", Read, &["b.rs"])])).unwrap();
    assert_eq!(paths(&folded), ["shop-web/a.txt", "shop-api/b.rs"]);
}
#[test]
fn a_fold_prefixes_a_rename_s_old_path_and_has_git_if_any_copy_has() {
    let mut api = copy("shop-api", Read, &["b.rs"]);
    api.files[0].from = Some("a.rs".into());
    let folded = fold_changes(answer(vec![CopyChanges { git: false, ..copy("notes", Read, &[]) }, api])).unwrap();
    assert!(folded.git);
    assert_eq!(folded.files[0].from.as_deref(), Some("shop-api/a.rs"));
}
#[test]
fn a_copy_not_read_fails_as_today_s_route_did() {
    let slow = fold_changes(answer(vec![copy("shop-web", CopyState::TimedOut, &[])])).unwrap_err();
    assert!(matches!(slow, LinkError::Client(ClientError::Api { status: 504, ref code, .. }) if code == "agent_files_timeout"));
    let gone = fold_changes(answer(vec![copy("shop-web", CopyState::Gone, &[])])).unwrap_err();
    assert!(matches!(gone, LinkError::Client(ClientError::Api { status: 400, ref code, .. }) if code == "invalid_path"));
}
```

- [ ] **Step 2: Run them to see them fail.** `cargo test -p smithagents-server --test agent_copies`, `cargo test -p smithagents-app --lib link::agent_tools`: compile errors.

- [ ] **Step 3: Implement the core.** The types and members above, with doc comments (a copy's `base` is the branch its changes are counted against; `branch` and `base` are none for a folder agent; `working_copies` holds the live copies in the set's order, or one entry built from the agent's row for an agent with no set; `has_set` says the agent works in its unit's copies). `PROTOCOL` becomes the number on `main` plus one, which the coordinator sets again after the rebase, with a history line: "an agent's `working_copies`, `work_session_id` and `has_set`; an intent's `more_repo_ids`; `GET /v1/agents/{id}/changes` answers each working copy" (the rule beside the constant asks for it: an older app reading a `changes` answer of the new shape would fail to decode it).

- [ ] **Step 4: Implement the store.** `agent_from_row` reads `work_session_id` and `has_set` (`working_copies` empty). `insert_agent_with_append` becomes one `BEGIN IMMEDIATE` transaction: the `work_sessions` row when `agent.work_session_id` is some (`INSERT OR IGNORE`), then the agent row with the two new columns. `insert_agent_with_copies` does the same and, in that transaction, `mark_copies_removed`'s update for `removed` and `insert_copies_in` for the agent's unit (`UnitKey::Intent(intent_id)` when the agent has an intent, else `UnitKey::Session(work_session_id)`; an agent with neither and copies is `StoreError::Corrupt`). `agents_with_copies` fills each agent in a fixed number of queries: for agents with `has_set`, the live rows of their units (one query over every such unit), each row as `AgentCopy { repo_id, name, branch: Some(branch), base: Some(base) }`; for the others, one entry from the agent's repository (one read of the repositories) and its intent's base branch (one read of the intents named): `name` by `repo_folder_name`, `branch` the agent's, `base` `Some(hosts::base_branch(intent, repo))` for a repository with source control, `None` for a plain one; an agent whose repository row is missing keeps an empty list. `get_agent`, `list_agents`, `list_agents_page` and `open_agents_of` pass their agents through it.

- [ ] **Step 5: Implement the creators.** In `create_agent_at` (folder and worktree agents), the container creator and `make_sandboxed_agent`: the new `Agent` has `work_session_id: opts.intent_id.is_none().then(WorkSessionId::new)`, `working_copies: Vec::new()`, `has_set: false`; after the insert, the agent is read back through `store.agent_with_copies(agent)`, and that value is published in `agent_created` and answered. (`agent_updated` already publishes agents read by `get_agent`.)

- [ ] **Step 6: The changes route.** `agent_changes` answers `AgentChanges { copies: vec![one] }`: `one` is today's listing (`ChangesListing::plain()` for a plain repository, else `list_changes_of` in time, as now) with `name` the agent's `working_copies[0].name`, `repo_id` the agent's, `state: CopyState::Read`. Its refusals stay as they are in this task (Task 6 makes a copy's time and absence states). The route's tests in `crates/server/tests/agent_files.rs` read the listing at `copies[0]`; `crates/app/tests/agent_tools.rs` and `crates/app/tests/model.rs` keep their fakes of `AgentToolCommands`, whose `changes` still answers a `ChangesListing`. In `crates/smithagentsd/tests/daemon_process.rs`, `a_daemon_runs_no_git_until_git_is_asked_for` compares `client.agent_changes(agent.id).await.unwrap()` with `AgentChanges { copies: vec![CopyChanges { name: "folder".into(), repo_id: plain.id, git: false, base: None, files: vec![], truncated: false, state: CopyState::Read }] }` in place of its `ChangesListing { git: false, base: None, files: vec![], truncated: false }` (its plain folder still runs no git).

- [ ] **Step 7: The client, the app and the wire files.** `Client::agent_changes` answers `AgentChanges`. `DaemonLink::changes` keeps its `ChangesListing` and maps the answer through `fold_changes` (Decision P26: the paths of several copies prefixed `name/`, a rename's `from` too, in the copies' order; `base` the first copy's; `git` if any; `truncated` if any; a copy `timed_out` gives `LinkError::Client(ClientError::Api { status: 504, code: "agent_files_timeout", message: "reading the agent's folder took too long" })`, one `gone` gives `ClientError::Api { status: 400, code: "invalid_path", message: "a path is relative to the agent's folder, separated by /, and stays inside it" }`, and one `unreadable` gives `ClientError::Api { status: 500, code: "git_error", message: "This working copy could not be read." }`; it logs nothing). `wire_types!` gains `AgentChanges`, `AgentCopy`, `CopyChanges` and `CopyState`, one line each, in name order; the TypeScript template's `Agent` gains `work_session_id?: string | null;`, `working_copies?: AgentCopy[];` and `has_set?: boolean;` after `effort`, with `AgentCopy` written just before `AgentSandbox`, so that `AgentSandbox` still comes right before `Agent`. The template's test `the_wire_ts_names_every_isolation_and_the_agent_s_later_members` then has its `Agent` assertion end `  effort?: \"low\" | \"medium\" | \"high\" | \"xhigh\" | \"max\" | null;\n  work_session_id?: string | null;\n  working_copies?: AgentCopy[];\n  has_set?: boolean;\n}` (it ended at `effort`'s line and `}`), and its assertion of `export interface AgentSandbox {…}\n\nexport interface Agent {` keeps its text; `build_golden_agents` fills the three members (one agent with `has_set` and two copies). `cargo run -p contractgen -- generate`, then `cargo run -p contractgen -- check` exits 0.

- [ ] **Step 8: The literal sweep.** `cargo build --workspace --all-targets` names every `Agent` literal: give each `work_session_id: None, working_copies: Vec::new(), has_set: false`. Then `cargo test -p smithagents-server` and fix each comparison of a read agent with a literal with `expected_copies` (or, in a test that compares only what it set, by comparing with `working_copies` taken from the read agent).

- [ ] **Step 9: Run the tests.** `cargo test -p smithagents-core`, `cargo test -p smithagents-server`, `cargo test -p smithagents-client`, `cargo test -p smithagents-app`, `cargo test -p contractgen`: all pass.

- [ ] **Step 10: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`: `cargo test exit 0` and the three other exits 0.

- [ ] **Step 11: Commit.** `feat(core): an agent's working copies and session, and the changes of each copy, on the wire`

## Task 3: The wire: the repositories an intent works in beside its own

**Files:**
- Modify: `crates/core/src/intent.rs` (`Intent.more_repo_ids`, `CreateIntentRequest.more_repo_ids`, `Patch.more_repo_ids`, `MAX_MORE_REPOS`), `crates/server/src/store/intents.rs` (`intent_from_row`, `insert_intent`, `update_intent`), `crates/server/src/intents/lifecycle.rs` (`create_now`, `update_now`), `crates/server/src/intents/error.rs` (`InvalidRepositories`), `crates/server/src/api/tests.rs` (the exhaustive lists of `IntentError`); the three generated files
- Modify (literal sweep): every `Intent`, `CreateIntentRequest` and `Patch` literal the compiler names, `crates/app/tests/intent_vm.rs` and `crates/app/tests/common/intents.rs` among them
- Test: `crates/server/tests/intents.rs`

**Interfaces:**
- Consumes: Task 2's `PROTOCOL` (not raised again); `Store::get_repo`; `Repo::is_plain`.
- Produces:
```rust
// crates/core/src/intent.rs
/// The most repositories an intent names beside its own.
pub const MAX_MORE_REPOS: usize = 30;
// Intent gains, #[serde(default)]:
pub more_repo_ids: Vec<RepoId>,
// CreateIntentRequest gains, #[serde(default, skip_serializing_if = "Vec::is_empty")]:
pub more_repo_ids: Vec<RepoId>,
// Patch gains, #[serde(default, skip_serializing_if = "Option::is_none")]:
pub more_repo_ids: Option<Vec<RepoId>>,
// crates/server/src/intents/error.rs
IntentError::InvalidRepositories, // 400 invalid_repositories, Display: the Texts sentence
pub(super) async fn checked_more_repos(store: &Store, primary: RepoId, ids: &[RepoId]) -> Result<Vec<RepoId>, IntentError>;
```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/intents.rs` (its `fx()`; `fx.repo(name)` makes repositories with source control; a plain one is added with `AddSourceControl::None`):

```rust
#[tokio::test]
async fn an_intent_is_made_with_the_repositories_it_also_works_in() {
    let i = fx.svc.create(CreateIntentRequest { kind: None, repo_id: Some(web.id),
        seed: SeedInput::Text("make it faster".into()), more_repo_ids: vec![api.id, meta.id] }).await.unwrap();
    assert_eq!(i.more_repo_ids, [api.id, meta.id]);
    assert_eq!(fx.store.get_intent(i.id).await.unwrap().unwrap().more_repo_ids, [api.id, meta.id]);
}

#[tokio::test]
async fn a_patch_replaces_the_list_whole_and_its_absence_keeps_it() {
    let i = fx.svc.update(id, Patch { more_repo_ids: Some(vec![meta.id]), ..Default::default() }).await.unwrap();
    assert_eq!(i.more_repo_ids, [meta.id]);
    let i = fx.svc.update(id, Patch { title: Some("Faster".into()), ..Default::default() }).await.unwrap();
    assert_eq!(i.more_repo_ids, [meta.id]);
}

#[tokio::test]
async fn repositories_that_cannot_be_named_are_invalid_repositories() {
    for ids in [vec![RepoId::new()], vec![plain.id], vec![web.id], vec![api.id, api.id], thirty_one_repos] {
        let refused = fx.svc.create(request(web.id, ids)).await.unwrap_err();
        assert_eq!(refused.status_and_code(), (StatusCode::BAD_REQUEST, "invalid_repositories"));
        assert_eq!(refused.to_string(), "The other repositories of an intent must be repositories of this runtime with source control, other than its own, each named once, at most 30.");
    }
    let refused = fx.svc.update(id, Patch { more_repo_ids: Some(vec![plain.id]), ..Default::default() }).await.unwrap_err();
    assert_eq!(refused.status_and_code(), (StatusCode::BAD_REQUEST, "invalid_repositories"));
}

#[tokio::test]
async fn a_new_primary_leaves_the_list_and_the_rest_stay() {
    let i = fx.svc.update(id, Patch { repo_id: Some(api.id), ..Default::default() }).await.unwrap();
    assert_eq!(i.more_repo_ids, [meta.id]); // was [api, meta]
}

```

- [ ] **Step 2: Run them to see them fail.** `cargo test -p smithagents-server --test intents`: compile errors.

- [ ] **Step 3: Implement.** The members and constant. The store reads `more_repo_ids_json` in `intent_from_row` (a value that is not a JSON array of ids is `StoreError::Corrupt`) and writes it in `insert_intent` and `update_intent`. `checked_more_repos`: every id is a repository this daemon has, with source control, not `primary`, named once, at most `MAX_MORE_REPOS`; else `InvalidRepositories` (no id, no path in its sentence or its log). `create_now` checks `req.more_repo_ids` once the primary is known and stores them; `update_now` counts `patch.more_repo_ids` as a change (with the title, kind, behaviour and repository), checks it against the primary the patch leaves, replaces the list whole, and when the primary changes removes the new primary from the list (Decision P20). `IntentError::InvalidRepositories` gets its code, its 400 status and its `logged` text (the code), and its place in `api/tests.rs`' exhaustive lists. The TypeScript template has no `Intent` interface: the schema and the golden carry the member; regenerate and check the wire files.

- [ ] **Step 4: The literal sweep.** `cargo build --workspace --all-targets`; every `Intent` literal gains `more_repo_ids: Vec::new()`, every `CreateIntentRequest` literal `more_repo_ids: Vec::new()`, every `Patch` literal without `..Default::default()` `more_repo_ids: None`.

- [ ] **Step 5: Run the tests.** `cargo test -p smithagents-server --test intents`, then the four crates' tests and `cargo test -p contractgen`: all pass.

- [ ] **Step 6: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 7: Commit.** `feat(intents): an intent names the repositories it works in beside its own`

## Task 4: The rules of a set and its refusals

**Files:**
- Create: `crates/server/src/working_copies/mod.rs`, `crates/server/src/working_copies/refusal.rs`
- Modify: `crates/server/src/lib.rs` (`pub mod working_copies;`), `crates/server/src/service/error.rs` (`ServiceError::Set` in its two exhaustive matches, `logged` and `status_and_code`), `crates/server/src/service/tests.rs` (the test below)
- Test: the `#[cfg(test)] mod tests` of `crates/server/src/working_copies/mod.rs`

**Interfaces:**
- Consumes: `Repo`, `RepoId`, `IntentId`, `MAX_SET_COPIES`, `MAX_MORE_REPOS`, `paths::repo_folder_name`, `UnitKey`.
- Produces:
```rust
// crates/server/src/working_copies/mod.rs
pub use crate::store::UnitKey;
/// One repository of a set, in its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member { pub repo: Repo, pub primary: bool, pub meta: bool }
/// An intent's set: the primary, then `more` in their order, then META, each once.
pub fn intent_members(primary: Repo, more: Vec<Repo>, meta: Option<Repo>) -> Vec<Member>;
/// A session's set from the runtime's usable repositories in the order they were added
/// (source control, folder there), and how many were left out past MAX_SET_COPIES: the
/// primary, then the rest in their order (META among them); past 32, the primary, META,
/// then the first of the rest.
pub fn session_members(primary: Repo, usable: Vec<Repo>, meta: Option<RepoId>) -> (Vec<Member>, usize);
/// Each member's copy name, in order: `stored` (a name a row of the unit already gives the
/// repository) first; else the folder's name, or with `-<8 hex of its id>` when a member
/// added earlier (created_at, then id), or a stored name, has it without case.
pub fn copy_names(members: &[Member], stored: &HashMap<RepoId, String>) -> Vec<String>;
/// `intent/<slug>`, or `intent/<slug>-<first 6 hex of the id>` when `taken`.
pub fn unit_branch(slug: &str, id: IntentId, taken: bool) -> String;
/// Whether a start of this kind makes a set: a primary with source control, a worktree, no sandbox.
pub fn gets_set(primary_has_source_control: bool, isolation: Isolation, sandbox: Option<SandboxKind>) -> bool;
// crates/server/src/working_copies/refusal.rs
pub enum SetCode { RepositoryUnusable, WorktreeExists, BranchExists, GitFailed }
impl SetCode { pub fn code(self) -> &'static str; } // repository_unusable, worktree_exists, branch_exists, git_error
pub struct SetRefusal { pub code: SetCode, pub sentence: String }
pub enum Unusable { FolderGone, NoSourceControl, NotOnThisRuntime }
pub fn unusable(name: Option<&str>, why: Unusable) -> SetRefusal;
pub fn in_the_way(name: &str, unit: &UnitKey, folder: &str) -> SetRefusal;
pub fn branch_taken(name: &str, branch: &str) -> SetRefusal;
/// Any other git failure while a copy is made: `{name} cannot be set up: git could not make its working copy.`
pub fn copy_failed(name: &str) -> SetRefusal;
// crates/server/src/service/error.rs
#[error("{}", .0.sentence)] Set(SetRefusal), // the status and code of its SetCode (409, or 500 for GitFailed); logged as `refused: {code}`, as Container, Sandbox, Host and Clone are
```

- [ ] **Step 1: Write the failing tests** (pure; repositories built in the test with made-up paths `/path/to/shop-web` and set `created_at`s):

```rust
#[test]
fn an_intent_s_set_is_the_primary_then_its_choice_then_meta_each_once() {
    let m = intent_members(web.clone(), vec![api.clone(), meta.clone(), api.clone()], Some(meta.clone()));
    assert_eq!(ids(&m), [web.id, api.id, meta.id]);
    assert!(m[0].primary && m[2].meta);
}
#[test]
fn meta_as_the_primary_is_there_once_and_is_the_primary() {
    let m = intent_members(meta.clone(), vec![web.clone()], Some(meta.clone()));
    assert_eq!(ids(&m), [meta.id, web.id]);
    assert!(m[0].primary && m[0].meta && !m[1].meta);
}
#[test]
fn a_session_takes_every_usable_repository_in_the_order_added() {
    let (m, left) = session_members(api.clone(), vec![web.clone(), api.clone(), meta.clone()], Some(meta.id));
    assert_eq!(ids(&m), [api.id, web.id, meta.id]);
    assert_eq!(left, 0);
}
#[test]
fn a_session_past_32_keeps_the_primary_and_meta_first_and_says_how_many_were_left() {
    let r = repos(40); // made-up paths, added in this order; META is r[39]
    let (m, left) = session_members(r[5].clone(), r.clone(), Some(r[39].id));
    assert_eq!(m.len(), 32);
    assert_eq!((m[0].repo.id, m[1].repo.id), (r[5].id, r[39].id));
    assert_eq!(left, 8);
}
#[test]
fn two_folders_named_alike_without_case_keep_the_earlier_bare() {
    // "/a/Shop-Web" added first, "/b/shop-web" later
    assert_eq!(copy_names(&m, &HashMap::new()), ["Shop-Web", format!("shop-web-{}", &hex8(later.id))]);
}
#[test]
fn a_stored_name_is_kept_and_a_new_name_passes_it() {
    // "/a/shop-web" added first, "/b/shop-web" later; the unit already has a copy of the later one named "shop-web"
    let stored = HashMap::from([(later.id, "shop-web".to_string())]);
    let m = intent_members(earlier.clone(), vec![later.clone()], None);
    assert_eq!(copy_names(&m, &stored), [format!("shop-web-{}", hex8(earlier.id)), "shop-web".to_string()]);
}
#[test]
fn a_path_with_no_last_name_is_repo() {
    assert_eq!(repo_folder_name(Path::new("/")), "repo");
}
#[test]
fn the_unit_branch_takes_six_hex_of_the_intent_when_taken() {
    assert_eq!(unit_branch("fix-login", id, false), "intent/fix-login");
    assert_eq!(unit_branch("fix-login", id, true), format!("intent/fix-login-{}", &id.0.simple().to_string()[..6]));
    assert!(!unit_branch("fix-login", id, true).contains("--"));
}
#[test]
fn only_a_worktree_with_no_sandbox_and_source_control_gets_a_set() {
    assert!(gets_set(true, Isolation::Worktree, None));
    assert!(!gets_set(false, Isolation::Worktree, None));
    assert!(!gets_set(true, Isolation::Container, None));
    assert!(!gets_set(true, Isolation::Worktree, Some(SandboxKind::StrandsBox)));
}
#[test]
fn the_refusals_say_the_design_s_sentences() {
    assert_eq!(unusable(Some("shop-api"), Unusable::FolderGone).sentence, "shop-api cannot be used for this intent: its folder is gone.");
    assert_eq!(unusable(Some("shop-api"), Unusable::NoSourceControl).sentence, "shop-api cannot be used for this intent: it has no source control.");
    assert_eq!(unusable(Some("shop-api"), Unusable::NotOnThisRuntime).sentence, "shop-api cannot be used for this intent: it is not on this runtime.");
    assert_eq!(unusable(None, Unusable::NotOnThisRuntime).sentence, "One of the repositories this intent names cannot be used: it is not on this runtime.");
    assert_eq!(in_the_way("shop-api", &UnitKey::Intent(id), "shop-api").sentence,
        format!("shop-api cannot be set up: worktrees/intent-{id}/worktree/shop-api is in the way. Move or delete that folder, then start again."));
    assert_eq!(branch_taken("shop-api", "intent/fix-login").sentence, "shop-api cannot be set up: its branch intent/fix-login is already there for other work. Make a new intent to work on another branch.");
    assert_eq!(copy_failed("shop-api").sentence, "shop-api cannot be set up: git could not make its working copy.");
}
```

And in `crates/server/src/service/tests.rs`, beside `a_mode_s_refusal_is_logged_by_its_code`: `ServiceError::Set` answers 409 with `repository_unusable`, `worktree_exists` and `branch_exists`, 500 with `git_error` for `GitFailed`, and its `logged()` is `refused: {code}` and never holds its sentence.

- [ ] **Step 2: Run them to see them fail.** `cargo test -p smithagents-server --lib working_copies`: compile errors.

- [ ] **Step 3: Implement** the module and the variant as the interfaces say. The functions are pure (no store, no disk, no git). Doc comments say each rule in the design's words without naming a decision.

- [ ] **Step 4: Run the tests.** `cargo test -p smithagents-server --lib`: all pass.

- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit.** `feat(server): the rules of a set of working copies and its refusals`

## Task 5: git and the folders of a unit

**Files:**
- Modify: `crates/server/src/git/worktree.rs` (`create_worktree_at`, `add_worktree_on_branch`, `WorktreeEntry.branch`, `worktree_entry_of`; `create_worktree_with` calls `create_worktree_at`), `crates/server/src/paths.rs` (`unit_dir`, `unit_worktree_dir`)
- Test: `crates/server/tests/working_copy_git.rs`

**Interfaces:**
- Consumes: `git_ok`, `is_taken`, `worktree_add_failure`, `discard_unfinished_worktree`, `untrusted_worktree`, `Checkout`, `checkout_timeout`, `common_dir`, `list_worktrees`; `UnitKey::folder_name`; Task 2's `common::scratch_git`; Task 2's `common::sets::daemon_git`; `common::agent_files::World` (its stand-in `git`, `git_in`, `commit_all`).
- Produces:
```rust
// crates/server/src/git/worktree.rs
/// Creates `branch` from `base` in a new worktree at exactly `dir`, tracking nothing; the
/// checkout runs as `checkout` says. An existing branch is BranchExists before git makes
/// anything; so is a taken `dir` (a file, a link, or a folder that cannot be read or holds
/// anything), as WorktreeExists. git's own refusal of `dir` (a worktree still registered
/// there whose folder is gone, or a folder filled since) is WorktreeExists too, but comes
/// after git made `branch`, which it keeps.
pub async fn create_worktree_at(repo_root: &Path, dir: &Path, branch: &str, base: &str, checkout: Checkout) -> Result<(), GitError>;
/// Checks out the existing local `branch` in a new worktree at exactly `dir`, as the
/// repository's configuration says. A taken `dir` is WorktreeExists; a branch checked out
/// in another worktree is BranchExists.
pub async fn add_worktree_on_branch(repo_root: &Path, dir: &Path, branch: &str) -> Result<(), GitError>;
pub struct WorktreeEntry { pub path: PathBuf, pub locked: Option<String>,
    /// The branch checked out there (`refs/heads/` taken off); none when detached.
    pub branch: Option<String> }
/// The name of the entry under the repository's `<common dir>/worktrees/` whose `gitdir`
/// names `copy`'s `.git`, compared on canonical paths; read from the repository's side,
/// never from the copy.
pub async fn worktree_entry_of(repo_root: &Path, copy: &Path) -> Result<Option<String>, GitError>;
// crates/server/src/paths.rs
pub fn unit_dir(&self, unit: &UnitKey) -> PathBuf;          // worktrees_dir()/<folder_name>
pub fn unit_worktree_dir(&self, unit: &UnitKey) -> PathBuf; // unit_dir/worktree
```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/working_copy_git.rs`. Each first calls `common::sets::daemon_git()` (Decision P21), then runs the daemon's git as `World`'s stand-in (the body of each async test inside `with_git_program(world.git.clone(), async { … })`) and the test's own git through `world.git_in`. The world of each: `world = World::new().await`; `web = world.folder("shop-web")` made a repository on `main` with `world.commit_all`; `place = world.root.join("worktrees/intent-x/worktree/shop-web")` and `other_place = world.root.join("worktrees/intent-y/worktree/shop-web")`, neither made; `canonical(p)` is `p.canonicalize().unwrap()`:

```rust
#[tokio::test]
async fn a_copy_is_made_at_exactly_its_place_on_a_new_branch() {
    create_worktree_at(&web, &place, "intent/fix-login", "main", Checkout::Configured).await.unwrap();
    assert_eq!(world.git_in(&place, &["branch", "--show-current"]), "intent/fix-login");
}
#[tokio::test]
async fn a_taken_place_makes_no_branch() {
    std::fs::create_dir_all(&place).unwrap();
    std::fs::write(place.join("note.txt"), "mine").unwrap();
    let e = create_worktree_at(&web, &place, "intent/fix-login", "main", Checkout::Configured).await.unwrap_err();
    assert!(matches!(e, GitError::WorktreeExists(_)));
    assert_eq!(world.git_in(&web, &["branch", "--list", "intent/fix-login"]), "");
}
#[tokio::test]
async fn an_existing_branch_is_checked_out_at_the_place() {
    world.git_in(&web, &["branch", "intent/fix-login"]);
    add_worktree_on_branch(&web, &place, "intent/fix-login").await.unwrap();
    assert_eq!(world.git_in(&place, &["branch", "--show-current"]), "intent/fix-login");
}
#[tokio::test]
async fn a_branch_checked_out_elsewhere_is_branch_exists() {
    world.git_in(&web, &["branch", "intent/fix-login"]);
    add_worktree_on_branch(&web, &place, "intent/fix-login").await.unwrap();
    let e = add_worktree_on_branch(&web, &other_place, "intent/fix-login").await.unwrap_err();
    assert!(matches!(e, GitError::BranchExists(_)));
}
#[tokio::test]
async fn the_list_gives_each_worktree_s_branch() {
    create_worktree_at(&web, &place, "intent/fix-login", "main", Checkout::Configured).await.unwrap();
    create_worktree_at(&web, &other_place, "intent/other", "main", Checkout::Configured).await.unwrap();
    world.git_in(&other_place, &["checkout", "-q", "--detach"]);
    let list = list_worktrees(&web).await.unwrap();
    let branch_at = |p: &Path| list.iter().find(|e| e.path == canonical(p)).unwrap().branch.clone();
    assert_eq!(branch_at(&place).as_deref(), Some("intent/fix-login"));
    assert_eq!(branch_at(&other_place), None);
}
#[tokio::test]
async fn a_copy_s_entry_is_found_from_the_repository_s_side() {
    // two copies of web, both folders named shop-web: git names their entries shop-web and shop-web1
    create_worktree_at(&web, &place, "intent/a", "main", Checkout::Configured).await.unwrap();
    create_worktree_at(&web, &other_place, "intent/b", "main", Checkout::Configured).await.unwrap();
    let (first_entry, second) = (web.join(".git/worktrees/shop-web"), other_place.clone());
    assert_eq!(worktree_entry_of(&web, &place).await.unwrap().as_deref(), Some("shop-web"));
    assert_eq!(worktree_entry_of(&web, &second).await.unwrap().as_deref(), Some("shop-web1"));
    // the copy's own .git file rewritten to name the other entry changes nothing
    std::fs::write(second.join(".git"), format!("gitdir: {}\n", first_entry.display())).unwrap();
    assert_eq!(worktree_entry_of(&web, &second).await.unwrap().as_deref(), Some("shop-web1"));
    assert_eq!(worktree_entry_of(&web, &world.folder("elsewhere")).await.unwrap(), None);
}
#[test]
fn a_unit_s_folders_are_under_worktrees() {
    let paths = Paths { home: PathBuf::from("/path/to/home") };
    let ws = WorkSessionId::new();
    let unit = UnitKey::Session(ws);
    assert_eq!(paths.unit_dir(&unit), PathBuf::from(format!("/path/to/home/worktrees/session-{ws}")));
    assert_eq!(paths.unit_worktree_dir(&unit), PathBuf::from(format!("/path/to/home/worktrees/session-{ws}/worktree")));
}
```

- [ ] **Step 2: Run them to see them fail.** `cargo test -p smithagents-server --test working_copy_git`: compile errors.

- [ ] **Step 3: Implement.** `create_worktree_at` is `create_worktree_with`'s body with the folder given (`tokio::fs::create_dir_all` of its parent, the same `is_taken`, branch, untrusted and time-out paths); `create_worktree_with` computes its folder and calls it, unchanged in behaviour. `add_worktree_on_branch`: `is_taken` first, then `git worktree add -- <dir> <branch>` (`Checkout::Configured`, `checkout_timeout`), a failure classified by `worktree_add_failure` with git's "is already checked out at" or "is already used by worktree at" read as `BranchExists`; a time-out takes back the folder's registration only (`git worktree remove --force --force -- <dir>`), never the branch, which it did not make. `list_worktrees` reads each entry's `branch refs/heads/<name>` field. `worktree_entry_of` reads `common_dir(repo_root)` and, for each folder under its `worktrees/`, the first line of its `gitdir` file (at most 4 KiB read): the entry whose line, a path ending `/.git`, has the canonical parent equal to `copy`'s canonical path. It reads no file inside `copy`. `Paths::unit_dir` and `unit_worktree_dir` as the interfaces say.

- [ ] **Step 4: Run the tests.** `cargo test -p smithagents-server --test working_copy_git`, then `cargo test -p smithagents-server --lib git`: all pass (the existing worktree tests unchanged).

- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit.** `feat(server): make a worktree at a given place and find its entry from the repository`

## Task 6: Files and Changed files read each working copy

**Files:**
- Modify: `crates/server/src/agent_files.rs` (`list_folder_of`; `list_changes_in` taken out of `list_changes_of`; `changes_of`), `crates/server/src/api/agent_files.rs` (`agent_changes`), `docs/plugins.md` ("An agent's files and changes" and the routes table's `changes` row)
- Modify: `crates/server/tests/agent_files.rs` (a slow read is now a copy's `timed_out`, a gone folder its `gone`)
- Test: `crates/server/tests/set_files.rs`

**Interfaces:**
- Consumes: Task 1's `live_copies`, Task 2's `AgentChanges`, `CopyChanges`, `CopyState`, `Agent.has_set`, `Agent.working_copies`, `insert_agent_with_copies`; `git::local_timeout`, `git::with_git_timeout`; Task 2's `common::sets::daemon_git`; `common::agent_files::World` and its `stand_in_around`.
- Produces:
```rust
// crates/server/src/agent_files.rs
/// The most time one copy's changes may take: under the client's 30-second read, so the
/// others are still answered.
pub(crate) const COPY_READ_TIME: Duration = Duration::from_secs(20);
/// One copy to read: its name, repository, folder, base, and whether it has source control.
pub(crate) struct CopyToRead { pub name: String, pub repo_id: RepoId, pub folder: PathBuf,
    pub base: Option<String>, pub git: bool }
/// Each copy's changes, all read at once in this task, each within
/// `min(local_timeout(), COPY_READ_TIME)`, in the given order.
pub(crate) async fn changes_of(copies: Vec<CopyToRead>) -> Result<AgentChanges, ServiceError>;
pub(crate) async fn list_changes_in(folder: &Path, base: &str, read_max: u64) -> Result<ChangesListing, ServiceError>;
```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/set_files.rs`. The world: `common::sets::daemon_git()` first (Decision P21), then `World::new()`; two repositories `shop-web` and `shop-api` made with `world.commit_all`; a session unit's `worktree/` under `world.root`; a copy of each made by `world.git_in(repo, &["worktree", "add", "-b", "agent/mercury-1a2b3c4d", <copy>])`; an agent row with `has_set: true`, its `worktree_path` the `worktree/` folder, stored with `insert_agent_with_copies` and two `NewCopy`s (ord 0 and 1, base `main`):

```rust
#[tokio::test]
async fn files_lists_the_root_without_git() {
    std::fs::write(worktree.join("notes.txt"), "the agent's").unwrap();
    let (status, listing) = world.get(&files(agent.id, "")).await;
    assert_eq!(status, 200);
    assert_eq!(names(&listing), ["shop-api", "shop-web", "notes.txt"]);
    assert!(!world.git_dir.join("calls").exists(), "no git ran for the root");
}
#[tokio::test]
async fn files_below_a_copy_leaves_out_what_it_ignores() {
    write(&web_copy, ".gitignore", "target/\n"); mkdir(&web_copy, "target"); mkdir(&web_copy, "src");
    let (_, listing) = world.get(&files(agent.id, "shop-web")).await;
    assert_eq!(names(&listing), ["src", ".gitignore"]);
}
#[tokio::test]
async fn changes_answers_each_copy_in_the_set_s_order() {
    write(&web_copy, "a.txt", "changed"); write(&api_copy, "b.rs", "new");
    let (status, body) = world.get(&changes(agent.id)).await;
    assert_eq!(status, 200);
    let copies = body["copies"].as_array().unwrap();
    assert_eq!((copies[0]["name"].as_str(), copies[1]["name"].as_str()), (Some("shop-web"), Some("shop-api")));
    assert_eq!(paths_of(&copies[0]), ["a.txt"]);
    assert_eq!(paths_of(&copies[1]), ["b.rs"]);
    assert!(copies.iter().all(|c| c["state"] == "read" && c["base"] == "main"));
}
#[tokio::test]
async fn a_slow_copy_times_out_and_the_others_are_answered() {
    // shop-api is held with World's `slow` file: a stand-in that, in shop-api's copy only, waits
    // before `git merge-base` while the file is there (20 s at most, as World's stand-in waits);
    // the test removes the file once answered, so the held git ends
    let slow = world.git_dir.join("slow");
    std::fs::write(&slow, "").unwrap();
    let wait = format!("case \"$PWD\" in */shop-api) n=0; while [ -e '{}' ] && [ \"$n\" -lt 400 ]; do sleep 0.05; n=$((n + 1)); done ;; esac", slow.display());
    let held = world.stand_in_around("merge-base", &wait, "");
    let (status, body) = with_git_timeout(Duration::from_secs(2), world.get_with(&held, &changes(agent.id))).await;
    std::fs::remove_file(&slow).unwrap();
    assert_eq!(status, 200);
    assert_eq!(body["copies"][0]["state"], "read");
    assert_eq!(body["copies"][1]["state"], "timed_out");
    assert_eq!(body["copies"][1]["files"], json!([]));
}
#[tokio::test]
async fn a_gone_copy_is_gone_and_runs_no_git() {
    std::fs::remove_dir_all(&api_copy).unwrap(); // the test's own scratch copy
    let (status, body) = world.get(&changes(agent.id)).await;
    assert_eq!(status, 200);
    assert_eq!(body["copies"][1]["state"], "gone");
    assert_eq!(body["copies"][0]["state"], "read");
    // With both copies gone, a read adds no line to the stand-in's `<git_dir>/calls`.
    let calls = || std::fs::read_to_string(world.git_dir.join("calls")).unwrap_or_default().lines().count();
    let before = calls();
    std::fs::remove_dir_all(&web_copy).unwrap();
    let (_, body) = world.get(&changes(agent.id)).await;
    assert_eq!((body["copies"][0]["state"].as_str(), body["copies"][1]["state"].as_str()), (Some("gone"), Some("gone")));
    assert_eq!(calls(), before, "no git ran for a gone copy");
}
#[tokio::test]
async fn an_agent_without_a_set_answers_its_one_copy_as_before() {
    let docs = world.folder("shop-docs");
    world.commit_all(&docs);
    let lone = world.agent(&docs, true).await; // World's own row: no set
    write(&lone.worktree_path, "c.txt", "changed");
    let (status, body) = world.get(&changes(lone.id)).await;
    assert_eq!(status, 200);
    let copies = body["copies"].as_array().unwrap();
    assert_eq!(copies.len(), 1);
    assert_eq!((copies[0]["name"].as_str(), copies[0]["state"].as_str()), (Some("shop-docs"), Some("read")));
    assert_eq!(paths_of(&copies[0]), ["c.txt"]);
}
```

(`World::get_with` runs the route in the test's own task, which is how its stand-in reaches the daemon's git today, so `with_git_timeout` around it reaches `local_timeout()` the same way.)

- [ ] **Step 2: Run them to see them fail.** `cargo test -p smithagents-server --test set_files`.

- [ ] **Step 3: Implement Files.** In `list_folder_of`, for an agent with `has_set` (Decision P32): at the root, the entries with no git; below, git's ignores are read in the folder opened when the path's first part is the name of one of `agent.working_copies`, and no git runs otherwise. Everything else (segments, links, bounds, sizes) is as it is.

- [ ] **Step 4: Implement Changed files.** `list_changes_in` is `list_changes_of`'s body for one folder with the untracked-file budget given; `list_changes_of` calls it with `ANSWER_READ_MAX`. `changes_of` reads every copy together (`futures::future::join_all`): a copy with `git` false answers `git: false`, no files, `read`, and runs nothing; a copy whose folder is not a directory answers `gone` and runs no git; else `list_changes_in(folder, base, ANSWER_READ_MAX / n)` within `min(git::local_timeout(), COPY_READ_TIME)`, its time or `GitError::TimedOut` answering `timed_out` with no files; any other error is, in this order, `gone` when the copy's place is no longer a folder (the same check, run again), `unreadable` with no files when the copy is there but git cannot read it as a working copy (`ServiceError::Git` of `NotAGitRepo`, `NotRepoRoot`, `BareRepo`, `PathNotFound`, `NoDefaultBranch`, `Command` or `Failed`, and every `invalid_path` while the folder is there (git that could not start, or a folder that cannot be listed), logged once per copy as `copy unreadable: <variant>` with the agent's id alone), and otherwise (git not installed, `UnsafeArgument`, any other `Io` or error: the daemon's or the machine's faults) a refusal of the whole answer as today. `agent_changes`: an agent with `has_set` reads `store.live_copies(unit)` (a row with no path is left out) into `CopyToRead`s, each against its row's `base`; an agent with no set gives one from its row as Task 2 did (folder `worktree_path`, base by `hosts::base_branch`, `git` from its repository). The whole-read `in_time` is no longer wrapped around `changes` (each copy has its own time); `files` keeps it.

- [ ] **Step 5: Fix the existing route tests** in `crates/server/tests/agent_files.rs`: a read that used to answer 504 `agent_files_timeout` answers 200 with `copies[0].state` `timed_out`; one whose folder is gone, 200 with `gone`. The other refusals (404, 409, `invalid_path` of `files`) are unchanged.

- [ ] **Step 6: The guide.** In `docs/plugins.md`, the routes table's row becomes: `` `GET /v1/agents/{id}/changes` | The files each working copy of the agent changes since its branch left its base: `{"copies": [{"name", "repo_id", "git", "base", "files": [...], "truncated", "state"}]}` (below). `` In "An agent's files and changes": the folder an agent with working copies of several repositories works in holds one folder per copy; `files` lists that folder with no git and, below a copy's folder, leaves out what that copy's git ignores; `changes` answers one entry per copy in the set's order (an agent with no such folder answers one), each as the listing described, its paths relative to that copy, `state` `read`, `timed_out` (its git ran past its 20 seconds; the others are still answered), `gone` (its folder is not there) or `unreadable` (its place is there but git could not read it); a repository added without source control answers its one copy with `"git": false`. The bounds become: 1,000 files per copy; an untracked file's lines are counted from at most 16 MiB of it, and all the untracked files of one answer from 64 MiB shared evenly among its copies; each copy is read within 20 seconds, all at once. The refusal `504 agent_files_timeout` stays for `files` alone. The example JSON shows two copies (`shop-web` read, `shop-api` `timed_out`).

- [ ] **Step 7: Run the tests.** `cargo test -p smithagents-server --test set_files --test agent_files`: all pass.

- [ ] **Step 8: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 9: Commit.** `feat(server): Files and Changed files read each working copy of an agent`

## Task 7: The other readers of an agent's one repository

**Files:**
- Modify: `crates/server/src/record_links.rs` (`agent_links`, `on_worktree`, `repositories_named`), `crates/server/src/store/working_copies.rs` (`repo_in_use`, `held_branches`), `crates/server/src/repo_coord.rs` (`set_source_control`), `crates/server/src/intents/execution.rs` (`create_intent_agent`'s container arm reads `Store::held_branches`; `startable`'s disk floor), `crates/server/src/service/turn.rs` (the turn's end), `crates/server/src/feedback/mod.rs` (`meta_repo`, beside `FEEDBACK_KEY`; Tasks 8, 9 and 10 read META through it)
- Test: `crates/server/tests/record_links.rs`, `crates/server/tests/working_copies_store.rs`, `crates/server/tests/intents.rs`, `crates/server/tests/containers.rs`, `crates/server/tests/agent_copies.rs` (its fixture gains `wait_turn_over`, copied from the `Fx` of `crates/server/tests/intents.rs`, its `.expect` written `unwrap_or_else(|_| panic!("the turn did not end"))`)

**Interfaces:**
- Consumes: `Agent::copy_folders`, `Agent.working_copies`, `Store::live_copy_branches`, `Store::touch_copies`, `working_copies::gets_set`, `intent_isolation`, `intent_sandbox`, `effective_meta_repo`, `FEEDBACK_KEY`.
- Produces:
```rust
// crates/server/src/feedback/mod.rs
/// The runtime's META repository as Feedback reads it: the stored setting through
/// `effective_meta_repo` over `repos`.
pub(crate) async fn meta_repo(store: &Store, repos: &[Repo]) -> Result<Option<RepoId>, StoreError>;
impl Store {
    /// Whether turning the repository's source control off must wait: an open agent's
    /// repository, an open agent with a live copy of it, or an intent not resolved that
    /// names it in its other repositories.
    pub async fn repo_in_use(&self, repo_id: RepoId) -> Result<bool, StoreError>;
    /// The branches a container intent of the repository must not take: every agent
    /// row's of it (closed ones too) and every live copy's, each once.
    pub async fn held_branches(&self, repo_id: RepoId) -> Result<Vec<String>, StoreError>;
}
```

- [ ] **Step 1: Write the failing tests.**

```rust
// crates/server/tests/record_links.rs (the file's world, add_repo, agent_at, keys, agents_of, text_of)
#[tokio::test]
async fn a_record_links_an_agent_with_working_copies_through_any_copy() {
    let world = world().await;
    let store = &world.store;
    let api = add_repo(store, &world._tmp, "shop-api", "https://github.com/octo-org/shop-api.git").await;
    let ws = WorkSessionId::new();
    let unit = world._tmp.path().join(format!("home/worktrees/session-{ws}/worktree"));
    let agent = Agent { has_set: true, work_session_id: Some(ws),
        ..agent_at(world.widgets.id, &unit, Some("agent/mercury-1a2b3c4d")) };
    // copy_in(unit, repo, name, ord): a NewCopy at unit/name on agent/mercury-1a2b3c4d, base main
    let copies = [copy_in(&unit, &world.widgets, "widgets", 0), copy_in(&unit, &api, "shop-api", 1)];
    store.insert_agent_with_copies(&agent, None, &copies, &[]).await.unwrap();
    let agents = |k: LinkKeys| agents_of(store, k);
    assert_eq!(agents(keys(Some(&text_of(&unit.join("shop-api"))), None, None)).await, [agent.id]);
    assert_eq!(agents(keys(Some(&text_of(&unit)), None, None)).await, [agent.id]);
    assert_eq!(agents(keys(Some(&text_of(&unit.join("shop-docs"))), None, None)).await, Vec::<AgentId>::new());
    assert_eq!(agents(keys(None, Some("github.com/octo-org/shop-api"), Some("agent/mercury-1a2b3c4d"))).await, [agent.id]);
}
// crates/server/tests/working_copies_store.rs
#[tokio::test]
async fn a_live_copy_of_an_open_agent_holds_its_repository_in_use() {
    // the world's copies web and api are unit's (session ws): an open agent with a set works there
    let agent = Agent { has_set: true, work_session_id: Some(ws), ..agent_row(&web_repo, None) };
    store.insert_agent_with_copies(&agent, None, &[], &[]).await.unwrap();
    assert!(store.repo_in_use(api.id).await.unwrap());
    store.close_agent(agent.id, Utc::now()).await.unwrap();
    assert!(!store.repo_in_use(api.id).await.unwrap());
}
#[tokio::test]
async fn an_unresolved_intent_naming_a_repository_holds_it_in_use() {
    let (mut i, first) = intent_of(web.id, vec![api.id]); // the intent and its first version; no agent anywhere
    store.insert_intent(&i, &first).await.unwrap();
    assert!(store.repo_in_use(api.id).await.unwrap());
    i.resolved_at = Some(Utc::now());
    store.save_intent(&i).await.unwrap();
    assert!(!store.repo_in_use(api.id).await.unwrap());
}
// crates/server/tests/working_copies_store.rs
#[tokio::test]
async fn a_container_intent_passes_over_a_set_s_branch() {
    // web_repo: a live copy on intent/fix-login in another intent's unit (no agent row holds that
    // name), a closed agent row on agent/old-1a2b3c4d, and a removed copy on intent/gone
    let mut held = store.held_branches(web_repo.id).await.unwrap();
    held.sort();
    assert_eq!(held, ["agent/old-1a2b3c4d", "intent/fix-login"]);
}
// crates/server/tests/intents.rs (its real_fx, which complete_intent needs, its probe and limits
// monitor, and the GIB the file already imports from smithagents_core::limits, to which import
// the test adds DiskReading; an existing binary: its git as on main)
#[tokio::test]
async fn an_intent_waits_while_a_repository_of_its_set_is_under_the_disk_floor() {
    let f = real_fx().await;
    let (web, api) = (f.repo("shop-web").await, f.repo("shop-api").await);
    f.probe.set_disks(Some(DiskReading { available_bytes: 500 * GIB, total_bytes: 1000 * GIB }));
    f.probe.set_disk(&api.path, Some(DiskReading { available_bytes: GIB, total_bytes: 1000 * GIB }));
    f.limits.sample_now().await;
    f.svc.set_agent_defaults(AgentDefaults { queue_limit: None,
        limits: Limits { disk_min_free_gb: Some(10), ..Limits::default() },
        ..AgentDefaults::default() }).await.unwrap();
    let mut both = f.complete_intent(&web, None, None).await;
    both.more_repo_ids = vec![api.id];
    f.store.save_intent(&both).await.unwrap();
    assert_eq!(f.svc.send(both.id).await.unwrap().state, IntentState::Queued);
    // An intent of the same repository that does not name shop-api is not held by its disk.
    let alone = f.complete_intent(&web, None, None).await;
    assert_eq!(f.svc.send(alone.id).await.unwrap().state, IntentState::Sent);
}
// crates/server/tests/containers.rs (its container_fixture over the fake engine; an existing
// binary: its git as on main)
#[tokio::test]
async fn a_container_intent_s_branch_passes_over_a_live_copy_s_branch() {
    let cx = container_fixture().await;
    claude_inside(&cx, None);
    let repo = cx.repo(Remote::Https).await;
    cx.set_default_isolation(Isolation::Container).await;
    // a live copy of repo on intent/fix-login in a session's unit; no agent row holds that name
    let held = NewCopy { id: WorkingCopyId::new(), repo_id: repo.id, name: "repo".into(),
        path: PathBuf::from("/path/to/home/worktrees/session-x/worktree/repo"),
        branch: "intent/fix-login".into(), base: "main".into(), git_entry: None, ord: 0 };
    cx.store.insert_copies(UnitKey::Session(WorkSessionId::new()), &[held], Utc::now()).await.unwrap();
    let x = cx.intent(&repo, "fix-login", None).await;
    let agent = cx.agent_of(&cx.intents.start(x.id).await.unwrap()).await;
    let hex = x.id.0.simple().to_string();
    assert_eq!(agent.isolation, Isolation::Container);
    assert_eq!(agent.branch, Some(format!("intent/fix-login-{}", &hex[..6])));
}
// crates/server/tests/agent_copies.rs
#[tokio::test]
async fn turning_source_control_off_waits_for_a_set_s_copy() {
    // an open agent of web with has_set and live copies of web, api and meta (as in
    // an_agent_with_a_set_answers_its_unit_s_live_copies_in_order)
    let refused = fx.agents.set_source_control(api.id, false).await.unwrap_err();
    assert!(matches!(refused, ServiceError::RepoInUse));
    fx.store.close_agent(agent.id, Utc::now()).await.unwrap();
    assert!(fx.agents.set_source_control(api.id, false).await.is_ok());
}
#[tokio::test]
async fn a_turn_s_end_touches_every_live_copy_of_the_unit() {
    // the agent and copies of the test above, stored at `made_at`; its folders made by the test
    // one turn on the fixture's TestHarness, waited for with the fixture's wait_turn_over (copied
    // from intents.rs' Fx)
    fx.agents.send_message(agent.id, "hello".into()).await.unwrap();
    fx.wait_turn_over(agent.id).await;
    let copies = fx.store.live_copies(UnitKey::Session(ws)).await.unwrap();
    assert_eq!(copies.len(), 3);
    assert!(copies.iter().all(|c| c.last_used_at > made_at));
}
```

- [ ] **Step 2: Run them to see them fail.** `cargo test -p smithagents-server --test record_links --test working_copies_store --test intents --test containers --test agent_copies`: compile errors, then the new tests fail.

- [ ] **Step 3: Implement.** Record links (Decision P24): `on_worktree` is true when the record's folder is `worktree_path` or one of `copy_folders()` (each compared as today); the branch match takes every `(repo_id, branch)` of `agent.working_copies` (the row's own for an agent with no set, as today), and `repositories_named` reads the repositories of those pairs. `Store::repo_in_use` (Decision P23): one query over `agents` (open, `repo_id`), `working_copies` joined to open agents with `has_set` through their unit (`intent_id`, or `work_session_id`), and `intents` with `resolved_at IS NULL` and the id in `json_each(more_repo_ids_json)`; `set_source_control` calls it where it called `has_open_agent_in_repo`. `Store::held_branches` answers what `create_intent_agent`'s container arm read inline (every agent row's branch of the repository) and `live_copy_branches`, without repeats; that arm passes it to `container_intent_branch`, which is unchanged. In `startable`, after `held.extend(gate.repos)`, an intent whose start would get a set (`gets_set` over its primary's source control, `intent_isolation` and `intent_sandbox` with the defaults already read) is removed from `open` when any of its `more_repo_ids`, or META (`feedback::meta_repo`), is in `gate.repos` (Decision P22; the repositories are read once per call). `feedback::meta_repo` reads the stored `FeedbackSettings` under `FEEDBACK_KEY` and answers `effective_meta_repo` of it over `repos`, as `targets` does. At a turn's end, before `persist_state(id, end.state())`, an agent with `has_set` gets `store.touch_copies(unit, Utc::now())`; a failure is logged by the agent's id and the store error's kind, and changes nothing else.

- [ ] **Step 4: Run the tests.** `cargo test -p smithagents-server`: all pass.

- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit.** `feat(server): record links, the repository in use, the container branch, the disk floor and the turn's end read working copies`

## Task 8: What an agent with working copies is told, and the polish pass

**Files:**
- Modify: `crates/server/src/brief.rs` (`Place::Set`, `SetBrief`, `CopyLine`, `set_append`, `session_append`, `REBASE_IN_EACH`, the left-out note; `evidence` and `idea_section` take the primary's name), `crates/server/src/polish.rs` (`pass1_request`, `pass2_request` take the other repositories' names), `crates/server/src/intents/polish.rs` (passes them), `crates/server/src/intents/execution.rs` (`launch_agent` gives `compose` the left-out names for an agent with no set)
- Modify: `crates/server/src/brief.rs`' `SYSTEM_APPEND` made `pub`, as `CONTAINER_SYSTEM_APPEND`, `IDEA_SYSTEM_APPEND` and `PLAIN_SYSTEM_APPEND` are
- Modify: `crates/server/tests/intents.rs`: its two calls `compose(&x, &[], Place::Folder).first_message`, in `an_intent_on_a_plain_repository_starts_in_place` and `an_intent_from_a_record_is_not_a_feedback_intent`, become `compose(&x, &[], Place::Folder, &[]).first_message`; what they assert is unchanged
- Test: `crates/server/tests/brief.rs` (its `fixture`, `origin`, `evidence`, `idea`, `idea_intent` and `deps`; every existing call of `compose` gains `, &[]` and keeps its expected text), `crates/server/tests/polish.rs` (its `intent_with_seed` and `no_env`; every existing call of `pass1_request` and `pass2_request` gains `&[]`)

**Interfaces:**
- Consumes: Task 3's `Intent.more_repo_ids`; `IDEA_SYSTEM_APPEND`, `REBASE_ON_DEPENDENCIES`, `evidence`, `idea_instructions`.
- Produces:
```rust
// crates/server/src/brief.rs
// both #[derive(Debug, Clone, PartialEq, Eq)], as Place is
pub struct CopyLine { pub name: String, pub branch: String, pub base: String }
pub struct SetBrief { pub copies: Vec<CopyLine>, /// META's copy name when it is in the set and is not the primary
    pub meta: Option<String>, pub left_out: usize }
pub enum Place { /* as today */ …, /// A folder of working copies, the primary first.
    Set(SetBrief) }
pub const REBASE_IN_EACH: &str;
pub fn set_append(set: &SetBrief) -> String;     // an intent's
pub fn session_append(set: &SetBrief) -> String; // a session's
pub fn compose(intent: &Intent, deps: &[DepSummary], place: Place, left_out: &[String]) -> Brief;
// crates/server/src/polish.rs
pub fn pass1_request(intent: &Intent, repo_root: &Path, others: &[String], program: AgentProgram, model: Option<String>, effort: Option<Effort>, env: AgentEnv) -> StructuredRequest;
#[allow(clippy::too_many_arguments)]
pub fn pass2_request(intent: &Intent, repo_root: &Path, others: &[String], program: AgentProgram, model: Option<String>, effort: Option<Effort>, candidates: &[Candidate], env: AgentEnv) -> StructuredRequest;
```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/brief.rs` and `crates/server/tests/polish.rs` (pure; the Texts table's sentences, quoted whole; `line(name)` is a `CopyLine` on `intent/fix-login` from `main`):

```rust
fn three() -> SetBrief { SetBrief { copies: vec![line("shop-web"), line("shop-api"), line("shop-meta")],
    meta: Some("shop-meta".into()), left_out: 0 } } // each on intent/fix-login, from main

#[test]
fn an_intent_with_a_set_is_told_of_each_copy_and_of_meta() {
    let b = compose(&fixture(), &[], Place::Set(three()), &[]);
    assert_eq!(b.system_append, "You work in a folder that holds one working copy of each repository of this intent. Each is a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main). `shop-meta` is this runtime's META repository: it holds intents and feedback. Change it only when the intent asks you to. Each repository may have its own instructions (CLAUDE.md, AGENTS.md): read a repository's before you change it. Run git inside a repository's folder. Satisfy every acceptance criterion in the intent you are given. In each repository you change, commit your work on its branch, and open its pull request when you are done; leave the repositories you did not change as they are. Check `git remote` in each: a GitHub remote is not required, and where a repository has none, leave the commits on its branch, skip its pull request, and say so.");
}
#[test]
fn with_no_meta_sentence_no_space_is_left() {
    let b = compose(&fixture(), &[], Place::Set(SetBrief { meta: None, ..three() }), &[]);
    assert!(b.system_append.contains("from main). Each repository may"));
}
#[test]
fn a_set_s_dependencies_rebase_each_repository() {
    let b = compose(&fixture(), &deps(), Place::Set(three()), &[]);
    assert!(b.first_message.contains("Before you start: in each repository that has a remote, fetch it and rebase its branch onto the remote's default branch, so the merged work of these dependencies is present."));
}
#[test]
fn a_session_is_told_of_its_copies_and_how_many_were_left_out() {
    assert_eq!(session_append(&SetBrief { left_out: 8, ..three() }), "You work in a folder that holds a working copy of each repository with source control on this runtime. Each is a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main). `shop-meta` is this runtime's META repository: it holds intents and feedback. Change it only when the person asks you to. Each repository may have its own instructions (CLAUDE.md, AGENTS.md): read a repository's before you change it. Run git inside a repository's folder. 8 other repositories of this runtime have no working copy here: a folder holds at most 32.");
    assert!(session_append(&SetBrief { left_out: 1, ..three() }).ends_with("1 other repository of this runtime has no working copy here: a folder holds at most 32."));
}
#[test]
fn a_feedback_intent_s_files_are_named_in_the_primary() {
    let mut i = fixture();
    i.origin = Some(origin("docs/issues/2026-11-26-fix-login").into());
    let b = compose(&i, &[], Place::Set(three()), &[]);
    assert!(b.first_message.contains(&evidence("shop-web/docs/issues/2026-11-26-fix-login")), "{}", b.first_message);
}
#[test]
fn an_idea_intent_with_a_set_keeps_its_append_and_names_its_copies() {
    let b = compose(&idea_intent("docs/issues/2026-11-26-fix-login", idea(true, false, false)), &[], Place::Set(three()), &[]);
    assert_eq!(b.system_append, format!("{IDEA_SYSTEM_APPEND} This folder holds a working copy of each repository of this intent, each a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main). The issue folder is in shop-web: run git inside that repository's folder."));
}
#[test]
fn an_agent_with_no_set_is_told_of_the_repositories_left_out() {
    let b = compose(&fixture(), &[], Place::Container, &["shop-api".into(), "shop-docs".into()]);
    assert_eq!(b.system_append, format!("{CONTAINER_SYSTEM_APPEND} This intent also names other repositories (shop-api, shop-docs). They are not in this folder: work here only, and say what each of them would need."));
}
#[test]
fn an_intent_with_no_other_repository_keeps_today_s_brief() {
    // Byte for byte: every existing test of this file passes `&[]` and keeps its expected text
    // (first_message_golden, a_plain_intent_keeps_the_usual_append,
    // system_append_covers_the_fixed_instructions, a_container_agent_s_brief_says_it_works_on_a_clone_and_does_not_push,
    // a_sandboxed_worktree_agent_is_told_to_commit_and_not_to_push_or_fetch among them).
    for place in [Place::Folder, Place::Worktree, Place::Container, Place::SandboxedFolder, Place::SandboxedWorktree] {
        assert!(!compose(&fixture(), &deps(), place, &[]).system_append.contains("also names"));
    }
    assert_eq!(compose(&fixture(), &[], Place::Container, &[]).system_append, CONTAINER_SYSTEM_APPEND);
    assert_eq!(compose(&fixture(), &[], Place::Worktree, &[]).system_append, SYSTEM_APPEND);
}
// crates/server/tests/polish.rs
#[test]
fn polish_is_told_of_the_other_repositories() {
    let i = intent_with_seed("make login faster");
    let r = pass1_request(&i, Path::new("/r"), &["shop-api".into()], AgentProgram::ClaudeCode, None, None, no_env());
    assert!(r.prompt.contains("This intent also concerns other repositories (shop-api): they are not in this folder, so do not judge a criterion about them impossible because their files are not here."));
    let r = pass2_request(&i, Path::new("/r"), &["shop-api".into()], AgentProgram::ClaudeCode, None, None, &[], no_env());
    assert!(r.prompt.contains("This intent also concerns other repositories (shop-api)"));
    let r = pass1_request(&i, Path::new("/r"), &[], AgentProgram::ClaudeCode, None, None, no_env());
    assert!(!r.prompt.contains("also concerns"));
}
```


- [ ] **Step 2: Run them to see them fail.** `cargo test -p smithagents-server --test brief --test polish`: compile errors.

- [ ] **Step 3: Implement.** `compose`, about 89 counted lines today, takes its two new branches through two helpers, so it stays under the length limit: `left_out_sentence(left_out)` and `set_brief_append(intent, set)`. `compose` gains `left_out`: when it is not empty and the place is not `Set`, the system append gets ` This intent also names other repositories ({names}). They are not in this folder: work here only, and say what each of them would need.` (`left_out_sentence`, Decision P15). `Place::Set`: the system append is `set_append` (or the idea form, Decision P14; `set_brief_append` chooses), the dependencies' sentence `REBASE_IN_EACH` (none for an idea intent, as for a worktree today), and the Evidence and Idea package folders written `{primary}/{folder}`. `{meta_sentence}` and its leading space are left out when `meta` is none. Each sentence is a constant or a `format!` in one place, quoted as the Texts table has it. `pass1_request` and `pass2_request` add the note (Decision P16) after the seed note when `others` is not empty, names joined by `, `; `pass2_request` then takes eight parameters and carries `#[allow(clippy::too_many_arguments)]`, as `service/turn.rs` and `feedback/idea.rs` do (the allow raises no counted lint). `intents/polish.rs` gives the names of the intent's `more_repo_ids` (each repository's folder name, those not found left out) and META's (`feedback::meta_repo`), when META is not the primary and the primary has source control; the other callers pass `&[]`. `launch_agent` passes `compose` the folder names of `more_repo_ids` (Decision P15) for every place but `Set` (Task 10 gives `Set`).

- [ ] **Step 4: Run the tests.** `cargo test -p smithagents-server`: all pass.

- [ ] **Step 5: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit.** `feat(server): the brief of an agent with working copies, and the polish pass names the other repositories`

## Task 9: A chat agent works in a set: making, taking back and saving a set

**Files:**
- Create: `crates/server/src/service/sets.rs` (`mod sets;` in `crates/server/src/service/mod.rs`, whose `CreateAgentOptions` doc says which agents get a set, Step 5)
- Modify: `crates/server/src/service/agents.rs` (`create_agent_at`), `crates/app/src/view_models.rs` (`create_wait_placed`)
- Modify: `crates/server/tests/common/sets.rs` (`SetFx`, beside Task 2's `daemon_git`; and `ReadOnly`, copied from `crates/server/tests/api.rs`' guard of that name: a folder's mode set to 0o555, put back when dropped); create `crates/server/tests/session_sets.rs`
- Modify (tests that read a chat agent's folder as a repository; run the crates' tests to find them): `crates/server/src/service/tests.rs` (`create_agent_makes_worktree_on_agent_branch` and every test that runs git in `agent.worktree_path` or asserts `repo_worktrees_dir`), `crates/server/tests/api.rs`, `crates/server/tests/operations.rs`, `crates/client/tests/e2e.rs`, `crates/smithagentsd/tests/daemon_process.rs`, `crates/server/tests/sandboxed_agents.rs` (an assertion added), `crates/app/tests/view_models.rs` (Step 1)
- Keep passing unchanged (an agent made from a branch keeps its primary's git errors, Decision P9), in `crates/server/tests/api.rs`: `a_start_from_a_partial_clones_branch_fetches_nothing` (`"error": "branch_not_fetched"`), `a_start_that_cannot_be_made_safe_is_refused_and_leaves_nothing` (`"error": "checkout_not_safe"`), `a_failed_checkout_logs_nothing_of_the_branchs_files` and `a_start_whose_empty_worktree_cannot_be_made_leaves_nothing` (through its helper `empty_worktree_not_made_with`) (`"message": "git: git command failed: the agent's worktree could not be made from that branch"`). In `crates/server/src/service/tests.rs`, `two_repositories_with_the_same_folder_name_keep_their_worktrees_apart` and `an_agent_can_start_from_another_branch` pass `opts.branch` and keep today's path (Step 5).
- Modify (two negative checks that would miss a set's leftover folder): in `crates/server/tests/api.rs`, `Widgets::assert_nothing_left` also asserts no `session-*` folder under `worktrees_dir()`; in `crates/server/src/service/tests.rs`, `an_agent_that_cannot_be_saved_leaves_no_worktree_and_no_branch` asserts the same after its chat agent's refusal

**Interfaces:**
- Consumes: Tasks 1 to 5 (`UnitKey`, `NewCopy`, `insert_agent_with_copies`, `agent_with_copies`, `session_members`, `copy_names`, `SetRefusal`, `in_the_way`, `branch_taken`, `copy_failed`, `unusable`, `create_worktree_at`, `worktree_entry_of`, `Paths::unit_worktree_dir`), Task 8's `session_append`, `SetBrief`, `CopyLine`; `Making::reserve`, `Inner::taken`, `next_agent_name`, `next_color`, `agent_branch`, `RepoCoordinator::git_lock_of`, `with_create_lock`, `refuse_repo_under_folder_agents`, `git::delete_branch_made_from`, `git::remove_worktree_at`, Task 7's `feedback::meta_repo`.
- Produces:
```rust
// crates/server/src/service/sets.rs
/// Where a copy of the set is, or will be.
pub(crate) enum CopyPlace { New, Reuse(CopyRow), Remake(CopyRow), Adopt }
/// One repository of a set, decided and checked.
pub(crate) struct Planned { pub repo: Repo, pub name: String,
    /// The branch its changes are counted against (the row's `base`).
    pub base: String,
    /// What a new copy is cut from: a commit, `refs/heads/<base>`, or the default branch.
    pub start: String, pub checkout: git::Checkout, pub place: CopyPlace,
    /// A git error while this copy is made passes through as `ServiceError::Git`, as a single
    /// worktree's did: the primary of an agent made from a branch, or of an intent with a base branch.
    pub git_error_passes: bool }
/// A set decided and checked before anything is made.
pub(crate) struct SetPlan { pub unit: Option<UnitKey>, pub branch: Option<String>,
    pub members: Vec<Planned>, /// Live copies of the unit outside the set: kept, and named.
    pub outside: Vec<CopyRow>, pub meta: Option<String>, pub left_out: usize }
impl SetPlan {
    /// The brief's view of the set once its branch is known: every live copy, the set's first.
    pub(crate) fn brief(&self, branch: &str) -> SetBrief;
}
impl AgentService {
    /// A chat agent of `repo` (with source control, no sandbox) in a set of every usable
    /// repository of this runtime.
    pub(super) async fn create_session_set_agent(&self, repo: Repo, opts: CreateAgentOptions, commit: Option<String>) -> Result<Agent, ServiceError>;
    /// Reserves the agent's name and colour, makes the plan's new copies one repository at a
    /// time, and saves the agent, its session and its copies in one transaction; on a failure
    /// from the making on, takes back what it made.
    pub(crate) async fn make_set_agent(&self, plan: SetPlan, opts: CreateAgentOptions) -> Result<Agent, ServiceError>;
}
// crates/server/tests/common/sets.rs
pub struct SetFx { pub tmp: TempDir, pub store: Store, pub bus: EventBus, pub paths: Paths,
    pub agents: AgentService, pub intents: IntentService }
impl SetFx {
    /// Calls `daemon_git()` first.
    pub async fn new() -> SetFx;
    /// A repository named `name` with source control on `main`, made with `scratch_repo`.
    pub async fn repo(&self, name: &str) -> Repo;
    pub async fn plain(&self, name: &str) -> Repo;
    pub async fn set_meta(&self, repo: &Repo);
    pub fn branch_of(&self, copy: &Path) -> String; // scratch_git branch --show-current
}
```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/session_sets.rs` (`SetFx`: `common::sets::daemon_git()` first, an in-memory store, `Paths` under the scratch folder, an `AgentService` over the tests' fake harness, an `IntentService` whose polish runner only records, as `crates/server/tests/intents.rs`' `build` makes them):

```rust
#[tokio::test]
async fn a_chat_agent_gets_a_copy_of_every_repository_with_source_control() {
    let (web, api, notes, meta) = (fx.repo("shop-web").await, fx.repo("shop-api").await, fx.plain("notes").await, fx.repo("shop-meta").await);
    fx.set_meta(&meta).await;
    let agent = fx.agents.create_agent(api.id).await.unwrap();
    let ws = agent.work_session_id.unwrap();
    assert!(agent.has_set);
    assert_eq!(agent.worktree_path, fx.paths.unit_worktree_dir(&UnitKey::Session(ws)));
    assert_eq!(names(&agent.working_copies), ["shop-api", "shop-web", "shop-meta"]);
    assert_eq!((agent.repo_id, agent.branch.clone()), (api.id, Some(agent_branch_of(&agent))));
    for copy in agent.copy_folders() {
        assert_eq!(fx.branch_of(&copy), agent.branch.clone().unwrap());
    }
    assert!(!agent.worktree_path.join("notes").exists());
    let append = fx.store.agent_system_prompt_append(agent.id).await.unwrap().unwrap();
    assert!(append.starts_with("You work in a folder that holds a working copy of each repository with source control on this runtime."));
    assert!(append.contains("`shop-meta` is this runtime's META repository"));
    let rows = fx.store.live_copies(UnitKey::Session(ws)).await.unwrap();
    assert!(rows.iter().all(|r| r.git_entry.is_some() && r.base == "main"));
}

#[tokio::test]
async fn a_session_leaves_out_a_repository_whose_folder_is_gone() {
    std::fs::rename(&api.path, fx.tmp.path().join("moved")).unwrap();
    let agent = fx.agents.create_agent(web.id).await.unwrap();
    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-meta"]);
}

#[tokio::test]
async fn a_session_set_refused_part_way_takes_back_what_it_made() {
    // shop-api's default branch is renamed by the test, so its copy cannot be cut from `main`;
    // shop-web is first in the set (the primary) and is made before.
    scratch_git(&api.path, &["branch", "-m", "main", "trunk"]);
    let refused = fx.agents.create_agent(web.id).await.unwrap_err();
    assert_eq!(refused.to_string(), "shop-api cannot be set up: git could not make its working copy.");
    assert!(fx.store.list_agents(true).await.unwrap().is_empty());
    // No copy row of any unit; a session row is written only in its agent's transaction,
    // and the refused session's id is never known to the test.
    for r in [&web, &api] { assert!(fx.store.live_copy_branches(r.id).await.unwrap().is_empty()); }
    assert_eq!(scratch_git(&web.path, &["branch", "--list", "agent/*"]), "");
    assert_eq!(scratch_git(&web.path, &["worktree", "list", "--porcelain"]).matches("worktree ").count(), 1);
    assert_eq!(std::fs::read_dir(fx.paths.worktrees_dir()).unwrap().count(), 0);
}

#[tokio::test]
async fn a_failed_add_deletes_the_branch_git_made() {
    // git makes shop-api's `agent/…` branch, then cannot register its copy: shop-api's
    // `.git/worktrees` may not be written (`common::sets::ReadOnly` puts its mode back when dropped).
    // Show it red once with step 4.3's cleanup removed (an `agent/*` branch is left in shop-api);
    // if it cannot be made red that way, report that instead of committing.
    let registry = api.path.join(".git/worktrees");
    std::fs::create_dir_all(&registry).unwrap();
    let read_only = ReadOnly::new(registry);
    let refused = fx.agents.create_agent(web.id).await.unwrap_err();
    assert_eq!(refused.to_string(), "shop-api cannot be set up: git could not make its working copy.");
    for r in [&web, &api] { assert_eq!(scratch_git(&r.path, &["branch", "--list", "agent/*"]), ""); }
    drop(read_only);
}

#[tokio::test]
async fn a_chat_agent_from_a_branch_cuts_its_primary_from_that_branch() {
    // web has a branch `feature` with a commit; api only main
    let agent = fx.agents.create_agent_from_branch(web.id, "feature").await.unwrap();
    assert_eq!(scratch_git(&agent.primary_copy_folder(), &["log", "-1", "--format=%s"]), "on feature");
    assert_eq!(agent.working_copies[0].base.as_deref(), Some("main"));
}

#[tokio::test]
async fn a_folder_agent_and_a_sandboxed_agent_get_no_set() {
    let folder = fx.agents.create_agent(notes.id).await.unwrap();
    assert!(!folder.has_set);
    assert_eq!(folder.worktree_path, notes.path);
    assert!(folder.work_session_id.is_some());
}
```

In `crates/server/tests/sandboxed_agents.rs`, the existing creation test of a sandboxed worktree agent also asserts `!agent.has_set` and that its `worktree_path` is where it was. In `crates/app/tests/view_models.rs`, beside the existing tests of `create_wait_placed`:

```rust
#[test]
fn a_worktree_agent_waits_as_long_as_a_container() {
    use std::time::Duration;
    let worktree = defaults_with(Isolation::Worktree);
    let t = Duration::from_secs(30);
    assert_eq!(create_wait_placed(None, None, true, Some(&worktree), t), CONTAINER_COMMAND_TIMEOUT);
    assert_eq!(create_wait_placed(None, None, false, Some(&worktree), t), t);
    assert_eq!(create_wait_placed(None, None, true, None, t), t, "no defaults loaded: today's wait");
}
```

Four existing assertions of that file change; they are cited by test and asserted text, since another branch adds tests to the file first and their lines move:
- in `a_create_of_a_container_agent_waits_the_container_timeout`, `create_wait(None, true, Some(&worktree), short)` and `create_wait(Some(Isolation::Worktree), true, Some(&container), short)` now wait `CONTAINER_COMMAND_TIMEOUT` (they were `short`);
- in `a_docker_sandboxes_create_waits_ten_minutes`, `wait(None, Some(SandboxChoice::StrandsBox), true, &none)` stays `Duration::from_secs(60)` (a sandboxed agent gets no set);
- in the same test, `wait(None, Some(SandboxChoice::None), true, &docker)` now waits `CONTAINER_COMMAND_TIMEOUT` (it was `Duration::from_secs(60)`).

`start_wait`'s pins in `crates/app/tests/call_vm.rs` (`start_waits_as_a_create_does`) keep their values: `start_wait(OperationOutcome::Chat, None, t)` is still `t`, since no defaults are loaded there.

- [ ] **Step 2: Run them to see them fail.** `cargo test -p smithagents-server --test session_sets`, `cargo test -p smithagents-app --test view_models`.

- [ ] **Step 3: Implement the plan of a session.** `create_session_set_agent`: the repositories (`store.list_repos()`, in the order added); the usable ones have source control and a directory at their path (Decision P28); `session_members(repo, usable, meta)` with META as `feedback::meta_repo(&store, &repos)` (Task 7); `copy_names(&members, &HashMap::new())`; each `Planned` with `place: New`, `base` its repository's default, `start` the default (the primary's: the `commit` when given, in `Checkout::Untrusted`, with `git_error_passes: true`; Decision P29), `git_error_passes: false` otherwise; then `make_set_agent(plan, opts)`.

- [ ] **Step 4: Implement the making** (`make_set_agent`), in order (design 8.5), each step a helper of its own so that no function passes the length limit (`reserve_set_agent`, `make_unit_folders`, `make_copy`, `save_set_agent`, `take_back_set`):
  1. Under the creation lock, the name, colour and id, held with `Making::reserve` (as `choose_container_agent` does), and `refuse_repo_under_folder_agents` for each member (Decision P30); the unit: the plan's, or `UnitKey::Session(WorkSessionId::new())`; the branch: the plan's, or `agent_branch(&name, id)`.
  2. Outside the creation lock: the unit's folder and `worktree/` made (`tokio::fs::create_dir_all`); one that is there and is not a folder is refused with the first copy's `in_the_way` (Decision P34).
  3. Each `New` or `Remake` copy in the set's order, under its own repository's git lock (taken and dropped around that copy alone): `create_worktree_at(repo, worktree/<name>, branch, start, checkout)` (Task 10 adds the other places); then `worktree_entry_of`. git makes a `-b` add's branch before it registers the worktree, and a configured add that fails keeps it: so when a copy's `-b` add fails (a `New` copy, or a `Remake` cut from `start`; never an add on a branch that is already there, `add_worktree_on_branch`, for an adopted copy or a `Remake` whose branch is still there, which makes no branch), with any error but a time-out (which already discards) or `BranchExists` (where git made no branch; a `WorktreeExists` from git itself, for a registered folder that is gone or one that appeared since, comes after git made the branch, and one from the check before git runs finds no branch to delete), the branch is deleted under the same git lock only while it still points at the commit `start` named before the add (read with `git::rev_parse` before it; deleted with `git::delete_branch_at`, git's own compare, never a forced delete; a branch that moved, on or back, is kept), and the error then goes on unchanged, a passed-through `ServiceError::Git` included. This is done here, not in `create_worktree_at`, whose behaviour stays the same for its callers. Pinned by `a_failed_add_deletes_the_branch_git_made` (below) and Task 10's `a_failed_add_leaves_no_branch_and_the_next_start_uses_the_stored_one`. A `GitError::WorktreeExists` is `in_the_way`, `BranchExists` is `branch_taken` (but `branch_checked_out` for a copy made on the unit's branch as it is, which git says is checked out in another working copy), any other error `copy_failed`; the log line names the agent's id, the refusal's code and the git error's code (`ServiceError::Git(e).logged()`), never git's words or a path. A copy with `git_error_passes` (the primary of an agent made from a branch) returns every git error, whatever its variant, as `ServiceError::Git(e)` instead, as `create_agent_from_branch_with`'s `e => e` arm passes today's single worktree's on, so `create_agent_from_branch_with`'s `map_err` still answers `NotFetched` as `branch_not_fetched`, `NotSafe` as `checkout_not_safe`, and `Command` with its fixed sentence `the agent's worktree could not be made from that branch`, and logs as it does today; every other copy of such an agent takes the mapping above, `copy_failed` among it (Decision P9).
  4. Under the creation lock: each member's repository read again (gone or without source control is `unusable`), `refuse_repo_under_folder_agents` for each, the `Agent` (`worktree_path` the unit's `worktree/`, `repo_id` and `branch` the primary's, `has_set: true`, `work_session_id` for a session, `intent_id` from `opts`, `isolation: Worktree`, `sandbox: None`), the system append (`opts.system_prompt_append` for an intent; `session_append(&plan.brief(&branch))` for a session), `store.insert_agent_with_copies(&agent, append, &rows, &removed)` (`rows` one `NewCopy` per `New`, `Remake` and `Adopt`, `ord` its place in the set, or one more than the unit's largest for a later one; `removed` the ids of the `Remake`s' old rows), then `agent_created` with `store.agent_with_copies(agent)`. A failure here (a repository gone, a refusal, the insert) returns its error out of `with_create_lock`; nothing is taken back under that lock.
  5. A failure from 2 on takes back, after the creation lock is dropped, newest first, each copy this call made: under its repository's git lock, one repository's at a time and never with the creation lock held (lock order, Global Constraints), `git::remove_worktree_at(repo, place)`, then, for a branch this call made (`New`), the same delete as step 3's: only while it still points at the commit it was made at; a removal that fails keeps that branch and is logged by code. The branch git made for the copy whose add failed was deleted too, in step 3. Then `worktree/` and the unit's folder with `tokio::fs::remove_dir` (never recursive; a folder that is not empty stays). Copies it reused or adopted are never touched. The reservation is dropped.
- [ ] **Step 5: Route chat agents there.** In `create_agent_at`, after the sandbox's branch, an agent of a repository with source control goes to `create_session_set_agent` (outside the creation lock and the repository's git lock: the making takes its own) when it has no intent, `opts.branch` is `None`, and either `opts.base` is `None` or a commit is given (an agent made from a branch, Decision P29). An agent whose caller fixed `opts.branch`, or gave `opts.base` with no commit, keeps today's path, as do a plain repository's agent and an intent's agent (Task 10 moves the intent's); no product caller does either today. `CreateAgentOptions`' doc (`service/mod.rs`) says this rule, naming the commit given to `create_agent_at` as the mark of an agent made from a branch. In passing, the doc of `create_agent_from_branch_with` (`service/agents.rs`), which on `main` says "`opts.base` is set from `base`", is corrected to "`opts.base` is left as given; the branch's commit is passed". `create_wait_placed` waits `CONTAINER_COMMAND_TIMEOUT.max(command_timeout)` also when the repository has source control, the isolation (the one chosen, else the loaded default) is Worktree, there is no sandbox of either kind (the one chosen, else the loaded default), and defaults are loaded; with no defaults loaded it waits as today (Decision P25). Its doc comment says so. `start_wait` (`crates/app/src/call_vm.rs`), which calls it for an operation's chat outcome, gets the longer wait the same way, through the loaded defaults, with no change of its own.

- [ ] **Step 6: Fix the tests that read a chat agent's folder as a repository.** Rule: git runs in `agent.primary_copy_folder()`; an assertion that `worktree_path` is under `repo_worktrees_dir` asserts it is `paths.unit_worktree_dir(&UnitKey::Session(agent.work_session_id.unwrap()))`; a test about a single repository's worktree name or branch reads the primary copy. Nothing else in those tests changes.

- [ ] **Step 7: Run the tests.** `cargo test -p smithagents-server`, `-p smithagents-client`, `-p smithagentsd`, `-p smithagents-app`: all pass.

- [ ] **Step 8: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 9: Commit.** `feat(server): a chat agent works in a working copy of every repository of its runtime`

## Task 10: An intent's agent works in its set; the second start

**Files:**
- Modify: `crates/server/src/service/sets.rs` (`plan_intent_set`; `Reuse`, `Remake`, `Adopt` in `make_set_agent`), `crates/server/src/intents/execution.rs` (`launch_agent`, `create_intent_agent`, `agent_start_error`)
- Create: `crates/server/tests/intent_sets.rs`; modify `crates/server/tests/common/sets.rs` (`start`, `as_after_a_failed_start`, `live_row`)
- Modify (tests that read an intent agent's folder as a repository; run the crates' tests to find them): `crates/server/tests/intents.rs`, `crates/server/tests/feedback_idea.rs`, `crates/server/tests/queue.rs`, `crates/server/tests/api.rs`, `crates/server/tests/operation_follow_ups.rs`, `crates/server/tests/program_holds.rs`, `crates/client/tests/e2e.rs`, `crates/client/tests/feedback.rs` (`feedback_becomes_an_intent_whose_agent_has_the_files` reads the issue folder under `agent.primary_copy_folder()`), `crates/smithagentsd/tests/daemon_process.rs`, `crates/server/tests/containers.rs` and `crates/server/tests/sandboxed_agents.rs` (assertions added)
- Modify (existing tests whose expectations change; each keeps its binary's git as on `main`, Decision P21):
  - `crates/server/tests/intents.rs`, `a_base_branch_that_cannot_be_checked_out_is_a_fixed_sentence`: rewritten (Step 1).
  - `crates/server/tests/intents.rs`, `a_start_that_fails_in_git_is_logged_by_its_code`: still `err.status_and_code().1 == "branch_exists"`, now a `ServiceError::Set` that `plan_intent_set` decides before anything is made; its log line becomes `could not start the intent's agent: refused: branch_exists` (once, with the intent's id) in place of `could not start the intent's agent: git failed: branch_exists`; its start error, `r1 cannot be set up: its branch intent/a1-model-named-slug-<6 hex> is already there for other work. Make a new intent to work on another branch.`, still contains the slug, and the log still does not.
  - `crates/server/tests/queue.rs`, `branch_collision_retries_once_with_a_suffix`: its second half's `matches!(err, IntentError::Service(ServiceError::Git(GitError::BranchExists(_))))` becomes `matches!(err, IntentError::Service(ServiceError::Set(_)))` with `err.status_and_code().1 == "branch_exists"`, decided by `plan_intent_set` before anything is made; the rest is unchanged.
  - `crates/server/tests/queue.rs`, `moved_repository_keeps_the_intent_and_records_the_error`: its `matches!(err, IntentError::Service(ServiceError::Git(_)))` becomes `matches!(err, IntentError::Service(ServiceError::Set(_)))` with `err.status_and_code().1 == "repository_unusable"`, and the start error is `repo cannot be used for this intent: its folder is gone.` (Step 3.1, the primary's folder); the rest is unchanged.
  - `crates/server/tests/queue.rs`, `failed_save_after_the_start_closes_the_agent`: the second start's `agent.branch` is `Some("intent/x".into())`, no longer `intent/x-<hex6>`: the unit's branch was stored at the first start (Decision P6) and its copy is reused.
- Modify: `crates/server/tests/queue.rs` gains one test (Step 1), in an existing binary: its git as on `main` (Decision P21)

**Interfaces:**
- Consumes: Task 9's `SetPlan`, `Planned`, `CopyPlace`, `make_set_agent`; Task 4's `intent_members`, `copy_names`, `unit_branch`, `gets_set`, the refusals; Task 5's `add_worktree_on_branch`, `list_worktrees` (`branch`), `worktree_entry_of`; Task 1's `copies_of_unit`, `intent_work_branch`, `fix_intent_work_branch`; Task 8's `Place::Set`; `git::branch_name_for_intent`, `git::branch_exists`, `checked_base_branch`.
- Produces:
```rust
impl AgentService {
    /// The set of `intent`'s start, decided and checked before anything is made: its
    /// repositories, their places, the unit's branch (stored at the first start).
    pub(crate) async fn plan_intent_set(&self, intent: &Intent, primary: &Repo, base: Option<&str>) -> Result<SetPlan, ServiceError>;
}
```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/intent_sets.rs`. The world of each: `SetFx` (whose `new` calls `common::sets::daemon_git()` first); repositories `web`, `api` and `meta` made with `fx.repo`, `meta` set as META with `fx.set_meta`; an intent `id` with the slug `fix-login`, made with `CreateIntentRequest { repo_id: Some(web.id), more_repo_ids: vec![api.id], … }` and moved to `Complete` as `finish_polish` does in `crates/server/tests/intents.rs`; `place` is `fx.paths.unit_worktree_dir(&UnitKey::Intent(id)).join("shop-api")`. `SetFx` gains three helpers for this file:

```rust
impl SetFx {
    /// `intents.start(id)`, and its agent read back.
    pub async fn start(&self, id: IntentId) -> Agent;
    /// Leaves things as a failed start leaves them, so the intent can be started again:
    /// `agent` closed with `close_agent`, the intent saved `Complete` with no agent.
    pub async fn as_after_a_failed_start(&self, id: IntentId, agent: &Agent);
    /// The live row of `repo` in the intent's unit.
    pub async fn live_row(&self, id: IntentId, repo: RepoId) -> CopyRow;
}
```

```rust
#[tokio::test]
async fn an_intent_s_first_start_makes_its_set_in_the_layout() {
    let i = fx.intents.start(id).await.unwrap();
    let agent = fx.store.get_agent(i.agent_id.unwrap()).await.unwrap().unwrap();
    assert_eq!(agent.worktree_path, fx.paths.unit_worktree_dir(&UnitKey::Intent(id)));
    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-api", "shop-meta"]);
    assert_eq!((agent.repo_id, agent.branch.as_deref()), (web.id, Some("intent/fix-login")));
    for copy in agent.copy_folders() { assert_eq!(fx.branch_of(&copy), "intent/fix-login"); }
    let append = fx.store.agent_system_prompt_append(agent.id).await.unwrap().unwrap();
    assert!(append.contains("shop-api (branch intent/fix-login, from main)"));
}
#[tokio::test]
async fn the_unit_branch_is_stored_at_the_first_start_and_kept() {
    let first = fx.start(id).await;
    assert_eq!(fx.store.intent_work_branch(id).await.unwrap().as_deref(), Some("intent/fix-login"));
    fx.as_after_a_failed_start(id, &first).await;
    let docs = fx.repo("shop-docs").await;
    let mut i = fx.store.get_intent(id).await.unwrap().unwrap();
    i.slug = "speed-up-login".into();
    i.more_repo_ids = vec![api.id, docs.id];
    fx.store.save_intent(&i).await.unwrap();
    let second = fx.start(id).await;
    assert_eq!(second.branch.as_deref(), Some("intent/fix-login"));
    assert_eq!(fx.branch_of(&second.worktree_path.join("shop-docs")), "intent/fix-login");
}
#[tokio::test]
async fn a_branch_in_any_repository_of_the_set_takes_the_suffix() {
    scratch_git(&api.path, &["branch", "intent/fix-login"]);
    let agent = fx.start(id).await;
    let suffixed = format!("intent/fix-login-{}", &id.0.simple().to_string()[..6]);
    assert_eq!(agent.branch.as_deref(), Some(suffixed.as_str()));
    for copy in agent.copy_folders() { assert_eq!(fx.branch_of(&copy), suffixed); }
}
#[tokio::test]
async fn a_closed_container_agent_s_branch_takes_the_suffix() {
    // api has no such branch: only a closed container agent's row holds the name
    let old = Agent { isolation: Isolation::Container, branch: Some("intent/fix-login".into()), ..agent_row(&api, None) };
    fx.store.insert_agent(&old).await.unwrap();
    fx.store.close_agent(old.id, Utc::now()).await.unwrap();
    let agent = fx.start(id).await;
    assert_eq!(agent.branch, Some(format!("intent/fix-login-{}", &id.0.simple().to_string()[..6])));
}
#[tokio::test]
async fn both_names_taken_is_branch_exists() {
    let suffixed = format!("intent/fix-login-{}", &id.0.simple().to_string()[..6]);
    scratch_git(&web.path, &["branch", "intent/fix-login"]);
    scratch_git(&api.path, &["branch", &suffixed]);
    let e = fx.intents.start(id).await.unwrap_err();
    assert_eq!(e.status_and_code(), (StatusCode::CONFLICT, "branch_exists"));
    assert_eq!(e.to_string(), format!("shop-api cannot be set up: its branch {suffixed} is already there for other work. Make a new intent to work on another branch."));
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
    assert_eq!(fx.store.intent_work_branch(id).await.unwrap(), None);
}
#[tokio::test]
async fn an_unusable_repository_refuses_the_start_before_anything_is_made() {
    std::fs::rename(&api.path, fx.tmp.path().join("moved")).unwrap();
    let e = fx.intents.send(id).await.unwrap_err();
    assert_eq!(e.status_and_code(), (StatusCode::CONFLICT, "repository_unusable"));
    let i = fx.store.get_intent(id).await.unwrap().unwrap();
    assert_eq!(i.last_start_error.as_deref(), Some("shop-api cannot be used for this intent: its folder is gone."));
    assert!(!fx.paths.unit_dir(&UnitKey::Intent(id)).exists());
    assert_eq!(fx.store.intent_work_branch(id).await.unwrap(), None);
}
#[tokio::test]
async fn meta_whose_folder_is_gone_is_left_out() {
    std::fs::rename(&meta.path, fx.tmp.path().join("moved")).unwrap();
    let agent = fx.start(id).await;
    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-api"]);
    let append = fx.store.agent_system_prompt_append(agent.id).await.unwrap().unwrap();
    assert!(!append.contains("META"));
}
#[tokio::test]
async fn a_second_start_reuses_a_copy_as_it_is() {
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    scratch_git(&first.worktree_path.join("shop-api"), &["checkout", "--detach"]);
    let second = fx.start(id).await;
    assert_eq!(second.worktree_path, first.worktree_path);
    assert_eq!(scratch_git(&second.worktree_path.join("shop-api"), &["branch", "--show-current"]), "");
    assert_eq!(fx.store.copies_of_unit(UnitKey::Intent(id)).await.unwrap().len(), 3);
}
#[tokio::test]
async fn a_copy_whose_folder_is_gone_is_made_again_on_its_branch() {
    let first = fx.start(id).await;
    scratch_git(&place, &["commit", "-q", "--allow-empty", "-m", "work"]);
    fx.as_after_a_failed_start(id, &first).await;
    scratch_git(&api.path, &["worktree", "remove", "--force", place.to_str().unwrap()]);
    let second = fx.start(id).await;
    assert_eq!(scratch_git(&place, &["log", "-1", "--format=%s"]), "work");
    assert_eq!(fx.branch_of(&place), "intent/fix-login");
    let rows = fx.store.copies_of_unit(UnitKey::Intent(id)).await.unwrap();
    assert_eq!(rows.iter().filter(|r| r.repo_id == api.id && r.removed_at.is_some()).count(), 1);
    assert_eq!(fx.live_row(id, api.id).await.path.as_deref(), Some(place.as_path()));
    assert!(second.has_set);
}
#[tokio::test]
async fn a_worktree_left_at_the_place_on_the_branch_is_adopted() {
    // a start cut short: the branch stored, a worktree of api at its place on that branch, no row
    fx.store.fix_intent_work_branch(id, "intent/fix-login").await.unwrap();
    scratch_git(&api.path, &["worktree", "add", "-b", "intent/fix-login", place.to_str().unwrap()]);
    let agent = fx.start(id).await;
    let row = fx.live_row(id, api.id).await;
    assert_eq!(row.path.as_deref(), Some(place.as_path()));
    assert!(row.git_entry.is_some());
    assert_eq!(names(&agent.working_copies), ["shop-web", "shop-api", "shop-meta"]);
}
#[tokio::test]
async fn a_folder_in_the_way_is_refused_with_the_place() {
    std::fs::create_dir_all(place.join("src")).unwrap();
    let e = fx.intents.start(id).await.unwrap_err();
    let sentence = e.to_string();
    assert_eq!(sentence, format!("shop-api cannot be set up: worktrees/intent-{id}/worktree/shop-api is in the way. Move or delete that folder, then start again."));
    assert!(!sentence.contains(&fx.tmp.path().display().to_string()));
    assert_eq!(e.status_and_code(), (StatusCode::CONFLICT, "worktree_exists"));
    assert!(!place.with_file_name("shop-web").exists(), "refused before anything is made");
    assert_eq!(scratch_git(&web.path, &["branch", "--list", "intent/*"]), "");
}
#[tokio::test]
async fn a_worktree_on_another_branch_is_refused() {
    scratch_git(&api.path, &["worktree", "add", "-b", "other", place.to_str().unwrap()]);
    let e = fx.intents.start(id).await.unwrap_err();
    assert_eq!(e.status_and_code(), (StatusCode::CONFLICT, "worktree_exists"));
    assert_eq!(scratch_git(&place, &["branch", "--show-current"]), "other");
}
#[tokio::test]
async fn a_failed_second_start_never_takes_back_a_reused_or_adopted_copy() {
    // The first start made shop-web, shop-api and shop-meta. Then more_repo_ids becomes
    // [api, docs, tools, extra]: docs has a worktree left at its place on the unit's branch
    // (adopted), tools has nothing there (made), and extra's default branch is renamed by the
    // test, so git cannot make its copy after tools' is made.
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    let (docs, tools, extra) = (fx.repo("shop-docs").await, fx.repo("shop-tools").await, fx.repo("shop-extra").await);
    let docs_place = first.worktree_path.join("shop-docs");
    scratch_git(&docs.path, &["worktree", "add", "-b", "intent/fix-login", docs_place.to_str().unwrap()]);
    scratch_git(&extra.path, &["branch", "-m", "main", "trunk"]);
    let mut i = fx.store.get_intent(id).await.unwrap().unwrap();
    i.more_repo_ids = vec![api.id, docs.id, tools.id, extra.id];
    fx.store.save_intent(&i).await.unwrap();
    let rows_before = fx.store.copies_of_unit(UnitKey::Intent(id)).await.unwrap();
    let e = fx.intents.start(id).await.unwrap_err();
    assert_eq!(e.to_string(), "shop-extra cannot be set up: git could not make its working copy.");
    for kept in ["shop-web", "shop-api", "shop-meta", "shop-docs"] {
        assert!(first.worktree_path.join(kept).join(".git").exists(), "{kept} stays");
    }
    assert!(!first.worktree_path.join("shop-tools").exists());
    assert_eq!(scratch_git(&tools.path, &["branch", "--list", "intent/*"]), "");
    assert_eq!(fx.store.copies_of_unit(UnitKey::Intent(id)).await.unwrap(), rows_before);
}
#[tokio::test]
async fn a_failed_add_leaves_no_branch_and_the_next_start_uses_the_stored_one() {
    // git makes the primary's branch, then cannot register its copy: shop-web's `.git/worktrees`
    // may not be written (`common::sets::ReadOnly` puts its mode back when dropped). The intent has no
    // base, so the primary's failure is P36's sentence. Show it red once with Task 9 step 4.3's cleanup
    // removed (the second start answers `branch_exists`); if it cannot be made red, report that.
    let registry = web.path.join(".git/worktrees");
    std::fs::create_dir_all(&registry).unwrap();
    let read_only = ReadOnly::new(registry);
    let e = fx.intents.start(id).await.unwrap_err();
    assert_eq!(e.to_string(), "shop-web cannot be set up: git could not make its working copy.");
    assert_eq!(scratch_git(&web.path, &["branch", "--list", "intent/*"]), "", "the add's branch is deleted");
    assert_eq!(fx.store.intent_work_branch(id).await.unwrap().as_deref(), Some("intent/fix-login"));
    drop(read_only);
    let agent = fx.start(id).await;
    assert_eq!(agent.branch.as_deref(), Some("intent/fix-login"));
    for copy in agent.copy_folders() { assert_eq!(fx.branch_of(&copy), "intent/fix-login"); }
}
#[tokio::test]
async fn a_file_beside_the_copies_keeps_the_unit_folder() {
    let worktree = fx.paths.unit_worktree_dir(&UnitKey::Intent(id));
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join("notes.txt"), "the agent's").unwrap();
    scratch_git(&api.path, &["branch", "-m", "main", "trunk"]); // git cannot make shop-api's copy
    let e = fx.intents.start(id).await.unwrap_err();
    assert_eq!(e.to_string(), "shop-api cannot be set up: git could not make its working copy.");
    assert!(worktree.join("notes.txt").exists());
    assert!(!worktree.join("shop-web").exists(), "shop-web, made first, is taken back");
    assert_eq!(scratch_git(&web.path, &["branch", "--list", "intent/*"]), "");
}
#[tokio::test]
async fn a_copy_left_outside_the_set_stays_with_its_unit() {
    let first = fx.start(id).await;
    fx.as_after_a_failed_start(id, &first).await;
    let mut i = fx.store.get_intent(id).await.unwrap().unwrap();
    i.more_repo_ids = Vec::new();
    fx.store.save_intent(&i).await.unwrap();
    let second = fx.start(id).await;
    // on the wire in the set's order (ord); in the brief the members first, then the copy outside
    assert_eq!(names(&second.working_copies), ["shop-web", "shop-api", "shop-meta"]);
    let append = fx.store.agent_system_prompt_append(second.id).await.unwrap().unwrap();
    assert!(append.contains("shop-web (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main)."));
}
```

The existing tests `an_intent_under_a_container_default_starts_a_container_agent` (`crates/server/tests/containers.rs`) and `an_intent_s_agent_takes_the_default_sandbox` (`crates/server/tests/sandboxed_agents.rs`) also assert, of the agent they start, `!agent.has_set`, its `worktree_path` where it was before (`agent_container_dir`, the sandbox's folder), and that `fx.paths.unit_dir(&UnitKey::Intent(id))` does not exist (Review Focus 4).

In `crates/server/tests/intents.rs`, `a_base_branch_that_cannot_be_checked_out_is_a_fixed_sentence` is rewritten. Today it fills the two folders under `repo_worktrees_dir` that a start tries, which a set never writes to; now the primary copy's git fails inside the set, as `api.rs`' `empty_worktree_not_made_with` makes git fail (its `ReadOnly` guard copied into the file), and it still expects `base_branch_failed` and the prefixed sentence:

```rust
#[tokio::test]
async fn a_base_branch_that_cannot_be_checked_out_is_a_fixed_sentence() {
    // git's words (here a path) never reach the start error. The primary copy cannot be made:
    // the repository's `.git/worktrees` may not be written, so git cannot register it.
    let f = real_fx().await;
    let (repo, dir) = f.feedback_repo().await;
    let x = f.complete_intent(&repo, Some("feedback/x"), None).await;
    let registry = dir.join(".git/worktrees");
    std::fs::create_dir_all(&registry).unwrap();
    let _read_only = ReadOnly::new(registry);

    let err = f.svc.send(x.id).await.unwrap_err();

    assert_eq!(err.code(), "base_branch_failed");
    assert_eq!(err.to_string(), "The intent's base branch could not be checked out.");
    let now = f.svc.get(x.id).await.unwrap();
    assert_eq!(now.state, IntentState::Complete);
    assert_eq!(
        now.last_start_error.as_deref(),
        Some("could not start the agent: The intent's base branch could not be checked out.")
    );
    assert!(f.store.list_agents(true).await.unwrap().is_empty());
}
```

In `crates/server/tests/queue.rs`, beside `moved_repository_keeps_the_intent_and_records_the_error` (Decision P9: a repository other than the primary fails in git):

```rust
#[tokio::test]
async fn a_set_whose_other_repository_fails_in_git_waits_queued_with_its_sentence() {
    let f = fx().await;
    let api = f.git_repo("shop-api").await;
    // shop-api's default branch is renamed, so git cannot cut its copy from `main`
    common::git(&api.path, &["branch", "-m", "main", "trunk"]);
    let sentence = "shop-api cannot be set up: git could not make its working copy.";

    let mut x = f.intent("now", &[]).await;
    x.more_repo_ids = vec![api.id];
    f.store.save_intent(&x).await.unwrap();
    let err = f.svc.send(x.id).await.unwrap_err();
    assert_eq!(err.status_and_code().1, "git_error");
    assert_eq!(err.to_string(), sentence);
    assert_eq!(f.get(x.id).await.last_start_error.as_deref(), Some(sentence), "no prefix");

    // The queue: the start fails, the intent stays Queued with that start error.
    let base = f.intent("base", &[]).await;
    let mut q = f.intent("queued", &[base.id]).await;
    q.more_repo_ids = vec![api.id];
    f.store.save_intent(&q).await.unwrap();
    assert_eq!(f.svc.send(q.id).await.unwrap().state, IntentState::Queued);
    f.mark_resolved(base.id).await;
    f.sched().run_pass().await;
    let now = f.get(q.id).await;
    assert_eq!(now.state, IntentState::Queued);
    assert_eq!(now.last_start_error.as_deref(), Some(sentence));
    assert!(f.all_agents().await.is_empty());
}
```

- [ ] **Step 2: Run them to see them fail.** `cargo test -p smithagents-server --test intent_sets`, and `cargo test -p smithagents-server --test queue a_set_whose_other_repository_fails_in_git_waits_queued_with_its_sentence` (the rewritten `a_base_branch_that_cannot_be_checked_out_is_a_fixed_sentence` passes before and after: it pins today's answer).

- [ ] **Step 3: Implement `plan_intent_set`,** in order, before anything is made:
  1. The repositories: each of `more_repo_ids` read; one this daemon does not have is `unusable(None, NotOnThisRuntime)`, a plain one `NoSourceControl`, one whose path is not a directory `FolderGone`, each named by its folder (Decision P17); the primary's folder likewise. META by `feedback::meta_repo` (Task 7); one whose folder is not a directory is left out silently. `intent_members`.
  2. The rows of the unit (`copies_of_unit`): the stored names (the newest row of each repository) and the live rows; `copy_names(&members, &stored)`.
  3. The branch: `intent_work_branch`, else decided: `git::branch_name_for_intent(&intent.slug)` is taken when any member's repository has it as a local branch (`git::branch_exists`) or any agent row (`list_agents(true)`) of a member's repository holds it; then the suffixed name (`unit_branch(…, true)`) the same way; both taken is `branch_taken` naming the first repository that holds the suffixed name. `fix_intent_work_branch` stores it, and the stored value is used (Decision P6).
  4. Each member's place, at `worktree/<name>`: a live row whose path is a directory is `Reuse`; a live row whose path is not is `Remake`; no live row and nothing at the place is `New`; no live row and something at the place is `Adopt` when `list_worktrees(repo)` has an entry at exactly that place (canonical paths compared) on the unit's branch, else `in_the_way`. A `New` copy whose repository already has the branch is made on it (`add_worktree_on_branch`) when a removed row of this unit on that branch exists for the repository, else is `branch_taken`; a `Remake` is made on its row's branch when the repository has it, else cut from `start`.
  5. `start`: the primary's is `refs/heads/<base>` when the intent has a base branch, else the default; every other's its default. `base`: the primary's is the intent's base branch when set, else the default; every other's its default.
  6. `outside`: the live rows of repositories that are not members, kept as they are and never checked.
- [ ] **Step 4: Make the other places in `make_set_agent`.** `Reuse` makes nothing and stores nothing new; `Remake` is made (on its branch or from `start`) and its old row goes in `removed`; `Adopt` makes nothing, reads `worktree_entry_of` under its repository's git lock, and gets a row. Only `New` and `Remake` copies are taken back on a failure, and only a branch made by this call is deleted. The brief's list is every live copy after the making: the members, then `outside`.
- [ ] **Step 5: Start intents with their set.** In `launch_agent` (about 79 counted lines today, so the set's branch is a helper, `plan_and_compose`), when `gets_set(!in_place, isolation, sandbox)`: after `checked_base_branch`, `plan_and_compose` runs `plan_intent_set(intent, &repo, base)` and composes the brief from `Place::Set(plan.brief(&branch))` with the stored branch; then `admit_again`, and `create_intent_agent` calls `make_set_agent(plan, options)` in place of the worktree arm's two tries; the other arms are as they are. The errors (Decision P9): `plan_intent_set` sets the primary's `git_error_passes` when the intent has a base branch, so a git failure while the primary copy is made reaches the closing `match created` of `create_intent_agent` (where `make_set_agent`'s result is `created`) as `ServiceError::Git(..)`, and that existing mapping still answers `base_branch_failed` with today's fixed sentence and its `could not start the agent: ` prefix; a git failure of any other copy is P36's `ServiceError::Set` (`git_error`). `agent_start_error` gives a `ServiceError::Set` refusal's sentence alone, with no prefix, and a queued intent waits with it as with any other failed start.
- [ ] **Step 6: Fix the tests that read an intent agent's folder as a repository,** by Task 9's rule (`UnitKey::Intent(intent.id)` for the unit). `crates/server/tests/feedback_idea.rs` reads the issue folder under `agent.primary_copy_folder()`.

- [ ] **Step 7: Run the tests.** `cargo test -p smithagents-server`, `-p smithagents-client`, `-p smithagentsd`: all pass.

- [ ] **Step 8: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 9: Commit.** `feat(intents): an intent's agent works in a working copy of each repository of its set`

## Task 11: The guides

**Files:**
- Modify: `docs/isolation.md`, `docs/workspaces.md`

- [ ] **Step 1: `docs/isolation.md`.** The "A worktree." bullet becomes: "**A worktree.** A repository with source control gives each agent a folder of its own under this runtime's home, holding a working copy (a git worktree) of each repository it works in, on a branch of its own ([working copies of several repositories](#working-copies-of-several-repositories)). The agent can read and write anything the daemon's user can." The quoted Settings help line stays as it is. A new section after "Folder, worktree or container", added to the Contents line, says, in the guide's voice and with the design's made-up names:
  - where: `<home>/worktrees/intent-<id>/worktree/` for an intent's agent and `<home>/worktrees/session-<id>/worktree/` for a chat's, one folder per repository in it (`shop-web/`, `shop-api/`, `shop-meta/`); the agent's program runs in `worktree/`; folders made before this version stay where they are, as `<home>/worktrees/<repository>-<8 hex>/<branch>`;
  - which repositories: an intent's own, then the other repositories the intent names (`more_repo_ids`, at most 30), then this runtime's META repository; a chat agent's: the one chosen at New agent, then every other repository with source control on this runtime whose folder is there, in the order they were added, at most 32 (a chat agent past 32 is told how many were left out); never a repository of another runtime, never a repository without source control;
  - names and branches: each folder is the repository's folder name (a second of the same name, ignoring case, gets `-` and 8 hex digits of its id); an intent's copies are all on `intent/<slug>` (with 6 hex digits of the intent's id when a repository of the set or an agent of one already uses that name), fixed at its first start; a chat agent's on its own branch; each starts from its repository's default branch, the intent's own from the intent's base branch when it has one;
  - what the agent is told: the list of its copies, that META changes only when the intent (or the person) asks, to read a repository's own instructions (`CLAUDE.md`, `AGENTS.md`) before changing it, to run git inside a repository's folder, and to open one pull request per repository it changed;
  - a second start of an intent uses its copies as they are, makes again one whose folder is gone (on its branch), takes up a worktree left at a copy's place on the intent's branch, and is refused with `{name} cannot be set up: worktrees/{unit}/worktree/{folder} is in the way. Move or delete that folder, then start again.` for anything else there; a start whose repository cannot be used is refused with `{name} cannot be used for this intent: its folder is gone.` (or `it has no source control`, `it is not on this runtime`) and waits, queued, with that sentence; a start refused part-way takes back only the copies it made;
  - closing an agent keeps every copy, as a worktree was kept;
  - what gets no set: a repository without source control (its agent works in its folder), a container agent and a sandboxed agent (one repository, as before; an intent's other repositories are named to it), and every agent made before this version;
  - turning a repository's source control off waits while an open agent has a copy of it or an intent not yet resolved names it.

  The section says nothing about which instructions file a program loads by itself in `worktree/` (Decision P27); the bullet on what the agent is told stops at what the brief says.
- [ ] **Step 2: `docs/workspaces.md`.** In "The daemon's folder there is SmithAgents' own", one sentence: that machine's `worktrees/` holds a folder per intent and per chat agent, each with a working copy of every repository of its set on that machine ([isolation](isolation.md#working-copies-of-several-repositories)); nothing crosses machines. The help text in the table is not changed (it is the app's).
- [ ] **Step 3: Check the words.** No decision, plan, task, branch or review item is named; "Workspace" and "runtime" are used as the vocabulary has them; no home path but `<home>` and `~/.smithagents` as the guides already write them.
- [ ] **Step 4: The full check.** `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.
- [ ] **Step 5: Commit.** `docs: working copies of several repositories in the isolation and Workspaces guides`

## Coverage of the design

- Design 8.1: Tasks 1, 5, 9, 10. 8.2: Tasks 3, 4, 9, 10 (META read at the start; a META gone left out; repositories missing; turning source control off, Task 7). 8.3: Tasks 2 (session rows for every agent with no intent), 9. 8.4: Tasks 4, 10 (stored branch, suffix across repositories and rows, `branch_taken`; the boxed forms are plan 3's and 4's). 8.5: Tasks 9, 10 (order, take-back, the four cases, outside copies, the guard kept). 8.6: Task 8 (and the polish note), Tasks 9 and 10 (where the program runs). 8.7: Task 1 (`last_used_at` written by Task 7, `removed_at` by Task 10). 8.8: Tasks 6 and 7 (each row of the table: the turn needs no change; the pull request, the idea flow and dependencies read the primary as the agent row gives it; folder claims unchanged; prompt-based operations go through the same creators). 8.9: Tasks 2, 3, 6. 8.11: closing keeps every copy (no change to close); the columns are in `0024`. 8.12: what gets no set (Tasks 2, 9, 10); the sandbox and container parts are plans 3 and 4.
- The Texts table's sentences appear in the tasks' tests exactly.
- Every reader of `Agent::worktree_path` in `crates/server/src` at `a336d024` is accounted for: Files and Changed files (`agent_files.rs`, Task 6), record links (`record_links.rs`, Task 7), the turn's working folder (`service/turn.rs`: the program runs in `worktree/`, as design 8.6 says), `discard_unsaved` (`service/repos.rs`: an agent with one repository only; a set's take-back is its own, Task 9), and the readers of sandboxed agents (`service/sandboxes.rs`, `repo_coord.rs`), which get no set. The app's one reader (`record_actions_vm::link_basis`) keys a cache and needs no change. Every agent event is published from an agent read back through `Store::get_agent` (Decision P5).
- No code deletes a repository, intent or agent row, so the foreign keys of `0024` need no `ON DELETE`.
