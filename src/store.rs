//! SQLite index: chunk text, an FTS5 table for BM25, and embedding vectors.
//!
//! Sync is incremental: files are compared by mtime and size, changed files
//! are re-chunked, and chunks without a vector are embedded the next time the
//! model is loaded. Keyword search therefore never has to wait for the model.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, params};
use walkdir::WalkDir;

use crate::chunk::chunk;
use crate::types::{self, Kind, Types};

/// Bump when the schema or chunking changes, to force a rebuild.
const SCHEMA_VERSION: &str = "4";
/// The last version with one vector per chunk, always from this model.
const V3: (&str, &str) = ("3:bge-small-en-v1.5", "bge-small-en-v1.5");

const EMBEDDINGS: &str = "
    CREATE TABLE embeddings (
        model TEXT NOT NULL,
        chunk INTEGER NOT NULL,
        emb BLOB NOT NULL,
        PRIMARY KEY (model, chunk)
    );
    CREATE INDEX embeddings_chunk ON embeddings(chunk);";

pub struct Store {
    conn: Connection,
    /// The model whose vectors are read and written. Other models' vectors are
    /// kept, so switching back needs no re-embedding.
    model: String,
}

#[derive(Debug, Default)]
pub struct SyncReport {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    /// Folders that could not be opened, and so were left out.
    pub unreadable: Vec<PathBuf>,
    /// Files of types pds can read but that are switched off, counted by type
    /// name.
    pub other: BTreeMap<&'static str, usize>,
}

impl SyncReport {
    pub fn changed(&self) -> bool {
        self.added + self.updated + self.removed > 0
    }
}

pub struct ChunkRow {
    pub path: String,
    pub title: String,
    pub heading: String,
    pub line: usize,
    pub body: String,
}

impl Store {
    pub fn open(path: &Path, model: &str) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(10))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let store = Store { conn, model: model.to_string() };
        if store.meta("version")?.as_deref() != Some(SCHEMA_VERSION) {
            // Look again under a write lock: a background index may be
            // upgrading the same file. An error drops the connection, which
            // rolls back.
            store.conn.execute_batch("BEGIN IMMEDIATE")?;
            match store.meta("version")?.as_deref() {
                Some(SCHEMA_VERSION) => {}
                Some(v) if v == V3.0 => store.upgrade_v3()?,
                _ => store.reset()?,
            }
            store.set_meta("version", SCHEMA_VERSION)?;
            store.conn.execute_batch("COMMIT")?;
        }
        Ok(store)
    }

    /// Move vectors out of `chunks` into their own table, one per model.
    fn upgrade_v3(&self) -> Result<()> {
        // An index that went from version 4 back to 3, by way of an older pds
        // on the same computer, still has a version 4 `embeddings` table. The
        // older pds rebuilt `chunks`, so those vectors belong to other chunks.
        self.conn.execute_batch("DROP TABLE IF EXISTS embeddings")?;
        self.conn.execute_batch(EMBEDDINGS)?;
        self.conn.execute(
            "INSERT INTO embeddings (model, chunk, emb) SELECT ?1, id, emb FROM chunks WHERE emb IS NOT NULL",
            [V3.1],
        )?;
        self.conn.execute_batch("ALTER TABLE chunks DROP COLUMN emb")?;
        Ok(())
    }

    pub fn reset(&self) -> Result<()> {
        self.conn.execute_batch(
            "DROP TABLE IF EXISTS meta;
             DROP TABLE IF EXISTS files;
             DROP TABLE IF EXISTS chunks;
             DROP TABLE IF EXISTS chunks_fts;
             DROP TABLE IF EXISTS embeddings;
             CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE files (path TEXT PRIMARY KEY, mtime INTEGER NOT NULL, size INTEGER NOT NULL);
             CREATE TABLE chunks (
                 id INTEGER PRIMARY KEY,
                 path TEXT NOT NULL,
                 title TEXT NOT NULL,
                 heading TEXT NOT NULL,
                 line INTEGER NOT NULL,
                 body TEXT NOT NULL
             );
             CREATE INDEX chunks_path ON chunks(path);
             CREATE VIRTUAL TABLE chunks_fts USING fts5(title, heading, body, tokenize = 'porter unicode61');",
        )?;
        self.conn.execute_batch(EMBEDDINGS)?;
        Ok(())
    }

    fn meta(&self, key: &str) -> Result<Option<String>> {
        let exists: bool = self.conn.query_row(
            "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'meta'",
            [],
            |r| r.get(0),
        )?;
        if !exists {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare("SELECT value FROM meta WHERE key = ?1")?;
        let mut rows = stmt.query([key])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }

    fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Bring chunk text in line with the files of `types` under `roots`.
    /// Files are keyed by absolute path, so overlapping roots count once.
    /// What is indexed from `missing` or unreadable folders is kept, so they
    /// need no re-embedding when they come back.
    pub fn sync(
        &mut self,
        roots: &[PathBuf],
        excludes: &[PathBuf],
        missing: &[PathBuf],
        types: &Types,
    ) -> Result<SyncReport> {
        let mut report = SyncReport::default();
        let mut on_disk = HashMap::new();
        for root in roots {
            scan(root, excludes, types, &mut on_disk, &mut report)?;
        }
        let indexed: HashMap<String, (i64, i64)> = {
            let mut stmt = self.conn.prepare("SELECT path, mtime, size FROM files")?;
            stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
                .collect::<rusqlite::Result<_>>()?
        };

        let tx = self.conn.transaction()?;
        for (path, stamp) in &on_disk {
            match indexed.get(path) {
                Some(old) if old == stamp => continue,
                Some(_) => report.updated += 1,
                None => report.added += 1,
            }
            delete_file(&tx, path)?;
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let stem = Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or(path);
            let kind = types::of(Path::new(path)).map_or(Kind::Text, |t| t.kind);
            let doc = chunk(&text, kind, stem);
            for c in &doc.chunks {
                tx.execute(
                    "INSERT INTO chunks (path, title, heading, line, body) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![path, doc.title, c.heading, c.line as i64, c.body],
                )?;
                tx.execute(
                    "INSERT INTO chunks_fts (rowid, title, heading, body) VALUES (?1, ?2, ?3, ?4)",
                    params![tx.last_insert_rowid(), doc.title, c.heading, c.body],
                )?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO files (path, mtime, size) VALUES (?1, ?2, ?3)",
                params![path, stamp.0, stamp.1],
            )?;
        }
        let kept = |p: &str| missing.iter().chain(&report.unreadable).any(|dir| Path::new(p).starts_with(dir));
        let gone: Vec<&String> = indexed.keys().filter(|p| !on_disk.contains_key(*p) && !kept(p)).collect();
        for path in gone {
            delete_file(&tx, path)?;
            tx.execute("DELETE FROM files WHERE path = ?1", [path])?;
            report.removed += 1;
        }
        tx.commit()?;
        Ok(report)
    }

    /// Chunks still waiting for an embedding, as (id, text to embed).
    pub fn pending_embeddings(&self) -> Result<Vec<(i64, String)>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, title, heading, body FROM chunks
                 WHERE id NOT IN (SELECT chunk FROM embeddings WHERE model = ?1)",
            )?;
        let rows = stmt.query_map([&self.model], |r| {
            let (title, heading, body): (String, String, String) = (r.get(1)?, r.get(2)?, r.get(3)?);
            Ok((r.get(0)?, embed_text(&title, &heading, &body)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_embeddings(&mut self, items: &[(i64, Vec<f32>)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            // A chunk can be gone by now, if another run saw its file change.
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO embeddings (model, chunk, emb) SELECT ?1, id, ?3 FROM chunks WHERE id = ?2",
            )?;
            for (id, v) in items {
                let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
                stmt.execute(params![self.model, id, bytes])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// BM25 over title, heading and body. Returns chunk ids, best first.
    pub fn lexical(&self, fts_query: &str, limit: usize) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT rowid FROM chunks_fts WHERE chunks_fts MATCH ?1
             ORDER BY bm25(chunks_fts, 2.0, 3.0, 1.0) LIMIT ?2",
        )?;
        let ids = stmt.query_map(params![fts_query, limit as i64], |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// Brute-force cosine similarity. Vectors are stored unit-length, so a dot
    /// product is enough. A few thousand 384-d vectors take well under a millisecond.
    pub fn dense(&self, query: &[f32], limit: usize) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare("SELECT chunk, emb FROM embeddings WHERE model = ?1")?;
        let mut scored: Vec<(i64, f32)> = stmt
            .query_map([&self.model], |r| {
                let id: i64 = r.get(0)?;
                let bytes: Vec<u8> = r.get(1)?;
                let dot = bytes
                    .chunks_exact(4)
                    .zip(query)
                    .map(|(b, q)| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * q)
                    .sum();
                Ok((id, dot))
            })?
            .collect::<rusqlite::Result<_>>()?;
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        Ok(scored.into_iter().take(limit).map(|(id, _)| id).collect())
    }

    pub fn chunk(&self, id: i64) -> Result<ChunkRow> {
        Ok(self.conn.query_row(
            "SELECT path, title, heading, line, body FROM chunks WHERE id = ?1",
            [id],
            |r| {
                Ok(ChunkRow {
                    path: r.get(0)?,
                    title: r.get(1)?,
                    heading: r.get(2)?,
                    line: r.get::<_, i64>(3)? as usize,
                    body: r.get(4)?,
                })
            },
        )?)
    }

    /// Ids of the chunks from files in any of `dirs`.
    pub fn chunks_under(&self, dirs: &[PathBuf]) -> Result<HashSet<i64>> {
        if dirs.is_empty() {
            return Ok(HashSet::new());
        }
        let mut stmt = self.conn.prepare("SELECT id, path FROM chunks")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let inside = |p: &str| dirs.iter().any(|dir| Path::new(p).starts_with(dir));
        Ok(rows.into_iter().filter(|(_, p)| inside(p)).map(|(id, _)| id).collect())
    }

    /// How many indexed files are in `dir` or its subfolders.
    pub fn files_under(&self, dir: &Path) -> Result<usize> {
        let mut stmt = self.conn.prepare("SELECT path FROM files")?;
        let paths = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(paths.iter().filter(|p| Path::new(p).starts_with(dir)).count())
    }

    /// (files, chunks, chunks with embeddings)
    pub fn stats(&self) -> Result<(i64, i64, i64)> {
        Ok(self.conn.query_row(
            "SELECT (SELECT count(*) FROM files), (SELECT count(*) FROM chunks),
                    (SELECT count(*) FROM embeddings WHERE model = ?1)",
            [&self.model],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    }
}

/// The text a chunk is embedded as. Prefixing the title and heading gives
/// short sections enough context to embed meaningfully.
fn embed_text(title: &str, heading: &str, body: &str) -> String {
    if heading.is_empty() {
        format!("{title}\n\n{body}")
    } else {
        format!("{title} › {heading}\n\n{body}")
    }
}

fn delete_file(tx: &rusqlite::Transaction, path: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE path = ?1)",
        [path],
    )?;
    tx.execute("DELETE FROM embeddings WHERE chunk IN (SELECT id FROM chunks WHERE path = ?1)", [path])?;
    tx.execute("DELETE FROM chunks WHERE path = ?1", [path])?;
    Ok(())
}

/// Directories that hold other people's Markdown, never the user's notes.
const SKIP_DIRS: &[&str] = &["node_modules", "target", "vendor", "venv", "site-packages"];

/// Whether a subfolder or file of this name is left out: hidden, or in `SKIP_DIRS`.
pub fn is_skipped(name: &OsStr) -> bool {
    name.to_str().is_some_and(|n| n.starts_with('.') || SKIP_DIRS.contains(&n))
}

/// A plain text file larger than this is more likely a log or a data dump
/// than a note, and would fill the index with thousands of chunks.
const MAX_TEXT_BYTES: u64 = 1024 * 1024;

/// Adds the files of `types` under `root` to `out` as absolute path →
/// (mtime ns, size). Skips hidden and dependency directories and `excludes`.
fn scan(
    root: &Path,
    excludes: &[PathBuf],
    types: &Types,
    out: &mut HashMap<String, (i64, i64)>,
    report: &mut SyncReport,
) -> Result<()> {
    let walker = WalkDir::new(root).into_iter().filter_entry(|e| {
        e.depth() == 0 || !(is_skipped(e.file_name()) || excludes.iter().any(|x| x == e.path()))
    });
    for entry in walker {
        let entry = match entry {
            // One locked folder should not stop the rest being searched.
            Err(e) if e.io_error().is_some_and(|io| io.kind() == ErrorKind::PermissionDenied) => {
                report.unreadable.extend(e.path().map(Path::to_path_buf));
                continue;
            }
            entry => entry?,
        };
        let path = entry.path();
        if !entry.file_type().is_file() {
            continue;
        }
        let Some(file_type) = types::of(path) else { continue };
        if !types.has(file_type) {
            *report.other.entry(file_type.name).or_default() += 1;
            continue;
        }
        let meta = entry.metadata()?;
        if file_type.kind == Kind::Text && meta.len() > MAX_TEXT_BYTES {
            continue;
        }
        let mtime = meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);
        out.insert(path.to_string_lossy().into_owned(), (mtime, meta.len() as i64));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors_are_kept_per_model_and_go_with_their_file() {
        let dir = std::env::temp_dir().join(format!("pds-test-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let notes = dir.join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("n.md"), "# Note\n\nzebra\n").unwrap();
        let db = dir.join("index.db");

        let mut a = Store::open(&db, "a").unwrap();
        a.sync(&[notes.clone()], &[], &[], &Types::default()).unwrap();
        let id = a.pending_embeddings().unwrap()[0].0;
        a.save_embeddings(&[(id, vec![1.0, 0.0])]).unwrap();

        let mut b = Store::open(&db, "b").unwrap();
        assert_eq!(b.stats().unwrap(), (1, 1, 0));
        assert!(b.dense(&[1.0], 5).unwrap().is_empty());
        b.save_embeddings(&[(id, vec![1.0])]).unwrap();
        assert!(Store::open(&db, "a").unwrap().pending_embeddings().unwrap().is_empty());

        std::fs::remove_file(notes.join("n.md")).unwrap();
        b.sync(&[notes], &[], &[], &Types::default()).unwrap();
        let left: i64 = b.conn.query_row("SELECT count(*) FROM embeddings", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_version_3_index_keeps_its_vectors() {
        let dir = std::env::temp_dir().join(format!("pds-test-v3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("index.db");
        Connection::open(&db)
            .unwrap()
            .execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO meta VALUES ('version', '3:bge-small-en-v1.5');
                 CREATE TABLE files (path TEXT PRIMARY KEY, mtime INTEGER NOT NULL, size INTEGER NOT NULL);
                 INSERT INTO files VALUES ('/n.md', 1, 1);
                 CREATE TABLE chunks (id INTEGER PRIMARY KEY, path TEXT NOT NULL, title TEXT NOT NULL,
                     heading TEXT NOT NULL, line INTEGER NOT NULL, body TEXT NOT NULL, emb BLOB);
                 CREATE INDEX chunks_path ON chunks(path);
                 INSERT INTO chunks VALUES (1, '/n.md', 't', '', 1, 'b', x'0000803F'), (2, '/n.md', 't', '', 2, 'c', NULL);
                 -- Left behind when an older pds rebuilt a version 4 index as version 3.
                 CREATE TABLE embeddings (model TEXT NOT NULL, chunk INTEGER NOT NULL, emb BLOB NOT NULL,
                     PRIMARY KEY (model, chunk));
                 CREATE INDEX embeddings_chunk ON embeddings(chunk);
                 INSERT INTO embeddings VALUES ('bge-small-en-v1.5', 2, x'0000803F'), ('bge-small-en-v1.5', 9, x'0000803F');",
            )
            .unwrap();
        let store = Store::open(&db, "bge-small-en-v1.5").unwrap();
        assert_eq!(store.stats().unwrap(), (1, 2, 1));
        assert_eq!(store.dense(&[1.0], 5).unwrap(), [1]);
        assert_eq!(store.pending_embeddings().unwrap()[0].0, 2);
        drop(store);
        assert_eq!(Store::open(&db, "bge-small-en-v1.5").unwrap().stats().unwrap(), (1, 2, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn notes_in_a_missing_folder_stay_indexed_until_it_is_removed() {
        let dir = std::env::temp_dir().join(format!("pds-test-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (here, away) = (dir.join("here"), dir.join("away"));
        for d in [&here, &away] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("n.md"), "# Note\n\nzebra\n").unwrap();
        }
        let mut store = Store::open(&dir.join("index.db"), "test").unwrap();
        store.sync(&[here.clone(), away.clone()], &[], &[], &Types::default()).unwrap();
        std::fs::remove_dir_all(&away).unwrap();

        let report = store.sync(&[here.clone()], &[], &[away.clone()], &Types::default()).unwrap();
        assert!(!report.changed());
        assert_eq!(store.chunks_under(&[away.clone()]).unwrap().len(), 1);

        assert_eq!(store.sync(&[here], &[], &[], &Types::default()).unwrap().removed, 1);
        assert!(store.chunks_under(&[away]).unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_types_switched_on_are_indexed() {
        let dir = std::env::temp_dir().join(format!("pds-test-types-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let notes = dir.join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("a.md"), "# A\n\nzebra\n").unwrap();
        std::fs::write(notes.join("b.tex"), "\\section{B}\nzebra\n").unwrap();
        std::fs::write(notes.join("c.TXT"), "zebra\n").unwrap();
        std::fs::write(notes.join("big.txt"), "zebra ".repeat(200_000)).unwrap();
        std::fs::write(notes.join("d.pdf"), "zebra\n").unwrap();
        let mut store = Store::open(&dir.join("index.db"), "test").unwrap();

        let report = store.sync(&[notes.clone()], &[], &[], &Types::default()).unwrap();
        assert_eq!(report.added, 1);
        assert_eq!(report.other, BTreeMap::from([("tex", 1), ("txt", 2)]));

        let all = Types::parse("all").unwrap();
        let report = store.sync(&[notes.clone()], &[], &[], &all).unwrap();
        assert_eq!((report.added, report.other.len()), (2, 0), "big.txt is over the size limit");
        assert_eq!(store.chunk(store.lexical("\"b\"", 5).unwrap()[0]).unwrap().heading, "B");

        // Switching a type off takes its files out again.
        assert_eq!(store.sync(&[notes], &[], &[], &Types::default()).unwrap().removed, 2);
        assert_eq!(store.stats().unwrap().0, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
