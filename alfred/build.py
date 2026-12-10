#!/usr/bin/env python3
"""Build pds.alfredworkflow: type `pd <query>` in Alfred to search personal docs.

    python3 alfred/build.py && open alfred/pds.alfredworkflow

Enter opens the section in VS Code at its line (or the default app), Cmd+Enter
opens the topic folder in Finder, Shift previews the file with Quick Look.
"""

import plistlib
import zipfile
from pathlib import Path

KEYWORD = "pd"
FILTER, OPEN = "9A1E52B0-6D4C-4F55-9C2E-0B7D1A3F5E01", "9A1E52B0-6D4C-4F55-9C2E-0B7D1A3F5E02"
CMD = 1 << 20  # Alfred's modifier mask for Cmd

# Alfred runs scripts with a minimal PATH, so use absolute paths.
SEARCH = 'exec "$HOME/.cargo/bin/pds" --alfred -q -n 12 -- "$1"'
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

workflow = {
    "bundleid": "com.shaun.pds",
    "name": "pds",
    "description": "Hybrid keyword + meaning search over ~/Repos/personal_docs",
    "createdby": "shaun",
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
                "title": "Search personal docs",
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
    ],
    "connections": {
        FILTER: [
            {"destinationuid": OPEN, "modifiers": 0, "modifiersubtext": "", "vitoclose": False},
            {"destinationuid": OPEN, "modifiers": CMD, "modifiersubtext": "Open folder in Finder", "vitoclose": False},
        ]
    },
    "uidata": {FILTER: {"xpos": 50, "ypos": 50}, OPEN: {"xpos": 300, "ypos": 50}},
}

out = Path(__file__).with_name("pds.alfredworkflow")
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    z.writestr("info.plist", plistlib.dumps(workflow))
print(out)
