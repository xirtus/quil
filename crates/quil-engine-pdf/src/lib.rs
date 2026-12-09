// SPDX-License-Identifier: GPL-3.0-only
//! Pluggable PDF viewer & annotator engine for Quil.
//!
//! Renders multi-page PDFs with `hayro` 0.9.0 centered on a dark canvas with
//! soft drop shadows, supports scrolling/pagination/zoom, and uses `vellum-edit`
//! for incremental annotation edits and saving.

mod blank;
mod render;

use hayro::hayro_syntax::Pdf;
use quil_engine_api::{
    DocumentEngine, EngineCommand, EngineFactory, EngineKey, EngineKeyCode, EngineKind, EngineMeta,
    EnginePointer, EnginePointerKind, EngineStatus, ExportFormat, PixelSurface,
};
use render::RenderPool;
use sex_font::{gamma, raster, Font, Render as FontRender, Synthetic};
use vellum_edit::{AnnotKind, AnnotStyle, Editor, NewAnnot, NoteIcon};

/// Static metadata for the PDF engine.
pub const META: EngineMeta = EngineMeta {
    id: "quil-pdf",
    name: "PDF Viewer & Annotator",
    kind: EngineKind::Pdf,
    extensions: &["pdf"],
    description: "Multi-page PDF viewer and incremental annotator powered by hayro and vellum-edit",
};

const CANVAS_BG: u32 = 0x001E_2028;
const SHADOW_OUTER: u32 = 0x0014_161C;
const SHADOW_INNER: u32 = 0x000F_1015;
const PAGE_BORDER: u32 = 0x0034_3846;
const BADGE_BG: u32 = 0x0028_2B36;
const BADGE_FG: u32 = 0x00C8_CEDB;
const PAGE_GAP: i32 = 24;
const CANVAS_PAD_Y: i32 = 24;
const CANVAS_PAD_X: i32 = 32;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 4.0;
const ZOOM_STEP: f32 = 0.15;

/// Factory registered in `quil_engine_api::EngineRegistry`.
#[derive(Clone, Copy, Debug, Default)]
pub struct PdfEngineFactory;

impl EngineFactory for PdfEngineFactory {
    fn meta(&self) -> EngineMeta {
        META
    }

    fn create(&self) -> Box<dyn DocumentEngine> {
        Box::new(PdfEngine::new())
    }
}

/// Quil `DocumentEngine` implementation for PDF viewing and annotation.
pub struct PdfEngine {
    title: String,
    raw_bytes: Vec<u8>,
    pdf: Option<Pdf>,
    pool: RenderPool,
    /// Per-page base dimensions in PDF points `(width, height)`.
    page_sizes: Vec<(f32, f32)>,
    /// Cached per-page annotation counts from `vellum-edit`.
    annot_counts: Vec<usize>,
    /// Whether incremental annotations have been applied since open.
    dirty: bool,
    /// Current zoom scale (`1.0` = 100%, 72 DPI).
    zoom: f32,
    /// Vertical scroll offset in pixels from the top of the document canvas.
    scroll_y: i32,
    /// Horizontal pan offset in pixels (when zoomed wider than the viewport).
    scroll_x: i32,
    /// 0-based active page index (tracks the top-most visible page).
    current_page: usize,
    /// Last rendered viewport dimensions (used by Fit Width and scroll clamping).
    viewport_w: u32,
    viewport_h: u32,
}

impl Default for PdfEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfEngine {
    pub fn new() -> Self {
        Self {
            title: String::from("Untitled.pdf"),
            raw_bytes: Vec::new(),
            pdf: None,
            pool: RenderPool::new(),
            page_sizes: Vec::new(),
            annot_counts: Vec::new(),
            dirty: false,
            zoom: 1.0,
            scroll_y: 0,
            scroll_x: 0,
            current_page: 0,
            viewport_w: 800,
            viewport_h: 600,
        }
    }

    /// Number of pages in the currently open PDF.
    pub fn page_count(&self) -> usize {
        self.page_sizes.len()
    }

    /// 0-based index of the currently active page.
    pub fn current_page(&self) -> usize {
        self.current_page
    }

    /// Current zoom factor (`1.0` = 100%).
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Returns the number of annotations on the current page (via `vellum-edit`).
    pub fn current_page_annotation_count(&self) -> usize {
        self.annot_counts.get(self.current_page).copied().unwrap_or(0)
    }

    fn load_bytes(&mut self, bytes: Vec<u8>, dirty: bool) -> Result<(), String> {
        let pdf = Pdf::new(bytes.clone()).map_err(|e| format!("Failed to parse PDF: {e:?}"))?;
        let page_sizes: Vec<(f32, f32)> = pdf
            .pages()
            .iter()
            .map(|p| p.render_dimensions())
            .collect();
        if page_sizes.is_empty() {
            return Err("PDF contains no pages".to_string());
        }
        let annot_counts = match Editor::open(bytes.clone()) {
            Ok(ed) => (0..page_sizes.len())
                .map(|p| ed.annotations(p).map_or(0, |a| a.len()))
                .collect(),
            Err(_) => vec![0; page_sizes.len()],
        };
        self.raw_bytes = bytes;
        self.pdf = Some(pdf);
        self.page_sizes = page_sizes;
        self.annot_counts = annot_counts;
        self.dirty = dirty;
        self.pool.invalidate();
        self.current_page = self.current_page.min(self.page_sizes.len().saturating_sub(1));
        self.clamp_scroll();
        Ok(())
    }

    /// Vertical layout metrics `(y_top, scaled_w, scaled_h)` for each page, plus total canvas height.
    fn page_layout(&self) -> (Vec<(i32, i32, i32)>, i32) {
        let mut rects = Vec::with_capacity(self.page_sizes.len());
        let mut y = CANVAS_PAD_Y;
        for &(pw, ph) in &self.page_sizes {
            let sw = ((pw * self.zoom).round() as i32).max(1);
            let sh = ((ph * self.zoom).round() as i32).max(1);
            rects.push((y, sw, sh));
            y += sh + PAGE_GAP;
        }
        let total_h = if rects.is_empty() {
            CANVAS_PAD_Y * 2
        } else {
            y - PAGE_GAP + CANVAS_PAD_Y
        };
        (rects, total_h)
    }

    fn clamp_scroll(&mut self) {
        let (rects, total_h) = self.page_layout();
        let max_y = (total_h - self.viewport_h as i32).max(0);
        self.scroll_y = self.scroll_y.clamp(0, max_y);

        let max_page_w = rects.iter().map(|r| r.1).max().unwrap_or(0);
        let max_x = ((max_page_w + CANVAS_PAD_X * 2) - self.viewport_w as i32).max(0) / 2;
        self.scroll_x = self.scroll_x.clamp(-max_x, max_x);

        self.sync_current_page(&rects);
    }

    fn sync_current_page(&mut self, rects: &[(i32, i32, i32)]) {
        if rects.is_empty() {
            self.current_page = 0;
            return;
        }
        let probe_y = self.scroll_y + (self.viewport_h as i32 / 3);
        let mut best = 0;
        for (i, &(py, _, ph)) in rects.iter().enumerate() {
            if py <= probe_y {
                best = i;
            }
            if probe_y >= py && probe_y < py + ph + PAGE_GAP {
                best = i;
                break;
            }
        }
        self.current_page = best;
    }

    fn goto_page(&mut self, page: usize) -> bool {
        if self.page_sizes.is_empty() {
            return false;
        }
        let target = page.min(self.page_sizes.len() - 1);
        let (rects, _) = self.page_layout();
        if let Some(&(py, _, _)) = rects.get(target) {
            let new_scroll = (py - CANVAS_PAD_Y).max(0);
            let changed = self.current_page != target || self.scroll_y != new_scroll;
            self.current_page = target;
            self.scroll_y = new_scroll;
            self.clamp_scroll();
            return changed;
        }
        false
    }

    fn set_zoom(&mut self, new_zoom: f32) -> bool {
        let clamped = new_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        if (clamped - self.zoom).abs() < 1e-4 {
            return false;
        }
        let page = self.current_page;
        self.zoom = clamped;
        self.pool.invalidate();
        self.goto_page(page);
        true
    }

    fn fit_width(&mut self) -> bool {
        let Some(&(pw, _)) = self.page_sizes.get(self.current_page) else {
            return false;
        };
        let avail = (self.viewport_w as i32 - CANVAS_PAD_X * 2).max(64) as f32;
        self.set_zoom(avail / pw.max(1.0))
    }

    /// Adds a sticky note annotation on the current page via `vellum-edit` and reloads the preview.
    pub fn add_sticky_note(&mut self, text: &str) -> Result<(), String> {
        if self.raw_bytes.is_empty() {
            return Err("No PDF document open".to_string());
        }
        let page = self.current_page;
        let mut ed = Editor::open(self.raw_bytes.clone())
            .map_err(|e| format!("Current PDF does not support incremental annotation edits: {e}"))?;
        let info = ed
            .page_info(page)
            .map_err(|e| format!("Failed to inspect page {page}: {e}"))?;
        let x = info.crop_box[0] + 54.0;
        let y = (info.crop_box[3] - 96.0).max(info.crop_box[1] + 24.0);
        let annot = NewAnnot {
            kind: AnnotKind::Note {
                at: (x, y),
                icon: NoteIcon::Comment,
            },
            style: AnnotStyle {
                color: [1.0, 0.86, 0.25],
                opacity: 1.0,
                author: Some("Quil".to_string()),
                contents: Some(text.to_string()),
                date: None,
            },
        };
        ed.add_annotation(page, &annot)
            .map_err(|e| format!("Failed to add annotation: {e}"))?;
        let updated = ed
            .save_incremental()
            .map_err(|e| format!("Failed to serialize annotated PDF: {e}"))?;
        self.load_bytes(updated, true)
    }
}

impl DocumentEngine for PdfEngine {
    fn meta(&self) -> EngineMeta {
        META
    }

    fn open(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.title = path
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("document.pdf")
            .to_string();
        self.scroll_y = 0;
        self.scroll_x = 0;
        self.current_page = 0;
        self.load_bytes(bytes.to_vec(), false)
    }

    fn new_blank(&mut self, title: &str) -> Result<(), String> {
        let clean = if title.trim().is_empty() {
            "Untitled"
        } else {
            title.trim()
        };
        self.title = if clean.to_ascii_lowercase().ends_with(".pdf") {
            clean.to_string()
        } else {
            format!("{clean}.pdf")
        };
        self.scroll_y = 0;
        self.scroll_x = 0;
        self.current_page = 0;
        let bytes = blank::generate_blank_pdf(clean);
        self.load_bytes(bytes, false)
    }

    fn render(&mut self, surface: &mut PixelSurface<'_>) {
        self.viewport_w = surface.width.max(1);
        self.viewport_h = surface.height.max(1);
        surface.clear(CANVAS_BG);

        if self.pdf.is_none() {
            draw_label(surface, 24, 32, "No PDF document loaded", BADGE_FG, 15);
            return;
        }

        let (rects, _) = self.page_layout();
        self.sync_current_page(&rects);

        let vw = surface.width as i32;
        let vh = surface.height as i32;
        let zoom = self.zoom;
        let scroll_y = self.scroll_y;
        let scroll_x = self.scroll_x;
        let pdf = self.pdf.as_ref().unwrap();

        for (idx, &(py, sw, sh)) in rects.iter().enumerate() {
            let screen_y = py - scroll_y;
            if screen_y + sh + 12 < 0 || screen_y - 12 >= vh {
                continue;
            }
            let screen_x = (vw - sw) / 2 - scroll_x;

            // Layered drop shadow beneath the page.
            surface.fill_rect(screen_x + 6, screen_y + 8, sw, sh, SHADOW_OUTER);
            surface.fill_rect(screen_x + 3, screen_y + 4, sw, sh, SHADOW_INNER);
            // Crisp 1px border around the page.
            surface.fill_rect(screen_x - 1, screen_y - 1, sw + 2, sh + 2, PAGE_BORDER);

            if let Some(rendered) = self.pool.render_cached(pdf, idx, zoom) {
                blit_xrgb(
                    surface,
                    screen_x,
                    screen_y,
                    rendered.w,
                    rendered.h,
                    &rendered.pixels,
                );
            } else {
                surface.fill_rect(screen_x, screen_y, sw, sh, 0x00FF_FFFF);
            }
        }

        // Subtle floating page pill in the bottom-right corner.
        let badge = format!(
            "Page {} / {}  ·  {}%",
            self.current_page + 1,
            self.page_sizes.len(),
            (self.zoom * 100.0).round() as u16
        );
        let badge_w = (badge.len() as i32 * 8 + 20).min(vw - 16).max(60);
        let badge_h = 26;
        let bx = (vw - badge_w - 14).max(8);
        let by = (vh - badge_h - 12).max(8);
        surface.fill_rect(bx, by, badge_w, badge_h, BADGE_BG);
        draw_label(surface, bx + 10, by + 17, &badge, BADGE_FG, 12);
    }

    fn handle_key(&mut self, key: EngineKey) -> bool {
        let step_y = 64;
        match key.code {
            EngineKeyCode::PageDown | EngineKeyCode::Right => {
                self.goto_page(self.current_page + 1)
            }
            EngineKeyCode::PageUp | EngineKeyCode::Left => {
                self.goto_page(self.current_page.saturating_sub(1))
            }
            EngineKeyCode::Down => {
                let prev = self.scroll_y;
                self.scroll_y += step_y;
                self.clamp_scroll();
                self.scroll_y != prev
            }
            EngineKeyCode::Up => {
                let prev = self.scroll_y;
                self.scroll_y -= step_y;
                self.clamp_scroll();
                self.scroll_y != prev
            }
            EngineKeyCode::Home => self.goto_page(0),
            EngineKeyCode::End => self.goto_page(self.page_sizes.len().saturating_sub(1)),
            EngineKeyCode::Char('+') | EngineKeyCode::Char('=') => {
                self.set_zoom(self.zoom + ZOOM_STEP)
            }
            EngineKeyCode::Char('-') | EngineKeyCode::Char('_') => {
                self.set_zoom(self.zoom - ZOOM_STEP)
            }
            EngineKeyCode::Char('0') => self.fit_width(),
            EngineKeyCode::Char(' ') => self.goto_page(self.current_page + 1),
            _ => false,
        }
    }

    fn handle_pointer(&mut self, ptr: EnginePointer) -> bool {
        match ptr.kind {
            EnginePointerKind::Wheel(delta) => {
                if ptr.ctrl {
                    let dir = if delta > 0 { 1.0 } else { -1.0 };
                    self.set_zoom(self.zoom + dir * ZOOM_STEP)
                } else {
                    let prev = self.scroll_y;
                    // Positive wheel delta scrolls up, negative scrolls down (standard convention).
                    self.scroll_y -= delta * 36;
                    self.clamp_scroll();
                    self.scroll_y != prev
                }
            }
            _ => false,
        }
    }

    fn status(&self) -> EngineStatus {
        let total = self.page_sizes.len();
        let position = if total == 0 {
            String::from("No pages")
        } else {
            format!("Page {} / {}", self.current_page + 1, total)
        };
        let annots = self.current_page_annotation_count();
        let summary = if annots > 0 {
            format!("{} ({} annot)", self.title, annots)
        } else {
            self.title.clone()
        };
        EngineStatus {
            summary,
            position,
            dirty: self.dirty,
            zoom_pct: (self.zoom * 100.0).round() as u16,
        }
    }

    fn commands(&self) -> Vec<EngineCommand> {
        vec![
            EngineCommand {
                id: "pdf.next_page".into(),
                label: "Next Page".into(),
                shortcut: Some("PageDown".into()),
            },
            EngineCommand {
                id: "pdf.prev_page".into(),
                label: "Prev Page".into(),
                shortcut: Some("PageUp".into()),
            },
            EngineCommand {
                id: "pdf.zoom_in".into(),
                label: "Zoom In".into(),
                shortcut: Some("+".into()),
            },
            EngineCommand {
                id: "pdf.zoom_out".into(),
                label: "Zoom Out".into(),
                shortcut: Some("-".into()),
            },
            EngineCommand {
                id: "pdf.fit_width".into(),
                label: "Fit Width".into(),
                shortcut: Some("0".into()),
            },
            EngineCommand {
                id: "pdf.add_note".into(),
                label: "Add Sticky Note".into(),
                shortcut: None,
            },
        ]
    }

    fn run_command(&mut self, id: &str) -> Result<Option<String>, String> {
        match id {
            "pdf.next_page" => {
                self.goto_page(self.current_page + 1);
                Ok(Some(format!(
                    "Page {} / {}",
                    self.current_page + 1,
                    self.page_sizes.len()
                )))
            }
            "pdf.prev_page" => {
                self.goto_page(self.current_page.saturating_sub(1));
                Ok(Some(format!(
                    "Page {} / {}",
                    self.current_page + 1,
                    self.page_sizes.len()
                )))
            }
            "pdf.zoom_in" => {
                self.set_zoom(self.zoom + ZOOM_STEP);
                Ok(Some(format!("Zoom {}%", (self.zoom * 100.0).round() as u16)))
            }
            "pdf.zoom_out" => {
                self.set_zoom(self.zoom - ZOOM_STEP);
                Ok(Some(format!("Zoom {}%", (self.zoom * 100.0).round() as u16)))
            }
            "pdf.fit_width" => {
                self.fit_width();
                Ok(Some(format!(
                    "Fit Width ({}%)",
                    (self.zoom * 100.0).round() as u16
                )))
            }
            "pdf.add_note" => {
                self.add_sticky_note("Note")?;
                Ok(Some("Added sticky note annotation".into()))
            }
            _ => Err(format!("Unknown PDF command: {id}")),
        }
    }

    fn save(&mut self) -> Result<Vec<u8>, String> {
        if !self.raw_bytes.is_empty() {
            self.dirty = false;
            Ok(self.raw_bytes.clone())
        } else {
            Err("No PDF document open".to_string())
        }
    }

    fn export(&mut self, format: ExportFormat) -> Result<Vec<u8>, String> {
        match format {
            ExportFormat::Pdf => self.save(),
            other => Err(format!("PDF engine does not support exporting to {other:?}")),
        }
    }
}

fn blit_xrgb(
    surface: &mut PixelSurface<'_>,
    dx: i32,
    dy: i32,
    src_w: usize,
    src_h: usize,
    src: &[u32],
) {
    let sw = surface.width as i32;
    let sh = surface.height as i32;
    let stride = surface.stride as usize;

    let sy_start = (-dy).max(0) as usize;
    let sy_end = (sh - dy).min(src_h as i32).max(0) as usize;
    let sx_start = (-dx).max(0) as usize;
    let sx_end = (sw - dx).min(src_w as i32).max(0) as usize;
    if sx_start >= sx_end || sy_start >= sy_end {
        return;
    }

    let copy_len = sx_end - sx_start;
    for sy in sy_start..sy_end {
        let ty = (dy + sy as i32) as usize;
        let tx = (dx + sx_start as i32) as usize;
        let s_off = sy * src_w + sx_start;
        let d_off = ty * stride + tx;
        if s_off + copy_len <= src.len() && d_off + copy_len <= surface.pixels.len() {
            surface.pixels[d_off..d_off + copy_len].copy_from_slice(&src[s_off..s_off + copy_len]);
        }
    }
}

fn draw_label(
    surface: &mut PixelSurface<'_>,
    x: i32,
    baseline_y: i32,
    text: &str,
    color: u32,
    px_size: u32,
) {
    let Some(font) = Font::new(sex_font::GEIST_SANS) else {
        return;
    };
    let size = px_size * 64;
    let cell_w = (px_size as usize + 6).max(12);
    let cell_h = (px_size as usize + 10).max(16);
    let mut acc = vec![0i32; raster::scratch_len(cell_w, cell_h)];
    let mut cov = vec![0u8; cell_w * cell_h];
    let asc = (font.ascender(size) + 128) / raster::FX;
    let mut pen_x = x * raster::FX;

    for ch in text.chars() {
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
                    if sx < 0 || sx >= surface.width as i32 {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: EngineKeyCode) -> EngineKey {
        EngineKey {
            code,
            ctrl: false,
            shift: false,
            alt: false,
            sup: false,
        }
    }

    fn build_two_page_pdf() -> Vec<u8> {
        let p1 = "0.15 0.30 0.65 rg 48 680 516 40 re f\nBT /F1 16 Tf 0 0 0 rg 48 640 Td (Page One) Tj ET\n";
        let p2 = "0.65 0.20 0.25 rg 48 680 516 40 re f\nBT /F1 16 Tf 0 0 0 rg 48 640 Td (Page Two) Tj ET\n";
        let objects: Vec<String> = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            format!("<< /Length {} >>\nstream\n{p1}endstream", p1.len()),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 7 0 R >>".into(),
            format!("<< /Length {} >>\nstream\n{p2}endstream", p2.len()),
        ];
        let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes(),
        );
        out
    }

    #[test]
    fn new_blank_renders_non_empty_pixels_and_saves() {
        let factory = PdfEngineFactory;
        assert_eq!(factory.meta().kind, EngineKind::Pdf);
        let mut engine = factory.create();
        engine.new_blank("Quarterly Report").expect("new_blank");

        let status = engine.status();
        assert_eq!(status.position, "Page 1 / 1");
        assert_eq!(status.zoom_pct, 100);
        assert!(!status.dirty);

        let mut buf = vec![0u32; 800 * 600];
        let mut surf = PixelSurface {
            pixels: &mut buf,
            width: 800,
            height: 600,
            stride: 800,
        };
        engine.render(&mut surf);

        let non_bg = surf.pixels.iter().filter(|&&p| p != CANVAS_BG).count();
        assert!(non_bg > 50_000, "expected rendered PDF page pixels, got {non_bg}");

        let saved = engine.save().expect("save");
        assert!(saved.starts_with(b"%PDF-"));
        let exported = engine.export(ExportFormat::Pdf).expect("export pdf");
        assert_eq!(saved, exported);
    }

    #[test]
    fn open_multipage_navigation_zoom_and_commands() {
        let bytes = build_two_page_pdf();
        let mut engine = PdfEngine::new();
        engine.open("/docs/sample.pdf", &bytes).expect("open");
        assert_eq!(engine.page_count(), 2);
        assert_eq!(engine.status().position, "Page 1 / 2");

        // Navigate with PageDown / PageUp.
        assert!(engine.handle_key(key(EngineKeyCode::PageDown)));
        assert_eq!(engine.current_page(), 1);
        assert_eq!(engine.status().position, "Page 2 / 2");

        assert!(engine.handle_key(key(EngineKeyCode::PageUp)));
        assert_eq!(engine.current_page(), 0);

        // Zoom in / out via keys and commands.
        assert!(engine.handle_key(key(EngineKeyCode::Char('+'))));
        assert!(engine.zoom() > 1.0);
        assert!(engine.handle_key(key(EngineKeyCode::Char('-'))));
        assert!((engine.zoom() - 1.0).abs() < 1e-3);

        // Commands list and execution.
        let cmds = engine.commands();
        assert!(cmds.iter().any(|c| c.id == "pdf.next_page"));
        assert!(cmds.iter().any(|c| c.id == "pdf.fit_width"));

        engine.run_command("pdf.next_page").expect("next_page");
        assert_eq!(engine.current_page(), 1);
        engine.run_command("pdf.prev_page").expect("prev_page");
        assert_eq!(engine.current_page(), 0);
        engine.run_command("pdf.fit_width").expect("fit_width");

        // Wheel scroll moves viewport.
        let ptr = EnginePointer {
            x: 200,
            y: 200,
            kind: EnginePointerKind::Wheel(-3),
            left_held: false,
            shift: false,
            ctrl: false,
            alt: false,
        };
        assert!(engine.handle_pointer(ptr));

        // Add sticky note annotation via vellum-edit & save incrementally.
        engine.run_command("pdf.add_note").expect("add_note");
        assert!(engine.status().dirty);
        assert_eq!(engine.current_page_annotation_count(), 1);
        let saved = engine.save().expect("save incremental");
        assert!(saved.len() > bytes.len());
    }
}
