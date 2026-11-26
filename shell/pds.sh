# pds shell integration, for zsh and bash. Source from ~/.zshrc or ~/.bashrc:
#   [ -f ~/Repos/pds/shell/pds.sh ] && source ~/Repos/pds/shell/pds.sh
#
#   pds <query>     hybrid search (keyword + meaning), prints ranked sections
#   pds -l <query>  keyword-only, instant
#   pdo <query>     open the top hit at its line in VS Code (or $EDITOR)
#   pdi <query>     pick a hit interactively with fzf, with a preview

case ":$PATH:" in
  *":$HOME/.cargo/bin:"*) ;;
  *) export PATH="$HOME/.cargo/bin:$PATH" ;;
esac

command -v pds >/dev/null 2>&1 || return 0

_pds_open() {
  local file="${1%:*}" line="${1##*:}"
  if [ -n "${VISUAL:-$EDITOR}" ]; then
    "${VISUAL:-$EDITOR}" "+$line" "$file"
  elif command -v code >/dev/null 2>&1; then
    code -g "$file:$line"
  else
    open "$file"
  fi
}

pdo() {
  [ $# -eq 0 ] && { echo "usage: pdo <query>" >&2; return 1; }
  local hit
  hit=$(pds -p -n 1 "$@") && [ -n "$hit" ] && _pds_open "$hit"
}

pdi() {
  [ $# -eq 0 ] && { echo "usage: pdi <query>" >&2; return 1; }
  command -v fzf >/dev/null 2>&1 || { pds "$@"; return; }
  local viewer='sed -n "$(({2}>5 ? {2}-5 : 1)),$(({2}+40))p" {1}'
  command -v bat >/dev/null 2>&1 &&
    viewer='bat --color=always --style=numbers --highlight-line {2} --line-range $(({2}>5 ? {2}-5 : 1)): {1}'
  local hit
  hit=$(pds -p -n 20 "$@" | fzf --delimiter : --with-nth 1 --preview "$viewer" --preview-window 'right,60%') &&
    _pds_open "$hit"
}

# Pick up new or edited docs in the background. When nothing has changed this
# is a file scan of a few milliseconds; changed files are re-embedded (~1.7 GB
# peak, seconds per file). The subshell keeps job-control messages quiet.
( pds --index -q >/dev/null 2>&1 & )
