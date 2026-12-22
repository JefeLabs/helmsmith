#!/bin/bash
# Assembles target/<profile>/Helmsmith.app from binaries cargo has already
# built. Builds nothing itself; run these first:
#   cargo build [--release] -p helmsmith-desktop-app -p helmsmith-runtime
#   (the daemon's package is helmsmith-runtime, its binary helmsmithd;
#   helmsmith-server is only its library, and building that alone leaves an
#   old daemon in target/<profile>)
#   cargo plugins pack [--release]
#
# Usage: bundle-macos.sh <repo root> [release|debug] [output directory]
# The output directory defaults to target/<profile>. Give another one to build a
# second bundle while the app is running from the first (a running bundle is
# never replaced).
#
# Layout, and why:
#   Contents/MacOS/Helmsmith     the app (the helmsmith binary, renamed)
#   Contents/MacOS/helmsmithd    the daemon: the app starts the file named
#                                helmsmithd next to its own executable
#   Contents/MacOS/plugins/      built-in plugins: the daemon reads the real
#                                directory "plugins" next to its executable and
#                                refuses a symbolic link there
#   Contents/Resources/web/      the web engine's pages
#   Contents/Info.plist          name, identifier, version, PATH
#
# Two kinds (HELMSMITH_BUNDLE_KIND):
#   dev   (the default) for this machine. An app opened from Finder gets
#         /usr/bin:/bin:/usr/sbin:/sbin, not the shell's PATH, so the PATH of
#         the shell that runs this script is written into Info.plist
#         (LSEnvironment): rebuild after changing it, and do not copy the
#         bundle to another machine. On any branch but main (a detached HEAD
#         too) the no-real-home guard is set, with a scratch home.
#   dist  for other people's Macs. LSEnvironment holds only PATH=$DIST_PATH,
#         whatever branch or HEAD is checked out, and HELMSMITH_RELEASE_VERSION
#         (required) is stored as HelmsmithReleaseVersion.
#
# Signing (HELMSMITH_SIGN_IDENTITY): `-` (the default) signs ad hoc. macOS
# ties a permission such as Screen Recording to the exact build, so it asks
# again after every rebuild. Any other identity signs with a secure timestamp
# and the hardened runtime, the daemon with helmsmithd.entitlements.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd -P)"
# The PATH a dist bundle bakes. bundle-check.sh --dist checks for exactly this.
DIST_PATH=/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin
VERSION_RE='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?$'
KIND=${HELMSMITH_BUNDLE_KIND:-dev}
SIGN_ID=${HELMSMITH_SIGN_IDENTITY:--}
case "$KIND" in
  dev) ;;
  dist)
    RELEASE_VERSION=${HELMSMITH_RELEASE_VERSION:-}
    [ -n "$RELEASE_VERSION" ] || { echo "a dist bundle needs HELMSMITH_RELEASE_VERSION" >&2; exit 1; }
    [[ "$RELEASE_VERSION" =~ $VERSION_RE ]] || { echo "HELMSMITH_RELEASE_VERSION is not a version (X.Y.Z or X.Y.Z-suffix)" >&2; exit 1; }
    ;;
  *) echo "HELMSMITH_BUNDLE_KIND must be dev or dist" >&2; exit 1 ;;
esac

ROOT=${1:?repo root}
PROFILE=${2:-release}
BIN="$ROOT/target/$PROFILE"
OUT=${3:-$BIN}
mkdir -p "$OUT"

APPBIN=helmsmith
DAEMON=helmsmithd
NAME=Helmsmith
BUNDLE_ID=com.jefelabs.helmsmith
APP="$OUT/$NAME.app"
STAGE="$OUT/$NAME.app.new"
for f in $APPBIN $DAEMON plugins; do
  [ -e "$BIN/$f" ] || { echo "missing $BIN/$f: build and pack first" >&2; exit 1; }
done
if pgrep -f "$APP/Contents/MacOS/" >/dev/null; then
  echo "$APP is running (the app or its daemon): quit it first" >&2
  exit 1
fi

# The version of [workspace.package], not the first `version =` in the file.
VERSION=$(awk '/^\[/ { in_pkg = ($0 == "[workspace.package]") } in_pkg && /^version *=/ { sub(/^version *= *"/, ""); sub(/".*$/, ""); print; exit }' "$ROOT/Cargo.toml")
[ -n "$VERSION" ] || { echo "no version in [workspace.package] of $ROOT/Cargo.toml" >&2; exit 1; }
COMMIT=$(git -C "$ROOT" rev-parse --short HEAD)
MINOS=$(vtool -show-build "$BIN/$APPBIN" | awk '$1 == "minos" {print $2; exit}')
if [ "$KIND" = dist ]; then
  BAKED_PATH=$DIST_PATH
else
  # The shell's PATH, absolute entries only (a relative or empty one would be looked up in whatever
  # folder the app starts in), repeats removed, order kept.
  BAKED_PATH=$(printf '%s' "$PATH" | awk -v RS=: '/^\// && !seen[$0]++ {printf "%s%s", sep, $0; sep=":"}')
fi

rm -rf "$STAGE"
mkdir -p "$STAGE/Contents/MacOS" "$STAGE/Contents/Resources"
cp "$BIN/$APPBIN" "$STAGE/Contents/MacOS/$NAME"
cp "$BIN/$DAEMON" "$STAGE/Contents/MacOS/$DAEMON"
cp -R "$BIN/plugins" "$STAGE/Contents/MacOS/plugins"
# The web engine's pages: the app reads Contents/Resources/web first.
# A checkout with the web host must have built them: `npm ci --ignore-scripts && npm run build` in web/.
if [ -d "$ROOT/crates/clients/desktop/web-host" ]; then
  [ -f "$ROOT/web/dist/index.html" ] && [ -f "$ROOT/web/dist/document.html" ] || { echo "web/dist is not built: run npm run build in web/ first" >&2; exit 1; }
  cp -R "$ROOT/web/dist" "$STAGE/Contents/Resources/web"
fi
# The daemon loads a built-in plugin only when nothing on its path is writable
# by group or others.
chmod -R go-w "$STAGE"

PLIST="$STAGE/Contents/Info.plist"
cat > "$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>$MINOS</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>${NAME}BuildCommit</key><string>$COMMIT</string>
  <key>${NAME}BuildProfile</key><string>$PROFILE</string>
</dict>
</plist>
EOF
# plutil escapes the value, whatever characters a PATH entry holds.
plutil -insert LSEnvironment -dictionary "$PLIST"
plutil -insert LSEnvironment.PATH -string "$BAKED_PATH" "$PLIST"
if [ "$KIND" = dist ]; then
  plutil -insert HelmsmithReleaseVersion -string "$RELEASE_VERSION" "$PLIST"
# A dev build of any branch but main never opens the real home: the guard is on, and its home is a scratch folder.
elif [ "$(git -C "$ROOT" branch --show-current)" != main ]; then
  plutil -insert LSEnvironment.HELMSMITH_NO_REAL_HOME -string 1 "$PLIST"
  plutil -insert LSEnvironment.HELMSMITH_RUNTIME_HOME -string "$OUT/$NAME-scratch-home" "$PLIST"
fi
plutil -lint "$PLIST" >/dev/null

# Inside-out: everything under Contents/MacOS counts as code and must carry
# its own signature before the bundle is sealed (a non-binary file such as
# plugin.toml keeps its signature in extended attributes).
SIGN=(--force --sign "$SIGN_ID")
DAEMON_EXTRA=()
if [ "$SIGN_ID" != "-" ]; then
  SIGN+=(--timestamp --options runtime)
  DAEMON_EXTRA=(--entitlements "$HERE/helmsmithd.entitlements")
fi
find "$STAGE/Contents/MacOS/plugins" -type f -print0 | while IFS= read -r -d '' f; do
  codesign "${SIGN[@]}" "$f"
done
codesign "${SIGN[@]}" ${DAEMON_EXTRA[@]+"${DAEMON_EXTRA[@]}"} --identifier "$BUNDLE_ID.daemon" "$STAGE/Contents/MacOS/$DAEMON"
codesign "${SIGN[@]}" "$STAGE"
codesign --verify --deep --strict "$STAGE"

case "$APP" in */"$NAME.app") rm -rf "$APP" ;; *) echo "refusing to replace $APP" >&2; exit 1 ;; esac
mv "$STAGE" "$APP"
echo "$APP"
