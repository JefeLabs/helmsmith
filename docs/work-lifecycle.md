# The life of a worktree: one feature, three tasks, through `work`, storybrokr and pritty

**Date:** 2026-10-19 · **Versions:** workbrokr 0.3.1, storybrokr 0.3.1, pritty 0.2.0 · **Example project:** skoolscout-com (manifest `helmsmith.config.ts`, base branch `develop`, Storybook host `app-ui`) · **Specs:** `superpowers/specs/2026-10-17-workbrokr-design.md` (incl. §18 Amendment A), `2026-10-18-workbrokr-parallel-waves-design.md`, `2026-10-18-storybrokr-worktree-isolation-design.md`

This is the whole arc for one feature with three tasks: a new "applicant hometowns" chart on the `org/dashboard` area, made of a backend endpoint, a frontend component and an end-to-end check. Every command below is one the tools have today.

---

## 1. The shape

```
 main checkout (develop, slot 0 = the human's)   registry ~/.work/registry.json
 ──────────────────────────────────────────────   ───────────────────────────────
                                                  efforts · leases · notices
   .claude/worktrees/
   ├── org/dashboard                 ← area effort    branch feature/org/dashboard
   └── _tasks/
       ├── org/dashboard--api        ← task effort    branch feature/org/dashboard--api    (backend, slot N)
       ├── org/dashboard--chart      ← task effort    branch feature/org/dashboard--chart  (frontend, storybrokr instance)
       └── org/dashboard--e2e        ← task effort    branch feature/org/dashboard--e2e    (fullstack, slot M)

 storybrokr daemon ~/.storybrokr      pritty (.pritty.json in the repo)
 ───────────────────────────────      ────────────────────────────────
 one Storybook per worktree host      push + PR mechanics, attribution
```

Every branch is `<type>/<area>` or `<type>/<area>--<task>`. Every worktree is synced from `origin/develop` by merge, never rebase. Leases, not conventions, decide who holds a slot, a Storybook or a commons write lock.

```mermaid
sequenceDiagram
    autonumber
    participant A as agent / human
    participant W as work (workbrokr)
    participant G as git + hooks
    participant S as storybrokr daemon
    participant P as pritty
    participant H as GitHub

    A->>W: work start --area org/dashboard --mode frontend
    W->>W: pre-flight reap, port-range check, scope check
    W->>G: worktree add, submodule repair, merge origin/develop, refresh
    A->>W: work start --task api (backend) / --task chart (frontend --story …) / --task e2e (fullstack)
    W->>S: up <story> --host <wt>/app-ui --ttl 120   (chart task)
    S-->>W: instance id, port
    A->>S: storybrokr_check / screenshot / logs (MCP), scoped by STORYBROKR_HOST
    A->>G: commits (hooks: protected branches, commons locks, scope)
    A->>W: work finish --task … --into-area  (×3)
    W->>G: merge task branch into feature/org/dashboard
    W->>S: down --host <task wt>/app-ui --if-running
    A->>W: work promote org/dashboard --mode fullstack
    A->>W: work pr org/dashboard --title … --body-file …
    W->>G: push feature/org/dashboard
    W->>P: pritty pr --base develop --no-push --auto-approve --json
    P->>H: create (or update) PR as the configured gh account, footer, labels, reviewers
    P-->>W: { number, url, draft }
    A->>W: work finish --area org/dashboard
    H-->>H: CI, review, merge commit into develop (humans)
    A->>W: work retire --area org/dashboard
    W->>G: archive, remove worktree, delete merged branches, clear notices
```

---

## 2. The sequence

### 0. Pre-flight, before anything is created

`work start` reaps first: expired leases are released and starts that died before their first lease are parked, so abandoned efforts cannot hold the slots. It fetches `origin/develop`, refuses if another open effort owns the area (unless `--join`), refuses if the requested scope overlaps an open effort's scope, re-checks the project's port ranges against other projects on the machine, and gates on `storybrokr` 0.3.0 or newer for frontend work.

### 1. Open the area

```bash
work start --area org/dashboard --type feature --mode frontend
```

workbrokr creates the worktree on `feature/org/dashboard` (from the existing branch; from `origin/feature/org/dashboard` if only the remote has it; else from `origin/develop`), repairs the submodules with the worktree's own clones (never the main checkout's), merges `origin/develop`, runs the refresh steps the sync calls for (deps clone, seed, submodule script), takes no slot in frontend mode, emits `.slot`, `.env.slot` and `STORYBROKR_HOST`, and records the effort. Notices other areas left for `org/dashboard` are printed now.

### 2. Task waves, in parallel

Each task is its own worktree and branch, cut from the area branch, with scopes narrowed to its part of the area so two tasks cannot write the same files without the hook refusing.

```bash
work start --area org/dashboard --task api   --type feature --mode backend
work start --area org/dashboard --task chart --type feature --mode frontend \
           --story components/discover-schools/dashboards/charts/ApplicantHometownsChart
work start --area org/dashboard --task e2e   --type feature --mode fullstack
```

- **`api`** leases a slot: Postgres, Spring Boot and Next on that slot's ports, health-probed, pids recorded on the lease. If a migration landed on the base, the `db-reset` mark recreates the database here and the manifest's `seed` runs once the services are up; a frontend start would have kept it owed until a start with a database. `work start --reset-db` forces the same, and `work reset --area org/dashboard --task api` does it later for the open effort when a run left the data in a bad state: app services stop, Postgres is recreated, services come back, the seed runs.
- **`chart`** leases a storybrokr instance: workbrokr calls `storybrokr up <story> --host <worktree>/app-ui --ttl 120`, and the daemon boots one Storybook containing only that component's stories, with a TTL equal to the lease. The agent iterates with the storybrokr MCP tools: `storybrokr_check` settles every story in a headless browser and reports play-function failures, `storybrokr_screenshot` for visual review, `storybrokr_logs` to read the dev server. `STORYBROKR_HOST` keeps every call scoped to this worktree, even from a shell sitting in the main checkout. A `--story` may be a folder, a story or module file, or a bare stem.
- **`e2e`** leases a second slot for the Playwright runner (always through the `make` targets; never `npx playwright test` directly in a slot worktree). If the chart task later needs the API live, `work promote --task chart --mode fullstack` claims a slot first and only then changes the task's mode.

While work happens, the hooks hold the line on every commit and push: no commits on `develop`, `stage` or `prod`; no writes under a commons another effort has locked (efforts of the same area share its commons); a warning for paths outside the task's scope; and a commit that resolves a sync conflict is exempt from scope checks for the paths the merge brought in. Commits are either plain git with the repository's trailer, or `pritty commit --output=json` (`--json` is the shorthand), which groups staged files by change, then by category, drafts messages through the model from a redacted diff, commits index content only, and appends `commitTrailers` from `.pritty.json`. An agent that already knows the message skips the model: `pritty commit --label --type --scope --message -- <paths>` makes one commit, and `--input=json` makes the commits of a JSON body; where the repository sets `commitLabels`, every subject starts with a label.

### 3. Converge the tasks into the area

```bash
work finish --area org/dashboard --task api   --into-area
work finish --area org/dashboard --task chart --into-area
work finish --area org/dashboard --task e2e   --into-area
```

Each finish refuses a dirty worktree (or `--park` commits it as `wip(<area>--<task>)`), merges the task branch into the area branch that exists (the task's type first, then the other configured types), stops the task's own services and brings its Storybook down, releases its leases, archives its test evidence under `.slot-archive/org/dashboard/<stamp>/`, removes the task worktree and deletes the merged task branch. Nothing is pushed yet: convergence is local to the area.

Tasks do not have to converge. `work finish --task <slug>` **without** `--into-area` pushes the task branch to origin as its own branch, archives and removes the task worktree, and keeps the local branch; `work pr --task <slug>` then opens its PR straight against `develop`. The choice is per task, so a feature can converge two tasks into the area and ship a third on its own. Both paths stop the task's services, bring its Storybook down and release its leases.

### 4. Verify the whole feature on the area

Promote the area effort to fullstack so it has a slot, sync `origin/develop` again, run the suite on that slot, and let the storybrokr check cover the stories once more.

```bash
work promote org/dashboard --mode fullstack
make -C app-test-e2e-runner e2e-story STORY=<id> FAST=1
```

### 5. Publish

The agent writes the title and body; pritty does the mechanics.

```bash
work pr org/dashboard --title "feat(dashboard): applicant hometowns chart" --body-file /tmp/pr-body.md
```

workbrokr refuses a dirty tree, pushes the branch first so it is on origin whatever happens next, warns if the branch is more than 20 commits behind `develop`, then runs `pritty pr --base develop --no-push --auto-approve --json`. pritty opens the PR as the `gh` account named in `.pritty.json` (`github.account`), appends `prFooter`, applies labels from the commit types and CODEOWNERS reviewers if the repository has them, and returns the number. workbrokr stores `{ number, url, draft }` on the effort; `work status` shows it in its PR column. Run it again and `pritty pr --check` reports the same open PR (and updates its words in place if a title or body is given); if the PR was merged or closed meanwhile, `work pr` refuses with `PR_CLOSED` saying which, unless `--force`.

### 6. Finish the area

```bash
work finish --area org/dashboard
```

Push first (only if the branch has commits of its own or is already on origin), then stop, release, sweep Storybook, and leave commons notices on other areas if the branch changed a commons. The area worktree stays for review fixes.

### 7. Review and merge, outside the tools

CI runs on the PR, a human reviews, and the merge is a merge commit into `develop`; promotions `develop → stage → prod` are PRs too. None of this is automated by workbrokr by design: it never merges a PR, and it never rebases.

### 8. Clean up

```bash
work retire --area org/dashboard
```

Refuses while an effort is open, or the worktree is dirty, or it holds commits that are on neither origin nor the base. Otherwise it archives the evidence, runs the manifest's `purge` for the slot the area last held (dropping that slot's Postgres container and volume) if no effort holds the slot now and its ports are silent, removes the worktree, deletes local area branches that origin holds or that `develop` already contains (so GitHub's auto-delete after a merge is fine), clears the notices the area left and received, and drops its registry records. Finish only stops the slot's services, so a slot's database outlives the effort until a reset, a retire or the next tenant's `db-reset` mark. Retention keeps 30 days or the last five archives per area. `work audit` is the backstop for anything forgotten: dirty areas, unpushed work, stray worktrees, aging leases, drift behind the base, stale notices, archive bulk.

---

## 3. Who does what

| Concern | workbrokr | storybrokr | pritty |
|---|---|---|---|
| Worktree, branch, sync, refresh, submodules | owns | | |
| Slots, ports, service start/stop, health | owns | | |
| Slot database: reset after a migration, on request, seed, purge at retire | owns (runs the manifest's commands) | | |
| Component Storybook per worktree, TTL, check, screenshot, logs | leases and sweeps | owns | |
| Scope and commons locks, protected branches | hooks | | |
| Commits | git plus trailer | | optional `commit --json` |
| Push, PR create/update/reuse, footer, labels, reviewers | orders it, stores the PR | | owns |
| Reap, retire, audit, notices | owns | orphan reap of its own instances | |
| CI, review, merge, stage/prod promotion | nobody: humans and GitHub | | |

Two places the tools deliberately stop: they never rebase, and they never merge a PR. Everything between `work start` and `work retire` is recorded in the registry, so a second agent, or you after a crash, can read `work status` and pick up exactly where the first one left off.

---

## 4. Where each step can refuse, and what to do

| Refusal | Means | Do |
|---|---|---|
| `EFFORT_OPEN` | another open effort on the area | `work status`; `--join` to share it, or wait |
| `SCOPE_CONFLICT` | your scope overlaps an open effort's | narrow with `--scope`, or coordinate |
| `SYNC_CONFLICT` | merging `origin/develop` conflicted | resolve in the worktree, commit (the hook allows it), rerun with `--no-sync` |
| `NO_FREE_SLOT` | every slot is leased | `work status` lists the holders; `work finish` or `work reap` |
| `DIRTY_WORKTREE` | uncommitted changes at finish or pr | commit, or `work finish --park` |
| `PUSH_REJECTED` | origin moved under you | merge `origin/<branch>` into the worktree, run again; nothing was stopped or released |
| `PR_CLOSED` | the stored PR was merged or closed | `--force` to open a new one |
| `UNPUSHED` at retire | work on neither origin nor the base | push, or finish; retire never deletes unmerged work |
| hook exit 2 | protected branch, locked commons, or another effort's scope | the message names the holder; `--no-verify` is the emergency bypass only |

---

## 5. Intents in a group

Helmsmith can be given intents that belong together: a design, then a plan, then the work, with a check of each. This section says what such intents carry and how the queue treats them.

### Design and Plan intents

Besides the five kinds of work (new feature, enhancement, bug, refactor, maintenance), an intent can be a **Design** or a **Plan**. Its agent writes one Markdown document, `design.md` or `plan.md`, in the unit's `.artifacts/` folder, and it is filed as an artifact of the intent when each turn ends. The agent changes no repository. A design may add user journeys (`user-journeys/<name>.md`) and ADRs (`adr/NNNN-<name>.md`) to the Workspace's META repository, on its own branch, with a pull request.

A Design or Plan intent starts only from a worktree on this computer with no sandbox, because that is the only place its document can be filed from. Its start is refused, with a sentence, when the runtime's agents run in a sandbox or in containers, or when the repository has no source control. The New form says so under the Design and Plan rows when it already knows. Helmsmith never runs such an intent with weaker isolation than the runtime's default.

### References

An intent can name up to 32 **References**, each of one kind: Design, Plan task, ADR, Journey step, Criterion or Document. Each one is a file in one of the runtime's repositories, or a file of an artifact. The New form adds them under "Also works in". The detail lists them after the acceptance criteria, where each can be removed while the intent is still a draft or is complete.

Where an agent runs decides what it gets:

- An agent in a worktree on this computer with no sandbox gets read-only copies in its unit's `.references/` folder, one numbered folder per Reference (`.references/01/design.md`). A Reference to a repository the agent already has a copy of, with no commit named, is read in that copy instead, as it is now.
- An agent in a container or in a sandbox (Docker Sandboxes or Strands Box) gets no copies. Its brief lists each Reference by repository, path and commit, marked "not copied here". One that is in its own copy is named there.
- A flow's run names its References by label only.

The copies are the files as they were when the agent started: a repository's file at the commit the Reference names, or else at the commit its default branch pointed at, and an artifact at its newest version. A new start of the intent replaces the whole folder. Each copy is cut at 1 MiB, and one start copies at most 8 MiB.

Some References are always refused, whatever the secret-files setting says:

- a secret file (`.env`, a private key, a `.pem` file and the rest of the default list);
- git's own files (anything under `.git/`);
- the keys in the home folder (`.ssh/`, `.aws/` and the like).

Each copy's name is checked against the same list again just before it is written, and the `.references/` folder is covered by the same rules as the working copies. Reading the References runs while the intent starts, so Send can wait up to 30 seconds for them; a Reference that cannot be read by then is listed as not given, and the start goes on.

### Roles and skills

An intent can name a **role** (designer, checker, planner, builder, reviewer, merger or researcher) and up to eight skills from the runtime's skill packs. The agent's brief names its role and gives the skills' text, or their names when the agent's program reads the skill packs itself. No intent can be the chief of staff's.

A **reviewer** or a **checker** reviews and changes nothing. It writes its findings to `.artifacts/findings.md` in its unit, and they are filed when each turn ends.

### The reviewer's mark

Helmsmith checks a reviewer's or a checker's working copies itself, with no git looking at them: at each turn's end, again just before each of its findings is filed, and once more when the filing is done. It compares each copy, file by file, with the commit it was cut from, which Helmsmith recorded and the agent cannot move. A commit, an edit, a file added or removed, another mode, a link pointed elsewhere, and files git would ignore (build output included) are all changes.

When a copy changed, or could not be read, the findings are marked: "This review changed files; its findings were not used." or "This review's working copies could not be read; its findings were not used." The mark is kept on the agent and is never lifted. Everything that agent has filed is marked too, the findings it filed before as well as later ones, with no new artifact. So is everything it filed when its next turn started before the end of the last one was checked. Another agent's artifacts never take its mark.

The mark is a strong signal of what a reviewer touched, not proof: an agent that can run anything on its machine cannot be fully constrained.

### Groups, caps and holds

Intents made for one piece of coordinated work share a **group**, which the queue uses in three ways:

- **Rank.** Among the grouped intents ready to start, a lower rank starts first. The person's own intents keep their places in the queue: grouped intents only fill the places grouped intents held.
- **A cap.** Groups can share a cap: at most that many of their agents work at once. An intent whose cap is full waits, and its card says "Waiting: <the cap's name> (<n> of <max>) is in use." The person's own intents are never held by a cap.
- **A hold.** A group can be held with a sentence. Its intents wait, and their cards show that sentence.

A dependency, the folder an intent works in, and the sign-in, program and limits holds come before a group's cap in what a card says. A group's hold comes right after the folder.
