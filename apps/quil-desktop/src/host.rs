// SPDX-License-Identifier: GPL-3.0-only
//! Cross-platform `quil_ui::Host` implementation for macOS, Linux, and Windows.
//!
//! Uses `std::fs` (with lazy `Seek`/`Read` streaming for large files), `rfd` for
//! native file/folder pickers, `arboard` for the system clipboard, and
//! `std::time::Instant` for monotonic millisecond ticks.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use quil_core::buffer::Source;
use quil_core::project::Entry;
use quil_ui::{Host, Pick, Stat};

const ERR_IO: u8 = 5;
const ERR_NOT_FOUND: u8 = 2;
const ERR_PERMISSION: u8 = 13;
const ERR_EXISTS: u8 = 17;
const ERR_IS_DIR: u8 = 21;
const ERR_INVALID: u8 = 22;
const ERR_NO_SPACE: u8 = 28;

/// Convert Quil's UTF-8 byte path into a native `PathBuf`.
/// Empty paths map to the current working directory `"."`.
pub fn bytes_to_path(bytes: &[u8]) -> PathBuf {
    if bytes.is_empty() {
        return PathBuf::from(".");
    }
    let s = String::from_utf8_lossy(bytes);
    #[cfg(windows)]
    {
        // Strip leading slash if someone passed a Unix-style "/C:/..." path.
        let trimmed = s.as_ref();
        if trimmed.len() >= 3
            && trimmed.starts_with('/')
            && trimmed.as_bytes()[1].is_ascii_alphabetic()
            && trimmed.as_bytes()[2] == b':'
        {
            return PathBuf::from(&trimmed[1..]);
        }
    }
    PathBuf::from(s.as_ref())
}

/// Convert a native `Path` into Quil's UTF-8 byte representation.
pub fn path_to_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().into_owned().into_bytes()
}

fn map_io_err(err: &io::Error) -> u8 {
    match err.kind() {
        ErrorKind::NotFound => ERR_NOT_FOUND,
        ErrorKind::PermissionDenied => ERR_PERMISSION,
        ErrorKind::AlreadyExists => ERR_EXISTS,
        ErrorKind::InvalidInput | ErrorKind::InvalidData => ERR_INVALID,
        ErrorKind::StorageFull => ERR_NO_SPACE,
        ErrorKind::IsADirectory => ERR_IS_DIR,
        _ => {
            // Check raw OS error for ENOSPC across platforms.
            if matches!(err.raw_os_error(), Some(28) | Some(112)) {
                ERR_NO_SPACE
            } else {
                ERR_IO
            }
        }
    }
}

/// On-demand file reader for files larger than `quil_ui::IN_MEMORY`.
///
/// Opens on cache miss rather than holding a persistent handle so saving a lazy
/// file via temporary rename never triggers Windows sharing violations.
struct FileSource {
    path: PathBuf,
    len: usize,
}

impl Source for FileSource {
    fn len(&self) -> usize {
        self.len
    }

    fn read(&self, at: usize, out: &mut [u8]) -> usize {
        if out.is_empty() || at >= self.len {
            return 0;
        }
        let Ok(mut file) = File::open(&self.path) else {
            return 0;
        };
        if file.seek(SeekFrom::Start(at as u64)).is_err() {
            return 0;
        }
        let mut total = 0;
        while total < out.len() {
            match file.read(&mut out[total..]) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        total
    }
}

/// Desktop implementation of [`quil_ui::Host`].
pub struct DesktopHost {
    start: Instant,
    clipboard: Option<arboard::Clipboard>,
    clipboard_tried: bool,
    verbose_log: bool,
    pub should_quit: bool,
}

impl DesktopHost {
    pub fn new() -> Self {
        let verbose_log = std::env::var_os("QUIL_LOG").is_some();
        Self {
            start: Instant::now(),
            clipboard: None,
            clipboard_tried: false,
            verbose_log,
            should_quit: false,
        }
    }

    fn clipboard_mut(&mut self) -> Option<&mut arboard::Clipboard> {
        if !self.clipboard_tried {
            self.clipboard_tried = true;
            self.clipboard = arboard::Clipboard::new().ok();
        }
        self.clipboard.as_mut()
    }
}

impl Default for DesktopHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for DesktopHost {
    fn stat(&mut self, path: &[u8]) -> Result<Stat, u8> {
        let p = bytes_to_path(path);
        let meta = fs::metadata(&p).map_err(|e| map_io_err(&e))?;
        Ok(Stat {
            size: meta.len(),
            dir: meta.is_dir(),
        })
    }

    fn read_at(&mut self, path: &[u8], at: u64, out: &mut [u8]) -> Result<usize, u8> {
        let p = bytes_to_path(path);
        let mut file = File::open(&p).map_err(|e| map_io_err(&e))?;
        if at > 0 {
            file.seek(SeekFrom::Start(at)).map_err(|e| map_io_err(&e))?;
        }
        let mut total = 0;
        while total < out.len() {
            match file.read(&mut out[total..]) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(map_io_err(&e)),
            }
        }
        Ok(total)
    }

    fn lazy(&mut self, path: &[u8], len: usize) -> Box<dyn Source> {
        Box::new(FileSource {
            path: bytes_to_path(path),
            len,
        })
    }

    fn list(&mut self, path: &[u8]) -> Option<Vec<Entry>> {
        let p = bytes_to_path(path);
        let rd = fs::read_dir(&p).ok()?;
        let mut entries = Vec::new();
        for item in rd.flatten() {
            let name = item.file_name().to_string_lossy().into_owned().into_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            let (dir, size) = match item.metadata() {
                Ok(m) => (m.is_dir(), m.len()),
                Err(_) => (false, 0),
            };
            entries.push(Entry { name, dir, size });
        }
        entries.sort_by(|a, b| {
            b.dir
                .cmp(&a.dir)
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });
        Some(entries)
    }

    fn create(&mut self, path: &[u8]) -> Result<(), u8> {
        let p = bytes_to_path(path);
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&p)
            .map(|_| ())
            .map_err(|e| map_io_err(&e))
    }

    fn truncate(&mut self, path: &[u8], len: u64) -> Result<(), u8> {
        let p = bytes_to_path(path);
        let file = OpenOptions::new()
            .write(true)
            .open(&p)
            .map_err(|e| map_io_err(&e))?;
        file.set_len(len).map_err(|e| map_io_err(&e))
    }

    fn write_at(&mut self, path: &[u8], at: u64, data: &[u8]) -> Result<usize, u8> {
        let p = bytes_to_path(path);
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&p)
            .map_err(|e| map_io_err(&e))?;
        file.seek(SeekFrom::Start(at)).map_err(|e| map_io_err(&e))?;
        file.write_all(data).map_err(|e| map_io_err(&e))?;
        Ok(data.len())
    }

    fn remove(&mut self, path: &[u8]) -> Result<(), u8> {
        let p = bytes_to_path(path);
        let res = match fs::metadata(&p) {
            Ok(m) if m.is_dir() => fs::remove_dir(&p),
            _ => fs::remove_file(&p),
        };
        res.map_err(|e| map_io_err(&e))
    }

    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<(), u8> {
        let f = bytes_to_path(from);
        let t = bytes_to_path(to);
        fs::rename(&f, &t).map_err(|e| map_io_err(&e))
    }

    fn sync(&mut self) {
        // Individual files are flushed by the OS on close.
    }

    fn not_found(&self) -> u8 {
        ERR_NOT_FOUND
    }

    fn no_space(&self) -> u8 {
        ERR_NO_SPACE
    }

    fn message(&self, e: u8) -> String {
        match e {
            ERR_NOT_FOUND => String::from("File or folder not found."),
            ERR_PERMISSION => String::from("Permission denied."),
            ERR_EXISTS => String::from("File already exists."),
            ERR_IS_DIR => String::from("Path is a directory."),
            ERR_INVALID => String::from("Invalid path or argument."),
            ERR_NO_SPACE => String::from("No space left on device."),
            _ => format!("I/O error (code {e})."),
        }
    }

    fn pick(&mut self, kind: Pick, name: &[u8]) -> Option<Vec<u8>> {
        let dialog = rfd::FileDialog::new();
        let chosen = match kind {
            Pick::Open => dialog.pick_file(),
            Pick::Save => {
                let suggested = String::from_utf8_lossy(name);
                let dialog = if suggested.is_empty() {
                    dialog
                } else {
                    dialog.set_file_name(suggested.as_ref())
                };
                dialog.save_file()
            }
            Pick::Folder => dialog.pick_folder(),
        };
        chosen.map(|p| path_to_bytes(&p))
    }

    fn copy(&mut self, text: &str) {
        if let Some(cb) = self.clipboard_mut() {
            let _ = cb.set_text(text.to_owned());
        }
    }

    fn paste(&mut self) -> Option<String> {
        self.clipboard_mut().and_then(|cb| cb.get_text().ok())
    }

    fn ticks(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn log(&mut self, line: &str) {
        if self.verbose_log {
            eprintln!("{line}");
        }
    }

    fn quit(&mut self) {
        self.should_quit = true;
    }
}
