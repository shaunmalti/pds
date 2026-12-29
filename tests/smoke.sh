#!/usr/bin/env bash
# End-to-end check: index a few notes, then search them by keyword and by
# meaning, from the command line and as an MCP server. Downloads two embedding
# models on first use.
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

# Other file types are found only once they are switched on.
printf '\\documentclass{article}\n\\title{Tides}\n\\begin{document}\n\\section{Springs and neaps}\nThe moon and sun pull together at full moon.\n\\end{document}\n' >"$PDS_ROOT/tides.tex"
printf 'Water the tomatoes twice a week.\n' >"$PDS_ROOT/garden.txt"
got=$("$pds" -p -n 1 -l tomatoes 2>/dev/null)
[ -z "$got" ] || { echo "FAILED: found a .txt file with only Markdown switched on" >&2; exit 1; }
echo "ok: other file types are off by default"
export PDS_TYPES=md,tex,txt
expect garden.txt -l tomatoes
expect tides.tex -s why are some high tides higher than others

json=$("$pds" --json -n 1 -l moon)
case "$json" in
  '[{'*'"heading":"Springs and neaps"'*'"title":"Tides"'*) echo "ok: pds --json" ;;
  *) echo "FAILED: pds --json -> $json" >&2; exit 1 ;;
esac

# As an MCP server: start a session, then search by meaning.
replies=$(printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smoke","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search","arguments":{"query":"how often should I change my passwords","limit":1}}}' \
  | "$pds" --mcp)
case "$replies" in
  *'"serverInfo"'*'"id":2'*'Replace credentials every ninety days.'*) echo "ok: pds --mcp" ;;
  *) echo "FAILED: pds --mcp -> $replies" >&2; exit 1 ;;
esac
