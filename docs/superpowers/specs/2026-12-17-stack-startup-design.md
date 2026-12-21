# Stack startup through workbrokr: design (project 2 of 4)

Status: APPROVED by the owner 2026-12-17 (decision 401): every recommendation in it is taken as the answer, and the real runs it lists are allowed, each once, by the coordinator. Was: draft, written 2026-12-17 for the coordinator's approval. Written against the code's `main` `b3071ded` (the
fold) and workbrokr 0.5.0 (`apps/workbrokr` on the same commit), in the names and layout of the rename and restructure
design (`drafts/2026-12-17-rename-and-restructure-design.md`, sections 4, 7, 9, 15 and 16). Nothing is built during
the rename, which runs alone [decided 395]. After it merges (about Dec 25), the two workbrokr plans can run in any
slot, since they touch no crate; the daemon's plans follow the chief of staff (`eta.md`, wave 4). Aligned with the
chief of staff's draft (`drafts/2026-12-17-chief-of-staff-design.md`, sections 7 and 9.6), which owns the artifact
store and its viewers.

Marks:
- **[owner]** is the owner's word.
- **[decided N]** is decision N in `decisions.md`.
- **[my call]** is the designer's call, listed in section 14.
- **Evidence:** **read** means read in the code or a tool's own documentation; **not tried** means nobody here has run
  it. Every claim about agent-browser below is **read** from its 0.45.0 documentation, never run (the roadmap's rule:
  no real agent-browser). Section 11 lists the recordings owed.

Code is cited at its place after the restructure, with today's path where it helps:
- `features/agents/service` holds today's `crates/server/src/service/agents.rs`, `sets.rs` and the brief;
- `features/secrets/service` holds today's `crates/server/src/secrets/`;
- `contracts/plugin-protocol` is today's `crates/plugin-protocol` (the manifest's roles);
- `wb:` is helmsmith's `apps/workbrokr/` (workbrokr's own code, which stays its own tool [decided 349, 350]).

## 1. Intent

The owner accepted four projects on 2026-12-14; the second is "starting a whole stack through workbrokr" [decided 393,
addendum]. The owner's words behind it (2026-12-13): "a intent may include one or more repos and should be able to
launch entire stack". Working copies across repositories (project 1) gave each agent a working copy of every
repository it works in, side by side in its unit's `worktree/` folder. This project starts the software those copies
hold: the web front end, the API, the database, with test data, on ports nobody else uses, so that:

- an agent can try its change end to end, across repositories;
- a person can open the agent's branch in a browser and see it working;
- the chief of staff's goals get evidence that needs a running stack [decided 394, addenda 8 and 10]:
  - **walkthrough videos** of user journeys;
  - **visual comparisons** of the base and the branch at a desktop and a mobile width;
  - **performance reports** (bundle size, page load, layout shift, against the base).

**workbrokr stays its own tool** [owner, decided 349]: "workbrokr has a command to clean up that agent or smithagent
should call". It already starts a project's stack for a person (`work start --mode fullstack`), with slots, ports from
a machine-wide registry, health checks, logs, a database reset and idle expiry (`wb:README.md`). Helmsmith's daemon
calls it and never copies those features. What workbrokr lacks for agents (a stack that spans repositories, an
instance that is not an area's effort, snapshots, test secrets) is added **in workbrokr**, each change useful to a
person with no daemon present (the rule of decision 350).

## 2. Goals, non-goals, anti-goals

**Goals:**
1. One press (or one intent setting) starts an agent's whole stack from its working copies, across repositories, and
   the agent and the person are told its addresses.
2. Two stacks never collide: ports, Compose projects, databases and logs are each instance's own.
3. Every instance starts from the same seeded test data, quickly, from a snapshot.
4. A stack's test secrets come from the daemon's secrets store, by pointer, and are written nowhere.
5. A second instance of the **base** runs beside the **branch**, for before/after evidence.
6. Walkthrough videos, visual comparisons and performance reports, made against running instances, kept as typed
   artifacts in the chief of staff's goal record.
7. Nothing runs unattended for days: idle stacks stop, and closing an agent stops its stacks before its copies are
   removed.

**Non-goals:**
- A stack for Helmsmith's own desktop app, for native or mobile apps, or for anything a browser cannot show [decided
  394, addendum 8: "web screens only"].
- Production, staging or any shared environment. Instances run on the runtime's own machine, on test data [decided
  394, addendum 8: "never production"].
- Deploying, publishing or tunnelling a stack to the internet.
- Containerising a project that does not containerise itself. Compose stays the project's own choice behind its
  commands, as workbrokr's design says (`docs/superpowers/specs/2026-10-17-workbrokr-design.md`, non-goals).
- Agents as workbrokr efforts (decision 350's 1A). An instance is not an effort and needs no area.
- Viewing a remote runtime's stack in this computer's browser (a forward over SSH): later (question 6).

**Anti-goals:**
- **The daemon never picks a port, writes a Compose file or runs a project's own command itself.** Those are
  workbrokr's.
- **Agent-written code never runs outside the agent's isolation.** A stack starts only from copies whose agent already
  runs on this machine unguarded (section 5.8).
- **A secret never reaches a file, a log, the registry, a command's arguments or an artifact's text.**
- **No browser the person uses is ever driven, and no screenshot comes from the person's screen** [decided 394,
  addendum 10].

## 3. What is built today

- **workbrokr 0.5.0** (`wb:README.md`, `wb:src/core/*`), read:
  - one manifest per repository (`helmsmith.config.{ts,mjs,json}`), imported as code;
  - a project claims one port range per service, `[base, base + slots.count)`; slot N uses `base + N`
    (`wb:src/core/ports.ts`); reserved slots, `[0]` by default (`wb:src/core/manifest.ts`), are the person's and are
    never leased (its design, 9.2);
  - every verb reads the manifest from the **main checkout** of the folder it runs in, never a worktree's copy, and
    re-registers the project's port ranges when they differ (`resolveRepoRoot`, `buildCtx` in
    `wb:src/lib/context.ts`);
  - the registry is machine-wide: `$HELMSMITH_HOME/registry.json`, default `~/.cache/helmsmith`, written atomically
    under a lock; "every allocation goes through the registry; brokers never pick numbers themselves" (its design,
    9.2);
  - `fullstack` mode leases a slot and runs the manifest's `services` in key order, each `sh -c` in the worktree with
    `process.env` plus `SLOT`, `PORT_*`, `LOG_DIR` and the rest (`wb:src/lib/effort.ts:632`), polling its `health`,
    logging to `<worktree>/.logs/<service>.log`, stopping only the processes it started (`wb:src/core/runner.ts`);
  - `services.postgres.{reset,seed,purge}` and `work reset` give a fresh database; leases expire after
    `expiry.slotHours` idle (12) and `work reap` stops them;
  - `work init`'s starter manifest writes `docker compose up -d <name>` with no project name
    (`wb:src/commands/init.ts:35`), so two worktrees' Compose stacks share whatever names the folder implies;
  - secrets "never enter the registry or the emitted env file" (its design, 11);
  - `work start` makes its own worktree, fetches, needs an area and runs the project's commands; that is why agents
    are not efforts [decided 350];
  - `work retire --worktree <path> [--keep-branch] --json` removes any linked worktree, and refuses a detached HEAD
    (`DETACHED_HEAD`), dirty or unpushed work.
- **The workbrokr plugin** (`plugins/workbrokr/plugin.toml`): a command plugin listing efforts and leases through
  `work plugin sync`, with Finish and Retire actions. Command bindings run with no shell, stdin closed, stderr
  discarded, at most 1800 s, `refused_exit = [2]` (`docs/plugins.md`, "Actions", "Command plugins").
- **Roles a plugin fills:** `[provides.agent]`, `[provides.secrets]`, `[provides.host]`; a role bound to a command is
  the model to copy (`docs/plugins.md`, top table).
- **Secrets:** pointers in `<home>/secrets.toml`, resolved in memory; an `[agent_env]` table names variables for agents
  with the same pointers and a reserved-name rule (`docs/plugins.md`, "Secrets").
- **Working copies (project 1):** a unit `intent-<id>/` or `session-<id>/` under `<home>/worktrees/`, its copies in
  `worktree/<repository folder name>/`, each on the unit's branch, with a row holding its path, branch and base branch.
  Section 8.13 of that design leaves this project room: "a stack's own files go beside `worktree/` under a name project
  2 picks"; and decisions 373 and 375: "an agent without every repository cannot run the whole stack".
- **agent-browser** is already a command of the built-in `feedback` plugin, for an idea package's demo video, which
  today asks the agent to "run the project" itself (`docs/feedback.md`, "Demo video"). Its documentation (0.45.0) shows
  `--session` (one browser per name), `--allowed-domains` (sticky once a session has it), `set viewport`,
  `set device`, `screenshot`, `record start <path>.webm|.mp4 [--fps n]` / `record stop` (needs `ffmpeg`),
  `--capture flow` with `flow steps [--json]` (experimental), `trace start|stop`, `profiler start|stop`,
  `vitals [url] [--json]` (LCP, CLS, TTFB, FCP, INP), `state save` / `--state`, `AGENT_BROWSER_SESSION` and
  `AGENT_BROWSER_ALLOWED_DOMAINS`, and `--headed` as an opt-in. `diff screenshot --baseline <file> [-o <diff image>]
  [-t <0-1>, default 0.1] [--full]` ("Visual pixel diff against a baseline image"), named in decision 394's tenth
  addendum, is in the help text built into the 0.45.0 binary (read with `strings`, not run); the bundled guides do
  not show it, nor what it prints.

## 4. Who does what

The spine of the design: for each part the brief names, what workbrokr does today, the daemon's part, and the change
workbrokr needs (numbered W4 onward, after decision 350's W1-W3).

| Part | workbrokr today | The daemon | workbrokr gains |
| --- | --- | --- | --- |
| A stack over several repositories | One manifest per repository; services run in that worktree | Names the stack's repository per runtime; maps each repository the stack names to the agent's copy | **W4** a `stack` section: sibling repositories by key, a `repo` per service and refresh entry |
| An instance per agent | Slots belong to efforts made by `work start` | Asks for an instance named after the unit; never for an effort | **W5** `work stack up/down/status/touch/restart` on folders it is handed, with a state folder outside the copies |
| Ports | Registry hands out a slot; ports are `base + slot` | Relays the ports it is given to the agent, the app and the artifacts; **never picks one** [my call; question 1] | Nothing new: W5 leases a slot as `start` does |
| A Compose project per instance | Not named; folder name decides | Nothing | **W6** `COMPOSE_PROJECT_NAME=<project>-s<slot>` in every command's environment |
| Seed data snapshots | `reset` and `seed` per slot database | Chooses which snapshot an instance starts from | **W8** named snapshots: made once per data key, restored at `up` |
| Test secrets | Kept out of files by rule | Resolves the names the stack declares from `[stack_env]` and passes them as the command's environment | **W7** declared secret names, refused when missing, masked in its output, written nowhere |
| Base and branch instances | One worktree per area | Makes base copies at the branch's merge base; asks for two instances | Nothing beyond W5 |
| Idle stop | Lease expiry and `work reap` (efforts' leases too); no timer, by its design's decision 16 | Touches its instances at each turn and run; calls `work stack reap` every 10 minutes while it has instances | **W10** instances expire; `work stack reap` stops expired **instances only**, never a person's effort; listed by `work plugin sync instance` |
| Bundle size and other build figures | Nothing | Turns figures into a report | **W9** named measures: a command per repository printing a figure |
| Walkthroughs, comparisons, performance | Nothing | Prepares instances and browser sessions, runs the walkthrough agent, checks its files, runs the page figures, files the artifacts | Nothing |

## 5. The design

### 5.1 Words

- **Stack:** the services a workbrokr manifest's `services` lists, over one or several repositories (W4).
- **Stack repository:** the one repository of a runtime whose manifest describes the stack.
- **Instance:** one running copy of the stack, on one slot, from one set of folders. An agent has at most two: its
  **branch** instance (its own copies) and its **base** instance (base copies at its branch's merge base).
- **Snapshot:** a file of seeded test data, made once by the manifest's own commands and restored into an instance.
- **Measure:** a figure a project's own command prints (a bundle's size, say).
- **Artifact run:** one run that makes a walkthrough, a comparison or a performance report, against running
  instances. Its browser work is done by a short-lived **walkthrough agent** (decision 394's eighth addendum's word;
  its role is `walkthrough`).

### 5.2 Where a stack is described [my call; question 2]

**In a workbrokr manifest with a `stack` section (W4), in one repository of the runtime.** The example, in
`shop-meta/helmsmith.config.mjs`:

```js
export default {
  project: 'shop',
  baseBranch: 'main',
  slots: { count: 12, reserved: [0] },
  ports: { services: { db: { base: 15400 }, api: { base: 8300 }, web: { base: 5300 } } },
  stack: {
    repos: { api: 'shop-api', web: 'shop-web' },       // key -> the folder's name beside this repository
    secrets: ['PAYMENTS_TEST_KEY'],                     // names the caller must pass in the environment (W7)
    browser: { open: 'web', allow: [] },                // the service a browser opens; extra hosts it may reach
    snapshots: {                                         // W8
      seed: { service: 'db', key: ['api:db/migrations/**', 'api:db/seed/**'],
              make: 'docker compose exec -T db pg_dump -Fc -U shop shop > "$SNAPSHOT_FILE"',
              restore: 'docker compose exec -T db pg_restore -c -U shop -d shop < "$SNAPSHOT_FILE"' },
    },
    measures: {                                          // W9
      bundle: { repo: 'web', run: 'pnpm build >/dev/null && node scripts/bundle-bytes.mjs', unit: 'bytes', worse: 'higher' },
    },
  },
  services: {                                            // key order is start order
    db:  { repo: 'api', start: 'docker compose up -d db', stop: 'docker compose stop db',
           health: 'pg_isready -h 127.0.0.1 -p ${PORT_DB}', reset: 'scripts/db-reset.sh', seed: 'scripts/db-seed.sh',
           purge: 'docker compose down -v' },
    api: { repo: 'api', start: 'pnpm dev', stop: 'true', health: 'curl -fsS http://127.0.0.1:${PORT_API}/health' },
    web: { repo: 'web', start: 'pnpm dev --port ${PORT_WEB}', stop: 'true',
           health: 'curl -fsS -o /dev/null http://127.0.0.1:${PORT_WEB}/' },
  },
  refresh: [
    { repo: 'api', when: 'pnpm-lock.yaml', run: 'pnpm install --frozen-lockfile' },
    { repo: 'web', when: 'pnpm-lock.yaml', run: 'pnpm install --frozen-lockfile' },
  ],
  // areas, scopes, commons... as today, for the person's own efforts
};
```

- **Which repository** [my call]: a runtime setting, **Stack repository**, kept like META's (`features/repositories`,
  a settings key `stack` holding a repository id). When unset, it is found: the one repository of the runtime with
  source control whose main checkout has a manifest with a `stack` section or a `services` table. None: no stack.
  Several: none is guessed; the person chooses. META may be it, but it is never assumed to be [owner: "META is the one
  repository a Workspace names, never provided by Helmsmith"].
- **A one-repository project** needs no `stack.repos`: its services run in the stack repository itself, as workbrokr
  runs them today.
- **Which repositories the stack needs** are the stack repository and each folder name in `stack.repos`. The daemon
  maps a name to a repository of the runtime: the one whose folder's last name is that name, else the one whose
  remote names a repository of that name (the host-and-name identity of A3); none or two: refused, naming it.
- **Which copy of the manifest: always the stack repository's main checkout, the person's own** [my call], as every
  workbrokr verb reads it today (`wb:src/lib/context.ts`). Both instances use it; only the services' own commands
  (`pnpm dev`, the repository's scripts) run from the instance's folders. So:
  - a branch can never rewrite the machine-wide registry: `project`, `slots` and `ports` come from the person's
    checkout, and W5 keeps that rule;
  - no availability check imports a copy's manifest: `describe` and the checks of 5.8 run in the main checkout;
  - an agent's change to the manifest takes effect once it reaches the person's checkout, which the guide says.

### 5.3 Instances and their folders [my call]

```
<home>/worktrees/intent-6f1c…/
  worktree/                         the agent's copies (project 1)
    shop-meta/  shop-web/  shop-api/
  stack/
    branch/                         the branch instance's state folder: env file, logs/, measures
      logs/db.log  logs/api.log  logs/web.log
    base/                           the base instance's state folder
      copies/shop-meta/ shop-web/ shop-api/   base copies (section 5.9)
      logs/…
```

- **Names.** The workbrokr instance is `<unit folder>-branch` or `<unit folder>-base` (at most 55 characters). Each is
  unique on the machine, since unit ids are random.
- **State folder** (W5's `--state-dir`): workbrokr writes the env file, `.slot` and the logs there, never into a copy,
  so a copy stays clean for `work retire` and the agent's `git status`.
- **States** the daemon shows: `stopped`, `starting` (with the step workbrokr reports: "Preparing shop-web",
  "Starting api"), `running`, `failed` (with workbrokr's message), `stopping`, `stopped_idle`.
- **One start at a time per instance;** a second press while it starts is answered with the instance as it is.
- **After a daemon restart** the instances keep running (workbrokr's processes are detached). At its start the daemon
  reads `work stack status --json` and sets each row's state; an instance workbrokr no longer knows is `stopped`.

### 5.4 Ports [my call; question 1]

**workbrokr's registry hands out the slot, and with it the ports; the daemon relays them.** The brief asked for ports
"handed out by the daemon". Read against workbrokr, that would make two allocators on one machine: the daemon's agents
and the person's own `work start` efforts would each pick numbers, and nothing would stop them taking the same port,
which is the failure workbrokr was built to end ("brokers never pick numbers themselves"). Every daemon of the machine
(the built-in runtime's and each Workspace's local runtime under `app-workspaces/`) calls the same `work`, so one
registry keeps them all apart.

What the daemon does with them:
- stores the slot and each service's port on the instance's row;
- gives them to the agent (section 5.13), the app (section 5.11) and the artifact runs (section 6);
- opens them only as `http://127.0.0.1:<port>/`.

The stack's `slots.count` is the hard limit of instances of that stack on the machine. workbrokr's `NO_FREE_SLOT`
becomes the sentence in section 5.11.

### 5.5 A Compose project per instance (W6) [my call]

workbrokr puts `COMPOSE_PROJECT_NAME=<project>-s<slot>` (`shop-s3`) in the environment of every command it runs for a
slot: services, refresh entries, snapshot commands, `purge`, and `work env`, for efforts too. Docker Compose reads it,
so containers, networks and volumes are the slot's own. A manifest whose `env.template` already sets it keeps its own.

- **Bounded by slots, not by instances:** a slot's next holder reuses the name. `up` therefore first runs the slot's
  `purge` command when the slot's last holder left one (workbrokr already records `lastSlot` for this), and the data
  comes from a snapshot anyway (5.6).
- **What it cannot fix:** a Compose file with a fixed `container_name:` or a fixed host port. `work stack describe`
  warns about neither (it cannot read the project's Compose files); the guide says so, and R-S3 shows the failure.

### 5.6 Seed data snapshots (W8) [my call]

- **Declared** in `stack.snapshots.<name>`: the service holding the data (`service`), the files whose change makes a
  new snapshot (`key`, globs prefixed by a repository key), and two commands, `make` and `restore`, run with
  `SNAPSHOT_FILE` set. An optional `migrate` runs after `restore`, for a project whose app does not migrate at start.
- **Made once per key:** the key is a SHA-256 of the matched files' contents in the instance's folders. When `up` asks
  for a snapshot whose file for that key does not exist, workbrokr starts the data service, runs its `reset` and
  `seed`, then `make`. Later `up`s restore the file right after that service is healthy, before the next service
  starts.
- **Where:** workbrokr's cache, `$HELMSMITH_HOME/snapshots/<project>/<name>/<key>.snap` (mode `0600`), never the
  daemon's home and never a repository. The last 3 keys per name are kept; `work stack snapshot list|drop` show and
  remove them.
- **Test data only, by construction:** a snapshot is made only inside an instance, from the manifest's own `seed`, on a
  leased slot; the reserved slots, the person's, are never leased (section 3). Neither workbrokr nor the daemon ever
  imports a dump from elsewhere.
- **The same data for before and after:** a comparison's two instances both restore the **base** copies' snapshot; the
  branch's own migrations then run on top (its start, or `migrate`). So the two differ by code, not by data.
- **Reset data** (the Run tool) restores the snapshot again into a running instance: workbrokr stops the services after
  the data service, restores, and starts them again, as `work reset` does today.

### 5.7 Test secrets (W7) [my call]

- **The stack declares names** (`stack.secrets`), never values.
- **The daemon resolves them** from a new table of `secrets.toml`, `[stack_env]`, with the same three pointers and the
  same name rule as `[agent_env]`:

  ```toml
  [stack_env]                      # test secrets for this runtime's stacks
  PAYMENTS_TEST_KEY = { command = ["/usr/local/bin/op", "read", "op://Test/payments/key"] }
  ```

  Only the names the stack declares are resolved and passed, as variables of the `work stack up`, `restart` and
  `reset` processes (never an argument, never `{settings}`). Reserved names are refused in the table: `PORT_*`, `SLOT`,
  `PROJECT`, `COMPOSE_PROJECT_NAME`, `REPO_*`, `LOG_DIR`, `SNAPSHOT_FILE`, `HELMSMITH_*`, `PATH`, `HOME`, `LD_*`,
  `DYLD_*`.
- **workbrokr** refuses `up` with `SECRET_MISSING` (exit 2) when a declared name is absent or empty, naming it; passes
  them to the stack's commands only; writes them to no file (env file, `.slot`, registry, logs it writes itself); and
  masks their values in its JSON and messages (a `HEALTH_TIMEOUT`'s last probe output may print one).
- **"Test" cannot be checked,** so it is a rule stated where the secret is set. Settings' section is titled
  **Stack secrets (test only)**, with the line: "Every program of the stack gets these, and anything running as you on
  this machine can read a running program's environment, an agent included. Give test keys only."
- **Where a secret can still leak, and what is done:**
  - service logs: the Logs tool and every log route mask the resolved values, as the daemon masks agent output;
  - screenshots and videos can show a value on a page: never committed, kept in the data folder only, under the
    artifacts feature's storage rules (6.1);
  - traces hold network timings, and HAR files hold headers and bodies: **no HAR is ever recorded**; traces stay in the
    data folder.

### 5.8 Which agents get a stack [my call; question 3]

The checks, in order, each with its sentence (5.11):
1. **The runtime has a stack repository** (5.2).
2. **workbrokr is ready** at the version the role needs (`stack_plugin_not_ready`).
3. **The agent has a set** (project 1): a folder agent works in the person's own folder and is refused.
4. **Its isolation runs its work on this machine already:** a worktree agent with no sandbox. Refused for a container
   agent, a Strands Box agent, a Docker Sandboxes agent, and any unit a container or Strands Box agent worked in
   (project 1's mark): starting their stack would run code they wrote on this machine, outside the isolation chosen
   for them, with the stack's secrets. Running the stack inside the agent's own isolation needs its own design
   (question 3).
4b. **Its code is the person's to trust:** an agent made from someone else's branch, or from feedback, gets a checkout
   that runs no hook today (`create_agent_from_branch`, today's `crates/server/src/git/worktree.rs:256-344`), because
   that branch's code is not trusted. Its stack would run that code's scripts with the stack's secrets, so it is
   refused (`untrusted_branch`).
5. **Every repository the stack needs has a live copy in the agent's set** [decided 373, 375]. Refused naming the
   missing ones.
   - A session's set holds every repository of the runtime, so it passes unless a repository was left out.
   - An intent with **Start the stack** ticked (5.12) gets the stack's repositories added to its set at its first
     start, as META is; the list is read from the stack repository's main checkout, the person's own, before any copy
     exists.
   - Adding a repository to a live set stays parked [decided 375], so a set that lacks one is refused.
6. **Its secrets resolve** (5.7).
7. **The runtime's limit** of running instances (5.10).

The base instance needs checks 1, 2, 6 and 7, and the branch instance's checks 3 to 5 (it is made for that agent's
unit).

### 5.9 Base and branch instances [my call]

- **The base commit** of each repository is the merge base of the copy's branch and its row's base branch, computed
  when the base instance starts: what the branch stands on now, so a branch rebased onto a newer `main` compares
  against that `main`.
- **Base copies** are worktrees the daemon makes, as it makes copies, at `stack/base/copies/<name>/`, one per
  repository the stack needs, each on a branch of its own, `stack-base/<unit folder>`. Not a detached HEAD: `work
  retire` refuses one, and copies are removed only through `work retire` (project 1, 5). The branch holds no commit of
  its own, so `retire` (with no `--keep-branch`) deletes it with the folder. Under `stack-base/`, it can never clash
  with an intent's, a session's or a flow node's branch.
- **Rows:** a table of their own (5.14), never `working_copies`, whose unique index allows one live copy per unit and
  repository.
- **Lifetime:** a base instance starts for an artifact run that needs it, or on the person's press, and stops when the
  run ends (or after the idle time). Its copies are retired when the agent closes, or when the next base start finds
  the merge base moved (retired, then made again).
- **The base instance runs base code,** from the person's own repositories' history, so check 4 does not apply to it.

### 5.10 Limits, idle stop and closing [my call; question 5]

- **Instances running per runtime:** at most **4** by default (Settings, Agent defaults: **Stacks running at once**,
  1 to 16). A person's start beyond it is refused; an artifact run waits for a place (its card says "Waiting for a
  stack: 4 are running").
- **Idle stop:** instances are started with `--idle-hours 2` (Settings, **Stop a stack after it is unused for**: 30
  minutes to 24 hours). The daemon touches an agent's instances at each turn's start and end, at each step of an
  artifact run and when the person opens the Run tool. It calls `work stack reap` every 10 minutes while any of its
  instances runs; workbrokr stops the expired instances, and their rows read `stopped_idle`. Never `work reap`, which
  would also park the person's own expired efforts: workbrokr's design declined a timer over efforts at the owner's
  request (its decision 16), and this one touches instances only [my call].
- **Closing an agent:** before project 1's removal of its copies, the daemon cancels its artifact runs, stops both
  instances (`work stack down --purge`, so the Compose volumes go), and retires its base copies. The copies' removal
  then runs as project 1 says. A failed stop keeps the copies and is reported in the close's notice.
- **Each daemon owns its limits** [memory rule]: these settings are per runtime, and a remote runtime's instances run
  and are counted on its own machine.
- **Homes:** workbrokr's registry and snapshots live under `$HELMSMITH_HOME` (default `~/.cache/helmsmith`). The
  daemon's home is `HELMSMITH_RUNTIME_HOME` (default `~/.helmsmith/runtime`) [decided 397]. The daemon never sets
  `HELMSMITH_HOME` for the `work` it runs, so the person's `work status` sees the agents' instances too. Tests set a
  scratch `HELMSMITH_HOME` for every `work` they could reach (the rule for helmsmith's own commits).

### 5.11 The daemon's side: a role, routes and texts

**The role.** The workbrokr plugin declares `[provides.stack]`, as `[provides.secrets]` is declared, so the daemon
knows "a plugin can run a stack" and never knows workbrokr (decision 350's S1 form). Only a built-in plugin may declare
it.

```toml
[provides.stack]
min_version = "0.6.0"                        # the role's own minimum; the Work tool keeps working on 0.5.0

[provides.stack.describe]                    # what the stack needs; reads only, but imports the manifest as code
name = "work"
args = ["stack", "describe", "--repos", "{repos}", "--json"]
cwd = "{stack_repository}"
timeout_secs = 60

[provides.stack.up]
name = "work"
args = ["stack", "up", "--instance", "{instance}", "--repos", "{repos}", "--state-dir", "{state_dir}",
        "--idle-hours", "{idle_hours}", ["--snapshot", "{snapshot}"], "--json"]
cwd = "{stack_repository}"
timeout_secs = 1800
refused_exit = [2]
# down, status, touch, restart, reset, measure, reap: the same shape (W5, W9, W10)
```

- `{repos}` is a JSON object of key to absolute folder, one whole argument (as `{settings}` is); `{stack_repository}`
  is the instance's own folder of the stack repository.
- **The environment `work stack` runs with** [my call]: as every plugin command (no shell, stdin closed, stderr
  discarded, none of the daemon's own variables, `HELMSMITH_HOME` never set), plus:
  - the `PATH` an agent's turn gets on that runtime, since a daemon started from the app may lack the shell's `PATH`,
    and the stack must find `pnpm` and `docker` where the agent finds them;
  - the stack's secrets, given only to `up`, `restart` and `reset`, as variables, from `[stack_env]` (5.7);
  - never a sign-in's variables and never `[agent_env]`: those are the agent's.
- **Install** (decision 120's amended rule: Install asks mise for the minimum version): S1 raises the command's
  install hint to `npm:@helmsmith/workbrokr@0.6`, and S2 to `@0.7` with the snapshot bindings, so Install always makes
  the role ready. The command's own `min_version` stays 0.5.0, so the Work tool keeps working on an older `work`.
- A refusal (exit 2) shows workbrokr's `message`; a failure shows `The stack did not start: {message}` or the run's
  own sentence (a time-out).

**Routes** (new; `PROTOCOL` raised once, additive):

| Route | Body | Answer |
| --- | --- | --- |
| `GET /v1/agents/{id}/stack` | | `200 {"stack": StackView}` |
| `POST /v1/agents/{id}/stack/start` | `{"instance":"branch"\|"base","snapshot":"seed"\|null}` | `202 {"stack": StackView}`; `409 stack_unavailable` (with `reason`), `409 stack_limit`, `409 stack_starting` |
| `POST /v1/agents/{id}/stack/stop` | `{"instance":"branch"\|"base"}` | `202 {"stack": StackView}` |
| `POST /v1/agents/{id}/stack/reset` | `{"instance":…,"snapshot":…}` | `202`; `409 stack_not_running` |
| `POST /v1/agents/{id}/stack/restart` | `{"instance":…,"service":"api"\|null}` | `202`; `409 stack_not_running` |
| `GET /v1/agents/{id}/stack/logs/{instance}/{service}?lines=500` | | `200 text/plain` (masked, at most 2000 lines); `404` |

```json
{"repository_id":"r_9c…","repository":"shop-meta","available":true,"reason":null,
 "instances":[{"instance":"branch","state":"running","step":null,"slot":3,"snapshot":"seed",
   "services":[{"name":"web","state":"healthy","port":5303,"url":"http://127.0.0.1:5303/","opens":true},
               {"name":"api","state":"healthy","port":8303,"url":"http://127.0.0.1:8303/","opens":false}],
   "started_at":"2026-12-28T14:02:11Z","idle_stop_at":"2026-12-28T16:40:00Z","last_error":null}]}
```

`reason` is `{"code":…,"sentence":…}`, the codes and sentences:

| Code | Sentence |
| --- | --- |
| `no_stack_repository` | `No repository of this runtime describes a stack. Choose one under Settings, Repositories, Stack.` |
| `several_stack_repositories` | `Several repositories describe a stack: shop-meta, shop-ops. Choose one under Settings, Repositories, Stack.` |
| `stack_plugin_not_ready` | `Starting a stack needs workbrokr 0.6.0 or later. Install it in Plugins.` |
| `folder_agent` | `This agent works in your own folder. A stack starts from an agent's working copies.` |
| `untrusted_branch` | `This agent was made from a branch that is not yours to trust. Its stack would run that branch's code with the stack's secrets, so it is not started.` |
| `isolation` | `This agent's work runs in a container or a sandbox. Starting its stack would run that work on this computer, outside it, so stacks start for worktree agents only for now.` |
| `repositories_missing` | `This agent has no working copy of shop-api, which the stack needs. An agent made with every repository can start it.` |
| `repository_unmatched` | `The stack names shop-api, and no repository of this runtime is called that. Add it under Settings, Repositories.` |
| `secrets_missing` | `The stack needs the secret PAYMENTS_TEST_KEY. Add it under Settings, Secrets, Stack secrets.` |
| (`409 stack_limit`) | `4 stacks are running on this runtime, the most it allows. Stop one, or raise the number under Settings, Agent defaults.` |
| (workbrokr `NO_FREE_SLOT`) | `Every slot of the stack is taken (its manifest allows 12). Stop a stack, or raise slots.count in its manifest.` |

**Events:** `stack_changed {"agent_id"}` on every state change; `artifact_run_changed {"run_id","agent_id"}`.

**An older daemon** answers `404` on these routes: the Run tool says `This runtime's daemon is older and cannot start
stacks. Upgrade it from the runtime's menu.`

### 5.12 The app [my call]

The rail's agent group already names **Run**, **Logs** and **Browser** [decided 394, addendum 9]. This project fills
them for the selected agent.

**Run:**
```
Stack  shop  (from shop-meta)
Branch   ● Running · slot 3                 Stop   Restart   Reset data ▾
  web    ● Healthy   127.0.0.1:5303          Open
  api    ● Healthy   127.0.0.1:8303
  db     ● Healthy   127.0.0.1:15403
  Test data: snapshot "seed". Stops after 2 hours unused (at 16:40).
Base     ○ Stopped                          Start
Walk a journey…    Compare with base…    Measure…
```
- Starting shows the step on the instance's line ("Preparing shop-web…").
- A refused agent shows the `reason` sentence alone, with no button.
- **Open** opens the URL in the person's own browser, for a runtime on this computer only. On a remote runtime it is
  disabled: `Open works for stacks on this computer. This stack runs on build-box.` (question 6).
- **Reset data** lists the stack's snapshots; it asks first: `Reset the test data of this stack? Its database is
  replaced by the snapshot "seed".` (Cancel focused).
- The three buttons at the foot start artifact runs (section 6); each is disabled with its reason while the goal's
  budget or the walkthrough agent's needs (6.1) are not met.

**Logs:** a service menu (`web`, `api`, `db`) per instance, the last 500 lines, following while open; masked.

**Browser:** the instance's opening URL and Open, as Run's line. An embedded browser is later.

**Settings:**
- Repositories: **Stack** `[shop-meta ▾]`, with `Found automatically` under it while unset.
- Agent defaults: **Stacks running at once** `[4]`; **Stop a stack after it is unused for** `[2 hours ▾]`.
- Secrets: **Stack secrets (test only)**, rows of name and pointer as Agent environment has, with 5.7's line.

**The intent editor:** a box **Start the stack before the agent begins**, shown when the runtime has a stack
repository, with the line `The stack's repositories join this intent's working copies.` (5.8).

### 5.13 What the agent is told [my call]

When its branch instance is running at the start of a turn, the turn's brief gains (the wording, as project 1's
brief, is the coordinator's to adjust):

> The stack runs from your working copies on slot 3: web at http://127.0.0.1:5303, api at http://127.0.0.1:8303, db
> on port 15403. It runs your branch's code; a change may need a restart, which the person makes from the Run tool.
> Its logs are in {unit}/stack/branch/logs/. Use only these addresses, and never point a program at any other database
> or service.

- When the addresses changed since the last turn (a restart on another slot), the turn's prompt starts with one line:
  `The stack's addresses changed: web is now at http://127.0.0.1:5305.`
- An agent cannot restart or reset its own stack yet: that needs a channel from the agent to the daemon. The chief of
  staff's draft adds one for its own tools (`POST /v1/coordination/mcp`, a turn's token only, its 9.1); a `stack` tool
  for any agent (status, restart, reset data) can ride on the same kind of route, in a later plan.

### 5.14 The store [my call]

One migration of the stack feature, its number handed out by the coordinator when the plan is written (the chief of
staff's 9.2 rule):

```sql
CREATE TABLE stack_instances (
    id            TEXT PRIMARY KEY NOT NULL,
    agent_id      TEXT NOT NULL REFERENCES agents(id),
    kind          TEXT NOT NULL CHECK (kind IN ('branch','base')),
    name          TEXT NOT NULL,          -- workbrokr's instance name
    state         TEXT NOT NULL,
    slot          INTEGER,
    services_json TEXT NOT NULL DEFAULT '[]',
    snapshot      TEXT,
    started_at    TEXT,
    stopped_at    TEXT,
    last_error    TEXT
);
CREATE UNIQUE INDEX stack_instances_name ON stack_instances (name);

CREATE TABLE stack_base_copies (
    id          TEXT PRIMARY KEY NOT NULL,
    instance_id TEXT NOT NULL REFERENCES stack_instances(id),
    repo_id     TEXT NOT NULL REFERENCES repos(id),
    path        TEXT NOT NULL,
    git_entry   TEXT NOT NULL,           -- read when made, as project 1 reads it
    branch      TEXT NOT NULL,           -- stack-base/<unit folder>
    commit_sha  TEXT NOT NULL,
    kept_json   TEXT,
    removed_at  TEXT
);

CREATE TABLE artifact_runs (
    id           TEXT PRIMARY KEY NOT NULL,
    agent_id     TEXT NOT NULL REFERENCES agents(id),   -- the agent whose stack is checked
    intent_id    TEXT REFERENCES intents(id),
    kind         TEXT NOT NULL CHECK (kind IN ('walkthrough','visual_comparison','performance_report')),
    state        TEXT NOT NULL,          -- waiting, running, done, failed, cancelled
    folder       TEXT NOT NULL,
    request_json TEXT NOT NULL,
    artifact_id  TEXT,                   -- the artifact filed, in the artifacts feature's table
    created_at   TEXT NOT NULL,
    ended_at     TEXT,
    error        TEXT
);

ALTER TABLE intents ADD COLUMN starts_stack INTEGER NOT NULL DEFAULT 0;
```

The artifacts themselves are rows of the artifacts feature (the chief of staff's 7 and 9.2), never of this one.

### 5.15 Remote runtimes

Everything runs on the runtime's machine, under its daemon: its own `work`, Docker, agent-browser and `ffmpeg`
[memory rule: limits are owned by each daemon]. The Linux daemon's draft has no row for them yet; its parity table
should gain four (workbrokr and Node 24, Docker, agent-browser with its Chrome, `ffmpeg`), each **not tried** on Linux.
The app reads logs and artifact files through routes, never by path. Opening a remote stack in this computer's browser
needs a forward over the runtime's SSH connection: later (question 6).

### 5.16 Where the code sits, and which way each call goes [my call]

The rename design puts "flows and the stack" above `agents` (its 7.1); the chief of staff's draft puts `artifacts`
above `agents` and below `coordination` (its 9.4). A service calls only lower services. So the order, lowest first:

`plugins` < `secrets` < `limits` < … < `repositories` < … < `agents` < `artifacts` < **`stack`** < `intents` <
`coordination`

| Call | Direction | How |
| --- | --- | --- |
| Run the role's commands; resolve `[stack_env]`; read the machine's load | `stack` → `plugins`, `secrets`, `limits` (services) | Direct calls: all lower. |
| Read an agent's set, its copies, its isolation, its trust mark | `stack` → `agents` | Direct: lower. |
| File an artifact | `stack` → `artifacts` | Direct: lower (the chief of staff's 9.4: "so stack startup can use it without the chief of staff"). |
| Stop an agent's instances before its copies are removed at close | `agents` → `stack` | **A seam:** `features/agents/service` declares a close hook (`BeforeCopiesRemoved`, a trait with one async method) and calls whatever was registered; `stack` implements it; `daemons/runtime` registers it. `agents` never names `stack`. |
| Touch instances at a turn's start and end | `agents` → `stack` | **An event:** `stack` listens for the turn events `agents` already publishes (`AgentUpdated` entering and leaving Working). |
| The brief's stack sentence; Start the stack before the first turn; the set's additions | `intents` → `stack` | Direct: `intents` is higher. |
| A goal's walkthrough step and its demo | `coordination` → `stack` | Direct: `coordination` is higher; it starts an artifact run and hears `ArtifactAdded`. |

The crates (rename design section 4):
- `crates/features/stack/model`: the app's view models and texts (S3);
- `crates/features/stack/service`: the role calls, instances, base copies, artifact runs (S1, S2, S4, S5);
- `crates/features/stack/desktop`: the Run, Logs and Browser tools (S3), through the shell's rail seam (rename 7.3).

The viewers of the three artifact kinds are the artifacts feature's (`features/artifacts/desktop`, the chief of
staff's plan 8); S4 and S5 add each kind's view there.

## 6. The artifacts that need a running stack

### 6.1 What every artifact run shares [my call]

- **The seam with the chief of staff** (its 7 and 9.6): it owns the goal record, the manifest's envelope, storage
  (`<runtime home>/artifacts/<id>/`, text copied to META for a goal, screenshots, videos and HTML in the data folder
  only), the caps (64 MiB a file, 256 MiB an artifact, 4 GiB of a goal's data, oldest walkthrough videos dropped
  first), the HTML view and the viewers. It reserves the step kind `walkthrough` and the kinds `walkthrough`,
  `visual_comparison` and `performance_report`, and refuses them with `not_available` until this project ships. This
  project brings the walkthrough agent role, the step kind's machinery, and the three makers, and files each artifact
  through the artifacts service, in-process. An artifact made outside a goal is kept on its intent, as the chief of
  staff's draft says.
- **The run folder:** `<runtime home>/artifact-runs/<run id>/` (mode `0700`), outside every repository. A run that
  ends `failed` or `cancelled` keeps it 7 days, for a look; a run that files its artifact hands the files over and
  removes the folder.
- **Instances:** the run starts what it needs (the branch instance; the base instance for a comparison or a report),
  touches them at each step, and stops the base instance when it ends.
- **Browser sessions** are made by the daemon before the walkthrough agent starts, one per instance:
  `agent-browser --session hs-<run 8 hex>-branch --allowed-domains 127.0.0.1,localhost[,<stack.browser.allow>] open about:blank`.
  An allowlist set on a live session cannot be dropped (agent-browser's trust boundaries), so the agent cannot widen
  it. One session per instance also keeps the two instances' cookies apart (cookies do not tell ports apart). The
  daemon closes them at the end.
- **Never the person's browser or screen:** headless only; `--headed`, `--cdp`, `--auto-connect` and `--profile` are
  never used; a URL outside the run's instances is refused when the daemon builds the brief; no HAR is ever recorded.
- **The walkthrough agent** is a short-lived agent of its own, not a crew member's turn [my call; question 4]:
  - Claude Code only, in print mode, its working folder the run folder;
  - its tools limited to `Bash(agent-browser:*)`, `Read`, and `Write` inside the run folder, through `--settings`
    (R-M3 showed deny rules holding; R-S2 must show the allow-list holding);
  - `AGENT_BROWSER_SESSION` set to the branch session, the base session named in its brief;
  - its skills: agent-browser's own (`agent-browser skills get core`), which comes with the tool and is never bundled
    [decided 396], and the role's skill pack, if the chief of staff's skill packs name one for `walkthrough`;
  - its tokens count to the goal's budget, or the runtime's when there is no goal.
- **The commands:** `agent-browser` and `ffmpeg` are declared by a new built-in plugin, `browser`
  (`plugins/browser/`), with mise install hints where mise has the tool, so turning the feedback plugin off does not
  turn walkthroughs off; the feedback plugin keeps its own declaration. If the manifest rules require a command plugin
  to list a resource, it lists agent-browser's sessions (`session list`). Readiness: both found at their minimum
  versions; otherwise the Run tool's buttons are disabled with `Install agent-browser to make walkthroughs and
  comparisons.` or `Install ffmpeg to record walkthrough videos.`
- **What it hands back:** `results.json` in the run folder. The daemon checks it before anything is filed: a schema,
  every file named inside the run folder (names `[A-Za-z0-9._-]{1,100}`, the artifacts feature's rule), PNG, WebM, MP4
  or JSON only, a video at most 50 MB, a screenshot at most 10 MB, at most 200 files. A run whose results fail the
  check is `failed`, with the reason.
- **Masking:** every text file of a run is masked for the stack's secrets and the runtime's other secrets before it is
  filed or shown.

### 6.2 Walkthrough videos [decided 394, addendum 8; details my call]

- **What is walked:** the journey steps the intent's criteria cover ("covers UJ-n"); for a goal's demo, every step of
  its journeys. With no journey linked, **Walk a journey…** lets the person pick a journey and steps; with none in
  META, it offers **Walk the criteria**, using each criterion's text as a step, and the artifact says "no journey".
- **The brief** names the URL, each step (id, route or screen, what the person should see), the criteria each covers,
  the files to write and their names.
- **What the agent does:** opens the branch session with flow capture (`--capture flow`), sets the desktop viewport,
  `record start walkthrough.webm --fps 10`, walks each step, takes `step-<UJ-n>.png`, notes the time of each step in
  the video, `record stop`, writes `flow steps --json` to `steps.json`, saves the login state (`state save`) for the
  page figures (6.4), then writes `results.json`: per step `passed`, `failed` or `not_reached`, each criterion's
  verdict, a note of at most 500 characters.
- **At most 15 minutes and 50 MB of video;** past them it stops recording and says so in the results.
- **When:** at an intent's Done inside a goal with journeys, and at a goal's end as its demo, as the chief of staff's
  plan says [decided 394, addendum 8]; outside a goal, on the person's press.
- **The viewer** (artifacts feature): the step list with verdicts and the time of each in the video; **Play** opens the
  video; each step's screenshot inline.

### 6.3 Visual comparisons [decided 394, addendum 10; details my call]

- **What is compared:** the walkthrough's covered steps (or the steps the person picks), on the base and the branch
  instance, at **desktop 1440 × 900** and **mobile** (`set device "iPhone 14"`, 390 × 844), both restored from the
  same snapshot (5.6).
- **The walkthrough agent**, per step and width: reaches the step in the base session and takes
  `<UJ-n>-base-<width>.png`; reaches it in the branch session, takes `<UJ-n>-branch-<width>.png`, then runs
  `diff screenshot --baseline <UJ-n>-base-<width>.png -o <UJ-n>-diff-<width>.png` there, as decision 394 names it.
  Scrollbars hidden (the headless default) and reduced motion set.
- **The share of pixels changed** is read from `diff screenshot`'s JSON output, if it prints one (R-S1). If it does
  not, the daemon counts the difference image's marked pixels; a pair of different sizes counts its extra area as
  changed. Under 0.1% reads **No visible change**.
- **The viewer** (artifacts feature): per step and width, base and branch side by side, a **Difference** toggle and
  the share changed, steps sorted by share changed, largest first.

### 6.4 Performance reports [decided 394, addendum 10; details my call]

- **Build figures** come from the project's own commands (W9): `work stack measure` runs each `stack.measures` entry
  in its repository of the base and the branch instance's folders and returns the figures.
- **Page figures** come from agent-browser, run by the daemon, not the walkthrough agent: for each URL the latest
  walkthrough of the intent visited (else the stack's opening URL), `vitals <url> --json` five times per instance,
  alternating base and branch, at the desktop viewport, with the login state the walkthrough saved (`--state`). The
  median of each figure is kept: LCP, CLS, TTFB, FCP (INP needs an interaction, so it is left out).
- **Trace and profile** [decided 394, addendum 10]: one `trace start|stop` and one `profiler start|stop` per URL per
  instance, around one page load, kept for a person to open in a browser's performance panel; they are not measured.
- **Regressions:** a figure is marked worse past both a share and an amount: bundle +5% and +10 KB; LCP +10% and
  +100 ms; FCP and TTFB +20% and +50 ms; CLS +0.05. A measure may set its own (`regress: { percent, amount }`).
- **Noise:** a figure whose five runs spread more than 25% around their median is marked **noisy**, and the report says
  how many builds were running on the machine at the time (the limits service's reading).
- **The report:** `report.json` (every run and median) and `report.html`, written by the daemon from a fixed template
  with inline SVG bar charts, no script and no outside resource. It is still untrusted [decided 394, addendum 10]
  and opens in the artifacts feature's own web view (`helmsmith-artifact://<id>`, no bridge, no token, no network),
  or as a static file with **Open in browser**.

### 6.5 The artifact manifests [my call]

Each artifact uses the chief of staff's manifest envelope as it stands (`id`, `kind`, `goal`, `intent`, `step`,
`criterion`, `made_by` with `role: "walkthrough"`, `made_at`, `title`, `files`). What is particular to a kind goes in a
text file of its own, `details.json`, listed in `files` (so it is copied to META with the manifest), leaving the
envelope unchanged:

```json
{"version":1,"stack":{"project":"shop","snapshot":"seed","snapshot_key":"3b9e…",
 "repositories":[{"name":"shop-web","branch":"intent/fix-login","branch_commit":"9f1c…","base_commit":"1aa0…"}]},
 "tool":{"agent_browser":"0.45.0"},
 "steps":[{"step":"UJ-3","criteria":["AC-2"],"widths":[{"width":"desktop","size":[1440,900],"changed":0.042,
   "files":{"base":"UJ-3-base-desktop.png","branch":"UJ-3-branch-desktop.png","difference":"UJ-3-diff-desktop.png"}}]}]}
```

That is a `visual_comparison`'s. A `walkthrough`'s steps carry `verdict`, `criteria` (each with its verdict),
`video_at_ms`, `screenshot` and `note`; a `performance_report`'s carry the figures of `report.json` and the names of
the report, the traces and the profiles.

## 7. workbrokr's changes

Each is built in workbrokr's own code (`apps/workbrokr`), with its own tests, and each is useful with no daemon. Two
releases [my call]:

**0.6.0 (WB1):**
- **W4. Stacks over several repositories.** `stack.repos` (key to a sibling folder's name, resolved beside the
  manifest's repository unless `--repos` maps it), `repo` on a service, a refresh entry and a measure, and `REPO_<KEY>`
  in the environment. A person with clones side by side runs a whole stack with no daemon.
- **W5. Instances.** `work stack up|down|status|touch|restart --instance <name>`, with `--repos <json>`, `--state-dir`,
  `--idle-hours`, `[--snapshot]`, `--json`. As every verb, it reads the manifest (`project`, `slots`, `ports`,
  `services`) from the main checkout of the folder it runs in, never from the folders it is handed. An instance holds
  a slot lease with no effort and no area; `up` on a running instance returns it; `down --purge` runs the slot's
  `purge`. Refusals: `NO_FREE_SLOT`, `REPO_MISSING`, `MANIFEST_INVALID`, `SECRET_MISSING`, `INSTANCE_NOT_FOUND`;
  faults `HEALTH_TIMEOUT`, `SERVICE_FAILED`. Its JSON has a `message`, and `status` reports the step while starting.
- **W6. `COMPOSE_PROJECT_NAME=<project>-s<slot>`** for every command run for a slot, efforts included.
- **W7. Declared secrets:** `stack.secrets`, refused when missing, given only to the stack's commands, written nowhere,
  masked in workbrokr's own output.
- **W10. Instances in the registry's other verbs:** `work stack reap` stops expired instances and nothing else (`work
  reap` also stops them, as it stops every expired lease); `work audit` lists instances whose state folder is gone;
  `work plugin sync instance` lists them for the Work tool; `work stack describe --json` prints repositories, services
  in order, secret names, snapshots, measures and the browser's opening service.

**0.7.0 (WB2):**
- **W8. Snapshots:** `stack.snapshots`, made at the first `up` that asks for one, restored at later `up`s and by
  `work stack reset`; `work stack snapshot make|list|drop`.
- **W9. Measures:** `stack.measures`, `work stack measure --instance <name> --json`.

The workbrokr plugin's manifest gains the `instance` resource, its fields and `[provides.stack]` in the daemon's first
plan, with the role's `min_version` and the raised install hint (5.11).

## 8. Approaches considered

1. **The daemon runs the stack itself** (reads a Compose file, picks ports, runs services). Rejected: it takes
   workbrokr's features [owner, decided 349], makes a second port allocator on the machine, and is of no use to a
   person without the daemon.
2. **Each repository's own manifest, wired together by the daemon.** Each repository keeps its manifest and project;
   the daemon starts each and feeds one's ports into the next's environment. Rejected: the wiring between repositories
   (the web's `API_URL`) becomes the daemon's knowledge, each repository leases its own slot, and nothing describes the
   stack as a whole for a person.
3. **One manifest with a `stack` section, in one repository the runtime names (chosen).** workbrokr keeps every
   number and command; the daemon only maps repositories to folders, passes secrets and relays what it is told.
4. **Agents as efforts** (decision 350's 1A). Rejected again here: an instance needs no area, scope or `<type>/<area>`
   branch, and agents keep project 1's branches.

For the artifacts: the walkthrough agent does what needs judgement (reaching a step, saying whether a criterion
holds); the daemon does what must repeat exactly (the page figures, the report, the checks of what the agent wrote).

## 9. Testing (no real tool, browser, Docker or program)

- **workbrokr's own tests** (its spec, 15): a fixture project whose "services" are small scripts in two sibling
  repositories; a script echoing its environment proves `COMPOSE_PROJECT_NAME`, `REPO_*` and the secrets; the env
  file, `.slot`, the registry and the logs are searched for a secret's value (none); two instances on two slots; a
  manifest changed in a handed folder changes nothing (the main checkout's is read); idle expiry and `work stack reap`
  leaving an expired effort alone; a snapshot made once and restored (a "database" that is a file); `NO_FREE_SLOT`.
  Every test sets a scratch `HELMSMITH_HOME`.
- **The daemon:**
  - the `work` stand-in (`--work-bin`, today's `work_standin.rs`) learns `stack describe|up|down|status|touch|restart|reset|measure|reap`,
    with scripted answers, refusals, a slow start and a lost instance;
  - `fake-agent-browser` (it exists) learns `open`, `screenshot`, `diff screenshot`, `record`, `vitals --json`,
    `trace`, `profiler`, `state save` and `close`, writing fixture files; a `fake-ffmpeg` prints a version; both
    reached through the lookup flags, with no real lookup;
  - a fake walkthrough agent (the fake program of the agent tests) writes a good `results.json`, a bad one, and one
    naming a file outside its folder;
  - the close hook: closing an agent stops its instances before the stand-in sees any `retire`;
  - the report's HTML is checked for having no `<script>` and no outside URL;
  - a positive control for every refusal (the isolation check passes a worktree agent and refuses a container one;
    the trust check passes an agent from the person's branch and refuses one from someone else's).
- **The app:** view models of the Run, Logs and Browser tools from fixed `StackView`s, and the texts of 5.11.

## 10. Compatibility

- **`PROTOCOL`** is raised by S1 (routes, events) and by S4 (artifact runs), each number handed out by the coordinator
  with the plan (the chief of staff's 9.3 rule); `WIRE_SCHEMA_HASH` and the golden wire files change with each. Every
  route and event is new, so an older app never calls them, and an older daemon answers `404` (5.11).
- **Migrations:** one, the stack feature's, additive (`intents.starts_stack` defaults to 0), its number handed out
  with S1.
- **workbrokr:** the role's `min_version` is 0.6.0 and the snapshot and measure bindings' 0.7.0; the plugin's Work
  tool keeps working on 0.5.0. A person's own `work` use is unchanged: W6 adds a variable that a manifest may override.
- **Docker** is the project's own business; the daemon never checks for it. A Compose service that cannot start is
  workbrokr's `SERVICE_FAILED` or `HEALTH_TIMEOUT`, with the last probe's output.

## 11. Recordings owed

Made by the coordinator, under decision 141's rules (a scratch folder, `env -i`, scratch repositories), on the owner's
word (question 7). Each changes at most a sentence or a default; each has a fallback.

- **R-S1, agent-browser 0.45.0:**
  1. `--allowed-domains 127.0.0.1,localhost` lets `http://127.0.0.1:5303/` load and blocks another host. *Fallback:* a
     `--proxy` to a closed port with `--proxy-bypass 127.0.0.1,localhost`, so every other host fails.
  2. `record start x.webm --fps 10` and `stop` over two minutes: the file, its size, `ffmpeg` needed. *Fallback:* the
     step screenshots alone, and the run says no video was made.
  3. `--capture flow` with `flow steps --json`: its shape. *Fallback:* the agent's own step log.
  4. `vitals <url> --json`: its fields. *Fallback:* the figures read from one `trace` per URL.
  5. `diff screenshot --baseline … -o …`, with and without `--json`: whether it prints the share changed.
     *Fallback:* the daemon counts the difference image's marked pixels (6.3).
  6. `state save` and `--state` across two sessions; two sessions at once.
  7. `set device "iPhone 14"` and a screenshot's size.
- **R-S2, Claude Code in print mode:** a `--settings` allow-list of `Bash(agent-browser:*)`, `Read` and `Write` in the
  folder refuses another shell command and a write outside. *Fallback:* deny rules for the shells and for file tools
  outside the folder, and the guide says the walkthrough agent has a worktree agent's reach.
- **R-S3, Docker Compose:** one Compose file in two folders with two `COMPOSE_PROJECT_NAME`s and two ports both run;
  a fixed `container_name` collides; `down -v` removes only its own project.
- **R-S4, workbrokr's releases:** whether 0.5.0 is published on npm (the plugin is `needs_setup` until it is), and who
  publishes 0.6.0 and 0.7.0 (question 8).

## 12. The plans

### 12.1 Order and slots

Seven plans. The two workbrokr plans touch no crate; the daemon and app plans follow the rename and the chief of
staff's artifacts core (its plan 2) and rail work.

| # | Plan | Touches | Beside | Forces a full check |
| --- | --- | --- | --- | --- |
| WB1 | workbrokr 0.6.0: stacks, instances, Compose names, secrets, reap and listing (W4-W7, W10) | `apps/workbrokr` only | **Any plan**, from wave 3: no crate, no `PROTOCOL`, no migration | No Rust check; workbrokr's own |
| WB2 | workbrokr 0.7.0: snapshots and measures (W8, W9) | `apps/workbrokr` only | Any plan; after WB1 (same files) | As WB1 |
| S1 | The daemon's stack: the role, the stack repository, the checks, branch instances, routes, events, the close hook, reaping | new `features/stack/service`; `contracts/plugin-protocol` (the role); `features/plugins/service` (running a role's binding); `plugins/workbrokr/plugin.toml`; `features/agents/service` (the close hook's trait and call); `protocol` (wire types, `PROTOCOL`, `wire-schema.json`, golden files); `daemons/runtime` (registration in `main.rs`); one migration | The providers chain and team mode: shares only `protocol`'s number, the wire files and the migration number, handed out by the coordinator. **Not beside** working copies plan 4 or the cleanup plan (both edit `features/agents/service`'s close) | Yes: the root `Cargo.toml` (a new member), `Cargo.lock` |
| S2 | Secrets, intents and base instances: `[stack_env]`, Start the stack, the brief and its address line, base copies and their retire, reset and snapshots | `features/stack/service`; `features/secrets/service`; `features/intents/service` (the column, the set's additions, the brief) | Not beside a plan editing `features/secrets` or the brief (the chief of staff's References) | No |
| S3 | The app: Run, Logs and Browser tools, Settings rows, the intent box, every text | new `features/stack/{model,desktop}`; `features/intents/desktop`; `features/secrets/desktop`; the rail entries through the shell's seam; `clients/desktop/app` (registration) | After the chief of staff's plan 6 (the rail's Goal tool, the New form) | Yes: two new members |
| S4 | Artifact runs and walkthroughs | `features/stack/service`; new `plugins/browser`; `features/artifacts/{service,desktop}` (the kind's view); `protocol` (runs' routes, `PROTOCOL`) | After the chief of staff's plans 2 and 8 (artifacts core, viewers) | Yes: a new plugin member |
| S5 | Visual comparisons and performance reports | `features/stack/service`; `features/artifacts/desktop` (two views) | After S4 | Only if R-S1 sends the difference to the daemon (an image crate in `Cargo.lock`) |

Effort: WB1 and S1 about 15 hours each, the others 11 to 15, about 5 days of building at one plan at a time, close to
`eta.md`'s 5 to 7 days for row 5.

### 12.2 The tasks

**WB1, workbrokr 0.6.0 (9 tasks):**
1. The manifest's `stack` section and the `repo` keys, with validation (`MANIFEST_INVALID` sentences).
2. `work stack describe --json`, reading the main checkout's manifest and the repository map.
3. The registry's instance records: a slot lease held by an instance; `work plugin sync instance`.
4. `work stack up`: the repository map, the state folder, refresh per repository, services in their repositories,
   the steps it reports.
5. `COMPOSE_PROJECT_NAME` for every slot command, efforts included; the purge of a slot's last holder before `up`.
6. Declared secrets: the refusal, the passing, the masking, and the tests that find them in no file.
7. `work stack down [--purge]`, `status`, `touch`, `restart`.
8. Idle expiry, `work stack reap` (instances only) and `work reap`; `work audit`'s line.
9. The README, the skill and the changeset for 0.6.0.

**WB2, workbrokr 0.7.0 (6 tasks):**
1. `stack.snapshots` in the manifest and the data key.
2. Making a snapshot at the first `up` that asks; restoring at later `up`s.
3. `work stack reset --instance [--snapshot]`.
4. `work stack snapshot make|list|drop`, keeping three keys.
5. `stack.measures` and `work stack measure`.
6. The README, the skill and the changeset for 0.7.0.

**S1, the daemon's stack (10 tasks):**
1. `[provides.stack]` in the plugin contract: parsing, placeholders, the built-in-only rule, the role's `min_version`;
   running a role's binding in the plugins service with 5.11's environment.
2. The workbrokr plugin's manifest: the role, the `instance` resource and its fields, the install hint `@0.6`.
3. The stack repository setting and its automatic choice; the name-to-repository map.
4. The availability checks of 5.8 (checks 1 to 5 and 7, with 4b) and their codes.
5. The migration and the instance rows.
6. Start, stop, status and restart through the role; one start at a time; the state from workbrokr's steps.
7. Touching on the turn events, `work stack reap` every 10 minutes, the reconcile at the daemon's start.
8. The close hook in `features/agents/service`, and the stack's implementation: stop both instances before
   project 1's removal; the notice.
9. The routes, the logs route with masking, the events; `PROTOCOL` raised.
10. The guide: a new `docs/stacks.md`, and the plugins guide's role section.

**S2, secrets, intents and base instances (8 tasks):**
1. `[stack_env]` in `secrets.toml`: the table, its reserved names, its routes.
2. Passing the declared secrets to `up`, `restart` and `reset` only; the `secrets_missing` check.
3. `intents.starts_stack`, the set's additions at the first start, the start before the first turn.
4. The brief's stack sentence and the address-change line.
5. Base copies: the merge base, `stack-base/<unit>` branches, their rows.
6. The base instance's start and stop; retiring base copies at close and when the merge base moved.
7. Reset data and the snapshot choice through the role; the install hint `@0.7` (needs WB2).
8. The guide's sections on secrets, intents and the base.

**S3, the app (8 tasks):**
1. The stack's model: `StackView`, the events, the texts.
2. The Run tool: instance lines, services, the buttons, the refusals.
3. Starting and stopping from Run, with the step line; Reset data's question.
4. The Logs tool: the service menu, the tail, following.
5. The Browser tool and Open (this computer only).
6. Settings: Stack repository, the two limits, Stack secrets (test only).
7. The intent editor's box and its line.
8. The older-daemon line, the remote line, the guide's pictures and texts.

**S4, artifact runs and walkthroughs (9 tasks):**
1. `artifact_runs` and the run folder; waiting for a place; cancelling; the runs' routes and `PROTOCOL`.
2. The `browser` plugin: `agent-browser` and `ffmpeg`, their install hints and readiness.
3. Browser sessions made by the daemon, with the allowlist; closing them.
4. The walkthrough agent: Claude Code with the run's settings, its environment and skills.
5. The walkthrough's brief from journey steps, criteria, or the criteria alone.
6. Checking `results.json` and the files; masking text.
7. Filing the `walkthrough` artifact (envelope and `details.json`) through the artifacts service; the step kind
   `walkthrough` the chief of staff starts, and a goal's demo.
8. The walkthrough's view in `features/artifacts/desktop`: steps, verdicts, times, Play.
9. The guide's walkthrough section.

**S5, comparisons and performance reports (9 tasks):**
1. The comparison's brief, its four screenshots and two differences per step.
2. The share changed: from `diff screenshot`'s output, or counted by the daemon (R-S1).
3. Filing the `visual_comparison` artifact, and its side-by-side view with the Difference toggle.
4. Measures through the role, on both instances.
5. Page figures: `vitals` runs, alternating, with the saved state; medians and noise.
6. One trace and one profile per URL per instance.
7. Regressions and their thresholds; the manifest's own.
8. `report.json` and `report.html` from the fixed template; filing the `performance_report` artifact.
9. The guide's comparisons and reports section.

## 13. Left to the builder

- The exact JSON of workbrokr's new commands, within section 7, and of `results.json`, within 6.1 to 6.5.
- The tolerance of the daemon's pixel count, if R-S1 sends it there (6.3).
- Column and type names, within 5.14.
- The close hook's exact trait, within 5.16.

## 14. Calls made for the owner (to verify)

1. **Ports come from workbrokr's registry; the daemon only relays them,** against the brief's "handed out by the
   daemon" (5.4).
2. **A stack is described by a `stack` section in one repository's workbrokr manifest,** chosen per runtime and found
   automatically when only one has it (5.2).
3. **The manifest is always read from the stack repository's main checkout,** never from an agent's copy, so a branch
   cannot change the registry and no check imports an agent's code (5.2).
4. **Instances are not efforts:** new `work stack` verbs on folders the daemon hands, with a state folder outside the
   copies (5.3, W5).
5. **`COMPOSE_PROJECT_NAME=<project>-s<slot>`,** set by workbrokr for every slot command, efforts included (5.5).
6. **Snapshots are made once per data key by the manifest's own seed, kept in workbrokr's cache, last three per name;
   both instances of a comparison restore the base's** (5.6).
7. **Stack secrets live in a `[stack_env]` table of `secrets.toml`,** passed as variables to three commands only;
   "test only" is a stated rule, not a check (5.7).
8. **Stacks start for worktree agents only;** container, Strands Box and Docker Sandboxes agents are refused (5.8).
9. **Agents made from someone else's branch or from feedback are refused a stack** (5.8, 4b).
10. **An intent with Start the stack gets the stack's repositories in its set at its first start** (5.8).
11. **Base copies are worktrees on `stack-base/<unit folder>` branches,** retired like copies (5.9).
12. **The base commit is the merge base at the base instance's start,** not the copy's first base (5.9).
13. **4 instances per runtime and a 2-hour idle stop;** the daemon calls `work stack reap` (instances only) every 10
    minutes, never `work reap` (5.10).
14. **Closing stops both instances, with `--purge`, before the copies are removed,** through a close hook `agents`
    declares and `stack` fills (5.10, 5.16).
15. **The role `[provides.stack]`** on the workbrokr plugin, with its own `min_version`, the install hint raised to
    match, and the agent's `PATH` but never its sign-in or `[agent_env]` (5.11).
16. **Open uses the person's own browser, for this computer's stacks only;** no embedded browser yet (5.12).
17. **The brief tells the agent its addresses; the agent cannot restart its stack until an agent tool route exists**
    (5.13).
18. **`stack` sits above `artifacts` and below `intents`** in the feature order (5.16).
19. **One walkthrough agent (Claude Code only, tools limited to agent-browser and its folder) does all browser work
    that needs judgement;** the daemon makes the sessions and their allowlist first (6.1).
20. **A new built-in `browser` plugin declares `agent-browser` and `ffmpeg`** (6.1).
21. **Page figures are run by the daemon:** five `vitals` per URL per instance, alternating, medians, desktop only, no
    INP; one trace and one profile per URL per instance (6.4).
22. **Regression thresholds** of 6.4, adjustable per measure.
23. **Kind-specific detail goes in a `details.json` file,** leaving the chief of staff's manifest envelope unchanged
    (6.5).
24. **Two workbrokr releases,** 0.6.0 and 0.7.0, each with its own plan (7).

## 15. Questions only the owner can answer

1. **Who hands out ports?** The brief says the daemon. workbrokr already hands out slots and ports from one registry
   per machine, and keeps your reserved slot 0 yours; a second allocator in the daemon could give an agent's stack a
   port your own `work start` holds. **Recommendation: workbrokr hands them out; the daemon relays them** to the
   agent, the app and the artifacts.
2. **Where is a stack over several repositories described?** **Recommendation:** a `stack` section in one repository's
   workbrokr manifest (shop-meta in the example), read from that repository's main checkout, chosen per runtime under
   Settings and found automatically when only one repository has one. The alternative, always META, would put each
   project's services in the repository the chief of staff keeps its records in.
3. **Container and sandboxed agents:** starting their stack on the machine would run code they wrote outside their
   isolation, with the stack's secrets. **Recommendation: refuse in this project;** running a stack inside an agent's
   own isolation gets its own design later.
4. **The walkthrough agent:** a short-lived Claude Code agent whose shell may run only agent-browser (after R-S2), its
   tokens counted to the goal's budget. **Recommendation: yes, Claude Code only;** agy, Codex and Copilot cannot be
   limited this way yet.
5. **Limits:** **Recommendation: at most 4 stacks running per runtime, each stopped after 2 hours unused,** both in
   Settings.
6. **Opening a remote runtime's stack** in this computer's browser needs a forward over SSH. **Recommendation: later,
   as its own small plan;** artifacts and logs work for remote runtimes from the start.
7. **Recordings R-S1 to R-S3:** real agent-browser, one Claude Code print run (a few cents) and Docker Compose, by the
   coordinator in scratch folders. **Recommendation: yes,** R-S3 before S1, R-S1 and R-S2 before S4.
8. **workbrokr's releases:** 0.5.0 must be on npm for the plugin to be ready, and 0.6.0 and 0.7.0 follow.
   **Recommendation:** you publish each when its plan merges, as before.
