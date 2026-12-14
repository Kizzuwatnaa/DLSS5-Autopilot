//! The tool's log file: %LOCALAPPDATA%\dlss5-autopilot\autopilot.log.
//!
//! Same file, same line shape and same trimming as core/log.py, so the
//! Python and Rust halves can write into it side by side while the port
//! runs. A failure to write is ignored: logging never breaks the tool.
//!
//! DLSS5_LOG_DIR, when set and not empty, is the folder the log goes to
//! instead (the file is still autopilot.log in it). The tool never sets it;
//! _tools/rust_diff.py sets it for every probe process, so a probe that
//! walks a big folder (pe's "stopped looking" warning) writes into a
//! scratch folder and not into the person's real log.
//!
//! capture(true) collects the lines instead of writing them, for a probe
//! that compares what was logged.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

pub const MAX_BYTES: u64 = 1 << 20;

static LOCK: Mutex<()> = Mutex::new(());
static LAST_ERROR: Mutex<String> = Mutex::new(String::new());
static CAPTURE: Mutex<Option<Vec<(String, String)>>> = Mutex::new(None);

/// The environment variable that moves the log's folder.
pub const DIR_ENV: &str = "DLSS5_LOG_DIR";

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os(DIR_ENV).filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("dlss5-autopilot")
}

pub fn path() -> PathBuf {
    dir().join("autopilot.log")
}

/// True once an error has been recorded this run.
pub fn crashed() -> bool {
    !last_error().is_empty()
}

pub fn last_error() -> String {
    LAST_ERROR.lock().map(|s| s.clone()).unwrap_or_default()
}

/// The end of the log, for pasting into a report. Never fails.
pub fn tail(lines: usize, max_chars: usize) -> String {
    let Ok(raw) = fs::read(path()) else { return String::new() };
    let text = String::from_utf8_lossy(&raw);
    let all = crate::py::splitlines(&text);
    let from = all.len().saturating_sub(lines);
    let out = all[from..].join("\n");
    let chars: Vec<char> = out.chars().collect();
    chars[chars.len().saturating_sub(max_chars)..].iter().collect()
}

fn captured(level: &str, text: &str) -> bool {
    match CAPTURE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        Some(v) => {
            v.push((level.to_string(), text.to_string()));
            true
        }
        None => false,
    }
}

/// Start collecting (level, text) lines instead of writing them (on), or
/// stop; either way the lines collected so far are handed back.
pub fn capture(on: bool) -> Vec<(String, String)> {
    let mut g = CAPTURE.lock().unwrap_or_else(|e| e.into_inner());
    let out = g.take().unwrap_or_default();
    if on {
        *g = Some(Vec::new());
    }
    out
}

/// Append one line.
pub fn write(text: &str, level: &str) {
    if captured(level, text) {
        return;
    }
    let _g = LOCK.lock();
    let d = dir();
    if fs::create_dir_all(&d).is_err() {
        return;
    }
    let f = path();
    if let Ok(md) = fs::metadata(&f) {
        if md.len() > MAX_BYTES {
            if let Ok(all) = fs::read(&f) {
                let tail = &all[all.len() - (MAX_BYTES as usize / 2)..];
                let rest = match memchr::memchr(b'\n', tail) {
                    Some(i) => &tail[i + 1..],
                    None => tail,
                };
                let mut out = b"[earlier entries trimmed]\n".to_vec();
                out.extend_from_slice(rest);
                let _ = fs::write(&f, out);
            }
        }
    }
    let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    if let Ok(mut h) = OpenOptions::new().create(true).append(true).open(&f) {
        let _ = writeln!(h, "{stamp} {level:<5} {text}");
    }
}

pub fn info(text: &str) {
    write(text, "info");
}

pub fn warn(text: &str) {
    write(text, "warn");
}

/// Record an error under a label saying what was being done.
pub fn error(where_: &str, detail: &str) {
    let msg = format!("{where_}\n{}", detail.trim_end());
    if let Ok(mut s) = LAST_ERROR.lock() {
        *s = msg.clone();
    }
    write(&msg, "ERROR");
}

/// log.exception(where, e): the traceback is Python's, so a capture
/// records the class only; the file gets the class and the message.
pub fn exception(where_: &str, e: &crate::py::err::PyErr) {
    if captured("ERROR", &format!("{where_}\n{}", e.cls)) {
        return;
    }
    error(where_, &format!("{}: {}", e.cls, e.msg));
}

/// Send panics to the log as well, since a windowed build has no console.
pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        error("unhandled panic", &info.to_string());
        prev(info);
    }));
}
