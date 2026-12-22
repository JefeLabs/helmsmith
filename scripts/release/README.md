# Release scripts: the Mac app

These scripts build, pack and check `Helmsmith.app` (the desktop app with its
daemon inside) and pack it as a disk image. They are plain bash, so a local run
from a clean clone covers almost everything a CI run does. Nothing here holds a
token, a secret or signing material: signing takes an identity that is already
in the caller's keychain.

## The scripts

| Script | What it does |
| --- | --- |
| `build-macos.sh <root>` | Compiles everything the bundle needs: the app and daemon (release), the built-in plugins, the web pages, and the flow-designer library when `web/` uses it. Remaps source paths so the binaries carry no home folder. |
| `bundle-macos.sh <root> [release\|debug] [out]` | Assembles `Helmsmith.app` from what `build-macos.sh` built, writes `Info.plist`, and signs inside-out (plugins, daemon, bundle). Prints the `.app` path last. |
| `bundle-check.sh <app> <scratch> [--dist]` | Checks a bundle without opening its window: the plist, the signature, the web pages, and that the bundled daemon starts on a scratch home and loads every bundled plugin. Exits non-zero when any check fails; the last line is `bundle-check: ok` or `bundle-check: N failed`. |
| `make-dmg.sh <app> <version> <out>` | Packs the `.app` as `Helmsmith-<version>-arm64.dmg` with an `Applications` link, signs the image when an identity is given, and writes `<dmg>.sha256`. Prints the dmg path last. |
| `check-clean.sh [--binary] <path>...` | The hygiene check: a home path, an email address, or the local git identity in anything a release publishes. Prints locations only, never the matched text. |
| `helmsmithd.entitlements` | Hardened-runtime entitlements for the daemon, used only when signing with a certificate. |

## The recipe

From the repository root (`$PWD`):

```sh
scripts/release/build-macos.sh "$PWD"
HELMSMITH_BUNDLE_KIND=dist HELMSMITH_RELEASE_VERSION=0.1.0-team.1 \
  scripts/release/bundle-macos.sh "$PWD" release "$PWD/dist"
scripts/release/bundle-check.sh "$PWD/dist/Helmsmith.app" "$(mktemp -d)" --dist
scripts/release/make-dmg.sh "$PWD/dist/Helmsmith.app" 0.1.0-team.1 "$PWD/dist"
```

A dist build made on a developer's own Mac is for checking only. Releases are
built in CI.

### In CI

A local dry run of this recipe on 2026-12-22, from a fresh clone at a detached
HEAD under the home folder, took 419 s for `build-macos.sh` (12 cores, with
other builds running, the dependency cache cold for these flags), and left
3.7 GB in `target/`. The disk image was 67 MB. A hosted Mac runner has 3
cores and about 14 GB of disk: expect a cold build there to take several
times longer, and keep `target/` and the cargo registry within the disk.

## Environment

| Variable | Read by | Meaning |
| --- | --- | --- |
| `HELMSMITH_BUNDLE_KIND` | `bundle-macos.sh` | `dev` (the default) or `dist`. A `dev` bundle bakes the calling shell's `PATH` into `Info.plist`, and on any branch but `main` it also sets the no-real-home guard and a scratch home. A `dist` bundle bakes the fixed `PATH` below and nothing else, whatever branch or detached HEAD it is built from. |
| `HELMSMITH_RELEASE_VERSION` | `bundle-macos.sh` | Required for `dist`. Stored as `HelmsmithReleaseVersion` in `Info.plist`. Must match `X.Y.Z` with an optional `-suffix` of dot-separated letters and digits. |
| `HELMSMITH_SIGN_IDENTITY` | `bundle-macos.sh`, `make-dmg.sh` | The `codesign` identity. Default `-` (ad hoc). Any other value signs with a secure timestamp and the hardened runtime, and signs the dmg too. |
| `MACOSX_DEPLOYMENT_TARGET` | `build-macos.sh` | The oldest macOS the binaries run on. Default `14.0`. |
| `RUSTFLAGS` | `build-macos.sh` | Kept, with the path remapping appended. |
| `CARGO_HOME` | `build-macos.sh` | The cargo home to remap. Default `~/.cargo`. |

The fixed `PATH` of a dist bundle is
`/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`. The daemon
finds `claude` and plugin commands beyond it anyway: its lookup also searches
mise's shims, `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin` (see
`docs/agent-programs.md`, "The lookup").

## Tests

These are local tests, not part of CI:

```sh
bash scripts/release/tests/check-clean.test.sh
bash scripts/release/tests/bundle.test.sh "$PWD"   # after build-macos.sh
```

`bundle.test.sh` starts the bundled daemon only under `env -i`, on a scratch
home, with the guard variables set and stand-ins for `gh` and `work` first on
`PATH`. It needs no network and runs no real agent program.

`check-clean.sh` allows three homes that belong to no person, each only as a
whole path part: `/Users/runner` (a hosted runner), `/Users/Shared`, and
`/home/agent` (SANDBOX_HOME, the agent user inside the containers and sandboxes
Helmsmith makes; the daemon names it). With `--binary`, where strings run
together, `/home/agent` followed by `-` or `.` is allowed too. It fails closed
(exit 2) on a folder it cannot list, a file it cannot read, a link (never
followed, always listed), or nothing to check.
