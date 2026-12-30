//! Split a document into searchable chunks.
//!
//! A chunk is one section (in Markdown, headings up to `###`), so results
//! point at a specific part of a document. Long sections are split into
//! overlapping windows so each chunk fits comfortably in the embedding
//! model's context.
//!
//! Each format has a small reader that marks its lines as headings or body.
//! `build` then turns those lines into chunks the same way for all of them.

use crate::types::Kind;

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

/// One line of a document, as its format's reader sees it.
enum Line<'a> {
    /// Names the whole document, such as LaTeX's `\title{...}`.
    Title(String),
    /// Starts a section. A lower level is a wider section.
    Heading(usize, String),
    Body(&'a str),
    /// Markup that is not worth searching, such as a heading's underline.
    Skip,
}

pub fn chunk(text: &str, kind: Kind, fallback_title: &str) -> Doc {
    // In Markdown and reStructuredText the first top-level heading is, by
    // convention, the document's title.
    let (lines, first_heading_is_title) = match kind {
        Kind::Markdown => (markdown(text), true),
        Kind::Latex => (latex(text), false),
        Kind::Rst => (rst(text), true),
        Kind::Org => (org(text), false),
        Kind::Text => (text.lines().map(Line::Body).collect(), false),
    };
    build(lines, first_heading_is_title, fallback_title)
}

fn build(lines: Vec<Line>, first_heading_is_title: bool, fallback_title: &str) -> Doc {
    let mut title: Option<String> = None;
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut section: Vec<(usize, &str)> = Vec::new();
    let mut section_heading = String::new();
    let mut chunks = Vec::new();

    for (i, line) in lines.into_iter().enumerate() {
        match line {
            Line::Body(text) => section.push((i + 1, text)),
            Line::Skip => {}
            Line::Title(text) => {
                title.get_or_insert(text);
            }
            Line::Heading(level, heading) => {
                flush(&section_heading, &section, &mut chunks);
                section.clear();
                if first_heading_is_title && level == 1 && title.is_none() {
                    title = Some(heading);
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
            }
        }
    }
    flush(&section_heading, &section, &mut chunks);

    Doc {
        title: title.unwrap_or_else(|| fallback_title.to_string()),
        chunks,
    }
}

fn markdown(text: &str) -> Vec<Line<'_>> {
    let mut in_fence = false;
    text.lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_fence = !in_fence;
            }
            match (!in_fence).then(|| parse_heading(line)).flatten() {
                Some((level, heading)) if level <= 3 => Line::Heading(level, heading),
                _ => Line::Body(line),
            }
        })
        .collect()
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

/// LaTeX's sectioning commands, widest first.
const LATEX_SECTIONS: &[&str] = &["part", "chapter", "section", "subsection", "subsubsection"];

/// Sections come from `\section{...}` and its relatives, and the title from
/// `\title{...}`. The preamble (packages and macros before `\begin{document}`)
/// and comment lines are left out.
fn latex(text: &str) -> Vec<Line<'_>> {
    let begins = |line: &str| line.trim_start().starts_with("\\begin{document}");
    let mut in_document = !text.lines().any(begins);
    text.lines()
        .map(|line| {
            let trimmed = line.trim();
            if let Some(title) = command_argument(trimmed, "title") {
                return Line::Title(title);
            }
            if !in_document {
                in_document = begins(line);
                return Line::Skip;
            }
            if trimmed.starts_with('%') || trimmed.starts_with("\\end{document}") {
                return Line::Skip;
            }
            for (level, name) in LATEX_SECTIONS.iter().enumerate() {
                if let Some(heading) = command_argument(trimmed, name) {
                    return Line::Heading(level + 1, heading);
                }
            }
            Line::Body(line)
        })
        .collect()
}

/// The argument of `\name{...}`, `\name*{...}` or `\name[short]{...}` at the
/// start of `line`. One that runs on to the next line is cut at the line's end.
fn command_argument(line: &str, name: &str) -> Option<String> {
    let rest = line.strip_prefix('\\')?.strip_prefix(name)?;
    let rest = rest.strip_prefix('*').unwrap_or(rest);
    let rest = match rest.strip_prefix('[') {
        Some(short) => &short[short.find(']')? + 1..],
        None => rest,
    };
    let rest = rest.strip_prefix('{')?;
    let mut depth = 1;
    let mut end = rest.len();
    for (i, c) in rest.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            end = i;
            break;
        }
    }
    let argument = plain(&rest[..end]).split_whitespace().collect::<Vec<_>>().join(" ");
    (!argument.is_empty()).then_some(argument)
}

/// LaTeX commands that only change how their argument looks.
const LATEX_STYLES: &[&str] = &["textbf", "textit", "emph", "texttt", "textsc", "textrm", "textsf", "underline"];

/// `text` without its styling commands, so `\textbf{Why}` reads `Why`.
/// Maths and other commands are kept as written.
fn plain(text: &str) -> String {
    let mut out = String::new();
    // For each open brace, whether it belongs to a styling command.
    let mut styled: Vec<bool> = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let style = LATEX_STYLES.iter().find_map(|name| rest.strip_prefix('\\')?.strip_prefix(name)?.strip_prefix('{'));
        if let Some(after) = style {
            styled.push(true);
            rest = after;
            continue;
        }
        match c {
            '{' => styled.push(false),
            '}' if styled.pop() == Some(true) => {
                rest = &rest[1..];
                continue;
            }
            _ => {}
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// A reStructuredText heading is a line of text with a line of one repeated
/// punctuation character under it, and sometimes the same over it. Which
/// character means which level is up to each document: the first style used
/// is the top level, the next one the level below, and so on.
fn rst(text: &str) -> Vec<Line<'_>> {
    let raw: Vec<&str> = text.lines().collect();
    let mut out: Vec<Line> = raw.iter().map(|line| Line::Body(line)).collect();
    let mut styles: Vec<(char, bool)> = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let overlined = i + 2 < raw.len()
            && rst_adornment(raw[i]).is_some()
            && rst_adornment(raw[i]) == rst_adornment(raw[i + 2])
            && rst_underlines(raw[i + 2], raw[i + 1]);
        // Without an overline, an indented line is body text, not a heading.
        let underlined =
            i + 1 < raw.len() && !raw[i].starts_with(char::is_whitespace) && rst_underlines(raw[i + 1], raw[i]);
        let (first, title, last) = match (overlined, underlined) {
            (true, _) => (i, i + 1, i + 2),
            (false, true) => (i, i, i + 1),
            (false, false) => {
                i += 1;
                continue;
            }
        };
        let style = (rst_adornment(raw[last]).unwrap_or_default(), overlined);
        let level = match styles.iter().position(|s| *s == style) {
            Some(known) => known + 1,
            None => {
                styles.push(style);
                styles.len()
            }
        };
        if level <= 3 {
            for line in &mut out[first..=last] {
                *line = Line::Skip;
            }
            out[title] = Line::Heading(level, raw[title].trim().to_string());
        }
        i = last + 1;
    }
    out
}

/// The character of a line made of one repeated punctuation character.
fn rst_adornment(line: &str) -> Option<char> {
    let line = line.trim_end();
    let first = line.chars().next()?;
    (first.is_ascii_punctuation() && line.chars().all(|c| c == first)).then_some(first)
}

/// Whether `under` is an adornment at least as long as the text of `title`.
fn rst_underlines(under: &str, title: &str) -> bool {
    let title = title.trim();
    !title.is_empty()
        && rst_adornment(title).is_none()
        && rst_adornment(under).is_some()
        && under.trim_end().chars().count() >= title.chars().count()
}

/// Org headings are lines starting with one to three stars; deeper ones stay
/// in their section's text. The title comes from `#+TITLE:`.
fn org(text: &str) -> Vec<Line<'_>> {
    text.lines()
        .map(|line| {
            let keyword = line.trim_start();
            if keyword.get(..8).is_some_and(|k| k.eq_ignore_ascii_case("#+title:")) {
                let title = keyword[8..].trim();
                if !title.is_empty() {
                    return Line::Title(title.to_string());
                }
            }
            let stars = line.chars().take_while(|&c| c == '*').count();
            if !(1..=3).contains(&stars) || !line[stars..].starts_with(' ') {
                return Line::Body(line);
            }
            let mut heading = line[stars..].trim();
            for state in ["TODO ", "DONE "] {
                heading = heading.strip_prefix(state).unwrap_or(heading).trim_start();
            }
            // Tags sit at the end of the line, as in `Heading   :work:urgent:`.
            if let Some((rest, tags)) = heading.rsplit_once(char::is_whitespace)
                && tags.len() > 2
                && tags.starts_with(':')
                && tags.ends_with(':')
            {
                heading = rest.trim_end();
            }
            if heading.is_empty() { Line::Body(line) } else { Line::Heading(stars, heading.to_string()) }
        })
        .collect()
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
        let doc = chunk(md, Kind::Markdown, "fallback");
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
        let doc = chunk(md, Kind::Markdown, "f");
        assert_eq!(doc.chunks.len(), 1);
        assert!(doc.chunks[0].body.contains("# not a heading"));
    }

    #[test]
    fn falls_back_to_filename_title() {
        let doc = chunk("## Only a section\n\ntext", Kind::Markdown, "my-file");
        assert_eq!(doc.title, "my-file");
        assert_eq!(doc.chunks[0].heading, "Only a section");
    }

    #[test]
    fn long_sections_split_with_overlap() {
        let line = "word ".repeat(40);
        let md = format!("## S\n{}", vec![line.as_str(); 20].join("\n"));
        let doc = chunk(&md, Kind::Markdown, "f");
        assert!(doc.chunks.len() >= 3, "got {} chunks", doc.chunks.len());
        for pair in doc.chunks.windows(2) {
            assert!(pair[1].line > pair[0].line);
        }
        // Consecutive windows overlap by at least one line.
        let first_end = doc.chunks[0].line + doc.chunks[0].body.lines().count() - 1;
        assert!(doc.chunks[1].line <= first_end);
    }

    /// (heading, line, body) of each chunk.
    fn parts(doc: &Doc) -> Vec<(&str, usize, &str)> {
        doc.chunks.iter().map(|c| (c.heading.as_str(), c.line, c.body.as_str())).collect()
    }

    #[test]
    fn latex_sections_nest_and_the_preamble_is_left_out() {
        let tex = "\\documentclass{article}\n\\usepackage{amsmath}\n\\title{Rank \\emph{fusion}}\n\\begin{document}\n\\maketitle\n\\section{Why fuse}\nTwo rankers.\n% a note to self\n\\subsection*{The \\texttt{k} constant}\nSixty.\n\\section[Short]{Results}\nBetter.\n\\end{document}\n";
        let doc = chunk(tex, Kind::Latex, "f");
        assert_eq!(doc.title, "Rank fusion");
        assert_eq!(
            parts(&doc),
            vec![
                ("", 5, "\\maketitle"),
                ("Why fuse", 7, "Two rankers."),
                ("Why fuse › The k constant", 10, "Sixty."),
                ("Results", 12, "Better."),
            ]
        );
    }

    #[test]
    fn latex_headings_lose_styling_but_keep_maths() {
        assert_eq!(plain("\\textbf{Why a \\textit{t}} for $\\hat{\\sigma}^2$"), "Why a t for $\\hat{\\sigma}^2$");
        assert_eq!(plain("\\textbfx{a} }{"), "\\textbfx{a} }{");
    }

    #[test]
    fn a_latex_fragment_without_a_preamble_is_read_whole() {
        let doc = chunk("Intro.\n\\section{One}\nBody.\n\\sectionmark{x}\n", Kind::Latex, "part");
        assert_eq!(doc.title, "part");
        assert_eq!(parts(&doc), vec![("", 1, "Intro."), ("One", 3, "Body.\n\\sectionmark{x}")]);
    }

    #[test]
    fn rst_levels_follow_the_order_adornments_first_appear() {
        let rst = "=====\nTitle\n=====\n\nIntro.\n\nFirst\n-----\n\nOne.\n\nDeeper\n~~~~~~\n\nTwo.\n\nSecond\n------\n\nThree.\n\n=====  =====\nA      B\n=====  =====\n";
        let doc = chunk(rst, Kind::Rst, "f");
        assert_eq!(doc.title, "Title");
        let got: Vec<_> = doc.chunks.iter().map(|c| (c.heading.as_str(), c.line)).collect();
        assert_eq!(got, vec![("", 4), ("First", 9), ("First › Deeper", 14), ("Second", 19)]);
        assert!(doc.chunks[3].body.contains("A      B"), "a table is not a heading");
    }

    #[test]
    fn rst_needs_a_full_underline_and_no_indent() {
        let doc = chunk("A long line of text\n---\n\n  Indented\n  --------\n", Kind::Rst, "f");
        assert_eq!(doc.chunks.len(), 1);
        assert_eq!(doc.chunks[0].heading, "");
    }

    #[test]
    fn org_headings_lose_their_state_and_tags() {
        let org = "#+TITLE: Plans\nIntro.\n* TODO Ship it   :work:urgent:\nSoon.\n** Details\nMore.\n**** Too deep\n*bold* text\n* Later\nEventually.\n";
        let doc = chunk(org, Kind::Org, "f");
        assert_eq!(doc.title, "Plans");
        assert_eq!(
            parts(&doc),
            vec![
                ("", 2, "Intro."),
                ("Ship it", 4, "Soon."),
                ("Ship it › Details", 6, "More.\n**** Too deep\n*bold* text"),
                ("Later", 10, "Eventually."),
            ]
        );
    }

    #[test]
    fn plain_text_has_no_sections() {
        let doc = chunk("# not a heading\n\nJust words.\n", Kind::Text, "todo");
        assert_eq!(doc.title, "todo");
        assert_eq!(parts(&doc), vec![("", 1, "# not a heading\n\nJust words.")]);
    }
}
