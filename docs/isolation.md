# Isolation

**Isolation** is where an agent's files live while it works, and what it can reach from there. Each agent has one isolation for its whole life: its folder, a worktree or a container. A runtime's daemon makes the choice when it starts the agent, from the runtime's default and from what you pick in New agent's menu.

Contents: [folder, worktree or container](#folder-worktree-or-container), [working copies of several repositories](#working-copies-of-several-repositories), [choosing](#choosing), [what a container can and cannot touch](#what-a-container-can-and-cannot-touch), [finding Docker](#finding-docker), [the image](#the-image), [the sign-in](#the-sign-in), [delivering](#delivering), [closing](#closing), [limits](#limits), [volumes](#volumes), [going back to an older version](#going-back-to-an-older-version), [sandboxes](#sandboxes), [manual check before release](#manual-check-before-release-for-testers).

## Folder, worktree or container

- **A folder.** A repository without source control has no other way: its agent works in the repository's folder.
- **A worktree.** A repository with source control gives each agent a folder of its own under this runtime's home, holding a working copy (a git worktree) of each repository it works in, on a branch of its own ([working copies of several repositories](#working-copies-of-several-repositories)). The agent can read and write anything the daemon's user can.
- **A container.** The daemon runs the agent in Docker, on a clone of the repository kept in volumes of its own. The help line under the choice in Settings says it this way: "A worktree is a folder of its own under this runtime's home. A container runs the agent in Docker on a clone of the repository: it can touch nothing on this computer, starts from what the remote has (not from work here that is not pushed), and delivers a branch for a pull request. Repositories without source control always work in their folder."

An agent of agy works in its folder or in a worktree. agy does not run in a container yet, and New agent says `agy does not run in a container yet. Choose Claude Code, or a worktree.` (409 `container_program_unsupported`), also while Container is the runtime's default: choose the worktree for it ([agent programs](agent-programs.md#agy)).

An agent in a container is never a runtime. The runtime is the daemon that runs it, on this computer or on another one, and the container is one of the ways that daemon keeps an agent apart.

## Working copies of several repositories

An intent's agent and a chat agent in a worktree work in a folder of their own that holds a working copy, a git worktree, of each repository of their **set**: the repositories of this runtime they can work in.

**Where.** An intent's agent works in `<home>/worktrees/intent-<id>/worktree/`, a chat agent in `<home>/worktrees/session-<id>/worktree/`, with one folder per repository in it (`shop-web/`, `shop-api/`, `shop-meta/`). The agent's program runs in its own repository's copy (`worktree/shop-web/` for an agent of shop-web), and the other copies are beside it, at `../shop-api/` and so on. An agent made before this version runs where it did, in `worktree/`. Folders made before this version stay where they are, as `<home>/worktrees/<repository>-<8 hex>/<branch>` (the branch's `/` written as `-`), and an agent that gets no set (below) works where it did before.

**Which repositories.**

- An intent's agent: the intent's own repository, then the other repositories the intent names (its **Also works in** list in the app; at most 30), then this runtime's META repository, each once. An intent names its other repositories in `more_repo_ids` on `POST /v1/intents` and `PATCH /v1/intents/{id}`; a list that is not other repositories of this runtime with source control, each named once, at most 30, is refused with 400 `invalid_repositories`, `The other repositories of an intent must be repositories of this runtime with source control, other than its own, each named once, at most 30.`
- A chat agent: the repository New agent makes it in ([New agent](agent-programs.md#new-agent)), then every other repository with source control on this runtime whose folder is there, in the order they were added, at most 32 in all. Past 32 that one and META come first, and the agent is told how many have no copy, as `3 other repositories of this runtime have no working copy here: a folder holds at most 32.`
- Never a repository of another runtime, and never one without source control.

<a id="left-out-or-refused"></a>**Left out, or refused.** A chat agent's set holds every repository that can join it when the agent is made. Another repository is left out, and the agent is made without it, when its folder is gone, when its row in the runtime's database cannot be read, when its default branch names no commit (a repository with no commit yet, or a default branch renamed), or when an open agent in a sandbox works in a folder that holds, or lies inside, a folder its git runs from ([sandboxes](sandboxes.md)). The repository New agent makes it in is never left out: its own trouble refuses the agent. When its folder is gone, the refusal is 409 `repository_unusable`, `<name> cannot be used: its folder is gone.` (the table below).

An intent's set is the repositories it names, or a refusal. A repository the intent names that cannot be used refuses the start, and the refusal names it: the sentences are in the table below. One whose row cannot be read refuses it with 500 `store_error`, `corrupt stored value: a repository this intent names cannot be read`. One that an open agent in a sandbox holds refuses it with 409 `sandbox_folder_refused`, named first when it is not the intent's own repository: `shop-api: An agent in a sandbox works in a folder that holds, or lies inside, a folder this repository's git runs from (its git folder, its hooks folder or its own folder). Close that agent before making an agent here.` META, when the intent does not name it, is added only when it can join. It is left out, and the intent starts without it, when its folder is gone, its row cannot be read, its default branch names no commit, or an open agent in a sandbox holds it; it joins a later start once it can. A META the intent names among its other repositories is held to the rule of every repository it names: when it cannot be used, it refuses the start.

A Strands Box agent's set, a chat agent's or an intent's, also leaves out another repository whose git setup a box cannot share (sparse checkout, or branches not kept as files), and the agent's brief names it: `<name> was left out: its git setup (sparse checkout or reftable refs) cannot be shared into a box.` Its own repository refuses the agent instead ([its box and the other repositories](sandboxes.md#its-box-and-the-other-repositories)).

**Names and branches.**

- Each folder is its repository's folder name. A second repository whose folder has the same name, ignoring case, gets `-` and the first 8 hex digits of its id (`shop-web-1a2b3c4d`). A folder name that a prompt would write otherwise (a hidden character, a backtick, white space other than one space between words, a name too long) becomes `repo-` and those 8 hex digits. A copy keeps its name for the life of its intent.
- An intent's copies are all on one branch, `intent/<slug>`, or `intent/<slug>-<6 hex>` (the first 6 hex digits of the intent's id) when a repository of the set already has `intent/<slug>` or an agent of one holds it. The branch is fixed at the intent's first start and kept by every later one.
- A chat agent's copies are all on its own branch, `agent/<name>-<8 hex>`.
- Each copy starts from its repository's default branch, which its changes are counted against; the intent's own repository starts from the intent's base branch when it has one; a chat agent made from a branch starts its own repository's copy from that branch's commit.
- Each copy is checked out as a worktree is, so a repository's own `post-checkout` hook runs for each copy made, in every repository of the set; the exceptions are the own copy of a chat agent made from a branch, whose checkout runs no hook on the branch's files ([plugins](plugins.md#in-the-app), **Start an agent from this branch…**), and a copy on, or cut from, a branch an agent in a sandbox or a container worked on, whose checkout runs no hook and no filter of the repository's ([below](#a-copy-made-again-on-a-branch-a-sandboxed-agent-worked-on)).

**What the agent is told.** It is told it starts in its own repository's copy and finds each other one at `../<name>`. Its brief lists its copies in order, each as `shop-web (branch intent/fix-login, from main)`, and names META when it is in the set and is not the agent's own repository: an intent's agent changes it only when the intent asks, a chat agent only when the person asks. It is told to read a repository's own instructions (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md`) before changing it, and to run git inside a repository's folder. An intent's agent is also told to commit its work on the branch of each repository it changes and to open that repository's pull request when it is done, to leave the repositories it did not change as they are, and, where a repository has no remote, to leave the commits on its branch and say so.

Claude Code, started in the agent's own copy, reads that copy's `CLAUDE.md`, `.claude/settings.json` and `.mcp.json` as it reads a project's, so the copy's settings apply as a project's do (its permissions, its environment and its Claude Code hooks, which run commands; the servers `.mcp.json` names start and can run commands on the runtime), and its auto-memory is the repository's. The registered repository's `.claude/settings.local.json` is copied into the own copy when the copy is made, where git ignores it there. Each other copy is given to Claude Code as an extra folder, which it reads no settings from, so Helmsmith gathers each other copy's deny rules (from its `.claude/settings.json` and its repository's `.claude/settings.local.json`) and gives them to Claude Code with each turn in a file of their own, which adds them to the own copy's settings, each relative path made absolute to its copy. Another copy's rule that names no path (a command, a tool, a web host) applies to the whole turn, in every copy, the agent's own included. META's copy gives none; when Helmsmith cannot read its own record of which repository is META, META's copy gives its rules as any other copy does. A settings file that cannot be read as settings gives none: one that is a link or sits in a `.claude` folder that is a link, one that is not a plain file, one past 256 KiB, one whose text is not UTF-8 or not JSON, or one whose `deny` is not a list. A rule not in a permission rule's form is left out, and so are a copy's rules that name a path when the copy's own folder holds a character a rule's pattern reads (`*`, `?`, a bracket or a backslash). The rules carried to a turn are limited: at most 1,000 rules, each at most 1,024 characters once made absolute, and 128 KiB together; a rule past these limits is left out. The turn's start says in the chat which repository's rules do not apply: `Could not read shop-api's Claude Code settings, so its deny rules do not apply to this turn.` when none of its settings files could be read, or `Some of shop-api's Claude Code deny rules could not be read, so they do not apply to this turn.` when some of its rules, or one of its two files, could not. These rules guard against mistakes, not against an agent that sets out to get around them: the agent can change another copy's `.claude/settings.json`, and the next turn gathers what it wrote. Claude Code does not load another copy's `CLAUDE.md` at start, so its brief tells the agent to read a repository's instructions before it changes that repository. Nothing is said here of what Claude Code loads from another copy later, or of the skills, commands and subagents it may find there: no run has shown it. (git's own hooks are another thing: a repository's `post-checkout` hook runs as each copy is made, as said above.)

agy, started in the own copy, loads that copy's `AGENTS.md` and `GEMINI.md`. It has no way to be given the other folders, so its brief names them. Its shell reaches each one at `../<name>`; its file tools take only absolute paths, so they reach another copy by its full path and refuse `../<name>`. No settings file of a repository changes what it may do, and nothing has shown that it leaves a copy's `.agents/` folder (its rules, skills and workflows) alone, so take it that those may reach it.

An agent made before this version runs its program in the folder that holds the copies, as it did: Claude Code there loads a copy's `CLAUDE.md` only once the agent reads a file in that copy, reads no copy's `.claude/settings.json` and may start the servers a copy's `.mcp.json` names, and agy loads no copy's `AGENTS.md` or `GEMINI.md` by itself, so the agent reads a copy's instructions because its brief tells it to.

**A later start of an intent** uses its copies as they are. A copy whose folder is gone is made again on its branch, and a worktree of the repository left at a copy's place on the intent's branch is taken up as it is. Anything else at a copy's place (another folder, a file, a link) refuses the start, and so does a copy made again whose branch is checked out in another working copy (your own checkout, say). A copy of a repository the intent no longer names stays as it is and is never checked; the brief lists it after the set's copies. A copy of META kept from an earlier start while META is left out is kept the same way, but the brief does not name it. A start that is refused part-way takes back only the copies it made, with the branches it made for them while they still point where they were made: the copies it used as they were or took up are never touched.

<a id="a-copy-made-again-on-a-branch-a-sandboxed-agent-worked-on"></a>**A copy made again on a branch a sandboxed agent worked on.** Once any agent of an intent has worked in a sandbox or a container, or one of its copies was cut from a branch such an agent worked on (below), or the start is a Strands Box one, a copy made again on its branch runs nothing of its repository's on what that agent wrote: none of the repository's hooks runs in the copy, and no attribute is read, so no filter of your configuration runs on its files, whatever the branch's `.gitattributes` choose. (On some git versions, a `reference-transaction` hook you configured runs once the worktree is first added, in your own repository's folder and never in the copy, given only branch names and commit ids, with none of the branch's files present.) A copy cut from a branch an agent in a sandbox or a container worked on is made the same way: an intent's base branch (the idea agent's branch an implementation intent starts from, say), and the branch a chat agent is made from (**Start an agent from this branch…**). Such a branch is one Helmsmith has an agent of, open or closed, in a sandbox or a container, on that branch of that repository, or in an intent or a chat agent's session with a copy of that repository on it; or one a copy of that repository is on that was itself cut from such a branch, or made again on one. The copy is filled with no conversion an attribute asks for: a Git LFS file stays a pointer, and `git status` there may show files an attribute would convert as changed until you check them out again yourself. Such a copy needs git 2.40 or later on this computer and a repository whose `.git/info/attributes` is absent or empty; otherwise it is not made and the start is refused, as for any copy git could not make.

Files and Changed files read the copies of an intent, or of a chat agent's session, that any agent worked on in a sandbox (of any kind) or a container, open or closed, as they read a Strands Box agent's: the daemon's git takes each copy's git folders from Helmsmith's records and reads no attributes, so no filter, diff driver or text conversion runs, whoever's agent is shown ([Strands Box](sandboxes.md#its-box-and-the-other-repositories)). They read the same way the copies of an intent or a session any of whose copies was made as above, with nothing of its repository's run: Helmsmith records that when the copy is made, or taken up after a start stopped partway where it would have been made so, and keeps it after the copy is removed. So the copies of an agent made from such a branch, and of an implementation intent started from a sandboxed idea agent's branch, run no filter when Files and Changed files read them, even when no agent of that intent or session ever ran in a sandbox or a container.

A start whose repository cannot be used makes nothing. Send answers the refusal and the intent stays Complete, with the sentence as its start error; a queued intent stays Queued with it, and the queue tries it again at a later pass.

**The set's refusals.** `<unit>` is `intent-<id>` or `session-<id>`. An intent's start error is the sentence alone, but for the daemon's stop, which is `could not start the agent: The daemon is stopping.` The daemon's log holds the code, never the sentence.

| Code | The sentence |
| --- | --- |
| 409 `repository_unusable` | `<name> cannot be used for this intent: its folder is gone.` (or `it has no source control`, `it is not on this runtime`); for a chat agent, `<name> cannot be used: its folder is gone.` (or the same two); for a repository this runtime does not know, `One of the repositories this intent names cannot be used: it is not on this runtime.` |
| 409 `worktree_exists` | `<name> cannot be set up: worktrees/<unit>/worktree/<folder> is in the way. Move or delete that folder, then start again.` |
| 409 `branch_exists` | `<name> cannot be set up: its branch <branch> is already there for other work. Make a new intent to work on another branch.`, or, for a copy made again on its branch, `<name> cannot be set up: its branch <branch> is checked out in another working copy. Switch that copy to another branch, then start again.` |
| 500 `git_error` | `<name> cannot be set up: git could not make its working copy.` (any other failure of git, or a copy's place that cannot be read; what git said is not kept, since it can name paths) |
| 409 `working_copies_unavailable` | `The daemon is stopping.` (the daemon stopped while the set was being made, and what it had made was taken back) |

**Closing** an agent keeps every copy, as a worktree was kept.

**In Docker Sandboxes.** A worktree agent in Docker Sandboxes gets the same set inside its sandbox: its own repository in the sandbox's own copy, and each other one mounted read-only (so the sandbox can read every file in its folder) and cloned inside at `/home/agent/repos/<name>` on the unit's branch, whose commits come back to that repository after each turn ([its sandbox and the other repositories](sandboxes.md#its-sandbox-and-the-other-repositories)).

**In Strands Box.** A worktree agent in Strands Box gets the same set on this computer, in a box whose project is the folder that holds the copies, where it can commit on its own branch in each copy and also write each repository's objects, but never its configuration, its `info/` or its hooks; a later start of its intent without a sandbox is refused, a repository's own Claude Code settings do not reach it, and Files and Changed files browse its set ([its box and the other repositories](sandboxes.md#its-box-and-the-other-repositories)).

**What gets no set.** A repository without source control (its agent works in its folder); a container agent, which keeps one repository, as before (an intent's other repositories are named to it, as `This intent also names other repositories (shop-api). They are not in this folder: work here only, and say what each of them would need.`); and every agent made before this version.

**Source control is not switched while a repository is in use.** Turning a repository's source control off (or on) is refused while an agent that is not closed works in it or in a copy of it, or an intent that is not resolved names it among its other repositories: the daemon answers 409 `repo_in_use`, `this repository is in use by an agent that is not closed or an intent that is not resolved`, and the app says `Close the agents and resolve the intents that use this repository first.`

<a id="working-copies-in-the-app"></a>**In the app.**

- New agent's menu (the button beside **New agent**) ends with `New agents get a working copy of every repository with source control on this runtime.` while the runtime's new agents get them (its default isolation is a worktree, with or without a sandbox), and not otherwise. **New agent** itself makes its agent with them, each that can join ([left out, or refused](#left-out-or-refused)). While its agent's working copies of two or more repositories are being made, the line under the pane's header (in the compact pane, New agent's tooltip) says `Making a working copy of each repository…`.
- An intent's New intent screen and its detail show, under its repository, **Also works in**: each other repository with source control on this runtime, with a box. Ticking one adds it to the intent's working copies at its next start. While the runtime's new agents get working copies and the intent does not name it, the META repository's row reads `shop-meta (META, always included)`, is ticked and cannot be changed: META joins each start when it can be used ([left out, or refused](#left-out-or-refused)). A META the intent names shows as an ordinary row that can be unticked, which leaves META to join as it does for every intent. While new agents get no working copies, it is a row like the others. The list can be changed whenever the intent's title and kind can, between starts too, and the daemon's answer moves the box. Past 30, the daemon's sentence says so.
- Files shows each working copy's folder at the top with a repository icon, described as `Working copy` to a screen reader.
- Changed files has one section per working copy, in the set's order, headed like `shop-web · Against main`, each with its files and its own `Only the first 1,000 changed files are shown.`. A copy with none says `No changes yet.`, one read past its time `Took too long to read. Press ↻ to try again.`, one whose folder is gone `This working copy is no longer on disk.`, and one git could not read `This working copy could not be read.`. The panel's title counts the files of all of them.
- Settings → Source repositories adds, under the META repository's tag, `Every agent's folder holds a working copy of it.` while new agents get working copies; it holds one when it can be used ([left out, or refused](#left-out-or-refused)).
- Closing an agent with working copies of two or more repositories asks with `Its chat tab closes and it leaves the list. Its working copies stay on disk.`; with one, as for a worktree, `Its chat tab closes and it leaves the list. Its worktree stays on disk.` An agent in Docker Sandboxes with copies of two or more repositories asks with `Its chat tab closes and it leaves the list. Its sandbox is removed, with any change it did not commit. Its branches stay on this computer.` ([closing](sandboxes.md#closing)).

## Choosing

**Settings → Agent defaults → Isolation** sets the runtime's default for new agents: **Worktree** (first, and the default) or **Container**. A repository without source control has only its folder, whatever the default says.

The first container agent on a runtime starts there:

1. Choose **Container** under Isolation. Until then the group says "Docker is checked only once Container is chosen or an agent runs in a container."
2. Press **Check**. The line says whether Docker can be used ([finding Docker](#finding-docker)).
3. If the image is not built, press **Build image** ([the image](#the-image)).

From then on New agent's menu (the button beside **New agent**) offers the other isolation as a second entry for each repository that has source control: `<name> in a worktree` while the default is Container, and `<name> in a container` while the default is Worktree and a container agent is open; **New agent** itself makes the agent with the default. So a runtime set back to Worktree keeps offering containers while one is open, once Docker has been checked (**Check** under Isolation). An intent started from a branch of this computer (a base branch, or feedback) always gets a worktree.

A choice made in Settings applies to agents made after it; an agent already running keeps its own. The default belongs to the runtime: each runtime's daemon keeps its own, and a runtime set to Container does not change another one.

## What a container can and cannot touch

- **Nothing of this computer's folders is mounted.** The container starts from what the remote has: it clones the repository's remote, so work that was not pushed and branches that exist only here are not in it.
- It runs as a user named `agent` (uid 1000), with no capabilities, no new privileges, the engine's default network, at most 512 processes, and the memory and CPUs set under Isolation ([limits](#limits)).
- It can use the network and the sign-in it is given ([the sign-in](#the-sign-in)). It is given no push token: [delivering](#delivering) is done by the daemon, in a short container of its own.
- Its work lives in two volumes of Docker's ([volumes](#volumes)), not in a folder of this computer. Helmsmith shows no path for it.

## Finding Docker

The daemon looks for docker in the folders of its own PATH, then in /opt/homebrew/bin, /usr/local/bin, ~/.local/bin and ~/.docker/bin. On Linux, docker in /usr/bin is found when /usr/bin is on the daemon's PATH. On a Mac, Docker Desktop's docker is found where it links it, in /usr/local/bin or ~/.docker/bin. A docker anywhere else is found only when the daemon is started by hand with --docker-bin and its path.

Helmsmith asks Docker nothing until Container is chosen or an agent runs in a container, and it never installs Docker. **Check** under Isolation asks it, and the line says:

| State | The line |
| --- | --- |
| Ready | `Docker 27.3.1 is ready.` (with the version Docker reports) |
| Not installed | `Docker is not installed. Helmsmith does not install it: get it from docker.com or your system's package manager, then press Check.` |
| Installed, not running | `Docker is installed but not running. Start it, then press Check.` |
| Too old | `Docker 19.3.0 is older than Helmsmith needs (20.10 or later).` |
| A file that cannot run | `The Docker program --docker-bin gives (/path/to/docker) is not a file that can be run. Start the daemon with another --docker-bin.` |
| Looking up is switched off | `Containers do not run here: this daemon was started with HELMSMITH_NO_ENGINE_LOOKUP=1 and no --docker-bin (the repository sets that variable for everything cargo runs). Start it with HELMSMITH_NO_ENGINE_LOOKUP=0 to use containers.` |

Other lines the group can show: `Docker has not been checked yet. Press Check.` (Docker is wanted and has not been asked), and `Docker's state could not be read from this runtime.` (the daemon did not answer; **Check** tries again). With Docker not ready, the group shows no image row, so there is no **Build image**. New agent's menu still offers a container: choosing it while Docker cannot be used ends with the daemon's sentence in the notice "Could not create the agent". The entry `<name> in a worktree` stays usable under a Container default.

## The image

The image was called `smithagents-agent:1` before the product was renamed. That image is left where it is and is not used: build `helmsmith-agent:1` once, then remove the old one by hand with `docker image rm smithagents-agent:1` if you want the space back.

A container runs from an image on the runtime. **Build image** builds `helmsmith-agent:1` on the runtime, after you confirm ("Build the agent image? It downloads about a gigabyte and takes a few minutes. Nothing is installed on this computer."):

- The daemon sends a Dockerfile to Docker: a Debian slim base pinned by its digest, `git`, `curl` and `ca-certificates`, a fixed release of mise checked against its SHA-256, and Claude Code installed through mise's own package.
- It takes a few minutes and about a gigabyte. Nothing is installed on this computer: the image lives in Docker.
- The row says `Building helmsmith-agent:1…` while it runs, with no button, and `helmsmith-agent:1 is built.` after. A build runs at most 30 minutes, and one at a time. A daemon with no app connected keeps running while it builds.
- The daemon never pulls an image and never builds one by itself: it builds when you press **Build image**, and only while Docker is wanted.
- A failed build shows the last line Docker printed, as `The image build failed: …` (`The image build failed, and Docker said nothing about why.` when it printed none; `The image build did not end within 30 minutes.` when it ran out of time), and the row offers **Build image** again. It is not tried again until you press it.

**Use my own image** names an image that is on the runtime already: the daemon never fetches it. Its help line says: "It must hold git and claude, a user named agent (uid 1000) and the folders /work and /home/agent." The field takes **Save**, and empty means Helmsmith's own. While one is named, the row says `<name> is on this runtime.` or that it is not, and offers no **Build image**.

## The sign-in

A container cannot use a folder or a machine's login: nothing of this computer is in it. Its Claude Code signs in with a token that the daemon gives it for each turn: put `CLAUDE_CODE_OAUTH_TOKEN` in `[agent_env]` of `secrets.toml` ([the agent's environment](plugins.md#the-agents-environment)). `claude setup-token` prints one; make one for this use. An agent can print the token it is given, so a token made for it, not your everyday login, is the one to give.

## Delivering

A container agent cannot push: it holds no push token. **Deliver changes**, in the bar above the agent's chat, has the daemon push in a short container of its own, with the token of `[container_git]` in `secrets.toml` for its host, else the sign-in of the plugin that serves the remote's host on this runtime ([hosts](hosts.md#delivering-a-container-agent)):

```toml
[container_git]
token = { env = "GITHUB_TOKEN" }   # a pointer, as [agent_env]'s are
user = "x-access-token"            # the default
host = "github.com"                # the default: the one host the token is offered to
```

- The token is a pointer, as the variables of `[agent_env]` are ([the pointers](plugins.md#the-agents-environment)), never a value. The agent never holds it, and Settings shows it among the secrets as "Delivering from containers", with no way to change it there: edit `secrets.toml`.
- Deliver changes pushes **commits** only. Changes that were not committed are not pushed, and the bar says `Some changes are not committed, so they were not pushed.`
- A push says `Delivered 1a2b3c4 to origin as agent/mercury-1a2b3c4d.` (the commit and the branch named after the agent). When the plugin that serves the remote's host declares a compare page (GitHub's does, for github.com), the bar then offers **Open compare page**. Once the agent is delivered, **Open pull request…**, left of **Deliver changes**, opens a pull request through that plugin when it opens pull requests: from what was last delivered, once you approve the request it plans ([opening a pull request](hosts.md#opening-a-pull-request)).
- A repository whose remote is not an https address (an ssh remote, for one), or that has no remote, is refused when the container agent is created, and again at Deliver. Deliver changes also needs a token for the remote's host: `[container_git]`'s, which is given only to its `host` (a token there that does not resolve is refused, and no plugin is asked), else, for a host that is a full host name, the sign-in of the plugin that serves it. With neither, it says `Delivering needs a token for <host>: add [container_git] with a token to secrets.toml.`, or, when the plugin that holds that host is turned on and gives git its sign-in, `Delivering needs a token for <host>. Sign in to <plugin> on this runtime, or add [container_git] with a token to secrets.toml.`, followed, when the plugin says, by why it gave none. With no `[container_git]` token for it, a remote whose host is not a full host name (a port, no dot, a `.` or `-` at either end, or a character other than a-z, 0-9, `.` and `-`) gets no plugin's sign-in, and is refused with `Delivering needs a token, and a plugin's sign-in is given only to a full host name such as git.example.com, with no port.`; a remote with a port is always refused, since `[container_git]` cannot name a port. When a `[container_git]` token for another host was withheld, the refusal ends with ` [container_git]'s token is given only to its host (github.com unless the table names another).` The same token clones a private repository when the agent is made, and the clone and the push go on only when git names the remote's address itself ([where the sign-in goes](hosts.md#where-the-sign-in-goes-and-does-not)); a clone that fails for want of one says `The clone of the repository failed: <git's line>.`, then how to give a token, as Deliver changes does.
- **Deliver changes** is offered only while the agent is idle or done.
- What the image's own git configuration can and cannot do with the token is in [the boundary](hosts.md#where-the-sign-in-goes-and-does-not)'s words: git's helper gives the token only to the exact host, and a hook of the image's own runs with the token in its environment.

## Closing

Closing a container agent removes its two volumes. If it holds work that was not delivered, the daemon asks first, and the app asks again, in a second question that says what would be lost. Only **Close and discard** closes it anyway; **Cancel** keeps the agent. Deliver it first to keep its work.

## Limits

Each container gets at most the memory and the CPUs under Isolation (4096 MB and 2 CPUs unless changed). A container agent counts as a running agent for **Agents working at once** ([limits](limits.md#agents-in-containers)). On Docker Desktop the machine's memory and CPU readings do not see inside its virtual machine, so these caps are what holds a container there.

## Volumes

Each container agent has two Docker volumes: `sa-<id12>-work` (at `/work`) and `sa-<id12>-home` (at `/home/agent`), labelled `helmsmith.home` and `helmsmith.agent`. Volumes and containers made before the product was renamed carry `smithagents.home` and `smithagents.agent` instead; the daemon reads both, so an older agent's volumes are still found and swept. `<id12>` is the first 12 hex digits of the agent's id, without dashes. The daemon removes an agent's two when the agent closes. A volume of no agent the daemon knows is kept: the daemon never removes it.

To find them by hand:

```sh
docker volume ls --filter label=helmsmith.agent \
  --format '{{.Name}} {{.Label "helmsmith.agent"}} {{.Label "helmsmith.home"}}'
```

This lists each volume with its agent's id and its home's label. The agents a runtime knows are the `id` column of the `agents` table in its home's `smithagents.db`:

```sh
sqlite3 /path/to/home/smithagents.db 'select id from agents'
```

Run it on a copy of the database, or with the daemon stopped. A volume whose agent is not among them belongs to no agent. The home label is the first 16 hex digits of the SHA-256 of the home's full path, so the volumes of a scratch home and of the everyday one are told apart:

```sh
printf %s "$(realpath /path/to/home)" | shasum -a 256 | cut -c1-16
docker volume ls --filter label=helmsmith.home=<those 16 digits>
```

To remove an agent's two:

```sh
docker volume rm sa-<id12>-work sa-<id12>-home
```

Restoring an older copy of the state database leaves the volumes of the agents made since then; they are found and removed the same way.

## Going back to an older version

A daemon from before containers cannot be given this version's files without care:

- It refuses a state database that has run this version's migration. Copy `smithagents.db` before upgrading, and put the copy back to go back.
- It refuses a `secrets.toml` that holds `[container_git]` (`[container_git] is not a plugin id`). Remove the table first.
- Working copies add migration `0024_working_copies.sql`: the `work_sessions` and `working_copies` tables, and new columns on agents (`work_session_id`, `has_set`) and on intents (`more_repo_ids_json`, `work_branch`). It adds and never rewrites. A daemon from before it refuses a database this one has opened: **copy `smithagents.db` first** if going back matters.

## Sandboxes

An agent in a container takes no sandbox: its container keeps it apart.

A sandbox adds to a folder or worktree agent's isolation a limit on what its program can reach, its secrets kept out of its hands and a record of what it did. Choose it in Settings or in New agent's menu. See [sandboxes](sandboxes.md).

## Manual check before release (for testers)

No automated test runs Docker, an agent program or the network. After a build, with `HELMSMITH_RUNTIME_HOME` set to a scratch directory (`/path/to/scratch`) and Docker installed, check:

1. Settings, Isolation: choose Container, press Check: `Docker <version> is ready.`, with Docker Desktop's `docker` found through `/usr/local/bin` or `~/.docker/bin` and no setting. Quit Docker and press Check: `Docker is installed but not running. Start it, then press Check.`
2. Press Build image and confirm: `Building helmsmith-agent:1…`, then `helmsmith-agent:1 is built.` Then `docker run --rm helmsmith-agent:1 claude --version` and `docker run --rm helmsmith-agent:1 git --version` print their versions, and `docker run --rm --user 1000:1000 helmsmith-agent:1 sh -c 'id -u; stat -c %u /work /home/agent'` prints `1000` three times. Once on an Apple silicon Mac and once on an x86-64 machine.
3. With `CLAUDE_CODE_OAUTH_TOKEN` in `[agent_env]`, New agent's menu, `<repository>` (Container is the default since check 1), one small message: the reply streams in; a second message continues the same conversation.
4. With a scratch repository of your own on github.com and a `[container_git]` token that may push to it: make a commit through the agent, press Deliver changes: `Delivered <7 hex> to origin as agent/<name>-<8 hex>.`; Open compare page opens the compare page; the remote has that branch and nothing else changed. Then, with GitHub's plugin signed in and listing that repository, Open pull request… beside Deliver changes opens the form, whose first line ends `It opens from what was last delivered, <7 hex>, not from commits made since.`; Review plan… shows the request, and Approve opens the pull request. Once more with no `[container_git]` and GitHub's plugin signed in: the agent is made, delivers with that sign-in, and its pull request opens.
5. Quit the daemon during a turn: at its next start, `docker ps -a --filter label=helmsmith.agent` lists nothing. Do the same by stopping a turn from the app.
6. Give containers 512 MB and ask for a task that needs more: the turn ends with `The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept.`
7. Remove an idle container agent's `sa-<id12>-work` by hand and send it a message: `The work of this agent's container is gone: its volume was removed outside Helmsmith. Close the agent.`
8. Close a container agent with a commit that was not delivered: the second question appears; Cancel keeps the agent; Close and discard closes it and `docker volume ls --filter label=helmsmith.agent` no longer lists its two volumes.
9. Make a Workspace whose runtime is this computer with Agent isolation Container: once it connects, Settings, Isolation shows Container, and app-workspaces.json no longer holds the key.
