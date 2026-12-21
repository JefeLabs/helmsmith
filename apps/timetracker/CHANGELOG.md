# @helmsmith/timetracker

## 0.1.6

### Patch Changes

- 418f49c: Dependency updates. Bun 1.5 and the DynamoDB clients 3.1194. `@inquirer/prompts` moves to a patch that supports Node 24.0 to 24.14 again.

## 0.1.5

### Patch Changes

- 1cd231a: Dependency updates: `discord.js` 14.28, the optional `@aws-sdk/client-dynamodb` and `@aws-sdk/lib-dynamodb` 3.1169, `commander` 15.1 and `@inquirer/prompts` 8.8.

## 0.1.4

### Patch Changes

- 98ba4c1: Installing from npm now gets OpenTUI 0.5.10 and React 19.2.9, the versions these CLIs are built and tested with. The packages asked for `@opentui/core` and `@opentui/react` as `^0.5.10`, which on a 0.x version allows any 0.5.x, so a fresh install picked the newest one (0.5.17 as of this release). That version requires Node 26.4 or later, so `npm install` printed an `EBADENGINE` warning on Node 24, and the terminal UI ran on an OpenTUI version that was never tested here. Both are now exactly `0.5.10`. `react` was `^19.2.9` and resolved to 19.3.1; it is now exactly `19.2.9`.

## 0.1.3

### Patch Changes

- 7c26bd3: `timetracker --version` and the library's `version` export now report the package version; both were a hard-coded `0.1.0`. The package no longer lists the workspace libraries `@helmsmith/cli-kit` and the private `@helmsmith/tui-view-components` as runtime dependencies. They were already bundled into `dist`, but listing them made `npm install @helmsmith/timetracker` fail looking for the private one. The bundle also keeps the `node:` prefix on builtin imports: it used to turn `import('node:sqlite')` into `import('sqlite')`, so the SQLite store failed to open under Node (`Cannot find package 'sqlite'`). Under Bun, which the launcher uses, it was unaffected.

## 0.1.2

### Patch Changes

- 9281bab: Security: the launcher only ever runs the Bun installed as the package's `bun` dependency, and timetracker now declares that dependency. Before, timetracker had no `bun` dependency and always ran a bare `bun`, looked up through `PATH` (on Windows, in the current directory first), so a repo you ran it in could supply its own `bun`. A system-wide Bun is no longer needed; if the vendored one is missing, the launcher exits 1 with a reinstall message.
- f8888da: Interactive screens no longer burn CPU while they sit open. Every screen that binds a key (`connect`, mech-pencil's `wizard`, timetracker's summary, and any list, menu, table or confirm prompt) re-registered its key bindings in an endless loop, re-rendering hundreds of thousands of times and holding a core at 100% or more. Bindings now register once.

## 0.1.1

### Patch Changes

- a1cbe5a: Security: the Bun launcher no longer loads `bunfig.toml` or `.env*` files from the current directory. Previously, running the CLI inside a directory containing a `bunfig.toml` with a `preload` executed that script (and a `.env` there was loaded into the CLI's environment), so invoking the tool inside a cloned repo could run that repo's code. The launcher now starts Bun with `--no-env-file` and `--config=<package>/bunfig.toml`, and the package ships an empty `bunfig.toml`.
  
  timetracker still reads `./.env` itself through its config loader, as documented; `.env.local` and other `.env.*` variants that only Bun's auto-loader picked up are no longer read. Running a CLI directly under Bun (`bun x …`) bypasses the Node launcher and is not covered.
