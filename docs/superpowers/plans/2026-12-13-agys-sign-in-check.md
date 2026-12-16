# agy's sign-in check: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-13.** Written against `main` at `42ee511c`; revised after its first pre-flight (`drafts/a2p4-preflight.md`) by the rulings in `a2p4-rulings-1.md` and decision 354, and after its second (`drafts/a2p4-preflight2.md`) by `a2p4-rulings-2.md` and 354's addendum. Not built. The fourth plan of the sign-in design (part A2), moved here by decision 159 (d). **Branch and merge:** a branch of its own (suggested `feat/agys-sign-in-check`, in `.worktrees/agys-sign-in-check`), cut from `main`; it merges alone. **Beside D7 plan 2:** no task touches a file under `crates/app` (the app draws the daemon's rows already, and draws Check now on every row), so it is built while D7 plan 2 builds the app. **Numbers:** the wire does not change, so `PROTOCOL` stays 23; no migration. **Codex stays parked** (decision 159 (d), E1 plan 7): nothing of Codex's check, readings or sign-out is built here. **No new background run of agy** (decision 354 and its addendum): `/usage` runs where `main` runs it, at a person's check of agy's row (Check now, Check all, and the check after an assignment of agy: one run each, two when an assignment lands while the row is being checked), and once at the first check of agy's row after agy is installed through SmithAgents. The real run S1 (what `/usage` prints signed out) needs the owner's word and gates no task.

**Goal:** agy's row in Sign-ins tells the truth without a turn. It is checked by agy's plan run (`agy -p /usage`), the one the daemon already makes: a check nobody asked for reads its last answer and agy's last version check, whatever their age, and a person's check (Check now, Check all, the check after an assignment of agy) runs it anew unless that answer may have cost a model turn. `/usage` that prints a line of its own reads `signed_in`; a Gemini API key or Google Cloud credentials in effect read `unknown` with no run; agy's own refusal of `/usage`, a pinned answer and anything else read `unknown`, each with a sentence that says why the check cannot tell; never `refused`, and `signed_out` only when the sign-in assigned to agy is gone. A person's check that reads ends a turn's refusal.

**Architecture:** The plan run (`harness::agy_usage::run_plan`) gains one answer, `PlanRunAnswer::Refused(Refusal)`, read from a run that failed with the turn parser's own reading (`agy_parser::refusal_of`). The program service gives the sign-in check four seams: `agy_credential()` (a key, Google Cloud credentials or the stored login, read from the names as agy's key note already is), `runnable_held()` and `plan_run_kept()` (a check nobody asked for: the held answer of agy's version check and the kept plan answer, whatever their age; a version check or a run only with none held or kept) and `plan_run_now()` (a person's: never an answer kept because it is young, but a pinned one). The sign-in service gains `RowCheck::Agy`; `DaemonSources::check_agy` asks those seams, and the pure module `sign_ins::agy` turns what they say into a state and a sentence; the sources trait gains `check_asked` (a person's check, defaulting to `check`). The hold rules do not change. No wire change, no migration, no app change.

**Tech Stack:** Rust stable, edition 2021; tokio, async-trait, chrono, tracing, serde_json (all already in `crates/server`). No new crate.

**Spec:** `docs/superpowers/specs/2026-11-29-sign-in-service-design.md`: "What each agent program's documentation says" (agy), "Checks" (agy's check and "When checks run"), "When a program's sign-in fails: the hold" (a turn's readings and "When it lifts"), "Every sentence the daemon writes", "How it is tested" (the per-program list), "Calls made for the owner" 8 and 22. Built before it, read their Decisions: `docs/superpowers/plans/2026-12-09-agy.md` (E1 plan 5: its Decision 9 is this plan's seam), `docs/superpowers/plans/2026-12-06-the-sign-in-assignment.md` and `docs/superpowers/plans/2026-12-07-sign-ins-in-the-app.md`. Decisions 141, 159, 262, 345 (with its addendum) and 354 in `.superpowers/roadmap/decisions.md`. The findings of agy's recordings: `.superpowers/roadmap/recordings/agy/FINDINGS.md` and `R3-FINDINGS-2026-12-09.md`. The guides it edits: `docs/sign-ins.md`, `docs/agent-programs.md`, `docs/limits.md` ("A plan run that may have cost a turn").

## Scope

In this plan: the plan run's reading of agy's own refusal; `fake-agy`'s standard error and controls for `/usage`; a signed-out turn fixture made by hand; agy's credential read from names (a key, Google Cloud credentials, the login); the kept answer for the checks nobody asked for; a person's plan run; agy's row checked (`RowCheck::Agy`), its states and sentences; a person's check that runs `/usage` anew; checks nobody asked for that run no version check while one is held; the guides `docs/sign-ins.md`, `docs/agent-programs.md` and `docs/limits.md`.

Not in this plan:
- **Codex** (E1 plan 7, parked): `codex login status`, its readings, its own-folder sign-out and `fake-codex`'s branch. Codex's row stays as on `main`: `unknown`, `This daemon cannot run Codex yet.`, no check.
- **agy's sign-out** is on `main` already: its row's `sign_out` says `Run agy, then type /logout.` and the daemon's sign-out route answers 409 `not_own_folder` (agy has no folder of the daemon's own). Nothing changes.
- **agy's shared sign-in sentence** (the app's, E1 plan 6) and every other screen.
- **The re-check after a part-way logout** (A2 plan 2 Task 12's minor 6): a sign-out of Claude Code, not agy's check. Left on the carried list (see "Carried, not built here").

## What changes for a person

1. **agy's row reads `signed_in` without a turn**, once its first check has read `/usage` (at the daemon's start, or two quiet seconds after agy comes into use): `Not assigned: the agents use the agy sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.` (This is the owner's question: on `main` the row reads `unchecked` until an agy turn completes.)
2. **A person's check of agy's row runs `/usage` anew** (Check now, Check all, and the check after an assignment of agy: one run each, two when an assignment lands while the row is being checked), unless its last answer is kept because it may have cost a model turn (it printed text but no line of `/usage`'s own, or ran past its 15 seconds). Then nothing runs and the row names the way out: `agy's last plan report could not be read and may have cost a model turn, so the daemon does not run it again until Check again, a new version of agy or a restart. Press Check again beside agy's plan note in Settings, Limits, to run it once, then Check now here.` Nor does it run for an agy that refused its own folder: that sentence already says to Check again. A press while the row is being checked joins that check and takes its answer.
3. **A Gemini API key in effect** (named in Secrets' agent environment, or in the daemon's own environment) runs nothing and reads `unknown`: `A Gemini API key is assigned, and agy's /usage does not check one. agy's turns say whether it works.` **Google Cloud credentials** (`AGY_ADC_AUTH`) likewise: `Google Cloud credentials are assigned (AGY_ADC_AUTH), and agy's /usage does not check them. agy's turns say whether they work.`
4. **agy's own refusal of `/usage`** (`API key not valid`, `authentication required`) reads `unknown`: `agy refused its sign-in when the daemon read its plan. Its turns say whether the agents' sign-in works.` It holds nothing; the first refused turn still holds agy, as on `main`.
5. **Anything else** reads `unknown`: `agy's plan report could not be read, so the daemon cannot tell whether agy is signed in. Its turns say when it is not.` The check itself never reads `refused`, and reads `signed_out` only when the sign-in assigned to agy is gone.
6. **A turn's refusal of agy ends at Check now** when `/usage` reads and no key or Google Cloud credentials are in effect, as Claude Code's does. With either in effect, only Try again on agy's row ends it; while the answer is kept as one that may have cost a model turn, Try again does, or Check again beside agy's plan note in Settings, Limits, then Check now.
7. **While a turn's refusal holds agy**, the hold's own sentence stays in the program's status and in a message refused while it stands. Sign-ins shows the held line, the row's `agy refused the agents' sign-in.` (once the row has been checked) and Try again, and the intent its Waiting line, as for Claude Code.
8. **No new run of agy in the background.** agy's row's checks nobody asked for (the start's, the interval's, default 15 minutes, and a change's) read agy's last version check and the plan run's last answer for that file and version, whatever their age: no `agy --version` and no `/usage` of their own while those are held. With no version check held (the daemon's start, or after agy's plugin is installed through SmithAgents, turned on or given settings, each of which forgets it) they check agy's version, and with no answer kept for its file and version they make the run. So `/usage` runs where it ran before (the daemon's start, after each turn of agy, Check again), at a person's check of agy's row (Check now, Check all, and the check after an assignment of agy: one run each, two when an assignment lands while the row is being checked), and once at the first check of agy's row after agy is installed through SmithAgents.
9. **agy's plan windows, and so its plan hold, are also refreshed by a person's check of its row** in Sign-ins, and by the first check of it after agy is installed through SmithAgents: a run that reads records agy's windows, as every plan run does.

## Global Constraints

- **A real run of `claude`, `agy` or `codex` spends the owner's money or touches the owner's login: no test, check or step runs one.** Tests use the tree's stand-ins (`crates/server/tests/bin/fake-agy`, through a wrapper) and the flags (`--claude-bin`, `--agy-bin`, `--codex-bin`); under cargo `SMITHAGENTS_NO_PROGRAM_LOOKUP=1` and `SMITHAGENTS_NO_MISE_INSTALL=1` come from `.cargo/config.toml`: never clear them, and never drop a flag to "prove" the guard (a canary breaks something that cannot reach a real program). From Task 4 on, a daemon whose agy is in use and found makes agy's plan run for its row when no answer is kept, and from Task 5 at a person's check of that row: **every daemon a test starts keeps `SMITHAGENTS_NO_PROGRAM_LOOKUP=1` or passes `--agy-bin <stand-in>`**, as on `main`. No `#[ignore]` test that would run a real program.
- **No new background run of agy** (decision 354 and its addendum). The checks nobody asked for are passive: `runnable_held` and `plan_run_kept` read the held answer of agy's commands' check whatever its age (`PluginManager::held_commands`), and check agy's commands (`agy --version`) only when none is held; `plan_run_kept` runs `/usage` only when nothing is kept for that file and version. `/usage` runs where `main` runs it (the daemon's start, after each turn of agy, Check again), at a person's check of agy's row (Check now, Check all, and the check after an assignment of agy: one run each, two when an assignment lands while the row is being checked), which never runs a pinned answer again, and once at the first check of agy's row after agy is installed through SmithAgents (an install forgets the held version answer; turning agy's plugin on or giving it settings forgets it too, and then only `agy --version` runs, its file and version unchanged).
- **Nothing reads the keyring.** The plan run keeps the version check's environment (`set_check_env`), never an agent's: no key, no `[agent_env]` variable. This plan does not change it.
- **Names, never values.** Whether agy's agents run on a key or on Google Cloud credentials is read from the names of `[agent_env]` and of the daemon's own variables (the adapter's `agent_process_env`, given a placeholder per name). agy's check resolves no secret.
- **The daemon's log** never holds a secret's value, a path, an account, or a line of agy's output: a plan run's refusal is logged by its kind (`AuthenticationFailed`, `NotSignedIn`), a check's end by the existing one word (`checked`, `unreadable`, `not run`). A new `Debug` follows that.
- **agy's log is never read.** agy's own log (the plan run's `--log-file`) says `You are not logged into Antigravity` early in every signed-in run, beside its sign-in through the keyring. So no reading keys on that string or on the log at all. The check reads the plan run's own output: its standard output (the limits table) and, for a run that failed, its standard error's tail and its output, for the two refusal strings alone (`refusal_of`).
- **The hold rules do not change** (`crates/server/src/sign_ins/hold_rules.rs`). agy's check ends `signed_in`, `unknown`, or (gone) `signed_out`, never `refused`; its `unknown` counts as `Found3::Unknown` and sets or lifts nothing (decision 159 (a)); a turn's refusal of agy holds as on `main`; a person's check that reads `signed_in` ends a turn's refusal; Try again ends it whatever is assigned (decision 345's addendum).
- **Codex stays parked.** `RowCheck::None` stays the check of a program this daemon cannot run (Codex). Nothing of `codex login status`.
- **Wire and storage.** No type, member, doc comment or route in `crates/core` changes (a doc comment on a schema type moves the schema's hash). `smithagents_core::PROTOCOL` stays the number on `main` (23). No migration: nothing new is stored, and a check's answer lives in memory as Claude Code's does.
- **No file under `crates/app`** is touched (D7 plan 2 builds the app beside this plan).
- **The sentences.** Every sentence a person reads is one of these, exactly (`agy` is the program's name; the first, the turn's and the hold's are on `main` already):

  | Case | State | Sentence |
  | --- | --- | --- |
  | `/usage` read, no sign-in variable of agy's named | `signed_in` | `Not assigned: the agents use the agy sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.` |
  | `/usage` read, a sign-in variable of agy's named (`GOOGLE_GEMINI_BASE_URL`) | `signed_in` | none |
  | `/usage` failed with agy's own refusal | `unknown` | `agy refused its sign-in when the daemon read its plan. Its turns say whether the agents' sign-in works.` |
  | `/usage`'s answer is kept because it may have cost a model turn (text but no line of its own, or past its limit) | `unknown` | `agy's last plan report could not be read and may have cost a model turn, so the daemon does not run it again until Check again, a new version of agy or a restart. Press Check again beside agy's plan note in Settings, Limits, to run it once, then Check now here.` |
  | a Gemini API key in effect (no run) | `unknown` | `A Gemini API key is assigned, and agy's /usage does not check one. agy's turns say whether it works.` |
  | Google Cloud credentials in effect (no run) | `unknown` | `Google Cloud credentials are assigned (AGY_ADC_AUTH), and agy's /usage does not check them. agy's turns say whether they work.` |
  | anything else `/usage` did, or no plan run | `unknown` | `agy's plan report could not be read, so the daemon cannot tell whether agy is signed in. Its turns say when it is not.` |
  | the plan run showed agy refusing its folder | `unknown` | `This agy does not take --gemini_dir, which SmithAgents needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it on this runtime, then Check again in Settings, Agent defaults.` |
  | agy not found | `unknown` | `agy was not found on the machine the daemon runs on.` |
  | agy turned off | `unknown` | `agy is turned off on this runtime (its plugin, agy, is disabled), so this agent cannot run until it is turned on again.` (`unusable_outcome`'s own, as on `main`) |
  | agy cannot run otherwise (too old, the guard) | `unknown` | the program status's own sentence (`Unusable::for_message`), e.g. under the guard `agy does not run here: this daemon was started with SMITHAGENTS_NO_PROGRAM_LOOKUP=1 and no --agy-bin (the repository sets that variable for everything cargo runs). Start it with SMITHAGENTS_NO_PROGRAM_LOOKUP=0 to run agy.` |
  | the choice `secrets`, no variable of agy's named (no run) | `signed_out` | `the sign-in assigned to agy cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.` |
  | a turn completed after the last check, nothing worse standing | `signed_in` | none, as on `main` (the app's line under the row says `The last turn, TIME, ran, so agy is signed in. It does not say with which account.`) |
  | a turn's refusal holds agy, the row checked | `refused` | `agy refused the agents' sign-in.` The hold's own sentence, `agy refused the agents' sign-in, so its agents wait. Sign it in again, then press Try again on its row in Sign-ins.`, is in the program's status and in a message refused while it stands; Sign-ins shows the held line, this row's sentence and Try again, and the intent its Waiting line, as for Claude Code. |

- **The words.** Sentences keep the vocabulary (Workspace, runtime; `crates/server/tests/vocabulary.rs` reads every line under `crates/server/src`, and the app's reads the guides). Guides and comments name no decision, plan, task, branch or review item; the one comment on `main` that names this plan (`sources.rs`, "Until A2 plan 4") is corrected in Task 4.
- **The repository is public:** no personal names, emails, tokens, home-directory paths, account names or private repository names; made-up values look made up (`made-up-inherited-key`).
- **Agents that build this never install system software** and never run a global `rustup update`.
- **A stand-in is a guarded script, warmed only through `smithagents_test_support::warm`.** `fake-agy` keeps its guard line first; a wrapper a test writes is made with `smithagents_test_support::shell_script` (which writes the guard).
- **The recordings** (`.superpowers/roadmap/recordings/agy/`) are never committed, copied or quoted. This plan reads none: its one new fixture is made by hand from `agy_stream_key_refused.jsonl`.
- **The lints.** The gate fails on every clippy lint except six that `main` does not meet yet (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`), counted as `clippy baseline warnings N`: this plan never raises N (each task's report gives N before and after). Code outside tests has no `.unwrap()` or `.expect()` (a lock: `.lock().unwrap_or_else(std::sync::PoisonError::into_inner)`), no `as` between integer types, a `# Errors` section on every public function returning a `Result`, and no function over about 100 lines: where a step adds to a long function it adds a helper and calls it. A test function may unwrap; a helper in a `tests/` file returns a `Result` or uses `unwrap_or_else(|e| panic!(…))`. `unsafe_code` is forbidden.
- **Exact names:** `programs::PlanRunAnswer::Refused`; `harness::agy_parser::refusal_of`; `harness::agy::{AgyCredential::{Login, Key, Adc}, credential_of, credential_by_names}`; `ProgramService::{agy_credential, runnable_held, plan_run_kept, plan_run_now}` (and the private `plan_run_with`, `held_or_checked` and `Kept::{YoungOrPinned, AnyAge, Pinned}`); `sign_ins::RowCheck::Agy`; `sign_ins::SignInSources::check_asked`; `sign_ins::agy::{KEY_ASSIGNED, ADC_ASSIGNED, PLAN_UNREAD, PLAN_PINNED, PLAN_REFUSED, before_run, run_outcome}`; `DaemonSources::check_agy` (private); `fake-agy`'s `FAKE_AGY_USAGE_STDERR` and its control files `usage_exit` and `usage_stderr`; the fixture `agy_stream_signed_out.jsonl`, whose one conversation id is `77777777-8888-4999-8aaa-bbbbbbbbbbbb`; the daemon tests' helpers `agys_checked_row` and `until_agys_hold`.
- **Where the tests are.** Unit tests sit in their module. The server's integration tests: `crates/server/tests/agy_harness.rs` (the plan run: `setup`, `with_usage`, `plan`, `common::logs::logs()`), `crates/server/tests/agy_fixtures.rs` (the fixtures and `fake-agy`: `run`, `text`, `STREAMS`, `shapes`), `crates/server/tests/programs.rs` (`PlanFx`, its wrapper's `control/` files, `Pin::{NoWindow, PastTheLimit}`, `PINNED`, `fx.later`). The real daemon's: `crates/smithagentsd/tests/daemon_process.rs` (`agy_stand_in`, `spawn_with_agy`, `agy_agent`, `send_turn`, `PATIENCE`, `POLL`).
- **Shared files.** Other builds may edit `crates/server/src/programs.rs`, `crates/server/tests/programs.rs`, `crates/smithagentsd/tests/daemon_process.rs`, `docs/sign-ins.md`, `docs/agent-programs.md` and `docs/limits.md`: every edit here is an addition in place at the function, test or paragraph a step names; nothing is reordered, renamed or reformatted beyond what a step says. When `main` moves while this is built, it is merged into the branch between tasks. **With E1 plan 6** (the app's agent programs) the code shares nothing; the guides do: `docs/agent-programs.md`'s "Not built yet" (whichever of the two plans merges second keeps Codex's check alone there), `docs/sign-ins.md`'s "Not built yet" and "When a program's sign-in fails" (adjacent paragraphs), and `docs/limits.md`'s Check again line under "What the app shows" (both edit it: the second to merge keeps both changes).

## Decisions made while planning

1. **Which checks run `/usage` (decision 354 and its addendum, after both pre-flights).** The checks nobody asked for (the start's, the interval's, a change's) are passive. They read the held answer of agy's commands' check **whatever its age** (`runnable_held`, and `plan_run_kept` through `held_or_checked`), checking agy's commands (`agy --version`) only when none is held (the daemon's start, or after agy's plugin is installed through SmithAgents, turned on or given settings, each of which forgets it); and they take the plan run's kept answer for that file and version **whatever its age** (`plan_run_kept`), making the run, as `plan_run` does, only when none is kept. So the one run beyond `main`'s and a person's is the first check after agy is installed through SmithAgents. A person's check (Check now, Check all, and the check after an assignment of agy: one run each, two when an assignment lands while the row is being checked) **never takes an answer kept because it is young, but takes a pinned one**, as every check does (`plan_run_now`, which reads agy's commands as `main` does); the pin is forgotten only as on `main` (Check again, a new agy file or version, a restart), and a check that takes it reads `PLAN_PINNED`, which names the way out. An agy refused for its own folder runs nothing either (`runnable` refuses it from that answer, at any age). This departs from the design, whose interval and change checks run `/usage` and whose check on request takes an answer under a minute old. Why: the brief says Check now runs it, and a kept answer can predate what the person just fixed (a refused turn's plan run, then a sign-in in a terminal); the owner agreed to a run at each daemon start, not one every 15 minutes on the login; a pinned answer may have cost a model turn (decision 262); whether `agy --version` touches the login is not recorded, so the checks nobody asked for run none of their own. Cost: an automatic check's reading is as old as the last run (the checked time says so, Decision 9); agy installed, updated or removed outside SmithAgents is seen by these checks only after a turn, Check again, a person's check or a restart; while pinned, a person's check changes nothing and cannot end a turn's refusal (Try again does, or Check again beside agy's plan note in Settings, Limits, then Check now); each person's check of agy's row is one `/usage` run; and a press that joins a check nobody asked for takes that check's answer, which may be a kept one from up to a minute before a refused turn, and can then end that turn's refusal without a run: at most one refused turn, which decision 159 already accepts.
2. **agy's refusal of `/usage` reads `unknown`, with a sentence of its own, never `refused`** (option (b) of the first pre-flight). `/usage`'s `API key not valid` or `authentication required` is `PlanRunAnswer::Refused`, and the row reads `unknown` with `PLAN_REFUSED`. The holds are what `refused` would give (`Found3::Unknown` either way: nothing set or lifted). The design's step 4 (anything but a readable exit 0 reads `unknown`), the wire's doc on `SignInState::Refused` (a turn's refusal, or a hold for one) and `docs/sign-ins.md`'s state table stay true, and nothing in `crates/core` changes. Cost: the row loses the state word `refused` and the card's "signed out" count in this case; its sentence says what agy did.
3. **The refusal is read only from a run that failed, and only from its own output.** On a non-zero exit, after `gemini_dir` (first, as on `main`): the standard error's tail, then the output read so far; an exit 0 with no line of `/usage`'s own stays a pinned `unknown`. agy's log file is never read: every signed-in run's log says it is not logged into Antigravity. Why: agy's documentation says a print run that is not signed in exits with an `authentication required` error; text at exit 0 may be a model's answer. Cost if wrong: a signed-out agy that exits 0 reads the pinned sentence until S1 is recorded.
4. **Google Cloud credentials (`AGY_ADC_AUTH`) count as a key does, with a sentence of their own.** The design says a check with `GEMINI_API_KEY` or `AGY_ADC_AUTH` in effect runs nothing and reads `unknown`; its one sentence names a Gemini API key, which would be false for the credentials, so they get the parallel sentence above (the key's and the could-not-read sentence are the design's, word for word). A key wins when both are in effect (it is what agy's turns are given `modelProvider` for). Any value but an empty one counts, `false` too, since what it says is not read. Cost if wrong: a daemon started with `AGY_ADC_AUTH=false` reads `unknown` and runs no `/usage`.
5. **The key and the credentials are read by the adapter's own reading of names** (`credential_by_names`, through `agent_process_env`), in a new `ProgramService::agy_credential`, never from the row's variables. Why: a key the daemon inherited reaches agy's agents unless `[agent_env]` assigns agy a sign-in, and the check must agree with the turns. A service given no names (only tests build one) is taken as on the login. Cost if wrong: none in the daemon, which always gives the names.
6. **agy's check resolves no secret.** `gone` is read from the stored choice and the names (the choice `secrets`, no variable of agy's named), and the key is read from names, so the design's `The assigned sign-in cannot be read: …` never reads for agy. Why: the plan run uses no agent environment, and resolving would run commands and read values for nothing. Cost if wrong: a named key that does not resolve reads the key's `unknown`; a turn's start says it cannot be read.
7. **A turn that ran keeps `main`'s row: `signed_in` with no sentence of its own.** The design's `PROGRAM's last turn ran, so it is signed in. It does not say with which account.` is already the app's line under the row (`last_turn_line`, from the row's `last_turn`), and `apply_turn` is shared with Claude Code, so putting it in the row's message would show it twice and change Claude Code's row too. `apply_turn` does not change; the row is the latest of its check and its turn, as Claude Code's is. Cost if wrong: a client other than the app shows no sentence for such a row until it reads `last_turn`.
8. **Once agy's row is checked, a turn's refusal reads on the row as Claude Code's does**: `agy refused the agents' sign-in.` (`merge_agents`, unchanged). The hold's own sentence stays in the program's status and in a message refused while it stands; Sign-ins shows the held line, the row's sentence and Try again, and the intent its Waiting line, as for Claude Code. The two daemon tests that read the hold's sentence on agy's row change with it (Task 4).
9. **A check's time is when what it read was made.** A check that read a plan run takes that run's end (`PlanRun.at`, the program service's clock, the system's in the daemon): for a kept answer that is the kept run's end, not now; for a run the check made, just now. A check that runs nothing else (a key, credentials, gone, a program that cannot run) is now. Cost: a row read from an old kept answer says it was checked as long ago as that run, though a check just took it, so its checked time can be older than the check before it (one that ran nothing, stamped now), or than a refused turn; that is the age of what it says, and a turn that ran after that run wins on the row unless a hold stands (`apply_turn` compares the times).
10. **`SignInSources::check_asked` is a default method**, which calls `check`, rather than a new parameter of `check`: the two test sources (`mod.rs`' `Fake`, `tests/sign_ins_api.rs`' `FakeSources`) and `tests/sign_in_plugins.rs`' direct call keep compiling, and only the daemon's sources read who asked. Cost if wrong: a later source that reads a person's check otherwise must override it.
11. **The signed-out turn fixture is made by hand** from `agy_stream_key_refused.jsonl`, with the result's error `authentication required` (the documented spelling; never recorded). Cost if wrong: if S1 shows another spelling, the fixture, `refusal_of` and their tests change, and nothing else.

## Real runs needed

**S1. What `agy -p /usage` prints when agy is signed out.** Needs the owner's word: agy keeps one login per macOS user, in the keyring, shared by every folder, every daemon of that user, the owner's own agy and Antigravity's app, so signing agy out signs all of them out until the owner signs in again in a browser. Made by the coordinator under decision 141 (never by a test or a subagent): in a terminal, `agy`, then `/logout`, then quit; then the plan run's own command line as R3 ran it (`agy --gemini_dir <a new empty folder> --log-file <file> -p /usage` under `env -i` with only the check's variables, from a second new empty folder, stdin closed, stopped at 15 seconds); keep its exit status and the shape of its standard output and standard error (through `show.py`, the raw files never committed; its log is not what the check reads, and says it is not logged into Antigravity whether or not it is); then sign agy in again (`agy` once in a terminal). A run that only hides the keyring (no session variables) is not the same answer and is not taken for it. What it decides: a non-zero exit with `authentication required` on either stream changes nothing; any other answer changes `answer_of_end`'s reading (and `refusal_of` with the turn's reading, if the spelling differs), their tests, the fixture of Decision 11 and the guides' line. It gates nothing: until it, such a run reads `unknown`.

## Carried, not built here

- Codex's check (`codex login status`), its readings and its own-folder sign-out: E1 plan 7 (parked), then the plan that builds its sign-in.
- The re-check after a part-way logout (A2 plan 2 Task 12's minor 6): a Claude Code sign-out item, left on the carried list.
- agy's shared sign-in sentence: the app's (E1 plan 6).
- Noticed while planning, for E1: agy's plan hold counts only a key as not the login (`AgyKeyUse::on_key`), so a runtime whose agy runs on Google Cloud credentials can be held by the stored login's spent window. Not changed here.

## Numbers

- **The wire does not change.** `SignInState` already has `unknown`, `signed_in` and `signed_out`; `TurnFound` has `ran`; `RowCheck`, `PlanRunAnswer` and `AgyCredential` are the daemon's own. `PROTOCOL` stays 23, the number on `main`.
- **No migration.** Nothing new is stored (`0016` is reserved for B2 and `0017` is unused; neither is taken).

## Review Focus

1. **Check now right after signing agy in again.** A refused turn's plan run kept agy's refusal for its minute; the person signs agy in in a terminal and presses Check now at once: `/usage` runs anew (the refusal was kept because it was young, not pinned), the row reads `signed_in` and the turn's `refused` hold ends. Task 5, `check_now_after_signing_in_again_ends_a_turns_refusal`.
2. **A signed-out agy prints something never recorded.** An exit 0 with nothing and a failure that names neither refusal read the could-not-read sentence; an exit 0 with other text and a run past its limit read the pinned sentence; agy's own refusal reads its sentence; each is `unknown`, never `signed_out` or `refused`, and holds nothing. Task 4, `whatever_else_usage_prints_reads_unknown_never_signed_out` and `agys_own_refusal_of_usage_reads_unknown_and_holds_nothing`.
3. **A key only in the daemon's own environment.** An inherited `GEMINI_API_KEY` reaches agy's agents, so the check runs nothing and reads the key's sentence; once `[agent_env]` assigns agy a sign-in variable, the inherited key is dropped and `/usage` runs. Task 4, `an_inherited_key_runs_no_usage_until_agent_env_assigns_agy`.
4. **A pinned `/usage`, and the way out, to the end.** An answer that may have cost a model turn is never run again by any check, Check now included: the row names the way out; Check again runs `/usage` once; Check now then reads `signed_in` and ends a turn's refusal. Task 5, `a_pinned_answer_waits_for_check_again_then_check_now_reads`.
5. **No new run in the background, and a press that joins.** The start's, the interval's and a change's checks run no `/usage` while an answer is kept, however old, and move no plan window (Task 4, `the_checks_nobody_asked_for_run_no_usage_while_an_answer_is_kept`; `the_checks_nobody_asked_for_check_no_version_while_one_is_held`, counting `agy --version` too, and the one run after an install; Task 5, `only_a_persons_check_is_asked_as_a_persons`, that the schedule's checks are never a person's); Check now during the start's check joins it, one run (Task 5, `check_now_during_the_start_check_joins_it`).

---

### Task 1: agy's plan run reads its own refusal of a sign-in

**Files:**
- Modify: `crates/server/src/harness/agy_parser.rs` (a `refusal_of`, called where a turn's result error is read today)
- Modify: `crates/server/src/programs.rs` (`PlanRunAnswer::Refused` and its doc)
- Modify: `crates/server/src/harness/agy_usage.rs` (`answer_of_end`, `log_answer`)
- Modify: `crates/server/tests/bin/fake-agy` (its header; the `/usage` branch)
- Create: `crates/server/tests/fixtures/agy_stream_signed_out.jsonl`
- Test: `crates/server/tests/agy_harness.rs`, `crates/server/tests/agy_fixtures.rs`

**Interfaces:**
- Consumes: `harness::Refusal::{AuthenticationFailed, NotSignedIn}`; `harness::run::Ended::{status, stdout, tail}`; `agy_usage::kept`.
- Produces:
  ```rust
  // crate::harness::agy_parser
  /// agy's own refusal of its sign-in in an error's text: `API key not valid`
  /// (a key it refused) is `AuthenticationFailed`, `authentication required`
  /// (no sign-in) is `NotSignedIn`; anything else is none. The one reading of
  /// a turn's error result and of a plan run that failed.
  pub(crate) fn refusal_of(error: &str) -> Option<Refusal>;

  // crate::programs
  pub enum PlanRunAnswer {
      Read(Vec<RateLimitReading>),
      RefusesOwnFolder,
      /// A non-zero exit whose standard error, else its output, holds agy's
      /// own refusal of its sign-in (`refusal_of`). Not pinned: a refusal is
      /// no model turn. Its text is never kept.
      Refused(Refusal),
      Unknown { pinned: bool },
  }
  ```
  `fake-agy`: `FAKE_AGY_USAGE_STDERR`, text `-p /usage` writes to standard error (one line) after its output; in `FAKE_AGY_CONTROL_DIR`, `usage_exit` (its trimmed content overrides `FAKE_AGY_USAGE_EXIT`) and `usage_stderr` (its content overrides `FAKE_AGY_USAGE_STDERR`), read again at each run.

- [ ] **Step 1: Write the failing tests.**
  In `crates/server/tests/agy_fixtures.rs` (its `run(dir, args, env)`):
  ```rust
  #[test]
  fn fake_agy_writes_usages_standard_error_and_takes_its_controls() {
      let dir = tempfile::tempdir().unwrap();
      let args = ["-p", "/usage"];
      let out = run(dir.path(), &args, &[
          ("FAKE_AGY_USAGE", "/dev/null"),
          ("FAKE_AGY_USAGE_STDERR", "error: authentication required"),
          ("FAKE_AGY_USAGE_EXIT", "1"),
      ]);
      assert_eq!(out.status.code(), Some(1));
      assert_eq!(out.stdout, b"");
      assert_eq!(out.stderr, b"error: authentication required\n");
      // The control folder overrides both, read again at each run.
      let control = dir.path().join("control");
      std::fs::create_dir(&control).unwrap();
      std::fs::write(control.join("usage_exit"), "0\n").unwrap();
      std::fs::write(control.join("usage_stderr"), "made-up text").unwrap();
      let controlled = [("FAKE_AGY_CONTROL_DIR", text(&control)), ("FAKE_AGY_USAGE_EXIT", "1")];
      let out = run(dir.path(), &args, &controlled);
      assert_eq!((out.status.code(), out.stderr.as_slice()), (Some(0), &b"made-up text\n"[..]));
  }
  ```
  `STREAMS` (`[(&str, &str); 9]` on `main`) becomes `[(&str, &str); 10]` and gains `("agy_stream_signed_out.jsonl", "77777777-8888-4999-8aaa-bbbbbbbbbbbb")`, with a comment: made by hand from the key-refused fixture, since a signed-out agy was never recorded, and `authentication required` is the spelling agy's documentation gives. `each_fixture_has_the_shape_the_parser_tests_read` gains `assert_eq!(shapes("agy_stream_signed_out.jsonl"), shapes("agy_stream_key_refused.jsonl"));`.

  In `crates/server/tests/agy_harness.rs`:
  ```rust
  #[tokio::test]
  async fn a_usage_that_fails_with_agys_refusal_reads_it() {
      let cases = [
          ("error: authentication required", "1", Refusal::NotSignedIn),
          ("error: Error 400, Message: API key not valid. Please pass a valid API key.", "3", Refusal::AuthenticationFailed),
      ];
      for (stderr, exit, want) in cases {
          let env = setup(&[("FAKE_AGY_USAGE", "/dev/null"), ("FAKE_AGY_USAGE_STDERR", stderr), ("FAKE_AGY_USAGE_EXIT", exit)]);
          assert_eq!(plan(&env, RUN_LIMIT).await, PlanRunAnswer::Refused(want), "{stderr}");
      }
  }

  #[tokio::test]
  async fn a_refusal_on_a_failed_usages_output_reads_too_but_not_at_exit_0() {
      // A file of `authentication required\n`, as `with_usage` makes one.
      let (env, _usage) = with_usage_and(&[("FAKE_AGY_USAGE_EXIT", "1")], "authentication required\n");
      assert_eq!(plan(&env, RUN_LIMIT).await, PlanRunAnswer::Refused(Refusal::NotSignedIn));
      let (env, _usage) = with_usage("authentication required\n");
      assert_eq!(plan(&env, RUN_LIMIT).await, PlanRunAnswer::Unknown { pinned: true }, "exit 0: maybe a model's answer");
  }

  #[tokio::test]
  async fn agys_not_logged_in_line_is_never_a_reading() {
      // agy's log says this in every signed-in run: nothing reads it.
      let line = "You are not logged into Antigravity";
      let env = setup(&[("FAKE_AGY_USAGE_STDERR", line)]);
      let got = plan(&env, RUN_LIMIT).await;
      assert!(matches!(&got, PlanRunAnswer::Read(readings) if readings.len() == 4), "{got:?}");
      let env = setup(&[("FAKE_AGY_USAGE", "/dev/null"), ("FAKE_AGY_USAGE_STDERR", line), ("FAKE_AGY_USAGE_EXIT", "1")]);
      assert_eq!(plan(&env, RUN_LIMIT).await, PlanRunAnswer::Unknown { pinned: false });
  }

  #[tokio::test]
  async fn a_failure_that_names_neither_refusal_is_unknown() {
      let env = setup(&[("FAKE_AGY_USAGE", "/dev/null"), ("FAKE_AGY_USAGE_STDERR", "error: made-up failure"), ("FAKE_AGY_USAGE_EXIT", "1")]);
      assert_eq!(plan(&env, RUN_LIMIT).await, PlanRunAnswer::Unknown { pinned: false });
  }

  #[tokio::test]
  async fn a_refused_plan_run_logs_its_kind_and_none_of_its_text() {
      let logs = common::logs::logs();
      let env = setup(&[("FAKE_AGY_USAGE", "/dev/null"), ("FAKE_AGY_USAGE_STDERR", "error: authentication required (made-up-trail-5ecret)"), ("FAKE_AGY_USAGE_EXIT", "1")]);
      assert_eq!(plan(&env, RUN_LIMIT).await, PlanRunAnswer::Refused(Refusal::NotSignedIn));
      let text = logs.text();
      assert!(!logs.lines_with(&["agy refused its sign-in", "NotSignedIn"]).is_empty(), "the kind is logged");
      assert!(!text.contains("made-up-trail-5ecret"), "no text of agy's");
  }

  #[tokio::test]
  async fn a_signed_out_turn_reads_not_signed_in() {
      let (name, value) = fixture("agy_stream_signed_out.jsonl");
      let env = setup(&[(name, &value), ("FAKE_AGY_EXIT", "1")]);
      let got = run(&env, req(&env, "hello")).await;
      // As `a_refused_turn_fails_with_its_one_line` reads the key's refusal.
      let at = |wanted: fn(&HarnessEvent) -> bool| {
          got.iter().position(wanted).unwrap_or_else(|| panic!("an event is missing from {got:?}"))
      };
      let refusal = at(|e| matches!(e, HarnessEvent::Refusal(Refusal::NotSignedIn)));
      let completed = at(|e| matches!(e, HarnessEvent::TurnCompleted { is_error: true, .. }));
      assert!(refusal < completed, "{got:?}");
  }
  ```
  `with_usage_and(extra, text)` is `with_usage` with `extra` added to `setup`'s variables (`with_usage` becomes `with_usage_and(&[], text)`).

- [ ] **Step 2: Run them to see them fail.**
  Run: `cargo test -p smithagents-server --test agy_harness -- refus signed_out neither not_logged_in` and `cargo test -p smithagents-server --test agy_fixtures`
  Expected: FAIL (`PlanRunAnswer::Refused` does not exist; the fixture and the variable are not there).

- [ ] **Step 3: Implement.**
  - The fixture: `agy_stream_key_refused.jsonl`'s four lines, its conversation id replaced by `77777777-8888-4999-8aaa-bbbbbbbbbbbb` everywhere, and the result's `error` replaced by `authentication required`; nothing else. Read it again before committing it.
  - `fake-agy`: in the header's list, `FAKE_AGY_USAGE_STDERR` beside the other `FAKE_AGY_USAGE_*` lines, `FAKE_AGY_STDERR`'s line saying it is a turn's, and the control folder's line naming `usage_exit` and `usage_stderr`. In the `/usage` branch, after the output is printed (and after its sleep, if any), the standard error text (the control file's content when that file is there, else the variable's) is written with one line break when not empty, then the branch exits with the control file's trimmed `usage_exit` when that file is there, else `FAKE_AGY_USAGE_EXIT`, else 0.
  - `refusal_of` in `agy_parser.rs`, and the result's reading there calls it (`if let Some(refusal) = refusal_of(&error) { events.push(HarnessEvent::Refusal(refusal)); }`), so both readings are one.
  - `PlanRunAnswer::Refused(Refusal)` with the doc above; `Refusal` is `crate::harness::Refusal` (it derives `Debug`, `Clone`, `Copy` and `PartialEq`, as `PlanRunAnswer` needs). The one exhaustive `match` on `PlanRunAnswer` is `log_answer`'s (below). The other sites in `programs.rs` stay as they are, and each is right for a refusal: `record_plan_readings`' `if let PlanRunAnswer::Read(..)` (a refusal records no reading), the three `matches!(.., PlanRunAnswer::Unknown { pinned: true })` (a refusal is not pinned: `plan_run` takes it again only within its minute, the row's checks nobody asked for at any age (Task 4) and a person's check never (Task 5), and it never sets the plan note), and the status's `== PlanRunAnswer::RefusesOwnFolder` (a refusal is not the folder's).
  - `answer_of_end`'s failed arm, which reads the output before `Ended::tail(mut self)` takes the value:
    ```rust
    Ok(ended) => {
        let on_output = refusal_of(kept(&ended.stdout));
        let tail = ended.tail().await;
        if tail.contains("gemini_dir") {
            PlanRunAnswer::RefusesOwnFolder
        } else if let Some(refusal) = refusal_of(&tail).or(on_output) {
            PlanRunAnswer::Refused(refusal)
        } else {
            PlanRunAnswer::Unknown { pinned: false }
        }
    }
    ```
    Exit 0 and the timeout are as on `main`. It reads the standard error's tail and `ended.stdout` alone, never the run's `--log-file`, and `refusal_of` matches its two strings alone.
  - `log_answer`: `PlanRunAnswer::Refused(refusal) => tracing::debug!(refusal = ?refusal, "agy's plan run: agy refused its sign-in")`.

- [ ] **Step 4: Run the tests.**
  Run: the commands of Step 2, then `cargo test -p smithagents-server --test agy_harness --test programs` and `cargo test -p smithagents-server --lib harness`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit.**
  The builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of `smithagents-server` (decision 136). The full check, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judged by `cargo test exit 0` and the three other exits (read every `… exit` line), never by pass counts.
  ```bash
  git add crates/server/src/harness/agy_parser.rs crates/server/src/harness/agy_usage.rs crates/server/src/programs.rs crates/server/tests/bin/fake-agy crates/server/tests/fixtures/agy_stream_signed_out.jsonl crates/server/tests/agy_harness.rs crates/server/tests/agy_fixtures.rs
  git commit -m "feat(server): agy's plan run reads agy's own refusal of its sign-in"
  ```

---

### Task 2: agy's credential, read from the names

**Files:**
- Modify: `crates/server/src/harness/agy.rs` (`AgyCredential`, `credential_of`, `credential_by_names`; `on_key_by_names` through them; a private `ADC_VARIABLE`)
- Modify: `crates/server/src/programs.rs` (`agy_credential`; `record_key_by_names` reads through the same private helper)
- Test: `crates/server/src/harness/agy.rs` (its `tests` module), `crates/server/tests/programs.rs`

**Interfaces:**
- Consumes: `agent_process_env`, `runs_on_key`, `on_key_by_names` (`harness::agy`); `AgentEnvNames { secrets, inherited }`, `self.rules`, `provider.fixed_env()` (`programs.rs`).
- Produces:
  ```rust
  // crate::harness::agy
  /// What agy's agents sign in with, read from an agy run's environment.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum AgyCredential {
      /// Its stored login (the keyring's): neither of the others.
      Login,
      /// A Gemini API key: `GEMINI_API_KEY` with a value (`runs_on_key`).
      Key,
      /// The machine's Google Cloud credentials: `AGY_ADC_AUTH` with any
      /// value but an empty one, and no key.
      Adc,
  }
  pub fn credential_of(env: &[(OsString, OsString)]) -> AgyCredential;
  /// `credential_of` of `agent_process_env` over `inherited` and `names`, as
  /// `on_key_by_names` reads it; nothing resolved.
  pub fn credential_by_names(
      inherited: &[(OsString, OsString)],
      names: &[String],
      rules: &SignInRules,
      fixed: &[(String, String)],
  ) -> AgyCredential;

  // crate::programs::ProgramService
  /// What agy's agents sign in with now, read from the names of
  /// `[agent_env]` and the daemon's own variables (`credential_by_names`):
  /// the reading the key note is written from, made afresh and written
  /// nowhere. `None` without those names (`with_agent_env_names`) or agy's
  /// provider.
  pub async fn agy_credential(&self) -> Option<AgyCredential>;
  ```
  `on_key_by_names` keeps its signature and answers `credential_by_names(…) == AgyCredential::Key`.

- [ ] **Step 1: Write the failing tests.**
  In `harness/agy.rs`' tests (beside `on_key_by_names_is_the_adapters_answer`, with its `agy_rules`, `os` and `fixed`):
  ```rust
  #[test]
  fn credential_of_reads_a_key_then_cloud_credentials_then_the_login() {
      assert_eq!(credential_of(&os(&[("PATH", "/usr/bin")])), AgyCredential::Login);
      assert_eq!(credential_of(&os(&[("AGY_ADC_AUTH", "true")])), AgyCredential::Adc);
      assert_eq!(credential_of(&os(&[("AGY_ADC_AUTH", "true"), ("GEMINI_API_KEY", "made-up-key")])), AgyCredential::Key);
      assert_eq!(credential_of(&os(&[("AGY_ADC_AUTH", "false")])), AgyCredential::Adc, "any value but an empty one");
      assert_eq!(credential_of(&os(&[("GEMINI_API_KEY", ""), ("AGY_ADC_AUTH", "")])), AgyCredential::Login);
  }

  #[test]
  fn credential_by_names_is_the_adapters_answer() {
      let rules = agy_rules();
      let names = |names: &[&str]| -> Vec<String> { names.iter().map(|n| (*n).to_owned()).collect() };
      let inherited = os(&[("PATH", "/usr/bin"), ("AGY_ADC_AUTH", "true")]);
      assert_eq!(credential_by_names(&inherited, &[], &rules, &fixed()), AgyCredential::Adc);
      assert_eq!(credential_by_names(&os(&[("PATH", "/usr/bin")]), &names(&["AGY_ADC_AUTH"]), &rules, &fixed()), AgyCredential::Adc);
      // A variable agy's rule assigns drops the inherited ones.
      assert_eq!(credential_by_names(&inherited, &names(&["GOOGLE_GEMINI_BASE_URL"]), &rules, &fixed()), AgyCredential::Login);
      assert_eq!(credential_by_names(&inherited, &names(&["GEMINI_API_KEY"]), &rules, &fixed()), AgyCredential::Key);
  }
  ```
  In `crates/server/tests/programs.rs` (after the plan-run tests, with `PlanFx`):
  ```rust
  #[tokio::test]
  async fn agys_credential_is_read_from_the_names_now() {
      assert_eq!(PlanFx::new(&[]).await.service.agy_credential().await, None, "no names given");
      let fx = PlanFx::with_names(&[], &[]).await;
      assert_eq!(fx.service.agy_credential().await, Some(AgyCredential::Login));
      fx.name_the_key().await;
      assert_eq!(fx.service.agy_credential().await, Some(AgyCredential::Key), "read now, with no event");
      assert_eq!(fx.service.agy_key_use().on_key(), None, "read, never written");
      let fx = PlanFx::with_names(&[], &[("AGY_ADC_AUTH", "true")]).await;
      assert_eq!(fx.service.agy_credential().await, Some(AgyCredential::Adc));
      let fx = PlanFx::with_names(&[], &[("AGY_ADC_AUTH", "true"), ("GEMINI_API_KEY", "made-up-inherited-key")]).await;
      assert_eq!(fx.service.agy_credential().await, Some(AgyCredential::Key), "a key wins");
  }
  ```

- [ ] **Step 2: Run them to see them fail.**
  Run: `cargo test -p smithagents-server --lib harness::agy` and `cargo test -p smithagents-server --test programs -- credential`
  Expected: FAIL (`AgyCredential` does not exist).

- [ ] **Step 3: Implement.** `credential_of`: `Key` when `runs_on_key(env)`, else `Adc` when `AGY_ADC_AUTH` has a value that is not empty (any such value, `false` too), else `Login`. `credential_by_names`: `on_key_by_names`' body with `credential_of` in place of `runs_on_key`. In `programs.rs`, a private `async fn credential_by_names_now(&self) -> Option<AgyCredential>` holds what `record_key_by_names` reads today (the names of the secrets overview's `agent_env`, the inherited variables, `self.rules`, agy's provider's `fixed_env()`); `agy_credential` returns it, and `record_key_by_names` takes the `key_names` lock first, as on `main`, then calls `credential_by_names_now` and records `credential == AgyCredential::Key`, so an answer read before a change never lands after it. Its debug line stays the answer alone.

- [ ] **Step 4: Run the tests.**
  Run: the commands of Step 2, then `cargo test -p smithagents-server --test programs`
  Expected: PASS (`on_key_by_names_is_the_adapters_answer` and the key-use tests of `programs.rs` unchanged and passing).

- [ ] **Step 5: The full check, then commit.**
  The builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates the task touches (decision 136). The full check, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judged by `cargo test exit 0` and the three other exits (read every `… exit` line), never by pass counts.
  ```bash
  git add crates/server/src/harness/agy.rs crates/server/src/programs.rs crates/server/tests/programs.rs
  git commit -m "feat(server): agy's credential is read from the names, Google Cloud credentials too"
  ```

---

### Task 3: What agy's check says: its states and sentences

**Files:**
- Create: `crates/server/src/sign_ins/agy.rs` (`pub mod agy;` in `crates/server/src/sign_ins/mod.rs`, beside `pub mod claude;`)
- Modify: `crates/server/src/sign_ins/claude.rs` (`unusable_outcome` names the unusable program)
- Test: the `tests` modules of those two files

**Interfaces:**
- Consumes: `Checked { state, message, at, readings }` (`sign_ins`, `PartialEq`); `PlanRun { answer, at }` and `PlanRunAnswer` (Task 1); `AgyCredential` (Task 2); `program_hold::hold_sentence(program, reason, owned)`; `rows::not_assigned(program) -> String`; `Unusable::{program, for_message, RefusesOwnFolder}`.
- Produces:
  ```rust
  // crate::sign_ins::agy
  pub const KEY_ASSIGNED: &str = "A Gemini API key is assigned, and agy's /usage does not check one. agy's turns say whether it works.";
  pub const ADC_ASSIGNED: &str = "Google Cloud credentials are assigned (AGY_ADC_AUTH), and agy's /usage does not check them. agy's turns say whether they work.";
  pub const PLAN_UNREAD: &str = "agy's plan report could not be read, so the daemon cannot tell whether agy is signed in. Its turns say when it is not.";
  pub const PLAN_PINNED: &str = "agy's last plan report could not be read and may have cost a model turn, so the daemon does not run it again until Check again, a new version of agy or a restart. Press Check again beside agy's plan note in Settings, Limits, to run it once, then Check now here.";
  pub const PLAN_REFUSED: &str = "agy refused its sign-in when the daemon read its plan. Its turns say whether the agents' sign-in works.";
  /// The end of agy's check when no plan run is to be read: `gone` (the
  /// choice `secrets` with no variable of agy's named) is `signed_out` with
  /// the `gone` hold's sentence; a Gemini API key in effect, `unknown` with
  /// `KEY_ASSIGNED`; Google Cloud credentials, `unknown` with
  /// `ADC_ASSIGNED`. `None`: the stored login, or nothing known of the names.
  pub fn before_run(gone: bool, credential: Option<AgyCredential>, at: DateTime<Utc>) -> Option<Checked>;
  /// What a plan run says of agy's sign-in (`None`: no plan run could be
  /// had), checked at the run's end (`now` without one). `named`:
  /// `[agent_env]` names a sign-in variable of agy's. Never `signed_out` or
  /// `refused`: a signed-out agy was never recorded, and a refusal of
  /// `/usage` holds nothing.
  pub fn run_outcome(run: Option<&PlanRun>, named: bool, now: DateTime<Utc>) -> Checked;
  ```
  `before_run`'s `gone` is `hold_sentence(AgentProgram::Agy, HoldReason::Gone, true)`, as `claude::gone_outcome` makes Claude Code's. `run_outcome`, by the run's answer: `Read(_)` is `signed_in` with `not_assigned(Agy)` when not `named`, else no sentence; `Refused(_)` is `unknown` with `PLAN_REFUSED`; `RefusesOwnFolder` is `unknown` with `Unusable::RefusesOwnFolder { program: Agy }.for_message()`; `Unknown { pinned: true }` is `unknown` with `PLAN_PINNED`; `Unknown { pinned: false }` and no run are `unknown` with `PLAN_UNREAD`. Its `at` is the run's `at` (a kept answer's is the kept run's end), else `now`. Every `Checked` here has `readings: None` (agy's output names no account).

- [ ] **Step 1: Write the failing tests.** In `sign_ins/agy.rs`' tests (`at()` a fixed time, as `claude.rs`' tests make one):
  ```rust
  const GONE: &str = "the sign-in assigned to agy cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.";
  const NOT_ASSIGNED: &str = "Not assigned: the agents use the agy sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.";
  const OWN_FOLDER: &str = "This agy does not take --gemini_dir, which SmithAgents needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it on this runtime, then Check again in Settings, Agent defaults.";

  fn said(checked: &Checked) -> (SignInState, Option<&str>) {
      (checked.state, checked.message.as_deref())
  }

  #[test]
  fn the_sentences_are_these() {
      assert_eq!(KEY_ASSIGNED, "A Gemini API key is assigned, and agy's /usage does not check one. agy's turns say whether it works.");
      assert_eq!(ADC_ASSIGNED, "Google Cloud credentials are assigned (AGY_ADC_AUTH), and agy's /usage does not check them. agy's turns say whether they work.");
      assert_eq!(PLAN_UNREAD, "agy's plan report could not be read, so the daemon cannot tell whether agy is signed in. Its turns say when it is not.");
      assert_eq!(PLAN_PINNED, "agy's last plan report could not be read and may have cost a model turn, so the daemon does not run it again until Check again, a new version of agy or a restart. Press Check again beside agy's plan note in Settings, Limits, to run it once, then Check now here.");
      assert_eq!(PLAN_REFUSED, "agy refused its sign-in when the daemon read its plan. Its turns say whether the agents' sign-in works.");
  }

  #[test]
  fn nothing_runs_when_gone_or_on_a_key_or_cloud_credentials() {
      assert_eq!(said(&before_run(true, Some(AgyCredential::Login), at()).unwrap()), (SignInState::SignedOut, Some(GONE)));
      assert_eq!(said(&before_run(true, Some(AgyCredential::Key), at()).unwrap()), (SignInState::SignedOut, Some(GONE)), "gone first");
      assert_eq!(said(&before_run(false, Some(AgyCredential::Key), at()).unwrap()), (SignInState::Unknown, Some(KEY_ASSIGNED)));
      assert_eq!(said(&before_run(false, Some(AgyCredential::Adc), at()).unwrap()), (SignInState::Unknown, Some(ADC_ASSIGNED)));
      assert_eq!(before_run(false, Some(AgyCredential::Login), at()), None);
      assert_eq!(before_run(false, None, at()), None);
  }

  /// A run of `answer` that ended a minute before `at()`.
  fn ran(answer: PlanRunAnswer) -> PlanRun {
      PlanRun { answer, at: at() - chrono::TimeDelta::minutes(1) }
  }

  #[test]
  fn a_plan_run_reads_signed_in_or_says_why_it_cannot_tell() {
      let read = ran(PlanRunAnswer::Read(vec![]));
      assert_eq!(said(&run_outcome(Some(&read), false, at())), (SignInState::SignedIn, Some(NOT_ASSIGNED)));
      assert_eq!(said(&run_outcome(Some(&read), true, at())), (SignInState::SignedIn, None));
      for refusal in [Refusal::NotSignedIn, Refusal::AuthenticationFailed] {
          let refused = ran(PlanRunAnswer::Refused(refusal));
          assert_eq!(said(&run_outcome(Some(&refused), false, at())), (SignInState::Unknown, Some(PLAN_REFUSED)));
      }
      let own_folder = ran(PlanRunAnswer::RefusesOwnFolder);
      assert_eq!(said(&run_outcome(Some(&own_folder), false, at())), (SignInState::Unknown, Some(OWN_FOLDER)));
      let pinned = ran(PlanRunAnswer::Unknown { pinned: true });
      assert_eq!(said(&run_outcome(Some(&pinned), false, at())), (SignInState::Unknown, Some(PLAN_PINNED)));
      let unread = ran(PlanRunAnswer::Unknown { pinned: false });
      assert_eq!(said(&run_outcome(Some(&unread), false, at())), (SignInState::Unknown, Some(PLAN_UNREAD)));
      assert_eq!(said(&run_outcome(None, false, at())), (SignInState::Unknown, Some(PLAN_UNREAD)));
  }

  #[test]
  fn a_check_is_as_old_as_the_run_it_read() {
      let kept = ran(PlanRunAnswer::Read(vec![]));
      assert_eq!(run_outcome(Some(&kept), false, at()).at, at() - chrono::TimeDelta::minutes(1));
      assert_eq!(run_outcome(None, false, at()).at, at());
  }

  #[test]
  fn no_answer_reads_signed_out_or_refused_or_names_an_account() {
      let answers = [
          PlanRunAnswer::Read(vec![]),
          PlanRunAnswer::Refused(Refusal::NotSignedIn),
          PlanRunAnswer::RefusesOwnFolder,
          PlanRunAnswer::Unknown { pinned: true },
          PlanRunAnswer::Unknown { pinned: false },
      ];
      let runs: Vec<PlanRun> = answers.into_iter().map(ran).collect();
      for run in runs.iter().map(Some).chain([None]) {
          for named in [false, true] {
              let checked = run_outcome(run, named, at());
              assert!(!matches!(checked.state, SignInState::SignedOut | SignInState::Refused), "{run:?}");
              assert_eq!(checked.readings, None);
          }
      }
  }
  ```
  In `claude.rs`' tests:
  ```rust
  #[test]
  fn a_program_not_found_is_named() {
      for (program, command, want) in [
          (AgentProgram::Agy, "agy", "agy was not found on the machine the daemon runs on."),
          (AgentProgram::ClaudeCode, "claude", "Claude Code was not found on the machine the daemon runs on."),
      ] {
          let missing = Unusable::Missing { program, why: MissingWhy::NotFound { command: command.into(), installable: true, install_url: None } };
          assert_eq!(unusable_outcome(&missing, at()).message.as_deref(), Some(want));
      }
  }
  ```

- [ ] **Step 2: Run them to see them fail.**
  Run: `cargo test -p smithagents-server --lib sign_ins`
  Expected: FAIL (`sign_ins::agy` does not exist; agy's not-found sentence names Claude Code).

- [ ] **Step 3: Implement** the module, its doc (agy's sign-in check, read from the plan run the program service makes with the version check's environment, so it reads agy's stored login and never a key; pure: it runs and reads nothing), and in `unusable_outcome` `not_found_sentence(unusable.program())` in place of `not_found_sentence(AgentProgram::ClaudeCode)`.

- [ ] **Step 4: Run the tests.**
  Run: `cargo test -p smithagents-server --lib sign_ins`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit.**
  The builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates the task touches (decision 136). The full check, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judged by `cargo test exit 0` and the three other exits (read every `… exit` line), never by pass counts.
  ```bash
  git add crates/server/src/sign_ins
  git commit -m "feat(server): what agy's sign-in check says, state by state"
  ```

---

### Task 4: agy's row is checked by its plan run

**Files:**
- Modify: `crates/server/src/sign_ins/mod.rs` (`RowCheck::Agy` and `RowCheck::None`'s doc; `reconcile_every_row`'s comments; the tests' `assigned_row`, `secrets_updated_holds_and_lifts_gone_for_every_agents_row_checked_or_not` and two new tests)
- Modify: `crates/server/src/sign_ins/rows.rs` (`agents_start`; its doc; the test `agys_row_is_unchecked_and_runs_nothing`)
- Modify: `crates/server/src/sign_ins/sources.rs` (`check`'s arm for `RowCheck::Agy`; a private `check_agy`; `sign_out`'s comment)
- Modify: `crates/server/src/programs.rs` (`runnable_held`; `plan_run_kept`; `plan_run` and it through a private `plan_run_with`; a private `held_or_checked`; `kept_plan_run` takes the rule)
- Test: `crates/server/tests/programs.rs` (its tests, `plan_wrapper_lines` and `PlanFx`'s helpers); `crates/smithagentsd/tests/daemon_process.rs` (its tests, `spawn_with_agy` and two helpers)

**Interfaces:**
- Consumes: `ProgramService::{runnable, agy_credential}`, and `plan_run`'s body, `derive` and `kept_plan_run` (`programs.rs`, private); `PluginManager::{held_commands, checked_commands}`; `sign_ins::agy::{before_run, run_outcome}`; `claude::unusable_outcome`; `SignInsRecord::assignment`; `DaemonSources::log_end` and its words.
- Produces:
  ```rust
  // crate::programs::ProgramService
  /// `runnable` for a sign-in check nobody asked for: from the held answer
  /// of `program`'s commands' check, whatever its age, so it runs no
  /// version check of its own; `runnable` itself only when none is held
  /// (the daemon's start, or after the program's plugin is installed,
  /// turned on or given settings) or the held answer does not name the
  /// program's command.
  pub async fn runnable_held(&self, program: AgentProgram) -> Result<ProgramRun, Unusable>;
  /// A sign-in check nobody asked for: agy's file and version from the held
  /// answer of its commands' check, whatever its age (a check of them only
  /// when none is held), then the last plan run of that file and version,
  /// whatever its age, so the check adds no run of its own; with none kept
  /// (the daemon's start, or the first check after an install through
  /// SmithAgents finds a new file or version), a new run, as `plan_run`
  /// makes one. `None` as `plan_run`.
  pub async fn plan_run_kept(&self, program: AgentProgram) -> Option<PlanRun>;
  /// Which kept answers a plan run takes instead of checking or running (private).
  enum Kept {
      /// `plan_run`'s, as on `main`: a commands' answer younger than
      /// `USABLE_FOR`; a plan run younger than `PLAN_RUN_EVERY`, or pinned.
      YoungOrPinned,
      /// `plan_run_kept`'s: both at any age.
      AnyAge,
  }
  /// The held answer of plugin `id`'s commands' check, whatever its age; a
  /// check of them (`checked_commands(id, USABLE_FOR)`) only when none is held (private).
  async fn held_or_checked(&self, id: &str) -> Option<CommandsChecked>;
  /// `plan_run`'s body as on `main`, with `kept_plan_run(&run, kept)`, and
  /// for `AnyAge` `held_or_checked` in place of `checked_commands` (private).
  async fn plan_run_with(&self, program: AgentProgram, kept: Kept) -> Option<PlanRun>;

  // crate::sign_ins
  pub enum RowCheck {
      /// Nothing runs: the agents row of a program this daemon cannot run
      /// (Codex). Check now lifts no hold of such a program; a turn's refusal
      /// of it is ended by Try again on its row.
      None,
      ClaudeCode,
      /// agy's: its plan run (`agy -p /usage`), read as a sign-in.
      Agy,
      Plugin { /* as on main */ },
  }
  // crate::sign_ins::sources::DaemonSources (private)
  /// agy's check of `row`, and the word its end is logged as.
  async fn check_agy(&self, row: &RowPlan, record: &SignInsRecord) -> (Checked, String);
  ```
  `agents_start`: Claude Code `(Unchecked, None, ClaudeCode)`; a program this daemon cannot run `(Unknown, its unsupported sentence, None)`; agy `(Unchecked, None, Agy)`; any other `(Unchecked, None, None)`.
  `plan_run` is `plan_run_with(program, Kept::YoungOrPinned)`, `plan_run_kept` is `plan_run_with(program, Kept::AnyAge)`; the run lock is taken before the kept answer is read, as on `main`, so a check that finds none waits for a run in progress and takes its answer. `runnable_held`: with agy's provider and a held answer (`held_commands`), `derive(program, Some(&held))`: `Run` is `Ok`, `Refused` is `Err`, `Unchecked` falls to `runnable`; with none held, `runnable`. So under the guard, turned off or not ready it refuses as `runnable` does, before any answer is read.
  `check_agy`, in order: `runnable_held(Agy)`, an `Err` is `unusable_outcome` (word `not run`); then `before_run(gone, agy_credential().await, now)`, where `named` is whether `row.row.agents`' `variables` (the sign-in variables of agy's that `[agent_env]` names) holds any, and `gone` is `record.assignment(AgentProgram::Agy).choice == SignInChoice::Secrets && !named` (as `check_claude` reads Claude Code's, from names alone), a `Some` is the end (word `not run`); then `plan_run_kept(Agy)` and `run_outcome(run.as_ref(), named, now)` (word `checked` for `Read` and `Refused`, `unreadable` for `Unknown` and `RefusesOwnFolder`, `not run` for no run). `now` is `Utc::now()` where each is called (the `at` of an `unusable_outcome`, a `before_run` and a check with no plan run). Every check of agy's row calls `plan_run_kept` in this task; Task 5 gives a person's check its own.
  `apply_turn` does not change (Decision 7).

- [ ] **Step 1: Write the failing tests.**
  **Unit, `rows.rs`:** `agys_row_is_unchecked_and_runs_nothing` becomes `agys_row_starts_unchecked_and_is_checked`: its assertions stay, with `RowCheck::Agy` in place of `RowCheck::None` in both places; it adds that Codex's row is still `(SignInState::Unknown, Some("This daemon cannot run Codex yet."), RowCheck::None)`.
  **Unit, `mod.rs`:** `assigned_row` gives only Codex `RowCheck::None` (its doc: "the row of Codex has no check"); in `secrets_updated_holds_and_lifts_gone_for_every_agents_row_checked_or_not` the last assertion of the first part becomes `assert_eq!(fake.calls("agents:codex"), 0);` (agy's check waits at the gate as Claude Code's does, so only the event's own reconcile can have held anything). New:
  ```rust
  #[tokio::test]
  async fn agys_row_is_checked_at_the_start_and_codexs_is_not() {
      let (fake, svc, bus) = service(vec![assigned_row(AgentProgram::Agy, SignInChoice::Machine, &[]), codex_row()]);
      let handle = svc.start(&bus);
      fake.until_started("agents:agy").await;
      assert_eq!(fake.calls("agents:codex"), 0);
      handle.shutdown().await;
  }

  #[test]
  fn a_turn_newer_than_agys_check_reads_signed_in_until_a_later_check() {
      let plan = assigned_row(AgentProgram::Agy, SignInChoice::Machine, &[]);
      let check = Checked { state: SignInState::Unknown, message: Some(agy::KEY_ASSIGNED.into()), at: at(), readings: None };
      let ran = TurnNote { at: at() + chrono::TimeDelta::seconds(1), found: Found::Ran, login_ends_at: None };
      let row = merged_with_turn(&plan, Some(&check), Some(&ran), false);
      assert_eq!((row.state, row.message.as_deref()), (SignInState::SignedIn, None));
      let later = Checked { at: at() + chrono::TimeDelta::seconds(2), ..check.clone() };
      let row = merged_with_turn(&plan, Some(&later), Some(&ran), false);
      assert_eq!((row.state, row.message.as_deref()), (SignInState::Unknown, Some(agy::KEY_ASSIGNED)));
  }
  ```

  **Integration, `crates/server/tests/programs.rs`** (a section "agy's sign-in check", after Task 2's test). Helpers:
  ```rust
  const AGY_ROW: &str = "agents:agy";
  const NOT_ASSIGNED: &str = "Not assigned: the agents use the agy sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.";
  const REFUSED_ROW: &str = "agy refused the agents' sign-in.";
  const GONE: &str = "the sign-in assigned to agy cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.";

  impl PlanFx {
      /// The daemon's sources over this fixture's store, secrets, plugins and
      /// program service.
      fn sources(&self) -> DaemonSources {
          DaemonSources::new(self.store.clone(), self.secrets.clone(), self.manager.clone(), self.service.clone(), self.agy.dir("home"))
      }

      /// agy in use: the defaults' program.
      async fn use_agy(&self) {
          let defaults = AgentDefaults { program: AgentProgram::Agy, ..AgentDefaults::default() };
          self.store.set_setting("agent_defaults", &defaults).await
              .unwrap_or_else(|e| panic!("the defaults were not kept: {e}"));
      }

      /// agy in use, and a sign-in service over [`Self::sources`] on this
      /// fixture's bus, not started.
      async fn sign_ins(&self) -> SignInService {
          self.use_agy().await;
          SignInService::new(Arc::new(self.sources()), &self.bus, CancellationToken::new())
      }

      /// agy in use, and a check of its row nobody asked for (an interval's
      /// or a change's): the sources' `check`, which the schedule calls for
      /// them (Task 5's `only_a_persons_check_is_asked_as_a_persons`).
      async fn check_agys_row(&self) -> Checked {
          self.use_agy().await;
          let sources = self.sources();
          let record = sources.load().await;
          let plan = sources.rows(&record).await.into_iter().find(|plan| plan.row.id == AGY_ROW)
              .unwrap_or_else(|| panic!("no row of agy"));
          sources.check(&plan, &record, &SignInOptions::default()).await
              .unwrap_or_else(|| panic!("agy's row was not checked"))
      }

      /// How many times agy ran `--version` (`runs` leaves them out).
      fn versions(&self) -> usize {
          std::fs::read_to_string(self.agy.dir("records").join("versions"))
              .map(|text| text.lines().count())
              .unwrap_or(0)
      }

      /// Forgets the held answer of agy's commands, as an install through SmithAgents does.
      async fn forget_agys_commands(&self) {
          let id = self.service.status().await.programs[1].plugin_id.clone()
              .unwrap_or_else(|| panic!("agy has no plugin"));
          self.manager.forget_commands(&id).unwrap_or_else(|e| panic!("not forgotten: {e}"));
      }

      /// The digest of what is assigned to agy now, as the daemon's sources work it out.
      async fn agy_digest(&self) -> String {
          let sources = self.sources();
          let record = sources.load().await;
          sources.assigned_digest(&record, AgentProgram::Agy).await
      }

      /// agy's choice kept in the sign-ins record, as `tests/sign_ins.rs`' `store_choice` keeps one.
      async fn choose(&self, choice: SignInChoice) {
          let mut record = SignInsRecord::default();
          record.set_assignment(AgentProgram::Agy, &Assignment { choice, ..Assignment::default() });
          let record = serde_json::to_value(&record).unwrap_or_else(|e| panic!("the record: {e}"));
          self.store.set_setting("sign_ins", &record).await
              .unwrap_or_else(|e| panic!("the record was not kept: {e}"));
      }

      /// agy's hold as the program service keeps it.
      fn hold(&self) -> Option<HoldRecord> {
          self.service.hold_record(AgentProgram::Agy)
      }
  }

  /// agy's row in `svc`'s overview.
  async fn agy_row(svc: &SignInService) -> SignIn {
      svc.overview().await.sign_ins.into_iter().find(|row| row.id == AGY_ROW)
          .unwrap_or_else(|| panic!("no row of agy"))
  }

  /// A person's check of agy's row, then the row's state and sentence.
  async fn checked_now(svc: &SignInService) -> (SignInState, Option<String>) {
      svc.check_now(Some(AGY_ROW)).await.unwrap_or_else(|e| panic!("Check now: {e:?}"));
      let row = agy_row(svc).await;
      (row.state, row.message)
  }

  /// Waits, at most 15 s, until agy's row is checked and not checking, then the row.
  async fn until_agy_checked(svc: &SignInService) -> SignIn {
      let deadline = std::time::Instant::now() + Duration::from_secs(15);
      loop {
          let row = agy_row(svc).await;
          if row.checked_at.is_some() && !row.checking {
              return row;
          }
          assert!(std::time::Instant::now() < deadline, "agy's row was never checked: {row:?}");
          tokio::time::sleep(Duration::from_millis(50)).await;
      }
  }
  ```
  `plan_wrapper_lines` gains, after its first line, `if [ "$#" -eq 1 ] && [ "$1" = --version ]; then echo version >> {versions}; fi` with `versions = at("records/versions")`, so a fixture counts its version checks apart from `runs`.
  (New imports: `smithagents_server::sign_ins::Checked`, `smithagents_server::programs::USABLE_FOR`, `smithagents_core::intent::AgentDefaults`, `smithagents_core::sign_ins::{SignIn, SignInChoice, SignInState}`, `smithagents_core::program::HoldReason`, `smithagents_server::program_hold::HoldRecord`, `smithagents_server::sign_ins::{SignInOptions, SignInService, SignInSources}`, `smithagents_server::sign_ins::agy::{ADC_ASSIGNED, KEY_ASSIGNED, PLAN_PINNED, PLAN_REFUSED, PLAN_UNREAD}`, `smithagents_server::sign_ins::assignment::{under, Assignment, Origin as HoldOrigin}`, `smithagents_server::sign_ins::record::SignInsRecord`, `smithagents_server::sign_ins::sources::DaemonSources`, `smithagents_server::harness::Refusal`, each where the file does not have it.)
  The tests:
  ```rust
  #[tokio::test]
  async fn agys_row_reads_signed_in_once_its_plan_run_reads() {
      let fx = PlanFx::new(&[]).await;
      let svc = fx.sign_ins().await;
      let row = agy_row(&svc).await;
      assert_eq!((row.state, row.message.as_deref(), row.checked_at), (SignInState::Unchecked, None, None));
      assert_eq!(checked_now(&svc).await, (SignInState::SignedIn, Some(NOT_ASSIGNED.into())));
      let row = agy_row(&svc).await;
      assert!(row.checked_at.is_some());
      assert_eq!(row.agents.as_ref().and_then(|a| a.account.clone()), None, "agy names no account");
  }

  #[tokio::test]
  async fn the_checks_nobody_asked_for_run_no_usage_while_an_answer_is_kept() {
      // Review Focus 5. The start's plan run, then a quarter of an hour.
      let fx = PlanFx::new(&[]).await;
      fx.check().await;
      assert_eq!(fx.runs(), 1);
      let seen = fx.agy_windows().await;
      assert_eq!(seen.len(), 4);
      fx.later(15 * 60);
      // The service's start check takes it.
      let svc = fx.sign_ins().await;
      let handle = svc.start(&fx.bus);
      let row = until_agy_checked(&svc).await;
      assert_eq!((row.state, row.checked_at), (SignInState::SignedIn, Some(seen[0].seen_at)), "the kept run's end");
      handle.shutdown().await;
      // An interval's or a change's check.
      let checked = fx.check_agys_row().await;
      assert_eq!((checked.state, checked.at), (SignInState::SignedIn, seen[0].seen_at));
      assert_eq!(fx.runs(), 1, "no /usage run");
      assert_eq!(fx.agy_windows().await, seen, "the plan windows, and so the plan hold, do not move");
      // A pinned answer, likewise.
      let fx = Pin::NoWindow.fixture().await;
      fx.check().await;
      let svc = fx.sign_ins().await;
      let handle = svc.start(&fx.bus);
      let row = until_agy_checked(&svc).await;
      assert_eq!((row.state, row.message.as_deref(), fx.runs()), (SignInState::Unknown, Some(PLAN_PINNED), 1));
      handle.shutdown().await;
  }

  #[tokio::test]
  async fn the_checks_nobody_asked_for_check_no_version_while_one_is_held() {
      // Review Focus 5, `agy --version` counted too.
      let fx = PlanFx::new(&[]).await;
      fx.check().await;
      let (versions, runs) = (fx.versions(), fx.runs());
      assert!(versions >= 1, "Check again checked agy's version");
      // The held version answer, past any use `runnable` makes of it (the manager's clock).
      tokio::time::pause();
      tokio::time::advance(USABLE_FOR + Duration::from_secs(1)).await;
      tokio::time::resume();
      fx.later(15 * 60);
      for _ in 0..2 {
          // the interval's, then a change's
          assert_eq!(fx.check_agys_row().await.state, SignInState::SignedIn);
      }
      assert_eq!((fx.versions(), fx.runs()), (versions, runs), "neither --version nor /usage");
      // A new agy installed through SmithAgents: the install forgets the held answer.
      // (One of the same file and version would run `--version` alone.)
      fx.control("version", "1.5.19");
      fx.forget_agys_commands().await;
      assert_eq!(fx.check_agys_row().await.state, SignInState::SignedIn);
      assert_eq!((fx.versions(), fx.runs()), (versions + 1, runs + 1), "each once");
      assert_eq!(fx.check_agys_row().await.state, SignInState::SignedIn);
      assert_eq!((fx.versions(), fx.runs()), (versions + 1, runs + 1), "then neither");
  }

  #[tokio::test]
  async fn plan_run_kept_takes_any_age_and_plan_run_does_not() {
      let fx = PlanFx::new(&[]).await;
      fx.check().await;
      let first = fx.clock.now();
      fx.later(15 * 60);
      assert_eq!(fx.service.plan_run_kept(AgentProgram::Agy).await.map(|run| run.at), Some(first));
      assert_eq!(fx.runs(), 1);
      fx.answer().await;
      assert_eq!(fx.runs(), 2, "plan_run runs an answer over a minute old, as on main");
  }

  #[tokio::test]
  async fn whatever_else_usage_prints_reads_unknown_never_signed_out() {
      // Review Focus 2. Each case on a fixture of its own.
      let failed = PlanFx::new(&[]).await;                  // the table, then exit 1
      failed.control("usage_exit", "1");
      let silent = PlanFx::new(&[]).await;                  // nothing, exit 0
      silent.control("usage", "/dev/null");
      let other = PlanFx::new(&[]).await;                   // an error naming neither refusal
      other.control("usage", "/dev/null");
      other.control("usage_exit", "1");
      other.control("usage_stderr", "error: made-up failure");
      let text = Pin::NoWindow.fixture().await;             // other text, exit 0: pinned
      let slow = Pin::PastTheLimit.fixture().await;         // past the run's limit: pinned
      let cases = [(failed, PLAN_UNREAD), (silent, PLAN_UNREAD), (other, PLAN_UNREAD), (text, PLAN_PINNED), (slow, PLAN_PINNED)];
      for (fx, sentence) in cases {
          let svc = fx.sign_ins().await;
          assert_eq!(checked_now(&svc).await, (SignInState::Unknown, Some(sentence.into())));
          assert_eq!(fx.hold(), None, "holds nothing");
      }
  }

  #[tokio::test]
  async fn agys_own_refusal_of_usage_reads_unknown_and_holds_nothing() {
      for (stderr, exit) in [
          ("error: authentication required", "1"),
          ("error: Error 400, Message: API key not valid. Please pass a valid API key.", "3"),
      ] {
          let fx = PlanFx::new(&[]).await;
          fx.control("usage", "/dev/null");
          fx.control("usage_exit", exit);
          fx.control("usage_stderr", stderr);
          let svc = fx.sign_ins().await;
          assert_eq!(checked_now(&svc).await, (SignInState::Unknown, Some(PLAN_REFUSED.into())));
          assert_eq!(fx.hold(), None, "a refusal of /usage holds nothing");
      }
  }

  #[tokio::test]
  async fn a_named_key_or_cloud_credentials_run_no_usage() {
      let fx = PlanFx::with_names(&[], &[]).await;
      fx.name_the_key().await;
      let svc = fx.sign_ins().await;
      assert_eq!(checked_now(&svc).await, (SignInState::Unknown, Some(KEY_ASSIGNED.into())));
      assert_eq!(fx.runs(), 0);
      let fx = PlanFx::with_names(&[], &[("AGY_ADC_AUTH", "true")]).await;
      let svc = fx.sign_ins().await;
      assert_eq!(checked_now(&svc).await, (SignInState::Unknown, Some(ADC_ASSIGNED.into())));
      assert_eq!(fx.runs(), 0);
  }

  #[tokio::test]
  async fn an_inherited_key_runs_no_usage_until_agent_env_assigns_agy() {
      // Review Focus 3.
      let fx = PlanFx::with_names(&[], &[("GEMINI_API_KEY", "made-up-inherited-key")]).await;
      let svc = fx.sign_ins().await;
      assert_eq!(checked_now(&svc).await, (SignInState::Unknown, Some(KEY_ASSIGNED.into())));
      assert_eq!(fx.runs(), 0);
      let pointer = PointerInput::Env { name: "MADE_UP_BASE_SOURCE".into() };
      fx.secrets.set_variable("GOOGLE_GEMINI_BASE_URL", &pointer).await.unwrap();
      assert_eq!(checked_now(&svc).await, (SignInState::SignedIn, None), "a variable of agy's is named");
      assert_eq!(fx.runs(), 1);
  }

  #[tokio::test]
  async fn a_gone_sign_in_runs_nothing_and_naming_a_key_ends_it() {
      let fx = PlanFx::with_names(&[], &[]).await;
      fx.choose(SignInChoice::Secrets).await;
      let svc = fx.sign_ins().await;
      let handle = svc.start(&fx.bus);
      let row = until_agy_checked(&svc).await;
      assert_eq!((row.state, row.message.as_deref()), (SignInState::SignedOut, Some(GONE)));
      assert_eq!(fx.hold().map(|hold| hold.reason), Some(HoldReason::Gone));
      fx.name_the_key().await;
      // Secrets heard from: the pointer is back, and the hold ends at once.
      wait_until("the gone hold to end", Duration::from_secs(15), || fx.hold().is_none()).await;
      assert_eq!(checked_now(&svc).await, (SignInState::Unknown, Some(KEY_ASSIGNED.into())));
      assert_eq!(fx.runs(), 0);
      handle.shutdown().await;
  }

  #[tokio::test]
  async fn a_persons_check_that_reads_ends_a_turns_refusal_and_the_starts_does_not() {
      let fx = PlanFx::new(&[]).await;
      fx.check().await;
      let turn = under(HoldOrigin::Turn, &fx.agy_digest().await);
      fx.service.set_hold(AgentProgram::Agy, HoldReason::Refused, None, Some(turn)).await.unwrap();
      let first = fx.sign_ins().await;
      let handle = first.start(&fx.bus);
      let row = until_agy_checked(&first).await;
      assert_eq!((row.state, row.message.as_deref()), (SignInState::Refused, Some(REFUSED_ROW)));
      assert_eq!(fx.hold().map(|hold| hold.reason), Some(HoldReason::Refused), "the start's check keeps it");
      handle.shutdown().await;
      let svc = fx.sign_ins().await;
      assert_eq!(checked_now(&svc).await, (SignInState::SignedIn, Some(NOT_ASSIGNED.into())));
      assert_eq!(fx.hold(), None, "a person's check that reads ends it");
  }

  #[tokio::test]
  async fn with_a_key_only_try_again_ends_a_turns_refusal() {
      let fx = PlanFx::with_names(&[], &[]).await;
      fx.name_the_key().await;
      let turn = under(HoldOrigin::Turn, &fx.agy_digest().await);
      fx.service.set_hold(AgentProgram::Agy, HoldReason::Refused, None, Some(turn)).await.unwrap();
      let svc = fx.sign_ins().await;
      assert_eq!(checked_now(&svc).await, (SignInState::Refused, Some(REFUSED_ROW.into())));
      let hold = fx.hold().unwrap();
      assert_eq!((hold.reason, hold.probing), (HoldReason::Refused, false));
      fx.service.try_again(AgentProgram::Agy).await.unwrap();
      assert!(fx.hold().is_some_and(|hold| hold.probing), "Try again: probing");
  }
  ```
  (`wait_until`, `fx.later`, `fx.clock`, `fx.control`, `fx.answer` and `agy_windows` are the file's own; the pause and `advance` of the manager's clock are as `a_program_installed_after_a_refusal_runs_once_ten_seconds_have_passed` makes them. The sentences `PLAN_UNREAD`, `PLAN_PINNED`, `PLAN_REFUSED`, `KEY_ASSIGNED` and `ADC_ASSIGNED` come from `smithagents_server::sign_ins::agy`, whose own test pins their words. A fixture's `runs()` counts every agy run but `--version`: a cold `runnable` runs only `--version`, so a check that runs no `/usage` leaves it at 0.)

  **The real daemon, `crates/smithagentsd/tests/daemon_process.rs`.** Two sentences beside `AGY_REFUSED_TEXT`: `AGY_REFUSED_ROW` (`agy refused the agents' sign-in.`) and `AGY_NOT_ASSIGNED` (the not-assigned sentence above). `agys_row_message` gives way to two helpers (no caller of it is left):
  ```rust
  /// agy's row once it has been checked and is not being checked (up to `PATIENCE`).
  #[cfg(unix)]
  async fn agys_checked_row(client: &smithagents_client::Client, daemon: &Daemon) -> smithagents_core::sign_ins::SignIn {
      let deadline = Instant::now() + PATIENCE;
      loop {
          let overview = client.sign_ins().await.unwrap_or_else(|e| panic!("the sign-ins could not be read: {e}"));
          let row = overview.sign_ins.into_iter().find(|row| row.id == "agents:agy");
          if let Some(row) = row.filter(|row| row.checked_at.is_some() && !row.checking) {
              return row;
          }
          assert!(Instant::now() < deadline, "agy's row was never checked; log:\n{}", daemon.log_text());
          tokio::time::sleep(POLL).await;
      }
  }

  /// agy's program status once its hold's reason is `want` (up to `PATIENCE`).
  #[cfg(unix)]
  async fn until_agys_hold(
      client: &smithagents_client::Client,
      daemon: &Daemon,
      want: Option<smithagents_core::program::HoldReason>,
  ) -> smithagents_core::program::ProgramStatus {
      let deadline = Instant::now() + PATIENCE;
      loop {
          let agy = client.programs().await.unwrap_or_else(|e| panic!("reads the programs: {e}")).programs[1].clone();
          if agy.hold.as_ref().map(|hold| hold.reason) == want {
              return agy;
          }
          assert!(Instant::now() < deadline, "agy's hold: {:?}; log:\n{}", agy.hold.map(|hold| hold.reason), daemon.log_text());
          tokio::time::sleep(POLL).await;
      }
  }
  ```
  `spawn_with_agy` removes `AGY_ADC_AUTH` from the daemon's environment before the test's own `env` (which still wins), so Google Cloud credentials in the shell that runs the tests never reach a daemon whose check would then run nothing: `let env: Vec<(&str, Option<&OsStr>)> = [("AGY_ADC_AUTH", None)].into_iter().chain(env.iter().copied()).collect();`, passed on as `&env`; its doc says so beside the keys it already names.
  Changed:
  - `agys_refused_key_holds_agy_at_once`: its status loop becomes `let agy_status = until_agys_hold(&client, &daemon, Some(HoldReason::Refused)).await;`; it still asserts `(ProgramState::SignedOut, Some(HoldReason::Refused))`, and now also `agy_status.message.as_deref() == Some(AGY_REFUSED_TEXT)` (the hold's sentence, where the status shows it); its last assertion becomes `let row = agys_checked_row(&client, &daemon).await; assert_eq!((row.state, row.message.as_deref()), (SignInState::Refused, Some(AGY_REFUSED_ROW)), "log:\n{}", daemon.log_text());`, and the comment above it (`// agy's row says the one way out that works for it: its row's Try again.`) becomes `// Once checked, agy's row says the turn's refusal; the hold's sentence is the status's.`
  - `try_again_on_a_refused_agy_starts_its_waiting_intent` keeps its stand-ins' `/usage` exit 1 (its check reads the could-not-read sentence, and no plan reading is recorded). Its `while agys_row_message(..) != Some(AGY_REFUSED_TEXT)` loop becomes `until_agys_hold(&client, &daemon, Some(HoldReason::Refused)).await;` followed by `let row = agys_checked_row(&client, &daemon).await; assert_eq!((row.state, row.message.as_deref()), (SignInState::Refused, Some(AGY_REFUSED_ROW)), "log:\n{}", daemon.log_text());`. Its last assertion, after the existing wait for the agent `Done` and the hold gone, becomes a wait for the turn on the row, then the turn's reading (every plan run kept then ended before the intent's turn: the turn's own plan run takes the start's answer while it is under a minute old, and a check nobody asked for takes that, so the newer turn wins on the row, `apply_turn`):
    ```rust
    let deadline = Instant::now() + PATIENCE;
    let row = loop {
        let row = agys_checked_row(&client, &daemon).await;
        let ran = row.agents.as_ref().and_then(|agents| agents.last_turn.as_ref())
            .is_some_and(|turn| turn.found == TurnFound::Ran);
        if ran {
            break row;
        }
        assert!(Instant::now() < deadline, "agy's row never showed the turn; log:\n{}", daemon.log_text());
        tokio::time::sleep(POLL).await;
    };
    assert_eq!((row.state, row.message.as_deref()), (SignInState::SignedIn, None), "log:\n{}", daemon.log_text());
    ```
    (`TurnFound` is `smithagents_core::sign_ins::TurnFound`.) `agy_stand_in`'s default (`FAKE_AGY_USAGE_EXIT=1`) does not change.
  New:
  ```rust
  /// The owner's question: agy shows as signed in with no turn.
  #[cfg(unix)]
  #[tokio::test]
  async fn agys_row_reads_signed_in_without_a_turn() {
      let tmp = tempfile::tempdir().unwrap();
      // `/usage` reads the table: the later export wins over the stand-in's exit 1.
      let agy = agy_stand_in(tmp.path(), "agy_stream_hello.jsonl", &[("FAKE_AGY_USAGE_EXIT", "0")]);
      let mut daemon = spawn_with_agy(tmp.path(), &agy, &[]);
      // The agent puts agy in use: its row is checked two quiet seconds later,
      // from the start's plan run, which it takes whatever its age.
      let (client, _agent) = agy_agent(&mut daemon, tmp.path()).await;
      let row = agys_checked_row(&client, &daemon).await;
      assert_eq!((row.state, row.message.as_deref()), (SignInState::SignedIn, Some(AGY_NOT_ASSIGNED)), "log:\n{}", daemon.log_text());
      assert_eq!(row.agents.and_then(|agents| agents.last_turn), None, "no turn ran");
  }

  /// Under the guard, agy's sign-in check runs no agy from the daemon's `PATH`.
  #[cfg(unix)]
  #[tokio::test]
  async fn under_the_guard_agys_sign_in_check_runs_no_agy() {
      use smithagents_server::plugins::NO_PROGRAM_LOOKUP;
      assert_eq!(std::env::var_os(NO_PROGRAM_LOOKUP).as_deref(), Some(OsStr::new("1")), "run the tests through cargo");
      let tmp = tempfile::tempdir().unwrap();
      let home = tmp.path().join("home");
      let bin = tmp.path().join("bin");
      std::fs::create_dir(&bin).unwrap();
      let marker = tmp.path().join("agy.ran");
      let marker_text = marker.to_str().unwrap();
      assert!(!marker_text.contains('\''), "a path with a quote: {marker_text}");
      smithagents_test_support::shell_script(&bin.join("agy"), &format!(": > '{marker_text}'"));
      let path = std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
      let (no_codex, no_git) = (tmp.path().join("no-codex"), tmp.path().join("no-such-git"));
      let mut daemon = Daemon::spawn_with_env(
          tmp.path(),
          "daemon",
          &home,
          &["--codex-bin", no_codex.to_str().unwrap(), "--git-bin", no_git.to_str().unwrap()],
          None,
          &[("PATH", Some(path.as_os_str()))],
      );
      let info = daemon.wait_for_lockfile(&home).await;
      let client = smithagents_client::Client::new(&info);
      // agy in use: the default program.
      let mut defaults = client.agent_defaults().await.unwrap();
      defaults.program = AgentProgram::Agy;
      client.set_agent_defaults(defaults).await.unwrap();
      client.check_sign_ins(Some("agents:agy")).await.unwrap();
      let row = agys_checked_row(&client, &daemon).await;
      assert!(!marker.exists(), "an agy ran under the guard; log:\n{}", daemon.log_text());
      let status = client.programs().await.unwrap();
      let guard = status.programs[1].message.clone();
      assert!(guard.as_deref().is_some_and(|text| text.starts_with("agy does not run here")), "{guard:?}");
      assert_eq!((row.state, row.message), (SignInState::Unknown, guard), "the program status's own sentence");
  }
  ```
  (`SignInState` is imported where the file does not have it.)

- [ ] **Step 2: Run them to see them fail.**
  Run: `cargo test -p smithagents-server --lib sign_ins`, `cargo test -p smithagents-server --test programs -- agy usage key gone persons_check plan_run_kept no_version`, `cargo test -p smithagentsd --test daemon_process -- agy`
  Expected: FAIL (agy's row runs no check, so it stays `unchecked`; `runnable_held` and `plan_run_kept` do not exist). The guard's canary fails too until Step 3: before it agy's row has no check (`RowCheck::None`), which `begin` passes over, so `agys_checked_row` waits out its patience.

- [ ] **Step 3: Implement.** `RowCheck::Agy` and the docs above; `agents_start` as its Produces says (its doc: Claude Code and agy are checked, a program this daemon cannot run says so and runs nothing); `reconcile_every_row`'s doc and comment say "Codex" where they say "agy and Codex"; `check`'s arm `RowCheck::Agy => { let (checked, word) = self.check_agy(row, record).await; self.log_end(id, &word); Some(checked) }`; `held_or_checked`, `runnable_held`, `plan_run_with`, `Kept` and `plan_run_kept` as their Produces says (`kept_plan_run(&run, kept)`: for `AnyAge` the file and version alone decide); `check_agy` as its Produces says; `assigned_row`'s `if program != AgentProgram::ClaudeCode { plan.check = RowCheck::None; }` becomes `if program == AgentProgram::Codex { … }`. `sign_out`'s comment reads: Claude Code's `auth logout` is the one sign-out the daemon runs: agy has no command that signs out and no folder of the daemon's own, and Codex's waits for its adapter.

- [ ] **Step 4: Run the tests.**
  Run: the commands of Step 2, then `cargo test -p smithagents-server` and `cargo test -p smithagentsd --test daemon_process`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit.**
  The builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates the task touches (decision 136). The full check, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judged by `cargo test exit 0` and the three other exits (read every `… exit` line), never by pass counts.
  ```bash
  git add crates/server/src/programs.rs crates/server/src/sign_ins crates/server/tests/programs.rs crates/smithagentsd/tests/daemon_process.rs
  git commit -m "feat(server): agy's row in Sign-ins is checked by its plan run"
  ```

---

### Task 5: Check now runs agy's plan run anew

**Files:**
- Modify: `crates/server/src/programs.rs` (`plan_run_now`; `Kept::Pinned`)
- Modify: `crates/server/src/sign_ins/mod.rs` (`SignInSources::check_asked`; `checked_once`; the tests' `Fake` and one new test)
- Modify: `crates/server/src/sign_ins/sources.rs` (`check` and `check_asked` through a private `check_row`; `check_agy` takes who asked)
- Test: `crates/server/tests/programs.rs`; `crates/smithagentsd/tests/daemon_process.rs`

**Interfaces:**
- Consumes: Task 4's `check_agy`, `plan_run_with` and `Kept`; `Inner::asked_by_person`.
- Produces:
  ```rust
  // crate::programs::ProgramService
  /// A person's plan run of `program` (a person's check of its row in
  /// Sign-ins: Check now, Check all, the check after an assignment):
  /// as `plan_run`, but an answer kept because it is young is never used:
  /// it runs anew (one at a time: a run in progress ends first, and its
  /// answer is not used either). An answer kept because it may have cost a
  /// model turn (pinned) is taken, as every plan run takes it, until Check
  /// again, a new file or version, or a restart. Its answer is kept,
  /// recorded and noted as `plan_run`'s are. `None` as `plan_run`.
  pub async fn plan_run_now(&self, program: AgentProgram) -> Option<PlanRun>;
  // `Kept` (private) gains:
      /// `plan_run_now`'s: a pinned answer only.
      Pinned,

  // crate::sign_ins::SignInSources
  /// A person's check of `row` (Check now, Check all, the check after an
  /// assignment, or a check a person joined before it began): `check`,
  /// unless a source reads a person's check otherwise. The daemon's runs
  /// agy's plan run anew, unless its answer is pinned.
  async fn check_asked(&self, row: &RowPlan, record: &SignInsRecord, options: &SignInOptions) -> Option<Checked> {
      self.check(row, record, options).await
  }

  // crate::sign_ins::sources::DaemonSources (private)
  async fn check_row(&self, row: &RowPlan, record: &SignInsRecord, options: &SignInOptions, by_person: bool) -> Option<Checked>;
  async fn check_agy(&self, row: &RowPlan, record: &SignInsRecord, by_person: bool) -> (Checked, String);
  ```
  `plan_run_now` is `plan_run_with(program, Kept::Pinned)`; `kept_plan_run(&run, Kept::Pinned)` returns the kept answer for the same file and version only when it is `Unknown { pinned: true }`. `checked_once` calls `check_asked` when `self.asked_by_person(&plan.row.id)`, else `check`. `check_agy` calls `runnable` and `plan_run_now` when `by_person` (agy's commands read as `main` reads them: a version check once the held answer is a minute old), else `runnable_held` and `plan_run_kept`. An agy refused for its own folder never reaches either: `runnable` refuses it first, from that answer at any age (`docs/agent-programs.md` says Check again reads it again).

- [ ] **Step 1: Write the failing tests.**
  **Unit, `mod.rs`:** the `Fake` records each id `check_asked` is given (`asked: Mutex<Vec<String>>`, a `fn asked(&self, id) -> usize`) and then calls its own `check`.
  ```rust
  #[tokio::test(start_paused = true)]
  async fn only_a_persons_check_is_asked_as_a_persons() {
      // The start's, the interval's and a change's checks are nobody's, so
      // agy's take its kept plan run (decision 354).
      let (fake, svc, bus) = service(vec![claude_row()]);
      let t0 = Instant::now();
      let handle = svc.start(&bus);
      tokio::time::sleep_until(t0 + Duration::from_secs(15 * 60 + 1)).await;
      assert_eq!(fake.offsets(CLAUDE_ROW, t0), [0, 900], "the start's, then the interval's");
      tokio::time::sleep_until(t0 + Duration::from_secs(1000)).await;
      bus.publish(EventKind::SecretsUpdated {});
      tokio::time::sleep_until(t0 + Duration::from_secs(1003)).await;
      assert_eq!(fake.offsets(CLAUDE_ROW, t0), [0, 900, 1002], "a change's, two quiet seconds later");
      assert_eq!(fake.asked(CLAUDE_ROW), 0, "none of them is a person's");
      svc.check_now(Some(CLAUDE_ROW)).await.unwrap();
      assert_eq!((fake.asked(CLAUDE_ROW), fake.calls(CLAUDE_ROW)), (1, 4));
      handle.shutdown().await;
  }
  ```
  (Driven as `the_start_checks_the_agents_at_once_and_the_rest_one_interval_later` and `a_change_checks_the_agents_once_after_two_quiet_seconds` drive theirs; `CLAUDE_ROW` is the tests' own.)
  **Integration, `crates/server/tests/programs.rs`:**
  ```rust
  #[tokio::test]
  async fn a_persons_plan_run_skips_a_young_answer_and_takes_a_pinned_one() {
      let fx = PlanFx::new(&[]).await;
      fx.check().await;
      assert_eq!(fx.runs(), 1);
      let now = fx.service.plan_run_now(AgentProgram::Agy).await.map(|run| run.answer);
      assert!(matches!(now, Some(PlanRunAnswer::Read(_))), "{now:?}");
      assert_eq!(fx.runs(), 2);
      fx.answer().await;
      assert_eq!(fx.runs(), 2, "plan_run takes what plan_run_now kept");
      let fx = Pin::NoWindow.fixture().await;
      fx.check().await;
      assert_eq!(fx.runs(), 1);
      assert_eq!(fx.service.plan_run_now(AgentProgram::Agy).await.map(|run| run.answer), Some(PINNED));
      assert_eq!(fx.runs(), 1, "a pinned answer is never run again by a press");
  }

  #[tokio::test]
  async fn check_now_after_signing_in_again_ends_a_turns_refusal() {
      // Review Focus 1. The refused turn's plan run, kept for its minute (young, not pinned).
      let fx = PlanFx::new(&[]).await;
      fx.control("usage", "/dev/null");
      fx.control("usage_exit", "1");
      fx.control("usage_stderr", "error: authentication required");
      fx.check().await;
      assert_eq!(fx.answer().await, Some(PlanRunAnswer::Refused(Refusal::NotSignedIn)));
      let turn = under(HoldOrigin::Turn, &fx.agy_digest().await);
      fx.service.set_hold(AgentProgram::Agy, HoldReason::Refused, None, Some(turn)).await.unwrap();
      // Signed in again in a terminal, within the minute.
      for name in ["usage", "usage_exit", "usage_stderr"] { fx.uncontrol(name); }
      let svc = fx.sign_ins().await;
      assert_eq!(checked_now(&svc).await, (SignInState::SignedIn, Some(NOT_ASSIGNED.into())));
      assert_eq!((fx.runs(), fx.hold()), (2, None));
  }

  #[tokio::test]
  async fn a_pinned_answer_waits_for_check_again_then_check_now_reads() {
      // Review Focus 4: the way out, followed to its end.
      let fx = Pin::NoWindow.fixture().await;
      fx.check().await;
      assert_eq!(fx.runs(), 1);
      let svc = fx.sign_ins().await;
      // Check now runs nothing and names the way out.
      assert_eq!(checked_now(&svc).await, (SignInState::Unknown, Some(PLAN_PINNED.into())));
      assert_eq!(fx.runs(), 1);
      // A turn's refusal stands through it.
      let turn = under(HoldOrigin::Turn, &fx.agy_digest().await);
      fx.service.set_hold(AgentProgram::Agy, HoldReason::Refused, None, Some(turn)).await.unwrap();
      assert_eq!(checked_now(&svc).await, (SignInState::Refused, Some(REFUSED_ROW.into())));
      assert_eq!((fx.runs(), fx.hold().map(|hold| hold.reason)), (1, Some(HoldReason::Refused)));
      // agy fixed, then Check again beside agy's plan note in Settings, Limits: `/usage` runs once.
      fx.uncontrol("usage");
      fx.check().await;
      assert_eq!(fx.runs(), 2);
      // Then Check now here: it reads, and the turn's refusal ends.
      assert_eq!(checked_now(&svc).await, (SignInState::SignedIn, Some(NOT_ASSIGNED.into())));
      assert_eq!(fx.hold(), None);
      assert_eq!(fx.runs(), 3, "Check now ran the young answer anew");
  }

  #[tokio::test]
  async fn check_now_during_the_start_check_joins_it() {
      // Review Focus 5. Nothing kept: the start's check runs `/usage`, which prints, then takes 2 s to end.
      let fx = PlanFx::new(&[("FAKE_AGY_USAGE_SLEEP", "2")]).await;
      let svc = fx.sign_ins().await;
      let handle = svc.start(&fx.bus);
      let deadline = std::time::Instant::now() + Duration::from_secs(10);
      while !agy_row(&svc).await.checking {
          assert!(std::time::Instant::now() < deadline, "agy's start check never began");
          tokio::time::sleep(Duration::from_millis(20)).await;
      }
      assert_eq!(checked_now(&svc).await, (SignInState::SignedIn, Some(NOT_ASSIGNED.into())));
      assert_eq!(fx.runs(), 1, "the press joined the running check");
      handle.shutdown().await;
  }
  ```
  **The real daemon:**
  ```rust
  #[cfg(unix)]
  #[tokio::test]
  async fn check_now_ends_agys_refused_sign_in_once_usage_reads() {
      let tmp = tempfile::tempdir().unwrap();
      let control = tmp.path().join("control");
      std::fs::create_dir(&control).unwrap();
      std::fs::write(control.join("usage_exit"), "1").unwrap();
      std::fs::write(control.join("usage_stderr"), "error: authentication required").unwrap();
      let extra = [("FAKE_AGY_EXIT", "1"), ("FAKE_AGY_CONTROL_DIR", control.to_str().unwrap())];
      let agy = agy_stand_in(tmp.path(), "agy_stream_signed_out.jsonl", &extra);
      let mut daemon = spawn_with_agy(tmp.path(), &agy, &[]);
      let (client, agent) = agy_agent(&mut daemon, tmp.path()).await;
      send_turn(&client, &daemon, agent.id, "hi").await;
      // The turn's refusal holds agy (its `/usage` refusal held nothing).
      until_agys_hold(&client, &daemon, Some(HoldReason::Refused)).await;
      // agy's row, checked: the turn's refusal, through the hold (its `/usage`
      // refusal reads unknown). Its next check nobody asked for waits out the
      // row's minute of rest, so the press below begins a person's check.
      let row = agys_checked_row(&client, &daemon).await;
      assert_eq!((row.state, row.message.as_deref()), (SignInState::Refused, Some(AGY_REFUSED_ROW)), "log:\n{}", daemon.log_text());
      // Signed in again: /usage reads.
      std::fs::write(control.join("usage_exit"), "0").unwrap();
      std::fs::remove_file(control.join("usage_stderr")).unwrap();
      client.check_sign_ins(Some("agents:agy")).await.unwrap();
      until_agys_hold(&client, &daemon, None).await;
      let row = agys_checked_row(&client, &daemon).await;
      assert_eq!((row.state, row.message.as_deref()), (SignInState::SignedIn, Some(AGY_NOT_ASSIGNED)), "log:\n{}", daemon.log_text());
  }
  ```
  (`HoldReason` is `smithagents_core::program::HoldReason`, imported in the test as `agys_refused_key_holds_agy_at_once` imports it.)

- [ ] **Step 2: Run them to see them fail.**
  Run: `cargo test -p smithagents-server --lib sign_ins`, `cargo test -p smithagents-server --test programs -- plan_run_now check_now pinned_answer persons_plan_run`, `cargo test -p smithagentsd --test daemon_process -- check_now_ends`
  Expected: FAIL (`plan_run_now` and `check_asked` do not exist; Check now takes the kept refusal and the kept young answer). `check_now_during_the_start_check_joins_it` may pass already: it pins that the person's run is not a second one.

- [ ] **Step 3: Implement.** `Kept::Pinned` and `plan_run_now` as their Produces says (the run lock is still taken before the kept answer is read). The trait's default method; `checked_once` as above; in `DaemonSources`, `check` and `check_asked` call `check_row(…, false)` and `check_row(…, true)`, whose body is `check`'s match from Task 4 with `self.check_agy(row, record, by_person)`; `check_agy` picks `runnable` and `plan_run_now`, or `runnable_held` and `plan_run_kept`, by `by_person`.

- [ ] **Step 4: Run the tests.**
  Run: the commands of Step 2, then `cargo test -p smithagents-server` and `cargo test -p smithagentsd --test daemon_process`
  Expected: PASS.

- [ ] **Step 5: The full check, then commit.**
  The builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates the task touches (decision 136). The full check, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judged by `cargo test exit 0` and the three other exits (read every `… exit` line), never by pass counts.
  ```bash
  git add crates/server/src/programs.rs crates/server/src/sign_ins crates/server/tests/programs.rs crates/smithagentsd/tests/daemon_process.rs
  git commit -m "feat(server): Check now runs agy's plan run anew"
  ```

---

### Task 6: The guides

**Files:**
- Modify: `docs/sign-ins.md` ("agy and Codex", "When checks run", "When a program's sign-in fails" ("After an assignment, `gone` waits for a reading", "When it lifts"), "Every sentence", "Not built yet")
- Modify: `docs/agent-programs.md` ("agy's variables", "agy": "Its sign-in is the machine's" and "Its plan", the routes' `POST /v1/programs/check`, the client calls' `check_programs()`, "Not built yet")
- Modify: `docs/limits.md` ("The plan's windows": "agy's plan run" and "A wrong hold"; "What the app shows": the plan note's line; "The API": `plan_notes`)

**Interfaces:**
- Consumes: the sentences of Global Constraints; Tasks 1 to 5's behaviour.
- Produces: nothing in code.

- [ ] **Step 1: Write the guides.**
  `docs/sign-ins.md`:
  - **agy and Codex**, its first paragraph replaced: agy's row is checked by the plan run the daemon makes for agy's plan anyway (`agy -p /usage` in `<home>/agy-plan`, with the version check's environment, at most 15 seconds: [agent programs](agent-programs.md#agy)); no other run of agy is made for it. Then a table with the rows of the Global Constraints' sentence table (case, state, sentence). Then: the check never reads `signed_out` or `refused` from agy's output, since what a signed-out agy prints for `/usage` was never recorded ([not built yet](#not-built-yet)); a run that failed with agy's own words (`API key not valid`, `authentication required`) reads `unknown` with its own sentence, and holds nothing: the first refused turn holds agy `refused`, as before. A key or Google Cloud credentials in effect are read from the names, as [agent programs](agent-programs.md#agys-variables) says, never from a value, and then nothing runs.
    **When it runs:** as every row with a check ([when checks run](#when-checks-run)). A check nobody asked for (the start's, the interval's, a change's) reads agy's last version check and the plan run's last answer for the same agy file and version, whatever their age, and checks agy's version only when none is held (the daemon's start, or after agy's plugin is installed through SmithAgents, turned on or given settings) and runs `/usage` only when none is kept for that file and version (the daemon's start, or the first check after agy is installed through SmithAgents): so these checks add no run of agy, and the row's checked time is that run's end, which can be older than the check before it, or than a refused turn. A person's check (**Check now**, Check all, and the check after an assignment of agy) runs `/usage` anew: one run each, two when an assignment lands while the row is being checked; a press while the row is being checked joins that check and takes its answer. Two exceptions. A last answer that may have cost a model turn ([limits](limits.md#the-plans-windows), "A plan run that may have cost a turn") is not run again by a person's check: the row says `agy's last plan report could not be read and may have cost a model turn, so the daemon does not run it again until Check again, a new version of agy or a restart. Press Check again beside agy's plan note in Settings, Limits, to run it once, then Check now here.`, and once that Check again has run it, Check now here runs it anew. An agy that refused its own folder is not run either: the row says the program status's sentence, and Check again reads that agy again ([agent programs](agent-programs.md#agy)).
    **A turn's refusal:** a person's check (Check now) ends it when `/usage` reads and no key or Google Cloud credentials are in effect; with either in effect the check runs nothing, and only **Try again** on agy's row ends it; a restart does not. While it stands, the hold's own sentence is in the program's status and in a message refused while it stands; Sign-ins shows the held line, the row's `agy refused the agents' sign-in.` and Try again, and the intent its Waiting line, as for Claude Code. A turn of agy that completed after the last check makes the row `signed_in`, as Claude Code's, until the next check says what it reads (the line under the row says the turn ran). The `gone` paragraph's sentence stays. The Codex paragraph stays.
  - **When checks run:** "The agents rows (Claude Code's and agy's) are checked once when the daemon starts."; the first sentence adds that agy's plan run ends within 15 seconds, and that agy's checks nobody asked for read its last version check and plan run and run nothing new while those are held.
  - **When a program's sign-in fails:** "After an assignment, `gone` waits for a reading" says "(Codex, whose check is not built)" where it says "(agy and Codex, whose checks are not built)"; "When it lifts", the row of a turn's refusal, adds after "a check that a person asked for (Check now) finds the program signed in": "(agy: its `/usage` read, with no key or Google Cloud credentials in effect)".
  - **Every sentence:** the agy rows of the sentence table that are not there yet: `signed_in` from `/usage` (no sentence, `[agent_env]` names agy's variables), `/usage`'s own refusal (`PLAN_REFUSED`'s sentence), the key's, the credentials', the could-not-read (`PLAN_UNREAD`'s) and the pinned (`PLAN_PINNED`'s); the not-assigned sentence is already in the table, and its row is not repeated. "agents, the file not found" becomes `PROGRAM was not found on the machine the daemon runs on.`; "agents, Claude Code turned off" and "Claude Code cannot run" name `PROGRAM`. The `refused` row's case does not change (it is a turn's refusal).
  - **Not built yet:** the first bullet speaks of Codex alone (its `codex login status`, what a turn of Codex prints, its sign-out; Codex's row says `This daemon cannot run Codex yet.` and runs nothing; a sign-out of agy is refused, since it keeps one login for the whole user); a new bullet: **What a signed-out agy prints for `/usage`.** It was never recorded: the check reads agy's own refusal only from a run that fails with it, as `unknown` with its own sentence, and anything else as `unknown`. A new bullet: **Whether `agy --version` touches the login** was never recorded, so agy's checks nobody asked for run none of their own: agy installed, updated or removed outside SmithAgents is seen by them only after a turn, Check again, a person's check or a restart.

  `docs/agent-programs.md`:
  - **agy's variables**, the key-use bullet ends: the same reading of names tells agy's sign-in check whether agy's agents run on a key, on Google Cloud credentials (`AGY_ADC_AUTH`, any value but an empty one) or on its stored login; with either of the first two the check runs nothing ([sign-ins](sign-ins.md#agy-and-codex)).
  - **agy**, "Its sign-in is the machine's" adds: agy's row in Sign-ins is checked by its plan run ([sign-ins](sign-ins.md#agy-and-codex)). "Its plan" adds: its row's checks in Sign-ins that nobody asked for read agy's last version check and its last answer for that file and version, whatever their age, and check or run only when there is none; a person's check there (Check now, Check all, the check after an assignment of agy) runs it anew, unless that answer may have cost a model turn (then Check again beside agy's plan note in Settings, Limits, first); a run that fails with agy's own refusal of its sign-in (`API key not valid`, `authentication required`) reads `unknown` on agy's row, with its own sentence, and holds nothing, and its text is never logged.
  - **The routes**, `POST /v1/programs/check`: "or up to twice that (30 seconds) while a turn's plan run is in progress" becomes "or up to twice that (30 seconds) while another plan run, a turn's or one for agy's row in Sign-ins, is in progress".
  - **The client's calls**, `check_programs()`: "(up to 30 while a turn's plan run is in progress, which it waits for)" becomes "(up to 30 while another plan run, a turn's or one for agy's row in Sign-ins, is in progress, which it waits for)".
  - **Not built yet:** the sign-in checks bullet speaks of Codex alone ("The sign-in check of Codex: `codex login status`, built with its adapter. Until then Codex's row says `This daemon cannot run Codex yet.` and runs nothing."). Plan 6 of E1 edits the same bullet: whichever of the two merges second keeps Codex's check alone there.

  `docs/limits.md`, only where agy's row's checks make it untrue (its "A plan run that may have cost a turn" stays as it is: no check of agy's row runs a pinned answer again for the same file and version):
  - **agy's plan run**: "after the daemon's start check, at Check again and after each turn of agy; an answer less than a minute old, for the same agy file and version, is used again instead, so it runs at most once a minute." becomes "after the daemon's start check, at Check again, after each turn of agy, at a person's check of agy's row in Sign-ins (Check now, Check all, and the check after an assignment of agy) and at the first check of that row after agy is installed through SmithAgents ([sign-ins](sign-ins.md#agy-and-codex)); an answer less than a minute old, for the same agy file and version, is used again instead, except by a person's check of agy's row, so apart from a person's checks of agy's row in Sign-ins it runs at most once a minute. agy's row's other checks read the last answer for the same agy file and version, whatever its age, and run nothing of their own while there is one."
  - **A wrong hold**: "(for agy, also from Check again, once its last plan run is a minute old)" becomes "(for agy, also from Check again, once its last plan run is a minute old, and from a person's check of agy's row in Sign-ins)".
  - **What the app shows**, the plan note's line: "(at most 15 seconds more, or up to 30 while a turn's plan run is in progress, which it waits for)" becomes "(at most 15 seconds more, or up to 30 while another plan run, a turn's or one for agy's row in Sign-ins, is in progress, which it waits for)".
  - **The API**, `plan_notes`: its parenthesis "(Check again makes one, and so does the end of a turn of agy once agy's file or version has changed)" becomes "(Check again makes one, and so do the end of a turn of agy and a person's check of agy's row in Sign-ins once agy's file or version has changed, and so does the first check of agy's row in Sign-ins after agy is installed through SmithAgents)".

- [ ] **Step 2: Check the words.**
  Run: `cargo test -p smithagents-server --test vocabulary` and `cargo test -p smithagents-app --test vocabulary`
  Expected: PASS. Read the three guides' changed paragraphs once against the Global Constraints' sentences: each quoted sentence is character for character the same.

- [ ] **Step 3: The full check, then commit.**
  The builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates the task touches (decision 136). The full check, from the worktree's root, in the foreground: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`; judged by `cargo test exit 0` and the three other exits (read every `… exit` line), never by pass counts.
  ```bash
  git add docs/sign-ins.md docs/agent-programs.md docs/limits.md
  git commit -m "docs: agy's sign-in check in the guides"
  ```
