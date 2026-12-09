// SPDX-License-Identifier: GPL-3.0-only
//! Paper-page typesetter and `sex-font` rasterizer for `quil-engine-pub`.
//!
//! Reflows a `Publication` into crisp 1-column Book pages or 2-column Magazine
//! spreads with headings, bold/italic/code spans, blockquotes, horizontal rules,
//! running headers, page numbers, and an interactive Table of Contents sidebar.

use quil_engine_api::PixelSurface;
use sex_font::{gamma, raster, Font, Render as FontRender, Synthetic};

use crate::model::{InlineSpan, LayoutMode, PubBlock, Publication};

// Studio Noir desk + warm archival paper palette.
pub const DESK_BG: u32 = 0x001B_1D24;
pub const SIDEBAR_BG: u32 = 0x0015_171D;
pub const SIDEBAR_BORDER: u32 = 0x002B_2F3B;
pub const SIDEBAR_ACTIVE_BG: u32 = 0x0025_2A38;
pub const SIDEBAR_TEXT: u32 = 0x00C6_CDD9;
pub const SIDEBAR_MUTED: u32 = 0x007E_8698;
pub const SIDEBAR_ACCENT: u32 = 0x007D_D3FC;

pub const PAGE_BG: u32 = 0x00FB_FAF6;
pub const PAGE_SHADOW_OUTER: u32 = 0x0012_141A;
pub const PAGE_SHADOW_INNER: u32 = 0x000D_0F14;
pub const PAGE_BORDER: u32 = 0x00D8_D4C8;
pub const INK_BODY: u32 = 0x001F_232B;
pub const INK_HEADING: u32 = 0x0011_141A;
pub const INK_MUTED: u32 = 0x006B_7280;
pub const QUOTE_BG: u32 = 0x00F3_F0E8;
pub const QUOTE_BAR: u32 = 0x008C_7A5B;
pub const CODE_BG: u32 = 0x00EE_EBE2;
pub const CODE_INK: u32 = 0x002B_3A55;
pub const RULE_COLOR: u32 = 0x00D5_CFC0;
pub const COL_RULE: u32 = 0x00E6_E2D6;

pub const SIDEBAR_W: i32 = 220;
pub const TOC_ROW_H: i32 = 28;
pub const TOC_HEADER_H: i32 = 42;
pub const PAGE_GAP: i32 = 24;
pub const CANVAS_PAD_Y: i32 = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    Regular,
    Bold,
    Italic,
    Code,
}

#[derive(Clone, Debug)]
pub struct StyledRun {
    pub kind: SpanKind,
    pub text: String,
}

#[derive(Clone, Debug)]
pub enum PageLineKind {
    Heading(u8),
    Body,
    Quote,
    ListItem,
    Code,
    Rule,
    Blank,
}

#[derive(Clone, Debug)]
pub struct PageLine {
    pub kind: PageLineKind,
    pub runs: Vec<StyledRun>,
    pub height: i32,
}

#[derive(Clone, Debug)]
pub struct TypesetPage {
    pub chapter: usize,
    pub chapter_title: String,
    /// 1 column in `LayoutMode::Book`, 2 columns in `LayoutMode::Magazine`.
    pub columns: Vec<Vec<PageLine>>,
}

/// Logical page dimensions (at 100% zoom) for the selected layout mode.
pub fn base_page_size(layout: LayoutMode) -> (i32, i32) {
    match layout {
        LayoutMode::Book => (620, 820),
        LayoutMode::Magazine => (820, 820),
    }
}

/// Paginates `pub_doc` into `TypesetPage`s for `layout`.
pub fn paginate(pub_doc: &Publication, layout: LayoutMode) -> Vec<TypesetPage> {
    let (page_w, page_h) = base_page_size(layout);
    let margin_x = 48;
    let header_h = 44;
    let footer_h = 42;
    let body_h = (page_h - header_h - footer_h).max(120);
    let col_count = match layout {
        LayoutMode::Book => 1,
        LayoutMode::Magazine => 2,
    };
    let col_gap = if col_count == 2 { 32 } else { 0 };
    let col_w = ((page_w - margin_x * 2 - col_gap * (col_count - 1)) / col_count).max(120);

    // Approximate character width for wrapping (Geist Sans at 14px ~ 7.6px avg).
    let body_cols = ((col_w as f32) / 7.6).floor().max(18.0) as usize;
    let code_cols = ((col_w as f32 - 16.0) / 7.8).floor().max(16.0) as usize;

    let mut pages: Vec<TypesetPage> = Vec::new();

    for (ch_idx, chapter) in pub_doc.chapters.iter().enumerate() {
        let mut lines: Vec<PageLine> = Vec::new();
        for (bi, block) in chapter.blocks.iter().enumerate() {
            if bi > 0 {
                lines.push(PageLine {
                    kind: PageLineKind::Blank,
                    runs: Vec::new(),
                    height: 10,
                });
            }
            match block {
                PubBlock::Heading { level, text } => {
                    let (px, lh) = heading_metrics(*level);
                    let h_cols = ((col_w as f32) / (px as f32 * 0.56)).floor().max(12.0) as usize;
                    for wrapped in wrap_plain(text, h_cols) {
                        lines.push(PageLine {
                            kind: PageLineKind::Heading(*level),
                            runs: vec![StyledRun {
                                kind: SpanKind::Bold,
                                text: wrapped,
                            }],
                            height: lh,
                        });
                    }
                    if *level == 1 {
                        lines.push(PageLine {
                            kind: PageLineKind::Rule,
                            runs: Vec::new(),
                            height: 14,
                        });
                    }
                }
                PubBlock::Paragraph(spans) => {
                    for runs in wrap_spans(spans, body_cols) {
                        lines.push(PageLine {
                            kind: PageLineKind::Body,
                            runs,
                            height: 22,
                        });
                    }
                }
                PubBlock::Quote(spans) => {
                    let q_cols = body_cols.saturating_sub(4).max(14);
                    for runs in wrap_spans(spans, q_cols) {
                        lines.push(PageLine {
                            kind: PageLineKind::Quote,
                            runs,
                            height: 22,
                        });
                    }
                }
                PubBlock::ListItem(spans) => {
                    let l_cols = body_cols.saturating_sub(3).max(14);
                    for (li, mut runs) in wrap_spans(spans, l_cols).into_iter().enumerate() {
                        if li == 0 {
                            runs.insert(
                                0,
                                StyledRun {
                                    kind: SpanKind::Bold,
                                    text: "• ".to_string(),
                                },
                            );
                        } else {
                            runs.insert(
                                0,
                                StyledRun {
                                    kind: SpanKind::Regular,
                                    text: "  ".to_string(),
                                },
                            );
                        }
                        lines.push(PageLine {
                            kind: PageLineKind::ListItem,
                            runs,
                            height: 22,
                        });
                    }
                }
                PubBlock::CodeBlock(code) => {
                    for raw in code.lines() {
                        let wrapped = if raw.is_empty() {
                            vec![" ".to_string()]
                        } else {
                            wrap_plain(raw, code_cols)
                        };
                        for seg in wrapped {
                            lines.push(PageLine {
                                kind: PageLineKind::Code,
                                runs: vec![StyledRun {
                                    kind: SpanKind::Code,
                                    text: seg,
                                }],
                                height: 20,
                            });
                        }
                    }
                }
                PubBlock::HorizontalRule => {
                    lines.push(PageLine {
                        kind: PageLineKind::Rule,
                        runs: Vec::new(),
                        height: 18,
                    });
                }
            }
        }

        // Flow `lines` into columns and pages for this chapter.
        let mut cur_cols: Vec<Vec<PageLine>> = vec![Vec::new(); col_count as usize];
        let mut col_idx = 0usize;
        let mut cur_y = 0i32;

        for line in lines {
            // Avoid leading blank line at top of a column.
            if cur_y == 0 && matches!(line.kind, PageLineKind::Blank) {
                continue;
            }
            if cur_y + line.height > body_h && cur_y > 0 {
                if col_idx + 1 < col_count as usize {
                    col_idx += 1;
                    cur_y = 0;
                    if matches!(line.kind, PageLineKind::Blank) {
                        continue;
                    }
                } else {
                    pages.push(TypesetPage {
                        chapter: ch_idx,
                        chapter_title: chapter.title.clone(),
                        columns: cur_cols,
                    });
                    cur_cols = vec![Vec::new(); col_count as usize];
                    col_idx = 0;
                    cur_y = 0;
                    if matches!(line.kind, PageLineKind::Blank) {
                        continue;
                    }
                }
            }
            cur_y += line.height;
            cur_cols[col_idx].push(line);
        }

        if cur_cols.iter().any(|c| !c.is_empty()) || pages.iter().all(|p| p.chapter != ch_idx) {
            pages.push(TypesetPage {
                chapter: ch_idx,
                chapter_title: chapter.title.clone(),
                columns: cur_cols,
            });
        }
    }

    if pages.is_empty() {
        pages.push(TypesetPage {
            chapter: 0,
            chapter_title: pub_doc.title.clone(),
            columns: vec![Vec::new(); col_count as usize],
        });
    }

    pages
}

fn heading_metrics(level: u8) -> (u32, i32) {
    match level {
        1 => (24, 34),
        2 => (19, 28),
        3 => (16, 24),
        _ => (15, 22),
    }
}

fn wrap_plain(text: &str, max_cols: usize) -> Vec<String> {
    let max_cols = max_cols.max(8);
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let wlen = word.chars().count();
        let clen = cur.chars().count();
        if clen > 0 && clen + 1 + wlen > max_cols {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn wrap_spans(spans: &[InlineSpan], max_cols: usize) -> Vec<Vec<StyledRun>> {
    let max_cols = max_cols.max(10);
    // Tokenize into `(SpanKind, word_or_space)` tokens so inline styles survive wrapping.
    let mut tokens: Vec<(SpanKind, String)> = Vec::new();
    for span in spans {
        let kind = match span {
            InlineSpan::Text(_) => SpanKind::Regular,
            InlineSpan::Bold(_) => SpanKind::Bold,
            InlineSpan::Italic(_) => SpanKind::Italic,
            InlineSpan::Code(_) => SpanKind::Code,
        };
        let s = span.as_str();
        let mut cur = String::new();
        for ch in s.chars() {
            if ch.is_whitespace() {
                if !cur.is_empty() {
                    tokens.push((kind, std::mem::take(&mut cur)));
                }
                tokens.push((kind, " ".to_string()));
            } else {
                cur.push(ch);
            }
        }
        if !cur.is_empty() {
            tokens.push((kind, cur));
        }
    }

    let mut lines: Vec<Vec<StyledRun>> = Vec::new();
    let mut cur_line: Vec<StyledRun> = Vec::new();
    let mut cur_len = 0usize;

    for (kind, tok) in tokens {
        if tok == " " && cur_len == 0 {
            continue;
        }
        let tlen = tok.chars().count();
        if cur_len > 0 && tok != " " && cur_len + tlen > max_cols {
            trim_trailing_space(&mut cur_line);
            lines.push(std::mem::take(&mut cur_line));
            cur_len = 0;
        }
        if let Some(last) = cur_line.last_mut() {
            if last.kind == kind {
                last.text.push_str(&tok);
            } else {
                cur_line.push(StyledRun { kind, text: tok });
            }
        } else {
            cur_line.push(StyledRun { kind, text: tok });
        }
        cur_len += tlen;
    }

    if !cur_line.is_empty() {
        trim_trailing_space(&mut cur_line);
        lines.push(cur_line);
    }
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

fn trim_trailing_space(runs: &mut Vec<StyledRun>) {
    while let Some(last) = runs.last_mut() {
        let trimmed = last.text.trim_end_matches(' ');
        if trimmed.len() == last.text.len() {
            break;
        }
        last.text.truncate(trimmed.len());
        if last.text.is_empty() {
            runs.pop();
        } else {
            break;
        }
    }
}

/// Cached TrueType faces for fast rendering on every frame.
pub struct FontSet<'a> {
    pub regular: Option<Font<'a>>,
    pub bold: Option<Font<'a>>,
    pub italic: Option<Font<'a>>,
    pub mono: Option<Font<'a>>,
}

impl FontSet<'static> {
    pub fn bundled() -> Self {
        Self {
            regular: Font::new(sex_font::GEIST_SANS),
            bold: Font::new(sex_font::GEIST_SANS_BOLD),
            italic: Font::new(sex_font::GEIST_SANS_ITALIC),
            mono: Font::new(sex_font::GEIST_MONO),
        }
    }
}

impl<'a> FontSet<'a> {
    fn pick(&self, kind: SpanKind) -> Option<&Font<'a>> {
        match kind {
            SpanKind::Regular => self.regular.as_ref(),
            SpanKind::Bold => self.bold.as_ref().or(self.regular.as_ref()),
            SpanKind::Italic => self.italic.as_ref().or(self.regular.as_ref()),
            SpanKind::Code => self.mono.as_ref().or(self.regular.as_ref()),
        }
    }

    /// Draws `text` starting at `(x, baseline_y)` and returns the final pen X in pixels.
    pub fn draw_text(
        &self,
        surface: &mut PixelSurface<'_>,
        x: i32,
        baseline_y: i32,
        text: &str,
        kind: SpanKind,
        px_size: u32,
        color: u32,
        max_x: i32,
    ) -> i32 {
        let Some(font) = self.pick(kind) else {
            return x;
        };
        let px_size = px_size.max(8);
        let size = px_size * 64;
        let cell_w = (px_size as usize + 8).max(14);
        let cell_h = (px_size as usize + 12).max(18);
        let mut acc = vec![0i32; raster::scratch_len(cell_w, cell_h)];
        let mut cov = vec![0u8; cell_w * cell_h];
        let asc = (font.ascender(size) + 128) / raster::FX;
        let mut pen_x = x * raster::FX;
        let max_fx = max_x * raster::FX;

        for ch in text.chars() {
            if pen_x >= max_fx {
                break;
            }
            let Some(glyph) = font.glyph(ch as u32) else {
                pen_x += (px_size as i32 / 2) * raster::FX;
                continue;
            };
            let adv = font.advance(glyph, size);
            let gx = pen_x >> 8;
            let sub_x = pen_x & 0xFF;
            cov.fill(0);
            if font.draw_rendered(
                glyph,
                size,
                sub_x + raster::FX,
                (asc + 2) * raster::FX,
                cell_w,
                cell_h,
                &mut acc,
                &mut cov,
                Synthetic::NONE,
                FontRender::ui_for(color),
            ) {
                let draw_x = gx - 1;
                let draw_y = baseline_y - asc - 2;
                for py in 0..cell_h {
                    let sy = draw_y + py as i32;
                    if sy < 0 || sy >= surface.height as i32 {
                        continue;
                    }
                    for px in 0..cell_w {
                        let a = cov[py * cell_w + px];
                        if a == 0 {
                            continue;
                        }
                        let sx = draw_x + px as i32;
                        if sx < 0 || sx >= surface.width as i32 || sx >= max_x {
                            continue;
                        }
                        let idx = sy as usize * surface.stride as usize + sx as usize;
                        if idx < surface.pixels.len() {
                            surface.pixels[idx] = gamma::blend(color, surface.pixels[idx], a);
                        }
                    }
                }
            }
            pen_x += adv;
        }
        pen_x >> 8
    }

    pub fn measure_text(&self, text: &str, kind: SpanKind, px_size: u32) -> i32 {
        let Some(font) = self.pick(kind) else {
            return text.chars().count() as i32 * (px_size as i32 / 2);
        };
        let size = px_size.max(8) * 64;
        let mut total = 0i32;
        for ch in text.chars() {
            if let Some(g) = font.glyph(ch as u32) {
                total += font.advance(g, size);
            } else {
                total += (px_size as i32 / 2) * raster::FX;
            }
        }
        total >> 8
    }
}

/// Renders the Table of Contents sidebar on the left edge of `surface`.
pub fn render_toc_sidebar(
    surface: &mut PixelSurface<'_>,
    fonts: &FontSet<'_>,
    pub_doc: &Publication,
    active_chapter: usize,
    layout: LayoutMode,
) {
    let vh = surface.height as i32;
    surface.fill_rect(0, 0, SIDEBAR_W, vh, SIDEBAR_BG);
    surface.fill_rect(SIDEBAR_W - 1, 0, 1, vh, SIDEBAR_BORDER);

    fonts.draw_text(
        surface,
        14,
        26,
        "CONTENTS",
        SpanKind::Bold,
        11,
        SIDEBAR_MUTED,
        SIDEBAR_W - 12,
    );
    surface.fill_rect(12, TOC_HEADER_H - 4, SIDEBAR_W - 24, 1, SIDEBAR_BORDER);

    let mut y = TOC_HEADER_H + 4;
    for entry in &pub_doc.toc {
        if y + TOC_ROW_H > vh - 36 {
            break;
        }
        let is_active = entry.chapter == active_chapter;
        if is_active {
            surface.fill_rect(8, y, SIDEBAR_W - 16, TOC_ROW_H - 2, SIDEBAR_ACTIVE_BG);
            surface.fill_rect(8, y + 4, 3, TOC_ROW_H - 10, SIDEBAR_ACCENT);
        }
        let indent = 16 + (entry.depth as i32).min(2) * 12;
        let color = if is_active {
            SIDEBAR_ACCENT
        } else {
            SIDEBAR_TEXT
        };
        fonts.draw_text(
            surface,
            indent,
            y + 18,
            &entry.label,
            if is_active {
                SpanKind::Bold
            } else {
                SpanKind::Regular
            },
            12,
            color,
            SIDEBAR_W - 14,
        );
        y += TOC_ROW_H;
    }

    // Bottom layout mode pill inside sidebar.
    let pill_y = (vh - 30).max(TOC_HEADER_H + 8);
    surface.fill_rect(10, pill_y - 4, SIDEBAR_W - 20, 1, SIDEBAR_BORDER);
    fonts.draw_text(
        surface,
        14,
        pill_y + 14,
        layout.label(),
        SpanKind::Regular,
        11,
        SIDEBAR_MUTED,
        SIDEBAR_W - 12,
    );
}

/// Renders a single `TypesetPage` onto `surface` at `(page_x, page_y)` scaled by `zoom`.
#[allow(clippy::too_many_arguments)]
pub fn render_page(
    surface: &mut PixelSurface<'_>,
    fonts: &FontSet<'_>,
    pub_doc: &Publication,
    page: &TypesetPage,
    page_index: usize,
    total_pages: usize,
    layout: LayoutMode,
    page_x: i32,
    page_y: i32,
    zoom: f32,
) {
    let (bw, bh) = base_page_size(layout);
    let pw = ((bw as f32 * zoom).round() as i32).max(100);
    let ph = ((bh as f32 * zoom).round() as i32).max(120);

    // Drop shadow + crisp border + warm archival paper fill.
    surface.fill_rect(page_x + 6, page_y + 8, pw, ph, PAGE_SHADOW_OUTER);
    surface.fill_rect(page_x + 3, page_y + 4, pw, ph, PAGE_SHADOW_INNER);
    surface.fill_rect(page_x - 1, page_y - 1, pw + 2, ph + 2, PAGE_BORDER);
    surface.fill_rect(page_x, page_y, pw, ph, PAGE_BG);

    let scale = |v: i32| ((v as f32 * zoom).round() as i32).max(1);
    let margin_x = scale(48);
    let header_h = scale(44);
    let footer_h = scale(42);
    let col_count = page.columns.len().max(1) as i32;
    let col_gap = if col_count == 2 { scale(32) } else { 0 };
    let col_w = ((pw - margin_x * 2 - col_gap * (col_count - 1)) / col_count).max(40);

    // Running header.
    let header_px = ((10.0 * zoom).round() as u32).clamp(8, 22);
    let header_text = if page.chapter_title.is_empty() {
        pub_doc.title.as_str()
    } else {
        page.chapter_title.as_str()
    };
    fonts.draw_text(
        surface,
        page_x + margin_x,
        page_y + scale(24),
        header_text,
        SpanKind::Italic,
        header_px,
        INK_MUTED,
        page_x + pw - margin_x,
    );
    surface.fill_rect(
        page_x + margin_x,
        page_y + scale(32),
        pw - margin_x * 2,
        1,
        COL_RULE,
    );

    // Subtle vertical divider between columns in 2-column Magazine mode.
    if col_count == 2 {
        let div_x = page_x + margin_x + col_w + col_gap / 2;
        surface.fill_rect(
            div_x,
            page_y + header_h,
            1,
            (ph - header_h - footer_h).max(1),
            COL_RULE,
        );
    }

    let body_px = ((14.0 * zoom).round() as u32).clamp(9, 32);
    let code_px = ((12.5 * zoom).round() as u32).clamp(8, 28);

    for (ci, col) in page.columns.iter().enumerate() {
        let col_x = page_x + margin_x + (ci as i32) * (col_w + col_gap);
        let col_max_x = col_x + col_w;
        let mut y = page_y + header_h;

        for line in col {
            let lh = scale(line.height);
            match line.kind {
                PageLineKind::Blank => {}
                PageLineKind::Rule => {
                    let ry = y + lh / 2;
                    surface.fill_rect(col_x, ry, col_w, 1, RULE_COLOR);
                }
                PageLineKind::Heading(lvl) => {
                    let (base_px, _) = heading_metrics(lvl);
                    let hpx = ((base_px as f32 * zoom).round() as u32).clamp(11, 44);
                    let baseline = y + (lh * 3) / 4;
                    if let Some(run) = line.runs.first() {
                        fonts.draw_text(
                            surface,
                            col_x,
                            baseline,
                            &run.text,
                            SpanKind::Bold,
                            hpx,
                            INK_HEADING,
                            col_max_x,
                        );
                    }
                }
                PageLineKind::Quote => {
                    surface.fill_rect(col_x, y, col_w, lh, QUOTE_BG);
                    surface.fill_rect(col_x, y, scale(3), lh, QUOTE_BAR);
                    let mut pen_x = col_x + scale(12);
                    let baseline = y + (lh * 3) / 4;
                    for run in &line.runs {
                        let k = if run.kind == SpanKind::Regular {
                            SpanKind::Italic
                        } else {
                            run.kind
                        };
                        pen_x = fonts.draw_text(
                            surface,
                            pen_x,
                            baseline,
                            &run.text,
                            k,
                            body_px,
                            INK_MUTED,
                            col_max_x - scale(6),
                        );
                    }
                }
                PageLineKind::Code => {
                    surface.fill_rect(col_x, y, col_w, lh, CODE_BG);
                    let baseline = y + (lh * 3) / 4;
                    if let Some(run) = line.runs.first() {
                        fonts.draw_text(
                            surface,
                            col_x + scale(8),
                            baseline,
                            &run.text,
                            SpanKind::Code,
                            code_px,
                            CODE_INK,
                            col_max_x - scale(6),
                        );
                    }
                }
                PageLineKind::Body | PageLineKind::ListItem => {
                    let mut pen_x = col_x;
                    let baseline = y + (lh * 3) / 4;
                    for run in &line.runs {
                        if run.kind == SpanKind::Code {
                            let w = fonts.measure_text(&run.text, SpanKind::Code, code_px) + 6;
                            surface.fill_rect(
                                pen_x,
                                y + 2,
                                w.min((col_max_x - pen_x).max(0)),
                                (lh - 4).max(8),
                                CODE_BG,
                            );
                            pen_x = fonts.draw_text(
                                surface,
                                pen_x + 3,
                                baseline,
                                &run.text,
                                SpanKind::Code,
                                code_px,
                                CODE_INK,
                                col_max_x,
                            ) + 3;
                        } else {
                            pen_x = fonts.draw_text(
                                surface,
                                pen_x,
                                baseline,
                                &run.text,
                                run.kind,
                                body_px,
                                INK_BODY,
                                col_max_x,
                            );
                        }
                    }
                }
            }
            y += lh;
        }
    }

    // Running footer with centered page number.
    let footer_str = format!("Page {} of {}", page_index + 1, total_pages.max(1));
    let fw = fonts.measure_text(&footer_str, SpanKind::Regular, header_px);
    let fx = page_x + (pw - fw) / 2;
    let fy = page_y + ph - scale(16);
    fonts.draw_text(
        surface,
        fx,
        fy,
        &footer_str,
        SpanKind::Regular,
        header_px,
        INK_MUTED,
        page_x + pw - margin_x,
    );
}
