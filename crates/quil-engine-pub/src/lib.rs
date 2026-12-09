// SPDX-License-Identifier: GPL-3.0-only
//! Pluggable Book, Magazine & Markdown Publication engine for Quil Lite and Quil Deluxe.
//!
//! Supports `.epub`, `.fb2` (via `sex-ebook`), and `.md` / `.markdown` / `.book.md`
//! files, rendering crisp paper pages with 1-column Book and 2-column Magazine
//! layouts, Table of Contents sidebar, and HTML / Markdown / Plain Text export.

pub mod model;
mod typeset;

pub use model::{InlineSpan, LayoutMode, PubBlock, PubChapter, Publication, TocItem};

use quil_engine_api::{
    DocumentEngine, EngineCommand, EngineFactory, EngineKey, EngineKeyCode, EngineKind, EngineMeta,
    EnginePointer, EnginePointerKind, EngineStatus, ExportFormat, PixelSurface,
};
use typeset::{
    base_page_size, paginate, render_page, render_toc_sidebar, FontSet, TypesetPage, CANVAS_PAD_Y,
    DESK_BG, PAGE_GAP, SIDEBAR_W, TOC_HEADER_H, TOC_ROW_H,
};

/// Static metadata for the Publication engine.
pub const META: EngineMeta = EngineMeta {
    id: "quil-pub",
    name: "Book & Magazine Publisher",
    kind: EngineKind::Publication,
    extensions: &["epub", "fb2", "md", "markdown", "book.md"],
    description: "Book, Magazine, and Markdown publication typesetter with EPUB/FB2 reader and multi-format export",
};

const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 2.5;
const ZOOM_STEP: f32 = 0.1;

/// Factory registered in `quil_engine_api::EngineRegistry`.
#[derive(Clone, Copy, Debug, Default)]
pub struct PubEngineFactory;

impl EngineFactory for PubEngineFactory {
    fn meta(&self) -> EngineMeta {
        META
    }

    fn create(&self) -> Box<dyn DocumentEngine> {
        Box::new(PubEngine::new())
    }
}

/// Quil `DocumentEngine` implementation for Books, Magazines, and Markdown publications.
pub struct PubEngine {
    publication: Publication,
    pages: Vec<TypesetPage>,
    layout: LayoutMode,
    show_toc: bool,
    zoom: f32,
    scroll_y: i32,
    current_page: usize,
    viewport_w: u32,
    viewport_h: u32,
    dirty: bool,
}

impl Default for PubEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PubEngine {
    pub fn new() -> Self {
        let publication = Publication::starter_template("Untitled Publication");
        let layout = LayoutMode::Book;
        let pages = paginate(&publication, layout);
        Self {
            publication,
            pages,
            layout,
            show_toc: true,
            zoom: 1.0,
            scroll_y: 0,
            current_page: 0,
            viewport_w: 1024,
            viewport_h: 768,
            dirty: false,
        }
    }

    /// Current layout mode (`Book` 1-column or `Magazine` 2-column).
    pub fn layout_mode(&self) -> LayoutMode {
        self.layout
    }

    /// Total number of typeset pages in the current layout.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// 0-based index of the active page.
    pub fn current_page(&self) -> usize {
        self.current_page
    }

    /// Active publication model.
    pub fn publication(&self) -> &Publication {
        &self.publication
    }

    fn repaginate(&mut self) {
        let active_chapter = self
            .pages
            .get(self.current_page)
            .map_or(0, |p| p.chapter);
        self.pages = paginate(&self.publication, self.layout);
        let target_page = self
            .pages
            .iter()
            .position(|p| p.chapter >= active_chapter)
            .unwrap_or(0);
        self.goto_page(target_page);
    }

    fn sidebar_visible(&self) -> bool {
        self.show_toc && self.viewport_w >= 640 && !self.publication.toc.is_empty()
    }

    fn scaled_page_height(&self) -> i32 {
        let (_, bh) = base_page_size(self.layout);
        ((bh as f32 * self.zoom).round() as i32).max(120)
    }

    fn page_top_y(&self, page_index: usize) -> i32 {
        let ph = self.scaled_page_height();
        CANVAS_PAD_Y + (page_index as i32) * (ph + PAGE_GAP)
    }

    fn total_canvas_height(&self) -> i32 {
        let n = self.pages.len() as i32;
        if n == 0 {
            return CANVAS_PAD_Y * 2;
        }
        let ph = self.scaled_page_height();
        CANVAS_PAD_Y * 2 + n * ph + (n - 1) * PAGE_GAP
    }

    fn clamp_scroll(&mut self) {
        let max_y = (self.total_canvas_height() - self.viewport_h as i32).max(0);
        self.scroll_y = self.scroll_y.clamp(0, max_y);
        self.sync_current_page();
    }

    fn sync_current_page(&mut self) {
        if self.pages.is_empty() {
            self.current_page = 0;
            return;
        }
        let ph = self.scaled_page_height() + PAGE_GAP;
        let probe = (self.scroll_y + (self.viewport_h as i32 / 3) - CANVAS_PAD_Y).max(0);
        self.current_page = ((probe / ph.max(1)) as usize).min(self.pages.len() - 1);
    }

    fn goto_page(&mut self, page: usize) -> bool {
        if self.pages.is_empty() {
            return false;
        }
        let target = page.min(self.pages.len() - 1);
        let new_scroll = (self.page_top_y(target) - CANVAS_PAD_Y).max(0);
        let changed = self.current_page != target || self.scroll_y != new_scroll;
        self.current_page = target;
        self.scroll_y = new_scroll;
        self.clamp_scroll();
        changed
    }

    fn goto_chapter(&mut self, chapter: usize) -> bool {
        if let Some(pg) = self.pages.iter().position(|p| p.chapter == chapter) {
            self.goto_page(pg)
        } else {
            false
        }
    }

    fn current_chapter(&self) -> usize {
        self.pages
            .get(self.current_page)
            .map_or(0, |p| p.chapter)
    }

    fn set_zoom(&mut self, new_zoom: f32) -> bool {
        let clamped = new_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        if (clamped - self.zoom).abs() < 1e-4 {
            return false;
        }
        let page = self.current_page;
        self.zoom = clamped;
        self.goto_page(page);
        true
    }
}

impl DocumentEngine for PubEngine {
    fn meta(&self) -> EngineMeta {
        META
    }

    fn open(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let file_name = path
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("publication.md");
        let lower = file_name.to_ascii_lowercase();

        let publication = if lower.ends_with(".epub")
            || lower.ends_with(".fb2")
            || lower.ends_with(".fb2.zip")
            || lower.ends_with(".fbz")
        {
            let book = sex_ebook::open(file_name, bytes)
                .map_err(|e| format!("Failed to open e-book '{file_name}': {e:?}"))?;
            Publication::from_ebook(book)
        } else if let Ok(book) = sex_ebook::open(file_name, bytes) {
            Publication::from_ebook(book)
        } else {
            let text = std::str::from_utf8(bytes)
                .map_err(|e| format!("Publication file is not valid UTF-8: {e}"))?;
            let stem = file_name
                .trim_end_matches(".book.md")
                .trim_end_matches(".markdown")
                .trim_end_matches(".md");
            Publication::from_markdown(stem, text)
        };

        self.publication = publication;
        self.pages = paginate(&self.publication, self.layout);
        self.scroll_y = 0;
        self.current_page = 0;
        self.dirty = false;
        Ok(())
    }

    fn new_blank(&mut self, title: &str) -> Result<(), String> {
        self.publication = Publication::starter_template(title);
        self.pages = paginate(&self.publication, self.layout);
        self.scroll_y = 0;
        self.current_page = 0;
        self.dirty = true;
        Ok(())
    }

    fn render(&mut self, surface: &mut PixelSurface<'_>) {
        self.viewport_w = surface.width.max(1);
        self.viewport_h = surface.height.max(1);
        surface.clear(DESK_BG);

        let fonts = FontSet::bundled();
        let show_sidebar = self.sidebar_visible();
        let content_x = if show_sidebar { SIDEBAR_W } else { 0 };
        let content_w = (surface.width as i32 - content_x).max(1);

        let (bw, _) = base_page_size(self.layout);
        let scaled_w = ((bw as f32 * self.zoom).round() as i32).max(100);
        let scaled_h = self.scaled_page_height();
        let vh = surface.height as i32;
        let total = self.pages.len();

        for (idx, page) in self.pages.iter().enumerate() {
            let screen_y = self.page_top_y(idx) - self.scroll_y;
            if screen_y + scaled_h + 12 < 0 || screen_y - 12 >= vh {
                continue;
            }
            let page_x = content_x + (content_w - scaled_w) / 2;
            render_page(
                surface,
                &fonts,
                &self.publication,
                page,
                idx,
                total,
                self.layout,
                page_x,
                screen_y,
                self.zoom,
            );
        }

        if show_sidebar {
            render_toc_sidebar(
                surface,
                &fonts,
                &self.publication,
                self.current_chapter(),
                self.layout,
            );
        }
    }

    fn handle_key(&mut self, key: EngineKey) -> bool {
        match key.code {
            EngineKeyCode::PageDown | EngineKeyCode::Right | EngineKeyCode::Char(' ') => {
                self.goto_page(self.current_page + 1)
            }
            EngineKeyCode::PageUp | EngineKeyCode::Left => {
                self.goto_page(self.current_page.saturating_sub(1))
            }
            EngineKeyCode::Down => {
                let prev = self.scroll_y;
                self.scroll_y += 64;
                self.clamp_scroll();
                self.scroll_y != prev
            }
            EngineKeyCode::Up => {
                let prev = self.scroll_y;
                self.scroll_y -= 64;
                self.clamp_scroll();
                self.scroll_y != prev
            }
            EngineKeyCode::Home => self.goto_page(0),
            EngineKeyCode::End => self.goto_page(self.pages.len().saturating_sub(1)),
            EngineKeyCode::Char(']') if key.ctrl => {
                let next = (self.current_chapter() + 1)
                    .min(self.publication.chapters.len().saturating_sub(1));
                self.goto_chapter(next)
            }
            EngineKeyCode::Char('[') if key.ctrl => {
                let prev = self.current_chapter().saturating_sub(1);
                self.goto_chapter(prev)
            }
            EngineKeyCode::Char('m' | 'M') if key.ctrl => {
                self.layout = self.layout.toggled();
                self.repaginate();
                true
            }
            EngineKeyCode::Char('b' | 'B') if key.ctrl => {
                self.show_toc = !self.show_toc;
                true
            }
            EngineKeyCode::Char('+') | EngineKeyCode::Char('=') => {
                self.set_zoom(self.zoom + ZOOM_STEP)
            }
            EngineKeyCode::Char('-') | EngineKeyCode::Char('_') => {
                self.set_zoom(self.zoom - ZOOM_STEP)
            }
            EngineKeyCode::Char('0') => self.set_zoom(1.0),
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
                    self.scroll_y -= delta * 40;
                    self.clamp_scroll();
                    self.scroll_y != prev
                }
            }
            EnginePointerKind::Down(0) => {
                // Click inside TOC sidebar jumps to that chapter.
                if self.sidebar_visible() && ptr.x >= 0 && ptr.x < SIDEBAR_W {
                    let rel_y = ptr.y - (TOC_HEADER_H + 4);
                    if rel_y >= 0 {
                        let idx = (rel_y / TOC_ROW_H) as usize;
                        if let Some(entry) = self.publication.toc.get(idx) {
                            let ch = entry.chapter;
                            return self.goto_chapter(ch);
                        }
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn status(&self) -> EngineStatus {
        let ch_count = self.publication.chapters.len().max(1);
        let ch_cur = (self.current_chapter() + 1).min(ch_count);
        let pg_count = self.pages.len().max(1);
        let pg_cur = (self.current_page + 1).min(pg_count);

        EngineStatus {
            summary: format!("{} · {}", self.publication.title, self.layout.label()),
            position: format!("Ch {ch_cur}/{ch_count} · Page {pg_cur} / {pg_count}"),
            dirty: self.dirty,
            zoom_pct: (self.zoom * 100.0).round() as u16,
        }
    }

    fn commands(&self) -> Vec<EngineCommand> {
        vec![
            EngineCommand {
                id: "pub.next_page".into(),
                label: "Next Page".into(),
                shortcut: Some("PageDown".into()),
            },
            EngineCommand {
                id: "pub.prev_page".into(),
                label: "Previous Page".into(),
                shortcut: Some("PageUp".into()),
            },
            EngineCommand {
                id: "pub.next_chapter".into(),
                label: "Next Chapter".into(),
                shortcut: Some("Ctrl+]".into()),
            },
            EngineCommand {
                id: "pub.prev_chapter".into(),
                label: "Previous Chapter".into(),
                shortcut: Some("Ctrl+[".into()),
            },
            EngineCommand {
                id: "pub.toggle_layout".into(),
                label: "Toggle Book / 2-Column Magazine Layout".into(),
                shortcut: Some("Ctrl+M".into()),
            },
            EngineCommand {
                id: "pub.toggle_toc".into(),
                label: "Toggle Table of Contents Sidebar".into(),
                shortcut: Some("Ctrl+B".into()),
            },
            EngineCommand {
                id: "pub.zoom_in".into(),
                label: "Zoom In".into(),
                shortcut: Some("+".into()),
            },
            EngineCommand {
                id: "pub.zoom_out".into(),
                label: "Zoom Out".into(),
                shortcut: Some("-".into()),
            },
        ]
    }

    fn run_command(&mut self, id: &str) -> Result<Option<String>, String> {
        match id {
            "pub.next_page" => {
                self.goto_page(self.current_page + 1);
                Ok(Some(format!(
                    "Page {} / {}",
                    self.current_page + 1,
                    self.pages.len()
                )))
            }
            "pub.prev_page" => {
                self.goto_page(self.current_page.saturating_sub(1));
                Ok(Some(format!(
                    "Page {} / {}",
                    self.current_page + 1,
                    self.pages.len()
                )))
            }
            "pub.next_chapter" => {
                let next = (self.current_chapter() + 1)
                    .min(self.publication.chapters.len().saturating_sub(1));
                self.goto_chapter(next);
                Ok(Some(format!("Chapter {}", next + 1)))
            }
            "pub.prev_chapter" => {
                let prev = self.current_chapter().saturating_sub(1);
                self.goto_chapter(prev);
                Ok(Some(format!("Chapter {}", prev + 1)))
            }
            "pub.toggle_layout" => {
                self.layout = self.layout.toggled();
                self.repaginate();
                Ok(Some(format!("Switched to {}", self.layout.label())))
            }
            "pub.toggle_toc" => {
                self.show_toc = !self.show_toc;
                Ok(Some(if self.show_toc {
                    "TOC sidebar shown".into()
                } else {
                    "TOC sidebar hidden".into()
                }))
            }
            "pub.zoom_in" => {
                self.set_zoom(self.zoom + ZOOM_STEP);
                Ok(Some(format!("Zoom {}%", (self.zoom * 100.0).round() as u16)))
            }
            "pub.zoom_out" => {
                self.set_zoom(self.zoom - ZOOM_STEP);
                Ok(Some(format!("Zoom {}%", (self.zoom * 100.0).round() as u16)))
            }
            _ => Err(format!("Unknown Publication command: {id}")),
        }
    }

    fn save(&mut self) -> Result<Vec<u8>, String> {
        self.dirty = false;
        Ok(self.publication.to_markdown().into_bytes())
    }

    fn export(&mut self, format: ExportFormat) -> Result<Vec<u8>, String> {
        match format {
            ExportFormat::Html => Ok(self.publication.to_html(self.layout).into_bytes()),
            ExportFormat::Markdown => Ok(self.publication.to_markdown().into_bytes()),
            ExportFormat::PlainText => Ok(self.publication.to_plain_text().into_bytes()),
            other => Err(format!(
                "Publication engine does not support exporting to {other:?}"
            )),
        }
    }

    fn search(&mut self, query: &str) -> usize {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return 0;
        }
        let mut count = 0usize;
        let mut first_chapter = None;
        for (ci, ch) in self.publication.chapters.iter().enumerate() {
            for block in &ch.blocks {
                let hay = block.plain_text().to_ascii_lowercase();
                let hits = hay.matches(&needle).count();
                if hits > 0 {
                    if first_chapter.is_none() {
                        first_chapter = Some(ci);
                    }
                    count += hits;
                }
            }
        }
        if let Some(ch) = first_chapter {
            self.goto_chapter(ch);
        }
        count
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

    const SAMPLE_FB2: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0">
  <description>
    <title-info>
      <author><first-name>Ada</first-name><last-name>Lovelace</last-name></author>
      <book-title>Analytical Notes</book-title>
    </title-info>
  </description>
  <body>
    <section>
      <title><p>Note A</p></title>
      <p>The Analytical Engine weaves algebraical patterns just as the Jacquard loom weaves flowers and leaves.</p>
    </section>
    <section>
      <title><p>Note B</p></title>
      <p>We may say most aptly that the Analytical Engine is an embodiment of the science of operations.</p>
    </section>
  </body>
</FictionBook>"#;

    #[test]
    fn new_blank_renders_book_and_magazine_layouts() {
        let factory = PubEngineFactory;
        assert_eq!(factory.meta().kind, EngineKind::Publication);
        let mut engine = PubEngine::new();
        engine.new_blank("Field Guide to Typography").expect("new_blank");

        let st = engine.status();
        assert!(st.summary.contains("Field Guide to Typography"));
        assert!(st.summary.contains("Book"));
        assert!(st.dirty);

        // Render in 1-column Book mode.
        let mut buf = vec![0u32; 1024 * 768];
        let mut surf = PixelSurface {
            pixels: &mut buf,
            width: 1024,
            height: 768,
            stride: 1024,
        };
        engine.render(&mut surf);
        let book_non_bg = surf.pixels.iter().filter(|&&p| p != DESK_BG).count();
        assert!(book_non_bg > 100_000, "expected rendered book page + sidebar, got {book_non_bg}");

        // Toggle to 2-column Magazine layout via command.
        engine
            .run_command("pub.toggle_layout")
            .expect("toggle_layout");
        assert_eq!(engine.layout_mode(), LayoutMode::Magazine);
        assert!(engine.status().summary.contains("Magazine"));

        let mut mag_buf = vec![0u32; 1024 * 768];
        let mut mag_surf = PixelSurface {
            pixels: &mut mag_buf,
            width: 1024,
            height: 768,
            stride: 1024,
        };
        engine.render(&mut mag_surf);
        let mag_non_bg = mag_surf.pixels.iter().filter(|&&p| p != DESK_BG).count();
        assert!(mag_non_bg > 100_000);
        assert_ne!(buf, mag_buf, "Magazine 2-col render should differ from Book 1-col render");
    }

    #[test]
    fn open_fb2_ebook_navigation_and_exports() {
        let mut engine = PubEngine::new();
        engine.open("notes.fb2", SAMPLE_FB2).expect("open fb2");
        assert_eq!(engine.publication().title, "Analytical Notes");
        assert_eq!(engine.publication().chapters.len(), 2);
        assert!(engine.page_count() >= 2);
        assert_eq!(engine.current_page(), 0);

        // Navigate chapters & pages.
        engine.run_command("pub.next_chapter").expect("next_chapter");
        assert!(engine.current_page() >= 1);
        assert!(engine.handle_key(key(EngineKeyCode::PageUp)));
        assert_eq!(engine.current_page(), 0);

        // Search finds text and jumps to chapter.
        assert_eq!(engine.search("embodiment"), 1);
        assert!(engine.current_page() >= 1);

        // Exports: HTML, Markdown, PlainText.
        let html = String::from_utf8(engine.export(ExportFormat::Html).expect("html")).unwrap();
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("Analytical Notes"));
        assert!(html.contains("Jacquard loom"));

        let md = String::from_utf8(engine.export(ExportFormat::Markdown).expect("md")).unwrap();
        assert!(md.contains("Note A"));
        assert!(md.contains("Jacquard loom"));

        let txt = String::from_utf8(engine.export(ExportFormat::PlainText).expect("txt")).unwrap();
        assert!(txt.contains("Analytical Engine"));
    }

    #[test]
    fn open_markdown_with_rich_formatting_and_toc_click() {
        let md = "\
# Ocean Atlas

> Deep waters carry quiet currents.

## Atlantic

The **Atlantic** connects *two hemispheres* with `Gulf Stream` warmth.

---

## Pacific

The **Pacific** is the largest ocean basin on Earth.
";
        let mut engine = PubEngine::new();
        engine.open("atlas.book.md", md.as_bytes()).expect("open md");
        assert_eq!(engine.publication().title, "Ocean Atlas");
        assert!(engine.publication().chapters.len() >= 2);
        assert!(engine.publication().toc.len() >= 2);

        // Click second TOC item in the sidebar to jump to chapter 2.
        let ptr = EnginePointer {
            x: 60,
            y: TOC_HEADER_H + 4 + TOC_ROW_H * 2 + 8,
            kind: EnginePointerKind::Down(0),
            left_held: true,
            shift: false,
            ctrl: false,
            alt: false,
        };
        engine.handle_pointer(ptr);

        let html = String::from_utf8(engine.export(ExportFormat::Html).expect("html")).unwrap();
        assert!(html.contains("<strong>Atlantic</strong>"));
        assert!(html.contains("<em>two hemispheres</em>"));
        assert!(html.contains("<code>Gulf Stream</code>"));
        assert!(html.contains("<hr/>"));
        assert!(html.contains("<blockquote>"));
    }
}
