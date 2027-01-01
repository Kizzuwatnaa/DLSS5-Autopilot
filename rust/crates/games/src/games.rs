//! Finding installed games: Steam, Epic, GOG, EA, Ubisoft, Battle.net, Xbox,
//! Rockstar, Amazon, itch, Heroic, plain folders and emulators. A port of
//! core/games.py.
//!
//! Nothing is executed; library files are read and executable headers
//! inspected. Scanning is entirely local - no network access.
//!
//! A store's record is somebody else's file: a name read out of the
//! registry or a manifest can be any value, and the fields library.json
//! hands back can be too, so those fields hold the Python value (J) the
//! Python would hold.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use dlss5_core::pe;
use dlss5_core::py::chars::{decimal, decimal_class, SPACE_CLASS};
use dlss5_core::py::err::PyErr;
pub use dlss5_core::py::path::relative_to;
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::py::os::{self as pyos, Text};
use dlss5_core::winreg::RegVal;
use regex::Regex;

use crate::emulators::{self, Profile};
use crate::hooks::{self, log, Hive};
use dlss5_core::py::err::PyResult as Res;
use dlss5_core::py::{fs as pyfs, path as pp};

// If a game folder contains one of these, we have already installed there.
// Any of these next to the executable means we (or an older release of this
// tool) have installed here. The bridge and native routes leave no feeder
// add-on, so the manifest name is part of the check.
pub const MARKER_FILES: &[&str] = &[
    "dlss5-feed.addon64", "dlss5-feed.addon32", "dlss5-feed-helper.addon64",
    "dlss5-bridge.addon64", "dlss5-autopilot.json",
    "dlss5kur-kurulum.json", "dlss5-installer.json",
];

// What to tell someone whose Xbox / Game Pass folder cannot be written to.
// One sentence, shared with the installer so both places say the same thing.
pub const XBOX_HINT: &str = "Windows does not let anything write into this Xbox / Game Pass \
folder. Only games whose publisher allows modding have 'Enable \
mods' (or 'Manage > Files > Browse') in the Xbox app; if yours \
has it, turn it on and press rescan. If it does not - Microsoft \
Flight Simulator, most Store titles - no tool can change this \
folder, and the Steam version of the game is the one that can \
be set up.";
// A protected executable is a different thing from a locked folder (#157,
// Forza Horizon 6): the exe cannot be opened, the folder beside it can be
// written. What is lost is what the exe would have told us.
pub const XBOX_EXE_HINT: &str = "Windows protects this Xbox game's executable, so the tool \
cannot read it. Choose 64-bit or 32-bit in the game's \
details (almost every Game Pass game is 64-bit) and check \
the graphics API there - that guess comes from the files \
beside the game, not from the game itself.";
// The same unreadable exe outside a store folder (#897: a Game Pass library on
// another drive). The Xbox wording would send somebody to an app that has
// nothing to do with their game, so it says the same without it.
pub const EXE_PROTECTED_HINT: &str = "Windows does not let the tool read this game's \
executable. Choose 64-bit or 32-bit in the game's \
details and check the graphics API there - that guess \
comes from the files beside the game, not from the \
game itself.";
// ...and in the game's settings, where the choice has already been made.
pub const XBOX_EXE_CHOSEN: &str = "Windows protects this executable: the architecture is \
the one chosen in the game's settings, and the graphics API is \
chosen there or guessed from the files beside the game - \
neither is read from the game.";

// Folder names Windows keeps under its own ownership for store games. Exact
// segment match on purpose: ModifiableWindowsApps is the one that IS meant
// to be touched and must not be caught by a substring test.
const LOCKED_STORE_DIRS: &[&str] = &["xboxgames", "windowsapps"];

// Folders the Xbox app keeps beside the games. GameSave holds cloud saves in
// empty container directories and Minecraft Launcher is a launcher with a
// large runtime tree: both are unscannable, neither is a game (issue #8).
pub const XBOX_NOT_GAMES: &[&str] = &["gamesave", "minecraft launcher"];

// Folder names that say nothing about the game: "bin" was the name a report
// came in under (issue #17, World War Z lives in <game>\bin).
// Only names that are unmistakably a binaries folder: "Game", "Content" or
// "Engine" can be a real game's own folder, and walking past them would
// have named a Steam title "common".
pub const GENERIC_DIRS: &[&str] = &[
    "bin", "bin64", "binaries", "win64", "win32", "x64", "x86",
    "retail", "shipping", "release", "system", "exe", "executable",
    "bin32", "x86_64", "bin_x64", "bin_x86",
];

pub const APIS: &[&str] = &["DX8", "DX9", "DX10", "DX11", "DX12", "Vulkan", "OpenGL"];

fn js(s: &str) -> J {
    J::Str(s.to_string())
}

fn jstr(v: &J) -> String {
    pyjson::py_str(v)
}

// ------------------------------------------------------------------ names

/// A game's name: a str, or whatever value a store's record held there.
#[derive(Clone, Debug)]
pub enum Name {
    J(J),
    Bytes(Vec<u8>),
}

impl Name {
    pub fn s(v: &str) -> Name {
        Name::J(js(v))
    }

    pub fn from_reg(v: RegVal) -> Name {
        match v {
            RegVal::Sz(s) => Name::J(J::Str(s)),
            RegVal::Int(n) => Name::J(J::Int(PyInt::from_digits(false, &n.to_string()))),
            RegVal::Multi(v) => Name::J(J::List(v.into_iter().map(J::Str).collect())),
            RegVal::Bytes(b) => Name::Bytes(b),
            RegVal::Null => Name::J(J::Null),
        }
    }

    /// str(name)
    pub fn py_str(&self) -> String {
        match self {
            Name::J(j) => jstr(j),
            Name::Bytes(b) => dlss5_core::py::repr::repr_bytes(b),
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Name::J(J::Str(s)) => Some(s),
            _ => None,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Name::J(j) => j.truthy(),
            Name::Bytes(b) => !b.is_empty(),
        }
    }

    fn py_eq(&self, o: &Name) -> bool {
        match (self, o) {
            (Name::J(a), Name::J(b)) => pyjson::py_eq(a, b),
            (Name::Bytes(a), Name::Bytes(b)) => a == b,
            _ => false,
        }
    }
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.py_str())
    }
}

// ------------------------------------------------------------------- Game

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct Game {
    /// Python's object identity (`is`), which a few callers test.
    pub id: u64,
    pub name: Name,
    /// the game's root folder
    pub folder: String,
    /// chosen executable
    pub exe: Option<String>,
    /// 32 / 64 / None
    pub bitness: J,
    pub api: J,
    pub api_why: J,
    /// what the executable said, before any override
    pub api_detected: J,
    /// Steam / Epic / GOG / Emulator / Manual
    pub source: J,
    pub candidates: Vec<String>,
    pub error: J,
    pub emu: Option<&'static Profile>,
    /// folder an earlier install wrote to
    pub install_root: Option<String>,
    /// "game" or "video" (a player, no depth)
    pub kind: J,
    /// protected Xbox EXE; not a write-access verdict
    pub exe_warning: J,
}

fn opt_eq(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => pp::eq(x, y),
        (None, None) => true,
        _ => false,
    }
}

impl Game {
    pub fn new(name: Name, folder: &str, source: &str) -> Game {
        Game {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            name,
            folder: folder.to_string(),
            exe: None,
            bitness: J::Null,
            api: js("?"),
            api_why: js(""),
            api_detected: js(""),
            source: js(source),
            candidates: Vec::new(),
            error: js(""),
            emu: None,
            install_root: None,
            kind: js("game"),
            exe_warning: js(""),
        }
    }

    /// The dataclass's ==: every field, in order.
    pub fn py_eq(&self, o: &Game) -> bool {
        self.name.py_eq(&o.name)
            && pp::eq(&self.folder, &o.folder)
            && opt_eq(&self.exe, &o.exe)
            && pyjson::py_eq(&self.bitness, &o.bitness)
            && pyjson::py_eq(&self.api, &o.api)
            && pyjson::py_eq(&self.api_why, &o.api_why)
            && pyjson::py_eq(&self.api_detected, &o.api_detected)
            && pyjson::py_eq(&self.source, &o.source)
            && self.candidates.len() == o.candidates.len()
            && self.candidates.iter().zip(&o.candidates).all(|(a, b)| pp::eq(a, b))
            && pyjson::py_eq(&self.error, &o.error)
            && self.emu.map(|p| p.key) == o.emu.map(|p| p.key)
            && opt_eq(&self.install_root, &o.install_root)
            && pyjson::py_eq(&self.kind, &o.kind)
            && pyjson::py_eq(&self.exe_warning, &o.exe_warning)
    }

    fn source_is(&self, s: &str) -> bool {
        self.source.as_str() == Some(s)
    }

    /// Where files go: next to the executable.
    ///
    /// In many games the exe is not in the root (e.g. Kingdom Come 2 ->
    /// Bin\Win64MasterMasterSteamPGO\KingdomCome.exe). The ReShade proxy must
    /// sit beside the executable or it is never loaded. Once an install has
    /// happened, the folder it wrote to wins - see `adopt_previous_install`.
    pub fn install_dir(&self) -> String {
        if let Some(r) = &self.install_root {
            return r.clone();
        }
        match &self.exe {
            Some(e) => pp::parent(e),
            None => self.folder.clone(),
        }
    }

    /// Has this tool (or an older release of it) set this folder up?
    ///
    /// The install record is the real answer. An add-on file alone is not:
    /// a Downloads folder full of components someone fetched by hand used
    /// to show as "installed" - so a loose add-on only counts when a loader
    /// (ReShade's proxy, a Vulkan layer install, or OptiScaler) sits beside
    /// it.
    pub fn installed(&self) -> Res<bool> {
        let d = self.install_dir();
        for m in MARKER_FILES.iter().filter(|m| m.ends_with(".json")) {
            let p = pp::pjoin(&d, m);
            if pyfs::is_file(&p)? && !rolled_back(&p) {
                return Ok(true);
            }
        }
        let mut loose = false;
        for m in MARKER_FILES.iter().filter(|m| !m.ends_with(".json")) {
            if pyfs::is_file(&pp::pjoin(&d, m))? {
                loose = true;
                break;
            }
        }
        if !loose {
            return Ok(false);
        }
        for n in ["dxgi.dll", "d3d11.dll", "d3d12.dll", "d3d9.dll", "d3d10.dll", "opengl32.dll", "winmm.dll",
                  "version.dll", "dbghelp.dll", "ReShade.ini", "OptiScaler.ini"] {
            if pyfs::is_file(&pp::pjoin(&d, n))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn bit_label(&self) -> String {
        if self.bitness.truthy() {
            format!("{}-bit", jstr(&self.bitness))
        } else {
            "?".into()
        }
    }
}

// ------------------------------------------------------------- the record

type RolledKey = (String, u64, u64);

fn rolled_cache() -> &'static Mutex<HashMap<RolledKey, bool>> {
    static C: OnceLock<Mutex<HashMap<RolledKey, bool>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(windows)]
fn mtime_ns(m: &std::fs::Metadata) -> u64 {
    use std::os::windows::fs::MetadataExt;
    m.last_write_time()
}

#[cfg(not(windows))]
fn mtime_ns(m: &std::fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0)
}

/// A record a failed fresh install left holding only its reason (2.0.6).
///
/// Nothing of that install is in the folder, so it is not an install: the
/// library showed "play" and "uninstall" over a folder the rollback had
/// already put back. Cached on the file's time - the library asks for
/// every game on every refresh.
fn rolled_back(record: &str) -> bool {
    let Ok(st) = std::fs::metadata(record) else { return false };
    let key = (record.to_string(), mtime_ns(&st), st.len());
    if let Some(v) = rolled_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return *v;
    }
    // A record is written by older builds too: any shape it has must
    // read as "installed", never raise out of the library (gate 2.0.7).
    let v = (|| -> Option<bool> {
        let Ok(Text::Ok(t)) = pyos::read_text(std::path::Path::new(record)) else { return None };
        let data = pyjson::loads(&t).ok()?;
        let J::Dict(d) = &data else { return Some(false) };
        let notes = d.get_str("notes");
        let has_note = match notes {
            Some(J::List(l)) => l.iter().any(|x| x.as_str() == Some(dlss5_net::net::ROLLED_BACK_NOTE)),
            _ => false,
        };
        if !has_note {
            return Some(false);
        }
        let files = d.get_str("files").map(J::truthy).unwrap_or(false)
            || d.get_str("dosyalar").map(J::truthy).unwrap_or(false);
        Some(!files)
    })()
    .unwrap_or(false);
    rolled_cache().lock().unwrap_or_else(|e| e.into_inner()).insert(key, v);
    v
}

/// Is this path inside C:\XboxGames or a WindowsApps folder?
///
/// Says nothing about read or write access; callers must probe separately.
pub fn is_locked_store_path(path: &str) -> bool {
    pp::parts(path).iter().any(|p| LOCKED_STORE_DIRS.contains(&p.to_lowercase().as_str()))
}

/// Warn about EXE protection without inferring directory write access.
fn xbox_locked(g: &mut Game) -> bool {
    // Any folder, not only C:\XboxGames and WindowsApps: a Game Pass library
    // on another drive has a name of the person's choosing, and its protected
    // exe was refused as "Cannot read ... Errno 13" with no way to choose the
    // architecture (#897).
    let Some(exe) = g.exe.clone() else { return false };
    match pyfs::open_rb(&exe) {
        Err(e) if e.cls == "PermissionError" => {
            let hint = if is_locked_store_path(&exe) { XBOX_EXE_HINT } else { EXE_PROTECTED_HINT };
            g.exe_warning = js(hint);
            log(&format!("{}: {} is protected - {}", g.name, exe, hint), "info");
            true
        }
        _ => false,
    }
}

// ---------------------------------------------------------------- Steam

/// FIXED (games-path): a store record's install path, or None to skip that
/// one record. core/ raised TypeError on a value that is not a str (every
/// game of that store was dropped) and turned "" (or any relative path)
/// into a folder under the current directory, which was then listed as a
/// game. A store records absolute paths (ntpath.isabs, 3.13: a drive and a
/// root, or UNC).
fn store_path(v: RegVal) -> Option<String> {
    match v {
        RegVal::Sz(s) if pp::isabs(&s) => Some(pp::pathlib_str(&s)),
        _ => None,
    }
}

/// The same for a path out of a store's JSON record.
fn store_json_path(v: &J) -> Option<String> {
    match v {
        J::Str(s) if pp::isabs(s) => Some(pp::pathlib_str(s)),
        _ => None,
    }
}

/// FIXED (games-name, HIGH): a store's name that is not text (a GOG
/// gameName stored as a DWORD, multi-string or binary, a numeric Epic
/// DisplayName, a non-text Heroic title) is replaced by the folder's name.
/// core/ kept it, and the sort at the end of scan_all/quick_scan raised -
/// the whole library disappeared.
fn store_name(n: Name, folder: &str) -> Name {
    if n.as_str().is_some() { n } else { Name::s(&pp::name(folder)) }
}

#[cfg(windows)]
fn steam_from_registry() -> Option<String> {
    for (h, key) in [(Hive::Cu, r"Software\Valve\Steam"), (Hive::Lm, r"SOFTWARE\WOW6432Node\Valve\Steam")] {
        let Ok(k) = hooks::open_root(h, key) else { continue };
        for val in ["SteamPath", "InstallPath"] {
            let Some(v) = hooks::value(&k, val) else { continue };
            // FIXED (games-path): anything but a non-empty str is skipped and
            // the next value tried; core/'s TypeError gave up on the whole
            // registry (HKLM InstallPath included), and "" was the cwd.
            let Some(p) = store_path(v) else { continue };
            if let Ok(true) = pyfs::is_dir(&p) {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn steam_from_registry() -> Option<String> {
    None
}

pub fn steam_root() -> Res<Option<String>> {
    if let Some(p) = steam_from_registry() {
        return Ok(Some(p));
    }
    for guess in [r"C:\Program Files (x86)\Steam", r"C:\Program Files\Steam"] {
        let g = hooks::fixed(guess);
        if pyfs::is_dir(&g)? {
            return Ok(Some(g));
        }
    }
    Ok(None)
}

fn rx(pat: &str) -> Regex {
    Regex::new(&pat.replace("\\s", &format!("[{SPACE_CLASS}]")).replace("\\d", &format!("[{}]", decimal_class())))
        .unwrap()
}

struct Rx {
    path: Regex,
    name: Regex,
    installdir: Regex,
    state: Regex,
}

fn res() -> &'static Rx {
    static R: OnceLock<Rx> = OnceLock::new();
    R.get_or_init(|| Rx {
        path: rx(r#""path"\s*"([^"]+)""#),
        name: rx(r#""name"\s*"([^"]+)""#),
        installdir: rx(r#""installdir"\s*"([^"]+)""#),
        state: rx(r#""StateFlags"\s*"(\d+)""#),
    })
}

pub fn steam_libraries(root: &str) -> Res<Vec<String>> {
    let mut libs = vec![root.to_string()];
    let vdf = pp::pjoin(&pp::pjoin(root, "steamapps"), "libraryfolders.vdf");
    let Ok(text) = pyos::read_text_replace(std::path::Path::new(&vdf)) else { return Ok(libs) };
    for m in res().path.captures_iter(&text) {
        let p = pp::pathlib_str(&m[1].replace("\\\\", "\\"));
        if pyfs::isdir_quiet(&p) && !libs.iter().any(|l| pp::eq(l, &p)) {
            libs.push(p);
        }
    }
    Ok(libs)
}

/// bool(int(digits) & 4), with int()'s limit on the digits.
/// FIXED (games-flags): no 4300-digit limit; core/'s int() raised
/// ValueError on a longer StateFlags and every Steam game was lost.
fn flag4(digits: &str) -> Res<bool> {
    let ds: Vec<u32> = digits.chars().filter_map(decimal).collect();
    // 1000 is a multiple of 8, so the last three digits decide bit 2
    let tail = ds.iter().rev().take(3).rev().fold(0u32, |a, d| a * 10 + d);
    Ok(tail & 4 != 0)
}

pub fn steam_at(root: Option<String>) -> Res<Vec<Game>> {
    let Some(root) = root else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for lib in steam_libraries(&root)? {
        let apps = pp::pjoin(&lib, "steamapps");
        let common = pp::pjoin(&apps, "common");
        if !pyfs::isdir_quiet(&common) {
            continue;
        }
        // appmanifest files carry the real display name
        let mut names: Vec<(String, String)> = Vec::new();
        // Steam deletes a game's appmanifest when it is uninstalled and
        // leaves the folder behind - saves, shader caches, config, sometimes
        // nothing at all. On this machine that is 29 of 32 folders in one
        // library, and every one of them used to be listed as a game the
        // tool could install into. A manifest is the only cheap proof that
        // the game is actually there.
        let mut installed: Vec<String> = Vec::new();
        for acf in pyfs::glob(&apps, "appmanifest_*.acf") {
            // One unreadable manifest used to abort the whole loop, and now
            // that the set decides what is shown, a file Steam happened to be
            // rewriting would have hidden every game after it.
            let Ok(t) = pyos::read_text_replace(std::path::Path::new(&acf)) else { continue };
            let r = res();
            let nm = r.name.captures(&t).map(|c| c[1].to_string());
            let d = r.installdir.captures(&t).map(|c| c[1].to_string());
            // StateFlags carries 4 when the game is fully installed. One
            // that is queued or still downloading has a manifest and a
            // folder - Battlefield 6 sat in the list as an empty folder with
            // StateFlags 1042 - and there is nothing to install into until
            // it is finished.
            let done = match r.state.captures(&t) {
                Some(c) => flag4(&c[1])?,
                None => true,
            };
            if let (Some(d), true) = (&d, done) {
                installed.push(d.to_lowercase());
            }
            if let (Some(nm), Some(d)) = (nm, d) {
                let k = d.to_lowercase();
                match names.iter_mut().find(|(x, _)| *x == k) {
                    Some(e) => e.1 = nm,
                    None => names.push((k, nm)),
                }
            }
        }
        let folders = (|| -> Res<Vec<String>> {
            let mut v = Vec::new();
            for p in pyfs::iterdir(&common)? {
                if pyfs::is_dir(&p)? {
                    v.push(p);
                }
            }
            Ok(v)
        })();
        let Ok(folders) = folders else { continue };
        for f in folders {
            let rp = pp::key(&pyfs::resolve(&f)?);
            if seen.contains(&rp) {
                continue;
            }
            seen.push(rp);
            // No manifest: believe the folder only if it still has an
            // executable of its own at the top level. That keeps a game
            // whose manifest is missing for some other reason, and drops the
            // leftovers, without walking into anything.
            // ...and never hide a folder this tool has installed into, even
            // when the game itself is gone: that is the one place someone
            // needs the entry, to press uninstall and get the leftovers out.
            let low = pp::name(&f).to_lowercase();
            if !installed.contains(&low) && !has_exe(&f, 400) && !marked(&f) {
                continue;
            }
            let name = names.iter().find(|(k, _)| *k == low).map(|(_, n)| n.clone()).unwrap_or_else(|| pp::name(&f));
            out.push(Game::new(Name::s(&name), &f, "Steam"));
        }
    }
    Ok(out)
}

pub fn scan_steam() -> Res<Vec<Game>> {
    steam_at(steam_root()?)
}

/// Is there an .exe directly in this folder? One listing, capped.
pub fn has_exe(folder: &str, limit: usize) -> bool {
    match pyfs::scandir_files(folder) {
        Ok(es) => {
            for (i, (n, is_file)) in es.iter().enumerate() {
                if i >= limit {
                    return true; // a folder this full is not a leftover
                }
                if n.to_lowercase().ends_with(".exe") && *is_file {
                    return true;
                }
            }
            false
        }
        Err(_) => true, // unreadable: leave it in the list
    }
}

// ---------------------------------------------------------------- Epic

fn attr_err() -> PyErr {
    PyErr::new("AttributeError", "object has no attribute 'get'")
}

fn dict_of(v: &J) -> Res<&Dict> {
    match v {
        J::Dict(d) => Ok(d),
        _ => Err(attr_err()),
    }
}

fn get<'a>(d: &'a Dict, k: &str) -> &'a J {
    static NONE: J = J::Null;
    d.get_str(k).unwrap_or(&NONE)
}

/// json.loads(text): Ok(None) for a JSONDecodeError, Err for RecursionError.
fn loads(text: &str) -> Res<Option<J>> {
    match pyjson::loads(text) {
        Ok(v) => Ok(Some(v)),
        Err(pyjson::LoadErr::Value) => Ok(None),
        Err(pyjson::LoadErr::Recursion) => Err(pyjson::recursion_err(text)),
    }
}

/// Epic's installed games: the classic launcher, then the new one.
pub fn scan_epic() -> Res<Vec<Game>> {
    let mut out = scan_epic_items()?;
    out.extend(scan_eglv2()?);
    Ok(out)
}

/// The new Epic Games Launcher ("Early Preview", 0.115, from October 2026)
/// is installed per user and moves the games to %USERPROFILE%\Epic Games.
/// It writes no .item manifests at all: every Epic game vanished from the
/// library without an error (BoilR #641, steam-epic-games #26,
/// Optiscaler-Client #134 - added there in 1.0.9). Its install list is
/// %LOCALAPPDATA%\com.epicgames.eglv2\installations.jsonl, an append-only
/// log: a header line, then one line per state change of an install. The
/// last line of an installationId is its current state; an install still
/// running has complete:false. There is no display name in it.
pub const EGLV2_DIR: &str = "com.epicgames.eglv2";

pub fn scan_eglv2() -> Res<Vec<Game>> {
    let la = match std::env::var("LOCALAPPDATA") {
        Ok(v) if !v.is_empty() => v,
        _ => return Ok(Vec::new()),
    };
    let p = pp::pjoin(&pp::pjoin(&pp::pathlib_str(&la), EGLV2_DIR), "installations.jsonl");
    if !pyfs::is_file(&p)? {
        return Ok(Vec::new());
    }
    let Ok(text) = pyos::read_text_replace(std::path::Path::new(&p)) else { return Ok(Vec::new()) };
    // dict order: a later line for an id replaces the value in place
    let mut latest: Vec<(String, Dict)> = Vec::new();
    for line in dlss5_core::py::splitlines(&text) {
        // A preview format, written by another program: a line that does
        // not parse is skipped, never the whole list.
        let Ok(J::Dict(d)) = pyjson::loads(line) else { continue };
        let (J::Str(iid), J::Str(_)) = (get(&d, "installationId"), get(&d, "dir")) else { continue };
        let iid = iid.clone();
        match latest.iter_mut().find(|(k, _)| *k == iid) {
            Some(slot) => slot.1 = d,
            None => latest.push((iid, d)),
        }
    }
    let mut out = Vec::new();
    for (_, d) in &latest {
        if !matches!(get(d, "complete"), J::Bool(true)) {
            continue;
        }
        let Some(locp) = store_json_path(get(d, "dir")) else { continue };
        if !pyfs::is_dir(&locp)? {
            continue;
        }
        let mut g = Game::new(Name::s(&pp::name(&locp)), &locp, "Epic");
        if let J::Str(l) = get(d, "launchExecutable") {
            if !l.is_empty() {
                let cand = pp::pjoin(&locp, l);
                if pyfs::is_file(&cand)? {
                    g.exe = Some(cand);
                }
            }
        }
        out.push(g);
    }
    Ok(out)
}

/// The classic launcher's .item manifests.
pub fn scan_epic_items() -> Res<Vec<Game>> {
    let pd = std::env::var("PROGRAMDATA").unwrap_or_else(|_| r"C:\ProgramData".into());
    let man = ["Epic", "EpicGamesLauncher", "Data", "Manifests"].iter().fold(pp::pathlib_str(&pd), |a, b| pp::pjoin(&a, b));
    if !pyfs::is_dir(&man)? {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for item in pyfs::glob(&man, "*.item") {
        let Ok(t) = pyos::read_text_replace(std::path::Path::new(&item)) else { continue };
        // FIXED (games-epic): one .item that is not a JSON object, or is
        // nested too deep, is skipped; core/ raised and hid every Epic game.
        let Ok(Some(v)) = loads(&t) else { continue };
        let J::Dict(d) = &v else { continue };
        // Epic also registers engine plugins, content packs and Unreal
        // Engine itself. A plugin's InstallLocation can be the entire engine
        // tree (Quixel Bridge), which is both a false game and a huge scan.
        // Older manifests without these flags still get inspected.
        if matches!(get(d, "bIsApplication"), J::Bool(false)) || matches!(get(d, "bIsExecutable"), J::Bool(false)) {
            continue;
        }
        let loc = get(d, "InstallLocation");
        if !loc.truthy() {
            continue;
        }
        let Some(locp) = store_json_path(loc) else { continue };
        if !pyfs::is_dir(&locp)? {
            continue;
        }
        let dn = get(d, "DisplayName");
        let name = if dn.truthy() { Name::J(dn.clone()) } else { Name::s(&pp::name(&locp)) };
        let mut g = Game::new(store_name(name, &locp), &locp, "Epic");
        // FIXED (games-path): a LaunchExecutable that is not a str is no
        // executable; core/ raised TypeError and lost every Epic game.
        if let J::Str(l) = get(d, "LaunchExecutable") {
            if !l.is_empty() {
                let cand = pp::pjoin(&locp, l);
                if pyfs::is_file(&cand)? {
                    g.exe = Some(cand);
                }
            }
        }
        out.push(g);
    }
    Ok(out)
}

// ---------------------------------------------------------------- GOG

#[cfg(windows)]
pub fn scan_gog() -> Res<Vec<Game>> {
    let mut out = Vec::new();
    for key in [r"SOFTWARE\WOW6432Node\GOG.com\Games", r"SOFTWARE\GOG.com\Games"] {
        let Ok(root) = hooks::open_root(Hive::Lm, key) else { continue };
        for sub in hooks::subkeys(&root) {
            let Ok(k) = hooks::open_sub(&root, &sub) else { continue };
            let Some(pv) = hooks::value(&k, "path") else { continue };
            let Some(path) = store_path(pv) else { continue };
            let Some(name) = hooks::value(&k, "gameName") else { continue };
            if let Ok(true) = pyfs::is_dir(&path) {
                out.push(Game::new(store_name(Name::from_reg(name), &path), &path, "GOG"));
            }
        }
    }
    Ok(out)
}

// ------------------------------------------------- EA / Ubisoft / Battle.net

/// Every subkey of `key` that names an install folder in `value`.
#[cfg(windows)]
fn reg_walk(h: Hive, key: &str, value: &str, name_value: &str) -> Res<Vec<Game>> {
    let mut out = Vec::new();
    let Ok(root) = hooks::open_root(h, key) else { return Ok(out) };
    for sub in hooks::subkeys(&root) {
        let Ok(k) = hooks::open_sub(&root, &sub) else { continue };
        let Some(pv) = hooks::value(&k, value) else { continue };
        let Some(p) = store_path(pv) else { continue };
        if !pyfs::is_dir(&p).unwrap_or(false) {
            continue;
        }
        let mut name = Name::s(&pp::name(&p));
        if !name_value.is_empty() {
            if let Some(v) = hooks::value(&k, name_value) {
                let v = Name::from_reg(v);
                if v.truthy() {
                    name = v;
                }
            }
        }
        out.push(Game::new(store_name(name, &p), &p, "Manual"));
    }
    Ok(out)
}

/// EA app / Origin. Battlefield and Dead Space live here, not on Steam.
#[cfg(windows)]
pub fn scan_ea() -> Res<Vec<Game>> {
    let mut out = Vec::new();
    for key in [r"SOFTWARE\WOW6432Node\Electronic Arts", r"SOFTWARE\Electronic Arts"] {
        for mut g in reg_walk(Hive::Lm, key, "Install Dir", "")? {
            g.source = js("EA");
            out.push(g);
        }
    }
    // The EA app also keeps a plain games folder.
    for guess in [r"C:\Program Files\EA Games", r"C:\Program Files (x86)\EA Games"] {
        let root = hooks::fixed(guess);
        if !pyfs::isdir_quiet(&root) {
            continue;
        }
        let Ok(items) = pyfs::iterdir(&root) else { continue };
        for f in items {
            match pyfs::is_dir(&f) {
                Ok(true) => out.push(Game::new(Name::s(&pp::name(&f)), &f, "EA")),
                Ok(false) => {}
                Err(_) => break,
            }
        }
    }
    Ok(out)
}

/// Ubisoft Connect. Far Cry, Assassin's Creed, Avatar.
#[cfg(windows)]
pub fn scan_ubisoft() -> Res<Vec<Game>> {
    let mut out = Vec::new();
    for mut g in reg_walk(Hive::Lm, r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs", "InstallDir", "")? {
        g.source = js("Ubisoft");
        out.push(g);
    }
    Ok(out)
}

/// Battle.net titles, from their uninstall entries.
#[cfg(windows)]
pub fn scan_battlenet() -> Res<Vec<Game>> {
    let mut out = Vec::new();
    let key = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    for h in [Hive::Lm, Hive::Cu] {
        let Ok(root) = hooks::open_root(h, key) else { continue };
        for sub in hooks::subkeys(&root) {
            if !sub.to_lowercase().contains("battle.net") {
                continue;
            }
            let Ok(k) = hooks::open_sub(&root, &sub) else { continue };
            let Some(lv) = hooks::value(&k, "InstallLocation") else { continue };
            let Some(loc) = store_path(lv) else { continue };
            let Some(nm) = hooks::value(&k, "DisplayName") else { continue };
            if let Ok(true) = pyfs::is_dir(&loc) {
                out.push(Game::new(store_name(Name::from_reg(nm), &loc), &loc, "Battle.net"));
            }
        }
    }
    Ok(out)
}

/// Xbox / Game Pass.
///
/// Discover the usual library folders. Executable read access is checked
/// by enrich(); directory write access is checked by installer.preflight().
pub fn scan_xbox() -> Res<Vec<Game>> {
    let mut out = Vec::new();
    let mut roots = Vec::new();
    for drive in "CDEFGH".chars() {
        roots.push(hooks::fixed(&format!("{drive}:/Program Files/ModifiableWindowsApps")));
        roots.push(hooks::fixed(&format!("{drive}:/XboxGames")));
    }
    for root in roots {
        if !pyfs::isdir_quiet(&root) {
            continue;
        }
        let Ok(items) = pyfs::iterdir(&root) else { continue };
        let r = (|| -> Res<()> {
            for f in items {
                if !pyfs::is_dir(&f)? {
                    continue;
                }
                if XBOX_NOT_GAMES.contains(&pp::name(&f).to_lowercase().as_str()) {
                    continue;
                }
                // XboxGames puts the real files one level down, in Content.
                let inner = pp::pjoin(&f, "Content");
                let folder = if pyfs::is_dir(&inner)? { inner } else { f.clone() };
                out.push(Game::new(Name::s(&pp::name(&f)), &folder, "Xbox"));
            }
            Ok(())
        })();
        let _ = r;
    }
    Ok(out)
}

// ---------------------------------------------- Rockstar / Amazon / itch / Heroic

/// Rockstar Games Launcher: GTA V, Red Dead Redemption 2 bought there.
#[cfg(windows)]
pub fn scan_rockstar() -> Res<Vec<Game>> {
    let mut out = Vec::new();
    for key in [r"SOFTWARE\WOW6432Node\Rockstar Games", r"SOFTWARE\Rockstar Games"] {
        let Ok(root) = hooks::open_root(Hive::Lm, key) else { continue };
        for sub in hooks::subkeys(&root) {
            // The launcher and Social Club register an InstallFolder of
            // their own under the same key, and are not games.
            if ["launcher", "rockstar games launcher", "rockstar games social club", "social club"]
                .contains(&sub.to_lowercase().as_str())
            {
                continue;
            }
            let Ok(k) = hooks::open_sub(&root, &sub) else { continue };
            let Some(v) = hooks::value(&k, "InstallFolder") else { continue };
            let Some(p) = store_path(v) else { continue };
            if let Ok(true) = pyfs::is_dir(&p) {
                out.push(Game::new(Name::s(&sub), &p, "Rockstar"));
            }
        }
    }
    Ok(out)
}

#[cfg(not(windows))]
mod noreg {
    use super::*;
    pub fn scan_gog() -> Res<Vec<Game>> {
        Ok(Vec::new())
    }
    pub fn scan_ea() -> Res<Vec<Game>> {
        Ok(Vec::new())
    }
    pub fn scan_ubisoft() -> Res<Vec<Game>> {
        Ok(Vec::new())
    }
    pub fn scan_battlenet() -> Res<Vec<Game>> {
        Ok(Vec::new())
    }
    pub fn scan_rockstar() -> Res<Vec<Game>> {
        Ok(Vec::new())
    }
}
#[cfg(not(windows))]
pub use noreg::*;

fn env_or(v: &str, d: &str) -> String {
    std::env::var(v).unwrap_or_else(|_| d.to_string())
}

/// Every folder in one library folder, or nothing when one listing or
/// is_dir() raises (the list comprehension raises as a whole).
fn folders_of(r: &str, source: &str) -> Vec<Game> {
    let all = (|| -> Res<Vec<Game>> {
        let mut v = Vec::new();
        for f in pyfs::iterdir(r)? {
            if pyfs::is_dir(&f)? {
                v.push(Game::new(Name::s(&pp::name(&f)), &f, source));
            }
        }
        Ok(v)
    })();
    all.unwrap_or_default()
}

/// Amazon Games keeps every title under one library folder.
pub fn scan_amazon() -> Res<Vec<Game>> {
    let mut out = Vec::new();
    let base = pp::pjoin(&pp::pjoin(&pp::pathlib_str(&env_or("LOCALAPPDATA", "")), "Amazon Games"), "Library");
    // The launcher's SQLite db would be nicer, but the folder is enough and
    // needs no parser: each game is a folder with its exe inside.
    let mut roots = vec![base];
    for drive in "CDEFGH".chars() {
        roots.push(hooks::fixed(&format!("{drive}:/Amazon Games/Library")));
    }
    for r in roots {
        if pyfs::isdir_quiet(&r) {
            out.extend(folders_of(&r, "Amazon"));
        }
    }
    Ok(out)
}

/// itch.io app: %APPDATA%\itch\apps\<game>.
pub fn scan_itch() -> Res<Vec<Game>> {
    let base = pp::pjoin(&pp::pjoin(&pp::pathlib_str(&env_or("APPDATA", "")), "itch"), "apps");
    if pyfs::isdir_quiet(&base) {
        return Ok(folders_of(&base, "itch"));
    }
    Ok(Vec::new())
}

/// Heroic (Epic/GOG/Amazon through one launcher): reads its own records.
pub fn scan_heroic() -> Res<Vec<Game>> {
    let mut out = Vec::new();
    let cfg = pp::pjoin(&pp::pathlib_str(&env_or("APPDATA", "")), "heroic");
    for rel in ["legendaryConfig/legendary/installed.json", "gog_store/installed.json", "nile_config/nile/installed.json"] {
        let p = pp::pjoin(&cfg, rel);
        if !pyfs::is_file(&p)? {
            continue;
        }
        // FIXED (games-heroic): a file that is not UTF-8, nested too deep, or
        // neither an object nor a list is skipped like a JSON error; core/
        // raised and lost every Heroic game.
        let text = match pyos::read_text(std::path::Path::new(&p)) {
            Err(_) | Ok(Text::Undecodable) => continue,
            Ok(Text::Ok(t)) => t,
        };
        let Ok(Some(data)) = loads(&text) else { continue };
        let items: Vec<J> = match &data {
            J::Dict(d) => d.0.iter().map(|(_, v)| v.clone()).collect(),
            J::List(l) => l.clone(),
            _ => continue,
        };
        for it in items {
            let J::Dict(d) = &it else { continue };
            let a = get(d, "install_path");
            let loc = if a.truthy() { a } else { get(d, "path") };
            let t = get(d, "title");
            let n = if t.truthy() { t } else { get(d, "app_name") };
            let name = if n.truthy() { n.clone() } else { js("") };
            if !loc.truthy() {
                continue;
            }
            let Some(locp) = store_json_path(loc) else { continue };
            if pyfs::is_dir(&locp)? {
                let nm = if name.truthy() { Name::J(name) } else { Name::s(&pp::name(&locp)) };
                out.push(Game::new(store_name(nm, &locp), &locp, "Heroic"));
            }
        }
    }
    Ok(out)
}

/// A USB stick or external drive? Those hold backups and transfers, not
/// the copy the person plays - an install landed on one (issue #18).
#[cfg(windows)]
pub fn is_removable(root: &str) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let w: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
    unsafe { GetDriveTypeW(w.as_ptr()) == 2 }
}

#[cfg(not(windows))]
pub fn is_removable(_root: &str) -> bool {
    false
}

/// The nearest folder name up the path that is not a generic one.
pub fn display_name(folder: &str) -> String {
    let mut all = vec![folder.to_string()];
    all.extend(pp::parents_str(folder));
    for p in &all {
        let n = pp::name(p);
        if !n.is_empty() && !GENERIC_DIRS.contains(&n.to_lowercase().as_str()) {
            return n;
        }
    }
    pp::name(folder)
}

/// Plain game folders people keep outside any launcher: D:\Games\X.
///
/// "It does not list my game" was almost always one of these. Only folders
/// with a game-looking name are scanned, one level deep, and only when a
/// drive actually has such a folder - so this stays cheap.
pub fn scan_folders() -> Res<Vec<Game>> {
    let mut out = Vec::new();
    let names = ["Games", "Game", "Oyunlar", "Juegos", "Spiele", "Jeux", "Giochi", "My Games", "PC Games", "Installed Games"];
    for drive in "CDEFGHIJ".chars() {
        let base = hooks::fixed(&format!("{drive}:/"));
        if !pyfs::isdir_quiet(&base) || is_removable(&base) {
            continue;
        }
        for n in names {
            let d = pp::pjoin(&base, n);
            let _ = (|| -> Res<()> {
                if !pyfs::is_dir(&d)? {
                    return Ok(());
                }
                for f in pyfs::iterdir(&d)? {
                    let nm = pp::name(&f);
                    if pyfs::is_dir(&f)? && !nm.starts_with('.') && !nm.starts_with('$') {
                        out.push(Game::new(Name::s(&nm), &f, "Folder"));
                    }
                }
                Ok(())
            })();
        }
    }
    Ok(out)
}

pub fn scan_emulators(progress: Option<&dyn Fn(&str)>) -> Res<Vec<Game>> {
    let mut out = Vec::new();
    for (prof, exe) in emulators::scan(progress)? {
        let mut g = Game::new(Name::s(&format!("{} ({})", prof.name, prof.system)), &pp::parent(&exe), "Emulator");
        g.exe = Some(exe);
        g.emu = Some(prof);
        out.push(g);
    }
    Ok(out)
}

// ---------------------------------------------------------------- shared

/// Has an install of ours - or an older release's - left its record here?
pub fn marked(d: &str) -> bool {
    for m in MARKER_FILES {
        match pyfs::is_file(&pp::pjoin(d, m)) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(_) => return false,
        }
    }
    false
}

/// The executable name the manifest in this folder was written for.
pub fn recorded_exe(d: &str) -> Res<Option<String>> {
    for name in ["dlss5-autopilot.json", "dlss5kur-kurulum.json", "dlss5-installer.json"] {
        let f = pp::pjoin(d, name);
        if !pyfs::is_file(&f)? {
            continue;
        }
        let Ok(t) = pyos::read_text_replace(std::path::Path::new(&f)) else { continue };
        // FIXED (games-deep): a record nested too deep is unreadable like
        // any JSON error; core/ let RecursionError escape.
        let Ok(Some(data)) = loads(&t) else { continue };
        if let J::Dict(dd) = &data {
            if let J::Str(exe) = get(dd, "exe") {
                let s = dlss5_core::py::strip(exe);
                if !s.is_empty() {
                    return Ok(Some(s.to_string()));
                }
            }
        }
    }
    Ok(None)
}

/// Point the game at the folder an earlier install actually wrote to.
///
/// The executable is chosen fresh on every scan and `pe.find_game_exes` only
/// ranks the candidates - so a game installed against `Bin\Win64\Game.exe`
/// can be listed against a different executable the next time round.
/// `install_dir` then pointed at a folder holding nothing of ours: the
/// uninstall button stayed greyed out and the files stayed on disk. Reported
/// as "uninstall does not work".
///
/// So look for our record in every candidate executable's folder. When one is
/// found, adopt that folder - and the executable the manifest names, so the
/// architecture and api shown describe the game that was actually patched.
pub fn adopt_previous_install(g: &mut Game) -> Res<()> {
    let here = g.exe.as_ref().map(|e| pp::parent(e));
    let mut dirs: Vec<String> = Vec::new();
    let all = here.iter().cloned().chain(std::iter::once(g.folder.clone())).chain(g.candidates.iter().map(|c| pp::parent(c)));
    for d in all.collect::<Vec<_>>() {
        if !dirs.iter().any(|x| pp::eq(x, &d)) {
            dirs.push(d);
        }
    }
    for d in dirs {
        if !marked(&d) {
            continue;
        }
        g.install_root = Some(d.clone());
        let differs = match &here {
            Some(h) => !pp::eq(h, &d),
            None => true,
        };
        if here.is_some() && differs {
            let exe_name = pp::name(g.exe.as_deref().unwrap_or(""));
            log(&format!("{}: an earlier install is recorded in {}, not next to {}", g.name, d, exe_name), "info");
        }
        let mut chosen: Option<String> = None;
        let want = recorded_exe(&d)?;
        let wanted = match &want {
            Some(w) => {
                let p = pp::pjoin(&d, w);
                if pyfs::is_file(&p)? {
                    Some(p)
                } else {
                    None
                }
            }
            None => None,
        };
        if wanted.is_some() {
            chosen = wanted;
        } else if differs {
            chosen = g.candidates.iter().find(|c| pp::eq(&pp::parent(c), &d)).cloned();
        }
        if chosen.is_some() {
            g.exe = chosen;
        }
        return Ok(());
    }
    Ok(())
}


/// A store's launch executable is often a stub that starts the real one.
///
/// Epic's manifest names GWT.exe in the root of Ghostwire Tokyo; the game is
/// Snowfall\Binaries\Win64\GWT.exe. Files placed beside the stub are never
/// loaded, and the install "does nothing". When the ranked candidates put an
/// executable under a Binaries folder first and the store's pick is not in
/// one, the ranking wins.
fn prefer_real_exe(g: &mut Game) -> Res<()> {
    let Some(exe) = g.exe.clone() else { return Ok(()) };
    let Some(top) = g.candidates.first().cloned() else { return Ok(()) };
    if pp::eq(&top, &exe) {
        return Ok(());
    }
    let in_bin = |p: &str| pp::parts(p).iter().any(|x| x.to_lowercase() == "binaries");
    if in_bin(&top) && !in_bin(&exe) {
        let rel = relative_to(&top, &g.folder)?;
        log(&format!("{}: the store names {} but the game runs from {} - using that", g.name, pp::name(&exe), rel), "info");
        g.exe = Some(top);
    }
    Ok(())
}

fn folder_key(folder: &str) -> String {
    folder.to_lowercase()
}

fn pref(k: &str) -> Res<J> {
    dlss5_prefs::get(k, J::Null).map_err(|c| PyErr::new(c, ""))
}

/// The graphics API the person chose for this folder, or "".
pub fn api_override(folder: &str) -> String {
    let r = (|| -> Res<String> {
        let v = pref("api_override")?;
        let v = if v.truthy() { v } else { J::Dict(Dict::new()) };
        let d = dict_of(&v)?;
        let got = d.get_str(&folder_key(folder)).cloned().unwrap_or_else(|| js(""));
        Ok(if got.truthy() { jstr(&got) } else { String::new() })
    })();
    r.unwrap_or_default()
}

fn dict_from(v: J) -> Res<Dict> {
    let v = if v.truthy() { v } else { J::Dict(Dict::new()) };
    v.to_dict().map_err(|c| PyErr::new(c, ""))
}

/// Remember (or forget, with None/"") the API chosen for this folder.
pub fn set_api_override(folder: &str, api: &J) -> Res<()> {
    let mut d = dict_from(pref("api_override")?)?;
    let key = js(&folder_key(folder));
    if api.truthy() && api.as_str().map(|a| APIS.contains(&a)).unwrap_or(false) {
        d.set(key, api.clone());
    } else {
        d.pop(&key);
    }
    dlss5_prefs::set_("api_override", J::Dict(d)).map_err(|c| PyErr::new(c, ""))
}

fn bits_ok(v: &J) -> Option<i64> {
    match v {
        J::Int(i) => i.to_i64().filter(|b| *b == 32 || *b == 64),
        _ => None,
    }
}

/// Architecture chosen for a protected Xbox executable, or None.
pub fn bitness_override(folder: &str) -> Res<Option<i64>> {
    let v = pref("bitness_override")?;
    let v = if v.truthy() { v } else { J::Dict(Dict::new()) };
    let J::Dict(d) = &v else { return Ok(None) };
    Ok(d.get_str(&folder_key(folder)).and_then(bits_ok))
}

/// Remember an explicit architecture; None restores automatic detection.
pub fn set_bitness_override(folder: &str, bitness: &J) -> Res<()> {
    if !matches!(bitness, J::Null) && bits_ok(bitness).is_none() {
        return Err(PyErr::new("ValueError", "Architecture must be 32 or 64."));
    }
    let mut d = dict_from(pref("bitness_override")?)?;
    let key = js(&folder_key(folder));
    if matches!(bitness, J::Null) {
        d.pop(&key);
    } else {
        d.set(key, bitness.clone());
    }
    dlss5_prefs::set_("bitness_override", J::Dict(d)).map_err(|c| PyErr::new(c, ""))
}

/// What an emulator that cannot present through Direct3D really draws with.
///
/// eden.exe is a Qt program whose imports read as DX12: the Direct3D routes
/// were offered, and the person had to know to set Vulkan by hand before the
/// feeder was even recommended (#352). melonDS and mGBA are OpenGL only; the
/// rest offer Vulkan, and the profile's own hint is what says which. One
/// place, because 'auto' is decided in three: enrich(), the settings'
/// "back to auto", and the dim label beside the dropdown.
pub fn emu_api(g: Option<&Game>, api: &J, why: &J) -> (J, J) {
    if let Some(Some(emu)) = g.map(|g| g.emu) {
        if !emu.d3d && jstr(api).to_uppercase().starts_with("DX") {
            let a = if emu.renderer_hint.to_lowercase().contains("vulkan") { "Vulkan" } else { "OpenGL" };
            return (js(a), J::Str(format!("{} draws with Vulkan or OpenGL only (its imports read as {})", emu.name, jstr(api))));
        }
    }
    (api.clone(), why.clone())
}

enum Fail {
    Pe(String),
    Py(PyErr),
}

impl From<PyErr> for Fail {
    fn from(e: PyErr) -> Fail {
        Fail::Py(e)
    }
}

/// The TypeError pe.detect_api raises over a manifest whose "files" is a
/// number: "'int' object is not iterable".
fn bad_manifest(exe: &str) -> PyErr {
    let man = pp::pjoin(&pp::parent(exe), "dlss5-autopilot.json");
    let kind = std::fs::read(&man)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .map(|v| match &v["files"] {
            serde_json::Value::Bool(_) => "bool",
            serde_json::Value::Number(n) if n.is_f64() => "float",
            _ => "int",
        })
        .unwrap_or("int");
    PyErr::new("TypeError", format!("'{kind}' object is not iterable"))
}

fn pe_fail(e: pe::PeError, exe: &str) -> Fail {
    match e {
        pe::PeError::Pe(m) => Fail::Pe(m),
        pe::PeError::BadManifest => Fail::Py(bad_manifest(exe)),
    }
}

/// Pick the executable and detect its architecture / graphics API.
///
/// `chosen` means the person picked this executable in the list: it is not
/// replaced by the store's stub or by an earlier install's record, and the
/// files go beside it (issue #56: Conan Exiles installed beside the launcher
/// after the Shipping exe was chosen).
pub fn enrich(g: &mut Game, chosen: bool) {
    if chosen {
        g.install_root = None;
    }
    g.error = js("");
    g.exe_warning = js("");
    g.bitness = J::Null;
    g.api = js("?");
    g.api_why = js("");
    g.api_detected = js("");
    let r = (|| -> Result<bool, Fail> {
        let have = match &g.exe {
            None => false,
            Some(e) => pyfs::is_file(e)?,
        };
        if !have {
            let cands: Vec<String> = pe::find_game_exes(std::path::Path::new(&g.folder))
                .iter()
                .map(|p| pp::pathlib_str(&p.to_string_lossy()))
                .collect();
            if cands.is_empty() {
                g.error = js("no executable found");
                adopt_previous_install(g)?;
                return Ok(true);
            }
            g.exe = Some(cands[0].clone());
            g.candidates = cands;
        } else if g.candidates.is_empty() {
            let c: Vec<String> = pe::find_game_exes(std::path::Path::new(&g.folder))
                .iter()
                .map(|p| pp::pathlib_str(&p.to_string_lossy()))
                .collect();
            g.candidates = if c.is_empty() { vec![g.exe.clone().unwrap()] } else { c };
        }
        if !chosen {
            prefer_real_exe(g)?;
            adopt_previous_install(g)?;
        }
        let exe = g.exe.clone().unwrap_or_default();
        if xbox_locked(g) {
            g.bitness = match bitness_override(&g.folder)? {
                Some(b) => J::Int(PyInt::from_i64(b)),
                None => J::Null,
            };
        } else {
            let b = pe::exe_bitness(std::path::Path::new(&exe)).map_err(|e| pe_fail(e, &exe))?;
            g.bitness = J::Int(PyInt::from_i64(b as i64));
        }
        let (api, why) = pe::detect_api(std::path::Path::new(&exe)).map_err(|e| pe_fail(e, &exe))?;
        g.api = J::Str(api.clone());
        g.api_why = J::Str(why);
        g.api_detected = J::Str(api);
        let forced = api_override(&g.folder);
        if !forced.is_empty() {
            // The import table can lie: R.U.S.E. links D3D11 and renders
            // with D3D9 (#24). A choice made in the game's settings wins.
            g.api = J::Str(forced.clone());
            g.api_why = J::Str(format!("set by hand (detected {})", jstr(&g.api_detected)));
        }
        if g.emu.is_none() {
            if let Some(prof) = emulators::profile_for(&exe) {
                g.emu = Some(prof);
                if g.source_is("Manual") {
                    g.name = Name::s(&format!("{} ({})", prof.name, prof.system));
                }
            }
        }
        if forced.is_empty() {
            let (a, w) = emu_api(Some(g), &g.api, &g.api_why);
            g.api = a;
            g.api_why = w;
        }
        Ok(false)
    })();
    match r {
        Ok(true) => return,
        Ok(false) => {}
        Err(Fail::Pe(m)) => {
            log(&format!("could not read {}: {}", g.name, m), "warn");
            g.error = J::Str(m);
        }
        Err(Fail::Py(e)) => {
            g.error = J::Str(format!("unreadable: {}", e.msg));
            log(&format!("could not read {} ({}): {}", g.name, g.folder, e.msg), "warn");
        }
    }
    if g.exe.is_none() {
        // Reported as "sometimes it does not see my games". A folder with no
        // executable we recognise is dropped from the list entirely, and until
        // now without saying which one, so it looked random.
        log(&format!("no executable under {} - {} will not be listed", g.folder, g.name), "warn");
    }
}

/// Sort by g.name.lower(), str(name).lower() for a name that is no str.
pub fn sort_by_name(games: &mut Vec<Game>) -> Res<()> {
    let mut keys: Vec<String> = Vec::with_capacity(games.len());
    for g in games.iter() {
        // FIXED (games-name, HIGH): a name that is not a str sorts by str()
        // of it; core/ raised (AttributeError, or TypeError between bytes and
        // str) and the whole library disappeared. Names out of a hand-edited
        // library cache reach here as well as the stores'.
        keys.push(match &g.name {
            Name::J(J::Str(s)) => s.to_lowercase(),
            other => other.py_str().to_lowercase(),
        });
    }
    let mut idx: Vec<usize> = (0..games.len()).collect();
    idx.sort_by(|&a, &b| keys[a].cmp(&keys[b]));
    let mut old: Vec<Option<Game>> = std::mem::take(games).into_iter().map(Some).collect();
    *games = idx.into_iter().map(|i| old[i].take().unwrap()).collect();
    Ok(())
}

/// Scan every source, resolve executables, sort by name.
pub fn scan_all(progress: Option<&dyn Fn(&str)>) -> Res<Vec<Game>> {
    let mut games = list_games(progress, true);
    let total = games.len();
    for (i, g) in games.iter_mut().enumerate() {
        if let Some(cb) = progress {
            cb(&format!("Inspecting games... {}/{}: {}", i + 1, total, g.name));
        }
        let started = Instant::now();
        enrich(g, false);
        let t = started.elapsed().as_secs_f64();
        if t >= 1.0 {
            log(&format!("inspected {} in {}s", g.name, dlss5_core::py::repr::fixed(t, 1)), "info");
        }
    }
    let mut games = same_exe_once(games)?;
    sort_by_name(&mut games)?;
    Ok(games)
}

fn resolve_key(folder: &str) -> Option<String> {
    pyfs::resolve(folder).ok().map(|r| pp::key(&r))
}

/// The library as it stands, reading only what is new: (games, fresh).
///
/// #144: six drives, one of them an old USB disk, and every new game meant
/// walking all of them again. The stores' own lists are cheap to read - it
/// is the per-game inspection and the emulator search across drives that
/// take the time. So the stores are asked what they have, a game already
/// in `known` is kept as it was read, and only folders not seen before are
/// inspected. `fresh` are those, for the caller to check. Emulators are not
/// searched for again; "full rescan" does that.
pub fn quick_scan(known: Vec<Game>, progress: Option<&dyn Fn(&str)>) -> Res<(Vec<Game>, Vec<Game>)> {
    let mut have: Vec<String> = Vec::new();
    for g in &known {
        if let Some(k) = resolve_key(&g.folder) {
            if !have.contains(&k) {
                have.push(k);
            }
        }
    }
    let listed = list_games(progress, false);
    let seen: Vec<String> = listed.iter().filter_map(|g| resolve_key(&g.folder)).collect();

    // Kept unless a store listed it before and lists it no more.
    //
    // A game removed in Steam often leaves its folder behind, and a quick
    // rescan that only ever added would keep it forever. What no store
    // lists in the first place stays: a folder chosen by hand, an emulator
    // (not searched for here), and anything this tool set up, so it can
    // still be uninstalled.
    let still_here = |g: &Game| -> Res<bool> {
        if !pyfs::exists(&g.folder)? {
            return Ok(false);
        }
        if g.source_is("Manual") || g.source_is("Emulator") || g.kind.as_str() == Some("video") {
            return Ok(true);
        }
        match pyfs::resolve(&g.folder) {
            Ok(r) => {
                if seen.contains(&pp::key(&r)) {
                    return Ok(true);
                }
            }
            Err(_) => return Ok(true),
        }
        Ok(g.installed().unwrap_or(true))
    };
    let mut out = Vec::new();
    for g in known {
        if still_here(&g)? {
            out.push(g);
        }
    }
    let mut fresh_ids = Vec::new();
    for mut g in listed {
        let Some(key) = resolve_key(&g.folder) else { continue };
        if have.contains(&key) {
            continue;
        }
        if let Some(cb) = progress {
            cb(&format!("Inspecting a new game: {}", g.name));
        }
        enrich(&mut g, false);
        have.push(key);
        fresh_ids.push(g.clone());
        out.push(g);
    }
    let mut out = same_exe_once(out)?;
    sort_by_name(&mut out)?;
    // `g in out`: identity, then the dataclass's ==
    let fresh = fresh_ids.into_iter().filter(|g| out.iter().any(|o| o.id == g.id || o.py_eq(g))).collect();
    Ok((out, fresh))
}

type Scanner = fn() -> Res<Vec<Game>>;

/// What every store says is installed, before anything is inspected.
pub fn list_games(progress: Option<&dyn Fn(&str)>, emulators: bool) -> Vec<Game> {
    let mut games: Vec<Game> = Vec::new();
    let sources: [(&str, Scanner); 12] = [
        ("Steam", scan_steam), ("Epic", scan_epic), ("GOG", scan_gog), ("EA", scan_ea),
        ("Ubisoft", scan_ubisoft), ("Battle.net", scan_battlenet), ("Rockstar", scan_rockstar),
        ("Amazon", scan_amazon), ("itch", scan_itch), ("Heroic", scan_heroic), ("Xbox", scan_xbox),
        ("Folders", scan_folders),
    ];
    let mut run = |label: &str, got: Res<Vec<Game>>| match got {
        Ok(got) => {
            log(&format!("scan {label}: {} found", got.len()), "info");
            games.extend(got);
        }
        Err(e) => {
            // One store failing must not stop the others - but it must not be
            // silent either. "It finds no games" was impossible to act on
            // while every failure here was swallowed.
            hooks::log_exc(&format!("scanning {label} failed"), &e);
            if let Some(cb) = progress {
                cb(&format!("{label} could not be read: {}", e.cls));
            }
        }
    };
    for (label, f) in sources {
        if let Some(cb) = progress {
            cb(&format!("Scanning {label}..."));
        }
        run(label, f());
    }
    if emulators {
        if let Some(cb) = progress {
            cb("Scanning Emulator...");
        }
        run("Emulator", scan_emulators(progress));
    }
    // The same folder may be reported by two stores; the store wins over a
    // plain folder scan, which is why Folders comes after them.
    let mut keys: Vec<String> = Vec::new();
    let mut uniq: Vec<Game> = Vec::new();
    for g in games {
        let Some(k) = resolve_key(&g.folder) else { continue };
        if !keys.contains(&k) {
            keys.push(k);
            uniq.push(g);
        }
    }
    // A Games folder often holds the launcher libraries themselves
    // (D:\Games\SteamLibrary), which are not games.
    let junk = ["steamlibrary", "steamapps", "epic games", "gog galaxy", "ea games", "ubisoft", "xboxgames",
                "amazon games", "battle.net", "common", "riot games", "rockstar games"];
    uniq.into_iter()
        .filter(|g| !(g.source_is("Folder") && junk.contains(&pp::name(&g.folder).to_lowercase().as_str())))
        .collect()
}

/// One entry per game executable, the first store's.
///
/// Two stores can report one install under different folders - Steam gives
/// the library folder, the Rockstar launcher the GTAIV subfolder inside it -
/// and the folder check above passes both. The executable is only known
/// after enrich(), so this runs after it. Emulators are left alone: several
/// games of one system can share an emulator's executable.
pub fn same_exe_once(games: Vec<Game>) -> Res<Vec<Game>> {
    // The entry that carries something wins over the first one: an
    // install recorded against it, or a graphics API set by hand - both
    // are keyed by that entry's folder and would be lost with it.
    let weight = |g: &Game| -> Res<(bool, bool)> {
        let forced = !api_override(&g.folder).is_empty() || bitness_override(&g.folder).map(|b| b.is_some()).unwrap_or(false);
        Ok((g.installed()?, forced))
    };
    let mut at: Vec<(String, usize)> = Vec::new();
    let mut out: Vec<Game> = Vec::new();
    for mut g in games {
        let Some(exe) = g.exe.clone() else {
            out.push(g);
            continue;
        };
        if g.emu.is_some() || g.kind.as_str() != Some("game") {
            out.push(g);
            continue;
        }
        let key = match pyfs::resolve(&exe) {
            Ok(r) => r.to_lowercase(),
            Err(_) => exe.to_lowercase(),
        };
        if let Some(&(_, i)) = at.iter().find(|(k, _)| *k == key) {
            if weight(&g)? > weight(&out[i])? {
                std::mem::swap(&mut g, &mut out[i]);
            }
            log(
                &format!(
                    "scan: {} ({}) is the same executable as {} ({}) - listed once",
                    g.name,
                    jstr(&g.source),
                    out[i].name,
                    jstr(&out[i].source)
                ),
                "info",
            );
            continue;
        }
        at.push((key, out.len()));
        out.push(g);
    }
    Ok(out)
}

/// Build a Game from a user-selected folder or executable.
pub fn manual(path: &str) -> Res<Game> {
    let path = pp::pathlib_str(path);
    let mut g = if pyfs::is_file(&path)? {
        let parent = pp::parent(&path);
        let mut g = Game::new(Name::s(&display_name(&parent)), &parent, "Manual");
        g.exe = Some(path);
        g
    } else {
        Game::new(Name::s(&display_name(&path)), &path, "Manual")
    };
    enrich(&mut g, false);
    Ok(g)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{env, fs, process::Command};

    /// Steam lists every library on the machine, another Windows user's
    /// too. One this user may not read must not cost the readable ones.
    #[test]
    fn a_denied_steam_library_does_not_hide_the_others() {
        let t = env::temp_dir().join(format!("dlss5-denied-lib-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let (root, good, locked) = (t.join("root"), t.join("good"), t.join("other"));
        let denied = locked.join("Steam");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        fs::create_dir_all(good.join("steamapps/common/Game")).unwrap();
        fs::create_dir_all(denied.join("steamapps/common")).unwrap();
        let q = |p: &std::path::Path| p.to_string_lossy().replace('\\', "\\\\");
        fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!("\"path\" \"{}\"\n\"path\" \"{}\"\n", q(&denied), q(&good)),
        )
        .unwrap();
        fs::write(
            good.join("steamapps/appmanifest_1.acf"),
            "\"name\" \"Good Game\"\n\"StateFlags\" \"4\"\n\"installdir\" \"Game\"\n",
        )
        .unwrap();
        let me = format!("{}\\{}", env::var("USERDOMAIN").unwrap(), env::var("USERNAME").unwrap());
        let icacls = |args: &[&str]| Command::new("icacls").arg(&locked).args(args).output().unwrap().status.success();
        assert!(icacls(&["/deny", &format!("{me}:(OI)(CI)(RD,RA)")]));
        let premise = pyfs::is_dir(&denied.to_string_lossy()).is_err();
        let found = steam_at(Some(root.to_string_lossy().into_owned())).map(|v| v.len()).ok();
        assert!(icacls(&["/remove:d", &me]));
        let _ = fs::remove_dir_all(&t);
        if !premise {
            // the backup privilege (an elevated Git Bash) reads past a deny
            eprintln!("skipped: this process may read a denied folder");
            return;
        }
        assert_eq!(found, Some(1));
    }
}
