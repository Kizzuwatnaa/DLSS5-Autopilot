//! The discovered game library, kept between launches. A port of
//! core/library.py.
//!
//! Finding the library is the slowest thing this tool does: every store's
//! folders are walked, every executable is read for its architecture and
//! its renderer. On a large library across several drives that is minutes,
//! and it happened again on every launch even when nothing had changed
//! (issues #8, #18, #32, #67). So the result is written to
//! %LOCALAPPDATA%\dlss5-autopilot\library.json and read back on the next
//! launch - by the same version only (1.7.1 called Unity games OpenGL and
//! 1.7.2 did not, #46-#48), and a game whose folder or executable changed
//! since is inspected again. Nothing here is load-bearing: a missing,
//! unreadable or stale file means the normal full scan runs.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::sync::{Mutex, OnceLock};

use dlss5_core::py::err::PyErr;
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::py::os::{self as pyos, Text};
use dlss5_games::games::{self, Game, Name};
use dlss5_core::py::err::PyResult as Res;
use dlss5_core::py::{fs as pyfs, path as pp};
use dlss5_games::{emulators, hooks};

pub const SCHEMA: i64 = 2;

static FILE: Mutex<Option<String>> = Mutex::new(None);

/// Beside settings.json in %LOCALAPPDATA%, not beside the executable: the
/// exe is run from Downloads, from a USB stick, from a folder Defender has
/// taken an interest in - none of them a place to keep state. Fixed the
/// first time it is asked, as the Python fixes it at import.
pub fn file() -> String {
    static DEFAULT: OnceLock<String> = OnceLock::new();
    if let Some(f) = FILE.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return f;
    }
    DEFAULT
        .get_or_init(|| {
            let s = dlss5_prefs::default_file().to_string_lossy().into_owned();
            pp::pjoin(&pp::parent(&pp::pathlib_str(&s)), "library.json")
        })
        .clone()
}

/// Point the cache at another file (the probe).
pub fn set_file(f: Option<String>) {
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = f;
}

/// One stamp: [int(st_mtime), st_size], or None.
pub type Stamp = Option<(i64, u64)>;

/// What this game looked like when it was inspected.
///
/// The executable's size and time catch a game the store has updated; the
/// folder's own time catches a file dropped in beside it (a mod, another
/// add-on) - which is what the compatibility columns are read from.
pub fn stamp(g: &Game) -> Res<Vec<Stamp>> {
    let mut out = Vec::new();
    for p in [g.exe.as_ref(), Some(&g.folder), g.install_root.as_ref()] {
        match p {
            None => out.push(None),
            Some(p) => match pyfs::stat_raw(p) {
                Ok(s) => out.push(Some(s)),
                Err(e) if e.isa("OSError") => out.push(None),
                Err(e) => return Err(e),
            },
        }
    }
    Ok(out)
}

fn stamp_j(s: &[Stamp]) -> J {
    J::List(
        s.iter()
            .map(|x| match x {
                Some((t, n)) => J::List(vec![J::Int(PyInt::from_i64(*t)), J::Int(PyInt::from_digits(false, &n.to_string()))]),
                None => J::Null,
            })
            .collect(),
    )
}

fn js(s: &str) -> J {
    J::Str(s.to_string())
}

fn opt(p: &Option<String>) -> J {
    p.as_ref().map(|x| js(x)).unwrap_or(J::Null)
}

fn type_error(what: &str) -> PyErr {
    PyErr::new("TypeError", what.to_string())
}

/// A game as library.json holds it. Err(TypeError) where json.dumps would
/// refuse the name (bytes from the registry).
pub fn to_json(g: &Game) -> Res<(J, bool)> {
    let mut d = Dict::new();
    let (name, ok) = match &g.name {
        Name::J(j) => (j.clone(), true),
        Name::Bytes(_) => (J::Null, false),
    };
    d.set(js("name"), name);
    d.set(js("folder"), js(&g.folder));
    d.set(js("exe"), opt(&g.exe));
    d.set(js("bitness"), g.bitness.clone());
    d.set(js("api"), g.api.clone());
    d.set(js("api_why"), g.api_why.clone());
    d.set(js("api_detected"), g.api_detected.clone());
    d.set(js("source"), g.source.clone());
    d.set(js("candidates"), J::List(g.candidates.iter().map(|c| js(c)).collect()));
    d.set(js("error"), g.error.clone());
    d.set(js("exe_warning"), g.exe_warning.clone());
    d.set(js("install_root"), opt(&g.install_root));
    d.set(js("kind"), g.kind.clone());
    d.set(js("stamp"), stamp_j(&stamp(g)?));
    Ok((J::Dict(d), ok))
}

fn attr() -> PyErr {
    PyErr::new("AttributeError", "object has no attribute 'get'")
}

fn dict(v: &J) -> Res<&Dict> {
    match v {
        J::Dict(d) => Ok(d),
        _ => Err(attr()),
    }
}

fn get<'a>(d: &'a Dict, k: &str) -> &'a J {
    static NONE: J = J::Null;
    d.get_str(k).unwrap_or(&NONE)
}

fn index<'a>(d: &'a Dict, k: &str) -> Res<&'a J> {
    d.get_str(k).ok_or_else(|| PyErr::new("KeyError", dlss5_core::py::repr::repr_str(k)))
}

fn path_of(v: &J) -> Res<String> {
    match v {
        J::Str(s) => Ok(pp::pathlib_str(s)),
        _ => Err(type_error("argument should be a str or an os.PathLike object")),
    }
}

fn or(v: &J, d: &str) -> J {
    if v.truthy() {
        v.clone()
    } else {
        js(d)
    }
}

/// list(v) / tuple(v) of a JSON value.
fn listed(v: &J) -> Res<Vec<J>> {
    pyjson::iter_j(v)
}

/// The Game a library.json entry describes.
pub fn from_json(d: &J) -> Res<Game> {
    let d = dict(d)?;
    let exe = if get(d, "exe").truthy() { Some(path_of(index(d, "exe")?)?) } else { None };
    let name = index(d, "name")?.clone();
    let folder = path_of(index(d, "folder")?)?;
    let mut g = Game::new(Name::J(name), &folder, "Manual");
    g.exe = exe.clone();
    g.bitness = get(d, "bitness").clone();
    g.api = or(get(d, "api"), "?");
    g.api_why = or(get(d, "api_why"), "");
    g.api_detected = or(get(d, "api_detected"), "");
    g.source = or(get(d, "source"), "Manual");
    let cands = get(d, "candidates");
    let cands = if cands.truthy() { listed(cands)? } else { Vec::new() };
    g.candidates = cands.iter().map(path_of).collect::<Res<Vec<_>>>()?;
    g.error = or(get(d, "error"), "");
    g.exe_warning = or(get(d, "exe_warning"), "");
    g.install_root = if get(d, "install_root").truthy() { Some(path_of(index(d, "install_root")?)?) } else { None };
    g.kind = or(get(d, "kind"), "game");
    if g.exe_warning.truthy() {
        g.bitness = match games::bitness_override(&g.folder)? {
            Some(b) => J::Int(PyInt::from_i64(b)),
            None => J::Null,
        };
        g.api = or(&g.api_detected, "?");
    }
    // A graphics API set by hand lives in the settings, not in the library,
    // and it has to win here exactly as it wins in games.enrich(): a cached
    // game that came back with its DETECTED renderer would be installed for
    // the wrong one, which is the fault that dropdown exists to fix (#24,
    // #66, #70).
    let forced = games::api_override(&g.folder);
    if !forced.is_empty() {
        g.api = J::Str(forced);
        g.api_why = J::Str(format!("set by hand (detected {})", pyjson::py_str(&or(&g.api_detected, "?"))));
    }
    // An emulator profile is a live object with its own config paths; it is
    // not written out, it is found again from the executable.
    if let Some(e) = &exe {
        g.emu = emulators::profile_for(e);
    }
    Ok(g)
}

fn key(g: &Game) -> String {
    format!("{}\x00{}", g.folder, g.exe.as_deref().unwrap_or("None"))
}

/// A compatibility row: the row's tuple, or False.
pub type Rows = Vec<((String, String), J)>;

#[cfg(windows)]
fn thread_ident() -> u32 {
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

#[cfg(not(windows))]
fn thread_ident() -> u32 {
    0
}

fn save_inner(all_games: &[Game], rows: &Rows, version: &str, sm: &J) -> Res<()> {
    let mut gs = Vec::new();
    let mut bytes_name = false;
    for g in all_games {
        let (j, ok) = to_json(g)?;
        bytes_name |= !ok;
        gs.push(j);
    }
    // The row keys are (folder, exe) tuples; JSON has string keys.
    let mut rd = Dict::new();
    for ((f, e), r) in rows {
        let v = if matches!(r, J::Bool(false)) { J::Bool(false) } else { J::List(listed(r)?) };
        rd.set(J::Str(format!("{f}\x00{e}")), v);
    }
    let mut data = Dict::new();
    data.set(js("schema"), J::Int(PyInt::from_i64(SCHEMA)));
    data.set(js("app_version"), js(version));
    data.set(js("sm"), sm.clone());
    data.set(js("games"), J::List(gs));
    data.set(js("rows"), J::Dict(rd));
    let f = file();
    let parent = pp::parent(&f);
    std::fs::create_dir_all(&parent).map_err(|e| PyErr::io(&e, Some(std::path::Path::new(&parent))))?;
    let stem = {
        let n = pp::name(&f);
        match n.rfind('.') {
            Some(i) if i > 0 => n[..i].to_string(),
            _ => n,
        }
    };
    let tmp = pp::pjoin(&parent, &format!("{stem}.{}-{}.tmp", std::process::id(), thread_ident()));
    let r = (|| -> Res<()> {
        if bytes_name {
            return Err(type_error("Object of type bytes is not JSON serializable"));
        }
        let text = pyjson::dumps(&J::Dict(data), None, true).map_err(|c| PyErr::new(c, ""))?;
        pyfs::write_bytes(&tmp, text.replace('\n', "\r\n").as_bytes())?;
        pyfs::replace(&tmp, &f)
    })();
    // A write that failed half way (a full drive, #148) left its .tmp
    // behind on every save, taking more of the space it lacked.
    if pyfs::exists(&tmp).unwrap_or(false) {
        let _ = pyfs::unlink(&tmp);
    }
    r
}

/// Write the library and its compatibility rows. Never raises.
pub fn save(all_games: &[Game], rows: &Rows, version: &str, sm: &J) {
    if let Err(e) = save_inner(all_games, rows, version, sm) {
        if dlss5_net::net::is_disk_full(Some(&e)) {
            hooks::log("the library cache was not saved: the drive is full", "warn");
        } else {
            hooks::log_exc("saving the library cache", &e);
        }
    }
}

/// stamp == [list(x) if x else None for x in recorded]
fn same_stamp(now: &[Stamp], recorded: &J) -> Res<bool> {
    let rec = if recorded.truthy() { listed(recorded)? } else { Vec::new() };
    let mut want = Vec::new();
    for x in &rec {
        want.push(if x.truthy() { Some(listed(x)?) } else { None });
    }
    if want.len() != now.len() {
        return Ok(false);
    }
    for (a, b) in now.iter().zip(&want) {
        let ok = match (a, b) {
            (None, None) => true,
            (Some((t, n)), Some(v)) => {
                v.len() == 2
                    && pyjson::py_eq(&J::Int(PyInt::from_i64(*t)), &v[0])
                    && pyjson::py_eq(&J::Int(PyInt::from_digits(false, &n.to_string())), &v[1])
            }
            _ => false,
        };
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}

/// (games, rows, ids of the changed games)
pub type Loaded = (Vec<Game>, Rows, Vec<u64>);

fn load_inner(data: &Dict) -> Res<Option<Loaded>> {
    let mut out: Vec<Game> = Vec::new();
    let mut rows: Rows = Vec::new();
    let mut changed: Vec<u64> = Vec::new();
    let raw = get(data, "rows");
    let raw = if raw.truthy() { raw.clone() } else { J::Dict(Dict::new()) };
    let gl = get(data, "games");
    let entries = if gl.truthy() { listed(gl)? } else { Vec::new() };
    for d in &entries {
        let g = from_json(d)?;
        if !pyfs::exists(&g.folder)? {
            continue; // the game (or its drive) is gone
        }
        // Protection can change without an EXE timestamp change; also
        // recheck manual metadata rather than reuse a compatibility row.
        let is_changed = g.exe_warning.truthy() || {
            let now = stamp(&g)?;
            let rec = match d {
                J::Dict(dd) => get(dd, "stamp").clone(),
                _ => J::Null,
            };
            !same_stamp(&now, &rec)?
        };
        let id = g.id;
        let k = key(&g);
        let rk = (g.folder.clone(), g.exe.clone().unwrap_or_else(|| "None".into()));
        out.push(g);
        if is_changed {
            changed.push(id); // changed on disk: read it again
            continue;
        }
        let r = dict(&raw)?.get_str(&k).cloned();
        if let Some(r) = r {
            if !matches!(r, J::Null) {
                let v = if matches!(r, J::Bool(false)) { J::Bool(false) } else { J::List(listed(&r)?) };
                match rows.iter_mut().find(|(x, _)| *x == rk) {
                    Some(e) => e.1 = v,
                    None => rows.push((rk, v)),
                }
            }
        }
    }
    // One entry per executable here too: a folder picked by hand is saved
    // beside the store's entry for the same game.
    let out = games::same_exe_once(out)?;
    let changed: Vec<u64> = changed.into_iter().filter(|id| out.iter().any(|k| k.id == *id)).collect();
    Ok(if out.is_empty() { None } else { Some((out, rows, changed)) })
}

/// The library as it was last seen: (games, rows, changed).
///
/// `changed` holds the games whose folder or executable is not what it was.
/// Their cached row is left out AND they are handed back for a fresh read -
/// a game that switched renderer in an update would otherwise be installed
/// for the old one, which is the very mistake the cache is version-gated to
/// avoid.
pub fn load(version: &str, sm: &J) -> Option<Loaded> {
    let text = match pyos::read_text(std::path::Path::new(&file())) {
        Ok(Text::Ok(t)) => t,
        _ => return None,
    };
    let Ok(data) = pyjson::loads(&text) else { return None };
    let J::Dict(data) = &data else { return None };
    if !pyjson::py_eq(get(data, "schema"), &J::Int(PyInt::from_i64(SCHEMA))) {
        return None;
    }
    // The compatibility columns are read against the card that is in the
    // machine, so a different one has to be looked at again.
    if !pyjson::py_eq(get(data, "app_version"), &js(version)) || !pyjson::py_eq(get(data, "sm"), sm) {
        return None;
    }
    match load_inner(data) {
        Ok(v) => v,
        Err(e) => {
            hooks::log_exc("reading the library cache", &e);
            None
        }
    }
}

/// Drop the cache - the next launch scans from scratch.
pub fn forget() {
    let _ = pyfs::unlink(&file());
}
