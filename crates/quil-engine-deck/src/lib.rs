// SPDX-License-Identifier: GPL-3.0-only
//! Quil Deluxe Presentation engine wrapping `burlesque-core` for `.pptx`, `.odp`, `.deck.md`.

mod text;

use burlesque_core::{
    render_slide, AspectRatio, Deck, Paragraph, SlideElement, SlideLayout, TextAlign, TextBox,
    TextRun, Theme,
};
use quil_engine_api::{
    DocumentEngine, EngineCommand, EngineFactory, EngineKey, EngineKeyCode, EngineKind, EngineMeta,
    EnginePointer, EnginePointerKind, EngineStatus, ExportFormat, PixelSurface,
};
use sex_canvas::Rect;

const TOP_BAR_H: i32 = 28;
const FILMSTRIP_W: i32 = 168;
const NOTES_BAR_H: i32 = 56;

const STAGE_BG: u32 = 0x0016_181D;
const CHROME_BG: u32 = 0x001D_2028;
const CHROME_BORDER: u32 = 0x0031_3642;
const SHADOW_BG: u32 = 0x000B_0D11;
const ACCENT: u32 = 0x00F4_3F5E;
const TEXT_LIGHT: u32 = 0x00E5_E7EB;
const TEXT_MUTED: u32 = 0x0094_A3B8;

pub const DECK_ENGINE_META: EngineMeta = EngineMeta {
    id: "quil-engine-deck",
    name: "Presentations",
    kind: EngineKind::Presentation,
    extensions: &["pptx", "odp", "deck.md"],
    description: "Presentation deck engine powered by Burlesque (.pptx, .odp, .deck.md)",
};

#[derive(Clone, Copy, Debug)]
struct ThumbRect {
    slide_idx: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

fn theme_by_index(idx: usize) -> Theme {
    match idx % 6 {
        0 => Theme::burlesque_velvet(),
        1 => Theme::editorial_light(),
        2 => Theme::midnight_slate(),
        3 => Theme::champagne_ivory(),
        4 => Theme::cyber_prism(),
        _ => Theme::swiss_modern(),
    }
}

/// Blit a `0xAARRGGBB` slide buffer onto `surface` clipped to `[clip_x0..clip_x1) x [clip_y0..clip_y1)`.
#[allow(clippy::too_many_arguments)]
fn blit_argb_clipped(
    surface: &mut PixelSurface<'_>,
    dx: i32,
    dy: i32,
    src_w: u32,
    src_h: u32,
    src: &[u32],
    clip_x0: i32,
    clip_y0: i32,
    clip_x1: i32,
    clip_y1: i32,
) {
    let sw = src_w as i32;
    let sh = src_h as i32;
    let x0 = clip_x0.max(0).min(surface.width as i32);
    let y0 = clip_y0.max(0).min(surface.height as i32);
    let x1 = clip_x1.max(0).min(surface.width as i32);
    let y1 = clip_y1.max(0).min(surface.height as i32);

    let sy_start = (y0 - dy).max(0);
    let sy_end = (y1 - dy).min(sh);
    let sx_start = (x0 - dx).max(0);
    let sx_end = (x1 - dx).min(sw);

    if sy_start >= sy_end || sx_start >= sx_end {
        return;
    }

    let stride = surface.stride as usize;
    for sy in sy_start..sy_end {
        let dst_row = ((dy + sy) as usize) * stride;
        let src_row = (sy as usize) * (src_w as usize);
        for sx in sx_start..sx_end {
            let si = src_row + sx as usize;
            let di = dst_row + (dx + sx) as usize;
            if si < src.len() && di < surface.pixels.len() {
                surface.pixels[di] = src[si] & 0x00FF_FFFF;
            }
        }
    }
}

/// Pluggable Quil Deluxe presentation engine backed by `burlesque-core`.
pub struct DeckEngine {
    deck: Deck,
    path: String,
    current_slide: usize,
    zoom_pct: u16,
    dirty: bool,
    show_filmstrip: bool,
    show_notes: bool,
    theme_index: usize,
    slide_buf: Vec<u32>,
    thumb_buf: Vec<u32>,
    thumb_rects: Vec<ThumbRect>,
}

impl Default for DeckEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DeckEngine {
    pub fn new() -> Self {
        let mut engine = Self {
            deck: Deck::new(AspectRatio::Ratio16x9),
            path: "Untitled.pptx".to_string(),
            current_slide: 0,
            zoom_pct: 100,
            dirty: false,
            show_filmstrip: true,
            show_notes: false,
            theme_index: 0,
            slide_buf: Vec::new(),
            thumb_buf: Vec::new(),
            thumb_rects: Vec::new(),
        };
        let _ = engine.new_blank("Untitled Presentation");
        engine
    }

    /// Active slide index (0-based).
    pub fn current_slide_index(&self) -> usize {
        self.current_slide
    }

    /// Total number of slides in the deck.
    pub fn slide_count(&self) -> usize {
        self.deck.slide_count()
    }

    /// Read-only access to the underlying `burlesque_core::Deck`.
    pub fn deck(&self) -> &Deck {
        &self.deck
    }

    fn clamp_current_slide(&mut self) {
        if self.deck.slides.is_empty() {
            self.deck.add_slide(SlideLayout::TitleSlide);
        }
        if self.current_slide >= self.deck.slides.len() {
            self.current_slide = self.deck.slides.len() - 1;
        }
    }

    fn add_content_slide(&mut self) {
        let n = self.deck.slides.len() + 1;
        let w = self.deck.width();
        let h = self.deck.height();
        let slide = self.deck.add_slide(SlideLayout::TitleAndBody);
        slide.title = format!("Slide {n}");

        let mut heading = Paragraph::new();
        heading.push_run(TextRun::plain(format!("Slide {n}"), 48.0).bold());
        slide.add_element(SlideElement::TextBox(
            TextBox::new(Rect::new(w * 0.08, h * 0.10, w * 0.84, h * 0.16)).with_paragraph(heading),
        ));

        let mut body = Paragraph::bullet("Add key point here", 28.0, 1);
        body.alignment = TextAlign::Left;
        slide.add_element(SlideElement::TextBox(
            TextBox::new(Rect::new(w * 0.08, h * 0.30, w * 0.84, h * 0.54)).with_paragraph(body),
        ));

        self.current_slide = self.deck.slides.len() - 1;
        self.dirty = true;
    }

    fn slide_plain_text(slide: &burlesque_core::Slide) -> String {
        let mut out = String::new();
        if !slide.title.is_empty() {
            out.push_str(&slide.title);
            out.push('\n');
        }
        for elem in &slide.elements {
            if let SlideElement::TextBox(tb) = elem {
                let txt = tb.plain_text();
                if !txt.is_empty() {
                    out.push_str(&txt);
                    out.push('\n');
                }
            }
        }
        let notes = slide.notes();
        if !notes.is_empty() {
            out.push_str("Notes: ");
            out.push_str(notes);
            out.push('\n');
        }
        out
    }
}

impl DocumentEngine for DeckEngine {
    fn meta(&self) -> EngineMeta {
        DECK_ENGINE_META
    }

    fn open(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let lower = path.to_ascii_lowercase();
        let deck = if lower.ends_with(".pptx") {
            Deck::open_pptx(bytes).map_err(|e| e.to_string())?
        } else if lower.ends_with(".odp") {
            Deck::open_odp(bytes).map_err(|e| e.to_string())?
        } else if lower.ends_with(".key") {
            Deck::open_keynote(bytes).map_err(|e| e.to_string())?
        } else if lower.ends_with(".md") || lower.ends_with(".deck.md") {
            let text = std::str::from_utf8(bytes)
                .map_err(|e| format!("Markdown deck is not valid UTF-8: {e}"))?;
            Deck::from_markdown(text).map_err(|e| e.to_string())?
        } else if bytes.starts_with(b"PK\x03\x04") {
            Deck::open_pptx(bytes)
                .or_else(|_| Deck::open_odp(bytes))
                .map_err(|e| e.to_string())?
        } else {
            let text = std::str::from_utf8(bytes)
                .map_err(|e| format!("Unsupported presentation format: {e}"))?;
            Deck::from_markdown(text).map_err(|e| e.to_string())?
        };

        self.deck = deck;
        self.path = path.to_string();
        if self.deck.metadata.title.is_empty() {
            self.deck.metadata.title = path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(path)
                .to_string();
        }
        self.current_slide = 0;
        self.clamp_current_slide();
        self.dirty = false;
        Ok(())
    }

    fn new_blank(&mut self, title: &str) -> Result<(), String> {
        let clean = if title.trim().is_empty() {
            "Untitled Presentation"
        } else {
            title.trim()
        };
        let mut deck = Deck::new(AspectRatio::Ratio16x9).with_theme(theme_by_index(self.theme_index));
        deck.metadata.title = clean.to_string();

        let w = deck.width();
        let h = deck.height();
        let slide = deck.add_slide(SlideLayout::TitleSlide);
        slide.title = clean.to_string();

        let mut p_title = Paragraph::new();
        p_title.alignment = TextAlign::Center;
        p_title.push_run(TextRun::plain(clean, 64.0).bold());
        slide.add_element(SlideElement::TextBox(
            TextBox::new(Rect::new(w * 0.10, h * 0.32, w * 0.80, h * 0.22)).with_paragraph(p_title),
        ));

        let mut p_sub = Paragraph::new();
        p_sub.alignment = TextAlign::Center;
        p_sub.push_run(TextRun::plain("Quil Deluxe Presentation", 30.0));
        slide.add_element(SlideElement::TextBox(
            TextBox::new(Rect::new(w * 0.15, h * 0.56, w * 0.70, h * 0.14)).with_paragraph(p_sub),
        ));

        self.deck = deck;
        self.path = format!("{clean}.pptx");
        self.current_slide = 0;
        self.dirty = false;
        Ok(())
    }

    fn render(&mut self, surface: &mut PixelSurface<'_>) {
        let vw = surface.width as i32;
        let vh = surface.height as i32;
        if vw <= 0 || vh <= 0 {
            return;
        }
        self.clamp_current_slide();

        surface.clear(STAGE_BG);

        let filmstrip_w = if self.show_filmstrip && vw >= 480 { FILMSTRIP_W } else { 0 };
        let notes_h = if self.show_notes && vh >= 220 { NOTES_BAR_H } else { 0 };
        let stage_x0 = filmstrip_w;
        let stage_y0 = TOP_BAR_H;
        let stage_w = (vw - filmstrip_w).max(1);
        let stage_h = (vh - TOP_BAR_H - notes_h).max(1);

        // 1. Filmstrip sidebar
        self.thumb_rects.clear();
        if filmstrip_w > 0 {
            surface.fill_rect(0, TOP_BAR_H, filmstrip_w, vh - TOP_BAR_H, CHROME_BG);
            surface.fill_rect(filmstrip_w - 1, TOP_BAR_H, 1, vh - TOP_BAR_H, CHROME_BORDER);

            let tw = (filmstrip_w - 36).max(64) as u32;
            let th = ((tw as f32 / self.deck.aspect_ratio.ratio()).round() as u32).clamp(36, 120);
            let needed = (tw as usize) * (th as usize);
            if self.thumb_buf.len() < needed {
                self.thumb_buf.resize(needed, 0);
            }

            let mut ty = TOP_BAR_H + 12;
            for (idx, slide) in self.deck.slides.iter().enumerate() {
                if ty + th as i32 > vh - 8 {
                    break;
                }
                let tx = 24;
                let is_cur = idx == self.current_slide;
                if is_cur {
                    surface.fill_rect(tx - 3, ty - 3, tw as i32 + 6, th as i32 + 6, ACCENT);
                } else {
                    surface.fill_rect(tx - 1, ty - 1, tw as i32 + 2, th as i32 + 2, CHROME_BORDER);
                }
                render_slide(
                    slide,
                    &self.deck.theme,
                    self.deck.aspect_ratio,
                    &mut self.thumb_buf[..needed],
                    tw,
                    th,
                );
                blit_argb_clipped(
                    surface,
                    tx,
                    ty,
                    tw,
                    th,
                    &self.thumb_buf[..needed],
                    0,
                    TOP_BAR_H,
                    filmstrip_w - 2,
                    vh,
                );

                // Slide number label on left
                let num = format!("{}", idx + 1);
                text::draw_text_clipped(
                    surface,
                    &num,
                    6,
                    ty + 2,
                    11.0,
                    if is_cur { ACCENT } else { TEXT_MUTED },
                    is_cur,
                    2,
                    TOP_BAR_H,
                    tx - 2,
                    vh,
                );

                self.thumb_rects.push(ThumbRect {
                    slide_idx: idx,
                    x: tx - 3,
                    y: ty - 3,
                    w: tw as i32 + 6,
                    h: th as i32 + 6,
                });
                ty += th as i32 + 14;
            }
        }

        // 2. Main slide stage
        let pad = 24;
        let avail_w = (stage_w - pad * 2).max(32) as f32;
        let avail_h = (stage_h - pad * 2).max(32) as f32;
        let ratio = self.deck.aspect_ratio.ratio();
        let (fit_w, fit_h) = if avail_w / avail_h > ratio {
            (avail_h * ratio, avail_h)
        } else {
            (avail_w, avail_w / ratio)
        };
        let zoom = self.zoom_pct as f32 / 100.0;
        let sw = (fit_w * zoom).round().clamp(32.0, 2560.0) as u32;
        let sh = (fit_h * zoom).round().clamp(24.0, 1440.0) as u32;

        let needed = (sw as usize) * (sh as usize);
        if self.slide_buf.len() < needed {
            self.slide_buf.resize(needed, 0);
        }

        if let Some(slide) = self.deck.slides.get(self.current_slide) {
            render_slide(
                slide,
                &self.deck.theme,
                self.deck.aspect_ratio,
                &mut self.slide_buf[..needed],
                sw,
                sh,
            );
            let sx = stage_x0 + (stage_w - sw as i32) / 2;
            let sy = stage_y0 + (stage_h - sh as i32) / 2;

            // Drop shadow
            surface.fill_rect(sx + 6, sy + 6, sw as i32, sh as i32, SHADOW_BG);
            blit_argb_clipped(
                surface,
                sx,
                sy,
                sw,
                sh,
                &self.slide_buf[..needed],
                stage_x0,
                stage_y0,
                vw,
                vh - notes_h,
            );
        }

        // 3. Optional speaker notes bar
        if notes_h > 0 {
            let ny = vh - notes_h;
            surface.fill_rect(stage_x0, ny, stage_w, notes_h, CHROME_BG);
            surface.fill_rect(stage_x0, ny, stage_w, 1, CHROME_BORDER);
            let notes = self
                .deck
                .slides
                .get(self.current_slide)
                .map(|s| s.notes())
                .unwrap_or("");
            let label = if notes.is_empty() {
                "Speaker notes: (none)".to_string()
            } else {
                format!("Speaker notes: {notes}")
            };
            text::draw_text_clipped(
                surface,
                &label,
                stage_x0 + 12,
                ny + 12,
                12.5,
                TEXT_MUTED,
                false,
                stage_x0 + 8,
                ny + 2,
                vw - 8,
                vh - 4,
            );
        }

        // 4. Top header bar
        surface.fill_rect(0, 0, vw, TOP_BAR_H, CHROME_BG);
        surface.fill_rect(0, TOP_BAR_H - 1, vw, 1, CHROME_BORDER);
        let dirty_mark = if self.dirty { " *" } else { "" };
        let title = if self.deck.metadata.title.is_empty() {
            "Untitled Deck"
        } else {
            &self.deck.metadata.title
        };
        let header = format!(
            "{}{}  |  Slide {} / {}  |  {}  |  {}%",
            title,
            dirty_mark,
            self.current_slide + 1,
            self.deck.slide_count(),
            self.deck.theme.name,
            self.zoom_pct
        );
        text::draw_text_clipped(
            surface,
            &header,
            12,
            7,
            12.5,
            TEXT_LIGHT,
            false,
            8,
            0,
            vw - 8,
            TOP_BAR_H,
        );
    }

    fn handle_key(&mut self, key: EngineKey) -> bool {
        let mod_held = key.ctrl || key.sup;
        if mod_held {
            match key.code {
                EngineKeyCode::Char('+') | EngineKeyCode::Char('=') => {
                    self.zoom_pct = (self.zoom_pct + 10).min(300);
                    return true;
                }
                EngineKeyCode::Char('-') => {
                    self.zoom_pct = self.zoom_pct.saturating_sub(10).max(25);
                    return true;
                }
                EngineKeyCode::Char('0') => {
                    self.zoom_pct = 100;
                    return true;
                }
                EngineKeyCode::Char('n') | EngineKeyCode::Char('N') => {
                    self.add_content_slide();
                    return true;
                }
                EngineKeyCode::Char('d') | EngineKeyCode::Char('D') => {
                    if let Some(new_idx) = self.deck.duplicate_slide(self.current_slide) {
                        self.current_slide = new_idx;
                        self.dirty = true;
                        return true;
                    }
                    return false;
                }
                EngineKeyCode::Delete | EngineKeyCode::Backspace => {
                    if self.deck.slides.len() > 1 {
                        self.deck.remove_slide(self.current_slide);
                        self.clamp_current_slide();
                        self.dirty = true;
                        return true;
                    }
                    return false;
                }
                _ => {}
            }
        }

        match key.code {
            EngineKeyCode::Right
            | EngineKeyCode::Down
            | EngineKeyCode::PageDown
            | EngineKeyCode::Char(' ') => {
                if self.current_slide + 1 < self.deck.slides.len() {
                    self.current_slide += 1;
                    return true;
                }
                false
            }
            EngineKeyCode::Left | EngineKeyCode::Up | EngineKeyCode::PageUp => {
                if self.current_slide > 0 {
                    self.current_slide -= 1;
                    return true;
                }
                false
            }
            EngineKeyCode::Home => {
                if self.current_slide != 0 {
                    self.current_slide = 0;
                    return true;
                }
                false
            }
            EngineKeyCode::End => {
                let last = self.deck.slides.len().saturating_sub(1);
                if self.current_slide != last {
                    self.current_slide = last;
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn handle_pointer(&mut self, ptr: EnginePointer) -> bool {
        match ptr.kind {
            EnginePointerKind::Wheel(delta) => {
                if delta < 0 && self.current_slide + 1 < self.deck.slides.len() {
                    self.current_slide += 1;
                    true
                } else if delta > 0 && self.current_slide > 0 {
                    self.current_slide -= 1;
                    true
                } else {
                    false
                }
            }
            EnginePointerKind::Down(0) => {
                if let Some(hit) = self.thumb_rects.iter().find(|r| {
                    ptr.x >= r.x && ptr.x < r.x + r.w && ptr.y >= r.y && ptr.y < r.y + r.h
                }) {
                    self.current_slide = hit.slide_idx;
                    self.clamp_current_slide();
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn status(&self) -> EngineStatus {
        EngineStatus {
            summary: format!("Presentations · {}", self.deck.theme.name),
            position: format!(
                "Slide {} / {}",
                (self.current_slide + 1).min(self.deck.slide_count().max(1)),
                self.deck.slide_count().max(1)
            ),
            dirty: self.dirty,
            zoom_pct: self.zoom_pct,
        }
    }

    fn commands(&self) -> Vec<EngineCommand> {
        vec![
            EngineCommand { id: "deck.new_slide".into(), label: "New Slide".into(), shortcut: Some("Ctrl+N".into()) },
            EngineCommand { id: "deck.duplicate_slide".into(), label: "Duplicate Slide".into(), shortcut: Some("Ctrl+D".into()) },
            EngineCommand { id: "deck.delete_slide".into(), label: "Delete Slide".into(), shortcut: None },
            EngineCommand { id: "deck.next_slide".into(), label: "Next Slide".into(), shortcut: Some("Right".into()) },
            EngineCommand { id: "deck.prev_slide".into(), label: "Previous Slide".into(), shortcut: Some("Left".into()) },
            EngineCommand { id: "deck.cycle_theme".into(), label: "Cycle Theme".into(), shortcut: None },
            EngineCommand { id: "deck.toggle_filmstrip".into(), label: "Toggle Slide Filmstrip".into(), shortcut: None },
            EngineCommand { id: "deck.toggle_notes".into(), label: "Toggle Speaker Notes".into(), shortcut: None },
            EngineCommand { id: "deck.zoom_in".into(), label: "Zoom In".into(), shortcut: Some("Ctrl+=".into()) },
            EngineCommand { id: "deck.zoom_out".into(), label: "Zoom Out".into(), shortcut: Some("Ctrl+-".into()) },
            EngineCommand { id: "deck.zoom_reset".into(), label: "Reset Zoom".into(), shortcut: Some("Ctrl+0".into()) },
        ]
    }

    fn run_command(&mut self, id: &str) -> Result<Option<String>, String> {
        match id {
            "deck.new_slide" => {
                self.add_content_slide();
                Ok(Some(format!("Added slide {}", self.current_slide + 1)))
            }
            "deck.duplicate_slide" => {
                if let Some(new_idx) = self.deck.duplicate_slide(self.current_slide) {
                    self.current_slide = new_idx;
                    self.dirty = true;
                    Ok(Some(format!("Duplicated slide {}", new_idx + 1)))
                } else {
                    Err("Could not duplicate slide".into())
                }
            }
            "deck.delete_slide" => {
                if self.deck.slides.len() <= 1 {
                    return Err("Cannot delete the last remaining slide".into());
                }
                self.deck.remove_slide(self.current_slide);
                self.clamp_current_slide();
                self.dirty = true;
                Ok(Some("Deleted slide".into()))
            }
            "deck.next_slide" => {
                if self.current_slide + 1 < self.deck.slides.len() {
                    self.current_slide += 1;
                }
                Ok(Some(format!("Slide {}", self.current_slide + 1)))
            }
            "deck.prev_slide" => {
                self.current_slide = self.current_slide.saturating_sub(1);
                Ok(Some(format!("Slide {}", self.current_slide + 1)))
            }
            "deck.cycle_theme" => {
                self.theme_index = (self.theme_index + 1) % 6;
                let theme = theme_by_index(self.theme_index);
                let name = theme.name.clone();
                self.deck.set_theme(theme);
                self.dirty = true;
                Ok(Some(format!("Theme: {name}")))
            }
            "deck.toggle_filmstrip" => {
                self.show_filmstrip = !self.show_filmstrip;
                Ok(Some(if self.show_filmstrip { "Filmstrip shown" } else { "Filmstrip hidden" }.into()))
            }
            "deck.toggle_notes" => {
                self.show_notes = !self.show_notes;
                Ok(Some(if self.show_notes { "Speaker notes shown" } else { "Speaker notes hidden" }.into()))
            }
            "deck.zoom_in" => { self.zoom_pct = (self.zoom_pct + 10).min(300); Ok(Some(format!("Zoom {}%", self.zoom_pct))) }
            "deck.zoom_out" => { self.zoom_pct = self.zoom_pct.saturating_sub(10).max(25); Ok(Some(format!("Zoom {}%", self.zoom_pct))) }
            "deck.zoom_reset" => { self.zoom_pct = 100; Ok(Some("Zoom 100%".into())) }
            _ => Err(format!("Unknown deck command: {id}")),
        }
    }

    fn save(&mut self) -> Result<Vec<u8>, String> {
        let lower = self.path.to_ascii_lowercase();
        let bytes = if lower.ends_with(".odp") {
            self.deck.export_odp().map_err(|e| e.to_string())?
        } else if lower.ends_with(".md") || lower.ends_with(".deck.md") {
            self.deck.to_markdown().into_bytes()
        } else {
            self.deck.export_pptx().map_err(|e| e.to_string())?
        };
        self.dirty = false;
        Ok(bytes)
    }

    fn export(&mut self, format: ExportFormat) -> Result<Vec<u8>, String> {
        match format {
            ExportFormat::Pptx => self.deck.export_pptx().map_err(|e| e.to_string()),
            ExportFormat::Pdf => self.deck.export_pdf().map_err(|e| e.to_string()),
            ExportFormat::Markdown => Ok(self.deck.to_markdown().into_bytes()),
            ExportFormat::PlainText => {
                let mut out = String::new();
                for (i, slide) in self.deck.slides.iter().enumerate() {
                    out.push_str(&format!("--- Slide {} ---\n", i + 1));
                    out.push_str(&Self::slide_plain_text(slide));
                    out.push('\n');
                }
                Ok(out.into_bytes())
            }
            other => Err(format!("Export to {other:?} is not supported by Presentations")),
        }
    }

    fn search(&mut self, query: &str) -> usize {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return 0;
        }
        let mut first = None;
        let mut count = 0;
        for (idx, slide) in self.deck.slides.iter().enumerate() {
            if Self::slide_plain_text(slide).to_ascii_lowercase().contains(&q) {
                if first.is_none() {
                    first = Some(idx);
                }
                count += 1;
            }
        }
        if let Some(idx) = first {
            self.current_slide = idx;
        }
        count
    }
}

/// Factory for instantiating [`DeckEngine`] inside Quil's `EngineRegistry`.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeckEngineFactory;

impl EngineFactory for DeckEngineFactory {
    fn meta(&self) -> EngineMeta {
        DECK_ENGINE_META
    }

    fn create(&self) -> Box<dyn DocumentEngine> {
        Box::new(DeckEngine::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: EngineKeyCode) -> EngineKey {
        EngineKey { code, ctrl: false, shift: false, alt: false, sup: false }
    }

    fn ctrl_key(code: EngineKeyCode) -> EngineKey {
        EngineKey { code, ctrl: true, shift: false, alt: false, sup: false }
    }

    #[test]
    fn new_blank_and_render_non_empty_pixels() {
        let factory = DeckEngineFactory;
        let mut engine = factory.create();
        engine.new_blank("Product Keynote").expect("new_blank");

        let mut buf = vec![0u32; 800 * 480];
        let mut surf = PixelSurface { pixels: &mut buf, width: 800, height: 480, stride: 800 };
        engine.render(&mut surf);

        let distinct: std::collections::HashSet<u32> = buf.iter().copied().collect();
        assert!(distinct.len() > 6, "expected themed slide + filmstrip chrome, got {} colors", distinct.len());
        assert_eq!(engine.status().position, "Slide 1 / 1");
    }

    #[test]
    fn slide_creation_navigation_and_zoom() {
        let mut engine = DeckEngine::new();
        engine.new_blank("Roadmap").expect("new_blank");
        assert_eq!(engine.slide_count(), 1);

        assert!(engine.handle_key(ctrl_key(EngineKeyCode::Char('n'))));
        assert_eq!(engine.slide_count(), 2);
        assert_eq!(engine.current_slide_index(), 1);

        assert!(engine.handle_key(key(EngineKeyCode::Left)));
        assert_eq!(engine.current_slide_index(), 0);
        assert!(engine.handle_key(key(EngineKeyCode::Right)));
        assert_eq!(engine.current_slide_index(), 1);

        assert!(engine.handle_key(ctrl_key(EngineKeyCode::Char('+'))));
        assert_eq!(engine.status().zoom_pct, 110);
        assert!(engine.handle_key(ctrl_key(EngineKeyCode::Char('0'))));
        assert_eq!(engine.status().zoom_pct, 100);
    }

    #[test]
    fn save_roundtrip_and_export() {
        let mut engine = DeckEngine::new();
        engine.new_blank("Architecture").expect("new_blank");
        engine.run_command("deck.new_slide").expect("new_slide");
        assert_eq!(engine.slide_count(), 2);

        let pptx = engine.save().expect("save pptx");
        assert!(pptx.starts_with(b"PK"), "PPTX must be a ZIP container");
        assert!(!engine.status().dirty);

        let mut reopened = DeckEngine::new();
        reopened.open("Architecture.pptx", &pptx).expect("reopen pptx");
        assert_eq!(reopened.slide_count(), 2);

        let pdf = engine.export(ExportFormat::Pdf).expect("export pdf");
        assert!(pdf.starts_with(b"%PDF-"));

        let md = engine.export(ExportFormat::Markdown).expect("export md");
        let md_str = String::from_utf8_lossy(&md);
        assert!(md_str.contains("Architecture"));

        let mut from_md = DeckEngine::new();
        from_md.open("slides.deck.md", &md).expect("open deck.md");
        assert!(from_md.slide_count() >= 1);
    }
}
