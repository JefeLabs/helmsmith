# @helmsmith/storybrokr

## 0.4.1

### Patch Changes

- 418f49c: Dependency update: `playwright` 1.66. `check` and `screenshot` download the Chromium it needs on first use.
- 418f49c: Dependency update: `@modelcontextprotocol/sdk` 1.32.3.
- Updated dependencies [418f49c]
  - @helmsmith/cli-kit@0.0.2

## 0.4.0

### Minor Changes

- cd1698a: `story` is a short name for `storybrokr`, as `work` is for workbrokr: `npm i -g @helmsmith/storybrokr` now installs both commands, which run the same CLI (`story up`, `story check`, `story --version`). Scripts and hooks keep calling `storybrokr`, the name that cannot collide with another `story` on someone's PATH.

### Patch Changes

- 1cd231a: Dependency updates. Playwright 1.64 → 1.65: the first run after upgrading downloads the Chromium build that Playwright 1.65 uses, as storybrokr already does whenever Chromium is missing. Also `@modelcontextprotocol/sdk` 1.32.2 and `commander` 15.1.

## 0.3.3

### Patch Changes

- b446f8f: `check` no longer fails stories when Vite reloads the preview while they render. When Vite's dependency cache is stale — the first `check` after `up` on a new or changed setup — Vite re-bundles a dependency it only discovers on the first story load and fully reloads every open page ("optimized dependencies changed. reloading"). Every story in flight was reported as `fail` with `driver error: … Execution context was destroyed`. `check` now waits for the reloaded page and keeps polling within the story's timeout (the event recorder re-installs itself on every load); a page that reloads more than 3 times still fails, with a reason that says so.

## 0.3.2

### Patch Changes

- Dependency upgrades: `@modelcontextprotocol/sdk` ^1.32.1 (closes high-severity advisories in < 1.32, and its express/ajv dependencies now resolve to patched versions), `playwright` ^1.64.1 (a newer Chromium build — the first `check`/`screenshot` after upgrading downloads it), `zod` ^4.6.7, `chalk` ^6.0.1.

## 0.3.1

### Patch Changes

- `STORYBROKR_HOST` now scopes every verb like an explicit host: when the named host has no instance for the component, `get`, `check`, `screenshot`, `logs`, `touch` and `down` report `INSTANCE_NOT_FOUND` instead of falling through to another worktree's instance.
- A component given as a bare stem (`src/Button/Button`, `components/…/charts/ChartSkeleton`) resolves to its module file, or to its stories file when that is all there is, instead of `COMPONENT_NOT_FOUND`; the record and the instance id are the same as for the full path.
- `logs` for an instance adopted after a daemon restart reads `storybook.log` instead of returning an empty buffer, and `logs --follow` tails the file for new lines.
- The browser pool no longer lets a crashed browser's late context-close events lower the live context count, which could arm the idle close in the middle of a check.

## 0.3.0

### Minor Changes

- Spec 2 (worktree isolation): realpath host identity, `--host` on every verb, `STORYBROKR_HOST`, `Registry.resolve` scoping with `INSTANCE_AMBIGUOUS`, `down --host` / `downByHost`, orphan reaping when a host disappears, root-first story discovery with `--include-children`, `--concurrency` for `check` with one browser context per worker, instance cap 10.
- `down --if-running`: do nothing, and start no daemon, when none is listening.

### Patch Changes

- The thirteen storybrokr findings of the 2026-10-18 tooling review (S1–S13; helmsmith `docs/superpowers/specs/2026-10-18-work-tooling-review.md` §4.1a), each with a test that failed first: `down --all --host` scoped to the host; `up` honours `STORYBROKR_HOST`; a repeat `up` applies an explicit TTL; Storybook children log to a file and survive the daemon's exit; adoption after a daemon restart (dead processes dropped, mid-boot instances watched to ready); reconcile under the daemon lock; wildcard-aware port probe; leaf-file discovery no longer takes a sibling component's stories; per-instance locking between `up` and `stop`; legacy `includeChildren` default; flag-only flips keep the instance; `down` never falls through to another worktree; canonical paths for deleted worktrees; a failed check worker stops the others; `checkConcurrency` range-checked.

## 0.2.0

### Minor Changes

- 380b0c7: `check` and `screenshot` (CLI + MCP): run stories headlessly with pass/fail per story, and write a PNG of one story at a chosen viewport. Adds a `playwright` dependency; Chromium is fetched lazily on first use. New config key `browserIdleMinutes`.

## 0.1.0

### Minor Changes

- 89614cf: Initial release: broker ephemeral single-component Storybook instances from an existing host Storybook — daemon, CLI, and MCP server.
