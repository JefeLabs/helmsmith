#!/bin/bash
# Compiles everything Helmsmith.app needs, for bundle-macos.sh:
#   the app and the daemon   cargo build --release (helmsmith-desktop-app,
#                            helmsmith-runtime) into target/release
#   the built-in plugins     cargo plugins pack --release, into
#                            target/release/plugins
#   the flow-designer lib    only when web/vite.config.ts uses it (pnpm)
#   the web pages            npm ci and the checked build, into web/dist
#
# Usage: build-macos.sh <repo root>
#
# rustc embeds source paths in a binary (panic locations, file!()). The
# repository, the cargo home and the toolchain's folder are remapped to
# /build/helmsmith, /build/cargo and /build/rust, so the binaries carry no
# home folder of whoever built them (with the rust-src component installed,
# rustc writes the standard library's paths under the toolchain's folder);
# bundle-check.sh --dist fails on one that does. These RUSTFLAGS make this a
# build of its own, separate from a plain `cargo build`.
#
# Environment: MACOSX_DEPLOYMENT_TARGET (default 14.0), RUSTFLAGS (kept, the
# remapping appended), CARGO_HOME (default ~/.cargo).
set -euo pipefail

ROOT="$(cd "${1:?usage: build-macos.sh <repo root>}" && pwd -P)"
CARGO_DIR="${CARGO_HOME:-$HOME/.cargo}"

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"
export CARGO_INCREMENTAL=0
SYSROOT="$(cd "$ROOT" && rustc --print sysroot)"
REMAP="--remap-path-prefix=$ROOT=/build/helmsmith --remap-path-prefix=$CARGO_DIR=/build/cargo --remap-path-prefix=$SYSROOT=/build/rust"
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$REMAP"

cd "$ROOT"
echo "--- cargo build (macOS $MACOSX_DEPLOYMENT_TARGET and later)"
cargo build --release --locked -p helmsmith-desktop-app -p helmsmith-runtime
echo "--- plugins"
cargo plugins pack --release --out "$ROOT/target/release/plugins"

if grep -qs flow-designer "$ROOT/web/vite.config.ts"; then
  echo "--- flow-designer library"
  pnpm install --frozen-lockfile --ignore-scripts --filter '@helmsmith/flow-designer...' --filter helmsmith
  pnpm --filter @helmsmith/flow-designer run build:lib
fi

echo "--- web pages"
cd "$ROOT/web"
npm ci --ignore-scripts
npm run test:build
echo "build-macos: done"
