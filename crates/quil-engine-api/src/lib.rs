// SPDX-License-Identifier: GPL-3.0-only
//! Shared contract between the Quil workspace shell (`quil-ui`) and pluggable
//! document engines (Documents, Spreadsheets, Presentations, PDF, Publications).
//!
//! `no_std + alloc` so the exact same trait works on SexOS and on macOS/Linux/Windows.
#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

/// High-level workspace/project archetype selected when creating or opening a Quil project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProjectKind {
    Code,
    Notes,
    Document,
    Spreadsheet,
    Presentation,
    Publication,
    Pdf,
    Mixed,
}

impl ProjectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Notes => "notes",
            Self::Document => "document",
            Self::Spreadsheet => "spreadsheet",
            Self::Presentation => "presentation",
            Self::Publication => "publication",
            Self::Pdf => "pdf",
            Self::Mixed => "mixed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Notes => "Notes & Markdown",
            Self::Document => "Document",
            Self::Spreadsheet => "Spreadsheet",
            Self::Presentation => "Presentation",
            Self::Publication => "Book / Magazine",
            Self::Pdf => "PDF",
            Self::Mixed => "Mixed Workspace",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "code" | "dev" => Some(Self::Code),
            "notes" | "note" | "markdown" | "md" => Some(Self::Notes),
            "document" | "doc" | "docx" | "writer" => Some(Self::Document),
            "spreadsheet" | "sheet" | "sheets" | "xlsx" | "calc" => Some(Self::Spreadsheet),
            "presentation" | "deck" | "slides" | "pptx" => Some(Self::Presentation),
            "publication" | "pub" | "book" | "magazine" | "epub" => Some(Self::Publication),
            "pdf" => Some(Self::Pdf),
            "mixed" | "workspace" | "all" => Some(Self::Mixed),
            _ => None,
        }
    }

    pub fn all() -> &'static [ProjectKind] {
        &[
            Self::Code,
            Self::Notes,
            Self::Document,
            Self::Spreadsheet,
            Self::Presentation,
            Self::Publication,
            Self::Pdf,
            Self::Mixed,
        ]
    }

    pub fn default_entry(self) -> &'static str {
        match self {
            Self::Code => "README.md",
            Self::Notes => "notes.md",
            Self::Document => "document.docx",
            Self::Spreadsheet => "sheet.csv",
            Self::Presentation => "deck.md",
            Self::Publication => "book.md",
            Self::Pdf => "document.pdf",
            Self::Mixed => "README.md",
        }
    }
}

/// Minimal `quil.toml` project manifest (dependency-free parser/serializer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectManifest {
    pub name: String,
    pub kind: ProjectKind,
    pub entry: String,
}

impl ProjectManifest {
    pub fn new(name: impl Into<String>, kind: ProjectKind) -> Self {
        Self {
            name: name.into(),
            kind,
            entry: kind.default_entry().to_string(),
        }
    }

    pub fn to_toml(&self) -> String {
        format!(
            "[project]\nname = \"{}\"\nkind = \"{}\"\nentry = \"{}\"\n",
            escape_toml(&self.name),
            self.kind.as_str(),
            escape_toml(&self.entry),
        )
    }

    pub fn parse_toml(src: &str) -> Option<Self> {
        let mut name = None;
        let mut kind = None;
        let mut entry = None;
        for raw in src.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                continue;
            }
            let (k, v) = line.split_once('=')?;
            let k = k.trim();
            let v = v.trim().trim_matches('"');
            match k {
                "name" => name = Some(v.to_string()),
                "kind" | "type" => kind = ProjectKind::from_str(v),
                "entry" => entry = Some(v.to_string()),
                _ => {}
            }
        }
        let kind = kind.unwrap_or(ProjectKind::Mixed);
        Some(Self {
            name: name.unwrap_or_else(|| "Untitled Project".to_string()),
            kind,
            entry: entry.unwrap_or_else(|| kind.default_entry().to_string()),
        })
    }
}

fn escape_toml(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Category of a pluggable engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EngineKind {
    Text,
    Document,
    Spreadsheet,
    Presentation,
    Pdf,
    Publication,
}

/// Static descriptor for an engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: EngineKind,
    pub extensions: &'static [&'static str],
    pub description: &'static str,
}

/// XRGB8888 (`0x00RRGGBB`) pixel buffer handed to an engine for rendering its viewport.
pub struct PixelSurface<'a> {
    pub pixels: &'a mut [u32],
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

impl<'a> PixelSurface<'a> {
    pub fn clear(&mut self, rgb: u32) {
        let w = self.width as usize;
        let h = self.height as usize;
        let s = self.stride as usize;
        for y in 0..h {
            let row = y * s;
            if row + w <= self.pixels.len() {
                self.pixels[row..row + w].fill(rgb);
            }
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
        let x0 = x.max(0).min(self.width as i32) as usize;
        let y0 = y.max(0).min(self.height as i32) as usize;
        let x1 = (x + w).max(0).min(self.width as i32) as usize;
        let y1 = (y + h).max(0).min(self.height as i32) as usize;
        let s = self.stride as usize;
        for py in y0..y1 {
            let row = py * s;
            if row + x1 <= self.pixels.len() {
                self.pixels[row + x0..row + x1].fill(rgb);
            }
        }
    }

    #[inline]
    pub fn put_pixel(&mut self, x: i32, y: i32, rgb: u32) {
        if x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height {
            let idx = (y as usize) * (self.stride as usize) + (x as usize);
            if idx < self.pixels.len() {
                self.pixels[idx] = rgb;
            }
        }
    }

    /// Blits an RGBA8888 buffer onto this surface at `(dx, dy)` over a white/background fill.
    pub fn blit_rgba(&mut self, dx: i32, dy: i32, src_w: u32, src_h: u32, rgba: &[u8]) {
        for sy in 0..src_h as i32 {
            let ty = dy + sy;
            if ty < 0 || ty >= self.height as i32 {
                continue;
            }
            for sx in 0..src_w as i32 {
                let tx = dx + sx;
                if tx < 0 || tx >= self.width as i32 {
                    continue;
                }
                let si = ((sy as usize) * (src_w as usize) + (sx as usize)) * 4;
                if si + 3 >= rgba.len() {
                    continue;
                }
                let a = rgba[si + 3] as u32;
                if a == 0 {
                    continue;
                }
                let r = rgba[si] as u32;
                let g = rgba[si + 1] as u32;
                let b = rgba[si + 2] as u32;
                let di = (ty as usize) * (self.stride as usize) + (tx as usize);
                if di >= self.pixels.len() {
                    continue;
                }
                if a == 255 {
                    self.pixels[di] = (r << 16) | (g << 8) | b;
                } else {
                    let dst = self.pixels[di];
                    let dr = (dst >> 16) & 0xFF;
                    let dg = (dst >> 8) & 0xFF;
                    let db = dst & 0xFF;
                    let ia = 255 - a;
                    let nr = (r * a + dr * ia) / 255;
                    let ng = (g * a + dg * ia) / 255;
                    let nb = (b * a + db * ia) / 255;
                    self.pixels[di] = (nr << 16) | (ng << 8) | nb;
                }
            }
        }
    }
}

/// Portable key event forwarded from Quil's shell to the active engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKeyCode {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Esc,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    F(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineKey {
    pub code: EngineKeyCode,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub sup: bool,
}

/// Portable pointer event in viewport-local coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnginePointerKind {
    Move,
    Down(u8),
    Up(u8),
    Wheel(i32),
    Leave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnginePointer {
    pub x: i32,
    pub y: i32,
    pub kind: EnginePointerKind,
    pub left_held: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// Command exposed by an engine into Quil's command palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineCommand {
    pub id: String,
    pub label: String,
    pub shortcut: Option<String>,
}

/// Status bar metadata reported by an engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineStatus {
    pub summary: String,
    pub position: String,
    pub dirty: bool,
    pub zoom_pct: u16,
}

impl Default for EngineStatus {
    fn default() -> Self {
        Self {
            summary: String::new(),
            position: String::new(),
            dirty: false,
            zoom_pct: 100,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Pdf,
    Html,
    Markdown,
    Csv,
    PlainText,
    Epub,
    Docx,
    Xlsx,
    Pptx,
}

/// Core trait implemented by every pluggable Quil document engine.
pub trait DocumentEngine: Send {
    fn meta(&self) -> EngineMeta;
    fn open(&mut self, path: &str, bytes: &[u8]) -> Result<(), String>;
    fn new_blank(&mut self, title: &str) -> Result<(), String>;
    fn render(&mut self, surface: &mut PixelSurface<'_>);
    fn handle_key(&mut self, key: EngineKey) -> bool;
    fn handle_pointer(&mut self, ptr: EnginePointer) -> bool;
    fn status(&self) -> EngineStatus;
    fn commands(&self) -> Vec<EngineCommand> {
        vec![]
    }
    fn run_command(&mut self, _id: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn save(&mut self) -> Result<Vec<u8>, String> {
        Err("This engine is read-only".to_string())
    }
    fn export(&mut self, format: ExportFormat) -> Result<Vec<u8>, String> {
        Err(format!("Export to {:?} is not supported by this engine", format))
    }
    fn search(&mut self, _query: &str) -> usize {
        0
    }
}

/// Factory registered in `EngineRegistry` to instantiate engines on demand.
pub trait EngineFactory: Send + Sync {
    fn meta(&self) -> EngineMeta;
    fn create(&self) -> Box<dyn DocumentEngine>;
}

/// Registry of available engines in the current Quil build (Lite or Deluxe).
#[derive(Default)]
pub struct EngineRegistry {
    factories: Vec<Box<dyn EngineFactory>>,
}

impl EngineRegistry {
    pub fn new() -> Self {
        Self { factories: Vec::new() }
    }

    pub fn register(&mut self, factory: Box<dyn EngineFactory>) {
        self.factories.push(factory);
    }

    pub fn list(&self) -> Vec<EngineMeta> {
        self.factories.iter().map(|f| f.meta()).collect()
    }

    pub fn find_for_path(&self, path: &str) -> Option<&dyn EngineFactory> {
        let ext = path.rsplit('.').next()?.to_ascii_lowercase();
        for f in &self.factories {
            if f.meta()
                .extensions
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&ext))
            {
                return Some(f.as_ref());
            }
        }
        None
    }

    pub fn find_by_kind(&self, kind: EngineKind) -> Option<&dyn EngineFactory> {
        self.factories
            .iter()
            .find(|f| f.meta().kind == kind)
            .map(|f| f.as_ref())
    }

    pub fn create_for_path(&self, path: &str) -> Option<Box<dyn DocumentEngine>> {
        self.find_for_path(path).map(|f| f.create())
    }

    pub fn create_for_kind(&self, kind: EngineKind) -> Option<Box<dyn DocumentEngine>> {
        self.find_by_kind(kind).map(|f| f.create())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_roundtrip() {
        let m = ProjectManifest::new("My Magazine", ProjectKind::Publication);
        let toml = m.to_toml();
        let parsed = ProjectManifest::parse_toml(&toml).expect("parse");
        assert_eq!(parsed, m);
    }

    #[test]
    fn pixel_surface_fill_and_blit() {
        let mut buf = vec![0x00102030u32; 16];
        let mut surf = PixelSurface { pixels: &mut buf, width: 4, height: 4, stride: 4 };
        surf.fill_rect(1, 1, 2, 2, 0x00FFFFFF);
        assert_eq!(surf.pixels[0], 0x00102030);
        assert_eq!(surf.pixels[5], 0x00FFFFFF);
        assert_eq!(surf.pixels[10], 0x00FFFFFF);
    }
}
