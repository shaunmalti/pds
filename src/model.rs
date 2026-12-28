//! The embedding models pds can use, and which one is in use.
//!
//! To be listed here, a model must:
//! - be supported by fastembed, which knows its files and how to pool it;
//! - download without an account, under a license that allows any use;
//! - read at least 256 tokens, so that a chunk fits;
//! - have its query and passage prefixes set as its authors say. A wrong
//!   prefix is not an error, it only makes results quietly worse.
//!
//! `Embedder::check` then tests that it works before pds switches to it.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use fastembed::EmbeddingModel;

#[derive(Debug)]
pub struct Model {
    /// The name users type, also stored with each vector in the index.
    pub name: &'static str,
    pub kind: EmbeddingModel,
    /// Put before a question.
    pub query_prefix: &'static str,
    /// Put before a note.
    pub passage_prefix: &'static str,
    /// Longer inputs are cut to this many tokens.
    pub max_tokens: usize,
    pub download_mb: u32,
    pub about: &'static str,
}

const BGE_QUERY: &str = "Represent this sentence for searching relevant passages: ";

/// The first is the default.
pub const MODELS: &[Model] = &[
    Model {
        name: "bge-small-en-v1.5",
        kind: EmbeddingModel::BGESmallENV15,
        query_prefix: BGE_QUERY,
        passage_prefix: "",
        max_tokens: 256,
        download_mb: 130,
        about: "English; a good balance of speed and quality",
    },
    Model {
        name: "bge-base-en-v1.5",
        kind: EmbeddingModel::BGEBaseENV15,
        query_prefix: BGE_QUERY,
        passage_prefix: "",
        max_tokens: 256,
        download_mb: 440,
        about: "English; larger and slower, often more accurate",
    },
    Model {
        name: "all-minilm-l6-v2",
        kind: EmbeddingModel::AllMiniLML6V2,
        query_prefix: "",
        passage_prefix: "",
        max_tokens: 256,
        download_mb: 90,
        about: "English; the smallest and fastest",
    },
    Model {
        name: "multilingual-e5-small",
        kind: EmbeddingModel::MultilingualE5Small,
        query_prefix: "query: ",
        passage_prefix: "passage: ",
        // Other languages take more tokens per word than English.
        max_tokens: 512,
        download_mb: 490,
        about: "over 90 languages",
    },
];

pub fn find(name: &str) -> Result<&'static Model> {
    MODELS.iter().find(|m| m.name.eq_ignore_ascii_case(name.trim())).with_context(|| {
        let names: Vec<&str> = MODELS.iter().map(|m| m.name).collect();
        format!("unknown model '{}'; choose from: {}", name.trim(), names.join(", "))
    })
}

fn file(home: &Path) -> PathBuf {
    home.join(".config/pds/model")
}

/// The model saved by `save`, or the default if none was.
pub fn load(home: &Path) -> Result<&'static Model> {
    let path = file(home);
    match std::fs::read_to_string(&path) {
        Ok(name) if name.trim().is_empty() => Ok(&MODELS[0]),
        Ok(name) => find(&name).with_context(|| format!("reading {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(&MODELS[0]),
        Err(e) => bail!("reading {}: {e}", path.display()),
    }
}

pub fn save(model: &Model, home: &Path) -> Result<()> {
    let path = file(home);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, format!("{}\n", model.name)).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_found_in_any_case() {
        for m in MODELS {
            assert_eq!(MODELS.iter().filter(|o| o.name == m.name).count(), 1);
            assert_eq!(find(&m.name.to_uppercase()).unwrap().name, m.name);
        }
        assert!(find("gpt").unwrap_err().to_string().contains("bge-small-en-v1.5"));
    }

    #[test]
    fn saved_choice_is_loaded_and_the_default_used_without_one() {
        let home = std::env::temp_dir().join(format!("pds-test-model-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(load(&home).unwrap().name, MODELS[0].name);
        save(&MODELS[2], &home).unwrap();
        assert_eq!(load(&home).unwrap().name, MODELS[2].name);
        std::fs::write(file(&home), "nope").unwrap();
        assert!(load(&home).is_err());
        std::fs::remove_dir_all(home).unwrap();
    }
}
