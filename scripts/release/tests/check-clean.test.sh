#!/bin/bash
# Tests for check-clean.sh. Usage: bash scripts/release/tests/check-clean.test.sh
#
# Every fixture string is put together from pieces at run time, so this file
# passes the check itself. Scratch folders are made with mktemp and left in
# place.
set -u
HERE="$(cd "$(dirname "$0")" && pwd -P)"
CHECK="$HERE/../check-clean.sh"
S="$(mktemp -d "${TMPDIR:-/tmp}/check-clean-test.XXXXXX")"

failed=0
passed=0
ok() { passed=$((passed + 1)); echo "ok   $1"; }
bad() { failed=$((failed + 1)); echo "FAIL $1"; }

# run <name> <args...>: runs the check, keeps its output in $OUT and its exit in $CODE.
run() {
  local name=$1; shift
  OUT="$(bash "$CHECK" "$@" 2>&1)"
  CODE=$?
  printf '%s\n' "$OUT" > "$S/$name.out"
}

# expect <label> <code> [text the output must contain]
expect() {
  local label=$1 code=$2 text=${3:-}
  if [ "$CODE" != "$code" ]; then bad "$label: exit $CODE, expected $code"; return; fi
  if [ -n "$text" ] && ! grep -qF -- "$text" <<<"$OUT"; then bad "$label: output lacks \"$text\""; return; fi
  ok "$label"
}

# never_shows <label> <text>: the output does not contain the matched text.
never_shows() {
  if grep -qF -- "$2" <<<"$OUT"; then bad "$1: the output shows the matched text"; else ok "$1"; fi
}

fixture() { # fixture <name> <content>: a one-file folder
  mkdir -p "$S/$1"
  printf 'first line\n%s\nlast line\n' "$2" > "$S/$1/file.txt"
}

U="/Us""ers"
HOME_HIT="$U/some""one/x"
fixture users "$HOME_HIT"
run users "$S/users"
expect "a /Users/<name> path is a home path" 1 "home path"
expect "the hit names the file and line" 1 "file.txt:2: home path"
never_shows "a home path is never printed" "some""one"

LINUX_HIT="/ho""me/some""one/x"
fixture linux "$LINUX_HIT"
run linux "$S/linux"
expect "a /home/<name> path is a home path" 1 "home path"
never_shows "a /home path is never printed" "some""one"

fixture runner "$U/run""ner/work/x"
run runner "$S/runner"
expect "the runner's home is allowed" 0 "clean: 1 files"

fixture shared "$U/Sha""red/x"
run shared "$S/shared"
expect "/Users/Shared is allowed" 0

fixture agent "/ho""me/agent/repos/x"
run agent "$S/agent"
expect "/home/agent, the containers' agent home, is allowed" 0

mkdir -p "$S/joined"
printf 'abc\0%s\0def' "/ho""me/agent--x/ho""me/agent.Unavailable" > "$S/joined/blob"
run joined --binary "$S/joined/blob"
expect "an allowed home run together with the next string is allowed" 0

fixture runner2 "$U/run""ner2/x"
run runner2 "$S/runner2"
expect "a name that only begins with runner is a home path" 1 "home path"

MAIL="some""one@mail"".test"
fixture email "$MAIL"
run email "$S/email"
expect "an email address is found" 1 "email"
never_shows "an email address is never printed" "$MAIL"

fixture noreply "nore""ply@git""hub.com 123+someone@""users.nore""ply.github.com"
run noreply "$S/noreply"
expect "no-reply addresses are allowed" 0

fixture example "a@exam""ple.com b@exam""ple.org"
run example "$S/example"
expect "placeholder addresses are allowed" 0

fixture neutral "com.jefelabs.helmsmith \$HOME ~/.helmsmith/runtime"
run neutral "$S/neutral"
expect "the bundle id, \$HOME and ~/.helmsmith/runtime are clean" 0 "clean: 1 files"

mkdir -p "$S/bin"
cp /bin/ls "$S/bin/ls"
run binary --binary "$S/bin/ls"
expect "--binary on a copy of /bin/ls is clean" 0 "clean: 1 files"

mkdir -p "$S/binhit"
printf 'abc\0%s\0def' "$HOME_HIT" > "$S/binhit/blob"
run binhit --binary "$S/binhit/blob"
expect "--binary finds a home path in a binary" 1 "home path"
never_shows "--binary never prints the home path" "some""one"

NAME="$(git config --get user.name 2>/dev/null || true)"
if [ -z "$NAME" ]; then
  echo "skip a file holding git's user.name: user.name is not set here"
else
  fixture identity "built by $NAME today"
  run identity "$S/identity"
  expect "a file holding git's user.name is a git identity hit" 1 "git identity"
  never_shows "git's user.name is never printed" "$NAME"
fi

fixture many "$HOME_HIT"
printf '%s\n' "$MAIL" > "$S/many/second.txt"
run many "$S/many"
expect "every hit is listed" 1 "second.txt:1: email"

# /home/agent is SANDBOX_HOME: allowed as a whole path part only, and with a joined "-" or "." only in --binary.
fixture agents "/ho""me/agents/x"
run agents "$S/agents"
expect "the agents folder under /home is a home path" 1 "home path"

fixture agentdash "/ho""me/agent-x/y"
run agentdash "$S/agentdash"
expect "agent-x under /home, in a text file, is a home path" 1 "home path"

fixture runnerdash "$U/run""ner-x/y"
run runnerdash "$S/runnerdash"
expect "runner-x under /Users, in a text file, is a home path" 1 "home path"

mkdir -p "$S/binagents"
printf 'abc\0%s\0def' "/ho""me/agents" > "$S/binagents/blob"
run binagents --binary "$S/binagents/blob"
expect "--binary still finds the agents folder under /home" 1 "home path"

# Failing closed: anything not read, or nothing read, is an error (exit 2), never "clean".
mkdir -p "$S/unreadable"
printf 'x\n' > "$S/unreadable/file.txt"
chmod 000 "$S/unreadable/file.txt"
run unreadable "$S/unreadable"
expect "a file that cannot be read is an error" 2 "could not read"
run unreadable-bin --binary "$S/unreadable"
expect "--binary: a file that cannot be read is an error" 2 "could not read"

mkdir -p "$S/shut/inner"
printf 'x\n' > "$S/shut/ok.txt"
printf 'x\n' > "$S/shut/inner/hidden.txt"
chmod 000 "$S/shut/inner"
run shut "$S/shut"
expect "a folder that cannot be listed is an error" 2 "could not list"

mkdir -p "$S/linked"
printf 'x\n' > "$S/linked/real.txt"
ln -s real.txt "$S/linked/link.txt"
run linked "$S/linked"
expect "a link inside a folder is listed and is an error" 2 "link.txt: a link, not scanned"
run direct-link "$S/linked/link.txt"
expect "a link given directly is an error" 2 "a link, not scanned"

mkdir -p "$S/empty"
run empty "$S/empty"
expect "nothing to scan is an error" 2 "no file"

mkdir -p "$S/fakebin"
printf '#!/bin/sh\necho "grep: stand-in failure" >&2\nexit 2\n' > "$S/fakebin/grep"
chmod 755 "$S/fakebin/grep"
fixture grepfail "nothing to find"
OUT="$(PATH="$S/fakebin:$PATH" bash "$CHECK" "$S/grepfail" 2>&1)"; CODE=$?
expect "a grep that fails (exit 2) is an error, not a miss" 2 "grep failed"

run missing "$S/no-such-file"
expect "a missing path is an error" 2

run none
expect "no path is an error" 2

echo "check-clean tests: $passed passed, $failed failed"
[ "$failed" -eq 0 ]
