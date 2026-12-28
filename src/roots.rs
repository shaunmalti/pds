//! Which folders to index.
//!
//! `--root` / `PDS_ROOT` win when given. Otherwise the folders come from the
//! roots file, one per line; a line starting with `!` is a path to leave out.

use std::io::BufRead;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::store::is_skipped;

/// What a new roots file starts with.
const HEADER: &str = "\
# Folders pds indexes, one per line. A line starting with ! is a path to skip.
";

pub struct Roots {
    pub dirs: Vec<PathBuf>,
    pub excludes: Vec<PathBuf>,
    /// Listed folders that are not there now, such as on an unplugged drive.
    pub missing: Vec<PathBuf>,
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
                bail!("no folders to search yet; add one with: pds --add <folder>");
            }
            (dirs, excludes)
        } else {
            (cli.to_vec(), Vec::new())
        };
        // A missing folder on the list may just be unplugged, so it is set
        // aside. One named for this run is more likely a typo.
        let (dirs, missing): (Vec<_>, Vec<_>) = dirs.iter().map(|d| resolve(d)).partition(|d| d.is_dir());
        if let (false, Some(dir)) = (cli.is_empty(), missing.first()) {
            bail!("{} is not a folder (check --root or PDS_ROOT)", dir.display());
        }
        let excludes = excludes.iter().map(|e| resolve(e)).collect();
        Ok(Roots { dirs, excludes, missing })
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

/// Whether the roots file has any folders, there now or not.
pub fn any_listed(home: &Path) -> Result<bool> {
    Ok(!parse(&read(&file(home))?, home).0.is_empty())
}

/// Ask where the notes are, until the answer is a folder. `suggested` is used
/// for an empty answer. None means there was no answer.
pub fn ask(input: &mut impl BufRead, suggested: Option<&Path>, home: &Path) -> Result<Option<PathBuf>> {
    eprintln!("pds doesn't know where your notes are yet.");
    loop {
        match suggested {
            Some(dir) => eprint!("Which folder are they in? [{}] ", dir.display()),
            None => eprint!("Which folder are they in? "),
        }
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            eprintln!();
            return Ok(None);
        }
        let answer = line.trim();
        if answer.is_empty() {
            return Ok(suggested.map(Path::to_path_buf));
        }
        // A folder dragged into the terminal arrives quoted or escaped.
        let unquoted = ['\'', '"'].iter().find_map(|q| answer.strip_prefix(*q)?.strip_suffix(*q));
        let path = match unquoted {
            Some(inner) => inner.to_string(),
            None => answer.replace("\\ ", " "),
        };
        let dir = match path.strip_prefix('~') {
            Some("") => home.to_path_buf(),
            Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
            _ => PathBuf::from(&path),
        };
        if dir.is_dir() {
            return Ok(Some(dir));
        }
        eprintln!("{path} is not a folder. Try again, or press Ctrl-C to stop.");
    }
}

/// What `add` did with one folder.
#[derive(Debug, PartialEq)]
pub enum Added {
    New(PathBuf),
    /// Already searched, as this listed folder or a subfolder of it.
    Covered { dir: PathBuf, by: PathBuf },
}

/// Append folders to the roots file, creating the file if needed. Nothing is
/// written unless every folder exists.
pub fn add(dirs: &[PathBuf], home: &Path) -> Result<Vec<Added>> {
    let path = file(home);
    let mut text = read(&path)?;
    let (listed, excludes) = parse(&text, home);
    let mut listed: Vec<PathBuf> = listed.iter().map(|d| resolve(d)).collect();
    let excludes: Vec<PathBuf> = excludes.iter().map(|e| resolve(e)).collect();
    let mut out = Vec::new();
    for given in dirs {
        let dir = resolve(given);
        if !dir.is_dir() {
            bail!("{} is not a folder", given.display());
        }
        if let Some(by) = listed.iter().find(|root| covers(root, &dir, &excludes)) {
            out.push(Added::Covered { by: by.clone(), dir });
            continue;
        }
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&format!("{}\n", dir.display()));
        listed.push(dir.clone());
        out.push(Added::New(dir));
    }
    if out.iter().any(|a| matches!(a, Added::New(_))) {
        write(&path, &text)?;
    }
    Ok(out)
}

/// Take folders off the roots file, leaving its other lines as they are. The
/// folders need not exist any more. Returns how many folders are still listed.
pub fn remove(dirs: &[PathBuf], home: &Path) -> Result<usize> {
    let path = file(home);
    let mut text = read(&path)?;
    for given in dirs {
        let dir = resolve(given);
        let is_dir = |line: &str| parse(line, home).0.iter().any(|d| resolve(d) == dir);
        let kept: String = text.split_inclusive('\n').filter(|l| !is_dir(l)).collect();
        if kept == text {
            bail!("{} is not one of your folders (see pds --folders)", given.display());
        }
        text = kept;
    }
    write(&path, &text)?;
    Ok(parse(&text, home).0.len())
}

/// Whether scanning `root` already reaches the files in `dir`.
fn covers(root: &Path, dir: &Path, excludes: &[PathBuf]) -> bool {
    let Ok(rel) = dir.strip_prefix(root) else { return false };
    !rel.iter().any(is_skipped) && !excludes.iter().any(|x| x != root && x.starts_with(root) && dir.starts_with(x))
}

/// Absolute path with symlinks resolved, as far as the path still exists.
fn resolve(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    for dir in path.ancestors() {
        if let (Ok(real), Ok(rest)) = (dir.canonicalize(), path.strip_prefix(dir)) {
            // Joining an empty rest would add a trailing slash.
            return if rest.as_os_str().is_empty() { real } else { real.join(rest) };
        }
    }
    path
}

fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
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

    /// A home folder with `notes/work/deep` and `notes/.git` in it.
    fn temp_home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("pds-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for d in ["notes/work/deep", "notes/.git", "wiki"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        home.canonicalize().unwrap()
    }

    #[test]
    fn add_skips_folders_already_covered() {
        let home = temp_home("add");
        let (notes, deep, hidden) = (home.join("notes"), home.join("notes/work/deep"), home.join("notes/.git"));
        let covered = |dir: &Path| Added::Covered { dir: dir.to_path_buf(), by: notes.clone() };
        assert_eq!(
            add(&[notes.clone(), deep.clone(), notes.clone(), hidden.clone()], &home).unwrap(),
            [Added::New(notes.clone()), covered(&deep), covered(&notes), Added::New(hidden)]
        );
        // An excluded subfolder is not covered, so it can be added.
        std::fs::write(file(&home), "~/notes\n!~/notes/work\n").unwrap();
        assert_eq!(add(&[deep.clone()], &home).unwrap(), [Added::New(deep)]);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn ask_repeats_until_it_gets_a_folder() {
        let home = temp_home("ask");
        std::fs::create_dir_all(home.join("my notes")).unwrap();
        let answer = |text: &str, suggested| ask(&mut text.as_bytes(), suggested, &home).unwrap();
        let notes = home.join("my notes");
        assert_eq!(answer("nope\n~/my notes\n", None), Some(notes.clone()));
        assert_eq!(answer("~/my\\ notes \n", None), Some(notes.clone()));
        assert_eq!(answer(&format!("'{}'\n", notes.display()), None), Some(notes.clone()));
        assert_eq!(answer("\n", Some(&notes)), Some(notes.clone()));
        assert_eq!(answer("\n", None), None);
        assert_eq!(answer("", Some(&home)), None);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn add_writes_nothing_if_any_folder_is_missing() {
        let home = temp_home("missing");
        assert!(add(&[home.join("notes"), home.join("nope")], &home).is_err());
        assert!(!file(&home).exists());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_missing_folder_is_set_aside_unless_named_for_this_run() {
        let home = temp_home("unplugged");
        add(&[home.join("notes"), home.join("wiki")], &home).unwrap();
        std::fs::remove_dir(home.join("wiki")).unwrap();
        let roots = Roots::load(&[], &home).unwrap();
        assert_eq!((roots.dirs, roots.missing), (vec![home.join("notes")], vec![home.join("wiki")]));
        assert!(Roots::load(&[home.join("wiki")], &home).is_err());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn remove_keeps_other_lines_and_handles_deleted_folders() {
        let home = temp_home("remove");
        add(&[home.join("wiki")], &home).unwrap();
        std::fs::write(file(&home), "# mine\n~/notes\n~/gone\n!~/notes/work\n").unwrap();
        assert_eq!(remove(&[home.join("gone")], &home).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(file(&home)).unwrap(), "# mine\n~/notes\n!~/notes/work\n");
        assert!(remove(&[home.join("wiki")], &home).is_err());
        std::fs::remove_dir_all(home).unwrap();
    }
}
