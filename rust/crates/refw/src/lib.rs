//! RE Engine (Capcom) support: REFramework, so ReShade does not crash it.
//! The port of core/refw.py.
//!
//! RE Engine's own tamper checks kill ReShade the instant it loads.
//! REFramework (praydog) installs itself as `dinput8.dll`, loads before the
//! game's own checks run and patches around them - after which ReShade
//! loads normally and survives. The nightly train ships ONE universal
//! dinput8.dll that detects the running game itself, covering RE9/Requiem,
//! so it is the one used here.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::fs;
use std::path::Path;

use dlss5_core::py::val::{as_str, get, index, iter, str_of};
use dlss5_net::{Net, PyErr, PyResult};
use serde_json::Value;

pub const API: &str = "https://api.github.com/repos/praydog/REFramework-nightly/releases/latest";
pub const DINPUT8: &str = "dinput8.dll";
pub const BACKUP_SUFFIX: &str = ".dlss5-autopilot-backup";

/// (tag, download url) of the newest nightly REFramework.zip.
pub fn resolve(net: &Net) -> PyResult<(Value, Value)> {
    let r = net.json_or_html(API)?;
    let tag = get(&r, "tag_name", &Value::String("?".into()))?.clone();
    for a in iter(get(&r, "assets", &Value::Array(vec![]))?)? {
        let empty = Value::String(String::new());
        let name = as_str(get(&a, "name", &empty)?, "lower")?;
        if name.to_lowercase() == "reframework.zip" {
            return Ok((tag, index(&a, "browser_download_url")?.clone()));
        }
    }
    Err(PyErr::new("RuntimeError", "Could not find REFramework.zip in the latest nightly."))
}

/// Is this file REFramework? Its dinput8.dll carries the literal string.
pub fn is_reframework(path: &Path) -> bool {
    let Ok(m) = fs::metadata(path) else { return false };
    if !m.is_file() || m.len() < (1 << 20) {
        return false;
    }
    match fs::read(path) {
        Ok(b) => b.windows(11).any(|w| w == b"REFramework"),
        Err(_) => false,
    }
}

/// Drop REFramework's dinput8.dll beside the game. Returns files written.
///
/// A dinput8.dll already there is backed up once so uninstall can put it
/// back - unless it is REFramework itself, ours or the person's own copy.
/// Backing that up would hand it to uninstall as "the game's own file" and
/// leave REFramework in the folder after removal, the same trap DXVK's
/// d3d9.dll fell into.
pub fn install(net: &Net, exe_dir: &Path, log: &mut dyn FnMut(&str)) -> PyResult<Vec<String>> {
    let (tag, url) = resolve(net)?;
    let tag = str_of(&tag);
    log(&format!("      REFramework {tag}"));
    let z = net.download(&str_of(&url), &format!("REFramework_{tag}.zip"), None, false, 4)?;

    let mut written = Vec::new();
    let existing = exe_dir.join(DINPUT8);
    let bak = exe_dir.join(format!("{DINPUT8}{BACKUP_SUFFIX}"));
    if existing.is_file() && !bak.exists() && !is_reframework(&existing) {
        match fs::copy(&existing, &bak) {
            Ok(_) => {
                written.push(dlss5_core::py::name(&bak));
                log(&format!("      kept your existing {DINPUT8} as {}", dlss5_core::py::name(&bak)));
            }
            Err(_) => log(&format!("      WARNING: could not back up the existing {DINPUT8}")),
        }
    }
    dlss5_net::net::extract_one(&z, DINPUT8, &existing)?;
    written.push(DINPUT8.to_string());
    log(&format!(
        "      {DINPUT8} (REFramework - loads first and patches around RE \
Engine's tamper checks, so ReShade survives)"
    ));
    Ok(written)
}
