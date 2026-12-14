# Working copies across repositories: design (project 1 of 4)

Status: written 2026-12-14 against `main` `a336d024`, for the owner's approval. Inputs: the owner's words in the
roadmap ledger (2026-12-13 20:21 to 2026-12-14 00:07), decisions 349, 350, 355 and 358
(`.superpowers/roadmap/decisions.md`), and the designs named where they are used.

Marks: **[owner]** is the owner's decision, as they made it. "(coordinator's call)" is a call the owner has not
made; each one is open to change, and the reply to the coordinator lists them all.

The four projects, in the order the owner accepted on 2026-12-14:
1. working copies across repositories (this design; sessions are folded in);
2. starting a whole stack, through workbrokr;
3. flows (helmsmith's flow spec: several agents on parts of one intent);
4. team mode, with a `teamd` process.

## 1. Intent and the why

The owner, 2026-12-13 (ledger 20:21): "a intent may include one or more repos and should be able to launch entire
stack. so each agent should have a worktree for every repo available to agent". It came from a request that the
Files panel show a Workspace's repositories, and the Files panel should then show all of them.

Work often crosses repositories. A change to `shop-api` needs a matching change to `shop-web`, and the feedback
behind it sits in `shop-meta`. Today an agent has one repository, one worktree and one branch. So such work is
split over several agents that cannot see each other's files.

This reverses a rule of the architecture design (`2026-11-23-smithagents-architecture-design.md`, "Repositories":
"an intent binds to exactly one source repository").

The owner also wants the META repository in every agent's folder: "the easiest way to manage meta repo info that are
persisted". And the layout must leave room for what comes next: a stack started across the repositories (project 2)
and several agents on parts of one intent (project 3).

## 2. Words used here

- **Workspace** and **runtime** as everywhere: a Workspace groups runtimes; a runtime is a daemon on one machine.
- **Repository:** a folder registered on one runtime. "The same repository" on two runtimes is two repositories
  (D15 of `2026-11-30-workspace-runtimes-design.md`).
- **Working copy:** a git worktree of one repository, made for an agent's work, on a branch of its own.
- **Set:** the repositories an agent has working copies of.
- **Unit of work:** an intent, or a session. Each has one folder under `worktrees/` [owner].
- **Session:** the owner's word for work with no intent. One session is made with each agent that has no intent.
  - It is not the agent program's session: `agents.harness_session_id`, which `--resume` continues.
  - It is not the `session_id` of a chat seed (`SeedSource::Chat`, `crates/core/src/intent.rs:77`), which is also the
    program's.
  - So in code the new record is a `WorkSession` (table `work_sessions`, column `agents.work_session_id`), and the
    two never share a name (coordinator's call). The folder keeps the owner's word: `session-<id>`.
- **Primary repository:** the one repository today's fields name (`agents.repo_id`, `intents.repo_id`). It is the
  repository the person chose, and it keeps deciding what it decides today (section 8.8) (coordinator's call).
- **META repository:** the runtime's repository for intents and feedback (section 3).

## 3. What is built today

Each line was read on `main` `a336d024`.

- **Repositories** are each runtime's own.
  - The `repos` table (`crates/server/migrations/0001_init.sql`; source control as JSON since `0005`).
  - The app lists every runtime's repositories with the runtime's name, and choosing a repository chooses the
    runtime (D37 of the Workspace runtimes design).
  - No route removes a repository (`crates/server/src/api/mod.rs:153-156`: add, list, match, hosts, source control).
    A repository can still lose its folder on disk, or its source control (`PATCH`, refused with `repo_in_use`
    while an agent of it is open, `crates/server/src/service/repos.rs:63`).
- **An agent** holds one `repo_id`, one `worktree_path` and one `branch` (`0001_init.sql`;
  `crates/core/src/agent.rs:90-140`). Its turns run in `worktree_path` (`crates/server/src/service/turn.rs:709`).
- **Its worktree folder** is `<home>/worktrees/<repository folder name>-<first 8 hex of RepoId>/<branch with / as ->`
  (`crates/server/src/paths.rs:59-66`, `crates/server/src/git/worktree.rs:412`). Folders made before the id was part
  of the name stay in `<repository folder name>/`: a row holds its own path (`paths.rs:56-58`).
- **Branches:**
  - An intent's agent gets `intent/<slug>` (`crates/server/src/git/branch.rs:4`). When git says that branch or its
    folder is taken, the start tries once more with `-<first 6 hex of the IntentId>` added
    (`crates/server/src/intents/execution.rs:496-510`, `BRANCH_SUFFIX_HEX` at `crates/server/src/intents/mod.rs:124`).
    A container's intent agent asks the rows instead of git (`container_intent_branch`, `execution.rs:758`).
  - An agent with no intent gets `agent/<name-slug>-<first 8 hex of AgentId>`
    (`crates/server/src/service/agents.rs:712`). A Strands Box agent gets the boxed form `agent/<8 hex>/<name>`
    (`:727`).
- **Intents:**
  - `intents.repo_id` with `UNIQUE (repo_id, slug)` (`0002_intents.sql`), and `base_branch` (`0004`).
  - The repository may change until Send (`Patch.repo_id`, `crates/core/src/intent.rs:498-507`), except for an intent
    made from feedback or one with a fixed dependency.
  - A dependency must be in the same repository (`crates/server/src/intents/lifecycle.rs:283`).
  - A queued intent cannot be edited (`lifecycle.rs`, `update`: draft or complete only).
  - A failed start closes its agent and keeps its worktree (`discard_agent`, `execution.rs:657`). The next start
    makes a new worktree, on the suffixed branch.
  - An agent's intent is set only when the agent is made. Nothing gives an open agent an intent later: an intent made
    from a chat starts a new agent at Send.
- **Isolation:**
  - **Folder:** a repository without source control. The agent works in the folder itself, one turn at a time.
  - **Worktree:** as above.
  - **Container:** a clone of the repository's remote in a volume mounted at `/work`
    (`crates/server/src/engine/container.rs:29`), with the empty folder `<home>/containers/<agent id>`.
  - **Sandboxes** (`2026-12-06-agent-sandboxes-design.md`):
    - Strands Box guards the host worktree. Its profile grants the writes of that one repository's git folder
      (lines ~735-745).
    - Docker Sandboxes mounts a folder agent's folder, and refuses a linked worktree, whose `.git` is a file pointing
      outside the mount (lines ~826-832). For a worktree agent it keeps its own clone, with the empty folder
      `<home>/sandboxes/<agent id>`.
  - `Agent::works_on_host` and `Agent::folder_is_readable` (`crates/core/src/agent.rs:187-202`) decide where the work
    is.
- **The polish pass** runs in the intent's repository's own folder (`crates/server/src/polish.rs:214`), held there by
  `--restricted`, with no `--add-dir` (`build_structured_args`, `crates/server/src/harness/claude.rs:353-381`).
  - R7 showed reads outside that folder refused (decision 359).
  - Claude Code's help says `--restricted` "confines the file tools to the working directories (--add-dir
    included)" (`recordings/composer/claude331/V331-help.out`). That was not tried.
- **Files and Changed files** (`2026-12-11-agent-tools-files-and-changes-design.md`):
  - `GET /v1/agents/{id}/files` and `GET /v1/agents/{id}/changes` (`crates/server/src/api/agent_files.rs`) read
    `worktree_path`. Git's ignores and changes are read there (`crates/server/src/agent_files.rs`).
  - The changes' base is the intent's base branch, else the repository's default (`crates/server/src/hosts.rs:445`).
  - The `file` and `diff` routes (that design's plan B) are not built.
  - In the app: `crates/app/src/agent_tools_vm.rs`, `crates/app/src/views/agent_tools/files.rs` and
    `changed_files.rs`.
- **META** is built as feedback's target, not as a store of intents.
  - The settings key `feedback` holds `FeedbackSettings::meta_repo_id` (`crates/core/src/feedback.rs:164-169`).
  - `effective_meta_repo` (`:171-185`) gives the stored repository while it exists with source control, else the
    only repository with source control, else none.
  - There is one per runtime (D17), and a plain folder is never META (`2026-11-27-folder-mode-design.md`).
  - Settings shows "Use for intents and feedback" (`crates/app/src/views/settings/repositories.rs:89`).
  - Intents live in the database, not in META.
- **Closing** an agent keeps its worktree (`close_agent_with`, `crates/server/src/service/agents.rs:449`).
  - Decision 355's removal at close, and its cleanup of folders untouched for 30 days, are not built.
  - workbrokr 0.5.0 (merged 2026-12-13) has `work retire --worktree <path> [--keep-branch] [--json]` (decision 350's
    W1). It refuses uncommitted or untracked work, commits held nowhere else (unless `--keep-branch`), a detached head,
    a locked worktree and the main checkout.
- **Versions:** `PROTOCOL` is 23 (`crates/core/src/lib.rs:80`). Migrations run to `0023`; `0016` is held for B2 and
  `0017` stays unused (decision 191).

## 4. Goals, non-goals, anti-goals

**Goals**
- An agent's folder holds one working copy of each repository of its set, side by side [owner].
- An intent holds one or more repositories, with META always in the set [owner]; it chooses them from its runtime's
  (coordinator's call).
- An agent with no intent gets a working copy of every repository available to it [owner].
- The top folder is the unit of work: `worktrees/intent-<intentId>/worktree/<repo>/` and
  `worktrees/session-<sessionId>/worktree/<repo>/`, with the bare repository name [owner].
- The Files panel's root lists the repositories [owner]. The Changed files panel shows changes per repository.
- Agents made before keep their folders and work as they do.

**Non-goals (later projects or later parts)**
- Starting the stack (project 2), flows and their `node-<nodeId>/` folders (project 3), `teamd` (project 4).
- Sets for container, sandbox and folder agents (section 8.12).
- A polish pass that reads every repository of the set (section 8.6).
- A base branch chosen per repository by a person.
- A pull request per working copy from the app; the agent program opens them itself.
- Adding a repository to an agent after it is made. A repository registered later joins the next agents only
  (coordinator's call).
- Building decision 355's removal at close and its cleanup routine. They are their own plan. Section 8.11 says how
  they must treat a set, and gives them their columns now.
- Storing intents as files in META.

**Anti-goals**
- Never move or rename a folder an agent uses. The program's saved session is tied to its working folder (by
  Claude Code's documentation; not tried here), and a later project's running services will be too.
- Never delete a working copy except through workbrokr's retire. The one exception stays as today: a creation that
  fails takes back what it made itself.
- Never put a person's own folder (a plain repository, or a repository's main checkout) into a set.
- Never let a set cross runtimes.
- Never write anything in a unit's folder but `worktree/` and its copies.

## 5. Constraints

- Migrations are immutable once run: the change is one new migration, numbered the next free at merge.
- Git refuses two worktrees on one branch ("fatal: 'x' is already used by worktree at …"). So two working copies of
  one repository need two branches.
- workbrokr, pritty and storybrokr stay isolated: the daemon calls them and never takes over their features.
- No test runs a real `claude`, `agy`, `codex`, `gh`, `mise`, `work`, `docker`, `box` or `sbx`. Tests may run git in
  temporary repositories, as the daemon's git tests do. No test launches the app or captures the screen.
- The lock order holds: a repository's lock, then the repositories' lock, then the creation lock
  (`crates/server/src/service/agents.rs:187-190`).
- `PROTOCOL` rises by one, from `main`'s value when this merges.
- The repository is public: every example uses `shop-meta` (META), `shop-web` and `shop-api`.

## 6. Approaches

### 6.1 The layout (the owner's pick)

| | Layout | Gives | Costs |
|---|---|---|---|
| **A. Unit folders (chosen [owner])** | `worktrees/intent-<id>/worktree/<repo>/`, `worktrees/session-<id>/worktree/<repo>/` | One folder holds the whole set. `../shop-api` works from inside `shop-web`. The Files root is the set. Several agents of one intent can each get a sibling folder later (`node-<nodeId>/`). | A copy's folder no longer carries its branch. An intent's second start meets its first start's folder (section 8.5). |
| B. Agent folders | `worktrees/agent-<name>-<intent or agent id>/<repo>/` (the owner's earlier form, 2026-12-13 21:14) | The same single folder. | The folder belongs to one agent, so a flow's agents on one intent have no shared top. |
| C. Today's folders, linked | each copy in `worktrees/<repo>-<id8>/<branch>/`, the others given to the program as extra folders | No new layout. | No single folder: no Files root of repositories, no `../shop-api`, and every program needs its own "extra folder" flag. |

The ledger's order, 2026-12-13:
- 20:56: the owner proposed turning the layout over, `worktrees/<agent or intent folder>/<repo name>/`, and the
  coordinator recommended it (one folder for the whole set, the program's working folder reaching every repository,
  `../<repo>` working, and the Files root being the repositories).
- 21:14: the owner gave B.
- 21:24: the owner chose A, because flows will put several agents on different parts of one intent.

### 6.2 Where the agent program runs (coordinator's call: the `worktree/` folder)

| | W1. The `worktree/` folder (chosen) | W2. The primary copy, the others added |
|---|---|---|
| Reaches every copy | yes, as subfolders | Claude Code through `--add-dir`; agy's way not recorded |
| A copy's CLAUDE.md | when its files are read, by Claude Code's documentation (not tried) | only the primary's at start; the others' not by default (documentation, not tried) |
| A copy's own `.claude/` settings | expected to be read from none (not tried) | the primary's only |
| git where the program starts | none: it runs git inside a copy | the primary's |
| The copies' standing | all alike | the primary first |
| Programs | only the working folder changes | each program needs its own flag, and its hold to those folders shown |
| Files root | the copies | the primary's files |
| Container and sandbox mounts (a later part, section 8.12) | a container's `/work/<repo>/`; a sandbox would need every copy's git folder (Strands Box) or a clone of each (Docker Sandboxes refuses a mounted linked worktree) | one clone or mount, as today, plus one per added folder |

W1 is chosen because it treats every copy alike, needs nothing new from any program, and matches the owner's
layout, whose `worktree/` folder holds exactly the copies. Its weak point, instruction files loaded late or not at
all, is met by the brief: it tells the agent to read a repository's instructions before changing it (section 8.6).
A recording settles what each program loads (section 9).

### 6.3 What the working copies belong to (coordinator's call: the unit)

| | S1. The unit: an intent or a session (chosen) | S2. The agent |
|---|---|---|
| Matches the folder | yes: the folder is the unit's [owner] | no: the folder outlives the agent |
| An intent's second start | finds the copies and uses them | must move rows from the closed agent |
| Flows (project 3) | add a node to the key | rows must move between agents |
| Queries | one join through the agent's unit | direct |

## 7. What the owner decided, as they decided it

- 2026-12-13 20:21: "a intent may include one or more repos and should be able to launch entire stack. so each
  agent should have a worktree for every repo available to agent". The Files panel shows all of those repositories.
- 2026-12-13 21:14: the META repository is in every agent's folder, "the easiest way to manage meta repo info that
  are persisted"; team mode will have a `teamd` process.
- 2026-12-13 21:24: the top folder is the unit of work, not the agent: `intent-{intentId}` or `session-{sessionId}`,
  then `worktree/`, then the repositories by their bare names. The reason: flows will put several agents on different
  parts of one intent.
- 2026-12-13 21:53: flows are helmsmith's flow spec. A step's plain next-edges fire at once (parallel fan-out), joins
  wait (`joinStrategy`), and loops can run in parallel (`concurrency`).
- 2026-12-14 00:07: the order of the four projects; write project 1's design.
- Decision 355 (2026-12-13): closing an agent removes its worktree by default, with a box to keep it, through
  `work retire --worktree`. A cleanup removes SmithAgents' own worktrees untouched for N days (30 by default,
  configurable, and it can be turned off).
- Decision 358 (2026-12-14): the cleanup routine is independent of closing an agent, and a worktree kept at close is
  still removed by the routine once it meets the rule.

## 8. The design

### 8.1 The layout on disk

```
<home>/worktrees/
  shop-web-1a2b3c4d/intent-fix-login/     made before this change: stays until removed
  intent-6f1c…-…/                         an intent's unit
    worktree/                             the program's working folder (agents.worktree_path)
      shop-meta/                          META: a worktree on intent/fix-login
      shop-web/                           a worktree on intent/fix-login
      shop-api/                           a worktree on intent/fix-login
  session-0b9e…-…/                        a session's unit
    worktree/
      shop-meta/  shop-web/  shop-api/    each on agent/mercury-3c4d5e6f
```

- A unit's folder is `intent-<IntentId>` or `session-<WorkSessionId>`, the id written as `containers/<agent id>`
  writes it, with hyphens (coordinator's call).
- `worktree/` holds the copies and nothing else the daemon makes. The agent may still leave files of its own there.
- Old and new folders sit side by side in `worktrees/`. A unit folder that is already there and is not the unit's own
  is refused, as a taken folder is today (`GitError::WorktreeExists`).
- git names each copy's entry under the repository's git folder (`.git/worktrees/shop-web`, `shop-web1`, …). That
  name is git's. Code that needs it asks git in the copy (`git rev-parse --git-dir`), never the folder's name.

### 8.2 Which repositories

**An intent's set** [owner: "one or more repos"; META always]:
1. its primary repository (`intents.repo_id`);
2. then the repositories chosen in the intent editor (`more_repo_ids`, section 8.7), from the same runtime's
   repositories with source control, in the order chosen;
3. then the runtime's META repository (`effective_meta_repo`), read at the start, not when the intent is made
   (coordinator's call: a META chosen later still joins);
4. each repository once.

The chosen repositories change until Send, as the primary does. An intent made from feedback may add repositories:
its evidence stays in the primary (coordinator's call).

**A session's set** [owner: "every repo available to agent"]:
1. the primary: the repository chosen at New agent (that choice still chooses the runtime, D37);
2. then every other repository of that runtime that has source control and whose folder is there, in the order they
   were added, META among them (coordinator's call).

**Available to the agent** means registered on the agent's own runtime (coordinator's call). A working copy lives on
one machine, so a repository of another runtime of the Workspace is never in the set, even when it is "the same"
project (D15).

**Every new worktree agent gets a set,** even a set of one copy (a runtime with one repository). It is made in this
layout all the same, so there is one way of doing it (coordinator's call).

**At most 32 copies in a set** (coordinator's call).
- An intent naming more is refused (section 8.9).
- A session on a runtime with more takes the first 32: the primary and META first, then the rest in the order added.
  Its brief says how many were left out.

**When there is no META** (none set, and not exactly one repository with source control), the set has none. Nothing
is refused (coordinator's call).

**When a repository is missing:**
- **An intent's repository is not usable** at the start: its folder is gone, it lost its source control, or it is
  not on this runtime. The start fails before anything is made, with a sentence naming the repository (409
  `repository_unusable`), kept in `last_start_error`. A queued intent waits with that sentence, as an intent whose
  base branch is gone waits today (coordinator's call).
- **META is missing** (its folder is gone): the start goes on without it, and the brief does not name it
  (coordinator's call). META is the runtime's, not the intent's choice.
- **A session's other repository** whose folder is gone is not available, so it is left out (coordinator's call).
- **Turning source control off** is refused with `repo_in_use` while an open agent has a live copy of the
  repository, or an intent that is not resolved names it in `more_repo_ids` (coordinator's call).

### 8.3 The session

- **Its record:** a row in `work_sessions` (an id and when it was made), made with each agent that has no intent
  (coordinator's call: every such agent, folder, container and sandbox ones included, so the rule has no
  exceptions). The agent's row points at it (`agents.work_session_id`).
- **Its relation to the agent:** one session per agent, made with it and never shared, in project 1
  (coordinator's call). The record exists so the folder is keyed by the unit of work, and so a later project can
  hand a session on without moving it.
- **Today an agent is its own session.** Agents made before this change get no session row: their folders keep their
  old names, and nothing reads a session for them (coordinator's call).
- **An agent with no intent never gains one in project 1.** Nothing does that today. An intent made from a chat gets
  its own unit and agent at Send, and the chat's session folder stays as it is.
  - If a later change lets a chat's agent take up an intent, its work stays in its session folder. The intent then
    records that session as where its work is, and nothing is moved (coordinator's call; the anti-goal on moves).

### 8.4 Names

**A copy's folder:**
- The repository folder's last name, as `repo_worktrees_dir` reads it ("repo" when the path has none) [owner: the
  bare repository name].
- When two repositories of one set share that name, compared without case (two such folders are one on a disk that
  ignores case), the one added later (by `created_at`, then by id) gets `-<first 8 hex of its RepoId>`
  (coordinator's call). This is how folder names are kept apart today.
- The name is stored on the copy's row and never changes.

**Branches:**
- **An intent's copies** are on `intent/<slug>`, one name in every repository (coordinator's call).
  - Before anything is made, every repository of the set without a live copy of this intent is asked whether
    `refs/heads/intent/<slug>` exists. A reused copy keeps its own branch (section 8.5).
  - If any has it, every copy gets `intent/<slug>-<first 6 hex of the IntentId>`.
  - If any has that too, the start fails with `BranchExists`, as today's second try does.
  - `UNIQUE (repo_id, slug)` still holds for the primary. Two intents with different primaries may share a slug and
    meet in META; this check keeps them apart.
- **A session's copies** are on the agent's branch, `agent/<name-slug>-<first 8 hex of AgentId>`, in every
  repository (coordinator's call). It holds the agent's id, so it is free everywhere, and people already know it.
- **A copy added later to a unit** (section 8.5) takes the unit's branch name when it is free in that repository,
  else the suffixed one. Each row records its own branch.
- No branch made here contains `--`. `slugify` never makes it (`crates/core/src/intent.rs:386-412`), so a flow's
  `intent/<slug>--<node>` can never be read two ways (section 8.13).

**Base branches:**
- Each copy starts from its repository's own default branch; no base is set per repository (coordinator's call).
- The primary copy starts from the intent's base branch when it has one (Feedback's evidence branch), as today
  (coordinator's call).
- An agent made from a branch (`create_agent_from_branch`) cuts its primary copy from that branch's commit, in the
  untrusted checkout, as today. Its other copies start from their defaults, in the normal checkout
  (coordinator's call).
- Each row's `base` is the branch Changed files counts against: the intent's base branch for the primary when set,
  else the repository's default (the rule of `hosts::base_branch`).

### 8.5 Making a set

**In order:**
1. **Decide and check the whole set before anything is made.** Every repository exists here, has source control and
   has its folder, and passes today's checks of a new agent's repository (one under an open folder agent's folder is
   refused). The branch name is free in all of them but those with a live copy of this unit (section 8.4). The
   primary's base branch exists (`checked_base_branch`).
2. **Choose and hold the agent's name and colour.** They are held as "being made" in the list container and
   sandboxed agents already use (`Making`, `crates/server/src/service/containers.rs:411-431`). So the checkouts run
   outside the creation lock, and other agents can be made meanwhile (coordinator's call).
3. **Make the unit folder and `worktree/`,** then each copy under its own repository's git lock. Copies are made one
   repository at a time, in the set's order, and no two repository locks are ever held at once
   (coordinator's call). The lock order then holds as it is.
4. **Save the rows** (the agent, its session, its copies) in one transaction under the creation lock, and publish
   `agent_created`.

**When a step from 3 on fails:**
- Every copy this creation made is taken back, newest first, as `discard_unsaved` does today
  (`crates/server/src/service/repos.rs:10`): the worktree, then the branch while it holds no commit of its own.
- Then the unit folder, only if it is empty.
- The error names the repository that failed (coordinator's call: a set is made whole or not at all).

**An intent's second start reuses its copies** (coordinator's call).
- Today a failed start keeps its agent's worktree, and the next start makes another one on a suffixed branch. With
  one folder per intent, that next start finds the folder taken.
- So a start that finds live copies of its intent uses them as they are, and makes only the copies of the set that
  are missing.
- A live copy is one whose row has no `removed_at`, whose folder is there, and that git lists as a worktree of its
  repository on the row's branch.
- A row whose folder is gone is marked removed, and the copy is made again. Nothing is deleted.
- A folder that is there but holds something else refuses the start (`WorktreeExists`), as today.
- Copies that were reused are never taken back by a failure.
- The guard of today stays: a start is refused while an open agent is attached to the intent.

**Time.** A set takes longer to make than one worktree. The create must not leave a half-made agent in any list. The
app waits for it as it waits for a container's (section 11).

### 8.6 Where the program runs, and what it is told

- An agent with a set runs in its unit's `worktree/` folder. `agents.worktree_path` is that folder, so the turn's
  code does not change (`turn.rs:709`). Its `repo_id` and `branch` are the primary copy's.
- **What the agent is told** (its system prompt append, kept with its row as today). The wording is the
  coordinator's call, and so are one pull request per changed repository and META changed only when the intent asks:
  - **An intent's agent,** in place of today's worktree text (`crates/server/src/brief.rs:74-77`):
    > You work in a folder that holds one working copy of each repository of this intent. Each is a git worktree on
    > a branch of its own: {list}. {meta} Each repository may have its own instructions (CLAUDE.md, AGENTS.md):
    > read a repository's before you change it. Run git inside a repository's folder. Satisfy every acceptance
    > criterion in the intent you are given. In each repository you change, commit your work on its branch, and
    > open its pull request when you are done; leave the repositories you did not change as they are. Check
    > `git remote` in each: a GitHub remote is not required, and where a repository has none, leave the commits on
    > its branch, skip its pull request, and say so.
  - **`{list}`:** one entry per copy: `shop-web (branch intent/fix-login, from main)`.
  - **`{meta}`:** when the set has META: "shop-meta is this runtime's META repository: it holds intents and
    feedback. Change it only when the intent asks you to." With no META, nothing.
  - **The dependencies' sentence** (`brief.rs:79`) becomes "in each repository that has a remote, fetch it and
    rebase its branch onto the remote's default branch".
  - **An idea package's agent** keeps its own text (`IDEA_SYSTEM_APPEND`), with the list added: its issue folder is
    in the primary.
  - **A session's agent** gets a short append for the first time (coordinator's call): the first sentence, the list,
    `{meta}`, the instructions sentence and the git sentence above. Without it, the agent starts in a folder that is
    not a repository and is not told why.
- **The polish pass is unchanged.** It runs before any copy exists, in the primary's own folder, and reads only
  there (coordinator's call).
  - Its prompt names the set's other repositories, so it does not judge criteria about them impossible.
  - Reading them needs `--add-dir`, and a recording showing `--restricted` still refusing reads outside the given
    folders (section 9, R-M3).
- **A program switch** (`2026-12-11-switching-an-agent-mid-chat-design.md`, approved, not built) keeps the same
  folder, so it works for a set. A switch of isolation, sandbox or runtime is refused for an agent with a set until
  that design covers sets (coordinator's call).

### 8.7 The store

One new migration (sketch; the builder settles the names):

```sql
-- Work with no intent: one row per session, made with its agent.
CREATE TABLE work_sessions (
    id         TEXT PRIMARY KEY NOT NULL,
    created_at TEXT NOT NULL
);
ALTER TABLE agents ADD COLUMN work_session_id TEXT REFERENCES work_sessions(id);

-- An intent's repositories beside its own (intents.repo_id), in the order chosen.
CREATE TABLE intent_repos (
    intent_id TEXT NOT NULL REFERENCES intents(id),
    repo_id   TEXT NOT NULL REFERENCES repos(id),
    ord       INTEGER NOT NULL,
    PRIMARY KEY (intent_id, repo_id)
);

-- Each working copy of a unit of work: an intent's or a session's.
CREATE TABLE working_copies (
    id              TEXT PRIMARY KEY NOT NULL,
    intent_id       TEXT REFERENCES intents(id),
    work_session_id TEXT REFERENCES work_sessions(id),
    repo_id         TEXT NOT NULL REFERENCES repos(id),
    name            TEXT NOT NULL,   -- its folder's name in worktree/
    path            TEXT NOT NULL,   -- as made
    branch          TEXT NOT NULL,
    base            TEXT NOT NULL,   -- the branch Changed files counts against
    created_at      TEXT NOT NULL,
    last_used_at    TEXT NOT NULL,   -- the end of the last turn run in its unit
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

- `last_used_at`, `kept_json` and `removed_at` are for decision 355's removal and cleanup. They are here so that plan
  needs no migration of its own (coordinator's call). Project 1 writes `last_used_at` at each turn's end, for every
  copy of the agent's unit, and `removed_at` only for a copy found gone (section 8.5).
- **Agents made before this change** keep their rows as they are. They get no session and no `working_copies` rows,
  and their folders are never moved. Closed or open, they work as today until they are closed and their folders
  removed.
- **Agents that get no set** (folder, container and sandbox agents, section 8.12) are made as today, in today's
  folders, with a session when they have no intent.

### 8.8 Every reader of an agent's one repository, folder or branch

| Reader on `main` | Reads today | For an agent with a set |
|---|---|---|
| A turn's working folder (`service/turn.rs:709`) | `worktree_path` | the `worktree/` folder; no code change |
| Files (`agent_files.rs`, `list_folder_of`) | `worktree_path`; git's ignores there | the root lists the folder's entries and runs no git; below it, the path's first part names a copy, and git runs in that copy |
| Changed files (`api/agent_files.rs`, `agent_changes`) | `repo_id`, `worktree_path`, the intent's base | one listing per copy, against its row's `base` |
| Record links (`record_links.rs:186-195`) | `worktree_path`, `repo_id`, `branch` | a match on any copy's folder, or on any copy's repository and branch |
| The pull request route (`/v1/agents/{id}/pull-request`, hosts through plugins) | `repo_id`, `branch` | the primary copy only (coordinator's call) |
| Deliver | container agents only | unchanged: no container has a set |
| Taking back an unsaved agent (`service/repos.rs:10`) | `worktree_path`, `branch` | each copy the creation made (section 8.5) |
| `repo_in_use` (`service/repos.rs:63`) | open agents whose `repo_id` is it | also open agents with a live copy, and intents naming it (section 8.2) |
| Folder claims (`repo_coord.rs`) | folder agents | unchanged: a plain repository is never in a set |
| The limits' disk floor (`intents/mod.rs:55-63`) | the intent's repository's disk | every repository of the set; one under the floor holds the intent (coordinator's call) |
| Prompt-based operations (decision 333) | the records' one repository | it is the primary; the rest of the set as for any intent or session |
| Dependencies (`intents/lifecycle.rs:283`) | the same repository | the same primary repository, as today (coordinator's call) |
| The intent's brief (`brief.rs:74-81`) | "this worktree" | section 8.6 |
| The polish pass (`polish.rs:214`) | the repository's own folder | unchanged |
| The app's link basis (`record_actions_vm.rs:571`) | `worktree_path`, as an identity | unchanged |

### 8.9 The wire

The names and codes of this section, and the texts of section 8.10, are the coordinator's call.

- **`Agent`** gains:
  - `work_session_id`: null for an intent's agent and for agents made before this change;
  - `working_copies`: `[{ "repo_id", "name", "branch", "base" }]`, in the set's order, live copies only. An agent
    with no rows (made before, or a folder, container or sandbox agent) answers one entry built from its row: its
    repository's folder name, its branch, and the base Changed files uses, null for a plain folder
    (coordinator's call). So the app reads every agent the same way.
  - No copy's path goes on the wire: the app never reads a folder (coordinator's call).
- **`Intent`** gains `more_repo_ids` (the chosen repositories beside its own, in order). It is also accepted by
  `CreateIntentRequest` and `Patch`: present replaces the list whole, absent keeps it.
- **`GET /v1/agents/{id}/changes`** answers `{ "copies": [ { "name", "repo_id", "git", "base", "files",
  "truncated", "state" } ] }`:
  - each copy's `files` is bounded at 1,000, with paths relative to that copy;
  - `state` is `read`, `timed_out` (its git ran past its time; the others are still answered) or `gone` (its folder
    is not there) (coordinator's call).
- **`GET /v1/agents/{id}/files`** keeps its shape. Only what the root holds changes (section 8.8).
  - The later `file` and `diff` routes take paths relative to the agent's folder, so `shop-web/src/login.rs` names a
    file of the `shop-web` copy.
- **New refusals:**
  - 400 `invalid_repositories`: a repository not on this runtime, one with no source control, the primary or one
    named twice, or more than 30 named (with the primary and META, 32);
  - 409 `repository_unusable`, with the daemon's sentence, on Send or a start (section 8.2).
- **Version:** `PROTOCOL` rises by one. An older app is refused by the version check, as today, so no app reads the
  old shape of `changes` from a new daemon.

### 8.10 The app

- **New agent:** the flow does not change. The person picks the repository, and so the runtime (D37).
  - The picker says once, under its list: `New agents get a working copy of every repository with source control on
    this runtime.` It says so only while the runtime's new agents get a set: worktree, no sandbox
    (coordinator's call).
- **The intent editor:**
  - Under `Repository`, a list `Also works in` shows the intent's runtime's other repositories with source control,
    each with a box.
  - META's row is ticked and cannot be changed: `shop-meta (META, always included)`.
  - It changes until Send, as `Repository` does.
- **Files:** no change but one. A root folder that names one of the agent's `working_copies` is drawn with a
  repository icon (coordinator's call).
- **Changed files:**
  - One section per copy, in the set's order. Its heading is `shop-web · Against main`; its files follow, then its
    own cut line.
  - A copy with no changes shows `No changes yet.` under its heading.
  - The panel title's count is the sum of all the copies' changes.
  - The panel reads again on the same four occasions as today.
- **Settings, Source repositories:** META's row adds `Every agent's folder holds a working copy of it.`
- **The close question** of an agent with a set says `Its working copies stay on disk.`, until decision 355's
  removal lands (section 8.11).

| Where | Text |
|---|---|
| Intent editor, the list's label | `Also works in` |
| Its META row | `{name} (META, always included)` |
| New agent picker, under the list | `New agents get a working copy of every repository with source control on this runtime.` |
| Changed files, a copy's heading | `{name} · Against {base}` |
| A copy read past its time | `Took too long to read. Press ↻ to try again.` |
| A copy whose folder is gone | `This working copy is no longer on disk.` |
| A start refused (daemon) | `{name} cannot be used for this intent: its folder is gone.` (or `it has no source control`, `it is not on this runtime`) |
| Settings, META's row | `Every agent's folder holds a working copy of it.` |
| Close question, an agent with a set | `Its chat tab closes and it leaves the list. Its working copies stay on disk.` |

The guides change with it: `docs/isolation.md` (a worktree is now a folder per unit holding a copy of each
repository) and `docs/workspaces.md` (what the remote home holds).

### 8.11 Closing and cleanup of a set (decisions 355 and 358)

Project 1 does not change what closing does: every copy stays, as a worktree stays today. The plan that builds
decision 355 must treat a set this way.

**At close, with removal asked** (the default; one box keeps the whole set: `Keep its working copies`)
(coordinator's call: one box, not one per copy):
- The daemon runs `work retire --worktree <copy> --keep-branch --json` once per live copy of the agent's unit, in
  that copy's repository, after the row is closed, in a task of its own. `--keep-branch` is decision 350's (2).
- **Each copy is judged on its own** (coordinator's call):
  - a copy workbrokr retires is removed, and its row gets `removed_at`;
  - a copy workbrokr refuses stays as it is: its row gets `kept_json` (the code and workbrokr's sentence), and it is
    reported;
  - a run that fails (workbrokr missing, a time-out) keeps the copy and reports why.
- **The rest of the folder:**
  - the copies that pass are removed even when another is kept, so the disk is freed where it safely can be;
  - `worktree/` and the unit folder are then removed only if they are empty, never with a recursive delete;
  - a file the agent left beside the copies keeps those two folders, and the report says files outside any
    repository were kept.
- **One notice per close:** `Removed 2 of 3 working copies of Mercury. Kept shop-api: {workbrokr's sentence}`.
- **The daemon's own closes** (a failed start's agent) pass no removal. So the next start reuses those copies
  (section 8.5).
- **A copy that another open agent uses is never removed.** No two agents share a copy in project 1; this holds for
  project 3's agents too.

**The cleanup routine** (independent of closing, decision 358):
- **It judges a unit as a whole** (coordinator's call). A unit is untouched when no turn ran in it and no copy changed
  for N days. An agent works across all its copies, so a change in one keeps them all.
- **A unit with an open agent is never swept** (coordinator's call: decision 355's "an agent is running in").
- **A unit kept at close is swept** once it meets the rule (decision 358).
- **Each copy is retired as at close,** with the same refusals. A refused copy stays, its `kept_json` is updated, and
  the next run tries it again.
- **Folders made before this change** are swept one by one, each by its agent's row, as their own units.
- **Only what SmithAgents made** is touched: copies with rows, and old folders named by agent rows. Never another
  worktree of a repository (decision 355).

### 8.12 Plain repositories, containers, sandboxes and remote runtimes

- **Plain (non-git) repositories** are never in a set (coordinator's call).
  - Their agents work in the person's own folder, one turn at a time (`2026-11-27-folder-mode-design.md`).
  - Putting such a folder in every set would let every agent change it in place, and hold it from every other agent.
  - An agent or intent whose primary is plain stays a folder agent, as today, with no set and no META.
  - A session leaves plain repositories out, and an intent cannot choose one.
- **Container agents keep one repository** in project 1 (coordinator's call; question 1).
  - A container clones one remote into `/work` with a token for that host, and delivers one branch.
  - A set would need a clone per repository (each with its credential), a push per branch, and a new brief.
  - The layout leaves room for `/work/<repo>/` later.
- **Sandboxed agents keep one repository** in project 1 (coordinator's call; question 1).
  - Strands Box's profile grants one repository's git folder.
  - Docker Sandboxes refuses a mounted linked worktree, and keeps its own clone of one repository.
  - Each needs its own runs before it holds a set.
- **An intent whose agent gets no set** (the runtime's default isolation is a container or a sandbox, or the primary
  is plain) starts with its primary alone, as today. Its brief names the repositories left out, so the agent can say
  what they would need; nothing is refused (coordinator's call; question 1).
- **Remote runtimes:** each daemon makes its sets from its own repositories, under its own home, with its own git
  and, later, its own workbrokr (6d of `.superpowers/roadmap/workbrokr/agent-efforts-design-draft.md`, which
  decision 350 follows). Files and Changed files are read by that daemon, as today. Nothing crosses machines.

### 8.13 Room left for projects 2, 3 and 4

These are the only constraints this design puts on them.

- **Project 2, a stack started through workbrokr:**
  - every copy's path is decided by the daemon by this layout and stored on its row;
  - workbrokr's new slot for a working copy at a path the daemon hands it can make a copy instead of
    `git worktree add`, because nothing here depends on who made the worktree, only on git listing it at that path on
    that branch;
  - a stack's own files, if any, go beside `worktree/` under a name project 2 picks; project 1 puts nothing there.
- **Project 3, flows:**
  - `intent-<id>/` may hold `node-<nodeId>/` folders beside `worktree/`;
  - no code walks a unit folder to find copies (the rows say where they are), and no code deletes a unit folder
    recursively;
  - a node's copies need branches of their own; `intent/<slug>--<node>` cannot clash with this design's names (no
    `--` here), and is never `intent/<slug>/<node>`, which git refuses beside a branch `intent/<slug>`;
  - `working_copies` gains a node by its own migration, and its unique index widens then.
- **Project 4, `teamd`:**
  - units and copies are keyed by random ids, never by a local counter or a name, so units made on several runtimes
    never clash;
  - a set holds repository ids of one runtime; naming "the same repository" across runtimes is left to repository
    identity (A3's host and name), which `teamd` can map;
  - META stays per runtime (D17) until team mode says otherwise.

## 9. Recordings owed

Made by the coordinator under decision 141's rules (its own configuration folder, `env -i`, scratch repositories),
never by a test.
- **R-M1, Claude Code in a `worktree/` folder** holding two copies, each with its own `CLAUDE.md` and
  `.claude/settings.json`. Which `CLAUDE.md` loads at start, which on a read, and whether either settings file is
  read. It decides the guide's sentence, not the build: the brief already tells the agent to read the instructions.
- **R-M2, agy the same,** with `AGENTS.md` and its own instruction files. Nothing in `recordings/agy/` says what agy
  reads.
- **R-M3, before the polish pass reads a whole set:** a structured run with `--add-dir` for a second folder. Reads
  inside both are allowed, and a read of a third folder is refused, as R7-outside showed for one folder.

## 10. Questions only the owner can answer

Most important first; each has the coordinator's recommendation.

1. **Container and sandboxed agents keep one repository, with no META, until a later part.** Each needs its own runs
   (a clone per repository with its credential; Strands Box's grants; Docker Sandboxes' clone). An intent with
   several repositories on a runtime whose default is a container or a sandbox then starts with its primary alone,
   and its brief names the rest. *Recommended: yes; the other way is to refuse such a start with a sentence.*
2. **A session's set is every repository with source control on the runtime,** for every chat agent. Disk and the
   time to make an agent grow with that number (at most 32). *Recommended: yes, as said; a per-repository switch
   "give new chat agents a copy" only if making agents becomes slow.*
3. **META's copy is on the unit's branch, like the others.** So META information an agent writes reaches META's
   default branch through a pull request, as code does. Nothing merges it automatically. *Recommended: yes; an
   automatic merge of META's branch is a later choice.*
4. **The program runs in the `worktree/` folder** (section 6.2), not in one repository with the others added.
   *Recommended: `worktree/`.*
5. **Plain repositories are never in a set.** *Recommended: yes.*

## 11. Left to the builder

- Type and module names (`WorkingCopy`, `WorkSessionId` beside the other ids), and the migration's number and exact
  SQL.
- How a set's creation is waited for: a longer wait in the app, as for a container
  (`CONTAINER_CLONE_TIMEOUT`, `crates/core/src/agent.rs`), or an answer at once with the agent made in a task of its
  own, as a sandboxed agent is. Either way no list ever shows a half-made agent.
- How many copies' changes are read at once, within each copy's own git time.
- The exact git commands, as long as the answers above hold.
- How "no copy changed" is measured for the cleanup (its plan's call). A copy with uncommitted work is never removed
  whatever the measure says: retire refuses it.
- The repository icon, and where the picker's sentence sits.
- The tests: a set made, refused part-way and taken back; the second start reusing copies; the branch-name check
  across repositories; the name clash; Files at the root and below; Changed files per copy with one timed out and one
  gone; `repo_in_use` through a copy; agents made before the change answering one copy. Each test runs git in
  temporary repositories only.
