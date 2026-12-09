// SPDX-License-Identifier: GPL-3.0-only
//! Unified publication model for EPUB/FB2 books and Markdown/Book/Magazine
//! documents, plus semantic HTML, Markdown, and Plain Text exporters.

use sex_ebook::{Book, Kind as HtmlKind};

/// Page column layout mode for the publication engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutMode {
    /// Classic single-column book layout.
    Book,
    /// Two-column editorial magazine layout.
    Magazine,
}

impl LayoutMode {
    pub fn label(self) -> &'static str {
        match self {
            LayoutMode::Book => "Book (1-Col)",
            LayoutMode::Magazine => "Magazine (2-Col)",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            LayoutMode::Book => LayoutMode::Magazine,
            LayoutMode::Magazine => LayoutMode::Book,
        }
    }
}

/// Inline styled run inside a paragraph, quote, or list item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Italic(String),
    Code(String),
}

impl InlineSpan {
    pub fn as_str(&self) -> &str {
        match self {
            InlineSpan::Text(s)
            | InlineSpan::Bold(s)
            | InlineSpan::Italic(s)
            | InlineSpan::Code(s) => s,
        }
    }
}

/// Structural block inside a chapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PubBlock {
    Heading { level: u8, text: String },
    Paragraph(Vec<InlineSpan>),
    Quote(Vec<InlineSpan>),
    ListItem(Vec<InlineSpan>),
    CodeBlock(String),
    HorizontalRule,
}

impl PubBlock {
    pub fn plain_text(&self) -> String {
        match self {
            PubBlock::Heading { text, .. } => text.clone(),
            PubBlock::Paragraph(spans)
            | PubBlock::Quote(spans)
            | PubBlock::ListItem(spans) => spans.iter().map(InlineSpan::as_str).collect(),
            PubBlock::CodeBlock(code) => code.clone(),
            PubBlock::HorizontalRule => String::new(),
        }
    }
}

/// A chapter or top-level section of a publication.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PubChapter {
    pub title: String,
    pub blocks: Vec<PubBlock>,
}

/// Table-of-contents entry pointing to a chapter index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocItem {
    pub label: String,
    pub chapter: usize,
    pub depth: u8,
}

/// Unified publication document model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Publication {
    pub title: String,
    pub author: String,
    pub chapters: Vec<PubChapter>,
    pub toc: Vec<TocItem>,
    pub raw_markdown: Option<String>,
}

impl Publication {
    /// Builds a `Publication` from a parsed `sex_ebook::Book` (EPUB or FB2).
    pub fn from_ebook(book: Book) -> Self {
        let mut chapters = Vec::with_capacity(book.chapters.len());
        for (idx, ch) in book.chapters.into_iter().enumerate() {
            let title = if ch.title.trim().is_empty() {
                format!("Chapter {}", idx + 1)
            } else {
                ch.title
            };
            let mut blocks = Vec::with_capacity(ch.blocks.len());
            for b in ch.blocks {
                let pb = match b.kind {
                    HtmlKind::Heading(lvl) => PubBlock::Heading {
                        level: lvl.clamp(1, 6),
                        text: b.text,
                    },
                    HtmlKind::Quote => PubBlock::Quote(vec![InlineSpan::Text(b.text)]),
                    HtmlKind::Item => PubBlock::ListItem(vec![InlineSpan::Text(b.text)]),
                    HtmlKind::Pre => PubBlock::CodeBlock(b.text),
                    HtmlKind::Para => PubBlock::Paragraph(vec![InlineSpan::Text(b.text)]),
                };
                blocks.push(pb);
            }
            chapters.push(PubChapter { title, blocks });
        }
        if chapters.is_empty() {
            chapters.push(PubChapter {
                title: book.title.clone(),
                blocks: vec![PubBlock::Paragraph(vec![InlineSpan::Text(
                    "Empty publication.".to_string(),
                )])],
            });
        }
        let toc = if !book.toc.is_empty() {
            book.toc
                .into_iter()
                .map(|t| TocItem {
                    label: t.label,
                    chapter: t.chapter.min(chapters.len().saturating_sub(1)),
                    depth: t.depth,
                })
                .collect()
        } else {
            chapters
                .iter()
                .enumerate()
                .map(|(i, c)| TocItem {
                    label: c.title.clone(),
                    chapter: i,
                    depth: 0,
                })
                .collect()
        };

        let title = if book.title.trim().is_empty() {
            "Untitled Book".to_string()
        } else {
            book.title
        };
        Self {
            title,
            author: book.author,
            chapters,
            toc,
            raw_markdown: None,
        }
    }

    /// Parses a Markdown / Book / Magazine document into chapters and a TOC.
    pub fn from_markdown(fallback_title: &str, src: &str) -> Self {
        let mut chapters: Vec<PubChapter> = Vec::new();
        let mut toc: Vec<TocItem> = Vec::new();
        let mut doc_title: Option<String> = None;

        let mut cur_chapter = PubChapter {
            title: fallback_title.to_string(),
            blocks: Vec::new(),
        };

        let mut para_buf = String::new();
        let mut quote_buf = String::new();
        let mut in_code = false;
        let mut code_buf = String::new();

        let flush_para = |buf: &mut String, blocks: &mut Vec<PubBlock>| {
            let trimmed = buf.trim();
            if !trimmed.is_empty() {
                blocks.push(PubBlock::Paragraph(parse_inline_spans(trimmed)));
            }
            buf.clear();
        };

        let flush_quote = |buf: &mut String, blocks: &mut Vec<PubBlock>| {
            let trimmed = buf.trim();
            if !trimmed.is_empty() {
                blocks.push(PubBlock::Quote(parse_inline_spans(trimmed)));
            }
            buf.clear();
        };

        for raw_line in src.lines() {
            let trimmed = raw_line.trim();

            if trimmed.starts_with("```") {
                flush_para(&mut para_buf, &mut cur_chapter.blocks);
                flush_quote(&mut quote_buf, &mut cur_chapter.blocks);
                if in_code {
                    let code = code_buf.trim_end_matches('\n').to_string();
                    cur_chapter.blocks.push(PubBlock::CodeBlock(code));
                    code_buf.clear();
                    in_code = false;
                } else {
                    in_code = true;
                }
                continue;
            }

            if in_code {
                if !code_buf.is_empty() {
                    code_buf.push('\n');
                }
                code_buf.push_str(raw_line);
                continue;
            }

            if trimmed.is_empty() {
                flush_para(&mut para_buf, &mut cur_chapter.blocks);
                flush_quote(&mut quote_buf, &mut cur_chapter.blocks);
                continue;
            }

            // Horizontal rule: ---, ***, ___
            if is_horizontal_rule(trimmed) {
                flush_para(&mut para_buf, &mut cur_chapter.blocks);
                flush_quote(&mut quote_buf, &mut cur_chapter.blocks);
                cur_chapter.blocks.push(PubBlock::HorizontalRule);
                continue;
            }

            // ATX Headings: # .. ######
            if let Some((level, heading_text)) = parse_heading(trimmed) {
                flush_para(&mut para_buf, &mut cur_chapter.blocks);
                flush_quote(&mut quote_buf, &mut cur_chapter.blocks);

                if level == 1 && doc_title.is_none() {
                    doc_title = Some(heading_text.to_string());
                }

                // Start a new chapter on H1 or H2 when the current chapter already has content.
                if level <= 2 && !cur_chapter.blocks.is_empty() {
                    chapters.push(cur_chapter);
                    cur_chapter = PubChapter {
                        title: heading_text.to_string(),
                        blocks: Vec::new(),
                    };
                } else if cur_chapter.blocks.is_empty() {
                    cur_chapter.title = heading_text.to_string();
                }

                let ch_idx = chapters.len();
                if level <= 3 {
                    toc.push(TocItem {
                        label: heading_text.to_string(),
                        chapter: ch_idx,
                        depth: level.saturating_sub(1),
                    });
                }

                cur_chapter.blocks.push(PubBlock::Heading {
                    level,
                    text: heading_text.to_string(),
                });
                continue;
            }

            // Blockquote: > ...
            if let Some(rest) = trimmed.strip_prefix('>') {
                flush_para(&mut para_buf, &mut cur_chapter.blocks);
                if !quote_buf.is_empty() {
                    quote_buf.push(' ');
                }
                quote_buf.push_str(rest.trim());
                continue;
            }

            // Unordered or ordered list item
            if let Some(item_text) = parse_list_item(trimmed) {
                flush_para(&mut para_buf, &mut cur_chapter.blocks);
                flush_quote(&mut quote_buf, &mut cur_chapter.blocks);
                cur_chapter
                    .blocks
                    .push(PubBlock::ListItem(parse_inline_spans(item_text)));
                continue;
            }

            // Regular paragraph line
            flush_quote(&mut quote_buf, &mut cur_chapter.blocks);
            if !para_buf.is_empty() {
                para_buf.push(' ');
            }
            para_buf.push_str(trimmed);
        }

        if in_code && !code_buf.is_empty() {
            cur_chapter
                .blocks
                .push(PubBlock::CodeBlock(code_buf.trim_end().to_string()));
        }
        flush_para(&mut para_buf, &mut cur_chapter.blocks);
        flush_quote(&mut quote_buf, &mut cur_chapter.blocks);

        if !cur_chapter.blocks.is_empty() || chapters.is_empty() {
            chapters.push(cur_chapter);
        }

        let title = doc_title
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| {
                if fallback_title.trim().is_empty() {
                    "Untitled Publication".to_string()
                } else {
                    fallback_title.trim().to_string()
                }
            });

        if toc.is_empty() {
            for (i, ch) in chapters.iter().enumerate() {
                toc.push(TocItem {
                    label: ch.title.clone(),
                    chapter: i,
                    depth: 0,
                });
            }
        }

        Self {
            title,
            author: String::new(),
            chapters,
            toc,
            raw_markdown: Some(src.to_string()),
        }
    }

    /// Creates a starter Book/Article Markdown template for `new_blank`.
    pub fn starter_template(title: &str) -> Self {
        let clean = if title.trim().is_empty() {
            "Untitled Publication"
        } else {
            title.trim()
        };
        let md = format!(
            "# {clean}\n\n\
             > A crisp, distraction-free publication crafted in Quil. Toggle between **Book** (1-column) and **Magazine** (2-column) layouts at any time.\n\n\
             ## Chapter 1: Introduction\n\n\
             Good typography gives structure and rhythm to long-form writing. Quil typesets **bold emphasis**, *italic voice*, and inline `code spans` onto warm paper pages with running headers and page numbers.\n\n\
             - Use **PageDown** / **PageUp** or the scroll wheel to turn pages.\n\
             - Open any `.epub`, `.fb2`, `.md`, or `.book.md` file directly.\n\
             - Export cleanly to **HTML**, **Markdown**, or **Plain Text**.\n\n\
             ---\n\n\
             ## Chapter 2: Editorial Notes\n\n\
             Longer essays, technical handbooks, and magazine spreads benefit from balanced measure and generous margins.\n\n\
             ```\n\
             quil export --format html book.md\n\
             ```\n\n\
             Replace this starter text with your own chapters, sections, and notes.\n"
        );
        Self::from_markdown(clean, &md)
    }

    /// Exports the publication to standalone semantic HTML5.
    pub fn to_html(&self, layout: LayoutMode) -> String {
        let cols_css = match layout {
            LayoutMode::Book => "max-width: 68ch; margin: 2rem auto;",
            LayoutMode::Magazine => {
                "max-width: 112ch; margin: 2rem auto; column-count: 2; column-gap: 3rem;"
            }
        };
        let mut out = String::new();
        out.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>");
        out.push_str(&escape_html(&self.title));
        out.push_str("</title>\n<style>\n");
        out.push_str("body { font-family: Georgia, serif; background: #fbfaf6; color: #1b1d24; line-height: 1.65; padding: 2rem; }\n");
        out.push_str(&format!("main {{ {cols_css} }}\n"));
        out.push_str("blockquote { border-left: 3px solid #6b7280; margin: 1rem 0; padding: 0.25rem 1rem; color: #4b5563; font-style: italic; }\n");
        out.push_str("code { font-family: monospace; background: #efece4; padding: 0.1rem 0.3rem; border-radius: 3px; }\n");
        out.push_str("pre { background: #f2efe7; padding: 1rem; border-radius: 6px; overflow-x: auto; }\n");
        out.push_str("hr { border: 0; border-top: 1px solid #d4cfc2; margin: 1.5rem 0; }\n");
        out.push_str("</style>\n</head>\n<body>\n<main>\n");

        for (ci, ch) in self.chapters.iter().enumerate() {
            out.push_str(&format!("<section id=\"chapter-{}\">\n", ci + 1));
            for block in &ch.blocks {
                match block {
                    PubBlock::Heading { level, text } => {
                        let lvl = (*level).clamp(1, 6);
                        out.push_str(&format!("<h{lvl}>{}</h{lvl}>\n", escape_html(text)));
                    }
                    PubBlock::Paragraph(spans) => {
                        out.push_str("<p>");
                        write_spans_html(&mut out, spans);
                        out.push_str("</p>\n");
                    }
                    PubBlock::Quote(spans) => {
                        out.push_str("<blockquote><p>");
                        write_spans_html(&mut out, spans);
                        out.push_str("</p></blockquote>\n");
                    }
                    PubBlock::ListItem(spans) => {
                        out.push_str("<ul><li>");
                        write_spans_html(&mut out, spans);
                        out.push_str("</li></ul>\n");
                    }
                    PubBlock::CodeBlock(code) => {
                        out.push_str("<pre><code>");
                        out.push_str(&escape_html(code));
                        out.push_str("</code></pre>\n");
                    }
                    PubBlock::HorizontalRule => {
                        out.push_str("<hr/>\n");
                    }
                }
            }
            out.push_str("</section>\n");
        }

        out.push_str("</main>\n</body>\n</html>\n");
        out
    }

    /// Exports the publication to clean Markdown.
    pub fn to_markdown(&self) -> String {
        if let Some(ref raw) = self.raw_markdown {
            return raw.clone();
        }
        let mut out = String::new();
        for (ci, ch) in self.chapters.iter().enumerate() {
            if ci > 0 {
                out.push('\n');
            }
            let has_heading = ch
                .blocks
                .first()
                .is_some_and(|b| matches!(b, PubBlock::Heading { .. }));
            if !has_heading && !ch.title.is_empty() {
                out.push_str("## ");
                out.push_str(&ch.title);
                out.push_str("\n\n");
            }
            for block in &ch.blocks {
                match block {
                    PubBlock::Heading { level, text } => {
                        for _ in 0..(*level).clamp(1, 6) {
                            out.push('#');
                        }
                        out.push(' ');
                        out.push_str(text);
                        out.push_str("\n\n");
                    }
                    PubBlock::Paragraph(spans) => {
                        write_spans_md(&mut out, spans);
                        out.push_str("\n\n");
                    }
                    PubBlock::Quote(spans) => {
                        out.push_str("> ");
                        write_spans_md(&mut out, spans);
                        out.push_str("\n\n");
                    }
                    PubBlock::ListItem(spans) => {
                        out.push_str("- ");
                        write_spans_md(&mut out, spans);
                        out.push('\n');
                    }
                    PubBlock::CodeBlock(code) => {
                        out.push_str("```\n");
                        out.push_str(code);
                        out.push_str("\n```\n\n");
                    }
                    PubBlock::HorizontalRule => {
                        out.push_str("---\n\n");
                    }
                }
            }
        }
        out
    }

    /// Exports the publication to plain text.
    pub fn to_plain_text(&self) -> String {
        let mut out = String::new();
        for ch in &self.chapters {
            for block in &ch.blocks {
                match block {
                    PubBlock::Heading { text, .. } => {
                        if !out.is_empty() {
                            out.push_str("\n\n");
                        }
                        out.push_str(text);
                    }
                    PubBlock::Paragraph(spans) => {
                        if !out.is_empty() {
                            out.push_str("\n\n");
                        }
                        for s in spans {
                            out.push_str(s.as_str());
                        }
                    }
                    PubBlock::Quote(spans) => {
                        if !out.is_empty() {
                            out.push_str("\n\n");
                        }
                        out.push_str("  \"");
                        for s in spans {
                            out.push_str(s.as_str());
                        }
                        out.push('"');
                    }
                    PubBlock::ListItem(spans) => {
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str("* ");
                        for s in spans {
                            out.push_str(s.as_str());
                        }
                    }
                    PubBlock::CodeBlock(code) => {
                        if !out.is_empty() {
                            out.push_str("\n\n");
                        }
                        out.push_str(code);
                    }
                    PubBlock::HorizontalRule => {
                        if !out.is_empty() {
                            out.push_str("\n\n");
                        }
                        out.push_str("----------------------------------------");
                    }
                }
            }
        }
        out.push('\n');
        out
    }
}

/// Parses inline Markdown spans: `**bold**`, `*italic*`, and `` `code` ``.
pub fn parse_inline_spans(input: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut plain = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    let flush_plain = |plain: &mut String, spans: &mut Vec<InlineSpan>| {
        if !plain.is_empty() {
            spans.push(InlineSpan::Text(std::mem::take(plain)));
        }
    };

    while i < bytes.len() {
        // Inline code: `...`
        if bytes[i] == b'`' {
            if let Some(end) = input[i + 1..].find('`') {
                flush_plain(&mut plain, &mut spans);
                let inner = &input[i + 1..i + 1 + end];
                spans.push(InlineSpan::Code(inner.to_string()));
                i = i + 2 + end;
                continue;
            }
        }
        // Bold: **...**
        if bytes[i..].starts_with(b"**") {
            if let Some(end) = input[i + 2..].find("**") {
                flush_plain(&mut plain, &mut spans);
                let inner = &input[i + 2..i + 2 + end];
                spans.push(InlineSpan::Bold(inner.to_string()));
                i = i + 4 + end;
                continue;
            }
        }
        // Italic: *...*
        if bytes[i] == b'*' {
            if let Some(end) = input[i + 1..].find('*') {
                if end > 0 {
                    flush_plain(&mut plain, &mut spans);
                    let inner = &input[i + 1..i + 1 + end];
                    spans.push(InlineSpan::Italic(inner.to_string()));
                    i = i + 2 + end;
                    continue;
                }
            }
        }

        let ch = input[i..].chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }

    flush_plain(&mut plain, &mut spans);
    if spans.is_empty() {
        spans.push(InlineSpan::Text(String::new()));
    }
    spans
}

fn is_horizontal_rule(line: &str) -> bool {
    let chars: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3
        && (chars.iter().all(|&c| c == '-')
            || chars.iter().all(|&c| c == '*')
            || chars.iter().all(|&c| c == '_'))
}

fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &line[hashes..];
        if rest.starts_with(' ') || rest.starts_with('\t') {
            return Some((hashes as u8, rest.trim().trim_end_matches('#').trim()));
        }
    }
    None
}

fn parse_list_item(line: &str) -> Option<&str> {
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        return Some(rest.trim());
    }
    let digits = line.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &line[digits..];
        if let Some(after) = rest.strip_prefix(". ") {
            return Some(after.trim());
        }
    }
    None
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn write_spans_html(out: &mut String, spans: &[InlineSpan]) {
    for span in spans {
        match span {
            InlineSpan::Text(t) => out.push_str(&escape_html(t)),
            InlineSpan::Bold(t) => {
                out.push_str("<strong>");
                out.push_str(&escape_html(t));
                out.push_str("</strong>");
            }
            InlineSpan::Italic(t) => {
                out.push_str("<em>");
                out.push_str(&escape_html(t));
                out.push_str("</em>");
            }
            InlineSpan::Code(t) => {
                out.push_str("<code>");
                out.push_str(&escape_html(t));
                out.push_str("</code>");
            }
        }
    }
}

fn write_spans_md(out: &mut String, spans: &[InlineSpan]) {
    for span in spans {
        match span {
            InlineSpan::Text(t) => out.push_str(t),
            InlineSpan::Bold(t) => {
                out.push_str("**");
                out.push_str(t);
                out.push_str("**");
            }
            InlineSpan::Italic(t) => {
                out.push('*');
                out.push_str(t);
                out.push('*');
            }
            InlineSpan::Code(t) => {
                out.push('`');
                out.push_str(t);
                out.push('`');
            }
        }
    }
}
