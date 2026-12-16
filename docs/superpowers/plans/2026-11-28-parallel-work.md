# Parallel work: who builds what, where, and in what order

Read this before starting or merging any part of the roadmap. It says which
parts can run side by side, what each one may touch, the numbers that must not
collide, and the order things merge in. The roadmap itself, with the reasons,
is in `docs/superpowers/specs/2026-11-23-smithagents-architecture-design.md`,
"Roadmap after folder mode (2026-11-28)".

Coordinator: the session that keeps this file up to date. On 2026-11-28 that
is the session named `smithagents-rs-51`. A session that takes a track writes
its name in the board below (in its own branch, or by telling the coordinator)
before it starts. When no coordinator session is running, this file is the
coordination: follow it, and record what you took.

## The board

Last updated 2026-12-13.

| Track | Part | State | Branch | Worktree | Taken by | Waits for |
|---|---|---|---|---|---|---|
| Folder mode | source control optional per repository | merged and pushed, 2026-11-28 | (merged) | (removed) | `smithagents-rs-51` | nothing |
| D1 | plugin typed data and tools in the daemon | merged into `main`, 2026-11-28 (`plans/2026-11-28-plugin-typed-data-and-tools.md`) | (merged) | (removed) | `smithagents-rs-51` | nothing |
| C1 | resource and usage limits | merged into `main`, 2026-11-28 (`specs/2026-11-28-resource-and-usage-limits-design.md`; plans `2026-11-28-resource-limits-daemon.md` and `2026-11-28-resource-limits-app.md`; the guide is `docs/limits.md`) | (merged) | (removed) | `smithagents-rs-51` | nothing |
| B1 | several Workspaces and remote runtimes | COMPLETE: its three plans are merged into `main`. Several Workspaces on this computer (`plans/2026-11-28-several-workspaces.md`) and a daemon on another machine reached over SSH (`plans/2026-11-28-a-remote-daemon.md`), 2026-11-29; the machine side of install over SSH (`plans/2026-11-28-install-over-ssh.md`, its Tasks 1 to 7), 2026-11-30; and its screens, planned again as "add a runtime on another machine" (`plans/2026-11-30-add-a-runtime-on-another-machine.md`), 2026-12-02: on the Workspaces page the app checks the machine of a runtime on another machine without changing anything there, and installs (from Create), upgrades, reinstalls and restarts the daemon there, each after a question that names what changes and where, shown as steps with Cancel during the copy, and shows the daemon's log; no run stops a daemon newer than this app, or one that does not answer without its own question; while a run works on a machine and folder, no link of this app reaches the daemon there. The guide is `docs/workspaces.md`. Left for later: the banner's buttons, the first repository of a runtime (the plan's "The plan after this one") | (merged) | `.worktrees/remote-runtimes` | `smithagents-rs-51` | nothing |
| A1 | secrets service and the agent environment | all four of its plans are merged into `main`. The first three, 2026-11-29: the secrets service in the daemon (`plans/2026-11-28-secrets-service.md`), secret providers (`2026-11-28-secret-providers.md`: a plugin, such as a vault's command-line program, resolves a reference; the daemon's log never holds text from `secrets.toml`) and the agent's environment (`2026-11-29-the-agents-environment.md`: `[agent_env]` gives every agent process its variables, so a Workspace's agents run under their own assigned sign-in, and their values are masked in what the daemon keeps, shows and logs); design `specs/2026-11-28-secrets-service-design.md`; the guide is the Secrets section of `docs/plugins.md`, and "A sign-in per Workspace" in `docs/workspaces.md`. The fourth, secrets in the app (`2026-11-29-secrets-in-the-app.md`), is merged into `main`, 2026-11-30: Settings → Secrets shows where the secrets of the daemon on the open Workspace's runtime point (each variable agents are given, each plugin's secret, the providers, the entries nothing uses), never a value; `Check now`; a form that sets a variable's name or a provider's reference as a pointer and never takes a value (a command pointer is written in `secrets.toml` by hand); `Remove`, which asks first for every variable and for any entry that runs a command; and `Open Settings, Secrets` wherever a refusal for the agent's environment is shown. The app's log never holds a variable's name, a reference, a sentence of the daemon or what was typed. Not built, each a later piece: the section's state is keyed by names and must be reset when a pane's runtime can change in place (the several-runtimes plans); Change on a command entry replaces it after no question; the daemon's own refusals that begin in lower case | merged | | | nothing |
| D2 | plugin tools in the app | both of its plans are merged into `main`. The first, 2026-11-29 (`plans/2026-11-29-plugin-tools-in-the-app.md`; the guide is "In the app" in `docs/plugins.md`): a plugin's tools on the rail, each tool's records in a table that sorts, pages, expands rows and is filtered by chips, and a selected record's detail. The app draws a tool's icon from its catalog by name; an icon FILE a plugin ships is checked and served by the daemon and shown as the generic icon for now (drawing a third party's SVG safely is a later piece of chain D). The second plan (`2026-11-29-plugin-tools-host-actions.md`) is merged into `main`, 2026-11-30: a record's detail offers the product's own actions ("Create an intent from this…" for a ticket, whose intent's origin records the plugin, resource and record; "Start an agent from this branch…", which cuts an idle agent from the LOCAL branch of that name as it is, nothing fetched, through a checkout that runs no git hook or is refused), each after a question that says what will happen and where; a polish pass reads only inside its intent's repository (Claude Code's restricted command line, 2.1.259 or later); a ticket's text is marked as an outside author's wherever it reaches the agent program; a table sorts and opens rows from the keyboard. Not built, each a later piece: a start from a FORK's pull request (it needs the pull request's commit in the record and a check against it; a fork offers no start today); a sign-in the daemon assigns under the restricted command line, a symbolic link out of the repository and the program's own documented files were not tried with a real run; a sign in the Intents pane that an intent came from a ticket | merged | | | nothing |
| A2 | sign-in service and its Settings section | three of its four plans are merged into `main`: the sign-in service in the daemon (`plans/2026-12-05-the-sign-in-service.md`), the assignment of a sign-in to a runtime (`2026-12-06-the-sign-in-assignment.md`) and sign-ins in the app (`2026-12-07-sign-ins-in-the-app.md`); the guide is `docs/sign-ins.md`. Next: the fourth plan, agy's sign-in check, which reads the seam E1's agy plan built (merged into `main`, 2026-12-12) | (merged) | | `smithagents-rs-51` | its plan; a build slot |
| E1 | agent programs: Claude Code, agy and Codex | designed (`specs/2026-11-29-agent-programs-design.md`): seven plans. Six are merged into `main`: agent providers as a category of plugin (`plans/2026-11-30-agent-providers.md`) with mise when it is missing (`2026-11-30-mise-when-missing.md`); the program of an agent and the programs status (`2026-12-01-the-program-of-an-agent.md`, `2026-12-01-the-programs-status.md`); the program hold and the plans per program (`2026-12-03-the-program-hold.md`); and agy (`2026-12-09-agy.md`), 2026-12-12: an agy agent's turns run in a worktree or a plain folder, with a configuration folder of the daemon's own (`--gemini_dir`), its plan windows read and its plan hold. 2026-12-14: the app (`2026-12-13-agent-programs-in-the-app.md`), with each program's version, state, install and Try again in Settings, Agent defaults, a program menu in New agent and in an intent's action bar, and the program held marked on an agent's row. The guide is `docs/agent-programs.md`. The Codex plan waits for a Codex subscription | (merged) | | `smithagents-rs-51` | its plan; a build slot |
| B2 | runtime providers | not started. Four providers, each with its own design and plan: Coder, RunPod, Thunder Compute, and a container on this computer (the daemon inside it: a runtime of its own). Whatever a provider creates is reached over SSH, so what B1 builds (install, recovery, the data path) applies to each | | | | a design slot |
| B4 | agent isolation | three plans merged into `main`: the isolation record and the engine (`plans/2026-12-06-the-isolation-record-and-engine.md`), the container agent (`2026-12-06-the-container-agent.md`) and isolation in the app (`2026-12-08-isolation-in-the-app.md`): an agent runs in a folder, a worktree or a container, the daemon outside it, still one runtime; the guide is `docs/isolation.md`. Sandboxes (`specs/2026-12-06-agent-sandboxes-design.md`), four plans, all merged into `main`: isolation providers and the record (`2026-12-07-isolation-providers-and-the-record.md`), Strands Box (`2026-12-08-box-sandbox.md`), Docker Sandboxes (`2026-12-08-docker-sandboxes.md`), and the record in the app, Settings and the guides (`2026-12-09-sandboxes-in-the-app.md`), merged 2026-12-13, which raised `PROTOCOL` to 23; the guide is `docs/sandboxes.md` | (merged) | | `smithagents-rs-51` | nothing |
| B3 | a Workspace and its runtimes | designed 2026-11-30 (`specs/2026-11-30-workspace-runtimes-design.md`): a Workspace is the grouping made in the app and never runs somewhere; its runtimes do. Four plans; two are merged into `main`: the words, the model and the file (`plans/2026-11-30-workspace-runtimes-words-model-file.md`) and several runtimes in a Workspace, one shown at a time (`2026-12-01-several-runtimes-in-a-workspace.md`). B1's screens for a runtime on another machine are merged too. Next: the third plan | | | | after D7; a build slot |
| D3 | plugin actions | COMPLETE: both plans are merged into `main`. The daemon's side (`plans/2026-11-30-plugin-actions.md`), 2026-12-02: `[[actions]]`, contract version 2, runs stored and approved by digest, the daemon sends the stored plan itself; GitHub's `comment` and `set_state`. The app's side (`plans/2026-12-02-plugin-actions-in-the-app.md`), 2026-12-03: the approval sheet approves only what it drew whole and as sent, recomputed at the press with the copy's digest (Enter never approves; a changed plan is shown again); the Changes tool lists the shown runtime's runs; a plugin's actions on a record's detail, a table's selection and a tool's toolbar, a local one asking first, one with inputs through a form whose values are never logged; notifications that never approve. The guide is "Actions" and "In the app" in `docs/plugins.md` | (merged) | `.worktrees/plugin-tools-app` | `smithagents-rs-51` | nothing |
| D4 | command plugins | merged into `main`, 2026-12-03 (`plans/2026-12-02-command-plugins.md`; the guide is "Command plugins" in `docs/plugins.md`): a BUILT-IN plugin may have `host = "command"`, every resource listed by running its declared command once per page (whole arguments, never a shell, in `/`, at most 5 MiB and 20 pages, a time limit per page), each page checked and masked before it is kept; an installed command plugin is refused; the daemon takes `--work-bin` and its guard covers `work`; the workbrokr plugin ships (efforts and leases; `finish` and `retire`), needing workbrokr 0.5.0 with `work plugin sync`, which is workbrokr's own repository's change (the plan's last section says what it must print) | (merged) | `.worktrees/secrets-service` | `smithagents-rs-51` | workbrokr 0.5.0 |
| D5 | monitors and alerts | COMPLETE: both plans are merged into `main`, the daemon's side (`plans/2026-12-03-monitors-and-alerts.md`) and the app's (`2026-12-06-monitors-in-the-app.md`); the guide is "Monitors and alerts" in `docs/plugins.md` | (merged) | | `smithagents-rs-51` | nothing |
| D6 | vocabulary overrides and links | COMPLETE: both plans are merged into `main`, the daemon's side (`plans/2026-12-06-vocabulary-overrides-and-links.md`) and the app's (`2026-12-09-vocabulary-in-the-app.md`) | (merged) | | `smithagents-rs-51` | nothing |
| D7 | prompt-based operations | designed (the plugin design's last plan): two plans. A prompt triggered on records or by an alert, which starts a new agent; never merged with Workspace routines. The first, the daemon's side (`plans/2026-12-09-prompt-based-operations.md`), is merged into `main`, 2026-12-13, with a fix the same day; the guide is "Prompt-based operations" in `docs/plugins.md` and "The caps of prompt-based operations" in `docs/limits.md`. Next: the second, the app's side (the first plan's status note says what it holds) | (merged) | | `smithagents-rs-51` | its plan; a build slot |
| A3 | hosts through plugins | COMPLETE: its plans are merged into `main`: GitHub's pull requests and issues (`plans/2026-12-06-github-pull-requests-and-issues.md`), the generic host pieces (`2026-12-08-generic-host-pieces.md`), the clone (`2026-12-08-the-clone.md`), GitHub as a host (`2026-12-09-github-as-a-host.md`), hosts in the app (`2026-12-09-hosts-in-the-app.md`) and the pull request beside Deliver (`2026-12-09-pull-request-beside-deliver.md`); the guide is `docs/hosts.md` | (merged) | | `smithagents-rs-51` | nothing |
| App | agent tabs | merged into `main`, 2026-12-10 (`plans/2026-12-10-agent-tabs.md`): a click on an agent in the Agents pane opens its tab or makes it the active one, and New agent opens the created agent's tab | (merged) | | | nothing |
| App | the shell's look | merged into `main`, 2026-12-10 (`plans/2026-12-10-shell-look.md`): in the dark theme the chrome and side panes are near black and the center a lighter dark gray, with no line between regions in either theme | (merged) | | | nothing |
| App | the native chat | merged into `main`, 2026-12-10 (`plans/2026-12-10-first-native-chat.md`; design `specs/2026-12-10-native-chat-design.md`): in the agent's center tab a person reads its transcript, sends with Enter and watches the reply stream in | (merged) | | | nothing |
| App | the agents list's intent | merged into `main`, 2026-12-11 (`plans/2026-12-11-agent-row-intent.md`; design `specs/2026-12-11-agent-row-intent-design.md`): each row shows its status dot and its intent's title, and a hover card the intent, runtime, program, model, thinking and folder | (merged) | | | nothing |
| App | the live text break | merged into `main`, 2026-12-12, as a fix with no plan ("a paragraph break between a reply's texts while it streams") | (merged) | | | nothing |
| App | the composer's row | merged into `main` in two parts (`plans/2026-12-11-composer-row.md`; designs `specs/2026-12-10-native-chat-design.md` and `specs/2026-12-11-switching-an-agent-mid-chat-design.md`): the mode (Ask, Plan or Agent) carried by each message, 2026-12-11, migration `0020_message_mode`; the model and thinking dropdowns, kept per agent, 2026-12-12, migration `0022_agent_turn_settings` | (merged) | | | nothing |
| App | the chat's response cards | merged into `main`, 2026-12-12 (`plans/2026-12-10-cards-parts-claude.md`; design `specs/2026-12-10-chat-response-cards-design.md`): the daemon keeps a reply as typed parts in ACP's shapes, one stored message per part (migration `0021_message_parts`), and streams them on `/chat` | (merged) | | | nothing |
| App | the agent tools | merged into `main`, 2026-12-12 (`plans/2026-12-11-agent-tools-a.md`; design `specs/2026-12-11-agent-tools-files-and-changes-design.md`): the rail's `Intent`, `Files` and `Changed files` for the active agent, each opening a right-dock panel | (merged) | | | nothing |
| App | tab groups | merged into `main`, 2026-12-12, with a fix the same day (`plans/2026-12-11-tab-groups.md`; design `specs/2026-12-11-tab-groups-design.md`): the center holds groups of chat tabs that are split, dragged, stacked and closed, kept per runtime with the agents list's order | (merged) | | | nothing |
| App | appearance | merged into `main`, 2026-12-12 (`plans/2026-12-11-appearance-1.md`; design `specs/2026-12-11-appearance-design.md`): a colour per part of the window, Settings' gallery of themes, four text size presets and the side pane text | (merged) | | | nothing |
| App | text size from the keyboard | merged into `main`, 2026-12-11 (`plans/2026-12-11-text-size-keys.md`; design `specs/2026-12-11-text-size-keys-design.md`): ⌘+/⌘=, ⌘− and ⌘0 (Ctrl elsewhere) step the text size, with View menu items | (merged) | | | nothing |
| App | runtime markers | merged into `main`, 2026-12-15 (`plans/2026-12-14-runtime-markers.md`; design `specs/2026-12-14-runtime-markers-design.md`): a status dot says the state by its fill (green at work, yellow half filled waiting for the person, red cut across blocked or stopped, hollow idle) and, while a Workspace has two or more usable runtimes, the runtime by its shape (circle, triangle, square, pentagon, six-point star); a held program is worded on a row (`Claude Code (held)`), in the chat header and on an intent's card, and line 1 of a row drops its parts in a fixed order as it narrows; the guide is "A runtime's shape" in `docs/workspaces.md` | (merged) | | | nothing |
| Server | working copies across repositories, plan 1 | merged into `main`, 2026-12-15 (`plans/2026-12-14-working-copies-across-repositories.md`; design `specs/2026-12-14-working-copies-across-repositories-design.md`): a new chat agent gets a working copy of every usable repository of its runtime, an intent's agent one of its own repository, the repositories it names and META, all on one branch; refusals name the repository; Files and Changed files answer per copy; `PROTOCOL` 24 and migration `0024_working_copies.sql` (one-way); the guide is "Working copies of several repositories" in `docs/isolation.md` | (merged) | | | plan 2 (the app's per-copy views and New agent's chooser) |
| App | working copies across repositories, plan 2: the app | merged into `main`, 2026-12-16 (`plans/2026-12-14-working-copies-in-the-app.md`; design `specs/2026-12-14-working-copies-across-repositories-design.md`): Changed files draws a section per working copy, each saying its own trouble; Files marks each copy's folder; New agent makes an agent in one click with the runtime's defaults, its caret opens the chooser; a create that makes a set waits ten minutes per copy and a minute more; an intent's detail and the New intent screen list "Also works in"; Settings says every agent's folder holds a copy of META; the brief names CLAUDE.md, AGENTS.md and GEMINI.md. The schema hash changes, so the app and its daemon go together. |

Branch and worktree names are reserved, not made: make them when the work
starts, from `main` as it is then.

## What may run side by side

- **Now:** B3's second plan (several runtimes in a Workspace, on
  `feat/several-runtimes`). A1, B1, D2, D3 and D4 have merged, and so have
  B3's first plan and E1's first three plans. Each edits the app's shell
  only where its task says.
- **D1 and C1 have merged.** A plugin manifest says `[[commands]]` and
  `from_command`; the limits are in `main` with their own Settings section.
  A branch cut before either rebases onto `main` before its next task.
- **At most three builds at once on one machine**, and only one full check
  at a time (the check script takes its turn by itself). The full check uses
  every core for about six minutes. Designs and plans cost nothing and can
  always run.

## Who touches what

| Area | Folder mode | D1 | C1 | B1 | A1 |
|---|---|---|---|---|---|
| `crates/core` types on the wire | `Repo`, `Agent` | plugin status types | usage on a turn, limits in agent defaults | health, connection info | secret and environment declarations |
| `crates/server/src/store.rs` and migrations | `repos`, `agents` | plugin item values | turn usage | | |
| `crates/server/src/api.rs` routes | `/v1/repos` | `/v1/plugins/...`, catalog | usage and limits routes | listener, TLS | secrets and environment routes |
| `crates/server/src/queue.rs`, `intents.rs` | the held-folder rule | | the limit gates | | |
| `crates/server/src/harness/claude.rs` | the working-folder check | | reading usage and the rate-limit line | | the agent's environment |
| `crates/plugin-protocol`, `crates/plugin-host`, `plugins/` | | all of D1 | | | secret sources (after D1's rename) |
| `crates/client` | repository calls | plugin calls | usage calls | connecting to a remote daemon | |
| `crates/app` Settings pane | "Source repositories" | rename only | its own section, "Limits" | a Workspace switcher, start page | a secrets section |
| `crates/app` elsewhere | intent and agent texts | | status bar, intent card reason | shell, link | |
| `docs/plugins.md` | the feedback API reference | most of it | | | the secrets part |

Two tracks that share a cell will conflict in that file. That is expected and
is settled by the merge order: the later one rebases.

## Numbers that must not collide

Take a number here before you write the file that uses it.

| Thing | In use | Reserved | Rule |
|---|---|---|---|
| Database migrations (`crates/server/migrations`) | `0001` to `0023` on `main`, with no `0016` or `0017` (`0019_sandboxes` is the sandboxes' record, `0020_message_mode`, `0021_message_parts`, `0022_agent_turn_settings`, `0023_prompt_operations`) | none | A migration's number is final once it is on `main`. An unmerged branch renames its file if another branch merged first; a development database made from the unmerged branch is then thrown away. A file that was only added is not noticed by an incremental build: rebuild `crates/server` from clean before the last full check of a merge. |
| `smithagents_core::PROTOCOL` | `23` on `main` (each raise is described in the history beside the constant in `crates/core/src/lib.rs`) | none | It goes up by one, at merge time, in every branch that changes what goes over the wire incompatibly: take `main`'s number plus one. Two branches that each raised the same number merge that line WITHOUT a conflict and leave it one too low (it happened with 6): set it by hand, one more than the higher of the two. |
| Plugin contract version | `3`, since 2026-12-05 (a WebAssembly component of the world `plugin-v3`, which imports `host-v3`; `2` added actions) | none | A plugin declares the version it was written for. |
| Error codes | the nine of folder mode (see its plan) | | A code is never reused with another meaning. Search `status_and_code` before adding one. |

## The order things merge in

1. Folder mode merged first (done). Everything else is based on it.
2. D1 before anything in chain A.
3. Otherwise first ready, first merged. Before its last full check a branch
   rebases onto `main`; the check that counts is the one after the rebase.
4. A branch is merged with a merge commit pinned to the commit that was
   checked, and only when the owner says so.


## Rules every track follows

- One implementer per worktree at a time. Reviewers only read.
- The full check, judged by `cargo test`'s exit status and never by adding up
  pass counts: `cargo test --workspace --no-fail-fast`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo fmt --all --check`, `cargo themegen check`, and no test
  `smithagentsd` left running.
- Only one full check runs on this machine at a time; the check script takes
  its turn by itself. Never wait for another check with `pgrep` on its
  command line: two waiters see each other and wait for ever.
- No test is known to fail by chance: the three that did under load (a
  crash inside `stabby` in the `smithagents-plugin-protocol` tests, wall-clock
  tests in `crates/server/tests/claude_harness.rs`, a race on the environment
  in the plugin host's tests) were fixed at their causes on 2026-11-28. A test
  that fails only sometimes is a defect to report, not to run again until it
  passes. Never load the machine on purpose to make one show.
- Tests never run a real `gh`, `claude`, `mise` or `agent-browser`, never
  capture the screen, never open a native dialog, never launch the app.
- The repository is public: no names, emails, tokens or home paths in
  anything committed.
- In the app home, the desktop app's own files are named `app-…`
  (`app-workspaces.json`, `app-workspaces/<id>/`, `app-layout.json`,
  `app.lock`). The app never reads, writes or renames `workspaces.json` or
  `workspaces/` there: they are an older tool's on the owner's machine, and
  `workspaces/<org>/<workspace>/` is where the architecture design puts a
  daemon host's Workspace settings.
- The limits are owned by each instance of a daemon, and a daemon runs where
  its agents run. An "agent runtime" is that machine or container, never a
  word for a daemon.
- The grouping is a Workspace, never a "Space". A plugin's command-line
  program is a "command" once D1 has merged.
- Nothing is pushed, merged or installed unless the owner asks.
- A part is built only from a design the owner approved and a plan written
  from it.

## Open with the owner

- Answered on 2026-11-28: the names of the owner's own command-line tools,
  which the plugin design uses, may appear in this public repository. Nothing
  else of the owner's may (names of people, emails, tokens, home paths,
  private repository names). Each push is still asked for.
- On 2026-11-28 the owner asked for the whole roadmap to be built and its
  decisions made for them. Every decision made in their place is listed for
  them to verify, at the end of each design ("Calls made for the owner") and
  in the coordinator's own record; among them: folder mode's queue rule stays
  as built, the owner sets the limits of C1, and one Workspace on several
  runtimes is one home runtime and workers.
