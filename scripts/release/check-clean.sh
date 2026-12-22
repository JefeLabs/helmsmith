#!/bin/bash
# The hygiene check for anything a release publishes.
#
# Usage: check-clean.sh [--binary] <file or folder>...
#
# Looks in every file (folders are searched, .git skipped) for:
#   home path     /Users/<name> (except /Users/runner and /Users/Shared, a
#                 hosted runner's and macOS's shared folder) or /home/<name>
#                 (except /home/agent, the agent user's home inside the
#                 containers and sandboxes Helmsmith makes)
#   email         an email address (except no-reply addresses and the
#                 example.com / example.org placeholders)
#   git identity  the value of `git config user.name` or `user.email`, when set
#
# With --binary each file is read through `strings`, and only home paths are
# looked for: rustc embeds source paths in a binary, so a build that was not
# remapped carries the builder's home.
#
# Prints `<file>:<line>: <kind>` for each hit, never the text it matched, and
# exits 1; prints `clean: N files` and exits 0 when nothing is found. A missing
# path or no path at all exits 2.
set -euo pipefail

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

# Text to search, one record per line: the file itself, or its strings.
text_of() {
  if [ "$binary" -eq 1 ]; then strings -a "$1"; else cat "$1"; fi
}

# hits <file>: prints "<line>\t<kind>" for each hit, matched text never leaves this function.
hits() {
  local f=$1
  text_of "$f" | grep -naoE "$HOME_RE" | awk -F: '{
      line = $1; sub(/^[^:]*:/, "")
      # An allowed home followed by "-" or "." is still that home: in a binary, strings run together.
      if ($0 !~ /^(\/Users\/runner|\/Users\/Shared|\/home\/agent)([-.].*)?$/) print line "\thome path"
    }' || true
  [ "$binary" -eq 1 ] && return 0
  text_of "$f" | grep -naoE "$EMAIL_RE" | awk -F: '{
      line = $1; sub(/^[^:]*:/, ""); m = tolower($0)
      at = index(m, "@"); local_part = substr(m, 1, at - 1); domain = substr(m, at + 1)
      if (local_part == "noreply" || domain == "users.noreply.github.com") next
      if (domain == "example.com" || domain == "example.org") next
      print line "\temail"
    }' || true
  local id
  for id in "$ID_NAME" "$ID_EMAIL"; do
    [ -n "$id" ] || continue
    text_of "$f" | grep -naF -- "$id" | awk -F: '{ print $1 "\tgit identity" }' || true
  done
}

files=0
found=0
while IFS= read -r -d '' f; do
  files=$((files + 1))
  while IFS=$'\t' read -r line kind; do
    [ -n "$line" ] || continue
    printf '%s:%s: %s\n' "$f" "$line" "$kind"
    found=$((found + 1))
  done < <(hits "$f" | sort -u -t$'\t' -k1,1n -k2,2)
done < <(find "$@" -name .git -prune -o -type f -print0)

if [ "$found" -gt 0 ]; then
  echo "check-clean: $found hits in $files files"
  exit 1
fi
echo "clean: $files files"
