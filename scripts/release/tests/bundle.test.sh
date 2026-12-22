#!/bin/bash
# Tests for bundle-macos.sh and bundle-check.sh (and make-dmg.sh).
#
# Usage: bash scripts/release/tests/bundle.test.sh <repo root>
# Needs what build-macos.sh builds in <root>: target/release/{helmsmith,
# helmsmithd,plugins} and web/dist. Run it with a clean environment, for
# example `env -i HOME="$HOME" TMPDIR="$TMPDIR" PATH=/usr/bin:/bin`.
#
# The bundle is made from a clone at a detached HEAD, as a CI checkout of a
# submodule is. The bundled daemon is started only by bundle-check.sh: under
# `env -i`, on a scratch home, with the guard variables and a stand-in `gh`
# first on its PATH. Scratch folders are made with mktemp and left in place.
set -u
HERE="$(cd "$(dirname "$0")" && pwd -P)"
R="$HERE/.."
ROOT="$(cd "${1:?usage: bundle.test.sh <repo root>}" && pwd -P)"
S="$(mktemp -d "${TMPDIR:-/tmp}/bundle-test.XXXXXX")"
S="$(cd "$S" && pwd -P)"

failed=0
passed=0
ok() { passed=$((passed + 1)); echo "ok   $1"; }
bad() { failed=$((failed + 1)); echo "FAIL $1"; }

for f in target/release/helmsmith target/release/helmsmithd target/release/plugins web/dist/index.html; do
  [ -e "$ROOT/$f" ] || { echo "missing $ROOT/$f: run build-macos.sh first" >&2; exit 2; }
done

# A clone at a detached HEAD, with the built files copied in (no links).
CLONE="$S/clone"
SHA="$(git -C "$ROOT" rev-parse HEAD)"
git clone -q --shared --no-checkout "$ROOT" "$CLONE"
git -C "$CLONE" checkout -q --detach "$SHA"
mkdir -p "$CLONE/target/release" "$CLONE/web"
cp "$ROOT/target/release/helmsmith" "$ROOT/target/release/helmsmithd" "$CLONE/target/release/"
cp -R "$ROOT/target/release/plugins" "$CLONE/target/release/plugins"
cp -R "$ROOT/web/dist" "$CLONE/web/dist"
if [ -z "$(git -C "$CLONE" branch --show-current)" ]; then ok "the clone is at a detached HEAD"; else bad "the clone is on a branch"; fi

echo "--- a dist bundle without a release version"
HELMSMITH_BUNDLE_KIND=dist bash "$R/bundle-macos.sh" "$CLONE" release "$S/no-version" > "$S/no-version.out" 2>&1
code=$?
if [ "$code" -eq 1 ]; then ok "dist without HELMSMITH_RELEASE_VERSION exits 1"; else bad "dist without HELMSMITH_RELEASE_VERSION exits $code"; fi
HELMSMITH_BUNDLE_KIND=dist HELMSMITH_RELEASE_VERSION='0.1.0/../x' bash "$R/bundle-macos.sh" "$CLONE" release "$S/bad-version" > "$S/bad-version.out" 2>&1
code=$?
if [ "$code" -eq 1 ]; then ok "dist with a version that is not one exits 1"; else bad "dist with 0.1.0/../x exits $code"; fi

echo "--- a dist bundle from the detached clone"
HELMSMITH_BUNDLE_KIND=dist HELMSMITH_RELEASE_VERSION=0.1.0-test.1 bash "$R/bundle-macos.sh" "$CLONE" release "$S/dist" > "$S/dist.out" 2>&1
code=$?
if [ "$code" -eq 0 ] && [ "$(tail -n 1 "$S/dist.out")" = "$S/dist/Helmsmith.app" ]; then
  ok "bundle-macos.sh dist exits 0 and prints the app last"
else
  bad "bundle-macos.sh dist exits $code"; sed 's/^/     /' "$S/dist.out"
fi
APP="$S/dist/Helmsmith.app"
if [ "$(plutil -extract HelmsmithReleaseVersion raw "$APP/Contents/Info.plist" 2>/dev/null)" = 0.1.0-test.1 ]; then
  ok "HelmsmithReleaseVersion is the release version"
else
  bad "HelmsmithReleaseVersion is not 0.1.0-test.1"
fi
if plutil -extract LSEnvironment.HELMSMITH_NO_REAL_HOME raw "$APP/Contents/Info.plist" >/dev/null 2>&1; then
  bad "a dist bundle from a detached HEAD carries the no-real-home guard"
else
  ok "a dist bundle from a detached HEAD carries no guard"
fi

echo "--- bundle-check --dist"
CHECK="$S/check"
bash "$R/bundle-check.sh" "$APP" "$CHECK" --dist > "$S/check.out" 2>&1
code=$?
sed 's/^/     /' "$S/check.out"
if [ "$code" -eq 0 ] && [ "$(tail -n 1 "$S/check.out")" = "bundle-check: ok" ]; then
  ok "bundle-check --dist exits 0 with bundle-check: ok"
else
  bad "bundle-check --dist exits $code"
fi

# The stand-in, not a real gh in a fallback folder, is the one the daemon found.
# The daemon at this commit runs no gh at start (the github plugin needs its settings first), so no
# gh-runs file is said as a NOTE, not hidden; any run there was must be the stand-in's --version.
if [ ! -s "$CHECK/gh-runs" ]; then
  ok "the daemon ran no gh at start"
  echo "NOTE the stand-in gh was never run: the daemon runs no gh at start, so this run does not prove the lookup order"
elif grep -qvx -- '--version' "$CHECK/gh-runs"; then
  bad "the daemon ran the stand-in gh with more than --version: $(sort -u "$CHECK/gh-runs" | tr '\n' ';')"
else
  ok "the stand-in gh was run $(grep -c . "$CHECK/gh-runs") times, every time with --version"
fi

echo "--- make-dmg"
bash "$R/make-dmg.sh" "$APP" '0.1.0/../x' "$S/dmg-bad" > "$S/dmg-bad.out" 2>&1
code=$?
if [ "$code" -eq 1 ]; then ok "make-dmg refuses 0.1.0/../x"; else bad "make-dmg with 0.1.0/../x exits $code"; fi
bash "$R/make-dmg.sh" "$APP" 0.1.0-test.1 "$S/dmg" > "$S/dmg.out" 2>&1
code=$?
DMG="$S/dmg/Helmsmith-0.1.0-test.1-arm64.dmg"
if [ "$code" -eq 0 ] && [ "$(tail -n 1 "$S/dmg.out")" = "$DMG" ] && [ -f "$DMG" ]; then
  ok "make-dmg exits 0 and prints the dmg last"
else
  bad "make-dmg exits $code"; sed 's/^/     /' "$S/dmg.out"
fi
if [ -f "$DMG.sha256" ] && [ "$(awk '{print $2}' "$DMG.sha256")" = "Helmsmith-0.1.0-test.1-arm64.dmg" ] && (cd "$S/dmg" && shasum -a 256 -c "Helmsmith-0.1.0-test.1-arm64.dmg.sha256" >/dev/null); then
  ok "the .sha256 names the file only and matches"
else
  bad "the .sha256 is missing, names a folder, or does not match"
fi
MNT="$S/mnt"
mkdir -p "$MNT"
if hdiutil attach -nobrowse -readonly -mountpoint "$MNT" "$DMG" > "$S/attach.out" 2>&1; then
  if [ -d "$MNT/Helmsmith.app" ]; then ok "the image holds Helmsmith.app"; else bad "the image has no Helmsmith.app"; fi
  if [ -L "$MNT/Applications" ] && [ "$(readlink "$MNT/Applications")" = /Applications ]; then
    ok "Applications is a link to /Applications"
  else
    bad "Applications is not a link to /Applications"
  fi
  if codesign --verify --deep --strict "$MNT/Helmsmith.app"; then ok "the app in the image verifies"; else bad "the app in the image does not verify"; fi
  hdiutil detach "$MNT" > "$S/detach.out" 2>&1 || hdiutil detach -force "$MNT" >> "$S/detach.out" 2>&1 || bad "the image would not detach"
else
  bad "hdiutil attach failed"; sed 's/^/     /' "$S/attach.out"
fi

echo "--- bundle-check fails a dev bundle under --dist"
# A relative or empty PATH entry would make the app look programs up in whatever folder it starts in.
PATH="relative/bin:.::/usr/bin:/bin" /bin/bash "$R/bundle-macos.sh" "$CLONE" release "$S/dev" > "$S/dev.out" 2>&1
code=$?
DEV_PATH="$(plutil -extract LSEnvironment.PATH raw "$S/dev/Helmsmith.app/Contents/Info.plist" 2>/dev/null)"
if [ "$DEV_PATH" = "/usr/bin:/bin" ]; then
  ok "a dev bundle bakes only the shell's absolute PATH entries"
else
  bad "a dev bundle baked PATH entries that are not absolute"
fi
HELMSMITH_BUNDLE_KIND=release bash "$R/bundle-macos.sh" "$CLONE" release "$S/unknown-kind" > "$S/unknown-kind.out" 2>&1
code_kind=$?
if [ "$code_kind" -eq 1 ]; then ok "an unknown HELMSMITH_BUNDLE_KIND is refused"; else bad "HELMSMITH_BUNDLE_KIND=release exits $code_kind"; fi
if [ "$code" -eq 0 ] && [ "$(plutil -extract LSEnvironment.HELMSMITH_NO_REAL_HOME raw "$S/dev/Helmsmith.app/Contents/Info.plist" 2>/dev/null)" = 1 ]; then
  ok "a dev bundle from a detached HEAD still carries the guard"
else
  bad "a dev bundle from a detached HEAD: exit $code, or no guard"
fi
bash "$R/bundle-check.sh" "$S/dev/Helmsmith.app" "$S/check-dev" --dist > "$S/check-dev.out" 2>&1
code=$?
if [ "$code" -ne 0 ] && grep -q '^FAIL LSEnvironment holds more' "$S/check-dev.out" && tail -n 1 "$S/check-dev.out" | grep -q '^bundle-check: [0-9]* failed$'; then
  ok "bundle-check --dist fails a dev bundle and says why"
else
  bad "bundle-check --dist on a dev bundle exits $code"; sed 's/^/     /' "$S/check-dev.out"
fi

echo "bundle tests: $passed passed, $failed failed (scratch: $S)"
[ "$failed" -eq 0 ]
