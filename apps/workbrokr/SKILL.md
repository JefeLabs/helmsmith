---
name: work
description: Start, run, finish and audit area-based work with `work` (@helmsmith/workbrokr). Fires when the user wants to begin an effort on a part of the application ("start work on applications", "new effort on org/team", "open the cart area"), needs a slot or a running stack for a worktree, asks which slot or worktree to use, wants to open the effort's pull request, wants to finish or park an effort, or asks to clean up, retire or audit worktrees and slots. One worktree per area, branches are <type>/<area>, every effort starts from the latest base branch, no work ever happens on develop. Also resets a slot's database on request, and runs a project's whole stack over several repositories as an instance, with no effort, when the user needs it running (`work stack`). CLI (`work start|promote|status|pr|reset|finish|reap|retire|audit|env|stack`) and MCP tools (`work_start`, `work_promote`, `work_status`, `work_pr`, `work_reset`, `work_finish`, `work_reap`, `work_audit`, `work_env`).
---

# work

> The whole arc, from `work start` through tasks, `work pr`, `finish` and `retire`, with storybrokr and pritty's parts: [The life of a worktree](https://github.com/JefeLabs/helmsmith/blob/main/docs/work-lifecycle.md).

`work` owns the lifecycle of a piece of work in a repo that has a `helmsmith.config.{ts,mjs,json}`: it creates or reuses the **area's** worktree on a `<type>/<area>` branch, syncs it from the base branch, refreshes it, leases what the mode needs (a **slot** for `fullstack`, a storybrokr instance for `frontend`), writes the per-worktree config, runs it, and later finishes, expires, retires and audits it. State lives in one registry under `~/.cache/helmsmith`.

## Rules an agent applies before calling it

- **Never commit on the base branch** (`develop` here) or on `stage`/`prod`: the hooks refuse, and the main checkout is a mirror. Work only inside the worktree `work start` prints.
- **Pick the area from the manifest** (`work status --json` lists them). Areas are leaves like `org/applications`; the branch becomes `feature|chore|fix/<area>`.
- **Pick the type by intent** (`feature` new behaviour, `fix` a defect, `chore` tooling/docs) and **the mode by what you must run**: `fullstack` when the backend or database is involved, `frontend` when a scoped Storybook is enough (add `--story <path>` to boot one).
- **Read refusals, do not bypass them.** Exit code 2 is a rule saying no; the first stderr line (or the JSON `code`) says which:
  - `EFFORT_OPEN`: someone holds this area (the message names the session). Ask, wait, or `--join` to work in the same checkout on purpose.
  - `SCOPE_CONFLICT`: another effort holds overlapping paths. Pick another area or wait for it to finish.
  - `SYNC_CONFLICT`: the merge from the base branch conflicts. Resolve it in the worktree the message names, commit, rerun with `--no-sync`.
  - `DIRTY_WORKTREE` on finish: commit, or `work finish --park` to commit as `wip(<area>)` and push.
  - `COMMONS_LOCKED` at commit time: a cross-cutting effort owns that shared code for a few hours; wait or coordinate.
- **Subagents** spawned from the worktree work inside the same effort (same branch, same leases, same session). They must not create their own git worktrees (no `isolation: "worktree"`); a subagent that needs its own stack starts its own effort with `work start` or joins this one with `--join`.
- **Never run the project's tools from outside the worktree** and never bypass `make`/`work` to reach a port directly: slot 0's ports belong to the human.

## The loop

1. `work status --json` → what is open, by whom, and which areas exist.
2. `work start --area <area> [--task <slug>] --type <type> --mode <fullstack|backend|frontend> [--scopes <glob>...] [--story <path>] --json` → the effort record, the worktree path, the leases (ports under `leases[].ports`). `cd` into `effort.worktree`.
3. Work there. `work env --area <area>` prints `PORT_*`, `SLOT`, `LOG_DIR`, `STORYBROKR_HOST`, `MODE` when a tool needs them (also written to `.env.slot`). Service logs are in `<worktree>/.logs/<service>.log`. When the slot's database is polluted (a failed run, old data), `work reset --area <area>` stops the app services, recreates the database, starts them again and seeds; `work start --reset-db` does the same before a fullstack start. A migration landing on the base branch triggers the reset on its own.
4. `work finish --area <area> [--task <slug>] [--into-area]` (or `--park`) when done: the runner stops, leases and any worktree `storybrokr` instances are released, the branch is pushed (or merged into the parent area branch with `--into-area`); area worktrees stay, task worktrees are cleaned up. Open the PR from the branch.
5. `work retire --area <area>` only when an area is being removed for good (archives evidence first; refuses unpushed work). `work retire --worktree <path> [--keep-branch]` removes any one linked worktree of this repository, `work`'s or not, with or without a manifest; it refuses dirty or unpushed work (a submodule's and a nested repository's included), a detached HEAD, a stopped rebase or merge and a mount point inside, and a rerun finishes a removal that was cut off. Ignored files go with the folder: `.env`, local config, build output; copy out what you need first. Use it, never a raw `git worktree remove`.
6. `work reap` expires idle leases and stops idle instances; `work audit --json` lists unsaved or unpushed work, stray worktrees, aging leases, drift, stale notices and instances whose state folder is gone.

## A whole stack: `work stack`

When the manifest has a `stack` section, `work stack` runs one copy of the whole stack (the services of this repository and of the sibling repositories `stack.repos` names) as an **instance**: a slot lease with no effort, no area and no branch. Use it when you need the whole stack running, such as an API from one repository behind a web app from another; for work on one area of this repository, `work start` stays the loop. The manifest is always read from the main checkout, never from a copy.

- **Before `up`:** `work stack describe --json` says what the stack needs: its repositories (`present` for each), its services in start order, and the names of its secrets. Each sibling is looked for beside the main checkout. If you work in copies, map each one with `--repos '{"api":"/path/to/copies/shop-api"}'`, absolute folders only.
- **Secrets:** `up` and `restart` need every name in `stack.secrets` in their environment, or they refuse with `SECRET_MISSING`. Never put a value on the command line or in a file, and never ask the user to paste one into the chat. Ask the user to set it in the environment the command runs in, with test keys only.
- **Name your instance** after your work (letters, digits, `.`, `_`, `-`, at most 64). `up` of a name that already runs returns it and starts nothing. Read `services[].port` from the JSON and reach the stack only on those ports.
- **Keep it alive or let it go:** `touch` while you still use it, `down` when you are done. An idle one is stopped at its idle time (`--idle-hours`, at most 168) by `work stack reap` or `work reap`.
- **Instances you did not start are someone else's:** `status` and `describe` may be read freely, but never run `down`, `restart` or `touch` on them. Never run `down --purge` on an instance you did not start: it deletes the data its services keep for the slot.
- **Logs** are in the instance's state folder (`logDir` in the JSON), one file per service plus `refresh.log`, outside every repository. A service's own log is not masked, so do not paste it anywhere a secret must not go.

## Commands

| Command | Purpose |
|---|---|
| `work init --project <name> --service name=port… [--base-branch b] [--storybook-host dir] [--no-hooks] [--force]` | Write a starter manifest, claim the port ranges, install the hooks |
| `work hooks install [--project-root dir]` | Install the hooks in a clone whose manifest already exists |
| `work start --area a [--task slug] --type t --mode m [--scopes g...] [--story p] [--join] [--no-sync] [--reset-db] [--json]` | Begin (or join) an effort; `--reset-db` recreates the slot database first |
| `work promote --area a [--task slug] --mode <backend\|fullstack> [--json]` | Promote an open effort's mode and lease a slot |
| `work reset --area a [--task slug] [--json]` | Fresh database for an open fullstack/backend effort: stop app services, `postgres.reset`, start, `postgres.seed` |
| `work status [--area a] [--task slug] [--json]` | Efforts, leases, drift, notices |
| `work env (--area a [--task slug] \| --slot n) [--json]` | Slot-derived variables (`SLOT`, `PORT_*`, `LOG_DIR`, `STORYBROKR_HOST`, `MODE`) |
| `work finish --area a [--task slug] [--into-area] [--park] [--force] [--json]` | Stop, release, push (or merge task into area) |
| `work reap [--dry-run] [--json]` | Expire idle leases, then stop the instances past their idle time |
| `work retire --area a [--json]` | Archive and remove an area's worktree, and drop the database of the slot it last used if that slot is free (destructive) |
| `work retire --worktree p [--keep-branch] [--json]` | Remove one linked worktree by its path, and its branch when other refs hold every commit (destructive; `--keep-branch` keeps the branch; a base branch, origin's default, the manifest's base or protected branches, a branch checked out elsewhere, or a bare main repository's HEAD branch is always kept; ignored files go with the folder) |
| `work audit [--json]` | What would otherwise be forgotten |
| `work plugin sync <effort\|lease\|instance> [--cursor c]` | One page of JSON of every effort, lease or instance in the registry, in id order, for a tool that lists them (a command plugin); give `next_cursor` back for the next page. Reads only: no project, no lock, no writes |
| `work stack describe [--repos json] [--json]` | What the stack needs (repositories, services, secret names, browser), read from the main checkout; writes nothing |
| `work stack up --instance n [--repos json] [--state-dir d] [--idle-hours h] [--json]` | Start one instance of the whole stack on a leased slot, from this folder and the sibling folders; prints the instance with its ports |
| `work stack status [--instance n] [--no-probe] [--json]` | The project's instances, or one: state, step, slot, ports, health; does not touch |
| `work stack touch --instance n [--json]` | Move the instance's idle stop to its idle hours from now |
| `work stack restart --instance n [--service s] [--json]` | Stop, refresh and start the instance's services, or one |
| `work stack down --instance n [--purge] [--json]` | Stop the instance and free its slot; `--purge` also removes the slot's data (destructive) |
| `work stack reap [--dry-run] [--json]` | Stop the project's instances past their idle time; never an effort |
| `work mcp` | MCP stdio server |

Every command but `plugin sync` (which needs no project), `stack` (run from inside the stack repository's folder), `mcp`, `init` (`--repo-root`) and the hook entry points takes `--project-root <dir>`; without it the repo is the main checkout of the current directory. Exit codes: 0 ok, 2 refused, 1 error.

## MCP tools

`work_start { area, task?, type, mode, scopes?, story?, join?, sync?, resetDb? }`, `work_promote { area, task?, mode }`, `work_status { area?, task? }`, `work_reset { area, task? }`, `work_finish { area, task?, intoArea?, park?, force? }`, `work_reap { dryRun? }`, `work_audit {}`, `work_env { area, task? }`. Results are the same JSON the CLI's `--json` prints; failures set `isError` with `{ code, message, details? }`. `work stack` has no MCP tool: call the CLI with `--json`.

## Error codes

Refusals (exit 2): `MANIFEST_INVALID`, `AREA_UNKNOWN`, `TASK_INVALID` (a `--task` slug that is not lowercase letters, digits, `_` and `-`, at most 48, without `--`), `TYPE_UNKNOWN`, `MODE_UNKNOWN`, `MODE_MISMATCH` (the open effort's mode does not cover the one asked for: `work promote` it first), `SCOPE_REQUIRES_TASK` (`--scopes` narrowing needs `--task`), `SCOPE_OUTSIDE_AREA` (a narrowed scope outside the area's scopes), `PR_CLOSED` (`work pr`: the stored PR was merged or closed; `--force` opens a new one), `MAIN_CHECKOUT`, `PROTECTED_BRANCH`, `EFFORT_OPEN`, `EFFORT_NOT_FOUND`, `SCOPE_CONFLICT`, `COMMONS_LOCKED`, `NO_FREE_SLOT`, `LEASE_NOT_FOUND`, `PORT_RANGE_TAKEN`, `SYNC_CONFLICT`, `DIRTY_WORKTREE`, `UNPUSHED`, `RESOURCE_UNKNOWN` and `CURSOR_INVALID` (`work plugin sync` only), `WORKTREE_INVALID`, `WORKTREE_LOCKED`, `DETACHED_HEAD`, `OPERATION_IN_PROGRESS`, `FOLDER_CHANGED` (a cut-off retire's folder holds a file changed since it was marked, which git status may not list: move it away, then retire again), `FOLDER_UNREADABLE` (a folder in the worktree it has no permission to read, inside a `.git` folder or a bare repository too, or the worktree's registration or the repository's `worktrees/` folder it cannot search, or the token file in the registration it cannot read, on a rerun or as the folder is deleted, `path` naming the one at fault: make it readable, then retire again), `FOLDER_UNWRITABLE` (a folder in the worktree it cannot write or enter, such as root-owned build output from a container: give it back to the user or delete it, then retire again), `MOUNT_POINT` (a folder in the worktree on another file system, which the removal would cross into: unmount it, then retire again), `NAME_NOT_UTF8` (a name that is not valid UTF-8, which workbrokr cannot look up; each case's message gives its own way forward. In the worktree: a retire cut off part way could not be run again past it, so rename it, committing the rename if git tracks it, then retire again, or remove the worktree by hand; a repository that tracks such a name has every worktree refused until a rename is committed. In a folder above the worktree, on the path git lists: rename that folder, `git worktree repair <new path>`, then retire again, or `git worktree prune` if the folder is gone. A submodule's repository under the registration: check its commits by hand, then `git worktree remove --force` after a look at `git status`), `NESTED_REPOSITORY` (a git repository inside the worktree, bare ones included, that is not one of its submodules: outside an ignored folder always; in an ignored folder, such as a dependency checkout or a mirror, only with changes to its tracked files (edits git status does not show, to skip-worktree or assume-unchanged files, included), a stash, commits on a local branch that none of its remote-tracking branches or fetched refs hold, or on its HEAD that no tag holds either (a tag holds HEAD only, as a local tag goes with the repository), or when it cannot be read; of the bare ones only the exact shape `git clone --bare` leaves, with a remote, is a cache whose branches count as held: move it out or push first; a committed repository fixture holding an ignored file, such as a `.DS_Store`, is refused with `ignored` naming the first and `more` counting the rest: only deleting them clears it, and its own refs and objects may hold a commit's only copy, so push that elsewhere first; then `git clean -fdX` on that folder, the message giving the command, its paths quoted for a shell), `SUBMODULE_UNPUSHED` (a submodule's commits or stash that neither its remote-tracking branches nor the main checkout's copy of it hold, or a submodule it cannot read: its repository goes with the worktree; push it first, or fetch there if already pushed) and `FOLDER_NOT_MARKED` (`work retire --worktree`; the last: a folder holding something stands where a cut-off retire was deleting a worktree, without its `.workbrokr-retiring` marker, and is never deleted: move it away, then retire again to finish; an empty one is removed by a plain `rmdir`). `work stack`'s refusals, exit 2 too: `REPO_MISSING` (a repository the stack needs is not where it was looked for, `folder` naming where: clone it there, or map it with `--repos`), `SECRET_MISSING` (`missing` names the secrets absent or empty in the environment: have the user set them, test keys only), `INSTANCE_NOT_FOUND` (no instance of that name: `work stack status` lists them), `INSTANCE_STOPPING` (a `work stack down` stopped the instance during this `up` or `restart`, which stopped what it had started, or a `touch` came while it was being stopped) and `INSTANCE_BUSY` (another command, such as a restart, is at work on the instance, `step` saying what: try again once it is done). Faults (exit 1): `MANIFEST_NOT_FOUND`, `HEALTH_TIMEOUT` (the last probe output is attached), `SERVICE_FAILED`, `RESTART_FAILED` (`work stack restart` could not bring a service back: `service` names it, `null` when it failed before any service started, and `cause` the failure's own code; the other services still run), `STORYBROKR_FAILED`, `GIT_FAILED`, `PUSH_REJECTED` (`work finish` or `work pr` could not push the branch: merge `origin/<branch>` into the worktree and run it again; `finish` stopped and released nothing), `PRITTY_FAILED` (`work pr`: pritty is missing, too old or failed), `REMOVAL_FAILED` (`work retire --worktree` could not delete an entry, such as a busy file: fix that, then retire again to finish), `USAGE` (an unknown or missing option: fix the call), `INTERNAL`.

With `--json`, a failure prints its `{ code, message, details }` on stdout as the one document there (and on stderr): read stdout whatever the exit code, and check the exit code before taking it for a result. `finish` and `retire` results carry a `message`, one plain line to show.

## Opening the pull request: `work pr`

After the last commit on an effort, open its PR with the words you already know:

```bash
work pr <area> --title "feat(area): what changed" --body-file /tmp/pr-body.md   # --task <slug> for a task effort; --draft for a draft
```

`work pr` pushes the branch first, then opens the PR through `pritty pr --no-push --auto-approve --json` against the manifest's base branch, and stores `{ number, url, draft }` on the effort (`work status` shows it). Run it again and it returns the same PR; pass `--title`/`--body-file` again to update the PR's words in place. If the stored PR was merged or closed it refuses with `PR_CLOSED`; `--force` opens a new one. Write the body in the repository's PR conventions; the attribution footer comes from pritty's `prFooter`, not from you. Always pass a title and a body: pritty's AI path is the fallback, never the default. Needs `@helmsmith/pritty` 0.1.1 or newer on PATH.

`--story` takes a path relative to the manifest's Storybook host (`app-ui` in skoolscout): a folder, a story or module file, or a bare stem such as `components/discover-schools/dashboards/charts/ChartSkeleton` (storybrokr 0.3.1 or newer resolves a stem to its file).
