# pds

Hybrid search over `~/Repos/personal_docs`: SQLite FTS5 (BM25) for keywords,
BGE-small-en-v1.5 embeddings (ONNX, local) for meaning, merged with reciprocal
rank fusion. Results point at the section and line.

```
pds <query>        hybrid search
pds -l <query>     keyword only (instant, no model load)
pds -s <query>     meaning only
pds -p <query>     print path:line only
pds --index        sync and embed changed files
pds --rebuild      rebuild from scratch
pdo <query>        open top hit in VS Code / $EDITOR
pdi <query>        pick a hit with fzf
```

In a terminal, each result's path is a clickable link (OSC 8; Cmd-click in
iTerm2): the folder part opens the topic folder, the file name opens the file.

Alfred (needs the Powerpack): `python3 alfred/build.py && open
alfred/pds.alfredworkflow`, then type `pd <query>`. Enter opens the section in
VS Code at its line, Cmd+Enter opens the folder, Shift previews.

Install: `cargo install --path .`, then source `shell/pds.sh` from your shell
profile. `PDS_ROOT` and `PDS_DB` override the docs folder and index location
(default `~/.cache/pds/index.db`; the model is cached in `~/.cache/pds/models`).

## Memory

ONNX Runtime's peak memory grows steeply with batch × sequence length (on an
M4 Pro: 1×512 tokens ≈ 1.5 GB, 2×512 ≈ 2.4 GB; 32×512 runs to tens of GB).
Inputs are therefore truncated to 256 tokens, chunks are ~180 words, and each
embedding batch is capped at 512 padded tokens. Measured: full index of 124
files / 4,384 chunks in 2 m 42 s at 1.7 GB peak; a hybrid search takes ~0.6 s
and ~640 MB, almost all of it loading the model.
