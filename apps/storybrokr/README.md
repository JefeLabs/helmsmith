# @helmsmith/storybrokr

> Where storybrokr sits in a feature's life (leased per worktree by `work start --story`, swept at finish and retire): see [The life of a worktree](#the-life-of-a-worktree) below.

Brokers a throwaway Storybook that contains just one component — and the
components it imports — from a repo's existing `.storybook/` config. A local
daemon owns the running instances, a CLI and an MCP server drive it, and
either surface hands back a URL for every story in seconds instead of the
minutes a full Storybook build takes.

## Why

Booting a whole design system's Storybook to look at one component is slow,
and it gets slower as the design system grows. A 2026-09-06 spike against
skoolscout-com's `app-ui` (Storybook 10.5.0, Node 26) measured the gap:

| Config | Story files | Index entries | Ready |
|---|---|---|---|
| Full app-ui Storybook, run 1 | 356 | 2368 | 38.1s |
| Full app-ui Storybook, run 2 | 356 | 2368 | 38.0s |
| `organisms/calendar/section` + children, run 1 | 16 | 83 | 6.6s |
| `organisms/calendar/section` + children, run 2 | 16 | 83 | 5.5s |

Scoping the config down to one component and its child tree cut both the
work Storybook has to do and the wait before the first screenshot — roughly
6x on this repo, and it only gets better as the design system grows because
the scoped config's size tracks the component, not the whole system. In
storybrokr's own e2e suite, a small react-vite host boots in under two
seconds.

## Install

```bash
npm i -g @helmsmith/storybrokr      # provides `storybrokr` and `story`
```

`story` is the short name for typing (`story up`, `story check`), as `work` is
for workbrokr. Scripts and hooks call `storybrokr`.

Requires Node 24 or newer, and a host repo that:

- runs Storybook 7 or newer (older versions fail with `HOST_INVALID`),
- has a `.storybook/main.*`, and
- has its own `node_modules/.bin/storybook` installed.

## Quick start

```bash
storybrokr up components/core/atoms/button
```

The first `up` for a component starts the daemon if one isn't already
running for you, generates a scoped config directory, boots the host's own
`storybook` binary against it on a free port, and waits until it's ready —
printing the instance's id, status, URL, and one line per story once it is.
A second `up` for the same host + component reuses the running instance
instead of booting another one. Add `--json` to get the full instance
record (see `SKILL.md` for its shape) instead of the human-readable summary,
and pipe `stories[].iframeUrl` from that record into a screenshot tool —
it's the story alone, with no Storybook chrome around it.

```bash
storybrokr down <id>       # stop it, or let the idle TTL reap it
```

## How it works

`storybrokr up` resolves the host by walking up from the given path until it
finds a `.storybook/` with a `main.*`, then discovers the component's own
story file(s) (falling back to imported child stories when the root directory
has none, or when `--include-children` is passed) and every local module they
import. It writes a generated config
directory under the host's own
`node_modules/.cache/storybrokr/<instance-id>/`: a `main.ts` that spreads the
host's real `main` config and overrides only `stories` (to the discovered
files) and any absolute paths that need rebasing (`staticDirs`, a Next.js
`nextConfigPath`), plus a `preview`/`manager` file that re-exports the
host's own if one exists. Nothing about the host's addons, webpack/vite
config, or theme changes — the scoped instance runs the same Storybook the
host would.

A local daemon (HTTP on `127.0.0.1`, guarded by a bearer token written to
`~/.storybrokr/daemon.json`) owns every running instance: the CLI and MCP
server are both thin clients that auto-start it on first use. Each instance
also gets a `storybrokr.json` sidecar next to its generated config, so the
daemon can rediscover instances still running from its last restart. An
idle-reaper sweeps on an interval and stops any `ready` instance whose TTL
has elapsed since it was last touched (every `get`/`touch`/reused `up`
resets the clock), or whose `hostRoot` directory has been removed (e.g. a
cleaned-up git worktree); a `0` TTL disables idle reaping.

## Commands

| Command | Purpose |
|---|---|
| `storybrokr up <path> [--host <dir>] [--include-children] [--ttl <min>] [--no-wait] [--json]` | Boot or reuse |
| `storybrokr ls [--host <dir>] [--json]` / `get <id \| path> [--host <dir>] [--json]` | Inspect |
| `storybrokr down [<id \| path>] [--host [<dir>]] [--all] [--json]` | Stop |
| `storybrokr open <id \| path> [--host <dir>] [--story <id>]` | Open the manager, or one story, in the browser |
| `storybrokr touch <id \| path> [--host <dir>]` | Reset the idle timer |
| `storybrokr check <id \| path> [--host <dir>] [--story <id>]... [--concurrency <n>] [--wait-for-text <t> \| --wait-for-selector <s>] [--timeout <ms>] [--json]` | Run stories headlessly; pass/fail per story, exit 1 on any failure |
| `storybrokr screenshot <id \| path> <story-id> [--host <dir>] [--out <path>] [--viewport <WxH>] [--clip root\|viewport\|page] [--wait-for-text <t> \| --wait-for-selector <s>] [--timeout <ms>] [--json]` | Write a PNG of one story |
| `storybrokr logs <id \| path> [--host <dir>] [--follow]` | Storybook output |
| `storybrokr doctor [<path>]` | Pre-flight a host |
| `storybrokr daemon start\|stop\|status` | Daemon control |
| `storybrokr mcp` | MCP stdio server |

A few behaviors worth knowing:

- `--host <dir>` (or `STORYBROKR_HOST` in the environment) scopes path-based
  resolution and `ls` to a specific host/worktree, preventing cross-worktree
  collisions when multiple worktrees run stories for the same component.
  `storybrokr down --host [<dir>]` stops every instance belonging to that host.
- `--include-children` includes story files of local components imported by the
  target component (by default, only the target component's own stories are
  included unless it has none).
- `--ttl` accepts fractional minutes (`--ttl 0.5`); pass `0` to disable
  reaping for that instance.
- `up --no-wait` returns as soon as the instance is registered, with
  `status: "starting"` — poll `get <id>` until it flips to `"ready"`.
- `logs --follow` streams until the instance's log stream ends on its own
  (the instance stopped, or the daemon shut down); Ctrl-C also stops it.
- `daemon status` prints `not running` only when no daemon answers on the
  configured home; any other failure is reported as an error, not silently
  treated as "not running".

## Check and screenshot

Both drive a headless Chromium that the daemon owns. `playwright` is a
regular dependency; the browser itself is fetched on the first
`check`/`screenshot` (`playwright install chromium`, logged by the daemon)
and reused afterwards. `storybrokr doctor` shows whether it is present.

A story **settles** when Storybook's preview reports its render phase
`completed` (play functions run before that), network activity goes quiet,
and, if given, `--wait-for-text` / `--wait-for-selector` matches. Hosts that
show a Suspense fallback first ("Loading translations…") need the wait flag.

- `check` runs every story in the instance (or `--story` ids) across up to
  `--concurrency <n>` isolated browser contexts (default `checkConcurrency`,
  `4`) and prints one line per story in input order. A
  failing or timed-out story is a result row, not an error; the exit code
  is 1 when any story is not `pass`. `played` is true when a play function
  actually ran.
- `screenshot` captures `#storybook-root`'s bounding box by default
  (`--clip viewport` or `page` for the alternatives) at `--viewport`
  (default `1280x720`). A relative `--out` resolves against your cwd; the
  default is `<instance configDir>/screenshots/<story>-<WxH>.png`. It refuses
  to capture a story that failed or timed out (`STORY_FAILED`,
  `STORY_TIMEOUT`).

## MCP

Register storybrokr as an MCP server once it's installed globally:

```bash
claude mcp add storybrokr -- storybrokr mcp
```

Working from this monorepo instead, after building the package:

```bash
pnpm --filter @helmsmith/storybrokr build
claude mcp add storybrokr -- node apps/storybrokr/bin/storybrokr.mjs mcp
```

The MCP server is a thin client of the same daemon the CLI talks to — tools
are `storybrokr_up`, `storybrokr_list`, `storybrokr_get`, `storybrokr_down`,
`storybrokr_logs`, `storybrokr_touch`, `storybrokr_inspect_host`,
`storybrokr_check`, and `storybrokr_screenshot`. `up`'s `ttlMinutes` is an
integer over MCP (the CLI's `--ttl` is the one that takes fractions),
`includeChildren: true` mirrors `--include-children`, and
`wait: false` mirrors `--no-wait`. Every instance-resolving tool accepts an
optional `hostRoot` (falling back to `STORYBROKR_HOST`). `storybrokr_screenshot`
returns the written path, not the image; pass an absolute `outPath` to save
outside the host repo. See `SKILL.md` for the full tool schemas and the instance
record shape.

## Configuration

`~/.storybrokr/config.json` (all keys optional; unset ones use the default):

| Key | Default | Meaning |
|---|---|---|
| `ttlMinutes` | 30 | Idle minutes before a ready instance is reaped |
| `instanceCap` | 10 | Max concurrent `starting`/`ready` instances |
| `checkConcurrency` | 4 | Default parallel browser contexts for `check` (1–8) |
| `portRangeStart` | 6100 | First port tried for a new instance |
| `portRangeEnd` | 6199 | Last port tried |
| `readinessTimeoutMs` | 120000 | How long to wait for an instance to report ready before `BOOT_TIMEOUT` |
| `reaperIntervalMs` | 60000 | How often the daemon checks for idle instances |
| `autoStartWaitMs` | 10000 | How long a client waits for an auto-started daemon to come up |
| `browserIdleMinutes` | 10 | Minutes with no open check/screenshot before the daemon closes its Chromium; `0` keeps it open |

`STORYBROKR_HOME` overrides the home directory (`~/.storybrokr` by default) —
the daemon's lock, token, state, and config all move with it; the e2e suite
uses this to run against an isolated home. `STORYBROKR_HOST` sets the default
host directory (`--host` overrides it) for multi-worktree isolation. `STORYBROKR_PORT` pins the port
the detached daemon entry (`dist/server/start.js`, used when a command
auto-starts the daemon) binds to; the foreground `storybrokr daemon start`
takes `--port <n>` instead (default: ephemeral). Either way, `daemon.json`
records whichever port was actually bound.

## Limits

- No file watching: a component added to the tree after `up` isn't picked
  up until the next `up` for that instance regenerates the config.
- Loopback only — there's no remote or multi-host mode.
- Exercised frameworks: `react-vite` runs in CI against a checked-in
  fixture; `@storybook/nextjs` is exercised opt-in (see Contributing) and
  isn't part of the CI gate.
- The per-instance config dir lives under `node_modules/.cache/storybrokr/`,
  which is the Vite config root Storybook's builder uses — so aliases or
  plugins declared only in the host's `vite.config.ts` are not picked up,
  and tsconfig `paths` are not forwarded. Declare them in
  `.storybook/main.ts`'s `viteFinal` for now; forwarding the host Vite
  config is a tracked follow-up.
- The daemon only rediscovers instances still running from a previous
  session for hosts it already has a record of in `~/.storybrokr/state.json`.
  If that file is ever lost, instances left running in other hosts aren't
  rediscovered — they sit there until the next `up` for that same component
  (which regenerates and reclaims the config dir) or a manual
  `node_modules/.cache/storybrokr` cleanup in the host.

## Contributing

```bash
pnpm --filter @helmsmith/storybrokr test       # unit + integration, no Storybook needed
pnpm --filter @helmsmith/storybrokr test:e2e   # builds, then drives the built CLI + MCP
```

`test:e2e` builds the package and runs it against the checked-in
`tests/e2e/fixtures/host-react-vite` fixture, using ports 6100–6199 on an
isolated `STORYBROKR_HOME`. One more suite is opt-in, off by default:

- `STORYBROKR_E2E_HOST=<path>` (optionally with `STORYBROKR_E2E_COMPONENT=<path>`)
  points the e2e suite at a real external host instead of the fixture —
  useful for exercising a framework other than react-vite, like Next.js.

The e2e suite drives a headless Chromium for the render, check, and
screenshot tests, so it needs Playwright's browser installed once per
machine:
`pnpm --filter @helmsmith/storybrokr exec playwright install chromium`.
CI runs the same install step before `test:e2e`.

A component may be a folder, a story or module file, or a bare stem (`src/Button/Button`); a stem resolves to its module file, or to its stories file when that is all there is.

## The life of a worktree

One feature's arc through `work` (@helmsmith/workbrokr), storybrokr and pritty. storybrokr's parts are steps 2, 4 and 6:

1. **Start the area.** `work start --area <area>` creates the area's worktree on a `<type>/<area>` branch, merged up to date with the base branch (never rebased), and leases a slot when the work is full-stack (frontend work takes none).
2. **Tasks, in parallel.** `work start --task <task>` cuts a worktree per task, on `<type>/<area>--<task>`, from the area branch, each scoped to its part of the area so two tasks cannot write the same files. A frontend task with `--story` gets its own storybrokr Storybook.
3. **Commit.** The repository's hooks refuse commits to protected branches, outside the task's scope, or to shared files another effort has locked.
4. **Converge.** `work finish --task <task> --into-area` merges each task into the area branch and stops its Storybook.
5. **Publish.** `work pr` pushes the area branch, then hands over to `pritty pr --no-push`, which opens or updates the pull request with the repository's conventions (its template, labels and reviewers).
6. **Finish.** `work finish --area <area>` pushes what is new, stops the area's services, releases its leases and stops its Storybook; the worktree stays for review fixes. Review and merge happen on GitHub, by people: the tools never rebase and never merge a pull request.
7. **Clean up.** After the merge, `work retire --area <area>` archives the effort, removes the worktree and deletes the merged branches. `work start` reaps expired leases first, and `work audit` reports anything forgotten.

Everything between `work start` and `work retire` is recorded in one registry, so `work status` shows where an effort stands, after a crash too.
