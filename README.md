# pds (personal docs search)

[![CI](https://github.com/shaunmalti/pds/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/shaunmalti/pds/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/shaunmalti/pds)](https://github.com/shaunmalti/pds/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Platforms: macOS (Apple silicon) and Linux](https://img.shields.io/badge/platforms-macOS%20(Apple%20silicon)%20%7C%20Linux-lightgrey)

pds is a command-line tool for searching your own documents: the notes, guides
and write-ups you keep as text files on your computer. It reads Markdown
(`.md`) files, and can also read [LaTeX, reStructuredText, Org and plain
text](#choosing-file-types). Type a few keywords or ask a question, and it finds
the sections that match, by keyword **and** by meaning.

It's for when you've written something down, or had an AI assistant write it for
you, and can't remember which file it's in or how it was worded.

```
$ pds how often should I change my passwords
 1  Keys › Rotation
    keys.md:4
    │ Replace credentials every ninety days.
```

That note shares no words with the question; pds found it by meaning. Each
result shows the section it came from, the file and line, and a snippet.

Your notes never leave your computer. pds only goes online once, to download
its search model (about 130 MB). No account or API key is needed.

An AI assistant such as Claude can [search your notes through pds](#search-from-an-ai-assistant)
too, so it checks what you have already written before it writes something new.

For why pds exists and how it came about, read
[the write-up on my site](https://shaunmarkham.com/projects/pds/).

## Quick start

**1. Install pds**

With [Homebrew](https://brew.sh):

```
brew install shaunmalti/tap-pds/pds
```

This works on Macs with Apple silicon (macOS 13.4 or later) and on Linux (glibc
2.38 or later, such as Ubuntu 24.04). Intel Macs and Windows are not supported.

You can also download it from the
[releases page](https://github.com/shaunmalti/pds/releases/latest), or
[build it from source](#building-from-source).

**2. Tell it where your notes are**

```
pds --add ~/notes
```

This adds the folder and everything inside it: every Markdown file, in every
subfolder. You can name several folders at once, or go to a folder and run
`pds --add` with no name. The first time
takes a few minutes if you have hundreds of notes.

If you skip this step, pds asks for the folder the first time you search.

**3. Search**

```
pds how do I rotate a key
```

New and edited notes are picked up automatically the next time you search.

## Commands

| Command | What it does |
| --- | --- |
| `pds <query>` | Search by keyword and meaning together |
| `pds -l <query>` | Keywords only: instant, and best for exact terms |
| `pds -s <query>` | Meaning only |
| `pds -n 20 <query>` | Show 20 results instead of 8 |
| `pds -p <query>` | Print just `path:line`, for use in scripts |
| `pds --json <query>` | Print results as JSON, with the full text of each section |
| `pds --add <folder>...` | Add folders and all their subfolders (`-a` for short) |
| `pds --folders` | List your folders and how many notes each has |
| `pds --remove <folder>` | Stop searching a folder; your files are not touched |
| `pds --types` | List the file types, or choose them with `pds --types md,tex` |
| `pds --model` | List the models, or switch with `pds --model <name>` |
| `pds --mcp` | Run as a server for an [AI assistant](#search-from-an-ai-assistant) |
| `pds --index` | Update the index now, without searching |
| `pds --rebuild` | Delete the index and build it again |

`pds --help` lists every option.

The default model understands English. For notes in other languages, use
`pds -l` or [switch to another model](#choosing-a-model).

In terminals that support links, such as iTerm2, Cmd-click a file name to open
the note, or its folder name to open the folder.

## Choosing folders

Add folders with `pds --add`. Subfolders are always included, even ones you
create later, so you only need to add the top folder.

Your list is kept in `~/.config/pds/roots`, one folder per line. To skip a file
or subfolder, edit that file and add a line starting with `!`:

```
~/notes
~/work/wiki
!~/work/wiki/archive
```

If a folder is missing, say on an unplugged drive, pds skips it with a warning
and still searches the rest. Its notes stay in the index, ready for when it
comes back. If it's gone for good, use `pds --remove <folder>`.

Hidden folders and `node_modules`, `target`, `vendor`, `venv` and
`site-packages` are always skipped.

## Choosing file types

pds searches Markdown files unless you tell it otherwise. To see the file types
it can read, or to choose which ones it searches:

```
pds --types
pds --types md,tex
```

| Type | Files | Sections come from |
| --- | --- | --- |
| `md` | `.md` `.markdown` `.mdx` `.qmd` `.rmd` | Headings, down to `###` |
| `tex` | `.tex` | `\section` and its relatives. The preamble is left out |
| `rst` | `.rst` | Underlined headings, three levels deep |
| `org` | `.org` | Headings of one to three stars |
| `txt` | `.txt` `.text` | Nothing: a plain text file is one section |

Name every type you want, not just the new ones; `pds --types all` turns them
all on. pds then indexes the files it now searches and drops the ones it no
longer does. When you add a folder that holds files of a type that is switched
off, pds says so, and shows the command to switch it on.

Two things to know before you turn a type on:

- If you keep the same note in two formats, say `notes.md` and `notes.tex`, you
  will get both in your results.
- Plain text files over 1 MB are skipped, as they are more often logs or data
  than notes.

To use other types for one run only, set `PDS_TYPES=<list>`, together with
[a separate index](#using-a-separate-index).

## Choosing a model

Searching by meaning uses a small AI model that runs on your computer. To see
the choices, or switch to another:

```
pds --model
pds --model multilingual-e5-small
```

| Model | Languages | Download | Notes |
| --- | --- | --- | --- |
| `bge-small-en-v1.5` | English | 130 MB | The default |
| `bge-base-en-v1.5` | English | 440 MB | Larger and slower, often more accurate |
| `all-minilm-l6-v2` | English | 90 MB | The smallest and fastest |
| `multilingual-e5-small` | Over 90 | 490 MB | Uses about 3 GB of memory |

With `multilingual-e5-small`, a question in one language can find a note in
another.

When you switch, pds downloads the model, checks that it works, and processes
your notes again. If the check fails, it keeps the model you had. Switching back
is quick, because pds keeps what each model made of your notes; `pds --rebuild`
clears that out. To use a model for one run only, set `PDS_MODEL=<name>`.

Only these models work, because each needs its own settings. To suggest another,
open an issue. It needs to be supported by
[fastembed](https://github.com/Anush008/fastembed-rs), download without an
account, have an open license, and read at least 256 tokens at a time.

## How indexing works

pds has no default folders, so it starts with the first one you add. After
that, it keeps itself up to date.

**When you add a folder**, pds:

1. Finds every Markdown file in it and its subfolders, and files of any other
   [types you have switched on](#choosing-file-types).
2. Splits each note into sections and adds them to the keyword index.
3. Downloads the search model, the first time only.
4. Processes each section so it can be found by meaning. This is the slow part.
   If you stop it, it carries on from there next time.

**Each time you search**, pds:

1. Checks your folders for new, edited, moved or deleted notes.
2. Updates the index for those notes only.
3. Shows the results.

So the first search after adding a lot of notes takes longer. `pds -l` skips the
slow part, and new notes still show up in it straight away.

pds doesn't watch your folders in the background. To update without searching,
run `pds --index`, or set up the shell helpers below, which do it whenever you
open a terminal.

## Optional extras

### Open results in your editor

Add this line to `~/.zshrc` or `~/.bashrc`, then open a new terminal:

```
source "$(brew --prefix)/opt/pds/share/pds/pds.sh"
```

If you didn't use Homebrew, give the path to `pds.sh` instead. It's in the
release download, and in `shell/` in this repo.

You get two more commands, and the index updates in the background whenever
you open a terminal:

| Command | What it does |
| --- | --- |
| `pdo <query>` | Open the top result at the right line |
| `pdi <query>` | Choose from a list with a preview (needs [fzf](https://github.com/junegunn/fzf)) |

They use the editor in `$VISUAL` or `$EDITOR`, or VS Code if neither is set.

### Search from an AI assistant

pds can run as a [Model Context Protocol](https://modelcontextprotocol.io)
(MCP) server. An assistant that supports MCP can then search your notes itself:
to answer a question from them, or to check what you already have before it
writes a new note.

For [Claude Code](https://claude.com/claude-code), run:

```
claude mcp add --scope user pds -- pds --mcp
```

For other apps, add pds to the app's list of MCP servers. In Claude Desktop
that is `claude_desktop_config.json`:

```
{
  "mcpServers": {
    "pds": { "command": "/opt/homebrew/bin/pds", "args": ["--mcp"] }
  }
}
```

Use the path that `which pds` prints. The app starts pds when it needs it; you
don't run `pds --mcp` yourself.

The assistant gets one tool, `search`, which searches the same folders and file
types as the `pds` command and returns the matching sections with their file
and line. It can read your notes this way, but not change them. As on the
command line, a search first indexes any new or edited notes, so the first one
after adding a lot of notes is slow. After `pds --model <name>`, restart the
assistant so that the server uses the new model.

To have an assistant always look before it writes, tell it so in its
instructions. For Claude Code, that could be a line in `~/.claude/CLAUDE.md`:

```
Before writing a new note, search my notes with pds and extend what is there.
```

### Use the results in a script

`pds --json <query>` prints a JSON array, best match first. Each result has
`rank`, `title`, `heading`, `path`, `line` and `text`, which is the full text of
the section.

```
pds --json -n 3 rotate a key | jq -r '.[].path'
```

### Search from Alfred (Mac)

This needs Alfred's paid Powerpack. Run:

```
git clone https://github.com/shaunmalti/pds.git
cd pds
python3 alfred/build.py && open alfred/pds.alfredworkflow
```

Then, in Alfred:

- `pd <query>` searches. Enter opens the note in VS Code (or your default app),
  Cmd+Enter opens its folder, and Shift previews it.
- `pdindex` updates the index and shows its progress.

## How it works

pds splits each note into sections, at its headings, and searches them in two ways: by keyword,
with SQLite's full-text search (BM25), and by meaning, with an embedding model
(BGE-small-en-v1.5 unless you [choose another](#choosing-a-model)). It then merges the two lists with reciprocal
rank fusion, so sections that rank well in both come first.

- **Files:** the index is `~/.cache/pds/index.db` and the model is in
  `~/.cache/pds/models`. Both are safe to delete; pds makes them again.
- **Speed:** with the default model on an M4 Pro, indexing 124 files took under 3 minutes, and a
  search takes about 0.6 seconds.
- **Memory:** about 1.7 GB at most while indexing, and 640 MB for a search. To
  keep it that low, sections are split into pieces of about 180 words and
  embedded in small batches.

### Using a separate index

`--root <folder>` (repeatable), or `PDS_ROOT` with folders separated by colons,
replaces your folder list for one run. **Always pair it with `--db <file>` or
`PDS_DB`**: otherwise pds removes your usual folders from your main index and
has to index them again next time.

```
pds --root ~/other-notes --db /tmp/other.db <query>
```

## Building from source

You need [Rust](https://rustup.rs) and a C/C++ compiler. On a Mac, run
`xcode-select --install`. On Debian or Ubuntu, run
`sudo apt install build-essential pkg-config libssl-dev`.

```
git clone https://github.com/shaunmalti/pds.git
cd pds
cargo install --path .
```

To check a change:

```
cargo test
cargo build --release
bash tests/smoke.sh target/release/pds    # indexes and searches real files
```

## License

[MIT](LICENSE). Release downloads also include `THIRD-PARTY-LICENSES.txt`, with
the licenses of the software built into pds.
