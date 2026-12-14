//! The seams a probe moves: the registry roots (a test key under HKCU
//! instead of HKLM/HKCU) and the fixed drive paths (C:\XboxGames,
//! D:\Games, ...). All are unset in the tool, where each answers exactly
//! what the Python reads. The log seam is dlss5-core's log::capture.

use std::sync::Mutex;

use dlss5_core::winreg::RegVal;

static REG: Mutex<Option<String>> = Mutex::new(None);
static DRIVES: Mutex<Option<String>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// log.write(text, level)
pub use dlss5_core::log::write as log;
/// log.exception(where, e)
pub use dlss5_core::log::exception as log_exc;
/// Capture the log lines (the probe), or stop and hand them back.
pub use dlss5_core::log::capture;

/// Read the registry under HKCU\<key>\HKLM|HKCU instead (None: the real one).
pub fn set_registry(key: Option<String>) {
    *lock(&REG) = key;
}

/// Put the fixed drive paths under <dir>\<letter>\... (None: the real ones).
pub fn set_drives(dir: Option<String>) {
    *lock(&DRIVES) = dir;
}

/// A path the Python spells as a literal ("C:/XboxGames", r"C:\Program
/// Files\EA Games"), as str(Path(literal)) - or its stand-in.
pub fn fixed(lit: &str) -> String {
    let s = dlss5_core::py::path::pathlib_str(lit);
    if let Some(base) = lock(&DRIVES).as_ref() {
        let letter = &s[..1];
        let rest = &s[2..];
        let rest = rest.trim_start_matches('\\');
        let root = dlss5_core::py::path::pjoin(base, letter);
        return if rest.is_empty() { root } else { dlss5_core::py::path::pjoin(&root, rest) };
    }
    s
}

/// The hives the scans name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hive {
    Lm,
    Cu,
}

#[cfg(windows)]
pub use reg::*;

#[cfg(windows)]
mod reg {
    use super::*;
    use dlss5_core::winreg::{self as wr, Key};

    /// winreg.OpenKey(hive, path) - redirected under the test key when set.
    pub fn open_root(h: Hive, path: &str) -> Result<Key, u32> {
        let redirect = lock(&REG).clone();
        match redirect {
            Some(base) => {
                let tag = if h == Hive::Lm { "HKLM" } else { "HKCU" };
                wr::open(wr::HKEY_CURRENT_USER, &format!("{base}\\{tag}\\{path}"), 0x20019)
            }
            None => {
                let root = if h == Hive::Lm { wr::HKEY_LOCAL_MACHINE } else { wr::HKEY_CURRENT_USER };
                wr::open(root, path, 0x20019)
            }
        }
    }

    /// winreg.OpenKey(parent, sub)
    pub fn open_sub(k: &Key, sub: &str) -> Result<Key, u32> {
        wr::open(k.0, sub, 0x20019)
    }

    /// winreg.EnumKey(k, i) for every i until it raises.
    pub fn subkeys(k: &Key) -> Vec<String> {
        wr::enum_keys(k)
    }

    /// winreg.QueryValueEx(k, name)[0]; None is the OSError.
    pub fn value(k: &Key, name: &str) -> Option<RegVal> {
        wr::query(k, name)
    }
}
