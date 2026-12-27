//! Which folders to index.
//!
//! `--root` / `PDS_ROOT` win when given. Otherwise the folders come from the
//! roots file, one per line; a line starting with `!` is a path to leave out.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// What a new roots file starts with.
const HEADER: &str = "\
# Folders pds indexes, one per line. A line starting with ! is a path to skip.
";

pub struct Roots {
    pub dirs: Vec<PathBuf>,
    pub excludes: Vec<PathBuf>,
}

pub fn file(home: &Path) -> PathBuf {
    home.join(".config/pds/roots")
}

impl Roots {
    /// The folders given on the command line, or else those in the roots file.
    pub fn load(cli: &[PathBuf], home: &Path) -> Result<Self> {
        let (dirs, excludes) = if cli.is_empty() {
            let path = file(home);
            let (dirs, excludes) = parse(&read(&path)?, home);
            if dirs.is_empty() {
                bail!("no folders to search yet; add one with: pds --add-root <folder>");
            }
            (dirs, excludes)
        } else {
            (cli.to_vec(), Vec::new())
        };
        // A missing folder must be an error, not an empty scan: syncing
        // against it would drop every chunk indexed from it.
        let dirs = dirs
            .iter()
            .map(|d| match d.canonicalize() {
                Ok(c) if c.is_dir() => Ok(c),
                _ => bail!("{} is not a directory (check --root, PDS_ROOT or {})", d.display(), file(home).display()),
            })
            .collect::<Result<Vec<_>>>()?;
        let excludes = excludes.iter().map(|e| e.canonicalize().unwrap_or_else(|_| e.clone())).collect();
        Ok(Roots { dirs, excludes })
    }
}

/// The roots file's text, or just the header if there is no file yet. Any other
/// read error is passed on, so `add` never overwrites a list it could not read.
fn read(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HEADER.to_string()),
        text => text.with_context(|| format!("reading {}", path.display())),
    }
}

/// Append `dir` to the roots file, creating the file if needed.
/// Returns false if it was already listed.
pub fn add(dir: &Path, home: &Path) -> Result<bool> {
    let dir = dir.canonicalize().ok().filter(|d| d.is_dir());
    let Some(dir) = dir else { bail!("--add-root needs an existing folder") };
    let path = file(home);
    let mut text = read(&path)?;
    let listed = parse(&text, home).0.iter().any(|d| d.canonicalize().ok().as_deref() == Some(dir.as_path()));
    if listed {
        return Ok(false);
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("{}\n", dir.display()));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    Ok(true)
}

fn parse(text: &str, home: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut dirs, mut excludes) = (Vec::new(), Vec::new());
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (list, entry) = match line.strip_prefix('!') {
            Some(rest) => (&mut excludes, rest.trim()),
            None => (&mut dirs, line),
        };
        list.push(match entry.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => PathBuf::from(entry),
        });
    }
    (dirs, excludes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_folders_excludes_and_comments() {
        let (dirs, excludes) = parse("# notes\n~/docs\n\n /srv/wiki \n!~/docs/README.md\n", Path::new("/home/me"));
        assert_eq!(dirs, [PathBuf::from("/home/me/docs"), PathBuf::from("/srv/wiki")]);
        assert_eq!(excludes, [PathBuf::from("/home/me/docs/README.md")]);
    }

    #[test]
    fn a_new_roots_file_lists_nothing() {
        let (dirs, excludes) = parse(HEADER, Path::new("/home/me"));
        assert!(dirs.is_empty() && excludes.is_empty());
    }
}
