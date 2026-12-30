//! Which kinds of file pds indexes.
//!
//! Only Markdown is on by default. The rest are opt-in with `pds --types`,
//! because a folder can hold other text that is not notes, and because a note
//! kept in two formats would otherwise show up twice.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// How a file is split into sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Latex,
    Rst,
    Org,
    Text,
}

pub struct Type {
    /// The name users type.
    pub name: &'static str,
    pub kind: Kind,
    /// Lower-case file extensions, without the dot.
    pub extensions: &'static [&'static str],
    pub about: &'static str,
}

/// The first is the default.
pub const TYPES: &[Type] = &[
    Type { name: "md", kind: Kind::Markdown, extensions: &["md", "markdown", "mdx", "qmd", "rmd"], about: "Markdown" },
    Type { name: "tex", kind: Kind::Latex, extensions: &["tex"], about: "LaTeX" },
    Type { name: "rst", kind: Kind::Rst, extensions: &["rst"], about: "reStructuredText" },
    Type { name: "org", kind: Kind::Org, extensions: &["org"], about: "Org mode" },
    Type { name: "txt", kind: Kind::Text, extensions: &["txt", "text"], about: "plain text, up to 1 MB a file" },
];

/// The type of a file, going by its extension, whether or not it is switched on.
pub fn of(path: &Path) -> Option<&'static Type> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    TYPES.iter().find(|t| t.extensions.contains(&ext.as_str()))
}

/// The types that are switched on, in the order of `TYPES`.
#[derive(Debug, Clone, PartialEq)]
pub struct Types(Vec<Kind>);

impl Default for Types {
    fn default() -> Self {
        Types(vec![TYPES[0].kind])
    }
}

impl Types {
    /// From a list such as `md,tex` or `.md .tex`. `all` means every type.
    pub fn parse(list: &str) -> Result<Self> {
        let mut kinds = Vec::new();
        for word in list.split(|c: char| c == ',' || c.is_whitespace()).filter(|w| !w.is_empty()) {
            let word = word.trim_start_matches('.').to_ascii_lowercase();
            if word == "all" {
                kinds.extend(TYPES.iter().map(|t| t.kind));
                continue;
            }
            let found = TYPES.iter().find(|t| t.name == word || t.extensions.contains(&word.as_str()));
            kinds.push(found.with_context(|| format!("unknown file type '{word}'; choose from: {}, all", all_names()))?.kind);
        }
        if kinds.is_empty() {
            bail!("no file types named; choose from: {}, all", all_names());
        }
        Ok(Types(TYPES.iter().map(|t| t.kind).filter(|k| kinds.contains(k)).collect()))
    }

    pub fn has(&self, t: &Type) -> bool {
        self.0.contains(&t.kind)
    }

    /// As `parse` reads them: `md,tex`.
    pub fn names(&self) -> String {
        let on: Vec<&str> = TYPES.iter().filter(|t| self.has(t)).map(|t| t.name).collect();
        on.join(",")
    }
}

fn all_names() -> String {
    let names: Vec<&str> = TYPES.iter().map(|t| t.name).collect();
    names.join(", ")
}

fn file(home: &Path) -> PathBuf {
    home.join(".config/pds/types")
}

/// The types saved by `save`, or the default if none were.
pub fn load(home: &Path) -> Result<Types> {
    let path = file(home);
    match std::fs::read_to_string(&path) {
        Ok(list) if list.trim().is_empty() => Ok(Types::default()),
        Ok(list) => Types::parse(&list).with_context(|| format!("reading {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Types::default()),
        Err(e) => bail!("reading {}: {e}", path.display()),
    }
}

pub fn save(types: &Types, home: &Path) -> Result<()> {
    let path = file(home);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, format!("{}\n", types.names())).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_belong_to_one_type_and_match_in_any_case() {
        for t in TYPES {
            for ext in t.extensions {
                assert_eq!(TYPES.iter().filter(|o| o.extensions.contains(ext)).count(), 1, "{ext}");
                assert_eq!(of(Path::new(&format!("a.{}", ext.to_uppercase()))).unwrap().name, t.name);
            }
        }
        assert!(of(Path::new("a.pdf")).is_none());
        assert!(of(Path::new("README")).is_none());
    }

    #[test]
    fn lists_parse_by_name_or_extension_in_a_fixed_order() {
        assert_eq!(Types::parse("txt, .TEX markdown").unwrap().names(), "md,tex,txt");
        assert_eq!(Types::parse("all").unwrap().names(), "md,tex,rst,org,txt");
        assert_eq!(Types::default().names(), "md");
        assert!(Types::parse("md,pdf").unwrap_err().to_string().contains("'pdf'"));
        assert!(Types::parse(" , ").is_err());
    }

    #[test]
    fn saved_choice_is_loaded_and_the_default_used_without_one() {
        let home = std::env::temp_dir().join(format!("pds-test-types-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(load(&home).unwrap(), Types::default());
        save(&Types::parse("org,md").unwrap(), &home).unwrap();
        assert_eq!(load(&home).unwrap().names(), "md,org");
        std::fs::write(file(&home), "nope").unwrap();
        assert!(load(&home).is_err());
        std::fs::remove_dir_all(home).unwrap();
    }
}
