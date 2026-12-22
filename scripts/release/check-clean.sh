#!/bin/bash
# The hygiene check for anything a release publishes.
#
# Usage: check-clean.sh [--binary] <file or folder>...
#
# Looks in every file (folders are searched, .git skipped) for:
#   home path     /Users/<name> (except /Users/runner and /Users/Shared, a
#                 hosted runner's and macOS's shared folder) or /home/<name>
#                 (except /home/agent, SANDBOX_HOME: the agent user's home
#                 inside the containers and sandboxes Helmsmith makes)
#   email         an email address (except no-reply addresses and the
#                 example.com / example.org placeholders)
#   git identity  the value of `git config user.name` or `user.email`, when set
#
# With --binary each file is read through `strings`, and only home paths are
# looked for: rustc embeds source paths in a binary, so a build that was not
# remapped carries the builder's home.
#
# Prints `<file>:<line>: <kind>` for each hit, never the text it matched, and
# exits 1; prints `clean: N files` and exits 0 when nothing is found.
# It fails closed, with exit 2: a missing path or no path at all, a folder
# that cannot be listed, a file that cannot be read (or grep failing on it),
# a link (never followed: each is listed as not scanned), and no file at all.
# No -e: every failure is handled where it happens, so that grep's "no match" (exit 1) is told
# apart from an error.
set -uo pipefail

binary=0
if [ "${1:-}" = "--binary" ]; then binary=1; shift; fi
if [ "$#" -eq 0 ]; then
  echo "usage: check-clean.sh [--binary] <file or folder>..." >&2
  exit 2
fi
for t in "$@"; do
  [ -e "$t" ] || { echo "check-clean: no such file or folder: $t" >&2; exit 2; }
done

HOME_RE='/Users/[A-Za-z0-9._-]+|/home/[A-Za-z0-9._-]+'
EMAIL_RE='[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}'

# The identity is read in the current folder, so a repository's own setting counts.
ID_NAME="$(git config --get user.name 2>/dev/null || true)"
ID_EMAIL="$(git config --get user.email 2>/dev/null || true)"

# A folder of this run's own files; the files are removed by name and the folder with rmdir.
WORK="$(mktemp -d "${TMPDIR:-/tmp}/check-clean.XXXXXX")" || exit 2
[ -d "$WORK" ] || exit 2
cleanup() {
  rm -f "$WORK/files" "$WORK/links" "$WORK/find.err" "$WORK/matches" "$WORK/hits"
  rmdir "$WORK" 2>/dev/null || true
}
trap cleanup EXIT

# search <file> <grep arguments...>: grep over the file's text (the file, or its strings), into
# $WORK/matches. Returns 0 whether or not anything matched (grep's 1), and 2 when the file could not
# be read or grep itself failed: a failure is never taken for "no match".
search() {
  local f=$1
  shift
  if [ "$binary" -eq 1 ]; then strings -a "$f"; else cat "$f"; fi | grep "$@" > "$WORK/matches"
  local status=("${PIPESTATUS[@]}")
  if [ "${status[0]}" -ne 0 ]; then echo "check-clean: could not read $f" >&2; return 2; fi
  if [ "${status[1]}" -gt 1 ]; then echo "check-clean: grep failed on $f" >&2; return 2; fi
  return 0
}

# hits <file>: writes "<line>\t<kind>" for each hit to $WORK/hits; the matched text never leaves
# this function. Returns 2 on any read or search error.
hits() {
  local f=$1 id
  : > "$WORK/hits"
  search "$f" -naoE "$HOME_RE" || return 2
  # Allowed homes, as whole path parts: /Users/runner (a hosted runner), /Users/Shared, and
  # /home/agent, SANDBOX_HOME, the agent user's home inside the containers and sandboxes Helmsmith
  # makes (the daemon names it). In a binary, strings run together, so there /home/agent followed by
  # "-" or "." is still SANDBOX_HOME.
  awk -F: -v binary="$binary" '{
      line = $1; sub(/^[^:]*:/, "")
      if ($0 == "/Users/runner" || $0 == "/Users/Shared" || $0 == "/home/agent") next
      if (binary == 1 && $0 ~ /^\/home\/agent[-.]/) next
      print line "\thome path"
    }' "$WORK/matches" >> "$WORK/hits" || return 2
  [ "$binary" -eq 1 ] && return 0
  search "$f" -naoE "$EMAIL_RE" || return 2
  awk -F: '{
      line = $1; sub(/^[^:]*:/, ""); m = tolower($0)
      at = index(m, "@"); local_part = substr(m, 1, at - 1); domain = substr(m, at + 1)
      if (local_part == "noreply" || domain == "users.noreply.github.com") next
      if (domain == "example.com" || domain == "example.org") next
      print line "\temail"
    }' "$WORK/matches" >> "$WORK/hits" || return 2
  for id in "$ID_NAME" "$ID_EMAIL"; do
    [ -n "$id" ] || continue
    search "$f" -naF -- "$id" || return 2
    awk -F: '{ print $1 "\tgit identity" }' "$WORK/matches" >> "$WORK/hits" || return 2
  done
  return 0
}

# Every file, and separately every link (a link is never followed, so it is listed as not scanned).
if ! find "$@" -name .git -prune -o -type f -print0 > "$WORK/files" 2> "$WORK/find.err" \
  || ! find "$@" -name .git -prune -o -type l -print0 > "$WORK/links" 2>> "$WORK/find.err"; then
  sed 's/^/check-clean: /' "$WORK/find.err" >&2
  echo "check-clean: could not list every file" >&2
  exit 2
fi

errors=0
while IFS= read -r -d '' l; do
  echo "$l: a link, not scanned"
  errors=$((errors + 1))
done < "$WORK/links"

files=0
found=0
while IFS= read -r -d '' f; do
  files=$((files + 1))
  if ! hits "$f"; then
    errors=$((errors + 1))
    continue
  fi
  while IFS=$'\t' read -r line kind; do
    [ -n "$line" ] || continue
    printf '%s:%s: %s\n' "$f" "$line" "$kind"
    found=$((found + 1))
  done < <(sort -u -t$'\t' -k1,1n -k2,2 "$WORK/hits")
done < "$WORK/files"

if [ "$errors" -gt 0 ]; then
  echo "check-clean: $errors files or links not checked"
  exit 2
fi
if [ "$files" -eq 0 ]; then
  echo "check-clean: no file to check" >&2
  exit 2
fi
if [ "$found" -gt 0 ]; then
  echo "check-clean: $found hits in $files files"
  exit 1
fi
echo "clean: $files files"
