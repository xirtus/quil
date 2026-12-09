// SPDX-License-Identifier: GPL-3.0-only
//! Quil Deluxe Word Processor engine wrapping `wordcraft-engine` for `.docx`, `.odt`, `.rtf`.

mod text;

use quil_engine_api::{
    DocumentEngine, EngineCommand, EngineFactory, EngineKey, EngineKeyCode, EngineKind, EngineMeta,
    EnginePointer, EnginePointerKind, EngineStatus, ExportFormat, PixelSurface,
};
use serde_json::{json, Value};
use wordcraft_engine::doc::{Document, StoryRef};
use wordcraft_engine::render::{render_page, RenderOptions};
use wordcraft_engine::{Selection, Session};

const TOP_BAR_H: i32 = 28;
const PAGE_GAP: i32 = 20;
const CANVAS_BG: u32 = 0x0024_272E;
const TOP_BAR_BG: u32 = 0x001B_1E24;
const TOP_BAR_BORDER: u32 = 0x0034_3944;
const PAGE_SHADOW: u32 = 0x0016_181D;
const CARET_COLOR: u32 = 0x0025_63EB;
const SEL_TINT: u32 = 0x00BF_DBFE;

pub const DOC_ENGINE_META: EngineMeta = EngineMeta {
    id: "quil-engine-doc",
    name: "Word Processor",
    kind: EngineKind::Document,
    extensions: &["docx", "odt", "rtf"],
    description: "Rich word processor powered by WordCraft (.docx, .odt, .rtf)",
};

#[derive(Clone, Copy, Debug)]
struct PageRect {
    page: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    scale: f32,
}

/// Pluggable Quil Deluxe word processor engine backed by WordCraft.
pub struct DocEngine {
    session: Session,
    path: String,
    title: String,
    scroll_y: f32,
    zoom_pct: u16,
    cached_pages: usize,
    page_rects: Vec<PageRect>,
}

impl Default for DocEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DocEngine {
    pub fn new() -> Self {
        let mut session = Session::new(Document::new());
        session.dirty = false;
        Self {
            session,
            path: "Untitled.docx".to_string(),
            title: "Untitled".to_string(),
            scroll_y: 0.0,
            zoom_pct: 100,
            cached_pages: 1,
            page_rects: Vec::new(),
        }
    }

    /// Plain body text of the currently open document.
    pub fn plain_text(&self) -> String {
        self.session.doc.plain_text(StoryRef::Body)
    }

    /// Number of laid-out pages in the document.
    pub fn page_count(&mut self) -> usize {
        let n = self.session.layout().pages.len().max(1);
        self.cached_pages = n;
        n
    }

    fn run_wc(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.session.run(id, &params).map_err(|e| format!("{e:?}"))
    }

    fn scale_px_per_pt(&self) -> f32 {
        (self.zoom_pct as f32 / 100.0) * (96.0 / 72.0)
    }

    fn writable_save_path(&self) -> String {
        let lower = self.path.to_ascii_lowercase();
        if lower.ends_with(".docx") || lower.ends_with(".odt") || lower.ends_with(".rtf") {
            self.path.clone()
        } else {
            let stem = self.path.rsplit_once('.').map_or(self.path.as_str(), |(s, _)| s);
            format!("{stem}.docx")
        }
    }

    fn clamp_scroll(&mut self, total_content_h: f32, viewport_h: f32) {
        let max_scroll = (total_content_h - viewport_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    fn word_count(&self) -> usize {
        self.session.doc.plain_text(StoryRef::Body).split_whitespace().count()
    }
}

/// Blit an RGBA8888 page buffer onto `surface`, clipping strictly to `y >= min_y`.
fn blit_rgba_clipped(
    surface: &mut PixelSurface<'_>,
    dx: i32,
    dy: i32,
    src_w: u32,
    src_h: u32,
    rgba: &[u8],
    min_y: i32,
) {
    let sw = src_w as i32;
    let sh = src_h as i32;
    let w = surface.width as i32;
    let h = surface.height as i32;
    let stride = surface.stride as usize;

    let sy_start = (min_y - dy).max(0);
    let sy_end = (h - dy).min(sh);
    let sx_start = (-dx).max(0);
    let sx_end = (w - dx).min(sw);

    if sy_start >= sy_end || sx_start >= sx_end {
        return;
    }

    for sy in sy_start..sy_end {
        let ty = (dy + sy) as usize;
        let dst_row = ty * stride;
        let src_row = (sy as usize) * (src_w as usize);
        for sx in sx_start..sx_end {
            let si = (src_row + sx as usize) * 4;
            if si + 3 >= rgba.len() {
                continue;
            }
            let r = rgba[si] as u32;
            let g = rgba[si + 1] as u32;
            let b = rgba[si + 2] as u32;
            let di = dst_row + (dx + sx) as usize;
            if di < surface.pixels.len() {
                surface.pixels[di] = (r << 16) | (g << 8) | b;
            }
        }
    }
}

impl DocumentEngine for DocEngine {
    fn meta(&self) -> EngineMeta {
        DOC_ENGINE_META
    }

    fn open(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let doc = wordcraft_engine::io::open_bytes(path, bytes)?;
        let mut session = Session::new(doc);
        session.path = Some(path.into());
        session.dirty = false;
        self.session = session;
        self.path = path.to_string();
        self.title = path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(path)
            .to_string();
        self.scroll_y = 0.0;
        self.cached_pages = self.session.layout().pages.len().max(1);
        self.page_rects.clear();
        Ok(())
    }

    fn new_blank(&mut self, title: &str) -> Result<(), String> {
        let mut session = Session::new(Document::new());
        let clean_title = if title.trim().is_empty() { "Untitled" } else { title.trim() };
        let _ = session.run("para.style", &json!({ "style": "Heading1" }));
        let _ = session.run("text.insert", &json!({ "text": clean_title }));
        let _ = session.run("text.newParagraph", &json!({}));
        let _ = session.run("para.style", &json!({ "style": "Normal" }));
        session.dirty = false;

        self.session = session;
        self.title = clean_title.to_string();
        self.path = format!("{clean_title}.docx");
        self.scroll_y = 0.0;
        self.cached_pages = self.session.layout().pages.len().max(1);
        self.page_rects.clear();
        Ok(())
    }

    fn render(&mut self, surface: &mut PixelSurface<'_>) {
        let vw = surface.width as i32;
        let vh = surface.height as i32;
        if vw <= 0 || vh <= 0 {
            return;
        }

        surface.clear(CANVAS_BG);

        let scale = self.scale_px_per_pt();
        let layout = self.session.layout();
        self.cached_pages = layout.pages.len().max(1);

        let total_h: f32 = layout
            .pages
            .iter()
            .map(|p| p.h * scale + PAGE_GAP as f32)
            .sum::<f32>()
            + PAGE_GAP as f32;
        self.clamp_scroll(total_h, (vh - TOP_BAR_H).max(1) as f32);

        self.page_rects.clear();
        let mut cursor_y = TOP_BAR_H as f32 + PAGE_GAP as f32 - self.scroll_y;

        let sel = self.session.sel.clone();
        let sel_rects = if !sel.is_collapsed() {
            layout.selection_rects(&self.session.doc, &sel.anchor, &sel.focus, self.session.page_hint)
        } else {
            Vec::new()
        };
        let caret = layout.caret_on(&sel.focus, self.session.page_hint);

        for (page_idx, page) in layout.pages.iter().enumerate() {
            let pw = (page.w * scale).round().max(1.0) as i32;
            let ph = (page.h * scale).round().max(1.0) as i32;
            let px = ((vw - pw) / 2).max(12);
            let py = cursor_y.round() as i32;

            self.page_rects.push(PageRect {
                page: page_idx,
                x: px,
                y: py,
                w: pw,
                h: ph,
                scale,
            });

            if py + ph >= TOP_BAR_H && py < vh {
                // Drop shadow
                let sh_y0 = (py + 4).max(TOP_BAR_H);
                let sh_y1 = (py + ph + 4).min(vh);
                if sh_y1 > sh_y0 {
                    surface.fill_rect(px + 4, sh_y0, pw, sh_y1 - sh_y0, PAGE_SHADOW);
                }

                // Render page pixels via WordCraft
                let rendered = render_page(&self.session.doc, page, scale, &RenderOptions::default());
                blit_rgba_clipped(
                    surface,
                    px,
                    py,
                    rendered.width,
                    rendered.height,
                    &rendered.pixels,
                    TOP_BAR_H,
                );

                // Selection highlight overlay
                for &(sp, r) in &sel_rects {
                    if sp == page_idx {
                        let rx = px + (r.x * scale).round() as i32;
                        let ry = (py + (r.y * scale).round() as i32).max(TOP_BAR_H);
                        let rw = (r.w * scale).round().max(2.0) as i32;
                        let rh = (r.h * scale).round().max(2.0) as i32;
                        if ry < vh {
                            surface.fill_rect(rx, ry, rw, rh.min(vh - ry), SEL_TINT);
                        }
                    }
                }

                // Caret indicator
                if let Some(ref c) = caret {
                    if c.page == page_idx {
                        let cx = px + (c.x * scale).round() as i32;
                        let cy = py + (c.top * scale).round() as i32;
                        let ch = (c.height * scale).round().max(12.0) as i32;
                        let cy0 = cy.max(TOP_BAR_H);
                        let cy1 = (cy + ch).min(vh);
                        if cy1 > cy0 {
                            surface.fill_rect(cx, cy0, 2, cy1 - cy0, CARET_COLOR);
                        }
                    }
                }
            }

            cursor_y += ph as f32 + PAGE_GAP as f32;
        }

        // Top header bar (drawn last so scrolled pages slide cleanly beneath it)
        surface.fill_rect(0, 0, vw, TOP_BAR_H, TOP_BAR_BG);
        surface.fill_rect(0, TOP_BAR_H - 1, vw, 1, TOP_BAR_BORDER);

        let cur_page = (self.session.page_hint + 1).min(self.cached_pages);
        let words = self.word_count();
        let dirty_mark = if self.session.dirty { " *" } else { "" };
        let header = format!(
            "{}{}  |  Page {} / {}  |  {} words  |  {}%",
            self.title, dirty_mark, cur_page, self.cached_pages, words, self.zoom_pct
        );
        text::draw_text_clipped(
            surface,
            &header,
            12,
            7,
            12.5,
            0x00E5_E7EB,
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
                    self.zoom_pct = (self.zoom_pct + 10).min(400);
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
                EngineKeyCode::Char('z') | EngineKeyCode::Char('Z') => {
                    let cmd = if key.shift { "edit.redo" } else { "edit.undo" };
                    return self.run_wc(cmd, json!({})).is_ok();
                }
                EngineKeyCode::Char('y') | EngineKeyCode::Char('Y') => {
                    return self.run_wc("edit.redo", json!({})).is_ok();
                }
                EngineKeyCode::Char('b') | EngineKeyCode::Char('B') => {
                    return self.run_wc("format.bold", json!({})).is_ok();
                }
                EngineKeyCode::Char('i') | EngineKeyCode::Char('I') => {
                    return self.run_wc("format.italic", json!({})).is_ok();
                }
                EngineKeyCode::Char('u') | EngineKeyCode::Char('U') => {
                    return self.run_wc("format.underline", json!({})).is_ok();
                }
                EngineKeyCode::Char('a') | EngineKeyCode::Char('A') => {
                    return self.run_wc("select.all", json!({})).is_ok();
                }
                EngineKeyCode::Home => {
                    let _ = self.run_wc("caret.docStart", json!({ "extend": key.shift }));
                    self.scroll_y = 0.0;
                    return true;
                }
                EngineKeyCode::End => {
                    let _ = self.run_wc("caret.docEnd", json!({ "extend": key.shift }));
                    return true;
                }
                _ => {}
            }
        }

        let ext = json!({ "extend": key.shift });
        match key.code {
            EngineKeyCode::Left => self.run_wc("caret.left", ext).is_ok(),
            EngineKeyCode::Right => self.run_wc("caret.right", ext).is_ok(),
            EngineKeyCode::Up => {
                let _ = self.run_wc("caret.up", ext);
                true
            }
            EngineKeyCode::Down => {
                let _ = self.run_wc("caret.down", ext);
                true
            }
            EngineKeyCode::Home => self.run_wc("caret.home", ext).is_ok(),
            EngineKeyCode::End => self.run_wc("caret.end", ext).is_ok(),
            EngineKeyCode::PageUp => {
                let _ = self.run_wc("caret.pageUp", ext);
                self.scroll_y = (self.scroll_y - 400.0).max(0.0);
                true
            }
            EngineKeyCode::PageDown => {
                let _ = self.run_wc("caret.pageDown", ext);
                self.scroll_y += 400.0;
                true
            }
            EngineKeyCode::Enter => {
                let cmd = if key.shift { "text.lineBreak" } else { "text.newParagraph" };
                self.run_wc(cmd, json!({})).is_ok()
            }
            EngineKeyCode::Backspace => self.run_wc("text.backspace", json!({})).is_ok(),
            EngineKeyCode::Delete => self.run_wc("text.delete", json!({})).is_ok(),
            EngineKeyCode::Tab => self.run_wc("text.tab", json!({})).is_ok(),
            EngineKeyCode::Char(c) if !mod_held && !key.alt && !c.is_control() => {
                self.run_wc("text.insert", json!({ "text": c.to_string() })).is_ok()
            }
            _ => false,
        }
    }

    fn handle_pointer(&mut self, ptr: EnginePointer) -> bool {
        match ptr.kind {
            EnginePointerKind::Wheel(delta) => {
                self.scroll_y = (self.scroll_y - (delta as f32) * 36.0).max(0.0);
                true
            }
            EnginePointerKind::Down(0) => {
                if ptr.y < TOP_BAR_H {
                    return false;
                }
                let hit_rect = self
                    .page_rects
                    .iter()
                    .copied()
                    .find(|r| ptr.x >= r.x && ptr.x < r.x + r.w && ptr.y >= r.y && ptr.y < r.y + r.h);
                if let Some(r) = hit_rect {
                    let pt_x = (ptr.x - r.x) as f32 / r.scale;
                    let pt_y = (ptr.y - r.y) as f32 / r.scale;
                    let layout = self.session.layout();
                    if let Some(pos) = layout.hit(r.page, pt_x, pt_y, StoryRef::Body) {
                        if ptr.shift {
                            self.session.sel.focus = pos;
                        } else {
                            self.session.sel = Selection::caret(pos);
                        }
                        self.session.goal_x = None;
                        self.session.page_hint = r.page;
                        return true;
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn status(&self) -> EngineStatus {
        let cur_page = (self.session.page_hint + 1).min(self.cached_pages.max(1));
        EngineStatus {
            summary: format!("Word Processor · {} words", self.word_count()),
            position: format!("Page {} / {}", cur_page, self.cached_pages.max(1)),
            dirty: self.session.dirty,
            zoom_pct: self.zoom_pct,
        }
    }

    fn commands(&self) -> Vec<EngineCommand> {
        vec![
            EngineCommand { id: "doc.bold".into(), label: "Toggle Bold".into(), shortcut: Some("Ctrl+B".into()) },
            EngineCommand { id: "doc.italic".into(), label: "Toggle Italic".into(), shortcut: Some("Ctrl+I".into()) },
            EngineCommand { id: "doc.underline".into(), label: "Toggle Underline".into(), shortcut: Some("Ctrl+U".into()) },
            EngineCommand { id: "doc.heading1".into(), label: "Apply Heading 1".into(), shortcut: None },
            EngineCommand { id: "doc.normal".into(), label: "Apply Normal Style".into(), shortcut: None },
            EngineCommand { id: "doc.bullets".into(), label: "Toggle Bulleted List".into(), shortcut: None },
            EngineCommand { id: "doc.numbering".into(), label: "Toggle Numbered List".into(), shortcut: None },
            EngineCommand { id: "doc.insert_table".into(), label: "Insert 3x3 Table".into(), shortcut: None },
            EngineCommand { id: "doc.undo".into(), label: "Undo".into(), shortcut: Some("Ctrl+Z".into()) },
            EngineCommand { id: "doc.redo".into(), label: "Redo".into(), shortcut: Some("Ctrl+Y".into()) },
            EngineCommand { id: "doc.zoom_in".into(), label: "Zoom In".into(), shortcut: Some("Ctrl+=".into()) },
            EngineCommand { id: "doc.zoom_out".into(), label: "Zoom Out".into(), shortcut: Some("Ctrl+-".into()) },
            EngineCommand { id: "doc.zoom_reset".into(), label: "Reset Zoom".into(), shortcut: Some("Ctrl+0".into()) },
        ]
    }

    fn run_command(&mut self, id: &str) -> Result<Option<String>, String> {
        match id {
            "doc.bold" => { self.run_wc("format.bold", json!({}))?; Ok(Some("Toggled bold".into())) }
            "doc.italic" => { self.run_wc("format.italic", json!({}))?; Ok(Some("Toggled italic".into())) }
            "doc.underline" => { self.run_wc("format.underline", json!({}))?; Ok(Some("Toggled underline".into())) }
            "doc.heading1" => { self.run_wc("para.style", json!({ "style": "Heading1" }))?; Ok(Some("Applied Heading 1".into())) }
            "doc.normal" => { self.run_wc("para.style", json!({ "style": "Normal" }))?; Ok(Some("Applied Normal style".into())) }
            "doc.bullets" => { self.run_wc("para.bullets", json!({}))?; Ok(Some("Toggled bullets".into())) }
            "doc.numbering" => { self.run_wc("para.numbering", json!({}))?; Ok(Some("Toggled numbering".into())) }
            "doc.insert_table" => { self.run_wc("insert.table", json!({ "rows": 3, "cols": 3 }))?; Ok(Some("Inserted 3x3 table".into())) }
            "doc.undo" => { self.run_wc("edit.undo", json!({}))?; Ok(Some("Undid last edit".into())) }
            "doc.redo" => { self.run_wc("edit.redo", json!({}))?; Ok(Some("Redid edit".into())) }
            "doc.zoom_in" => { self.zoom_pct = (self.zoom_pct + 10).min(400); Ok(Some(format!("Zoom {}%", self.zoom_pct))) }
            "doc.zoom_out" => { self.zoom_pct = self.zoom_pct.saturating_sub(10).max(25); Ok(Some(format!("Zoom {}%", self.zoom_pct))) }
            "doc.zoom_reset" => { self.zoom_pct = 100; Ok(Some("Zoom 100%".into())) }
            _ => Err(format!("Unknown doc command: {id}")),
        }
    }

    fn save(&mut self) -> Result<Vec<u8>, String> {
        let target = self.writable_save_path();
        let bytes = wordcraft_engine::io::save_bytes(&target, &self.session.doc)?;
        self.session.dirty = false;
        Ok(bytes)
    }

    fn export(&mut self, format: ExportFormat) -> Result<Vec<u8>, String> {
        let name = match format {
            ExportFormat::Docx => "export.docx",
            ExportFormat::Pdf => "export.pdf",
            ExportFormat::Html => "export.html",
            ExportFormat::Markdown => "export.md",
            ExportFormat::PlainText => "export.txt",
            other => return Err(format!("Export to {other:?} is not supported by Word Processor")),
        };
        wordcraft_engine::io::save_bytes(name, &self.session.doc)
    }

    fn search(&mut self, query: &str) -> usize {
        if query.is_empty() {
            return 0;
        }
        self.run_wc("edit.findNext", json!({ "text": query }))
            .ok()
            .and_then(|v| v.get("count").and_then(Value::as_u64))
            .unwrap_or(0) as usize
    }
}

/// Factory for instantiating [`DocEngine`] inside Quil's `EngineRegistry`.
#[derive(Clone, Copy, Debug, Default)]
pub struct DocEngineFactory;

impl EngineFactory for DocEngineFactory {
    fn meta(&self) -> EngineMeta {
        DOC_ENGINE_META
    }

    fn create(&self) -> Box<dyn DocumentEngine> {
        Box::new(DocEngine::new())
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
        let factory = DocEngineFactory;
        let mut engine = factory.create();
        engine.new_blank("Quarterly Report").expect("new_blank");

        let mut buf = vec![0u32; 640 * 480];
        let mut surf = PixelSurface { pixels: &mut buf, width: 640, height: 480, stride: 640 };
        engine.render(&mut surf);

        let distinct: std::collections::HashSet<u32> = buf.iter().copied().collect();
        assert!(distinct.len() > 3, "expected rendered page with ink and chrome, got {} colors", distinct.len());
        assert_eq!(engine.status().zoom_pct, 100);
    }

    #[test]
    fn typing_navigation_and_zoom() {
        let mut engine = DocEngine::new();
        engine.new_blank("Draft").expect("new_blank");

        for ch in "Hello Quil".chars() {
            assert!(engine.handle_key(key(EngineKeyCode::Char(ch))));
        }
        assert!(engine.plain_text().contains("Hello Quil"));
        assert!(engine.status().dirty);

        assert!(engine.handle_key(key(EngineKeyCode::Left)));
        assert!(engine.handle_key(key(EngineKeyCode::PageDown)));
        assert!(engine.handle_key(ctrl_key(EngineKeyCode::Char('+'))));
        assert_eq!(engine.status().zoom_pct, 110);
        assert!(engine.handle_key(ctrl_key(EngineKeyCode::Char('0'))));
        assert_eq!(engine.status().zoom_pct, 100);
    }

    #[test]
    fn save_roundtrip_and_export() {
        let mut engine = DocEngine::new();
        engine.new_blank("Spec").expect("new_blank");
        for ch in "Body text".chars() {
            engine.handle_key(key(EngineKeyCode::Char(ch)));
        }

        let docx = engine.save().expect("save docx");
        assert!(docx.starts_with(b"PK"), "DOCX must be a ZIP container");
        assert!(!engine.status().dirty);

        let mut reopened = DocEngine::new();
        reopened.open("Spec.docx", &docx).expect("reopen docx");
        assert!(reopened.plain_text().contains("Body text"));

        let pdf = engine.export(ExportFormat::Pdf).expect("export pdf");
        assert!(pdf.starts_with(b"%PDF-"), "PDF export must start with %PDF-");

        let html = engine.export(ExportFormat::Html).expect("export html");
        assert!(!html.is_empty());

        let txt = engine.export(ExportFormat::PlainText).expect("export txt");
        assert!(String::from_utf8_lossy(&txt).contains("Body text"));
    }
}
