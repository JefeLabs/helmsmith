#!/bin/bash
# Packs Helmsmith.app as a disk image a teammate opens and drags to
# Applications.
#
# Usage: make-dmg.sh <path to Helmsmith.app> <version> <output folder>
#
# Writes <output folder>/Helmsmith-<version>-arm64.dmg (the app and a link to
# /Applications) and <dmg>.sha256 (the hash and the file name, no folder), and
# prints the dmg's path last. When HELMSMITH_SIGN_IDENTITY is set and is not
# `-`, the image is signed with it too.
set -euo pipefail

APP=${1:?usage: make-dmg.sh <app> <version> <output folder>}
VERSION=${2:?usage: make-dmg.sh <app> <version> <output folder>}
OUT=${3:?usage: make-dmg.sh <app> <version> <output folder>}
VERSION_RE='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?$'
[[ "$VERSION" =~ $VERSION_RE ]] || { echo "not a version (X.Y.Z or X.Y.Z-suffix): $VERSION" >&2; exit 1; }
[ -d "$APP" ] || { echo "no such app: $APP" >&2; exit 1; }
SIGN_ID=${HELMSMITH_SIGN_IDENTITY:--}

mkdir -p "$OUT"
NAME="Helmsmith-$VERSION-arm64.dmg"
DMG="$(cd "$OUT" && pwd -P)/$NAME"
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/helmsmith-dmg.XXXXXX")"
ditto "$APP" "$STAGE/Helmsmith.app"
ln -s /Applications "$STAGE/Applications"

# hdiutil fails now and then with "Resource busy" on hosted runners: up to three tries.
for try in 1 2 3; do
  if hdiutil create -volname "Helmsmith $VERSION" -srcfolder "$STAGE" -format UDZO -ov "$DMG"; then
    break
  fi
  [ "$try" -lt 3 ] || { echo "hdiutil create failed three times" >&2; exit 1; }
  echo "hdiutil create failed (try $try of 3); again in 5 s" >&2
  sleep 5
done

if [ "$SIGN_ID" != "-" ]; then
  codesign --sign "$SIGN_ID" --timestamp "$DMG"
fi

(cd "$(dirname "$DMG")" && shasum -a 256 "$NAME" > "$NAME.sha256")
echo "$DMG"
