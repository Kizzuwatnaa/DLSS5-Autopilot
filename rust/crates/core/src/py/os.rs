//! The file behaviours of Python on Windows that the ported modules lean
//! on: write_text's \n -> \r\n, read_text's newline folding, open()'s
//! CREATE_ALWAYS (a hidden or system file cannot be rewritten), the CRT's
//! error-to-class mapping open() raises by, and st_mtime.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::err::{PyErr, PyResult};
pub use super::text::fold_newlines;

// ------------------------------------------------------------ the errors

/// The exception class open() raises for a Windows error: the CRT's
/// _dosmaperr table to errno, then errno to the OSError subclass.
pub fn crt_class(winerr: i32) -> &'static str {
    super::fs::errno_class(super::fs::crt_errno(winerr as i64))
}

/// The class for an io::Error out of std.
pub fn io_class(e: &io::Error) -> &'static str {
    match e.raw_os_error() {
        Some(c) => crt_class(c),
        None => match e.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError",
            io::ErrorKind::PermissionDenied => "PermissionError",
            _ => "OSError",
        },
    }
}

/// Python's FileNotFoundError (ENOENT) for an io::Error.
pub fn is_fnf(e: &io::Error) -> bool {
    io_class(e) == "FileNotFoundError"
}

// ---------------------------------------------------------- reading files

pub enum Text {
    Ok(String),
    /// UnicodeDecodeError (a ValueError)
    Undecodable,
}

/// Path.read_text(encoding="utf8"): strict.
pub fn read_text(p: &Path) -> io::Result<Text> {
    let b = fs::read(p)?;
    Ok(match String::from_utf8(b) {
        Ok(s) => Text::Ok(fold_newlines(&s)),
        Err(_) => Text::Undecodable,
    })
}

/// Path.read_text(encoding="utf8", errors="replace")
pub fn read_text_replace(p: &Path) -> io::Result<String> {
    let b = fs::read(p)?;
    Ok(fold_newlines(&String::from_utf8_lossy(&b)))
}

// ---------------------------------------------------------- writing files

/// open(p, "wb").write(data): CREATE_ALWAYS (see fs::open_wb).
pub fn write_bytes(p: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    super::fs::open_wb(p)?.write_all(data)
}

/// What write_text raises: an OSError, or UnicodeEncodeError for a lone
/// surrogate (the file is created empty first, as Python leaves it).
#[derive(Debug)]
pub enum WriteErr {
    Os(io::Error),
    Encode,
}

/// Path.write_text(text, encoding="utf8"): \n written as \r\n.
pub fn write_text(p: &Path, text: &str) -> Result<(), WriteErr> {
    if text.chars().any(super::json::is_surrogate_char) {
        write_bytes(p, b"").map_err(WriteErr::Os)?;
        return Err(WriteErr::Encode);
    }
    write_bytes(p, text.replace('\n', "\r\n").as_bytes()).map_err(WriteErr::Os)
}

// ---------------------------------------------------------------- stat

/// os.stat().st_mtime as Python computes it from the FILETIME.
#[cfg(windows)]
pub fn mtime(p: &Path) -> io::Result<f64> {
    use std::os::windows::fs::MetadataExt;
    let ft = fs::metadata(p)?.last_write_time() as i64;
    let sec = ft / 10_000_000 - 11_644_473_600;
    let nsec = (ft % 10_000_000) * 100;
    Ok(sec as f64 + nsec as f64 * 1e-9)
}

#[cfg(not(windows))]
pub fn mtime(p: &Path) -> io::Result<f64> {
    let m = fs::metadata(p)?.modified()?;
    Ok(match m.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    })
}

pub fn is_file(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

pub fn is_dir(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

/// Path.read_text(encoding="utf8") with the exception as Python words it:
/// the OSError, or UnicodeDecodeError and its text.
pub fn read_text_py(p: &Path) -> PyResult<String> {
    let b = fs::read(p).map_err(|e| PyErr::io(&e, Some(p)))?;
    let s = super::text::decode_utf8(&b)?;
    Ok(fold_newlines(&s))
}

/// Path.write_text(text, encoding="utf8") with the OSError as Python
/// words it: open()'s CRT text ("[Errno 13] Permission denied: 'x'"),
/// not WinError; "\n" goes out as "\r\n"; a lone surrogate leaves the
/// file empty and raises UnicodeEncodeError.
pub fn write_text_py(p: &Path, text: &str) -> PyResult<()> {
    let s = p.to_string_lossy();
    if text.chars().any(super::json::is_surrogate_char) {
        super::fs::write_bytes(&s, b"")?;
        return Err(PyErr::new("UnicodeEncodeError", ""));
    }
    super::fs::write_bytes(&s, text.replace('\n', "\r\n").as_bytes())
}

/// The names in a folder, in the order os.scandir returns them.
pub fn listdir(p: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in fs::read_dir(p)? {
        out.push(e?.path());
    }
    Ok(out)
}


/// os.stat().st_mtime_ns as Python computes it from the FILETIME.
pub fn mtime_ns(p: &Path) -> io::Result<i128> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let ft = fs::metadata(p)?.last_write_time() as i128;
        Ok((ft - 116_444_736_000_000_000) * 100)
    }
    #[cfg(not(windows))]
    {
        let m = fs::metadata(p)?.modified()?;
        Ok(m.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as i128).unwrap_or(0))
    }
}
