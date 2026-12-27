#!/usr/bin/env python3
"""Build pds.alfredworkflow: type `pd <query>` in Alfred to search your notes,
or `pdindex` to index new and changed files.

    python3 alfred/build.py && open alfred/pds.alfredworkflow

Enter opens the section in VS Code at its line (or the default app), Cmd+Enter
opens the containing folder in Finder, Shift previews the file with Quick Look.
`pdindex` shows live progress in the Alfred bar; a run that embeds anything also
posts a notification when it finishes, so the bar can be dismissed meanwhile.
"""

import plistlib
import zipfile
from pathlib import Path

KEYWORD = "pd"
INDEX_KEYWORD = "pdindex"
FILTER, OPEN = "9A1E52B0-6D4C-4F55-9C2E-0B7D1A3F5E01", "9A1E52B0-6D4C-4F55-9C2E-0B7D1A3F5E02"
INDEX = "9A1E52B0-6D4C-4F55-9C2E-0B7D1A3F5E03"
CMD = 1 << 20  # Alfred's modifier mask for Cmd

# Alfred runs scripts with a minimal PATH, so add the usual install locations.
PATHS = 'export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"\n'
SEARCH = PATHS + 'exec pds --alfred -q -n 12 -- "$1"'
OPEN_SCRIPT = """\
if [ -d "$1" ]; then
  open "$1"
  exit
fi
# The app's own CLI first: Homebrew's `code-cli` formula also installs a
# `code`, but that one cannot open files in the desktop app.
for code in "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code" \\
    /usr/local/bin/code /opt/homebrew/bin/code; do
  if [ -x "$code" ] && "$code" -g "$1"; then
    exit
  fi
done
open "${1%:*}"
"""
# Indexing runs detached and logs to the workflow cache; the filter reruns
# itself to show the last log line. `started` is handed back by Alfred on each
# rerun, so only a fresh `pdindex` starts a run.
INDEX_SCRIPT = PATHS + """\
dir="${alfred_workflow_cache:-${TMPDIR:-/tmp}/pds-alfred}"
mkdir -p "$dir"
log="$dir/index.log" pidfile="$dir/index.pid"
running() { [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile")" 2>/dev/null; }

if [ -z "$started" ] && ! running; then
  : >"$log"
  nohup /bin/bash -c '
    pds --index >"$0" 2>&1
    if grep -q embedding "$0"; then
      msg=$(tail -n 1 "$0" | sed "s/^pds: //; s/ from .*//")
      osascript -e "display notification \\"$msg\\" with title \\"pds\\""
    fi' "$log" >/dev/null 2>&1 &
  echo $! >"$pidfile"
fi

last=$(tail -n 1 "$log" 2>/dev/null | sed 's/^pds: //; s/[\\\\"]/\\\\&/g')
if running; then
  printf '{"rerun":0.5,"variables":{"started":"1"},"items":[{"title":"Indexing your notes…","subtitle":"%s","valid":false}]}' "${last:-starting}"
else
  changed=$(grep -m 1 'indexed' "$log" 2>/dev/null | sed 's/^pds: //')
  printf '{"items":[{"title":"%s","subtitle":"%s","valid":false}]}' "${last%% from *}" "${changed:-Nothing new to index}"
fi
"""

workflow = {
    "bundleid": "io.github.shaunmalti.pds",
    "name": "pds",
    "description": "Hybrid keyword + meaning search over your Markdown notes",
    "createdby": "pds",
    "version": "1.0",
    "readme": __doc__,
    "objects": [
        {
            "type": "alfred.workflow.input.scriptfilter",
            "uid": FILTER,
            "version": 3,
            "config": {
                "keyword": KEYWORD,
                "withspace": True,
                "argumenttype": 1,  # argument optional, so the placeholder shows
                "title": "Search your notes",
                "subtext": "Keyword + meaning search with pds",
                "runningsubtext": "Searching…",
                "type": 0,  # /bin/bash
                "scriptargtype": 1,  # query as $1
                "script": SEARCH,
                "scriptfile": "",
                "escaping": 102,
                "alfredfiltersresults": False,
                "queuemode": 2,  # terminate the previous run on each keystroke
                "queuedelaymode": 1,  # wait until typing pauses
                "queuedelaycustom": 3,
                "queuedelayimmediatelyinitially": False,
            },
        },
        {
            "type": "alfred.workflow.action.script",
            "uid": OPEN,
            "version": 2,
            "config": {
                "type": 0,
                "scriptargtype": 1,
                "script": OPEN_SCRIPT,
                "scriptfile": "",
                "escaping": 102,
                "concurrently": False,
            },
        },
        {
            "type": "alfred.workflow.input.scriptfilter",
            "uid": INDEX,
            "version": 3,
            "config": {
                "keyword": INDEX_KEYWORD,
                "withspace": False,
                "argumenttype": 2,  # no argument
                "title": "Index your notes",
                "subtext": "Embed new and changed files with pds",
                "runningsubtext": "Indexing…",
                "type": 0,
                "scriptargtype": 1,
                "script": INDEX_SCRIPT,
                "scriptfile": "",
                "escaping": 102,
                "alfredfiltersresults": False,
                "queuemode": 1,
                "queuedelaymode": 0,
                "queuedelaycustom": 3,
                "queuedelayimmediatelyinitially": True,
            },
        },
    ],
    "connections": {
        FILTER: [
            {"destinationuid": OPEN, "modifiers": 0, "modifiersubtext": "", "vitoclose": False},
            {"destinationuid": OPEN, "modifiers": CMD, "modifiersubtext": "Open folder in Finder", "vitoclose": False},
        ]
    },
    "uidata": {
        FILTER: {"xpos": 50, "ypos": 50},
        OPEN: {"xpos": 300, "ypos": 50},
        INDEX: {"xpos": 50, "ypos": 200},
    },
}

out = Path(__file__).with_name("pds.alfredworkflow")
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    z.writestr("info.plist", plistlib.dumps(workflow))
print(out)
