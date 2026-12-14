//! core/components.py: are the parts installed in a game still the current
//! ones? Compares the versions in a game's record with what the sources
//! offer now. Only reports - the fix is to install again.
//!
//! The resolvers are behind `Sources` so the diff hands in a table; `Live`
//! asks the real ones through a `Net`.
#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::sync::Mutex;

use dlss5_core::log;
use dlss5_core::py::chars;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::py::re::{Pat, Tail};
use dlss5_core::py::{self as py, fs as pyfs, path as pp};
use dlss5_dlss::pyops;
use dlss5_installbase::{BACKUP_SUFFIX, LEGACY_BACKUP_SUFFIXES, SIDELINE_SUFFIX};
use dlss5_net::sources;
use dlss5_net::Net;

pub const MANIFEST: &str = "dlss5-autopilot.json";

pub const LABELS: [(&str, &str); 16] = [
    ("reshade", "ReShade"),
    ("renodx", "DLSS 5 add-on (renodx-dlss5)"),
    ("renodx_sf", "DLSS 5 add-on (renodx-dlss SF)"),
    ("dlssnr", "nvngx_dlssnr"),
    ("dlss", "nvngx_dlss"),
    ("dlssd", "nvngx_dlssd"),
    ("dlssg", "nvngx_dlssg"),
    ("bridge", "dlss5-bridge"),
    ("upstream", "neural-upstream"),
    ("standalone", "standalone-dlssnr (DLSS5-Reshade-AIO)"),
    ("uplift", "GITC-Uplift"),
    ("feeder", "DLSS5-Feeder"),
    ("optiscaler", "OptiScaler"),
    ("remix_runtime", "RTX Remix runtime (dxvk-remix-plus-dlssnr)"),
    ("dlssnr-amd", "DLSSNR-AMD"),
    ("foveated", "CheekyFoveatedDLSS"),
];

pub fn label_of(name: &str) -> Option<&'static str> {
    LABELS.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}

/// The resolvers _latest asks: the first item each one hands back, and the
/// rhi catalog as {family: [entry, ...]}.
pub trait Sources {
    fn resolve(&self, name: &str) -> PyResult<J>;
    fn rhi_catalog(&self) -> PyResult<J>;
    /// gpu.driver_version(): "" when unknown
    fn driver(&self) -> String;
}

/// The real resolvers.
pub struct Live<'a> {
    pub net: &'a Net,
}

impl Sources for Live<'_> {
    fn resolve(&self, name: &str) -> PyResult<J> {
        let v = match name {
            "reshade" => serde_json::Value::String(self.net.resolve_reshade()?.0),
            "optiscaler" => dlss5_optiscaler::resolve(self.net, "")?.0,
            "bridge" => self.net.resolve_bridge()?.0,
            "upstream" => self.net.resolve_upstream()?.0,
            "standalone" => self.net.resolve_standalone()?.0,
            "uplift" => serde_json::Value::String(self.net.resolve_uplift()?.0),
            "feeder" => self.net.resolve_feeder(false, "")?.0,
            "remix_runtime" => self.net.resolve_remix_runtime()?.0,
            "dlssnr-amd" => serde_json::Value::String(dlss5_amdnr::resolve(self.net, 64)?.0),
            "foveated" => serde_json::Value::String(self.net.resolve_foveated()?.0),
            _ => serde_json::Value::String(String::new()),
        };
        Ok(pyjson::from_serde(&v))
    }

    fn rhi_catalog(&self) -> PyResult<J> {
        let c = self.net.rhi_catalog(false)?;
        let mut d = Dict::new();
        for (fam, entries) in c {
            d.set(J::Str(fam), J::List(entries.iter().map(|e| pyjson::from_serde(&e.to_json())).collect()));
        }
        Ok(J::Dict(d))
    }

    fn driver(&self) -> String {
        dlss5_gpu::driver_version().unwrap_or_default()
    }
}

// Resolved once per process, not once per game: a library with thirty
// installs must not spend thirty API requests on the same question.
static LATEST: Mutex<Option<HashMap<String, J>>> = Mutex::new(None);

pub fn forget_latest() {
    *LATEST.lock().unwrap() = None;
}

pub fn latest(src: &dyn Sources, name: &str) -> PyResult<J> {
    if let Some(v) = LATEST.lock().unwrap().as_ref().and_then(|m| m.get(name).cloned()) {
        return Ok(v);
    }
    let mut out = J::s("");
    match name {
        "reshade" | "optiscaler" | "bridge" | "upstream" | "standalone" | "uplift" | "feeder" | "remix_runtime"
        | "dlssnr-amd" | "foveated" => {
            out = src.resolve(name)?;
        }
        "renodx" | "renodx_sf" | "dlssnr" | "dlss" | "dlssg" | "dlssd" => {
            let cat = src.rhi_catalog()?;
            let got = pyops::get(&cat, name)?.cloned().unwrap_or(J::Null);
            let entries = if got.truthy() { got } else { J::List(vec![]) };
            if entries.truthy() {
                out = pyops::sub(&pyops::first(&entries)?, "label")?;
            }
        }
        _ => {}
    }
    LATEST.lock().unwrap().get_or_insert_with(HashMap::new).insert(name.to_string(), out.clone());
    Ok(out)
}

// The build that started picking wilsjo2's standard package. An install
// recorded by anything older got the RTX 40 MFG one.
const STANDARD_ZIP_FROM: [i64; 3] = [1, 9, 1];

/// Was this install written by a build older than the two-zip fix? No
/// recorded version means older than the day the tool recorded one.
pub fn before_191(tool: Option<&J>) -> PyResult<bool> {
    let t = match tool {
        Some(v) if v.truthy() => pyjson::py_str(v),
        _ => String::new(),
    };
    let k = key(&J::Str(t))?;
    let want: Vec<PyInt> = STANDARD_ZIP_FROM.iter().map(|n| PyInt::from_i64(*n)).collect();
    Ok(k.is_empty() || k < want)
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub installed: J,
    pub latest: J,
    pub outdated: bool,
    /// Why this one needs installing again when the version did not move.
    pub note: String,
}

impl Item {
    fn new(name: &str, installed: J, latest: J, outdated: bool, note: &str) -> Item {
        Item { name: name.into(), installed, latest, outdated, note: note.into() }
    }
}

/// _read: the record, {} when it cannot be read or parsed.
///
/// FIXED (components-record): a record that is not a dict (a list, null)
/// reached check(), whose man.get raised AttributeError, and a record
/// nested too deep raised RecursionError; both are {} now, like a broken
/// one.
pub fn read(root: &str) -> PyResult<J> {
    for name in [MANIFEST, "dlss5kur-kurulum.json", "dlss5-installer.json"] {
        let p = pp::pjoin(root, name);
        if pyfs::is_file(&p)? {
            let text = match dlss5_core::py::os::read_text_replace(std::path::Path::new(&p)) {
                Ok(t) => t,
                Err(_) => return Ok(J::Dict(Dict::new())),
            };
            return match pyjson::loads_py(&text) {
                Ok(v @ J::Dict(_)) => Ok(v),
                _ => Ok(J::Dict(Dict::new())),
            };
        }
    }
    Ok(J::Dict(Dict::new()))
}

/// Compare version-ish labels by their numbers: the first four \d+ runs.
pub fn key(v: &J) -> PyResult<Vec<PyInt>> {
    let s = if v.truthy() {
        match v {
            J::Str(s) => s.clone(),
            _ => {
                return Err(PyErr::new(
                    "TypeError",
                    format!("expected string or bytes-like object, got '{}'", v.type_name()),
                ))
            }
        }
    } else {
        String::new()
    };
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars().chain(std::iter::once('\0')) {
        if let Some(d) = chars::decimal(c) {
            cur.push(char::from_digit(d, 10).unwrap());
        } else if !cur.is_empty() {
            out.push(PyInt::parse_str(&cur).unwrap());
            cur.clear();
        }
    }
    out.truncate(4);
    Ok(out)
}

fn get<'a>(man: &'a J, k: &str) -> PyResult<Option<&'a J>> {
    pyjson::jget(man, k)
}

fn truthy_get(man: &J, k: &str) -> PyResult<bool> {
    Ok(get(man, k)?.map(J::truthy).unwrap_or(false))
}

/// str(man.get(k) or "")
fn str_or(man: &J, k: &str) -> PyResult<String> {
    Ok(match get(man, k)? {
        Some(v) if v.truthy() => pyjson::py_str(v),
        _ => String::new(),
    })
}

/// man.get("complete", True)
fn complete(man: &J) -> PyResult<bool> {
    Ok(get(man, "complete")?.map(J::truthy).unwrap_or(true))
}

/// Did this install write an OptiScaler proxy that is no longer there?
pub fn proxy_gone(root: &str, man: &J) -> PyResult<bool> {
    let proxy = str_or(man, "proxy")?;
    if proxy.is_empty() || !complete(man)? {
        return Ok(false);
    }
    Ok(match pyfs::is_file(&pp::pjoin(root, &proxy)) {
        Ok(b) => !b,
        Err(e) if e.isa("OSError") => false,
        Err(e) => return Err(e),
    })
}

// Files the install writes that a person or the game may lose without the
// install being damaged: ReShade and the add-ons write them again on the
// next start, and the tool's own switches rename them.
const REGENERATED: [&str; 7] = [".log", ".ini", ".cfg", ".txt", ".json", ".md", ".off"];

/// Files the record says this install wrote that are no longer in the
/// folder (a game update or 'verify files' took them).
pub fn files_gone(root: &str, man: &J) -> PyResult<Vec<String>> {
    if !man.truthy() || !complete(man)? {
        return Ok(vec![]);
    }
    // FIXED (components-record): notes that are not a list (a number
    // raised TypeError at `in`) are read as none.
    let notes = match get(man, "notes")? {
        Some(v @ J::List(_)) => v.clone(),
        _ => J::List(vec![]),
    };
    if pyops::contains(&notes, dlss5_net::net::ROLLED_BACK_NOTE)? {
        return Ok(vec![]);
    }
    let mut skip: Vec<&str> = REGENERATED.to_vec();
    skip.push(BACKUP_SUFFIX);
    skip.push(SIDELINE_SUFFIX);
    skip.extend(LEGACY_BACKUP_SUFFIXES);
    let mut out = Vec::new();
    let listed = get(man, "files")?.cloned();
    let rows = match listed {
        Some(J::List(l)) => l,
        _ => vec![],
    };
    for rel in rows {
        let J::Str(rel) = rel else { continue };
        let low = rel.to_lowercase();
        if rel.is_empty() || rel.ends_with('/') || rel.ends_with('\\') || skip.iter().any(|s| low.ends_with(s)) {
            continue;
        }
        let here = match pyfs::exists(&pp::pjoin(root, &rel)) {
            Ok(true) => true,
            Ok(false) => match pyfs::exists(&pp::pjoin(root, &format!("{rel}.off"))) {
                Ok(b) => b,
                Err(e) if e.isa("OSError") => continue,
                Err(e) => return Err(e),
            },
            Err(e) if e.isa("OSError") => continue,
            Err(e) => return Err(e),
        };
        if here {
            continue;
        }
        out.push(rel);
    }
    Ok(out)
}

fn gone_item(gone: &[String]) -> Item {
    let mut names = gone.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if gone.len() > 3 {
        names.push_str(&format!(" and {} more", gone.len() - 3));
    }
    Item::new(
        "files in the game folder",
        J::Str(format!("{} missing", gone.len())),
        J::s("install again"),
        true,
        &format!("the folder no longer has {names} - install again"),
    )
}

fn note_re() -> &'static Pat {
    static R: std::sync::OnceLock<Pat> = std::sync::OnceLock::new();
    R.get_or_init(|| Pat::new(r"(\w+) version: (.+)", r"^(\w+) version: (.+)", Tail::None))
}

fn outdated_by_numbers(latest: &J, installed: &J) -> PyResult<bool> {
    Ok(!pyjson::py_eq(latest, installed) && key(latest)? > key(installed)?)
}

/// What is installed in this folder against what is current. A component
/// that cannot be resolved is left out.
#[allow(clippy::needless_late_init)] // the branches read as the Python if-chain
pub fn check(src: &dyn Sources, root: &str) -> PyResult<Vec<Item>> {
    let man = read(root)?;
    // FIXED (components-record): "components" that is not a dict raised
    // AttributeError at .items(), "notes" that is not a list TypeError (a
    // string was read letter by letter); each is read as absent.
    let mut have: J = match get(&man, "components")? {
        Some(v @ J::Dict(_)) if v.truthy() => v.clone(),
        _ => J::Dict(Dict::new()),
    };
    if !have.truthy() {
        // Installs from before versions were recorded structurally still
        // have them in the notes, as "<name> version: <label>".
        let notes = match get(&man, "notes")? {
            Some(v @ J::List(_)) => v.clone(),
            _ => J::List(vec![]),
        };
        let mut d = Dict::new();
        for note in pyjson::iter_j(&notes)? {
            let s = pyjson::py_str(&note);
            if let Some(m) = note_re().search(&s) {
                let g1 = m.group(&s, 1).unwrap_or("");
                if label_of(g1).is_some() {
                    d.set(J::s(g1), J::s(py::strip(m.group(&s, 2).unwrap_or(""))));
                }
            }
        }
        have = J::Dict(d);
    }

    let mut gone = files_gone(root, &man)?;
    if !have.truthy() {
        return Ok(if gone.is_empty() { vec![] } else { vec![gone_item(&gone)] });
    }

    let mut out: Vec<Item> = Vec::new();
    for (k, installed) in pyops::items(&have)?.to_vec() {
        // 3.0: a file the person brought ("own:<hash>") has no version to be
        // behind on, and the update keeps using it.
        if let J::Str(s) = &installed {
            if s.starts_with("own:") {
                continue;
            }
        }
        let name = pyjson::py_str(&k);
        let lbl = label_of(&name).unwrap_or(&name).to_string();
        let mut latest_v = match latest(src, &name) {
            Ok(v) => v,
            Err(e) => {
                log::write(&format!("component check: could not resolve {name} ({})", e.msg), "warn");
                continue;
            }
        };
        // "latest" is what an install records when GitHub's API was out
        // of reach and the download redirect was used: a real file, but no
        // version to compare. Not behind, not current - left out.
        if !latest_v.truthy() || pyjson::py_eq(&latest_v, &J::s("latest")) || pyjson::py_eq(&installed, &J::s("latest")) {
            continue;
        }
        let outdated;
        // Only call it outdated when the numbers actually go up. A different
        // build family is a choice, not a version behind; the neural-rendering
        // runtime is picked per card, so a newer label there is not "behind".
        if name == "dlssnr" {
            outdated = false;
        } else if name == "feeder" && !truthy_get(&man, "feeder_tag")? && !truthy_get(&man, "feeder_prerelease")? {
            // Asked for "newest release" and got a test build: until 2.0.4
            // that setting followed GitHub's pre-release flag, which this
            // project publishes with turned off (#325, #348). latest !=
            // installed as well: a mark installing again cannot clear is
            // worse than no mark at all.
            if !pyjson::py_eq(&latest_v, &installed) && sources::tag_is_prerelease(&if installed.truthy() { pyjson::py_str(&installed) } else { String::new() }) {
                out.push(Item::new(
                    &lbl,
                    installed.clone(),
                    installed.clone(),
                    true,
                    "this is a test build - 'newest release' no longer picks one; install again",
                ));
                continue;
            }
            outdated = outdated_by_numbers(&latest_v, &installed)?;
        } else if name == "optiscaler" && proxy_gone(root, &man)? {
            // #364: the fork published a package that was not OptiScaler,
            // this folder got it, and no proxy was ever written. The record
            // names the proxy this install wrote, and it is not there.
            out.push(Item::new(
                &lbl,
                installed.clone(),
                installed.clone(),
                true,
                "the proxy this install wrote is not in the folder - install again",
            ));
            continue;
        } else if name == "optiscaler" && truthy_get(&man, "opti_build")? {
            // A fork publishes its own numbers; comparing them with
            // Dagherbou's says nothing. One exception: wilsjo2 publishes two
            // packages per release, and every build before 1.9.1 took the
            // RTX 40 MFG one whatever the card (#196, #231).
            let ob = get(&man, "opti_build")?.cloned().unwrap_or(J::Null);
            if pyjson::py_eq(&ob, &J::s(dlss5_optiscaler::PRESR)) && before_191(get(&man, "tool")?)? {
                out.push(Item::new(
                    &lbl,
                    installed.clone(),
                    installed.clone(),
                    true,
                    "this is the RTX 40 MFG package - install again for the standard one",
                ));
                continue;
            }
            outdated = false;
        } else if name == "renodx" {
            // The add-on is pinned on purpose in two cases, and the pin is
            // the newest build that works there: 4.55 on driver 616.64+,
            // 4.60 on OpenGL (4.70 stalls). See sources.py.
            let mut cap: Option<&str> = None;
            if dlss5_gpu::driver_at_least_known(sources::DRIVER_FAULT_MIN, &src.driver()) == Some(true) {
                cap = Some(sources::DRIVER_FAULT_RENODX_PIN);
            } else {
                let api = match get(&man, "api")? {
                    Some(v) if v.truthy() => v.clone(),
                    _ => J::s(""),
                };
                if pyjson::py_eq(&api, &J::s("OpenGL")) {
                    cap = Some(sources::OPENGL_RENODX_PIN);
                }
            }
            if let Some(c) = cap {
                if key(&latest_v)? > key(&J::s(c))? {
                    latest_v = J::s(c);
                }
            }
            outdated = outdated_by_numbers(&latest_v, &installed)?;
        } else {
            outdated = outdated_by_numbers(&latest_v, &installed)?;
        }
        out.push(Item::new(&lbl, installed.clone(), latest_v, outdated, ""));
    }
    // The proxy has its own line above; do not count the same file twice.
    if out.iter().any(|i| i.note.starts_with("the proxy this install wrote")) {
        let proxy = str_or(&man, "proxy")?;
        gone.retain(|f| *f != proxy);
    }
    if !gone.is_empty() {
        out.push(gone_item(&gone));
    }
    Ok(out)
}

/// {install folder: number of outdated components} across a library.
pub fn stale_counts(src: &dyn Sources, roots: &[String]) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for root in roots {
        let Ok(items) = check(src, root) else { continue };
        let n = items.iter().filter(|i| i.outdated).count();
        if n > 0 {
            out.push((pp::pathlib_str(root), n));
        }
    }
    out
}

pub fn summary(items: &[Item]) -> String {
    let stale: Vec<&Item> = items.iter().filter(|i| i.outdated).collect();
    if items.is_empty() {
        return "nothing recorded to check".into();
    }
    if stale.is_empty() {
        return format!("all {} components are current", items.len());
    }
    // A component whose package changed under the same version number is
    // not "a newer version", so say what is true of both kinds.
    if stale.iter().any(|i| !i.note.is_empty()) {
        return format!("{} of {} components need installing again", stale.len(), items.len());
    }
    format!("{} of {} components have a newer version", stale.len(), items.len())
}
