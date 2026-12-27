# pds

Search your Markdown notes from the terminal, by keyword and by meaning. Point
it at any folders of `.md` files: SQLite FTS5 (BM25) finds keywords,
BGE-small-en-v1.5 embeddings find meaning, and reciprocal rank fusion merges
the two. Results point at the section and line. Everything runs locally; the
only download is the embedding model, on first use. The model is English-only,
so for notes in other languages keyword search (`-l`) works best.

## Install

You need [Rust](https://rustup.rs) and, on macOS, the Xcode command line tools
(`xcode-select --install`). pds is developed on macOS; Linux is untested, and
Windows is not supported.

```
git clone https://github.com/shaunmalti/pds.git
cd pds
cargo install --path .
pds --add-root ~/notes      # any folder of Markdown files
pds how do I rotate a key
```

For `pdo`, `pdi` and background indexing whenever a shell starts, source
`shell/pds.sh` from `~/.zshrc` or `~/.bashrc`:

```
source /path/to/pds/shell/pds.sh
```

## Usage

```
pds <query>        hybrid search
pds -l <query>     keyword only (instant, no model load)
pds -s <query>     meaning only
pds -p <query>     print path:line only
pds --index        sync and embed changed files
pds --add-root <folder>   add a folder and index it
pds --rebuild      rebuild from scratch
pdo <query>        open top hit in $VISUAL / $EDITOR, or VS Code
pdi <query>        pick a hit with fzf (if installed)
```

In a terminal, each result's path is a clickable link (OSC 8; Cmd-click in
iTerm2): the folder part opens the containing folder, the file name opens the file.

`PDS_DB` overrides the index location (default `~/.cache/pds/index.db`; the
model is cached in `~/.cache/pds/models`).

## Alfred (macOS, optional)

Needs the Powerpack: `python3 alfred/build.py && open
alfred/pds.alfredworkflow`, then type `pd <query>`. Enter opens the section in
VS Code at its line (or the default app without it), Cmd+Enter opens the folder, Shift previews. `pdindex`
runs `pds --index` in the background and shows its progress in the Alfred bar,
with a notification at the end if anything was embedded.

## Folders

The folders to index are listed in `~/.config/pds/roots`, one per line;
`pds --add-root <folder>` appends one and indexes it. A line starting with `!`
is a file or folder to skip:

```
~/notes
~/work/wiki
!~/work/wiki/archive
```

Hidden folders and dependency folders (`node_modules`, `target`, `vendor`, `venv`,
`site-packages`) are always skipped. To remove a folder, delete its line; the
next run drops its chunks.

`--root <folder>` (repeatable) or `PDS_ROOT` (colon-separated) replace the
list for one run. Pair them with `--db`, since syncing an index against a
different set of folders removes whatever is no longer under them.

## Memory

ONNX Runtime's peak memory grows steeply with batch × sequence length (on an
M4 Pro: 1×512 tokens ≈ 1.5 GB, 2×512 ≈ 2.4 GB; 32×512 runs to tens of GB).
Inputs are therefore truncated to 256 tokens, chunks are ~180 words, and each
embedding batch is capped at 512 padded tokens. Measured: full index of 124
files / 4,384 chunks in 2 m 42 s at 1.7 GB peak; a hybrid search takes ~0.6 s
and ~640 MB, almost all of it loading the model.

## License

[MIT](LICENSE)
