#!/bin/bash
# Checks a built Helmsmith.app without opening its window, and fails when any
# check fails.
#
# Usage: bundle-check.sh <path to Helmsmith.app> <scratch folder> [--dist]
#
# The scratch folder must be new or empty; it is made if missing and nothing
# in it is ever deleted. It gets the daemon's home, its log, and stand-ins
# for `gh` and `work` (see below).
#
# Every bundle:
#   Info.plist lints, names com.jefelabs.helmsmith and the executable
#   Helmsmith, which is there and executable; the signature verifies; the web
#   pages are there. The bundled daemon starts on a scratch home under
#   `env -i`, with the guard variables set, so it looks up no agent program,
#   no mise, no container engine and no sandbox tool of this computer. Its
#   /v1/health answers with the bundle's version, /v1/plugins lists every
#   bundled plugin (beside those built into the daemon) and none has failed, and after it is stopped nothing
#   is left running from the scratch folder.
#   The stand-ins come first on the daemon's PATH, so no real `gh` or `work`
#   is ever run: `gh --version` prints a version, anything else fails, and
#   every call is appended to <scratch>/gh-runs (or work-runs).
#
# --dist adds:
#   LSEnvironment is exactly PATH=<the fixed dist PATH>; HelmsmithReleaseVersion
#   is set; check-clean.sh passes on a text copy of Info.plist; and
#   check-clean.sh --binary passes on every file under Contents/MacOS (the
#   app, the daemon, every plugin file): no home path of whoever built it.
#
# The last line is `bundle-check: ok` or `bundle-check: N failed`.
set -u

HERE="$(cd "$(dirname "$0")" && pwd -P)"
DIST_PATH=/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin
APP=${1:?usage: bundle-check.sh <app> <scratch folder> [--dist]}
SCRATCH=${2:?usage: bundle-check.sh <app> <scratch folder> [--dist]}
DIST=0
case "${3:-}" in
  --dist) DIST=1 ;;
  "") ;;
  *) echo "usage: bundle-check.sh <app> <scratch folder> [--dist]" >&2; exit 2 ;;
esac
[ -d "$APP" ] || { echo "no such bundle: $APP" >&2; exit 2; }
mkdir -p "$SCRATCH"
if [ -n "$(ls -A "$SCRATCH")" ]; then
  echo "the scratch folder is not empty: $SCRATCH" >&2
  exit 2
fi
SCRATCH="$(cd "$SCRATCH" && pwd -P)"

FAILED=0
fail() { FAILED=$((FAILED + 1)); echo "FAIL $*"; }
ok() { echo "ok   $*"; }
# check <said when it holds> <said otherwise> <test command...>
check() { local yes=$1 no=$2; shift 2; if "$@"; then ok "$yes"; else fail "$no"; fi; }
is_exe() { [ -f "$1" ] && [ -x "$1" ]; }
PLIST="$APP/Contents/Info.plist"
key() { plutil -extract "$1" raw "$PLIST" 2>/dev/null; }

echo "--- plist"
if plutil -lint "$PLIST" >/dev/null; then ok "Info.plist lints"; else fail "Info.plist does not lint"; fi
check "CFBundleIdentifier" "CFBundleIdentifier is not com.jefelabs.helmsmith" [ "$(key CFBundleIdentifier)" = com.jefelabs.helmsmith ]
EXE="$(key CFBundleExecutable)"
check "CFBundleExecutable" "CFBundleExecutable is not Helmsmith" [ "$EXE" = Helmsmith ]
check "Contents/MacOS/Helmsmith is executable" "Contents/MacOS/Helmsmith is missing or not executable" is_exe "$APP/Contents/MacOS/Helmsmith"
VERSION="$(key CFBundleShortVersionString)"
for k in CFBundleShortVersionString LSMinimumSystemVersion HelmsmithBuildCommit HelmsmithBuildProfile; do
  echo "     $k = $(key "$k")"
done

echo "--- signature"
if codesign --verify --deep --strict "$APP"; then ok "codesign --verify --deep --strict"; else fail "the signature does not verify"; fi
codesign -dv "$APP" 2>&1 | grep -E '^(Identifier|Format|Signature|TeamIdentifier)' | sed 's/^/     /'

echo "--- web pages"
for f in index.html document.html; do
  check "web/$f" "Contents/Resources/web/$f is missing" [ -f "$APP/Contents/Resources/web/$f" ]
done

if [ "$DIST" -eq 1 ]; then
  echo "--- dist"
  ENV_KEYS="$(plutil -extract LSEnvironment json -o - "$PLIST" 2>/dev/null | /usr/bin/python3 -c 'import json, sys; print(" ".join(sorted(json.load(sys.stdin))))' 2>/dev/null)"
  check "LSEnvironment holds PATH only" "LSEnvironment holds more or other than PATH: $ENV_KEYS" [ "$ENV_KEYS" = PATH ]
  check "LSEnvironment.PATH is the dist PATH" "LSEnvironment.PATH is not the dist PATH" [ "$(key LSEnvironment.PATH)" = "$DIST_PATH" ]
  check "HelmsmithReleaseVersion = $(key HelmsmithReleaseVersion)" "HelmsmithReleaseVersion is missing" [ -n "$(key HelmsmithReleaseVersion)" ]
  plutil -convert xml1 -o "$SCRATCH/Info.plist.txt" "$PLIST"
  if bash "$HERE/check-clean.sh" "$SCRATCH/Info.plist.txt" | sed "s|$SCRATCH|<scratch>|; s/^/     /"; [ "${PIPESTATUS[0]}" -eq 0 ]; then
    ok "Info.plist is clean"
  else
    fail "Info.plist holds a home path, an email address or the git identity"
  fi
  if bash "$HERE/check-clean.sh" --binary "$APP/Contents/MacOS" | sed "s|$APP/||; s/^/     /"; [ "${PIPESTATUS[0]}" -eq 0 ]; then
    ok "no home path in any file under Contents/MacOS"
  else
    fail "a file under Contents/MacOS holds a home path"
  fi
fi

echo "--- bundled daemon on a scratch home"
mkdir -p "$SCRATCH/bin" "$SCRATCH/user-home"
# gh: --version prints a version; anything else fails. Every call is recorded.
cat > "$SCRATCH/bin/gh" <<EOF
#!/bin/sh
echo "\$*" >> "$SCRATCH/gh-runs"
if [ "\$1" = "--version" ]; then echo "gh version 2.99.0 (stand-in)"; exit 0; fi
exit 1
EOF
# work (workbrokr): always fails, so the daemon never runs a real one.
cat > "$SCRATCH/bin/work" <<EOF
#!/bin/sh
echo "\$*" >> "$SCRATCH/work-runs"
exit 1
EOF
chmod 0755 "$SCRATCH/bin/gh" "$SCRATCH/bin/work"
DAEMON_HOME="$SCRATCH/user-home/.helmsmith/runtime"
EXPECTED_IDS="$(find "$APP/Contents/MacOS/plugins" -name plugin.toml -exec awk '/^\[/ { exit } /^id *= *"/ { sub(/^id *= *"/, ""); sub(/".*$/, ""); print; exit }' {} \; | sort | tr '\n' ' ' | sed 's/ $//')"
echo "     bundled plugins: $EXPECTED_IDS"
env -i HOME="$SCRATCH/user-home" PATH="$SCRATCH/bin:/usr/bin:/bin" TMPDIR="${TMPDIR:-/tmp}" \
  HELMSMITH_NO_PROGRAM_LOOKUP=1 HELMSMITH_NO_MISE_INSTALL=1 HELMSMITH_NO_ENGINE_LOOKUP=1 HELMSMITH_NO_SANDBOX_LOOKUP=1 \
  "$APP/Contents/MacOS/helmsmithd" --home "$DAEMON_HOME" > "$SCRATCH/daemon.log" 2>&1 &
PID=$!
for _ in $(seq 1 240); do
  [ -s "$DAEMON_HOME/run/daemon.json" ] && break
  kill -0 "$PID" 2>/dev/null || break
  perl -e 'select(undef, undef, undef, 0.25)'
done
# Reads the daemon's answers; prints "ok ..." or "FAIL ..." lines, one per check.
/usr/bin/python3 - "$DAEMON_HOME" "$VERSION" "$EXPECTED_IDS" <<'PY' | tee "$SCRATCH/api-checks"
import json, sys, time, urllib.request
home, version, expected = sys.argv[1], sys.argv[2], sorted(sys.argv[3].split())
try:
    d = json.load(open(home + "/run/daemon.json"))
except Exception as e:
    print("FAIL the daemon wrote no run/daemon.json:", type(e).__name__); sys.exit(0)
def get(p):
    r = urllib.request.Request(f"http://127.0.0.1:{d['port']}{p}", headers={"Authorization": "Bearer " + d["token"]})
    with urllib.request.urlopen(r, timeout=10) as x:
        return x.status, json.loads(x.read())
try:
    s, b = get("/v1/health")
    print(("ok   " if s == 200 else "FAIL") + f" /v1/health answers {s}")
    print(("ok   " if b.get("version") == version else "FAIL") + f" /v1/health version {b.get('version')} (bundle {version})")
except Exception as e:
    print("FAIL /v1/health:", type(e).__name__, e); sys.exit(0)
# The plugins are found and loaded at start; wait a bounded time for the list to settle.
items, ids = [], []
for _ in range(60):
    try:
        s, items = get("/v1/plugins")
    except Exception as e:
        print("FAIL /v1/plugins:", type(e).__name__, e); sys.exit(0)
    ids = sorted(p.get("id") for p in items)
    if set(expected) <= set(ids):
        break
    time.sleep(0.5)
missing = [i for i in expected if i not in ids]
print(("FAIL" if missing else "ok   ") + f" /v1/plugins lists every bundled plugin" + (f"; missing: {' '.join(missing)}" if missing else ""))
others = [i for i in ids if i not in expected]
if others:
    print("     built into the daemon: " + " ".join(others))
for p in items:
    kind = (p.get("state") or {}).get("kind")
    bad = kind in ("failed", "load_failed")
    msg = (p.get("state") or {}).get("message", "") if bad else ""
    print(("FAIL" if bad else "ok   ") + f" plugin {p.get('id')}: {kind} {msg}".rstrip())
PY
while IFS= read -r line; do
  case "$line" in FAIL*) FAILED=$((FAILED + 1)) ;; esac
done < "$SCRATCH/api-checks"
grep -q . "$SCRATCH/api-checks" || fail "the daemon's answers were not read"
kill "$PID" 2>/dev/null
wait "$PID" 2>/dev/null
left=1
for _ in $(seq 1 40); do
  # The daemon and anything it started run from <scratch>/user-home or <scratch>/bin; this shell's own
  # command line names only <scratch>, so it never matches itself.
  pgrep -f "$SCRATCH/(user-home|bin)/" >/dev/null || { left=0; break; }
  perl -e 'select(undef, undef, undef, 0.25)'
done
check "nothing left running from the scratch folder" "a process is still running from the scratch folder" [ "$left" -eq 0 ]
echo "     gh runs: $( [ -f "$SCRATCH/gh-runs" ] && wc -l < "$SCRATCH/gh-runs" | tr -d ' ' || echo 0), work runs: $( [ -f "$SCRATCH/work-runs" ] && wc -l < "$SCRATCH/work-runs" | tr -d ' ' || echo 0)"
echo "--- daemon log (warnings and errors)"
sed -E 's/\x1b\[[0-9;]*m//g' "$SCRATCH/daemon.log" | grep -E 'plugins found|rejected|WARN|ERROR|listening' | sed -E 's/^[^ ]+ +//' | sed "s|$SCRATCH|<scratch>|g" | cut -c1-200

if [ "$FAILED" -eq 0 ]; then
  echo "bundle-check: ok"
else
  echo "bundle-check: $FAILED failed"
  exit 1
fi
