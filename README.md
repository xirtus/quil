# Quil

**Quil** is a fast, native, cross-platform text, code, and document workstation written in Rust. Its core editor (`quil-core`) and Noir UI (`quil-ui`) are `#![no_std] + alloc`, running identically on **macOS**, **Linux**, **Windows**, and **SexOS**.

## Quil Lite vs. Quil Deluxe

Quil ships in two editions controlled by Cargo feature flags:

| Edition | Cargo Features | Included Capabilities |
| :--- | :--- | :--- |
| **Quil Lite** (default) | `pub` | Piece-table text & code editor (opens multi-hundred-MB files lazily), syntax highlighting, multi-cursor editing, project search & quick-open, Markdown / Book / EPUB publication preview (`quil-engine-pub`) |
| **Quil Deluxe** | `deluxe` (`pub`, `pdf`, `doc`, `sheet`, `deck`) | Everything in Quil Lite plus **PDF** viewer/annotator (`quil-engine-pdf`), **Documents** (`.docx` / `.odt` via `quil-engine-doc`), **Spreadsheets** (`.csv` / `.xlsx` via `quil-engine-sheet`), and **Presentations** (`.pptx` / slide decks via `quil-engine-deck`) |

You can also mix and match individual engines (for example, `--no-default-features --features "pub,pdf"`).

## Project Types (`quil.toml`)

Quil workspaces support a lightweight `quil.toml` manifest and can be scaffolded directly from the CLI with `--new <kind>`:

| Kind | CLI Flag | Default Entry | Description |
| :--- | :--- | :--- | :--- |
| Code | `--new code` | `README.md` | Software & source-code workspace |
| Notes | `--new notes` | `notes.md` | Markdown notes & knowledge base |
| Document | `--new doc` | `document.md` / `.docx` | Rich word-processing document |
| Spreadsheet | `--new sheet` | `sheet.csv` / `.xlsx` | Grid & formula spreadsheet |
| Presentation | `--new deck` | `deck.md` / `.pptx` | Slide deck presentation |
| Book / Magazine | `--new book` | `book.md` / `.epub` | Publication & typeset book layout |
| PDF | `--new pdf` | `document.pdf` | PDF review & inspection |

Example:

```sh
# Scaffold a new book project and open it
quil --new book ./my-book

# Inspect which engines are compiled into your binary
quil --list-engines
```

## Keyboard Shortcuts

Quil defaults to **KDE / Kate** keybindings and also includes built-in **VS Code** (`--vscode`), **Vim** (`--vim`), and **Emacs** (`--emacs`) keymaps. On macOS, **Cmd (`⌘`)** works interchangeably with **Ctrl** for standard shortcuts. You can switch keymaps at any time from the status bar or Command Palette.

| Action | KDE / Kate (Default) | VS Code |
| :--- | :--- | :--- |
| New Tab | `Ctrl+N` / `Cmd+N` | `Ctrl+N` / `Cmd+N` |
| Open File / Folder | `Ctrl+O` / `Ctrl+Shift+O` | `Ctrl+O` / `Ctrl+Shift+O` |
| Save / Save As | `Ctrl+S` / `Ctrl+Shift+S` | `Ctrl+S` / `Ctrl+Shift+S` |
| Close Tab / Quit | `Ctrl+W` / `Ctrl+Q` | `Ctrl+W` / `Ctrl+Q` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Shift+Z` | `Ctrl+Z` / `Ctrl+Y` |
| Find / Replace | `Ctrl+F` / `Ctrl+R` | `Ctrl+F` / `Ctrl+H` |
| Go to Line | `Ctrl+G` | `Ctrl+L` |
| Go to File (Quick Open) | `Ctrl+P` / `Ctrl+Alt+O` | `Ctrl+P` |
| Command Palette | `Ctrl+Shift+P` / `Ctrl+Alt+I` | `Ctrl+Shift+P` |
| Find in Folder | `Ctrl+Shift+F` | `Ctrl+Shift+F` |
| Toggle Sidebar | `F9` / `Ctrl+B` | `Ctrl+B` |
| Toggle Comment | `Ctrl+D` / `Ctrl+/` | `Ctrl+/` |
| Zoom In / Out / Reset | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |

## Building

### macOS

```sh
# Quil Lite
cargo build -p quil-desktop --release

# Quil Deluxe (all document engines)
cargo build -p quil-desktop --features deluxe --release

# Run
./target/release/quil [file_or_folder...]
```

### Linux

Install X11/Wayland and GTK3 development headers (for `winit`, `softbuffer`, and `rfd` native file dialogs):

```sh
# Debian / Ubuntu
sudo apt-get install -y pkg-config libx11-dev libxcb1-dev libxcb-render0-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libwayland-dev libgtk-3-dev

# Build Quil Lite or Quil Deluxe
cargo build -p quil-desktop --release
cargo build -p quil-desktop --features deluxe --release
```

### Windows

```powershell
# Quil Lite
cargo build -p quil-desktop --release

# Quil Deluxe
cargo build -p quil-desktop --features deluxe --release

# Run
.\target\release\quil.exe
```

### SexOS

Quil's core (`quil-core`), engine API (`quil-engine-api`), and UI (`quil-ui`) are `#![no_std] + alloc` and link directly into the native SexOS application (`apps/quil` in the SexOS repository) over `sex_app` and `sex_pdx`.

## License

GPL-3.0-only.
