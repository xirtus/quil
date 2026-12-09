// SPDX-License-Identifier: GPL-3.0-only
//! Quil Deluxe Spreadsheet & Chart engine wrapping `gridcraft-engine` + `gridcraft-chart`
//! for `.xlsx`, `.xls`, `.csv`, `.tsv`.

mod text;

use gridcraft_engine::core::{CellRef, Value};
use gridcraft_engine::{DocState, Session, Trust};
use quil_engine_api::{
    DocumentEngine, EngineCommand, EngineFactory, EngineKey, EngineKeyCode, EngineKind, EngineMeta,
    EnginePointer, EnginePointerKind, EngineStatus, ExportFormat, PixelSurface,
};
use serde_json::{json, Value as Json};
use sex_font::Style;

const FORMULA_BAR_H: i32 = 30;
const COL_HEADER_H: i32 = 24;
const ROW_HEADER_W: i32 = 48;
const TAB_BAR_H: i32 = 26;

const BG_GRID: u32 = 0x00FF_FFFF;
const BG_CHROME: u32 = 0x00F1_F5F9;
const BG_HEADER_ACTIVE: u32 = 0x00DB_EAFE;
const BG_CELL_ACTIVE: u32 = 0x00EF_F6FF;
const BORDER_GRID: u32 = 0x00E2_E8F0;
const BORDER_CHROME: u32 = 0x00CB_D5E1;
const ACCENT: u32 = 0x0025_63EB;
const TEXT_PRIMARY: u32 = 0x000F_172A;
const TEXT_MUTED: u32 = 0x0047_5569;
const TEXT_ERROR: u32 = 0x00DC_2626;

pub const SHEET_ENGINE_META: EngineMeta = EngineMeta {
    id: "quil-engine-sheet",
    name: "Spreadsheet",
    kind: EngineKind::Spreadsheet,
    extensions: &["xlsx", "xls", "csv", "tsv"],
    description: "Spreadsheet & chart engine powered by GridCraft (.xlsx, .xls, .csv, .tsv)",
};

/// Convert 0-based column index to Excel column letters (`0 -> "A"`, `26 -> "AA"`).
pub fn column_name(mut col: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out.into_iter().rev().collect()
}

/// Pluggable Quil Deluxe spreadsheet & chart engine backed by GridCraft.
pub struct SheetEngine {
    session: Session,
    path: String,
    title: String,
    cursor_row: u32,
    cursor_col: u32,
    scroll_row: u32,
    scroll_col: u32,
    zoom_pct: u16,
    editing: bool,
    edit_buf: String,
    last_viewport: (u32, u32),
    sheet_tab_rects: Vec<(usize, i32, i32, i32, i32)>,
}

impl Default for SheetEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SheetEngine {
    pub fn new() -> Self {
        let mut session = Session::new();
        session.new_workbook();
        Self {
            session,
            path: "Untitled.xlsx".to_string(),
            title: "Untitled".to_string(),
            cursor_row: 0,
            cursor_col: 0,
            scroll_row: 0,
            scroll_col: 0,
            zoom_pct: 100,
            editing: false,
            edit_buf: String::new(),
            last_viewport: (800, 600),
            sheet_tab_rects: Vec::new(),
        }
    }

    /// Sets cell `(row, col)` to `input` (number, text, or `=FORMULA`).
    pub fn set_cell(&mut self, row: u32, col: u32, input: &str) -> Result<(), String> {
        let cell = CellRef::new(row, col).a1();
        self.run_gc("cell.set", json!({ "cell": cell, "input": input }))
            .map(|_| ())
    }

    /// Formatted display text at `(row, col)` on the active sheet.
    pub fn cell_display(&self, row: u32, col: u32) -> String {
        let Ok(d) = self.session.doc() else {
            return String::new();
        };
        let Some(sheet) = d.wb.active() else {
            return String::new();
        };
        gridcraft_engine::display::cell_text(&d.wb, sheet, CellRef::new(row, col))
    }

    /// Raw input text (formula or constant) at `(row, col)` on the active sheet.
    pub fn cell_input(&self, row: u32, col: u32) -> String {
        self.session
            .doc()
            .ok()
            .and_then(|d| d.wb.active().map(|s| s.input_text(CellRef::new(row, col))))
            .unwrap_or_default()
    }

    /// Current active cell `(row, col)`.
    pub fn cursor(&self) -> (u32, u32) {
        (self.cursor_row, self.cursor_col)
    }

    fn run_gc(&mut self, id: &str, params: Json) -> Result<Json, String> {
        self.session.execute_headless(id, params).map_err(|e| e.to_string())
    }

    fn zoom_scale(&self) -> f32 {
        self.zoom_pct as f32 / 100.0
    }

    fn scaled_col_width(&self, col: u32) -> i32 {
        let base = self
            .session
            .doc()
            .ok()
            .and_then(|d| d.wb.active().map(|s| s.col_width(col)))
            .unwrap_or(72.0);
        (base * self.zoom_scale()).round().max(24.0) as i32
    }

    fn scaled_row_height(&self, row: u32) -> i32 {
        let base = self
            .session
            .doc()
            .ok()
            .and_then(|d| d.wb.active().map(|s| s.row_height(row)))
            .unwrap_or(22.0);
        (base * self.zoom_scale()).round().max(16.0) as i32
    }

    fn commit_edit(&mut self) {
        if self.editing {
            let text = std::mem::take(&mut self.edit_buf);
            self.editing = false;
            let _ = self.set_cell(self.cursor_row, self.cursor_col, &text);
        }
    }

    fn ensure_cursor_visible(&mut self) {
        if self.cursor_row < self.scroll_row {
            self.scroll_row = self.cursor_row;
        }
        if self.cursor_col < self.scroll_col {
            self.scroll_col = self.cursor_col;
        }
        let (vw, vh) = self.last_viewport;
        let grid_w = (vw as i32 - ROW_HEADER_W).max(80);
        let grid_h = (vh as i32 - FORMULA_BAR_H - COL_HEADER_H - TAB_BAR_H).max(40);

        // Scroll right if cursor_col is past right edge
        let mut x = 0;
        for c in self.scroll_col..=self.cursor_col {
            x += self.scaled_col_width(c);
        }
        while x > grid_w && self.scroll_col < self.cursor_col {
            x -= self.scaled_col_width(self.scroll_col);
            self.scroll_col += 1;
        }

        // Scroll down if cursor_row is past bottom edge
        let mut y = 0;
        for r in self.scroll_row..=self.cursor_row {
            y += self.scaled_row_height(r);
        }
        while y > grid_h && self.scroll_row < self.cursor_row {
            y -= self.scaled_row_height(self.scroll_row);
            self.scroll_row += 1;
        }
    }

    fn sync_selection(&mut self) {
        let a1 = CellRef::new(self.cursor_row, self.cursor_col).a1();
        let _ = self.run_gc("selection.set", json!({ "range": a1 }));
    }

    fn writable_save_path(&self) -> String {
        let lower = self.path.to_ascii_lowercase();
        if lower.ends_with(".xlsx") || lower.ends_with(".csv") || lower.ends_with(".tsv") {
            self.path.clone()
        } else {
            let stem = self.path.rsplit_once('.').map_or(self.path.as_str(), |(s, _)| s);
            format!("{stem}.xlsx")
        }
    }

    fn render_charts(&self, surface: &mut PixelSurface<'_>, grid_x0: i32, grid_y0: i32, grid_y1: i32) {
        let Ok(d) = self.session.doc() else {
            return;
        };
        let si = d.wb.active_sheet();
        let Some(sheet) = d.wb.sheets.get(si) else {
            return;
        };
        if sheet.charts.is_empty() {
            return;
        }
        let scale = self.zoom_scale();
        let measure = text::SexFontMeasure;

        for chart in &sheet.charts {
            let a = chart.anchor;
            // Compute pixel origin of anchor cell relative to scroll origin
            let mut cx = grid_x0;
            if a.cell.col >= self.scroll_col {
                for c in self.scroll_col..a.cell.col {
                    cx += self.scaled_col_width(c);
                }
            } else {
                for c in a.cell.col..self.scroll_col {
                    cx -= self.scaled_col_width(c);
                }
            }
            let mut cy = grid_y0;
            if a.cell.row >= self.scroll_row {
                for r in self.scroll_row..a.cell.row {
                    cy += self.scaled_row_height(r);
                }
            } else {
                for r in a.cell.row..self.scroll_row {
                    cy -= self.scaled_row_height(r);
                }
            }
            cx += (a.dx * (4.0 / 3.0) * scale).round() as i32;
            cy += (a.dy * (4.0 / 3.0) * scale).round() as i32;
            let cw = ((a.width * (4.0 / 3.0) * scale).round() as u32).clamp(64, 1600);
            let ch = ((a.height * (4.0 / 3.0) * scale).round() as u32).clamp(48, 1200);

            if cx + cw as i32 <= grid_x0
                || cy + ch as i32 <= grid_y0
                || cx >= surface.width as i32
                || cy >= grid_y1
            {
                continue;
            }

            let data = gridcraft_chart::resolve(&d.wb, si, chart);
            let prims = gridcraft_chart::render(chart, &data, cw as f32, ch as f32, &measure);
            let rgba = gridcraft_chart::rasterize(&prims, cw, ch, [255, 255, 255, 255]);
            surface.blit_rgba(cx, cy, cw, ch, &rgba);

            // Border around chart card
            surface.fill_rect(cx, cy, cw as i32, 1, BORDER_CHROME);
            surface.fill_rect(cx, cy + ch as i32 - 1, cw as i32, 1, BORDER_CHROME);
            surface.fill_rect(cx, cy, 1, ch as i32, BORDER_CHROME);
            surface.fill_rect(cx + cw as i32 - 1, cy, 1, ch as i32, BORDER_CHROME);

            // Overlay chart text labels with sex-font
            for prim in &prims {
                if let gridcraft_chart::Prim::Text {
                    x,
                    y,
                    text: label,
                    size,
                    color,
                    bold,
                    align,
                    valign,
                    ..
                } = prim
                {
                    let tw = text::measure_text(label, *size, *bold);
                    let lx = match align {
                        gridcraft_chart::HAlign::Left => cx + x.round() as i32,
                        gridcraft_chart::HAlign::Center => cx + (x - tw * 0.5).round() as i32,
                        gridcraft_chart::HAlign::Right => cx + (x - tw).round() as i32,
                    };
                    let ly = match valign {
                        gridcraft_chart::VAlign::Top => cy + y.round() as i32,
                        gridcraft_chart::VAlign::Middle => cy + (y - size * 0.5).round() as i32,
                        gridcraft_chart::VAlign::Bottom => cy + (y - size).round() as i32,
                    };
                    let rgb = ((color[0] as u32) << 16) | ((color[1] as u32) << 8) | (color[2] as u32);
                    let style = if *bold { Style::BOLD } else { Style::REGULAR };
                    text::draw_text_clipped(
                        surface,
                        label,
                        lx,
                        ly,
                        *size,
                        rgb,
                        style,
                        cx.max(grid_x0),
                        cy.max(grid_y0),
                        (cx + cw as i32).min(surface.width as i32),
                        (cy + ch as i32).min(grid_y1),
                    );
                }
            }
        }
    }
}

impl DocumentEngine for SheetEngine {
    fn meta(&self) -> EngineMeta {
        SHEET_ENGINE_META
    }

    fn open(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let (wb, _warnings) =
            gridcraft_engine::io::open_bytes(path, bytes).map_err(|e| e.to_string())?;
        let title = path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(path)
            .to_string();
        let mut session = Session::new();
        session.add_document(DocState::from_saved(
            wb,
            Some(path.to_string()),
            title.clone(),
            Trust::FromFile,
        ));
        self.session = session;
        self.path = path.to_string();
        self.title = title;
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.scroll_row = 0;
        self.scroll_col = 0;
        self.editing = false;
        self.edit_buf.clear();
        Ok(())
    }

    fn new_blank(&mut self, title: &str) -> Result<(), String> {
        let mut session = Session::new();
        session.new_workbook();
        let clean = if title.trim().is_empty() { "Untitled" } else { title.trim() };
        self.session = session;
        self.title = clean.to_string();
        self.path = format!("{clean}.xlsx");
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.scroll_row = 0;
        self.scroll_col = 0;
        self.editing = false;
        self.edit_buf.clear();
        Ok(())
    }

    fn render(&mut self, surface: &mut PixelSurface<'_>) {
        let vw = surface.width as i32;
        let vh = surface.height as i32;
        if vw <= 0 || vh <= 0 {
            return;
        }
        self.last_viewport = (surface.width, surface.height);

        surface.clear(BG_GRID);

        let grid_x0 = ROW_HEADER_W;
        let grid_y0 = FORMULA_BAR_H + COL_HEADER_H;
        let grid_y1 = (vh - TAB_BAR_H).max(grid_y0);
        let font_px = (12.5 * self.zoom_scale()).clamp(9.0, 28.0);

        // 1. Formula bar
        surface.fill_rect(0, 0, vw, FORMULA_BAR_H, BG_CHROME);
        surface.fill_rect(0, FORMULA_BAR_H - 1, vw, 1, BORDER_CHROME);
        // Active cell address box
        surface.fill_rect(6, 4, 62, FORMULA_BAR_H - 8, BG_GRID);
        surface.fill_rect(6, 4, 62, 1, BORDER_CHROME);
        surface.fill_rect(6, FORMULA_BAR_H - 5, 62, 1, BORDER_CHROME);
        let a1 = CellRef::new(self.cursor_row, self.cursor_col).a1();
        text::draw_text_clipped(surface, &a1, 12, 8, 12.0, TEXT_PRIMARY, Style::BOLD, 8, 4, 66, FORMULA_BAR_H - 4);
        // fx indicator
        text::draw_text_clipped(surface, "fx", 78, 8, 12.5, TEXT_MUTED, Style::ITALIC, 74, 4, 102, FORMULA_BAR_H - 4);
        // Formula input box
        let fx_x = 104;
        surface.fill_rect(fx_x, 4, (vw - fx_x - 8).max(16), FORMULA_BAR_H - 8, BG_GRID);
        let formula_text = if self.editing {
            format!("{}|", self.edit_buf)
        } else {
            self.cell_input(self.cursor_row, self.cursor_col)
        };
        text::draw_text_clipped(
            surface,
            &formula_text,
            fx_x + 6,
            8,
            12.5,
            TEXT_PRIMARY,
            Style::REGULAR,
            fx_x + 2,
            4,
            vw - 10,
            FORMULA_BAR_H - 4,
        );

        // 2. Corner box + column headers + row headers
        surface.fill_rect(0, FORMULA_BAR_H, ROW_HEADER_W, COL_HEADER_H, BG_CHROME);
        surface.fill_rect(0, FORMULA_BAR_H + COL_HEADER_H - 1, vw, 1, BORDER_CHROME);
        surface.fill_rect(ROW_HEADER_W - 1, FORMULA_BAR_H, 1, grid_y1 - FORMULA_BAR_H, BORDER_CHROME);

        // Collect visible columns & rows
        let mut vis_cols = Vec::new();
        let mut x = grid_x0;
        let mut col = self.scroll_col;
        while x < vw {
            let cw = self.scaled_col_width(col);
            vis_cols.push((col, x, cw));
            let hdr_bg = if col == self.cursor_col { BG_HEADER_ACTIVE } else { BG_CHROME };
            surface.fill_rect(x, FORMULA_BAR_H, cw, COL_HEADER_H - 1, hdr_bg);
            surface.fill_rect(x + cw - 1, FORMULA_BAR_H, 1, grid_y1 - FORMULA_BAR_H, BORDER_GRID);
            let label = column_name(col);
            let tw = text::measure_text(&label, 12.0, col == self.cursor_col);
            let lx = x + ((cw as f32 - tw) * 0.5).round() as i32;
            text::draw_text_clipped(
                surface,
                &label,
                lx,
                FORMULA_BAR_H + 5,
                12.0,
                if col == self.cursor_col { ACCENT } else { TEXT_MUTED },
                if col == self.cursor_col { Style::BOLD } else { Style::REGULAR },
                x,
                FORMULA_BAR_H,
                (x + cw).min(vw),
                FORMULA_BAR_H + COL_HEADER_H,
            );
            x += cw;
            col += 1;
        }

        let mut vis_rows = Vec::new();
        let mut y = grid_y0;
        let mut row = self.scroll_row;
        while y < grid_y1 {
            let rh = self.scaled_row_height(row);
            vis_rows.push((row, y, rh));
            let hdr_bg = if row == self.cursor_row { BG_HEADER_ACTIVE } else { BG_CHROME };
            surface.fill_rect(0, y, ROW_HEADER_W - 1, rh, hdr_bg);
            surface.fill_rect(0, y + rh - 1, vw, 1, BORDER_GRID);
            let label = (row + 1).to_string();
            let tw = text::measure_text(&label, 11.5, row == self.cursor_row);
            let lx = (ROW_HEADER_W - 6 - tw.round() as i32).max(2);
            text::draw_text_clipped(
                surface,
                &label,
                lx,
                y + ((rh - 12) / 2).max(1),
                11.5,
                if row == self.cursor_row { ACCENT } else { TEXT_MUTED },
                if row == self.cursor_row { Style::BOLD } else { Style::REGULAR },
                0,
                y,
                ROW_HEADER_W - 2,
                (y + rh).min(grid_y1),
            );
            y += rh;
            row += 1;
        }

        // 3. Visible cells
        if let Ok(d) = self.session.doc() {
            if let Some(sheet) = d.wb.active() {
                for &(r, ry, rh) in &vis_rows {
                    for &(c, cx, cw) in &vis_cols {
                        let is_active = r == self.cursor_row && c == self.cursor_col;
                        if is_active {
                            surface.fill_rect(cx, ry, cw - 1, rh - 1, BG_CELL_ACTIVE);
                        }
                        let cell_ref = CellRef::new(r, c);
                        let display = if is_active && self.editing {
                            format!("{}|", self.edit_buf)
                        } else {
                            gridcraft_engine::display::cell_text(&d.wb, sheet, cell_ref)
                        };
                        if !display.is_empty() {
                            let val = sheet.value(cell_ref);
                            let right_align = !self.editing && matches!(val, Value::Number(_));
                            let is_err = matches!(val, Value::Error(_));
                            let font_style = &d.wb.styles.get(sheet.style_id(cell_ref)).font;
                            let style = Style {
                                bold: font_style.bold,
                                italic: font_style.italic,
                            };
                            let color = if is_err { TEXT_ERROR } else { TEXT_PRIMARY };
                            let tx = if right_align {
                                let tw = text::measure_text(&display, font_px, style.bold);
                                (cx + cw - 5 - tw.round() as i32).max(cx + 3)
                            } else {
                                cx + 4
                            };
                            let ty = ry + ((rh as f32 - font_px) * 0.5).round().max(1.0) as i32;
                            text::draw_text_clipped(
                                surface,
                                &display,
                                tx,
                                ty,
                                font_px,
                                color,
                                style,
                                cx + 1,
                                ry,
                                (cx + cw - 2).min(vw),
                                (ry + rh - 1).min(grid_y1),
                            );
                        }
                        if is_active {
                            // 2px active cell outline
                            surface.fill_rect(cx, ry, cw, 2, ACCENT);
                            surface.fill_rect(cx, ry + rh - 2, cw, 2, ACCENT);
                            surface.fill_rect(cx, ry, 2, rh, ACCENT);
                            surface.fill_rect(cx + cw - 2, ry, 2, rh, ACCENT);
                        }
                    }
                }
            }
        }

        // 4. Embedded charts
        self.render_charts(surface, grid_x0, grid_y0, grid_y1);

        // 5. Bottom sheet tab bar
        surface.fill_rect(0, grid_y1, vw, TAB_BAR_H, BG_CHROME);
        surface.fill_rect(0, grid_y1, vw, 1, BORDER_CHROME);
        self.sheet_tab_rects.clear();
        if let Ok(d) = self.session.doc() {
            let active_idx = d.wb.active_sheet();
            let mut tx = 8;
            for (idx, sh) in d.wb.sheets.iter().enumerate() {
                let tw = (text::measure_text(&sh.name, 12.0, idx == active_idx).ceil() as i32 + 20).max(56);
                let is_active = idx == active_idx;
                let bg = if is_active { BG_GRID } else { BG_CHROME };
                surface.fill_rect(tx, grid_y1 + 2, tw, TAB_BAR_H - 4, bg);
                if is_active {
                    surface.fill_rect(tx, grid_y1 + TAB_BAR_H - 3, tw, 2, ACCENT);
                }
                text::draw_text_clipped(
                    surface,
                    &sh.name,
                    tx + 10,
                    grid_y1 + 6,
                    12.0,
                    if is_active { ACCENT } else { TEXT_MUTED },
                    if is_active { Style::BOLD } else { Style::REGULAR },
                    tx,
                    grid_y1,
                    (tx + tw).min(vw),
                    vh,
                );
                self.sheet_tab_rects.push((idx, tx, grid_y1, tw, TAB_BAR_H));
                tx += tw + 4;
            }
        }
    }

    fn handle_key(&mut self, key: EngineKey) -> bool {
        let mod_held = key.ctrl || key.sup;

        if self.editing {
            match key.code {
                EngineKeyCode::Enter => {
                    self.commit_edit();
                    self.cursor_row = self.cursor_row.saturating_add(1);
                    self.ensure_cursor_visible();
                    self.sync_selection();
                    return true;
                }
                EngineKeyCode::Tab => {
                    self.commit_edit();
                    self.cursor_col = self.cursor_col.saturating_add(1);
                    self.ensure_cursor_visible();
                    self.sync_selection();
                    return true;
                }
                EngineKeyCode::Esc => {
                    self.editing = false;
                    self.edit_buf.clear();
                    return true;
                }
                EngineKeyCode::Backspace => {
                    self.edit_buf.pop();
                    return true;
                }
                EngineKeyCode::Char(c) if !mod_held && !key.alt && !c.is_control() => {
                    self.edit_buf.push(c);
                    return true;
                }
                _ => return false,
            }
        }

        if mod_held {
            match key.code {
                EngineKeyCode::Char('+') | EngineKeyCode::Char('=') => {
                    self.zoom_pct = (self.zoom_pct + 10).min(300);
                    return true;
                }
                EngineKeyCode::Char('-') => {
                    self.zoom_pct = self.zoom_pct.saturating_sub(10).max(50);
                    return true;
                }
                EngineKeyCode::Char('0') => {
                    self.zoom_pct = 100;
                    return true;
                }
                EngineKeyCode::Char('z') | EngineKeyCode::Char('Z') => {
                    let cmd = if key.shift { "edit.redo" } else { "edit.undo" };
                    return self.run_gc(cmd, json!({})).is_ok();
                }
                EngineKeyCode::Char('y') | EngineKeyCode::Char('Y') => {
                    return self.run_gc("edit.redo", json!({})).is_ok();
                }
                EngineKeyCode::Char('b') | EngineKeyCode::Char('B') => {
                    self.sync_selection();
                    return self.run_gc("home.bold", json!({})).is_ok();
                }
                EngineKeyCode::Char('i') | EngineKeyCode::Char('I') => {
                    self.sync_selection();
                    return self.run_gc("home.italic", json!({})).is_ok();
                }
                _ => {}
            }
        }

        match key.code {
            EngineKeyCode::Up => {
                self.cursor_row = self.cursor_row.saturating_sub(1);
                self.ensure_cursor_visible();
                self.sync_selection();
                true
            }
            EngineKeyCode::Down | EngineKeyCode::Enter => {
                self.cursor_row = self.cursor_row.saturating_add(1);
                self.ensure_cursor_visible();
                self.sync_selection();
                true
            }
            EngineKeyCode::Left => {
                self.cursor_col = self.cursor_col.saturating_sub(1);
                self.ensure_cursor_visible();
                self.sync_selection();
                true
            }
            EngineKeyCode::Right | EngineKeyCode::Tab => {
                self.cursor_col = self.cursor_col.saturating_add(1);
                self.ensure_cursor_visible();
                self.sync_selection();
                true
            }
            EngineKeyCode::Home => {
                self.cursor_col = 0;
                if mod_held {
                    self.cursor_row = 0;
                }
                self.ensure_cursor_visible();
                self.sync_selection();
                true
            }
            EngineKeyCode::PageUp => {
                self.cursor_row = self.cursor_row.saturating_sub(15);
                self.scroll_row = self.scroll_row.saturating_sub(15);
                self.ensure_cursor_visible();
                self.sync_selection();
                true
            }
            EngineKeyCode::PageDown => {
                self.cursor_row = self.cursor_row.saturating_add(15);
                self.scroll_row = self.scroll_row.saturating_add(15);
                self.ensure_cursor_visible();
                self.sync_selection();
                true
            }
            EngineKeyCode::Delete | EngineKeyCode::Backspace => {
                self.sync_selection();
                let _ = self.run_gc("edit.clearContents", json!({}));
                true
            }
            EngineKeyCode::F(2) => {
                self.edit_buf = self.cell_input(self.cursor_row, self.cursor_col);
                self.editing = true;
                true
            }
            EngineKeyCode::Char(c) if !mod_held && !key.alt && !c.is_control() => {
                self.edit_buf = c.to_string();
                self.editing = true;
                true
            }
            _ => false,
        }
    }

    fn handle_pointer(&mut self, ptr: EnginePointer) -> bool {
        match ptr.kind {
            EnginePointerKind::Wheel(delta) => {
                let step = if delta > 0 { -3i32 } else { 3i32 };
                if ptr.shift {
                    self.scroll_col = (self.scroll_col as i32 + step).max(0) as u32;
                } else {
                    self.scroll_row = (self.scroll_row as i32 + step).max(0) as u32;
                }
                true
            }
            EnginePointerKind::Down(0) => {
                // Check sheet tab bar clicks
                if let Some(&(sheet_idx, _, _, _, _)) = self
                    .sheet_tab_rects
                    .iter()
                    .find(|&&(_, x, y, w, h)| ptr.x >= x && ptr.x < x + w && ptr.y >= y && ptr.y < y + h)
                {
                    self.commit_edit();
                    let _ = self.run_gc("sheet.activate", json!({ "sheet": sheet_idx }));
                    self.cursor_row = 0;
                    self.cursor_col = 0;
                    self.scroll_row = 0;
                    self.scroll_col = 0;
                    return true;
                }

                let grid_x0 = ROW_HEADER_W;
                let grid_y0 = FORMULA_BAR_H + COL_HEADER_H;
                let grid_y1 = (self.last_viewport.1 as i32 - TAB_BAR_H).max(grid_y0);

                if ptr.x >= grid_x0 && ptr.y >= grid_y0 && ptr.y < grid_y1 {
                    self.commit_edit();
                    let mut x = grid_x0;
                    let mut col = self.scroll_col;
                    while x + self.scaled_col_width(col) <= ptr.x && col < 16_383 {
                        x += self.scaled_col_width(col);
                        col += 1;
                    }
                    let mut y = grid_y0;
                    let mut row = self.scroll_row;
                    while y + self.scaled_row_height(row) <= ptr.y && row < 1_048_575 {
                        y += self.scaled_row_height(row);
                        row += 1;
                    }
                    self.cursor_row = row;
                    self.cursor_col = col;
                    self.sync_selection();
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn status(&self) -> EngineStatus {
        let (sheet_name, chart_count, dirty) = match self.session.doc() {
            Ok(d) => {
                let sh = d.wb.active();
                (
                    sh.map_or("Sheet1", |s| s.name.as_str()).to_string(),
                    sh.map_or(0, |s| s.charts.len()),
                    d.is_dirty(),
                )
            }
            Err(_) => ("Sheet1".to_string(), 0, false),
        };
        let summary = if chart_count > 0 {
            format!("{} · {} chart(s)", sheet_name, chart_count)
        } else {
            sheet_name
        };
        let a1 = CellRef::new(self.cursor_row, self.cursor_col).a1();
        let position = if self.editing {
            format!("{a1} (Editing)")
        } else {
            a1
        };
        EngineStatus {
            summary,
            position,
            dirty,
            zoom_pct: self.zoom_pct,
        }
    }

    fn commands(&self) -> Vec<EngineCommand> {
        vec![
            EngineCommand { id: "sheet.autosum".into(), label: "AutoSum Above".into(), shortcut: None },
            EngineCommand { id: "sheet.bold".into(), label: "Toggle Bold".into(), shortcut: Some("Ctrl+B".into()) },
            EngineCommand { id: "sheet.italic".into(), label: "Toggle Italic".into(), shortcut: Some("Ctrl+I".into()) },
            EngineCommand { id: "sheet.add_sheet".into(), label: "Add Sheet".into(), shortcut: None },
            EngineCommand { id: "sheet.insert_chart".into(), label: "Insert Column Chart (A1:B5)".into(), shortcut: None },
            EngineCommand { id: "sheet.undo".into(), label: "Undo".into(), shortcut: Some("Ctrl+Z".into()) },
            EngineCommand { id: "sheet.redo".into(), label: "Redo".into(), shortcut: Some("Ctrl+Y".into()) },
            EngineCommand { id: "sheet.zoom_in".into(), label: "Zoom In".into(), shortcut: Some("Ctrl+=".into()) },
            EngineCommand { id: "sheet.zoom_out".into(), label: "Zoom Out".into(), shortcut: Some("Ctrl+-".into()) },
            EngineCommand { id: "sheet.zoom_reset".into(), label: "Reset Zoom".into(), shortcut: Some("Ctrl+0".into()) },
        ]
    }

    fn run_command(&mut self, id: &str) -> Result<Option<String>, String> {
        self.commit_edit();
        match id {
            "sheet.autosum" => {
                self.sync_selection();
                let r = self.run_gc("formulas.autoSum", json!({}))?;
                let f = r.get("formula").and_then(Json::as_str).unwrap_or("=SUM(...)");
                Ok(Some(format!("Inserted {f}")))
            }
            "sheet.bold" => {
                self.sync_selection();
                self.run_gc("home.bold", json!({}))?;
                Ok(Some("Toggled bold".into()))
            }
            "sheet.italic" => {
                self.sync_selection();
                self.run_gc("home.italic", json!({}))?;
                Ok(Some("Toggled italic".into()))
            }
            "sheet.add_sheet" => {
                self.run_gc("sheet.add", json!({}))?;
                Ok(Some("Added new sheet".into()))
            }
            "sheet.insert_chart" => {
                let at = CellRef::new(self.cursor_row, self.cursor_col.saturating_add(3)).a1();
                self.run_gc("insert.chart", json!({ "range": "A1:B5", "type": "column", "at": at }))?;
                Ok(Some("Inserted column chart".into()))
            }
            "sheet.undo" => { self.run_gc("edit.undo", json!({}))?; Ok(Some("Undid edit".into())) }
            "sheet.redo" => { self.run_gc("edit.redo", json!({}))?; Ok(Some("Redid edit".into())) }
            "sheet.zoom_in" => { self.zoom_pct = (self.zoom_pct + 10).min(300); Ok(Some(format!("Zoom {}%", self.zoom_pct))) }
            "sheet.zoom_out" => { self.zoom_pct = self.zoom_pct.saturating_sub(10).max(50); Ok(Some(format!("Zoom {}%", self.zoom_pct))) }
            "sheet.zoom_reset" => { self.zoom_pct = 100; Ok(Some("Zoom 100%".into())) }
            _ => Err(format!("Unknown sheet command: {id}")),
        }
    }

    fn save(&mut self) -> Result<Vec<u8>, String> {
        self.commit_edit();
        let target = self.writable_save_path();
        let d = self.session.doc().map_err(|e| e.to_string())?;
        let bytes = gridcraft_engine::io::save_file_bytes(&d.wb, &target).map_err(|e| e.to_string())?;
        if let Ok(dm) = self.session.doc_mut() {
            dm.saved = dm.wb.clone();
        }
        Ok(bytes)
    }

    fn export(&mut self, format: ExportFormat) -> Result<Vec<u8>, String> {
        self.commit_edit();
        match format {
            ExportFormat::Xlsx => {
                let d = self.session.doc().map_err(|e| e.to_string())?;
                gridcraft_engine::io::save_file_bytes(&d.wb, "export.xlsx").map_err(|e| e.to_string())
            }
            ExportFormat::Csv => {
                let d = self.session.doc().map_err(|e| e.to_string())?;
                gridcraft_engine::io::save_file_bytes(&d.wb, "export.csv").map_err(|e| e.to_string())
            }
            ExportFormat::PlainText => {
                let d = self.session.doc().map_err(|e| e.to_string())?;
                gridcraft_engine::io::save_file_bytes(&d.wb, "export.tsv").map_err(|e| e.to_string())
            }
            ExportFormat::Html => {
                let d = self.session.doc().map_err(|e| e.to_string())?;
                gridcraft_engine::io::to_html(&d.wb, d.wb.active_sheet())
                    .map(String::into_bytes)
                    .map_err(|e| e.to_string())
            }
            ExportFormat::Pdf => {
                let r = self.run_gc("file.exportPdf", json!({}))?;
                let b64 = r.get("base64").and_then(Json::as_str).ok_or("no PDF payload")?;
                gridcraft_engine::io::base64_decode(b64).ok_or_else(|| "invalid base64 PDF".to_string())
            }
            other => Err(format!("Export to {other:?} is not supported by Spreadsheet")),
        }
    }

    fn search(&mut self, query: &str) -> usize {
        if query.is_empty() {
            return 0;
        }
        self.sync_selection();
        let Ok(r) = self.run_gc("edit.find", json!({ "what": query, "within": "workbook" })) else {
            return 0;
        };
        if let Some(cell_str) = r.get("cell").and_then(Json::as_str) {
            if let Some(at) = CellRef::parse(cell_str) {
                self.cursor_row = at.row;
                self.cursor_col = at.col;
                self.ensure_cursor_visible();
            }
        }
        r.get("count").and_then(Json::as_u64).unwrap_or(0) as usize
    }
}

/// Factory for instantiating [`SheetEngine`] inside Quil's `EngineRegistry`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SheetEngineFactory;

impl EngineFactory for SheetEngineFactory {
    fn meta(&self) -> EngineMeta {
        SHEET_ENGINE_META
    }

    fn create(&self) -> Box<dyn DocumentEngine> {
        Box::new(SheetEngine::new())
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
    fn new_blank_formula_and_render_non_empty() {
        let factory = SheetEngineFactory;
        let mut engine = SheetEngine::new();
        assert_eq!(factory.meta().id, "quil-engine-sheet");
        engine.new_blank("Budget").expect("new_blank");

        engine.set_cell(0, 0, "10").expect("A1");
        engine.set_cell(1, 0, "25").expect("A2");
        engine.set_cell(2, 0, "=SUM(A1:A2)").expect("A3");
        assert_eq!(engine.cell_display(2, 0), "35");

        let mut buf = vec![0u32; 640 * 400];
        let mut surf = PixelSurface { pixels: &mut buf, width: 640, height: 400, stride: 640 };
        engine.render(&mut surf);

        let distinct: std::collections::HashSet<u32> = buf.iter().copied().collect();
        assert!(distinct.len() > 4, "expected grid, headers, and cell text, got {} colors", distinct.len());
    }

    #[test]
    fn navigation_inline_edit_and_zoom() {
        let mut engine = SheetEngine::new();
        engine.new_blank("Nav").expect("new_blank");

        assert!(engine.handle_key(key(EngineKeyCode::Right)));
        assert!(engine.handle_key(key(EngineKeyCode::Down)));
        assert_eq!(engine.cursor(), (1, 1));
        assert_eq!(engine.status().position, "B2");

        // Inline edit B2 = "42"
        assert!(engine.handle_key(key(EngineKeyCode::Char('4'))));
        assert!(engine.handle_key(key(EngineKeyCode::Char('2'))));
        assert!(engine.handle_key(key(EngineKeyCode::Enter)));
        assert_eq!(engine.cell_display(1, 1), "42");
        assert_eq!(engine.cursor(), (2, 1));

        assert!(engine.handle_key(ctrl_key(EngineKeyCode::Char('+'))));
        assert_eq!(engine.status().zoom_pct, 110);
        assert!(engine.handle_key(ctrl_key(EngineKeyCode::Char('0'))));
        assert_eq!(engine.status().zoom_pct, 100);
    }

    #[test]
    fn save_roundtrip_and_export() {
        let mut engine = SheetEngine::new();
        engine.new_blank("Sales").expect("new_blank");
        engine.set_cell(0, 0, "Item").expect("A1");
        engine.set_cell(0, 1, "Amount").expect("B1");
        engine.set_cell(1, 0, "Widgets").expect("A2");
        engine.set_cell(1, 1, "120").expect("B2");

        let xlsx = engine.save().expect("save xlsx");
        assert!(xlsx.starts_with(b"PK"), "XLSX must be a ZIP container");

        let mut reopened = SheetEngine::new();
        reopened.open("Sales.xlsx", &xlsx).expect("reopen xlsx");
        assert_eq!(reopened.cell_display(1, 0), "Widgets");
        assert_eq!(reopened.cell_display(1, 1), "120");

        let csv = engine.export(ExportFormat::Csv).expect("export csv");
        let csv_str = String::from_utf8_lossy(&csv);
        assert!(csv_str.contains("Widgets"));
        assert!(csv_str.contains("120"));

        let html = engine.export(ExportFormat::Html).expect("export html");
        assert!(!html.is_empty());

        let pdf = engine.export(ExportFormat::Pdf).expect("export pdf");
        assert!(pdf.starts_with(b"%PDF-"));
    }
}
