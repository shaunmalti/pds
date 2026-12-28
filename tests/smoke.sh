#!/usr/bin/env bash
# End-to-end check: index two notes, then search them by keyword and by
# meaning. Downloads two embedding models on first use.
#
#   bash tests/smoke.sh target/release/pds
set -euo pipefail

pds=$1
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PDS_ROOT="$work/notes" PDS_DB="$work/index.db"

mkdir "$PDS_ROOT"
printf '# Keys\n\n## Rotation\n\nReplace credentials every ninety days.\n' >"$PDS_ROOT/keys.md"
printf '# Bread\n\n## Proofing\n\nLet the dough rise overnight in the fridge.\n' >"$PDS_ROOT/bread.md"

# expect <file> <pds arguments...>: the top hit must be in <file>.
expect() {
  local want=$1 got
  shift
  got=$("$pds" -p -n 1 "$@")
  case "$got" in
    */"$want":*) echo "ok: pds $* -> $want" ;;
    *) echo "FAILED: pds $* -> '$got', expected $want" >&2; exit 1 ;;
  esac
}

"$pds" --index
expect bread.md -l dough
# No words in common with the note, so only the embeddings can find it.
expect keys.md -s how often should I change my passwords
expect keys.md credentials

# Another model gets its own vectors, and the first one's are still there after.
PDS_MODEL=all-minilm-l6-v2 expect keys.md -s how often should I change my passwords
again=$("$pds" --index 2>&1)
case "$again" in
  *embedding*) echo "FAILED: switching back embedded the notes again" >&2; exit 1 ;;
  *) echo "ok: switching back needs no embedding" ;;
esac
