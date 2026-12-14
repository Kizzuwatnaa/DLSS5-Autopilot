//! Frame generation files the person downloaded themselves (#370) - the
//! port of core/ownfg.py.
//!
//! Two community projects give RTX 20/30 cards frame generation on top of
//! the OptiScaler route, and neither can be fetched by this tool:
//! sdli1995/dlssg_for_sm86 (a version.dll proxy plus dlssg_sm86.ini; its
//! releases carry no files and no licence) and DLSS Enabler (Nexus mod 757,
//! its version.dll renamed dlss-enabler-headless.dll). So the person picks
//! the files, and the tool puts the right name in the right place, backs up
//! what it replaces, records it, and takes it all out again on uninstall.
//! The picked files are copied into %LOCALAPPDATA%\dlss5-autopilot\own-fg
//! so "update all" can place them again after the download folder is gone.
//!
//! Nothing here runs the files: they are identified by name and by strings
//! in their bytes, and a dll must be a 64-bit Windows binary.
//!
//! Paths are str(Path) strings, as everywhere in the port's file helpers.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception

use std::sync::OnceLock;

use serde_json::{json, Value};

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::fs as pyfs;
pub use dlss5_core::py::fs::{copyfile, rename};
use dlss5_core::py::json::{py_eq, J};
use dlss5_core::py::path as pp;
use dlss5_core::py::repr::repr_str;
use dlss5_core::py::val;
use dlss5_installbase::BACKUP_SUFFIX;
use dlss5_prefs as prefs;

pub struct Recipe {
    pub key: String,
    pub label: String,
    /// (name it is picked under, name it goes in under) - the first one is the dll
    pub files: Vec<(String, String)>,
    /// strings (lower case) in the dll that say which project it is
    pub markers: Vec<Vec<u8>>,
    /// names a picked dll may carry that already say which project it is
    pub names: Vec<String>,
    pub tip: String,
}

impl Recipe {
    /// label.split(' (')[0].split(' as ')[0]: the project's own name.
    pub fn short(&self) -> &str {
        let a = self.label.split(" (").next().unwrap_or("");
        a.split(" as ").next().unwrap_or("")
    }
}

// dlssg_for_sm86's "alternatives\" folder: the same proxy under the names a
// game that never loads version.dll does load. Picked under one of these, it
// goes in under that name - renamed to version.dll it would never load, which
// is why the person picked it (its readme, 0.3.5). dinput8.dll is left out:
// REFramework and the ASI loaders take that name on these routes.
pub const SM86_ALTERNATIVES: [&str; 4] = ["winmm.dll", "dxgi.dll", "d3d12.dll", "dbghelp.dll"];

pub const STORE: &str = "own-fg";
pub const UNTRIED: &str = "experimental - please share the result";
const READ_MAX: u64 = 96 * 1024 * 1024;
pub const FORGOTTEN: &str = "own_fg_forgotten";

fn s(x: &str) -> String {
    x.to_string()
}

/// RECIPES, in table order.
pub fn recipes() -> &'static [Recipe] {
    static R: OnceLock<Vec<Recipe>> = OnceLock::new();
    R.get_or_init(|| {
        let sm86_markers: Vec<Vec<u8>> = vec![b"dlssg_sm86".to_vec(), b"dlssg_for_sm86".to_vec()];
        let sm86_tip = s("turn frame generation on in the game's own menu");
        let mut v = vec![
            Recipe {
                key: s("sm86"),
                label: s("dlssg_for_sm86 (RTX 30 frame generation)"),
                files: vec![(s("version.dll"), s("version.dll")), (s("dlssg_sm86.ini"), s("dlssg_sm86.ini"))],
                markers: sm86_markers.clone(),
                names: vec![],
                tip: sm86_tip.clone(),
            },
            Recipe {
                key: s("enabler"),
                label: s("DLSS Enabler (headless)"),
                files: vec![(s("version.dll"), s("dlss-enabler-headless.dll"))],
                markers: vec![b"dlss-enabler".to_vec(), b"dlss enabler".to_vec(), b"dlssenabler".to_vec()],
                names: vec![s("dlss-enabler-headless.dll")],
                tip: s("the game has to ship DLSS frame generation of its own"),
            },
        ];
        for alt in SM86_ALTERNATIVES {
            let k = format!("sm86-{}", &alt[..alt.len() - 4]);
            v.push(Recipe {
                key: k,
                label: format!("dlssg_for_sm86 as {alt} (RTX 30 frame generation)"),
                files: vec![(s(alt), s(alt)), (s("dlssg_sm86.ini"), s("dlssg_sm86.ini"))],
                markers: sm86_markers.clone(),
                names: vec![],
                tip: sm86_tip.clone(),
            });
        }
        v
    })
}

pub fn recipe(key: &str) -> Option<&'static Recipe> {
    recipes().iter().find(|r| r.key == key)
}

pub fn store_dir(key: &str) -> String {
    let f = pp::pathlib_str(&prefs::file().to_string_lossy());
    let base = pp::pjoin(&pp::parent(&f), STORE);
    if key.is_empty() {
        base
    } else {
        pp::pjoin(&base, key)
    }
}

pub fn dests(key: &str) -> Vec<String> {
    recipe(key).map(|r| r.files.iter().map(|(_, d)| d.clone()).collect()).unwrap_or_default()
}

pub fn label(key: &str) -> String {
    recipe(key).map(|r| r.label.clone()).unwrap_or_else(|| key.to_string())
}

/// {name it goes in under: the stored copy}, or {} when any is missing.
pub fn stored(key: &str) -> PyResult<Vec<(String, String)>> {
    let Some(r) = recipe(key) else { return Ok(vec![]) };
    let mut out = Vec::new();
    for (_, dst) in &r.files {
        let p = pp::pjoin(&store_dir(key), dst);
        if !pyfs::is_file(&p)? {
            return Ok(vec![]);
        }
        out.push((dst.clone(), p));
    }
    Ok(out)
}

/// Recipes whose files are all in the store, in table order.
pub fn available() -> PyResult<Vec<String>> {
    let mut out = Vec::new();
    for r in recipes() {
        if !stored(&r.key)?.is_empty() {
            out.push(r.key.clone());
        }
    }
    Ok(out)
}

fn u32_le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u16_le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

/// Read up to n bytes the way f.read(n) does on a regular file.
fn read_up_to(f: &mut std::fs::File, n: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(n);
    f.take(n as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn is_x64_dll(p: &str) -> bool {
    use std::io::{Seek, SeekFrom};
    let run = || -> std::io::Result<bool> {
        if std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false) {
            return Ok(false); // open() of a folder: PermissionError
        }
        let mut f = std::fs::File::open(p)?;
        let head = read_up_to(&mut f, 0x40)?;
        if head.len() < 0x40 || &head[..2] != b"MZ" {
            return Ok(false);
        }
        let off = u32_le(&head, 0x3C);
        f.seek(SeekFrom::Start(off as u64))?;
        let sig = read_up_to(&mut f, 24)?;
        Ok(sig.len() >= 24
            && &sig[..4] == b"PE\0\0"
            && u16_le(&sig, 4) == 0x8664
            && u16_le(&sig, 22) & 0x2000 != 0) // IMAGE_FILE_DLL
    };
    run().unwrap_or(false)
}

fn has(hay: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(hay, needle).is_some()
}

fn says(p: &str, markers: &[Vec<u8>]) -> bool {
    let size = match pyfs::stat_raw(p) {
        Ok((_, n)) => n,
        Err(_) => return false,
    };
    if size > READ_MAX {
        return false;
    }
    let Ok(mut low) = pyfs::read_bytes(p) else { return false };
    low.make_ascii_lowercase();
    let wide: Vec<u8> = low.iter().copied().filter(|b| *b != 0).collect();
    markers.iter().any(|m| has(&low, m) || has(&wide, m))
}

fn ownfg_err(msg: String) -> PyErr {
    PyErr::new("OwnFgError", msg)
}

/// Which project the picked files are, and {name it goes in under: file}.
///
/// A partner file the person did not pick (dlssg_sm86.ini beside the
/// version.dll they chose) is taken from the same folder. `picked` are the
/// values as given; each one goes through Path().
pub fn identify(picked: &[String]) -> PyResult<(String, Vec<(String, String)>)> {
    let picked: Vec<String> = picked.iter().filter(|p| !p.is_empty()).map(|p| pp::pathlib_str(p)).collect();
    if picked.is_empty() {
        return Err(ownfg_err(s("no file was picked")));
    }
    let folder = pp::parent(&picked[0]);
    let mut by_name: Vec<(String, String)> = Vec::new();
    for p in &picked {
        let k = pp::name(p).to_lowercase();
        match by_name.iter_mut().find(|(x, _)| *x == k) {
            Some(e) => e.1 = p.clone(),
            None => by_name.push((k, p.clone())),
        }
    }
    let find = |name: &str| -> PyResult<Option<String>> {
        let low = name.to_lowercase();
        if let Some((_, p)) = by_name.iter().find(|(x, _)| *x == low) {
            return Ok(Some(p.clone()));
        }
        let q = pp::pjoin(&folder, name);
        Ok(if pyfs::is_file(&q)? { Some(q) } else { None })
    };
    let mut dlls: Vec<String> = picked.iter().filter(|p| dlss5_core::py::lsuffix(std::path::Path::new(p.as_str())) == ".dll").cloned().collect();
    if dlls.is_empty() {
        let ini = find("dlssg_sm86.ini")?;
        if ini.is_some() && find("version.dll")?.is_some() {
            dlls = vec![find("version.dll")?.unwrap_or_default()];
        } else {
            return Err(ownfg_err(s("pick the .dll you downloaded (version.dll) - an .ini alone is not enough")));
        }
    }
    let dll = dlls[0].clone();
    let dname = pp::name(&dll);
    let dlow = dname.to_lowercase();
    if !is_x64_dll(&dll) {
        return Err(ownfg_err(format!("{dname} is not a 64-bit Windows dll")));
    }
    let mut key = String::new();
    for r in recipes() {
        if r.names.contains(&dlow) || says(&dll, &r.markers) {
            key = r.key.clone();
            break;
        }
    }
    if key.is_empty() && find("dlssg_sm86.ini")?.is_some() {
        key = s("sm86");
    }
    if key == "sm86" && SM86_ALTERNATIVES.contains(&dlow.as_str()) {
        key = format!("sm86-{}", dlow.chars().take(dlow.chars().count() - 4).collect::<String>());
    } else if key == "sm86" && !dlow.starts_with("version") {
        // Renamed to version.dll it would load where the person chose it not
        // to (gate 2.0.7); dinput8.dll is REFramework's and the ASI loaders'.
        return Err(ownfg_err(format!(
            "{dname} is a dlssg_for_sm86 proxy this tool does not place - pick version.dll, or one of {} from its alternatives folder",
            SM86_ALTERNATIVES.join(", ")
        )));
    }
    if key.is_empty() {
        return Err(ownfg_err(format!(
            "{dname} is neither dlssg_for_sm86 (version.dll with dlssg_sm86.ini beside it) nor DLSS Enabler (its version.dll, or dlss-enabler-headless.dll) - the two this tool knows how to place"
        )));
    }
    let r = recipe(&key).expect("a recipe key");
    let mut out: Vec<(String, String)> = Vec::new();
    let put = |out: &mut Vec<(String, String)>, k: &str, v: String| match out.iter_mut().find(|(x, _)| x == k) {
        Some(e) => e.1 = v,
        None => out.push((k.to_string(), v)),
    };
    for (src, dst) in &r.files {
        if *src == r.files[0].0 {
            put(&mut out, dst, dll.clone());
            continue;
        }
        match find(src)? {
            Some(p) => put(&mut out, dst, p),
            None => {
                // dlssg_for_sm86 keeps its alternatives\ proxies in a folder of
                // their own, without the ini, and one file dialog cannot pick
                // from two folders (gate 2.0.7).
                return Err(ownfg_err(format!(
                    "{src} was not beside {dname}. Copy it from the {} download into the folder {dname} is in, then pick {dname} again",
                    r.short()
                )));
            }
        }
    }
    Ok((key, out))
}

/// Copy the picked files into the tool's own folder, replacing an older set.
pub fn store(key: &str, files: &[(String, String)]) -> PyResult<String> {
    let d = store_dir(key);
    // Copied beside it first: files picked from inside the store itself
    // would otherwise be deleted before they were read (gate 2.0.6).
    let new = pp::with_name(&d, &format!("{}.new", pp::name(&d)));
    let _ = pyfs::rmtree(std::path::Path::new(&new), true);
    pyfs::mkdirs(&new)?;
    for (dst, src) in files {
        copyfile(&pp::pathlib_str(src), &pp::pjoin(&new, dst))?;
    }
    // The old set is renamed aside, not deleted, until the new one is in
    // place: a file held open would otherwise leave neither (gate 2.0.6).
    let old = pp::with_name(&d, &format!("{}.old", pp::name(&d)));
    let _ = pyfs::rmtree(std::path::Path::new(&old), true);
    if pyfs::is_dir(&d)? {
        rename(&d, &old)?;
    }
    if let Err(e) = rename(&new, &d) {
        if e.isa("OSError") && pyfs::is_dir(&old)? && !pyfs::exists(&d)? {
            rename(&old, &d)?;
        }
        return Err(e);
    }
    let _ = pyfs::rmtree(std::path::Path::new(&old), true);
    let _ = (|| -> PyResult<()> {
        let have = forgotten_value()?;
        if contains(&have, key)? {
            let kept: Vec<J> = iter(&have)?.into_iter().filter(|k| !py_eq(k, &J::s(key))).collect();
            set_forgotten(J::List(kept))?;
        }
        Ok(())
    })();
    Ok(d)
}

/// prefs.get(FORGOTTEN) or []. FIXED (ownfg-forgotten): only a list is
/// read; a hand-edited string or dict is no list of keys (core/ read
/// "xsm86x" as sm86 forgotten by substring, and forget() rewrote it as
/// its letters).
fn forgotten_value() -> PyResult<J> {
    let v = prefs::get(FORGOTTEN, J::Null).map_err(|c| PyErr::new(c, ""))?;
    Ok(if matches!(v, J::List(_)) { v } else { J::List(vec![]) })
}

fn set_forgotten(v: J) -> PyResult<()> {
    prefs::set_(FORGOTTEN, v).map_err(|c| PyErr::new(c, ""))
}

/// `key in v`: a list holds it, a str has it as a substring, a dict as a key.
fn contains(v: &J, key: &str) -> PyResult<bool> {
    match v {
        J::List(l) => Ok(l.iter().any(|x| py_eq(x, &J::s(key)))),
        J::Str(t) => Ok(t.contains(key)),
        J::Dict(d) => Ok(d.get_str(key).is_some()),
        _ => Err(PyErr::new("TypeError", format!("argument of type '{}' is not iterable", v.type_name()))),
    }
}

fn iter(v: &J) -> PyResult<Vec<J>> {
    dlss5_core::py::json::iter_j(v)
}

/// Did the person press 'forget them' on this set (and not add it again)?
///
/// The tool's copy is shared by every game, and a game whose record names
/// the set rebuilt the choice from that record on its next visit, so the
/// next install kept the files - 'forget them' undone (gate 2.0.7). A
/// forgotten set reads as none there, and the install takes the files out.
pub fn forgotten(key: &str) -> bool {
    forgotten_value().and_then(|v| contains(&v, key)).unwrap_or(false)
}

pub fn forget(key: &str) {
    let _ = pyfs::rmtree(std::path::Path::new(&store_dir(key)), true);
    let _ = (|| -> PyResult<()> {
        let have: Vec<J> = iter(&forgotten_value()?)?.into_iter().filter(|k| matches!(k, J::Str(_))).collect();
        if !have.iter().any(|k| py_eq(k, &J::s(key))) {
            let mut v = have;
            v.push(J::s(key));
            set_forgotten(J::List(v))?;
        }
        Ok(())
    })();
}

fn or_empty(v: &Value) -> Value {
    if val::truthy(v) {
        v.clone()
    } else {
        json!({})
    }
}

/// [str(f) for f in (v or []) if isinstance(f, str)]
fn strings_of(v: &Value) -> PyResult<Vec<String>> {
    if !val::truthy(v) {
        return Ok(vec![]);
    }
    Ok(val::iter(v)?.into_iter().filter_map(|f| f.as_str().map(String::from)).collect())
}

/// (recipe, names) an earlier install of ours placed, from its manifest.
pub fn recorded(man: &Value) -> PyResult<(String, Vec<String>)> {
    let m = or_empty(man);
    let rec = or_empty(val::get_opt(&m, "own_fg")?);
    if !rec.is_object() {
        return Ok((String::new(), vec![]));
    }
    let files = strings_of(val::get_opt(&rec, "files")?)?;
    let r = val::get_opt(&rec, "recipe")?;
    let recipe = if val::truthy(r) { val::str_of(r) } else { String::new() };
    Ok((recipe, files))
}

/// Why an install with these files must not start, or "".
///
/// Asked at the top of install(), before the previous route is taken out,
/// so a refusal leaves a working install as it was.
pub fn refusal(
    root: &str,
    key: &str,
    opti_proxy: &str,
    man: &Value,
    route_changes: bool,
    is_optiscaler: Option<&dyn Fn(&str) -> bool>,
) -> PyResult<String> {
    let Some(r) = recipe(key) else {
        return Ok(format!("'frame generation files' names {}, which this build does not know", repr_str(key)));
    };
    let root = pp::pathlib_str(root);
    let (kept_key, kept) = recorded(man)?;
    let have = stored(key)?;
    if have.is_empty() {
        let mut still = kept_key == key && !route_changes;
        if still {
            for n in dests(key) {
                if !pyfs::is_file(&pp::pjoin(&root, &n))? {
                    still = false;
                    break;
                }
            }
        }
        if !still {
            return Ok(format!(
                "The {} files you added are no longer in the tool's folder ({}). Add them again with 'add your own...' beside 'frame generation files', or set it to none.",
                r.label,
                store_dir(key)
            ));
        }
    }
    let m = or_empty(man);
    let ours: Vec<String> =
        strings_of(val::get_opt(&m, "files")?)?.iter().map(|f| f.replace('\\', "/").to_lowercase()).collect();
    let kept_low: Vec<String> = kept.iter().map(|k| k.to_lowercase()).collect();
    for n in dests(key) {
        let nl = n.to_lowercase();
        if !opti_proxy.is_empty() && nl == opti_proxy.to_lowercase() {
            return Ok(format!(
                "OptiScaler would load as {opti_proxy} here, the name {} needs. Choose another name in 'loads as' and install again.",
                r.short()
            ));
        }
        let p = pp::pjoin(&root, &n);
        if !pyfs::is_file(&p)? {
            continue;
        }
        if kept_low.contains(&nl) {
            continue; // ours from last time
        }
        if ours.contains(&nl) && route_changes {
            continue; // the previous route's uninstall takes it out
        }
        if let Some(f) = is_optiscaler {
            if f(&p) {
                continue; // OptiScaler moves its own other copies aside
            }
        }
        if let Some((_, src)) = have.iter().find(|(d, _)| *d == n) {
            if let (Ok(a), Ok(b)) = (pyfs::read_bytes(src), pyfs::read_bytes(&p)) {
                if a == b {
                    continue; // the same file, put there by hand
                }
            }
        }
        let what = if ours.contains(&nl) {
            "a file of this tool's from another option"
        } else {
            "a file this tool did not put there (another mod's, or a copy placed by hand)"
        };
        return Ok(format!(
            "{n} is already in the game folder and it is {what}, not the {} file you added. Move it out of {root} and install again, or set 'frame generation files' to none.",
            r.short()
        ));
    }
    Ok(String::new())
}

/// Take out what an earlier install placed that this one does not want.
///
/// A reinstall on the same route skips the full uninstall, so without this
/// the files stayed while the new record said the option was off. The file
/// of the person's own that was under that name goes back. Returns the
/// relative names removed (the caller drops them from `preinstalled`).
pub fn remove_leftovers(root: &str, man: &Value, keep: &str, log: &mut dyn FnMut(&str)) -> PyResult<Vec<String>> {
    let root = pp::pathlib_str(root);
    let (_, names) = recorded(man)?;
    let want: Vec<String> = dests(keep).iter().map(|n| n.to_lowercase()).collect();
    let mut gone: Vec<String> = Vec::new();
    for n in &names {
        if want.contains(&n.to_lowercase()) {
            continue;
        }
        let p = pp::pjoin(&root, n);
        let bak = pp::with_name(&p, &format!("{}{BACKUP_SUFFIX}", pp::name(&p)));
        let step = |gone: &mut Vec<String>, log: &mut dyn FnMut(&str)| -> PyResult<()> {
            if pyfs::is_file(&p)? {
                pyfs::unlink(&p)?;
                gone.push(n.clone());
            }
            if pyfs::is_file(&bak)? {
                pyfs::replace(&bak, &p)?;
                gone.push(pp::name(&bak));
                log(&format!("      put your own {n} back"));
            }
            Ok(())
        };
        if let Err(e) = step(&mut gone, log) {
            if !e.isa("OSError") {
                return Err(e);
            }
            log(&format!("      WARNING: could not remove {n}"));
        }
    }
    if !gone.is_empty() {
        log(&format!("      frame generation files off: removed {}", gone.join(", ")));
    }
    Ok(gone)
}
