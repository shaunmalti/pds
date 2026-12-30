//! pds: hybrid search over folders of notes: Markdown, and other text formats.
//!
//! Keyword search (SQLite FTS5, BM25) and meaning search (embeddings
//! from a small local model) are run separately and merged with reciprocal rank fusion.

mod chunk;
mod mcp;
mod model;
mod roots;
mod store;
mod types;

use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use fastembed::{TextEmbedding, TextInitOptions};

use model::Model;
use roots::{Added, Roots};
use store::Store;
use types::Types;

/// Padded tokens per embedding batch (batch size × longest input).
const BATCH_TOKENS: usize = 512;
/// Candidates taken from each ranker before fusion.
const CANDIDATES: usize = 50;
/// Reciprocal rank fusion constant.
const RRF_K: f64 = 60.0;
/// At most this many results from one document.
const PER_DOC: usize = 2;

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "how", "i",
    "if", "in", "is", "it", "me", "my", "of", "on", "or", "should", "the", "to", "what", "when",
    "where", "which", "why", "with", "you",
];

#[derive(Parser)]
#[command(version, about = "Hybrid keyword + meaning search over your notes: Markdown, LaTeX and other text files")]
struct Cli {
    /// What to search for
    query: Vec<String>,
    /// Number of results
    #[arg(short, long, default_value_t = 8)]
    num: usize,
    /// Keyword (BM25) search only; instant, never loads the model
    #[arg(short, long, conflicts_with = "sem")]
    lex: bool,
    /// Meaning (embedding) search only
    #[arg(short, long)]
    sem: bool,
    /// Print only absolute `path:line` per result, for editors and fzf
    #[arg(short, long)]
    paths: bool,
    /// Print results as Alfred Script Filter JSON
    #[arg(long, conflicts_with = "paths")]
    alfred: bool,
    /// Print results as JSON, with the full text of each section
    #[arg(long, conflicts_with_all = ["paths", "alfred"])]
    json: bool,
    /// Run as an MCP server on stdin and stdout, so an AI assistant can search
    /// your notes
    #[arg(long, conflicts_with_all = ["query", "num", "lex", "sem", "paths", "alfred", "json", "model", "types", "index", "rebuild", "add", "remove", "folders"])]
    mcp: bool,
    /// Choose the kinds of file to search, as in `--types md,tex`. Lists the
    /// kinds if none is named
    #[arg(long, value_name = "LIST", num_args = 0..=1, conflicts_with_all = ["query", "add", "remove", "folders", "model"])]
    types: Option<Option<String>>,
    /// Switch to another model for searching by meaning. Lists the models if
    /// none is named
    #[arg(long, value_name = "NAME", num_args = 0..=1, conflicts_with_all = ["query", "add", "remove", "folders", "lex"])]
    model: Option<Option<String>>,
    /// Sync the index and embed any new chunks, then exit
    #[arg(long)]
    index: bool,
    /// Drop and rebuild the whole index
    #[arg(long)]
    rebuild: bool,
    /// No progress output
    #[arg(short, long)]
    quiet: bool,
    /// Folder of notes to search; repeat for several. Defaults to the
    /// folders in ~/.config/pds/roots
    #[arg(long, env = "PDS_ROOT", value_delimiter = ':')]
    root: Vec<PathBuf>,
    /// Add folders, with all their subfolders, and index them. Adds the
    /// current folder if none is named
    #[arg(short, long, alias = "add-root", value_name = "FOLDER", num_args = 0.., conflicts_with_all = ["root", "query"])]
    add: Option<Vec<PathBuf>>,
    /// Stop searching these folders. The files themselves are not touched
    #[arg(long, value_name = "FOLDER", num_args = 1.., conflicts_with_all = ["root", "query", "add"])]
    remove: Option<Vec<PathBuf>>,
    /// List your folders and how many notes each has
    #[arg(long, conflicts_with_all = ["query", "add", "remove"])]
    folders: bool,
    /// Index location
    #[arg(long, env = "PDS_DB", default_value_os_t = home().join(".cache/pds/index.db"))]
    db: PathBuf,
}

fn notes(n: usize) -> String {
    match n {
        0 => "no notes found".to_string(),
        1 => "1 note".to_string(),
        n => format!("{n} notes"),
    }
}

/// Which of the two searches to run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Both,
    Keyword,
    Meaning,
}

/// The file types for this run. PDS_TYPES is for one run, like PDS_ROOT.
fn current_types() -> Result<Types> {
    match std::env::var("PDS_TYPES") {
        Ok(list) if !list.trim().is_empty() => Types::parse(&list).context("PDS_TYPES"),
        _ => types::load(&home()),
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Loads the embedding model on first use, so keyword-only runs stay instant.
struct Embedder {
    spec: &'static Model,
    model: Option<TextEmbedding>,
    quiet: bool,
}

impl Embedder {
    fn new(spec: &'static Model, quiet: bool) -> Self {
        Embedder { spec, model: None, quiet }
    }

    fn get(&mut self) -> Result<&mut TextEmbedding> {
        if self.model.is_none() {
            let opts = TextInitOptions::new(self.spec.kind.clone())
                .with_max_length(self.spec.max_tokens)
                .with_cache_dir(home().join(".cache/pds/models"))
                .with_show_download_progress(!self.quiet && std::io::stderr().is_terminal());
            self.model = Some(TextEmbedding::try_new(opts)?);
        }
        Ok(self.model.as_mut().unwrap())
    }

    /// Token count after truncation, used to size batches.
    fn tokens(&mut self, text: &str) -> Result<usize> {
        let enc = self.get()?.tokenizer.encode(text, true).map_err(anyhow::Error::msg)?;
        Ok(enc.len())
    }

    /// Embed `texts` as a single batch, returning unit-length vectors.
    fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let mut vecs = self.get()?.embed(texts, Some(texts.len().max(1)))?;
        for v in &mut vecs {
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            v.iter_mut().for_each(|x| *x /= norm);
        }
        Ok(vecs)
    }

    fn embed_query(&mut self, query: &str) -> Result<Vec<f32>> {
        let text = format!("{}{query}", self.spec.query_prefix);
        self.embed(&[text])?.pop().context("the model returned nothing")
    }

    /// Download the model if needed, and test that it can do the job: vectors
    /// of the expected size, and a question nearer its answer than other text.
    fn check(&mut self) -> Result<()> {
        let size = TextEmbedding::get_model_info(&self.spec.kind)?.dim;
        let query = self.embed_query("how often should I change my passwords")?;
        let mut scores = Vec::new();
        for note in ["Replace credentials every ninety days.", "Let the dough rise overnight in the fridge."] {
            let text = format!("{}{note}", self.spec.passage_prefix);
            let v = self.embed(&[text])?.pop().context("the model returned nothing")?;
            ensure!(v.len() == size && query.len() == size, "expected vectors of {size} numbers, got {}", v.len());
            scores.push(v.iter().zip(&query).map(|(a, b)| a * b).sum::<f32>());
        }
        ensure!(scores[0] > scores[1], "it does not tell related text from unrelated text");
        Ok(())
    }
}

fn embed_pending(store: &mut Store, embedder: &mut Embedder, quiet: bool) -> Result<usize> {
    let pending = store.pending_embeddings()?;
    if pending.is_empty() {
        return Ok(0);
    }
    if !quiet {
        eprintln!("pds: embedding {} chunks…", pending.len());
    }
    // Sort by token count so each batch pads little, then cap the padded
    // tokens per batch. Peak memory grows steeply with batch × length (one
    // 32 × 512 batch needs tens of GB), so this bound is what keeps it near 1 GB.
    let mut sized: Vec<(usize, i64, String)> = Vec::with_capacity(pending.len());
    for (id, text) in pending {
        let text = format!("{}{text}", embedder.spec.passage_prefix);
        sized.push((embedder.tokens(&text)?, id, text));
    }
    sized.sort_by_key(|(n, _, _)| *n);
    let total = sized.len();
    let tty = std::io::stderr().is_terminal();
    let mut start = 0;
    while start < total {
        let mut end = start + 1;
        while end < total && (end - start + 1) * sized[end].0 <= BATCH_TOKENS {
            end += 1;
        }
        let texts: Vec<String> = sized[start..end].iter().map(|(_, _, t)| t.clone()).collect();
        let vecs = embedder.embed(&texts)?;
        let items: Vec<(i64, Vec<f32>)> = sized[start..end].iter().map(|(_, id, _)| *id).zip(vecs).collect();
        store.save_embeddings(&items)?;
        start = end;
        // In place on a terminal; one line per batch when piped, so a log
        // can be tailed for progress (the Alfred workflow does).
        if !quiet && tty {
            eprint!("\rpds: embedded {end}/{total} chunks");
        } else if !quiet {
            eprintln!("pds: embedded {end}/{total} chunks");
        }
    }
    if !quiet && tty {
        eprintln!();
    }
    Ok(total)
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let alfred = cli.alfred;
    match run(cli) {
        // Alfred shows only stdout, so an error has to be a result there.
        Err(e) if alfred => {
            println!(r#"{{"items":[{{"title":{},"valid":false}}]}}"#, json(&format!("{e:#}")));
            Ok(())
        }
        result => result,
    }
}

fn run(mut cli: Cli) -> Result<()> {
    let mut added = Vec::new();
    if let Some(dirs) = &mut cli.add {
        if dirs.is_empty() {
            let here = std::env::current_dir()?;
            if home().canonicalize().is_ok_and(|h| h == here) {
                bail!("this is your home folder; go to your notes first, or name a folder: pds --add <folder>");
            }
            dirs.push(here);
        }
        added = roots::add(dirs, &home())?;
        cli.index = true;
    }
    if let Some(dirs) = &cli.remove {
        let left = roots::remove(dirs, &home())?;
        if !cli.quiet {
            for dir in dirs {
                eprintln!("pds: removed {}", dir.display());
            }
        }
        if left == 0 {
            return Ok(());
        }
        cli.index = true;
    }
    // PDS_MODEL is for one run, like PDS_ROOT and PDS_DB.
    let current = match std::env::var("PDS_MODEL") {
        Ok(name) if !name.trim().is_empty() => model::find(&name).context("PDS_MODEL")?,
        _ => match model::load(&home()) {
            // Naming a model must work even when the saved one is no good.
            Err(_) if matches!(cli.model, Some(Some(_))) => &model::MODELS[0],
            saved => saved?,
        },
    };
    let mut embedder = Embedder::new(current, cli.quiet);
    match &cli.model {
        Some(None) => {
            for m in model::MODELS {
                let mark = if m.name == current.name { '*' } else { ' ' };
                println!("{mark} {:<22} {:>3} MB  {}", m.name, m.download_mb, m.about);
            }
            return Ok(());
        }
        Some(Some(name)) => {
            embedder.spec = model::find(name)?;
            if !cli.quiet {
                eprintln!("pds: checking {} (a {} MB download the first time)…", embedder.spec.name, embedder.spec.download_mb);
            }
            embedder.check().with_context(|| format!("cannot use {}; the model has not been changed", embedder.spec.name))?;
            model::save(embedder.spec, &home())?;
            if !cli.quiet {
                eprintln!("pds: now using {}", embedder.spec.name);
            }
            cli.index = true;
        }
        None => {}
    }
    let mut types = match current_types() {
        // Naming the types must work even when the saved ones are no good.
        Err(_) if matches!(cli.types, Some(Some(_))) => Types::default(),
        types => types?,
    };
    match &cli.types {
        Some(None) => {
            for t in types::TYPES {
                let mark = if types.has(t) { '*' } else { ' ' };
                let extensions: Vec<String> = t.extensions.iter().map(|e| format!(".{e}")).collect();
                println!("{mark} {:<4} {:<32} {}", t.name, extensions.join(" "), t.about);
            }
            return Ok(());
        }
        Some(Some(list)) => {
            types = Types::parse(list)?;
            types::save(&types, &home())?;
            if !cli.quiet {
                eprintln!("pds: now searching these file types: {}", types.names());
            }
            cli.index = true;
        }
        None => {}
    }
    if cli.mcp {
        // The folders and file types are read again for each search, so a
        // change made while the server runs is not undone by its next sync.
        return mcp::serve(std::io::stdin().lock(), std::io::stdout().lock(), |request| {
            let roots = Roots::load(&cli.root, &home())?;
            let mut store = Store::open(&cli.db, embedder.spec.name)?;
            let report = store.sync(&roots.dirs, &roots.excludes, &roots.missing, &current_types()?)?;
            let away: Vec<PathBuf> = roots.missing.iter().chain(&report.unreadable).cloned().collect();
            let rows = search(&mut store, &mut embedder, &request.query, request.mode, request.limit, &away, cli.quiet)?;
            Ok(mcp_text(&rows))
        });
    }
    // Ask a new user for their folder, but only where someone can answer.
    // `-q` marks runs that nobody is watching, such as the shell helpers'.
    let can_ask = std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && !cli.quiet && !cli.alfred;
    let needs_folder = cli.root.is_empty() && cli.model.is_none() && cli.types.is_none() && !cli.folders;
    if can_ask && needs_folder && !roots::any_listed(&home())? {
        // The home folder holds far more than notes, so never suggest it.
        let real_home = home().canonicalize().ok();
        let here = std::env::current_dir().ok().filter(|d| d.parent().is_some() && Some(d) != real_home.as_ref());
        if let Some(dir) = roots::ask(&mut std::io::stdin().lock(), here.as_deref(), &home())? {
            added = roots::add(&[dir], &home())?;
        }
    }
    let roots = match Roots::load(&cli.root, &home()) {
        // The switch itself worked; there is just nothing to index yet.
        Err(e) if matches!(cli.model, Some(Some(_))) || cli.types.is_some() => {
            eprintln!("pds: {e:#}");
            return Ok(());
        }
        roots => roots?,
    };
    let mut store = Store::open(&cli.db, embedder.spec.name)?;
    if cli.rebuild {
        store.reset()?;
        store = Store::open(&cli.db, embedder.spec.name)?;
    }
    if !cli.quiet && !cli.folders {
        for dir in &roots.missing {
            eprintln!("pds: skipping {0} (not found; if it is gone for good: pds --remove '{0}')", dir.display());
        }
    }
    let report = store.sync(&roots.dirs, &roots.excludes, &roots.missing, &types)?;
    if report.changed() && !cli.quiet {
        eprintln!(
            "pds: indexed {} new, {} changed, {} removed",
            report.added, report.updated, report.removed
        );
    }
    if cli.folders {
        for dir in &roots.dirs {
            println!("{}  ({})", dir.display(), notes(store.files_under(dir)?));
        }
        for dir in &roots.missing {
            println!("{}  (not found)", dir.display());
        }
        return Ok(());
    }
    if (cli.index || !added.is_empty()) && !cli.quiet {
        for a in &added {
            match a {
                Added::New(dir) => eprintln!("pds: added {} ({})", dir.display(), notes(store.files_under(dir)?)),
                Added::Covered { dir, by } if dir == by => eprintln!("pds: {} is already added", dir.display()),
                Added::Covered { dir, by } => {
                    eprintln!("pds: {} is already searched, as part of {}", dir.display(), by.display())
                }
            }
        }
        for dir in &report.unreadable {
            eprintln!("pds: skipped {} (permission denied)", dir.display());
        }
        // Someone adding a folder of LaTeX or Org notes should learn that pds
        // can read them, and how to switch that on.
        if !added.is_empty() && !report.other.is_empty() {
            let found: Vec<String> = report.other.iter().map(|(name, n)| format!("{n} {name}")).collect();
            let names: Vec<&str> = report.other.keys().copied().collect();
            eprintln!(
                "pds: also found files that are not searched ({}); to search them too: pds --types {},{}",
                found.join(", "),
                types.names(),
                names.join(",")
            );
        }
    }
    let query = cli.query.join(" ");

    if cli.alfred && query.trim().is_empty() {
        println!(r#"{{"items":[{{"title":"Search your notes…","valid":false}}]}}"#);
        return Ok(());
    }
    if cli.index || cli.rebuild || query.trim().is_empty() {
        embed_pending(&mut store, &mut embedder, cli.quiet)?;
        if !cli.quiet {
            let (files, chunks, embedded) = store.stats()?;
            let from = match roots.dirs.as_slice() {
                [one] => one.display().to_string(),
                many => format!("{} folders", many.len()),
            };
            eprintln!("pds: {files} files, {chunks} chunks ({embedded} embedded) from {from}");
            if query.trim().is_empty() && !cli.index && !cli.rebuild {
                eprintln!("usage: pds <query>   (pds --help for options)");
            }
        }
        return Ok(());
    }

    let terms = query_terms(&query);
    let mode = match (cli.lex, cli.sem) {
        (true, _) => Mode::Keyword,
        (_, true) => Mode::Meaning,
        _ => Mode::Both,
    };
    let away: Vec<PathBuf> = roots.missing.iter().chain(&report.unreadable).cloned().collect();
    let rows = search(&mut store, &mut embedder, &query, mode, cli.num, &away, cli.quiet)?;
    if cli.json {
        println!("{}", results_json(&rows));
    } else if cli.alfred {
        let mut items: Vec<String> = rows.iter().map(|row| alfred_item(row, &roots.dirs, &terms)).collect();
        if items.is_empty() {
            items.push(r#"{"title":"No matches","valid":false}"#.to_string());
        }
        println!(r#"{{"items":[{}]}}"#, items.join(","));
    } else {
        let color = !cli.paths && std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        for (i, row) in rows.iter().enumerate() {
            if cli.paths {
                println!("{}:{}", row.path, row.line);
            } else {
                print_hit(i + 1, row, &roots.dirs, &terms, color);
            }
        }
        if rows.is_empty() && !cli.quiet {
            eprintln!("pds: no matches");
        }
    }
    Ok(())
}

/// The best `num` sections for `query`, best first. Notes under `away`
/// cannot be opened now, so they are left out.
fn search(
    store: &mut Store,
    embedder: &mut Embedder,
    query: &str,
    mode: Mode,
    num: usize,
    away: &[PathBuf],
    quiet: bool,
) -> Result<Vec<store::ChunkRow>> {
    let terms = query_terms(query);
    // Fetch as many extra candidates as there are hidden chunks, so they do
    // not crowd out the rest.
    let hidden = store.chunks_under(away)?;
    let limit = CANDIDATES + hidden.len();
    let mut rankings: Vec<Vec<i64>> = Vec::new();
    if mode != Mode::Meaning && !terms.is_empty() {
        let fts = terms.iter().map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(" OR ");
        rankings.push(store.lexical(&fts, limit)?);
    }
    if mode != Mode::Keyword {
        embed_pending(store, embedder, quiet)?;
        let q = embedder.embed_query(query)?;
        rankings.push(store.dense(&q, limit)?);
    }
    for ranking in &mut rankings {
        ranking.retain(|id| !hidden.contains(id));
        ranking.truncate(CANDIDATES);
    }
    let mut per_doc: HashMap<String, usize> = HashMap::new();
    let mut sections: HashSet<(String, String)> = HashSet::new();
    let mut rows = Vec::new();
    for id in fuse(&rankings) {
        if rows.len() >= num {
            break;
        }
        let row = store.chunk(id)?;
        // Overlapping windows of one long section count once.
        if !sections.insert((row.path.clone(), row.heading.clone())) {
            continue;
        }
        let seen = per_doc.entry(row.path.clone()).or_default();
        if *seen >= PER_DOC {
            continue;
        }
        *seen += 1;
        rows.push(row);
    }
    Ok(rows)
}

/// Results as a JSON array, best first. `text` is the whole section, or one
/// window of a long one, so a program need not open the file to read it.
fn results_json(rows: &[store::ChunkRow]) -> String {
    let items: Vec<serde_json::Value> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            serde_json::json!({
                "rank": i + 1,
                "title": row.title,
                "heading": row.heading,
                "path": row.path,
                "line": row.line,
                "text": row.body,
            })
        })
        .collect();
    serde_json::Value::Array(items).to_string()
}

/// Results as the text an AI assistant reads: where each section is, then
/// all of its text.
fn mcp_text(rows: &[store::ChunkRow]) -> String {
    if rows.is_empty() {
        return "No matches.".to_string();
    }
    let hits: Vec<String> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let location = if row.heading.is_empty() {
                row.title.clone()
            } else {
                format!("{} › {}", row.title, row.heading)
            };
            format!("{}. {location}\n{}:{}\n\n{}", i + 1, row.path, row.line, row.body)
        })
        .collect();
    hits.join("\n\n---\n\n")
}

/// A path as shown in results: relative to its root, and prefixed with the
/// root's folder name when several folders are indexed.
fn shown_path(path: &str, roots: &[PathBuf]) -> String {
    for root in roots {
        if let Ok(rel) = Path::new(path).strip_prefix(root) {
            let rel = rel.to_string_lossy();
            return match root.file_name() {
                Some(name) if roots.len() > 1 => format!("{}/{rel}", name.to_string_lossy()),
                _ => rel.into_owned(),
            };
        }
    }
    path.to_string()
}

/// One Alfred Script Filter result. Enter passes `path:line` on to the
/// workflow; Cmd+Enter passes the folder; Shift previews the file.
fn alfred_item(row: &store::ChunkRow, roots: &[PathBuf], terms: &[String]) -> String {
    let file = Path::new(&row.path);
    let folder = file.parent().unwrap_or(file);
    let title = if row.heading.is_empty() {
        row.title.clone()
    } else {
        format!("{} › {}", row.title, row.heading)
    };
    let snippet = snippet(&row.body, terms).into_iter().next().unwrap_or_default();
    format!(
        r#"{{"title":{},"subtitle":{},"arg":{},"quicklookurl":{},"mods":{{"cmd":{{"arg":{},"subtitle":"Open folder in Finder"}}}}}}"#,
        json(&title),
        json(&format!("{}:{}  ·  {snippet}", shown_path(&row.path, roots), row.line)),
        json(&format!("{}:{}", file.display(), row.line)),
        json(&file.to_string_lossy()),
        json(&folder.to_string_lossy()),
    )
}

/// A JSON string literal.
fn json(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Lower-cased alphanumeric words, minus stopwords (unless that leaves nothing).
fn query_terms(query: &str) -> Vec<String> {
    let words: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let content: Vec<String> = words
        .iter()
        .filter(|w| !STOPWORDS.contains(&w.as_str()))
        .cloned()
        .collect();
    let mut out = if content.is_empty() { words } else { content };
    out.dedup();
    out
}

/// Reciprocal rank fusion: score(d) = Σ_r 1 / (k + rank_r(d)), ranks from 1.
fn fuse(rankings: &[Vec<i64>]) -> Vec<i64> {
    let mut scores: HashMap<i64, f64> = HashMap::new();
    for ranking in rankings {
        for (i, id) in ranking.iter().enumerate() {
            *scores.entry(*id).or_default() += 1.0 / (RRF_K + i as f64 + 1.0);
        }
    }
    let mut ids: Vec<(i64, f64)> = scores.into_iter().collect();
    ids.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    ids.into_iter().map(|(id, _)| id).collect()
}

/// A rough stem for highlighting: the first five characters of a term, so
/// "fusion" also lights up "fused" and "fuse".
fn stem(term: &str) -> String {
    term.chars().take(5).collect()
}

fn line_hits(line: &str, stems: &[String]) -> usize {
    let lower = line.to_lowercase();
    stems.iter().filter(|s| lower.contains(s.as_str())).count()
}

/// The two lines with the most query terms, in document order.
fn snippet(body: &str, terms: &[String]) -> Vec<String> {
    let stems: Vec<String> = terms.iter().map(|t| stem(t)).collect();
    let lines: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("```") && *l != "$$")
        .collect();
    let mut ranked: Vec<(usize, usize)> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| (i, line_hits(l, &stems)))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut pick: Vec<usize> = ranked.iter().take(2).map(|(i, _)| *i).collect();
    pick.sort();
    pick.into_iter().map(|i| clip(lines[i], &stems, 150)).collect()
}

/// Shorten a line to about `width` characters, centred on the first hit.
fn clip(line: &str, stems: &[String], width: usize) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= width {
        return line.to_string();
    }
    let lower = line.to_lowercase();
    let hit_byte = stems.iter().filter_map(|s| lower.find(s.as_str())).min().unwrap_or(0);
    let hit = lower[..hit_byte.min(lower.len())].chars().count();
    let start = hit.saturating_sub(width / 3).min(chars.len() - width);
    let mut out: String = chars[start..start + width].iter().collect();
    if start > 0 {
        out = format!("…{out}");
    }
    if start + width < chars.len() {
        out.push('…');
    }
    out
}

fn highlight(text: &str, stems: &[String]) -> String {
    text.split(' ')
        .map(|w| {
            if line_hits(w, stems) > 0 {
                format!("\x1b[1;33m{w}\x1b[0m")
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// An OSC 8 terminal hyperlink from `text` to a local file or folder.
fn link(target: &Path, text: &str) -> String {
    let mut url = String::from("file://");
    for b in target.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

fn print_hit(rank: usize, row: &store::ChunkRow, roots: &[PathBuf], terms: &[String], color: bool) {
    let shown = shown_path(&row.path, roots);
    let stems: Vec<String> = terms.iter().map(|t| stem(t)).collect();
    let location = if row.heading.is_empty() {
        row.title.clone()
    } else {
        format!("{} › {}", row.title, row.heading)
    };
    if color {
        // Cmd-click in iTerm2: the folder part opens the topic folder in
        // Finder, the file name opens the document.
        let file = Path::new(&row.path);
        let (dir, name) = match shown.rsplit_once('/') {
            Some((dir, name)) => (format!("{dir}/"), name),
            None => (String::new(), shown.as_str()),
        };
        let dir_link = match file.parent() {
            Some(parent) if !dir.is_empty() => link(parent, &dir),
            _ => String::new(),
        };
        println!("\x1b[1m{rank:>2}  {location}\x1b[0m");
        println!("    \x1b[36m{dir_link}{}:{}\x1b[0m", link(file, name), row.line);
    } else {
        println!("{rank:>2}  {location}");
        println!("    {shown}:{}", row.line);
    }
    for line in snippet(&row.body, terms) {
        if color {
            println!("    \x1b[2m│\x1b[0m {}", highlight(&line, &stems));
        } else {
            println!("    │ {line}");
        }
    }
    println!();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rrf_matches_worked_example() {
        // BM25: A, B, C. Dense: C, A, D. Expected fused order: A, C, B, D.
        let (a, b, c, d) = (1, 2, 3, 4);
        assert_eq!(fuse(&[vec![a, b, c], vec![c, a, d]]), vec![a, c, b, d]);
    }

    #[test]
    fn query_terms_drop_stopwords() {
        assert_eq!(query_terms("How do I tell if a score is real?"), vec!["tell", "score", "real"]);
        assert_eq!(query_terms("the"), vec!["the"]);
    }

    #[test]
    fn json_escapes_quotes_backslashes_and_controls() {
        assert_eq!(json("a \"b\" \\ c\nd"), r#""a \"b\" \\ c\u000ad""#);
    }

    #[test]
    fn shown_path_names_the_root_only_among_several() {
        let (a, b) = (PathBuf::from("/x/notes"), PathBuf::from("/y/wiki"));
        assert_eq!(shown_path("/x/notes/ml/rrf.md", &[a.clone()]), "ml/rrf.md");
        assert_eq!(shown_path("/y/wiki/rrf.md", &[a, b]), "wiki/rrf.md");
    }

    #[test]
    fn clip_centres_on_hit() {
        let line = format!("{} needle {}", "x".repeat(200), "y".repeat(200));
        let out = clip(&line, &["needl".to_string()], 60);
        assert!(out.contains("needle"));
        assert!(out.starts_with('…') && out.ends_with('…'));
    }

    fn row(heading: &str) -> store::ChunkRow {
        store::ChunkRow {
            path: "/notes/keys.md".to_string(),
            title: "Keys".to_string(),
            heading: heading.to_string(),
            line: 4,
            body: "Say \"rotate\".\nEvery ninety days.".to_string(),
        }
    }

    #[test]
    fn results_json_is_valid_and_keeps_the_whole_text() {
        let parsed: serde_json::Value = serde_json::from_str(&results_json(&[row("Rotation")])).unwrap();
        assert_eq!(parsed[0]["rank"], 1);
        assert_eq!(parsed[0]["path"], "/notes/keys.md");
        assert_eq!(parsed[0]["line"], 4);
        assert_eq!(parsed[0]["text"], "Say \"rotate\".\nEvery ninety days.");
        assert_eq!(results_json(&[]), "[]");
    }

    #[test]
    fn mcp_text_gives_each_section_its_place_and_text() {
        let text = mcp_text(&[row("Rotation"), row("")]);
        assert!(text.starts_with("1. Keys › Rotation\n/notes/keys.md:4\n\nSay \"rotate\"."));
        assert!(text.contains("\n\n---\n\n2. Keys\n/notes/keys.md:4\n"));
        assert_eq!(mcp_text(&[]), "No matches.");
    }
}
