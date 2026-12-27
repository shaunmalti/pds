//! Split a Markdown document into searchable chunks.
//!
//! A chunk is one section (headings up to `###`), so results point at a
//! specific part of a document. Long sections are split into overlapping
//! windows so each chunk fits comfortably in the embedding model's context.

// About 180 words of Markdown/LaTeX is roughly 256 tokens, the embedding limit.
const MAX_WORDS: usize = 180;
const OVERLAP_WORDS: usize = 30;

#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    /// Heading path within the document, e.g. "3. Dense retrieval › 3.1 Bi-encoders".
    pub heading: String,
    /// 1-indexed line where the chunk starts.
    pub line: usize,
    pub body: String,
}

pub struct Doc {
    pub title: String,
    pub chunks: Vec<Chunk>,
}

pub fn chunk_markdown(text: &str, fallback_title: &str) -> Doc {
    let mut title: Option<String> = None;
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut section: Vec<(usize, &str)> = Vec::new();
    let mut section_heading = String::new();
    let mut chunks = Vec::new();
    let mut in_fence = false;

    for (i, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        }
        if let Some((level, heading)) = (!in_fence).then(|| parse_heading(line)).flatten() {
            if level <= 3 {
                flush(&section_heading, &section, &mut chunks);
                section.clear();
                if level == 1 && title.is_none() {
                    title = Some(heading.clone());
                    stack.clear();
                } else {
                    stack.retain(|(l, _)| *l < level);
                    stack.push((level, heading));
                }
                section_heading = stack
                    .iter()
                    .map(|(_, h)| h.as_str())
                    .collect::<Vec<_>>()
                    .join(" › ");
                continue;
            }
        }
        section.push((i + 1, line));
    }
    flush(&section_heading, &section, &mut chunks);

    Doc {
        title: title.unwrap_or_else(|| fallback_title.to_string()),
        chunks,
    }
}

fn parse_heading(line: &str) -> Option<(usize, String)> {
    let level = line.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &line[level..];
    if !rest.starts_with(' ') {
        return None;
    }
    Some((level, rest.trim().trim_end_matches('#').trim().to_string()))
}

/// Emit one or more chunks for a section, windowing by line so that line
/// numbers stay exact.
fn flush(heading: &str, lines: &[(usize, &str)], out: &mut Vec<Chunk>) {
    let words = |s: &str| s.split_whitespace().count();
    let mut start = 0;
    while start < lines.len() {
        let mut end = start;
        let mut count = 0;
        while end < lines.len() && (count < MAX_WORDS || end == start) {
            count += words(lines[end].1);
            end += 1;
        }
        let body = lines[start..end]
            .iter()
            .map(|(_, l)| *l)
            .collect::<Vec<_>>()
            .join("\n");
        if !body.trim().is_empty() {
            out.push(Chunk {
                heading: heading.to_string(),
                line: lines[start].0,
                body: body.trim().to_string(),
            });
        }
        if end >= lines.len() {
            break;
        }
        // Step back over trailing lines to create the overlap.
        let mut next = end;
        let mut overlap = 0;
        while next > start + 1 && overlap < OVERLAP_WORDS {
            next -= 1;
            overlap += words(lines[next].1);
        }
        start = next.max(start + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_headings_and_tracks_path() {
        let md = "# Title\n\nIntro text.\n\n## A\n\nBody A.\n\n### A.1\n\nBody A1.\n\n## B\n\nBody B.\n";
        let doc = chunk_markdown(md, "fallback");
        assert_eq!(doc.title, "Title");
        let got: Vec<_> = doc.chunks.iter().map(|c| (c.heading.as_str(), c.line, c.body.as_str())).collect();
        assert_eq!(
            got,
            vec![
                ("", 2, "Intro text."),
                ("A", 6, "Body A."),
                ("A › A.1", 10, "Body A1."),
                ("B", 14, "Body B."),
            ]
        );
    }

    #[test]
    fn ignores_hashes_inside_code_fences() {
        let md = "# T\n\n## S\n\n```bash\n# not a heading\necho hi\n```\n";
        let doc = chunk_markdown(md, "f");
        assert_eq!(doc.chunks.len(), 1);
        assert!(doc.chunks[0].body.contains("# not a heading"));
    }

    #[test]
    fn falls_back_to_filename_title() {
        let doc = chunk_markdown("## Only a section\n\ntext", "my-file");
        assert_eq!(doc.title, "my-file");
        assert_eq!(doc.chunks[0].heading, "Only a section");
    }

    #[test]
    fn long_sections_split_with_overlap() {
        let line = "word ".repeat(40);
        let md = format!("## S\n{}", vec![line.as_str(); 20].join("\n"));
        let doc = chunk_markdown(&md, "f");
        assert!(doc.chunks.len() >= 3, "got {} chunks", doc.chunks.len());
        for pair in doc.chunks.windows(2) {
            assert!(pair[1].line > pair[0].line);
        }
        // Consecutive windows overlap by at least one line.
        let first_end = doc.chunks[0].line + doc.chunks[0].body.lines().count() - 1;
        assert!(doc.chunks[1].line <= first_end);
    }
}
