//! core/profiles.py: named settings profiles - save the dials that worked
//! for one game, apply them to another with one click.
//!
//! A profile is a small JSON file under the settings folder:
//!
//! ```text
//! %LOCALAPPDATA%\dlss5-autopilot\profiles\<safe-name>.json
//! ```
//!
//! Only the GAME-INDEPENDENT fields of installer.Options go in. native_dlss
//! (found per game), renodx_local (a path on this machine) and
//! ignore_gpu_mismatch (a one-off override) are never written and never
//! overwritten by apply().
//!
//! Three presets (Quality / Balanced / Performance) are always listed but
//! never written to disk.

#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::path::Path;
use std::sync::Mutex;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::fs as pyfs;
use dlss5_core::py::int::PyInt;
use dlss5_core::py::ops;
use dlss5_core::py::json::{self as pyjson, Dict, LoadErr, J, SURR_BASE};
use dlss5_core::py::os as pyos;
use dlss5_core::py::path as pypath;

// ------------------------------------------------------------------ Options

pub use dlss5_installbase::Options;

// The Options fields a profile carries - everything else is per game or per
// machine. Order matters only for how the JSON reads.
// `dlssd` is deliberately not here: a ray-reconstruction swap is about
// one game's own runtime, and carrying it to another game would ask for a
// file that game may not have. `overlay_key` and `target_fps` are the same
// shape - they live in the settings, not in a per-game profile.
// Of the 3.0 options the dials go in (fps cap, highlight protect, HUD
// untouched, the renodx look, the foveated keys); left out: own_files (paths
// on this machine), confirm_builtin_nr (one game's answer), nr_off and
// crash_guard (a test or a guard for one game), reshade_version/opti_tag
// (rollback only), vr_headset (goes with vr, which is not carried either)
// and probe.
pub const FIELDS: [&str; 22] = [
    "path", "provider", "renodx", "dlssnr", "dlss", "keep_game_dlss", "feed", "nr", "feeder_prerelease",
    "feeder_tag", "reshade_proxy", "opti_proxy", "opti_build", "dxvk", "feed_helper", "hud_untouched", "look",
    "fps_cap", "fov", "highlight_protect", "highlight_strength", "highlight_threshold",
];

/// getattr(opt, f) for a profile field, as the value Python holds.
pub fn field(opt: &Options, f: &str) -> J {
    let o = |v: &Option<String>| v.as_ref().map(|s| J::Str(s.clone())).unwrap_or(J::Null);
    match f {
        "path" => J::Str(opt.path.clone()),
        "provider" => J::Int(opt.provider.clone()),
        "renodx" => o(&opt.renodx),
        "dlssnr" => o(&opt.dlssnr),
        "dlss" => o(&opt.dlss),
        "keep_game_dlss" => J::Bool(opt.keep_game_dlss),
        "feed" => opt.feed.clone(),
        "nr" => opt.nr.clone(),
        "feeder_prerelease" => J::Bool(opt.feeder_prerelease),
        "feeder_tag" => J::Str(opt.feeder_tag.clone()),
        "reshade_proxy" => J::Str(opt.reshade_proxy.clone()),
        "opti_proxy" => J::Str(opt.opti_proxy.clone()),
        "opti_build" => J::Str(opt.opti_build.clone()),
        "dxvk" => J::Bool(opt.dxvk),
        "feed_helper" => J::Bool(opt.feed_helper),
        "hud_untouched" => J::Bool(opt.hud_untouched),
        "look" => opt.look.clone(),
        "fps_cap" => J::Int(PyInt::from_i64(opt.fps_cap)),
        "fov" => opt.fov.clone(),
        "highlight_protect" => J::Bool(opt.highlight_protect),
        "highlight_strength" => J::Int(PyInt::from_i64(opt.highlight_strength)),
        "highlight_threshold" => J::Int(PyInt::from_i64(opt.highlight_threshold)),
        _ => J::Null,
    }
}

// work_resolution is the feeder's only cost dial (the route is always DLAA -
// see feedcfg). OptiScaler's WorkingScale is quadratic in cost, which is why
// its steps are wider than the feeder's for the same three names.
pub const BUILTINS: [&str; 3] = ["Quality", "Balanced", "Performance"];

fn builtin(name: &str) -> Option<Options> {
    let (wr, ws) = match name {
        "Quality" => (100, 1.0),
        "Balanced" => (85, 0.75),
        "Performance" => (70, 0.5),
        _ => return None,
    };
    let mut feed = Dict::new();
    feed.set(J::s("work_resolution"), J::Int(PyInt::from_i64(wr)));
    let mut nr = Dict::new();
    nr.set(J::s("WorkingScale"), J::Float(ws));
    nr.set(J::s("Preset"), J::Int(PyInt::zero()));
    Some(Options { feed: J::Dict(feed), nr: J::Dict(nr), ..Options::default() })
}

pub fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name)
}

// ------------------------------------------------------------------ where

// Next to settings.json, NOT prefs.app_dir(): the app folder is read-only in
// a portable install and gets wiped by a self-update.
static DIR: Mutex<Option<String>> = Mutex::new(None);
static NOW: Mutex<Option<String>> = Mutex::new(None);

/// profiles.DIR
pub fn dir() -> String {
    if let Some(d) = DIR.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return d;
    }
    let f = dlss5_prefs::file();
    pypath::pjoin(&pypath::parent(&f.to_string_lossy()), "profiles")
}

/// Point DIR elsewhere (the probe's scratch folder).
pub fn set_dir(d: Option<String>) {
    *DIR.lock().unwrap_or_else(|e| e.into_inner()) = d;
}

/// Fix the "saved" stamp (the probe's questions compare written bytes).
pub fn set_now(s: Option<String>) {
    *NOW.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

fn now_iso() -> String {
    if let Some(s) = NOW.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return s;
    }
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

/// A file name Windows will accept, whatever the user typed.
///
/// Anything outside the ASCII letters/digits/space/-/_ set is dropped, so a
/// name made of only odd characters is still given a stable fallback name
/// rather than an empty file stem.
pub fn safe_name(name: &str) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || c == ' ' || c == '_' || c == '-';
    let mut s = String::new();
    let mut run = false;
    for c in dlss5_core::py::strip(name).chars() {
        if ok(c) {
            s.push(c);
            run = false;
        } else if !run {
            s.push('_');
            run = true;
        }
    }
    let s = s.trim_matches([' ', '.', '_']);
    let mut out = String::new();
    for c in s.chars() {
        if c == '_' && out.ends_with('_') {
            continue;
        }
        out.push(c);
    }
    if out.is_empty() {
        out = "profile".into();
    }
    out.chars().take(60).collect()
}

pub fn path_of(name: &str) -> String {
    pypath::pjoin(&dir(), &format!("{}.json", safe_name(name)))
}

/// Code points, with a lone surrogate back at its own value, so strings
/// order the way Python orders them.
fn cp_key(s: &str) -> Vec<u32> {
    s.chars()
        .map(|c| if pyjson::is_surrogate_char(c) { c as u32 - SURR_BASE + 0xD800 } else { c as u32 })
        .collect()
}

/// Display names of every profile, built-ins first, then files by name.
pub fn list_profiles() -> PyResult<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    let mut files = pypath::glob(Path::new(&dir()), "*.json");
    dlss5_core::py::sort_paths(&mut files);
    for p in files {
        let stem = pypath::stem_of(&pypath::name(&p.to_string_lossy()));
        // FIXED (profiles-list): one profile file that is not UTF-8 or is
        // nested too deep raised out of list_profiles in core/, and the
        // window then showed "(none)" - every built-in and saved profile
        // gone (ctl_game.py:1746 swallows the error). Such a file lists
        // under its file name, like any other unreadable one.
        let n = match pyos::read_text_py(&p) {
            Err(_) => stem,
            Ok(t) => match pyjson::loads(&t) {
                Ok(J::Dict(d)) => match d.get_str("name") {
                    Some(v) if v.truthy() => pyjson::py_str(v),
                    _ => stem,
                },
                Ok(_) | Err(LoadErr::Value) | Err(LoadErr::Recursion) => stem,
            },
        };
        if !names.contains(&n) && !is_builtin(&n) {
            names.push(n);
        }
    }
    let mut keyed: Vec<(Vec<u32>, String)> = names.into_iter().map(|n| (cp_key(&n.to_lowercase()), n)).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out: Vec<String> = BUILTINS.iter().map(|s| s.to_string()).collect();
    out.extend(keyed.into_iter().map(|(_, n)| n));
    Ok(out)
}

fn value_error(msg: String) -> PyErr {
    PyErr::new("ValueError", msg)
}

pub fn save(name: &str, opt: &Options) -> PyResult<String> {
    if is_builtin(name) {
        return Err(value_error(format!("'{name}' is a built-in preset and cannot be replaced.")));
    }
    let mut data = Dict::new();
    data.set(J::s("name"), J::s(dlss5_core::py::strip(name)));
    data.set(J::s("saved"), J::Str(now_iso()));
    data.set(J::s("app_version"), J::s(dlss5_update::VERSION));
    for f in FIELDS {
        data.set(J::s(f), field(opt, f));
    }
    let p = path_of(name);
    pyfs::mkdirs(&pypath::parent(&p))?;
    let text = pyjson::dumps(&J::Dict(data), Some(2), false).map_err(|c| PyErr::new(c, ""))?;
    match pyos::write_text(Path::new(&p), &text) {
        Ok(()) => Ok(p),
        Err(pyos::WriteErr::Os(e)) => Err(PyErr::io(&e, Some(Path::new(&p)))),
        Err(pyos::WriteErr::Encode) => Err(PyErr::new("UnicodeEncodeError", "")),
    }
}

/// Options from a JSON dict: unknown keys ignored, missing keys default.
///
/// Types are coerced because a hand-edited file is the most likely source
/// of a wrong one, and a str where an int is expected would only blow up
/// much later inside the installer.
pub fn from_dict(data: &Dict) -> PyResult<Options> {
    let mut o = Options::default();
    for f in FIELDS {
        let Some(v) = data.get_str(f) else { continue };
        let s_or = |d: &str| if matches!(v, J::Null) { d.to_string() } else { pyjson::py_str(v) };
        let opt_s = || if matches!(v, J::Null) || v.as_str() == Some("") { None } else { Some(pyjson::py_str(v)) };
        let d = || if matches!(v, J::Dict(_)) { v.clone() } else { J::Dict(Dict::new()) };
        match f {
            "path" => o.path = s_or(&o.path),
            // FIXED (profiles-dials): a hand-edited provider that is not a
            // whole number ([1], "x", 1e400) raised TypeError/ValueError/
            // OverflowError out of load(); it keeps the default, as a
            // missing key does.
            "provider" => {
                if let Ok(n) = pyjson::int_of(v) {
                    o.provider = n;
                }
            }
            "renodx" => o.renodx = opt_s(),
            "dlssnr" => o.dlssnr = opt_s(),
            "dlss" => o.dlss = opt_s(),
            "keep_game_dlss" => o.keep_game_dlss = v.truthy(),
            "feed" => o.feed = d(),
            "nr" => o.nr = d(),
            "feeder_prerelease" => o.feeder_prerelease = v.truthy(),
            "feeder_tag" => o.feeder_tag = s_or(""),
            "reshade_proxy" => o.reshade_proxy = s_or(""),
            "opti_proxy" => o.opti_proxy = s_or(""),
            "opti_build" => o.opti_build = s_or(""),
            "dxvk" => o.dxvk = v.truthy(),
            "feed_helper" => o.feed_helper = v.truthy(),
            "hud_untouched" => o.hud_untouched = v.truthy(),
            "look" => o.look = d(),
            "fov" => o.fov = d(),
            "highlight_protect" => o.highlight_protect = v.truthy(),
            // A value that is not a whole number in 64 bits keeps the
            // default, as a missing key does.
            "fps_cap" | "highlight_strength" | "highlight_threshold" => {
                if let Some(n) = pyjson::int_of(v).ok().and_then(|n| n.to_i64()) {
                    match f {
                        "fps_cap" => o.fps_cap = n,
                        "highlight_strength" => o.highlight_strength = n,
                        _ => o.highlight_threshold = n,
                    }
                }
            }
            _ => {}
        }
    }
    if !dlss5_dlss::ALL_ROUTES.contains(&o.path.as_str()) {
        return Err(value_error(format!(
            "The profile asks for route '{}', which this version does not know. Known routes: {}.",
            o.path,
            dlss5_dlss::ALL_ROUTES.join(", ")
        )));
    }
    Ok(o)
}

pub fn load(name: &str) -> PyResult<Options> {
    if let Some(o) = builtin(name) {
        return Ok(o);
    }
    let p = path_of(name);
    let text = match pyos::read_text_py(Path::new(&p)) {
        Ok(t) => t,
        Err(e) if e.isa("OSError") => return Err(value_error(format!("No profile named '{name}'."))),
        // FIXED (profiles-list): an undecodable or too-deep file is "not
        // valid JSON" (ValueError, which the callers show), not a
        // UnicodeDecodeError/RecursionError out of the load.
        Err(e) => return Err(value_error(format!("Profile '{name}' is not valid JSON: {}", e.msg))),
    };
    let data = match pyjson::loads(&text) {
        Ok(v) => v,
        Err(LoadErr::Recursion) => {
            return Err(value_error(format!("Profile '{name}' is not valid JSON: {}", pyjson::recursion_err(&text).msg)))
        }
        Err(LoadErr::Value) => {
            // the JSONDecodeError's own text, from the same scanner
            let why = pyjson::loads_value(&text).err().map(|e| e.msg).unwrap_or_default();
            return Err(value_error(format!("Profile '{name}' is not valid JSON: {why}")));
        }
    };
    match data {
        J::Dict(d) => from_dict(&d),
        _ => Err(value_error(format!("Profile '{name}' does not hold settings."))),
    }
}

pub fn delete(name: &str) -> PyResult<()> {
    if is_builtin(name) {
        return Err(value_error(format!("'{name}' is a built-in preset and cannot be deleted.")));
    }
    match pyfs::unlink(&path_of(name)) {
        Err(e) if e.cls == "FileNotFoundError" => Ok(()),
        r => r,
    }
}

/// base with the profile's fields overlaid; per-game fields untouched.
pub fn apply(base: &Options, prof: &Options) -> Options {
    let p = prof.clone();
    Options {
        path: p.path,
        provider: p.provider,
        renodx: p.renodx,
        dlssnr: p.dlssnr,
        dlss: p.dlss,
        keep_game_dlss: p.keep_game_dlss,
        feed: p.feed,
        nr: p.nr,
        feeder_prerelease: p.feeder_prerelease,
        feeder_tag: p.feeder_tag,
        reshade_proxy: p.reshade_proxy,
        opti_proxy: p.opti_proxy,
        opti_build: p.opti_build,
        dxvk: p.dxvk,
        feed_helper: p.feed_helper,
        hud_untouched: p.hud_untouched,
        look: p.look,
        fps_cap: p.fps_cap,
        fov: p.fov,
        highlight_protect: p.highlight_protect,
        highlight_strength: p.highlight_strength,
        highlight_threshold: p.highlight_threshold,
        ..base.clone()
    }
}

fn label(table: &[(i64, &'static str)], k: &PyInt) -> Option<&'static str> {
    let k = k.to_i64()?;
    table.iter().find(|(n, _)| *n == k).map(|(_, l)| *l)
}

/// d.get(key, default) on a value Python expects to be a dict.
fn dget(d: &J, key: &str) -> PyResult<Option<J>> {
    pyjson::jget(d, key).map(|v| v.cloned())
}

fn int_j(v: &J) -> PyResult<PyInt> {
    pyjson::int_of(v)
}

/// Short lines for the GUI: only what differs from a plain install.
pub fn describe(opt: &Options) -> PyResult<Vec<String>> {
    let mut out = vec![format!("route {}", opt.path)];
    if opt.path == dlss5_dlss::FEEDER {
        let lab = opt
            .provider
            .to_i64()
            .and_then(dlss5_reshade_ini::provider)
            .map(|p| p.1)
            .unwrap_or("?");
        out.push(format!("provider {} ({})", opt.provider, lab.split(" (").next().unwrap_or("")));
    }
    // FIXED (profiles-dials): describe() read every feed/nr dial with bare
    // int()/float(), so one hand-edited value ("x", [1], NaN, 1e400) or a
    // feed/nr that is not a dict raised out of the GUI's summary. A dial
    // that does not read as a number is left out of the lines.
    let empty = J::Dict(Dict::new());
    let feed = if matches!(opt.feed, J::Dict(_)) { &opt.feed } else { &empty };
    let nr = if matches!(opt.nr, J::Dict(_)) { &opt.nr } else { &empty };
    if let Some(wr) = dget(feed, "work_resolution")? {
        if !matches!(wr, J::Null) {
            if let Ok(n) = int_j(&wr) {
                out.push(format!("work resolution {n}%"));
            }
        }
    }
    let pr = dget(feed, "preset")?.unwrap_or(J::Int(PyInt::zero()));
    let pr = if pr.truthy() { int_j(&pr).unwrap_or_else(|_| PyInt::zero()) } else { PyInt::zero() };
    if !pr.is_zero() {
        let t = match label(dlss5_feedcfg::PRESETS, &pr) {
            Some(l) => format!("feed preset {l}"),
            None => format!("feed preset {pr}"),
        };
        out.push(t.split(" (").next().unwrap_or("").to_string());
    }
    let minus1 = || PyInt::from_i64(-1);
    let hd = int_j(&dget(feed, "hdr")?.unwrap_or(J::Int(minus1()))).unwrap_or_else(|_| minus1());
    if hd.cmp_i64(-1) != std::cmp::Ordering::Equal {
        out.push(format!("hdr {}", label(dlss5_feedcfg::HDR, &hd).map(String::from).unwrap_or(hd.to_string())));
    }
    let di = int_j(&dget(feed, "depth_inverted")?.unwrap_or(J::Int(minus1()))).unwrap_or_else(|_| minus1());
    if di.cmp_i64(-1) != std::cmp::Ordering::Equal {
        out.push(format!("depth {}", label(dlss5_feedcfg::DEPTH, &di).map(String::from).unwrap_or(di.to_string())));
    }
    if let Some(ws) = dget(nr, "WorkingScale")? {
        if !matches!(ws, J::Null) {
            if let Ok(n) = ops::float_of(&ws).and_then(|x| ops::round_int(x * 100.0)) {
                out.push(format!("model resolution {n}%"));
            }
        }
    }
    let named = |v: &J, table: &[(i64, &'static str)]| -> Option<String> {
        let k = int_j(v).ok()?;
        Some(label(table, &k).map(String::from).unwrap_or_else(|| pyjson::py_str(v)))
    };
    if let Some(pr) = dget(nr, "Preset")? {
        if pr.truthy() {
            if let Some(n) = named(&pr, &dlss5_optiscaler::NR_PRESETS) {
                out.push(format!("model preset {n}"));
            }
        }
    }
    if let Some(st) = dget(nr, "Style")? {
        if st.truthy() {
            if let Some(n) = named(&st, &dlss5_optiscaler::NR_STYLES) {
                out.push(format!("style {n}"));
            }
        }
    }
    if let Some(ps) = dget(nr, "Passes")? {
        if matches!(ps, J::Bool(_) | J::Int(_) | J::Float(_)) {
            if let Ok(n) = int_j(&ps) {
                if n.cmp_i64(1) == std::cmp::Ordering::Greater {
                    out.push(format!("model passes {n}x"));
                }
            }
        }
    }
    fn t(v: &Option<String>) -> Option<&str> {
        v.as_deref().filter(|s| !s.is_empty())
    }
    if let Some(v) = t(&opt.dlssnr) {
        out.push(format!("dlssnr {v}"));
    }
    if let Some(v) = t(&opt.dlss) {
        out.push(format!("dlss {v}"));
    }
    if let Some(v) = t(&opt.renodx) {
        out.push(format!("renodx {v}"));
    }
    if !opt.keep_game_dlss {
        out.push("replace the game's own DLSS".into());
    }
    if !opt.feeder_tag.is_empty() {
        out.push(format!("feeder {}", opt.feeder_tag));
    } else if opt.feeder_prerelease {
        out.push("feeder pre-release".into());
    }
    if !opt.reshade_proxy.is_empty() {
        out.push(format!("reshade as {}", opt.reshade_proxy));
    }
    if !opt.opti_proxy.is_empty() {
        out.push(format!("optiscaler as {}", opt.opti_proxy));
    }
    if !opt.opti_build.is_empty() {
        // The wilsjo2 build carries a placement with it, and a profile that
        // names the build without it describes only half of what it does.
        let extra = if dlss5_optiscaler::is_presr(&opt.opti_build) { " (neural pass before the upscaler)" } else { "" };
        out.push(format!("optiscaler build: {}{extra}", opt.opti_build));
    }
    if opt.dxvk {
        out.push("dxvk".into());
    }
    if opt.fps_cap > 0 {
        out.push(format!("fps cap {}", opt.fps_cap));
    }
    if opt.highlight_protect {
        out.push("highlight protect".into());
    }
    if opt.hud_untouched {
        out.push("HUD untouched".into());
    }
    Ok(out)
}
