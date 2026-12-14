//! tempfile.gettempdir() and tempfile.mkdtemp() on Windows, and the
//! tempfile.tempdir override (set_tempdir) the diff moves.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::err::{PyErr, PyResult};
use super::path as pp;

static TMP: Mutex<Option<String>> = Mutex::new(None);

/// tempfile.tempdir = ... (None: back to the search)
pub fn set_tempdir(v: Option<String>) {
    *TMP.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

/// tempfile.gettempdir(): TMPDIR, TEMP, TMP, then Windows' own fallbacks;
/// the first folder a file can be created in, made absolute.
pub fn gettempdir() -> String {
    if let Some(t) = TMP.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return t;
    }
    default_tempdir()
}

/// The search gettempdir() runs when tempfile.tempdir is unset.
pub fn default_tempdir() -> String {
    let mut cands: Vec<String> = Vec::new();
    for k in ["TMPDIR", "TEMP", "TMP"] {
        if let Ok(v) = std::env::var(k) {
            if !v.is_empty() {
                cands.push(v);
            }
        }
    }
    let home = pp::home().to_string_lossy().into_owned();
    let sysroot = std::env::var("SYSTEMROOT").unwrap_or_else(|_| "%SYSTEMROOT%".into());
    cands.push(format!("{home}\\AppData\\Local\\Temp"));
    cands.push(format!("{sysroot}\\Temp"));
    for c in [r"c:\temp", r"c:\tmp", r"\temp", r"\tmp"] {
        cands.push(c.into());
    }
    for c in cands {
        let d = if c == "." { c } else { pp::abspath(&c) };
        let probe = Path::new(&d).join(format!("tmp{}", rand_name()));
        if fs::OpenOptions::new().write(true).create_new(true).open(&probe).is_ok() {
            let _ = fs::remove_file(&probe);
            return d;
        }
    }
    std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// tempfile's eight characters from "abcdefghijklmnopqrstuvwxyz0123456789_".
pub fn rand_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static SEED: AtomicU64 = AtomicU64::new(0);
    const CH: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let mut x = SEED.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed)
        ^ (now.to_bits().rotate_left(17))
        ^ ((std::process::id() as u64) << 32);
    (0..8)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            CH[(x % CH.len() as u64) as usize] as char
        })
        .collect()
}

/// tempfile.mkdtemp(prefix=prefix): an absolute path, the folder made.
pub fn mkdtemp(prefix: &str) -> PyResult<PathBuf> {
    let dir = gettempdir();
    for _ in 0..10000 {
        let f = pp::join(&dir, &format!("{prefix}{}", rand_name()));
        match fs::create_dir(&f) {
            Ok(()) => return Ok(PathBuf::from(pp::abspath(&f))),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && Path::new(&dir).is_dir() => continue,
            Err(e) => return Err(PyErr::io(&e, Some(Path::new(&f)))),
        }
    }
    Err(PyErr::new("FileExistsError", "[Errno 17] No usable temporary directory name found"))
}

/// tempfile.NamedTemporaryFile(prefix=..., dir=root) and a one-byte write,
/// deleted on close. Python's _mkstemp_inner retries a PermissionError
/// while the folder is a folder (os.access says a folder is always
/// writable), so a folder the ACL refuses ends, after 10000 names, in
/// FileExistsError - never a PermissionError.
pub fn write_probe(root: &str, prefix: &str) -> PyResult<()> {
    use std::io::Write;
    #[cfg(windows)]
    use std::os::windows::fs::OpenOptionsExt;
    for _ in 0..10000 {
        let f = pp::join(root, &format!("{prefix}{}", rand_name()));
        let mut o = fs::OpenOptions::new();
        o.read(true).write(true).create_new(true);
        #[cfg(windows)]
        o.custom_flags(0x0400_0000); // FILE_FLAG_DELETE_ON_CLOSE (O_TEMPORARY)
        match o.open(&f) {
            Ok(mut h) => {
                return h.write_all(b"x").map_err(|e| super::fs::crt_err(&e, &f));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && super::fs::isdir_quiet(root) => continue,
            Err(e) => return Err(super::fs::crt_err(&e, &f)),
        }
    }
    Err(PyErr::os("FileExistsError", Some(17), None, "No usable temporary file name found"))
}
