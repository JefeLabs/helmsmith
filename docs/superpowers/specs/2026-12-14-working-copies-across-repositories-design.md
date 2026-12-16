# Working copies across repositories: design (project 1 of 4)

Status: written 2026-12-14 against `main` `a336d024`, for the owner's approval. Inputs: the owner's words in the
roadmap ledger (2026-12-13 20:21 to 2026-12-14 00:07), decisions 349, 350, 355, 358, 360, 362, 363, 364 and 366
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
    while an agent of it is open, `crates/server/src/repo_coord.rs` ~218-219).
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
  - A dependency must be in the same repository (`crates/server/src/intents/lifecycle.rs` ~147-148 and ~469).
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
- A container agent gets the same whole set, META included [owner, decision 362], by mounting the working copies
  [owner, decision 363].
- The top folder is the unit of work: `worktrees/intent-<intentId>/worktree/<repo>/` and
  `worktrees/session-<sessionId>/worktree/<repo>/`, with the bare repository name [owner].
- The Files panel's root lists the repositories [owner]. The Changed files panel shows changes per repository.
- Agents made before keep their folders and work as they do.

**Non-goals (later projects or later parts)**
- Starting the stack (project 2), flows and their `node-<nodeId>/` folders (project 3), `teamd` (project 4).
- Sets for folder agents (section 8.12).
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
| Containers and sandboxes (section 8.12) | a container mounts `worktree/` at `/work`, so each copy is `/work/<repo>/`; Strands Box's project is `worktree/`; each copy's git folder is granted narrowly; Docker Sandboxes clones the primary and the others from read-only mounts, and runs in the primary's clone | one mount or project for the primary, plus one per added folder |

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
  name is git's. It is read once, when the copy is made and before any agent has worked in it, and kept on its row,
  never read again from the copy, whose `.git` file the agent can rewrite (section 8.12). An adopted copy's
  (section 8.5) is found from the repository's side: the entry whose `gitdir` names that path (coordinator's call).

### 8.2 Which repositories

**An intent's set** [owner: "one or more repos"; META always]:
1. its primary repository (`intents.repo_id`);
2. then the repositories chosen in the intent editor (`more_repo_ids`, section 8.7), from the same runtime's
   repositories with source control, in the order chosen;
3. then the runtime's META repository (`effective_meta_repo`), read at the start, not when the intent is made
   (coordinator's call: a META chosen later still joins);
4. each repository once.

The chosen repositories may be edited whenever the intent may be, between starts too, unlike the primary, which is
fixed at Send: such an edit is not refused. A start then makes the copies the set lacks and removes none
(section 8.5) (coordinator's call). An intent made from feedback may add repositories: its evidence stays in the
primary (coordinator's call).

**A session's set** [owner: "every repo available to agent"]:
1. the primary: the repository New agent makes the agent in. New agent is one click with the runtime's defaults
   [owner, decision 375: "as simple as one click create agent using defaults"], on the runtime shown in the
   Runtime selector: the shown runtime decides and the repository follows from it, so here choosing the
   repository no longer chooses the runtime as D37 has it (coordinator's call). The repository is the one last
   chosen in New agent's menu on that runtime, else the runtime's oldest repository with source control, else its
   oldest repository, which the runtime's default isolation places as usual (coordinator's call, decision 375);
   the menu still chooses another;
2. then every other repository of that runtime that has source control and whose folder is there, in the order they
   were added, META among them (coordinator's call).

**Available to the agent** means registered on the agent's own runtime (coordinator's call). A working copy lives on
one machine, so a repository of another runtime of the Workspace is never in the set, even when it is "the same"
project (D15).

**Every new worktree agent gets a set,** even a set of one copy (a runtime with one repository). It is made in this
layout all the same, so there is one way of doing it (coordinator's call). So does every new container agent
[owner, decision 362] and every new Docker Sandboxes worktree agent [owner, 2026-12-14], and every new Strands Box
agent (section 8.12) (coordinator's call).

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
- **A session's other repository** that cannot join the set is left out, and the brief does not name it: its folder
  is gone, an open sandboxed folder agent holds its git folders or it cannot be checked against one, or its default
  branch names no commit (coordinator's call). The session's own repository is never left out: its trouble refuses the agent.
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
  - **The unit's branch name is fixed at its first start** and stored on the intent's row (a new column, section
    8.7). Every later copy takes the stored name, and a later change of the slug renames nothing
    (coordinator's call).
  - At the first start, before anything is made, every repository of the set is asked whether
    `refs/heads/intent/<slug>` exists. If any has it, the stored name is `intent/<slug>-<first 6 hex of the
    IntentId>`, for every copy.
  - The same check also reads the agents' rows, each one's `repo_id` and `branch`, as `container_intent_branch`'s
    held list does (`execution.rs` ~481-491). That list reads closed agents too (`list_agents(true)`), since a closed
    container agent's delivered branch is still on the remote. A name a container agent of one of the set's
    repositories holds counts as taken, so a set never picks a branch that agent pushes to that repository's remote.
    Required, with a test (coordinator's call).
  - If any has that too, the start fails with `BranchExists`, as today's second try does.
  - `UNIQUE (repo_id, slug)` still holds for the primary. Two intents with different primaries may share a slug and
    meet in META; this check keeps them apart.
- **A session's copies** are on the agent's branch, `agent/<name-slug>-<first 8 hex of AgentId>`, in every
  repository (coordinator's call). It holds the agent's id, so it is free everywhere, and people already know it.
- **A set a container or Strands Box agent works in** needs a branch in a folder of its own. Its git grant names the
  branch's ref folder, never a ref file, so a shared folder would let it move other branches (R-B1; `grant_folder`,
  `crates/server/src/sandbox/strands_box/grant.rs:32`) (coordinator's call):
  - an intent's unit is on `intent/<first 8 hex of the IntentId>/<slug>`, keyed on the unit and not the agent
    (`boxed_branch` keys on the agent, `agents.rs:727`), because the copies outlive the agent;
  - a session's is the agent's boxed branch, `agent/<8 hex>/<name>`;
  - the first start stores this form when its agent is a container or Strands Box one. A later start of such an agent
    on a unit whose stored name has no folder of its own is refused: `This intent's working copies are on
    {branch}, a branch a container or sandboxed agent cannot be limited to. Start it as a worktree agent, or make a
    new intent.`
- **A copy added later to a unit** (section 8.5) takes the stored name. Each row records its own branch.
  - When a removed copy of this unit left that branch in the repository (a copy found gone, or retired with
    `--keep-branch`), the copy is made again on it, as it is (coordinator's call).
  - When the repository holds that branch for anything else (a worktree at the copy's place is adopted instead,
    section 8.5), the start fails with `BranchExists` and a sentence naming the repository and the branch
    (coordinator's call).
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
   has its folder, and passes today's checks of a new agent's repository. Of those, the one about folder agents
   refuses only a repository under the folder of an open sandboxed folder agent (`refuse_repo_under_folder_agents`
   and `open_sandboxed_folder_agents`, `crates/server/src/repo_coord.rs` ~782-834); no new refusal is added for
   folder agents without a sandbox (coordinator's call). A session leaves such a repository, other than its own, out
   of the set when the set is decided (section 8.2), and only one held by an agent opened after that refuses the set
   (coordinator's call). The branch name is decided at the first start, or read
   from the intent's row at a later one (section 8.4). The primary's base branch exists (`checked_base_branch`).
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
- So a start that finds live copies of its intent uses them as they are, and makes only the copies of the current
  set that are missing. It never removes one (coordinator's call).
- A live copy is one whose row has no `removed_at` and whose folder is there. A row with no path (a copy inside a
  Docker Sandboxes sandbox, section 8.12) is live until its sandbox is removed (coordinator's call).
- At each copy's place, `<unit>/worktree/<name>`, a start meets one of four things (coordinator's call):
  - **A row whose folder is there:** used as it is, whatever its HEAD (detached, or on another branch). An agent may
    switch branches itself, and the daemon never moves a checkout it did not just make.
  - **A row whose folder is gone:** marked removed, and the copy is made again (section 8.4). Nothing is deleted.
  - **A worktree with no row:** adopted, and given its row, when git lists it as a worktree of that repository, at
    exactly that path, on the unit's branch. This covers a start cut short by a quit, and a take-back whose remove
    failed.
  - **Anything else:** a folder that is not a worktree of that repository, or a worktree of it on another branch with
    no row. The start is refused with `GitError::WorktreeExists` and a sentence that names the repository and the
    folder (by its place under the daemon's home, so no full path goes on the wire, section 8.9) and says to move
    or delete that folder and start again (section 8.10).
  - No other folder name is ever tried: a copy's folder stays `<unit>/worktree/<name>` (section 8.4). Tests pin each
    case.
- **A copy left outside the set** by a later change of the set (an edited intent, another META) stays part of its
  unit while it exists (coordinator's call). It is listed in `working_copies`, named in the brief, shown in Changed
  files, counted by `repo_in_use`, touched by `last_used_at`, and judged by the cleanup with the rest of its unit.
- Copies that were reused or adopted are never taken back by a failure.
- The guard of today stays: a start is refused while an open agent is attached to the intent.

**Time.** A set takes longer to make than one worktree. The create must not leave a half-made agent in any list. The
app waits for it by the set's size (coordinator's call, decision 383): `copies` × 600 s (each copy's checkout) and a
minute more, at least the command time-out, and at most the client's 30 minutes unless the command time-out is
longer. `copies` counts the runtime's repositories with source control, from 1 to 32. Before the runtime's defaults
load, a create that nothing chosen rules out of a set (a container, a folder or a sandbox) waits the same way, since
the daemon may make one; nothing says a set is being made until the defaults are known. While New agent's create
makes working copies of two or more repositories, it says so (section 8.10).

### 8.6 Where the program runs, and what it is told

- An agent with a set runs in its unit's `worktree/` folder. `agents.worktree_path` is that folder, so the turn's
  code does not change (`turn.rs:709`). Its `repo_id` and `branch` are the primary copy's.
- **What the agent is told** (its system prompt append, kept with its row as today). The wording is the
  coordinator's call, and so are one pull request per changed repository and META changed only when the intent asks:
  - **An intent's agent,** in place of today's worktree text (`crates/server/src/brief.rs:74-77`):
    > You work in a folder that holds one working copy of each repository of this intent. Each is a git worktree on
    > a branch of its own: {list}. {meta_sentence} Each repository may have its own instructions (CLAUDE.md, AGENTS.md,
    > GEMINI.md): read a repository's before you change it. Run git inside a repository's folder. Satisfy every
    > acceptance criterion in the intent you are given. In each repository you change, commit your work on its branch,
    > and open its pull request when you are done; leave the repositories you did not change as they are. Check
    > `git remote` in each: a GitHub remote is not required, and where a repository has none, leave the commits on
    > its branch, skip its pull request, and say so.
  - **`{list}`:** one entry per live copy of the unit (section 8.5): `shop-web (branch intent/fix-login, from main)`.
  - **`{meta_sentence}`:** when META is in the set and is not the primary: "`{meta}` is this runtime's META
    repository: it holds intents and feedback. Change it only when the intent asks you to.", with `{meta}` its
    folder's name (`shop-meta`). When META is the primary or the only repository, or the set has none: nothing, so
    the brief does not hold the agent back from its own repository (coordinator's call).
  - **The dependencies' sentence** (`brief.rs:79`) becomes "in each repository that has a remote, fetch it and
    rebase its branch onto the remote's default branch".
  - **An idea package's agent** keeps its own text (`IDEA_SYSTEM_APPEND`), with the list added: its issue folder is
    in the primary.
  - **A container agent's** brief names each copy as `/work/<repo>`, and keeps the container's own sentence on
    delivery in place of the pull-request sentences: it commits, and the person's Deliver pushes (coordinator's call).
  - **A session's agent** gets a short append for the first time (coordinator's call): the first sentence, the list,
    `{meta_sentence}` (ending "only when the person asks you to"), the instructions sentence and the git sentence
    above. Without it, the agent starts in a folder that is not a repository and is not told why.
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
-- The unit's branch name, fixed at the intent's first start (section 8.4); the column's name is the builder's.
ALTER TABLE intents ADD COLUMN work_branch TEXT;

-- Each working copy of a unit of work: an intent's or a session's.
CREATE TABLE working_copies (
    id              TEXT PRIMARY KEY NOT NULL,
    intent_id       TEXT REFERENCES intents(id),
    work_session_id TEXT REFERENCES work_sessions(id),
    repo_id         TEXT NOT NULL REFERENCES repos(id),
    name            TEXT NOT NULL,   -- its folder's name in worktree/
    path            TEXT,            -- as made; null for a copy inside a Docker Sandboxes sandbox
    branch          TEXT NOT NULL,
    base            TEXT NOT NULL,   -- the branch Changed files counts against
    created_at      TEXT NOT NULL,
    last_used_at    TEXT NOT NULL,   -- the end of the last turn run in its unit
    git_entry       TEXT,            -- its entry in the repository's git folder, read when made; null as path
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
  live copy of the agent's unit (those left outside the set too), and `removed_at` only for a copy found gone
  (section 8.5).
- **Agents made before this change** keep their rows as they are. They get no session and no `working_copies` rows,
  and their folders are never moved. Closed or open, they work as today until they are closed and their folders
  removed.
- **Agents that get no set** (folder agents, section 8.12) are made as today, in today's folders, with a session
  when they have no intent.

### 8.8 Every reader of an agent's one repository, folder or branch

| Reader on `main` | Reads today | For an agent with a set |
|---|---|---|
| A turn's working folder (`service/turn.rs:709`) | `worktree_path` | the `worktree/` folder; no code change |
| Files (`agent_files.rs`, `list_folder_of`) | `worktree_path`; git's ignores there | the root lists the folder's entries and runs no git; below it, the path's first part names a copy, and git runs in that copy. A container or sandboxed agent's stays 409 `agent_files_unavailable` (`folder_is_readable`, section 8.12) (coordinator's call) |
| Changed files (`api/agent_files.rs`, `agent_changes`) | `repo_id`, `worktree_path`, the intent's base | one listing per copy, against its row's `base` |
| Record links (`record_links.rs:186-195`) | `worktree_path`, `repo_id`, `branch` | a match on any copy's folder, or on any copy's repository and branch. A container agent with a set works on this computer (`works_on_host` true for it; one made before stays false) (coordinator's call) |
| The pull request route (`/v1/agents/{id}/pull-request`, hosts through plugins) | `repo_id`, `branch` | the primary copy only (coordinator's call) |
| Deliver (`service/containers.rs:1046`) | container agents only: one clone in `/work` | a container agent with a set: one push per copy whose branch has commits past its base (section 8.12) |
| The other container forks (`is_container`): the turn's place (`service/containers.rs` ~916), its program (`turn.rs` ~159, ~1052), the start's place and brief (`execution.rs` ~386, ~405, ~480), close's question (`agents.rs` ~456-458), the pull request's delivered check (`hosts.rs:486`), the engine's sweeps (`engine/service.rs:261`, `:596`, `:625`) | `isolation` alone | the agent's container form too: a `mounts` agent has no work volume, clone or setup one-shot, its turn mounts the set, and the sweeps keep its home volume as today (coordinator's call) |
| Taking back an unsaved agent (`service/repos.rs:10`) | `worktree_path`, `branch` | each copy the creation made (section 8.5) |
| `repo_in_use` (`repo_coord.rs` ~218-219) | open agents whose `repo_id` is it | also open agents with a live copy, and intents naming it (section 8.2) |
| Folder claims (`repo_coord.rs`) | folder agents | unchanged: a plain repository is never in a set |
| The limits' disk floor (`intents/execution.rs` ~119-123) | the intent's repository's disk | every repository of the set; one under the floor holds the intent (coordinator's call) |
| Prompt-based operations (decision 333) | the records' one repository | it is the primary; the rest of the set as for any intent or session |
| A container intent's branch choice (`intents/execution.rs` ~481-491) | the rows' `repo_id` and `branch` | also every live copy's repository and branch in `working_copies`, so no container intent of a repository takes a name a set's copy of it holds; else both push one branch to its remote. A required change, with a test (coordinator's call). Only container agents made before this change choose this way; a new one's branches are this computer's (section 8.4) |
| A Docker Sandboxes agent's one repository: the start's place (`Place::SandboxCopy`, `execution.rs` ~402; its brief, `brief.rs` ~337-367), the create (`docker_sandboxes/create.rs`), the bring-back (`docker_sandboxes/back.rs:427`) and its file (`state.rs`), the close's undelivered check (`service/sandboxes.rs` ~952) | the agent's `repo_id`, `branch` and the adapter's file | every repository of the set: the extra workspaces, a clone and a bring-back each, and the brief's list (section 8.12) (coordinator's call) |
| A unit's first-start branch check (section 8.4) | (new) | the other direction of the row above: it also reads the agents' rows (`repo_id`, `branch`), closed ones included as the held list reads them, so a set never takes a name a container agent of its repository holds. A required change, with a test (coordinator's call) |
| The idea flow (`feedback/idea.rs` ~457, ~596, ~713) | `agent.branch` | unchanged: the row's branch is the primary's (coordinator's call) |
| Dependencies (`intents/lifecycle.rs` ~147-148, ~469) | the same repository | the same primary repository, as today (coordinator's call) |
| The intent's brief (`brief.rs:74-81`) | "this worktree" | section 8.6 |
| The polish pass (`polish.rs:214`) | the repository's own folder | unchanged |
| The app's link basis (`record_actions_vm.rs:571`) | `worktree_path`, as an identity | unchanged |

### 8.9 The wire

The names and codes of this section, and the texts of section 8.10, are the coordinator's call.

- **`Agent`** gains:
  - `work_session_id`: null for an intent's agent and for agents made before this change;
  - `working_copies`: `[{ "repo_id", "name", "branch", "base" }]`, in the set's order, live copies only. An agent
    with no rows (made before, or one that gets no set, section 8.7) answers one entry built from its row: its
    repository's folder name, its branch, and the base Changed files uses, null for a plain folder
    (coordinator's call). So the app reads every agent the same way.
  - No copy's path goes on the wire: the app never reads a folder (coordinator's call).
- **`Intent`** gains `more_repo_ids` (the chosen repositories beside its own, in order). It is also accepted by
  `CreateIntentRequest` and `Patch`: present replaces the list whole, absent keeps it.
- **`GET /v1/agents/{id}/changes`** answers `{ "copies": [ { "name", "repo_id", "git", "base", "files",
  "truncated", "state" } ] }`:
  - each copy's `files` is bounded at 1,000, with paths relative to that copy;
  - `state` is `read`, `timed_out` (its git ran past its time; the others are still answered), `gone` (its folder
    is not there) (coordinator's call) or `unreadable` (its place is there but git could not read it) (coordinator's
    call).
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
- **The intent editor:**
  - Under `Repository`, a list `Also works in` shows the intent's runtime's other repositories with source control,
    each with a box.
  - META's row is ticked and cannot be changed, `shop-meta (META, always included)`, while the runtime's new agents
    get a set (section 8.7) and the intent does not name it; otherwise it is a row like the others. Ticking it names
    META in the list, where it is in the set once (section 8.2); unticking a META the intent names un-names it, and
    META then joins as it does for every intent, left out when it cannot be used (coordinator's call).
  - It can be edited whenever the intent can, between starts too (section 8.2).
- **Files:** no change but one. A root folder that names one of the agent's `working_copies` is drawn with a
  repository icon (coordinator's call).
- **Changed files:**
  - One section per copy, in the set's order. Its heading is `shop-web · Against main`; its files follow, then its
    own cut line.
  - A copy with no changes shows `No changes yet.` under its heading.
  - A copy git could not read (`unreadable`, section 8.9) shows `This working copy could not be read.` under its
    heading (coordinator's call, decision 376).
  - The panel title's count is the sum of all the copies' changes.
  - The panel reads again on the same four occasions as today.
- **Settings, Source repositories:** META's row adds `Every agent's folder holds a working copy of it.` while the
  runtime's new agents get a set (section 8.7) (coordinator's call).
- **The close question** of an agent with a set of two or more copies says `Its working copies stay on disk.`, and of
  a set of one copy the worktree's `Its worktree stays on disk.`, since one working copy is one worktree (coordinator's
  call), until decision 355's removal lands (section 8.11).

| Where | Text |
|---|---|
| Intent editor, the list's label | `Also works in` |
| Its META row, while new agents get a set and the intent does not name it | `{name} (META, always included)` |
| New agent's menu, its last line | `New agents get a working copy of every repository with source control on this runtime.` |
| New agent, while its create makes working copies of two or more repositories (the line under the pane's header; the compact strip's tooltip) | `Making a working copy of each repository…` |
| Changed files, a copy's heading | `{name} · Against {base}` |
| A copy read past its time | `Took too long to read. Press ↻ to try again.` |
| A copy whose folder is gone | `This working copy is no longer on disk.` |
| A copy git could not read | `This working copy could not be read.` |
| A start refused (daemon) | `{name} cannot be used for this intent: its folder is gone.` (or `it has no source control`, `it is not on this runtime`) |
| A start refused at a copy's place (daemon) | `{name} cannot be set up: worktrees/{unit}/worktree/{folder} is in the way. Move or delete that folder, then start again.` |
| Settings, META's row, while new agents get a set | `Every agent's folder holds a working copy of it.` |
| Close question, an agent with a set of two or more copies | `Its chat tab closes and it leaves the list. Its working copies stay on disk.` |
| Close question, an agent with a set of one copy | `Its chat tab closes and it leaves the list. Its worktree stays on disk.` |

The guides change with it: `docs/isolation.md` (a worktree is now a folder per unit holding a copy of each
repository) and `docs/workspaces.md` (what the remote home holds).

### 8.11 Closing and cleanup of a set (decisions 355 and 358)

Project 1 does not change what closing does: every copy stays, as a worktree stays today. The plan that builds
decision 355 must treat a set this way.

**At close, with removal asked** (the default; one box keeps the whole set: `Keep its working copies`)
(coordinator's call: one box, not one per copy):
- The daemon runs `work retire --worktree <copy> --keep-branch --json` once per live copy of the agent's unit, in
  that copy's repository, after the row is closed, in a task of its own. `--keep-branch` is decision 350's (2).
  Close and the cleanup skip a row with no path: the sandbox's removal ends it (coordinator's call).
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
- **Container agents get the whole set** [owner, decision 362]. Today a container agent has no folder of this
  computer: its turn mounts two volumes, the work at `/work` and its home at `/home/agent` (`turn_args`,
  `crates/server/src/engine/container.rs:350-390`). The isolation design chose that clone over mounting the agent's
  worktree (its approach A, rejected because a writable `hooks` or `config` runs code as the owner; decision 74).
  Decision 363 reverses that rejection for the container agents of a set: a new container agent gets its folder by
  mounts of the working copies [owner, decision 363: "Mount the worktrees"]. The details below are the coordinator's
  calls.
  - **Its copies** are made on this computer as a worktree agent's are (section 8.5), with no clone and no work
    volume. `agents.worktree_path` is the unit's `worktree/`.
  - **Its turn mounts** the unit's `worktree/` at `/work`, read-write, so each copy is `/work/<repo>/`. Per
    repository, its git folder (`git::common_dir`) is mounted read-only at its own path on this computer, the path
    every copy's `.git` file names, and over it, read-write, the four folders of the box grant (`git_grant`,
    `grant.rs:65`): `objects`, the branch's folder under `refs/heads` and under `logs/refs/heads`, and the copy's own
    entry. The home volume and `/tmp` stay as today. Nothing else of this computer is mounted.
  - **What it may write:** the copies and anything beside them in `worktree/`, as a worktree agent may, and those
    four folders. `config`, `hooks`, `packed-refs`, every other branch, tag and entry, and the repository's own
    checkout stay out of reach. R-B1 showed this grant committing (a `packed-refs.lock` refusal printed, harmless).
  - **Every mount comes from the rows** (`git_entry`, `repo_id`, `branch`) and from `git::common_dir` of the
    repository's own folder, never from a copy's `.git` file or its entry's `commondir`, which the agent can rewrite.
  - **Refused**, for a container or Strands Box set, with a sentence naming the repository: one whose configuration
    turns on `extensions.worktreeConfig` (git would read the agent-writable `config.worktree`), or whose refs are not
    files (`extensions.refStorage`), since the grant names ref folders.
  - **The user** stays `1000:1000` with every capability dropped (`container.rs:33`). Docker Desktop on macOS is
    expected to let it write the person's mounted folders, the files staying the person's (not tried). An engine
    that checks the numbers (Linux) allows it only when the daemon's user id is 1000. Otherwise the container agent
    is refused with a sentence until a run there shows a way; it never falls back to the clone silently.
  - **Telling the two kinds apart:** the agent's row records its container form, `clone` for one made before this
    change and `mounts` for a new one (a column the builder names). Every reader that forks on `is_container`
    (`service/containers.rs:236`) reads it (section 8.8) (coordinator's call).
  - **Afterwards, only a container or Strands Box agent works in that unit.** A later start of a worktree agent
    without a sandbox there is refused (coordinator's call): its program would run git on this computer, unguarded,
    in folders the container could have rewritten (a `.git` file, files beside the copies). `This intent's working
    copies were worked on in a container, so only a container or sandboxed agent can take them up. Make a new
    intent to work without one.`
  - **git inside:** the mounts keep the paths the `.git` files and entries name; an entry's `gitdir` still names the
    copy's path on this computer. Commits take the primary's identity (`git::commit_identity`,
    `service/containers.rs:543-544`) through `GIT_AUTHOR_*` and `GIT_COMMITTER_*`, as the repository's configuration
    is read-only. If git refuses the mounts as another user's, the turn gives it `safe.directory` for them through its
    environment. R-M6 settles all of this before the build.
  - **Delivery:** the daemon pushes, as today; the agent holds no push credential. Deliver runs today's push
    one-shot (`PUSH_SCRIPT`) once per copy whose branch has commits past its row's base, META included, with that
    copy at `/work` and its git folder read-only; the status one-shot (`STATUS_SCRIPT`) likewise, counting against
    the row's base. The https-remote check at creation stays for the primary; a copy with no https remote, or on a
    host the token is not for, is skipped and named in Deliver's answer.
  - **The daemon's git afterwards:** in a copy of a unit any container or Strands Box agent has worked in (read from
    its agents' rows), git on this computer runs with `GIT_DIR` (the row's entry), `GIT_COMMON_DIR` and
    `GIT_WORK_TREE` set from the rows, so nothing the agent wrote is read as configuration. `work retire` runs git in
    the copy without this guard, so decision 355's removal keeps such copies, and reports them, until workbrokr runs
    its git the same way.
  - **Files and Changed files open for these agents, on the agent's whole set** [owner, decision 366: "Files panel:
    should be agent context aware: and include the browsing of the set of repos"]. They read the selected agent's
    set, as for a worktree agent (section 8.10), and so do a Strands Box agent's. The Files design left out sandboxed
    agents whose folder is on this computer because git's filters and diff drivers "would need turning off first"
    (`2026-12-11-agent-tools-files-and-changes-design.md` ~206): an agent can name them through a `.gitattributes`
    in its copy, which the guard above does not stop. So, in a copy any container or Strands Box agent has worked in,
    the daemon's git for Files and Changed files reads no attributes from the copy and runs no filter, diff driver or
    text conversion (how is the builder's), with a test that a driver planted through the copy's `.gitattributes`
    never runs. The guard is built with the first of the two kinds' sets (plan 3, Strands Box), and plan 4 opens
    the panels for container agents on it (coordinator's call on the placing).
  - **Container agents made before this change** keep their volumes, clone, Deliver and status, as today.
  - **The plan's container part waits on R-M6;** every other part of project 1 goes ahead (coordinator's call).
  - **If R-M6 fails,** the fallback is not a clone of each remote. It is a read-only mount of each repository's main
    checkout, a clone of each inside the volume at `/work/<repo>/`, and the agent's commits fetched back after each
    turn, as a Docker Sandboxes agent's are: a bundle a one-shot writes to stdout, fetched into the repository on this
    computer (the bundle is the coordinator's call). The design then comes back to the owner (decision 363).
- **Strands Box agents get the set the same way** (coordinator's call). The box's project is the unit's `worktree/`
  (under the daemon's home, which box accepts); its profile's two grant tables get `git_grant` once per copy, from
  the rows; the branch has a folder of its own (section 8.4); the daemon's git afterwards is guarded as above. The
  code allows it: `git_grant` is made from one repository's git folder, entry and branch (`grant.rs:65`), and the
  grant tables are `read` and `write` arrays (R-B1, `recordings/box/R-B-FINDINGS-2026-12-08.md`). R-B1 showed the
  grant for one worktree; R-M5 runs two.
- **Docker Sandboxes worktree agents get the whole set** [owner, 2026-12-14; question 7]. Docker's own pages say how
  a sandbox holds several repositories: the blog post "Where should your code live in a Docker Sandbox?"
  (2026-11-02), and `docs.docker.com/ai/sandboxes/workflows/git/` and `docs.docker.com/ai/sandboxes/usage/`
  ("Multiple workspaces"), read on 2026-12-14. Clone mode covers the primary workspace only; an extra workspace is
  always mounted directly, written `PATH[:TARGET][:ro]`.
  - **The primary** stays as built: clone mode (`create_args`, `crates/server/src/sandbox/docker_sandboxes/create.rs`
    ~72-90), the repository read-only at `/run/sandbox/source`, the agent in its private clone at the repository's
    own path, and the work brought back through the `sandbox-<name>` remote.
  - **Each other repository** is an extra workspace: its main checkout's folder, read-only (`:ro`), at the target
    `/sources/<name>`, written `PATH:/sources/<name>:ro` after the primary in `sbx create … --clone`. The pages
    require an absolute target that is not the primary's path, not inside the clone's folder and not
    `/run/sandbox/source` (coordinator's call on the place). R-M4 showed this form accepted beside `--clone`, the
    extra read-only inside, its `hooks` included, and `--clone` not cloning it.
  - **Inside the sandbox,** the daemon clones each from that read-only path, at
    `<the sandbox user's home>/repos/<name>` (`/home/agent/repos/<name>` in R-M4, user `agent`, uid 1000), and
    switches it to the unit's branch, made here first at its base as today's agent branch is. It is a normal clone,
    not a worktree, so git works in it (coordinator's call on the place). R-M4's clone took 2 s and needed no
    `safe.directory`.
  - **A lost clone is made again** (coordinator's call). Whether `~/repos/<name>` survives an `sbx stop` and start
    was not tried. Before each turn the daemon checks each clone through `sbx exec`; one that is gone is cloned
    again from `/sources/<name>`, and its branch taken from there: from `refs/sandboxes/<name>/<branch>` when the
    last bring-back left the commits waiting there, else from `refs/heads/<branch>`. Both are in the repository's
    own git folder, which the read-only mount shows as it is now, so each turn's fetched commits are there. What a
    lost clone held past its last bring-back (a turn cut short, uncommitted files) is lost, and the turn's answer
    names the repository.
  - **The agent's working folder** stays the primary's clone, whose path clone mode fixes; the brief names each other
    clone's folder (coordinator's call). This is section 6.2's W2 shape, forced here.
  - **After each turn** the daemon brings each other clone's branch back: `sbx exec … git bundle create -
    <last fetch>..<branch>` writes a thin bundle to stdout, which the daemon checks with `git bundle verify` and
    fetches into the repository on this computer, because only the primary gets a `sandbox-<name>` remote. The
    first bring-back starts from the copy's base (coordinator's call on the thin form). R-M4 showed stdout
    binary-clean (a 21,684,013-byte bundle had the same sha256 inside and out), a thin bundle of 369 bytes made in
    1 s, and the verify and the fetch putting the sandbox's commit on the branch. The branch then moves under the
    primary's rules (`docs/sandboxes.md` ~32-36): not when it has moved here or is checked out here; the commits
    then wait under `refs/sandboxes/NAME/BRANCH`. Those rules need each repository's last fetch and pending move,
    which the adapter's own file keeps for the primary alone today (`last_fetch`, `moving_to`,
    `crates/server/src/sandbox/docker_sandboxes/state.rs` ~15-30); the file keeps them per repository
    (coordinator's call).
  - **Why read-only and cloned, never a copy mounted read-write:** a copy is a linked worktree, and its `.git` file
    points into the repository's own git folder. Docker's pages say a linked worktree mounted alone breaks git in the
    sandbox, and mounting that git folder read-write would let the sandbox leave a hook that git on this computer
    later runs. That is why a folder agent's linked worktree is refused today (`docs/sandboxes.md` ~38). Read-only
    plus a private clone keeps today's guarantee for every repository: no copy and no git folder of this computer is
    ever writable from the sandbox.
  - **No copies on this computer:** `worktree_path` stays `<home>/sandboxes/<agent id>/`, as built. Each repository
    still gets a `working_copies` row with no path and no entry (section 8.7), so the wire, `repo_in_use`, the branch
    checks and the brief read it as any copy. The rows get `removed_at` when the sandbox is removed
    (coordinator's call).
  - **Removing the sandbox** deletes `refs/sandboxes/<name>/` in every repository of the set, as the built removal
    does in the primary today (`delete_fetched_refs`, `crates/server/src/sandbox/docker_sandboxes/create.rs`
    ~555-570) (coordinator's call). R-M4 showed `sbx rm` leaving `refs/sandboxes/<name>/<branch>` in the primary
    even with nothing fetched, which that deletion already clears; it put the primary's configuration back byte for
    byte, and left the extra repository unchanged.
  - **A unit with live copies on this computer** is refused to a Docker Sandboxes agent, since those copies hold its
    branches and the sandbox's commits could not be put on them: `This intent has working copies on this computer
    that hold its branches, so a sandbox's commits could not be put on them. Start it without Docker Sandboxes, or
    make a new intent.` (coordinator's call).
  - **R-M4 is recorded** (`recordings/sbx/R-M4-FINDINGS-2026-12-14.md`, section 9), so this part waits on nothing.
- **An intent whose agent gets no set** (the primary is plain) starts with its primary alone, as today. Its brief
  names the repositories left out; nothing is refused (coordinator's call).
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
- **R-M1, Claude Code in a `worktree/` folder: recorded** (`recordings/claude/R-M1-FINDINGS.md`, Claude Code
  2.1.348, 2026-12-15), holding two copies, each with its own `CLAUDE.md` and `.claude/settings.json`. Which
  `CLAUDE.md` loads at start, which on a read, and whether either settings file is read. It decides the guide's
  sentence, not the build: the brief already tells the agent to read the instructions.
  - **Settled:** no copy's `CLAUDE.md` loads at start; a copy's loads once the agent reads a file in that copy, and
    only that copy's; no copy's `.claude/settings.json` is read. The run left MCP configuration out
    (`--strict-mcp-config`), so whether a copy's `.mcp.json` servers start is not settled, and the guides warn that
    they may.
- **R-M2, agy the same: recorded** (`recordings/agy/R-M2-FINDINGS.md`, agy 1.5.30, 2026-12-16), with `AGENTS.md`,
  `GEMINI.md` and agy's own instruction and settings files.
  - **Settled:** from `worktree/`, agy loads no copy's `AGENTS.md` or `GEMINI.md`, at start or after a read, and
    reads no settings file in a repository; inside a copy it loads both. The brief names `GEMINI.md` with the other
    two since.
- **R-M3, before the polish pass reads a whole set:** a structured run with `--add-dir` for a second folder. Reads
  inside both are allowed, and a read of a third folder is refused, as R7-outside showed for one folder.
- **R-M4, Docker Sandboxes with two repositories: recorded** (`recordings/sbx/R-M4-FINDINGS-2026-12-14.md`, sbx
  0.55.0, 2026-12-14), by the coordinator with the owner's word: one sandbox, a primary and an extra repository
  (called `shop-web` and `shop-api` here), git run inside only through `sbx exec`, no program turn and no push.
  - **Settled:**
    - `sbx create --clone … <primary> <extra>:/sources/<name>:ro` exits 0: an extra with a target and `:ro` is
      accepted beside `--clone`, and `--clone` does not clone it;
    - the extra appears at `/sources/<name>`, read-only, its `hooks` included (writes refused with `Read-only file
      system`, a write to `/tmp` working as the control); `rev-parse` and `status` there need no `safe.directory`;
    - the user inside is `agent`, uid 1000, home `/home/agent`;
    - the daemon's clone at `~/repos/<name>` takes 2 s with no `safe.directory`, and a branch and a commit in it
      exit 0;
    - a bundle through `sbx exec` stdout is binary-clean; a thin one is 369 bytes in 1 s; `git bundle verify`
      against the repository on this computer passes, and a fetch puts the sandbox's commit on the branch;
    - the extra repository is unchanged afterwards (HEAD, refs, config, status, hooks);
    - `sbx rm` puts the primary's configuration back byte for byte, but leaves `refs/sandboxes/<name>/<branch>`
      there even with nothing fetched; the built removal already deletes that namespace (section 8.12).
  - **Not tried:** whether `~/repos/<name>` survives an `sbx stop` and start (section 8.12 makes a lost clone
    again); `additionalWorkspaces` in `sbxenv.yaml`; a real program turn with two repositories.
- **R-M5, R-B1 with two repositories** in one box project, each granted as R-B1 found.
- **R-M6, gating container sets** (as R-B1 gated the box grant), on Docker Desktop on macOS, with git as the
  container's command, so no model runs. Two scratch repositories, a unit's `worktree/` at `/work`, each git folder
  mounted as section 8.12 says. `git status`, `add` and `commit` in `/work/<repo>` exit 0, and the commit shows on
  this computer on its branch. `git config`, a file in `hooks`, a move of `main` and a write to another entry are
  refused. It also records who owns a file the container wrote, whether `safe.directory` is needed, and whether the
  push one-shot's fetch from `/work` works with read-only mounts. If it fails, the fallback of section 8.12 is built:
  each repository's main checkout mounted read-only, a clone of each inside, and the agent's commits fetched back
  after each turn; never a clone of each remote. The design then comes back to the owner (decision 363).

## 10. Questions only the owner can answer

Most important first; each has the coordinator's recommendation. The coordinator ruled 1 to 5 for now as
recommended (decision 360), so the build can go ahead; the owner may overturn any of them. The owner then answered
question 1 (decision 362), question 6 (decision 363) and question 7 (2026-12-14, from Docker's own table, which the
owner sent). The coordinator ruled question 8 for now (decision 364); the owner then answered it the other way
(decision 366). None is open.

1. **Container and sandboxed agents keep one repository, with no META, until a later part.** Each needs its own runs
   (a clone per repository with its credential; Strands Box's grants; Docker Sandboxes' clone). An intent with
   several repositories on a runtime whose default is a container or a sandbox then starts with its primary alone,
   and its brief names the rest. *Recommended: yes; the other way is to refuse such a start with a sentence.*
   Answered by the owner: container agents get the whole set (decision 362). Strands Box agents follow it, and
   Docker Sandboxes worktree agents too (question 7, section 8.12).
2. **A session's set is every repository with source control on the runtime,** for every chat agent. Disk and the
   time to make an agent grow with that number (at most 32). *Recommended: yes, as said; a per-repository switch
   "give new chat agents a copy" only if making agents becomes slow.*
   Ruled for now: yes; every repository with source control on the runtime, at most 32.
3. **META's copy is on the unit's branch, like the others.** So META information an agent writes reaches META's
   default branch through a pull request, as code does. Nothing merges it automatically. *Recommended: yes; an
   automatic merge of META's branch is a later choice.*
   Ruled for now: yes; its changes reach META's default branch only through a pull request, never merged
   automatically.
4. **The program runs in the `worktree/` folder** (section 6.2), not in one repository with the others added.
   *Recommended: `worktree/`.* Ruled for now: the unit's `worktree/` folder; a Docker Sandboxes agent runs in the
   primary's clone, whose path clone mode fixes (section 8.12).
5. **Plain repositories are never in a set.** *Recommended: yes.* Ruled for now: yes; plain (non-git) repositories
   are never in a set.
6. **A container agent reaches the copies through mounts of this computer's folders** (section 8.12). That reverses
   the isolation design's choice for containers: it rejected mounting the agent's worktree (a writable `hooks` or
   `config` runs code as the owner) and chose a clone that shares nothing (decision 74). Here `hooks` and `config`
   stay read-only, the daemon never reads what the container could rewrite, and no worktree agent without a sandbox
   takes up such a unit later. What it costs:
   - the container can write the copies, its own branches and each repository's `objects`, as Strands Box can.
     Writing `objects` includes deleting them, so a container could destroy a repository's stored history,
     unpushed commits included;
   - a person who runs git in such a copy runs what the container left there, as in any folder an untrusted program
     wrote;
   - an engine on Linux works only when the daemon's user id is 1000, so some remote runtimes could not make
     container agents until a run there shows a way.
   **Answered by the owner: mount the working copies (decision 363).** The owner chose with these costs in view.
   - **The alternative the owner did not choose** was the coordinator's recommendation: Docker Sandboxes' way
     (question 7). Each repository's main checkout is mounted read-only, cloned inside the volume at `/work/<repo>/`,
     and the commits are brought back after each turn through a bundle, as a sandbox's are. Its reasons: question
     7's reason (no git folder of this computer writable from inside) holds for a container too; it needs no remote
     or token to start; it starts from this computer's commits; and it needs none of the mounts' refusals. Its cost:
     the container works in clones, not in the unit's copies.
   - **A third way, never recommended:** a clone of each repository's remote in the volume, today's way once per
     repository: an https remote and a token for each host, starting from what the remote has.
   - **If R-M6 fails,** the fallback is that alternative: each repository's main checkout mounted read-only, a clone
     of each inside, the agent's commits fetched back after each turn; never a clone of each remote. The design then
     comes back to the owner (section 8.12).
7. **How does a Docker Sandboxes worktree agent hold the whole set?** Answered by the owner (2026-12-14), from
   Docker's own table, which the owner sent: the primary in clone mode, as built, and each other repository an extra
   workspace, read-only, cloned inside by the daemon and brought back after each turn by a bundle (section 8.12).
   R-M4 recorded it (section 9).
8. **Do Files and Changed files open for a mounted container agent in project 1?** Decision 363 told the owner the
   Files panel can show its edits; section 8.12 keeps both closed, as for a Strands Box agent today, because the
   agent can choose git's filters and diff drivers through a `.gitattributes` in its copy. Opening them means the
   daemon's git reads no attributes from the copy and runs no driver, for a mounted container agent and a Strands
   Box agent alike, with a test that a planted driver never runs. *Recommended: keep them closed in project 1 and
   open them in the Files design's own later part, for both kinds at once; the other way adds that work to project
   1's container part.*
   Ruled for now (decision 364): closed in project 1. **Answered by the owner (decision 366): open.** "Files panel:
   should be agent context aware: and include the browsing of the set of repos." Both panels follow the selected
   agent and browse its whole set, for mounted container agents and Strands Box agents too, with the guard of
   section 8.12 and its test.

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
- The tests: a set made, refused part-way and taken back; the second start and each case at a copy's place
  (section 8.5); a copy left outside the set; the branch name stored at the first start and kept after a slug
  change; the branch-name check across repositories, past a container agent's branch too, a closed one's
  included; the container intent's branch choice past a set's copy; the name clash; Files at the root and below;
  Changed files per copy with one timed out and one gone; `repo_in_use` through a copy; agents made before the
  change answering one copy; a container set's turn and one-shot arguments (every mount from the rows, nothing from
  a `.git` file); the folder-form branch and its refusal; the guarded git in a copy whose `.git` file and entry an
  agent rewrote; Files and Changed files of a container or Strands Box agent's copy, where a driver planted through
  its `.gitattributes` never runs; a Docker Sandboxes set's create words (each other repository `:ro` at its
  target), the thin bundle's verify, fetch and branch move, a lost inside clone made again from its waiting ref or
  its branch, and the removal deleting `refs/sandboxes/<name>/` in every repository of the set. Each test runs git
  in temporary repositories only, and no test runs docker, box or sbx.
