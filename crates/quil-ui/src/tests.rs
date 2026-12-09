// SPDX-License-Identifier: GPL-3.0-only
//! Quil's window driven like a person would: clicks, drags, keys, menus.

use crate::mem::MemHost;
use crate::*;
use alloc::vec;
use quil_core::keymap::{Named, K};

const W: usize = 1200;
const H: usize = 760;

fn app_with(files: &[(&str, &str)]) -> (App, MemHost, Vec<u32>) {
    let mut h = MemHost::with(files);
    let mut a = App::new();
    let mut px = vec![0u32; W * H];
    a.draw(&mut px, W, H);
    if !files.is_empty() { a.set_root(b"", &mut h); }
    a.draw(&mut px, W, H);
    (a, h, px)
}

fn click(a: &mut App, h: &mut MemHost, px: &mut [u32], x: i32, y: i32) {
    h.now += 1000;
    a.pointer(PtrIn::at(x, y, PtrKind::Down(0)), h);
    a.pointer(PtrIn::at(x, y, PtrKind::Up(0)), h);
    a.draw(px, W, H);
}

fn center(r: Rect) -> (i32, i32) { (r.x + r.w / 2, r.y + r.h / 2) }

fn text(a: &App) -> String { lossy(&a.tabs.list[a.tabs.active].ed.text()) }

fn typed(a: &mut App, h: &mut MemHost, s: &str) { for c in s.chars() { a.key(if c == '\n' { KeyIn::named(Named::Enter) } else { KeyIn::ch(c) }, h); } }

#[test]
fn starts_on_the_welcome_card_and_its_buttons_work() {
    let (mut a, mut h, mut px) = app_with(&[]);
    assert!(a.welcome());
    assert_eq!(a.lay.welcome.len(), 3);
    h.picked = Some(b"notes.txt".to_vec());
    h.files.insert(b"notes.txt".to_vec(), b"hello\n".to_vec());
    let (x, y) = center(a.lay.welcome[1].0);
    click(&mut a, &mut h, &mut px, x, y);
    assert_eq!(a.tabs.len(), 1, "the empty untitled tab is replaced");
    assert_eq!(text(&a), "hello\n");
    assert!(!a.welcome());
}

#[test]
fn typing_selecting_and_kde_clipboard_keys() {
    let (mut a, mut h, mut px) = app_with(&[]);
    typed(&mut a, &mut h, "one two\nthree");
    // Shift+Home selects to the line start, Ctrl+C copies, End, Ctrl+V pastes.
    a.key(KeyIn::named(Named::Home).with(false, true, false), &mut h);
    a.key(KeyIn::ctrl('c'), &mut h);
    assert_eq!(h.clipboard.as_deref(), Some("three"));
    a.key(KeyIn::named(Named::End), &mut h);
    a.key(KeyIn::ctrl('v'), &mut h);
    assert_eq!(text(&a), "one two\nthreethree");
    // Ctrl+Shift+Home selects to the top (it must not be swallowed by a command).
    a.key(KeyIn::named(Named::Home).with(true, true, false), &mut h);
    let s = a.tabs.list[0].ed.primary_sel();
    assert_eq!((s.start(), s.end()), (0, 18));
    // Ctrl+Z undoes, Ctrl+Shift+Z redoes (KDE), Ctrl+Y does not.
    a.key(KeyIn::named(Named::End).with(true, false, false), &mut h);
    a.key(KeyIn::ctrl('z'), &mut h);
    assert_eq!(text(&a), "one two\nthree");
    a.key(KeyIn::ctrl('Z').with(true, true, false), &mut h);
    assert_eq!(text(&a), "one two\nthreethree");
    // Ctrl+Shift+Left selects a word back.
    a.key(KeyIn::named(Named::Left).with(true, true, false), &mut h);
    a.key(KeyIn::named(Named::Delete), &mut h);
    assert_eq!(text(&a), "one two\n");
    a.draw(&mut px, W, H);
}

#[test]
fn mouse_selects_by_click_drag_double_and_triple_click() {
    let (mut a, mut h, mut px) = app_with(&[]);
    typed(&mut a, &mut h, "alpha beta gamma\nsecond line");
    a.draw(&mut px, W, H);
    let (t, cw, lh) = (a.lay.text, a.lay.cw as i32, a.lay.lh as i32);
    // Click before "beta", drag to after it.
    let y = t.y + lh / 2;
    h.now += 1000;
    a.pointer(PtrIn::at(t.x + 6 * cw, y, PtrKind::Down(0)), &mut h);
    let mut mv = PtrIn::at(t.x + 10 * cw, y, PtrKind::Move);
    mv.left_held = true;
    a.pointer(mv, &mut h);
    a.pointer(PtrIn::at(t.x + 10 * cw, y, PtrKind::Up(0)), &mut h);
    let ed = &a.tabs.list[0].ed;
    assert_eq!(lossy(&ed.selected(&ed.primary_sel())), "beta");
    // Double click selects a word; a third click the line.
    h.now += 1000;
    for _ in 0..2 { a.pointer(PtrIn::at(t.x + 13 * cw, y, PtrKind::Down(0)), &mut h); a.pointer(PtrIn::at(t.x + 13 * cw, y, PtrKind::Up(0)), &mut h); h.now += 50; }
    let ed = &a.tabs.list[0].ed;
    assert_eq!(lossy(&ed.selected(&ed.primary_sel())), "gamma");
    a.pointer(PtrIn::at(t.x + 13 * cw, y, PtrKind::Down(0)), &mut h);
    let ed = &a.tabs.list[0].ed;
    assert_eq!(lossy(&ed.selected(&ed.primary_sel())), "alpha beta gamma");
    // Shift+click extends from the cursor.
    h.now += 1000;
    a.pointer(PtrIn::at(t.x, y, PtrKind::Down(0)), &mut h);
    let mut sc = PtrIn::at(t.x + 6 * cw, y + lh, PtrKind::Down(0));
    sc.shift = true;
    h.now += 1000;
    a.pointer(sc, &mut h);
    let ed = &a.tabs.list[0].ed;
    assert_eq!(lossy(&ed.selected(&ed.primary_sel())), "alpha beta gamma\nsecond");
    // A click in the gutter selects that line.
    h.now += 1000;
    let gx = a.lay.gutter.x + 4;
    click(&mut a, &mut h, &mut px, gx, y + lh);
    let ed = &a.tabs.list[0].ed;
    assert_eq!(lossy(&ed.selected(&ed.primary_sel())), "second line");
}

#[test]
fn sidebar_tabs_and_close_buttons() {
    let (mut a, mut h, mut px) = app_with(&[("src/a.rs", "fn a() {}\n"), ("src/b.rs", "fn b() {}\n"), ("README.md", "# Hi\n")]);
    assert!(a.show_tree);
    // Open the src folder, then both files, by clicking their rows.
    let row = |a: &App, name: &[u8]| a.tree.rows.iter().position(|r| r.name == name).unwrap();
    let rect = |a: &App, i: usize| Rect::new(a.lay.tree.x, a.lay.tree.y + (i - a.lay.tree_first) as i32 * 28, a.lay.tree.w, 28);
    let (x, y) = center(rect(&a, row(&a, b"src")));
    click(&mut a, &mut h, &mut px, x, y);
    let (x, y) = center(rect(&a, row(&a, b"a.rs")));
    click(&mut a, &mut h, &mut px, x, y);
    let (x, y) = center(rect(&a, row(&a, b"b.rs")));
    click(&mut a, &mut h, &mut px, x, y);
    assert_eq!(a.tabs.len(), 2);
    assert_eq!(a.tabs.list[a.tabs.active].path, b"src/b.rs");
    // Clicking the first tab switches to it.
    let (x, y) = center(a.lay.tabs[0].tab);
    click(&mut a, &mut h, &mut px, x - 20, y);
    assert_eq!(a.tabs.active, 0);
    // Its close button closes it at once (no changes).
    let (x, y) = center(a.lay.tabs[0].close);
    a.pointer(PtrIn::at(x, y, PtrKind::Move), &mut h);
    assert_eq!(a.hover, Hit::TabClose(0));
    click(&mut a, &mut h, &mut px, x, y);
    assert_eq!(a.tabs.len(), 1);
    // With changes, closing asks; Discard closes, Cancel keeps.
    typed(&mut a, &mut h, "x");
    a.key(KeyIn::ctrl('w'), &mut h);
    a.draw(&mut px, W, H);
    assert!(a.dialog.is_some());
    let (x, y) = center(a.lay.dialog_btns[2]);
    click(&mut a, &mut h, &mut px, x, y);
    assert!(a.dialog.is_none() && a.tabs.list[0].ed.modified(), "cancel keeps the document");
    a.key(KeyIn::ctrl('w'), &mut h);
    a.draw(&mut px, W, H);
    let (x, y) = center(a.lay.dialog_btns[0]);
    click(&mut a, &mut h, &mut px, x, y);
    assert_eq!(h.files[&b"src/b.rs".to_vec()], b"xfn b() {}\n", "save writes, then closes");
    // The sidebar button hides the sidebar; the splitter drags.
    let sb = a.lay.tools.iter().find(|t| t.1 == Tool::Sidebar).unwrap().0;
    let (x, y) = center(a.lay.splitter);
    a.pointer(PtrIn::at(x, y, PtrKind::Down(0)), &mut h);
    let mut mv = PtrIn::at(320, y, PtrKind::Move);
    mv.left_held = true;
    a.pointer(mv, &mut h);
    a.pointer(PtrIn::at(320, y, PtrKind::Up(0)), &mut h);
    assert_eq!(a.sidebar_w, 320);
    let (x, y) = center(sb);
    click(&mut a, &mut h, &mut px, x, y);
    assert!(!a.show_tree);
}

#[test]
fn find_bar_counts_steps_and_replaces() {
    let (mut a, mut h, mut px) = app_with(&[]);
    typed(&mut a, &mut h, "cat dog cat bird cat");
    a.key(KeyIn::ctrl('f'), &mut h);
    assert_eq!(a.focus, Focus::Bar);
    typed(&mut a, &mut h, "cat");
    assert_eq!(a.bar.as_ref().unwrap().count, Some((1, 3)));
    a.key(KeyIn::named(Named::Enter), &mut h);
    assert_eq!(a.bar.as_ref().unwrap().count, Some((2, 3)));
    a.draw(&mut px, W, H);
    // The down arrow button finds the next one.
    let next = a.lay.bar_btns.iter().find(|b| b.1 == BarBtn::Next).unwrap().0;
    let (x, y) = center(next);
    click(&mut a, &mut h, &mut px, x, y);
    assert_eq!(a.bar.as_ref().unwrap().count, Some((3, 3)));
    // Ctrl+R: replace, Tab to the second field, Replace All.
    a.key(KeyIn::ctrl('r'), &mut h);
    a.key(KeyIn::named(Named::Tab), &mut h);
    typed(&mut a, &mut h, "fox");
    a.draw(&mut px, W, H);
    let all = a.lay.bar_btns.iter().find(|b| b.1 == BarBtn::ReplaceAll).unwrap().0;
    let (x, y) = center(all);
    click(&mut a, &mut h, &mut px, x, y);
    assert_eq!(text(&a), "fox dog fox bird fox");
    // Esc closes the bar and gives the keys back to the text.
    a.key(KeyIn::named(Named::Esc), &mut h);
    assert!(a.bar.is_none());
    assert_eq!(a.focus, Focus::Editor);
    // Ctrl+G goes to a line.
    a.key(KeyIn::named(Named::End).with(true, false, false), &mut h);
    typed(&mut a, &mut h, "\nb\nc");
    a.key(KeyIn::ctrl('g'), &mut h);
    typed(&mut a, &mut h, "2");
    a.key(KeyIn::named(Named::Enter), &mut h);
    assert_eq!(text(&a), "fox dog fox bird fox\nb\nc");
    assert_eq!(a.tabs.list[0].ed.cursor(), 21);
}

#[test]
fn menus_open_from_the_toolbar_and_the_right_button() {
    let (mut a, mut h, mut px) = app_with(&[]);
    typed(&mut a, &mut h, "hello world");
    a.draw(&mut px, W, H);
    // Right click on a word: the edit menu; its Select All row selects everything.
    let t = a.lay.text;
    a.pointer(PtrIn::at(t.x + 20, t.y + 5, PtrKind::Down(2)), &mut h);
    a.draw(&mut px, W, H);
    let m = a.menu.as_ref().expect("context menu");
    let i = m.rows.iter().position(|r| r.label == "Select All").unwrap();
    let mut y = m.at.y + 6;
    for r in &m.rows[..i] { y += if r.cmd.is_none() { 9 } else { 28 }; }
    let x = m.at.x + 30;
    a.pointer(PtrIn::at(x, y + 10, PtrKind::Move), &mut h);
    assert_eq!(a.hover, Hit::Menu(i));
    click(&mut a, &mut h, &mut px, x, y + 10);
    assert!(a.menu.is_none());
    assert_eq!(a.tabs.list[0].ed.primary_sel().end(), 11);
    // The ☰ button opens the main menu; Escape closes it.
    let mb = a.lay.tools.iter().find(|t| t.1 == Tool::Menu).unwrap().0;
    let (x, y) = center(mb);
    click(&mut a, &mut h, &mut px, x, y);
    assert!(a.menu.as_ref().is_some_and(|m| m.main && m.at.right() <= W as i32));
    a.key(KeyIn::named(Named::Esc), &mut h);
    assert!(a.menu.is_none());
    // The status bar's keys item picks Vim.
    let k = a.lay.status_items.iter().find(|s| s.1 == StatusItem::Keys).unwrap().0;
    let (x, y) = center(k);
    click(&mut a, &mut h, &mut px, x, y);
    a.key(KeyIn::named(Named::Down), &mut h);
    a.key(KeyIn::named(Named::Down), &mut h);
    a.key(KeyIn::named(Named::Down), &mut h);
    a.key(KeyIn::named(Named::Enter), &mut h);
    assert_eq!(a.keymap, Keymap::Vim);
}

#[test]
fn palette_quick_open_and_zoom() {
    let (mut a, mut h, mut px) = app_with(&[("notes/todo.txt", "buy milk\n"), ("main.rs", "fn main() {}\n")]);
    a.key(KeyIn { k: K::Char('i'), ctrl: true, shift: false, alt: true, sup: false }, &mut h);
    assert!(matches!(a.overlay, Overlay::Palette { .. }));
    typed(&mut a, &mut h, "zoom in");
    a.key(KeyIn::named(Named::Enter), &mut h);
    assert_eq!(a.zoom, ZOOM_DEFAULT + 1);
    a.key(KeyIn::ctrl('0'), &mut h);
    assert_eq!(a.zoom, ZOOM_DEFAULT);
    // The toolbar search field opens Go to File; clicking a result opens it.
    let (x, y) = center(a.lay.search);
    click(&mut a, &mut h, &mut px, x, y);
    typed(&mut a, &mut h, "todo");
    a.draw(&mut px, W, H);
    let (r, _) = a.lay.overlay_rows[0];
    let (x, y) = center(r);
    click(&mut a, &mut h, &mut px, x, y);
    assert_eq!(a.tabs.list[a.tabs.active].path, b"notes/todo.txt");
    // Ctrl+wheel zooms the text.
    let t = a.lay.text;
    let mut wh = PtrIn::at(t.x + 5, t.y + 5, PtrKind::Wheel(1));
    wh.ctrl = true;
    a.pointer(wh, &mut h);
    assert_eq!(a.zoom, ZOOM_DEFAULT + 1);
}

#[test]
fn wheel_scrolls_without_moving_the_cursor_and_keys_bring_it_back() {
    let (mut a, mut h, mut px) = app_with(&[]);
    let many: String = (0..300).map(|i| alloc::format!("line {i}\n")).collect();
    typed(&mut a, &mut h, &many);
    a.key(KeyIn::named(Named::Home).with(true, false, false), &mut h);
    a.draw(&mut px, W, H);
    let t = a.lay.text;
    a.pointer(PtrIn::at(t.x + 5, t.y + 5, PtrKind::Wheel(-5)), &mut h);
    a.draw(&mut px, W, H);
    assert_eq!(a.tabs.list[0].ed.cursor(), 0);
    assert!(a.tabs.list[0].top > 0, "the view scrolled");
    a.key(KeyIn::named(Named::Right), &mut h);
    a.draw(&mut px, W, H);
    assert_eq!(a.tabs.list[0].top, 0, "a key brings the view back to the cursor");
}

#[test]
fn quit_with_unsaved_work_asks() {
    let (mut a, mut h, _px) = app_with(&[]);
    typed(&mut a, &mut h, "draft");
    a.key(KeyIn::ctrl('q'), &mut h);
    assert!(a.dialog.as_ref().is_some_and(|d| d.quit));
    assert!(!h.quit);
    a.key(KeyIn::ctrl('d'), &mut h);
    assert!(h.quit, "Ctrl+D (Discard) quits");
}

#[test]
fn window_close_with_unsaved_work_asks_first() {
    let (mut a, mut h, mut px) = app_with(&[]);
    assert!(a.close_requested(), "nothing unsaved: the window may close");
    typed(&mut a, &mut h, "draft");
    assert!(!a.close_requested(), "unsaved: Close is declined and the question is up");
    assert!(a.dialog.as_ref().is_some_and(|d| d.quit));
    a.draw(&mut px, W, H);
    assert_eq!(a.lay.dialog_btns.len(), 3);
    a.key(KeyIn::named(Named::Esc), &mut h);
    assert!(a.dialog.is_none() && !h.quit, "Esc cancels and keeps the work");
    assert!(!a.close_requested());
    h.picked = Some(b"draft.txt".to_vec());
    a.key(KeyIn::ch('s'), &mut h);
    assert!(h.quit, "S saves through the Save As dialog, then closes");
    assert_eq!(h.files.get(b"draft.txt".as_slice()).map(|v| v.as_slice()), Some(b"draft".as_slice()));
}

#[test]
fn autosave_saves_named_documents_after_a_rest_and_keeps_versions() {
    let (mut a, mut h, _px) = app_with(&[("notes.txt", "one\n")]);
    h.versions = Some(Vec::new());
    a.open(b"notes.txt", &mut h);
    typed(&mut a, &mut h, "x");
    assert!(!a.autosave(&mut h), "just typed: not yet");
    h.now += AUTOSAVE_IDLE_MS - 1;
    assert!(!a.autosave(&mut h));
    h.now += 1;
    assert!(a.autosave(&mut h), "two seconds of rest");
    assert_eq!(h.files[&b"notes.txt".to_vec()], b"xone\n");
    assert!(!a.tabs.list[a.tabs.active].ed.modified(), "nothing left to save: closing will not ask");
    assert_eq!(h.versions.as_ref().unwrap()[..], [(b"notes.txt".to_vec(), b"one\n".to_vec(), true)]);
    // Typing without a pause still saves every 30 seconds.
    for _ in 0..40 { typed(&mut a, &mut h, "y"); h.now += 1000; a.autosave(&mut h); }
    assert!(h.versions.as_ref().unwrap().len() >= 2);
    // Ctrl+S is a version by hand.
    typed(&mut a, &mut h, "z");
    a.key(KeyIn::ctrl('s'), &mut h);
    assert_eq!(h.versions.as_ref().unwrap().last().unwrap().2, false);
    // An untitled document waits for Ctrl+S.
    a.key(KeyIn::ctrl('n'), &mut h);
    typed(&mut a, &mut h, "draft");
    h.now += 60_000;
    let before = h.versions.as_ref().unwrap().len();
    a.autosave(&mut h);
    assert!(a.tabs.list[a.tabs.active].ed.modified());
    assert_eq!(h.versions.as_ref().unwrap().len(), before);
}

#[test]
fn without_versions_saving_writes_as_before_and_nothing_autosaves() {
    let (mut a, mut h, _px) = app_with(&[("notes.txt", "one\n")]);
    a.open(b"notes.txt", &mut h);
    typed(&mut a, &mut h, "x");
    h.now += 60_000;
    assert!(!a.autosave(&mut h));
    assert!(a.tabs.list[a.tabs.active].ed.modified());
    a.key(KeyIn::ctrl('s'), &mut h);
    assert_eq!(h.files[&b"notes.txt".to_vec()], b"xone\n");
}

// ---- Pluggable Engine Integration Tests ----

use alloc::sync::Arc;
use quil_engine_api::{
    DocumentEngine, EngineCommand, EngineFactory, EngineKey, EngineKeyCode, EngineKind,
    EngineMeta, EnginePointer, EnginePointerKind, EngineStatus, PixelSurface, ProjectKind,
};
use std::sync::Mutex;

const MOCK_COLOR: u32 = 0x0012_3456;

#[derive(Default)]
struct MockLog {
    opened: Vec<(String, Vec<u8>)>,
    keys: Vec<EngineKey>,
    pointers: Vec<EnginePointer>,
    commands_run: Vec<String>,
    saved_count: usize,
    dirty: bool,
}

struct MockEngine {
    log: Arc<Mutex<MockLog>>,
    content: Vec<u8>,
}

const MOCK_META: EngineMeta = EngineMeta {
    id: "mock-doc",
    name: "Mock Writer",
    kind: EngineKind::Document,
    extensions: &["qdoc", "docx"],
    description: "Mock document engine for tests",
};

impl DocumentEngine for MockEngine {
    fn meta(&self) -> EngineMeta { MOCK_META }

    fn open(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.content = bytes.to_vec();
        self.log.lock().unwrap().opened.push((String::from(path), bytes.to_vec()));
        Ok(())
    }

    fn new_blank(&mut self, title: &str) -> Result<(), String> {
        self.content = alloc::format!("blank:{title}").into_bytes();
        Ok(())
    }

    fn render(&mut self, surface: &mut PixelSurface<'_>) {
        surface.clear(MOCK_COLOR);
        surface.fill_rect(10, 10, 20, 20, 0x00AB_CDEF);
    }

    fn handle_key(&mut self, key: EngineKey) -> bool {
        let mut g = self.log.lock().unwrap();
        g.keys.push(key);
        if let EngineKeyCode::Char(c) = key.code {
            self.content.push(c as u8);
            g.dirty = true;
        }
        true
    }

    fn handle_pointer(&mut self, ptr: EnginePointer) -> bool {
        self.log.lock().unwrap().pointers.push(ptr);
        true
    }

    fn status(&self) -> EngineStatus {
        let dirty = self.log.lock().unwrap().dirty;
        EngineStatus {
            summary: String::from("Mock Ready"),
            position: String::from("Page 1/1"),
            dirty,
            zoom_pct: 125,
        }
    }

    fn commands(&self) -> Vec<EngineCommand> {
        vec![EngineCommand {
            id: String::from("mock.insert_table"),
            label: String::from("Insert Mock Table"),
            shortcut: Some(String::from("Ctrl+T")),
        }]
    }

    fn run_command(&mut self, id: &str) -> Result<Option<String>, String> {
        self.log.lock().unwrap().commands_run.push(String::from(id));
        Ok(Some(alloc::format!("Ran {id}")))
    }

    fn save(&mut self) -> Result<Vec<u8>, String> {
        let mut g = self.log.lock().unwrap();
        g.saved_count += 1;
        g.dirty = false;
        Ok(self.content.clone())
    }
}

struct MockFactory {
    log: Arc<Mutex<MockLog>>,
}

impl EngineFactory for MockFactory {
    fn meta(&self) -> EngineMeta { MOCK_META }
    fn create(&self) -> Box<dyn DocumentEngine> {
        Box::new(MockEngine { log: self.log.clone(), content: Vec::new() })
    }
}

#[test]
fn engine_registration_routes_matching_extensions_to_engine_tab() {
    let (mut a, mut h, _px) = app_with(&[
        ("report.qdoc", "DOC-BYTES"),
        ("main.rs", "fn main() {}\n"),
    ]);
    let log = Arc::new(Mutex::new(MockLog::default()));
    a.register_engine(Box::new(MockFactory { log: log.clone() }));

    a.open_path("report.qdoc", &mut h);
    assert!(a.is_active_tab_engine());
    assert!(!a.welcome());
    let st = a.active_engine_status().expect("engine status");
    assert_eq!(st.summary, "Mock Ready");
    assert_eq!(st.position, "Page 1/1");
    assert_eq!(st.zoom_pct, 125);
    assert_eq!(log.lock().unwrap().opened, vec![(String::from("report.qdoc"), b"DOC-BYTES".to_vec())]);

    // Non-matching extension still opens as a normal quil-core text buffer.
    a.open(b"main.rs", &mut h);
    assert!(!a.is_active_tab_engine());
    assert_eq!(text(&a), "fn main() {}\n");
}

#[test]
fn engine_draw_renders_into_viewport_without_clobbering_chrome() {
    let (mut a, mut h, mut px) = app_with(&[("doc.qdoc", "hello")]);
    let log = Arc::new(Mutex::new(MockLog::default()));
    a.register_engine(Box::new(MockFactory { log }));
    a.set_project_kind(ProjectKind::Document);

    // Paint chrome before opening engine tab to capture toolbar/status pixels.
    let mut chrome_px = vec![0u32; W * H];
    a.draw(&mut chrome_px, W, H);
    let toolbar_sample_before = chrome_px[10 * W + 20];

    a.open_path("doc.qdoc", &mut h);
    a.draw(&mut px, W, H);

    let vp = a.lay.editor;
    assert!(vp.w > 100 && vp.h > 100);
    // Inside engine viewport: engine's clear color and inner fill rect appear.
    assert_eq!(px[(vp.y as usize + 2) * W + (vp.x as usize + 2)], MOCK_COLOR);
    assert_eq!(px[(vp.y as usize + 15) * W + (vp.x as usize + 15)], 0x00AB_CDEF);
    // Outside viewport: toolbar chrome is not clobbered by MOCK_COLOR.
    assert_ne!(px[10 * W + 20], MOCK_COLOR);
    assert_eq!(px[10 * W + 20], toolbar_sample_before);
    // Status bar row is not clobbered by MOCK_COLOR.
    let status_y = (a.lay.status.y + 4) as usize;
    assert_ne!(px[status_y * W + (vp.x as usize + 10)], MOCK_COLOR);
}

#[test]
fn engine_tab_forwards_keys_and_pointers_while_keeping_shell_shortcuts() {
    let (mut a, mut h, mut px) = app_with(&[("doc.qdoc", "init")]);
    let log = Arc::new(Mutex::new(MockLog::default()));
    a.register_engine(Box::new(MockFactory { log: log.clone() }));
    a.open_path("doc.qdoc", &mut h);
    a.draw(&mut px, W, H);

    // Regular keys forward to the engine.
    a.key(KeyIn::ch('A'), &mut h);
    a.key(KeyIn::named(Named::Enter), &mut h);
    {
        let g = log.lock().unwrap();
        assert_eq!(g.keys.len(), 2);
        assert_eq!(g.keys[0].code, EngineKeyCode::Char('A'));
        assert_eq!(g.keys[1].code, EngineKeyCode::Enter);
        assert!(g.dirty);
    }

    // Ctrl+S invokes engine.save() and writes the bytes to the host.
    a.key(KeyIn::ctrl('s'), &mut h);
    assert_eq!(log.lock().unwrap().saved_count, 1);
    assert_eq!(h.files[&b"doc.qdoc".to_vec()], b"initA");
    assert!(!a.active_engine_status().unwrap().dirty);

    // F9 toggles the sidebar (first press focuses tree when open, second hides it).
    assert!(a.show_tree);
    a.key(KeyIn::named(Named::F(9)), &mut h);
    assert_eq!(a.focus, Focus::Tree);
    a.key(KeyIn::named(Named::F(9)), &mut h);
    assert!(!a.show_tree);
    assert_eq!(a.focus, Focus::Editor);

    // Ctrl+Shift+P opens the command palette even on an engine tab.
    a.key(KeyIn::ch('p').with(true, true, false), &mut h);
    assert!(matches!(a.overlay, Overlay::Palette { .. }));
    // Active engine's command is exposed and runnable from the palette.
    typed(&mut a, &mut h, "Insert Mock Table");
    a.key(KeyIn::named(Named::Enter), &mut h);
    assert!(matches!(a.overlay, Overlay::None));
    assert_eq!(log.lock().unwrap().commands_run, vec![String::from("mock.insert_table")]);
    assert_eq!(a.status, "Ran mock.insert_table");

    // Pointer inside editor viewport forwards with viewport-local coordinates.
    a.draw(&mut px, W, H);
    let vp = a.lay.editor;
    a.pointer(PtrIn::at(vp.x + 25, vp.y + 40, PtrKind::Down(0)), &mut h);
    a.pointer(PtrIn::at(vp.x + 30, vp.y + 45, PtrKind::Move), &mut h);
    a.pointer(PtrIn::at(vp.x + 30, vp.y + 45, PtrKind::Up(0)), &mut h);
    a.pointer(PtrIn::at(vp.x + 30, vp.y + 45, PtrKind::Wheel(-2)), &mut h);
    let ptrs = log.lock().unwrap().pointers.clone();
    assert_eq!(ptrs.len(), 4);
    assert_eq!((ptrs[0].x, ptrs[0].y, ptrs[0].kind), (25, 40, EnginePointerKind::Down(0)));
    assert_eq!((ptrs[1].x, ptrs[1].y, ptrs[1].kind), (30, 45, EnginePointerKind::Move));
    assert_eq!((ptrs[2].x, ptrs[2].y, ptrs[2].kind), (30, 45, EnginePointerKind::Up(0)));
    assert_eq!((ptrs[3].x, ptrs[3].y, ptrs[3].kind), (30, 45, EnginePointerKind::Wheel(-2)));
}

#[test]
fn mixed_workspace_switches_cleanly_and_loads_quil_toml() {
    let manifest = "[project]\nname = \"Acme Magazine\"\nkind = \"publication\"\nentry = \"book.md\"\n";
    let (mut a, mut h, mut px) = app_with(&[
        ("quil.toml", manifest),
        ("notes.txt", "plain text\n"),
        ("chapter.qdoc", "rich doc"),
    ]);
    let proj = a.project.as_ref().expect("quil.toml loaded on set_root");
    assert_eq!(proj.name, "Acme Magazine");
    assert_eq!(proj.kind, ProjectKind::Publication);

    let log = Arc::new(Mutex::new(MockLog::default()));
    a.register_engine(Box::new(MockFactory { log }));

    // Open text tab, then engine tab, then create a blank engine tab.
    a.open(b"notes.txt", &mut h);
    assert!(!a.is_active_tab_engine());
    a.open_path("chapter.qdoc", &mut h);
    assert!(a.is_active_tab_engine());
    assert!(a.new_engine_tab(EngineKind::Document, "Draft Doc"));
    assert!(a.is_active_tab_engine());
    assert_eq!(a.tabs.len(), 3);
    a.draw(&mut px, W, H);

    // Switch back to text tab via tab bar click.
    let (tx, ty) = center(a.lay.tabs[0].tab);
    click(&mut a, &mut h, &mut px, tx - 10, ty);
    assert_eq!(a.tabs.active, 0);
    assert!(!a.is_active_tab_engine());
    assert_eq!(text(&a), "plain text\n");

    // Switch to engine tab via Ctrl+Tab.
    a.key(KeyIn::named(Named::Tab).with(true, false, false), &mut h);
    assert_eq!(a.tabs.active, 1);
    assert!(a.is_active_tab_engine());
    a.draw(&mut px, W, H);

    // Palette exposes ProjectKind switching and new engine doc creation.
    a.key(KeyIn::ch('p').with(true, true, false), &mut h);
    typed(&mut a, &mut h, "Switch Project: Spreadsheet");
    a.key(KeyIn::named(Named::Enter), &mut h);
    assert_eq!(a.project.as_ref().unwrap().kind, ProjectKind::Spreadsheet);
}
