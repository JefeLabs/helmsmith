# The agent's own tools, part 1: the rail's agent tools, Files, Changed files and Intent

Owner's requests and answers: decision 305 and its additions in `.superpowers/roadmap/decisions.md` (and 304 for
the tab groups). This is part 1 of five (1 Files, Changed files and Intent; 2 Terminal; 3 Run and Logs; 4 Browser;
5 Context).

## Why

When the owner clicks an agent, the chat shows what the agent said; the owner also wants to see what it did: the
files in its folder, what it changed, and the intent it is working on, without leaving the app or opening a
terminal. The owner's words: "tools that are agetn context aware"; "i want the tools on the right rail to brighten
and its left borders of the tools to match the agent color. Otherwise these tools hould be muted"; "also add a
intent tool whichshows active intent if agent is actively working on a intent".

## What the person sees

```
┌ Agents ─┐┌ Mercury │ Venus                    ⫿┐┌▌Mercury        ↻ ┐┌──┐
│ ▌● Merc ││                                   ││ ▾ src            ││⚙ │ Settings
│ ▌○ Mars ││   Mercury's chat                  ││   ▸ api          ││💬│ Feedback
│         ││                                   ││     login.rs     ││☰ │ Intents
│         ││                                   ││   Cargo.toml     ││──│
│         ││                                   ││                  │▌◎ │ Intent         ← bright, Mercury's colour
│         ││                                   ││                  │▌📁│ Files          ← bright, Mercury's colour
│         ││                                   ││                  │▌± │ Changed files  ← bright, Mercury's colour
│         ││                                   ││                  ││──│
│         ││                                   ││                  ││🔌│ plugins' tools
└─────────┘└───────────────────────────────────┘└──────────────────┘└──┘
```

**The agent's tools on the rail.** A group of their own on the right rail, between the built-in entries (Settings,
Feedback, Intents, and the action runs' Changes and the alerts) and the plugins' tools, each group set off by a
divider. The whole group, top to bottom (the owner's order): `Intent`, `Context`, `Files`, `Changed files`,
`Terminal`, `Run`, `Logs`, `Browser`. Built in parts: `Intent`, `Files` and `Changed files` (part 1), `Terminal`
(part 2), `Run` and `Logs` (part 3), `Browser` (part 4), `Context` (part 5). Terminal, Run's output, Logs and Browser open center tabs;
the others are right-dock panels. Each tool joins the rail when its part is built: no button shows before its tool
works. The group is one ordered list of tools, each with its own rule for when it applies and its hover sentence, so
a later part adds a tool and its rule and nothing else.
- **When each tool is bright** (the owner's list; a tool that does not apply is muted, never hidden, so the icons keep
  their places as the person moves between agents):

  | Tool | Bright when |
  |---|---|
  | Files | always (part 1: not yet for an agent in a container or a sandbox) |
  | Terminal | always (the same note until its part reaches containers) |
  | Context | the agent has context: files, links or artifacts given to it or made in its session |
  | Intent | the agent works on an intent |
  | Changed files | the repository is under source control |
  | Run, Logs, Browser | the repository has a runbook: its definition of how to start its server or servers (part 3 designs it) |
- **The active agent** is the agent of the shown tab in the group of tabs the person last used (decision 304); with
  no tab open, there is none. Clicking an agent in the list opens or shows its chat tab, so it becomes the active
  agent. A click does not open or switch the right dock.
- **Bright:** while there is an active agent, each of its tools that applies to it is drawn at full strength with a
  2 px left border in the agent's colour (the same colour as its row's bar and its tabs' top border).
- **Muted:** with no active agent, or for a tool that does not apply to it, the tool is drawn muted, without the
  border, and does not respond to a click; its hover text says why (the Texts table). The one exception is a muted
  tool whose panel is still shown (the active agent changed under it, or, at a start that shows the tool the last
  run left open, no agent is active yet): it keeps its selected tile, and a click closes the dock, as a bright
  tool's second click does; it never opens anything. Which tools apply:
  - `Files` and `Changed files`: not for an agent in a container, in Docker Sandboxes or in a Strands Box (their work
    is not in a folder the daemon reads; my call: reaching them needs a command run through the engine, a part of
    its own);
  - `Changed files`: also not for an agent on a repository added without source control;
  - `Intent`: only while the agent has an intent: `Agent.intent_id` is set and the app knows that intent, whatever
    the intent's state (a finished intent still lights it, and its panel says it is finished). This is the same rule
    as the agents list's second line, so the row's title and the bright tool always agree.
- **Clicking a bright tool** shows it in the right dock, as the other rail entries do (one at a time); clicking the
  shown one hides the dock, as today.
- **Following the active agent:** a shown agent tool follows the active agent. When the active agent changes to one
  the tool does not apply to, or there is none, the panel stays and says so (the Texts table) until the person
  picks something else; it never switches the dock by itself.
- Each agent tool's panel starts with a header: the agent's colour as a left bar, its name, and for `Files` and
  `Changed files` a refresh button (`↻`).
- The panels are part of the right dock: never split, never taking a center tab (decision 304's additions).

**Intent** shows the active agent's intent, read-only: its state, slug and kind, its title, and its body drawn as
the Intents pane's detail screen draws it (the current behavior, else the seed text, as Markdown that loads nothing
and opens only `http` and `https` links), then a button `Open in Intents` that shows the Intents pane on that
intent's detail screen, where it is changed and acted on. (The detail screen itself belongs to the Intents pane's
own state, its title input, polish state and error line, so it is not drawn twice; the read-only panel reuses its
helpers: `body_text`, `intent_state_label`, `kind_label`, `no_image`, `open_body_link`.)

**Files** shows the agent's folder as a tree:
- One level at a time: a folder's entries are read when it is opened. Folders first, then files, each in name order
  (case-insensitive, then exact).
- Left out: `.git`, and for a repository under source control every path git ignores (so `target/`,
  `node_modules/` and the like). On a repository added without source control nothing is left out but `.git`, and
  no git runs (as today for such a repository).
- Clicking a file opens it in a **file tab** in the center (decision 305's document tab): read-only, monospace, with
  line numbers. No syntax colours in part 1.
- A folder of more than 2,000 entries shows its first 2,000 and the line `Only the first 2,000 entries are shown.`

**Changed files** (a repository under source control only: the repository's record decides, not a `.git` found on
disk) lists the files the agent's branch changes, as a pull request would show them:
- **What counts as changed:** everything between the point the agent's branch left its base (`git merge-base`) and
  its folder as it is now: committed, uncommitted and untracked (not ignored) files. **The base** is the intent's
  base branch when the agent works on an intent that names one, else the repository's default branch; the list's
  first line says which (`Against main`). For an agent made from an existing branch, this shows everything that
  branch brings, its earlier commits included (my call: no migration, and it is what a pull request of that branch
  would show).
- Each file: a mark (`A` added, `M` changed, `D` deleted, `R` renamed, with the old path in its hover text), the path,
  and its lines added and removed (`+12 −3`; a binary file shows `binary`). In path order.
- Clicking a file opens a **diff tab** in the center: the unified diff of that one file, added lines and removed lines
  in the theme's success and danger tints, hunk headers muted.
- More than 1,000 changed files shows the first 1,000 and `Only the first 1,000 changed files are shown.`

**The count** (`Changed files 3`) is on the panel's title only, never on the rail's icon, so the app asks `changes`
only while that panel is shown.

**Keeping it current:** while shown, each list is read again when the agent's turn ends, when the person presses `↻`,
when the active agent changes, and each time the connection to the daemon comes back (a turn may have ended while it
was away). An open file or diff tab is read again on the same four occasions if its agent is the one whose turn
ended. No watching of the folder.

## Where it is read: the daemon of the agent's runtime

The app never reads the folder itself: an agent can run on another machine. Four new routes, all `GET`, all on the
agent's daemon, refused as every agent route is today (404 `agent_not_found` for an unknown agent, 409 `agent_closed` for a
closed one, through `open_agent`) and for a container or
sandbox agent (409 `agent_files_unavailable`):

| Route | Answer |
|---|---|
| `/v1/agents/{id}/files?path=<rel>` | `{ "entries": [{ "name", "kind": "file" \| "folder" \| "link", "size": n? }], "truncated": bool }` for one folder; `path` empty or absent is the root |
| `/v1/agents/{id}/file?path=<rel>` | `{ "text": "…", "truncated": bool }`, or `{ "binary": true, "size": n }` |
| `/v1/agents/{id}/changes` | `{ "git": true, "base": "<branch>", "files": [{ "path", "status": "added" \| "modified" \| "deleted" \| "renamed", "from": "<old path>"?, "added": n?, "removed": n?, "binary": bool }], "truncated": bool }`; on a repository without source control `{ "git": false, "base": null, "files": [], "truncated": false }`, and no git runs |
| `/v1/agents/{id}/diff?path=<rel>` | `{ "text": "<unified diff>", "truncated": bool }` |

Rules every route keeps:
- **Paths:** `<rel>` is relative, `/`-separated, never absolute, never holding `..`, a NUL or a backslash; refused
  with 400 `invalid_path`. The path is resolved, symlinks included, and refused with the same code when it leaves
  the agent's folder. A symlink is listed as `link` and is not followed by `files`; `file` follows it only when it
  stays inside.
- **Bounds:** a file or a diff is read up to 1 MiB, cut at a character boundary, `truncated: true` past it; a file is
  `binary` when its first 8 KiB hold a NUL. A folder answers at most 2,000 entries; changes at most 1,000 files.
- **Secrets:** a file's text and a diff's text are masked by the agent's `Masker` (`crates/server/src/secrets/mask.rs`)
  before they are sent, as a turn's output is, so a value given to the agent never reaches the app through its
  folder. A diff is masked per hunk side as the chat's patches are (`mask_patch`, on `feat/chat-cards`).
  **Where the masker comes from: OPEN, to settle before plan B.** A masker holds the secret values themselves, and
  today nothing of an agent's environment is kept between calls (`agent_env`'s rule). The proposal: the daemon keeps, in memory only, the masker of each agent's latest
  turn, replaced at each turn's start and dropped when the agent closes or the daemon stops. When an agent has none
  (no turn since the daemon started), the first text read resolves the agent's environment once, as a turn's start
  does, and keeps that masker; it fails as a turn's start would, with today's 409 `agent_env_unresolved` or
  `program_held` and their sentences. The other way keeps nothing and resolves the environment on every text read
  (every click and refresh, with whatever its commands and providers cost). A listing (`files`, `changes`) needs no
  masker and never resolves anything, so plan A does not wait on this.
- **Logs:** the daemon's log never holds a path, a file's text or a diff; a refusal is logged as its code. The app's
  log holds counts and codes only.
- **Time:** each route's git and file work answers within git's usual timeout (`with_git_timeout`); past it, 504
  `agent_files_timeout`. Resolving the environment for a masker keeps its own budget, as at a turn's start.
- `PROTOCOL` rises by one in each plan, from main's value when that plan merges (main is 17 today; `feat/chat-cards`
  and `feat/chat-composer` raise it too); an older daemon is refused by the version check, so the app never asks a
  daemon without the routes.

## Texts

| Where | Text |
|---|---|
| Rail entries and panel titles | `Files`, `Changed files` (with the count on the panel's title: `Changed files 3`), `Intent` |
| A muted tool's hover, no active agent | `Open an agent's chat to use its tools.` |
| A muted `Files` or `Changed files`, container or sandbox agent | `Not available yet for an agent in a container or a sandbox.` |
| A muted `Changed files`, no source control | `This repository was added without source control.` |
| A muted `Intent` | `This agent is not working on an intent.` |
| A shown panel whose tool no longer applies | the same sentence as its hover |
| The changed files' base | `Against {branch}` |
| No changes | `No changes yet.` |
| A cut folder | `Only the first 2,000 entries are shown.` |
| A cut changes list | `Only the first 1,000 changed files are shown.` |
| A cut file or diff (top of its tab) | `This file is longer than 1 MiB; only its start is shown.` |
| A binary file's tab | `This file is not text ({size}).` |
| A read that failed | `Could not read the agent's files. Press ↻ to try again.` |
| A file or diff tab whose masker could not be made (plan B) | the daemon's sentence for `agent_env_unresolved` or `program_held`, as a turn shows it |
| The Intent panel's button | `Open in Intents` |
| Refresh button's hover | `Refresh` |

## The tabs this part adds

The file tab and the diff tab are center tabs of the agent, with its colour's top border (decision 305). They need
the center to hold tabs that are not chats, which decision 304's tab-groups work gives. So this part is built in
two plans:
- **Plan A (can start now):** the `files` and `changes` routes, the rail's group of agent tools (bright and muted),
  and the `Files`, `Changed files` and `Intent` panels; a click on a file selects it and opens nothing yet.
- **Plan B (after the tab-groups work and `feat/chat-cards`, which brings `mask_patch`, are merged):** the `file`
  and `diff` routes with their masking, the file tab and the diff tab, and the clicks that open them.

A file tab's title is the file's name (`login.rs`), a diff tab's is the name and ` (diff)`; their hover text is the
path. Opening a file whose tab is open activates that tab.

## Approaches

Where the tools sit: **a group of agent tools on the rail, bright in the agent's colour or muted (chosen by the
owner)**, rather than one `Agent` rail entry with a switch inside (the first proposal) or opening the dock on every
agent click.

How the folder is read:
1. **The agent's daemon reads the folder (chosen).** Works the same for a local or remote runtime, keeps the folder's
   paths off the app, and reuses the daemon's git helpers and masking.
2. The app reads the folder directly: impossible for a remote runtime, and it would bypass masking; rejected.
3. Watching the folder and pushing changes as events: costly on large folders and over remote links, and nothing the
   owner asked for needs it; rejected for part 1.

## Non-goals

Editing files, staging or committing, opening a file in another program, searching file contents, syntax colours,
Run and Logs (part 3: a repository's named commands the daemon starts and stops in the agent's folder, their output
in a center tab, and following a log file in the folder), container and sandbox agents (Strands Box included: its folder is on the host, but git's filters and diff drivers
would need turning off first), Terminal, Context and Browser (parts 2 to 4), a second `Changes` meaning (the rail's
existing `Changes` stays the action runs' and is not renamed; the new tool is `Changed files`).

## Constraints

- No test runs a real `claude`, `agy`, `codex`, `gh`, `mise`, `docker`, `sbx`, `box`, `ssh` or `work`. Tests may run
  git in a temporary repository, as the daemon's git tests do (`GIT_CONFIG_NOSYSTEM=1`, an invented identity).
- No test launches the app or captures the screen; the app's tests draw in test windows.
- No migration: nothing is stored.

## Left to the builder

The panels' types; the rail's icons for the three tools; how the app caches an
opened folder's entries between refreshes; the exact git commands (for example `git status --porcelain=v2 -z`,
`git diff --numstat -z`, `git ls-files --others --exclude-standard`), as long as the answers above hold.
