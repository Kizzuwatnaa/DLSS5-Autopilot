//! What is actually running, and what it has loaded. The port of
//! core/watch.py.
//!
//! While the game runs nothing has to be guessed: Windows says which
//! process started, from which executable, who started it, and which DLLs
//! are mapped into it - so "our dxgi.dll is not in the module list, the one
//! in System32 is" is a fact.
//!
//! Nothing here writes into a game folder, opens a process for anything but
//! reading, or touches a process it was not asked about. A protected game
//! refuses the module list: that is reported as refused, never as "nothing
//! of ours is loaded" - absence of evidence has cost three wrong verdicts.
//!
//! The process table, the module lists, the clocks and sleep come through
//! `Sys`, so the interpretation is the same code on the live machine
//! (`Live`) and on hand-made process tables.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use dlss5_core::pe;
use dlss5_core::py;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::py::path as pypath;
use dlss5_core::py::val;
use serde_json::Value;

// Read-only rights. QUERY_INFORMATION rather than its LIMITED sibling
// because EnumProcessModulesEx refuses the limited one, and VM_READ because
// the module list is read out of the process's own memory.
const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
const PROCESS_VM_READ: u32 = 0x0010;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const LIST_MODULES_ALL: u32 = 0x03;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_PARTIAL_COPY: u32 = 299; // the process is starting, or is 32-bit
const MAX_MODULES: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    /// "" when the executable's path cannot be read
    pub path: String,
}

/// The DLLs one running process has mapped in - or why they are unknown.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
    pub pid: u32,
    pub exe: String,
    pub paths: Vec<String>,
    /// non-empty means the list is UNKNOWN, not empty
    pub refused: String,
}

impl Loaded {
    pub fn known(&self) -> bool {
        self.refused.is_empty()
    }

    pub fn by_name(&self, name: &str) -> Vec<String> {
        let low = name.to_lowercase();
        self.paths.iter().filter(|p| basename(p).to_lowercase() == low).cloned().collect()
    }
}

/// Where the process table, module lists and time come from.
pub trait Sys {
    fn procs(&self) -> Vec<Proc>;
    fn modules(&self, pid: u32) -> Loaded;
    fn monotonic(&self) -> f64;
    fn time(&self) -> f64;
    fn sleep(&self, secs: f64);
}

/// This machine, now.
pub struct Live;

impl Sys for Live {
    fn procs(&self) -> Vec<Proc> {
        procs()
    }
    fn modules(&self, pid: u32) -> Loaded {
        modules(pid)
    }
    fn monotonic(&self) -> f64 {
        use std::sync::OnceLock;
        static T0: OnceLock<std::time::Instant> = OnceLock::new();
        T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
    }
    fn time(&self) -> f64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
    }
    fn sleep(&self, secs: f64) {
        std::thread::sleep(std::time::Duration::from_secs_f64(secs.max(0.0)));
    }
}

// ------------------------------------------------------------ Windows

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HMODULE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{EnumProcessModulesEx, GetModuleFileNameExW};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW};

    fn wstr(b: &[u16]) -> String {
        let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf16_lossy(&b[..n])
    }

    pub fn snapshot() -> Vec<(u32, u32, String)> {
        let mut out = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut e) != 0 {
                loop {
                    out.push((e.th32ProcessID, e.th32ParentProcessID, wstr(&e.szExeFile)));
                    if Process32NextW(snap, &mut e) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        out
    }

    pub fn open(access: u32, pid: u32) -> Result<HANDLE, u32> {
        unsafe {
            let h = OpenProcess(access, 0, pid);
            if h.is_null() {
                Err(GetLastError())
            } else {
                Ok(h)
            }
        }
    }

    pub fn close(h: HANDLE) {
        unsafe {
            CloseHandle(h);
        }
    }

    pub fn image_path(h: HANDLE) -> String {
        let mut buf = vec![0u16; 1024];
        let mut size: u32 = 1024;
        unsafe {
            if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) != 0 {
                return wstr(&buf);
            }
        }
        String::new()
    }

    pub fn module_paths(h: HANDLE, max: usize, flags: u32) -> Result<Vec<String>, u32> {
        let mut arr: Vec<HMODULE> = vec![std::ptr::null_mut(); max];
        let mut need: u32 = 0;
        let cb = (max * std::mem::size_of::<HMODULE>()) as u32;
        unsafe {
            if EnumProcessModulesEx(h, arr.as_mut_ptr(), cb, &mut need, flags) == 0 {
                return Err(GetLastError());
            }
            let count = (need as usize / std::mem::size_of::<HMODULE>()).min(max);
            let mut buf = vec![0u16; 1024];
            let mut out = Vec::new();
            for m in arr.iter().take(count) {
                if GetModuleFileNameExW(h, *m, buf.as_mut_ptr(), 1024) != 0 {
                    out.push(wstr(&buf));
                }
            }
            Ok(out)
        }
    }
}

/// Every process this account can see, with its parent.
#[cfg(windows)]
pub fn procs() -> Vec<Proc> {
    let mut out: Vec<Proc> =
        win::snapshot().into_iter().map(|(pid, ppid, name)| Proc { pid, ppid, name, path: String::new() }).collect();
    for p in out.iter_mut() {
        p.path = image_path(p.pid);
    }
    out
}

#[cfg(not(windows))]
pub fn procs() -> Vec<Proc> {
    Vec::new()
}

/// The executable a running process was started from, or "".
///
/// LIMITED_INFORMATION is enough for the path and is granted for processes
/// whose module list is refused, which is the point: a protected game still
/// tells us WHICH executable is running.
#[cfg(windows)]
pub fn image_path(pid: u32) -> String {
    match win::open(PROCESS_QUERY_LIMITED_INFORMATION, pid) {
        Ok(h) => {
            let s = win::image_path(h);
            win::close(h);
            s
        }
        Err(_) => String::new(),
    }
}

#[cfg(not(windows))]
pub fn image_path(_pid: u32) -> String {
    String::new()
}

/// Every DLL mapped into one process, or the reason there is no list.
#[cfg(windows)]
pub fn modules(pid: u32) -> Loaded {
    let mut got = Loaded { pid, exe: image_path(pid), ..Default::default() };
    let h = match win::open(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, pid) {
        Ok(h) => h,
        Err(err) => {
            got.refused = if err == ERROR_ACCESS_DENIED {
                "the process is protected (anti-cheat, or a store build) and will not be opened".into()
            } else {
                format!("could not open the process (error {err})")
            };
            return got;
        }
    };
    match win::module_paths(h, MAX_MODULES, LIST_MODULES_ALL) {
        Ok(p) => got.paths = p,
        Err(err) => {
            got.refused = if err == ERROR_ACCESS_DENIED {
                "the process is protected (anti-cheat, or a store build) and will not list its DLLs".into()
            } else if err == ERROR_PARTIAL_COPY {
                "the process was still starting - try again in a moment".into()
            } else {
                format!("the DLL list could not be read (error {err})")
            };
        }
    }
    win::close(h);
    got
}

#[cfg(not(windows))]
pub fn modules(pid: u32) -> Loaded {
    Loaded { pid, refused: "not Windows".into(), ..Default::default() }
}

// ------------------------------------------------------------ helpers

pub use dlss5_core::py::path::{basename, normcase};

/// len(Path(s).parts)
fn parts_len(s: &str) -> i64 {
    let p = pypath::pathlib_str(s);
    if p == "." {
        return 0;
    }
    let (d, r, tail) = pypath::splitroot(&p);
    let anchor = (!d.is_empty() || !r.is_empty()) as i64;
    anchor + tail.split('\\').filter(|x| !x.is_empty()).count() as i64
}

fn under(path: &str, folder: &str) -> bool {
    let (Ok(a), Ok(b)) = (pypath::resolve(path), pypath::resolve(folder)) else { return false };
    pypath::path_eq(&a, &b) || pypath::parents_str(&a).iter().any(|p| pypath::path_eq(p, &b))
}

/// Path(path).resolve().relative_to(Path(folder).resolve()) succeeds
pub fn is_under(path: &str, folder: &str) -> bool {
    under(path, folder)
}

/// The processes running out of this game folder, the game first.
///
/// Also the children of anything in it: a launcher in the folder starting
/// the game somewhere else is the case this exists to see, and the child
/// keeps the launcher as its parent (#191).
///
/// Ordered, because the caller reads the first one: the executable the
/// install was made for, then anything that looks like a game, then the
/// helpers - a Sentry crash handler in the folder is a process of this game
/// and is emphatically not the thing that draws.
pub fn from_folder(sys: &dyn Sys, folder: &str, all: Option<&[Proc]>, exe: &str) -> Vec<Proc> {
    let owned;
    let ps: &[Proc] = match all {
        Some(p) => p,
        None => {
            owned = sys.procs();
            &owned
        }
    };
    let mut mine: Vec<Proc> = ps.iter().filter(|p| !p.path.is_empty() && under(&p.path, folder)).cloned().collect();
    let mut pids: BTreeSet<u32> = mine.iter().map(|p| p.pid).collect();
    for p in ps {
        if pids.contains(&p.ppid) && !pids.contains(&p.pid) && !p.path.is_empty() {
            mine.push(p.clone());
            pids.insert(p.pid);
        }
    }
    let want = if exe.is_empty() { String::new() } else { basename(exe).to_lowercase() };
    let mut keyed: Vec<((bool, bool, i64), Proc)> = mine
        .into_iter()
        .map(|p| {
            let helper = !pe::looks_like_game(&py::norm(&p.path));
            ((p.name.to_lowercase() != want, helper, -parts_len(&p.path)), p)
        })
        .collect();
    keyed.sort_by_key(|k| k.0);
    keyed.into_iter().map(|(_, p)| p).collect()
}

/// What one running game says about an install beside it.
#[derive(Clone, Debug)]
pub struct Sighting {
    pub proc: Proc,
    pub loaded: Loaded,
    /// loaded from our folder
    pub ours: Vec<String>,
    /// same name, other folder
    pub elsewhere: Vec<String>,
    /// ours, not loaded
    pub missing: Vec<String>,
    /// GRAPHICS names loaded
    pub graphics: Vec<String>,
}

/// The graphics runtimes a process can draw with, by the name Windows loads
/// them under. A game set up as DirectX 11 whose process holds opengl32.dll
/// and no dxgi.dll at all was never going to load a dxgi proxy (#682).
pub const GRAPHICS: &[&str] = &[
    "d3d12.dll", "d3d11.dll", "d3d10.dll", "dxgi.dll", "d3d9.dll", "d3d8.dll", "ddraw.dll", "opengl32.dll",
    "vulkan-1.dll",
];

/// Which GRAPHICS names a process has loaded, from any folder.
pub fn graphics_of(got: &Loaded) -> Vec<String> {
    let have: BTreeSet<String> = got.paths.iter().map(|p| basename(p).to_lowercase()).collect();
    GRAPHICS.iter().filter(|n| have.contains(**n)).map(|n| n.to_string()).collect()
}

/// The 32-bit feeder's 64-bit helper runs as a process of its own out of
/// this folder, so what is in it is never in the game. Listed as the
/// game's, its dxgi.dll matched System32's in the game and #238 was told
/// another dxgi.dll had taken ours' place in a DX9 game.
const OTHER_PROCESS_DIRS: &[&str] = &["host64"];

/// What the game loads by name when the chain is working. The rest of an
/// install is loaded on demand or never by name, and "not loaded" about
/// those read as a fault (#225, #231). nvngx_dlssnr.dll itself arrives when
/// the model first runs, so its absence is pending, not a fault (#232).
pub const ESSENTIAL: &[&str] = &["nvngx_dlssnr.dll"];
/// The in-game probe is ours but not the route's: it does not load on a ReShade
/// whose overlay interface differs, and the route works without it.
pub const NOT_ESSENTIAL: &[&str] = &["dlss5-probe.addon64", "dlss5-probe.addon32"];

pub fn other_process(rel: &str) -> bool {
    let r = rel.replace('\\', "/");
    let r = r.trim_start_matches('/');
    match r.split_once('/') {
        Some((first, _)) => OTHER_PROCESS_DIRS.contains(&first.to_lowercase().as_str()),
        None => false,
    }
}

fn windows_root() -> String {
    for k in ["SystemRoot", "windir"] {
        if let Some(v) = std::env::var_os(k) {
            let v = v.to_string_lossy().into_owned();
            if !v.is_empty() {
                return v;
            }
        }
    }
    "C:\\Windows".into()
}

pub fn windows_file(path: &str) -> bool {
    let win = windows_root();
    let root = normcase(win.trim_end_matches(['\\', '/']));
    normcase(path).starts_with(&format!("{root}\\"))
}

/// (names the game process can load, those kept only in a subfolder).
///
/// From an install's file list; anything that is not a string, not a DLL
/// or add-on, or belongs to the helper process is left out.
pub fn process_names(files: &Value) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut names = BTreeSet::new();
    let mut root = BTreeSet::new();
    if let Value::Array(items) = files {
        for rel in items {
            let Value::String(rel) = rel else { continue };
            let low = rel.to_lowercase();
            if !(low.ends_with(".dll") || low.ends_with(".addon64") || low.ends_with(".addon32")) || other_process(rel) {
                continue;
            }
            let norm = rel.replace('\\', "/");
            let norm = norm.trim_matches('/');
            let name = basename(norm).to_lowercase();
            names.insert(name.clone());
            // bin/ is where a Source game loads its d3d9.dll (#224): a file
            // the game needs, so Windows' copy there IS the conflict.
            let nl = norm.to_lowercase();
            if !norm.contains('/') || nl.starts_with("bin/") || nl.starts_with("bin64/") {
                root.insert(name);
            }
        }
    }
    let sub = names.difference(&root).cloned().collect();
    (names, sub)
}

/// `also`: names this install cannot work without beyond the usual -
/// DXVK's DLLs on a DXVK install, where the proxy is a Vulkan layer and
/// DXVK not loading is the fault itself (#224).
pub fn essential(name: &Value, proxy: &Value, also: &Value) -> PyResult<bool> {
    let low = val::str_of(name).to_lowercase();
    if ESSENTIAL.contains(&low.as_str())
        || ((low.ends_with(".addon64") || low.ends_with(".addon32")) && !NOT_ESSENTIAL.contains(&low.as_str()))
    {
        return Ok(true);
    }
    if val::truthy(proxy) && low == val::str_of(proxy).to_lowercase() {
        return Ok(true);
    }
    let items = if val::truthy(also) { val::iter(also)? } else { Vec::new() };
    Ok(items.iter().any(|a| val::str_of(a).to_lowercase() == low))
}

fn realpath_or(s: &str) -> Option<String> {
    pypath::realpath(s).ok()
}

/// _same_file(a, Path(b))
pub fn same_file(a: &str, b: &str) -> bool {
    let b = &pypath::pathlib_str(b);
    match (realpath_or(a), realpath_or(b)) {
        (Some(x), Some(y)) => normcase(&x) == normcase(&y),
        _ => normcase(a) == normcase(b),
    }
}

/// Every process of this game, and what became of the files we wrote.
///
/// `ours` is the install's own file list (manifest "files"). A name that
/// is loaded from somewhere else - System32's dxgi.dll while ours sits
/// unused beside the game - is the answer to "everything is in place and
/// nothing happens", and it cannot be seen any other way.
pub fn inspect(sys: &dyn Sys, folder: &str, ours: &Value, exe: &str) -> PyResult<Vec<Sighting>> {
    let folder_s = pypath::pathlib_str(folder);
    let (names, sub) = process_names(ours);
    // A list per name: an install can hold two copies of one runtime
    // (nvngx_dlss.dll beside the exe and the game's own under Plugins -
    // #225), and either one loaded is ours.
    let mut want: Vec<(String, Vec<String>)> = Vec::new();
    let items = if val::truthy(ours) { val::iter(ours)? } else { Vec::new() };
    for rel in &items {
        let Value::String(rel) = rel else { continue };
        let name = basename(rel).to_lowercase();
        if names.contains(&name) && !other_process(rel) {
            let p = pypath::pjoin(&folder_s, rel);
            match want.iter_mut().find(|(n, _)| *n == name) {
                Some(e) => e.1.push(p),
                None => want.push((name, vec![p])),
            }
        }
    }
    let mut out = Vec::new();
    for p in from_folder(sys, &folder_s, None, exe) {
        let got = sys.modules(p.pid);
        let mut s = Sighting {
            proc: p,
            loaded: got.clone(),
            ours: Vec::new(),
            elsewhere: Vec::new(),
            missing: Vec::new(),
            graphics: Vec::new(),
        };
        if got.known() {
            s.graphics = graphics_of(&got);
            for (name, mine) in &want {
                let mut hits = got.by_name(name);
                let mine_hits: Vec<String> =
                    hits.iter().filter(|h| mine.iter().any(|m| same_file(h, m))).cloned().collect();
                if !mine_hits.is_empty() {
                    // Ours is in. A same-named copy beside it is the one ours
                    // forwards to - ReShade's dxgi.dll loads System32's - and
                    // was reported as "ours is never reached" (#232, #238).
                    s.ours.extend(mine_hits);
                    continue;
                }
                if sub.contains(name) {
                    // A file we keep in a subfolder is optional to the game
                    // (OptiScaler's D3D12Core.dll): Windows' own copy is not a
                    // conflict, and the name belongs in NEITHER list (gate 1.9.1).
                    hits.retain(|h| !windows_file(h));
                    if hits.is_empty() {
                        continue;
                    }
                }
                if name.starts_with("nvngx") && !hits.is_empty() {
                    // The game's own DLSS (Streamline's, an Unreal plugin's):
                    // NGX loads it by path, so it never "got there first" -
                    // #740 was told to remove it. Only System32's could.
                    hits.retain(|h| h.replace('/', "\\").to_lowercase().contains("\\system32\\"));
                    if hits.is_empty() {
                        continue;
                    }
                }
                if !hits.is_empty() {
                    s.elsewhere.extend(hits);
                } else {
                    s.missing.push(name.clone());
                }
            }
        }
        out.push(s);
    }
    Ok(out)
}

// ------------------------------------------------------------ records

fn jstrs(v: Option<&J>) -> Vec<String> {
    match v {
        Some(J::List(l)) => l.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => Vec::new(),
    }
}

/// A remembered sighting, read with the rules inspect() uses today.
///
/// Records written by 1.9.0 listed the helper's files as the game's and
/// System32's copy of a loaded proxy as a conflict. They sit in people's
/// sightings.json, so the reader applies the rule as well as the writer.
/// With no file list there is nothing to read it against: returned as is.
pub fn settle(rec: &J, files: &Value) -> J {
    let d = match rec {
        J::Dict(d) if !d.is_empty() => d,
        _ => return J::Dict(Dict::new()),
    };
    let (names, sub) = process_names(files);
    if names.is_empty() {
        return rec.clone();
    }
    let mut out = d.clone();
    // "ours" is filtered like the other two: a 1.9.0 record counted the
    // 64-bit helper's own files as the game's, and a loaded add-on
    // suppresses the verdict written for exactly that case (#238).
    let ours: Vec<String> =
        jstrs(d.get_str("ours")).into_iter().filter(|n| names.contains(&basename(n).to_lowercase())).collect();
    let have: BTreeSet<String> = ours.iter().map(|n| basename(n).to_lowercase()).collect();
    let elsewhere: Vec<String> = jstrs(d.get_str("elsewhere"))
        .into_iter()
        .filter(|p| {
            let b = basename(p).to_lowercase();
            names.contains(&b) && !have.contains(&b) && !(sub.contains(&b) && windows_file(p))
        })
        .collect();
    let missing: Vec<String> = jstrs(d.get_str("missing"))
        .into_iter()
        .filter(|n| {
            let l = n.to_lowercase();
            names.contains(&l) && !have.contains(&l)
        })
        .collect();
    let list = |v: Vec<String>| J::List(v.into_iter().map(J::Str).collect());
    out.set(J::s("ours"), list(ours));
    out.set(J::s("elsewhere"), list(elsewhere));
    out.set(J::s("missing"), list(missing));
    J::Dict(out)
}

/// Where a sighting is kept until the person comes back to the window.
/// Beside the tool's own log, never in the game folder: a file written into
/// a game folder is one more thing an uninstall has to take back out and
/// one more thing a launcher's file check can object to.
pub fn record_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(pypath::home);
    base.join("dlss5-autopilot").join("sightings.json")
}

pub const RECORD_KEEP: usize = 40;

pub fn load_records(record: &Path) -> Dict {
    let Ok(text) = py::os::read_text_py(record) else { return Dict::new() };
    match pyjson::loads(&text) {
        Ok(J::Dict(d)) => d,
        _ => Dict::new(),
    }
}

fn folder_key(folder: &str) -> String {
    normcase(&pypath::pathlib_str(folder))
}

fn sorted_set(v: &[String]) -> Vec<String> {
    v.iter().cloned().collect::<BTreeSet<_>>().into_iter().collect()
}

/// Keep what one sighting saw, so it can be read after the game closes.
///
/// The window is open while people play - they install, launch, play, come
/// back and press "did it work?" with the game already shut. The process is
/// gone by then, so the answer is written down at the moment it is true.
pub fn remember(folder: &str, s: &Sighting, now: f64, record: &Path) -> PyResult<()> {
    let mut rec = load_records(record);
    let key = folder_key(folder);
    let strs = |v: Vec<String>| J::List(v.into_iter().map(J::Str).collect());
    let mut e = Dict::new();
    e.set(J::s("at"), J::Float(now));
    e.set(J::s("exe"), J::s(&s.proc.path));
    e.set(J::s("name"), J::s(&s.proc.name));
    e.set(J::s("refused"), J::s(&s.loaded.refused));
    e.set(J::s("modules"), J::Int(py::int::PyInt::from_i64(s.loaded.paths.len() as i64)));
    let ours: Vec<String> = s.ours.iter().map(|p| basename(p)).collect();
    e.set(J::s("ours"), strs(sorted_set(&ours)));
    e.set(J::s("elsewhere"), strs(sorted_set(&s.elsewhere).into_iter().take(8).collect()));
    e.set(J::s("missing"), strs(sorted_set(&s.missing)));
    // Only when the module list could be read: a record without the key
    // says "not looked at", which is not "none loaded".
    if s.loaded.known() {
        e.set(J::s("graphics"), strs(s.graphics.clone()));
    }
    rec.set(J::s(&key), J::Dict(e));
    if rec.len() > RECORD_KEEP {
        // FIXED (watch-at): a hand-edited record that is not a dict, or whose
        // "at" is not a number, is the oldest and goes first. core/ raised
        // AttributeError/TypeError here, which Recorder._run swallowed, so
        // that game was retried every poll and never recorded.
        let keys: Vec<J> = rec
            .0
            .iter()
            .map(|(_, v)| match v {
                J::Dict(d) => at_of(d),
                _ => J::Int(py::int::PyInt::zero()),
            })
            .collect();
        let order = val::sort_indices((0..keys.len()).collect(), |a, b| pyjson::py_lt(&keys[a], &keys[b]))?;
        let drop: Vec<J> = order[..order.len() - RECORD_KEEP].iter().map(|&i| rec.0[i].0.clone()).collect();
        for k in drop {
            rec.pop(&k);
        }
    }
    let text = pyjson::dumps(&J::Dict(rec), Some(1), true).map_err(|c| PyErr::new(c, ""))?;
    if let Some(parent) = record.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return Ok(());
        }
    }
    match py::os::write_text_py(record, &text) {
        Ok(()) => Ok(()),
        Err(e) if e.isa("OSError") => Ok(()),
        Err(e) => Err(e),
    }
}

/// A record's "at" when it is a number (bool included, as in Python), else 0.
fn at_of(d: &Dict) -> J {
    match d.get_str("at") {
        Some(v @ (J::Int(_) | J::Float(_) | J::Bool(_))) => v.clone(),
        _ => J::Int(py::int::PyInt::zero()),
    }
}

/// What was seen the last time this game ran, or {}.
///
/// `since` is the install time: a sighting from before the install
/// describes an install that is no longer there.
pub fn last_sighting(folder: &str, since: f64, record: &Path) -> PyResult<J> {
    let rec = load_records(record);
    let got = rec.get_str(&folder_key(folder)).cloned().unwrap_or(J::Dict(Dict::new()));
    let J::Dict(d) = &got else { return Ok(J::Dict(Dict::new())) };
    // FIXED (watch-at): a string/null/list "at" is no time, so the
    // sighting cannot be placed after the install and is no evidence: {}
    // (core/ raised TypeError out of last_sighting; the diagnosis caught
    // it as "nothing seen", and returning the record let ts_of raise).
    if d.get_str("at").is_some_and(|v| !matches!(v, J::Int(_) | J::Float(_) | J::Bool(_))) {
        return Ok(J::Dict(Dict::new()));
    }
    let at = at_of(d);
    if pyjson::py_lt(&at, &J::Float(since - 60.0))? {
        return Ok(J::Dict(Dict::new()));
    }
    Ok(got)
}

// ------------------------------------------------------------ waiting

#[derive(Clone, Debug)]
pub struct Job {
    pub folder: String,
    pub ours: Value,
    pub exe: String,
}

#[derive(Default)]
pub struct RecState {
    pub want: Vec<(String, Job)>,
    pub seen: Vec<(String, f64)>,
    pub stop: bool,
    pub running: bool,
}

/// Watch the folders we have installed into, and write down what starts.
///
/// One thread, one snapshot of the process table every few seconds. A
/// folder is watched until its game has been seen once, and the thread
/// stops with the last one.
pub struct Recorder {
    pub every: f64,
    pub settle: f64,
    pub record: PathBuf,
    pub state: Arc<Mutex<RecState>>,
}

fn dset<T>(v: &mut Vec<(String, T)>, k: &str, x: T) {
    match v.iter_mut().find(|(a, _)| a == k) {
        Some(e) => e.1 = x,
        None => v.push((k.to_string(), x)),
    }
}

impl Recorder {
    pub fn new(every: f64, settle: f64) -> Recorder {
        Recorder {
            every: every.max(1.0),
            settle: settle.max(0.0),
            record: record_path(),
            state: Arc::new(Mutex::new(RecState::default())),
        }
    }

    /// Watch this folder from now on (an install just finished here).
    pub fn add(&self, folder: &str, ours: &Value, exe: &str) -> PyResult<()> {
        self.add_job(folder, ours, exe)?;
        self.start();
        Ok(())
    }

    /// add() without starting the thread.
    pub fn add_job(&self, folder: &str, ours: &Value, exe: &str) -> PyResult<()> {
        let key = folder_key(folder);
        let ours = Value::Array(if val::truthy(ours) { val::iter(ours)? } else { Vec::new() });
        let job = Job { folder: pypath::pathlib_str(folder), ours, exe: exe.to_string() };
        dset(&mut self.state.lock().unwrap().want, &key, job);
        Ok(())
    }

    pub fn start(&self) {
        {
            let mut st = self.state.lock().unwrap();
            if st.running {
                return;
            }
            st.running = true;
            st.stop = false;
        }
        let (every, settle, record, state) = (self.every, self.settle, self.record.clone(), self.state.clone());
        std::thread::Builder::new()
            .name("dlss5-watch".into())
            .spawn(move || {
                run_loop(&Live, &state, every, settle, &record);
                state.lock().unwrap().running = false;
            })
            .ok();
    }

    pub fn stop(&self) {
        self.state.lock().unwrap().stop = true;
    }

    pub fn saw(&self, folder: &str) -> f64 {
        let key = folder_key(folder);
        self.state.lock().unwrap().seen.iter().find(|(k, _)| *k == key).map(|(_, t)| *t).unwrap_or(0.0)
    }
}

/// Recorder._run: until stopped or nothing is left to watch.
pub fn run_loop(sys: &dyn Sys, state: &Mutex<RecState>, every: f64, settle: f64, record: &Path) {
    let mut pending: Vec<(String, f64)> = Vec::new(); // folder -> when to read it
    loop {
        {
            let st = state.lock().unwrap();
            if st.stop || st.want.is_empty() {
                break;
            }
        }
        // A watcher must never take the window down with it: an exception
        // ends this pass, nothing more.
        let _ = (|| -> PyResult<()> {
            let ps = sys.procs();
            let now = sys.monotonic();
            let jobs = state.lock().unwrap().want.clone();
            for (key, job) in jobs {
                if let Some(i) = pending.iter().position(|(k, _)| *k == key) {
                    if now < pending[i].1 {
                        continue;
                    }
                    pending.remove(i);
                    // Settled: read it, write it down, stop watching it.
                    let found = inspect(sys, &job.folder, &job.ours, &job.exe)?;
                    if let Some(first) = found.first() {
                        remember(&job.folder, first, sys.time(), record)?;
                        let t = sys.time();
                        let mut st = state.lock().unwrap();
                        dset(&mut st.seen, &key, t);
                        st.want.retain(|(k, _)| *k != key);
                    }
                    continue;
                }
                if !from_folder(sys, &job.folder, Some(&ps), &job.exe).is_empty() {
                    // Wait before reading: the graphics DLLs are loaded when
                    // the device is created, and a proxy read three seconds in
                    // reads as missing when it is merely late.
                    dset(&mut pending, &key, now + settle);
                }
            }
            Ok(())
        })();
        sys.sleep(if pending.is_empty() { every } else { every.min(1.0) });
    }
}

/// wait_for's tick: false stops the wait.
pub type Tick<'t> = &'t mut dyn FnMut(f64, Option<&Proc>) -> bool;

/// Wait for this game to start, let it settle, then read it.
///
/// `settle` because the module list of a process three seconds old is not
/// the one it will render with. `tick(seconds_waited, proc_or_None)` is
/// called about once a second; a return of false stops the wait.
pub fn wait_for(
    sys: &dyn Sys,
    folder: &str,
    ours: &Value,
    exe: &str,
    seconds: f64,
    settle: f64,
    mut tick: Option<Tick>,
) -> PyResult<Vec<Sighting>> {
    let deadline = sys.monotonic() + seconds.max(1.0);
    let mut seen: Option<Proc> = None;
    while sys.monotonic() < deadline {
        let found = from_folder(sys, folder, None, exe);
        if let Some(f) = found.into_iter().next() {
            seen = Some(f);
            break;
        }
        if let Some(t) = tick.as_mut() {
            if !t(0.0, None) {
                return Ok(Vec::new());
            }
        }
        sys.sleep(1.0);
    }
    let Some(seen) = seen else { return Ok(Vec::new()) };
    let end = sys.monotonic() + settle;
    while sys.monotonic() < end {
        if let Some(t) = tick.as_mut() {
            if !t(settle, Some(&seen)) {
                break;
            }
        }
        sys.sleep(0.5);
    }
    let empty = Value::Array(Vec::new());
    let ours = if val::truthy(ours) { ours } else { &empty };
    inspect(sys, folder, ours, exe)
}
