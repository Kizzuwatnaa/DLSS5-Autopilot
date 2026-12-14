//! Persistent preferences + locating a local renodx add-on. A port of
//! core/prefs.py.
//!
//! renodx builds shared on Discord are not on the public mirror. Once the
//! user points at a file, remember it and use it as the default for every
//! game. Search order: the remembered file, the renodx\ folder next to the
//! executable, Downloads / Desktop (one subfolder deep), else the mirror.
//!
//! settings.json is read with Python's json rules (pyjson) and written
//! byte for byte as json.dumps(indent=2, ensure_ascii=False) + write_text
//! writes it, so the Python and Rust halves can share the file.


use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use dlss5_core::py::json::{self as pyjson, Dict, ErrCls as PyErr, J};
use dlss5_core::py::os::{self as pyos, Text, WriteErr};
use dlss5_core::py::path::{self as pypath, pathlib_str};

pub type R<T> = Result<T, PyErr>;

static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);
// One read-modify-write at a time. The watcher's worker, the DLSS worker and
// the Tk thread all call set_; two of them interleaved used to lose the
// first one's key, and a read that met a half-written file came back {} -
// which the next set_ then wrote back as a one-key file, installs list gone.
static LOCK: Mutex<()> = Mutex::new(());
// The text of the last settings read whole or written, per file (tests move
// FILE), so a file that cannot be read for a moment is not taken for an
// empty one. Text, not the value: a caller that appends to a list it got
// must not change the copy kept.
static GOOD: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// time.sleep, which a probe replaces to count the waits.
pub type Sleep = Box<dyn Fn(f64) + Send + Sync>;
static SLEEP: Mutex<Option<Sleep>> = Mutex::new(None);

/// Put another time.sleep in (None: the real one back).
pub fn set_sleep(f: Option<Sleep>) {
    *SLEEP.lock().unwrap_or_else(|e| e.into_inner()) = f;
}

fn sleep(secs: f64) {
    match SLEEP.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(f) => f(secs),
        None => std::thread::sleep(Duration::from_secs_f64(secs)),
    }
}

fn guard() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// %LOCALAPPDATA%\dlss5-autopilot\settings.json
pub fn default_file() -> PathBuf {
    let base = match std::env::var_os("LOCALAPPDATA") {
        Some(v) => pathlib_str(&v.to_string_lossy()),
        None => pypath::home().to_string_lossy().into_owned(),
    };
    PathBuf::from(pypath::pjoin(&pypath::pjoin(&base, "dlss5-autopilot"), "settings.json"))
}

pub fn file() -> PathBuf {
    FILE.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(default_file)
}

/// Point the settings at another file (tests and the probe).
pub fn set_file(p: PathBuf) {
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
}

/// Forget every last-good copy (a fresh run).
pub fn reset_good() {
    *GOOD.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn key() -> String {
    file().to_string_lossy().into_owned()
}

fn good_get(k: &str) -> Option<String> {
    GOOD.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(k).cloned())
}

fn good_has(k: &str) -> bool {
    good_get(k).is_some()
}

fn good_put(k: String, v: String) {
    GOOD.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(k, v);
}

/// Folder next to the executable.
pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn last_good() -> R<J> {
    let t = good_get(&key()).filter(|s| !s.is_empty()).unwrap_or_else(|| "{}".into());
    match pyjson::loads(&t) {
        Ok(v) => Ok(v),
        Err(pyjson::LoadErr::Value) => Ok(J::Dict(Dict::new())),
        Err(pyjson::LoadErr::Recursion) => Err("RecursionError"),
    }
}

/// (settings, readable). A missing file is readable and empty; a
/// truncated, locked or hand-broken one, or JSON that is not an object,
/// is not - and hands back the last good copy instead of {}.
fn read() -> R<(J, bool)> {
    let k = key();
    let text = match pyos::read_text(&file()) {
        Err(e) if pyos::is_fnf(&e) => {
            good_put(k, "{}".into());
            return Ok((J::Dict(Dict::new()), true));
        }
        Err(_) | Ok(Text::Undecodable) => return Ok((last_good()?, false)),
        Ok(Text::Ok(t)) => t,
    };
    match pyjson::loads(&text) {
        Err(pyjson::LoadErr::Recursion) => Err("RecursionError"),
        Err(pyjson::LoadErr::Value) => Ok((last_good()?, false)),
        // a top-level [] or "x": every get() would raise AttributeError
        Ok(v @ J::Dict(_)) => {
            good_put(k, text);
            Ok((v, true))
        }
        Ok(_) => Ok((last_good()?, false)),
    }
}

pub fn load() -> R<J> {
    let _g = guard();
    Ok(read()?.0)
}

fn save_inner(data: &J) -> R<()> {
    let f = file();
    if let Some(parent) = f.parent() {
        if fs::create_dir_all(parent).is_err() {
            return Ok(());
        }
        if !parent.as_os_str().is_empty() && !pyos::is_dir(parent) {
            return Ok(());
        }
    }
    // FIXED (prefs-surrogate): a lone surrogate (a "\udc80" escape read from
    // the file, or a folder name holding one) is written back as that same
    // escape, so the file stays UTF-8 and reads back to the same value.
    // core/ raised UnicodeEncodeError, and every later set_ with it.
    let text = escape_surrogates(pyjson::dumps(data, Some(2), false)?);
    // Written beside and moved over: a reader sees the old file or the new
    // one, never the half of one that was being written.
    let name = pypath::split(&f.to_string_lossy()).1;
    let tmp = f.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    match pyos::write_text(&tmp, &text) {
        Ok(()) => {}
        Err(WriteErr::Os(_)) => return Ok(()),
        Err(WriteErr::Encode) => return Err("UnicodeEncodeError"),
    }
    for attempt in 0..6 {
        match dlss5_core::py::fs::replace_io(&tmp, &f) {
            Ok(()) => break,
            Err(e) if pyos::io_class(&e) == "PermissionError" => {
                // another process has it open for reading this moment
                if attempt == 5 {
                    let _ = fs::remove_file(&tmp);
                    if pyos::write_text(&f, &text).is_err() {
                        return Ok(());
                    }
                    break;
                }
                sleep(0.02);
            }
            Err(_) => return Ok(()),
        }
    }
    good_put(key(), text);
    Ok(())
}

/// Every lone surrogate in dumps(ensure_ascii=False) text as its \uXXXX
/// escape, the spelling json.dumps(ensure_ascii=True) gives it. Surrogates
/// only occur inside JSON strings, so the text stays valid JSON.
fn escape_surrogates(text: String) -> String {
    use dlss5_core::py::json::{is_surrogate_char, SURR_BASE};
    if !text.chars().any(is_surrogate_char) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if is_surrogate_char(c) {
            out.push_str(&format!("\\u{:04x}", c as u32 - SURR_BASE + 0xD800));
        } else {
            out.push(c);
        }
    }
    out
}

pub fn save(data: &J) -> R<()> {
    let _g = guard();
    save_inner(data)
}

/// load().get(key, default)
pub fn get(k: &str, default: J) -> R<J> {
    match load()? {
        J::Dict(d) => Ok(d.get_str(k).cloned().unwrap_or(default)),
        _ => Err("AttributeError"),
    }
}

pub fn set_(k: &str, value: J) -> R<()> {
    let _g = guard();
    let (mut d, mut readable) = read()?;
    if !readable && !good_has(&key()) {
        // Nothing good seen yet this run: once more after a moment (a
        // foreign writer mid-write), then keep the unreadable file beside
        // it before writing, so what was in it can still be put back.
        sleep(0.05);
        (d, readable) = read()?;
        if !readable && !good_has(&key()) {
            let f = file();
            if let Ok(b) = fs::read(&f) {
                let name = pypath::split(&f.to_string_lossy()).1;
                let _ = pyos::write_bytes(&f.with_file_name(format!("{name}.unreadable")), &b);
            }
        }
    }
    match &mut d {
        J::Dict(m) => m.set(J::s(k), value),
        _ => return Err("TypeError"),
    }
    save_inner(&d)
}

// ------------------------------------------------------------- renodx

/// Is this actually a RenoDX DLSS 5 add-on (either family)?
///
/// DLSS5-Feeder's own dlss5-feed.addon64 shares the extension, so we do not
/// trust the name - we look for the signature string inside the binary.
/// Installing the wrong file would break the install silently.
pub fn is_renodx(path: &Path) -> bool {
    let Ok(m) = fs::metadata(path) else { return false };
    if !m.is_file() || m.len() < 200_000 {
        return false;
    }
    let Ok(data) = fs::read(path) else { return false };
    if data.len() < 2 || &data[..2] != b"MZ" {
        return false;
    }
    has(&data, b"RenoDX") && has(&data, b"DLSS")
}

fn has(hay: &[u8], needle: &[u8]) -> bool {
    memfind(hay, needle)
}

fn memfind(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle)
}

/// ShortFuse's renodx-dlss build, as opposed to Krish's renodx-dlss5.
///
/// The two are not interchangeable: the SF build hooks D3D9/D3D11/D3D12
/// itself and carries its own module name in the PE, so that is what is
/// checked - not the file name, which people rename freely.
pub fn is_renodx_sf(path: &Path) -> bool {
    if !is_renodx(path) {
        return false;
    }
    let Ok(data) = fs::read(path) else { return false };
    let wide: Vec<u8> = "renodx-dlss.addon64".encode_utf16().flat_map(u16::to_le_bytes).collect();
    has(&data, b"renodx-dlss.addon64") || has(&data, &wide)
}

/// (file_to_use, [file_to_use]) of the requested family, or (None, []).
///
/// Only a file the person picked (remember_renodx) is ever used, and only if
/// it is of the right family - a remembered renodx-dlss5 must not be handed
/// to the renodx-dlss route. Nothing is searched for: a search of the app
/// folder, Downloads and the Desktop took a stray "renodx-dlss (1).addon64"
/// lying beside the source checkout and installed it into Moon Sweepers
/// (2026-12-13), and a file nobody chose is not "your own file".
pub fn find_renodx(sf: bool) -> R<(Option<PathBuf>, Vec<PathBuf>)> {
    let saved = get("renodx_local", J::Null)?;
    if saved.truthy() {
        let Some(s) = saved.as_str() else { return Err("TypeError") };
        let p = PathBuf::from(pathlib_str(s));
        if pyos::is_file(&p) && is_renodx_sf(&p) == sf {
            return Ok((Some(p.clone()), vec![p]));
        }
    }
    Ok((None, Vec::new()))
}

pub fn remember_renodx(path: Option<&str>) -> R<()> {
    set_("renodx_local", path.map(J::s).unwrap_or(J::Null))
}

// --- Vulkan installs ----------------------------------------------------
// The Vulkan layer is registered once for the whole user, not per game, so it
// must only be removed when the LAST Vulkan game that needs it is uninstalled.

/// Every folder this tool has set up (and not removed since).
pub fn installs() -> R<Vec<String>> {
    let v = get("installs", J::Null)?;
    if !v.truthy() {
        return Ok(Vec::new());
    }
    Ok(v.iter_py()?.iter().map(pyjson::py_str).collect())
}

pub fn add_install(install_dir: &str) -> R<()> {
    let mut lst = installs()?;
    if !lst.iter().any(|x| x == install_dir) {
        lst.push(install_dir.to_string());
        set_("installs", J::List(lst.into_iter().map(J::Str).collect()))?;
    }
    Ok(())
}

pub fn drop_install(install_dir: &str) -> R<()> {
    let lst: Vec<J> = installs()?.into_iter().filter(|x| x != install_dir).map(J::Str).collect();
    set_("installs", J::List(lst))
}

fn list_of(key: &str) -> R<Vec<J>> {
    match get(key, J::List(Vec::new()))? {
        J::List(l) => Ok(l),
        _ => Ok(Vec::new()),
    }
}

pub fn vulkan_games() -> R<Vec<J>> {
    list_of("vulkan_games")
}

/// The same list, or None when the settings cannot be read right now.
///
/// For the one caller that DELETES on "no Vulkan install left": a locked or
/// half-written settings file reads as an empty list through get(), and an
/// empty list there takes a registration away that installs still need
/// (gate 2.0.9).
pub fn vulkan_games_or_none() -> R<Option<Vec<J>>> {
    let (data, readable) = {
        let _g = guard();
        read()?
    };
    if !readable {
        return Ok(None);
    }
    let v = match &data {
        J::Dict(d) => d.get_str("vulkan_games").cloned().unwrap_or(J::List(Vec::new())),
        _ => return Err("AttributeError"),
    };
    Ok(Some(match v {
        J::List(l) => l,
        _ => Vec::new(),
    }))
}

fn add_to(key: &str, install_dir: &str) -> R<()> {
    let mut games = list_of(key)?;
    let d = J::s(install_dir);
    if !games.iter().any(|g| pyjson::py_eq(g, &d)) {
        games.push(d);
        set_(key, J::List(games))?;
    }
    Ok(())
}

fn drop_from(key: &str, install_dir: &str) -> R<Vec<J>> {
    let d = J::s(install_dir);
    let games: Vec<J> = list_of(key)?.into_iter().filter(|g| !pyjson::py_eq(g, &d)).collect();
    set_(key, J::List(games.clone()))?;
    Ok(games)
}

pub fn add_vulkan_game(install_dir: &str) -> R<()> {
    add_to("vulkan_games", install_dir)
}

/// Forget this game and return the ones still registered.
pub fn drop_vulkan_game(install_dir: &str) -> R<Vec<J>> {
    drop_from("vulkan_games", install_dir)
}

// The VR installs that rely on our OpenXR layer registration, so the last
// uninstall is the one that removes it.
pub fn openxr_games() -> R<Vec<J>> {
    list_of("openxr_games")
}

pub fn add_openxr_game(install_dir: &str) -> R<()> {
    add_to("openxr_games", install_dir)
}

pub fn drop_openxr_game(install_dir: &str) -> R<Vec<J>> {
    drop_from("openxr_games", install_dir)
}

// 3.0 (Dalga F, request #15): the arguments a game is started with, per game,
// keyed by its folder as Windows compares names. One line of text: what the
// person typed, passed to the game unchanged by autopilot and the shortcuts.
pub const LAUNCH_ARGS: &str = "launch_args";
pub const LAUNCH_ARGS_MAX: usize = 1024;

fn game_key(install_dir: &str) -> String {
    pypath::normcase(&pathlib_str(install_dir))
}

/// One line, no control characters, at most LAUNCH_ARGS_MAX long.
pub fn clean_args(text: &str) -> String {
    let s: String = text.chars().map(|c| if (c as u32) < 32 || c as u32 == 127 { ' ' } else { c }).collect();
    let cut: String = dlss5_core::py::strip(&s).chars().take(LAUNCH_ARGS_MAX).collect();
    dlss5_core::py::strip(&cut).to_string()
}

/// The arguments set for this game, or "".
pub fn launch_args(install_dir: &str) -> R<String> {
    let m = get(LAUNCH_ARGS, J::Null)?;
    if let J::Dict(d) = &m {
        if let Some(J::Str(v)) = d.get_str(&game_key(install_dir)) {
            return Ok(clean_args(v));
        }
    }
    Ok(String::new())
}

/// Set (or, with "", clear) this game's arguments; returns what was kept.
pub fn set_launch_args(install_dir: &str, text: &str) -> R<String> {
    let clean = clean_args(text);
    let mut m = match get(LAUNCH_ARGS, J::Null)? {
        J::Dict(d) => d,
        _ => Dict::new(),
    };
    let k = J::s(&game_key(install_dir));
    if clean.is_empty() {
        m.pop(&k);
    } else {
        m.set(k, J::s(&clean));
    }
    set_(LAUNCH_ARGS, J::Dict(m))?;
    Ok(clean)
}
