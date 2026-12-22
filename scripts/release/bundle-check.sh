#!/bin/bash
# Checks a built Helmsmith.app without opening its window: the plist, the
# signature, and that the bundled daemon starts on a scratch home and loads
# the bundled plugins.
#
# Usage: bundle-check.sh <path to Helmsmith.app> <scratch folder>
# The scratch folder is made if missing; the daemon's home is a new folder
# inside it, so nothing there is ever deleted.
set -u
APP=$1; SCRATCH=$2
mkdir -p "$SCRATCH"
HOMEDIR="$(mktemp -d "$SCRATCH/home.XXXXXX")"
echo "--- layout"; (cd "$APP" && find . -type f | sort | sed 's|^\./||' | while read -r f; do printf '%10s  %s\n' "$(stat -f %z "$f")" "$f"; done)
echo "--- plist"; plutil -lint "$APP/Contents/Info.plist" | sed "s|$APP/||"
for k in CFBundleExecutable CFBundleIdentifier CFBundleShortVersionString LSMinimumSystemVersion HelmsmithBuildCommit HelmsmithBuildProfile; do printf '%s = %s\n' "$k" "$(plutil -extract "$k" raw "$APP/Contents/Info.plist")"; done
P=$(plutil -extract LSEnvironment.PATH raw "$APP/Contents/Info.plist"); echo "PATH entries: $(printf '%s' "$P" | tr ':' '\n' | wc -l | tr -d ' ')"
for t in claude gh git cargo node; do printf '  %s -> %s\n' "$t" "$(PATH="$P" /usr/bin/which "$t" 2>/dev/null | sed "s|$HOME|~|" || true)"; done
test -x "$APP/Contents/MacOS/$(plutil -extract CFBundleExecutable raw "$APP/Contents/Info.plist")" && echo "main executable present and executable"
echo "--- web pages"; if [ -d "$APP/Contents/Resources/web" ]; then for f in index.html document.html; do [ -f "$APP/Contents/Resources/web/$f" ] && echo "web/$f present" || echo "MISSING web/$f"; done; echo "web files: $(find "$APP/Contents/Resources/web" -type f | wc -l | tr -d ' ')"; else echo "(no web pages in this bundle)"; fi
echo "--- signature"; codesign --verify --deep --strict "$APP" && echo "verify: ok"
codesign -dv "$APP" 2>&1 | grep -E '^(Identifier|Format|Signature|CodeDirectory|TeamIdentifier|Info.plist)' | sed -E 's/CodeDirectory v=[0-9]+ size=[0-9]+ //'
echo "--- bundled daemon on a scratch home"
# The guard keeps the daemon from looking up this computer's agent programs: without it, its start check runs the
# real claude and agy (agy's usage read reaches the stored login). The plugins still load, which is what this checks.
D="$APP/Contents/MacOS/helmsmithd"
HELMSMITH_NO_PROGRAM_LOOKUP=1 "$D" --home "$HOMEDIR" > "$HOMEDIR.log" 2>&1 &
PID=$!
for _ in $(seq 1 40); do [ -s "$HOMEDIR/run/daemon.json" ] && break; perl -e 'select(undef,undef,undef,0.25)'; done
python3 - "$HOMEDIR" <<'PY'
import json, sys, urllib.request
d = json.load(open(sys.argv[1] + "/run/daemon.json"))
def get(p):
    r = urllib.request.Request(f"http://127.0.0.1:{d['port']}{p}", headers={"Authorization": "Bearer " + d["token"]})
    with urllib.request.urlopen(r, timeout=5) as x: return x.status, json.loads(x.read())
s, b = get("/v1/health"); print("health", s, b.get("version"))
s, b = get("/v1/plugins"); items = b if isinstance(b, list) else b.get("plugins", [])
print("plugins", s, [(p.get("id"), (p.get("state") or {}).get("kind")) for p in items])
PY
kill "$PID"; wait "$PID"
sed -E 's/\x1b\[[0-9;]*m//g' "$HOMEDIR.log" | grep -E 'plugins found|rejected|WARN|ERROR|listening' | sed -E 's/^[^ ]+ +//' | sed "s|$HOMEDIR|<scratch home>|" | cut -c1-200
pgrep -f "$HOMEDIR" >/dev/null && echo "STILL RUNNING" || echo "test daemon stopped"
