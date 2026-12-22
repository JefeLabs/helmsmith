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
# PATH: an app opened from Finder gets /usr/bin:/bin:/usr/sbin:/sbin, not the
# shell's PATH, so the agents the daemon starts would not find claude, cargo
# or node. The PATH of the shell that runs this script is written into
# Info.plist (LSEnvironment). It is this machine's PATH: rebuild the bundle
# after changing it, and do not copy the bundle to another machine.
#
# Signing is ad hoc (no certificate). macOS ties a permission such as Screen
# Recording to the exact build, so it asks again after every rebuild.
set -euo pipefail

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

VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/Cargo.toml" | head -1)
COMMIT=$(git -C "$ROOT" rev-parse --short HEAD)
MINOS=$(vtool -show-build "$BIN/$APPBIN" | awk '$1 == "minos" {print $2; exit}')
# The shell's PATH with repeats removed, order kept.
BAKED_PATH=$(printf '%s' "$PATH" | awk -v RS=: '$0 != "" && !seen[$0]++ {printf "%s%s", sep, $0; sep=":"}')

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
# A build of any branch but main never opens the real home: the guard is on, and its home is a scratch folder.
if [ "$(git -C "$ROOT" branch --show-current)" != main ]; then
  plutil -insert LSEnvironment.HELMSMITH_NO_REAL_HOME -string 1 "$PLIST"
  plutil -insert LSEnvironment.HELMSMITH_RUNTIME_HOME -string "$OUT/$NAME-scratch-home" "$PLIST"
fi
plutil -lint "$PLIST" >/dev/null

# Inside-out: everything under Contents/MacOS counts as code and must carry
# its own signature before the bundle is sealed (a non-binary file such as
# plugin.toml keeps its signature in extended attributes).
find "$STAGE/Contents/MacOS/plugins" -type f -print0 | while IFS= read -r -d '' f; do
  codesign --force --sign - "$f"
done
codesign --force --sign - --identifier "$BUNDLE_ID.daemon" "$STAGE/Contents/MacOS/$DAEMON"
codesign --force --sign - "$STAGE"
codesign --verify --deep --strict "$STAGE"

case "$APP" in */"$NAME.app") rm -rf "$APP" ;; *) echo "refusing to replace $APP" >&2; exit 1 ;; esac
mv "$STAGE" "$APP"
echo "$APP"
