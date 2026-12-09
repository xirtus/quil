// SPDX-License-Identifier: GPL-3.0-only
//! Quil Desktop: cross-platform native GUI for macOS, Linux, and Windows.
//!
//! Drives `quil_ui::App` over `winit 0.30` and `softbuffer 0.4`, with optional
//! pluggable document engines (`pub`, `pdf`, `doc`, `sheet`, `deck`, or `deluxe`).

mod host;

use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;

use quil_core::editor::Editor;
use quil_core::keymap::{Keymap, Named, K};
use quil_core::workspace::Tab;
use quil_engine_api::{EngineMeta, ProjectKind, ProjectManifest};
use quil_ui::{App, KeyIn, PtrIn, PtrKind};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

use host::{path_to_bytes, DesktopHost};

#[cfg(feature = "deluxe")]
const APP_TITLE: &str = "Quil Deluxe";
#[cfg(not(feature = "deluxe"))]
const APP_TITLE: &str = "Quil";

#[cfg(feature = "deluxe")]
const EDITION: &str = "Quil Deluxe";
#[cfg(not(feature = "deluxe"))]
const EDITION: &str = "Quil Lite";

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Parsed command-line options.
struct CliOptions {
    keymap: Option<Keymap>,
    new_kind: Option<ProjectKind>,
    list_engines: bool,
    show_version: bool,
    show_help: bool,
    paths: Vec<PathBuf>,
}

fn parse_cli() -> Result<CliOptions, String> {
    let mut opts = CliOptions {
        keymap: None,
        new_kind: None,
        list_engines: false,
        show_version: false,
        show_help: false,
        paths: Vec::new(),
    };

    let mut args = std::env::args().skip(1);
    let mut raw_paths = false;
    while let Some(arg) = args.next() {
        if raw_paths {
            opts.paths.push(PathBuf::from(arg));
            continue;
        }
        match arg.as_str() {
            "--" => raw_paths = true,
            "-h" | "--help" => opts.show_help = true,
            "-V" | "--version" => opts.show_version = true,
            "--list-engines" => opts.list_engines = true,
            "--vim" => opts.keymap = Some(Keymap::Vim),
            "--vscode" => opts.keymap = Some(Keymap::VsCode),
            "--emacs" => opts.keymap = Some(Keymap::Emacs),
            "--kde" => opts.keymap = Some(Keymap::Kde),
            "--new" => {
                let kind_str = args
                    .next()
                    .ok_or_else(|| "Missing argument for --new <code|notes|doc|sheet|deck|book>".to_string())?;
                opts.new_kind = Some(parse_project_kind(&kind_str)?);
            }
            s if s.starts_with("--new=") => {
                let kind_str = &s["--new=".len()..];
                opts.new_kind = Some(parse_project_kind(kind_str)?);
            }
            s if s.starts_with('-') => {
                return Err(format!("Unknown option: {s}\nRun `quil --help` for usage."));
            }
            _ => opts.paths.push(PathBuf::from(arg)),
        }
    }
    Ok(opts)
}

fn parse_project_kind(s: &str) -> Result<ProjectKind, String> {
    ProjectKind::from_str(s).ok_or_else(|| {
        format!(
            "Unknown project kind `{s}`. Expected one of: code, notes, doc, sheet, deck, book, pdf, mixed."
        )
    })
}

fn print_help() {
    println!(
        "\
{APP_TITLE} {VERSION} ({EDITION})
Fast, lightweight text, code, and document workstation.

USAGE:
    quil [OPTIONS] [FILE_OR_FOLDER...]

OPTIONS:
    --kde                              Use KDE / Kate keybindings (default)
    --vscode                           Use VS Code keybindings
    --vim                              Use Vim modal keybindings
    --emacs                            Use Emacs keybindings
    --new <code|notes|doc|sheet|deck|book>
                                       Scaffold or open a new project/document of the given kind
    --list-engines                     List compiled document engines and exit
    -V, --version                      Print version information and exit
    -h, --help                         Print this help message and exit"
    );
}

fn available_engines() -> Vec<EngineMeta> {
    #[allow(unused_imports)]
    use quil_engine_api::EngineFactory;
    #[allow(unused_mut)]
    let mut out = Vec::new();
    #[cfg(feature = "pub")]
    out.push(quil_engine_pub::PubEngineFactory.meta());
    #[cfg(feature = "pdf")]
    out.push(quil_engine_pdf::PdfEngineFactory.meta());
    #[cfg(feature = "doc")]
    out.push(quil_engine_doc::DocEngineFactory.meta());
    #[cfg(feature = "sheet")]
    out.push(quil_engine_sheet::SheetEngineFactory.meta());
    #[cfg(feature = "deck")]
    out.push(quil_engine_deck::DeckEngineFactory.meta());
    out
}

fn register_engines(#[allow(unused_variables)] app: &mut App) {
    #[cfg(feature = "pub")]
    app.register_engine(Box::new(quil_engine_pub::PubEngineFactory));
    #[cfg(feature = "pdf")]
    app.register_engine(Box::new(quil_engine_pdf::PdfEngineFactory));
    #[cfg(feature = "doc")]
    app.register_engine(Box::new(quil_engine_doc::DocEngineFactory));
    #[cfg(feature = "sheet")]
    app.register_engine(Box::new(quil_engine_sheet::SheetEngineFactory));
    #[cfg(feature = "deck")]
    app.register_engine(Box::new(quil_engine_deck::DeckEngineFactory));
}

fn print_engines() {
    println!("{APP_TITLE} {VERSION} ({EDITION})");
    println!("Built-in core: text / code editor (piece-table, syntax highlighting, multi-cursor)");
    let engines = available_engines();
    if engines.is_empty() {
        println!("Pluggable engines: none");
        return;
    }
    println!("Pluggable engines ({}):", engines.len());
    for meta in engines {
        let exts = meta
            .extensions
            .iter()
            .map(|e| format!(".{e}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "  - {:<14} [{}] ({}) — {}",
            meta.id, meta.name, exts, meta.description
        );
    }
}

fn starter_template(kind: ProjectKind, title: &str) -> (&'static str, String) {
    match kind {
        ProjectKind::Code => (
            "README.md",
            format!("# {title}\n\nCode project created with Quil.\n"),
        ),
        ProjectKind::Notes => (
            "notes.md",
            format!("# {title}\n\n## Notes\n\n- \n"),
        ),
        ProjectKind::Document => (
            "document.md",
            format!("# {title}\n\nStart writing your document here.\n"),
        ),
        ProjectKind::Spreadsheet => (
            "sheet.csv",
            String::from("Item,Quantity,Unit Price,Total\nSample,1,10.00,=B2*C2\n"),
        ),
        ProjectKind::Presentation => (
            "deck.md",
            format!("# {title}\n\nSubtitle or presenter name\n\n---\n\n## Agenda\n\n- Point 1\n- Point 2\n- Point 3\n"),
        ),
        ProjectKind::Publication => (
            "book.md",
            format!("# {title}\n\n## Chapter 1\n\nIt was a bright, clear morning.\n"),
        ),
        ProjectKind::Pdf => (
            "README.md",
            format!("# {title}\n\nDrop a `.pdf` file into Quil to inspect and annotate it.\n"),
        ),
        ProjectKind::Mixed => (
            "README.md",
            format!("# {title}\n\nMixed Quil workspace.\n"),
        ),
    }
}

fn scaffold_or_open_new(
    app: &mut App,
    host: &mut DesktopHost,
    kind: ProjectKind,
    target: Option<&Path>,
) {
    if let Some(dir) = target {
        let project_name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Untitled Project");
        let (entry_name, starter) = starter_template(kind, project_name);
        if fs::create_dir_all(dir).is_ok() {
            let manifest_path = dir.join("quil.toml");
            if !manifest_path.exists() {
                let mut manifest = ProjectManifest::new(project_name, kind);
                manifest.entry = entry_name.to_string();
                let _ = fs::write(&manifest_path, manifest.to_toml());
            }
            let entry_path = dir.join(entry_name);
            if !entry_path.exists() {
                let _ = fs::write(&entry_path, starter.as_bytes());
            }
            app.set_root(&path_to_bytes(dir), host);
            app.open(&path_to_bytes(&entry_path), host);
            app.status = format!("Created {} project: {}", kind.label(), project_name);
            return;
        }
    }

    let (entry_name, starter) = starter_template(kind, &format!("Untitled {}", kind.label()));
    if app.welcome() && !app.tabs.is_empty() {
        app.tabs.close(0);
    }
    let ed = Editor::from_bytes(starter.as_bytes());
    app.tabs.add(Tab::new(entry_name.as_bytes(), ed));
    app.status = format!("New {} document", kind.label());
}

/// Convert a `winit` keyboard event + current modifiers into zero, one, or more `KeyIn`s.
fn map_key_event(event: &KeyEvent, mods: ModifiersState) -> Vec<KeyIn> {
    if event.state != ElementState::Pressed {
        return Vec::new();
    }

    let ctrl = mods.control_key();
    let shift = mods.shift_key();
    let alt = mods.alt_key();
    let sup = mods.super_key();

    let named = match &event.logical_key {
        Key::Named(NamedKey::Enter) => Some(Named::Enter),
        Key::Named(NamedKey::Escape) => Some(Named::Esc),
        Key::Named(NamedKey::Backspace) => Some(Named::Backspace),
        Key::Named(NamedKey::Delete) => Some(Named::Delete),
        Key::Named(NamedKey::Insert) => Some(Named::Insert),
        Key::Named(NamedKey::Tab) => Some(Named::Tab),
        Key::Named(NamedKey::ArrowLeft) => Some(Named::Left),
        Key::Named(NamedKey::ArrowRight) => Some(Named::Right),
        Key::Named(NamedKey::ArrowUp) => Some(Named::Up),
        Key::Named(NamedKey::ArrowDown) => Some(Named::Down),
        Key::Named(NamedKey::Home) => Some(Named::Home),
        Key::Named(NamedKey::End) => Some(Named::End),
        Key::Named(NamedKey::PageUp) => Some(Named::PageUp),
        Key::Named(NamedKey::PageDown) => Some(Named::PageDown),
        Key::Named(NamedKey::F1) => Some(Named::F(1)),
        Key::Named(NamedKey::F2) => Some(Named::F(2)),
        Key::Named(NamedKey::F3) => Some(Named::F(3)),
        Key::Named(NamedKey::F4) => Some(Named::F(4)),
        Key::Named(NamedKey::F5) => Some(Named::F(5)),
        Key::Named(NamedKey::F6) => Some(Named::F(6)),
        Key::Named(NamedKey::F7) => Some(Named::F(7)),
        Key::Named(NamedKey::F8) => Some(Named::F(8)),
        Key::Named(NamedKey::F9) => Some(Named::F(9)),
        Key::Named(NamedKey::F10) => Some(Named::F(10)),
        Key::Named(NamedKey::F11) => Some(Named::F(11)),
        Key::Named(NamedKey::F12) => Some(Named::F(12)),
        _ => None,
    };

    if let Some(n) = named {
        return vec![KeyIn {
            k: K::Named(n),
            ctrl,
            shift,
            alt,
            sup,
        }];
    }

    if matches!(event.logical_key, Key::Named(NamedKey::Space)) {
        return vec![KeyIn {
            k: K::Char(' '),
            ctrl,
            shift,
            alt,
            sup,
        }];
    }

    // Command/shortcut chords (Ctrl, Alt, or macOS Cmd/Super).
    if ctrl || alt || sup {
        if let Key::Character(s) = &event.logical_key {
            if let Some(c) = s.chars().next() {
                let norm = if c.is_ascii_alphabetic() {
                    c.to_ascii_lowercase()
                } else {
                    c
                };
                return vec![KeyIn {
                    k: K::Char(norm),
                    ctrl,
                    shift,
                    alt,
                    sup,
                }];
            }
        }
        return Vec::new();
    }

    // Plain text input: prefer `event.text` so Shift, dead keys, and IME compose cleanly.
    if let Some(text) = &event.text {
        let mut keys = Vec::new();
        for c in text.chars() {
            if !c.is_control() {
                keys.push(KeyIn {
                    k: K::Char(c),
                    ctrl: false,
                    shift,
                    alt: false,
                    sup: false,
                });
            }
        }
        if !keys.is_empty() {
            return keys;
        }
    }

    if let Key::Character(s) = &event.logical_key {
        return s
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| KeyIn {
                k: K::Char(c),
                ctrl: false,
                shift,
                alt: false,
                sup: false,
            })
            .collect();
    }

    Vec::new()
}

struct DesktopApp {
    app: App,
    host: DesktopHost,
    window: Option<Arc<Window>>,
    _context: Option<softbuffer::Context<Arc<Window>>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    mods: ModifiersState,
    cursor: (i32, i32),
    left_held: bool,
    scroll_accum: f64,
    last_title: String,
    dirty: bool,
}

impl DesktopApp {
    fn new(app: App, host: DesktopHost) -> Self {
        Self {
            app,
            host,
            window: None,
            _context: None,
            surface: None,
            mods: ModifiersState::empty(),
            cursor: (0, 0),
            left_held: false,
            scroll_accum: 0.0,
            last_title: String::from(APP_TITLE),
            dirty: true,
        }
    }

    fn make_ptr(&self, kind: PtrKind) -> PtrIn {
        PtrIn {
            x: self.cursor.0,
            y: self.cursor.1,
            kind,
            left_held: self.left_held,
            shift: self.mods.shift_key(),
            ctrl: self.mods.control_key() || self.mods.super_key(),
            alt: self.mods.alt_key(),
        }
    }

    fn request_redraw(&mut self) {
        self.dirty = true;
        if let Some(win) = &self.window {
            win.request_redraw();
        }
    }

    fn sync_title(&mut self) {
        let Some(win) = &self.window else { return };
        let want = if self.app.welcome() {
            String::from(APP_TITLE)
        } else {
            let t = &self.app.tabs.list[self.app.tabs.active];
            let name = String::from_utf8_lossy(t.name());
            if t.ed.modified() {
                format!("{name} • — {APP_TITLE}")
            } else {
                format!("{name} — {APP_TITLE}")
            }
        };
        if self.last_title != want {
            win.set_title(&want);
            self.last_title = want;
        }
    }

    fn render(&mut self) {
        let (Some(win), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let size = win.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return;
        };
        self.app.draw(&mut buffer, w.get() as usize, h.get() as usize);
        let _ = buffer.present();
        self.dirty = false;
        self.sync_title();
    }
}

impl ApplicationHandler for DesktopApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(APP_TITLE)
            .with_inner_size(LogicalSize::new(1280.0, 820.0));
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("Failed to create Quil window"),
        );
        let context = softbuffer::Context::new(window.clone())
            .expect("Failed to create softbuffer context");
        let surface = softbuffer::Surface::new(&context, window.clone())
            .expect("Failed to create softbuffer surface");

        let size = window.inner_size();
        self.app.layout(size.width as usize, size.height as usize);
        self.window = Some(window);
        self._context = Some(context);
        self.surface = Some(surface);
        self.request_redraw();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                if self.app.close_requested() {
                    event_loop.exit();
                } else {
                    self.request_redraw();
                }
            }
            WindowEvent::Resized(size) => {
                self.app.layout(size.width as usize, size.height as usize);
                self.request_redraw();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.mods = modifiers.state();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let keys = map_key_event(&event, self.mods);
                if !keys.is_empty() {
                    for k in keys {
                        self.app.key(k, &mut self.host);
                    }
                    if self.host.should_quit {
                        event_loop.exit();
                        return;
                    }
                    self.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x.round() as i32, position.y.round() as i32);
                let ptr = self.make_ptr(PtrKind::Move);
                if self.app.pointer(ptr, &mut self.host) {
                    self.request_redraw();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                let ptr = self.make_ptr(PtrKind::Leave);
                if self.app.pointer(ptr, &mut self.host) {
                    self.request_redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let btn = match button {
                    MouseButton::Left => 0,
                    MouseButton::Middle => 1,
                    MouseButton::Right => 2,
                    _ => return,
                };
                if btn == 0 {
                    self.left_held = state == ElementState::Pressed;
                }
                let kind = match state {
                    ElementState::Pressed => PtrKind::Down(btn),
                    ElementState::Released => PtrKind::Up(btn),
                };
                let ptr = self.make_ptr(kind);
                if self.app.pointer(ptr, &mut self.host) {
                    self.request_redraw();
                }
                if self.host.should_quit {
                    event_loop.exit();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y.round() as i32,
                    MouseScrollDelta::PixelDelta(pos) => {
                        self.scroll_accum += pos.y / 24.0;
                        let whole = self.scroll_accum.trunc() as i32;
                        self.scroll_accum -= whole as f64;
                        whole
                    }
                };
                if steps != 0 {
                    let ptr = self.make_ptr(PtrKind::Wheel(steps));
                    if self.app.pointer(ptr, &mut self.host) {
                        self.request_redraw();
                    }
                }
            }
            WindowEvent::DroppedFile(path) => {
                let bytes = path_to_bytes(&path);
                self.app.dropped_file(&bytes, &mut self.host);
                self.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                self.render();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.host.should_quit {
            event_loop.exit();
            return;
        }
        let idle_work = self.app.idle();
        let saved = self.app.autosave(&mut self.host);
        if idle_work || saved || self.dirty {
            self.request_redraw();
        }
        if idle_work {
            event_loop.set_control_flow(ControlFlow::Poll);
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn main() {
    let opts = match parse_cli() {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("error: {msg}");
            process::exit(2);
        }
    };

    if opts.show_help {
        print_help();
        return;
    }
    if opts.show_version {
        println!("quil {VERSION} ({EDITION})");
        return;
    }
    if opts.list_engines {
        print_engines();
        return;
    }

    let mut host = DesktopHost::new();
    let mut app = App::new();
    register_engines(&mut app);

    if let Some(km) = opts.keymap {
        app.keymap = km;
    }

    if let Some(kind) = opts.new_kind {
        let target = opts.paths.first().map(|p| p.as_path());
        scaffold_or_open_new(&mut app, &mut host, kind, target);
    } else {
        for path in &opts.paths {
            let bytes = path_to_bytes(path);
            app.dropped_file(&bytes, &mut host);
        }
    }

    app.tab();

    let event_loop = EventLoop::new().expect("Failed to create event loop");
    let mut desktop = DesktopApp::new(app, host);
    if let Err(err) = event_loop.run_app(&mut desktop) {
        eprintln!("Quil event loop error: {err}");
        process::exit(1);
    }
}
