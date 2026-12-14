//! 3.0 Dalga F (installer.py "the game updated" and "the versions that
//! worked"): game_updated / repair, remember_working / worked_versions /
//! rollback_check / rollback, and the pins an install takes from them.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::*;
use dlss5_core::py::os as pyos;
use serde_json::Value;

// ------------------------------------------------------ the game updated

/// [size, mtime in whole seconds] of the game's executable, or None.
pub fn exe_stamp(exe: Option<&str>) -> J {
    let Some(e) = exe else { return J::Null };
    match pyfs::stat_raw(e) {
        Ok((mt, size)) => J::List(vec![J::Int(PyInt::from_i64(size as i64)), J::Int(PyInt::from_i64(mt))]),
        Err(_) => J::Null,
    }
}

pub const UPDATED_HEAD: &str = "The game updated and DLSS 5 is gone";

/// game_updated(): (updated, gone, offer, text). Never fails.
#[derive(Clone, Debug, Default)]
pub struct Updated {
    pub updated: bool,
    pub gone: Vec<String>,
    pub offer: bool,
    pub text: String,
}

fn backup_end(f: &str) -> bool {
    f.ends_with(BACKUP_SUFFIX) || LEGACY_BACKUP_SUFFIXES.iter().any(|s| f.ends_with(s))
}

fn plain_int(v: &J) -> bool {
    matches!(v, J::Int(_))
}

/// Did a game update take an install of ours away? The exe is compared
/// with the [size, mtime] the record holds; a record from before 3.0 has
/// none, so an exe newer than the record itself is the update.
pub fn game_updated(g: &Game) -> Updated {
    let mut out = Updated::default();
    let root = g.install_dir();
    let got = (|| -> PyResult<Option<(bool, Vec<String>)>> {
        let Some(data) = previous_manifest(&root)? else { return Ok(None) };
        if !matches!(data, J::Dict(_)) || options_from_data(&root, &data)?.is_none() {
            return Ok(None);
        }
        if let Some(J::List(notes)) = get(&data, "notes")? {
            if notes.iter().any(|n| matches!(n, J::Str(s) if s == dlss5_net::net::ROLLED_BACK_NOTE)) {
                return Ok(None);
            }
        }
        let now = exe_stamp(g.exe.as_deref());
        let J::List(nowv) = &now else { return Ok(None) };
        let updated = match get(&data, "exe_stamp")? {
            Some(J::List(rec)) if rec.len() == 2 && rec.iter().all(plain_int) => !pyjson::py_eq(&now, &J::List(rec.clone())),
            _ => {
                let (mt, _) = pyfs::stat_raw(&pp::pjoin(&root, MANIFEST))?;
                let exe_mt = match &nowv[1] {
                    J::Int(i) => i.to_i64().unwrap_or(0),
                    _ => 0,
                };
                exe_mt > mt + 2
            }
        };
        let mut gone: Vec<String> = Vec::new();
        if let Some(J::List(files)) = get(&data, "files")? {
            for f in files {
                let J::Str(f) = f else { continue };
                if f.is_empty() || backup_end(f) {
                    continue;
                }
                if !pyfs::exists(&pp::pjoin(&root, f))? {
                    gone.push(f.clone());
                }
            }
        }
        // What proves the proxy is still ours: ReShade on the ReShade routes;
        // the amd route's dxgi.dll is ReShade or OptiScaler by its package,
        // the foveated route's loader is CheekyFoveatedDLSS's own.
        if let Some(J::Str(proxy)) = get(&data, "proxy")? {
            let path = get(&data, "path")?.cloned().unwrap_or(J::Null);
            let p = pp::pjoin(&root, proxy);
            let fov = is(&path, FOVEATED);
            let named = if fov {
                dlss5_core::pe::CHEEKY_LOADERS.contains(&proxy.as_str())
            } else {
                RESHADE_PROXIES.contains(&proxy.as_str())
            };
            if named
                && !(is(&path, OPTI) || is(&path, ROUTE_REMIX))
                && !gone.contains(proxy)
                && pyfs::is_file(&p)?
            {
                let intact = if fov {
                    let pl = proxy.to_lowercase();
                    dlss5_core::pe::cheeky_keep(Path::new(&root)).iter().any(|k| k.to_lowercase() == pl)
                } else if is(&path, AMD) {
                    is_reshade(&p) || dlss5_optiscaler::is_optiscaler(&p)
                } else {
                    is_reshade(&p)
                };
                if !intact {
                    gone.push(proxy.clone());
                }
            }
        }
        Ok(Some((updated, gone)))
    })();
    let Ok(Some((updated, gone))) = got else { return out };
    out.updated = updated;
    out.gone = gone.clone();
    if updated && !gone.is_empty() {
        out.offer = true;
        let mut names: Vec<String> = gone.iter().take(3).map(|f| pp::name(&pp::pathlib_str(f))).collect::<Vec<_>>();
        let mut joined = names.join(", ");
        if gone.len() > 3 {
            joined.push_str(&format!(" and {} more", gone.len() - 3));
        }
        names.clear();
        let exe = g.exe.as_deref().map(pp::name).unwrap_or_default();
        out.text = format!(
            "{UPDATED_HEAD}: {exe} changed since the install, and {joined} {} missing or replaced. Reinstall with the \
same settings to put it back.",
            if gone.len() == 1 { "is" } else { "are" }
        );
    }
    out
}

/// Reinstall with the settings the folder's own record holds - the answer
/// to game_updated()'s offer.
pub fn repair(
    g: &Game,
    step: &mut dyn FnMut(usize, usize, &str) -> PyResult<()>,
    prog: &mut dyn FnMut(i64, &str),
    log: &mut dyn FnMut(&str),
    rep_out: &mut Option<Report>,
) -> PyResult<()> {
    let Some(mut opt) = options_from_manifest(&g.install_dir())? else {
        return Err(install_error(
            "This folder holds no install record of this tool, so there are no settings to reinstall with.",
        ));
    };
    install(g, &mut opt, step, prog, log, rep_out)
}

// ------------------------------------------------ the versions that worked

static WORKED_FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The worked-versions file a test points elsewhere (None: the real one).
pub fn set_worked_file(p: Option<PathBuf>) {
    *WORKED_FILE.lock().unwrap_or_else(|e| e.into_inner()) = p;
}

pub fn worked_file() -> PathBuf {
    if let Some(p) = WORKED_FILE.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return p;
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(pp::home);
    base.join("dlss5-autopilot").join("worked-versions.json")
}

pub const WORKED_KEEP: usize = 200;
/// The components whose exact build an install can be pinned to.
pub const PIN_KINDS: [&str; 7] = ["reshade", "optiscaler", "dlssnr", "dlss", "feeder", "renodx", "renodx_sf"];
/// Recorded components no install can be pinned to: a rollback fetches them
/// at their newest, and rollback_check() says so by name. The foveated
/// route's package is the one vetted tag, so it is put back while that holds.
pub const UNPINNED_KINDS: [&str; 10] =
    ["bridge", "upstream", "standalone", "uplift", "foveated", "dlssnr-amd", "dxvk", "remix_runtime", "dlssg", "mfg"];
const WORKED_DROP: [&str; 7] = ["files", "skipped", "notes", "warnings", "sidelined", "gpu_pref", "proxies_tried"];
pub const WORKED_SOURCES: [&str; 4] = ["did_it_work", "probe", "share_result", "autopilot"];
pub const NO_WORKED: &str =
    "No session of this game has been marked as working yet, so there are no versions to go back to.";

fn worked_records() -> Dict {
    let Ok(text) = pyos::read_text_py(&worked_file()) else { return Dict::new() };
    match pyjson::loads_py(&text) {
        Ok(J::Dict(d)) => d,
        _ => Dict::new(),
    }
}

fn key_of(root: &str) -> String {
    pp::normcase(&pp::pathlib_str(root))
}

fn at_key(v: &J) -> J {
    if let J::Dict(d) = v {
        if let Some(a @ (J::Int(_) | J::Float(_))) = d.get_str("at") {
            return a.clone();
        }
    }
    J::Int(PyInt::from_i64(0))
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Write down the component versions of the install in `root`, because a
/// session on it was marked as working. The record, or {} when there is no
/// complete install of ours to remember. Never fails.
pub fn remember_working(root: &str, source: &str) -> J {
    let r = (|| -> PyResult<J> {
        let Some(data) = previous_manifest(root)? else { return Ok(J::Dict(Dict::new())) };
        let J::Dict(dd) = &data else { return Ok(J::Dict(Dict::new())) };
        if !matches!(get(&data, "complete")?, Some(J::Bool(true))) || options_from_data(root, &data)?.is_none() {
            return Ok(J::Dict(Dict::new()));
        }
        // "Test without DLSS" ran with the neural pass off: a session that
        // worked there says nothing about the versions DLSS 5 works with.
        if get(&data, "nr_off")?.map(|v| v.truthy()).unwrap_or(false) {
            return Ok(J::Dict(Dict::new()));
        }
        let mut vers = Dict::new();
        if let Some(J::Dict(c)) = get(&data, "components")? {
            for k in PIN_KINDS {
                if let Some(J::Str(v)) = c.get_str(k) {
                    if !v.is_empty() && !v.starts_with(OWN_PREFIX) {
                        vers.set(J::s(k), J::s(v));
                    }
                }
            }
        }
        let mut record = Dict::new();
        for (k, v) in &dd.0 {
            if let J::Str(ks) = k {
                if WORKED_DROP.contains(&ks.as_str()) {
                    continue;
                }
            }
            record.set(k.clone(), v.clone());
        }
        let path = match get(&data, "path")? {
            Some(v) if v.truthy() => pyjson::py_str(v),
            _ => FEEDER.to_string(),
        };
        let tool = match get(&data, "tool")? {
            Some(v) if v.truthy() => pyjson::py_str(v),
            _ => String::new(),
        };
        let mut rec = Dict::new();
        rec.set(J::s("at"), J::Float(now()));
        rec.set(J::s("source"), J::s(if WORKED_SOURCES.contains(&source) { source } else { "" }));
        rec.set(J::s("path"), J::s(&path));
        rec.set(J::s("tool"), J::s(&tool));
        rec.set(J::s("versions"), J::Dict(vers));
        rec.set(J::s("record"), J::Dict(record));
        let mut all = worked_records();
        all.set(J::s(&key_of(root)), J::Dict(rec.clone()));
        if all.0.len() > WORKED_KEEP {
            let mut keys: Vec<(J, J)> = all.0.iter().map(|(k, v)| (k.clone(), at_key(v))).collect();
            // a stable sort on "at", Python's sorted()
            let mut i = 1;
            while i < keys.len() {
                let mut j = i;
                while j > 0 && pyjson::py_lt(&keys[j].1, &keys[j - 1].1)? {
                    keys.swap(j, j - 1);
                    j -= 1;
                }
                i += 1;
            }
            let drop_n = keys.len() - WORKED_KEEP;
            for (k, _) in keys.into_iter().take(drop_n) {
                all.pop(&k);
            }
        }
        let f = worked_file().to_string_lossy().into_owned();
        pyfs::mkdirs(&pp::parent(&f))?;
        let text = pyjson::dumps(&J::Dict(all), Some(1), false).map_err(|c| PyErr::new(c, ""))?;
        crate::route::write_atomic(&f, &text)?;
        Ok(J::Dict(rec))
    })();
    r.unwrap_or_else(|_| J::Dict(Dict::new()))
}

/// The last record remember_working() kept for this folder, or {}.
pub fn worked_versions(root: &str) -> J {
    let all = worked_records();
    let Some(J::Dict(rec)) = all.get_str(&key_of(root)) else { return J::Dict(Dict::new()) };
    if !matches!(rec.get_str("record"), Some(J::Dict(_))) {
        return J::Dict(Dict::new());
    }
    let Some(J::Dict(v)) = rec.get_str("versions") else { return J::Dict(Dict::new()) };
    let mut vers = Dict::new();
    for (k, x) in &v.0 {
        if let (J::Str(ks), J::Str(xs)) = (k, x) {
            if PIN_KINDS.contains(&ks.as_str()) && !xs.is_empty() {
                vers.set(k.clone(), x.clone());
            }
        }
    }
    let mut out = rec.clone();
    out.set(J::s("versions"), J::Dict(vers));
    J::Dict(out)
}

fn reshade_ver_ok(v: &str) -> bool {
    // [0-9]+(\.[0-9]+)+ in full
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() >= 2 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// Why `ver` of `kind` cannot be installed any more, or "".
pub fn pin_missing(kind: &str, ver: &str, build: &str) -> PyResult<String> {
    let n = net();
    if kind == "reshade" {
        // reshade.me serves every release at a fixed address
        if reshade_ver_ok(ver) {
            return Ok(String::new());
        }
        return Ok(format!("ReShade {ver}: not a version number this tool can fetch"));
    }
    if kind == "optiscaler" {
        if let Ok(Some(_)) = opti_release(build, ver) {
            return Ok(String::new());
        }
        return Ok(format!("OptiScaler {ver} is no longer on its release page and not in this PC's download cache"));
    }
    if kind == "feeder" {
        return Ok(match n.resolve_feeder(false, ver) {
            Ok(_) => String::new(),
            Err(_) => format!("DLSS5-Feeder {ver} is no longer on its release page"),
        });
    }
    // dlssnr / dlss / renodx / renodx_sf: a label of the catalog. A copy in
    // the cache alone is not enough - install() picks from the list, and a
    // label gone from it falls back to the newest build.
    if let Ok(cat) = n.rhi_catalog(false) {
        if let Some((_, fam)) = cat.iter().find(|(f, _)| f == kind) {
            if fam.iter().any(|e| e.label == ver) {
                return Ok(String::new());
            }
        }
    }
    Ok(format!("{kind} {ver} is no longer in the download list"))
}

/// (tag, archive url) of one exact OptiScaler release of `build`: its
/// release page first, then the cache; None when neither has it. A cache
/// name carries the tag but not the fork, and one tag can begin another
/// (v0.9, v0.9-beta), so a cached archive is the answer only when the page
/// does not have the release, and only one whose name passes the build's
/// skip/want names.
pub fn opti_release(build: &str, tag: &str) -> PyResult<Option<(String, String)>> {
    let n = net();
    let (rels, skip, want): (Vec<Value>, &[&str], &[&str]) = match dlss5_optiscaler::fork(build) {
        Some((api, skip)) => {
            let r = n.json_or_html(api).ok().and_then(|r| r.as_array().cloned()).unwrap_or_default();
            (r, skip, dlss5_optiscaler::want_of(build))
        }
        None => {
            let r = match n.json_or_html(dlss5_optiscaler::API) {
                Ok(first) => {
                    let mut v = vec![first];
                    v.extend(dlss5_optiscaler::older_releases(&n)?);
                    v
                }
                Err(_) => Vec::new(),
            };
            (r, &[], &[])
        }
    };
    for rel in rels {
        let Value::Object(o) = &rel else { continue };
        if o.get("tag_name").and_then(|t| t.as_str()) != Some(tag) {
            continue;
        }
        let assets = o.get("assets").cloned().unwrap_or(Value::Array(Vec::new()));
        if let Some(a) = dlss5_optiscaler::pick_archive(&assets, skip, want)? {
            let url = a.get("browser_download_url").and_then(|u| u.as_str()).unwrap_or("").to_string();
            return Ok(Some((tag.to_string(), url)));
        }
    }
    let cache = n.cache_dir()?.to_string_lossy().into_owned();
    let prefix = format!("OptiScaler-DLSSNR-{tag}-");
    let lp = prefix.to_lowercase();
    let mut hits: Vec<String> = match pyfs::scandir_files(&cache) {
        Ok(es) => es.into_iter().filter(|(nm, _)| nm.to_lowercase().starts_with(&lp)).map(|(nm, _)| nm).collect(),
        Err(_) => Vec::new(),
    };
    hits.sort_by_key(|nm| pp::normcase(&pp::pjoin(&cache, nm)));
    for nm in hits {
        let p = pp::pjoin(&cache, &nm);
        if pyfs::is_file(&p)? && !nm.ends_with(".part") {
            let stem: String = nm.chars().skip(prefix.chars().count()).collect();
            let low = stem.to_lowercase();
            if skip.iter().any(|k| low.contains(k)) || (!want.is_empty() && !want.iter().any(|k| low.contains(k))) {
                continue;
            }
            return Ok(Some((tag.to_string(), format!("https://github.com/cache/releases/download/{tag}/{stem}"))));
        }
    }
    Ok(None)
}

/// (version, setup url): the pinned version (rollback), else the newest.
pub fn reshade_release(opt: &Options) -> PyResult<(String, String)> {
    if !opt.reshade_version.is_empty() {
        return Ok((opt.reshade_version.clone(), sources::reshade_url(&opt.reshade_version)));
    }
    net().resolve_reshade()
}

/// The pinned OptiScaler release (rollback), or None for the newest. A pin
/// that cannot be had any more is refused, never swapped for the newest.
pub fn opti_pinned(opt: &Options) -> PyResult<Option<(Value, Value)>> {
    if opt.opti_tag.is_empty() {
        return Ok(None);
    }
    match opti_release(&opt.opti_build, &opt.opti_tag)? {
        Some((t, u)) => Ok(Some((Value::from(t), Value::from(u)))),
        None => Err(PyErr::new(
            "RuntimeError",
            format!("OptiScaler {} is no longer on its release page and not in this PC's download cache.", opt.opti_tag),
        )),
    }
}

/// rollback_check(): (ok, versions, missing, text), decided before the
/// first write.
pub fn rollback_check(g: &Game) -> PyResult<(bool, Dict, Vec<String>, String)> {
    let rec = worked_versions(&g.install_dir());
    let J::Dict(r) = &rec else { unreachable!() };
    if r.is_empty() {
        return Ok((false, Dict::new(), Vec::new(), NO_WORKED.to_string()));
    }
    let Some(J::Dict(vers)) = r.get_str("versions").cloned() else { unreachable!() };
    let build = match r.get_str("record") {
        Some(J::Dict(d)) => match d.get_str("opti_build") {
            Some(v) if v.truthy() => pyjson::py_str(v),
            _ => String::new(),
        },
        _ => String::new(),
    };
    let mut missing = Vec::new();
    let mut said_parts = Vec::new();
    for k in PIN_KINDS {
        if let Some(J::Str(v)) = vers.get_str(k) {
            let w = pin_missing(k, v, &build)?;
            if !w.is_empty() {
                missing.push(w);
            }
            said_parts.push(format!("{k} {v}"));
        }
    }
    let said = if said_parts.is_empty() { "no pinned components".to_string() } else { said_parts.join(", ") };
    if !missing.is_empty() {
        let text = format!(
            "Cannot go back to the versions that worked ({said}): {}. Nothing was changed.",
            missing.join("; ")
        );
        return Ok((false, vers, missing, text));
    }
    let path = r.get_str("path").map(pyjson::py_str).unwrap_or_else(|| "None".into());
    let mut text = format!("Reinstall the {path} route with the versions that worked: {said}.");
    let mut newest = Vec::new();
    if let Some(J::Dict(d)) = r.get_str("record") {
        if let Some(J::Dict(c)) = d.get_str("components") {
            for k in UNPINNED_KINDS {
                if let Some(J::Str(v)) = c.get_str(k) {
                    if !v.is_empty() && !v.starts_with(OWN_PREFIX) && !(k == "foveated" && v == sources::FOVEATED_TAG) {
                        newest.push(format!("{k} {v}"));
                    }
                }
            }
        }
    }
    if !newest.is_empty() {
        text.push_str(&format!(
            " These cannot be pinned and come at their newest, not the version that worked: {}.",
            newest.join(", ")
        ));
    }
    Ok((true, vers, Vec::new(), text))
}

/// The options of the install that worked, with its versions pinned.
pub fn rollback_options(root: &str, rec: &J) -> PyResult<Option<Options>> {
    let data = match rec {
        J::Dict(d) => d.get_str("record").cloned().unwrap_or(J::Null),
        _ => J::Null,
    };
    let Some(mut opt) = options_from_data(root, &data)? else { return Ok(None) };
    let empty = Dict::new();
    let v = match rec {
        J::Dict(d) => match d.get_str("versions") {
            Some(J::Dict(x)) => x.clone(),
            _ => empty,
        },
        _ => empty,
    };
    let s = |k: &str| match v.get_str(k) {
        Some(J::Str(x)) => x.clone(),
        _ => String::new(),
    };
    opt.reshade_version = s("reshade");
    opt.opti_tag = if opt.path == OPTI { s("optiscaler") } else { String::new() };
    if !s("dlssnr").is_empty() {
        opt.dlssnr = Some(s("dlssnr"));
    }
    if !s("dlss").is_empty() {
        opt.dlss = Some(s("dlss"));
    }
    if !s("feeder").is_empty() && opt.path == FEEDER {
        opt.feeder_tag = s("feeder");
    }
    // renodx-dlss SF on its own route, renodx-dlss5 on the others: the same
    // field picks either, and each is recorded under its own name.
    if opt.path == ROUTE_RENODX {
        if !s("renodx_sf").is_empty() {
            opt.renodx = Some(s("renodx_sf"));
        }
    } else if !s("renodx").is_empty() {
        opt.renodx = Some(s("renodx"));
    }
    // "Test without DLSS" is never what worked (remember_working refuses
    // it; an older record may still hold it): the pass goes back on.
    opt.nr_off = false;
    Ok(Some(opt))
}

/// Reinstall this game with the component versions of its last session
/// marked as working; refused before anything is written.
pub fn rollback(
    g: &Game,
    step: &mut dyn FnMut(usize, usize, &str) -> PyResult<()>,
    prog: &mut dyn FnMut(i64, &str),
    log: &mut dyn FnMut(&str),
    rep_out: &mut Option<Report>,
) -> PyResult<()> {
    let (ok, _, _, text) = rollback_check(g)?;
    if !ok {
        return Err(install_error(text));
    }
    let root = g.install_dir();
    let Some(mut opt) = rollback_options(&root, &worked_versions(&root))? else {
        return Err(install_error(NO_WORKED));
    };
    install(g, &mut opt, step, prog, log, rep_out)
}

#[allow(dead_code)]
fn _unused(_: &Path) {}
