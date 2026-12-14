# Agent Programs in the App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-13.** Written against `main` at `42ee511c` and against D7 plan 2's revised draft (`.superpowers/roadmap/drafts/2026-12-13-prompt-based-operations-in-the-app.md`); revised after its pre-flight; revised after its second pre-flight, on `main` at `a336d024`, where D7 plan 2 is merged; not built. The sixth plan of part E1 (item 6 of the design's "Suggested split into plans": the app). The app that ships is the native one (`crates/app`, GPUI and the Kit); `web/` is not touched (decision 351). Codex stays parked (decision 65): the app shows it and offers it nowhere. **Ten tasks. The wire does not change: `PROTOCOL` stays 23, no migration.**
>
> **Built after D7 plan 2, which is merged (`a336d024`).** Every task that meets a file D7 plan 2 changed uses its names as `main` has them: `chat_vm::program_model_menu` and `program_effort_menu` (its Task 6), `AgentDefaultsSection::new`'s `caps` group (its Task 11), the agent card's Operation detail and `CardSources` (its Task 4), `SettingsSection::PromptOperations` (its Task 7), and the Settings test windows' rooms (`OPERATIONS_SECTION_ROOM`, `OPERATION_CAPS_ROOM`).
>
> **Before building** (re-read on `main`):
> - The daemon's line cites (every cite into `crates/server/`) are `a336d024`'s: where `main` has moved past it, find each again by its text.

**Goal:** The app shows each agent program of the shown runtime and lets a person act on it: a Program menu and an Agent programs group in Settings, Agent defaults (status lines, Install, Model, Effort, agy's lines, a held program's line and Try again, git's line and Check again), the program in New agent, the agent rows, the intent editor and the Now block, a held program's lines wherever the queue says why it waits, agy's shared sign-in sentence, and the remote check's install clause.

**Architecture:** Every text is made by GPUI-free view models: a new `programs_vm.rs` for the programs, plus small changes to `limits_vm`, `intent_vm`, `view_models`, `agent_card_vm` and `check_vm`. The link gains three commands on its existing seams (`ProgramCommands::install_plan` and `install`, `IntentCommands::set_intent_program`, a `program` on `AgentCommands::create_agent`), each faked in tests. Settings draws one new entity, `AgentProgramsGroup`, which writes the agent defaults through the existing `DefaultsCoordinator` and runs its own program commands through one `CommandSlot`. The root tells its shell whether another runtime on this computer is listed (`WorkspaceMeta::others_here`), the one fact agy's shared sign-in sentence needs that a shell lacks.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` (headless `#[gpui_kit::test]`); tokio in the link; the client's existing calls. No new crate dependency.

**Spec:** `docs/superpowers/specs/2026-11-29-agent-programs-design.md`: read "The app", "agy's sign-in and the owner's rule", "Installing a program, and mise", "Where a program must be" (its git and remote-check parts), "Every sentence the daemon writes" and "How it is tested" before any task. As built: `docs/agent-programs.md`, `docs/sign-ins.md`, `docs/limits.md`, and the wire in `crates/core/src/program.rs` and `crates/core/src/plugin.rs` (`InstallItem`, `InstallPlan`, `InstallAnswer`).

## What `main` has of item 6, and what this plan builds

| Piece of the design's "The app" | On `main` at `a336d024` | This plan |
| --- | --- | --- |
| The app reads `GET /v1/programs` at connect and on `programs_updated` | **Built**: `link::programs::status_at_connect`, `reread_status`; `ShellModel::programs`, `IntentsState::programs` | uses it |
| Agent defaults: `Program` menu and its help | **Lacks**: `AgentDefaultsSection` draws the queue limit, `IsolationGroup`, `SandboxGroup` | Task 4 |
| Agent programs group: a block per program with its status line | **Lacks** | Tasks 1, 4 |
| git's line and **Check again** at the group's foot | **Lacks**: `ProgramCommands::check_programs` is built; Limits' plan note (`views/settings/limits.rs:127`), the Sandbox group (`views/settings/sandbox.rs:362`) and Isolation's engine `Check` (`views/settings/isolation.rs:319`) run it | Tasks 1, 4 |
| agy's three lines in its block (FAQ, shared sign-in, own folder) | **Partial**: the FAQ is on agy's Sign-ins row (`sign_ins_vm::AGY_FAQ_TEXT`); the other two nowhere | Tasks 1, 4 |
| `Model` and `Effort` per program | **Lacks** in Settings; the composer has an agent's own menus (`chat_vm::model_menu`, `effort_menu`), which D7 plan 2 builds on `program_model_menu` and `program_effort_menu` | Task 5 |
| A held program's line and **Try again** in its block | **Lacks**; Try again is built on Sign-ins rows for `refused`, `account_on_hold`, `organization` (`SignInCommands::try_again`) | Tasks 1, 5 |
| **Install…**: the `GET` question, `Installing…`, `Installed: …`, a refusal, the by-hand link | **Lacks** in the app; the client's `install_plan` and `install_plugin_command`, and the core's `InstallPlan`, `InstallAnswer`, `InstallItem::said`, are built | Tasks 1, 3, 6 |
| New agent's program menu | **Lacks**: `AgentCommands::create_agent` takes no program; the client's `create_agent_with` does | Tasks 3, 7 |
| An agent's row names its program; a warning | **Partial**: the hover card names it (`agent_card_vm::PROGRAM_LABEL`); the row and its label do not | Task 8 |
| An `unknown_version` program's sentence in the runtime's info and the agent rows' cards | **Lacks**: the daemon sends it as the status's `message` (`crates/server/src/programs.rs:111-118`, `:1703-1706`); only the block's line would show it | Tasks 1, 2, 8 (Decision 21) |
| The chat page's header names the program | **Built**: `chat_vm::header_detail` | nothing |
| The intent editor's Program menu; a card naming the program | **Lacks**: `IntentCommands` has no `set_intent_program` (the client has); `intent_vm::card` names none | Tasks 3, 9 |
| The Now block names the program before each window | **Partial**: plan notes are per program; window lines are not (`limits_vm::window_text`), and agy's read `gemini models.five hour` | Task 2 |
| A held program's lines (Waiting, runtime's info, Queue held) | **Partial**: sign-in reasons built (`waiting_sign_in_text`, `queue_held_sign_in_text`); the plan hold's lines name their program; `limit`, `failing` and probing lines lack, and so does each held program's line in the runtime's info | Tasks 1, 2 |
| git in the runtime's info | **Lacks** | Task 2 |
| agy's shared sign-in sentence (Sign-ins rows, agy's block) | **Lacks** (left here by the sign-ins plan) | Tasks 1, 4, 10 |
| The remote check's keys (`git=`, `mise=`, `claude=`, `agy=`, `codex=`, each with `_version=`) and "Check the machine" | **Built**: `tools_bootstrap.sh`, `remote::machine::Tool`, `check_vm::machine_text`, `tools_lines` | nothing |
| The remote check's sentences | **Partial**: `check_vm::no_agent_program_text` lacks the design's "install … with mise" clause; `missing_programs_text` keeps E1's `Not found on NAME: …`, which the design leaves as it is, and gains a clause of this plan's own (Decision 6) | Task 1 |
| Guides | **Partial**: "Not built yet" in `docs/agent-programs.md`, `docs/sign-ins.md`, `docs/plugins.md`; `docs/limits.md`'s Now block and holds; `docs/workspaces.md`'s Tools | Task 10 |

**Not in this plan:** the connect still waits up to 3 s for the plugin list, whose read runs agy's and Codex's `--version` (`docs/agent-programs.md`, "Not built yet"). The design no longer has a sentence for it; the guide's line stays.

## Global Constraints

- **Words.** The product is SmithAgents. A **Workspace** groups runtimes and never runs anywhere; a **runtime** is where agents run; a sandbox or a container is never a runtime. A program's install, state and hold are its runtime's daemon's: every sentence says "this runtime", never "this Workspace". `crates/app/tests/vocabulary.rs` reads every app string and every guide; every task that changes `crates/app` or `docs/` runs it.
- **Texts a person reads are quoted exactly** from this plan. Each is the design's unless "Texts this plan writes" lists it. No other wording.
- **A real run of `claude`, `agy` or `codex` spends the owner's money: no test, check or step runs one**, not even a `--version`. Tests use the stand-ins and the daemon's flags (`--claude-bin`, `--agy-bin`, `--codex-bin`); every daemon a test starts passes all three (`fake_claude()` and `smithagents_test_support::no_agy_or_codex`). Under cargo `SMITHAGENTS_NO_PROGRAM_LOOKUP=1` and `SMITHAGENTS_NO_MISE_INSTALL=1` are set by `.cargo/config.toml`: never clear them, and never drop a flag to "prove" the guard. No `#[ignore]` test that would run a real program. A stand-in is a guarded script warmed only through `smithagents_test_support::warm`.
- **No new automatic run of a program.** Nothing runs a program at the app's start, the daemon's start or on a timer. A check, an install or a Try again runs only on a person's press (Check again, Install, Try again). The owner's open question on agy's start-up check stands: this plan neither adds nor removes one.
- **Install asks first.** It shows the route's `GET` answer, mise and Node.js included when they are in it, and installs only when the person presses **Install** in the question. No test runs a real `mise`, `npm` or download: the app's tests use `FakePrograms`, and the one daemon test meets a refusal that comes before mise is looked for.
- **Nothing reads the operating system's keyring.**
- **Limits are each daemon's own.** A runtime's readings and holds are shown as that runtime's; nothing is summed or shared across runtimes; a switch of runtime makes a new shell.
- **The app's log holds counts and codes only:** never an agent's name, a path, a model typed, an install's item or spec, a sentence a program or the daemon said, an account or a label typed. Agent ids, program words (`agy`, `claude_code`) and control names are allowed. Failures are logged through `LinkError::logged`. A new view model that holds a path, a link, a machine's name or a daemon's sentence prints it in `Debug` as `Some(..)` or its length, by hand.
- **Tests never** launch the app outside the harness, capture the screen, list windows, open a native dialog, open a browser or post a real notification. They run headless through `#[gpui_kit::test]` and the view models.
- **Codex is shown, never offered:** it reads `unsupported`; every menu draws it disabled with its line; nothing this plan builds sends `codex` in a request.
- **Guides and comments**, the comments of test code included, name no decision, plan, task, branch or review item, and describe nothing unbuilt as built. The test code below names none.
- **The repository is public:** no personal names, emails, tokens, home-directory paths, account names or private repository names. Made-up values look made up: `/path/to/claude`, `/path/to/git`, `dev@build.example`, `build.example`, `5ecret`.
- **Fixtures are what the daemon sends.** Every `ProgramStatus` a test builds comes from `tests/common/programs.rs`' `program_entry` and `held` (Task 1), which give each state the `plugin_id`, `command` and `message` the daemon gives it (each cited there). A test changes a field only to test that field.
- **Room in the Settings test windows.** A task that makes Settings taller gives its new part a room constant and a fits-its-room test, as `crates/app/tests/sandbox_settings.rs`' `SANDBOX_PART_ROOM` does, and grows every Settings test window by it: the windows D7 plan 2's Tasks 7 and 11 grow (`settings_pane.rs`, `agent_defaults.rs`, `common/sandbox_part.rs`, `secrets_pane.rs`, `sign_ins_pane.rs`, `secrets_log.rs`, `sign_ins_log.rs`, `hosts_log.rs`, `isolation_log.rs`, `settings_clone.rs`, `meta_repo.rs`, `rail.rs`, `feedback_rail.rs`, `common/page.rs`, and `app_root.rs`' resize and its comment), D7 plan 2's own `operations_settings.rs`, `operation_caps.rs` and `operations_log.rs`' resize and its comment, and this plan's `agent_programs.rs` and `agent_programs_log.rs`. Each window's comment names the new room too. No Settings test file is claimed to pass unchanged.
- **Hard rules** (`rules.md`): work only in the worktree and branch given; never push, open a pull request, run `gh`, merge, force, amend, `git reset --hard` or bare `git stash`; never stop or signal a process you did not start; never install system software or run a global `rustup update`; `unsafe_code` is forbidden.
- **Lints.** `unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines` and `cognitive_complexity` are counted warnings; the baseline is 2923 on `main` at `a336d024`; no task raises it. New code: no `.unwrap()` or `.expect()` outside tests (a helper in a `tests/` file fails with `unwrap_or_else(|e| panic!("…: {e}"))`), `# Errors` on a public function returning `Result`, no function over about 100 lines, no more than 7 arguments. Every other lint fails the check.
- **Each task's checks:** `nice -n 10 cargo fmt --all --check`, the gate's own clippy command with the six `--force-warn` flags of `gate.sh` (line 92), `nice -n 10 cargo clippy --workspace --all-targets --message-format=short -- -D warnings --force-warn=clippy::unwrap_used --force-warn=clippy::expect_used --force-warn=clippy::missing_errors_doc --force-warn=clippy::too_many_lines --force-warn=clippy::cognitive_complexity --force-warn=clippy::cast_possible_wrap` (exit 0, and its lines matching `\.rs:[0-9]+:[0-9]+: warning`, counted as the gate counts them, no more than 2923), the test files the task names, and `--test vocabulary`. Then, as the last step before the commit, **the full check**: `bash ../../.superpowers/roadmap/gate.sh "$PWD"` from the worktree's root, in the foreground, judged by `cargo test exit 0` and the four other exits (clippy, fmt, themegen and contractgen), its `clippy baseline warnings N` no higher than 2923, never by pass counts. On `GATE BUSY` (exit 75), run the same command again.
- **One commit per task**, in the style of `git log`, its body saying what changed and why, ending with the co-author trailer the builder's session gives.
- **Numbers.** `smithagents_core::PROTOCOL` stays 23. No migration (`0023_prompt_operations.sql` stays the last).

## Decisions made while planning

1. **The wire does not change.** Every fact comes from `ProgramsStatus`, `AgentDefaults`, `LimitsStatus`, `SignInsOverview` and the install route as they are. *Cost if wrong:* none on the wire; a fact the app cannot read is inferred (Decisions 3 and 15).
2. **Try again is in the program's block in Settings, Agent defaults; the runtime's info shows each held program's line as text, then `Try again is in Settings, Agent defaults.` while any of them shows Try again there.** The design also puts Try again in the runtime's info. That popover takes no focus and holds nothing that does (`views/workspaces/card.rs`): a button there could not be reached by keyboard. *Cost if wrong:* one more press (Settings) to reach Try again.
3. **"Reset time believed" is read from the limits status.** `ProgramHold` carries no flag: the daemon sets a `limit` hold's `until` to a believed reset, or to a back-off. A `limit` hold whose `until` equals the `resets_at` of a plan window of the same program in the limits status reads the "resets" form; any other reads the "tried again" form. *Cost if wrong:* a line says "Claude Code is tried again at 12:40 PM" where "It resets at 12:40 PM" was meant: the same time, still true.
4. **A held program's lines, by reason.** Waiting and Queue held keep the built lines for every sign-in reason (`refused` included: the built words differ from the design's and stay). This plan adds `limit`, `failing` and probing (of those two), after the sign-in hold and before any limits hold. The program's block in Agent defaults and the runtime's info list every held program: the design's line for `limit`, `refused`, `failing` and probing; `sign_ins_vm::held_line` for the other sign-in reasons; `PROGRAM is held.` for a reason this build does not know. Try again shows where `HoldReason::lifted_by_try_again` is true and the hold is not probing. *Cost if wrong:* a sign-in reason's line in two wordings (Sign-ins' and Agent defaults').
5. **Which programs a menu offers.** Usable is every state but `turned_off`, `unsupported`, `missing` and `too_old` (the daemon's own rule). A program that is not usable, or that the status does not list, is in the menu, disabled, with its status line under its name and at the end of its accessible label (`PROGRAM, LINE`). The Kit's menu item has no tooltip, so the design's tooltip becomes that line. **No status, no choice:** while the programs status is unknown, the Program menu, New agent's program menu and the intent's Program menu are disabled; New agent's own click still works. *Cost if wrong:* an older daemon without `GET /v1/programs` gets no program menus.
6. **Codex: shown, never offered.** It reads `unsupported`, so it is disabled in every menu, and its block shows its status line alone (no Model, Effort or Install). The remote check's new install clause leaves it out. With no program found (the design's sentence and clause): `No agent program is installed on NAME, so agents cannot run there yet. Once the daemon runs, install Claude Code or agy from Settings, Agent defaults (with mise), or install one by hand there, and sign in there. SmithAgents never signs in for you.` (Since built: the sentence starts `Neither Claude Code nor agy is installed on NAME`, and shows whenever both are missing, Codex there or not; Codex is never named as a program agents can use.) With some missing, E1's `Not found on NAME: …` sentence stays and gains a third sentence, this plan's own (the design gives the clause to the first sentence alone): it names only the missing ones among Claude Code and agy, and is left out when only Codex is missing. *Cost if wrong:* Codex's model cannot be set in the app until Codex runs (the API still can).
7. **An `unsupported` line is always the daemon's `message`.** Every built-in program, Codex included, has an agent provider (`crates/server/src/plugins/embedded/codex.toml`, adapter `codex`), so the daemon sends its `plugin_id`, its `command` and its own sentence: `This daemon cannot run Codex yet.` (`crates/server/src/programs.rs:259`, set at `:1711` and `:1715`), or agy's refusal of `--gemini_dir` (`:292-294`, `:1730`). The app never matches a daemon sentence to choose its own words. With no `message` (a daemon that sends none), the line is the design's `This version of SmithAgents cannot run PROGRAM yet.`. *Cost if wrong:* the line reads "This daemon cannot run …" where the design writes "This version of SmithAgents cannot run …".
8. **agy's default model is a constant**, `gemini-4-carbon-medium`, its manifest's `default_model` (the design names an older model). `ProgramStatus` carries no default model and the wire does not change, so the constant is the app's only source. The Model menu's first item names it (Decision 9), and so does agy's note `agy's model names carry their effort, as gemini-4-carbon-medium does.` A test reads `crates/server/src/plugins/embedded/agy.toml` and fails when its `default_model` changes, and reads `claude-code.toml` to hold that Claude Code's names none. *Cost if wrong:* none while the test holds.
9. **Model and Effort are menus, built by D7 plan 2's `chat_vm::program_model_menu` and `program_effort_menu`**: the composer's own lists and rules. Model: the first item (`None`: the program's own model), then the status's `models` as the composer shows each, then a stored model the list lacks, by its id, checked. Effort: `Default thinking`, then the status's `efforts` (`Low thinking` … `Max thinking`), then a stored level the list lacks, checked. The first item names what clearing the setting runs. `program_model_menu` names in its parenthesis the model its `defaults` give the program, by that model's listed words (`model_item`: its label, and its note after ` · `), or by its id when the list lacks it, and reads `Default` alone with none. So it is never given the stored record (its first item would name the very model it clears); it is given `cleared_defaults(program)`: for agy a record whose agy model is `AGY_DEFAULT_MODEL`, which reads `Default (Gemini 4 Carbon (Medium))` with agy's manifest's list (`agy.toml:26`); `None` for Claude Code, whose manifest names no default model, which reads `Default`. Effort's defaults are `None` (no manifest names a default level): `Default thinking`. A program that lists no model and stores none has no Model menu, and one that lists no level has no Effort menu (agy has its note instead; Codex is Decision 6's). The daemon's refusal of a change shows under its menu. Both menus are disabled while the agent defaults are not read. *Cost if wrong:* a model the status does not list is set through the API only, as in the composer.
10. **Install's wait and ends.** It waits `LONG_OP_TOTAL_TIMEOUT` or the command timeout, whichever is longer (as `hosts_vm::CLONE_WAIT` does). Its plugin id and command come from the program's status (`plugin_id`, `command`), never a table. A refused `GET` shows the daemon's sentence under the block and asks nothing. A refused `POST` shows its sentence there. No answer in time, or a dropped connection: `DAEMON_SILENT_TEXT` there, and the block's status line tells the rest once the daemon publishes it. An answer with an empty `installed` (an older daemon) shows no `Installed:` line. After an answered install the link reads the programs status again, so the block changes without waiting for the event. Closing Settings or switching runtime drops the wait, never the daemon's install. *Cost if wrong:* a few minutes of not knowing; nothing is installed twice (the daemon runs one install at a time).
11. **New agent's program menu, when New agent is a picker.** When New agent's click does not ask (`NewAgentPlan` is not `Pick`), each item creates as that click does, under that program. When it is a picker (`NewAgentPlan::Pick`: several repositories, or one with a sandbox or the other isolation offered), the menu shows each usable program as a heading followed by that program's own repository entries (as New agent's picker lists them), rather than a submenu: the Kit's submenu row is not a node a headless test can name and press. *Cost if wrong:* a longer menu.
12. **An agent's row** always names its program in its accessible label, after the name, in the app's built lower-case state words: `Mercury, Codex, working` (the design writes `Working`). Line 1 is the intent design's (the dot, the name, the marks); the program's name goes after the agent's name and before the marks: in `status-warn` while the program is not usable or is held, whether or not it is the default program; else in the muted tone when it is not this runtime's default program; else not drawn. While the agent defaults are not yet read, only the warning case draws it. In the warning case a small `TriangleAlert` icon in `status-warn` goes before the program's name, and the label's program part reads `PROGRAM is held` (held) or `PROGRAM cannot run` (not usable, not held): `Mercury, Claude Code is held, working`; never the card's sentence, which carries times and machine names (coordinator's decision 368: colour is never the only cue). The status dot keeps meaning the agent's state alone (`state_dot`: idle a ring, working blue, done green, dead red): a warning tone there would hide a done or dead state. The hover card ends with the program's line (the warning in `status-warn`; Decision 21's note plain). Line 2 (the intent's title) is unchanged. *Cost if wrong:* every row's label grows by one word, and every test that pins a row's label changes.
13. **The intent's Program menu** shows while the intent is Complete (before Send) and Queued (before why it waits). The design says "while the intent is not Sent"; a draft has no action bar today and gets none. *Cost if wrong:* a draft's program is chosen once it is complete.
14. **The Now block's window names**: `PROGRAM, WINDOW` (`Claude Code, 5-hour window: …`); a name with a group (agy's `gemini_models.five_hour`) reads `PROGRAM, Group, WINDOW`, the group with `_` as spaces and its first letter upper-cased, the window through the built `window_name` (`agy, Gemini models, 5-hour window: …`). *Cost if wrong:* one function's words.
15. **agy's shared sign-in sentence** needs three facts. "Another runtime on this computer": a usable runtime on this computer in another Workspace of the app's list, which the root tells its shell (`WorkspaceMeta::set_others_here`) when it builds the shell and after every saved change of the list. The machine and user over SSH: the destination split at its last `@`. "An API key is named": agy's agents row in the sign-ins overview names `GEMINI_API_KEY` among its `variables`; with no overview or no agy row, nothing is said. *Cost if wrong:* the sentence is missing until the sign-ins overview is read.
16. **A note under the Program menu while agy is the default:** `agy is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. While agy is the default, intents are not polished: choose Claude Code to polish.` Its first sentence is the daemon's own (`programs::not_shown_to_polish`); the daemon runs no polish pass under agy (`programs::polishes`), and until now only the API could make agy the default. *Cost if wrong:* one line to drop once agy polishes.
17. **The remote check's `mise: not found.`** (a Fine line, built) stays, although the design says a missing mise is not reported: it is not a warning, and removing it changes what is shown. *Cost if wrong:* one Fine line.
18. **git's lines:** in Agent defaults, `git VERSION · PATH` (the design's), without a path `git VERSION`, without a version `git · PATH` or `git`, the daemon's sentence with the warning mark when missing, and `git: not checked yet.` when unchecked; in the runtime's info, `git VERSION`, the daemon's sentence with the warning mark when missing, and nothing when unchecked or without a version. *Cost if wrong:* one line's words.
19. **The runtime's line is marked while any program is held**, as the design says. The mark reads `info.held.is_some() || !info.programs.is_empty()`, and `programs` holds the held programs' lines alone (an `unknown_version` sentence goes in `notes`, Decision 21). The line's names end `, queue held` while the queue is held, as built, else `, a program held`. A probing hold counts: the daemon still sends it as the program's `hold` (`with_hold`, `crates/server/src/programs.rs:1786-1804`), and its line reads "is being tried again with one intent".
    - **Where a hold comes from.** A run's end: `ProgramService::record_run` (`programs.rs:2024-2051`) through `HoldState::run_ended` (`crates/server/src/program_hold.rs:372`), for any run of this daemon, a polish pass's included. The sign-in service: `set_hold_if` (`programs.rs:1909`) after a turn (`crates/server/src/sign_ins/mod.rs:946`) and after an interval check or a person's (`reconcile_row`, `sign_ins/mod.rs:1081-1087`), which sets a hold with no run at all. A stored hold is loaded when the daemon starts (`with_holds`, `programs.rs:1817`). So a hold can exist that no agent or intent of this runtime caused.
    - **When it ends.** A timed hold (`limit`, `failing`) turns probing at its `until` (`HoldState::expire`, `program_hold.rs:471`, run by the timer through `expire_due`, `programs.rs:2116`) and is lifted when the probe's run answers (`program_hold.rs:428-431`). Try again turns a hold probing at once (`programs.rs:2009`). The sign-in service lifts a sign-in hold when its check finds the sign-in fixed (`lift_hold_if`, `programs.rs:1972`; `sign_ins/mod.rs:1092`).
    - *Cost if wrong:* a probing hold of a program that runs nothing keeps the runtime's line marked until a run of that program answers, since nothing else lifts a probing `limit` or `failing` hold.
20. **The install question names each item** as the `GET` gives it: mise as `mise VERSION (in ~/.local/bin)` (its `place` without its last part), Node.js as `Node.js`, a command as `LABEL (SPEC)`. *Cost if wrong:* one function's words.
21. **An `unknown_version` program's sentence has a place of its own.** The daemon sends it as the status's `message` (`PROGRAM did not say its version; SmithAgents runs it anyway.`, `crates/server/src/programs.rs:111-118`, set at `:1703-1706`). The block's status line keeps its warning mark (the design's). The runtime's info draws it after the held programs' lines (`RuntimeInfoVm::notes`, plain), and an agent row's card ends with it (plain). It is not a warning anywhere else: the program runs, so it never marks the runtime's line, never tones a row's program name and is not in `program_warnings`. Its `Debug` prints `Some(..)` or a count. *Cost if wrong:* a plain line in two more places.
22. **A program hold beats a plan hold of the same program.** When an intent's program is held `limit` and the limits status also holds its plan, Waiting and Queue held read the program hold's line. *Cost if wrong:* the same wait in other words.

## Texts this plan writes

Every other quoted text is the design's or is built.

- Decision 2's `Try again is in Settings, Agent defaults.` (`programs_vm::TRY_AGAIN_IN_SETTINGS_TEXT`).
- Decision 19's `, a program held` (`workspace_vm::PROGRAM_HELD_TEXT`).
- Decision 6's two remote-check sentences (`check_vm`, Task 1); the second's install clause is this plan's own.
- Decision 16's note, Decision 18's git lines other than the design's, and `PROGRAM is held.` (Decision 4).
- The forms with a part missing: `Version V` (`ok` without a path); `Its version could not be read; it runs anyway.` (`unknown_version` without a path); `PROGRAM is held: its usage limit is reached.` and `PROGRAM is held: its last two runs failed before they began.` (no `until`); `git · PATH` and `git` (`ok` without a version).
- `Default (agy)`, the design's `Default (Claude Code)` with the other program.

The Model and Effort menus' items are the composer's (`chat_vm`, Decision 9): built, not written here.

## Review Focus

1. **An install that outlives the wait, or a press while one runs.** The block never says `Installed:` without an answer; Install, Check again and Try again send nothing while one runs; and the status line tells the end. Pinned by Task 6's `an_install_not_answered_in_time_says_so_and_sends_nothing_more` and `a_refused_question_asks_nothing`.
2. **Codex offered somewhere.** Every menu shows Codex disabled with its line, and no command carries `codex`. Pinned by Task 4's `codex_is_shown_disabled_in_the_program_menu`, Task 7's `codex_is_shown_disabled_and_never_created` and Task 9's `the_intent_menu_offers_no_codex`.
3. **A hold's time on another day, or a reset that is not believed.** "It resets" only when a plan window says so; a time on another day reads with its date. Pinned by Task 1's `a_limit_hold_says_it_resets_only_when_a_plan_window_says_so` and `a_hold_on_another_day_reads_with_its_date`.
4. **agy chosen as the default program**, which stops every polish pass. Pinned by Task 4's `agy_as_the_default_says_intents_are_not_polished`.
5. **A path, a model, a machine's name or a daemon's sentence in the log or a `Debug` print.** Pinned by Task 1's `nothing_private_is_printed`, Task 2's `the_runtime_info_lists_each_held_program_a_note_and_git`, Task 8's `a_row_of_a_program_that_cannot_run_carries_its_line`, and Task 6's `crates/app/tests/agent_programs_log.rs`.
6. **A program's warning hiding an agent's state, or a mark that stays.** The dot keeps the agent's state; the program's name carries the warning; the runtime's mark goes when the hold ends. Pinned by Task 8's `a_rows_program_name_is_warned_muted_or_left_out` and `a_held_programs_name_sits_after_the_agents_and_the_dot_keeps_its_state`, and Task 2's `a_held_program_marks_the_runtime_until_its_hold_ends`.

---

### Task 1: The texts of the agent programs

**Files:**
- Create: `crates/app/src/programs_vm.rs`; `crates/app/tests/programs_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod programs_vm;`, beside D7 plan 2's modules), `crates/app/src/check_vm.rs` (`no_agent_program_text`, `missing_programs_text`), `crates/app/tests/check_vm.rs` (its pins of those two sentences, lines 767 to 824 on `main`), `crates/app/tests/common/programs.rs` (the fixtures below), `crates/app/tests/common/sign_ins.rs` (`agy_row`)

**Interfaces:**
- Consumes: `sign_ins_vm::{Where, AGY_FAQ_TEXT, held_line, probing_text}`, `limits_vm::{LocalZone, at_text, moment_text}`, D7 plan 2's `chat_vm::{Menu, program_model_menu, program_effort_menu}`.
- Produces (`crates/app/src/programs_vm.rs`):
  ```rust
  pub const PROGRAM_CAPTION: &str = "Program";
  pub const PROGRAM_HELP: &str = "New agents and intents use this program unless you choose another. An agent keeps the program it was made with.";
  pub const AGY_DEFAULT_NOTE: &str = "agy is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. While agy is the default, intents are not polished: choose Claude Code to polish.";
  pub const AGENT_PROGRAMS_CAPTION: &str = "Agent programs";
  pub const CHECK_AGAIN_LABEL: &str = "Check again";
  pub const CHECKING_LABEL: &str = "Checking…";
  pub const INSTALL_LABEL: &str = "Install…";
  pub const INSTALL_CONFIRM_LABEL: &str = "Install";
  pub const INSTALLING_LABEL: &str = "Installing…";
  pub const TRY_AGAIN_LABEL: &str = "Try again";
  pub const TRY_AGAIN_IN_SETTINGS_TEXT: &str = "Try again is in Settings, Agent defaults.";
  pub const MODEL_CAPTION: &str = "Model";
  pub const EFFORT_CAPTION: &str = "Effort";
  pub const AGY_DEFAULT_MODEL: &str = "gemini-4-carbon-medium";
  pub const AGY_MODEL_NOTE: &str = "agy's model names carry their effort, as gemini-4-carbon-medium does.";
  pub const AGY_OWN_FOLDER_TEXT: &str = "SmithAgents runs agy in a folder of its own, so agents run by agy do not use your MCP servers, plugins or hooks.";
  pub const NEW_AGENT_PROGRAM_LABEL: &str = "Choose the program for a new agent";
  pub const INTENT_PROGRAM_CAPTION: &str = "Program:";

  pub fn usable(state: ProgramState) -> bool;
  /// `program`'s entry in `status`.
  pub fn program_status(status: &ProgramsStatus, program: AgentProgram) -> Option<&ProgramStatus>;
  #[derive(Clone, PartialEq, Eq)]
  pub struct StatusLineVm { pub text: String, pub warning: bool } // Debug by hand: the text's length and `warning`
  pub fn status_line(entry: &ProgramStatus, place: &Where) -> Option<StatusLineVm>;
  pub fn reset_believed(entry: &ProgramStatus, limits: Option<&LimitsStatus>) -> bool;
  pub fn held_text(entry: &ProgramStatus, limits: Option<&LimitsStatus>, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<String>;
  pub fn waiting_text(entry: &ProgramStatus, limits: Option<&LimitsStatus>, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<String>;
  pub fn queue_held_program_text(entry: &ProgramStatus, limits: Option<&LimitsStatus>, now: DateTime<Utc>, zone: &dyn LocalZone) -> Option<String>;
  pub fn try_again_shown(entry: &ProgramStatus) -> bool;
  /// `TRY_AGAIN_IN_SETTINGS_TEXT` while a listed program's `try_again_shown`; else `None`.
  pub fn try_again_where_text(status: Option<&ProgramsStatus>) -> Option<&'static str>;
  /// Each listed program that is held (`held_text`) or not usable (its status line), in ALL's order.
  pub fn program_warnings(status: Option<&ProgramsStatus>, place: &Where, limits: Option<&LimitsStatus>, now: DateTime<Utc>, zone: &dyn LocalZone) -> Vec<(AgentProgram, String)>;
  /// Each listed `unknown_version` program's `message`, in ALL's order.
  pub fn program_notes(status: Option<&ProgramsStatus>) -> Vec<(AgentProgram, String)>;
  #[derive(Clone, PartialEq, Eq)]
  pub struct ProgramChoiceVm { pub program: AgentProgram, pub usable: bool, pub line: Option<String> } // Debug by hand: `line` as Some(..)
  /// One per program of ALL, in its order; empty when `status` is None.
  pub fn program_choices(status: Option<&ProgramsStatus>, place: &Where) -> Vec<ProgramChoiceVm>;
  pub fn new_agent_item_text(program: AgentProgram, default: AgentProgram) -> String;
  pub fn intent_choice_text(choice: Option<AgentProgram>, default: AgentProgram) -> String;
  #[derive(Clone, PartialEq, Eq)]
  pub struct GitLineVm { pub text: String, pub warning: bool } // Debug by hand: the text's length and `warning`
  pub fn git_settings_line(git: &GitStatus) -> GitLineVm;
  pub fn git_info_line(git: &GitStatus) -> Option<GitLineVm>;
  pub fn install_offered(entry: &ProgramStatus) -> bool;
  pub fn install_note(entry: &ProgramStatus) -> String;
  pub fn by_hand_text(entry: &ProgramStatus) -> Option<String>;
  pub fn install_question(plan: &InstallPlan) -> String;
  pub fn installed_text(installed: &[InstallItem]) -> Option<String>;
  // (`agy_uses_key` was renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`. `uses_key` is `own_sign_in`.)
  pub fn agy_uses_key(overview: Option<&SignInsOverview>) -> Option<bool>;
  pub fn agy_shared_text(place: &Where, others_here: bool, uses_key: Option<bool>) -> Option<String>;
  /// What `program` runs with once its own model is cleared, as `program_model_menu`'s `defaults`: for agy a
  /// record whose agy model is `AGY_DEFAULT_MODEL`; `None` for the others, whose manifests name no default model.
  pub fn cleared_defaults(program: AgentProgram) -> Option<AgentDefaults>;
  pub fn with_program(defaults: AgentDefaults, program: AgentProgram) -> AgentDefaults;
  pub fn with_model(defaults: AgentDefaults, program: AgentProgram, model: Option<String>) -> AgentDefaults;
  pub fn with_effort(defaults: AgentDefaults, program: AgentProgram, effort: Option<Effort>) -> AgentDefaults;
  /// What a block needs besides its entry; `defaults` is the stored record, `None` while it is not read.
  // (Its field `agy_uses_key` was renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`.)
  #[derive(Clone, Copy)]
  pub struct BlockFacts<'a> { pub place: &'a Where, pub others_here: bool, pub agy_uses_key: Option<bool>, pub defaults: Option<&'a AgentDefaults>, pub limits: Option<&'a LimitsStatus>, pub now: DateTime<Utc>, pub zone: &'a dyn LocalZone }
  #[derive(Clone, PartialEq, Eq)]
  pub enum InstallOfferVm { Install { note: String }, ByHand { text: String, url: String } } // Debug by hand: the variant alone
  #[derive(Clone, PartialEq, Eq)]
  pub struct ProgramBlockVm {
      pub program: AgentProgram,
      pub name: String,
      pub status: Option<StatusLineVm>,
      pub install: Option<InstallOfferVm>,
      /// agy only: the FAQ, the shared sentence when it applies, its own folder.
      pub agy_lines: Vec<String>,
      /// `program_model_menu`'s menu; `None`: no Model menu.
      pub model: Option<Menu<String>>,
      /// agy's note under its Model menu.
      pub model_note: Option<String>,
      /// `program_effort_menu`'s menu; `None`: no Effort menu.
      pub effort: Option<Menu<Effort>>,
      pub held: Option<String>,
      pub try_again: bool,
  } // Debug by hand: `program`, and each other field as `Some(..)`, `None` or a count
  pub fn program_block(entry: &ProgramStatus, facts: &BlockFacts<'_>) -> ProgramBlockVm;
  ```
- Produces (`crates/app/tests/common/programs.rs`), every entry as the daemon sends it: `program_status` in `crates/server/src/programs.rs` (lines 1647 to 1746 on `main`), and `with_hold` (1786 to 1804):
  ```rust
  /// agy's first two models as its manifest lists them (`crates/server/src/plugins/embedded/agy.toml:26-27`).
  pub const AGY_MODELS: [(&str, &str); 2] =
      [("gemini-4-carbon-medium", "Gemini 4 Carbon (Medium)"), ("gemini-4-carbon-high", "Gemini 4 Carbon (High)")];
  // Built; unchanged: `CLAUDE_CODE_MODELS: [(&str, &str, Option<&str>); 5]`, Claude Code's five models as its manifest
  // lists them (`crates/server/src/plugins/embedded/claude-code.toml:30-50`): id, label, note.
  /// The daemon's sentence for a missing git (`GIT_MISSING` in `crates/server/src/programs.rs`).
  pub const GIT_MISSING: &str = "git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.";
  /// `program`'s entry in `state` as the daemon's `program_status` sends it; `SignedOut` is `held(program_entry(program, Ok), HoldReason::SignedOut, None)`.
  pub fn program_entry(program: AgentProgram, state: ProgramState) -> ProgramStatus;
  /// `entry` held for `reason` since 2026-11-28T14:00:00Z until `until`, not probing, as `with_hold` sends it: a
  /// sign-in reason (`HoldReason::is_sign_in`) turns `ok` and `unknown_version` into `signed_out`, its `message`
  /// the hold's sentence as `hold_sentence(program, reason, false)` writes it (`crates/server/src/program_hold.rs:567-598`,
  /// copied for the six sign-in reasons into a private `hold_sentence`).
  pub fn held(entry: ProgramStatus, reason: HoldReason, until: Option<DateTime<Utc>>) -> ProgramStatus;
  /// `entry`'s hold probing; a `signed_out` entry goes back to `ok` with no `message`, as `with_hold` sends a probing hold.
  pub fn probing(entry: ProgramStatus) -> ProgramStatus;
  /// These entries, git `ok` at `/path/to/git`, version 2.47.1; built on `programs_status(EngineState::Unknown)`.
  pub fn status_of(entries: Vec<ProgramStatus>) -> ProgramsStatus;
  /// git missing as the daemon sends it (`ProgramService::check_git`): no path, no version, `GIT_MISSING`.
  pub fn git_missing() -> GitStatus;
  /// The design's `GET /v1/limits` example (`tests/limits_vm.rs`' `EXAMPLE`, copied), with one plan window of
  /// `program` named `window` resetting at `resets_at` (RFC 3339), and no hold.
  pub fn limits_with_window(program: AgentProgram, window: &str, resets_at: Option<&str>) -> LimitsStatus;
  ```

  What `program_entry` gives each state, and where the daemon gives it (`crates/server/src/programs.rs` on `main`):

  | State | The daemon | `program_entry` |
  | --- | --- | --- |
  | every state | `plugin_id` and `command` from its provider (`:1662`, `:1664`); `minimum` and `install_url` from its manifest (`:1668-1671`, `:1673`); `installable` when its manifest's mise spec is valid, no flag overrides it and the daemon looks it up (`:1686-1693`); `modes`, `models` and `efforts` from its manifest (`:1677-1679`) | `claude-code`/`claude`, `agy`/`agy`, `codex`/`codex`; minimum `2.1.331`, `1.5.18`, `0.151.0` and each manifest's `install_url`; `installable: true`; Claude Code `CLAUDE_CODE_MODELS` and `Effort::ALL`, agy `AGY_MODELS` and no level, Codex neither; no check time, no hold |
  | `ok` | the file and version its check found (`:1696-1701`) | path `/path/to/<command>`, version its minimum |
  | `unknown_version` | the file, no version, `unknown_version_sentence` (`:1703-1706`; the sentence at `:111-118`) | path `/path/to/<command>`; `NAME did not say its version; SmithAgents runs it anyway.` |
  | `turned_off` | `for_message` (`:1711-1713`; `:256-258`) | `NAME is turned off on this runtime (its plugin, PLUGIN, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.` |
  | `unsupported` | `for_message` (`:1711`, `:1715`; `:259`) | `This daemon cannot run NAME yet.` |
  | `missing` | `for_message` (`:1711`, `:1734`; installable, `:263-267`) | `NAME is not installed on this runtime: no COMMAND where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.` |
  | `too_old` | the version found and `for_message` (`:1740-1742`; `:289-291`) | version `0.1.0`; `NAME 0.1.0 is older than MINIMUM, the oldest version SmithAgents works with. Update it on this runtime, then Check again in Settings, Agent defaults.` |
  | `signed_out` | only with a sign-in hold that is not probing, on `ok` or `unknown_version` (`:1800-1803`) | `held(program_entry(program, Ok), HoldReason::SignedOut, None)` |
  | `unchecked` | nothing more (`:1709`) | nothing more |

  A test that needs another value (a refusing agy's `--gemini_dir` sentence, a program not `installable`) changes that field alone, and sets the daemon's sentence for it where the daemon has one.
- Produces (`crates/app/tests/common/sign_ins.rs`): `pub fn agy_row(variables: &[&str]) -> SignIn` (`claude_row(SignInChoice::Machine, variables)` with the id `agents:agy`, the program agy and the name `agy`).

The texts, as the functions give them (`NAME` is `entry.name`; the time functions are `limits_vm`'s):

| Function | Case | Text |
| --- | --- | --- |
| `status_line` | `ok` | `Version {version} · {path}`; `Version {version}` without a path; `None` without a version |
| | `missing` | `Not installed on this computer.`; over SSH `Not installed on {host}.` |
| | `unknown_version` | `Installed at {path}. Its version could not be read; it runs anyway.`; without a path `Its version could not be read; it runs anyway.`; a warning |
| | `too_old` | `Version {version} is older than {minimum}, the oldest SmithAgents works with. Update it, then Check again.`; with either missing, the daemon's `message` |
| | `unsupported` | the daemon's `message`; with none, `This version of SmithAgents cannot run {NAME} yet.` (Decision 7) |
| | `turned_off` | `Turned off on this runtime (its plugin is disabled).` |
| | `signed_out` | `sign_ins_vm::held_line(program)`; a warning |
| | `unchecked` | `Not checked yet.` |
| `held_text` | probing | `sign_ins_vm::probing_text(program)` (`{NAME} is being tried again with one intent.`) |
| | `limit`, believed | `{NAME} is held: its usage limit is reached, until it resets {at_text(until)}.` |
| | `limit`, not believed | `{NAME} is held: its usage limit is reached, until {moment_text(until)}.` (no `until`: `{NAME} is held: its usage limit is reached.`) |
| | `refused` | `{NAME} is held: it refused its sign-in.` |
| | `failing` | `{NAME} is held: its last two runs failed before they began, until {moment_text(until)}.` (no `until`: ends `before they began.`) |
| | another sign-in reason | `sign_ins_vm::held_line(program)` |
| | `unrecognised` | `{NAME} is held.` |
| `waiting_text` | probing (`limit` or `failing`) | `Waiting: {NAME} is being tried again with one intent first.` |
| | `limit`, believed | `Waiting: {NAME}'s usage limit is reached. It resets {at_text(until)}.` |
| | `limit`, not believed | `Waiting: {NAME}'s usage limit is reached. {NAME} is tried again {at_text(until)}.` |
| | `failing` | `Waiting: {NAME}'s last two runs failed before they began. {NAME} is tried again {at_text(until)}.` |
| | another reason, no `until`, or no hold | `None` (a sign-in reason is the built line) |
| `queue_held_program_text` | `limit` | `Queue held: {NAME}'s usage limit is reached until {moment_text(until)}` |
| | `failing` | `Queue held: {NAME}'s runs fail before they begin` |
| | probing, another reason, no `until` | `None` |
| `try_again_where_text` | a listed program's `try_again_shown` | `Try again is in Settings, Agent defaults.` (Decision 2) |
| `program_notes` | `unknown_version` | the daemon's `message` (Decision 21) |
| `new_agent_item_text` | | `New agent with {name}`; the default's ends ` (default)` |
| `intent_choice_text` | | `None`: `Default ({default's name})`; `Some(p)`: its name |
| `git_settings_line` | `ok` | `git {version} · {path}`; without a path `git {version}`; without a version `git · {path}` or `git` |
| | `missing` | the daemon's `message`, a warning |
| | `unchecked` | `git: not checked yet.` |
| `git_info_line` | `ok` / `missing` / `unchecked` | `git {version}` (`None` without a version) / the daemon's `message`, a warning / `None` |
| `install_note` | | `Installs {NAME} on this runtime with mise, and mise itself (in ~/.local/bin) when it is not there.` |
| `by_hand_text` | `missing` or `too_old`, not `installable`, with an `install_url` | `Install {NAME} by hand on this runtime: {install_url}` |
| `install_question` | | `Install on this runtime, with mise: {items}? It can take a few minutes.` (Decision 20; joined by `, `) |
| `installed_text` | | `Installed: {each said(), joined by ", "}.`; `None` when empty |
| `agy_shared_text` | this computer, `others_here` | `Uses the Google sign-in stored for your user on this computer, the same as every runtime of yours here that uses agy without an API key, and Antigravity's own app. To give this runtime a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` |
| | this computer, no other | `Uses the Google sign-in stored for your user on this computer, shared with Antigravity's own app and any runtime you add here later. To give this runtime a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` |
| | SSH `USER@HOST` | `Uses the Google sign-in stored for {USER} on {HOST}, the same as every runtime that runs agy there as {USER} without an API key. To give this runtime a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` |
| | SSH, no `@` | `Uses the Google sign-in stored for the user it signs in as on {HOST}, the same as every runtime that runs agy there as that user without an API key. To give this runtime a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` |
| | `uses_key` is `Some(true)` or `None` | `None` |

`install_offered` is `missing` or `too_old`, `installable`, and both `plugin_id` and `command` present. `try_again_shown` is a hold whose reason is `lifted_by_try_again()` and that is not probing. `agy_uses_key` is `None` without an overview or an agy agents row, else whether its `variables` hold `GEMINI_API_KEY` (renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`). `program_block`: `unsupported` gives the status line and agy's lines only; any other state gives every part. `status` is `None` when the state is `signed_out` and `held` is `Some` (the hold's line is drawn once). `agy_lines` are `AGY_FAQ_TEXT`, the shared sentence when `Some`, then `AGY_OWN_FOLDER_TEXT`. `model` is `program_model_menu(entry.program, stored, Some(entry), cleared_defaults(entry.program).as_ref())` and `effort` is `program_effort_menu(entry.program, stored, Some(entry), None)`, each `stored` being `facts.defaults`' for the program (`None` while not read): Decision 9. `model_note` is `AGY_MODEL_NOTE` for agy while `model` is `Some`. `install` is `Install` when `install_offered`, else `ByHand` when `by_hand_text` is `Some`.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/programs_vm.rs`)

  ```rust
  mod common;

  use chrono::{DateTime, FixedOffset, Utc};
  use common::programs::{git_missing, held, limits_with_window, probing, program_entry, status_of, GIT_MISSING};
  use common::sign_ins::agy_row;
  use smithagents_app::programs_vm::*;
  use smithagents_app::sign_ins_vm::{Where, AGY_FAQ_TEXT};
  use smithagents_core::agent::{AgentProgram, Effort};
  use smithagents_core::intent::AgentDefaults;
  use smithagents_core::plugin::{InstallItem, InstallPlan};
  use smithagents_core::program::{GitState, GitStatus, HoldReason, ProgramState, ProgramStatus};
  use smithagents_core::sign_ins::SignInsOverview;

  fn utc(text: &str) -> DateTime<Utc> {
      text.parse().unwrap_or_else(|e| panic!("{text}: {e}"))
  }
  /// 10:04 AM where the app shows times (five hours west of UTC).
  fn now() -> DateTime<Utc> {
      utc("2026-11-28T15:04:05Z")
  }
  fn zone() -> FixedOffset {
      FixedOffset::west_opt(5 * 3600).unwrap_or_else(|| panic!("an offset"))
  }
  fn here() -> Where {
      Where::ThisComputer
  }
  fn dev() -> Where {
      Where::Ssh { destination: "dev@build.example".into(), port: None }
  }
  fn line(entry: &ProgramStatus, place: &Where) -> Option<(String, bool)> {
      status_line(entry, place).map(|l| (l.text, l.warning))
  }
  /// `program` `ok`, held for `reason` until `until`, as the daemon sends it.
  fn held_entry(program: AgentProgram, reason: HoldReason, until: Option<&str>) -> ProgramStatus {
      held(program_entry(program, ProgramState::Ok), reason, until.map(utc))
  }
  fn overview_with(variables: &[&str]) -> SignInsOverview {
      SignInsOverview { interval_mins: Some(15), sign_ins: vec![agy_row(variables)] }
  }

  #[test]
  fn each_state_has_its_line() {
      let claude = program_entry(AgentProgram::ClaudeCode, ProgramState::Ok);
      assert_eq!(line(&claude, &here()), Some(("Version 2.1.331 · /path/to/claude".into(), false)));
      let no_path = ProgramStatus { path: None, ..claude };
      assert_eq!(line(&no_path, &here()), Some(("Version 2.1.331".into(), false)));
      let missing = program_entry(AgentProgram::Agy, ProgramState::Missing);
      assert_eq!(line(&missing, &here()), Some(("Not installed on this computer.".into(), false)));
      assert_eq!(line(&missing, &dev()), Some(("Not installed on build.example.".into(), false)));
      assert_eq!(
          line(&program_entry(AgentProgram::Agy, ProgramState::UnknownVersion), &here()),
          Some(("Installed at /path/to/agy. Its version could not be read; it runs anyway.".into(), true))
      );
      assert_eq!(
          line(&program_entry(AgentProgram::Agy, ProgramState::TooOld), &here()),
          Some(("Version 0.1.0 is older than 1.5.18, the oldest SmithAgents works with. Update it, then Check again.".into(), false))
      );
      // Unsupported: the daemon's own sentence, whichever it is.
      let codex = program_entry(AgentProgram::Codex, ProgramState::Unsupported);
      assert_eq!(line(&codex, &here()), Some(("This daemon cannot run Codex yet.".into(), false)));
      let refusing = ProgramStatus {
          message: Some("This agy does not take --gemini_dir, which SmithAgents needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it on this runtime, then Check again in Settings, Agent defaults.".into()),
          ..program_entry(AgentProgram::Agy, ProgramState::Unsupported)
      };
      assert_eq!(line(&refusing, &here()).map(|l| l.0), refusing.message.clone());
      let silent = ProgramStatus { message: None, ..codex };
      assert_eq!(line(&silent, &here()).map(|l| l.0).as_deref(), Some("This version of SmithAgents cannot run Codex yet."));
      assert_eq!(
          line(&program_entry(AgentProgram::Agy, ProgramState::TurnedOff), &here()),
          Some(("Turned off on this runtime (its plugin is disabled).".into(), false))
      );
      assert_eq!(
          line(&program_entry(AgentProgram::Agy, ProgramState::Unchecked), &here()),
          Some(("Not checked yet.".into(), false))
      );
      assert_eq!(
          line(&program_entry(AgentProgram::ClaudeCode, ProgramState::SignedOut), &here()),
          Some(("Claude Code's agents wait until its sign-in is fixed.".into(), true))
      );
      for state in [ProgramState::Ok, ProgramState::UnknownVersion, ProgramState::SignedOut, ProgramState::Unchecked] {
          assert!(usable(state), "{state:?}");
      }
      for state in [ProgramState::TurnedOff, ProgramState::Unsupported, ProgramState::Missing, ProgramState::TooOld] {
          assert!(!usable(state), "{state:?}");
      }
  }

  #[test]
  fn a_limit_hold_says_it_resets_only_when_a_plan_window_says_so() {
      let claude = held_entry(AgentProgram::ClaudeCode, HoldReason::Limit, Some("2026-11-28T17:40:00Z"));
      let its_window = limits_with_window(AgentProgram::ClaudeCode, "five_hour", Some("2026-11-28T17:40:00Z"));
      assert!(reset_believed(&claude, Some(&its_window)));
      assert_eq!(
          held_text(&claude, Some(&its_window), now(), &zone()).as_deref(),
          Some("Claude Code is held: its usage limit is reached, until it resets at 12:40 PM.")
      );
      assert_eq!(
          waiting_text(&claude, Some(&its_window), now(), &zone()).as_deref(),
          Some("Waiting: Claude Code's usage limit is reached. It resets at 12:40 PM.")
      );
      assert_eq!(
          queue_held_program_text(&claude, Some(&its_window), now(), &zone()).as_deref(),
          Some("Queue held: Claude Code's usage limit is reached until 12:40 PM")
      );
      // agy's window at the same time does not make Claude Code's reset believed.
      let agys = limits_with_window(AgentProgram::Agy, "gemini_models.five_hour", Some("2026-11-28T17:40:00Z"));
      assert!(!reset_believed(&claude, Some(&agys)));
      assert!(!reset_believed(&claude, None));
      let agy = held_entry(AgentProgram::Agy, HoldReason::Limit, Some("2026-11-28T19:40:00Z"));
      assert_eq!(
          held_text(&agy, None, now(), &zone()).as_deref(),
          Some("agy is held: its usage limit is reached, until 2:40 PM.")
      );
      assert_eq!(
          waiting_text(&agy, None, now(), &zone()).as_deref(),
          Some("Waiting: agy's usage limit is reached. agy is tried again at 2:40 PM.")
      );
      assert_eq!(held_text(&program_entry(AgentProgram::ClaudeCode, ProgramState::Ok), None, now(), &zone()), None);
  }

  #[test]
  fn refused_failing_and_probing_have_their_lines() {
      let agy = held_entry(AgentProgram::Agy, HoldReason::Refused, None);
      assert_eq!(agy.state, ProgramState::SignedOut, "a sign-in hold arrives signed out");
      assert_eq!(held_text(&agy, None, now(), &zone()).as_deref(), Some("agy is held: it refused its sign-in."));
      assert_eq!(waiting_text(&agy, None, now(), &zone()), None, "a sign-in reason is the sign-ins' line");
      assert_eq!(queue_held_program_text(&agy, None, now(), &zone()), None);
      assert!(try_again_shown(&agy));
      let failing = held_entry(AgentProgram::ClaudeCode, HoldReason::Failing, Some("2026-11-28T19:40:00Z"));
      assert_eq!(
          held_text(&failing, None, now(), &zone()).as_deref(),
          Some("Claude Code is held: its last two runs failed before they began, until 2:40 PM.")
      );
      assert_eq!(
          waiting_text(&failing, None, now(), &zone()).as_deref(),
          Some("Waiting: Claude Code's last two runs failed before they began. Claude Code is tried again at 2:40 PM.")
      );
      assert_eq!(
          queue_held_program_text(&failing, None, now(), &zone()).as_deref(),
          Some("Queue held: Claude Code's runs fail before they begin")
      );
      assert!(try_again_shown(&failing));
      let probe = probing(failing);
      assert_eq!(held_text(&probe, None, now(), &zone()).as_deref(), Some("Claude Code is being tried again with one intent."));
      assert_eq!(
          waiting_text(&probe, None, now(), &zone()).as_deref(),
          Some("Waiting: Claude Code is being tried again with one intent first.")
      );
      assert_eq!(queue_held_program_text(&probe, None, now(), &zone()), None);
      assert!(!try_again_shown(&probe));
      let gone = held_entry(AgentProgram::ClaudeCode, HoldReason::Gone, None);
      assert_eq!(held_text(&gone, None, now(), &zone()).as_deref(), Some("Claude Code's agents wait until its sign-in is fixed."));
      assert!(!try_again_shown(&gone));
      let unknown = held_entry(AgentProgram::Agy, HoldReason::Unrecognised, None);
      assert_eq!(held_text(&unknown, None, now(), &zone()).as_deref(), Some("agy is held."));
      // Where Try again is, while a program shows it.
      assert_eq!(try_again_where_text(Some(&status_of(vec![agy]))), Some(TRY_AGAIN_IN_SETTINGS_TEXT));
      assert_eq!(try_again_where_text(Some(&status_of(vec![gone, probe]))), None);
      assert_eq!(try_again_where_text(None), None);
  }

  #[test]
  fn a_hold_on_another_day_reads_with_its_date() {
      let agy = held_entry(AgentProgram::Agy, HoldReason::Limit, Some("2026-11-30T05:00:00Z"));
      assert_eq!(
          held_text(&agy, None, now(), &zone()).as_deref(),
          Some("agy is held: its usage limit is reached, until Nov 30 at 12:00 AM.")
      );
      assert_eq!(
          waiting_text(&agy, None, now(), &zone()).as_deref(),
          Some("Waiting: agy's usage limit is reached. agy is tried again on Nov 30 at 12:00 AM.")
      );
      assert_eq!(
          queue_held_program_text(&agy, None, now(), &zone()).as_deref(),
          Some("Queue held: agy's usage limit is reached until Nov 30 at 12:00 AM")
      );
  }

  #[test]
  fn the_menus_offer_usable_programs_and_show_the_rest_disabled() {
      let status = status_of(vec![
          program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
          program_entry(AgentProgram::Agy, ProgramState::Missing),
          program_entry(AgentProgram::Codex, ProgramState::Unsupported),
      ]);
      let choices = program_choices(Some(&status), &here());
      assert_eq!(
          choices,
          [
              ProgramChoiceVm { program: AgentProgram::ClaudeCode, usable: true, line: None },
              ProgramChoiceVm { program: AgentProgram::Agy, usable: false, line: Some("Not installed on this computer.".into()) },
              ProgramChoiceVm { program: AgentProgram::Codex, usable: false, line: Some("This daemon cannot run Codex yet.".into()) },
          ]
      );
      assert!(program_choices(None, &here()).is_empty());
      let short = status_of(vec![program_entry(AgentProgram::ClaudeCode, ProgramState::Ok)]);
      assert_eq!(
          program_choices(Some(&short), &here())[1],
          ProgramChoiceVm { program: AgentProgram::Agy, usable: false, line: None }
      );
      assert_eq!(new_agent_item_text(AgentProgram::ClaudeCode, AgentProgram::ClaudeCode), "New agent with Claude Code (default)");
      assert_eq!(new_agent_item_text(AgentProgram::Agy, AgentProgram::ClaudeCode), "New agent with agy");
      assert_eq!(intent_choice_text(None, AgentProgram::ClaudeCode), "Default (Claude Code)");
      assert_eq!(intent_choice_text(None, AgentProgram::Agy), "Default (agy)");
      assert_eq!(intent_choice_text(Some(AgentProgram::Codex), AgentProgram::ClaudeCode), "Codex");
      // A held program is usable and is named among the warnings; a missing one too.
      let mut held_status = status.clone();
      held_status.programs[0] = held_entry(AgentProgram::ClaudeCode, HoldReason::Refused, None);
      assert_eq!(
          program_warnings(Some(&held_status), &here(), None, now(), &zone()),
          [
              (AgentProgram::ClaudeCode, "Claude Code is held: it refused its sign-in.".to_owned()),
              (AgentProgram::Agy, "Not installed on this computer.".to_owned()),
              (AgentProgram::Codex, "This daemon cannot run Codex yet.".to_owned()),
          ]
      );
      // An unknown version is a note, not a warning.
      let noted = status_of(vec![
          program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
          program_entry(AgentProgram::Agy, ProgramState::UnknownVersion),
      ]);
      assert!(program_warnings(Some(&noted), &here(), None, now(), &zone()).is_empty());
      assert_eq!(
          program_notes(Some(&noted)),
          [(AgentProgram::Agy, "agy did not say its version; SmithAgents runs it anyway.".to_owned())]
      );
      assert!(program_notes(None).is_empty());
  }

  #[test]
  fn install_says_what_it_installs_before_and_after() {
      let mut claude = program_entry(AgentProgram::ClaudeCode, ProgramState::Missing);
      assert!(install_offered(&claude));
      assert_eq!(
          install_note(&claude),
          "Installs Claude Code on this runtime with mise, and mise itself (in ~/.local/bin) when it is not there."
      );
      let plan = InstallPlan { will_install: vec![InstallItem::mise("2026.11.9", "~/.local/bin/mise"), InstallItem::command("Claude Code", "claude")] };
      assert_eq!(
          install_question(&plan),
          "Install on this runtime, with mise: mise 2026.11.9 (in ~/.local/bin), Claude Code (claude)? It can take a few minutes."
      );
      let with_node = InstallPlan { will_install: vec![InstallItem::node("node@lts"), InstallItem::command("Pretty", "npm:pretty-tool")] };
      assert_eq!(
          install_question(&with_node),
          "Install on this runtime, with mise: Node.js, Pretty (npm:pretty-tool)? It can take a few minutes."
      );
      assert_eq!(installed_text(&plan.will_install).as_deref(), Some("Installed: mise 2026.11.9, Claude Code."));
      assert_eq!(installed_text(&[]), None);
      claude.installable = false;
      assert!(!install_offered(&claude));
      assert_eq!(
          by_hand_text(&claude).as_deref(),
          Some("Install Claude Code by hand on this runtime: https://code.claude.com/docs/en/setup")
      );
      claude.installable = true;
      claude.plugin_id = None;
      assert!(!install_offered(&claude), "no plugin, no route");
      assert!(!install_offered(&program_entry(AgentProgram::ClaudeCode, ProgramState::Ok)));
  }

  #[test]
  fn git_has_its_lines() {
      let ok = GitStatus { state: GitState::Ok, path: Some("/path/to/git".into()), version: Some("2.47.1".into()), message: None, checked_at: None };
      assert_eq!(git_settings_line(&ok), GitLineVm { text: "git 2.47.1 · /path/to/git".into(), warning: false });
      assert_eq!(git_info_line(&ok), Some(GitLineVm { text: "git 2.47.1".into(), warning: false }));
      let no_version = GitStatus { version: None, ..ok };
      assert_eq!(git_settings_line(&no_version).text, "git · /path/to/git");
      assert_eq!(git_info_line(&no_version), None);
      let missing = git_missing();
      assert_eq!(git_settings_line(&missing), GitLineVm { text: GIT_MISSING.into(), warning: true });
      assert_eq!(git_info_line(&missing).map(|l| l.warning), Some(true));
      let unchecked = GitStatus { state: GitState::Unchecked, message: None, ..missing };
      assert_eq!(git_settings_line(&unchecked).text, "git: not checked yet.");
      assert_eq!(git_info_line(&unchecked), None);
  }

  #[test]
  fn agys_shared_sign_in_sentence_follows_where_it_runs() {
      assert!(agy_shared_text(&here(), true, Some(false)).is_some_and(|t| t.starts_with(
          "Uses the Google sign-in stored for your user on this computer, the same as every runtime of yours here"
      )));
      assert!(agy_shared_text(&here(), false, Some(false)).is_some_and(|t| t.contains("any runtime you add here later")));
      assert!(agy_shared_text(&dev(), false, Some(false)).is_some_and(|t| t.starts_with(
          "Uses the Google sign-in stored for dev on build.example, the same as every runtime that runs agy there as dev without an API key."
      )));
      let alias = Where::Ssh { destination: "build.example".into(), port: Some(2222) };
      assert!(agy_shared_text(&alias, false, Some(false)).is_some_and(|t| t.contains("for the user it signs in as on build.example")));
      assert_eq!(agy_shared_text(&here(), true, Some(true)), None);
      assert_eq!(agy_shared_text(&here(), true, None), None);
      // (`agy_uses_key` was renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`.)
      assert_eq!(agy_uses_key(Some(&overview_with(&["GEMINI_API_KEY"]))), Some(true));
      assert_eq!(agy_uses_key(Some(&overview_with(&[]))), Some(false));
      assert_eq!(agy_uses_key(Some(&SignInsOverview { interval_mins: None, sign_ins: vec![] })), None);
      assert_eq!(agy_uses_key(None), None);
  }

  #[test]
  fn a_block_has_the_parts_its_state_allows() {
      let place = here();
      // (`agy_uses_key` was renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`.)
      let facts = BlockFacts { place: &place, others_here: false, agy_uses_key: Some(false), defaults: None, limits: None, now: now(), zone: &zone() };
      let agy = program_block(&program_entry(AgentProgram::Agy, ProgramState::Ok), &facts);
      assert_eq!(agy.status.map(|l| l.text).as_deref(), Some("Version 1.5.18 · /path/to/agy"));
      assert_eq!(agy.agy_lines.len(), 3);
      assert_eq!(agy.agy_lines[0], AGY_FAQ_TEXT);
      assert!(agy.agy_lines[1].contains("any runtime you add here later"));
      assert_eq!(agy.agy_lines[2], AGY_OWN_FOLDER_TEXT);
      let model = agy.model.unwrap_or_else(|| panic!("agy's Model menu"));
      assert_eq!(model.items.first(), Some(&(None, "Default (Gemini 4 Carbon (Medium))".to_owned())), "what clearing it runs");
      assert_eq!(model.items.len(), 3);
      assert_eq!(model.chosen, None);
      assert_eq!(agy.model_note.as_deref(), Some(AGY_MODEL_NOTE));
      assert_eq!(agy.effort, None, "agy lists no level");
      assert_eq!((agy.install, agy.held, agy.try_again), (None, None, false));

      let claude = program_block(&program_entry(AgentProgram::ClaudeCode, ProgramState::Missing), &facts);
      assert!(matches!(&claude.install, Some(InstallOfferVm::Install { note }) if note.starts_with("Installs Claude Code")));
      assert_eq!(claude.model.map(|menu| menu.items[0].1.clone()).as_deref(), Some("Default"));
      let effort = claude.effort.unwrap_or_else(|| panic!("Claude Code's Effort menu"));
      let texts: Vec<&str> = effort.items.iter().map(|(_, text)| text.as_str()).collect();
      assert_eq!(texts, ["Default thinking", "Low thinking", "Medium thinking", "High thinking", "Extra high thinking", "Max thinking"]);
      assert!(claude.agy_lines.is_empty());
      assert_eq!(claude.model_note, None);

      let codex = program_block(&program_entry(AgentProgram::Codex, ProgramState::Unsupported), &facts);
      assert!(codex.status.is_some());
      assert_eq!((codex.model, codex.install, codex.effort), (None, None, None));

      let signed_out = program_block(&held_entry(AgentProgram::Agy, HoldReason::Refused, None), &facts);
      assert_eq!(signed_out.status, None, "the hold's line is drawn once");
      assert_eq!(signed_out.held.as_deref(), Some("agy is held: it refused its sign-in."));
      assert!(signed_out.try_again);
  }

  #[test]
  fn a_stored_model_or_level_the_list_lacks_is_kept_and_checked() {
      let place = here();
      let mut stored = AgentDefaults::default();
      stored.programs.claude_code.model = Some("claude-next".into());
      stored.programs.claude_code.effort = Some(Effort::Max);
      // (`agy_uses_key` was renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`.)
      let facts = BlockFacts { place: &place, others_here: false, agy_uses_key: None, defaults: Some(&stored), limits: None, now: now(), zone: &zone() };
      let mut claude = program_entry(AgentProgram::ClaudeCode, ProgramState::Ok);
      claude.efforts = vec![Effort::Low, Effort::Medium, Effort::High];
      let block = program_block(&claude, &facts);
      let model = block.model.unwrap_or_else(|| panic!("a Model menu"));
      assert_eq!(model.items.last(), Some(&(Some("claude-next".to_owned()), "claude-next".to_owned())));
      assert_eq!((model.chosen.as_deref(), model.shown.as_str()), (Some("claude-next"), "claude-next"));
      assert_eq!(model.items[0].1, "Default", "the first item never names the model it clears");
      let effort = block.effort.unwrap_or_else(|| panic!("an Effort menu"));
      assert_eq!(effort.items.last(), Some(&(Some(Effort::Max), "Max thinking".to_owned())));
      assert_eq!(effort.chosen, Some(Effort::Max));
  }

  #[test]
  fn agys_default_model_is_its_manifests() {
      let manifest = |name: &str| {
          std::fs::read_to_string(format!("{}/../server/src/plugins/embedded/{name}.toml", env!("CARGO_MANIFEST_DIR")))
              .unwrap_or_else(|e| panic!("{name}'s manifest: {e}"))
      };
      assert!(manifest("agy").contains(&format!("default_model = \"{AGY_DEFAULT_MODEL}\"")));
      assert!(
          !manifest("claude-code").lines().any(|line| line.trim_start().starts_with("default_model")),
          "Claude Code's first item names no model"
      );
      assert!(AGY_MODEL_NOTE.contains(AGY_DEFAULT_MODEL));
      assert_eq!(
          cleared_defaults(AgentProgram::Agy).and_then(|defaults| defaults.programs.agy.model).as_deref(),
          Some(AGY_DEFAULT_MODEL)
      );
      assert_eq!(cleared_defaults(AgentProgram::ClaudeCode), None);
  }

  #[test]
  fn nothing_private_is_printed() {
      let place = dev();
      let mut stored = AgentDefaults::default();
      stored.programs.agy.model = Some("model-5ecret".into());
      // (`agy_uses_key` was renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`.)
      let facts = BlockFacts { place: &place, others_here: false, agy_uses_key: Some(false), defaults: Some(&stored), limits: None, now: now(), zone: &zone() };
      let old = ProgramStatus {
          path: Some("/path/to/5ecret/agy".into()),
          message: Some("older 5ecret".into()),
          install_url: Some("https://example.com/5ecret".into()),
          installable: false,
          ..program_entry(AgentProgram::Agy, ProgramState::TooOld)
      };
      let block = program_block(&old, &facts);
      let status = status_of(vec![old.clone()]);
      let choices = program_choices(Some(&status), &place);
      let missing_git = GitStatus { message: Some("git 5ecret".into()), ..git_missing() };
      let printed = format!(
          "{block:?} {:?} {:?} {choices:?} {:?} {:?}",
          block.status,
          block.install,
          git_settings_line(&missing_git),
          status_line(&old, &place)
      );
      for private in ["5ecret", "/path/to", "build.example", "example.com"] {
          assert!(!printed.contains(private), "{private} in {printed}");
      }
  }

  #[test]
  fn the_defaults_change_one_program_and_keep_the_rest() {
      let mut stored = AgentDefaults::default();
      stored.queue_limit = Some(3);
      stored.programs.claude_code.effort = Some(Effort::High);
      let set = with_model(stored.clone(), AgentProgram::Agy, Some("gemini-4-carbon-high".into()));
      assert_eq!(set.programs.agy.model.as_deref(), Some("gemini-4-carbon-high"));
      assert_eq!(set.programs.claude_code.effort, Some(Effort::High));
      assert_eq!(set.queue_limit, Some(3));
      assert_eq!(with_model(set, AgentProgram::Agy, None).programs.agy.model, None);
      assert_eq!(with_effort(stored.clone(), AgentProgram::ClaudeCode, None).programs.claude_code.effort, None);
      assert_eq!(with_program(stored, AgentProgram::Agy).program, AgentProgram::Agy);
  }
  ```

  In `crates/app/tests/check_vm.rs`, the pins of the two sentences (lines 767 to 824 on `main`) move to Decision 6's words:

  ```rust
  // (Since built: this one starts "Neither Claude Code nor agy is installed on build box", and "agy missing" below
  // reads "can use Claude Code only": Codex is never named as a program agents can use.)
  // none found
  "No agent program is installed on build box, so agents cannot run there yet. Once the daemon runs, install Claude Code or agy from Settings, Agent defaults (with mise), or install one by hand there, and sign in there. SmithAgents never signs in for you."
  // agy and Codex missing
  "Not found on build box: agy, Codex. Agents there can use Claude Code only until they are installed. Once the daemon runs there, Settings, Agent defaults, can install agy with mise."
  // agy missing
  "Not found on build box: agy. Agents there can use Claude Code and Codex only until they are installed. Once the daemon runs there, Settings, Agent defaults, can install agy with mise."
  ```

  and one test is added:

  ```rust
  #[test]
  fn codex_alone_missing_offers_no_install() {
      assert_eq!(
          missing_programs_text("build box", &[Tool::Codex]).as_deref(),
          Some("Not found on build box: Codex. Agents there can use Claude Code and agy only until they are installed.")
      );
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test programs_vm --test check_vm`. Expected: `unresolved import smithagents_app::programs_vm`, and the old remote-check sentences.

- [ ] **Step 3: Implement** the module as the Interfaces and the table give it. `status_line` reads an SSH `Where`'s host as its destination after the last `@`. `with_model` and `with_effort` reach a program's `ProgramDefaults` through a private `fn defaults_mut(settings: &mut ProgramSettings, program: AgentProgram) -> &mut ProgramDefaults` (`ProgramSettings` has `of` only; the core is not changed). In `check_vm`, a private `const INSTALLED_FROM_SETTINGS: [Tool; 2] = [Tool::ClaudeCode, Tool::Agy];` gives the clause's programs, joined by ` and `.

- [ ] **Step 4: Run them and see them pass** — the same command, and `--test vocabulary`.

- [ ] **Step 5: The checks** (Global Constraints), the full check, then commit:

  ```bash
  git add crates/app/src/programs_vm.rs crates/app/src/lib.rs crates/app/src/check_vm.rs crates/app/tests/programs_vm.rs crates/app/tests/check_vm.rs crates/app/tests/common/programs.rs crates/app/tests/common/sign_ins.rs
  git commit -m "feat(app): the texts of the agent programs, and the remote check's install clause"
  ```

---

### Task 2: A held program where the queue says why and on the runtime's line, git and notes in the runtime's info, and the Now block's program names

**Files:**
- Modify: `crates/app/src/limits_vm.rs` (`RuntimeInfoVm`, its `Debug` and `text`, `runtime_info`, `window_text`, a new `window_title`), `crates/app/src/intent_vm.rs` (`Holds`, `queued_reason`, `queued_reason_for`), `crates/app/src/views/intents/actions.rs` (the `Holds` it makes), `crates/app/src/shell_state/domains.rs` (`IntentsState::runtime_info` seeds the programs status), `crates/app/src/workspace_vm.rs` (`CardVm::program_held`, `CardVm::marked`, `PROGRAM_HELD_TEXT`, `with_held_program`, `with_runtime_line`), `crates/app/src/views/workspaces/card.rs` (`info_lines`; the mark at its four places, lines 976, 1031, 1061 and 1216 on `main`; the module comment's popover paragraph, lines 25 to 34, and `info_lines`' comment, lines 1267 to 1270)
- Test: `crates/app/tests/intent_vm.rs` (its two `Holds { .. }` literals gain `programs: None`; a new test), `crates/app/tests/limits_vm.rs` (the four pins of `window_text`'s lines at 429, 474, 497 and 527; its `info` helper's literal; new tests), `crates/app/tests/agent_defaults.rs` (its two Now-block pins at 994 and 1049), `crates/app/tests/workspace_vm.rs` (a new test), `crates/app/tests/sign_ins_card.rs` (a new test). No test on `main` loads a programs status with a hold (`git grep -n 'hold: Some\|ProgramHold {' main -- crates/app/tests` finds none), so no built pin of the runtime's names or mark changes.

**Interfaces:**
- Consumes: Task 1's `program_status`, `held_text`, `waiting_text`, `queue_held_program_text`, `try_again_where_text`, `program_notes`, `git_info_line`, `GitLineVm`, `TRY_AGAIN_IN_SETTINGS_TEXT`; `common::programs::{program_entry, held, probing, status_of, git_missing, GIT_MISSING}`.
- Produces:
  ```rust
  // limits_vm
  #[derive(Clone, PartialEq, Eq)]
  pub struct RuntimeInfoVm {
      pub held: Option<String>,
      /// Each held program's line (`held_text`; a probing hold's included), in AgentProgram::ALL's order.
      pub programs: Vec<String>,
      /// `try_again_where_text`'s line.
      pub try_again: Option<&'static str>,
      /// `program_notes`' sentences.
      pub notes: Vec<String>,
      pub git: Option<GitLineVm>,
      pub readings: Vec<String>,
  } // Debug by hand: `held`, the counts of `programs` and `notes`, whether `try_again` is there, `git`, `readings`
  impl RuntimeInfoVm {
      /// One line for a screen reader: every line the popover draws from it, in its order, joined with ", ".
      pub fn text(&self) -> String;
  }
  /// "Claude Code, 5-hour window"; "agy, Gemini models, 5-hour window".
  pub fn window_title(program: AgentProgram, window: &str) -> String;
  // intent_vm
  pub struct Holds<'a> {
      pub limits: Option<&'a LimitsStatus>,
      pub sign_ins: Option<&'a SignInsOverview>,
      pub programs: Option<&'a ProgramsStatus>,
      pub default_program: AgentProgram,
  }
  // workspace_vm
  /// What the card's names add while a program is held and the queue is not.
  pub const PROGRAM_HELD_TEXT: &str = ", a program held";
  pub struct CardVm {
      // as built, and:
      /// A program of the runtime is held (`RuntimeInfoVm::programs` is not empty).
      pub program_held: bool,
  }
  impl CardVm {
      /// Whether the runtime's line carries the mark: its queue or a program is held.
      pub fn marked(&self) -> bool;
  }
  /// `card` with `program_held` set to `held` and its names said again. Called before `card_with_sign_ins`, whose
  /// names read it too.
  pub fn with_held_program(card: CardVm, held: bool) -> CardVm;
  ```
  `card_vm` keeps its seven arguments: its `held` is still the queue's. `card.rs` makes the card as `card_with_sign_ins(with_held_program(card_vm(…, held), program_held), …)`, where `program_held` is `info.as_ref().is_some_and(|info| !info.programs.is_empty())`. With `held` from `info.held`, the mark reads `info.held.is_some() || !info.programs.is_empty()` (Decision 19).

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/intent_vm.rs, beside `a_claude_code_intent_does_not_wait_for_agys_plan`
  // (its `local`, `utc`, `holding`, `intent`, `SLOT_TEXT`).
  #[test]
  fn a_held_program_waits_after_a_sign_in_hold_and_before_a_limits_hold() {
      let (now, zone) = local(NOW);
      let agy = held(program_entry(AgentProgram::Agy, ProgramState::Ok), HoldReason::Limit, Some(utc("2026-11-28T19:40:00Z")));
      let programs = status_of(vec![program_entry(AgentProgram::ClaudeCode, ProgramState::Ok), agy]);
      let plan = holding(vec![Hold::Plan {
          program: AgentProgram::Agy,
          window: "gemini_models.five_hour".to_owned(),
          resets_at: Some(utc("2026-11-28T18:10:00Z")),
          until: utc("2026-11-28T18:10:00Z"),
      }]);
      let holds = Holds { limits: Some(&plan), sign_ins: None, programs: Some(&programs), default_program: AgentProgram::ClaudeCode };
      let mut agys = intent("agy-work", IntentState::Queued, Phase::Review);
      agys.program = Some(AgentProgram::Agy);
      let reason = |holds: Holds<'_>, intent: &Intent| queued_reason_for(&[intent], &[], &[], holds, intent, now, &zone);
      // The program hold beats the plan hold of the same program.
      assert_eq!(reason(holds, &agys), "Waiting: agy's usage limit is reached. agy is tried again at 2:40 PM.");
      // A Claude Code intent waits for a free slot, not for agy.
      let mine = intent("me", IntentState::Queued, Phase::Review);
      assert_eq!(reason(holds, &mine), SLOT_TEXT);
      // agy's sign-in held refused: the built line first (`common::sign_ins::held`, imported as `sign_in_held`).
      let overview = SignInsOverview {
          interval_mins: Some(15),
          sign_ins: vec![sign_in_held(agy_row(&[]), SignInHoldReason::Refused)],
      };
      let with_sign_in = Holds { sign_ins: Some(&overview), ..holds };
      assert!(reason(with_sign_in, &agys).starts_with("Waiting: agy's sign-in was refused."));
      // agy probing.
      let mut trying = programs.clone();
      trying.programs[1] = probing(trying.programs[1].clone());
      let while_probing = Holds { programs: Some(&trying), ..holds };
      assert_eq!(reason(while_probing, &agys), "Waiting: agy is being tried again with one intent first.");
  }

  // crates/app/tests/limits_vm.rs, beside `a_runtimes_info_holds_the_hold_first_and_then_what_the_machine_reads`
  #[test]
  fn the_runtime_info_lists_each_held_program_a_note_and_git() {
      let agy = held(program_entry(AgentProgram::Agy, ProgramState::Ok), HoldReason::Failing, Some(t("2026-11-28T19:40:00Z")));
      let mut status = status_of(vec![
          program_entry(AgentProgram::ClaudeCode, ProgramState::UnknownVersion),
          agy,
          program_entry(AgentProgram::Codex, ProgramState::Unsupported),
      ]);
      status.git = git_missing();
      let mut model = connected_with(None, false);
      model.apply(Action::ProgramsLoaded(status));
      let info = runtime_info(&model, now(), &zone()).unwrap_or_else(|| panic!("an info"));
      assert_eq!(info.programs, ["agy is held: its last two runs failed before they began, until 2:40 PM."]);
      assert_eq!(info.try_again, Some(TRY_AGAIN_IN_SETTINGS_TEXT));
      assert_eq!(info.notes, ["Claude Code did not say its version; SmithAgents runs it anyway."]);
      assert_eq!(info.git, Some(GitLineVm { text: GIT_MISSING.into(), warning: true }));
      assert_eq!(info.held, None, "no intent of agy is queued");
      assert!(info.readings.is_empty());
      let printed = format!("{info:?}");
      assert!(!printed.contains("PATH") && !printed.contains("did not say"), "{printed}");
      let mut queued = intent("agy-work", IntentState::Queued, Phase::Review);
      queued.program = Some(AgentProgram::Agy);
      model.apply(Action::IntentsLoaded(vec![queued]));
      let info = runtime_info(&model, now(), &zone()).unwrap_or_else(|| panic!("an info"));
      assert_eq!(info.held.as_deref(), Some("Queue held: agy's runs fail before they begin"));
  }

  // With the file's `queued_for`, `claude_held`, `held_text` and `PLAN_HELD`.
  #[test]
  fn a_program_hold_comes_before_a_limits_hold_and_after_a_sign_in_hold() {
      // A queued intent of no program (Claude Code's), its plan held until 12:40 PM.
      let mut model = queued_for(None, None, true);
      assert_eq!(held_text(&model).as_deref(), Some(PLAN_HELD));
      // Claude Code held `limit` until the same time: the program's line first.
      let claude = held(program_entry(AgentProgram::ClaudeCode, ProgramState::Ok), HoldReason::Limit, Some(t("2026-11-28T17:40:00Z")));
      model.apply(Action::ProgramsLoaded(status_of(vec![claude])));
      assert_eq!(held_text(&model).as_deref(), Some("Queue held: Claude Code's usage limit is reached until 12:40 PM"));
      // A sign-in hold comes before it.
      model.apply(Action::SignInsLoaded(claude_held(SignInHoldReason::SignedOut)));
      assert_eq!(held_text(&model).as_deref(), Some("Queue held: Claude Code is not signed in"));
  }

  #[test]
  fn each_plan_window_names_its_program() {
      assert_eq!(window_title(AgentProgram::ClaudeCode, "five_hour"), "Claude Code, 5-hour window");
      assert_eq!(window_title(AgentProgram::Agy, "gemini_models.five_hour"), "agy, Gemini models, 5-hour window");
      assert_eq!(window_title(AgentProgram::Agy, "claude_and_gpt_models.weekly"), "agy, Claude and gpt models, weekly");
      assert!(texts(now_lines(&example(), &Limits::default(), now(), &zone()))
          .iter()
          .any(|line| line == "Claude Code, 5-hour window: 82% used, resets at 12:40 PM, read 12m ago"));
  }
  ```

  The pins of `tests/limits_vm.rs` (429, 474, 497, 527) and `tests/agent_defaults.rs` (994, 1049) that read `5-hour window: …` now read `Claude Code, 5-hour window: …`: their windows name no program, so they are Claude Code's (`PlanWindow::program`'s default). The `window_name` pins (`window_names`) are unchanged. The `info` helper's literal gains `programs: vec![], try_again: None, notes: vec![], git: None`. `text()`'s two pins (`limits_vm.rs:850` and `:1181`) load no programs status, so they read as before.

  ```rust
  // crates/app/tests/workspace_vm.rs, with `card_vm` as `a_held_queue_is_said_in_the_cards_names` calls it
  #[test]
  fn a_held_program_marks_the_runtime_with_its_own_word() {
      let card = |queue_held| card_vm(&Workspace::local(), THIS_COMPUTER_IN_SENTENCE, &Connection::Connected, None, None, queue_held);
      assert!(!card(false).marked());
      let program = with_held_program(card(false), true);
      assert!(program.marked() && !program.held);
      assert_eq!(program.runtime_a11y_label, "Runtime: This computer, connected, a program held");
      assert_eq!(program.compact_a11y_label, "Workspace Main, Runtime: This computer, connected, a program held");
      // A held queue keeps its own word.
      let both = with_held_program(card(true), true);
      assert_eq!(both.runtime_a11y_label, "Runtime: This computer, connected, queue held");
      // The sign-ins' count still ends the compact names.
      let counted = card_with_sign_ins(program, None, 2);
      assert_eq!(counted.compact_runtime_a11y_label, "Runtime: This computer, connected, a program held, 2 signed out");
  }
  ```

  ```rust
  // crates/app/tests/sign_ins_card.rs, with its `open`, `dispatch`, `hover`, `wait`, `name`, `drawn`, `texts_within`
  // and `REST`, beside `a_held_program_marks_the_runtime_and_its_popover_says_why`. Its `held` is the sign-ins' one:
  // the programs' is named in full. `open` loads `sign_ins_overview()`, whose label the runtime's names carry.
  #[gpui_kit::test]
  fn a_held_program_marks_the_runtime_until_its_hold_ends(cx: &mut TestAppContext) {
      cx.update(|cx| cx.set_reduce_motion(true));
      let opened = open(cx, Value::Null);
      let window = opened.window;
      let until = "2026-11-28T19:40:00Z".parse().unwrap_or_else(|e| panic!("a time: {e}"));
      let agy = common::programs::held(program_entry(AgentProgram::Agy, ProgramState::Ok), HoldReason::Limit, Some(until));
      let mut status = status_of(vec![program_entry(AgentProgram::ClaudeCode, ProgramState::UnknownVersion), agy]);
      status.git = git_missing();
      dispatch(cx, &opened, Action::ProgramsLoaded(status.clone()));
      // No intent waits: the mark all the same, and the line's name says why.
      assert!(drawn(cx, window, CARD_RUNTIME_MARK_ID));
      assert_eq!(name(cx, window, CARD_RUNTIME_ID), "Runtime: This computer · Max (personal), connected, a program held");
      hover(cx, window, CARD_RUNTIME_ID);
      wait(cx, window, REST);
      let lines = texts_within(cx, window, RUNTIME_INFO_ID);
      let at = |text: &str| lines.iter().position(|line| line == text);
      let held_at = lines.iter().position(|line| line.starts_with("agy is held: its usage limit is reached, until "));
      assert!(held_at.is_some(), "{lines:?}");
      assert_eq!(at(TRY_AGAIN_IN_SETTINGS_TEXT), held_at.map(|n| n + 1), "{lines:?}");
      assert_eq!(at("Claude Code did not say its version; SmithAgents runs it anyway."), held_at.map(|n| n + 2), "{lines:?}");
      assert_eq!(at(GIT_MISSING), held_at.map(|n| n + 3), "{lines:?}");
      assert_eq!(at(NO_READINGS_TEXT), None, "{lines:?}");
      // The hold ends: the mark goes.
      status.programs[1].hold = None;
      dispatch(cx, &opened, Action::ProgramsLoaded(status));
      assert!(!drawn(cx, window, CARD_RUNTIME_MARK_ID));
      assert_eq!(name(cx, window, CARD_RUNTIME_ID), "Runtime: This computer · Max (personal), connected");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test intent_vm --test limits_vm --test agent_defaults --test workspace_vm --test sign_ins_card`. Expected: `missing field programs`, `no function with_held_program`, and the Now lines without the program.

- [ ] **Step 3: Implement.**
  - `runtime_info`: `None` unless connected with the limits status, the sign-in overview or the programs status known. `held`: the sign-in queue hold as built; else the first program of `AgentProgram::ALL` with a Queued intent (`queued_programs`) whose `queue_held_program_text` is `Some`; else the limits holds as built. `programs`: `held_text` of each listed program with a hold. `try_again`: `try_again_where_text`. `notes`: `program_notes`' sentences. `git`: `git_info_line(&status.git)`. `text()` joins `held`, `programs`, `try_again`, `notes`, `git`'s text and `readings`, in that order.
  - `window_text` begins with `window_title(window.program, &window.window)`. `window_title` splits a name at its first `.` into group and window (Decision 14).
  - `queued_reason_for`: after the sign-in hold, `holds.programs.and_then(|s| program_status(s, program)).and_then(|e| waiting_text(e, holds.limits, now, zone))`, where `program` is the intent's own, else `holds.default_program`; then the limits holds as built. `queued_reason` and `actions.rs` fill `programs` from the model's and the slice's `programs()`.
  - `IntentsState::runtime_info` applies `Action::ProgramsLoaded` of its `programs` to the model it builds, before it calls `runtime_info`.
  - `workspace_vm`: `with_runtime_line` adds `HELD_TEXT` while `held`, else `PROGRAM_HELD_TEXT` while `program_held`. `with_held_program` sets the field and calls `with_runtime_line(card, card.plain_runtime_line.clone(), 0)`, as `card_with_sign_ins` builds its line; `card_vm` starts it `false`.
  - `card.rs`: the card as the Interfaces say; the mark's four places read `vm.marked()`. `info_lines`, after the version: `held` (warn), each of `programs` (warn), `try_again` (plain), each of `notes` (plain), `git` (warn when `warning`, else plain), then the readings. `NO_READINGS_TEXT` only when all of those are empty (`main`'s rule, `card.rs:1282-1288`, with the new lines in it). The module comment's popover paragraph and `info_lines`' comment list the new lines in their order.

- [ ] **Step 4: Run them and see them pass** — the same command, then `--test status_bar`, `--test app_root`, `--test several_runtimes` and `--test vocabulary`.

- [ ] **Step 5: The checks**, the full check, then commit:

  ```bash
  git add crates/app/src/limits_vm.rs crates/app/src/intent_vm.rs crates/app/src/views/intents/actions.rs crates/app/src/shell_state/domains.rs crates/app/src/workspace_vm.rs crates/app/src/views/workspaces/card.rs crates/app/tests/intent_vm.rs crates/app/tests/limits_vm.rs crates/app/tests/agent_defaults.rs crates/app/tests/workspace_vm.rs crates/app/tests/sign_ins_card.rs
  git commit -m "feat(app): a held program's lines in the queue and the runtime's info, and its mark on the runtime's line; the Now block names each program"
  ```

---

### Task 3: The link installs, names an intent's program and creates an agent under a program

**Files:**
- Modify: `crates/app/src/link/programs.rs` (`ProgramCommands`), `crates/app/src/link.rs` (`AgentCommands::create_agent`, `DaemonLink::create_agent_placed`, `create_agent_isolated`, `IntentCommands::set_intent_program`), `crates/app/src/views/agents/new_agent.rs` (`start_create` passes `None` for now)
- Modify (fakes; every implementor changes in this commit): `crates/app/tests/common/programs.rs` (`FakePrograms`), `crates/app/tests/common/intents.rs` (`FakeIntents`, `IntentCall::SetProgram`), and the `create_agent` of `crates/app/tests/agent_bar.rs`, `agents_pane.rs` (its `FakeCommands` also records `programs`; D7 plan 2's test there builds against it), `chats_state.rs`, `hosts_log.rs`, `settings_pane.rs` and `status_bar.rs`: every implementor on `main` at `a336d024`
- Test: `crates/app/tests/link_programs.rs`, `crates/app/tests/link_programs_daemon.rs`

**Interfaces:**
- Produces:
  ```rust
  // link/programs.rs
  pub type InstallPlanAnswer = LocalBoxFuture<'static, Result<InstallPlan, LinkError>>;
  pub type InstallAnswerFuture = LocalBoxFuture<'static, Result<InstallAnswer, LinkError>>;
  pub trait ProgramCommands {
      fn check_programs(&self) -> ProgramAnswer;
      fn build_container_image(&self) -> ProgramAnswer;
      /// `GET /v1/plugins/{plugin_id}/commands/{command}/install`: what an install would install now.
      fn install_plan(&self, plugin_id: &str, command: &str) -> InstallPlanAnswer;
      /// `POST` of the same route. Once answered, the link reads `GET /v1/programs` again and sends
      /// `Action::ProgramsLoaded` (a failed read is logged at debug and sends nothing).
      fn install(&self, plugin_id: &str, command: &str) -> InstallAnswerFuture;
  }
  // link.rs
  pub trait AgentCommands {
      /// Creates an agent in `repo_id` with `isolation`, in `sandbox` and under `program`; `None` leaves each to
      /// the daemon's default.
      fn create_agent(&self, repo_id: RepoId, isolation: Option<Isolation>, sandbox: Option<SandboxChoice>, program: Option<AgentProgram>) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
      // the rest as built
  }
  impl DaemonLink {
      pub fn create_agent_placed(&self, repo_id: RepoId, isolation: Option<Isolation>, sandbox: Option<SandboxChoice>, program: Option<AgentProgram>) -> impl Future<Output = Result<Agent, LinkError>> + Send + 'static;
  }
  pub trait IntentCommands {
      // as built, and:
      /// `PUT /v1/intents/{id}/program` (`None`: the runtime's default). The answer is sent as
      /// `Action::IntentUpserted`, as `update_intent`'s is.
      fn set_intent_program(&self, id: IntentId, program: Option<AgentProgram>) -> IntentAnswer;
  }
  // tests/common/programs.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ProgramCall { Check, Build, InstallPlan, Install }
  impl FakePrograms {
      /// The answer of the next `install_plan` that has none yet; without one, it never answers.
      pub fn queue_plan(&self, answer: Result<InstallPlan, LinkError>);
      /// The answer of the next `install` that has none yet; without one, it never answers.
      pub fn queue_install(&self, answer: Result<InstallAnswer, LinkError>);
      /// `(plugin_id, command)` of each `install_plan` and `install` call, in order.
      pub fn installs(&self) -> Vec<(String, String)>;
  }
  // tests/common/intents.rs
  pub enum IntentCall { /* as built, and */ SetProgram(IntentId, Option<AgentProgram>) }
  ```

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/link_programs.rs, beside `program_commands_need_a_connection`
  #[tokio::test]
  async fn install_and_an_intents_program_need_a_connection() {
      let home = TestHome::new();
      let cfg = config_with_bin(&home, &home.scratch().join("no-such-daemon"));
      let (link, _rx) = DaemonLink::start(cfg).unwrap_or_else(|e| panic!("the link: {e}"));
      assert!(matches!(link.install_plan("claude-code", "claude").await, Err(LinkError::NotConnected)));
      assert!(matches!(link.install("claude-code", "claude").await, Err(LinkError::NotConnected)));
      assert!(matches!(link.set_intent_program(IntentId::new(), Some(AgentProgram::Agy)).await, Err(LinkError::NotConnected)));
  }
  ```

  ```rust
  // crates/app/tests/link_programs_daemon.rs, with its `config` (`--claude-bin` the stand-in Claude Code, and
  // `no_agy_or_codex`'s `--agy-bin` and `--codex-bin`, files that do not exist) and `connect`
  #[tokio::test]
  async fn a_flagged_command_is_refused_before_anything_is_installed() {
      // Each flag is a command override (`smithagentsd`'s `program_finder`), so the GET and the POST both
      // refuse before mise is looked for (`CommandFinder::install_plan`, `install_all`).
      let home = TestHome::new();
      let (link, mut rx) = DaemonLink::start(config(&home)).unwrap_or_else(|e| panic!("{e}"));
      connect(&mut rx).await;
      for (id, command, flag) in [("claude-code", "claude", "--claude-bin"), ("agy", "agy", "--agy-bin")] {
          let asked = link.install_plan(id, command).await;
          assert!(
              matches!(&asked, Err(LinkError::Client(ClientError::Api { code, .. })) if code == "command_overridden"),
              "{asked:?}"
          );
          let installed = link.install(id, command).await;
          assert!(
              matches!(&installed, Err(LinkError::Client(ClientError::Api { code, message, .. }))
                  if code == "command_overridden" && message.contains(flag)),
              "{installed:?}"
          );
      }
  }

  #[tokio::test]
  async fn a_new_agent_under_a_missing_program_is_refused() {
      let home = TestHome::new();
      let repo_dir = home.scratch().join("repo");
      init_repo(&repo_dir);
      let (link, mut rx) = DaemonLink::start(config(&home)).unwrap_or_else(|e| panic!("{e}"));
      connect(&mut rx).await;
      let repo = link.add_repo(&repo_dir, AddSourceControl::Git).await.unwrap_or_else(|e| panic!("a repository: {e}"));
      let refused = link.create_agent_placed(repo.id, None, None, Some(AgentProgram::Agy)).await;
      assert!(
          matches!(&refused, Err(LinkError::Client(ClientError::Api { code, .. })) if code == "program_unavailable"),
          "{refused:?}"
      );
      let made = link.create_agent_placed(repo.id, None, None, None).await.unwrap_or_else(|e| panic!("an agent: {e}"));
      assert_eq!(made.program, AgentProgram::ClaudeCode);
  }
  ```

  (`init_repo` is the one `tests/link.rs` uses before its `create_agent`.) `a_shell_given_program_commands_uses_them` (built, in `link_programs.rs`) gains a call of `install_plan("agy", "agy")` through the shell's commands: the fake records `ProgramCall::InstallPlan`, and `installs()` is `[("agy", "agy")]`.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test link_programs --test link_programs_daemon`. Expected: `no method named install_plan`.

- [ ] **Step 3: Implement.** `install_plan` and `install` run on the link's runtime through `self.cmd.clone().run`, calling the client's `install_plan` and `install_plugin_command`; `install` then awaits `reread_status(c.clone())` and sends what it answers. The `AgentCommands::create_agent` change and every fake land in this commit; `start_create` passes `None` until Task 7. `DaemonLink::create_agent_isolated` (behind the one-argument `DaemonLink::create_agent` the link tests use) passes `None`, so those tests are unchanged.

- [ ] **Step 4: Run them and see them pass** — the same command, then every test file named under Files, and `--test vocabulary`.

- [ ] **Step 5: The checks**, the full check, then commit:

  ```bash
  git add crates/app/src/link/programs.rs crates/app/src/link.rs crates/app/src/views/agents/new_agent.rs crates/app/tests/common/programs.rs crates/app/tests/common/intents.rs crates/app/tests/agent_bar.rs crates/app/tests/agents_pane.rs crates/app/tests/chats_state.rs crates/app/tests/hosts_log.rs crates/app/tests/settings_pane.rs crates/app/tests/status_bar.rs crates/app/tests/link_programs.rs crates/app/tests/link_programs_daemon.rs
  git commit -m "feat(app): the link installs a program, sets an intent's program and creates an agent under one"
  ```

---

### Task 4: Settings, Agent defaults: the Program menu and the Agent programs group

**Files:**
- Create: `crates/app/src/views/settings/agent_programs.rs` (`AgentProgramsGroup`); `crates/app/tests/agent_programs.rs`
- Modify: `crates/app/src/views/settings/agent_defaults.rs` (`DefaultsControl::Program`; `DefaultsGroups`; `AgentDefaultsSection::new` takes the groups as one value and draws the programs group first), `crates/app/src/views/settings/mod.rs` (builds the group and `DefaultsGroups`; re-exports its ids), `crates/app/src/shell_state/domains.rs` (`WorkspaceMeta::others_here`, `set_others_here`), `crates/app/src/workspaces.rs` (`WorkspaceList::local_runtime_elsewhere`), `crates/app/src/app_root.rs` (`AppRoot::tell_others_here`)
- Test: `crates/app/tests/agent_programs.rs`, `crates/app/tests/app_root.rs`, `crates/app/tests/runtimes_through_the_worker.rs`, `crates/app/tests/workspace_runtimes.rs`; every Settings test window (Global Constraints) grows by `AGENT_PROGRAMS_ROOM`

**Interfaces:**
- Consumes: Task 1's `program_block`, `program_choices`, `git_settings_line`, `agy_uses_key` (renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`), `with_program` and captions; `ProgramCommands::check_programs`; `DefaultsCoordinator::set_defaults`; `program_command::{failure_text, log_program_end}`; D7 plan 2's `OperationCapsGroup`.
- Produces:
  ```rust
  // views/settings/agent_defaults.rs
  /// The groups Agent defaults draws, each made in `SettingsPane::new` and observed by the section.
  pub(super) struct DefaultsGroups {
      pub isolation: Entity<IsolationGroup>,
      pub sandbox: Entity<SandboxGroup>,
      pub caps: Entity<OperationCapsGroup>,
      pub programs: Entity<AgentProgramsGroup>,
  }
  impl AgentDefaultsSection {
      pub(super) fn new(
          appearance: Entity<AppearanceState>,
          intents: Entity<IntentsState>,
          coordinator: Entity<DefaultsCoordinator>,
          groups: DefaultsGroups,
          cx: &mut Context<Self>,
      ) -> Self;
  }
  // views/settings/agent_programs.rs
  /// The whole group, from the Program caption to Check again's error line.
  pub const AGENT_PROGRAMS_GROUP_ID: &str = "agent-programs-group";
  pub const PROGRAM_MENU_ID: &str = "default-program";
  pub const PROGRAM_HELP_ID: &str = "default-program-help";
  pub const PROGRAM_ERROR_ID: &str = "default-program-error";
  pub const AGY_DEFAULT_NOTE_ID: &str = "default-program-agy-note";
  pub const AGENT_PROGRAMS_ID: &str = "agent-programs";
  pub const PROGRAMS_GIT_ID: &str = "agent-programs-git";
  pub const PROGRAMS_CHECK_ID: &str = "agent-programs-check";
  pub const PROGRAMS_CHECK_ERROR_ID: &str = "agent-programs-check-error";
  /// "default-program-<adapter>".
  pub fn program_item_id(program: AgentProgram) -> ElementId;
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ProgramPart { Block, Status, Install, InstallNote, InstallResult, ByHand, Model, ModelError, Effort, EffortError, AgyLine(usize), ModelNote, Held, TryAgain, TryAgainError }
  /// "program-<adapter>-<part's word>", `AgyLine(n)` as "agy-line-<n>".
  pub fn program_part_id(program: AgentProgram, part: ProgramPart) -> ElementId;
  pub struct AgentProgramsGroup { /* … */ }
  impl AgentProgramsGroup {
      pub(super) fn new(services: &ShellServices, coordinator: Entity<DefaultsCoordinator>, window: &mut Window, cx: &mut Context<Self>) -> Self;
  }
  // shell_state/domains.rs
  impl WorkspaceMeta {
      pub fn others_here(&self) -> bool;
      /// Notifies on a change only.
      pub fn set_others_here(&mut self, others: bool, cx: &mut Context<Self>);
  }
  // workspaces.rs
  impl WorkspaceList {
      /// Whether a Workspace other than `open` has a usable runtime on this computer.
      pub fn local_runtime_elsewhere(&self, open: &WorkspaceId) -> bool;
  }
  ```

The group (`AGENT_PROGRAMS_GROUP_ID`) draws, top to bottom:
- `PROGRAM_CAPTION`, then a dropdown button (`PROGRAM_MENU_ID`) labelled with the stored default's name (`UNAVAILABLE_LABEL` before the defaults are known). Its menu is `program_choices`, the current one checked. Each entry is a `menu_entry`-style element with the id `program_item_id`: the program's name, and for one that is not usable its line under the name, muted, with the accessible label `NAME, LINE`; the menu item is disabled.
- The error line of `DefaultsControl::Program` (`PROGRAM_ERROR_ID`), then `PROGRAM_HELP` (`PROGRAM_HELP_ID`), then `AGY_DEFAULT_NOTE` (`AGY_DEFAULT_NOTE_ID`) while the stored default is agy.
- `AGENT_PROGRAMS_CAPTION` (`AGENT_PROGRAMS_ID`), then one block per program of the status, in `AgentProgram::ALL`'s order: its name as title, its status line (`ProgramPart::Status`; a warning one with the warning mark), and agy's lines (`ProgramPart::AgyLine(n)`).
- At the foot, git's line (`PROGRAMS_GIT_ID`, with the warning mark when `warning`) and **Check again** (`PROGRAMS_CHECK_ID`). It reads `Checking…` and is disabled while its command runs; its failure shows under it (`PROGRAMS_CHECK_ERROR_ID`) until a status arrives that differs from the one it failed against.

With no programs status, the group draws the Program caption, the disabled menu and its help, and no block. Check again runs through the group's own `CommandSlot<ProgramsControl>` (private `enum ProgramsControl { Check, TryAgain(AgentProgram), InstallPlan(AgentProgram), Install(AgentProgram) }`), one command at a time, logged with `log_program_end`, its failure from `failure_text`.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/agent_programs.rs`)

  The file opens Settings as `tests/agent_defaults.rs`' `open_given` does, and takes `frame`, `with_window`, `click`, `label_of` and `disabled` from `common::steps` (shared, written without `unwrap`; called with their own signatures); it copies `is_shown`, `dispatch` and `store` from `tests/agent_defaults.rs`, each rewritten without `unwrap` or `expect`, since the Lints line counts them in tests too; `utc` parses an RFC 3339 time, as in `tests/programs_vm.rs`. Its `open(cx, defaults, status, overview)` applies `AgentDefaultsLoaded(defaults)`, `ProgramsLoaded` of `status` (when `Some`) and `SignInsLoaded` of `overview` (when `Some`) to the model, and gives the shell `FakeIntents`, `FakePrograms` and `FakeSignIns` (`ShellOptions::intent_commands`, `program_commands`, `sign_in_commands`); `Opened` holds `window`, `state`, `intents`, `programs` and `sign_ins`. Its window is 1200 wide and `WINDOW_HEIGHT` tall (`5350` is `agent_defaults.rs`' tallest window on `main`: 4300 before D7 plan 2's rooms, `OPERATION_CAPS_ROOM` 450 and `OPERATIONS_SECTION_ROOM` 600):

  ```rust
  /// The height every Settings test window gives the Program menu and the Agent programs group beyond what it gave
  /// before. A group taller than this pushes a control out of some window: grow this and every Settings test window
  /// by the same height.
  const AGENT_PROGRAMS_ROOM: f32 = 1600.;
  /// The tallest window `agent_defaults.rs` opens, and this group's room.
  const WINDOW_HEIGHT: f32 = 5350. + AGENT_PROGRAMS_ROOM;

  // Since Task 7's fixes, `menu_entry` and `menu_open` live in `tests/common/steps.rs`, shared by every test file.
  /// The open menu's entry `id`: its accessible label, and whether its menu item is checked. (The kit's menu item
  /// never tells assistive technology it is disabled, so a disabled item is pinned by a click on it that leaves the
  /// menu open and sends nothing.)
  fn menu_entry(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> Option<(String, bool)> {
      let id = id.into();
      with_window(cx, window, |window, _| {
          let menu = window.within("popup-menu");
          let entry = menu.try_find(id)?;
          let item = menu.find_all_by_role(Role::MenuItem).into_iter().find(|item| entry.path().starts_with(item.path()))?;
          Some((entry.label().unwrap_or_default().to_owned(), item.checked() == Some(true)))
      })
  }

  fn three_programs() -> ProgramsStatus {
      status_of(vec![
          program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
          program_entry(AgentProgram::Agy, ProgramState::Missing),
          program_entry(AgentProgram::Codex, ProgramState::Unsupported),
      ])
  }

  /// An overview with agy's agents row on the machine's own sign-in and no API key.
  fn agy_overview() -> SignInsOverview {
      SignInsOverview { interval_mins: Some(15), sign_ins: vec![agy_row(&[])] }
  }

  /// The group at its tallest so far: agy the default (its note), Claude Code and agy missing (Install… and its
  /// note each), Codex, git missing, and a refused check's line.
  fn tallest() -> ProgramsStatus {
      let mut status = status_of(vec![
          program_entry(AgentProgram::ClaudeCode, ProgramState::Missing),
          program_entry(AgentProgram::Agy, ProgramState::Missing),
          program_entry(AgentProgram::Codex, ProgramState::Unsupported),
      ]);
      status.git = git_missing();
      status
  }

  fn set_defaults(opened: &Opened) -> Vec<AgentDefaults> {
      opened.intents.calls.borrow().iter().filter_map(|call| match call {
          IntentCall::SetDefaults(defaults) => Some(defaults.clone()),
          _ => None,
      }).collect()
  }

  #[gpui_kit::test]
  fn the_group_fits_its_room(cx: &mut TestAppContext) {
      let agy_default = AgentDefaults { program: AgentProgram::Agy, ..AgentDefaults::default() };
      let opened = open(cx, agy_default, Some(tallest()), Some(agy_overview()));
      let window = opened.window;
      opened.programs.queue(Err(FakeIntents::api_error(409, "check_running", "A check is running.")));
      click(cx, window, PROGRAMS_CHECK_ID);
      let height = with_window(cx, window, |window, _| window.find(AGENT_PROGRAMS_GROUP_ID).bounds().size.height);
      assert!(
          height <= Pixels::from(AGENT_PROGRAMS_ROOM),
          "the group is {height:?}: grow AGENT_PROGRAMS_ROOM and every window by it"
      );
  }

  #[gpui_kit::test]
  fn the_program_menu_sets_the_default_and_says_what_it_does(cx: &mut TestAppContext) {
      let mut status = three_programs();
      status.programs[1] = program_entry(AgentProgram::Agy, ProgramState::Ok);
      let stored = AgentDefaults { queue_limit: Some(3), ..AgentDefaults::default() };
      let opened = open(cx, stored.clone(), Some(status), None);
      let window = opened.window;
      assert_eq!(label_of(cx, window, PROGRAM_MENU_ID).as_deref(), Some("Claude Code"));
      assert_eq!(label_of(cx, window, PROGRAM_HELP_ID).as_deref(), Some(PROGRAM_HELP));
      click(cx, window, PROGRAM_MENU_ID);
      assert_eq!(menu_entry(cx, window, program_item_id(AgentProgram::ClaudeCode)), Some(("Claude Code".into(), true)));
      assert_eq!(menu_entry(cx, window, program_item_id(AgentProgram::Agy)), Some(("agy".into(), false)));
      click(cx, window, program_item_id(AgentProgram::Agy));
      assert_eq!(set_defaults(&opened), [AgentDefaults { program: AgentProgram::Agy, ..stored }]);
  }

  #[gpui_kit::test]
  fn codex_is_shown_disabled_in_the_program_menu(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
      let window = opened.window;
      click(cx, window, PROGRAM_MENU_ID);
      assert_eq!(
          menu_entry(cx, window, program_item_id(AgentProgram::Codex)),
          Some(("Codex, This daemon cannot run Codex yet.".into(), false))
      );
      assert_eq!(
          menu_entry(cx, window, program_item_id(AgentProgram::Agy)),
          Some(("agy, Not installed on this computer.".into(), false))
      );
      click(cx, window, program_item_id(AgentProgram::Codex));
      assert!(menu_open(cx, window), "the menu stays open");
      assert!(set_defaults(&opened).is_empty());
  }

  #[gpui_kit::test]
  fn no_status_no_program_choice(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), None, None);
      assert!(disabled(cx, opened.window, PROGRAM_MENU_ID));
      assert!(!is_shown(cx, opened.window, program_part_id(AgentProgram::ClaudeCode, ProgramPart::Block)));
  }

  #[gpui_kit::test]
  fn agy_as_the_default_says_intents_are_not_polished(cx: &mut TestAppContext) {
      let agy_default = AgentDefaults { program: AgentProgram::Agy, ..AgentDefaults::default() };
      let opened = open(cx, agy_default, Some(three_programs()), None);
      assert_eq!(label_of(cx, opened.window, AGY_DEFAULT_NOTE_ID).as_deref(), Some(AGY_DEFAULT_NOTE));
      dispatch(cx, &opened, Action::AgentDefaultsLoaded(AgentDefaults::default()));
      assert!(!is_shown(cx, opened.window, AGY_DEFAULT_NOTE_ID));
  }

  #[gpui_kit::test]
  fn each_program_has_its_block_and_line(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(three_programs()), Some(agy_overview()));
      let window = opened.window;
      let status = |program| label_of(cx, window, program_part_id(program, ProgramPart::Status));
      assert_eq!(status(AgentProgram::ClaudeCode).as_deref(), Some("Version 2.1.331 · /path/to/claude"));
      assert_eq!(status(AgentProgram::Agy).as_deref(), Some("Not installed on this computer."));
      assert_eq!(status(AgentProgram::Codex).as_deref(), Some("This daemon cannot run Codex yet."));
      let agy_line = |n| label_of(cx, window, program_part_id(AgentProgram::Agy, ProgramPart::AgyLine(n)));
      assert_eq!(agy_line(0).as_deref(), Some(AGY_FAQ_TEXT));
      assert!(agy_line(1).is_some_and(|t| t.contains("any runtime you add here later")));
      assert_eq!(agy_line(2).as_deref(), Some(AGY_OWN_FOLDER_TEXT));
      assert_eq!(label_of(cx, window, PROGRAMS_GIT_ID).as_deref(), Some("git 2.47.1 · /path/to/git"));
  }

  #[gpui_kit::test]
  fn check_again_checks_once(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
      let window = opened.window;
      click(cx, window, PROGRAMS_CHECK_ID);
      assert_eq!(label_of(cx, window, PROGRAMS_CHECK_ID).as_deref(), Some(CHECKING_LABEL));
      assert!(disabled(cx, window, PROGRAMS_CHECK_ID));
      click(cx, window, PROGRAMS_CHECK_ID);
      assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::Check]);
  }

  #[gpui_kit::test]
  fn a_refused_check_says_so_until_the_status_changes(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
      let window = opened.window;
      opened.programs.queue(Err(FakeIntents::api_error(409, "check_running", "A check is running.")));
      click(cx, window, PROGRAMS_CHECK_ID);
      assert_eq!(label_of(cx, window, PROGRAMS_CHECK_ERROR_ID).as_deref(), Some("A check is running."));
      assert_eq!(label_of(cx, window, PROGRAMS_CHECK_ID).as_deref(), Some(CHECK_AGAIN_LABEL));
      let mut changed = three_programs();
      changed.programs[1] = program_entry(AgentProgram::Agy, ProgramState::Ok);
      dispatch(cx, &opened, Action::ProgramsLoaded(changed));
      assert!(!is_shown(cx, window, PROGRAMS_CHECK_ERROR_ID), "a new status drops it");
  }
  ```

  (The refusal's code is made up; `failure_text` shows the daemon's message for a code it does not know.)

  ```rust
  // crates/app/tests/workspace_runtimes.rs, with its `load`, `file`, `local`, `studio`, `build_box`, `studio_with`, `id` and `A`, `B`
  #[test]
  fn a_local_runtime_elsewhere_is_known() {
      let list = load(file(vec![local(), build_box()]));
      assert!(!list.local_runtime_elsewhere(&WorkspaceId::local()));
      assert!(list.local_runtime_elsewhere(&id(B)), "Local is on this computer");
      let list = load(file(vec![local(), studio(), build_box()]));
      assert!(list.local_runtime_elsewhere(&WorkspaceId::local()), "Studio is on this computer");
  }

  // crates/app/tests/app_root.rs, with its `open_two`, `activate`, `press`, `ask_to_remove`, `click`,
  // `listed_names` and `studio`. No persistence worker: the Remove saves through `save_change`.
  fn others_here(cx: &mut TestAppContext, root: &Entity<AppRoot>) -> bool {
      root.read_with(cx, |root, cx| root.shell().read(cx).services().meta.read(cx).others_here())
  }

  #[gpui_kit::test]
  fn the_shell_learns_of_another_runtime_on_this_computer_when_the_list_changes(cx: &mut TestAppContext) {
      let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
      let TwoOpened { window, root, .. } = open_two(cx, dir.path());
      assert!(others_here(cx, &root), "Studio is on this computer too");
      cx.update(|cx| cx.set_reduce_motion(true));
      activate(cx, window);
      press(cx, window, "cmd-shift-o");
      ask_to_remove(cx, window, &studio());
      click(cx, window, REMOVE_CONFIRM_ID);
      cx.run_until_parked();
      assert_eq!(listed_names(cx, &root), ["Local"]);
      assert!(!others_here(cx, &root), "told without a reopen");
  }

  // crates/app/tests/runtimes_through_the_worker.rs, with its `open_root`, `emit`, `settle`, `build_box_runtime`,
  // `studio` and `STUDIO`, and `others_here` as above. The worker saves an Add through `add_runtime_async`.
  #[gpui_kit::test]
  fn an_add_on_this_computer_to_another_workspace_tells_the_open_shell(cx: &mut TestAppContext) {
      let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
      let home = dir.path().to_owned();
      let scripted = ScriptedRemote::new(scripted_config(None, None));
      // Main open, on this computer; Studio on build box alone.
      let list = json!({"version": 1, "last_opened": "local", "workspaces": [
          {"id": "local", "name": "Main", "runtime": {"kind": "local"}},
          {"id": STUDIO, "name": "Studio", "runtime": build_box_runtime()},
      ]});
      let (window, root, worker) = open_root(cx, &home, list, &scripted, false);
      assert!(!others_here(cx, &root), "no other runtime on this computer yet");
      emit(cx, &root, PageEvent::AddRuntime {
          workspace: studio(),
          name: Some("Laptop".to_owned()),
          place: Place::ThisComputer,
          isolation: None,
      });
      settle(cx, window, &worker);
      assert!(others_here(cx, &root), "told once the worker saved the list");
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test agent_programs --test app_root --test runtimes_through_the_worker --test workspace_runtimes`. Expected: `unresolved import … PROGRAM_MENU_ID`.

- [ ] **Step 3: Implement** as the list above the tests says.
  - A choice in the menu runs `coordinator.set_defaults(DefaultsControl::Program, with_program(stored, program), …)`; `DefaultsControl::Program`'s `error_id` is `PROGRAM_ERROR_ID`.
  - The group observes `intents`, `connection`, `meta`, `sign_ins` and `appearance`. Its `BlockFacts` come from `where_of(meta.shown_runtime())`, `meta.others_here()`, `agy_uses_key(sign_ins.sign_ins())` (renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`), `intents.agent_defaults()`, `intents.limits()`, `conn.now().with_timezone(&Utc)` and `&*conn.zone()` (`ConnectionState::now` is a `DateTime<FixedOffset>`, `zone` a `Box<dyn LocalZone>`).
  - `SettingsPane::new` builds the group beside `IsolationGroup`, and hands the four groups to `AgentDefaultsSection::new` as one `DefaultsGroups`: five arguments, where a fourth group on its own would make eight (clippy's `too_many_arguments` stops at seven and is not a counted warning, so `-D warnings` fails). The section observes each group as it observes them today, and draws the programs group first, above `QUEUE_LIMIT_LABEL` ("Agents working at once", the design's place); the caps group stays right after the queue limit's help line.
  - The root holds one shell. A private `AppRoot::tell_others_here(&self, cx)` sets `meta.set_others_here(self.list.local_runtime_elsewhere(&self.open_id), cx)` on it. It is called at the end of `AppRoot::new`, after the `build_shell` that replaces the shell (the caller, once `build_shell` returns), and in the `Ok` arm of `save_change`, `save_change_async` and `add_runtime_async` (`app_root.rs:2009-2051` on `main`: an Add through the page with the worker saves the list itself and calls neither of the others), whatever the change. `build_shell` itself does not change.
  - Every Settings test window (Global Constraints) grows by `AGENT_PROGRAMS_ROOM`, 1600 px, and its comment names this group's room too.

- [ ] **Step 4: Run them and see them pass** — the same command, then `--test agent_defaults`, `--test settings_pane`, `--test sandbox_settings`, every other test file whose window grew, and `--test vocabulary`.

- [ ] **Step 5: The checks**, the full check, then commit:

  ```bash
  git add crates/app/src/views/settings crates/app/src/shell_state/domains.rs crates/app/src/workspaces.rs crates/app/src/app_root.rs crates/app/tests
  git commit -m "feat(app): Settings, Agent defaults: the Program menu and each program's block, git and Check again"
  ```

---

### Task 5: Each program's Model and Effort, and a held program's line with Try again

**Files:**
- Modify: `crates/app/src/views/settings/agent_programs.rs`, `crates/app/src/views/settings/agent_defaults.rs` (`DefaultsControl::Model(AgentProgram)`, `DefaultsControl::Effort(AgentProgram)` and their error ids)
- Test: `crates/app/tests/agent_programs.rs`

**Interfaces:**
- Consumes: Task 1's `with_model`, `with_effort`, `try_again_shown`, `MODEL_CAPTION`, `EFFORT_CAPTION`, `AGY_MODEL_NOTE`, and the block's `model` and `effort` (D7 plan 2's `chat_vm::Menu`, built by `program_model_menu` and `program_effort_menu`, Decision 9); `SignInCommands::try_again` (through `ConnectionState::sign_in_commands`); Task 4's ids.
- Produces:
  ```rust
  /// "program-<adapter>-model-<ix>": the Model menu's item at `ix` of `Menu::items` (0 is the first, `None`'s).
  pub fn model_item_id(program: AgentProgram, ix: usize) -> ElementId;
  /// "program-<adapter>-effort-<word>", `default` for `None`.
  pub fn effort_item_id(program: AgentProgram, effort: Option<Effort>) -> ElementId;
  ```

A block with a `model` draws `MODEL_CAPTION` over a menu button (`ProgramPart::Model`) labelled with the menu's `shown`. Its menu lists `items` by their texts, the `chosen` one checked, each a `menu_entry`-style element with the id `model_item_id`. agy's `AGY_MODEL_NOTE` is under it (`ProgramPart::ModelNote`). A choice sends `with_model(stored, program, value)` as `DefaultsControl::Model(program)`; its refusal shows under the menu (`ProgramPart::ModelError`). A block with an `effort` draws `EFFORT_CAPTION` over its menu button (`ProgramPart::Effort`) the same way (ids `effort_item_id`); a choice sends `with_effort(stored, program, value)` as `DefaultsControl::Effort(program)`, its refusal under it (`ProgramPart::EffortError`). Both buttons are disabled while the agent defaults are not read.

A block with `held` draws it in `status-warn` (`ProgramPart::Held`) and, when `try_again`, **Try again** (`ProgramPart::TryAgain`). Try again sends `try_again(program)` through the group's slot as `ProgramsControl::TryAgain(program)`. The group does nothing with the answer but end its wait and clear its error: the link sends the answered status as `Action::ProgramsLoaded` (`link/sign_ins.rs:186-200`). Its failure shows under it (`ProgramPart::TryAgainError`).

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/agent_programs.rs`). `store` answers the change in flight and applies `AgentDefaultsLoaded` (`tests/agent_defaults.rs:328-339`): a test makes its second change only after the first is answered, since the coordinator drops a change while one is in flight.

  ```rust
  fn ready_programs() -> ProgramsStatus {
      status_of(vec![
          program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
          program_entry(AgentProgram::Agy, ProgramState::Ok),
      ])
  }

  #[gpui_kit::test]
  fn a_model_chosen_is_saved_for_its_program_alone_and_the_first_item_clears_it(cx: &mut TestAppContext) {
      let mut stored = AgentDefaults::default();
      stored.programs.agy.model = Some("gemini-4-carbon-high".into());
      let opened = open(cx, stored.clone(), Some(ready_programs()), None);
      let window = opened.window;
      let part = |part| program_part_id(AgentProgram::ClaudeCode, part);
      assert_eq!(label_of(cx, window, part(ProgramPart::Model)).as_deref(), Some("Default"));
      click(cx, window, part(ProgramPart::Model));
      let labels: Vec<String> = (0..6)
          .filter_map(|ix| menu_entry(cx, window, model_item_id(AgentProgram::ClaudeCode, ix)).map(|entry| entry.0))
          .collect();
      assert_eq!(labels, ["Default", "Claude Opus", "Claude Sonnet", "Claude Haiku", "Claude Opus · 1M context", "Claude Sonnet · 1M context"]);
      click(cx, window, model_item_id(AgentProgram::ClaudeCode, 2));
      let mut want = stored.clone();
      want.programs.claude_code.model = Some("sonnet".into());
      assert_eq!(set_defaults(&opened), [want.clone()]);
      store(cx, &opened, want);
      assert_eq!(label_of(cx, window, part(ProgramPart::Model)).as_deref(), Some("Claude Sonnet"));

      // A refusal shows under its own menu.
      opened.intents.queue(Err(FakeIntents::api_error(400, "invalid_model", "That model is not one this runtime knows.")));
      click(cx, window, part(ProgramPart::Model));
      click(cx, window, model_item_id(AgentProgram::ClaudeCode, 3));
      assert_eq!(
          label_of(cx, window, part(ProgramPart::ModelError)).as_deref(),
          Some("That model is not one this runtime knows.")
      );
      assert!(!is_shown(cx, window, program_part_id(AgentProgram::Agy, ProgramPart::ModelError)));

      // The first item clears it.
      click(cx, window, part(ProgramPart::Model));
      click(cx, window, model_item_id(AgentProgram::ClaudeCode, 0));
      assert_eq!(set_defaults(&opened).last().map(|defaults| defaults.programs.claude_code.model.clone()), Some(None));
      assert_eq!(
          set_defaults(&opened).last().and_then(|defaults| defaults.programs.agy.model.clone()).as_deref(),
          Some("gemini-4-carbon-high"),
          "agy's is kept"
      );
  }

  #[gpui_kit::test]
  fn agys_model_menu_names_its_default_and_it_has_a_note_and_no_effort(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(ready_programs()), None);
      let window = opened.window;
      let part = |part| program_part_id(AgentProgram::Agy, part);
      assert_eq!(label_of(cx, window, part(ProgramPart::Model)).as_deref(), Some("Default (Gemini 4 Carbon (Medium))"));
      assert_eq!(label_of(cx, window, part(ProgramPart::ModelNote)).as_deref(), Some(AGY_MODEL_NOTE));
      assert!(!is_shown(cx, window, part(ProgramPart::Effort)));
      click(cx, window, part(ProgramPart::Model));
      assert_eq!(
          menu_entry(cx, window, model_item_id(AgentProgram::Agy, 2)),
          Some(("Gemini 4 Carbon (High)".into(), false))
      );
  }

  #[gpui_kit::test]
  fn an_effort_chosen_is_saved_and_the_default_clears_it(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(ready_programs()), None);
      let window = opened.window;
      let effort = program_part_id(AgentProgram::ClaudeCode, ProgramPart::Effort);
      click(cx, window, effort.clone());
      let labels: Vec<String> = std::iter::once(None)
          .chain(Effort::ALL.map(Some))
          .filter_map(|level| menu_entry(cx, window, effort_item_id(AgentProgram::ClaudeCode, level)).map(|entry| entry.0))
          .collect();
      assert_eq!(labels, ["Default thinking", "Low thinking", "Medium thinking", "High thinking", "Extra high thinking", "Max thinking"]);
      click(cx, window, effort_item_id(AgentProgram::ClaudeCode, Some(Effort::Xhigh)));
      let mut want = AgentDefaults::default();
      want.programs.claude_code.effort = Some(Effort::Xhigh);
      assert_eq!(set_defaults(&opened), [want.clone()]);
      store(cx, &opened, want);
      assert_eq!(label_of(cx, window, effort.clone()).as_deref(), Some("Extra high thinking"));
      click(cx, window, effort);
      click(cx, window, effort_item_id(AgentProgram::ClaudeCode, None));
      assert_eq!(set_defaults(&opened).last().map(|defaults| defaults.programs.claude_code.effort), Some(None));
  }

  #[gpui_kit::test]
  fn a_held_program_says_until_when_and_try_again_lifts_it(cx: &mut TestAppContext) {
      // The shell's clock is agent_defaults.rs' `NOW` (10:04 AM, five hours west of UTC).
      let mut status = ready_programs();
      status.programs[0] = held(status.programs[0].clone(), HoldReason::Limit, Some(utc("2026-11-28T17:40:00Z")));
      let its_window = limits_with_window(AgentProgram::ClaudeCode, "five_hour", Some("2026-11-28T17:40:00Z"));
      let opened = open_with_limits(cx, AgentDefaults::default(), Some(status.clone()), its_window);
      let window = opened.window;
      let part = |part| program_part_id(AgentProgram::ClaudeCode, part);
      assert_eq!(
          label_of(cx, window, part(ProgramPart::Held)).as_deref(),
          Some("Claude Code is held: its usage limit is reached, until it resets at 12:40 PM.")
      );
      let mut trying = status;
      trying.programs[0] = probing(trying.programs[0].clone());
      opened.sign_ins.queue(SignInReply::Programs(Box::new(trying.clone())));
      click(cx, window, part(ProgramPart::TryAgain));
      assert_eq!(*opened.sign_ins.calls.borrow(), [SignInCall::TryAgain(AgentProgram::ClaudeCode)]);
      // The link sends the answered status; the fake leaves that to the test.
      dispatch(cx, &opened, Action::ProgramsLoaded(trying));
      assert_eq!(
          label_of(cx, window, part(ProgramPart::Held)).as_deref(),
          Some("Claude Code is being tried again with one intent.")
      );
      assert!(!is_shown(cx, window, part(ProgramPart::TryAgain)));
  }

  #[gpui_kit::test]
  fn a_failing_hold_has_try_again_and_a_gone_one_has_not(cx: &mut TestAppContext) {
      let mut status = ready_programs();
      status.programs[1] = held(status.programs[1].clone(), HoldReason::Failing, Some(utc("2026-11-28T19:40:00Z")));
      status.programs[0] = held(status.programs[0].clone(), HoldReason::Gone, None);
      let opened = open(cx, AgentDefaults::default(), Some(status), None);
      let window = opened.window;
      assert_eq!(
          label_of(cx, window, program_part_id(AgentProgram::ClaudeCode, ProgramPart::Held)).as_deref(),
          Some("Claude Code's agents wait until its sign-in is fixed.")
      );
      assert!(!is_shown(cx, window, program_part_id(AgentProgram::ClaudeCode, ProgramPart::TryAgain)));
      let agy = |part| program_part_id(AgentProgram::Agy, part);
      assert!(is_shown(cx, window, agy(ProgramPart::TryAgain)));
      opened.sign_ins.queue(SignInReply::Failed(FakeIntents::api_error(409, "not_held", "agy is not held.")));
      click(cx, window, agy(ProgramPart::TryAgain));
      assert_eq!(label_of(cx, window, agy(ProgramPart::TryAgainError)).as_deref(), Some("agy is not held."));
  }
  ```

  (`open_with_limits` is `open` with `LimitsLoaded` applied too. `SignInReply` and `SignInCall::TryAgain` are `tests/common/sign_ins.rs`' own; `held`, `probing` and `limits_with_window` are `tests/common/programs.rs`'. The refusals' codes are made up.)

  The room test's `tallest()` gains a `failing` hold on Claude Code (`held(program_entry(AgentProgram::ClaudeCode, ProgramState::Missing), HoldReason::Failing, Some(…))`, as the daemon sends a hold of a program since gone: `with_hold` leaves the state of a hold that is not a sign-in's), and `the_group_fits_its_room` presses its Try again, refused, before it measures: the held line, Try again and its error are in the group then, with each block's Model and Effort menus. If it no longer fits, grow `AGENT_PROGRAMS_ROOM` and every Settings test window by the same height.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test agent_programs`.

- [ ] **Step 3: Implement** as the paragraphs above the tests say. The coordinator's log line stays as it is (it never prints the record).

- [ ] **Step 4: Run them and see them pass** — the same command, then `--test agent_defaults` and `--test vocabulary`.

- [ ] **Step 5: The checks**, the full check, then commit:

  ```bash
  git add crates/app/src/views/settings crates/app/tests/agent_programs.rs
  git commit -m "feat(app): each program's model and effort menus, and a held program's line with Try again"
  ```

---

### Task 6: Install…, its question and its answer

**Files:**
- Modify: `crates/app/src/views/settings/agent_programs.rs`
- Create: `crates/app/tests/agent_programs_log.rs`
- Test: `crates/app/tests/agent_programs.rs`

**Interfaces:**
- Consumes: Task 1's `install_offered`, `install_note`, `by_hand_text`, `install_question`, `installed_text` and labels; Task 3's `ProgramCommands::install_plan` and `install`; `smithagents_client::LONG_OP_TOTAL_TIMEOUT`; `views::overlay::open_alert_dialog`, as `isolation.rs`' `confirm_build` uses it.
- Produces: `pub const INSTALL_QUESTION_ID: &str = "install-question";`, `pub const INSTALL_CANCEL_ID: &str = "install-cancel";`, `pub const INSTALL_CONFIRM_ID: &str = "install-confirm";`.

A block whose `install` is `Install { note }` draws **Install…** (`ProgramPart::Install`) and the note under it (`ProgramPart::InstallNote`). A press sends `install_plan(plugin_id, command)` (from the status) as `ProgramsControl::InstallPlan(program)`, within the command timeout. Its answer opens a question built as `confirm_build`'s: the title `INSTALL_CONFIRM_LABEL`, the description `install_question(&plan)` (`INSTALL_QUESTION_ID`), **Cancel** (`INSTALL_CANCEL_ID`, focused on the first build of the dialog; Enter dismisses) and **Install** (`INSTALL_CONFIRM_ID`, primary). **Install** sends `install(plugin_id, command)` as `ProgramsControl::Install(program)`, waiting `LONG_OP_TOTAL_TIMEOUT.max(conn.command_timeout())`. Meanwhile the button reads `INSTALLING_LABEL`, and every program command of the group (Install, Check again, Try again) is disabled. The answer shows `installed_text` under the block (`ProgramPart::InstallResult`). A refused question, a refused install, no answer in time or a dropped connection shows `failure_text` there (Decision 10). A result line goes when a status arrives that differs from the one it was shown against. `ByHand { text, url }` draws `text` as a link (`ProgramPart::ByHand`) that opens `url` with `cx.open_url`, as `views/intents/actions.rs`' pull-request link does.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/agent_programs.rs`; `three_programs`'s agy is missing and installable)

  ```rust
  fn agy_plan() -> InstallPlan {
      InstallPlan { will_install: vec![InstallItem::mise("2026.11.9", "~/.local/bin/mise"), InstallItem::command("agy", "agy")] }
  }

  #[gpui_kit::test]
  fn install_asks_with_what_the_daemon_will_install_then_installs(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
      let window = opened.window;
      let part = |part| program_part_id(AgentProgram::Agy, part);
      assert_eq!(
          label_of(cx, window, part(ProgramPart::InstallNote)).as_deref(),
          Some("Installs agy on this runtime with mise, and mise itself (in ~/.local/bin) when it is not there.")
      );
      opened.programs.queue_plan(Ok(agy_plan()));
      click(cx, window, part(ProgramPart::Install));
      with_window(cx, window, |window, cx| {
          assert!(window.has_active_dialog(cx), "a question first");
          assert_eq!(
              window.find(INSTALL_QUESTION_ID).value(),
              Some("Install on this runtime, with mise: mise 2026.11.9 (in ~/.local/bin), agy (agy)? It can take a few minutes.")
          );
          assert_eq!(window.find(INSTALL_CANCEL_ID).focused(), Some(true), "Cancel is the default");
      });
      assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::InstallPlan], "nothing installed before the answer");
      click(cx, window, INSTALL_CONFIRM_ID);
      assert_eq!(label_of(cx, window, part(ProgramPart::Install)).as_deref(), Some(INSTALLING_LABEL));
      assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::InstallPlan, ProgramCall::Install]);
      assert_eq!(opened.programs.installs(), [("agy".to_owned(), "agy".to_owned()), ("agy".to_owned(), "agy".to_owned())]);
  }

  #[gpui_kit::test]
  fn an_answered_install_says_what_it_installed(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
      let window = opened.window;
      opened.programs.queue_plan(Ok(agy_plan()));
      opened.programs.queue_install(Ok(InstallAnswer { plugin: plugin_status("agy"), installed: agy_plan().will_install }));
      click(cx, window, program_part_id(AgentProgram::Agy, ProgramPart::Install));
      click(cx, window, INSTALL_CONFIRM_ID);
      assert_eq!(
          label_of(cx, window, program_part_id(AgentProgram::Agy, ProgramPart::InstallResult)).as_deref(),
          Some("Installed: mise 2026.11.9, agy.")
      );
  }
  // `plugin_status(id)`: a plugin's status of that id as the install route answers it, built as the
  // client's `install_plugin_command` tests build theirs.

  #[gpui_kit::test]
  fn an_older_daemons_answer_shows_no_installed_line(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
      let window = opened.window;
      opened.programs.queue_plan(Ok(agy_plan()));
      opened.programs.queue_install(Ok(InstallAnswer { plugin: plugin_status("agy"), installed: vec![] }));
      click(cx, window, program_part_id(AgentProgram::Agy, ProgramPart::Install));
      click(cx, window, INSTALL_CONFIRM_ID);
      assert!(!is_shown(cx, window, program_part_id(AgentProgram::Agy, ProgramPart::InstallResult)));
  }

  #[gpui_kit::test]
  fn cancel_and_enter_install_nothing(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
      let window = opened.window;
      for close in ["enter", "cancel"] {
          opened.programs.queue_plan(Ok(agy_plan()));
          click(cx, window, program_part_id(AgentProgram::Agy, ProgramPart::Install));
          if close == "enter" {
              with_window(cx, window, |window, cx| window.press("enter", cx));
              frame(cx, window);
          } else {
              click(cx, window, INSTALL_CANCEL_ID);
          }
          with_window(cx, window, |window, cx| assert!(!window.has_active_dialog(cx), "{close} dismisses"));
      }
      assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::InstallPlan, ProgramCall::InstallPlan]);
  }

  #[gpui_kit::test]
  fn a_refused_question_asks_nothing(cx: &mut TestAppContext) {
      let opened = open(cx, AgentDefaults::default(), Some(three_programs()), None);
      let window = opened.window;
      opened.programs.queue_plan(Err(FakeIntents::api_error(409, "install_running", "An install is running on this runtime.")));
      click(cx, window, program_part_id(AgentProgram::Agy, ProgramPart::Install));
      with_window(cx, window, |window, cx| assert!(!window.has_active_dialog(cx)));
      assert_eq!(
          label_of(cx, window, program_part_id(AgentProgram::Agy, ProgramPart::InstallResult)).as_deref(),
          Some("An install is running on this runtime.")
      );
      assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::InstallPlan]);
  }

  #[gpui_kit::test]
  fn an_install_not_answered_in_time_says_so_and_sends_nothing_more(cx: &mut TestAppContext) {
      // The shell's command timeout is 50 ms (`ShellOptions::command_timeout`); the install is never answered.
      let opened = open_timed(cx, Duration::from_millis(50), Some(three_programs()));
      let window = opened.window;
      let part = |part| program_part_id(AgentProgram::Agy, part);
      opened.programs.queue_plan(Ok(agy_plan()));
      click(cx, window, part(ProgramPart::Install));
      click(cx, window, INSTALL_CONFIRM_ID);
      cx.executor().advance_clock(Duration::from_secs(5));
      frame(cx, window);
      assert_eq!(label_of(cx, window, part(ProgramPart::Install)).as_deref(), Some(INSTALLING_LABEL), "it waits longer than a command");
      assert!(disabled(cx, window, PROGRAMS_CHECK_ID));
      assert!(disabled(cx, window, part(ProgramPart::Install)));
      click(cx, window, PROGRAMS_CHECK_ID);
      click(cx, window, part(ProgramPart::Install));
      assert_eq!(*opened.programs.calls.borrow(), [ProgramCall::InstallPlan, ProgramCall::Install]);
      cx.executor().advance_clock(LONG_OP_TOTAL_TIMEOUT);
      frame(cx, window);
      assert_eq!(label_of(cx, window, part(ProgramPart::InstallResult)).as_deref(), Some(DAEMON_SILENT_TEXT));
      assert_eq!(label_of(cx, window, part(ProgramPart::Install)).as_deref(), Some(INSTALL_LABEL));
  }

  #[gpui_kit::test]
  fn a_program_without_mise_shows_how_to_install_it_by_hand(cx: &mut TestAppContext) {
      // As the daemon sends a missing program it cannot install (`Unusable::for_message`'s `MissingWhy::NotFound` arm).
      let mut status = three_programs();
      status.programs[0] = ProgramStatus {
          installable: false,
          message: Some("Claude Code is not installed on this runtime: no claude where the daemon looks for it. Install it there by hand (https://code.claude.com/docs/en/setup), then Check again in Settings, Agent defaults.".into()),
          ..program_entry(AgentProgram::ClaudeCode, ProgramState::Missing)
      };
      let opened = open(cx, AgentDefaults::default(), Some(status), None);
      let window = opened.window;
      assert_eq!(
          label_of(cx, window, program_part_id(AgentProgram::ClaudeCode, ProgramPart::ByHand)).as_deref(),
          Some("Install Claude Code by hand on this runtime: https://code.claude.com/docs/en/setup")
      );
      assert!(!is_shown(cx, window, program_part_id(AgentProgram::ClaudeCode, ProgramPart::Install)));
  }
  ```

  (`open_timed(cx, timeout, status)` is `open` with `command_timeout: Some(timeout)`.)

  `crates/app/tests/agent_programs_log.rs` is one test, built as `tests/sign_ins_log.rs` is: the process's subscriber at TRACE captures the log, and no failure message prints it. It does, in order:
  - opens Settings with a status whose paths are `/path/to/5ecret`, on `dev@build.example`;
  - presses Check again, refused with `the check said 5ecret`;
  - chooses the model `model-5ecret` from Claude Code's Model menu (the status lists it, with the label `Model 5ecret`), refused with `invalid 5ecret`;
  - asks to install agy, the plan's command item `InstallItem::command("agy", "5ecret-spec")`, confirms, and the install answers;
  - presses Try again, answered.

  Then it asserts the captured log holds none of `5ecret`, `/path/to/` and `build.example`, and that it holds `agy` (the program word is allowed) so the capture is known to work. Its window is the Settings windows' height with `AGENT_PROGRAMS_ROOM`, as `agent_programs.rs`' is.

  The room test's `the_group_fits_its_room` also installs agy before it measures (`queue_plan(Ok(agy_plan()))`, `queue_install(Ok(…))` with `agy_plan().will_install`, Install… and the question's Install), so its `Installed:` line is in the group. If the group no longer fits, grow `AGENT_PROGRAMS_ROOM` and every Settings test window by the same height.

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test agent_programs --test agent_programs_log`.

- [ ] **Step 3: Implement** as the paragraph above the tests says.

- [ ] **Step 4: Run them and see them pass** — the same command, and `--test vocabulary`.

- [ ] **Step 5: The checks**, the full check, then commit:

  ```bash
  git add crates/app/src/views/settings/agent_programs.rs crates/app/tests/agent_programs.rs crates/app/tests/agent_programs_log.rs
  git commit -m "feat(app): Install… asks what it will install, installs on yes and says what it installed"
  ```

---

### Task 7: New agent's program menu

**Files:**
- Modify: `crates/app/src/views/agents/new_agent.rs` (`on_new_agent_with`, `start_create`, `pick_repo`, `new_agent_button`, a `program_menu`), `crates/app/src/views/agents/mod.rs` (ids; the button and the menu side by side)
- Test: `crates/app/tests/agents_pane.rs`

**Interfaces:**
- Consumes: Task 1's `program_choices`, `new_agent_item_text`, `NEW_AGENT_PROGRAM_LABEL`; Task 3's `create_agent(…, program)`.
- Produces (`views/agents/mod.rs`):
  ```rust
  pub const NEW_AGENT_PROGRAM_ID: &str = "new-agent-program";
  /// "new-agent-program-<adapter>".
  pub fn new_agent_program_item_id(program: AgentProgram) -> ElementId;
  /// "new-agent-program-<adapter>-repo-<ix>".
  pub fn program_repo_choice_id(program: AgentProgram, ix: usize) -> ElementId;
  ```

New agent's click stays as built and sends `program: None` (the runtime's default). Beside it, a small ghost menu button (`NEW_AGENT_PROGRAM_ID`, a caret icon, accessible label `NEW_AGENT_PROGRAM_LABEL`) opens a menu of `program_choices`; it is disabled while creating or while the programs status is unknown. When `NewAgentPlan` is not `Pick`, each item reads `new_agent_item_text(program, default)` and runs `on_new_agent_with(Some(program))`, which follows the repositories' plan as `on_new_agent` does. When it is `Pick` (several repositories, or one with a sandbox or the other isolation offered), each usable program reads as a heading (`menu.label`) followed by that program's entries from `new_agent_entries_with` (ids `program_repo_choice_id`), each running `pick_repo(repo, isolation, sandbox, Some(program))` (Decision 11). A program that is not usable is one disabled item with its line under its name and in its label. Compact, the menu button is drawn under New agent's marker.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/agents_pane.rs`; `FakeCommands` gained `programs: RefCell<Vec<Option<AgentProgram>>>` in Task 3; `menu_entry` and `menu_open` are `common::steps`'; the tests call `click`, `with_window` and `frame` from `common::steps`, which `agents_pane.rs` imports: it has none of the three)

  ```rust
  fn with_programs(mut model: ShellModel) -> ShellModel {
      model.apply(Action::ProgramsLoaded(status_of(vec![
          program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
          program_entry(AgentProgram::Agy, ProgramState::Ok),
          program_entry(AgentProgram::Codex, ProgramState::Unsupported),
      ])));
      model
  }

  #[gpui_kit::test]
  fn a_program_chosen_creates_its_agent_under_it(cx: &mut TestAppContext) {
      let fake = Rc::new(FakeCommands::default());
      let one = repo("/path/to/alpha", 0);
      let (window, _) = open_with_commands(cx, with_programs(connected(vec![], vec![one.clone()])), &fake, None);
      click(cx, window, NEW_AGENT_PROGRAM_ID);
      assert_eq!(
          menu_entry(cx, window, new_agent_program_item_id(AgentProgram::ClaudeCode)).map(|e| e.0).as_deref(),
          Some("New agent with Claude Code (default)")
      );
      click(cx, window, new_agent_program_item_id(AgentProgram::Agy));
      assert_eq!(*fake.creates.borrow(), [one.id]);
      assert_eq!(*fake.programs.borrow(), [Some(AgentProgram::Agy)]);
  }

  #[gpui_kit::test]
  fn new_agents_own_click_leaves_the_program_to_the_daemon(cx: &mut TestAppContext) {
      let fake = Rc::new(FakeCommands::default());
      let (window, _) = open_with_commands(cx, with_programs(connected(vec![], vec![repo("/path/to/alpha", 0)])), &fake, None);
      click(cx, window, NEW_AGENT_ID);
      assert_eq!(*fake.programs.borrow(), [None]);
  }

  #[gpui_kit::test]
  fn with_several_repositories_each_program_lists_them(cx: &mut TestAppContext) {
      let fake = Rc::new(FakeCommands::default());
      // As `several_repositories_open_a_picker_with_the_last_used_first`: entry 0 is the last used.
      let (alpha, beta) = (repo("/path/to/alpha", 0), repo("/path/to/beta", 1));
      let (window, _) = open_with_commands(cx, with_programs(connected(vec![], vec![alpha.clone(), beta.clone()])), &fake, None);
      click(cx, window, NEW_AGENT_PROGRAM_ID);
      assert!(menu_entry(cx, window, program_repo_choice_id(AgentProgram::ClaudeCode, 1)).is_some());
      click(cx, window, program_repo_choice_id(AgentProgram::Agy, 0));
      assert_eq!(fake.creates.borrow().len(), 1);
      assert_eq!(*fake.programs.borrow(), [Some(AgentProgram::Agy)]);
  }

  #[gpui_kit::test]
  fn codex_is_shown_disabled_and_never_created(cx: &mut TestAppContext) {
      let fake = Rc::new(FakeCommands::default());
      let (window, _) = open_with_commands(cx, with_programs(connected(vec![], vec![repo("/path/to/alpha", 0)])), &fake, None);
      click(cx, window, NEW_AGENT_PROGRAM_ID);
      assert_eq!(
          menu_entry(cx, window, new_agent_program_item_id(AgentProgram::Codex)),
          Some(("New agent with Codex, This daemon cannot run Codex yet.".into(), false))
      );
      click(cx, window, new_agent_program_item_id(AgentProgram::Codex));
      assert!(menu_open(cx, window), "the menu stays open");
      assert!(fake.creates.borrow().is_empty());
  }

  #[gpui_kit::test]
  fn no_status_no_program_menu(cx: &mut TestAppContext) {
      let fake = Rc::new(FakeCommands::default());
      let (window, _) = open_with_commands(cx, connected(vec![], vec![repo("/path/to/alpha", 0)]), &fake, None);
      let disabled = cx
          .update_window(window.into(), |_, window, cx| {
              window.render_frame(cx);
              window.find(NEW_AGENT_PROGRAM_ID).disabled() == Some(true)
          })
          .unwrap_or_else(|e| panic!("the window: {e}"));
      assert!(disabled);
      click(cx, window, NEW_AGENT_ID);
      assert_eq!(*fake.programs.borrow(), [None]);
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test agents_pane`.

- [ ] **Step 3: Implement** as the paragraph above the tests says. `start_create` and `pick_repo` gain `program: Option<AgentProgram>`; `create_wait_placed` is unchanged.

- [ ] **Step 4: Run them and see them pass** — the same command, then `--test app_root` and `--test vocabulary`.

- [ ] **Step 5: The checks**, the full check, then commit:

  ```bash
  git add crates/app/src/views/agents crates/app/tests/agents_pane.rs
  git commit -m "feat(app): New agent's program menu"
  ```

---

### Task 8: An agent's row and its card name its program

**Files:**
- Modify: `crates/app/src/view_models.rs` (`AgentRowVm`, `RowProgramVm`, `RowPrograms`, `agent_rows_from`, a new `agent_rows_with`, `agent_label`, `agent_rows`), `crates/app/src/agent_card_vm.rs` (`AgentCardVm::note`, `warning`, `with_program_lines`), `crates/app/src/views/agents/mod.rs` (line 1's name id and program name; the card's last lines; `CardSources` gains `connection`; `card_of`)
- Test: `crates/app/tests/view_models.rs` (every pin of `a11y_label`, each found again by its text: on `main` at lines 523, 531, 532, 622, 644, 655, 661, 690, 696, 711, 2054, 2058 and 2404; each gains the program), `crates/app/tests/agents_pane.rs` (its label lists, at 314 and 724 on `main`), `crates/app/tests/agent_card_vm.rs`

**Interfaces:**
- Consumes: Task 1's `program_warnings` and `program_notes`; `state_dot` and `region_token_paint` as the dot uses them.
- Produces:
  ```rust
  // view_models.rs
  /// The program's name as line 1 draws it, after the agent's name and before the marks.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct RowProgramVm {
      pub name: &'static str,
      /// The theme token it is drawn in: "status-warn" or "muted-foreground".
      pub token: &'static str,
  }
  /// What the rows know of the programs.
  #[derive(Clone, Default, PartialEq, Eq)]
  pub struct RowPrograms {
      /// The runtime's default program; `None` while the agent defaults are not read.
      pub default: Option<AgentProgram>,
      /// `program_warnings`: each program held or not usable, with its line.
      pub warnings: Vec<(AgentProgram, ProgramWarning, String)>, // ProgramWarning { Held, CannotRun } (decision 368)
      /// `program_notes`: each `unknown_version` program's sentence.
      pub notes: Vec<(AgentProgram, String)>,
  } // Debug by hand: `default`, and the programs of `warnings` and `notes`, never their lines
  pub struct AgentRowVm {
      // as built, and:
      /// The program's name on line 1; `None`: not drawn.
      pub program: Option<RowProgramVm>,
      // (`program_warning` and `program_note` were removed by decision 368: the card reads both through `row_programs`.)
  }
  pub fn agent_rows_with<'a>(
      agents: impl IntoIterator<Item = &'a Agent>,
      selected: Option<AgentId>,
      tabs: &[AgentId],
      intent_title: impl Fn(IntentId) -> Option<String>,
      programs: &RowPrograms,
  ) -> Vec<AgentRowVm>;
  // `agent_rows_from(...)` is `agent_rows_with(..., &RowPrograms::default())`.
  // agent_card_vm.rs
  pub struct AgentCardVm { /* as built, and: */ pub note: Option<String>, pub warning: Option<String> }
  impl AgentCardVm {
      /// The card with its agent's program's lines, drawn after the details: the note, then the warning.
      pub fn with_program_lines(self, note: Option<String>, warning: Option<String>) -> Self;
  }
  // views/agents/mod.rs
  /// The name on a row's line 1.
  pub fn agent_name_id(id: AgentId) -> ElementId;
  /// The program's name on a row's line 1.
  pub fn agent_program_id(id: AgentId) -> ElementId;
  pub const AGENT_CARD_NOTE_ID: &str = "agent-card-program-note";
  pub const AGENT_CARD_WARNING_ID: &str = "agent-card-program-warning";
  ```

The label is `NAME, PROGRAM, STATE`, then the marks and the title as built (Decision 12); a warned program's part is `PROGRAM is held` or `PROGRAM cannot run` (decision 368). `program` is `RowProgramVm { name, token: "status-warn" }` while `warnings` names the agent's program; else `"muted-foreground"` while `default` is `Some` and is not the agent's program; else `None`. Line 1 draws the dot (unchanged: `state_dot`), the name (its `Label` inside a `div` with the id `agent_name_id` and `test_support`, `min_w_0` so the name still truncates), then `program` (`agent_program_id`: a `flex_none` `div` holding a small `Label`, as a mark is drawn, its color `region_token_paint(native, Region::LeftPane, token, cx)` as the dot's is read), then the marks. Line 2 is unchanged. `AgentRowVm`'s `Debug` prints `program` and whether `program_warning` and `program_note` are there, never their text (both fields were removed by decision 368: see the note in `AgentRowVm` above); `AgentCardVm`'s does the same for `note` and `warning`. The pane builds `RowPrograms` from `intents.agent_defaults().map(|defaults| defaults.program)`, `program_warnings(intents.programs(), &where_of(meta.shown_runtime()), intents.limits(), now, zone)` and `program_notes(intents.programs())`, with `now` and `zone` from the connection. `CardSources` gains `connection` for the same `now` and `zone`, and `card_of` gives the card its agent's program's note and warning, found the same way, after the details (D7 plan 2's Operation detail among them). The card draws the note (`AGENT_CARD_NOTE_ID`, plain) and then the warning (`AGENT_CARD_WARNING_ID`, `status-warn`) under the details, so it ends with the warning when there is one.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/view_models.rs
  fn agent_named(name: &str, program: AgentProgram, state: AgentState) -> Agent {
      let mut agent = agent(name);
      agent.program = program;
      agent.state = state;
      agent
  }

  #[test]
  fn a_row_names_its_program_in_its_label() {
      let codex = agent_named("Mercury", AgentProgram::Codex, AgentState::Working);
      let row = agent_rows_with([&codex], None, &[], |_| None, &RowPrograms::default()).remove(0);
      assert_eq!(row.a11y_label, "Mercury, Codex, working");
      let claude = agent_named("Venus", AgentProgram::ClaudeCode, AgentState::Idle);
      let row = agent_rows_with([&claude], None, &[], |_| None, &RowPrograms::default()).remove(0);
      assert_eq!(row.a11y_label, "Venus, Claude Code, idle");
  }

  #[test]
  fn a_rows_program_name_is_warned_muted_or_left_out() {
      let agy = agent_named("Mercury", AgentProgram::Agy, AgentState::Working);
      let row = |programs: &RowPrograms| agent_rows_with([&agy], None, &[], |_| None, programs).remove(0);
      let held = vec![(AgentProgram::Agy, "agy is held: it refused its sign-in.".to_owned())];
      let warned = Some(RowProgramVm { name: "agy", token: "status-warn" });
      // Held or not usable: warned, the default or not, the defaults read or not.
      for default in [Some(AgentProgram::Agy), Some(AgentProgram::ClaudeCode), None] {
          let programs = RowPrograms { default, warnings: held.clone(), notes: vec![] };
          assert_eq!(row(&programs).program, warned, "{default:?}");
      }
      // It runs: muted when it is not the default.
      let other = RowPrograms { default: Some(AgentProgram::ClaudeCode), ..RowPrograms::default() };
      assert_eq!(row(&other).program, Some(RowProgramVm { name: "agy", token: "muted-foreground" }));
      // The default, or the defaults not read: not drawn.
      assert_eq!(row(&RowPrograms { default: Some(AgentProgram::Agy), ..RowPrograms::default() }).program, None);
      assert_eq!(row(&RowPrograms::default()).program, None);
      // An unknown version is a note: no tone, no warning.
      let noted = RowPrograms {
          default: Some(AgentProgram::Agy),
          notes: vec![(AgentProgram::Agy, "agy did not say its version; SmithAgents runs it anyway.".into())],
          ..RowPrograms::default()
      };
      let noted_row = row(&noted);
      assert_eq!(noted_row.program, None);
      // (`program_warning` and `program_note` were removed by decision 368: see the note in `AgentRowVm` above.)
      assert_eq!(noted_row.program_warning, None);
      assert_eq!(noted_row.program_note.as_deref(), Some("agy did not say its version; SmithAgents runs it anyway."));
  }

  #[test]
  fn a_row_of_a_program_that_cannot_run_carries_its_line() {
      let codex = agent_named("Mercury", AgentProgram::Codex, AgentState::Idle);
      let programs = RowPrograms {
          default: Some(AgentProgram::ClaudeCode),
          warnings: vec![(AgentProgram::Codex, "This daemon cannot run Codex yet.".into())],
          notes: vec![],
      };
      let row = agent_rows_with([&codex], None, &[], |_| None, &programs).remove(0);
      // (`program_warning` was removed by decision 368: see the note in `AgentRowVm` above.)
      assert_eq!(row.program_warning.as_deref(), Some("This daemon cannot run Codex yet."));
      let printed = format!("{row:?} {programs:?}");
      assert!(!printed.contains("cannot run"), "{printed}");
  }
  ```

  Each pinned label gains its agent's program after its name: `"Mars, Claude Code, stopped unexpectedly"`, `"Mercury, Claude Code, working"`, `"Venus 2, Claude Code, quiet"`, `"Unnamed agent, Claude Code, idle"`, and so on for the others listed under Files; `agents_pane.rs`' list at 314 reads `["Mercury, Claude Code, idle", "Venus, Claude Code, working"]`.

  ```rust
  // crates/app/tests/agent_card_vm.rs, with its `agent`
  #[test]
  fn the_card_ends_with_the_programs_note_then_its_warning() {
      let mercury = agent("Mercury");
      let card = agent_card(&mercury, None, "Studio", None).with_program_lines(
          Some("agy did not say its version; SmithAgents runs it anyway.".into()),
          Some("agy is held: it refused its sign-in.".into()),
      );
      assert_eq!(card.note.as_deref(), Some("agy did not say its version; SmithAgents runs it anyway."));
      assert_eq!(card.warning.as_deref(), Some("agy is held: it refused its sign-in."));
      let printed = format!("{card:?}");
      assert!(!printed.contains("did not say") && !printed.contains("refused"), "{printed}");
  }
  ```

  ```rust
  // crates/app/tests/agents_pane.rs, with its `agent_with`, `connected`, `open_with_commands`, `rest_on`,
  // `card_texts`, `texts_within`, `dark_native`, `dot_quads` and `token_background`
  #[gpui_kit::test]
  fn a_held_programs_name_sits_after_the_agents_and_the_dot_keeps_its_state(cx: &mut TestAppContext) {
      let mut mercury = agent_with("Mercury", 0, 200.0, AgentState::Done);
      mercury.program = AgentProgram::Agy;
      mercury.isolation = Isolation::Container; // a mark, to pin the order against
      let agy = held(program_entry(AgentProgram::Agy, ProgramState::Ok), HoldReason::Refused, None);
      let mut model = connected(vec![mercury.clone()], vec![]);
      model.apply(Action::ProgramsLoaded(status_of(vec![program_entry(AgentProgram::ClaudeCode, ProgramState::Ok), agy])));
      let fake = Rc::new(FakeCommands::default());
      let (window, _) = open_with_commands(cx, model, &fake, None);
      let native = dark_native();
      cx.update_window(window.into(), |_, window, cx| {
          window.render_frame(cx);
          let program_id = agent_program_id(mercury.id);
          let texts: Vec<String> = texts_within(window, &program_id).into_iter().map(|(text, _)| text).collect();
          assert_eq!(texts, ["agy"]);
          let name = window.find(agent_name_id(mercury.id)).bounds();
          let program = window.find(agent_program_id(mercury.id)).bounds();
          let mark = window.find(agent_mark_id(mercury.id, AgentMark::Container)).bounds();
          assert!(name.right() <= program.left(), "the program after the name");
          assert!(program.right() <= mark.left(), "the program before the marks");
          // The dot says the agent is done, its program held or not.
          let (center, _) = dot_quads(window, agent_row_id(mercury.id));
          assert_eq!(center.background, token_background(&native, "status-ok"));
      })
      .unwrap_or_else(|e| panic!("the window: {e}"));
      rest_on(cx, window, agent_row_id(mercury.id));
      let texts = card_texts(cx, window).unwrap_or_else(|| panic!("a card"));
      assert_eq!(texts.last().map(String::as_str), Some("agy is held: it refused its sign-in."));
  }
  ```

  (`held`, `program_entry` and `status_of` are `tests/common/programs.rs`'; `Isolation` is `smithagents_core::agent::Isolation`. The tone itself is pinned on the view model, `RowProgramVm::token`: no test on `main` reads a text's painted color, and the view paints the token as it paints the dot's.)

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test view_models --test agents_pane --test agent_card_vm`.

- [ ] **Step 3: Implement** as the paragraph above the tests says.

- [ ] **Step 4: Run them and see them pass** — the same command, then `--test several_runtimes`, `--test sign_ins_vm`, `--test intent_vm`, `--test workspace_vm` and `--test vocabulary`.

- [ ] **Step 5: The checks**, the full check, then commit:

  ```bash
  git add crates/app/src/view_models.rs crates/app/src/agent_card_vm.rs crates/app/src/views/agents/mod.rs crates/app/tests/view_models.rs crates/app/tests/agents_pane.rs crates/app/tests/agent_card_vm.rs
  git commit -m "feat(app): an agent's row names its program, warned in its name and never on its dot"
  ```

---

### Task 9: The intent editor's Program menu, and the cards that name a program

**Files:**
- Modify: `crates/app/src/views/intents/actions.rs` (the menu in the bar), `crates/app/src/views/intents/mod.rs` (`Busy::Program`; ids), `crates/app/src/intent_vm.rs` (`card`, `intent_cards`, `intent_cards_for`), `crates/app/src/views/intents/list.rs`
- Test: `crates/app/tests/intent_actions.rs`, `crates/app/tests/intent_vm.rs` (and the pin of a Sent card's meta there, `meta_line_for_a_sent_intent`, line 183 on `main`), `crates/app/tests/intents_pane.rs` (the same pin, lines 332 to 333 on `main`): each reads `Nov 26, 2026, 6:15 AM | Sent | Claude Code | done | 4h`; the one with no agent in the list (`intent_vm.rs:187`) is unchanged. `intent_link.rs:338` checks ` | Sent | ` only and holds.

**Interfaces:**
- Consumes: Task 1's `program_choices`, `intent_choice_text`, `INTENT_PROGRAM_CAPTION`; Task 3's `IntentCommands::set_intent_program`.
- Produces:
  ```rust
  pub const INTENT_PROGRAM_ID: &str = "intent-program";
  /// "intent-program-default", "intent-program-<adapter>".
  pub fn intent_program_item_id(choice: Option<AgentProgram>) -> ElementId;
  pub fn intent_cards_for(intents: &[&Intent], agents: &[&Agent], filter: IntentFilterChoice, now: DateTime<FixedOffset>, default_program: AgentProgram) -> Vec<IntentCardVm>;
  ```

While the intent is Complete (before Send) or Queued (before why it waits), the bar starts with `INTENT_PROGRAM_CAPTION` and a menu button (`INTENT_PROGRAM_ID`) labelled `intent_choice_text(intent.program, default)`. Its menu: `Default (DEFAULT)`, then `program_choices` (not usable: disabled, its line under its name and in its label), the current one checked. A choice runs `set_intent_program(id, choice)` through the pane's command path as `Busy::Program`; nothing changes on screen before the daemon's copy arrives; a refusal shows on the pane's error line (`intent_error_text`). The button is disabled while a command runs and while the programs status is unknown (Decision 5). A card's meta gains the program's name after the intent's state word: a Queued intent's own program when it is not the default (`… | Queued | agy | …`), and a Sent intent's agent's program always, as the design says, before the agent's state (`… | Sent | Claude Code | done | 4h`). A Sent intent whose agent is not in the list names no program, as it names no agent state today.

- [ ] **Step 1: Write the failing tests**

  ```rust
  // crates/app/tests/intent_actions.rs, with its `intent`, `show`, `click`, `label_of`, `calls` and `no_bar`;
  // `open_with_programs(cx, intents, agents, status)` is `open_detail` with `ProgramsLoaded(status)` applied to the model;
  // `menu_entry` and `menu_open` are `common::steps`' (import them).
  fn three_programs() -> ProgramsStatus {
      status_of(vec![
          program_entry(AgentProgram::ClaudeCode, ProgramState::Ok),
          program_entry(AgentProgram::Agy, ProgramState::Ok),
          program_entry(AgentProgram::Codex, ProgramState::Unsupported),
      ])
  }

  #[gpui_kit::test]
  fn a_complete_intents_program_is_chosen_beside_send(cx: &mut TestAppContext) {
      let complete = intent("fix-zoom", IntentState::Complete, Phase::Review);
      let opened = open_with_programs(cx, vec![complete.clone()], vec![], three_programs());
      show(cx, &opened, complete.id);
      let window = opened.window;
      assert_eq!(label_of(cx, window, INTENT_PROGRAM_ID).as_deref(), Some("Default (Claude Code)"));
      click(cx, window, INTENT_PROGRAM_ID);
      click(cx, window, intent_program_item_id(Some(AgentProgram::Agy)));
      assert_eq!(calls(&opened).last(), Some(&IntentCall::SetProgram(complete.id, Some(AgentProgram::Agy))));
      assert_eq!(label_of(cx, window, INTENT_PROGRAM_ID).as_deref(), Some("Default (Claude Code)"), "the daemon's copy decides");
  }

  #[gpui_kit::test]
  fn the_intent_menu_offers_no_codex(cx: &mut TestAppContext) {
      let queued = intent("fix-zoom", IntentState::Queued, Phase::Review);
      let opened = open_with_programs(cx, vec![queued.clone()], vec![], three_programs());
      show(cx, &opened, queued.id);
      click(cx, opened.window, INTENT_PROGRAM_ID);
      assert!(menu_entry(cx, opened.window, intent_program_item_id(Some(AgentProgram::Codex))).is_some());
      click(cx, opened.window, intent_program_item_id(Some(AgentProgram::Codex)));
      assert!(menu_open(cx, opened.window), "the menu stays open");
      assert!(!calls(&opened).iter().any(|call| matches!(call, IntentCall::SetProgram(..))));
  }

  #[gpui_kit::test]
  fn a_draft_and_a_sent_intent_have_no_program_menu(cx: &mut TestAppContext) {
      let draft = intent("fix-zoom", IntentState::Draft, Phase::Review);
      let mercury = agent("Mercury");
      let sent = sent(&mercury);
      let opened = open_with_programs(cx, vec![draft.clone(), sent.clone()], vec![mercury], three_programs());
      show(cx, &opened, draft.id);
      assert!(no_bar(cx, opened.window));
      assert!(!is_drawn(cx, opened.window, INTENT_PROGRAM_ID));
      show(cx, &opened, sent.id);
      assert!(is_drawn(cx, opened.window, OPEN_CHAT_ID), "the Sent bar is there");
      assert!(!is_drawn(cx, opened.window, INTENT_PROGRAM_ID));
  }

  // crates/app/tests/intent_vm.rs, with its `intent`, `local` and `NOW`
  #[test]
  fn a_card_names_a_program_that_is_not_the_default() {
      let (now, zone) = local(NOW);
      let now = now.with_timezone(&zone);
      let mut queued = intent("fix-zoom", IntentState::Queued, Phase::Review);
      queued.program = Some(AgentProgram::Agy);
      let parts = |default| -> Vec<String> {
          intent_cards_for(&[&queued], &[], IntentFilterChoice::All, now, default)[0]
              .meta
              .split(" | ")
              .map(str::to_owned)
              .collect()
      };
      assert!(parts(AgentProgram::ClaudeCode).iter().any(|part| part == "agy"));
      assert!(!parts(AgentProgram::Agy).iter().any(|part| part == "agy"));
  }

  #[test]
  fn a_sent_card_always_names_its_agents_program() {
      let (now, zone) = local(NOW);
      let now = now.with_timezone(&zone);
      let me = intent("me", IntentState::Queued, Phase::Review);
      let mercury = agent_of(&me, "Mercury", AgentState::Working, false);
      let sent = sent_by("Fix zoom", 5, &mercury);
      for default in [AgentProgram::ClaudeCode, AgentProgram::Agy] {
          let meta = intent_cards_for(&[&sent], &[&mercury], IntentFilterChoice::All, now, default)[0].meta.clone();
          assert!(meta.split(" | ").any(|part| part == "Claude Code"), "{default:?}: {meta}");
      }
  }
  ```

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test intent_actions --test intent_vm`.

- [ ] **Step 3: Implement** as the paragraph above the tests says. `intent_cards` passes `model.default_program()`; `list.rs` passes the slice's `default_program()`.

- [ ] **Step 4: Run them and see them pass** — the same command, then `--test intent_detail`, `--test intents_pane`, `--test intent_link` and `--test vocabulary`.

- [ ] **Step 5: The checks**, the full check, then commit:

  ```bash
  git add crates/app/src/views/intents crates/app/src/intent_vm.rs crates/app/tests/intent_actions.rs crates/app/tests/intent_vm.rs crates/app/tests/intents_pane.rs
  git commit -m "feat(app): an intent's Program menu, and cards that name a program other than the default"
  ```

---

### Task 10: agy's shared sign-in sentence on its Sign-ins row, and the guides

**Files:**
- Modify: `crates/app/src/views/sign_ins.rs` (agy's row draws the sentence under the FAQ; `sign_in_shared_id`)
- Modify (guides): `docs/agent-programs.md`, `docs/sign-ins.md`, `docs/limits.md`, `docs/plugins.md`, `docs/workspaces.md`
- Test: `crates/app/tests/sign_ins_pane.rs`; every Settings test window (Global Constraints) grows by `AGY_SHARED_ROOM`

**Interfaces:**
- Consumes: Task 1's `agy_shared_text`, `agy_uses_key` (renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`); Task 4's `WorkspaceMeta::others_here`.
- Produces: `pub fn sign_in_shared_id(place: SignInPlace, id: &str) -> ElementId` (`row_part(place, id, "shared")`).

No test on `main` pins the whole text of agy's row (`git grep` for `agents:agy`, `sign_in_faq_id` and `AGY_FAQ_TEXT` in `crates/app/tests`: the assign form's FAQ alone, at `sign_ins_pane.rs:2369`), and `sign_ins_overview()` has no agy row. On agy's agents row (popover and Settings), under the FAQ sentence: `agy_shared_text(&where_of(meta.shown_runtime()), meta.others_here(), agy_uses_key(Some(overview)))` when it is `Some` (`agy_uses_key` was renamed `agy_on_own_sign_in`; it also reads `AGY_ADC_AUTH`). `SignInRows` already observes `meta`. The Settings pane draws every section in one scroll, so the sentence makes Settings taller: it gets a room of its own.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/sign_ins_pane.rs`, with its `open_with`, `label_of`, `is_shown` and `with_window`)

  ```rust
  /// The height every Settings test window gives agy's shared sign-in sentence beyond what it gave before. A
  /// sentence taller than this pushes a control out of some window: grow this and every Settings test window by the
  /// same height.
  const AGY_SHARED_ROOM: f32 = 120.;

  #[gpui_kit::test]
  fn agys_row_says_whose_google_sign_in_it_uses(cx: &mut TestAppContext) {
      let overview = SignInsOverview { interval_mins: Some(15), sign_ins: vec![agy_row(&[])] };
      let opened = open_with(cx, Some(overview), true);
      let window = opened.window;
      let id = sign_in_shared_id(SignInPlace::Settings, "agents:agy");
      assert!(label_of(cx, window, id.clone()).is_some_and(|t| t.contains("any runtime you add here later")));
      opened.services.meta.update(cx, |meta, cx| meta.set_others_here(true, cx));
      assert!(label_of(cx, window, id.clone()).is_some_and(|t| t.contains("the same as every runtime of yours here")));
      let keyed = SignInsOverview { interval_mins: Some(15), sign_ins: vec![agy_row(&["GEMINI_API_KEY"])] };
      opened.state.update(cx, |state, cx| state.dispatch(Action::SignInsLoaded(keyed), cx));
      assert!(!is_shown(cx, window, id));
  }

  #[gpui_kit::test]
  fn agys_shared_sentence_fits_its_room(cx: &mut TestAppContext) {
      let overview = SignInsOverview { interval_mins: Some(15), sign_ins: vec![agy_row(&[])] };
      let opened = open_with(cx, Some(overview), true);
      // The longer of its two forms.
      opened.services.meta.update(cx, |meta, cx| meta.set_others_here(true, cx));
      let id = sign_in_shared_id(SignInPlace::Settings, "agents:agy");
      let height = with_window(cx, opened.window, |window, _| window.find(id).bounds().size.height);
      assert!(
          height <= Pixels::from(AGY_SHARED_ROOM),
          "the sentence is {height:?}: grow AGY_SHARED_ROOM and every window by it"
      );
  }
  ```

  (Which of the two forms is longer is read from Task 1's texts when building; the test sets that one.)

- [ ] **Step 2: Run them and see them fail** — `nice -n 10 cargo test -p smithagents-app --test sign_ins_pane`.

- [ ] **Step 3: Implement** the row's line, and grow every Settings test window (Global Constraints) by `AGY_SHARED_ROOM`, its comment naming this room too. Then **the guides**, each describing what is built, naming no plan or decision. Keep what D7 plan 2 put in them and add these beside it: in `docs/plugins.md` the pinned "Not built yet" item (`:6429-6432` on `main`) and `### Prompt-based operations in the app`; in `docs/limits.md` the caps sentence under **Agents working at once** (`:280`). These lines stay as they are too: Codex alone in `docs/agent-programs.md`'s "Not built yet" (its sign-in check); `docs/sign-ins.md`'s two "Not built yet" bullets on what a signed-out agy prints for `/usage` (`:600`) and on whether `agy --version` touches the login (`:601`); `docs/limits.md:129`'s "a turn's or one for agy's row in Sign-ins"; `PLAN_PINNED` (`crates/server/src/sign_ins/agy.rs:30`), whose "Check again beside agy's plan note in Settings, Limits" stays true because that button stays; and the own-folder sentence with its copies (`crates/server/src/programs.rs:293`, `docs/sign-ins.md:296`, `docs/agent-programs.md:411`, `crates/server/src/sign_ins/agy.rs:105`, `crates/server/tests/programs.rs:1983`).
  - `docs/agent-programs.md`: the app's part. Settings, Agent defaults: the Program menu with its help and agy's note; the Agent programs group and each of its lines; Install's question and answer, and that the app's Install is an install through SmithAgents, which the guides already describe, agy's one plan run for its new file or version included; the Model and Effort menus (the composer's items, the first one the program's own default); the held lines and Try again; git and Check again, which is the same check as the Check again beside agy's plan note in Settings, Limits, agy's plan run included. Then New agent's menu; the row (its program's name after the agent's name, in the warning tone with a warning mark while the program cannot run or is held, and a screen reader hears "is held" or "cannot run" after it; muted when it is not the default; the dot keeps the agent's state) and its card's last lines; the intent's menu and cards; the Now block's names; agy's shared sentence and why the app cannot tell the account. "Not built yet" (`docs/agent-programs.md:462-467` on `main`) keeps four items, named by their opening words: "The app's connect waiting for agy's and Codex's checks through the plugin list"; "The sign-in check of Codex" (Codex's alone: agy's is built); "Codex"; and "Polish passes under agy". Its items "Settings, Agent defaults, with its Install and its Check again" and "The rest of the app's part of the program hold" go: this plan builds them. Of the two lines under the default program that end "A person reaches it through the API only.", agy's ("**With `agy` as a runtime's default program**", `:91`) becomes the Program menu; Codex's ("**A default program this build cannot run, `codex`**", `:90`) stays, since the menu's Codex item is disabled. The status example's Codex entry (`docs/agent-programs.md:191` on `main`) gets what the daemon sends for it: `"plugin_id": "codex"`, `"command": "codex"`, `"minimum": "0.151.0"`, `"installable": true` and its manifest's `install_url` (`https://github.com/openai/codex`); the sentence under it about `null` stays, for a program with no provider.
  - `docs/sign-ins.md`: "Until Settings, Agent defaults, has Try again …" (both places, `docs/sign-ins.md:178` and `:336` on `main`) now says Try again is also in the program's block in Settings, Agent defaults, for `failing` and `limit` too. In agy's turn refusal ("**A turn's refusal.**", `:311`), "only **Try again** on agy's row ends it" becomes "only **Try again** on agy's row in Sign-ins, or in its block in Settings, Agent defaults, ends it". The "Not built yet" items for the shared sentence and for `limit`/`failing` go. agy's row's shared sentence joins "In the app".
  - `docs/limits.md`: the Now block's line names its program (`Claude Code, 5-hour window: …`, `agy, Gemini models, 5-hour window: …`), replacing `gemini models.five hour`. "A hold of `limit` or `failing` has no sentence here yet." becomes the program hold's Waiting and Queue held lines. The runtime's line is marked while a program is held, its name ending `, a program held` (`, queue held` while the queue is held); its popover lists each held program, `Try again is in Settings, Agent defaults.`, each program that did not say its version, and git.
  - `docs/plugins.md`, "Not built yet": a built-in plugin's commands are installed through the API, except the agent programs, which Settings, Agent defaults, installs. The two lines that call choosing a program in the app planned change too: "An agent runs with agy …; running one with Codex, and choosing a program in the app, are planned" (`docs/plugins.md:5115-5117` on `main`) and the "Not built yet" item "An agent run by Codex, and choosing a program in the app: planned" (`:6458-6459`). Running an agent with Codex stays planned; choosing a program in the app is described as built (the Program menu in Settings, Agent defaults, New agent's menu and the intent's menu).
  - `docs/workspaces.md`, the Tools section: the two sentences of missing programs in Decision 6's words.

- [ ] **Step 4: Run them and see them pass** — the same command, then `--test sign_ins_card`, every other test file whose window grew, and `--test vocabulary`. Read every guide line changed against the code once: each quoted sentence exists in the source, character for character.

- [ ] **Step 5: The checks**, the full check, then commit:

  ```bash
  git add crates/app/src/views/sign_ins.rs crates/app/tests docs/agent-programs.md docs/sign-ins.md docs/limits.md docs/plugins.md docs/workspaces.md
  git commit -m "feat(app): agy's shared sign-in sentence on its row; the guides of the agent programs in the app"
  ```

---

## After the last task

- `small-fixes-list.md` items 96 (Check again named where no control is shown) and 126 (Try again for `failing`) are closed by Tasks 4 and 5; the coordinator marks them.
- The board (`docs/superpowers/plans/2026-11-28-parallel-work.md`), row E1, says the sixth plan is merged, once it is.
