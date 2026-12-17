# Sandboxes

An agent in a sandbox runs inside a tool that limits what it can reach.

## Programs

A sandbox runs Claude Code. An agent of agy takes no sandbox: New agent says `LABEL does not run agy here yet. Choose Claude Code, or no sandbox.` (409 `sandbox_program_unsupported`), with the sandbox's name in place of `LABEL` (Strands Box, Docker Sandboxes), also when a sandbox is the runtime's default for new agents: choose no sandbox for it ([agent programs](agent-programs.md#agy)).

## Docker Sandboxes

An agent can run in a Docker sandbox on macOS.

SmithAgents asks sbx to remove the key after each turn and sbx then stops using it; sbx's own list keeps the key's name,
also after the sandbox is removed; SmithAgents cannot clear that entry or tell whether sbx keeps a value under it.

### Setting it up

Docker Sandboxes runs on Apple silicon Macs with macOS 14 or later. It also runs on Ubuntu 24.04 or later with KVM, but SmithAgents does not yet bring a branch back from a sandbox there. SmithAgents does not install it or set it up; in a terminal:

1. Install it: `brew trust docker/tap`, then `brew install docker/tap/sbx`.
2. Sign in to Docker: `sbx login`.
3. Choose a network preset: `sbx policy init balanced`, or `allow-all`, or `deny-all`. The preset applies to all your sandboxes. There are three: Open lets the sandbox reach every host; Balanced denies by default and allows AI providers, package managers, code hosts and registries; Locked Down allows only what kits allow. Balanced is the one to choose.

Then choose Docker Sandboxes in **Settings → Agent defaults → Sandbox**, and press **Check** on its line. Its block there says `The first agent downloads its image (about 380 MB). Its network preset is yours, set in a terminal.`

Each sandbox has at most 4 CPUs and 8 GiB of memory, and never more than this computer's CPUs or half its memory.

Not yet tried: on a machine that is signed out while sbx's own daemon runs, or that has no network preset, Check is expected to leave the line at `Docker Sandboxes has not been checked yet. Press Check.`, and New agent and a message are expected to be refused with `Docker Sandboxes could not be checked. Press Check.`

### Its sandbox and your branch

A worktree agent works in its sandbox's own copy of the repository. Its branch, `agent/<name>-<8 hex>` or the branch chosen for an intent's agent, is made on this computer when the agent is made. After each turn, the sandbox's commits are put on that branch, even after an amend or a rebase. In three cases they are not, and the agent says which. In the first two, the commits wait under `refs/sandboxes/NAME/BRANCH` until the agent is closed. In these refs, and in `sandbox-NAME` and `--sandbox NAME` below, `NAME` is the agent's sandbox's name.

- The branch has moved here or is checked out here: `This computer's BRANCH has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/NAME/BRANCH.`
- SmithAgents cannot tell where it last left the branch: `SmithAgents cannot tell where it last left this computer's BRANCH, so the sandbox's commits were not put on it. They are under refs/sandboxes/NAME/BRANCH.`
- The commits could not be copied here, with the reason (such as `its repository was busy`) in place of `REASON`: `The sandbox's commits on BRANCH could not be copied to this computer: REASON. SmithAgents tries again after the next turn and when the agent is closed.`

Commits already waiting under `refs/sandboxes/NAME/BRANCH` are never lost to a later turn: before the sandbox's commits are copied over them, they are kept under `refs/sandboxes/NAME/kept/N/BRANCH` (`N` a number), and that ref is deleted again once the waiting ref still holds them. So a ref under `kept/` holds commits that waited and were then replaced inside, by an amend or a rebase; it stays until the agent is closed. When they cannot be kept, nothing is copied, and `REASON` reads `the commits already waiting on this computer could not be kept first`.

A folder agent works in the folder itself. A linked worktree's folder is refused: `Docker Sandboxes cannot guard this folder: it is a linked worktree, whose git folder is outside it. Choose the worktree isolation for this repository.`

A sandboxed agent commits as the repository's `user.name` and `user.email` (else your global ones) as they were when the agent was made.

While a sandbox runs, sbx adds a remote named `sandbox-NAME` to the repository's `.git/config`, and it removes it when the sandbox stops; a `git fetch --all` run in that time meets that remote too. Nothing is pushed from a sandbox.

While an agent's sandbox is open, do not delete its branch on this computer and then prune the repository (`git gc --prune=now`): the sandbox's copy borrows this computer's objects. git's ordinary `gc` keeps them.

### Its sandbox and the other repositories

A worktree agent in Docker Sandboxes gets a copy of every repository of its set, all inside its sandbox. The set is the one an agent with no sandbox would get, by the same rules ([working copies of several repositories](isolation.md#working-copies-of-several-repositories)). Nothing of it is made on this computer but each repository's branch and the agent's own empty folder. A later start of the intent without a sandbox makes its copies on this computer on those branches, with none of the repository's hooks and none of the filters of your configuration running on what the sandbox's agent wrote ([a copy made again on a branch a sandboxed agent worked on](isolation.md#a-copy-made-again-on-a-branch-a-sandboxed-agent-worked-on)), and Files and Changed files of that later agent read those copies reading no attributes, so none of those filters runs there either. On this computer, the copy of an agent made from a branch a Docker Sandboxes agent worked on, and of an intent whose base branch is one, is checked out the same way, and Files and Changed files read it the same way.

- Its own repository is the sandbox's own copy, as above.
- Each other repository is given to sbx read-only, as an extra mount at `/sources/<name>`, and cloned inside at `/home/agent/repos/<name>`, on the unit's branch: the intent's `intent/<slug>`, or the chat agent's `agent/<name>-<8 hex>`. That branch is made in the repository on this computer when the agent is made, from its default branch, or taken as it is when the repository already has it from an earlier start of the intent.
- Claude Code starts in its own repository's copy and is given each other clone as an extra folder. Its brief names each one at its place inside, and tells it to commit its work on the branch of each repository it changes. The other repositories' Claude Code deny rules are not gathered for it: their settings are inside the sandbox, which SmithAgents does not read.

**What the sandbox can read.** Each other repository is mounted read-only from its folder on this computer, as sbx mounts the agent's own repository to clone it. So the sandbox can read every file in each repository's folder, its untracked and ignored files and its `.git/config` included, though it can write none of them, nor any git folder of this computer. A repository holding secrets the agent must not read should not be in the set of an agent in Docker Sandboxes: a chat agent's set holds every repository with source control on the runtime.

**After each turn** each other repository's commits come back to its repository on this computer by the same rules as the own repository's, and wait under `refs/sandboxes/NAME/BRANCH` there when they cannot be put on its branch. The agent says which repository, with its copy's name in place of `REPO`:

- `This computer's BRANCH in REPO has changed or is checked out, so the sandbox's commits were not put on it. They are under refs/sandboxes/NAME/BRANCH there.`
- `SmithAgents cannot tell where it last left this computer's BRANCH in REPO, so the sandbox's commits were not put on it. They are under refs/sandboxes/NAME/BRANCH there.`
- `The sandbox's commits on BRANCH in REPO could not be copied to this computer: REASON. SmithAgents tries again after the next turn and when the agent is closed.` Besides the own repository's reasons, `REASON` may be `the sandbox's commits were too large to bring back` or `the sandbox's commits did not verify`.

One repository's trouble never stops another's: each other repository is still brought back.

**A lost clone.** A clone of another repository that is gone inside the sandbox, or whose folder is empty, is made again from this computer before the next turn: on the commits waiting under `refs/sandboxes/NAME/BRANCH` in its repository when there are some, else on its branch. What it held after the last turn is lost, and that turn says so: `The sandbox's copy of REPO was lost and made again from this computer; what it held after the last turn is gone.` A folder at a clone's place that holds something and is not a repository is left as it is, and the turn does not start: `Docker Sandboxes could not start this agent's sandbox: REPO's folder inside the sandbox is not a repository.` Nor does it when a lost clone cannot be made again, or the sandbox cannot be asked whether a clone is there: `Docker Sandboxes could not start this agent's sandbox: REPO could not be copied into its sandbox.`

**Refused.**

- A Docker Sandboxes start of an intent whose working copies are on this computer, made by an agent with no sandbox, is refused with 409 `branch_exists`: `This intent has working copies on this computer that hold its branches, so a sandbox's commits could not be put on them. Start it without Docker Sandboxes, or make a new intent.` When a Strands Box agent with copies worked on them, it is refused with 409 `repository_unusable` instead: `A Strands Box agent worked on this intent's copies. Start a Strands Box agent on it, or make a new intent.`
- A repository whose folder's path holds a colon cannot be given to sbx: `Docker Sandboxes could not set up this agent: a repository's folder has a colon in its path, which Docker Sandboxes cannot be given.` A working copy whose name holds a colon is refused before anything is made, with 409 `repository_unusable`: `REPO cannot be worked on in Docker Sandboxes: its working copy's name has a colon, which Docker Sandboxes cannot be given.`
- Another repository that cannot be cloned inside: `Docker Sandboxes could not set up this agent: REPO could not be copied into its sandbox.`

**One repository.** An agent whose set would hold its own repository alone (a runtime with one repository with source control, or whose other repositories cannot join) works as before: one copy in its sandbox, the brief, the turn and the close of a single repository.

Files and Changed files stay unavailable for an agent in Docker Sandboxes: its copies are inside its sandbox.

### The key and the routes

sbx is Docker Sandboxes' program on this computer, which SmithAgents runs for each turn. The key is the agent's Anthropic API key: each turn gives sbx `ANTHROPIC_API_KEY` from Secrets. `Not yet tried with a real key.` What becomes of the key after the turn is said at the head of this section.

An inject route with a `bearer` or `token` header, or a named header, is given to the agent as a placeholder that it passes in that header; the value itself is not given to the agent. These are not given, and Settings' secrets list and the turn's record each say so:

- A `basic_auth` route stored before: `Docker Sandboxes cannot place the header of NAME: change each route's header to bearer, token or a named header.`
- A variable named one of sbx's own names, with a route or without: `Docker Sandboxes sets NAME itself, so a route of that name is not given: rename the variable.`

`Not yet tried with a real host in Docker Sandboxes.`

### Its record

`Docker Sandboxes recorded the hosts the agent's sandbox reached, counted per host. It does not record commands, files, or the paths of requests.`

For a blocked host, the record view gives the terminal command that allows it, with **Copy**: `Blocked: no rule allows it. To allow it for this agent, run in a terminal: sbx policy allow network --sandbox NAME HOST.` It writes the command only for a plain host name; for any other it says `Blocked: no rule allows it.` alone.

When sbx's log was reset since the last turn, the record shows sbx's totals as they are and says `Counted since this sandbox was made, not for this turn alone.`

### Closing

The close asks the sandbox first. It brings each repository's commits here as after a turn, then asks each repository of the agent's set in turn, its own first: whether its copy holds changes that are not committed, whether the commit it has checked out and its branch's tip inside are on this computer's branch, and whether any commit waiting or kept under `refs/sandboxes/NAME/` in that repository is not. The close holds while any repository holds such work or could not be asked, and it removes nothing until every repository answers that it holds none. The first that does decides the sentence. The agent's own repository's sentences name its branch; another repository's also name it, with its copy's name in place of `REPO`:

- Changes that are not committed: `This agent's sandbox holds changes that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them.`, or for another repository `This agent's sandbox holds changes in REPO that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them.`
- Commits this computer's branch lacks, copied here: `This agent's sandbox holds commits that are not on this computer's BRANCH. They are under REF until the agent is closed. Close it and discard them only if you do not need them.`, or for another repository `This agent's sandbox holds commits in REPO that are not on this computer's BRANCH. They are under REF there until the agent is closed. Close it and discard them only if you do not need them.` `REF` is the ref that holds them: `refs/sandboxes/NAME/BRANCH`, or a kept one, `refs/sandboxes/NAME/kept/N/BRANCH`.
- Such commits that could not be copied here: `This agent's sandbox holds commits that are not on this computer's BRANCH, and they could not be copied here. Close it and discard them only if you do not need them.`, or for another repository `This agent's sandbox holds commits in REPO that are not on this computer's BRANCH, and they could not be copied here. Close it and discard them only if you do not need them.`
- A repository could not be asked, or the sandbox itself could not: `This agent's sandbox could not be asked whether it holds work that is not on this computer. Close it and discard that work only if you do not need it.`

Only the unit's branch comes back from a sandbox. Other branches, stashes and tags inside it are not asked about, and they are lost when it is closed. **Close and discard** closes the agent anyway.

Once the agent is closed, its sandbox is removed, and then the refs fetched from it, everything under `refs/sandboxes/NAME/` (the waiting refs and the kept ones), in every repository of its set. When sbx does not remove the sandbox, the close stands, and the daemon tries again at its next start. The question is: `Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branch stays on this computer.`, or, for an agent with copies of two or more repositories, `Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branches stay on this computer.`

A message or a close can be refused with `This agent's sandbox is being cleared up after its last turn; try again in a moment.` for up to 45 seconds, until about three minutes after a turn's end. When a message is refused this way while no turn runs, the chat shows that sentence until the next message is sent, or until a later turn shows in the chat: a new message or reply arrives, or the agent is shown working and then no longer.

## Agents that work in a folder

An agent in a sandbox that works in a plain folder can change everything in that folder.

If the folder holds a repository's git folder (the `.git` inside it), or the folder its hooks are kept in, the agent can
change that repository's hooks and settings. SmithAgents refuses to make such an agent while a repository with source
control uses that folder, and, while such an agent is open, refuses to give a repository source control, to add one of
its worktrees, or to make a worktree agent in a repository that uses a folder the agent holds.

Closing the agent lifts those refusals, and what it wrote stays. An agent in a sandbox that works in a folder holding a
repository's git folder can change that repository's hooks and settings; after you close it, check them before you turn
source control on there or add one of its worktrees.

## Choosing a sandbox

A sandbox is added to an agent's isolation; it does not replace it. **Settings → Agent defaults → Sandbox** says: `A sandbox limits what an agent's program can reach, keeps its secrets out of its hands, and records what it did. The agent still works in its folder or worktree. An agent in a container takes no sandbox: its container keeps it apart.`

Its radio sets the runtime's default for new agents: **None** (the first), Strands Box or Docker Sandboxes. While a sandbox is the default and Container is the isolation's default, it says `This sandbox applies to folder and worktree agents only. New agents here are made in a container, which keeps them apart already.`

**New agent** makes its agent with the default's own sandbox. Its menu (the button beside it) offers, after each repository's own entry:

- `<name> in Strands Box` or `<name> in Docker Sandboxes`, for a tool that is not the default, once a check since the daemon last started found it ready;
- `<name> without a sandbox`, when the default has one.

A tool is checked only once it is the default or an agent runs in it; until then its line says `LABEL is checked only once it is chosen or an agent runs in it.` So a tool's first agent comes from choosing it as the default in Settings. The daemon keeps a check's answer only while it runs: after it restarts, a tool that is neither the default nor used by an open agent is not offered until it is the default again.

An agent in a container takes no sandbox, and New agent's menu offers none under a Container default; a request for one is refused with `A container already keeps the agent apart; a sandbox guards a folder or a worktree.`

A sandbox is chosen when the agent is made, and the agent keeps it for its life. The bar above its chat carries its mark, `Strands Box` or `Docker Sandboxes`, and so does its row while the row has room for it ([an agent's row](agent-programs.md#an-agents-row)).

## Strands Box

Strands Box runs on Apple silicon Macs with macOS 15 or later, and on Linux. SmithAgents does not install it: in a terminal, run `brew install --cask strands-agents/tap/box` (on Linux, see its install page). Then choose Strands Box in **Settings → Agent defaults → Sandbox**, and press **Check** on its line.

Its block there sets the **Policy** of new agents:

- **Open**: `Runs any command and reaches any host on the internet.`
- **Scoped**: `Runs any command; reaches only the model, its tools' package registries and the hosts you give secrets to.`
- **Locked**: `Reads the project and changes nothing; runs no command, not even git. For agents that review or report.`

Its **Tools** are `git`, `cargo` and `npm`, of which at least one stays checked.

A boxed worktree agent's branch sits in a folder of its own (`agent/<hex8>/<name>`, `intent/<hex8>/<slug>`), so it can move its own branch and no other. In Strands Box, git prints an error about `packed-refs.lock` after each commit or branch change; the change is made. A boxed agent cannot delete a branch. Strands Box has been tried only with repositories whose branches are stored as files, git's default.

`cargo` works in a box made after Rust was installed. Not yet tried: a toolchain installed later is expected to reach only the agents made after it; and after a Claude Code update removes the version an agent was made with, its turns are expected to fail with box's error: make a new agent.

Closing a Strands Box agent removes its profile, and SmithAgents keeps the records: `Its chat tab closes and it leaves the list. Its worktree stays on disk. Its Strands Box profile is removed; SmithAgents keeps the records.`

### Its box and the other repositories

A worktree agent in Strands Box gets a working copy of every repository of its set on this computer, made as an agent with no sandbox gets them, by the same rules ([working copies of several repositories](isolation.md#working-copies-of-several-repositories)). Its box's project is the folder that holds the copies, one folder per repository, and its program runs there: its brief names each copy at `<name>/` and tells it to commit its work on the branch of each repository it changes. In each repository of its set, the box lets it write three things: the repository's objects, where the commits of every branch are kept (so it can also delete or rewrite them); its own branch's ref and log folders; and its copy's entry in the repository's git folder. It never writes the repository's `config`, `info/` or `hooks/`, and the repository's other branches and its tags stay unwritable.

Such an agent needs git 2.45 or later on this computer: SmithAgents reads each repository's git setup with it before the box is made. With an older git, or one that does not say its version, the agent is not made: `Strands Box could not set up this agent: this computer's git is older than 2.45, or did not say its version.`

- Another repository whose git setup a box cannot share (sparse checkout, which turns on `extensions.worktreeConfig`, or branches not kept as files) is left out, and the agent's brief says so: `REPO was left out: its git setup (sparse checkout or reftable refs) cannot be shared into a box.` The agent's own repository refuses the agent instead, with 409 `repository_unusable`: `REPO cannot be worked on by a sandboxed agent: its configuration turns on extensions.worktreeConfig, which would let the agent change the repository's settings.` or `REPO cannot be worked on by a sandboxed agent: its branches are not kept as files, so the agent cannot be limited to its own.`
- A repository that would be left out this way, but that still has a working copy of its own in the intent's folder from an earlier agent, refuses the start instead, with the agent's own repository's sentences above: that copy is already in the folder the box works in.
- Each turn, the box is given the copies SmithAgents recorded when it made them, never what a copy's `.git` file says. When those records cannot be read, the turn does not start: `This agent's working copies could not be read, so its sandbox could not be limited to them. Close it and start a new agent.`
- What the box may write in each repository is set when the agent is made, and a turn does not set it again: a turn only makes the folders it names.
- Once a Strands Box agent with copies has worked on an intent, a later start of that intent without a sandbox is refused with 409 `repository_unusable`: `A Strands Box agent worked on this intent's copies. Start a Strands Box agent on it, or make a new intent.` So is a Docker Sandboxes start while those copies are on this computer.
- A later Strands Box start of the intent makes a copy whose folder is gone again on its branch, with none of the repository's hooks and none of the filters of your configuration running on what the agent wrote ([a copy made again on a branch a sandboxed agent worked on](isolation.md#a-copy-made-again-on-a-branch-a-sandboxed-agent-worked-on)).
- A repository's own Claude Code settings (its `.claude/settings.json`, its `.claude/settings.local.json` and their deny rules) do not reach a Strands Box agent with a set, whose program runs in the folder that holds its copies.
- Closing it asks: `Its chat tab closes and it leaves the list. Its working copies stay on disk. Its Strands Box profile is removed, so the box can no longer write to them.`
- Files and Changed files browse its whole set, as they do for an agent with no sandbox. The daemon's git trusts nothing in the copies that the agent could have written: it takes each copy's git folders from SmithAgents' records, reads no attributes (so no filter, diff driver or text conversion runs) and fetches nothing. A copy whose `.git` file no longer names the git folder its record holds, or whose git the daemon cannot read that way, shows `This working copy could not be read.` in Changed files; Files does not open its folder, and shows `Could not read the agent's files. Press ↻ to try again.` in its place, while the other panels keep working.

Files and Changed files stay unavailable for a Strands Box agent in a folder, for one made on a branch of its own choosing, and for one made before this version.

## Secrets and sign-ins

**Settings → Agent defaults → Sandbox** ends with `Secrets for sandboxed agents`: each variable of the agent's environment, with its way in:

| Way in | What it means |
| --- | --- |
| `Sign-in, through the tool` | A sign-in both tools carry, with `Not yet tried with a real key.` |
| `Sign-in, through Strands Box only` | A sign-in Strands Box alone carries, with `Not yet tried with a real key.` |
| `Not given to a sandboxed agent` | A program's sign-in that no sandbox is given. |
| `Sent to HOSTS` | An inject route: the hosts it names get the value in a header, with `Not yet tried with a real host in Docker Sandboxes.` |
| `Given as it is` | A plain route, with `The agent can read this value.` |
| `Held back` | No route: the variable is not given. |

A variable that is held back is not given to a sandboxed agent, and the turn's record says `Not given to this sandboxed agent: NAME, NAME. Give each a route in Settings to pass it.`

The sign-in folder the daemon gives Claude Code (**Assign…** in Settings, Sign-ins) cannot reach a sandbox: there the sign-in must be a variable. With the sign-in in a folder or in the machine's own login, New agent and each message to a sandboxed agent are refused with `Claude Code's sign-in on this runtime is kept in a folder or in the machine's own login, which a sandbox cannot use. In Settings, Sign-ins, assign Claude Code a token from claude setup-token (Strands Box only), or choose the machine's own sign-in there and add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.`

With the sign-in a variable the tool does not carry, the refusal is the tool's own. A Docker Sandboxes agent whose only sign-in is `CLAUDE_CODE_OAUTH_TOKEN` is refused with `Claude Code's sign-in on this runtime is a variable Docker Sandboxes does not carry: it carries ANTHROPIC_API_KEY only. Add ANTHROPIC_API_KEY in Settings, Secrets; every Claude Code agent of this runtime then uses that key.`

Each tool carries these sign-ins, each `Not yet tried with a real key.`:

- `ANTHROPIC_API_KEY`, in both;
- `CLAUDE_CODE_OAUTH_TOKEN`, in Strands Box only.

When both are in Secrets, the key wins and the token is not given; its row says `ANTHROPIC_API_KEY is given instead.` A key in Secrets reaches every Claude Code agent of the runtime, sandboxed or not.

`ANTHROPIC_BASE_URL` and Claude Code's other sign-in variables do not reach a sandbox, nor does any other program's sign-in (agy's, Codex's); the secrets list says `Not given to a sandboxed agent` for each. In Strands Box, the token goes through box's subscription pack, which adds it to every request to `api.anthropic.com` from any program in the box.

A route no sandbox tool can give (a `basic_auth` header, or a name both tools set themselves) is refused when it is saved: `The sandbox settings are not valid: each route is one at least one sandbox tool can give (Strands Box gives a header as bearer or a named header, Docker Sandboxes as bearer, token or a named header, and neither gives a variable it sets itself).` A route that one tool gives and the other cannot is saved, and the secrets list and that tool's records say so.

Strands Box is not given a `token` or `basic_auth` route; it is given `bearer` and a named header. What it does not place, the secrets list and its records say:

- A `token` or `basic_auth` route: `Strands Box cannot place the header of NAME: change each route's header to bearer or a named header.`
- A variable named one of box's own names, with a route or without: `Strands Box sets NAME itself, so a route of that name is not given: rename the variable.`

A plain route's value stays in box's run folder in the daemon's home until that turn's box is cleaned, right after its record, or at the daemon's next start. Closing the agent removes all of it.

## The record of a turn

Each turn of a sandboxed agent has a record. The bar above its chat shows the line of its last turn's record: `Strands Box: ALLOWED allowed, DENIED denied.` or `Docker Sandboxes: HOSTS hosts, BLOCKED blocked.` Pressing it opens `Sandbox records`, a sheet of the agent's records, newest first, where `Denied only` keeps the denied entries alone. With none it says `No turn of this agent has a record yet.`

When the bar has read a record of the agent but shows no line for its last turn, as when that turn kept none or a later read of the records failed, the bar shows `Sandbox records` in the line's place, which opens the same sheet.

Each tool says what it records and what it does not:

- `Strands Box recorded the commands the agent ran, the files those commands touched, the hosts it reached and its MCP tool calls. It does not record the agent's own file reads and edits. Its record is a plain file on this computer, not tamper-proof.`
- `Docker Sandboxes recorded the hosts the agent's sandbox reached, counted per host. It does not record commands, files, or the paths of requests.`

A record also names what the turn was not given (`Not given to this sandboxed agent: NAME, NAME. Give each a route in Settings to pass it.`) and the routes its tool could not place, with the sentences of [the key and the routes](#the-key-and-the-routes) and [secrets and sign-ins](#secrets-and-sign-ins).

Its entries are masked, and a path under the home folder is written `~/…`. A record holds at most 5,000 entries, the denied ones first: `This record holds its first 5,000 entries, denied ones first; the counts cover them all.` It is kept 90 days after its turn ends, also after the agent is closed.

A sandboxed run that was refused, or that stopped before it began, has no record. A usage limit reached in a sandboxed run holds Claude Code as any run's does.

## What Strands Box does not cover

- The agent's own file reads and edits are not recorded.
- Its record is a plain file on this computer, not tamper-proof.

## Real runs needed

These have not yet been tried:

- A real key through each tool: `ANTHROPIC_API_KEY` in both, and `CLAUDE_CODE_OAUTH_TOKEN` in Strands Box.
- A real host through an inject route in Docker Sandboxes.
- `Docker Sandboxes could not be checked. Press Check.` on a machine that is signed out while sbx's own daemon runs, or that has no network preset.
- A toolchain installed after a Strands Box agent was made, and a Claude Code update that removes the version a Strands Box agent was made with.

Each sentence of this guide that says so goes when its run is made.
