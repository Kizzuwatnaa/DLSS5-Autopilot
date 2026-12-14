//! core/dlssupdate.py: keeping a game's own NVIDIA DLSS runtimes current,
//! with or without DLSS 5. Finds nvngx_dlss / dlssg / dlssd, compares them
//! with NVIDIA's newest build, replaces them, and puts the game's own back.
//!
//! The record (`dlss5-dlss-update.json` in the game's root) lists every file
//! replaced; the game's own is kept beside it as `<name>.dlss5-dlss-original`
//! which is deliberately NOT the installer's backup suffix, so the two writers stack
//! (game own, then DLSS update, then DLSS 5 install swap) and each takes back
//! only its own layer. The invariants are in the Python module's docstring;
//! the numbers below refer to them.
//!
//! The network is a `Net` (the diff hands in a fake one), the process table
//! a watch::Sys, the clock `set_clock`.
#![allow(clippy::result_large_err)]

use std::path::Path;
use std::sync::Mutex;

use dlss5_core::log;
use dlss5_core::pe;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::py::re::{Pat, Tail};
use dlss5_core::py::fs::copyfile;
pub use dlss5_core::py::path::posix_normpath;
use dlss5_core::py::{self as py, fs as pyfs, path as pp};
use dlss5_installer::write_atomic;
use dlss5_dlss::pyops;
use dlss5_games::games::{self as games, Game};
use dlss5_installbase::{BACKUP_SUFFIX, HOST_DIR, LEGACY_BACKUP_SUFFIXES, LEGACY_MANIFESTS, MANIFEST};
use dlss5_net::Net;
use dlss5_watch::Sys;

pub const FAMILIES: [(&str, &str, &str); 3] = [
    ("dlss", "nvngx_dlss.dll", "super resolution"),
    ("dlssg", "nvngx_dlssg.dll", "frame generation"),
    ("dlssd", "nvngx_dlssd.dll", "ray reconstruction"),
];

pub const RECORD: &str = "dlss5-dlss-update.json";
pub const ORIGINAL_SUFFIX: &str = ".dlss5-dlss-original";
/// a runtime restore or update found in the way
pub const DISPLACED_SUFFIX: &str = ".dlss5-dlss-displaced";
pub const PART_SUFFIX: &str = ".dlss5-dlss-part";
pub const CACHE_NAME: &str = "dlss-scan.json";

pub const ORIGINAL: &str = "original";
pub const UPDATED: &str = "updated";
pub const INSTALL: &str = "install";
pub const MISSING: &str = "missing";

// Refusal kinds, so the page can draw each one as its own state.
pub const R_32BIT: &str = "32bit";
pub const R_RUNNING: &str = "running";
pub const R_ANTICHEAT: &str = "anticheat";
pub const R_READONLY: &str = "readonly";
pub const R_OFFLINE: &str = "offline";
pub const R_NOTHING: &str = "nothing";

pub fn file_of(fam: &str) -> Option<&'static str> {
    FAMILIES.iter().find(|f| f.0 == fam).map(|f| f.1)
}

pub fn family_of(name: &str) -> Option<&'static str> {
    FAMILIES.iter().find(|f| f.1 == name).map(|f| f.0)
}

pub fn label(fam: &str) -> &'static str {
    FAMILIES.iter().find(|f| f.0 == fam).map(|f| f.2).unwrap_or("")
}

pub fn order(fam: &str) -> usize {
    FAMILIES.iter().position(|f| f.0 == fam).unwrap_or(usize::MAX)
}

// ------------------------------------------------------------- the seams

static CLOCK: Mutex<Option<f64>> = Mutex::new(None);

/// time.time(), fixed for the diff
pub fn set_clock(t: Option<f64>) {
    *CLOCK.lock().unwrap() = t;
}

fn now() -> f64 {
    if let Some(t) = *CLOCK.lock().unwrap() {
        return t;
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// What this module reaches outside the game folder through.
pub struct World<'a> {
    pub net: &'a Net,
    pub sys: &'a dyn Sys,
}

// ------------------------------------------------------------- the types

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub rel: String,
    pub family: String,
    pub version: String,
    pub state: String,
    /// the game's own version, once swapped
    pub original: String,
    /// the build this module wrote there
    pub label: String,
    /// our copy of the game's own, when present
    pub backup: Option<String>,
}

impl Entry {
    fn new(path: &str, rel: &str, family: &str, version: &str) -> Entry {
        Entry {
            path: path.into(),
            rel: rel.into(),
            family: family.into(),
            version: version.into(),
            state: ORIGINAL.into(),
            original: String::new(),
            label: String::new(),
            backup: None,
        }
    }

    pub fn name(&self) -> &'static str {
        file_of(&self.family).unwrap_or("")
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({"rel": self.rel, "family": self.family, "version": self.version, "state": self.state,
            "original": self.original, "label": self.label, "backup": self.backup.is_some()})
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub done: Vec<String>,
    pub skipped: Vec<String>,
    pub notes: Vec<String>,
    pub error: String,
    /// one of the R_ kinds when nothing was tried
    pub refused: String,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.error.is_empty() && self.refused.is_empty()
    }
}

/// One entry of the record, the keys in the order Python's dict has them.
#[derive(Clone, Debug)]
pub struct Row {
    pub path: String,
    pub family: String,
    pub original: String,
    pub written: String,
    pub size: PyInt,
    pub label: J,
    pub at: J,
    pub sha256: String,
}

impl Row {
    fn fresh(path: &str, family: &str) -> Row {
        Row {
            path: path.into(),
            family: family.into(),
            original: String::new(),
            written: String::new(),
            size: PyInt::zero(),
            label: J::s(""),
            at: J::Int(PyInt::zero()),
            sha256: String::new(),
        }
    }

    pub fn to_j(&self) -> J {
        let mut d = Dict::new();
        d.set(J::s("path"), J::s(&self.path));
        d.set(J::s("family"), J::s(&self.family));
        d.set(J::s("original"), J::s(&self.original));
        d.set(J::s("written"), J::s(&self.written));
        d.set(J::s("size"), J::Int(self.size.clone()));
        d.set(J::s("label"), self.label.clone());
        d.set(J::s("at"), self.at.clone());
        d.set(J::s("sha256"), J::s(&self.sha256));
        J::Dict(d)
    }

    fn label_str(&self) -> String {
        pyjson::py_str(&self.label)
    }
}

/// An update or restore that stops: the text, and its R_ kind ("" for none).
pub enum Fail {
    Stop(String, &'static str),
    Py(PyErr),
}

impl From<PyErr> for Fail {
    fn from(e: PyErr) -> Fail {
        Fail::Py(e)
    }
}

// "Nothing was changed" is true of one runtime; after another went through it is not
fn nothing_re() -> &'static Pat {
    static R: std::sync::OnceLock<Pat> = std::sync::OnceLock::new();
    R.get_or_init(|| Pat::new(r"[;,.]?\s*[Nn]othing was changed[.;]?", r"[;,.]?\s*[Nn]othing was changed[.;]?", Tail::None))
}

fn number_re() -> &'static Pat {
    static R: std::sync::OnceLock<Pat> = std::sync::OnceLock::new();
    R.get_or_init(|| Pat::new(r"\s*v?(\d+(?:\.\d+)*)", r"^\s*v?(\d+(?:\.\d+)*)", Tail::None))
}

// ---------------------------------------------------------------- helpers

/// installer._ver of a str
pub fn ver(s: &str) -> Vec<PyInt> {
    dlss5_installer::ver(s)
}

/// "310.9.1" from "310.9.1 (NVIDIA SDK)".
pub fn number(label: &str) -> String {
    match number_re().search(label) {
        Some(m) => m.group(label, 1).unwrap_or("").to_string(),
        None => String::new(),
    }
}

/// _number(x) for a value that may not be a str: `x or ""`, re.match.
fn number_j(v: &J) -> PyResult<String> {
    match v {
        J::Str(s) => Ok(number(s)),
        x if !x.truthy() => Ok(String::new()),
        x => Err(PyErr::new("TypeError", format!("expected string or bytes-like object, got '{}'", x.type_name()))),
    }
}

/// os.path.normcase(os.path.realpath(str(p))), abspath when realpath fails
pub fn key(p: &str) -> String {
    let p = &pp::pathlib_str(p);
    match pp::realpath(p) {
        Ok(r) => pp::normcase(&r),
        Err(_) => pp::normcase(&pp::abspath(p)),
    }
}

fn as_posix(s: &str) -> String {
    pp::pathlib_str(s).replace('\\', "/")
}

/// One spelling per file: resolved, relative to the resolved game folder.
pub fn rel_of(folder: &str, p: &str) -> String {
    let (folder, p) = (&pp::pathlib_str(folder), &pp::pathlib_str(p));
    if let (Ok(rp), Ok(rf)) = (pp::realpath(p), pp::realpath(folder)) {
        if let Ok(r) = games::relative_to(&pp::pathlib_str(&rp), &rf) {
            return as_posix(&r);
        }
    }
    match games::relative_to(&pp::pathlib_str(p), folder) {
        Ok(r) => as_posix(&r),
        Err(_) => pp::pathlib_str(p).replace('\\', "/"),
    }
}

fn is_x64(p: &str) -> bool {
    matches!(pe::exe_bitness(Path::new(p)), Ok(64))
}

fn fv(p: &str) -> String {
    pe::file_version(Path::new(p))
}

fn is_file(p: &str) -> PyResult<bool> {
    pyfs::is_file(p)
}

fn exists(p: &str) -> PyResult<bool> {
    pyfs::exists(p)
}

fn with_suffix_name(p: &str, s: &str) -> String {
    pp::with_name(p, &format!("{}{s}", pp::name(p)))
}

/// The DLSS 5 install's backup beside this runtime, when it swapped it.
pub fn install_backup(p: &str) -> PyResult<Option<String>> {
    let mut sufs = vec![BACKUP_SUFFIX];
    sufs.extend(LEGACY_BACKUP_SUFFIXES);
    for s in sufs {
        let b = with_suffix_name(p, s);
        if is_file(&b)? {
            return Ok(Some(b));
        }
    }
    Ok(None)
}

pub fn ours(p: &str) -> String {
    with_suffix_name(p, ORIGINAL_SUFFIX)
}

/// p.stat().st_size, -1 on OSError
pub fn size(p: &str) -> PyResult<i64> {
    match pyfs::stat_raw(p) {
        Ok((_, s)) => Ok(s as i64),
        Err(e) if e.isa("OSError") => Ok(-1),
        Err(e) => Err(e),
    }
}

/// Two files of one build (version and size) - a copy, not a swap.
pub fn same_build(a: &str, b: &str) -> PyResult<bool> {
    let va = fv(a);
    if va.is_empty() || ver(&va) != ver(&fv(b)) {
        return Ok(false);
    }
    let sa = size(a)?;
    Ok(sa == size(b)? && sa >= 0)
}

/// f"{ex.strerror or ex}"
fn strerror_or(e: &PyErr) -> String {
    e.strerror().filter(|s| !s.is_empty()).unwrap_or_else(|| e.msg.clone())
}

/// Rename a file out of the way, never over another file.
pub fn set_aside(p: &str, suffix: &str) -> PyResult<String> {
    let stamp = now().trunc() as i64;
    for n in 0..100 {
        let tail = if n > 0 { format!("-{n}") } else { String::new() };
        let target = pp::with_name(p, &format!("{}{suffix}-{stamp}{tail}", pp::name(p)));
        if !exists(&target)? {
            pyfs::replace(p, &target)?;
            return Ok(target);
        }
    }
    Err(PyErr::new("OSError", format!("no free name to set {} aside", pp::name(p))))
}

// ---------------------------------------------------------------- the record

pub fn record_path(g: &Game) -> String {
    pp::pjoin(&g.folder, RECORD)
}

fn sget<'a>(d: &'a Dict, k: &str) -> Option<&'a J> {
    d.get_str(k)
}

fn str_or_empty(v: Option<&J>) -> String {
    match v {
        Some(x) if x.truthy() => pyjson::py_str(x),
        _ => String::new(),
    }
}

/// The record's entries that are safe to act on (invariant 7).
pub fn load_record(g: &Game) -> PyResult<Vec<Row>> {
    let p = record_path(g);
    let text = match py::os::read_text_py(Path::new(&p)) {
        Ok(t) => t,
        Err(e) if e.isa("OSError") || e.isa("ValueError") => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    // FIXED (dlssupdate-record): a record nested too deep raised
    // RecursionError out of load_record (scan, update, restore and settle
    // all broke for that game); it is an unreadable record, so empty.
    let Ok(data) = pyjson::loads_py(&text) else { return Ok(vec![]) };
    let rows = match &data {
        J::Dict(d) => sget(d, "files").cloned(),
        _ => None,
    };
    let rows = match rows {
        Some(J::List(l)) => l,
        _ => vec![],
    };
    let mut out: Vec<Row> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let install_dir = g.install_dir();
    for e in rows {
        let J::Dict(e) = e else { continue };
        let Some(J::Str(rel)) = sget(&e, "path").cloned() else { continue };
        // FIXED (dlssupdate-record, #69's class): a "family" that is a list
        // or dict raised TypeError (unhashable) out of the whole record; it
        // is an entry not safe to act on, skipped like an unknown family.
        let fam = match sget(&e, "family") {
            Some(J::Str(s)) if file_of(s).is_some() => s.clone(),
            _ => continue,
        };
        let mut target = None;
        for (base, absolute) in [(&g.folder, false), (&install_dir, true)] {
            match dlss5_net::net::inside(base, &rel, absolute) {
                Ok(t) => {
                    target = Some(t.to_string_lossy().into_owned());
                    break;
                }
                Err(x) if x.isa("OutsideError") || x.isa("OSError") => continue,
                Err(x) => return Err(x),
            }
        }
        let Some(target) = target else {
            log::write(&format!("dlss update record: ignored an entry outside the game folder: {rel}"), "warn");
            continue;
        };
        let want = file_of(&fam).unwrap_or("");
        if pp::name(&target).to_lowercase() != want {
            log::write(&format!("dlss update record: ignored an entry that is not a {want}: {rel}"), "warn");
            continue;
        }
        let mut rel = posix_normpath(&rel.replace('\\', "/"));
        // one entry per FILE: an absolute and a relative spelling of one
        // runtime would otherwise be two entries, one of them always stale
        let ident = key(&target);
        if seen.contains(&ident) {
            continue;
        }
        seen.push(ident);
        if pp::is_absolute(&rel) {
            rel = rel_of(&g.folder, &target);
        }
        let size = match sget(&e, "size") {
            // FIXED (dlssupdate-record): 1e400 raised OverflowError; a size
            // that does not read is 0 (unknown), whatever the reason.
            Some(v) if v.truthy() => pyjson::int_of(v).unwrap_or_else(|_| PyInt::zero()),
            _ => PyInt::zero(),
        };
        let digest = str_or_empty(sget(&e, "sha256")).to_lowercase();
        let good = digest.chars().count() == 64 && digest.chars().all(|c| "0123456789abcdef".contains(c));
        let at = match sget(&e, "at") {
            Some(v) if v.truthy() => v.clone(),
            _ => J::Int(PyInt::zero()),
        };
        out.push(Row {
            path: rel,
            family: fam,
            original: str_or_empty(sget(&e, "original")),
            written: str_or_empty(sget(&e, "written")),
            size,
            label: J::Str(str_or_empty(sget(&e, "label"))),
            at,
            sha256: if good { digest } else { String::new() },
        });
    }
    Ok(out)
}

pub fn save_record(g: &Game, rows: &[Row]) -> PyResult<()> {
    let p = record_path(g);
    if rows.is_empty() {
        match pyfs::unlink(&p) {
            Ok(()) => {}
            Err(e) if e.isa("OSError") => {}
            Err(e) => return Err(e),
        }
        return Ok(());
    }
    let mut d = Dict::new();
    d.set(J::s("tool"), J::s("dlss5-autopilot"));
    d.set(J::s("kind"), J::s("dlss-update"));
    d.set(J::s("version"), J::Int(PyInt::from_i64(1)));
    d.set(J::s("files"), J::List(rows.iter().map(Row::to_j).collect()));
    let text = pyjson::dumps(&J::Dict(d), Some(2), true).map_err(|c| PyErr::new(c, ""))?;
    write_atomic(&p, &text)
}

fn find(rows: &[Row], rel: &str) -> Option<usize> {
    let low = rel.to_lowercase();
    rows.iter().position(|r| r.path.to_lowercase() == low)
}

/// Is the file on disk, byte for byte, what this module wrote there?
pub fn written_here(p: &str, r: &Row) -> bool {
    if r.sha256.chars().count() != 64 {
        return false;
    }
    matches!(dlss5_net::net::sha256(Path::new(p)), Ok(h) if h == r.sha256)
}

/// Is the file on disk still what this module wrote?
pub fn matches(p: &str, version: &str, r: &Row) -> PyResult<bool> {
    if r.written.is_empty() || version.is_empty() {
        return Ok(false);
    }
    if ver(version) != ver(&r.written) {
        return Ok(false);
    }
    Ok(r.size.is_zero() || r.size.cmp_i64(size(p)?) == std::cmp::Ordering::Equal)
}

// ---------------------------------------------------------------- finding

fn add_root(roots: &mut Vec<String>, r: &str) {
    if !roots.iter().any(|x| pp::eq(x, r)) {
        roots.push(r.to_string());
    }
}

/// Every path a DLSS 5 install recorded as written, as comparable keys.
pub fn manifest_files(g: &Game, extra_dirs: &[String]) -> PyResult<Vec<String>> {
    let folder = g.folder.clone();
    let mut roots: Vec<String> = Vec::new();
    add_root(&mut roots, &g.install_dir());
    add_root(&mut roots, &folder);
    for d in extra_dirs {
        add_root(&mut roots, d);
    }
    if let Ok(list) = dlss5_prefs::installs() {
        for d in list {
            let dp = pp::pathlib_str(&d);
            if pp::eq(&dp, &folder) || pp::parents_str(&dp).iter().any(|x| pp::eq(x, &folder)) {
                add_root(&mut roots, &dp);
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut names = vec![MANIFEST];
    names.extend(LEGACY_MANIFESTS);
    for r in &roots {
        for name in &names {
            let m = pp::pjoin(r, name);
            match is_file(&m) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(e) if e.isa("OSError") || e.isa("ValueError") => continue,
                Err(e) => return Err(e),
            }
            let text = match py::os::read_text_replace(Path::new(&m)) {
                Ok(t) => t,
                Err(_) => continue,
            };
            // FIXED (dlssupdate-record): a too-deep install record is
            // unreadable like a broken one, not a RecursionError.
            let Ok(data) = pyjson::loads_py(&text) else { continue };
            let files = match &data {
                J::Dict(d) => {
                    let a = sget(d, "files").filter(|v| v.truthy());
                    let b = sget(d, "dosyalar").filter(|v| v.truthy());
                    a.or(b).cloned().unwrap_or(J::List(vec![]))
                }
                _ => J::List(vec![]),
            };
            if let J::List(l) = files {
                for f in l {
                    if let J::Str(f) = f {
                        let low = f.to_lowercase();
                        if FAMILIES.iter().any(|x| low.ends_with(x.1)) {
                            let k = key(&pp::pjoin(r, &f));
                            if !out.contains(&k) {
                                out.push(k);
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

// find_dlss_files stops after this many matches; a remembered walk with
// fewer ran to its end (or to the budget, which a narrower walk would hit too).
const WALK_MATCH_STOP: usize = 6;

/// The three runtimes under the folder, from detection's walk when it has one.
/// Asking again with three names is another key in the walk cache, so the
/// page's read 5 s after start walked every game a second time.
pub fn walk_hits(g: &Game, folder: &str) -> Vec<String> {
    let names: Vec<&str> = FAMILIES.iter().map(|f| f.1).collect();
    let inst = g.install_dir();
    let wide_key: (String, String, Vec<String>) = (
        dlss5_dlss::walk_key(folder),
        dlss5_dlss::walk_key(&inst),
        dlss5_dlss::DLSS_FILES.iter().map(|s| s.to_string()).collect(),
    );
    if dlss5_dlss::walk_cache_keys().contains(&wide_key) {
        // a remembered hit: walked() answers it from the cache
        let wide = dlss5_dlss::walked(folder, Some(&inst), &dlss5_dlss::DLSS_FILES);
        if wide.len() < WALK_MATCH_STOP {
            return wide
                .into_iter()
                .filter(|h| {
                    let t = h.replace('\\', "/");
                    let last = t.rsplit('/').next().unwrap_or("").to_lowercase();
                    names.contains(&last.as_str())
                })
                .collect();
        }
    }
    dlss5_dlss::walked(folder, None, &names)
}

pub fn candidates(g: &Game, fresh: bool) -> PyResult<Vec<String>> {
    let folder = g.folder.clone();
    if fresh {
        dlss5_dlss::forget_walk(Some(&folder));
    }
    let mut found: Vec<String> = Vec::new();
    // The same bounded, remembered walk detection uses (scan budgets),
    // asked only for the three runtimes this page is about.
    for h in walk_hits(g, &folder) {
        found.push(pp::pjoin(&folder, &h));
    }
    let mut bases: Vec<String> = Vec::new();
    add_root(&mut bases, &g.install_dir());
    add_root(&mut bases, &folder);
    for base in &bases {
        for f in FAMILIES {
            let p = pp::pjoin(base, f.1);
            if is_file(&p)? {
                found.push(p);
            }
        }
    }
    // A file this module updated is looked at even when the walk ran out of
    // budget before reaching it: the record knows where it is.
    for r in load_record(g)? {
        let p = pp::pjoin(&folder, &r.path);
        if is_file(&p)? {
            found.push(p);
        }
    }
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for p in found {
        let k = key(&p);
        if !seen.contains(&k) && family_of(&pp::name(&p).to_lowercase()).is_some() {
            seen.push(k);
            out.push(p);
        }
    }
    Ok(out)
}

/// The DLSS runtimes this game loads, with what each one is. Read-only.
pub fn scan(g: &Game, fresh: bool) -> PyResult<Vec<Entry>> {
    if !pyjson::py_eq(&g.bitness, &J::Int(PyInt::from_i64(64))) {
        return Ok(vec![]);
    }
    let folder = g.folder.clone();
    let cands = candidates(g, fresh)?;
    let rows = load_record(g)?;
    let written = if cands.is_empty() {
        vec![]
    } else {
        let mut parents: Vec<String> = Vec::new();
        for p in &cands {
            add_root(&mut parents, &pp::parent(p));
        }
        manifest_files(g, &parents)?
    };
    let mut out: Vec<Entry> = Vec::new();
    for p in &cands {
        let rel = rel_of(&folder, p);
        if pp::parts(&pp::pathlib_str(&rel)).iter().any(|x| x.to_lowercase() == HOST_DIR) {
            continue;
        }
        if !is_x64(p) {
            continue;
        }
        let ibak = install_backup(p)?;
        if ibak.is_none() && written.contains(&key(p)) {
            continue; // our own file, never the game's
        }
        let fam = family_of(&pp::name(p).to_lowercase()).unwrap_or("");
        let mut e = Entry::new(p, &rel, fam, &fv(p));
        let r = find(&rows, &rel).map(|i| &rows[i]);
        let bak = ours(p);
        let has_bak = is_file(&bak)?;
        if ibak.is_some() {
            // the DLSS 5 install's layer is on top - even when it wrote the
            // very build this module wrote before it
            e.state = INSTALL.into();
            if has_bak {
                e.backup = Some(bak.clone());
                e.original = match r {
                    Some(r) => r.original.clone(),
                    None => fv(&bak),
                };
            }
        } else if r.is_some() && matches(p, &e.version, r.unwrap())? {
            let r = r.unwrap();
            e.state = UPDATED.into();
            e.original = r.original.clone();
            e.label = r.label_str();
            e.backup = if has_bak { Some(bak.clone()) } else { None };
        } else if has_bak && !same_build(p, &bak)? {
            // Our copy of the game's own, beside a runtime that is not what
            // the record says was written: restorable; restore sets the file
            // there aside.
            e.state = UPDATED.into();
            e.backup = Some(bak.clone());
            e.original = fv(&bak);
        }
        out.push(e);
    }
    for r in &rows {
        let p = pp::pjoin(&folder, &r.path);
        if !exists(&p)? && is_file(&ours(&p))? {
            let mut e = Entry::new(&p, &r.path, &r.family, "");
            e.state = MISSING.into();
            e.original = r.original.clone();
            e.label = r.label_str();
            e.backup = Some(ours(&p));
            out.push(e);
        }
    }
    out.sort_by_cached_key(|e| (order(&e.family), e.rel.to_lowercase()));
    Ok(out)
}

// ---------------------------------------------------------------- newest

static NEWEST: Mutex<Option<Vec<(String, J)>>> = Mutex::new(None);

pub fn forget_newest() {
    *NEWEST.lock().unwrap() = None;
}

fn catalog_j(c: &dlss5_net::sources::Catalog) -> J {
    let mut d = Dict::new();
    for (fam, entries) in c {
        let rows = entries
            .iter()
            .map(|e| {
                // sources.nvidia_dlss's own key order
                let mut x = Dict::new();
                x.set(J::s("tag"), J::s(&e.tag));
                x.set(J::s("label"), J::s(&e.label));
                x.set(J::s("url"), pyjson::from_serde(&e.url));
                x.set(J::s("size"), pyjson::from_serde(&e.size));
                if let Some(r) = &e.raw {
                    x.set(J::s("raw"), J::s(r));
                }
                x.set(J::s("key"), J::List(e.key.iter().map(|k| J::Int(PyInt::from_i64(*k))).collect()));
                J::Dict(x)
            })
            .collect();
        d.set(J::s(fam), J::List(rows));
    }
    J::Dict(d)
}

fn x_get<'a>(x: &'a J, k: &str) -> Option<&'a J> {
    match x {
        J::Dict(d) => d.get_str(k),
        _ => None,
    }
}

/// {family: catalog entry + "version"} - NVIDIA's own newest per family.
/// Remembered for the run once it has an answer; `refresh` asks again.
pub fn newest(w: &World, catalog: Option<&J>, refresh: bool) -> PyResult<Vec<(String, J)>> {
    let remember = catalog.is_none();
    if refresh && catalog.is_none() {
        // sources remembers the tag for the run as well; forgetting only
        // ours would read the same old answer back.
        w.net.state.lock().unwrap().nvidia = None;
    }
    let owned;
    let catalog: &J = match catalog {
        Some(c) => c,
        None => {
            if let Some(n) = NEWEST.lock().unwrap().as_ref() {
                if !n.is_empty() && !refresh {
                    return Ok(n.clone());
                }
            }
            owned = catalog_j(&w.net.nvidia_dlss());
            &owned
        }
    };
    let cat = if catalog.truthy() { catalog.clone() } else { J::Dict(Dict::new()) };
    let mut out: Vec<(String, J)> = Vec::new();
    for f in FAMILIES {
        let got = pyops::get(&cat, f.0)?.cloned().unwrap_or(J::Null);
        let got = if got.truthy() { got } else { J::List(vec![]) };
        let mut entries: Vec<J> = Vec::new();
        for x in pyjson::iter_j(&got)? {
            if matches!(x, J::Dict(_)) && x_get(&x, "url").map(J::truthy).unwrap_or(false) {
                entries.push(x);
            }
        }
        if entries.is_empty() {
            continue;
        }
        let label_of = |x: &J| -> String {
            match x_get(x, "label") {
                Some(v) => pyjson::py_str(v),
                None => String::new(),
            }
        };
        let mut best = 0;
        let mut best_k = ver(&number(&label_of(&entries[0])));
        for (i, x) in entries.iter().enumerate().skip(1) {
            let k = ver(&number(&label_of(x)));
            if k > best_k {
                best = i;
                best_k = k;
            }
        }
        let mut b = match &entries[best] {
            J::Dict(d) => d.clone(),
            _ => Dict::new(),
        };
        b.set(J::s("version"), J::s(&number(&label_of(&entries[best]))));
        out.push((f.0.to_string(), J::Dict(b)));
    }
    if remember && !out.is_empty() {
        *NEWEST.lock().unwrap() = Some(out.clone());
    }
    Ok(out)
}

/// Is there a newer build than the one on disk? Never for an install's swap.
pub fn outdated(e: &Entry, new: Option<&J>) -> PyResult<bool> {
    let Some(new) = new.filter(|n| n.truthy()) else { return Ok(false) };
    if e.state == INSTALL || e.state == MISSING || e.version.is_empty() {
        return Ok(false);
    }
    let nl = x_get(new, "label").cloned().unwrap_or(J::Null);
    if !e.label.is_empty() && pyjson::py_eq(&J::s(&e.label), &nl) {
        // NVIDIA versions each runtime on its own: a file written from this
        // build is current even when its stamp reads lower than the SDK tag.
        return Ok(false);
    }
    let nv = match x_get(new, "version") {
        Some(J::Str(s)) => s.clone(),
        Some(v) if !v.truthy() => String::new(),
        Some(v) => {
            return Err(PyErr::new("TypeError", format!("expected string or bytes-like object, got '{}'", v.type_name())))
        }
        None => String::new(),
    };
    Ok(ver(&e.version) < ver(&nv))
}

// ---------------------------------------------------------------- guards

/// The name of a process running out of the game's folder, or "".
pub fn running(w: &World, g: &Game, all: Option<&[dlss5_watch::Proc]>) -> String {
    let mut ps = dlss5_watch::from_folder(w.sys, &g.folder, all, "");
    if ps.is_empty() && !pp::eq(&g.install_dir(), &g.folder) {
        ps = dlss5_watch::from_folder(w.sys, &g.install_dir(), all, "");
    }
    ps.first().map(|p| p.name.clone()).unwrap_or_default()
}

fn hold_key(g: &Game) -> String {
    pp::normcase(&g.folder)
}

/// Did the person mark this game "keep its own"? (#856)
pub fn held(g: &Game) -> bool {
    let r = (|| -> PyResult<bool> {
        let v = dlss5_prefs::get("dlss_hold", J::Null).map_err(|c| PyErr::new(c, ""))?;
        let v = if v.truthy() { v } else { J::List(vec![]) };
        let k = hold_key(g);
        Ok(pyjson::iter_j(&v)?.iter().any(|x| matches!(x, J::Str(s) if pp::normcase(s) == k)))
    })();
    r.unwrap_or(false)
}

pub fn set_held(g: &Game, on: bool) -> PyResult<()> {
    let key = hold_key(g);
    if key.is_empty() {
        return Ok(());
    }
    let v = dlss5_prefs::get("dlss_hold", J::Null).map_err(|c| PyErr::new(c, ""))?;
    // FIXED (dlssupdate-held): a hand-edited dlss_hold that is not a list
    // (a number raised TypeError, a string was kept as its letters) is
    // read as empty, as held() already reads it.
    let v = if matches!(v, J::List(_)) { v } else { J::List(vec![]) };
    let mut cur: Vec<J> =
        pyjson::iter_j(&v)?.into_iter().filter(|x| matches!(x, J::Str(s) if pp::normcase(s) != key)).collect();
    if on {
        cur.push(J::s(&g.folder));
    }
    dlss5_prefs::set_("dlss_hold", J::List(cur)).map_err(|c| PyErr::new(c, ""))
}

pub fn anticheat_name(g: &Game) -> String {
    anticheat_info(g).0
}

/// (the anti-cheat's name, "found: <files>") or ("", "").
pub fn anticheat_info(g: &Game) -> (String, String) {
    let f = dlss5_anticheat::detect(Path::new(&g.install_dir()), Path::new(&g.folder));
    if f.present() {
        (f.summary(), f.found())
    } else {
        (String::new(), String::new())
    }
}

/// "" when a file can be created here, else where Windows refused.
pub fn probe_write(folder: &str) -> String {
    let folder = &pp::pathlib_str(folder);
    match dlss5_installer::write_probe(folder, ".dlss5-dlss-write-test-") {
        Ok(()) => String::new(),
        Err(e) if e.isa("OSError") => {
            let why = e.strerror().filter(|s| !s.is_empty()).unwrap_or_else(|| e.cls.clone());
            format!("Windows refused to write into {folder} ({why}).{}", games_hint(folder))
        }
        Err(e) => format!("Windows refused to write into {folder} ({}).{}", e.cls, games_hint(folder)),
    }
}

pub fn games_hint(folder: &str) -> String {
    if games::is_locked_store_path(folder) {
        return format!(" {}", games::XBOX_HINT);
    }
    " Close the game and its launcher; if it is still refused, the folder needs administrator rights.".into()
}

fn guards(w: &World, g: &Game, allow_anticheat: bool, rep: &mut Report) -> bool {
    if !pyjson::py_eq(&g.bitness, &J::Int(PyInt::from_i64(64))) {
        rep.refused = R_32BIT.into();
        rep.error = "Only 64-bit games are offered: NVIDIA publishes these runtimes for 64-bit Windows.".into();
        return false;
    }
    let name = running(w, g, None);
    if !name.is_empty() {
        rep.refused = R_RUNNING.into();
        rep.error = format!(
            "{name} is running from this game's folder. Close it first - Windows does not let \
anything replace a file a running program has open."
        );
        return false;
    }
    let ac = anticheat_name(g);
    if !ac.is_empty() && !allow_anticheat {
        rep.refused = R_ANTICHEAT.into();
        rep.error = format!(
            "{ac} is installed with this game. An anti-cheat can treat a changed DLSS file as \
tampering; for anything played online, keep the game's own."
        );
        return false;
    }
    true
}

fn gname(g: &Game) -> String {
    g.name.py_str()
}

// ---------------------------------------------------------------- acting

/// Drop record entries whose file is no longer what was written
/// (invariant 5). Never deletes a backup that is not an exact copy.
pub fn settle(g: &Game) -> PyResult<Vec<String>> {
    let rows = load_record(g)?;
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let folder = g.folder.clone();
    let mut keep: Vec<Row> = Vec::new();
    let mut said: Vec<String> = Vec::new();
    for r in &rows {
        let p = pp::pjoin(&folder, &r.path);
        let name = pp::name(&p);
        let bak = ours(&p);
        if !exists(&p)? {
            if is_file(&bak)? {
                keep.push(r.clone()); // restore puts the game's own back (invariant 6)
            } else {
                said.push(format!("{name} is no longer at {}", r.path));
            }
            continue;
        }
        let v = fv(&p);
        if matches(&p, &v, r)? || install_backup(&p)?.is_some() {
            keep.push(r.clone());
            continue;
        }
        let vv = if v.is_empty() { "another build".to_string() } else { v.clone() };
        if is_file(&bak)? {
            let old = fv(&bak);
            if same_build(&p, &bak)? {
                // The launcher put exactly the game's own back: the backup is a
                // second copy of the file on disk, and only then is it removed.
                match pyfs::unlink(&bak) {
                    Ok(()) => {}
                    Err(e) if e.isa("OSError") => {}
                    Err(e) => return Err(e),
                }
                said.push(format!("{name}: the game's own {v} is back (a launcher verified its files)"));
            } else {
                // Anything else keeps the game's own where scan and restore
                // find it, and keeps the entry.
                keep.push(r.clone());
                said.push(format!(
                    "{name}: changed to {vv} since the update; restore original still puts the game's own {old} back"
                ));
            }
        } else {
            said.push(format!("{name}: changed to {vv} by something else - left as it is"));
        }
    }
    if keep.len() != rows.len() {
        match save_record(g, &keep) {
            Ok(()) => {}
            Err(e) if e.isa("OSError") => said.push(format!("the record could not be written ({})", e.msg)),
            Err(e) => return Err(e),
        }
    }
    for s in &said {
        log::write(&format!("dlss update, {}: {s}", gname(g)), "info");
    }
    Ok(said)
}

fn copy_whole(src: &str, dst: &str) -> PyResult<()> {
    let part = with_suffix_name(dst, PART_SUFFIX);
    let r = (|| -> PyResult<()> {
        copyfile(src, &part)?;
        if size(&part)? != size(src)? {
            return Err(PyErr::new("OSError", format!("the copy of {} came out short", pp::name(src))));
        }
        pyfs::replace(&part, dst)
    })();
    match pyfs::unlink(&part) {
        Ok(()) => {}
        Err(e) if e.isa("OSError") => {}
        Err(e) => return Err(e),
    }
    r
}

fn first_line(e: &PyErr) -> String {
    if e.msg.is_empty() {
        return String::new();
    }
    py::splitlines(&e.msg).first().map(|s| s.to_string()).unwrap_or_default()
}

fn bget<'a>(b: &'a J, k: &str) -> PyResult<&'a J> {
    match b {
        J::Dict(d) => d.get_str(k).ok_or_else(|| PyErr::new("KeyError", pyjson::str_repr(k))),
        _ => Err(PyErr::new("TypeError", format!("'{}' object is not subscriptable", b.type_name()))),
    }
}

fn replace_one(w: &World, g: &Game, e: &Entry, build: &J, progress: Option<&mut dyn FnMut(i64, i64)>) -> Result<String, Fail> {
    let folder = pp::parent(&e.path);
    let why = probe_write(&folder);
    if !why.is_empty() {
        return Err(Fail::Stop(why, R_READONLY));
    }
    let got = (|| -> PyResult<String> {
        let url = bget(build, "url")?;
        let lbl = pyjson::py_str(bget(build, "label")?);
        let J::Str(url) = url else {
            return Err(PyErr::new("TypeError", "the url is not text"));
        };
        let p = w.net.download(url, &format!("{}-{lbl}.dll", e.family), progress, false, 4)?;
        Ok(p.to_string_lossy().into_owned())
    })();
    let got = match got {
        Ok(p) => p,
        Err(ex) => {
            return Err(Fail::Stop(
                format!("{} could not be downloaded: {}. Nothing was changed.", e.name(), first_line(&ex)),
                R_OFFLINE,
            ))
        }
    };
    let (mut ok, mut why) = dlss5_installer::is_win64_dll(&got, 200_000);
    // FIXED (dlssupdate-catalog): a published size that does not read
    // ("abc", [1], 1e400) raised out of the update outside any try; it is
    // an unknown size, so the size check is skipped.
    let want = match x_get(build, "size") {
        Some(v) if v.truthy() => pyjson::int_of(v).unwrap_or_else(|_| PyInt::zero()),
        _ => PyInt::zero(),
    };
    if ok && !want.is_zero() && want.cmp_i64(size(&got)?) != std::cmp::Ordering::Equal {
        ok = false;
        why = format!("the download is {} bytes where {want} were published", size(&got)?);
    }
    if !ok {
        match pyfs::unlink(&got) {
            Ok(()) => {}
            Err(x) if x.isa("OSError") => {}
            Err(x) => return Err(x.into()),
        }
        return Err(Fail::Stop(format!("{}: {why}. Nothing was changed.", e.name()), ""));
    }
    // Invariant 8: re-read it now. A launcher or an install may have
    // written this very file in the meantime.
    let here = is_file(&e.path)?;
    let now_v = if here { fv(&e.path) } else { String::new() };
    if !is_file(&e.path)? || ver(&now_v) != ver(&e.version) || install_backup(&e.path)?.is_some() {
        return Err(Fail::Stop(
            format!(
                "{} changed while the update was downloading ({} -> {}). Nothing was changed; check again.",
                e.name(),
                if e.version.is_empty() { "?" } else { &e.version },
                if now_v.is_empty() { "gone" } else { &now_v }
            ),
            "",
        ));
    }
    let mut rows = load_record(g)?;
    let mut ri = find(&rows, &e.rel);
    let bak = ours(&e.path);
    let mut made = false;
    let mut aside: Option<String> = None;
    let m = match ri {
        Some(i) => matches(&e.path, &e.version, &rows[i])?,
        None => false,
    };
    if m && is_file(&bak)? {
        // our own build, the game's own beside it: that backup stands
    } else if m && written_here(&e.path, &rows[ri.unwrap()]) {
        // Our own build with the game's copy gone. A "backup" made now
        // would be OUR build filed as the game's own; the bytes must be the
        // ones this module wrote (invariant 7).
        log::write(
            &format!(
                "dlss update: the backup of the game's own {} is gone; {} there is the build this tool wrote, so it is not backed up",
                e.name(),
                e.version
            ),
            "warn",
        );
    } else if !is_file(&bak)? {
        // Invariant 2/7: no copy of what is there yet, and it is not the
        // build the record says was written - so it is the game's.
        if let Err(ex) = copy_whole(&e.path, &bak) {
            if !ex.isa("OSError") {
                return Err(ex.into());
            }
            return Err(Fail::Stop(
                format!("the game's own {} could not be backed up ({}); nothing was changed.", e.name(), ex.msg),
                R_READONLY,
            ));
        }
        made = true;
        if ri.is_none() {
            rows.push(Row::fresh(&e.rel, &e.family));
            ri = Some(rows.len() - 1);
        }
        rows[ri.unwrap()].original = e.version.clone();
    } else {
        // A backup of the game's own is there, and the file is not a build
        // this module wrote (the record is gone, or the file changed since).
        if !same_build(&e.path, &bak)? {
            match set_aside(&e.path, DISPLACED_SUFFIX) {
                Ok(t) => aside = Some(t),
                Err(ex) if ex.isa("OSError") => {
                    return Err(Fail::Stop(
                        format!(
                            "Windows refused to move {} aside ({}). Nothing was changed.",
                            e.path,
                            strerror_or(&ex)
                        ),
                        R_READONLY,
                    ))
                }
                Err(ex) => return Err(ex.into()),
            }
        }
        if ri.is_none() {
            rows.push(Row::fresh(&e.rel, &e.family));
            ri = Some(rows.len() - 1);
        }
        rows[ri.unwrap()].original = fv(&bak);
    }
    if let Err(ex) = copy_whole(&got, &e.path) {
        if !ex.isa("OSError") {
            return Err(ex.into());
        }
        if let Some(a) = &aside {
            let _ = pyfs::replace(a, &e.path);
        }
        if made {
            let _ = pyfs::unlink(&bak); // the game's own is still in place
        }
        return Err(Fail::Stop(
            format!(
                "Windows refused to replace {} ({}). Nothing was changed. \
Close the game and its launcher; a read-only file needs its attribute cleared.",
                e.path,
                strerror_or(&ex)
            ),
            R_READONLY,
        ));
    }
    let was = e.version.clone();
    let digest = dlss5_net::net::sha256(Path::new(&e.path)).unwrap_or_default();
    let written = {
        let v = fv(&e.path);
        if v.is_empty() {
            number_j(bget(build, "label")?)?
        } else {
            v
        }
    };
    let blabel = bget(build, "label")?.clone();
    let sz = size(&e.path)?;
    let i = ri.expect("a row");
    let r = &mut rows[i];
    r.written = written;
    r.size = PyInt::from_i64(sz);
    r.label = blabel;
    r.at = J::Int(PyInt::from_i64(now().round_ties_even() as i64));
    r.sha256 = digest;
    let line = format!(
        "{}  {} -> {}",
        label(&e.family),
        if was.is_empty() { "?" } else { &was },
        rows[i].written
    );
    match save_record(g, &rows) {
        Ok(()) => {}
        // The backup beside it still makes it restorable (scan adopts it).
        Err(ex) if ex.isa("OSError") => log::write(&format!("dlss update record not written: {}", ex.msg), "warn"),
        Err(ex) => return Err(ex.into()),
    }
    Ok(match aside {
        Some(a) => format!("{line} (the file that was there is kept as {})", pp::name(&a)),
        None => line,
    })
}

fn fam_wanted(families: Option<&J>, fam: &str) -> PyResult<bool> {
    match families {
        None => Ok(true),
        Some(f) => pyops::contains(f, fam),
    }
}

/// Replace the game's DLSS runtimes with NVIDIA's newest (or `build`).
/// `families` limits it; None is every outdated one.
pub fn update(
    w: &World,
    g: &Game,
    families: Option<&J>,
    build: Option<&str>,
    allow_anticheat: bool,
    catalog: Option<&J>,
    mut progress: Option<&mut dyn FnMut(i64, i64)>,
) -> PyResult<Report> {
    let mut rep = Report::default();
    if !guards(w, g, allow_anticheat, &mut rep) {
        return Ok(rep);
    }
    rep.notes.extend(settle(g)?);
    let mut entries = Vec::new();
    for e in scan(g, false)? {
        if fam_wanted(families, &e.family)? {
            entries.push(e);
        }
    }
    if entries.is_empty() {
        rep.refused = R_NOTHING.into();
        rep.error = "No 64-bit DLSS runtime of this game was found to update.".into();
        return Ok(rep);
    }
    let news = newest(w, catalog, false)?;
    if news.is_empty() {
        rep.refused = R_OFFLINE.into();
        rep.error = "NVIDIA's build list could not be read (raw.githubusercontent.com). \
Check the connection and try again."
            .into();
        return Ok(rep);
    }
    let build = build.filter(|b| !b.is_empty());
    for e in &entries {
        let lab = label(&e.family);
        if e.state == INSTALL {
            rep.skipped.push(format!("{lab}: set by the DLSS 5 install - change it in the game's settings"));
            continue;
        }
        if e.state == MISSING {
            rep.skipped.push(format!("{lab}: the file is gone - restore original puts the game's own back"));
            continue;
        }
        let Some(mut new) = news.iter().find(|(f, _)| *f == e.family).map(|(_, v)| v.clone()) else {
            rep.skipped.push(format!("{lab}: NVIDIA publishes no build of it"));
            continue;
        };
        if let Some(b) = build {
            let pool_src = match catalog {
                Some(c) => c.clone(),
                None => catalog_j(&w.net.nvidia_dlss()),
            };
            let pool = pyops::get(&pool_src, &e.family)?.cloned().unwrap_or(J::Null);
            // FIXED (dlssupdate-catalog): a pool that is not a list, or an
            // entry in it that is not a dict with a label, raised
            // AttributeError/KeyError out of the update; such an entry is
            // not a build.
            let pool = match pool {
                J::List(l) => l,
                _ => vec![],
            };
            let mut wanted = None;
            for x in pool {
                if !matches!(&x, J::Dict(d) if d.get_str("label").is_some()) {
                    continue;
                }
                let lb = pyops::get(&x, "label")?.cloned().unwrap_or(J::Null);
                let hit = pyjson::py_eq(&lb, &J::s(b))
                    || pyjson::py_eq(&pyops::get(&x, "tag")?.cloned().unwrap_or(J::Null), &J::s(b));
                if hit {
                    wanted = Some(x);
                    break;
                }
            }
            let Some(wanted) = wanted else {
                rep.skipped.push(format!("{lab}: no build {b}"));
                continue;
            };
            let v = number_j(bget(&wanted, "label")?)?;
            let mut d = match wanted {
                J::Dict(d) => d,
                _ => Dict::new(),
            };
            d.set(J::s("version"), J::s(&v));
            new = J::Dict(d);
        } else if !outdated(e, Some(&new))? {
            rep.skipped.push(format!("{lab}: {} is current", e.version));
            continue;
        }
        // `progress(done, total)` follows each download
        match replace_one(w, g, e, &new, progress.as_mut().map(|p| &mut **p as &mut dyn FnMut(i64, i64))) {
            Ok(line) => rep.done.push(line),
            Err(Fail::Py(x)) => return Err(x),
            Err(Fail::Stop(text, kind)) => {
                // after a runtime that did go through, "nothing was changed" is untrue
                rep.error = if rep.done.is_empty() {
                    text
                } else {
                    nothing_re().sub("", &text).trim_end_matches([' ', ';', ',']).to_string()
                };
                if kind == R_READONLY && rep.done.is_empty() {
                    rep.refused = R_READONLY.into();
                }
                break;
            }
        }
    }
    for line in &rep.done {
        log::write(&format!("dlss update, {}: {line}", gname(g)), "info");
    }
    if !rep.error.is_empty() {
        log::write(&format!("dlss update, {}: {}", gname(g), rep.error), "warn");
    }
    Ok(rep)
}

/// Put the game's own runtimes back and drop the record. Driven by the
/// record and the backups on disk, not by scan().
pub fn restore(w: &World, g: &Game, families: Option<&J>) -> PyResult<Report> {
    let mut rep = Report::default();
    rep.notes.extend(settle(g)?);
    let mut rows = load_record(g)?;
    let folder = g.folder.clone();
    let mut paths: Vec<(String, String)> = Vec::new();
    let mut put = |k: String, p: String| {
        if !paths.iter().any(|(x, _)| *x == k) {
            paths.push((k, p));
        }
    };
    for r in &rows {
        let p = pp::pjoin(&folder, &r.path);
        put(key(&p), p);
    }
    for p in candidates(g, false)? {
        if is_file(&ours(&p))? {
            put(key(&p), p);
        }
    }
    let mut targets: Vec<String> = Vec::new();
    for (_, p) in &paths {
        if let Some(fam) = family_of(&pp::name(p).to_lowercase()) {
            if fam_wanted(families, fam)? {
                targets.push(p.clone());
            }
        }
    }
    targets.sort_by_cached_key(|p| (order(family_of(&pp::name(p).to_lowercase()).unwrap_or("")), p.to_lowercase()));
    if targets.is_empty() {
        return Ok(rep);
    }
    let name = running(w, g, None);
    if !name.is_empty() {
        rep.refused = R_RUNNING.into();
        rep.error = format!("{name} is running from this game's folder. Close it first.");
        return Ok(rep);
    }
    for p in &targets {
        let rel = rel_of(&folder, p);
        let ri = find(&rows, &rel);
        let fam = family_of(&pp::name(p).to_lowercase()).unwrap_or("");
        let lab = label(fam);
        let bak = ours(p);
        let ibak = install_backup(p)?;
        let mut drop = true;
        if let Some(ibak) = ibak {
            let m = match ri {
                Some(i) => is_file(&bak)? && matches(&ibak, &fv(&ibak), &rows[i])?,
                None => false,
            };
            if m {
                // Invariant 4: the install's backup is the build we wrote;
                // hand it the game's own, so the install's uninstall restores that.
                if let Err(ex) = pyfs::replace(&bak, &ibak) {
                    if !ex.isa("OSError") {
                        return Err(ex);
                    }
                    rep.error = format!("Windows refused to move {bak} ({}). Nothing was changed.", strerror_or(&ex));
                    break;
                }
                let orig = &rows[ri.unwrap()].original;
                rep.notes.push(format!(
                    "{lab}: DLSS 5 is installed over it - the game's own {} comes back when DLSS 5 is uninstalled",
                    if orig.is_empty() { "file" } else { orig }
                ));
            } else if is_file(&bak)? {
                drop = false;
                rep.notes.push(format!(
                    "{lab}: DLSS 5 was installed over a file that changed since the update - \
uninstall DLSS 5 first, then restore original"
                ));
            } else {
                rep.notes.push(format!("{lab}: set by the DLSS 5 install; nothing of ours is left under it"));
            }
        } else if !is_file(&bak)? {
            let pn = pp::name(p);
            if exists(p)? {
                let v = fv(p);
                rep.notes.push(format!(
                    "{lab}: the backup of the game's own {pn} is gone - the {} stays. \
Verify the game's files in its launcher to get the original back.",
                    if v.is_empty() { "file there" } else { &v }
                ));
            } else {
                rep.notes.push(format!(
                    "{lab}: {pn} and its backup are both gone. Verify the game's files in its launcher to get it back."
                ));
            }
        } else {
            let was = if exists(p)? { fv(p) } else { String::new() };
            let mut aside: Option<String> = None;
            let r = (|| -> PyResult<()> {
                if exists(p)? {
                    let ours_m = match ri {
                        Some(i) => matches(p, &was, &rows[i])?,
                        None => false,
                    };
                    if !ours_m && !same_build(p, &bak)? {
                        aside = Some(set_aside(p, DISPLACED_SUFFIX)?); // invariant 1: not ours, not deleted
                    }
                }
                copy_whole(&bak, p)
            })();
            if let Err(ex) = r {
                if !ex.isa("OSError") {
                    return Err(ex);
                }
                if let Some(a) = &aside {
                    if !exists(p)? {
                        let _ = pyfs::replace(a, p);
                    }
                }
                rep.error = format!(
                    "Windows refused to replace {p} ({}). Nothing was changed. Close the game and its launcher.",
                    strerror_or(&ex)
                );
                break;
            }
            match pyfs::unlink(&bak) {
                Ok(()) => {}
                Err(x) if x.isa("OSError") => {}
                Err(x) => return Err(x),
            }
            let now_v = fv(p);
            rep.done.push(format!(
                "{lab}  {} -> {}",
                if was.is_empty() { "missing" } else { &was },
                if now_v.is_empty() { "?" } else { &now_v }
            ));
            if let Some(a) = &aside {
                rep.notes.push(format!(
                    "{lab}: the {} that was there is kept as {}",
                    if was.is_empty() { "file" } else { &was },
                    pp::name(a)
                ));
            }
        }
        if drop {
            if let Some(i) = ri {
                rows.remove(i);
            }
        }
        match save_record(g, &rows) {
            Ok(()) => {}
            Err(ex) if ex.isa("OSError") => rep.notes.push(format!("the record could not be written ({})", ex.msg)),
            Err(ex) => return Err(ex),
        }
    }
    let all: Vec<String> = rep.done.iter().chain(rep.notes.iter()).cloned().collect();
    for line in &all {
        log::write(&format!("dlss restore, {}: {line}", gname(g)), "info");
    }
    if !rep.error.is_empty() {
        log::write(&format!("dlss restore, {}: {}", gname(g), rep.error), "warn");
    }
    Ok(rep)
}

// ---------------------------------------------------------------- the page's cache

pub fn cache_path() -> String {
    let f = dlss5_prefs::file();
    pp::pjoin(&pp::parent(&f.to_string_lossy()), CACHE_NAME)
}

pub fn load_cache() -> PyResult<J> {
    let empty = || Ok(J::Dict(Dict::new()));
    let text = match py::os::read_text_py(Path::new(&cache_path())) {
        Ok(t) => t,
        Err(e) if e.isa("OSError") || e.isa("ValueError") => return empty(),
        Err(e) => return Err(e),
    };
    // FIXED (dlssupdate-record): a cache nested too deep is unreadable.
    let Ok(data) = pyjson::loads_py(&text) else { return empty() };
    match &data {
        J::Dict(d) if matches!(d.get_str("games"), Some(J::Dict(_))) => Ok(data),
        _ => empty(),
    }
}

pub fn save_cache(data: &J) -> PyResult<()> {
    let p = cache_path();
    let r = (|| -> PyResult<()> {
        pyfs::mkdirs(&pp::parent(&p))?;
        let text = pyjson::dumps(data, Some(1), true).map_err(|c| PyErr::new(c, ""))?;
        write_atomic(&p, &text)
    })();
    match r {
        Ok(()) => Ok(()),
        Err(e) if e.isa("OSError") => {
            log::write(&format!("the dlss scan could not be saved: {}", e.msg), "warn");
            Ok(())
        }
        Err(e) => Err(e),
    }
}
