# Working Copies Across Repositories, Plan 3: Each Agent Starts in Its Own Copy, and Docker Sandboxes Get the Set — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-16.** Written against helmsmith `main` at `b3071ded` (the Rust app at the repository's root since the fold; plans 1 and 2 built and merged; `PROTOCOL` 24; migrations up to `0024_working_copies.sql`). Not built. Migration `0025`. **`PROTOCOL` does not change:** no wire type, route or error code changes (Decision P11). This is the THIRD plan of project 1, "working copies across repositories". It holds, in this order: (A) the owner's settings rule (decision 388 and its addenda; recordings R-M1 and R-M3): a new agent with a set runs its program in its own repository's working copy, is given the other copies, gets its repository's `.claude/settings.local.json`, and gets every other copy's deny rules; the guides follow (Tasks 1 to 4); (B) Docker Sandboxes worktree agents get the whole set (design 8.12; recording R-M4) (Tasks 5 to 9); (C) the guard of the two panels (design 8.12, decision 366) (Task 10); (D) Strands Box worktree agents get the whole set, and Files and Changed files open for them on that guard (design 8.12; recording R-M5, `recordings/box/R-M5-FINDINGS-2026-12-16.md`) (Tasks 11 and 12). It waits on no recording.
>
> **Left for plan 4:** the container agents' set (design 8.12, waiting on R-M6), which opens the panels for container agents on Task 10's guard.
>
> **Not in any plan of project 1 yet:** decision 355's removal at close and the cleanup routine (their own plan, no migration of their own).

**Goal:** A new agent with working copies runs its program in its own repository's copy, with the other copies named to Claude Code and their deny rules applied, while every agent made before keeps running where it did; and a new Docker Sandboxes worktree agent gets a copy of every repository of its set inside its sandbox, each brought back to this computer after each turn.

**Architecture:** One migration (`0025_agent_start_copy.sql`) adds `agents.start_copy`, the folder name of the copy an agent's program starts in (null: `worktree_path` itself, as for every agent made before). `TurnRequest` gains `copies: TurnCopies` (the other folders, the gathered deny rules, the settings file that holds them, and the set's folder for chat links); Claude Code's line gives them as `--add-dir` and `--settings <file>`. The set's maker records the start copy and copies the registered repository's ignored `.claude/settings.local.json` into it; the turn gathers the other copies' deny rules each time it runs (a pure rewriter in `crates/server/src/working_copies/deny.rs`, the file reads in `crates/server/src/copy_settings.rs`) and writes them into one private settings file under the daemon's run folder, removed when the turn ends (`harness::TurnSettingsFile`, as agy's `SchemaFile`). For Docker Sandboxes, the adapter first learns to make, keep, bring back and remove the other repositories' clones from its own file (`AgentFile::others`), dormant; then the service plans a set for a Docker Sandboxes agent, makes each branch on this computer, saves rows with no path, and hands the others to the adapter (`crates/server/src/service/sandbox_sets.rs`).

**Tech Stack:** Rust stable, edition 2021; tokio, sqlx/SQLite (JSON1), serde, serde_json, axum, thiserror, tracing, uuid, chrono, all already in the crates that use them. **No new crate dependency.** No generated wire file changes.

**Spec:** `docs/superpowers/specs/2026-12-14-working-copies-across-repositories-design.md`: section 8.12 ("Docker Sandboxes worktree agents get the whole set", "Files and Changed files open for these agents"), with 8.5, 8.6, 8.7 and 8.10 where they touch it, and decision 388 with its three addenda in `.superpowers/roadmap/decisions.md` (search `## 388`; read with them `recordings/claude/R-M1-FINDINGS.md`, `recordings/claude/R-M3-FINDINGS.md`, `recordings/agy/R-M2-FINDINGS.md`, `recordings/sbx/R-M4-FINDINGS-2026-12-14.md`, all under `.superpowers/roadmap/`). Decision 388 replaces design 6.2's coordinator's call (the program ran in `worktree/`). Read with them: `docs/isolation.md` ("Working copies of several repositories"), `docs/sandboxes.md`, `docs/plugins.md` (the warning on a start from a branch).

## Global Constraints

- **Words.** A **Workspace** is the app's grouping of runtimes, never a "Space", and never "runs" anywhere; a **runtime** is where a daemon runs. The daemon and the core never name a Workspace (`crates/server/tests/vocabulary.rs`). A **unit of work** is an intent or a session; a **set** is the unit's working copies; a **copy** is one working copy. An agent's **own copy** is the copy of its own repository (`agents.repo_id`): an intent's primary, or the repository New agent made a chat agent in. The product is SmithAgents.
- **No real-program runs.** No test, check or step runs a real `claude`, `agy`, `codex`, `copilot`, `gh`, `mise`, `work`, `workbrokr`, `docker`, `sbx` or `box`. Every test daemon passes `--claude-bin`, `--agy-bin` and `--codex-bin` (and the Copilot flag if the code has one; it has none today). Never clear `SMITHAGENTS_NO_PROGRAM_LOOKUP` or `SMITHAGENTS_NO_MISE_INSTALL`. No `#[ignore]` test would run a real program. Docker Sandboxes is always the stand-in `crates/server/tests/bin/fake-sbx`.
- **git in tests** runs only in scratch repositories under a temporary folder, with `GIT_CONFIG_NOSYSTEM=1` and no global configuration, through `common::scratch_git` and `common::git`; a test binary of the sets keeps `common::sets::daemon_git()` as its first call, as it does today (after `common::logs::logs()` in a test that reads the log, so the subscriber sees everything; `SetFx::new()` calls `daemon_git()`). A stand-in program a test writes starts with `#!` and has its guard line (one line holding both `STAND_IN_WARM_UP` and `exit`) within its first five lines, and is warmed only through `smithagents_test_support::warm`. No test captures the screen, opens a native dialog, posts a notification or launches the app outside the harness.
- **Agents made before keep running where they did.** An agent whose `agents.start_copy` is null (every agent made before `0025`, and every agent that gets no set) runs its program in `worktree_path`, as today, with no `--add-dir` and no gathered settings. Its stored system append is never rewritten. Only the set's maker (Task 2, and Task 8 for no one: a Docker Sandboxes agent's is null) writes a start copy.
- **`agents.worktree_path` of a host set agent stays the unit's `worktree/`.** Files, Changed files, record links, `copy_folders` and the store all read it as today; only the turn's working folder follows `start_copy`.
- **The daemon's log** never holds a path, a repository's name, a branch name, a settings file's text or a rule; it logs agent ids, counts, codes and fixed classes. Containers and sandboxes: no token, path, image, volume or container name, or variable value in a log. The app's log holds counts and codes only (agent ids allowed). Every new `Debug` of a type holding a path or a rule prints counts only.
- **Settings files are content.** The other copies' `.claude/settings.json` is a branch author's; every settings file is read only when it is a regular file (never through a link, the `.claude` folder included), at most `SETTINGS_FILE_MAX` (256 KiB), and never logged. Never write anything in a unit's folder but `worktree/` and its copies; the gathered rules go in one file under `<run dir>/turn-settings/` (0700 folder, 0600 file, a fresh name each turn), removed once the program has been reaped, and the folder emptied at each daemon start (Decision P4).
- **Never move or rename a folder an agent uses;** never delete a working copy except as plan 1 built (a failed creation takes back only what it made). No code walks a unit folder to find copies, and none deletes one recursively.
- **Docker Sandboxes keeps its guarantees** (design 8.12): no copy and no git folder of this computer is ever writable from the sandbox. Each other repository is an extra workspace, read-only, `PATH:/sources/<name>:ro`, cloned inside at `/home/agent/repos/<name>`; the primary stays in clone mode as built. Every host git call of the adapter goes through `HostGit` (guarded), as today.
- **Migrations are immutable once run.** This plan adds `crates/server/migrations/0025_agent_start_copy.sql` and no other, written once in Task 2, and never edits an earlier one.
- **Every sentence a person or an agent reads is the design's, or one this plan's decisions write** (the Texts table, quoted exactly). Guides and comments name no decision, plan, task, branch or review item.
- **The repository is public:** no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs. Use the design's made-up names (`shop-web`, `shop-api`, `shop-meta`); paths in docs are `/path/to/...` or `<home>/...`.
- **Agents that build this never install system software** (no `brew`, Xcode or global `rustup update`) and never run a global tool install. `unsafe` stays forbidden.
- **App views** (Task 9 changes one sentence): `cargo test -p smithagents-app --test region_colors` and `--test text_scale` stay green; colour is never the only cue.
- **Lock order** stays: a repository's git lock, then the repositories' lock, then the creation lock. A set's making takes no two repositories' git locks at once and never holds the creation lock while git or sbx runs.
- **Literal sweeps.** `TurnRequest` gains `copies` (Task 1): every literal gains `copies: TurnCopies::default()` (31 today; the compiler names each). `TurnCopies` gains `keep` (Task 4): its literals in tests end with `..TurnCopies::default()` from Task 1 on, so none changes then. `RunShape` gains `keep` (Task 4): every literal gains `keep: None`, and its destructuring in `turn_events_shaped` (`let RunShape { explain, stop_grace, stderr } = shape;`) takes `keep` too. `SandboxedAgent` gains `others` (Task 5): every literal gains `others: Vec::new()`; it gains `copy_grants` (Task 11): every literal (17 today: `harness/claude.rs` 1, `sandbox/docker_sandboxes/turn.rs` 1, `sandbox/mod.rs` 3, `service/sandboxes.rs` 3, and the tests `box_sandbox` 3, `docker_sandbox` 4, `sandbox_seam` 1, `sandboxed_agents` 1) gains `copy_grants: Vec::new()`. `AgentFile` gains `others` (Task 5) with `#[serde(default)]`, so a file already on disk reads; its struct literals (`state.rs`, `create.rs`, `tests/docker_sandbox.rs` twice, and `crates/smithagentsd/tests/daemon_process.rs`, in another crate) gain `others: Vec::new()`. `NewCopy.path` becomes `Option<PathBuf>` (Task 8): every literal wraps its path in `Some(..)`. `TurnFacts` gains `links_from_set` (Task 1) and `SbxConfig` gains `bundle_max` (Task 6): every literal gains `false` and `BUNDLE_MAX`.
- **The lints.** The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) are counted, never raised (`clippy baseline warnings N` on the commit the task starts from; each task's report gives it before and after). No `.unwrap()`/`.expect()` outside tests; a helper in a `tests/` file returns a `Result`, uses `unwrap_or_else(|e| panic!("…: {e}"))`, or sits in a `#[cfg(test)]` module; every public function returning a `Result` has `# Errors`; no new function is over about 100 lines.
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, in the foreground with the longest timeout available, judged by `cargo test exit 0` and the three other exits it prints, never by pass counts. `GATE BUSY` (exit 75): run the very same command again. Three unclean runs in a row: stop and report BLOCKED. No test `smithagentsd` left running. (Where the coordinator's dispatch says the builder does not run it, the builder runs `cargo fmt --all --check`, clippy with the six lints, and the tests of the crates it touched; the coordinator runs the gate on the commit.)
- **Commits.** One commit per task, in helmsmith, never on `main`, message in the style of `git log` (`feat(server): …`, `fix(app): …`, `docs: …`) with a body saying what and why, ending with the co-author trailer your session gives. Each commit stages with `git add -A crates tools` (and the guides it names), so a literal swept in another crate or a test helper under `tools/` is never left out of it. Every commit is made as `env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit …` (the pre-commit hook then finds no `workbrokr` and skips it). Never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or a bare `git stash`.

## Texts

Every sentence below is quoted exactly where it is used. "Design" marks the design's words; "Plan" a sentence this plan writes (its decision named).

| Where | Text | From |
|---|---|---|
| An intent's agent with a set, its system append (`brief::set_append`), replacing its first two sentences | `` You start in `{primary}`, the working copy of this intent's own repository. Its parent folder holds one working copy of each repository of this intent, so each other one is at `../<name>` from here. Each is a git worktree on a branch of its own: {list}.`` then, unchanged from `main`: `{meta_sentence}` and `Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. Satisfy every acceptance criterion in the intent you are given. In each repository you change, commit your work on its branch, and open its pull request when you are done; leave the repositories you did not change as they are. Check `git remote` in each: a GitHub remote is not required, and where a repository has none, leave the commits on its branch, skip its pull request, and say so.` | Plan (P12); the rest Design 8.6 |
| A chat agent with a set (`brief::session_append`), replacing its first two sentences | `` You start in `{primary}`, the working copy of your own repository. Its parent folder holds a working copy of each repository with source control on this runtime, so each other one is at `../<name>` from here. Each is a git worktree on a branch of its own: {list}.`` then, unchanged: `{meta_sentence}`, the instructions sentence, the git sentence and the left-out sentence | Plan (P12) |
| An idea intent's agent with a set | ``{IDEA_SYSTEM_APPEND} You start in `{primary}`, the working copy of this intent's own repository, which holds the issue folder. Its parent folder holds a working copy of each repository of this intent, each a git worktree on a branch of its own: {list}.`` | Plan (P12) |
| A feedback or idea intent with a set: its folder in the Evidence and Idea package sections | the folder as `main` wrote it before sets, relative to the own copy (`.smithagents/feedback/x`), never `{primary}/…` | Plan (P12) |
| `{list}`, `{meta_sentence}` | unchanged from `main` (`shop-web (branch intent/fix-login, from main)`, joined by `, `) | Design 8.6 |
| A turn's start, in the chat, once per other copy a settings file of which could not be read while none of its settings files was read (a warning notice, source `settings`) | `Could not read {name}'s Claude Code settings, so its deny rules do not apply to this turn.` | Coordinator's ruling (P6, and Task 4's review: only when no file of the copy was read) |
| A turn's start, in the chat, once per other copy some of whose deny rules were left out: a rule not kept, or a settings file not read beside one that was (a warning notice, source `settings`) | `Some of {name}'s Claude Code deny rules could not be read, so they do not apply to this turn.` | Coordinator's ruling (P6, and Task 4's review) |
| A Claude Code turn whose gathered rules' file could not be written: the turn's failure, through the path of a program that could not be started (`TURN_SETTINGS_UNWRITTEN`), no error's text with it; only a Claude Code turn gathers rules, writes the file or says the deny notices | `Could not prepare this turn's Claude Code settings, so the turn did not start.` | Coordinator's ruling (P4) |
| A Docker Sandboxes intent agent with a set, its system append | `You work in {repository} (in its sandbox), a copy of this intent's own repository made for you. The sandbox also holds a copy of each other repository of this intent: {others}. Each is on a branch of its own, copied back to the owner's computer after each turn.{meta_sentence} Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. Satisfy every acceptance criterion in the intent you are given. {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}` | Plan (P12) |
| `{SANDBOX_SET_COMMIT}` (`brief::SANDBOX_SET_COMMIT`), a sandboxed agent with a set | `In each repository you change, commit your work on its branch. Do not push and do not open a pull request: the owner does that from their computer.` | Plan (P12), from `SANDBOX_SENTENCE` |
| `{meta_sentence}` in the rows of this plan | today's META sentence with its leading space (`` `shop-meta` is this runtime's META repository: …``), or nothing at all when the set has no META, so `turn.{meta_sentence} Each` reads `turn. Each` | Design 8.6 |
| The same, an idea intent | `You work in {repository} (in its sandbox), a copy of this intent's own repository made for you, which holds the issue folder. The sandbox also holds a copy of each other repository of this intent: {others}. Each is on a branch of its own, copied back to the owner's computer after each turn. Prepare the idea package the intent describes and nothing else: do not implement the idea, do not push, and do not open a pull request. Commit your work inside the issue folder and stop. {SANDBOX_REFUSALS}` | Plan (P12) |
| A Docker Sandboxes chat agent with a set, its system append (none before) | `You work in {repository} (in its sandbox), a copy of your own repository made for you. The sandbox also holds a copy of each other repository with source control on this runtime: {others}. Each is on a branch of its own, copied back to the owner's computer after each turn.{meta_sentence} Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder.{left_out} {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}` | Plan (P12) |
| `{others}`, one entry per other copy, joined by `, ` | `{name} at /home/agent/repos/{name} (branch {branch}, from {base})` | Plan (P12) |
| A Docker Sandboxes start whose set holds a copy named with `:` (409 `repository_unusable`) | `{name} cannot be worked on in Docker Sandboxes: its working copy's name has a colon, which Docker Sandboxes cannot be given.` | Plan (P19) |
| A Docker Sandboxes start on a unit with live copies on this computer (409 `branch_exists`) | `This intent has working copies on this computer that hold its branches, so a sandbox's commits could not be put on them. Start it without Docker Sandboxes, or make a new intent.` | Design 8.12 (P11) |
| Docker Sandboxes set-up failure line, a repository whose path holds `:` | `a repository's folder has a colon in its path, which Docker Sandboxes cannot be given` | Plan (P19) |
| Docker Sandboxes set-up failure line, another repository whose clone inside, or a step of its branch there, failed (`{name}` its copy's name; no path, nothing git said) | `{name} could not be copied into its sandbox` | Coordinator's ruling (Task 5's review) |
| Docker Sandboxes set-up failure line, another repository whose clone's place inside holds a folder that is not a repository (`{name}` its copy's name; no path, nothing git said) | `{name}'s folder inside the sandbox is not a repository` | Coordinator's ruling (Task 6's review) |
| After a turn, another repository's branch not moved | `This computer's {branch} in {repo} has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch} there.` | Plan (P13); `{name}` is the sandbox's name (`sandbox_name`), `{repo}` the copy's |
| After a turn, another repository's commits not copied | `The sandbox's commits on {branch} in {repo} could not be copied to this computer: {line}. SmithAgents tries again after the next turn and when the agent is closed.` | Plan (P13) |
| After a turn, another repository whose last place is not known | `SmithAgents cannot tell where it last left this computer's {branch} in {repo}, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{branch} there.` | Plan (P13); `{name}` is the sandbox's name (`sandbox_name`), `{repo}` the copy's |
| `{line}` for a bundle past its bound | `the sandbox's commits were too large to bring back` | Plan (P13) |
| `{line}` for a bundle git did not verify | `the sandbox's commits did not verify` | Plan (P13) |
| After a turn, a clone found lost before it and made again | `The sandbox's copy of {repo} was lost and made again from this computer; what it held after the last turn is gone.` | Design 8.12's rule (P14) |
| A Strands Box start on a unit whose stored branch has no folder of its own (409 `branch_exists`) | `This intent's working copies are on {branch}, a branch a container or sandboxed agent cannot be limited to. Start it as a worktree agent, or make a new intent.` | Design 8.4 |
| A start with no sandbox on an intent a Strands Box agent worked in (409 `repository_unusable`) | `A Strands Box agent worked on this intent's copies. Start a Strands Box agent on it, or make a new intent.` | Coordinator's ruling (whole-branch fix wave 1, M3), replacing P26's sentence |
| A Docker Sandboxes start on a unit with live copies on this computer that a Strands Box agent with a set worked on (409 `repository_unusable`) | `A Strands Box agent worked on this intent's copies. Start a Strands Box agent on it, or make a new intent.` | Coordinator's ruling (whole-branch fix wave 1, M3) |
| A Strands Box set over a repository with `extensions.worktreeConfig` (409 `repository_unusable`) | `{name} cannot be worked on by a sandboxed agent: its configuration turns on extensions.worktreeConfig, which would let the agent change the repository's settings.` | Plan (P26) |
| A Strands Box set over a repository whose refs are not files (409 `repository_unusable`) | `{name} cannot be worked on by a sandboxed agent: its branches are not kept as files, so the agent cannot be limited to its own.` | Plan (P26) |
| A Strands Box intent agent with a set, its system append (`brief::box_set_append`) | `` You work in a folder that holds one working copy of each repository of this intent, so each one is at `<name>/` from here. Each is a git worktree on a branch of its own: {list}.{meta_sentence} Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. Satisfy every acceptance criterion in the intent you are given. {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}`` | Plan (P27), the coordinator's ruling |
| The same, an idea intent | `` {IDEA_SYSTEM_APPEND} You work in a folder that holds a working copy of each repository of this intent, each a git worktree on a branch of its own: {list}. The issue folder is in `{primary}/`: run git inside that repository's folder. {SANDBOX_REFUSALS}`` | Plan (P27) |
| A Strands Box chat agent with a set (`brief::box_session_append`) | `` You work in a folder that holds a working copy of each repository with source control on this runtime, so each one is at `<name>/` from here. Each is a git worktree on a branch of its own: {list}.{meta_sentence} Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder.{left_out} {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}`` (`{meta_sentence}` the person's form, `{left_out}` today's sentence with its leading space, or nothing) | Plan (P27) |
| A Strands Box set's Evidence and Idea package folders | `{primary}/<folder>`, as plan 1 wrote them for every set (the agent runs in the folder that holds the copies); left out when the primary's name is not one plain line, as plan 1 left them out | Plan (P27) |
| A Strands Box set agent's turn when its rows cannot be read or it has none (`sandbox_setup_failed`) | `This agent's working copies could not be read, so its sandbox could not be limited to them. Close it and start a new agent.` | Plan (P28) |
| Close question, a Docker Sandboxes agent with two or more copies | `Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branches stay on this computer.` | Plan (P15) |

## Review Focus

1. **An agent made before keeps its folder and its saved session.** An open agent with a set made before this plan must keep running in `worktree/` with no `--add-dir` and no gathered settings, so `--resume` still finds its session. Pinned in Task 2 (`an_agent_made_before_starts_where_it_did`).
2. **A stranger's settings file never fails a turn or reaches the log, and is never silently dropped.** Another copy's `.claude/settings.json` that is a link, too large or not JSON gives no rules, the turn runs, the chat says which repository's rules do not apply, and the log holds a code and no name, path or text. Pinned in Task 4 (`a_settings_file_that_cannot_be_read_gives_no_rules_and_the_turn_runs`).
3. **The person's local settings never become a change.** `.claude/settings.local.json` is copied only where git ignores it, never over a file and never through a linked `.claude`, so it never shows in Changed files or reaches a commit. Pinned in Task 3 (`a_local_settings_file_git_does_not_ignore_is_not_copied`).
4. **One repository's trouble in a sandbox never costs another's work.** After a turn, a bring-back of one other repository that fails, or cannot move its branch, leaves its commits under `refs/sandboxes/<sandbox name>/<branch>` in that repository, says so naming it, and every other repository is still brought back. Pinned in Task 6 (`one_repository_s_failed_bring_back_does_not_stop_the_others`).
5. **A lost clone is made again from what this computer has, nothing more lost than said.** A clone missing before a turn is cloned again and switched to the commits waiting under `refs/sandboxes/<sandbox name>/<branch>` when that ref holds commits this computer's branch lacks (it is neither the branch's tip nor an ancestor of it), else to the branch's tip (the commit's id resolved on this computer and given inside); the turn says so naming the repository. A clone's place holding a folder that is not a repository refuses the turn in its own words. Pinned in Task 6 (`a_lost_clone_is_made_again_from_its_waiting_commits`, `a_lost_clone_is_made_again_at_the_branch_the_person_moved_here`, `a_clone_s_place_holding_a_folder_that_is_not_a_repository_refuses_the_turn_in_its_own_words`).

---

### Task 1: The turn carries its other folders and their deny rules

The harness side alone: a turn may name folders beside its own and a settings file of deny rules, and Claude Code's line gives them. Nothing fills them yet (every literal gives the default), so every line stays as it is on `main`.

**Files:**
- Create: `crates/server/src/harness/turn_settings.rs` (`TurnSettingsFile`; declared in `harness/mod.rs`)
- Modify: `crates/server/src/harness/mod.rs` (`TurnCopies`; `TurnRequest.copies`)
- Modify: `crates/server/src/harness/claude.rs` (`build_args`, `TURN_OPTIONS`, `reader_of`, tests module)
- Modify: `crates/server/src/harness/claude_cards.rs` (`TurnFacts.links_from_set`, `Cards::init`)
- Modify: `crates/server/src/paths.rs` (`turn_settings_dir`)
- Modify: every `TurnRequest` literal: `crates/server/src/harness/fake.rs`, `crates/server/src/harness/claude.rs`, `crates/server/src/service/turn.rs` (`drive_turn`), `crates/server/tests/{claude_harness,agy_harness,programs,intents,box_sandbox,docker_sandbox,sandboxed_agents,sandbox_seam}.rs`
- Test: `crates/server/src/harness/claude.rs`, `crates/server/src/harness/turn_settings.rs`, `crates/server/src/harness/claude_cards.rs` (tests modules), `crates/server/tests/agy_harness.rs`

**Interfaces:**
- Produces, in `crates/server/src/harness/mod.rs`:
  ```rust
  /// What a turn is given beside its working folder. Empty for every agent with no start copy.
  /// `Debug` prints counts and whether each is set, never a path or a rule.
  #[derive(Clone, Default, PartialEq, Eq)]
  pub struct TurnCopies {
      /// The other folders of its set, in the set's order (Claude Code's `--add-dir`).
      pub add_dirs: Vec<PathBuf>,
      /// The deny rules gathered from them, in order, as `settings_file` holds them.
      pub deny: Vec<String>,
      /// The private file holding `{"permissions":{"deny":deny}}` (Claude Code's `--settings`);
      /// `None` when `deny` is empty.
      pub settings_file: Option<PathBuf>,
      /// Whether the turn's chat links are made relative to the folder above the working
      /// folder (the set's `worktree/`), so a file in any copy gets its link.
      pub links_from_set: bool,
  }
  // TurnRequest gains:
  /// The other folders and deny rules of an agent with a start copy; the default otherwise.
  pub copies: TurnCopies,
  ```
- Produces, in `crates/server/src/harness/turn_settings.rs`:
  ```rust
  /// A turn's settings file, `<dir>/<uuid>.json` (0600, its folder 0700), removed when dropped.
  /// A removal that fails is logged by its kind only.
  pub struct TurnSettingsFile { path: PathBuf }
  impl TurnSettingsFile {
      /// Makes `dir` and writes `{"permissions":{"deny":deny}}` there.
      /// # Errors  The folder or the file cannot be written.
      pub fn write(dir: &Path, deny: &[String]) -> io::Result<TurnSettingsFile>;
      #[must_use] pub fn path(&self) -> &Path;
  }
  ```
- Produces, in `crates/server/src/paths.rs`: `pub fn turn_settings_dir(&self) -> PathBuf` (`<run dir>/turn-settings`).
- Produces, in `crates/server/src/harness/claude_cards.rs`: `TurnFacts` gains `pub links_from_set: bool`; `Cards::init` keeps the init line's `cwd` as the folder, or its parent when `links_from_set` (the parent of the path as the program reported it, so it matches the paths the program's tools give whatever links the folder's path goes through).

- [ ] **Step 1: Write the failing tests** in `crates/server/src/harness/claude.rs`'s tests module (its `turn(resume, model, append)` helper builds the request):

```rust
#[test]
fn a_turn_names_each_other_folder_then_its_settings_file() {
    let mut req = turn(None, None, Some("brief"));
    req.copies = TurnCopies {
        add_dirs: vec![PathBuf::from("/w/shop-api"), PathBuf::from("/w/shop-meta")],
        deny: vec!["Bash(rm -rf*)".to_owned()],
        settings_file: Some(PathBuf::from("/run/turn-settings/a.json")),
        links_from_set: true,
        ..TurnCopies::default()
    };
    let args = build_args(&req);
    let at = args.iter().position(|a| a == "--add-dir").unwrap();
    assert_eq!(
        &args[at..at + 6],
        ["--add-dir", "/w/shop-api", "--add-dir", "/w/shop-meta",
         "--settings", "/run/turn-settings/a.json"]
    );
    // The append stays last; no rule's text is on the line.
    assert_eq!(args[args.len() - 2], "--append-system-prompt");
    assert!(!args.iter().any(|a| a.contains("rm -rf")));
}

#[test]
fn a_turn_with_no_other_folder_and_no_rule_is_what_it_was() {
    let req = turn(Some("s1"), Some("opus"), Some("brief"));
    assert_eq!(req.copies, TurnCopies::default());
    assert_eq!(build_args(&req), [
        "-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages",
        "--dangerously-skip-permissions", "--resume", "s1", "--model", "opus",
        "--append-system-prompt", "brief",
    ]);
}

#[test]
fn a_refused_add_dir_or_settings_is_the_turn_s_own_option() {
    let mut req = turn(None, None, None);
    req.copies.add_dirs = vec![PathBuf::from("/w/shop-api")];
    req.copies.settings_file = Some(PathBuf::from("/run/turn-settings/a.json"));
    let args = build_args(&req);
    for option in ["--add-dir", "--settings"] {
        let failure = format!("claude exited with 1{STDERR_TAIL}error: unknown option '{option}'");
        assert_eq!(refused_turn_option(&failure, &args), Some(option));
    }
}

#[test]
fn turn_copies_print_counts_only() {
    let copies = TurnCopies {
        add_dirs: vec![PathBuf::from("/w/shop-api")],
        deny: vec!["Read(//w/shop-api/secret.txt)".to_owned()],
        settings_file: Some(PathBuf::from("/run/turn-settings/a.json")),
        links_from_set: true,
        ..TurnCopies::default()
    };
    let printed = format!("{copies:?}");
    for word in ["shop-api", "secret", "turn-settings", "/w"] {
        assert!(!printed.contains(word), "{printed}");
    }
}
```

In `crates/server/src/harness/turn_settings.rs`'s tests module:
```rust
#[test]
fn the_file_holds_the_rules_privately_and_goes_when_dropped() {
    let tmp = tempfile::TempDir::new().unwrap();
    let dir = tmp.path().join("turn-settings");
    let file = TurnSettingsFile::write(&dir, &["Bash(rm*)".to_owned(), "Read(//w/x)".to_owned()]).unwrap();
    let text = std::fs::read_to_string(file.path()).unwrap();
    assert_eq!(text, r#"{"permissions":{"deny":["Bash(rm*)","Read(//w/x)"]}}"#);
    assert_eq!(mode(file.path()), 0o600);
    assert_eq!(mode(&dir), 0o700);
    let path = file.path().to_owned();
    drop(file);
    assert!(!path.exists());
}
```

In `crates/server/src/harness/claude_cards.rs`'s tests module:
```rust
#[test]
fn a_turn_of_a_set_links_a_new_file_in_another_copy() {
    // Only a Write that made a file gives a link (`artifact`): one in shop-api's copy, the
    // program started in shop-web's.
    let made = |links_from_set| {
        let mut lines = vec![init_line("/w/shop-web", "bypassPermissions")];
        lines.extend(write_lines("toolu_fx_201", "/w/shop-api/README.md", "# api\n", "create"));
        artifacts_of(&cards_of_with_lines(&lines, TurnFacts { links_from_set, ..TurnFacts::default() }))
    };
    let links = made(true);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].meta.relative_path, "shop-api/README.md");
    assert_eq!(links[0].uri, "file:///w/shop-api/README.md");
    // Without the flag the folder is shop-web's copy, and a file outside it makes no link.
    assert!(made(false).is_empty());
}
```
(`init_line`, `write_lines`, `cards_of_with_lines` and `artifacts_of` are the module's own test helpers.)

And in `crates/server/tests/agy_harness.rs`, beside `a_resumed_turn_adds_its_conversation` and with its helpers:
```rust
#[tokio::test]
async fn an_agy_turn_takes_no_other_folder() {
    let (name, value) = fixture("agy_stream_hello.jsonl");
    let env = setup(&[(name, &value)]);
    run(&env, req(&env, "first")).await;
    let plain = env.args();
    let mut r = req(&env, "first");
    r.copies = TurnCopies {
        add_dirs: vec![PathBuf::from("/w/shop-api")],
        deny: vec!["Bash(rm*)".to_owned()],
        settings_file: Some(PathBuf::from("/w/run/a.json")),
        links_from_set: true,
        ..TurnCopies::default()
    };
    run(&env, r).await;
    let with = env.args();
    assert_eq!(with.len(), plain.len());
    assert_eq!(settings_of(&with), settings_of(&plain));
    assert!(!with.iter().any(|a| a.contains("/w/") || a == "--add-dir"), "{with:?}");
}
```

- [ ] **Step 2: Run them to see them fail** — `cargo test -p smithagents-server --lib harness` and `cargo test -p smithagents-server --test agy_harness an_agy_turn_takes_no_other_folder`: they do not compile (`TurnCopies` unknown).

- [ ] **Step 3: Implement.** `TurnCopies` and `TurnRequest.copies` in `harness/mod.rs` (its `Debug` by hand: the two lists as counts, `settings_file` as `is_some`, the flag as it is). `TurnSettingsFile` as agy's `SchemaFile` is made (`ensure_private_real_dir`, `write_private_file`, a `uuid` name, `Drop` removes it), its text through `serde_json::json!`. In `claude.rs`'s `build_args`, after the model and effort and before `--append-system-prompt`: `--add-dir <folder>` for each of `req.copies.add_dirs` (a folder that is not text is written with `to_string_lossy`, as the agy log path is), then `--settings <settings_file>` when there is one. `TURN_OPTIONS` becomes 16 long with `"--add-dir"` and `"--settings"`. The structured line and `STRUCTURED_OPTIONS` do not change (its test's `--add-dir` example of an option it does not give stays true). `reader_of` gives `TurnFacts.links_from_set` from `req.copies.links_from_set` for a host turn, `false` elsewhere. agy's `turn_args` reads nothing of `copies`. Sweep every `TurnRequest` literal with `copies: TurnCopies::default()`; `drive_turn` gives the default too (Tasks 2 and 4 fill it).

- [ ] **Step 4: Run them to see them pass**, then `cargo test -p smithagents-server --test claude_harness --test agy_harness --test programs`.

- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit**

```bash
git add -A crates tools
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): a turn can name the other folders of its set and a file of their deny rules"
```

---

### Task 2: A new agent's program starts in its own repository's copy

The switch-over: the set's maker records the own copy, the turn starts there with the others given, and the briefs say so. Agents made before do not change.

**Files:**
- Create: `crates/server/migrations/0025_agent_start_copy.sql`
- Modify: `crates/server/src/store/agents.rs` (`agent_start_copy`), `crates/server/src/store/working_copies.rs` (`insert_agent_starting_in`)
- Modify: `crates/server/src/service/sets.rs` (`save_set_agent`)
- Modify: `crates/server/src/working_copies/mod.rs` (`turn_folders`)
- Modify: `crates/server/src/service/turn.rs` (`drive_turn`)
- Modify: `crates/server/src/brief.rs` (`set_append`, `session_append`, `set_brief_append`, `compose`'s folder primary; `in_primary` and the `primary` arguments of `evidence` and `idea_section` stay, for Task 11)
- Modify: `crates/server/tests/common/sets.rs` (`SetFx` keeps its `harness`)
- Test: `crates/server/tests/session_sets.rs`, `crates/server/tests/intent_sets.rs`, `crates/server/tests/brief.rs`, `crates/server/tests/working_copies_store.rs`, `crates/server/src/working_copies/mod.rs` (tests module)

**Interfaces:**
- Consumes: `TurnCopies` (Task 1).
- Produces:
  ```sql
  -- 0025_agent_start_copy.sql
  -- The folder, in the agent's worktree_path, that its program starts in: the working copy of
  -- its own repository. Null: the program starts in worktree_path itself (every agent made
  -- before this column, and every agent with no set of working copies on this computer).
  ALTER TABLE agents ADD COLUMN start_copy TEXT;
  ```
  ```rust
  // store/agents.rs
  /// The start copy of agent `id` (`agents.start_copy`); `None` for one with none or not stored.
  /// # Errors  Returns [`StoreError::Sqlx`] on failure.
  pub async fn agent_start_copy(&self, id: AgentId) -> Result<Option<String>, StoreError>;
  // store/working_copies.rs
  /// As [`Self::insert_agent_with_copies`], with `agents.start_copy` set to `start_copy`
  /// in the same transaction.
  /// # Errors  As [`Self::insert_agent_with_copies`].
  pub async fn insert_agent_starting_in(&self, agent: &Agent, system_prompt_append: Option<&str>,
      copies: &[NewCopy], removed: &[WorkingCopyId], start_copy: &str) -> Result<(), StoreError>;
  // working_copies/mod.rs (pure)
  /// Where a host turn of `agent` runs, and the folders it is given beside it: with
  /// `start_copy`, `worktree_path/<start_copy>` and every other folder of `copy_folders()` in
  /// the set's order; without, `worktree_path` and none.
  #[must_use] pub fn turn_folders(agent: &Agent, start_copy: Option<&str>) -> (PathBuf, Vec<PathBuf>);
  ```

- [ ] **Step 1: Write the failing tests.**

In `crates/server/src/working_copies/mod.rs`'s tests module:
```rust
#[test]
fn a_turn_starts_in_its_start_copy_and_is_given_the_others_in_order() {
    let agent = set_agent("/h/worktrees/session-x/worktree", &["shop-web", "shop-api", "shop-meta"]);
    let (cwd, others) = turn_folders(&agent, Some("shop-web"));
    assert_eq!(cwd, Path::new("/h/worktrees/session-x/worktree/shop-web"));
    assert_eq!(others, [Path::new("/h/worktrees/session-x/worktree/shop-api"),
                        Path::new("/h/worktrees/session-x/worktree/shop-meta")]);
}

#[test]
fn with_no_start_copy_a_turn_runs_in_its_folder_with_nothing_beside_it() {
    let agent = set_agent("/h/worktrees/session-x/worktree", &["shop-web", "shop-api"]);
    assert_eq!(turn_folders(&agent, None), (PathBuf::from("/h/worktrees/session-x/worktree"), vec![]));
}
```
(`set_agent(folder, names)` is a test helper there: an `Agent` with `has_set: true`, `worktree_path` `folder` and one `AgentCopy` per name.)

In `crates/server/tests/working_copies_store.rs`:
```rust
#[tokio::test]
async fn a_start_copy_is_stored_with_its_agent_and_none_for_one_made_before() {
    let w = World::stored().await.unwrap();
    // As plans 1 and 2 saved every agent.
    let before = agent_row(&w.web_repo, None);
    w.store.insert_agent_with_copies(&before, None, &[], &[]).await.unwrap();
    let new = Agent { id: AgentId::new(), ..agent_row(&w.web_repo, None) };
    w.store.insert_agent_starting_in(&new, Some("brief"), &[], &[], "shop-web").await.unwrap();

    assert_eq!(w.store.agent_start_copy(before.id).await.unwrap(), None);
    assert_eq!(w.store.agent_start_copy(new.id).await.unwrap().as_deref(), Some("shop-web"));
    assert_eq!(w.store.agent_system_prompt_append(new.id).await.unwrap().as_deref(), Some("brief"));
    assert_eq!(w.store.agent_start_copy(AgentId::new()).await.unwrap(), None);
}
```

`SetFx` gains `pub harness: Arc<FakeHarness>` (the one `build` already makes; with its empty script each turn records its request and then fails, which is all these tests read), `pub async fn first_request(&self) -> TurnRequest` (polls `self.harness.requests()`, at most 10 s, until it holds one, and returns the first), `pub async fn first_turn(&self, id: AgentId) -> TurnRequest` (sends `"go"` with `self.agents.send_message(id, "go".into())`, then `first_request`), and `pub async fn as_made_before(&self, id: AgentId)` (through a connection of its own to the store's file, as `write_repo_unreadable` writes: `UPDATE agents SET start_copy = NULL WHERE id = ?`, one row changed, so the agent reads as one made before `0025`; for a world made `SetFx::on_disk()`).

In `crates/server/tests/session_sets.rs`:
```rust
#[tokio::test]
async fn a_new_chat_agent_s_program_starts_in_its_own_copy_and_is_given_the_others() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;
    let agent = fx.agents.create_agent(web.id).await.unwrap();
    let req = fx.first_turn(agent.id).await;
    assert_eq!(req.cwd, agent.worktree_path.join("shop-web"));
    assert_eq!(req.copies.add_dirs, [agent.worktree_path.join("shop-api"),
                                     agent.worktree_path.join("shop-meta")]);
}

#[tokio::test]
async fn an_agent_made_before_starts_where_it_did() {
    let fx = SetFx::on_disk().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    let before = fx.agents.create_agent(web.id).await.unwrap();
    fx.as_made_before(before.id).await;
    fx.store.set_harness_session(before.id, "s-before").await.unwrap();
    let append = fx.store.agent_system_prompt_append(before.id).await.unwrap();

    let req = fx.first_turn(before.id).await;

    assert_eq!(req.cwd, before.worktree_path);
    assert_eq!(req.resume_session_id.as_deref(), Some("s-before"));
    assert_eq!(req.copies, TurnCopies::default());
    assert_eq!(req.system_prompt_append, append);
}

#[tokio::test]
async fn another_copy_whose_folder_is_gone_is_not_given() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    fx.repo("shop-ops").await;
    let agent = fx.agents.create_agent(web.id).await.unwrap();
    std::fs::remove_dir_all(agent.worktree_path.join("shop-api")).unwrap();

    let req = fx.first_turn(agent.id).await;

    assert_eq!(req.cwd, agent.worktree_path.join("shop-web"));
    assert_eq!(req.copies.add_dirs, [agent.worktree_path.join("shop-ops")]);
    assert!(req.copies.links_from_set);
}
```
In `crates/server/tests/intent_sets.rs`, over its `world()` (shop-web naming shop-api, shop-meta META):
```rust
#[tokio::test]
async fn an_intent_s_agent_starts_in_its_primary_copy() {
    let w = world().await;
    let agent = w.fx.start(w.id).await;
    // The start sends the intent's first message: the harness's first request is that turn's.
    let req = w.fx.first_request().await;
    let unit = w.fx.paths.unit_worktree_dir(&UnitKey::Intent(w.id));
    assert_eq!(agent.worktree_path, unit);
    assert_eq!(req.cwd, unit.join("shop-web"));
    assert_eq!(req.copies.add_dirs, [unit.join("shop-api"), unit.join("shop-meta")]);
    assert!(req.copies.links_from_set);
}
```

In `crates/server/tests/brief.rs` (its `three()` is a `SetBrief` of `shop-web` primary, `shop-api`, META `shop-meta`, each on `intent/fix-login` from `main`):
```rust
#[test]
fn an_intent_s_set_append_says_it_starts_in_its_own_copy() {
    let append = set_append(&three());
    assert!(append.starts_with("You start in `shop-web`, the working copy of this intent's own repository. Its parent folder holds one working copy of each repository of this intent, so each other one is at `../<name>` from here. Each is a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main). `shop-meta` is this runtime's META repository"), "{append}");
    assert!(append.ends_with("skip its pull request, and say so."));
}
#[test]
fn a_chat_agent_s_set_append_says_it_starts_in_its_own_copy() {
    assert_eq!(session_append(&SetBrief { left_out: 8, ..three() }), "You start in `shop-web`, the working copy of your own repository. Its parent folder holds a working copy of each repository with source control on this runtime, so each other one is at `../<name>` from here. Each is a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main). `shop-meta` is this runtime's META repository: it holds intents and feedback. Change it only when the person asks you to. Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. 8 other repositories of this runtime have no working copy here: a folder holds at most 32.");
}

#[test]
fn a_feedback_intent_with_a_set_names_its_folder_from_its_own_copy() {
    let mut i = fixture();
    i.origin = Some(origin("docs/issues/2026-11-26-fix-login").into());
    let with_set = compose(&i, &[], Place::Set(three()), &[]);
    let without = compose(&i, &[], Place::Worktree, &[]);
    assert_eq!(evidence_of(&with_set.first_message), evidence_of(&without.first_message));
    assert!(!with_set.first_message.contains("shop-web/docs"), "{}", with_set.first_message);
}
```
(`evidence_of(message)` is a helper this task adds: the text from `## Evidence` to the next heading.)

The existing tests that quote the old set sentences change with them. In `crates/server/tests/brief.rs`:
- `an_intent_with_a_set_is_told_of_each_copy_and_of_meta`: its `assert_eq!` text becomes `"You start in `shop-web`, the working copy of this intent's own repository. Its parent folder holds one working copy of each repository of this intent, so each other one is at `../<name>` from here. Each is a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main). `shop-meta` is this runtime's META repository: it holds intents and feedback. Change it only when the intent asks you to. Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. Satisfy every acceptance criterion in the intent you are given. In each repository you change, commit your work on its branch, and open its pull request when you are done; leave the repositories you did not change as they are. Check `git remote` in each: a GitHub remote is not required, and where a repository has none, leave the commits on its branch, skip its pull request, and say so."`; the rest of the test is unchanged.
- The `session_append` test beside it: its first `assert_eq!` becomes `a_chat_agent_s_set_append_says_it_starts_in_its_own_copy`'s (above), which replaces it; its other assertions are unchanged.
- `a_feedback_intent_s_files_are_named_in_the_primary` is removed: `a_feedback_intent_with_a_set_names_its_folder_from_its_own_copy` (above) asserts the opposite.
- `an_idea_intent_with_a_set_keeps_its_append_and_names_its_copies` becomes:
```rust
#[test]
fn an_idea_intent_with_a_set_starts_in_the_copy_that_holds_its_issue_folder() {
    let b = compose(
        &idea_intent("docs/issues/2026-11-26-fix-login", idea(true, false, false)),
        &[],
        Place::Set(three()),
        &[],
    );
    assert_eq!(b.system_append, format!("{IDEA_SYSTEM_APPEND} You start in `shop-web`, the working copy of this intent's own repository, which holds the issue folder. Its parent folder holds a working copy of each repository of this intent, each a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main)."));
    // Its Idea package names the issue folder from the copy it starts in.
    let package = idea_instructions("docs/issues/2026-11-26-fix-login", &idea(true, false, false));
    assert!(b.first_message.contains(&package), "{}", b.first_message);
    assert!(!b.first_message.contains("shop-web/docs/issues"), "{}", b.first_message);
}
```
- `a_primary_whose_name_is_not_one_plain_line_has_no_folder_named_under_it` becomes:
```rust
#[test]
fn a_primary_whose_name_is_not_one_plain_line_is_named_safely() {
    let set = SetBrief {
        copies: vec![line("shop`web"), line("shop-api")],
        meta: None,
        left_out: 0,
    };
    let mut i = fixture();
    i.origin = Some(origin("docs/issues/2026-11-26-fix-login").into());
    let b = compose(&i, &[], Place::Set(set.clone()), &[]);
    // The folder is named from the copy the agent starts in: no copy's name is in it.
    assert!(b.first_message.contains(&evidence("docs/issues/2026-11-26-fix-login")), "{}", b.first_message);
    assert!(!b.first_message.contains("shop`web"), "{}", b.first_message);
    assert!(b.system_append.starts_with("You start in `shop'web`, the working copy of this intent's own repository. Its parent folder holds one working copy of each repository of this intent, so each other one is at `../<name>` from here. Each is a git worktree on a branch of its own: shop'web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main). Each repository may"), "{}", b.system_append);
    let b = compose(
        &idea_intent("docs/issues/2026-11-26-fix-login", idea(true, false, false)),
        &[],
        Place::Set(set),
        &[],
    );
    let package = idea_instructions("docs/issues/2026-11-26-fix-login", &idea(true, false, false));
    assert!(b.first_message.contains(&package), "{}", b.first_message);
    assert!(!b.first_message.contains("shop`web"), "{}", b.first_message);
    assert!(b.system_append.ends_with("You start in `shop'web`, the working copy of this intent's own repository, which holds the issue folder. Its parent folder holds a working copy of each repository of this intent, each a git worktree on a branch of its own: shop'web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main)."), "{}", b.system_append);
}
```
- `a_repository_s_name_never_starts_a_line_of_the_append`: its last idea assertion becomes `assert!(idea_append.ends_with("You start in `shop web`, the working copy of this intent's own repository, which holds the issue folder. Its parent folder holds a working copy of each repository of this intent, each a git worktree on a branch of its own: shop web (branch intent/fix-login, from main), shop'api (branch intent/fix-login, from main)."), "{idea_append}");`; the rest is unchanged.

In `crates/server/tests/session_sets.rs`, the making test's `assert!(append.starts_with("You work in a folder that holds a working copy of each repository with source control on this runtime."))` becomes `assert!(append.starts_with("You start in `shop-web`, the working copy of your own repository. Its parent folder holds a working copy of each repository with source control on this runtime, so each other one is at `../<name>` from here."), "{append}");`.

- [ ] **Step 2: Run them to see them fail** — `cargo test -p smithagents-server --lib working_copies` and `cargo test -p smithagents-server --test session_sets --test intent_sets --test brief --test working_copies_store`.

- [ ] **Step 3: Implement.**
  - The migration as above.
  - `insert_agent_starting_in` shares `insert_agent_with_copies`' transaction (a private helper taking `Option<&str>`), then `UPDATE agents SET start_copy = ? WHERE id = ?` in it. `agent_start_copy` reads the column, as `agent_system_prompt_append` reads its own.
  - `save_set_agent` calls `insert_agent_starting_in` with the primary member's `name` (`plan.members.first()`); the session append it composes is Task 2's new `session_append`.
  - `drive_turn`: when `place` is `TurnPlace::Host` and `agent.has_set`, read `agent_start_copy(id)`; `turn_folders(&agent, start.as_deref())` gives `cwd` and the others; keep only the others that are folders now (`tokio::fs::metadata(..).is_ok_and(|m| m.is_dir())`) as `copies.add_dirs`, and `copies.links_from_set` is true, so a chat link to a file in any copy is made relative to the set's folder, as Files names it. Any other place, or no start copy: `cwd: agent.worktree_path` and `TurnCopies::default()`, as on `main`. A start copy whose folder is gone is not replaced by `worktree/`: the turn fails as any turn whose folder is gone does.
  - `brief.rs`: the three set appends begin with their Texts rows; `in_primary` and the `primary` arguments of `evidence` and `idea_section` stay as they are, and `compose` gives them `None` for `Place::Set`, so both name the folder as before sets (the agent starts in the copy that holds it); the set's idea append reads `set.primary()` itself. Nothing is left unused, so no `dead_code`. `left_out_sentence`, `REBASE_IN_EACH` and the META sentences do not change.

- [ ] **Step 4: Run them to see them pass**, then `cargo test -p smithagents-server --test set_files --test agent_copies --test intents`.

- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit**

```bash
git add -A crates tools
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): a new agent's program starts in its own repository's working copy"
```

---

### Task 3: The registered repository's `.claude/settings.local.json` reaches the agent's own copy

**Files:**
- Create: `crates/server/src/copy_settings.rs` (declared `pub mod copy_settings;` in `crates/server/src/lib.rs`: the integration tests of this task and Task 4 import `LOCAL_SETTINGS`, `copy_local_settings` and `LocalCopy`)
- Create: `crates/server/tests/copy_settings.rs` (an integration binary of its own: it runs the daemon's git through `common::sets::daemon_git()`'s wrapper, so no configuration of this computer reaches the call under test)
- Modify: `crates/server/src/service/sets.rs` (`make_copy`)
- Test: `crates/server/tests/copy_settings.rs`, `crates/server/tests/session_sets.rs`, `crates/server/tests/intent_sets.rs`, `crates/server/tests/set_files.rs`

**Interfaces:**
- Consumes: `git::ignored_names(folder, top, names)` (`crates/server/src/git/agent_folder.rs`).
- Produces, in `crates/server/src/copy_settings.rs`:
  ```rust
  /// The most bytes of a settings file the daemon reads or copies.
  pub const SETTINGS_FILE_MAX: u64 = 256 * 1024;
  /// A repository's own settings, relative to its folder.
  pub const PROJECT_SETTINGS: &str = ".claude/settings.json";
  /// A repository's local settings, which git usually ignores.
  pub const LOCAL_SETTINGS: &str = ".claude/settings.local.json";
  /// What copying the local settings into a new copy did. `Left` carries a fixed class.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum LocalCopy { Copied, NotThere, Left(&'static str) }
  /// Copies `repository`'s `LOCAL_SETTINGS` into `copy` (a working copy just made of it) when:
  /// the source is a regular file (not a link) of at most `SETTINGS_FILE_MAX` bytes; `copy`'s
  /// `.claude` is absent or a folder that is not a link; nothing is at the target; and git, run
  /// in `copy`, ignores `LOCAL_SETTINGS` there. Written new (never over a file), mode 0600.
  pub async fn copy_local_settings(repository: &Path, copy: &Path) -> LocalCopy;
  ```
  The classes: `"source_not_a_file"`, `"source_too_large"`, `"source_unreadable"`, `"claude_folder_not_a_folder"`, `"target_there"`, `"not_ignored"`, `"ignore_unknown"` (git could not say), `"write_failed"`.

- [ ] **Step 1: Write the failing tests.** In `crates/server/tests/copy_settings.rs`. `copy_local_settings` runs the daemon's git, which keeps `HOME` and reads the person's global configuration and excludes unless the daemon's git is the tests' wrapper (`daemon_git()` sets it: its own `HOME` and `XDG_CONFIG_HOME`, and `GIT_CONFIG_GLOBAL=/dev/null`); so every test calls `fx()`, and `fx()` calls `daemon_git()` first.
```rust
mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::scratch_git;
use common::sets::daemon_git;
use smithagents_server::copy_settings::{copy_local_settings, LocalCopy, LOCAL_SETTINGS, SETTINGS_FILE_MAX};

const RULE: &[u8] = br#"{"permissions":{"deny":["Bash(rm*)"]}}"#;

/// A scratch repository that commits a `.gitignore` naming LOCAL_SETTINGS and holds the file,
/// and a worktree of it on `agent/x` as the copy. git runs through `common::scratch_git`,
/// with no system or global settings.
struct Fx { _tmp: tempfile::TempDir, repo: PathBuf, copy: PathBuf }

fn fx() -> Fx {
    daemon_git();
    let tmp = tempfile::TempDir::new().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let repo = tmp.path().join("shop-web");
    std::fs::create_dir_all(repo.join(".claude")).unwrap_or_else(|e| panic!("no folder: {e}"));
    scratch_git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join(".gitignore"), ".claude/settings.local.json\n")
        .unwrap_or_else(|e| panic!("no .gitignore: {e}"));
    scratch_git(&repo, &["add", ".gitignore"]);
    scratch_git(&repo, &["commit", "-q", "-m", "ignore"]);
    std::fs::write(repo.join(LOCAL_SETTINGS), RULE).unwrap_or_else(|e| panic!("no local file: {e}"));
    let copy = tmp.path().join("copy");
    let place = copy.to_str().unwrap_or_else(|| panic!("the scratch folder's path is not UTF-8"));
    scratch_git(&repo, &["worktree", "add", "-q", "-b", "agent/x", place]);
    Fx { _tmp: tmp, repo, copy }
}

#[tokio::test]
async fn an_ignored_local_file_is_copied_new_and_private() {
    let f = fx();
    assert_eq!(copy_local_settings(&f.repo, &f.copy).await, LocalCopy::Copied);
    let target = f.copy.join(LOCAL_SETTINGS);
    assert_eq!(std::fs::read(&target).unwrap(), RULE);
    assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
}

#[tokio::test]
async fn no_local_file_is_not_there() {
    let f = fx();
    std::fs::remove_file(f.repo.join(LOCAL_SETTINGS)).unwrap();
    assert_eq!(copy_local_settings(&f.repo, &f.copy).await, LocalCopy::NotThere);
    assert!(!f.copy.join(".claude").exists());
}

#[tokio::test]
async fn a_linked_source_is_left() {
    let f = fx();
    let elsewhere = f.repo.join("elsewhere.json");
    std::fs::write(&elsewhere, RULE).unwrap();
    std::fs::remove_file(f.repo.join(LOCAL_SETTINGS)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, f.repo.join(LOCAL_SETTINGS)).unwrap();
    assert_eq!(copy_local_settings(&f.repo, &f.copy).await, LocalCopy::Left("source_not_a_file"));
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

#[tokio::test]
async fn a_large_source_is_left() {
    let f = fx();
    let big = usize::try_from(SETTINGS_FILE_MAX).unwrap() + 1;
    std::fs::write(f.repo.join(LOCAL_SETTINGS), vec![b' '; big]).unwrap();
    assert_eq!(copy_local_settings(&f.repo, &f.copy).await, LocalCopy::Left("source_too_large"));
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

#[tokio::test]
async fn a_linked_claude_folder_in_the_copy_is_left() {
    let f = fx();
    let outside = f.repo.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, f.copy.join(".claude")).unwrap();
    assert_eq!(copy_local_settings(&f.repo, &f.copy).await, LocalCopy::Left("claude_folder_not_a_folder"));
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[tokio::test]
async fn a_file_already_at_the_target_is_left_as_it_is() {
    let f = fx();
    std::fs::create_dir_all(f.copy.join(".claude")).unwrap();
    std::fs::write(f.copy.join(LOCAL_SETTINGS), "mine").unwrap();
    assert_eq!(copy_local_settings(&f.repo, &f.copy).await, LocalCopy::Left("target_there"));
    assert_eq!(std::fs::read_to_string(f.copy.join(LOCAL_SETTINGS)).unwrap(), "mine");
}

#[tokio::test]
async fn a_file_git_does_not_ignore_is_left() {
    let f = fx();
    std::fs::write(f.copy.join(".gitignore"), "").unwrap();
    assert_eq!(copy_local_settings(&f.repo, &f.copy).await, LocalCopy::Left("not_ignored"));
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}

/// A global configuration planted in the wrapper's home names an excludes file that ignores
/// the local settings: the daemon's git never reads it, so the answer stays `not_ignored`.
#[tokio::test]
async fn a_global_excludes_file_never_makes_the_file_ignored() {
    let f = fx();
    let home = smithagents_server::git::program_file().unwrap().parent().unwrap().join("home");
    // git reads `$XDG_CONFIG_HOME/git/ignore` whatever the global configuration says, so that
    // file must not be in the wrapper's home; the person's own is out of reach of the wrapper.
    assert!(!home.join(".config/git/ignore").exists());
    let excludes = f._tmp.path().join("global-ignore");
    std::fs::write(&excludes, "**/.claude/settings.local.json\n").unwrap();
    let config = format!("[core]\n\texcludesFile = {}\n", excludes.display());
    std::fs::create_dir_all(home.join(".config/git")).unwrap();
    std::fs::write(home.join(".gitconfig"), &config).unwrap();
    std::fs::write(home.join(".config/git/config"), &config).unwrap();
    std::fs::write(f.copy.join(".gitignore"), "").unwrap();
    assert_eq!(copy_local_settings(&f.repo, &f.copy).await, LocalCopy::Left("not_ignored"));
    assert!(!f.copy.join(LOCAL_SETTINGS).exists());
}
```
(The two planted files stay: the wrapper's home is this binary's alone, and with `GIT_CONFIG_GLOBAL=/dev/null` no git it runs reads them.)
In `crates/server/tests/session_sets.rs`:
```rust
#[tokio::test]
async fn the_registered_repository_s_local_settings_reach_the_own_copy_only() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let web_local = br#"{"permissions":{"deny":["Bash(curl*)"]}}"#;
    for repo in [&web, &api] {
        ignore_local_settings(&repo.path); // commits `.gitignore` naming LOCAL_SETTINGS
        write_file(&repo.path.join(LOCAL_SETTINGS), web_local);
    }

    let agent = fx.agents.create_agent(web.id).await.unwrap();

    let wt = &agent.worktree_path;
    assert_eq!(std::fs::read(wt.join("shop-web").join(LOCAL_SETTINGS)).unwrap(), web_local);
    assert!(!wt.join("shop-api").join(LOCAL_SETTINGS).exists());
}

// In crates/server/tests/set_files.rs, over its `fx()`:
#[tokio::test]
async fn a_copied_local_settings_file_is_no_change() {
    let fx = fx().await;
    // shop-web's repository ignores the file through its `info/exclude`, which git reads from
    // the common folder for every worktree, so nothing is committed; its folder holds one.
    let web_repo = fx.world.folder("shop-web");
    write(&mkdir(&web_repo, ".git/info"), "exclude", ".claude/settings.local.json\n");
    write(&mkdir(&web_repo, ".claude"), "settings.local.json", r#"{"permissions":{"deny":[]}}"#);
    assert_eq!(copy_local_settings(&web_repo, &fx.web_copy).await, LocalCopy::Copied);
    let (world, agent) = (&fx.world, &fx.agent);
    let (status, body) = world.get(&changes(agent.id)).await;
    assert_eq!(status, 200);
    assert!(body["copies"].as_array().unwrap().iter().all(|c| c["files"].as_array().unwrap().is_empty()), "{body}");
}

#[tokio::test]
async fn a_local_settings_file_git_does_not_ignore_is_not_copied() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    // The file is there, but nothing tells git to ignore it.
    write_file(&web.path.join(LOCAL_SETTINGS), br#"{"permissions":{"deny":[]}}"#);

    let agent = fx.agents.create_agent(web.id).await.unwrap();

    assert!(!agent.worktree_path.join("shop-web").join(LOCAL_SETTINGS).exists());
    assert!(!agent.worktree_path.join("shop-web").join(".claude").exists());
}
```
(`ignore_local_settings` and `write_file` are helpers this task adds to `crates/server/tests/common/sets.rs`: the first writes and commits `.gitignore` with `scratch_git`; the second makes the file's parent folders, then writes it. Neither calls `.unwrap()`: each failure is `unwrap_or_else(|e| panic!("…: {e}"))`, as `common::sets` writes them.) In `crates/server/tests/intent_sets.rs`:
```rust
#[tokio::test]
async fn a_reused_own_copy_gets_no_new_local_file() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    ignore_local_settings(&web.path);
    write_file(&web.path.join(LOCAL_SETTINGS), br#"{"permissions":{"deny":[]}}"#);
    let id = complete_intent(&fx, &web, vec![api.id]).await;
    let first = fx.start(id).await;
    let copied = first.worktree_path.join("shop-web").join(LOCAL_SETTINGS);
    assert!(copied.exists());
    std::fs::remove_file(&copied).unwrap();
    fx.as_after_a_failed_start(id, &first).await;

    let again = fx.start(id).await;

    assert_eq!(again.worktree_path, first.worktree_path);
    assert!(!copied.exists());
}
```

- [ ] **Step 2: Run them to see them fail.**

- [ ] **Step 3: Implement.** `copy_local_settings` in the order of its doc: `symlink_metadata` for the source, `.claude` and the target; `git::ignored_names(copy, &canonical copy, &[LOCAL_SETTINGS.to_owned()])` (canonical through `tokio::fs::canonicalize`; a failure is `ignore_unknown`); `.claude` checked with `symlink_metadata` and, when absent, made with `create_dir` (never `create_dir_all`, so a link planted between the check and the making fails it as `write_failed` instead of being followed); the file written with `OpenOptions::new().write(true).create_new(true)` and mode 0600, so nothing at the target is ever written over. In `make_copy`, once its entry is read and only for the set's first member (`at == 0`: the agent's own copy) made by this creation (`New` or `Remake`), and only for a start with no sandbox (`make_copy` is told whether the start has one; every start that reaches it before Task 11 has none, and Task 11's Strands Box sets pass that they do): `copy_local_settings(&member.repo.path, &place)`; `Left(class)` is logged `tracing::warn!(agent_id = %held.id, class, "the local settings were not copied into the agent's own working copy")`, and the copy stands. Nothing else of the outcome is logged.

- [ ] **Step 4: Run them to see them pass**, then `cargo test -p smithagents-server --test copy_settings --test session_sets --test intent_sets --test set_files`.

- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit**

```bash
git add -A crates tools
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): the agent's own working copy gets its repository's local settings"
```

---

### Task 4: Every other copy's deny rules reach Claude Code, and the guides follow

**Files:**
- Create: `crates/server/src/working_copies/deny.rs` (pure; declared `pub mod deny;` in `working_copies/mod.rs`, so Task 3's test binary imports it)
- Modify: `crates/server/src/copy_settings.rs` (`OtherCopy`, `Gathered`, `gather_deny`)
- Modify: `crates/server/src/service/turn.rs` (`turn_copies`, which `drive_turn` calls once: it fills `copies.deny`, `copies.settings_file` and `copies.keep`)
- Modify: `crates/server/src/harness/run.rs` (`RunShape.keep`, held until the program is reaped), `crates/server/src/harness/claude.rs` (passes `req.copies.keep` into its `RunShape`), `crates/server/src/harness/fake.rs` (`run_turn` moves `keep` into the stream it answers)
- Modify: `crates/server/src/lifecycle.rs` (`clear_turn_settings`), `crates/smithagentsd/src/main.rs` (calls it once the instance lock is held)
- Create: `crates/server/tests/deny_rules_log.rs` (a file of its own, so the binary's one log subscriber sees only its test)
- Modify: `docs/isolation.md` ("Working copies of several repositories": **Where.**, **What the agent is told.**, and the paragraph on what each program loads), `docs/plugins.md` (the warning on a start from a branch, the paragraph that begins "with its permissions bypassed")
- Test: `crates/server/src/working_copies/deny.rs` (tests module), `crates/server/tests/copy_settings.rs` (Task 3's binary), `crates/server/tests/session_sets.rs`, `crates/server/tests/deny_rules_log.rs`, `crates/server/src/lifecycle.rs` and `crates/server/src/harness/run.rs` (tests modules)

**Interfaces:**
- Consumes: `TurnCopies`, `TurnSettingsFile`, `Paths::turn_settings_dir` (Task 1); `turn_folders`, `agent_start_copy` (Task 2); `SETTINGS_FILE_MAX`, `PROJECT_SETTINGS`, `LOCAL_SETTINGS` (Task 3); `crate::feedback::readable_meta_repo` (answers `ReadMeta::Known(Option<RepoId>)` or `ReadMeta::Unreadable`) and `Store::readable_repos`; `Store::get_repo`.
- Produces:
  ```rust
  // working_copies/deny.rs
  /// The most rules a turn is given, the longest rule kept (in characters, checked as its file
  /// writes it and again once `rewrite_rule` has made it absolute), and the most bytes
  /// of all the rules kept together (the settings file stays small whatever a branch holds).
  pub const DENY_RULES_MAX: usize = 1_000;
  pub const DENY_RULE_MAX_CHARS: usize = 1_024;
  pub const DENY_TOTAL_MAX_BYTES: usize = 128 * 1024;
  /// Whether `rule` has a permission rule's form: `Tool` or `Tool(spec)`. `Tool` is
  /// `[A-Za-z_][A-Za-z0-9_]*`, or `mcp__` followed by letters, digits, `_` and `-`; `spec`'s
  /// round brackets balance (never closing one that was not opened); no newline or other
  /// control character; at most `DENY_RULE_MAX_CHARS` characters in all. What Claude Code does
  /// with a rule of another form in a `--settings` file is not recorded, so none is given it.
  pub fn well_formed(rule: &str) -> bool;
  /// Why a settings file gave no rules.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum DenyUnread { NotJson, NotRules }
  /// `permissions.deny` of a settings file's text: every string of it, in order; none when the
  /// key is missing. `NotJson` for text that is not a JSON object; `NotRules` when `deny` is not
  /// an array.
  pub fn deny_rules_of(text: &str) -> Result<Vec<String>, DenyUnread>;
  /// `rule`, from a copy whose canonical folder is `copy`, as it must read from another folder
  /// (the forms of Decision P5): a path rule's `/path`, `./path` or bare `path` made
  /// `//<copy>/path`, a bare `path` also given as `//<copy>/**/path`; `//` and `~/` paths and
  /// every other rule unchanged. Empty for a path rule that cannot be written for `copy` (its
  /// path is not text, or holds `*`, `?`, `[`, `]`, `{`, `}`, `\`, `(` or `)`).
  pub fn rewrite_rule(rule: &str, copy: &Path) -> Vec<String>;
  // copy_settings.rs
  /// One other copy whose rules a turn gathers: its name in the set, its canonical folder, and
  /// its registered repository's folder (`None` when its row cannot be read or is gone).
  pub struct OtherCopy { pub name: String, pub copy: PathBuf, pub repository: Option<PathBuf> }
  /// What a gathering gave: the rules in order, each once, well formed and within the bounds;
  /// how many files and rules were left out; the names of the copies one of whose files was
  /// there but could not be read as settings (`unread`); and the names of the other copies any
  /// of whose rules was left out (`partial`: not well formed, not writable for its copy, or past
  /// a bound). Each list in the set's order, each name once, no name in both. `Debug` prints
  /// counts only.
  pub struct Gathered { pub deny: Vec<String>, pub files_left: usize, pub rules_left: usize, pub unread: Vec<String>, pub partial: Vec<String> }
  // service (turn.rs)
  /// The line the turn's start carries for each copy in `Gathered::unread`.
  pub const DENY_RULES_UNREAD: &str = "Could not read {name}'s Claude Code settings, so its deny rules do not apply to this turn.";
  /// The line the turn's start carries for each copy in `Gathered::partial`.
  pub const DENY_RULES_PARTIAL: &str = "Some of {name}'s Claude Code deny rules could not be read, so they do not apply to this turn.";
  /// The turn's other folders, its gathered rules and their file, for an agent with a start
  /// copy (`TurnCopies::default()` and no notice for any other); appends the notices of
  /// `unread` and `partial` before it returns. Kept out of `drive_turn`, which only calls it.
  async fn turn_copies(&self, agent: &Agent, fence: &MessageId, start: Option<&str>) -> Result<TurnCopies, ServiceError>;
  // lifecycle.rs
  /// Removes what is in `<run dir>/turn-settings/`: files a daemon that was stopped without
  /// ending its turns left there. Called once, after the instance lock is held and before any
  /// turn starts. A failure is logged by its kind, never a path.
  pub fn clear_turn_settings(paths: &Paths);
  // harness/run.rs, RunShape gains:
  /// What must outlive the program: dropped only once the program has been reaped (waited
  /// for), however the turn ended. `None`: nothing.
  pub(crate) keep: Option<Box<dyn Send + Sync>>,
  // harness/mod.rs, TurnCopies gains (`TurnSettingsFile` is `PartialEq, Eq` by its path, and
  // its `Debug` prints its type's name only):
  /// The settings file itself, handed to the program's run so it is removed after the program.
  pub keep: Option<std::sync::Arc<TurnSettingsFile>>,
  /// For each of `others` in order: `copy/PROJECT_SETTINGS`, then `repository/LOCAL_SETTINGS`;
  /// each read as `copy_local_settings` reads a source (a regular file, not a link, its
  /// `.claude` not a link, at most `SETTINGS_FILE_MAX`), its rules by `deny_rules_of`, each
  /// rewritten by `rewrite_rule` against that copy's folder. A file that is absent counts for
  /// nothing; one that cannot be read or is not rules counts in `files_left`; a rule past a
  /// bound, or one `rewrite_rule` drops, counts in `rules_left`.
  pub async fn gather_deny(others: &[OtherCopy]) -> Gathered;
  ```

- [ ] **Step 1: Write the failing tests.** In `deny.rs`:
```rust
#[test]
fn a_rule_from_the_settings_folder_is_made_absolute_to_its_copy() {
    let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
    assert_eq!(rewrite_rule("Edit(/src/**)", copy), ["Edit(//h/worktrees/intent-x/worktree/shop-api/src/**)"]);
    assert_eq!(rewrite_rule("Read(/.env)", copy), ["Read(//h/worktrees/intent-x/worktree/shop-api/.env)"]);
}
#[test]
fn a_rule_from_the_current_folder_is_made_absolute_to_its_copy() {
    let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
    assert_eq!(rewrite_rule("Read(./secret.txt)", copy), ["Read(//h/worktrees/intent-x/worktree/shop-api/secret.txt)"]);
    assert_eq!(rewrite_rule("NotebookEdit(./nb/**)", copy), ["NotebookEdit(//h/worktrees/intent-x/worktree/shop-api/nb/**)"]);
    assert_eq!(rewrite_rule("Edit(./migrations/**)", copy), ["Edit(//h/worktrees/intent-x/worktree/shop-api/migrations/**)"]);
}
#[test]
fn a_bare_path_is_made_absolute_to_its_copy_and_kept_at_any_depth() {
    let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
    assert_eq!(rewrite_rule("Read(config/keys.json)", copy), [
        "Read(//h/worktrees/intent-x/worktree/shop-api/config/keys.json)",
        "Read(//h/worktrees/intent-x/worktree/shop-api/**/config/keys.json)",
    ]);
    assert_eq!(rewrite_rule("Read(*.env)", copy), [
        "Read(//h/worktrees/intent-x/worktree/shop-api/*.env)",
        "Read(//h/worktrees/intent-x/worktree/shop-api/**/*.env)",
    ]);
    assert_eq!(rewrite_rule("Edit(secrets/**)", copy), [
        "Edit(//h/worktrees/intent-x/worktree/shop-api/secrets/**)",
        "Edit(//h/worktrees/intent-x/worktree/shop-api/**/secrets/**)",
    ]);
    // Already at any depth: one rule.
    assert_eq!(rewrite_rule("Read(**/.env)", copy), ["Read(//h/worktrees/intent-x/worktree/shop-api/**/.env)"]);
}
#[test]
fn an_absolute_or_home_path_is_kept() {
    let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
    assert_eq!(rewrite_rule("Read(//etc/hosts)", copy), ["Read(//etc/hosts)"]);
    assert_eq!(rewrite_rule("Read(~/.ssh/**)", copy), ["Read(~/.ssh/**)"]);
}
#[test]
fn a_rule_that_names_no_path_is_unchanged() {
    let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
    for rule in ["Bash(rm -rf*)", "WebFetch(domain:example.com)", "WebFetch", "Read", "mcp__x__y"] {
        assert_eq!(rewrite_rule(rule, copy), [rule], "{rule}");
    }
}
#[test]
fn a_path_rule_of_a_copy_whose_path_holds_a_pattern_is_dropped() {
    assert!(rewrite_rule("Read(./x)", Path::new("/h/a[1]/shop-api")).is_empty());
    assert_eq!(rewrite_rule("Bash(ls)", Path::new("/h/a[1]/shop-api")), ["Bash(ls)"]);
}
#[test]
fn only_a_well_formed_rule_is_kept() {
    for rule in ["Bash", "Bash(ls)", "Bash(echo (a) b)", "WebFetch(domain:example.com)", "Read(src/**/*.{ts,tsx})",
                 "mcp__shop-db__query", "mcp__x__y(z)", "_x"] {
        assert!(well_formed(rule), "{rule}");
    }
    for rule in ["", "Bash((", "Bash(a))", "Bash(a", "Bash)", "Bash(a)b", "1Bash", "Ba sh", "Bash-x", "Bash()x",
                 "Bash(a\nb)", "Bash(a\tb)", "shop-db__query", "Bash(a))(b"] {
        assert!(!well_formed(rule), "{rule:?}");
    }
    // `Bash(` and `)` are six characters: 1,018 more make 1,024.
    assert!(well_formed(&format!("Bash({})", "x".repeat(1_018))));
    assert!(!well_formed(&format!("Bash({})", "x".repeat(1_019))));
    assert!(well_formed(&format!("Bash({})", "é".repeat(1_018))), "characters, not bytes");
}
#[test]
fn only_strings_of_permissions_deny_are_rules() {
    assert_eq!(deny_rules_of(r#"{"permissions":{"deny":["A",1,"B"],"allow":["C"]},"env":{"X":"1"}}"#), Ok(vec!["A".into(), "B".into()]));
    assert_eq!(deny_rules_of(r#"{"env":{}}"#), Ok(vec![]));
    assert_eq!(deny_rules_of("not json"), Err(DenyUnread::NotJson));
    assert_eq!(deny_rules_of("[1]"), Err(DenyUnread::NotJson));
    assert_eq!(deny_rules_of(r#"{"permissions":{"deny":"A"}}"#), Err(DenyUnread::NotRules));
}
```
In `crates/server/tests/copy_settings.rs` (Task 3's binary; these build scratch folders and run no git; `gather_deny`, `OtherCopy` and the bounds are imported from `smithagents_server::copy_settings` and `smithagents_server::working_copies::deny`, which `lib.rs` makes public):
```rust
/// A folder under `tmp` named `name` whose `.claude/settings.json` holds `deny` as its rules.
fn copy_with(tmp: &Path, name: &str, deny: &[&str]) -> PathBuf {
    let dir = tmp.join(name);
    std::fs::create_dir_all(dir.join(".claude")).unwrap_or_else(|e| panic!("no folder: {e}"));
    std::fs::write(dir.join(PROJECT_SETTINGS), serde_json::json!({"permissions": {"deny": deny}}).to_string())
        .unwrap_or_else(|e| panic!("no settings file: {e}"));
    std::fs::canonicalize(&dir).unwrap_or_else(|e| panic!("no canonical folder: {e}"))
}

fn other(name: &str, copy: &Path, repository: Option<&Path>) -> OtherCopy {
    OtherCopy { name: name.to_owned(), copy: copy.to_owned(), repository: repository.map(Path::to_owned) }
}

#[tokio::test]
async fn gathering_keeps_order_and_drops_repeats() {
    let tmp = tempfile::TempDir::new().unwrap();
    let a = copy_with(tmp.path(), "a", &["Bash(x)", "Read(./a)"]);
    let ra = copy_with(tmp.path(), "ra", &[]);
    std::fs::write(ra.join(LOCAL_SETTINGS), r#"{"permissions":{"deny":["Bash(x)","Edit(/b)"]}}"#).unwrap();
    let b = copy_with(tmp.path(), "b", &["Bash(y)"]);
    let got = gather_deny(&[other("a", &a, Some(&ra)), other("b", &b, None)]).await;
    assert_eq!(got.deny, [
        "Bash(x)".to_owned(),
        format!("Read(/{}/a)", a.display()),
        format!("Edit(/{}/b)", a.display()),
        "Bash(y)".to_owned(),
    ]);
    assert_eq!((got.files_left, got.rules_left, got.unread.len(), got.partial.len()), (0, 0, 0, 0));
}

#[tokio::test]
async fn a_rule_that_is_not_well_formed_is_left_and_its_copy_named() {
    let tmp = tempfile::TempDir::new().unwrap();
    let odd = copy_with(tmp.path(), "odd", &["Bash((", "Bash(ok)", "Read(a\nb)"]);
    let fine = copy_with(tmp.path(), "fine", &["Bash(fine)"]);
    let got = gather_deny(&[other("odd", &odd, None), other("fine", &fine, None)]).await;
    assert_eq!(got.deny, ["Bash(ok)", "Bash(fine)"]);
    assert_eq!((got.files_left, got.rules_left), (0, 2));
    assert_eq!(got.partial, ["odd"]);
    assert!(got.unread.is_empty());
}

#[tokio::test]
async fn a_rule_made_too_long_by_its_copy_s_folder_is_left() {
    let tmp = tempfile::TempDir::new().unwrap();
    // 998 characters as written: well formed; made absolute to a folder of more than 26
    // characters, it passes 1,024 and is left whole, counted once.
    let long = format!("Read(./{})", "y".repeat(990));
    let deep = copy_with(tmp.path(), "a-copy-whose-folder-is-deep-enough", &[long.as_str(), "Read(./ok)"]);
    assert!(deep.to_string_lossy().chars().count() > 26);
    let got = gather_deny(&[other("deep", &deep, None)]).await;
    assert_eq!(got.deny, [format!("Read(/{}/ok)", deep.display())]);
    assert_eq!(got.rules_left, 1);
    assert_eq!(got.partial, ["deep"]);
}

#[tokio::test]
async fn gathering_keeps_within_its_three_bounds() {
    let tmp = tempfile::TempDir::new().unwrap();
    let many: Vec<String> = (0..=DENY_RULES_MAX).map(|n| format!("Bash(c{n})")).collect();
    let many = copy_with(tmp.path(), "many", &many.iter().map(String::as_str).collect::<Vec<_>>());
    let got = gather_deny(&[other("many", &many, None)]).await;
    assert_eq!((got.deny.len(), got.rules_left), (DENY_RULES_MAX, 1));
    assert_eq!(got.partial, ["many"]);

    let long = format!("Bash({})", "x".repeat(DENY_RULE_MAX_CHARS));
    let long = copy_with(tmp.path(), "long", &[long.as_str(), "Bash(short)"]);
    let got = gather_deny(&[other("long", &long, None)]).await;
    assert_eq!((got.deny, got.rules_left), (vec!["Bash(short)".to_owned()], 1));
    assert_eq!(got.partial, ["long"]);

    // 200 rules of 1,000 bytes each (`Bash(`, three digits, 991 `w`, `)`): 131 fit in
    // 128 KiB (131,000 bytes of 131,072), the other 69 are left.
    let wide: Vec<String> = (0..200).map(|n| format!("Bash({n:03}{})", "w".repeat(991))).collect();
    let wide = copy_with(tmp.path(), "wide", &wide.iter().map(String::as_str).collect::<Vec<_>>());
    let got = gather_deny(&[other("wide", &wide, None)]).await;
    assert_eq!((got.deny.len(), got.rules_left), (131, 69));
    assert_eq!(got.partial, ["wide"]);
}

#[tokio::test]
async fn a_file_that_cannot_be_read_as_settings_is_counted_and_named() {
    let tmp = tempfile::TempDir::new().unwrap();
    // A linked settings.json.
    let linked = copy_with(tmp.path(), "linked", &[]);
    std::fs::remove_file(linked.join(PROJECT_SETTINGS)).unwrap();
    std::os::unix::fs::symlink(tmp.path().join("nowhere.json"), linked.join(PROJECT_SETTINGS)).unwrap();
    // A local file past the bound.
    let large = copy_with(tmp.path(), "large", &[]);
    let large_repo = copy_with(tmp.path(), "large-repo", &[]);
    let big = usize::try_from(SETTINGS_FILE_MAX).unwrap() + 1;
    std::fs::write(large_repo.join(LOCAL_SETTINGS), vec![b' '; big]).unwrap();
    // A `.claude` that is a link.
    let claude_link = tmp.path().join("claude-link");
    std::fs::create_dir(&claude_link).unwrap();
    std::os::unix::fs::symlink(&large_repo.join(".claude"), claude_link.join(".claude")).unwrap();
    let claude_link = std::fs::canonicalize(&claude_link).unwrap();
    // Not JSON.
    let broken = copy_with(tmp.path(), "broken", &[]);
    std::fs::write(broken.join(PROJECT_SETTINGS), "not json").unwrap();
    // A copy whose rules are fine, last.
    let fine = copy_with(tmp.path(), "fine", &["Bash(ok)"]);

    let got = gather_deny(&[
        other("linked", &linked, None),
        other("large", &large, Some(&large_repo)),
        other("claude-link", &claude_link, None),
        other("broken", &broken, None),
        other("fine", &fine, None),
    ]).await;

    assert_eq!(got.deny, ["Bash(ok)"]);
    assert_eq!(got.files_left, 4);
    assert_eq!(got.unread, ["linked", "large", "claude-link", "broken"]);
    assert!(got.partial.is_empty());
    // Absent files are nothing to say.
    let bare = tmp.path().join("bare");
    std::fs::create_dir(&bare).unwrap();
    let got = gather_deny(&[other("bare", &bare, Some(&bare))]).await;
    assert_eq!((got.files_left, got.unread.len()), (0, 0));
}
```

In `crates/server/tests/session_sets.rs`:
```rust
#[tokio::test]
async fn every_other_copy_s_deny_rules_reach_the_turn_but_meta_s() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let meta = fx.repo("shop-meta").await;
    fx.set_meta(&meta).await;
    commit_file(&api.path, ".claude/settings.json",
        r#"{"permissions":{"deny":["Read(./secret.txt)","Bash(rm -rf*)"]}}"#);
    ignore_local_settings(&api.path);
    write_file(&api.path.join(LOCAL_SETTINGS), br#"{"permissions":{"deny":["Edit(/src/**)"]}}"#);
    for repo in [&web, &meta] {
        commit_file(&repo.path, ".claude/settings.json", r#"{"permissions":{"deny":["Bash(curl*)"]}}"#);
    }
    let agent = fx.agents.create_agent(web.id).await.unwrap();

    let req = fx.first_turn(agent.id).await;

    let api_copy = std::fs::canonicalize(agent.worktree_path.join("shop-api")).unwrap();
    let api_copy = api_copy.display();
    assert_eq!(req.copies.deny, [
        format!("Read(/{api_copy}/secret.txt)"),
        "Bash(rm -rf*)".to_owned(),
        format!("Edit(/{api_copy}/src/**)"),
    ]);
    // The file was named on the turn, and is gone once the turn ended.
    let file = req.copies.settings_file.clone().unwrap();
    assert!(file.starts_with(fx.paths.turn_settings_dir()));
    wait_until(|| !file.exists()).await;
}

#[tokio::test]
async fn an_agent_whose_others_deny_nothing_is_given_no_settings_file() {
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    fx.repo("shop-api").await;
    let agent = fx.agents.create_agent(web.id).await.unwrap();

    let req = fx.first_turn(agent.id).await;

    assert!(req.copies.deny.is_empty());
    assert_eq!(req.copies.settings_file, None);
    let dir = fx.paths.turn_settings_dir();
    assert!(!dir.exists() || std::fs::read_dir(&dir).unwrap().next().is_none());
}
```
In `crates/server/tests/deny_rules_log.rs`:
```rust
mod common;

use common::logs::logs;
use common::sets::{commit_file, ignore_local_settings, write_file, SetFx};
use smithagents_server::copy_settings::LOCAL_SETTINGS;

#[tokio::test]
async fn a_settings_file_that_cannot_be_read_gives_no_rules_and_the_turn_runs() {
    // The binary's log subscriber is installed before anything of the turn can log.
    let _logs = logs();
    let fx = SetFx::new().await;
    let web = fx.repo("shop-web").await;
    let api = fx.repo("shop-api").await;
    let docs = fx.repo("shop-docs").await;
    let ops = fx.repo("shop-ops").await;
    // shop-docs's rules are read, but one is not well formed: it is left, and said.
    commit_file(&docs.path, ".claude/settings.json", r#"{"permissions":{"deny":["Bash((SECRET-CANARY-3","Bash(ls)"]}}"#);
    commit_file(&api.path, ".claude/settings.json", "not json SECRET-CANARY-1");
    ignore_local_settings(&api.path);
    write_file(&api.path.join(LOCAL_SETTINGS), br#"{"permissions":{"deny":["Bash(rm*)"]}}"#);
    // shop-ops's local file is a link to a file holding a rule: it is never read.
    ignore_local_settings(&ops.path);
    let elsewhere = fx.tmp.path().join("elsewhere.json");
    write_file(&elsewhere, br#"{"permissions":{"deny":["Bash(SECRET-CANARY-2)"]}}"#);
    std::fs::create_dir_all(ops.path.join(".claude")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, ops.path.join(LOCAL_SETTINGS)).unwrap();
    let agent = fx.agents.create_agent(web.id).await.unwrap();

    let req = fx.first_turn(agent.id).await;

    assert_eq!(req.copies.deny, ["Bash(rm*)", "Bash(ls)"]);
    assert_eq!(fx.harness.requests().len(), 1);
    // The person is told, once per repository, in the set's order: shop-api's file could not be
    // read, one of shop-docs's rules could not, and shop-ops's local file is a link.
    let notices = fx.notices_of(agent.id).await;
    assert_eq!(notices, [
        "Could not read shop-api's Claude Code settings, so its deny rules do not apply to this turn.",
        "Some of shop-docs's Claude Code deny rules could not be read, so they do not apply to this turn.",
        "Could not read shop-ops's Claude Code settings, so its deny rules do not apply to this turn.",
    ]);
    // They are the turn's first parts after the person's message, before anything of the program.
    assert_eq!(&fx.part_kinds_after_message(agent.id).await[..3], ["notice", "notice", "notice"]);
    let text = logs().text();
    assert!(text.contains("deny_rules_unreadable"), "the log holds no code");
    assert!(text.contains("deny_rules_left"), "the log holds no code");
    for word in ["SECRET-CANARY", "shop-api", "shop-docs", "shop-ops", "Bash(rm", "Bash(ls", fx.tmp.path().to_str().unwrap()] {
        assert!(!text.contains(word), "the log holds {word}");
    }
}
```
(`commit_file`, `wait_until`, `SetFx::notices_of` and `SetFx::part_kinds_after_message` are helpers this task adds to `crates/server/tests/common/sets.rs`, none calling `.unwrap()`: the first makes the file's parent folders, writes it and commits it with `scratch_git`; the second polls every 50 ms and panics with a message naming what it waited for after 10 s; the third reads the agent's chat rows from the store and gives the title of each notice part, in order; the fourth gives the kind of each part stored after the person's first message (`"notice"`, `"text"`, `"error"` and so on, the words the parts' kinds serialize to), in order.)

In `crates/server/src/lifecycle.rs`'s tests module, with its `temp_paths()`:
```rust
#[test]
fn a_daemon_start_clears_the_turn_settings_a_stopped_one_left() {
    let (_dir, paths) = temp_paths();
    let dir = paths.turn_settings_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("left.json"), r#"{"permissions":{"deny":["Bash(rm*)"]}}"#).unwrap();
    std::fs::write(paths.run_dir().join("daemon.json"), "{}").unwrap();
    clear_turn_settings(&paths);
    assert_eq!(std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0), 0);
    assert!(paths.run_dir().join("daemon.json").exists(), "only the turn settings go");
    // Nothing there is nothing to do.
    clear_turn_settings(&paths);
}
```
In `crates/server/src/harness/run.rs`'s tests module, beside `a_run_with_no_step_within_its_limit_is_stopped_with_its_failure_alone` and with its `events_of_script` shape:
```rust
/// Dropped when the value it holds is.
struct Marker(PathBuf);
impl Drop for Marker {
    fn drop(&mut self) { std::fs::write(&self.0, "dropped").unwrap(); }
}

#[tokio::test]
async fn what_a_run_keeps_outlives_its_program() {
    let dir = tempfile::tempdir().unwrap();
    let exited = dir.path().join("exited");
    let dropped = dir.path().join("dropped");
    // The program takes a while to end after TERM, and says when it does.
    let script = format!(
        "trap 'sleep 0.5; echo x > {}; exit 0' TERM; echo init; while :; do sleep 0.05; done",
        exited.display()
    );
    let cmd = command(Path::new("/bin/sh"), vec!["-c".into(), script], dir.path());
    let child = spawn(cmd, dir.path(), "sh").await.unwrap();
    let shape = RunShape { explain: |_| None, stop_grace: Duration::from_secs(2), stderr: None,
        keep: Some(Box::new(Marker(dropped.clone()))) };
    let mut events = turn_events_shaped(child, String::new(), Lines, "sh", shape);
    let _first = events.next().await;
    drop(events); // the turn is given up on
    let gone = tokio::time::Instant::now() + Duration::from_secs(5);
    while !dropped.exists() && tokio::time::Instant::now() < gone {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(dropped.exists(), "the kept value was never dropped");
    assert!(exited.exists(), "the kept value was dropped before the program ended");
}
```
(`Lines` is the module's parser with no limit. Every other `RunShape` literal of the module's tests, and `events_of_script`'s, gains `keep: None`.)

- [ ] **Step 2: Run them to see them fail.**

- [ ] **Step 3: Implement.**
  - `rewrite_rule`: a rule `Name(spec)` with `Name` one of `Read`, `Edit`, `Write`, `MultiEdit`, `NotebookEdit` is a path rule (Claude Code's guide says a path in `Write(…)` never matches; it is rewritten as the others are, and still matches nothing). `spec` starting `//` or `~/` is unchanged. `/x` and `./x` become `//<copy without its leading />/x`: in the copy's own settings Claude Code anchors `/x` at the project's folder and `./x` at the working folder, both the copy. A bare `x` becomes `//<copy>/x` and, unless it begins `**/`, also `//<copy>/**/x`, since a bare deny pattern matches at any depth below its anchor; the second rule only adds refusals. Every other rule is returned as it is.
  - `gather_deny` as its doc says: each rule first `well_formed`, then rewritten, each rewritten rule checked again against `DENY_RULE_MAX_CHARS` (a path rule grows by its copy's folder; a rule any of whose rewritten forms passes it is left whole and counted once), skipping repeats with a `HashSet`, adding a rule only while the count and the running total of bytes stay within their bounds; a rule left for any reason counts in `rules_left` and names its copy in `partial` (unless that copy is in `unread`).
  - `turn_copies` (host turns with a start copy only, after Task 2's folders; `drive_turn` calls it once, so its own length stays within clippy's bound): the others are the agent's live copies other than its start copy and other than the runtime's META (`readable_meta_repo` over `readable_repos`: `Known(Some(id))` leaves that repository's copy out; `Known(None)` and `Unreadable` leave none out, so an unreadable row costs nothing of the guard); each one's `copy` its canonical folder (one that cannot be made canonical is left out) and `repository` its repository row's path (`store.get_repo`; an error or none is `None`). `copies.deny = gather_deny(..).deny`; for each other copy in the set's order, before the program starts, `append_notice(id, fence, &sentence, NoticeSeverity::Warning, "settings")` with `DENY_RULES_UNREAD` when its name is in `unread` or `DENY_RULES_PARTIAL` when it is in `partial` (`{name}` its copy's name), so the chat shows them as the turn's first parts after the person's message; one `tracing::warn!(agent_id = %id, code = "deny_rules_unreadable", copies = unread.len())` when `unread` is not empty and one `tracing::warn!(agent_id = %id, code = "deny_rules_left", copies = partial.len(), rules = rules_left)` when `partial` is not (no name, no path, no rule); when `deny` is not empty, `TurnSettingsFile::write(&paths.turn_settings_dir(), &deny)`, `copies.settings_file` its path and `copies.keep` the file in an `Arc`. `claude.rs` gives `req.copies.keep` to its `RunShape` as `keep` (agy's and the other `RunShape`s give `None`). `FakeHarness::run_turn` takes `req.copies.keep` (`Option::take`) before it records the request, so the recorded request and every clone of it hold no `keep`, and moves it into the closure of the stream it answers, so the file goes when that stream is dropped, as the real run holds it until the program is reaped (dropping it at the take would remove the file at the turn's start and pin nothing). In `turn_events_shaped`, the reader task owns `child` and `keep` together in a guard whose `Drop` calls `child.start_kill()` (an error for a program already waited on is ignored) and, when a runtime is there (`tokio::runtime::Handle::try_current`), spawns a task that awaits `child.wait()` and then drops `keep`; with no runtime it drops `keep` at once. Every use of `child` in the task goes through the guard. So the settings file is removed after the program has been reaped, whether the turn ended, failed or was given up on, and never while `claude` may still read it. `lifecycle::clear_turn_settings` removes each entry of the folder (`remove_file`, or `remove_dir_all` for a folder there) and is called in `smithagentsd`'s `main` right after `acquire_instance_lock` succeeds. A file that cannot be written ends the turn before the program starts, as a program that could not be started ends it, logged by the agent's id and the error's kind: the program never runs without the rules gathered for it. One `tracing::debug!(agent_id = %id, rules, files_left, rules_left, "deny rules gathered")` per turn; nothing else.

- [ ] **Step 4: Run them to see them pass**, then `cargo test -p smithagents-server --lib -- working_copies lifecycle harness::run` and `cargo test -p smithagents-server --test copy_settings --test session_sets --test deny_rules_log --test claude_harness`.

- [ ] **Step 5: The guides.** In `docs/isolation.md`:
  - **Where.** "The agent's program runs in `worktree/`." becomes: "The agent's program runs in its own repository's copy (`worktree/shop-web/` for an agent of shop-web), and the other copies are beside it, at `../shop-api/` and so on. An agent made before this version runs where it did, in `worktree/`."
  - **What the agent is told.** It is told it starts in its own repository's copy and finds each other one at `../<name>`.
  - The program paragraph is rewritten from R-M1, R-M2 and R-M3: Claude Code, started in the own copy, reads that copy's `CLAUDE.md`, `.claude/settings.json` and `.mcp.json` as it reads a project's, so the copy's settings apply as a project's do, and its auto-memory is the repository's; the registered repository's `.claude/settings.local.json` is copied into the own copy when the copy is made, where git ignores it; each other copy is given to Claude Code as an extra folder, which it reads no settings from, so SmithAgents gathers each other copy's deny rules (from its `.claude/settings.json` and its repository's `.claude/settings.local.json`) and gives them to Claude Code with the turn in a file of their own, which adds them to the own copy's settings, each relative path made absolute to its copy; another copy's rule that names no path (a command, a tool, a web host) applies to the whole turn, in every copy, the agent's own included; META's copy gives none; a file that is a link, past 256 KiB or not JSON gives none, a rule not in a rule's form is left out, and the turn's start says in the chat which repository's rules do not apply. These rules guard against mistakes, not against an agent that sets out to get around them: the agent can change another copy's `.claude/settings.json`, and the next turn gathers what it wrote. Claude Code does not load another copy's `CLAUDE.md` at start, so its brief tells the agent to read a repository's instructions before it changes that repository. (Nothing is said of what Claude Code loads from another copy later, or of the skills, commands and subagents it may find there: no run has shown it.) agy started in the own copy loads that copy's `AGENTS.md` and `GEMINI.md`; it has no way to be given the other folders, so its brief names them (whether its tools reach `../<name>` has not been shown: this is the one sentence a later run of agy changes), and no settings file of a repository changes what it may do. An agent made before this version keeps the behaviour of a program run in `worktree/` (the paragraph as it was, kept for it in one sentence).
- In `docs/plugins.md`'s warning: "An agent with working copies runs in the folder that holds them: …" becomes: an agent with working copies runs in the copy of its own repository, the branch's own checkout for an agent started from a branch, so Claude Code reads the branch's `CLAUDE.md` files, its `.claude/settings.json`, whose hooks run commands, and `.mcp.json`, whose servers it starts, as in a sandbox; agy reads the branch's `AGENTS.md` and `GEMINI.md`; nothing has shown that agy leaves the branch's `.agents/` folder alone.
- Every sentence names no decision, plan or recording, and uses runtime and Workspace as the vocabulary has them.

- [ ] **Step 6: Run the guide tests and `vocabulary`** (`rg -l 'isolation.md|plugins.md' crates --glob '*.rs'` lists the guide tests; `cargo test -p smithagents-server --test vocabulary`); fix any sentence a test quotes.

- [ ] **Step 7: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 8: Commit**

```bash
git add -A crates tools docs/isolation.md docs/plugins.md
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): every other working copy's deny rules reach the agent's program"
```

---

### Task 5: Docker Sandboxes makes the other repositories' clones (adapter, dormant)

The adapter learns to make a sandbox with other repositories when its agent names some. Nothing names any until Task 8.

**Files:**
- Create: `crates/server/src/sandbox/docker_sandboxes/others.rs` (the inside places and the other repositories' words)
- Modify: `crates/server/src/sandbox/mod.rs` (`SandboxedAgent.others`, `OtherRepo`)
- Modify: `crates/server/src/sandbox/docker_sandboxes/state.rs` (`AgentFile.others`, `OtherFile`)
- Modify: `crates/server/src/sandbox/docker_sandboxes/create.rs` (`create_args`, `Making::write_file`, `Making::run`, `make_sandbox`)
- Modify: `crates/server/src/service/sandboxes.rs` (`sandboxed_agent` gives `others: Vec::new()`)
- Modify: `crates/server/tests/bin/fake-sbx`, `tools/test-support/src/fake_sbx.rs` (`FakeSbx::repos_of`)
- Modify: every `AgentFile` literal (`state.rs`, `create.rs`, `crates/server/tests/docker_sandbox.rs` twice, `crates/smithagentsd/tests/daemon_process.rs`)
- Test: `crates/server/tests/docker_sandbox.rs`, `crates/server/src/sandbox/docker_sandboxes/state.rs` (tests module)

**Interfaces:**
- Produces:
  ```rust
  // sandbox/mod.rs
  /// Another repository of a Docker Sandboxes agent's set, as its making is given it:
  /// its copy's name, its registered folder, the unit's branch, and the commit that branch is
  /// at on this computer. `Debug`: none of them.
  #[derive(Clone, PartialEq, Eq)]
  pub struct OtherRepo { pub name: String, pub repository: PathBuf, pub branch: String, pub start: String }
  // SandboxedAgent gains: /// The other repositories of its set, at its making only; empty otherwise.
  pub others: Vec<OtherRepo>,
  // docker_sandboxes/state.rs
  /// One other repository of the sandbox, as the adapter keeps it.
  #[derive(Clone, PartialEq, Serialize, Deserialize)]
  pub struct OtherFile { pub name: String, pub repository: PathBuf, pub branch: String,
      #[serde(default)] pub last_fetch: Option<String>, #[serde(default)] pub moving_to: Option<String>,
      #[serde(default)] pub remade: bool }
  // AgentFile gains: #[serde(default)] pub others: Vec<OtherFile>,   (Debug: its count)
  // docker_sandboxes/others.rs
  /// The sandbox's folder of the other repositories' clones, and the read-only mounts' folder.
  pub const SANDBOX_REPOS: &str = "/home/agent/repos";
  pub const SANDBOX_SOURCES: &str = "/sources";
  #[must_use] pub fn inside_clone(name: &str) -> PathBuf;   // /home/agent/repos/<name>
  #[must_use] pub fn source_of(name: &str) -> PathBuf;      // /sources/<name>
  /// `PATH:/sources/<name>:ro`; `None` when `repository` is not text or holds `:`, or `name`
  /// holds `:` (sbx reads the colon as the mount's separator).
  #[must_use] pub fn extra_mount(repository: &Path, name: &str) -> Option<String>;
  // create.rs
  pub fn create_args(name: &str, folder: &Path, clone: bool, size: SandboxSize, extras: &[String]) -> Vec<String>;
  ```

- [ ] **Step 1: Teach `fake-sbx`** (its header comment says each new file; `FakeSbx::repos_of(name)` in `tools/test-support/src/fake_sbx.rs` gives `sandboxes/N/repos` of the sandbox `name`): a control file `clone-fail` holding a copy's name makes its `clone` print `fatal: refused` and exit 128; `create` keeps the words after the primary folder in `sandboxes/N/extras`, one a line, and for each `PATH:/sources/<name>:ro` records `sources/<name>` holding `PATH`; `exec -w W N -- git …` runs the real git, with `W` mapped: `/home/agent/repos/<name>` to `sandboxes/N/repos/<name>`, `/home/agent` to `sandboxes/N/home`; a `/sources/<name>` argument is replaced by the recorded `PATH`, and a `/home/agent/repos/<name>` argument by its mapped folder. A write under a `/sources` path is refused as `Read-only file system` (exit 1). Its guard line stays within the first five lines.

- [ ] **Step 2: Write the failing tests** in `crates/server/tests/docker_sandbox.rs`. The `T` world gains `T::with_other_repo(&self, name) -> PathBuf` (the existing `T::other_repository(name)`, with `BRANCH` then made at its `main`; gives its folder) and `t.set_agent(&[(name, folder)])` (`t.worktree_agent()` with `others` one `OtherRepo { name, repository: folder, branch: BRANCH, start: <its main> }` each).
```rust
#[test]
fn a_set_s_create_gives_each_other_repository_read_only_at_its_source() {
    let size = SandboxSize { cpus: 4, memory_mib: 8192 };
    let extras = vec![extra_mount(Path::new("/path/to/shop-api"), "shop-api").unwrap()];
    assert_eq!(
        create_args("sa-0a1b2c-0123456789ab", Path::new("/path/to/shop-web"), true, size, &extras),
        words(&["create", "--name", "sa-0a1b2c-0123456789ab", "--cpus", "4", "--memory", "8192m",
                "--skills=off", "--clone", "claude", "/path/to/shop-web",
                "/path/to/shop-api:/sources/shop-api:ro"])
    );
    assert_eq!(create_args("sa-0a1b2c-0123456789ab", Path::new("/path/to/shop-web"), true, size, &[]),
        words(&["create", "--name", "sa-0a1b2c-0123456789ab", "--cpus", "4", "--memory", "8192m",
                "--skills=off", "--clone", "claude", "/path/to/shop-web"]));
    assert_eq!(extra_mount(Path::new("/path/to/a:b"), "a"), None);
    assert_eq!(extra_mount(Path::new("/path/to/ab"), "a:b"), None);
    assert_eq!(inside_clone("shop-api"), Path::new("/home/agent/repos/shop-api"));
    assert_eq!(source_of("shop-api"), Path::new("/sources/shop-api"));
}

#[tokio::test]
async fn a_sandbox_with_other_repositories_clones_each_on_its_branch() {
    let t = T::with_repo();
    let api = t.with_other_repo("shop-api");
    let agent = t.set_agent(&[("shop-api", &api)]);
    make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent).await.unwrap();
    let name = sandbox_name(&t.paths.home, agent.id);
    let clone = t.sbx.repos_of(&name).join("shop-api");
    let api_main = t.git_in(&api, &["rev-parse", "main"]);
    assert_eq!(t.git_in(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]), BRANCH);
    assert_eq!(t.git_in(&clone, &["rev-parse", "HEAD"]), api_main);
    assert_eq!(t.git_in(&clone, &["config", "--local", "user.name"]), "Test User");
    let file = state::read(&t.paths, agent.id).await.unwrap();
    assert_eq!(file.others.len(), 1);
    assert_eq!(file.others[0].name, "shop-api");
    assert_eq!(file.others[0].branch, BRANCH);
    assert_eq!(file.others[0].last_fetch.as_deref(), Some(api_main.as_str()));
    assert!(!file.others[0].remade);
    // The repository on this computer is untouched: no remote, no new ref.
    assert!(!t.git_in(&api, &["config", "--list"]).contains("remote."));
    assert!(t.sbx.running().is_empty());
}

#[tokio::test]
async fn a_repository_with_a_colon_in_its_path_refuses_the_making_and_makes_nothing() {
    let t = T::with_repo();
    let api = t.with_other_repo("shop:api");
    let agent = t.set_agent(&[("shop-api", &api)]);
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent).await.unwrap_err();
    assert_eq!(refused.code, SandboxCode::SetupFailed);
    assert_eq!(refused.sentence, "Docker Sandboxes could not set up this agent: a repository's folder has a colon in its path, which Docker Sandboxes cannot be given.");
    assert!(t.sbx.calls_named("create").is_empty());
    assert!(state::read(&t.paths, agent.id).await.is_none());
}

#[tokio::test]
async fn a_clone_that_fails_undoes_the_whole_sandbox() {
    let t = T::with_repo();
    let api = t.with_other_repo("shop-api");
    let agent = t.set_agent(&[("shop-api", &api)]);
    t.sbx.set("clone-fail", "shop-api");
    let refused = make_sandbox(t.sbx.file(), &t.config, &t.locks, &agent).await;
    assert!(refused.is_err());
    let name = sandbox_name(&t.paths.home, agent.id);
    assert_eq!(t.sbx.calls_named("rm").last().unwrap().args, rm_args(&name));
    assert!(state::read(&t.paths, agent.id).await.is_none());
}
```
In `state.rs`'s tests module:
```rust
#[test]
fn a_file_written_before_others_reads_with_none() {
    let old = r#"{"name":"sa-0a1b2c-0123456789ab","repository":"/path/to/shop-web","branch":"agent/x","last_fetch":"abc"}"#;
    let file: AgentFile = serde_json::from_str(old).unwrap();
    assert!(file.others.is_empty());
    assert_eq!(file.last_fetch.as_deref(), Some("abc"));
}

#[test]
fn a_file_with_others_prints_their_count_only() {
    let file = AgentFile {
        others: vec![OtherFile { name: "shop-api".into(), repository: "/path/to/shop-api".into(),
            branch: "agent/x".into(), last_fetch: None, moving_to: None, remade: false }],
        ..serde_json::from_str(r#"{"name":"sa-0a1b2c-0123456789ab"}"#).unwrap()
    };
    let printed = format!("{file:?}");
    assert!(!printed.contains("shop-api") && !printed.contains("/path/to"), "{printed}");
    assert!(printed.contains("others: 1"), "{printed}");
}
```

- [ ] **Step 3: Run them to see them fail.**

- [ ] **Step 4: Implement.** `create_args` appends `extras` after the folder. `make_sandbox`: every other's `extra_mount` is made first (a `None` refuses with the Texts line, nothing made); `write_file` writes `others` (each `last_fetch: Some(start)`); `Making::run` gives `create` the extras and, after the primary's `branch_in_clone`, for each other in order: `clone` of `source_of(name)` into `inside_clone(name)` (run with `-w /home/agent`, through `git_args`, so hooks stay off), then in the clone the person's identity and `switch -c <branch> <start>`; any failure is that step's line, and `finish` undoes the sandbox as today. The primary's steps and lock do not change; the clones take no lock (the sources are read-only).

- [ ] **Step 5: Run them to see them pass**, then `cargo test -p smithagents-server --test docker_sandbox --test sandboxed_agents`.

- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 7: Commit**

```bash
git add -A crates tools
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): Docker Sandboxes can clone a set's other repositories inside a sandbox"
```

---

### Task 6: Each other clone is kept and brought back after every turn (adapter, dormant)

**Files:**
- Modify: `crates/server/src/sandbox/docker_sandboxes/others.rs` (lost clone, bring-back of one other)
- Modify: `crates/server/src/sandbox/docker_sandboxes/mod.rs` (`before_turn`)
- Modify: `crates/server/src/sandbox/docker_sandboxes/back.rs` (`after_steps`; the move's state per repository)
- Modify: `crates/server/src/sandbox/docker_sandboxes/runner.rs` (`SbxOut::ToFile`)
- Modify: `crates/server/src/sandbox/docker_sandboxes/env.rs` (`SbxConfig.bundle_max`, and every `SbxConfig` literal)
- Modify: `crates/server/src/git/sandbox.rs` (`HostGit::verify_bundle`, `HostGit::fetch_bundle`)
- Modify: `crates/server/tests/bin/fake-sbx` (`bundle create -` to stdout)
- Test: `crates/server/tests/docker_sandbox.rs`

**Interfaces:**
- Consumes: Task 5's `OtherFile`, `inside_clone`, `source_of`.
- Produces:
  ```rust
  // runner.rs — SbxOut gains:
  /// Writes it to `path` (made new, 0600), at most `max` bytes; one byte more is `TooLarge`.
  ToFile { path: PathBuf, max: u64 },
  // others.rs
  /// The most bytes of one repository's bundle.
  pub const BUNDLE_MAX: u64 = 2 * 1024 * 1024 * 1024;
  // SbxConfig gains: /// The most bytes of one repository's bundle: `BUNDLE_MAX` in production.
  pub bundle_max: u64,
  /// Before a turn, in the running sandbox: each other clone that git does not find at its
  /// place is cloned again from its source and switched to its branch at the commit this
  /// computer holds for it: the commit of `refs/sandboxes/<sandbox name>/<branch>` when that ref
  /// holds commits the branch lacks (neither the branch's tip nor an ancestor of it), else the
  /// branch's tip, resolved on this computer (`HostGit::ref_commit`) and given inside as
  /// an id (`switch -c <branch> <id>`): the clone of a path copies every object of its source,
  /// so the commit is there though no ref inside names it; its `remade` is set and the file saved. A step that fails refuses the turn as a start
  /// that failed does.
  pub async fn keep_clones(file: &Path, config: &SbxConfig, state: &mut AgentFile, id: AgentId) -> Result<(), SandboxRefusal>;
  /// After a turn: each other repository brought back in order, its bundle made without
  /// this computer's lock and verified, fetched and moved under its own repository's lock; the sentences to say (Texts, P13 and P14), each `remade` cleared.
  pub async fn bring_back_others(file: &Path, config: &SbxConfig, locks: &RepoLocks, paths: &Paths, id: AgentId, state: &mut AgentFile) -> Vec<String>;
  // git/sandbox.rs
  /// `git bundle verify <bundle>` in the repository. # Errors  As the other `HostGit` calls.
  pub async fn verify_bundle(&self, bundle: &Path) -> Result<bool, GitError>;
  /// Fetches `refs/heads/<branch>` of `bundle` into `refname`; the commit it put there.
  /// # Errors  As the other `HostGit` calls.
  pub async fn fetch_bundle(&self, bundle: &Path, branch: &str, refname: &str) -> Result<Option<String>, GitError>;
  ```
  The move of another repository's branch is today's `Way::move_to`, its `last_fetch` and `moving_to` read and written in that repository's `OtherFile` (the function takes the two fields, not the whole file).

- [ ] **Step 1: Teach `fake-sbx`** that `exec … git bundle create - <range>` writes git's bundle to its own stdout, byte for byte (the mapped clone as the folder), and that a file `bundle-fail` in its control folder holding a copy's name makes that clone's `bundle create` print `fatal: refused` and exit 1.

- [ ] **Step 2: Write the failing tests** in `crates/server/tests/docker_sandbox.rs`. They share a world this task adds beside `Made`: `T::with_made_set(&["shop-api"])` (or `&["shop-api", "shop-meta"]`) makes each named repository with Task 5's `T::with_other_repo`, then `make_sandbox` with `others` naming them, and gives a `MadeSet` that derefs to `Made`, mutably too (`Made` already derefs to `T` both ways, so a test may set `t.config`'s fields after the making), and adds `git_at(name, args)` (git in that repository on this computer), `commit_inside_other(name, message)` (an empty commit in the clone at `/home/agent/repos/<name>` through the stand-in's `exec`, giving its id), `other_clone_dir(name)`, `after(&self) -> AfterSteps` (`after_steps` with `self.ended()`), `before(&self) -> Result<(), SandboxRefusal>` (the adapter's `before_turn`) and `other_state(name) -> OtherFile`.
```rust
#[tokio::test]
async fn another_repository_s_commit_is_brought_to_this_computer_s_branch() {
    let t = T::with_made_set(&["shop-api"]).await;
    let made = t.commit_inside_other("shop-api", "one");
    let steps = t.after().await;
    assert_eq!(t.git_at("shop-api", &["rev-parse", BRANCH]), made);
    let name = t.state().await.name;
    assert_eq!(t.git_at("shop-api", &["rev-parse", &format!("refs/sandboxes/{name}/{BRANCH}")]), made);
    assert_eq!(t.other_state("shop-api").await.last_fetch.as_deref(), Some(made.as_str()));
    assert!(!steps.said.unwrap_or_default().contains("shop-api"));
}

#[tokio::test]
async fn another_repository_s_branch_checked_out_here_keeps_its_commits_waiting() {
    let t = T::with_made_set(&["shop-api"]).await;
    let before = t.git_at("shop-api", &["rev-parse", BRANCH]);
    let linked = t.dir().join("repos/linked-api");
    t.git_at("shop-api", &["worktree", "add", &linked.to_string_lossy(), BRANCH]);
    let made = t.commit_inside_other("shop-api", "one");
    let steps = t.after().await;
    let name = t.state().await.name;
    assert_eq!(t.git_at("shop-api", &["rev-parse", BRANCH]), before);
    assert_eq!(t.git_at("shop-api", &["rev-parse", &format!("refs/sandboxes/{name}/{BRANCH}")]), made);
    assert!(steps.said.unwrap_or_default().contains(&format!(
        "This computer's {BRANCH} in shop-api has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/{name}/{BRANCH} there."
    )));
}

#[tokio::test]
async fn one_repository_s_failed_bring_back_does_not_stop_the_others() {
    let t = T::with_made_set(&["shop-api", "shop-meta"]).await;
    t.sbx.set("bundle-fail", "shop-api");
    let api_before = t.git_at("shop-api", &["rev-parse", BRANCH]);
    t.commit_inside_other("shop-api", "api");
    let meta_made = t.commit_inside_other("shop-meta", "meta");
    let steps = t.after().await;
    assert_eq!(t.git_at("shop-api", &["rev-parse", BRANCH]), api_before);
    assert_eq!(t.git_at("shop-meta", &["rev-parse", BRANCH]), meta_made);
    let said = steps.said.unwrap_or_default();
    assert!(said.contains(&format!(
        "The sandbox's commits on {BRANCH} in shop-api could not be copied to this computer: "
    )), "{said}");
    assert!(!said.contains("shop-meta"), "{said}");
    // The primary's bring-back ran as it always does.
    assert!(t.state().await.last_fetch.is_some());
}

#[tokio::test]
async fn nothing_new_in_another_clone_makes_no_bundle() {
    let t = T::with_made_set(&["shop-api"]).await;
    let steps = t.after().await;
    assert!(!t.sbx.calls_named("exec").iter().any(|call| format!("{call:?}").contains("bundle")));
    assert_eq!(steps.said, None);
}

#[tokio::test]
async fn a_lost_clone_is_made_again_from_its_waiting_commits() {
    let t = T::with_made_set(&["shop-api"]).await;
    let linked = t.dir().join("repos/linked-api");
    t.git_at("shop-api", &["worktree", "add", &linked.to_string_lossy(), BRANCH]);
    let waiting = t.commit_inside_other("shop-api", "one");
    t.after().await; // leaves it under refs/sandboxes/<sandbox name>/<branch>
    std::fs::remove_dir_all(t.other_clone_dir("shop-api")).unwrap();

    t.before().await.unwrap();

    assert!(t.other_state("shop-api").await.remade);
    let head = std::process::Command::new("git")
        .arg("-C").arg(t.other_clone_dir("shop-api")).args(["rev-parse", "HEAD"])
        .env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output().unwrap();
    assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), waiting);
    let said = t.after().await.said.unwrap_or_default();
    assert_eq!(said.matches("The sandbox's copy of shop-api was lost and made again from this computer; what it held after the last turn is gone.").count(), 1, "{said}");
    assert!(!t.other_state("shop-api").await.remade);
}

#[tokio::test]
async fn a_lost_clone_with_nothing_waiting_is_made_again_on_its_branch() {
    let t = T::with_made_set(&["shop-api"]).await;
    let made = t.commit_inside_other("shop-api", "one");
    t.after().await; // brought back: the branch here is `made`, nothing waits
    std::fs::remove_dir_all(t.other_clone_dir("shop-api")).unwrap();
    t.before().await.unwrap();
    let head = t.git_inside_other("shop-api", &["rev-parse", "HEAD"]);
    let branch = t.git_inside_other("shop-api", &["branch", "--show-current"]);
    assert_eq!((head.as_str(), branch.as_str()), (made.as_str(), BRANCH));
}

#[tokio::test]
async fn a_bundle_past_its_bound_is_not_fetched() {
    let mut t = T::with_made_set(&["shop-api"]).await;
    t.config.bundle_max = 16; // any bundle is larger
    let before = t.git_at("shop-api", &["rev-parse", BRANCH]);
    t.commit_inside_other("shop-api", "one");
    let said = t.after().await.said.unwrap_or_default();
    assert!(said.contains("could not be copied to this computer: the sandbox's commits were too large to bring back."), "{said}");
    assert_eq!(t.git_at("shop-api", &["rev-parse", BRANCH]), before);
    let name = t.state().await.name;
    assert!(t.git_at("shop-api", &["for-each-ref", &format!("refs/sandboxes/{name}/")]).is_empty());
    assert_eq!(std::fs::read_dir(t.paths.sandboxes_dir()).unwrap()
        .filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "bundle")).count(), 0);
}
```
(`git_inside_other(name, args)` runs git in that clone through the stand-in's `exec`, as `git_inside` does for the primary; `FakeSbx::set`, `calls_named`, `dir` and Task 5's `repos_of` are the stand-in's helpers in `tools/test-support/src/fake_sbx.rs`.)

- [ ] **Step 3: Run them to see them fail.**

- [ ] **Step 4: Implement.** `before_turn` calls `keep_clones` after the sandbox has started and before the secrets are given. `after_steps` calls `bring_back_others` after the primary's bring-back, on every path that brings the primary back (never while the daemon stops: the next turn or the close does it), and appends its sentences to `said` with a space. One other's bring-back: under `locks.lock_within(&repository, config.repo_wait)` (busy: `not copied` with today's `BUSY` line); `HostGit::open` guarded with the alternates refusal as `Way::open` does; `rev-parse <branch>` inside (`git_args` with `-w inside_clone(name)`); equal to `last_fetch` is nothing to do; else `bundle create - <last_fetch>..<branch>` with `SbxOut::ToFile` to `<sandboxes_dir>/<agent id>.bundle` (bounded by `config.bundle_max`; every `SbxConfig` literal gains `bundle_max: BUNDLE_MAX`), `verify_bundle`, `fetch_bundle` into `refs/sandboxes/<sandbox name>/<branch>`, the bundle file removed however this ends, then today's move under that repository's state. `last_fetch: None` is today's `CannotTell` with the P13 sentence.

- [ ] **Step 5: Run them to see them pass**, then `cargo test -p smithagents-server --test docker_sandbox`.

- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 7: Commit**

```bash
git add -A crates tools
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): Docker Sandboxes keeps each other clone and brings its commits back after every turn"
```

---

### Task 7: The close asks and clears every repository of a sandbox (adapter, dormant)

**Files:**
- Modify: `crates/server/src/sandbox/docker_sandboxes/close.rs` (`undelivered`, its `ask`)
- Modify: `crates/server/src/sandbox/docker_sandboxes/create.rs` (`remove_sandbox`, `delete_fetched_refs`)
- Modify: `crates/server/tests/bin/fake-sbx` (a control file `hang-in` holding a copy's name makes an `exec` in that clone sleep 60 s, its pid recorded as the `hang` controls are)
- Test: `crates/server/tests/docker_sandbox.rs`

**Interfaces:**
- Consumes: Task 6's `bring_back_others`.
- Produces: no new name; `undelivered` and `remove_sandbox` read `state.others`.

- [ ] **Step 1: Write the failing tests:**
```rust
#[tokio::test]
async fn a_close_s_question_finds_work_held_in_another_repository() {
    let t = T::with_made_set(&["shop-api"]).await;
    assert_eq!(t.ask().await, Undelivered::Nothing);
    // The answer for uncommitted work in the primary's clone...
    std::fs::write(t.clone_dir().join("held.txt"), "x").unwrap();
    let primary = t.ask().await;
    assert!(matches!(primary, Undelivered::Held(_)));
    std::fs::remove_file(t.clone_dir().join("held.txt")).unwrap();
    // ...is the answer for uncommitted work in another repository's clone.
    std::fs::write(t.other_clone_dir("shop-api").join("held.txt"), "x").unwrap();
    assert_eq!(t.ask().await, primary);
}

#[tokio::test]
async fn the_question_stays_within_its_one_deadline_with_other_repositories() {
    let mut t = T::with_made_set(&["shop-api"]).await;
    t.config.undelivered_for = Duration::from_millis(800);
    t.sbx.set("hang-in", "shop-api"); // an exec in that clone sleeps 60 s
    let started = Instant::now();
    let answer = t.ask().await;
    assert_eq!(answer, Undelivered::Held(CANNOT_ASK.to_owned()));
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert!(t.sbx.running().is_empty(), "the sandbox the question started still runs");
}

#[tokio::test]
async fn removing_the_sandbox_clears_the_fetched_refs_in_every_repository() {
    let t = T::with_made_set(&["shop-api"]).await;
    let name = t.state().await.name;
    let waiting = format!("refs/sandboxes/{name}/{BRANCH}");
    t.git(&["update-ref", &waiting, "main"]);
    t.git_at("shop-api", &["update-ref", &waiting, "main"]);
    t.sbx.set("rm-exit", "1");
    assert!(remove_sandbox(t.sbx.file(), &t.config, &t.locks, t.agent.id).await.is_err());
    assert!(!t.git_at("shop-api", &["for-each-ref", "refs/sandboxes/"]).is_empty(), "a refused rm took the refs");
    t.sbx.set("rm-exit", "");
    remove_sandbox(t.sbx.file(), &t.config, &t.locks, t.agent.id).await.unwrap();
    assert!(t.git(&["for-each-ref", "refs/sandboxes/"]).is_empty());
    assert!(t.git_at("shop-api", &["for-each-ref", "refs/sandboxes/"]).is_empty());
    assert!(state::read(&t.paths, t.agent.id).await.is_none());
}
```

- [ ] **Step 2: Run them to see them fail.**

- [ ] **Step 3: Implement.** `ask` brings the others back after the primary (`bring_back_others`, its sentences not said) and asks inside each clone as it asks the primary (`git status --porcelain`, `git rev-parse HEAD` against that repository's branch on this computer), primary first; the first repository that holds work decides the answer, with today's answers; every step has what is left of the one deadline. `remove_sandbox`, once `rm` answered 0, runs `delete_fetched_refs` for the primary and then for each of `state.others`' repositories, each under its own lock, before the file goes.

- [ ] **Step 4: Run them to see them pass.**

- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit**

```bash
git add -A crates tools
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): a Docker Sandboxes close asks and clears every repository of its sandbox"
```

---

### Task 8: A Docker Sandboxes worktree agent gets the whole set

The service wiring: Docker Sandboxes agents of an intent and of a chat now get a set; Tasks 5 to 7 come alive.

**Files:**
- Create: `crates/server/src/service/sandbox_sets.rs` (`impl AgentService`)
- Modify: `crates/server/src/working_copies/mod.rs` (`gets_set`)
- Modify: `crates/server/src/working_copies/refusal.rs` (`sandbox_over_host_copies`)
- Modify: `crates/server/src/service/sets.rs` (`plan_session_set` split out of `create_session_set_agent`; `reserve_set_agent`, `check_set_repos`, `Held` made `pub(super)`)
- Modify: `crates/server/src/service/agents.rs` (`create_agent_at`)
- Modify: `crates/server/src/intents/execution.rs` (`launch_agent`'s place, `plan_and_compose`, `create_intent_agent`)
- Modify: `crates/server/src/service/sandboxes.rs` (`prepare_sandbox` takes `others`)
- Modify: `crates/server/src/store/working_copies.rs` (`NewCopy.path: Option<PathBuf>`)
- Modify: `crates/server/src/brief.rs` (`Place::SandboxSet`, `sandbox_set_append`, `sandbox_session_append`)
- Test: `crates/server/tests/docker_sandbox.rs` (its `Dx` world), `crates/server/tests/brief.rs`, `crates/server/src/working_copies/mod.rs` (tests module)

**Interfaces:**
- Consumes: `OtherRepo` (Task 5); `plan_intent_set`'s parts (`intent_set_members`, `copy_names`, `stored_names`, `unit_branch_of`); `make_sandboxed_agent`'s checks (`check_sandbox_of`, `prepare_sandbox`, `left_to_the_sweep`, `HostGit`).
- Produces:
  ```rust
  // working_copies/mod.rs — gets_set: also `Some(SandboxKind::DockerSandboxes)` in a worktree.
  // refusal.rs
  /// A Docker Sandboxes start on a unit whose copies on this computer hold its branches:
  /// `branch_exists`, the design's sentence.
  #[must_use] pub fn sandbox_over_host_copies() -> SetRefusal;
  /// A Docker Sandboxes start whose set holds a copy named with `:`: `repository_unusable`,
  /// the Texts sentence naming it (made safe as every name in a sentence is).
  #[must_use] pub fn sandbox_copy_name_refused(name: &str) -> SetRefusal;
  // brief.rs
  /// The closing sentence of a sandboxed agent with a set.
  pub const SANDBOX_SET_COMMIT: &str = "In each repository you change, commit your work on its branch. Do not push and do not open a pull request: the owner does that from their computer.";
  // Place gains:
  /// A Docker Sandboxes copy of the primary at `repository` in the sandbox, with the set's
  /// other copies cloned beside it at /home/agent/repos/<name>.
  SandboxSet { repository: String, set: SetBrief },
  #[must_use] pub fn sandbox_session_append(repository: &str, set: &SetBrief) -> String;
  // sets.rs
  pub(super) async fn plan_session_set(&self, repo: Repo, commit: Option<String>) -> Result<SetPlan, ServiceError>;
  // sandbox_sets.rs
  /// The set of a Docker Sandboxes start of `intent`: as `plan_intent_set`, but nothing of
  /// this computer is a copy's place: a live row whose folder is here refuses
  /// (`sandbox_over_host_copies`); any other live row is made again (`Remake`); each member is
  /// `Cut::OnBranch` when this computer has the unit's branch, else `Cut::FromStart`.
  /// # Errors  As `plan_intent_set`, and that refusal.
  pub(crate) async fn plan_sandbox_intent_set(&self, intent: &Intent, primary: &Repo, base: Option<&str>) -> Result<SetPlan, ServiceError>;
  /// Makes a Docker Sandboxes agent with `plan`'s set: the name held; each member's branch
  /// made on this computer at its start (`HostGit`, one repository's lock at a time) or read
  /// where it is; the agent's empty folder; the sandbox prepared with the others; then the
  /// agent, its session and one row per member with no path and no entry, each made-again
  /// row marked removed, in one transaction. A failure takes back the sandbox, the branches
  /// it made while they still point where they were made, and the folder.
  /// # Errors  The sandbox's refusals, a set's refusals, the store's.
  pub(crate) async fn make_sandbox_set_agent(&self, plan: SetPlan, opts: CreateAgentOptions) -> Result<Agent, ServiceError>;
  ```

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/docker_sandbox.rs`, over its `Dx` world (the real Docker Sandboxes adapter over `fake-sbx`, a real `AgentService`). This task gives `Dx` what it needs: `Dx::with_repos(&["shop-api", "shop-meta"])` (more repositories with source control, `shop-meta` set as META), `dx.repo_named(name)`, `dx.git_at(name, args)`, `dx.root()` (the world's temporary folder), an `intents: IntentService` built as `common::sets::SetFx` builds its own, `dx.docker_default()` (saves agent defaults whose sandbox default is Docker Sandboxes, as `sandboxed_agents.rs`'s `default_sandbox` saves them), and `dx.intent_of(primary, more)` (an intent made as `intent_sets.rs` makes one).
```rust
#[tokio::test]
async fn a_docker_sandboxes_chat_agent_gets_a_copy_of_every_repository_in_its_sandbox() {
    let dx = Dx::with_repos(&["shop-api", "shop-meta"]).await;
    let agent = dx.create_worktree_agent().await.unwrap();
    assert!(agent.has_set);
    let names: Vec<_> = agent.working_copies.iter().map(|c| c.name.as_str()).collect();
    let primary = repo_folder_name(&dx.repo.path);
    assert_eq!(names, [primary.as_str(), "shop-api", "shop-meta"]);
    let unit = UnitKey::Session(agent.work_session_id.unwrap());
    for row in dx.store.live_copies(unit).await.unwrap() {
        assert_eq!((row.path, row.git_entry), (None, None));
    }
    assert_eq!(agent.worktree_path, dx.paths.sandbox_agent_dir(agent.id));
    assert_eq!(dx.store.agent_start_copy(agent.id).await.unwrap(), None);
    let branch = agent.branch.clone().unwrap();
    for name in ["shop-api", "shop-meta"] {
        assert_eq!(dx.git_at(name, &["branch", "--list", &branch]).trim_start_matches(['*', ' ']), branch);
        assert!(dx.sbx.dir().join("sandboxes").read_dir().unwrap()
            .any(|n| n.unwrap().path().join("repos").join(name).is_dir()), "{name}");
    }
    let append = dx.store.agent_system_prompt_append(agent.id).await.unwrap().unwrap();
    assert!(append.starts_with("You work in "), "{append}");
    assert!(append.contains(&format!("shop-api at /home/agent/repos/shop-api (branch {branch}, from main)")), "{append}");
}

#[tokio::test]
async fn a_docker_sandboxes_intent_start_gets_its_set_and_its_brief() {
    let dx = Dx::with_repos(&["shop-api", "shop-meta"]).await;
    dx.docker_default().await;
    let intent = dx.intent_of(&dx.repo, &[dx.repo_named("shop-api")]).await;
    let agent = dx.start(intent.id).await;
    let rows = dx.store.live_copies(UnitKey::Intent(intent.id)).await.unwrap();
    let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
    let primary = repo_folder_name(&dx.repo.path);
    assert_eq!(names, [primary.as_str(), "shop-api", "shop-meta"]);
    assert!(rows.iter().all(|r| r.path.is_none() && r.branch.as_deref() == agent.branch.as_deref()));
    let append = dx.store.agent_system_prompt_append(agent.id).await.unwrap().unwrap();
    assert!(append.starts_with("You work in ") && append.contains("a copy of this intent's own repository made for you"), "{append}");
}

#[tokio::test]
async fn a_docker_sandboxes_start_on_a_unit_with_copies_here_is_refused() {
    let dx = Dx::with_repos(&["shop-api"]).await;
    let intent = dx.intent_of(&dx.repo, &[dx.repo_named("shop-api")]).await;
    let first = dx.start(intent.id).await; // a worktree agent: its copies are on this computer
    dx.svc.close_agent(first.id).await.unwrap();
    dx.docker_default().await;
    let creates_before = dx.sbx.calls_named("create").len();

    let refused = dx.intents.start(intent.id).await.unwrap_err();

    assert_eq!(refused.code(), "branch_exists");
    assert_eq!(refused.to_string(), "This intent has working copies on this computer that hold its branches, so a sandbox's commits could not be put on them. Start it without Docker Sandboxes, or make a new intent.");
    assert_eq!(dx.sbx.calls_named("create").len(), creates_before);
}

#[tokio::test]
async fn a_docker_sandboxes_set_with_a_colon_in_a_copy_s_name_is_refused_by_name() {
    let dx = Dx::with_repos(&["shop:api"]).await;
    let refused = dx.create_worktree_agent().await.unwrap_err();
    let ServiceError::Set(refusal) = refused else { panic!("not a set's refusal: {refused:?}") };
    assert_eq!(refusal.code.code(), "repository_unusable");
    assert_eq!(refusal.sentence, "shop:api cannot be worked on in Docker Sandboxes: its working copy's name has a colon, which Docker Sandboxes cannot be given.");
    assert!(dx.sbx.calls_named("create").is_empty());
    assert!(dx.store.list_agents(true).await.unwrap().is_empty());
    assert_eq!(dx.git_at("shop:api", &["branch", "--list", "agent/*"]), "");
}

#[tokio::test]
async fn a_failed_sandbox_making_takes_back_every_branch_it_made() {
    let dx = Dx::with_repos(&["shop-api", "shop-meta"]).await;
    dx.sbx.set("create-exit", "1");
    let refused = dx.create_worktree_agent().await;
    assert!(refused.is_err());
    assert!(dx.store.list_agents(true).await.unwrap().is_empty());
    for name in ["shop-api", "shop-meta"] {
        assert_eq!(dx.git_at(name, &["branch", "--list", "agent/*"]), "", "{name}");
    }
    assert_eq!(dx.git(&["branch", "--list", "agent/*"]), "");
}

#[tokio::test]
async fn a_later_worktree_start_makes_the_set_again_on_this_computer() {
    let dx = Dx::with_repos(&["shop-api"]).await;
    dx.docker_default().await;
    let intent = dx.intent_of(&dx.repo, &[dx.repo_named("shop-api")]).await;
    let boxed = dx.start(intent.id).await;
    dx.svc.close_agent(boxed.id).await.unwrap();
    dx.no_default().await;

    let here = dx.start(intent.id).await;

    let rows = dx.store.live_copies(UnitKey::Intent(intent.id)).await.unwrap();
    assert!(rows.iter().all(|r| r.path.is_some()));
    assert!(here.worktree_path.join("shop-api").join(".git").exists());
    assert_eq!(here.branch, boxed.branch);
}

#[tokio::test]
async fn a_start_while_the_sandbox_agent_is_open_is_refused_and_its_rows_stay_live() {
    let dx = Dx::with_repos(&["shop-api"]).await;
    dx.docker_default().await;
    let intent = dx.intent_of(&dx.repo, &[dx.repo_named("shop-api")]).await;
    let boxed = dx.start(intent.id).await;
    dx.no_default().await;

    let refused = dx.intents.start(intent.id).await.unwrap_err();

    assert!(refused.to_string().contains("is already attached to this intent; close it to start again"), "{refused}");
    let rows = dx.store.live_copies(UnitKey::Intent(intent.id)).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.path.is_none()));
    assert_eq!(dx.git_at("shop-api", &["worktree", "list", "--porcelain"]).matches("worktree ").count(), 1);
    assert!(dx.store.get_agent(boxed.id).await.unwrap().is_some());
}
```
(`dx.start(id)` and `dx.no_default()` are helpers this task adds beside `docker_default`: the first as `SetFx::start` starts an intent and gives its agent; the second saves agent defaults with no sandbox default. The intent-start refusals are the `IntentError` the service answers; `code()` reads its wire code, as the API maps it.)
In `crates/server/tests/brief.rs` (over its `three()` set):
```rust
const OTHERS: &str = "shop-api at /home/agent/repos/shop-api (branch intent/fix-login, from main), shop-meta at /home/agent/repos/shop-meta (branch intent/fix-login, from main)";

#[test]
fn a_docker_sandboxes_intent_agent_is_told_of_each_clone() {
    let b = compose(&fixture(), &[], Place::SandboxSet { repository: "/path/to/shop-web".into(), set: three() }, &[]);
    assert_eq!(b.system_append, format!("You work in /path/to/shop-web (in its sandbox), a copy of this intent's own repository made for you. The sandbox also holds a copy of each other repository of this intent: {OTHERS}. Each is on a branch of its own, copied back to the owner's computer after each turn. `shop-meta` is this runtime's META repository: it holds intents and feedback. Change it only when the intent asks you to. Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. Satisfy every acceptance criterion in the intent you are given. {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}"));
    assert_eq!(SANDBOX_SET_COMMIT, "In each repository you change, commit your work on its branch. Do not push and do not open a pull request: the owner does that from their computer.");
    assert!(!b.system_append.contains("on the current branch"));
}

#[test]
fn a_docker_sandboxes_set_with_no_meta_has_one_space_where_its_sentence_was() {
    let set = SetBrief { meta: None, ..three() };
    let place = || Place::SandboxSet { repository: "/path/to/shop-web".into(), set: set.clone() };
    let intent = compose(&fixture(), &[], place(), &[]).system_append;
    assert!(intent.contains("copied back to the owner's computer after each turn. Each repository may have"), "{intent}");
    let chat = sandbox_session_append("/path/to/shop-web", &set);
    assert!(chat.contains("copied back to the owner's computer after each turn. Each repository may have"), "{chat}");
    for append in [intent, chat] {
        assert!(!append.contains("  ") && !append.contains("turn.Each"), "{append}");
    }
}

#[test]
fn a_docker_sandboxes_set_s_brief_is_a_sandbox_s() {
    let place = || Place::SandboxSet { repository: "/path/to/shop-web".into(), set: three() };
    // Depends on: the sandbox's sentence, never the set's fetch and rebase.
    let b = compose(&fixture(), &deps(), place(), &[]);
    assert!(b.first_message.contains(DEPENDENCIES_IN_SANDBOX), "{}", b.first_message);
    assert!(!b.first_message.contains("fetch it and rebase"), "{}", b.first_message);
    // An idea intent's: the section and nothing after it, as in a sandbox's own copy.
    let idea_b = compose(&idea_intent("ideas/alpha", idea(false, false, false)), &deps(), place(), &[]);
    assert!(!idea_b.first_message.contains(DEPENDENCIES_IN_SANDBOX));
    // Evidence and the Idea package name the folder from the primary's clone, the agent's folder.
    let mut i = fixture();
    i.origin = Some(origin("docs/issues/2026-11-26-fix-login").into());
    let b = compose(&i, &[], place(), &[]);
    assert!(b.first_message.contains(&evidence("docs/issues/2026-11-26-fix-login")), "{}", b.first_message);
    let b = compose(&idea_intent("docs/issues/2026-11-26-fix-login", idea(true, false, false)), &[], place(), &[]);
    let package = idea_instructions("docs/issues/2026-11-26-fix-login", &idea(true, false, false));
    assert!(b.first_message.contains(&package), "{}", b.first_message);
    // An agent with a set is told of no repository left out by the intent.
    assert_eq!(compose(&fixture(), &[], place(), &["shop-docs".into()]).system_append,
               compose(&fixture(), &[], place(), &[]).system_append);
}

#[test]
fn a_docker_sandboxes_idea_agent_is_told_of_each_clone() {
    let b = compose(&idea_intent("docs/issues/2026-11-26-fix-login", idea(true, false, false)), &[],
        Place::SandboxSet { repository: "/path/to/shop-web".into(), set: three() }, &[]);
    assert_eq!(b.system_append, format!("You work in /path/to/shop-web (in its sandbox), a copy of this intent's own repository made for you, which holds the issue folder. The sandbox also holds a copy of each other repository of this intent: {OTHERS}. Each is on a branch of its own, copied back to the owner's computer after each turn. Prepare the idea package the intent describes and nothing else: do not implement the idea, do not push, and do not open a pull request. Commit your work inside the issue folder and stop. {SANDBOX_REFUSALS}"));
}

#[test]
fn a_docker_sandboxes_chat_agent_is_told_of_each_clone() {
    assert_eq!(sandbox_session_append("/path/to/shop-web", &SetBrief { left_out: 8, ..three() }), format!("You work in /path/to/shop-web (in its sandbox), a copy of your own repository made for you. The sandbox also holds a copy of each other repository with source control on this runtime: {OTHERS}. Each is on a branch of its own, copied back to the owner's computer after each turn. `shop-meta` is this runtime's META repository: it holds intents and feedback. Change it only when the person asks you to. Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. 8 other repositories of this runtime have no working copy here: a folder holds at most 32. {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}"));
    assert!(sandbox_session_append("/path/to/shop-web", &three()).ends_with(&format!("Run git inside a repository's folder. {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}")));
}
```
In `crates/server/src/working_copies/mod.rs`'s tests module, replacing `only_a_worktree_with_no_sandbox_and_source_control_gets_a_set` (which asserts that a Docker Sandboxes worktree start gets none):
```rust
#[test]
fn a_docker_sandboxes_worktree_start_gets_a_set() {
    assert!(gets_set(true, Isolation::Worktree, None));
    assert!(gets_set(true, Isolation::Worktree, Some(SandboxKind::DockerSandboxes)));
    assert!(!gets_set(true, Isolation::Worktree, Some(SandboxKind::StrandsBox)));
    assert!(!gets_set(true, Isolation::Container, None));
    assert!(!gets_set(true, Isolation::Folder, Some(SandboxKind::DockerSandboxes)));
    assert!(!gets_set(false, Isolation::Worktree, Some(SandboxKind::DockerSandboxes)));
}
```
(Task 11 turns its Strands Box line, in this same test, to `assert!(gets_set(true, Isolation::Worktree, Some(SandboxKind::StrandsBox)))`.)

- [ ] **Step 2: Run them to see them fail.**

- [ ] **Step 3: Implement.**
  - `create_agent_at`: once the sandbox is checked, a Docker Sandboxes agent whose repository and options pass `works_in_a_session_set` goes to `plan_session_set` then `make_sandbox_set_agent`; any other sandboxed agent as today.
  - `launch_agent`: the place of a Docker Sandboxes start with a set is `Place::SandboxSet`; `plan_and_compose` plans it with `plan_sandbox_intent_set`; `create_intent_agent` sends a plan with a Docker Sandboxes sandbox to `make_sandbox_set_agent`.
  - `plan_session_set`'s and `plan_sandbox_intent_set`'s callers for Docker Sandboxes, before anything is made: a member whose copy name holds `:` refuses with `sandbox_copy_name_refused(name)` (copies on this computer keep today's naming rule).
  - `brief.rs`: `Place::SandboxSet` in `compose`'s matches: its Depends-on is `DEPENDENCIES_IN_SANDBOX` (an idea intent's: the section alone), as `SandboxCopy`'s; `evidence` and `idea_section` name the folder from the primary's clone, as `SandboxCopy`'s; `left_out_sentence` gives nothing, as for `Set`; the appends as the Texts rows, `{meta_sentence}` today's with its leading space or nothing.
  - `make_sandbox_set_agent` in the order of its doc: `check_sandbox_of(primary.id, &opts)` (it must answer a sandbox); `reserve_set_agent`; per member, under `git_lock_or_stop`, `HostGit::open(&repo.path, None)` and `create_branch(branch, start commit)` for `Cut::FromStart` (a branch already there is `branch_taken`), `branch_commit(branch)` for `Cut::OnBranch`; the folder as `place_own_copy` makes it; the provider's guard check, `after_sandbox_sweep`, the stop check and `prepare_sandbox` as `make_sandboxed_agent` does them; `prepare_sandbox` (`service/sandboxes.rs`, which every sandboxed making shares) gains a parameter `others: Vec<OtherRepo>` that it sets on the run it builds before `adapter.prepare`: here the members after the first, `Vec::new()` for every other making; then under the creation lock `check_set_repos` again and `insert_agent_with_copies` with `NewCopy { path: None, git_entry: None, .. }` and the made-again rows in `removed`; `publish_created`. The append: an intent's from `opts`; a chat agent's `sandbox_session_append(repo path, &plan.brief(&branch))`. Take-back on failure: `adapter.remove` once prepared (else nothing of the tool), then, newest first under each one's lock, each branch this making made while it still points at its start, then the empty folder.
  - `NewCopy.path` becomes `Option<PathBuf>`; plan 1's `new_row` gives `Some(copy.place.clone())`.
  - What `has_set` on an agent whose rows have no path does to each reader (each checked, none changed unless named): `Agent::copy_folders` and `primary_copy_folder` give folders under `<home>/sandboxes/<id>/` that are never made, read only by `record_links::on_worktree`, which then matches no record (a record names a folder of this computer); `record_links::branch_pairs` gives each copy's repository and branch, so a pull request of any repository of the sandbox links to the agent (wanted); `Store::agents_with_copies` and the wire's `working_copies` list the copies with their branches (the app shows them as today's set agents'); `REPO_IN_USE` counts the live rows, so turning source control off or removing a repository the sandbox holds a copy of is refused while the agent is open (wanted: its bring-back needs the repository); `touch_unit_copies` marks them used; `api::agent_files` and the app's `copy_folder_names` and `changes_view` are never reached, since `folder_is_readable` refuses every sandboxed agent before them; `close_description` answers by the sandbox first (Task 9).
  - A second start of an intent while its Docker Sandboxes agent is open is refused by design 8.5's guard (a start is refused while an open agent is attached to the intent), as today; so a start that meets pathless rows always meets a closed agent's. Pinned: `a_start_while_the_sandbox_agent_is_open_is_refused_and_its_rows_stay_live`.

- [ ] **Step 4: Run them to see them pass**, then `cargo test -p smithagents-server --test docker_sandbox --test sandboxed_agents --test intent_sets --test session_sets --test brief`.

- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit**

```bash
git add -A crates tools
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): a Docker Sandboxes worktree agent gets a copy of every repository of its set"
```

---

### Task 9: A Docker Sandboxes set's turn, close and guides

**Files:**
- Modify: `crates/server/src/service/turn.rs` (`drive_turn`: the clones as `--add-dir`)
- Modify: `crates/server/src/service/sandboxes.rs` (`remove_sandbox` marks the rows removed)
- Modify: `crates/app/src/view_models.rs` (`CLOSE_SANDBOX_SET_TEXT`, `close_description`)
- Modify: `docs/sandboxes.md`, `docs/isolation.md`
- Test: `crates/server/tests/docker_sandbox.rs` (its `Dx` world, as Task 8 extends it), `crates/app/tests/view_models.rs`

**Interfaces:**
- Consumes: Task 8's agents; `inside_clone` (Task 5); `Store::live_copies`, `Store::mark_copies_removed`.
- Produces: `pub const CLOSE_SANDBOX_SET_TEXT: &str = "Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branches stay on this computer.";`

- [ ] **Step 1: Write the failing tests.** In `crates/server/tests/docker_sandbox.rs`:
```rust
#[tokio::test]
async fn a_docker_sandboxes_set_s_turn_names_each_other_clone() {
    let dx = Dx::with_repos(&["shop-api", "shop-meta"]).await;
    let agent = dx.create_worktree_agent().await.unwrap();
    dx.send(agent.id, "go").await.unwrap();
    dx.until_idle(agent.id).await;
    // The program's own words: what follows `--` on the last `exec` that ran it.
    let exec = dx.sbx.calls_named("exec").into_iter().last().unwrap().args;
    let program: Vec<String> = exec.iter().skip_while(|a| *a != "--").skip(1).cloned().collect();
    let at = program.iter().position(|a| a == "--add-dir").unwrap();
    assert_eq!(&program[at..at + 4], ["--add-dir", "/home/agent/repos/shop-api", "--add-dir", "/home/agent/repos/shop-meta"]);
    assert!(!program.iter().any(|a| a == "--settings"));
    let root = dx.root().to_string_lossy().into_owned();
    assert!(!program.iter().any(|a| a.contains(&root)), "{program:?}");
}

#[tokio::test]
async fn closing_a_docker_sandboxes_set_agent_marks_its_copies_removed() {
    let dx = Dx::with_repos(&["shop-api"]).await;
    // A removal sbx refuses is left to the sweep (`left_to_the_sweep`): the close still
    // succeeds, and the rows stay live.
    let kept = dx.create_worktree_agent().await.unwrap();
    let kept_unit = UnitKey::Session(kept.work_session_id.unwrap());
    dx.sbx.set("rm-exit", "1");
    dx.svc.close_agent(kept.id).await.unwrap();
    assert_eq!(dx.store.live_copies(kept_unit).await.unwrap().len(), 2);
    // A removal that succeeds marks them removed.
    dx.sbx.set("rm-exit", "");
    let gone = dx.create_worktree_agent().await.unwrap();
    let gone_unit = UnitKey::Session(gone.work_session_id.unwrap());
    dx.svc.close_agent(gone.id).await.unwrap();
    assert!(dx.store.live_copies(gone_unit).await.unwrap().is_empty());
}
```

In `crates/app/tests/view_models.rs`, beside the close texts' test:
```rust
#[test]
fn a_docker_sandboxes_agent_with_two_copies_closes_with_the_set_sentence() {
    let docker = Some(AgentSandbox { provider: SandboxKind::DockerSandboxes, policy: None });
    let set = Agent {
        has_set: true,
        sandbox: docker,
        working_copies: vec![copy_named("shop-web"), copy_named("shop-api")],
        ..worktree_agent(AgentState::Idle)
    };
    assert_eq!(close_description(&set), CLOSE_SANDBOX_SET_TEXT);
    let one = Agent { working_copies: vec![copy_named("shop-web")], ..set.clone() };
    assert_eq!(close_description(&one), CLOSE_SANDBOX_WORKTREE_TEXT);
    let none = Agent { has_set: false, working_copies: Vec::new(), ..set };
    assert_eq!(close_description(&none), CLOSE_SANDBOX_WORKTREE_TEXT);
}
```

- [ ] **Step 2: Run them to see them fail.**

- [ ] **Step 3: Implement.** `drive_turn`: for `TurnPlace::Sandboxed` of a Docker Sandboxes agent with `has_set`, `copies.add_dirs` is `inside_clone(name)` of each copy but its own repository's, in the set's order; `deny` stays empty. `remove_sandbox` (service): once `adapter.remove` answered `Ok` (a refusal is left to the sweep, as today, and the rows stay live), the agent's unit's live rows with no path are marked removed at now (a store error is logged by agent id and class). `close_description`: `Some(DockerSandboxes)` with `has_set` and two or more `working_copies` gives the new sentence, before today's two arms.
  - `docs/sandboxes.md`: a Docker Sandboxes worktree agent gets a copy of every repository of its set: its own in clone mode as before, each other one read-only as an extra workspace and cloned inside at `/home/agent/repos/<name>` on the unit's branch; after each turn each one's commits come back to its repository on this computer under the same rules as the own repository's, and wait under `refs/sandboxes/<sandbox name>/<branch>` there when they cannot be put on the branch; a clone lost inside is made again from this computer before the next turn, and what it held after the last turn is lost and said; closing removes the sandbox and the fetched refs in every repository; a start on an intent whose working copies are on this computer is refused (the sentence); a repository whose path holds a colon cannot be given to it; the program is given each other clone as an extra folder; Files and Changed files stay unavailable for these agents.
  - `docs/isolation.md`: the sandboxes line of "Working copies of several repositories" says the same in one sentence and links `sandboxes.md`.

- [ ] **Step 4: Run them to see them pass**, then `cargo test -p smithagents-app --test view_models --test region_colors --test text_scale` and the guide tests.

- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit**

```bash
git add -A crates tools docs
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat: a Docker Sandboxes set's turn names its clones, and its close clears its copies"
```

---

### Task 10: The panels' git runs nothing a boxed agent could plant

Design 8.12 and decision 366: in a copy any container or Strands Box agent has worked in, the daemon's git for Files and Changed files reads no attributes from the copy and runs no filter, diff driver or text conversion. Task 11 makes the first such copies and Task 12 opens the panels on this guard (plan 4 does the same for container agents); it is built and pinned first, with rows a test writes.

**Files:**
- Modify: `crates/server/src/git/agent_folder.rs` (`ignored_names`, `start_of`, `tracked_changes`, `untracked_paths` take a `ContentGit`)
- Modify: `crates/server/src/agent_files.rs`, `crates/server/src/api/agent_files.rs` (the guard asked per agent)
- Modify: `crates/server/src/copy_settings.rs` (Task 3's call of `ignored_names` passes `Trusted`: the copy was just made from the person's repository and no agent has run in it)
- Modify: `crates/server/src/store/working_copies.rs` (`unit_worked_by_boxed_agent`)
- Test: `crates/server/tests/set_files.rs`, `crates/server/tests/working_copies_store.rs`

**Interfaces:**
- Produces:
  ```rust
  // git/agent_folder.rs
  /// How the panels' git treats a copy's content: `Trusted` as the panels read a copy today; `Guarded` reads no
  /// attributes of the copy (`.gitattributes` anywhere in it, and `info/attributes`), so no
  /// filter, diff driver or text conversion is chosen, and passes `--no-ext-diff` and
  /// `--no-textconv` to every command that takes them, with Git LFS's smudge skipped.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ContentGit { Trusted, Guarded }
  // store/working_copies.rs
  /// Whether any agent row of `unit`, open or closed, is a container agent or a Strands Box one.
  /// # Errors  Returns [`StoreError::Sqlx`] on failure.
  pub async fn unit_worked_by_boxed_agent(&self, unit: UnitKey) -> Result<bool, StoreError>;
  ```
  How `Guarded` reaches "no attributes" (Decision P22): every guarded git call gets `--attr-source=<the repository's empty tree>` (the id `git hash-object -t tree /dev/null` gives in that repository, so a SHA-256 repository gets its own), `-c core.attributesFile=/dev/null` and `GIT_ATTR_NOSYSTEM=1`, so neither the copy's `.gitattributes` nor the person's or the system's attributes file is read; `--attr-source` does not cover the repository's own `info/attributes`, so before each guarded read the common git folder's `info/attributes` is looked at (`symlink_metadata`), and one that is there and not empty answers that copy as git could not read it. Every `diff` and `show` gets `--no-ext-diff --no-textconv`, and `GIT_LFS_SKIP_SMUDGE=1` is set, as `Checkout::Untrusted` sets it. A git that refuses `--attr-source` (older than 2.40) answers each guarded copy as git could not read it (Changed files `unreadable`, Files 409 `agent_files_unavailable`): a guarded read never runs unguarded.

- [ ] **Step 1: Check the git facts the guard rests on**, in a scratch repository under a temporary folder, with `GIT_CONFIG_NOSYSTEM=1` and `GIT_CONFIG_GLOBAL=/dev/null`, against the git the tests run: (a) `git --version` and whether `git --attr-source=<empty tree> check-attr -a -- f` is accepted; (b) with `* diff=canary` in `.gitattributes`, `check-attr` under `--attr-source=<empty tree>` answers `diff: unspecified`; (c) with the same line in `.git/info/attributes` instead, it still answers `diff: canary` (the reason the plan refuses a non-empty `info/attributes`); (d) with `core.attributesFile` pointing at a file holding the line, `-c core.attributesFile=/dev/null` answers `unspecified`; (e) with `.gitattributes` staged (`git add`) as well as in the work tree, `--attr-source=<empty tree>` still answers `diff: unspecified` (the index is not read either). Write the five answers in the task's report. If (a), (b), (d) or (e) is not as written, stop before Step 2, report it, and wait for the coordinator's ruling; if (c) answers `unspecified`, keep the `info/attributes` refusal and say so.

- [ ] **Step 2: Write the failing tests** in `crates/server/tests/set_files.rs`, beside its `fx()`, which gains two worlds and a helper:
```rust
/// [`fx`], with a closed Strands Box agent's row in the same session: its unit is guarded.
async fn fx_guarded() -> Fx {
    let fx = fx().await;
    let boxed = Agent {
        sandbox: Some(AgentSandbox { provider: SandboxKind::StrandsBox, policy: Some(BoxPolicy::Locked) }),
        ..fx.agent.clone()
    };
    let boxed = Agent { id: AgentId::new(), ..boxed };
    fx.world.store.insert_agent(&boxed).await.unwrap_or_else(|e| panic!("the boxed agent was not stored: {e:?}"));
    fx.world.store.close_agent(boxed.id, Utc::now()).await.unwrap_or_else(|e| panic!("the boxed agent was not closed: {e:?}"));
    fx
}

/// Plants a filter and a diff driver named `canary` in shop-api: its repository's
/// configuration defines both as a stand-in that writes the returned marker and passes its
/// input through; the attributes that choose them are in the copy's `.gitattributes`, or in
/// the repository's `info/attributes` when `in_info`; a tracked file of the copy is changed.
fn plant_canary(fx: &Fx, in_info: bool) -> PathBuf {
    let w = &fx.world;
    write(&fx.api_copy, "tracked.txt", "one\n");
    w.git_in(&fx.api_copy, &["add", "tracked.txt"]);
    w.git_in(&fx.api_copy, &["commit", "-q", "-m", "tracked"]);
    let marker = w.root.join("canary-ran");
    let script = smithagents_test_support::shell_script(
        &w.root.join("canary"), &format!("touch '{}'\ncat", marker.display()));
    let script = script.to_str().unwrap_or_else(|| panic!("the scratch folder's path is not UTF-8"));
    for key in ["filter.canary.clean", "filter.canary.smudge", "diff.canary.textconv"] {
        w.git_in(&fx.api_copy, &["config", key, script]);
    }
    let common = PathBuf::from(w.git_in(&fx.api_copy, &["rev-parse", "--path-format=absolute", "--git-common-dir"]));
    if in_info {
        write(&common.join("info"), "attributes", "* filter=canary diff=canary\n");
    } else {
        write(&fx.api_copy, ".gitattributes", "* filter=canary diff=canary\n");
    }
    write(&fx.api_copy, "tracked.txt", "two\n");
    marker
}

#[tokio::test]
async fn a_driver_planted_through_a_copy_s_attributes_never_runs_in_a_guarded_unit() {
    let fx = fx_guarded().await;
    let marker = plant_canary(&fx, false);
    let (status, _) = fx.world.get(&files(fx.agent.id, "")).await;
    assert_eq!(status, 200);
    let (status, _) = fx.world.get(&files(fx.agent.id, "shop-api")).await;
    assert_eq!(status, 200);
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    let api = &body["copies"][1];
    assert_eq!(api["name"], "shop-api");
    assert!(paths_of(api).contains(&"tracked.txt".to_owned()), "{body}");
    assert!(!marker.exists(), "the planted driver ran");
}

#[tokio::test]
async fn the_same_driver_runs_in_an_unguarded_unit() {
    let fx = fx().await;
    let marker = plant_canary(&fx, false);
    let (status, _) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    assert!(marker.exists(), "the control: the driver runs where nothing guards it");
}

#[tokio::test]
async fn a_driver_planted_through_staged_attributes_never_runs_in_a_guarded_unit() {
    let fx = fx_guarded().await;
    let marker = plant_canary(&fx, false);
    // Staged, the attributes are in the index too; staging runs the driver once, here.
    fx.world.git_in(&fx.api_copy, &["add", ".gitattributes"]);
    let _ = std::fs::remove_file(&marker);
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    assert_eq!(body["copies"][1]["name"], "shop-api");
    assert!(paths_of(&body["copies"][1]).contains(&"tracked.txt".to_owned()), "{body}");
    assert!(!marker.exists(), "the planted driver ran from the index's attributes");
}

#[tokio::test]
async fn a_planted_info_attributes_makes_the_copy_unreadable_in_a_guarded_unit() {
    let fx = fx_guarded().await;
    let marker = plant_canary(&fx, true);
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    assert_eq!(body["copies"][0]["name"], "shop-web");
    assert_ne!(body["copies"][0]["state"], "unreadable", "{body}");
    assert_eq!(body["copies"][1]["state"], "unreadable", "{body}");
    assert!(!marker.exists());
}
```
In `crates/server/tests/working_copies_store.rs`:
```rust
#[tokio::test]
async fn a_unit_is_worked_by_a_boxed_agent_through_any_row_open_or_closed() {
    let w = World::stored().await.unwrap();
    let unit = UnitKey::Session(w.ws);
    let in_unit = |agent: Agent| Agent { has_set: true, work_session_id: Some(w.ws), ..agent };
    let plain = in_unit(agent_row(&w.web_repo, None));
    w.store.insert_agent(&plain).await.unwrap();
    let docker = in_unit(Agent { sandbox: Some(AgentSandbox { provider: SandboxKind::DockerSandboxes, policy: None }), ..agent_row(&w.web_repo, None) });
    w.store.insert_agent(&docker).await.unwrap();
    assert!(!w.store.unit_worked_by_boxed_agent(unit).await.unwrap());

    let boxed = in_unit(Agent { sandbox: Some(AgentSandbox { provider: SandboxKind::StrandsBox, policy: Some(BoxPolicy::Locked) }), ..agent_row(&w.web_repo, None) });
    w.store.insert_agent(&boxed).await.unwrap();
    w.store.close_agent(boxed.id, w.at).await.unwrap();
    assert!(w.store.unit_worked_by_boxed_agent(unit).await.unwrap(), "a closed Strands Box row");

    let other_ws = WorkSessionId::new();
    let other = UnitKey::Session(other_ws);
    let container = Agent { isolation: Isolation::Container, work_session_id: Some(other_ws), ..agent_row(&w.web_repo, None) };
    w.store.insert_agent(&container).await.unwrap();
    assert!(w.store.unit_worked_by_boxed_agent(other).await.unwrap(), "an open container row");
}
```

- [ ] **Step 3: Run them to see them fail.**

- [ ] **Step 4: Implement.** The four readers take `content: ContentGit`; every caller there today, and `copy_settings.rs`'s, passes `Trusted`. `GET /v1/agents/{id}/files` and `/changes` ask `unit_worked_by_boxed_agent` once per request for an agent with a set (none: `Trusted`) and pass the answer down. Nothing opens the panels for any agent `folder_is_readable` refuses today.

- [ ] **Step 5: Run them to see them pass**, then `cargo test -p smithagents-server --test agent_files --test agent_files_env --test set_files`.

- [ ] **Step 6: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 7: Commit**

```bash
git add -A crates tools
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): the panels' git runs no filter or driver in a copy a boxed agent worked in"
```

---

### Task 11: A Strands Box worktree agent gets the whole set

Design 8.12 ("Strands Box agents get the set the same way") and 8.4 (a branch in a folder of its own), as `.superpowers/roadmap/recordings/box/R-M5-FINDINGS-2026-12-16.md` recorded it: the box's project is the unit's `worktree/`, and `git_grant` added once per copy to both grant tables of one profile lets the agent commit in every copy while `main`, tags, `config` and every other agent's branch folder stay unwritable. The copies are made on this computer, as a worktree agent's are.

**Files:**
- Modify: `crates/server/src/sandbox/mod.rs` (`SandboxedAgent.copy_grants`, `CopyGrant`)
- Modify: `crates/server/src/sandbox/strands_box/grant.rs` (`grants_of_set`, `turn_ref_folders` for each copy)
- Modify: `crates/server/src/sandbox/strands_box/mod.rs` (`write_grant`), `crates/server/src/sandbox/strands_box/rewrite.rs` (`prepare_turn`)
- Modify: `crates/server/src/working_copies/mod.rs` (`gets_set`), `crates/server/src/working_copies/refusal.rs` (`boxed_branch_refused`, `boxed_unit_refused`, `worktree_config_refused`, `ref_storage_refused`)
- Modify: `crates/server/src/service/sets.rs` (`unit_branch_of`, `check_set_repos`, `make_set_agent`, `save_set_agent`, `take_back_set`), `crates/server/src/service/sandboxes.rs` (`sandboxed_agent` takes the grants its async callers read; `sandbox_place` reads a set agent's rows each turn), `crates/server/src/service/agents.rs` (`create_agent_at`), `crates/server/src/intents/execution.rs` (`launch_agent`, `create_intent_agent`)
- Modify: `crates/server/src/brief.rs` (`Place::BoxSet`, `box_set_append`, `box_session_append`; Evidence and the Idea package under `{primary}/` for it)
- Modify: `crates/server/src/store/working_copies.rs` (`unit_worked_by_boxed_agent`, Task 10's, now also read by a start)
- Test: `crates/server/tests/box_sandbox.rs` (its `Bx` world over `fake-box`), `crates/server/tests/sandboxed_agents.rs` (three tests change), `crates/server/tests/brief.rs`, `crates/server/src/sandbox/strands_box/grant.rs` and `crates/server/src/working_copies/mod.rs` (tests modules)

**Interfaces:**
- Consumes: `git_grant`, `ref_folders`, `grant_tables`, `make_ref_folders` (`grant.rs`); `git::common_dir`; plan 1's `make_set_agent`, `SetPlan`, `CopyPlace`; `service::agents::boxed_branch`; Task 10's `unit_worked_by_boxed_agent`.
- Produces:
  ```rust
  // sandbox/mod.rs
  /// One copy of a sandboxed agent's set, from its row: its repository's own folder, its entry
  /// under the repository's git folder (`git_entry`), and its branch. Never read from a copy.
  /// `Debug`: none of them.
  #[derive(Clone, PartialEq, Eq)]
  pub struct CopyGrant { pub repository: PathBuf, pub entry: PathBuf, pub branch: String }
  // SandboxedAgent gains:
  /// Each copy of a Strands Box agent's set, in the set's order; empty for every other agent.
  pub copy_grants: Vec<CopyGrant>,
  // sandbox/strands_box/grant.rs
  /// The grant of each of `copies`: `git_grant(common_dir(repository), entry, branch)`, in order.
  /// # Errors  `sandbox_setup_failed` when a repository cannot be read or a branch has no folder
  /// of its own.
  pub async fn grants_of_set(copies: &[CopyGrant]) -> Result<Vec<GitGrant>, SandboxRefusal>;
  // working_copies/refusal.rs (409, existing codes)
  pub fn boxed_branch_refused(branch: &str) -> SetRefusal;   // branch_exists
  pub fn boxed_unit_refused() -> SetRefusal;                 // repository_unusable
  pub fn worktree_config_refused(name: &str) -> SetRefusal;  // repository_unusable
  pub fn ref_storage_refused(name: &str) -> SetRefusal;      // repository_unusable
  // brief.rs — Place gains:
  /// A Strands Box set: the program runs in the folder that holds the copies (`worktree/`).
  BoxSet(SetBrief),
  #[must_use] pub fn box_session_append(set: &SetBrief) -> String;
  // service/sandboxes.rs
  /// The refusal of a Strands Box set agent's turn whose rows cannot be read or that has none:
  /// `SandboxCode::SetupFailed` (`sandbox_setup_failed`), the Texts sentence.
  pub(super) const BOX_ROWS_UNREADABLE: &str = "This agent's working copies could not be read, so its sandbox could not be limited to them. Close it and start a new agent.";
  // sandboxed_agent gains a last parameter, `copy_grants: Vec<CopyGrant>`, which its async
  // callers read: `sandbox_place` from the unit's live rows, the making from the plan's rows;
  // the close's question, the removal and the sweep give `Vec::new()` (none writes a grant).
  ```

- [ ] **Step 1: Write the failing tests.** In `grant.rs`'s tests module:
```rust
#[test]
fn two_copies_grant_two_sets_of_folders_and_no_more() {
    let api = git_grant(Path::new("/r/shop-api/.git"), Path::new("/r/shop-api/.git/worktrees/shop-api"), "intent/0123abcd/fix").unwrap();
    let web = git_grant(Path::new("/r/shop-web/.git"), Path::new("/r/shop-web/.git/worktrees/shop-web"), "intent/0123abcd/fix").unwrap();
    let mut doc = DocumentMut::new();
    grant_tables(&mut doc, &web).unwrap();
    grant_tables(&mut doc, &api).unwrap();
    let text = doc.to_string();
    for table in ["agent.filesystem", "tool.git.filesystem"] {
        let writes = writes_of(&text, table);
        assert_eq!(writes, [
            "/r/shop-web/.git/objects", "/r/shop-web/.git/refs/heads/intent/0123abcd",
            "/r/shop-web/.git/logs/refs/heads/intent/0123abcd", "/r/shop-web/.git/worktrees/shop-web",
            "/r/shop-api/.git/objects", "/r/shop-api/.git/refs/heads/intent/0123abcd",
            "/r/shop-api/.git/logs/refs/heads/intent/0123abcd", "/r/shop-api/.git/worktrees/shop-api",
        ], "{table}");
    }
}
```
(`writes_of(text, "agent.filesystem")` is a helper this task adds to that module: it parses `text` as a `DocumentMut` and gives `doc["agent"]["filesystem"]["write"]`, or `doc["tool"]["git"]["filesystem"]["write"]` for `"tool.git.filesystem"`, as strings in order.)

In `crates/server/tests/box_sandbox.rs` (the `Bx` world gains `Bx::with_repos(&["shop-api"])` and `bx.intent_of(primary, more)` as Task 8 gives `Dx` its own; the file uses `common::sets::{ignore_local_settings, write_file}` and `smithagents_server::copy_settings::LOCAL_SETTINGS`):
```rust
#[tokio::test]
async fn a_strands_box_intent_agent_gets_its_set_and_one_grant_per_copy() {
    let bx = Bx::with_repos(&["shop-api"]).await;
    bx.box_default().await;
    // The primary repository ignores and holds a local settings file: a sandboxed start never
    // copies it into the box's project.
    ignore_local_settings(&bx.repo.path);
    write_file(&bx.repo.path.join(LOCAL_SETTINGS), br#"{"env":{"X":"1"},"permissions":{"deny":[]}}"#);
    let intent = bx.intent_of(&bx.repo, &[bx.repo_named("shop-api")]).await;
    let agent = bx.start(intent.id).await;
    let primary_name = repo_folder_name(&bx.repo.path);
    assert!(!agent.worktree_path.join(&primary_name).join(LOCAL_SETTINGS).exists());
    let hex = &intent.id.0.simple().to_string()[..8];
    let branch = agent.branch.clone().unwrap();
    assert!(branch.starts_with(&format!("intent/{hex}/")), "{branch}");
    assert!(agent.has_set);
    assert_eq!(agent.worktree_path, bx.paths.unit_worktree_dir(&UnitKey::Intent(intent.id)));
    let primary = repo_folder_name(&bx.repo.path);
    for name in [primary.as_str(), "shop-api"] {
        assert!(agent.worktree_path.join(name).join(".git").is_file(), "{name}");
    }
    // The profile's project is `worktree/`; each table names both copies' four folders.
    let profile = bx.profile_text(agent.id);
    assert_eq!(bx.project_of(agent.id), agent.worktree_path);
    for repo in [&bx.repo.path, &bx.repo_named("shop-api").path] {
        let refs = repo.join(".git/refs/heads/intent").join(hex);
        assert!(profile.contains(&refs.to_string_lossy().into_owned()), "{}", refs.display());
    }
    assert_eq!(bx.store.agent_start_copy(agent.id).await.unwrap(), None);
}

#[tokio::test]
async fn a_strands_box_start_on_an_intent_whose_branch_has_no_folder_is_refused() {
    let bx = Bx::with_repos(&["shop-api"]).await;
    let intent = bx.intent_of(&bx.repo, &[bx.repo_named("shop-api")]).await;
    let first = bx.start(intent.id).await; // a worktree agent: `intent/<slug>`
    bx.svc.close_agent(first.id).await.unwrap();
    bx.box_default().await;
    let refused = bx.intents.start(intent.id).await.unwrap_err();
    assert_eq!(refused.code(), "branch_exists");
    assert_eq!(refused.to_string(), format!(
        "This intent's working copies are on {}, a branch a container or sandboxed agent cannot be limited to. Start it as a worktree agent, or make a new intent.",
        first.branch.unwrap()));
    assert!(bx.box_calls_named("profile").is_empty());
}

#[tokio::test]
async fn a_worktree_start_after_a_strands_box_agent_is_refused() {
    let bx = Bx::with_repos(&["shop-api"]).await;
    bx.box_default().await;
    let intent = bx.intent_of(&bx.repo, &[bx.repo_named("shop-api")]).await;
    let boxed = bx.start(intent.id).await;
    bx.svc.close_agent(boxed.id).await.unwrap();
    bx.no_default().await;
    let refused = bx.intents.start(intent.id).await.unwrap_err();
    assert_eq!(refused.to_string(), "This intent's working copies were worked on in a sandbox, so only a container or sandboxed agent can take them up. Make a new intent to work without one.");
}

#[tokio::test]
async fn a_repository_with_worktree_config_or_other_refs_is_refused_by_name() {
    let bx = Bx::with_repos(&["shop-api", "shop-ops"]).await;
    bx.git_at("shop-api", &["config", "extensions.worktreeConfig", "true"]);
    bx.box_default().await;
    let intent = bx.intent_of(&bx.repo, &[bx.repo_named("shop-api")]).await;
    let refused = bx.intents.start(intent.id).await.unwrap_err();
    assert_eq!(refused.to_string(), "shop-api cannot be worked on by a sandboxed agent: its configuration turns on extensions.worktreeConfig, which would let the agent change the repository's settings.");
    assert!(!bx.paths.unit_dir(&UnitKey::Intent(intent.id)).join("worktree/shop-api").exists());
}

#[tokio::test]
async fn a_repository_whose_refs_are_not_files_is_refused_by_name() {
    let bx = Bx::with_repos(&["shop-api"]).await;
    bx.git_at("shop-api", &["config", "extensions.refStorage", "reftable"]);
    bx.box_default().await;
    let intent = bx.intent_of(&bx.repo, &[bx.repo_named("shop-api")]).await;
    let refused = bx.intents.start(intent.id).await.unwrap_err();
    assert_eq!(refused.code(), "repository_unusable");
    assert_eq!(refused.to_string(), "shop-api cannot be worked on by a sandboxed agent: its branches are not kept as files, so the agent cannot be limited to its own.");
}

#[tokio::test]
async fn each_turn_makes_every_copy_s_ref_folders_from_the_rows() {
    let bx = Bx::with_repos(&["shop-api"]).await;
    bx.box_default().await;
    let intent = bx.intent_of(&bx.repo, &[bx.repo_named("shop-api")]).await;
    let agent = bx.start(intent.id).await;
    bx.until_idle(agent.id).await;
    let hex = &intent.id.0.simple().to_string()[..8];
    let api = bx.repo_named("shop-api").path;
    let logs = |repo: &Path| repo.join(".git/logs/refs/heads/intent").join(hex);
    for repo in [&bx.repo.path, &api] {
        std::fs::remove_dir_all(logs(repo)).unwrap();
    }
    // The copy's `.git` file, which the agent can write, names a folder that is not there.
    let decoy = bx.root().join("decoy-git");
    std::fs::write(agent.worktree_path.join("shop-api/.git"), format!("gitdir: {}\n", decoy.display())).unwrap();

    bx.send(agent.id, "again").await.unwrap();
    bx.until_idle(agent.id).await;

    for repo in [&bx.repo.path, &api] {
        assert!(logs(repo).is_dir(), "{}", repo.display());
    }
    assert!(!decoy.exists());
    assert!(!bx.profile_text(agent.id).contains("decoy-git"));
}

#[tokio::test]
async fn a_strands_box_chat_agent_gets_a_session_set_on_its_boxed_branch() {
    let bx = Bx::with_repos(&["shop-api"]).await;
    let agent = bx.svc
        .create_agent_with_sandbox(bx.repo.id, None, None, Some(Isolation::Worktree), Some(SandboxChoice::StrandsBox))
        .await
        .unwrap();
    let hex = &agent.id.0.simple().to_string()[..8];
    let branch = agent.branch.clone().unwrap();
    assert!(branch.starts_with(&format!("agent/{hex}/")), "{branch}");
    assert!(agent.has_set);
    let primary = repo_folder_name(&bx.repo.path);
    let names: Vec<_> = agent.working_copies.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, [primary.as_str(), "shop-api"]);
    let profile = bx.profile_text(agent.id);
    for repo in [&bx.repo.path, &bx.repo_named("shop-api").path] {
        let refs = repo.join(".git/refs/heads/agent").join(hex);
        assert!(profile.contains(&refs.to_string_lossy().into_owned()), "{}", refs.display());
    }
    assert_eq!(bx.project_of(agent.id), agent.worktree_path);
}
```
In `crates/server/tests/box_sandbox.rs`, beside `each_turn_makes_every_copy_s_ref_folders_from_the_rows`:
```rust
#[tokio::test]
async fn a_strands_box_set_agent_with_no_rows_is_refused_its_turn_and_never_reads_a_git_file() {
    let bx = Bx::with_repos(&["shop-api"]).await;
    bx.box_default().await;
    let intent = bx.intent_of(&bx.repo, &[bx.repo_named("shop-api")]).await;
    let agent = bx.start(intent.id).await;
    bx.until_idle(agent.id).await;
    let profile_before = bx.profile_text(agent.id);
    // Its rows are gone, and a copy's `.git` file names a folder that is not there.
    let rows = bx.store.live_copies(UnitKey::Intent(intent.id)).await.unwrap();
    let ids: Vec<_> = rows.iter().map(|r| r.id).collect();
    bx.store.mark_copies_removed(&ids, chrono::Utc::now()).await.unwrap();
    let decoy = bx.root().join("decoy-git");
    std::fs::write(agent.worktree_path.join("shop-api/.git"), format!("gitdir: {}\n", decoy.display())).unwrap();

    let refused = bx.svc.send_message(agent.id, "again".into()).await.unwrap_err();

    let ServiceError::Sandbox(refusal) = refused else { panic!("not the sandbox's refusal: {refused:?}") };
    assert_eq!(refusal.code, SandboxCode::SetupFailed);
    assert_eq!(refusal.sentence, "This agent's working copies could not be read, so its sandbox could not be limited to them. Close it and start a new agent.");
    assert!(!decoy.exists());
    assert_eq!(bx.profile_text(agent.id), profile_before, "no grant was written from a `.git` file");
}
```
(`send_message` answers a turn the sandbox refuses with `Err(ServiceError::Sandbox(..))` before anything starts, as `sandboxed_agents.rs`'s `assert_refused_and_nothing_ran` reads it.)

In `crates/server/tests/brief.rs`:
```rust
#[test]
fn a_strands_box_set_agent_is_told_it_works_in_the_folder_that_holds_the_copies() {
    let b = compose(&fixture(), &deps(), Place::BoxSet(three()), &[]);
    assert_eq!(b.system_append, format!("You work in a folder that holds one working copy of each repository of this intent, so each one is at `<name>/` from here. Each is a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main). `shop-meta` is this runtime's META repository: it holds intents and feedback. Change it only when the intent asks you to. Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. Satisfy every acceptance criterion in the intent you are given. {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}"));
    assert!(!b.system_append.contains("You start in"));
    assert!(b.system_append.ends_with(SANDBOX_SET_COMMIT));
    assert!(!b.system_append.contains("on the current branch"));
    assert!(b.first_message.contains(DEPENDENCIES_IN_SANDBOX), "{}", b.first_message);
    assert!(!b.first_message.contains("fetch it and rebase"));
    // Its folders are named under the primary's copy.
    let mut i = fixture();
    i.origin = Some(origin("docs/issues/2026-11-26-fix-login").into());
    let b = compose(&i, &[], Place::BoxSet(three()), &[]);
    assert!(b.first_message.contains(&evidence("shop-web/docs/issues/2026-11-26-fix-login")), "{}", b.first_message);
}

#[test]
fn a_strands_box_idea_agent_is_told_where_its_issue_folder_is() {
    let b = compose(&idea_intent("docs/issues/2026-11-26-fix-login", idea(true, false, false)), &deps(), Place::BoxSet(three()), &[]);
    assert_eq!(b.system_append, format!("{IDEA_SYSTEM_APPEND} You work in a folder that holds a working copy of each repository of this intent, each a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main). The issue folder is in `shop-web/`: run git inside that repository's folder. {SANDBOX_REFUSALS}"));
    let package = idea_instructions("shop-web/docs/issues/2026-11-26-fix-login", &idea(true, false, false));
    assert!(b.first_message.contains(&package), "{}", b.first_message);
    assert!(!b.first_message.contains(DEPENDENCIES_IN_SANDBOX));
}

#[test]
fn a_strands_box_chat_agent_with_a_set_is_told_it_works_in_the_folder_that_holds_the_copies() {
    assert_eq!(box_session_append(&SetBrief { left_out: 8, ..three() }), format!("You work in a folder that holds a working copy of each repository with source control on this runtime, so each one is at `<name>/` from here. Each is a git worktree on a branch of its own: shop-web (branch intent/fix-login, from main), shop-api (branch intent/fix-login, from main), shop-meta (branch intent/fix-login, from main). `shop-meta` is this runtime's META repository: it holds intents and feedback. Change it only when the person asks you to. Each repository may have its own instructions (CLAUDE.md, AGENTS.md, GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. 8 other repositories of this runtime have no working copy here: a folder holds at most 32. {SANDBOX_REFUSALS} {SANDBOX_SET_COMMIT}"));
    assert!(!box_session_append(&three()).contains("on the current branch"));
    assert!(box_session_append(&SetBrief { meta: None, ..three() }).contains("(branch intent/fix-login, from main). Each repository may"));
}
```
In `crates/server/tests/sandboxed_agents.rs` (its `Sx` world: `sx.git` is its one repository with source control):
- `a_strands_box_agent_is_checked_prepared_and_kept_with_its_sandbox`: the block after `assert_eq!(agent.isolation, Isolation::Worktree);` and its comment become:
```rust
    // A Strands Box worktree agent gets a set: here of the one repository with source control,
    // in its session's unit folder.
    assert!(agent.has_set);
    let ws = agent.work_session_id.unwrap_or_else(|| panic!("no session"));
    assert_eq!(agent.worktree_path, sx.paths.unit_worktree_dir(&UnitKey::Session(ws)));
    assert_eq!(agent.working_copies.len(), 1, "{:?}", agent.working_copies);
    assert_eq!(agent.working_copies[0].repo_id, sx.git.id);
    assert_eq!(agent.working_copies[0].branch, agent.branch);
```
  and, after `assert_eq!(prepared.folder, agent.worktree_path);`, `assert_eq!(prepared.copy_grants.len(), 1);` and `assert_eq!(prepared.copy_grants[0].repository, sx.git.path);`. The rest is unchanged.
- `an_intent_s_agent_takes_the_default_sandbox`: the block from its "A sandboxed agent of an intent gets no set" comment to `.exists());` becomes:
```rust
    // A Strands Box agent of an intent gets the intent's set, in the unit's folder, on the
    // boxed branch `intent/<8 hex>/<slug>`.
    assert!(agent.has_set);
    assert_eq!(agent.worktree_path, sx.paths.unit_worktree_dir(&UnitKey::Intent(queued.id)));
    let hex = &queued.id.0.simple().to_string()[..8];
    let branch = agent.branch.as_deref().unwrap_or_else(|| panic!("the agent has no branch"));
    assert!(branch.starts_with(&format!("intent/{hex}/")), "{branch}");
```
  The `FakeCall` and never-ran assertions after it are unchanged.
- `an_intent_s_sandboxed_agent_gets_the_sandbox_s_brief`: its `assert!(append.ends_with(SANDBOX_SENTENCE), "{append}");` becomes `assert!(append.ends_with(SANDBOX_SET_COMMIT), "{append}");` (`SANDBOX_SET_COMMIT` imported from `smithagents_server::brief` in place of `SANDBOX_SENTENCE`); it keeps its other assertion and gains `assert!(append.starts_with("You work in a folder that holds one working copy of each repository of this intent, so each one is at `<name>/` from here."), "{append}");` and `assert!(!append.contains("You start in"), "{append}");`.

(`intents` (an `IntentService` built as `Dx`'s is), `box_default`, `no_default`, `start`, `send`, `until_idle`, `root`, `repo_named`, `git_at`, `profile_text`, `project_of` and `box_calls_named` are helpers this task adds to `Bx` where it lacks them, the last three reading `fake-box`'s profile file and calls as `a_boxed_worktree_s_grant_is_pinned_path_by_path` already reads them. The test of Task 8 in `working_copies/mod.rs` turns its Strands Box line to `assert!(gets_set(true, Isolation::Worktree, Some(SandboxKind::StrandsBox)));`.)

- [ ] **Step 2: Run them to see them fail.**

- [ ] **Step 3: Implement.**
  - `gets_set` is also true for `Some(SandboxKind::StrandsBox)` in a worktree.
  - The branch: `unit_branch_of` gives a boxed unit's form when the start's agent is a Strands Box one and the unit has no stored name (an intent `intent/<first 8 hex of the IntentId>/<slug>`, with the slug as plan 1 makes it; a session the agent's `boxed_branch`); a stored name that `grant_folder` gives no folder for refuses with `boxed_branch_refused`.
  - A worktree start with no sandbox on an intent whose unit `unit_worked_by_boxed_agent` refuses with `boxed_unit_refused`.
  - `check_set_repos`, for a Strands Box start only, reads each member's `extensions.worktreeConfig` and `extensions.refStorage` (`HostGit`, guarded, in the repository's own folder): `true`, or a ref storage other than `files`, refuses with the sentence naming the repository; git that cannot read either refuses as `copy_failed` does.
  - `make_set_agent` makes the copies as for a worktree agent, telling `make_copy` that the start has a sandbox, so no local settings file is copied into the box's project (pinned in `a_strands_box_intent_agent_gets_its_set_and_one_grant_per_copy`); then, for a Strands Box start, prepares the box as `make_sandboxed_agent` prepares it, with `SandboxedAgent { folder: unit's worktree/, isolation: Worktree, copy_grants, .. }` built from the plan's rows (repository folder, `git_entry`, branch); `save_set_agent` saves `sandbox: Some(StrandsBox)`, `has_set: true`, no start copy, and the box's own append: an intent's from `Place::BoxSet` (`launch_agent`'s place for a Strands Box start with a set), a chat agent's `box_session_append`: the box's program runs in its project, `worktree/`, which holds every copy, so it is never told `You start in` or `../<name>` (Decision P27).
  - `brief.rs`: `Place::BoxSet` in `compose`'s matches: its Depends-on is `DEPENDENCIES_IN_SANDBOX` (an idea intent's: the section alone); `evidence` and `idea_section` name the folder under `{primary}/` through `in_primary`, which Task 2 leaves in place (it gives the section nothing when the primary's name is not one plain line, as plan 1 did): `compose`'s folder-primary match, which is not exhaustive (`_ => None`), gains `Place::BoxSet(set) => set.primary()`; `left_out_sentence` gives nothing, as for `Set`; the appends as the Texts rows. A failure removes the profile, then takes back the copies as plan 1's `take_back_set` does.
  - `write_grant`: an agent with `copy_grants` writes `grants_of_set`'s grants into the profile, each through `grant_tables`, and makes each one's folders; one with none keeps today's `grant_of`. `prepare_turn`: each copy's `ref_folders` from its `CopyGrant` (never `grant_of`, which reads a `.git` file).
  - `sandboxed_agent` stays synchronous and takes `copy_grants` from its caller. `sandbox_place` (async, each turn), for a Strands Box agent with `has_set`, reads the unit's live rows (`store.live_copies`) and builds one `CopyGrant` per row in the set's order from its repository's row (`get_repo`), `git_entry` and `branch`; a store error, no live row, a row with no entry or no repository refuses the turn with `SandboxRefusal { code: SetupFailed, sentence: BOX_ROWS_UNREADABLE }`, logged by the agent's id and a class, and never falls back to `grant_of`, which reads a copy's `.git` file the agent can rewrite. The making passes the grants built from its plan's rows through `prepare_sandbox`, which gains a parameter `copy_grants: Vec<CopyGrant>` beside Task 8's `others` (`Vec::new()` for every making but a Strands Box set's); the close's question, the removal and the sweep pass `Vec::new()`.

- [ ] **Step 4: Run them to see them pass**, then `cargo test -p smithagents-server --test box_sandbox --test sandboxed_agents --test intent_sets --test session_sets`.

- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit**

```bash
git add -A crates tools
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat(server): a Strands Box worktree agent gets a copy of every repository of its set"
```

---

### Task 12: Files and Changed files open for Strands Box agents, on guarded git

Design 8.12 ("The daemon's git afterwards", "Files and Changed files open for these agents") and decision 366: the panels read a Strands Box agent's whole set, as a worktree agent's, with the daemon's git in those copies taking its git folder and work tree from the rows and reading no attributes (Task 10).

**Files:**
- Modify: `crates/core/src/agent.rs` (`folder_is_readable`)
- Modify: `crates/server/src/git/agent_folder.rs` (`CopyGit`: the readers take where git's folders are)
- Modify: `crates/server/src/agent_files.rs`, `crates/server/src/api/agent_files.rs` (`set_copies`, `readable_agent`)
- Modify: `crates/app/src/agent_tools_vm.rs` (nothing but its tests, if `folder_is_readable` is all it reads)
- Modify: `docs/sandboxes.md`, `docs/isolation.md` (a Strands Box agent's set, its grant and its panels)
- Test: `crates/server/tests/set_files.rs`, `crates/app/tests/agent_tools_vm.rs`

**Interfaces:**
- Consumes: Task 10's `ContentGit` and `unit_worked_by_boxed_agent`; Task 11's agents.
- Produces:
  ```rust
  // core/src/agent.rs — folder_is_readable: also true for a Strands Box worktree agent with a set.
  // git/agent_folder.rs
  /// Where the panels' git finds a copy's folders: `Own` as the panels find them today (git finds them from the
  /// folder); `FromRows` with `GIT_DIR` the row's entry, `GIT_COMMON_DIR` the repository's
  /// `common_dir` and `GIT_WORK_TREE` the copy's folder, so a `.git` file the agent rewrote is
  /// never read. `Debug`: the variant only.
  #[derive(Clone, PartialEq, Eq)]
  pub enum CopyGit { Own, FromRows { git_dir: PathBuf, common_dir: PathBuf, work_tree: PathBuf } }
  ```

- [ ] **Step 1: Write the failing tests.** In `crates/app/tests/agent_tools_vm.rs`, with its `sandboxed`, `repo_of` and `light` helpers (`folder_is_readable` is a core method, and this file already pins every case of it the app reads):
```rust
#[test]
fn a_strands_box_agent_with_a_set_gets_its_panels() {
    let set = Agent { has_set: true, ..sandboxed("Mars", Isolation::Worktree, SandboxKind::StrandsBox) };
    assert!(set.folder_is_readable());
    let repo = repo_of(&set, true);
    for tool in [AgentTool::Files, AgentTool::ChangedFiles] {
        assert_eq!(light(tool, &set, Some(&repo), false), ToolLight::Bright, "{tool:?}");
    }
    // Every other sandboxed agent keeps its panels muted.
    let alone = Agent { has_set: false, ..set.clone() };
    let docker = Agent { has_set: true, ..sandboxed("Venus", Isolation::Worktree, SandboxKind::DockerSandboxes) };
    let in_place = Agent { has_set: true, ..sandboxed("Ceres", Isolation::Folder, SandboxKind::StrandsBox) };
    for agent in [&alone, &docker, &in_place] {
        assert!(!agent.folder_is_readable(), "{}", agent.name);
        assert_eq!(light(AgentTool::Files, agent, Some(&repo), false), ToolLight::Muted(UNAVAILABLE), "{}", agent.name);
    }
}
```
In `crates/server/tests/set_files.rs`, beside Task 10's worlds (`fx()` becomes `fx_made(boxed: Option<[bool; 2]>)`, and `fx()` is `fx_made(None)`. `fx_boxed(entries)` is `fx_made(Some(entries))`: the agent is saved with `sandbox: Some(AgentSandbox { provider: SandboxKind::StrandsBox, policy: Some(BoxPolicy::Locked) })` and `isolation: Isolation::Worktree`, and shop-web's row (first) and shop-api's row (second) each get `git_entry: Some(world.root.join("<name>/.git/worktrees/<name>").to_string_lossy().into_owned())` (`NewCopy.git_entry` is an `Option<String>`) where `entries` says `true`, `None` where it says `false`: `git worktree add` names a worktree's entry after its folder, and a Strands Box set agent's rows hold that path. Since Task 8, `copy_of` builds its `NewCopy` with `path: Some(copy)`):
```rust
#[tokio::test]
async fn a_strands_box_agent_s_files_and_changes_browse_its_whole_set() {
    let fx = fx_boxed([true, true]).await;
    write(&fx.api_copy, "new.txt", "x");
    let (status, body) = fx.world.get(&files(fx.agent.id, "")).await;
    assert_eq!(status, 200);
    assert_eq!(names(&body), ["shop-api", "shop-web"]);
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    assert_eq!(body["copies"][1]["name"], "shop-api");
    assert_eq!(paths_of(&body["copies"][1]), ["new.txt"]);
}

#[tokio::test]
async fn a_rewritten_git_file_in_a_boxed_copy_is_never_followed() {
    let fx = fx_boxed([true, true]).await;
    // A repository the agent made, holding a file of its own, and shop-api's `.git` file
    // pointed at it.
    let decoy = fx.world.folder("decoy");
    write(&decoy, "decoy-only.txt", "x");
    fx.world.git_in(&decoy, &["init", "-q"]);
    std::fs::write(fx.api_copy.join(".git"), format!("gitdir: {}\n", decoy.join(".git").display())).unwrap();
    write(&fx.api_copy, "new.txt", "x");
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    assert!(!body.to_string().contains("decoy-only.txt"), "{body}");
    assert!(paths_of(&body["copies"][1]).contains(&"new.txt".to_owned()), "{body}");
}

#[tokio::test]
async fn a_boxed_row_with_no_entry_is_unreadable() {
    // shop-api's row stored with no entry.
    let fx = fx_boxed([true, false]).await;
    let (status, body) = fx.world.get(&changes(fx.agent.id)).await;
    assert_eq!(status, 200);
    assert_eq!(body["copies"][1]["state"], "unreadable", "{body}");
}

#[tokio::test]
async fn a_docker_sandboxes_agent_s_panels_stay_unavailable() {
    let fx = fx().await;
    let docker = Agent {
        id: AgentId::new(),
        sandbox: Some(AgentSandbox { provider: SandboxKind::DockerSandboxes, policy: None }),
        ..fx.agent.clone()
    };
    fx.world.store.insert_agent(&docker).await.unwrap();
    for uri in [files(docker.id, ""), changes(docker.id)] {
        assert_eq!(refusal(fx.world.get(&uri).await), (409, "agent_files_unavailable".to_owned()));
    }
}
```

- [ ] **Step 2: Run them to see them fail.**

- [ ] **Step 3: Implement.** `folder_is_readable` as its test says. `set_copies` gives each copy of a unit `unit_worked_by_boxed_agent` answers true for `CopyGit::FromRows` from its row (`git_entry`, the repository's `common_dir`, the copy's folder) and `ContentGit::Guarded`; every other copy `Own` and `Trusted`. The four readers set the three variables (and clear every variable `UNWANTED_ENV` names, as `isolated_command` does) for `FromRows`. A row with no entry answers that copy `unreadable`. The guides: `docs/sandboxes.md` says a Strands Box worktree agent gets a copy of every repository of its set on this computer, its box's project is the folder holding them, it may commit on its own branch in each and nothing else of the repositories, a later start of that intent without a sandbox is refused, and Files and Changed files browse its set, and that a repository's own Claude Code settings (its `.claude/settings.json`, its local file, its deny rules) do not reach a Strands Box agent with several copies, whose program runs in the folder that holds them; `docs/isolation.md` says the same in one sentence and links it.

- [ ] **Step 4: Run them to see them pass**, then `cargo test -p smithagents-server --test set_files --test agent_files --test agent_files_env` and `cargo test -p smithagents-app --test agent_tools_vm --test region_colors --test text_scale`.

- [ ] **Step 5: The full check** — `bash ../../.superpowers/roadmap/gate.sh "$PWD"`.

- [ ] **Step 6: Commit**

```bash
git add -A crates tools docs
env PATH=/opt/homebrew/bin:/usr/bin:/bin HELMSMITH_HOME="$(mktemp -d)" git commit -m "feat: Files and Changed files open for Strands Box agents, on guarded git"
```

---

## Decisions made while planning

Each says what, why, and what it costs if wrong.

- **P1. An agent's start folder is stored, and null means today's.** `agents.start_copy` (migration `0025`) names the copy a set agent's program starts in; every agent made before, and every agent with no set on this computer, keeps null and runs in `worktree_path`. Why: Claude Code keys a saved session to its folder, the design's anti-goal forbids moving one, and set agents made before this plan are open in people's homes; a stored name (not a flag) also means a turn never falls back to `worktree/` when the own copy's row is missing (the folder gone is today's missing-folder failure). Off the wire, so `PROTOCOL` stays. COST IF WRONG: one column.
- **P2 (accepted). `worktree_path` stays the unit's `worktree/`, and the panels' root stays the set.** The brief's "the agent's tools folder follow the new start folder" is read as the program's own folder and what it is told (Tasks 2 and 4); the app's agent tools (Files, Changed files) keep the set as their root, as decision 366 [owner] gives. COST IF WRONG: a later change of the Files root.
- **P3 (accepted). Another copy's local deny rules are read from its registered repository at each turn.** A worktree never carries an ignored file, so "a copy's `.claude/settings.local.json`" exists only where the daemon puts it; reading the person's own file each turn keeps it current and writes nothing into the other copies. Only the own copy gets the file copied in (Claude Code reads it there). COST IF WRONG: a copy into every copy at making instead.
- **P4. The gathered rules go in one private file per turn.** The owner's rule names "one settings file passed with `--settings`", and R-M3 recorded that form; Claude Code's guide says `--settings` also takes inline JSON, but a branch's rules could then pass the command line's size. The file is `<run dir>/turn-settings/<uuid>.json` (0600, its folder 0700), written before the turn (agy's `SchemaFile` is the model) and removed only once the program has been reaped: the run holds it beside the child, because a stream given up on is dropped while the program may still be ending, and whether Claude Code reads `--settings` again during a turn is not recorded. A daemon stopped without ending its turns leaves files there, so the folder is emptied once at each start, after the instance lock is held. None is written in or beside a unit. All the rules kept are at most 128 KiB together. A file that cannot be written ends the turn before the program starts: the program never runs without the rules gathered for it. COST IF WRONG: inline JSON instead, one function.
- **P5 (accepted, with the any-depth rule). How a path rule is made absolute.** R-M3 showed `./x` to `//<abs>/x`. Claude Code's permissions guide: `//path` is absolute, `~/path` is from the home folder, `/path` is relative to the settings source (for a project's settings, the project's folder; for a `--settings` file, that file's folder, which is why every gathered path is made `//`), `path` and `./path` are relative to the working folder. So `/path`, `./path` and a bare `path` become `//<copy>/path`, and `//` and `~/` stay. The guide also says a bare pattern matches at any depth (`Read(.env)` is `Read(**/.env)`), so a bare `path` also gives `//<copy>/**/path`; that rule only adds refusals. Path rules are those of `Read`, `Edit`, `Write`, `MultiEdit` and `NotebookEdit`. A rule that names no path (`Bash(…)`, `WebFetch`, a tool alone) holds in every copy, the agent's own included; the guide says so. A copy whose path holds a pattern character gives its path rules not at all. COST IF WRONG: a rule that guards more or less than its author meant; a later reading of Claude Code's own documentation adjusts one function. A rule that names no path (`Bash(...)`, `WebFetch(...)`, a tool's name alone) from any copy applies to the whole turn, the agent's own copy included: a refusal a repository asks for is never narrowed.
- **P6. A settings file or rule that cannot be read gives no rules; the turn runs, and the person is told** (the coordinator's rulings). A link, past 256 KiB, unreadable, not JSON, or `deny` not a list: no rules from that file. A rule not of a permission rule's form (`Tool` or `Tool(spec)`, balanced round brackets, no newline, at most 1,024 characters), one that cannot be written for its copy, or one past a bound is left alone: what Claude Code does with a malformed rule in a `--settings` file (drop the file, fail the start, or skip the rule) is not recorded, which is why the filter exists. The turn's start carries, in the chat, one warning notice per repository, through `append_notice` before the program is started, so they are the turn's first parts after the person's message: `Could not read {name}'s Claude Code settings, so its deny rules do not apply to this turn.` when a settings file of that copy could not be read and none of its settings files was read, or `Some of {name}'s Claude Code deny rules could not be read, so they do not apply to this turn.` when some of its rules were left out or one of its files could not be read beside one that was. The daemon's log gets `code = "deny_rules_unreadable"` or `code = "deny_rules_left"` with the agent's id and counts, never a name, a path or a rule. An absent file says nothing. Why the turn still runs: refusing would let one bad file in a stranger's branch stop every turn. COST IF WRONG: refuse the turn with a sentence instead.
- **P7. The local file is copied only where it stays private.** Only into a copy this creation made, only when git ignores it there, never over a file, never through a linked `.claude`, 0600; any other case leaves the copy as plans 1 and 2 left it (no local settings), logged by class. COST IF WRONG: a local file some agents lack.
- **P8. Every program starts in the own copy.** agy is told the other copies by its brief: its adapter's line names no other folder and no flag for one is recorded (R-M2), so none is invented. Codex has no adapter (`has_adapter` is false); Copilot is not an `AgentProgram`. Whether agy's file tools reach `../<name>` is not recorded; the owner may be asked for a short agy run. No step depends on it: its answer can only change the guide's sentence on agy (Task 4), which says nothing has shown it either way. COST IF WRONG: one guide line.
- **P9. A copy whose folder is gone at a turn is not given to `--add-dir`.** COST IF WRONG: none known.
- **P10. Docker Sandboxes copies have rows with no path, and any later start makes them again.** A start never meets an open agent's rows: design 8.5's guard refuses a start while an open agent is attached to the intent, and a chat agent's unit is its own. A live row with no path is a copy in a sandbox; a later start of either kind marks it removed and makes its copy its own way (plan 1's `Remake`), so a second start never waits on a sandbox the sweep has not yet removed. The close's successful removal marks the rows removed; the sweep's removal does not (no reader counts a closed agent's rows). COST IF WRONG: a row live longer than its sandbox, read by nothing.
- **P11. No new wire code.** The design's Docker Sandboxes refusal is answered 409 `branch_exists` (its copies hold the branches), so `PROTOCOL` stays 24 and no generated file changes. COST IF WRONG: a new code and a `PROTOCOL` rise.
- **P12. The new briefs.** The texts of the Texts table marked P12: an agent with a set is told it starts in its own copy and finds the others at `../<name>`; Evidence and Idea folders are named from that copy; a Docker Sandboxes agent is told each other clone's place inside and, having one branch per repository, ends with `SANDBOX_REFUSALS` and the set's own commit sentence (`SANDBOX_SET_COMMIT`), never `SANDBOX_SENTENCE`'s "the current branch"; `{meta_sentence}` carries its own leading space and is nothing without META. COST IF WRONG: words.
- **P13. Another repository's bring-back says its repository.** The primary's three sentences name only a branch, which every copy of a set shares; the others' name the repository too. A brought-back other says nothing, as the primary's `Same` does. COST IF WRONG: words.
- **P14. A lost clone is said after the turn.** `before_turn` remakes it and marks it; `after_steps` says it once. COST IF WRONG: one line said later than the turn's start.
- **P15. A Docker Sandboxes agent with two or more copies closes with "Its branches stay".** COST IF WRONG: one sentence.
- **P16. The Docker Sandboxes adapter is built first and stays dormant** until Task 8 names other repositories, so no task leaves a half-wired agent. COST IF WRONG: none.
- **P17. The panels' guard is built before the agents it guards.** It triggers for a unit any container or Strands Box agent row (open or closed) belongs to; Task 11 makes the first such units and Task 12 opens the panels on it, so Task 10 pins it with rows a test writes. COST IF WRONG: none.
- **P18. The inside places are R-M4's:** `/home/agent/repos/<name>` and `/sources/<name>`. COST IF WRONG: two constants.
- **P19. A repository whose path holds `:` cannot be a Docker Sandboxes extra workspace** (`PATH:TARGET:ro` would read it two ways): the making is refused with its line. A copy's name holding `:` is refused too, earlier: `extra_mount` gives none for it, and a Docker Sandboxes start whose set holds one is refused by name with `repository_unusable` before anything is made (the coordinator's ruling); the naming rule of copies on this computer does not change. COST IF WRONG: such a repository refused where sbx could have taken it.
- **P20. A Docker Sandboxes set gets no gathered deny rules.** Its copies' settings are in the sandbox, which the daemon does not read; its program is given each other clone as `--add-dir`. COST IF WRONG: the other repositories' deny rules missing inside a sandbox, which guards this computer anyway.
- **P21. Docker Sandboxes agents' panels stay unavailable,** as decision 366 keeps them. COST IF WRONG: none.
- **P22 (accepted). The guard reads no attributes rather than switching drivers off one by one.** `--attr-source` with the empty tree, no attributes file of the person or the system, the repository's `info/attributes` refused when it holds anything, `--no-ext-diff --no-textconv` and no LFS smudge: with no attributes, no filter, diff driver or text conversion is chosen, whatever configuration defines. A git older than 2.40 refuses a guarded read. COST IF WRONG: a guarded unit's panels read as unreadable on an old git; and with no attributes read, a file whose line endings or Git LFS pointer the attributes would convert may show as changed in Changed files of a guarded unit. Task 10's Step 1 checks these git facts in a scratch repository first and reports them; if one fails, the coordinator rules before the commit; the tests pin the outcome either way.
- **P23. A chat link to a file in any copy is still made.** The cards took their link folder from the program's working folder, which is now the own copy; the turn says its links are made from the folder above (`links_from_set`), read from the path the program reported, so a link's relative path is `shop-api/x`, as Files names it, and a folder reached through a link still matches. COST IF WRONG: links to other copies' files missing.
- **P24. A start copy whose folder is gone fails the turn as any missing folder does,** never falling back to `worktree/`, which would change the folder a saved session is keyed to. COST IF WRONG: a fallback instead.
- **P25 (accepted). The guides are written in Task 4's commit.** Task 4 finishes the settings rule; a docs-only task of its own would have taken the place Task 12 needed under the twelve-task bound. COST IF WRONG: none.
- **P26 (accepted). A Strands Box unit's refusals.** A start with no sandbox on an intent a Strands Box agent worked in is refused, as design 8.12 refuses it after a container agent, with that sentence's words for a sandbox; it answers `repository_unusable`, and the two repository refusals do too, so no wire code is added. COST IF WRONG: a new code and a `PROTOCOL` rise.
- **P27 (accepted). A Strands Box agent's program runs in the box's project, `worktree/`, with a brief of its own.** Box runs the program in its project, which must hold every copy for one profile to grant them (R-M5); whether box can start it in a folder below its project is not recorded. So a Strands Box set agent has no start copy, no `--add-dir` (every copy is under its folder) and no gathered deny rules (the settings file is on this computer, outside the box). It is told it works in the folder that holds the copies (`<name>/` for each) by its own appends (`Place::BoxSet`, `box_session_append`), which end with `SANDBOX_REFUSALS` and `SANDBOX_SET_COMMIT`, as a Docker Sandboxes set's do, since each copy has a branch of its own (`SANDBOX_REFUSALS` alone for an idea intent), with `DEPENDENCIES_IN_SANDBOX` after Depends on and its folders named under `{primary}/` (the coordinator's ruling); after Task 2, plan 1's set sentences say "You start in" and `../<name>`, which would be false in a box. `docs/sandboxes.md` says that a repository's own Claude Code settings do not reach a Strands Box agent with several copies. COST IF WRONG: decision 388's start folder not reached inside a box until box is shown to start a program below its project.
- **P28 (accepted). A Strands Box agent's grants come from its rows at every turn,** never from a copy's `.git` file, which the agent can rewrite; so does the panels' git (`CopyGit::FromRows`). `sandboxed_agent` is synchronous and has no store, so its async callers read the rows and pass the grants in; a Strands Box set agent whose rows cannot be read, or that has none, is refused its turn (`sandbox_setup_failed`, a sentence of this plan) and never falls back to `grant_of` (the coordinator's ruling). COST IF WRONG: none known.
- **P29. `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD` is not set.** Claude Code's guide says it loads the `CLAUDE.md` of every folder given with `--add-dir` at start. R-M1 showed a copy's `CLAUDE.md` loads once the agent reads a file in that copy, and the brief tells the agent to read a repository's instructions before changing it; loading every copy's file at start would cost context on every turn. COST IF WRONG: one variable in the turn's environment.

## Left for later plans

Nothing of plan 1's five items is left: the Strands Box part (items 2 and 5) is Tasks 11 and 12, now that R-M5 is recorded. Plan 4 holds the container agents' set (waiting on R-M6) and opens the panels for container agents on Task 10's guard. Decision 355's removal at close and the cleanup routine stay in their own plan.
