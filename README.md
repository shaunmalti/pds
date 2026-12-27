# pds

Search your Markdown notes from the terminal, by keyword **and** by meaning.

```
$ pds how often should I change my passwords
 1  Keys › Rotation
    keys.md:4
    │ Replace credentials every ninety days.
```

That note shares no words with the question; pds found it by meaning. Each
result shows the section it came from, the file and line, and a snippet.

Your notes never leave your computer. pds only goes online once, to download
its search model (about 130 MB).

## Quick start

**1. Check you have what you need**

- A Mac with Apple silicon, or Linux. Intel Macs and Windows are not supported.
- [Rust](https://rustup.rs), to build pds.
- A C/C++ compiler. On a Mac: `xcode-select --install`. On Debian or Ubuntu:
  `sudo apt install build-essential pkg-config libssl-dev`.

**2. Install pds**

```
git clone https://github.com/shaunmalti/pds.git
cd pds
cargo install --path .
```

**3. Tell it where your notes are**

```
pds --add-root ~/notes
```

This reads every `.md` file in the folder and its subfolders. The first time
takes a few minutes if you have hundreds of notes.

**4. Search**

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
| `pds --add-root <folder>` | Add a folder of notes |
| `pds --index` | Update the index now, without searching |
| `pds --rebuild` | Delete the index and build it again |

`pds --help` lists every option.

The model understands English. For notes in other languages, use `pds -l`.

In terminals that support links, such as iTerm2, Cmd-click a file name to open
the note, or its folder name to open the folder.

## Choosing folders

Your folders are listed in `~/.config/pds/roots`, one per line. Edit it to
remove a folder, or start a line with `!` to skip a file or subfolder:

```
~/notes
~/work/wiki
!~/work/wiki/archive
```

Hidden folders and `node_modules`, `target`, `vendor`, `venv` and
`site-packages` are always skipped.

## Optional extras

### Open results in your editor

Add this line to `~/.zshrc` or `~/.bashrc`, with the path to your copy of this
repo, then open a new terminal:

```
source /path/to/pds/shell/pds.sh
```

You get two more commands, and the index updates in the background whenever
you open a terminal:

| Command | What it does |
| --- | --- |
| `pdo <query>` | Open the top result at the right line |
| `pdi <query>` | Choose from a list with a preview (needs [fzf](https://github.com/junegunn/fzf)) |

They use the editor in `$VISUAL` or `$EDITOR`, or VS Code if neither is set.

### Search from Alfred (Mac)

This needs Alfred's paid Powerpack. From this repo, run:

```
python3 alfred/build.py && open alfred/pds.alfredworkflow
```

Then, in Alfred:

- `pd <query>` searches. Enter opens the note in VS Code (or your default app),
  Cmd+Enter opens its folder, and Shift previews it.
- `pdindex` updates the index and shows its progress.

## How it works

pds splits each note into sections and searches them in two ways: by keyword,
with SQLite's full-text search (BM25), and by meaning, with the
BGE-small-en-v1.5 embedding model. It then merges the two lists with reciprocal
rank fusion, so sections that rank well in both come first.

- **Files:** the index is `~/.cache/pds/index.db` and the model is in
  `~/.cache/pds/models`. Both are safe to delete; pds makes them again.
- **Speed:** on an M4 Pro, indexing 124 files took under 3 minutes, and a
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

## Development

```
cargo test
cargo build --release
bash tests/smoke.sh target/release/pds    # indexes and searches real files
```

## License

[MIT](LICENSE)
