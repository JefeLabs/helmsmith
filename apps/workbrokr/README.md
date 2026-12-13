# @helmsmith/workbrokr

> The whole arc, from `work start` through tasks, `work pr`, `finish` and `retire`, with storybrokr and pritty's parts: [The life of a worktree](https://github.com/JefeLabs/helmsmith/blob/main/docs/work-lifecycle.md).

`work` starts, runs, finishes, expires, retires and audits **area-based work**: one git worktree per area of the application, branches named `<type>/<area>`, every effort synced from the latest base branch before it begins, slots and ports handed out by one machine-wide registry, a scoped Storybook (via [`@helmsmith/storybrokr`](../storybrokr)) for frontend work and the project's own stack for full-stack work. It is a CLI, an MCP server and a skill over the same functions. The registry, lease, scope, git and runner logic lives in [`src/core`](src/core) inside this package.

It exists because creating worktrees and stacks was easy and nothing ever closed the loop: dozens of merged worktrees, slots claimed by several checkouts, stacks running unattended for days, work that lived only on one machine, and a stray command that dialled the human's database. `work` makes finishing, expiring and auditing as cheap as starting, and turns the rules that used to live in memory notes into refusals.

## Install

```bash
npm i -g @helmsmith/workbrokr      # provides `work` and `workbrokr`
npm i -g @helmsmith/storybrokr     # only for --mode frontend
```

Node 24 or newer. Manifests may be TypeScript (`helmsmith.config.ts`), ESM (`.mjs`) or JSON.

## Set a project up

```bash
cd <repo>
work init --project my-app --base-branch develop \
  --service frontend=3000 --service backend=8443 --service postgres=5432 \
  --storybook-host app-ui
```

This writes `helmsmith.config.mjs` (edit the service commands, the scope templates, the areas and the commons), claims the project's port ranges in the registry so two projects on one machine never collide, and installs the git hooks under `.helmsmith/hooks` (commit them; each clone runs `work hooks install` once to point `core.hooksPath` at them).

## Manifest reference

| Key | Meaning |
|---|---|
| `project` | lowercase name; the registry key |
| `baseBranch`, `protectedBranches` | efforts start from and sync with the base; commits on protected branches are refused (default: the base only) |
| `worktreeRoot` | where area worktrees live (`.claude/worktrees`); each area at `<root>/<area>` |
| `branch.types` | allowed branch types (`feature`, `chore`, `fix`) |
| `slots.count`, `slots.reserved` | how many slots; reserved ones (slot 0, the human's) are never leased |
| `ports.services.<name>.base` | the slot-0 port of each service; slot N uses `base + N`; the project claims `[base, base + count)` |
| `services.<name>.{start,stop,health,healthyCodes,reset,healthTimeoutMs}` | shell commands run in the worktree with `PORT_*`, `SLOT`, `LOG_DIR` in the environment; key order is start order; `health` is polled every second |
| `storybook.hostRoot` | the package whose `.storybook` storybrokr boots from |
| `logs.dir` | per-worktree log directory (`.logs`), one file per service plus `refresh.log` |
| `env.file`, `env.template` | the env file emitted per worktree from `${VAR}` placeholders (`SLOT`, `PORT_<SERVICE>`, `PORT_STORYBOOK`, `LOG_DIR`, `PROJECT`, `AREA`, `BRANCH`, `WORKTREE`) |
| `refresh[]` | `{ when: glob, run }` commands and `{ when, mark }` marks selected by the paths a sync changed; `{ always: true, run }` runs every time; the mark `db-reset` runs `services.postgres.reset` before a fullstack start, then `services.postgres.seed` once the services are up |
| `services.postgres.{reset,seed,purge}` | `reset` recreates the slot database (a `db-reset` mark, `work start --reset-db`, `work reset`); `seed` runs after the services are back up whenever `reset` ran; `purge` drops the slot's container and volume at `work retire`, only when the slot the area last used is free |
| `scopes.frontend`, `scopes.backend` | glob templates with `{group}`, `{section}`, `{module}`; a frontend effort holds the first set, a fullstack effort both |
| `areas.<path>.{module,commons,extraScopes}` | leaves only (`shop/cart`, never `shop` and `shop/cart` together); `module` fills the backend templates; `commons` makes the area cross-cutting |
| `commons.<name>` | shared paths never held exclusively; a cross-cutting effort write-locks them briefly |
| `expiry.{slotHours,commonsHours,storybookHours}` | idle expiry per lease kind (12 / 4 / 2) |
| `archive.{paths,keepDays,keepPerArea}` | what `retire` copies out of the worktree into `.slot-archive/`, and for how long |

## Verbs

- `work start --area <area> --type <type> --mode <fullstack|frontend> [--story <path>] [--join] [--no-sync] [--reset-db]`: guards (area, type, mode, one open effort per area, scope overlap), the worktree, the branch, sync (fast-forward or merge, never rebase; a conflict stops before any lease), refresh, leases, config, run, record.
- `work status`, `work env`: what is open and the variables it runs with.
- `work reset --area <area> [--task <slug>]`: a fresh database for an open fullstack or backend effort: stop the app services (never postgres), run `services.postgres.reset`, start them again with their health checks, run `services.postgres.seed`. Refuses without an open effort, without a slot (promote first) or without a reset command.
- `work finish [--park]`: stop only the pids the lease recorded, bring the Storybook down, release leases, push, leave commons notices; the worktree and branch stay. Its JSON has a `message`, one plain line saying what happened.
- `work reap [--dry-run]`: the same for expired leases, parking the effort.
- `work retire --area <area>`: archive, remove the worktree, delete the local branches that are on origin, and run `services.postgres.purge` for the slot the area last held when no effort holds it and its ports are silent (`purgeSkipped` says why otherwise). The only destructive verb; refuses unpushed work. Its JSON has a `message` too.
- `work retire --worktree <path> [--keep-branch]`: retire one linked worktree of the repository the command stands in, any worktree, with or without a manifest. See [Retiring a worktree by its path](#retiring-a-worktree-by-its-path).
- `work audit`: dirty or unpushed worktrees, foreign checkouts, aging leases, drift, stale notices, archive size.
- `work plugin sync <effort|lease> [--cursor <cursor>]`: one page of JSON of every effort or lease in the registry, for a tool that lists what workbrokr holds page by page (a command plugin, such as SmithAgents' workbrokr plugin). See [Listing for another tool](#listing-for-another-tool-work-plugin-sync).

Exit codes: 0 ok, 2 refused (first stderr line is the reason), 1 error. With `--json`, a failure prints `{ code, message, details }` as stdout's one document and as stderr's line, so a caller reads one stream; a malformed call (an unknown or missing option) is `USAGE`, exit 1. The registry is `$HELMSMITH_HOME/registry.json`, default `~/.cache/helmsmith`, written atomically under a lock.

## Retiring a worktree by its path

`work retire --worktree <path> [--keep-branch] [--json]` removes one linked worktree of the repository it stands in, whoever made it, with or without a `helmsmith.config`. It never fetches: what it judges, it judges from local refs.

- **Which worktree.** The path is resolved (a relative path, a symlink) and must be exactly one of the entries `git worktree list` prints; that entry is what is removed, never the argument as given. A subfolder of a worktree, or a worktree that holds another, is `WORKTREE_INVALID`. It may run from inside the worktree it removes.
- **Refusals (exit 2), each leaving everything as it was:** the main checkout (`MAIN_CHECKOUT`); a locked worktree (`WORKTREE_LOCKED`); a stopped rebase, merge, cherry-pick, revert or bisect (`OPERATION_IN_PROGRESS`); a detached HEAD (`DETACHED_HEAD`): commits on no branch live only in the worktree's own HEAD and reflog, which go with it; with a manifest, an open effort working there (`EFFORT_OPEN`); changes not committed, or files git neither tracks nor ignores (`DIRTY_WORKTREE`); commits no other branch, tag or remote-tracking branch holds (`UNPUSHED`); a git repository anywhere below the worktree's root that is neither the worktree nor one of its initialized submodules (`NESTED_REPOSITORY`, naming it), as its work may be held nowhere else: a folder with a `.git`, or a bare repository, a folder holding `HEAD`, `objects` and `refs`. One outside any ignored folder, an untracked one included, is refused outright. One in an ignored folder, as dependency managers leave them (SwiftPM's `.build/checkouts` and its bare mirrors in `.build/repositories`, Terraform's `.terraform/modules`, Mix's `deps`), is judged like a submodule, by the ignore rules of the worktree or of the submodule holding it: it is refused only for a change to its tracked files (a bare one has none), a stash, or a commit on its HEAD or a local branch that none of its remote-tracking branches or tags hold, and with nothing of its own it is deleted with the folder (its untracked files too); one that cannot be read is refused. Remote-tracking means what a fetch writes: `refs/remotes`, and the refs a configured fetch refspec's destination matches, so a mirror (`git clone --mirror`, fetching `+refs/*:refs/*`) holds all its branches. A bare one in an ignored folder (as git reports it: a clone's `.git` kept under another name is not) with a configured remote URL is a cache (`git clone --bare` sets a URL and no fetch refspec, as Bundler's and similar git caches have), and its branches count as held; one with no remote is judged strictly. A folder below the root that its walks cannot read, for want of permission (`FOLDER_UNREADABLE`, naming it), is refused too, as what it holds cannot be judged; a rerun refuses one as well and keeps its mark. A folder it can list but cannot write or enter (`FOLDER_UNWRITABLE`, naming it), as a build run in a container as root leaves `target/` or `node_modules`, is refused before anything is marked, as deleting its entries needs it writable and the removal would stop part way, and a rerun refuses one before it deletes more, keeping its mark; an empty one is no refusal, as its parent deletes it. On a first retire the check does not look inside `.git` folders or bare repositories; a rerun's walk enters every folder, those included. Ignored files, build output included, are deleted with the folder.
- **Submodules.** Git keeps a linked worktree's submodules under its registration (`.git/worktrees/<name>/modules/`, deinitialized ones too), and a submodule with its own `.git` folder keeps it in the worktree: both go with the worktree, branches, tags and stash included. So only two things count as holding a submodule's commits: its remote-tracking branches, and any ref of the main checkout's copy of that submodule, which stays (`work start` clones a worktree's submodules from it, so their remote-tracking branches are that copy's local branches). Commits on a submodule's HEAD, branches or stash that neither holds, at any depth, are `SUBMODULE_UNPUSHED`, `--keep-branch` or not; so is a submodule whose repository workbrokr cannot read (it cannot tell). A submodule kept anywhere else loses nothing and is not judged. Uncommitted changes in an initialized submodule are `DIRTY_WORKTREE`, as `git status` lists them; so are files in a submodule folder that is not initialized, which it does not.
- **`--keep-branch`** lets commits nothing else holds through: the folder goes and the branch stays, whatever it holds.
- **Then:** with a manifest, the manifest's `archive.paths` are copied into `.slot-archive/<the effort's area>/` (or `.slot-archive/_worktree/<its name>/` when no effort was recorded there) and the registry's closed efforts recorded in that worktree are dropped. The folder and its registration are removed, and the local branch is deleted only when other refs still hold every commit on it.
- **Only the worktree's own branch is ever deleted.** Whatever the worktree had checked out, these are kept, and the message says why: `main`, `master`, `develop` and `trunk`; origin's default branch (`origin/HEAD`); with a manifest, its `baseBranch` and `protectedBranches`; a branch checked out in another worktree. They are judged again when the branch would be deleted, so a rerun of a cut-off removal keeps a branch checked out since. A branch kept this way keeps its commits, so `UNPUSHED` does not apply to it, as with `--keep-branch`.
- **A removal that is cut off** (a folder of hundreds of GB can outlast a time limit) finishes on a rerun. Once every check has passed, and before anything is deleted, it writes a mark under the repository's git folder (`workbrokr/retiring/`) naming the worktree's registration and its HEAD, and then a marker file, `.workbrokr-retiring`, at the worktree's root holding the mark's token. It deletes in passes: everything but the marker and the `.gitignore` files whose folder is not ignored (a cache ignored only by its own `.gitignore` of `*` keeps it too); then those `.gitignore` files, deepest first; then the marker; then the folder. A cut-off anywhere therefore leaves what is ignored still ignored, and the rerun's `git status` sees only files taken away. A rerun that finds a mark for that same registration skips the checks, which would read the half-deleted folder as dirty, and finishes. It does the same after `git worktree prune` has dropped the registration. A rerun deletes only a folder whose marker holds the mark's token: an inode number is no proof, as a file system may give a new folder the old one's. An empty folder at that path (what a cut-off between the marker and the folder leaves) goes by a plain `rmdir`, which cannot remove anything that arrives in it meanwhile. Any other folder at that path without the marker is never deleted: the rerun refuses with `FOLDER_NOT_MARKED` naming it, keeps the mark, and finishes once the folder is moved away. A mark whose worktree changed since (another HEAD, a file added or changed, a new worktree made at the same path) is dropped, and the checks run in full. Every rerun that would finish a marked folder also refuses with `FOLDER_CHANGED`, naming the folder and keeping its mark, when any regular file there (the marker aside) was modified after the marker was written, as `git status` does not see all new work: it cannot run after a prune, and before one it lists neither an ignored file nor new work in a submodule folder whose `.git` the removal already took. Retire writes nothing in the folder after the mark but the marker. Only a file's modification time is compared. Folders' times change with the removal's own deletions, and a file's change time (ctime) changes whenever another hard link to it is deleted, in this worktree or another (pnpm clones package files where the file system can, as on APFS, and elsewhere, as on ext4, hard-links them from its store; cargo hard-links objects between `target/debug/incremental` and `deps`), so comparing it would refuse reruns that changed nothing. The limit: a file moved or copied into the folder with its old modification time is not seen, and is deleted with it. A lock or an open effort still refuses.
- **It prints** `{ removed, branch, branchDeleted, archived, message }`, where `message` is one plain line. Without `--json`, it prints the message.

## Listing for another tool: `work plugin sync`

`work plugin sync effort` and `work plugin sync lease` print one page of JSON on stdout and nothing else, in the shape of a command plugin's listing:

```json
{"upserts":[{"id":"eff_7f3a0001","title":"checkout (t-12)","url":"https://example.com/octo/alpha/pull/12","updated_at":"2026-12-01T10:30:00.000Z","version":"<sha256 of the listed record>","fields":{"project":"alpha","area":"checkout","task":"t-12","branch_type":"feature","mode":"fullstack","state":"active","branch":"feature/checkout","worktree":"/path/to/alpha/.claude/worktrees/checkout--t-12","project_root":"/path/to/alpha","pull_request":"https://example.com/octo/alpha/pull/12","started_at":"2026-12-01T08:00:00.000Z"}}],"deletes":[],"next_cursor":null,"done":true,"snapshot_complete":true}
```

- **An effort** is one worktree of one area, from `work start` to `work retire`: `project`, `area`, `task`, `branch_type` (the effort's type), `mode`, `state` (`starting`, `active`, `parked`, `finished`), `branch`, `worktree`, `project_root` (the project's root as the registry holds it, listed only when it is the main checkout of the effort's own worktree: the registry keys a root by the project's name, so a second checkout of the same project shares the first's, and an effort there lists none rather than another checkout's), `pull_request` and `started_at`. Its title is `<area>` or `<area> (<task>)`, its url the pull request, its `updated_at` the last activity.
- **A lease** is a slot, a Storybook instance or a shared area an effort holds: `effort` (its parent), `kind` (`slot`, `storybook`, `commons`), `value` (as text), `ports` (`name=port` tags), `services` (the services it started), `expires_at` and `touched_at`. Its title is `<kind> <value>`, its `updated_at` the last touch.
- A field with no value is left out (an effort with no task has no `task`). `version` is a digest of everything listed for the record, so it changes whenever the record does.
- **Pages.** Records come in id order, at most 500 (and about 4 MiB) a page. A page that is not the last has `done: false` and a `next_cursor`; give it back with `--cursor` for the next page. The last page is `done` and `snapshot_complete` with `next_cursor: null`: the listing was the whole registry. A cursor it does not know (another resource's, or one not of the form `<resource>:<id>`) prints the first page; an older cursor of the same resource lists the records after its id.
- **What it touches.** Nothing: it needs no project and runs from any folder, reads the registry once without its lock (every write renames a whole file into place), makes no folder (a missing `$HELMSMITH_HOME` is an empty listing), and starts or stops nothing. Besides the registry it reads only each effort's worktree `.git` file and its registration's `commondir` (to check `project_root`); it runs no git.
- A lone UTF-16 surrogate in a value (only a hand-edited registry holds one) is listed as U+FFFD, since a strict JSON reader refuses the escape JSON would write for it.
- **Exit codes.** 0 with a page; 2 with `{ code, message, details }` (on stdout, as the one document there instead of a page, and on stderr) for `RESOURCE_UNKNOWN` (neither `effort` nor `lease`) or `CURSOR_INVALID` (a cursor no page could have printed: empty, beginning with `-`, holding a NUL or a line break, over 4 KiB); 1 when the registry does not read.
- A value that a listing's limits would refuse is cut or left out: a title over 512 characters is cut, at most 50 tags of at most 128 characters are kept, a pull request that is not a plain `http(s)` address and a time that is not RFC 3339 are left out, and a record whose id could not be a cursor, or whose fields are over 64 KiB, is not listed.

## What this phase does not do yet

- Frontend mode does not lease a Storybook port: storybrokr allocates its own and the lease records the instance id and port.
- Impact notices are commons-based ("commons auth changed on fix/platform/auth"); an import-graph version is planned.
- The full-stack runner spawns the manifest's commands itself; `stackbrokr` (a daemon with the same manifest) replaces it in a later phase without changing the manifest.

## Security note

The hooks under `.helmsmith/hooks` are tracked files that run on every committer's machine, exactly like husky's. The protected-branch rule is enforced by the scripts themselves (the list is baked in at install time), so it holds in a GUI client or a shell without `workbrokr`; only the commons and scope checks need the binary and are skipped with a warning without it. Review changes to that directory as you would any executable.
