//! Before/after screenshot pairing for "DLSS 5 on vs off" comparisons. A
//! port of core/compare.py (all but the Tk PNG export).
//!
//! ReShade writes a screenshot on its own hotkey (ReShade.ini [INPUT]
//! KeyScreenshot, Print Screen by default) into [SCREENSHOT] SavePath, which
//! is the game folder unless the user changed it. The natural way to make a
//! comparison is: toggle neural rendering, shoot, toggle back, shoot again -
//! so the two newest files taken within a few minutes of each other are the
//! pair.
//!
//! Local time is dlss5_core::py::time (the C runtime's _localtime64_s, as
//! CPython calls it).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use dlss5_core::py::int::{self as pyint, PyInt};
use dlss5_core::py::os as pyos;
use dlss5_core::py::path::{self as pypath, pjoin};
use dlss5_prefs::R;
use dlss5_reshade_ini::Ini;
use regex::Regex;

pub const EXTS: [&str; 4] = [".png", ".jpg", ".jpeg", ".bmp"];
/// Files this tool writes itself must never be offered as a "before" shot.
pub const OUR_PREFIX: &str = "dlss5_compare";
/// "toggle, shoot, toggle, shoot" fits comfortably in this; anything further
/// apart is more likely two unrelated screenshots from different sessions.
pub const PAIR_WINDOW: f64 = 300.0;
/// Wider than this and tk's pixel copy takes long enough to feel like a hang.
pub const EXPORT_MAX_W: i64 = 1920;
pub const DEFAULT_KEY: &str = "Print Screen";

/// ReShade names files "<game> <yyyy-mm-dd hh-mm-ss>[_n].png". Copies and
/// cloud syncs rewrite the modified time, so the name wins when it is there.
fn stamp_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let d = format!("[{}]", pyint::decimal_class());
        Regex::new(&format!("({d}{{4}})-({d}{{2}})-({d}{{2}})[ _]({d}{{2}})-({d}{{2}})-({d}{{2}})")).unwrap()
    })
}

/// Virtual-key code -> what the key cap says. ReShade stores the raw VK.
pub fn vk_name(vk: i64) -> Option<String> {
    let fixed: &[(i64, &str)] = &[
        (8, "Backspace"), (9, "Tab"), (13, "Enter"), (19, "Pause"), (20, "Caps Lock"),
        (27, "Escape"), (32, "Space"), (33, "Page Up"), (34, "Page Down"), (35, "End"),
        (36, "Home"), (37, "Left"), (38, "Up"), (39, "Right"), (40, "Down"),
        (44, "Print Screen"), (45, "Insert"), (46, "Delete"), (144, "Num Lock"),
        (145, "Scroll Lock"), (106, "Numpad *"), (107, "Numpad +"), (109, "Numpad -"),
        (110, "Numpad ."), (111, "Numpad /"), (186, ";"), (187, "="), (188, ","),
        (189, "-"), (190, "."), (191, "/"), (192, "`"), (219, "["), (220, "\\"), (221, "]"),
        (222, "'"),
    ];
    if let Some((_, n)) = fixed.iter().find(|(c, _)| *c == vk) {
        return Some((*n).to_string());
    }
    match vk {
        48..=57 => Some((vk - 48).to_string()),
        65..=90 => Some(((vk as u8) as char).to_string()),
        96..=105 => Some(format!("Numpad {}", vk - 96)),
        112..=135 => Some(format!("F{}", vk - 111)),
        _ => None,
    }
}

// --------------------------------------------------------------- local time

pub use dlss5_core::py::time::{naive_timestamp, strftime_local};

// ------------------------------------------------------------------ finding

fn pstr(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Where ReShade puts screenshots for this game.
///
/// ReShade resolves a relative SavePath against the game folder (the
/// working directory at the time), so we do the same.
pub fn save_path(install_dir: &str) -> String {
    let dir = pypath::pathlib_str(install_dir);
    let ini = Ini::load(Path::new(&pjoin(&dir, "ReShade.ini")));
    let raw = match ini.get("SCREENSHOT", "SavePath") {
        Some(r) if !r.is_empty() => r.to_string(),
        _ => return dir,
    };
    let mut p = pypath::pathlib_str(dlss5_core::py::strip(&raw).trim_matches('"'));
    if !pypath::is_absolute(&p) {
        p = pjoin(&dir, &p);
    }
    pypath::realpath(&p).unwrap_or(p)
}

/// When the shot was taken, as a unix timestamp.
pub fn taken(path: &str) -> R<f64> {
    let stem = dlss5_core::py::stem(Path::new(&pypath::pathlib_str(path)));
    if let Some(m) = stamp_re().captures(&stem) {
        let g: Vec<i64> = (1..=6)
            .map(|i| PyInt::parse_str(&m[i]).ok().and_then(|x| x.to_i64()).unwrap_or(-1))
            .collect();
        // FIXED (compare-stamp): a stamp Windows cannot place (before 1970
        // in local time, after 3000) is no date either, so the file's own
        // time is used; core/ caught only ValueError and one such name made
        // find_screenshots/pair/when raise OSError.
        if let Ok(t) = naive_timestamp(g[0], g[1], g[2], g[3], g[4], g[5]) {
            return Ok(t);
        }
    }
    Ok(pyos::mtime(Path::new(path)).unwrap_or(0.0))
}

pub fn is_ours(path: &str) -> bool {
    dlss5_core::py::name(Path::new(path)).to_lowercase().starts_with(OUR_PREFIX)
}

/// Image files in the game folder and the ReShade save folder, newest first.
///
/// Only the top level of each folder is read: game folders can hold hundreds
/// of thousands of files, and ReShade never nests its screenshots deeper.
pub fn find_screenshots(install_dir: &str) -> R<Vec<String>> {
    let dir = pypath::pathlib_str(install_dir);
    let mut folders = vec![dir.clone()];
    let sp = save_path(&dir);
    match (pypath::resolve(&sp), pypath::resolve(&dir)) {
        (Ok(a), Ok(b)) => {
            if a.to_lowercase() != b.to_lowercase() {
                folders.push(sp);
            }
        }
        _ => folders.push(sp),
    }
    let mut seen: Vec<String> = Vec::new();
    let mut found: Vec<(f64, String)> = Vec::new();
    for folder in folders {
        let Ok(entries) = pyos::listdir(Path::new(&folder)) else { continue };
        for p in entries {
            let ps = pstr(&p);
            if !EXTS.contains(&dlss5_core::py::lsuffix(&p).as_str()) || is_ours(&ps) {
                continue;
            }
            let key = ps.to_lowercase();
            if seen.contains(&key) {
                continue;
            }
            if !pyos::is_file(&p) {
                continue;
            }
            seen.push(key);
            found.push((taken(&ps)?, ps));
        }
    }
    found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(found.into_iter().map(|(_, p)| p).collect())
}

/// The two newest shots taken within PAIR_WINDOW of each other.
///
/// Returned oldest first, because the first shot in the flow is the "before"
/// one - the label swap in the window covers the other habit.
pub fn pair(files: &[String]) -> R<Option<(String, String)>> {
    if files.len() < 2 {
        return Ok(None);
    }
    let mut stamped = Vec::new();
    for p in files {
        stamped.push((taken(p)?, pypath::pathlib_str(p)));
    }
    stamped.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for w in stamped.windows(2) {
        let ((t1, a), (t2, b)) = (&w[0], &w[1]);
        if t1 - t2 <= PAIR_WINDOW {
            return Ok(Some((b.clone(), a.clone())));
        }
    }
    Ok(None)
}

pub fn when(path: &str) -> R<String> {
    strftime_local(taken(path)?, "-", " ", ":")
}

// --------------------------------------------------------------------- keys

/// ReShade's "vk,ctrl,shift,alt" -> "Ctrl + Print Screen".
pub fn key_name(spec: Option<&str>) -> String {
    let Some(spec) = spec.filter(|s| !s.is_empty()) else { return DEFAULT_KEY.into() };
    let parts: Vec<&str> = spec.split(',').map(dlss5_core::py::strip).collect();
    let Ok(vk) = PyInt::parse_str(parts[0]) else { return DEFAULT_KEY.into() };
    if vk.is_zero() {
        return "not bound - set one in ReShade's settings tab".into();
    }
    let mut out: Vec<String> = parts
        .iter()
        .skip(1)
        .take(3)
        .zip(["Ctrl", "Shift", "Alt"])
        .filter(|(flag, _)| !flag.is_empty() && **flag != "0")
        .map(|(_, n)| n.to_string())
        .collect();
    out.push(vk.to_i64().and_then(vk_name).unwrap_or_else(|| format!("key {vk}")));
    out.join(" + ")
}

pub fn screenshot_key(install_dir: &str) -> String {
    let dir = pypath::pathlib_str(install_dir);
    key_name(Ini::load(Path::new(&pjoin(&dir, "ReShade.ini"))).get("INPUT", "KeyScreenshot"))
}

// ------------------------------------------------------------------- export

pub fn is_png(path: &str) -> bool {
    dlss5_core::py::lsuffix(Path::new(&pypath::pathlib_str(path))) == ".png"
}

/// Integer subsample factor that brings `width` under `limit`.
pub fn fit_factor(width: i64, limit: i64) -> PyInt {
    if limit <= 0 {
        return PyInt::from_i64(1);
    }
    let c = (width as f64 / limit as f64).ceil();
    let c = PyInt::from_f64(c).unwrap_or_else(|_| PyInt::zero());
    if c.cmp_i64(1) == std::cmp::Ordering::Less {
        PyInt::from_i64(1)
    } else {
        c
    }
}

/// The file the export writes, named for the local time `now`.
pub fn export_name_at(install_dir: &str, now: f64) -> R<PathBuf> {
    let stamp = strftime_local(now, "-", " ", "-")?;
    Ok(PathBuf::from(pjoin(&pypath::pathlib_str(install_dir), &format!("{OUR_PREFIX}_{stamp}.png"))))
}

pub fn export_name(install_dir: &str) -> R<PathBuf> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    export_name_at(install_dir, now)
}
