//! 3.0 wave B (installer.py "3.0: own files, NR off, look, HUD"): the
//! person's own component files, "test without DLSS", the HUD and look
//! choices, crash protection and the alternate proxy name.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::*;
use dlss5_core::py::os as pyos;
use serde_json::Value;

/// The components a person can bring, what each is, and the routes that
/// install it.
pub const OWN_KINDS: [&str; 4] = ["dlssnr", "optiscaler", "reshade", "feeder"];

pub fn own_name(kind: &str) -> &'static str {
    match kind {
        "dlssnr" => "nvngx_dlssnr.dll",
        "optiscaler" => "OptiScaler package (.zip or .7z)",
        "reshade" => "ReShade DLL (ReShade64.dll or ReShade32.dll)",
        _ => "DLSS5-Feeder add-on (.addon64 or .addon32)",
    }
}

pub fn own_routes(kind: &str) -> &'static [&'static str] {
    match kind {
        "dlssnr" => &[NATIVE, BRIDGE, FEEDER, OPTI, ROUTE_RENODX, UPSTREAM, STANDALONE, UPLIFT, ROUTE_REMIX, FOVEATED],
        "optiscaler" => &[OPTI],
        "reshade" => &[NATIVE, BRIDGE, FEEDER, ROUTE_RENODX, UPSTREAM, STANDALONE, UPLIFT],
        "feeder" => &[FEEDER],
        _ => &[],
    }
}

/// What the record says for a component that came from the person's file.
pub const OWN_PREFIX: &str = "own:";

pub fn own_hash(p: &str) -> PyResult<String> {
    dlss5_net::net::sha256(Path::new(p))
}

fn path_str(v: &J) -> String {
    // str(path or "")
    if v.truthy() {
        pyjson::py_str(v)
    } else {
        String::new()
    }
}

/// Why this file cannot stand in for `kind` here, or "".
pub fn own_file_problem(kind: &str, path: &J, g: &Game, opt: &Options) -> String {
    if !OWN_KINDS.contains(&kind) {
        return format!("'{kind}' is not a component that can come from your own file.");
    }
    let what = own_name(kind);
    if !own_routes(kind).contains(&opt.path.as_str()) {
        return format!(
            "The {} route does not install a {what}, so your own file for it would not be used. Clear it, or pick a \
route that installs one.",
            opt.path
        );
    }
    let raw = path_str(path);
    let p = pp::pathlib_str(&raw);
    let pname = pp::name(&p);
    if py::strip(&raw).is_empty() || !pyfs::is_file(&p).unwrap_or(false) {
        return format!("Your own {what} is not there: {p}");
    }
    if kind == "optiscaler" {
        if pp::suffix(&pname).to_lowercase() == ".7z" {
            return String::new();
        }
        let names: Vec<String> = match dlss5_core::py::zip::ZipFile::open(Path::new(&p)) {
            Ok(z) => z.namelist().iter().map(|n| n.rsplit('/').next().unwrap_or("").to_lowercase()).collect(),
            Err(_) => return format!("Your own {what} is not a .zip or .7z archive: {pname}"),
        };
        if !names.contains(&dlss5_optiscaler::MAIN_DLL.to_lowercase()) {
            return format!("Your own {what} holds no {}: {pname}", dlss5_optiscaler::MAIN_DLL);
        }
        return String::new();
    }
    if kind == "dlssnr" {
        let (ok, why) = is_win64_dll(&p, 200_000);
        if !ok {
            return format!("Your own {what} cannot be used: {}.", why.replace("the download", "the file"));
        }
        let (compat, why_gpu) = dlss5_gpu::check(Path::new(&p), gpu_detect().1);
        if compat == Some(false) && !opt.ignore_gpu_mismatch {
            return format!("Your own {what} will not run on this card. {why_gpu}");
        }
        return String::new();
    }
    let mut want = if is_n(&g.bitness, 64) { 64 } else { 32 };
    if kind == "feeder" {
        want = if feeder_addon(g, opt).ends_with("64") { 64 } else { 32 };
    }
    let bits = match pe::exe_bitness(Path::new(&p)) {
        Ok(b) => b,
        Err(e) => return format!("Your own {what} is not a Windows binary ({e}): {pname}"),
    };
    if bits != want {
        return format!("Your own {what} is {bits}-bit and this needs the {want}-bit one: {pname}");
    }
    if kind == "reshade" {
        if !is_reshade(&p) {
            return format!("Your own {what} is not ReShade: {pname}");
        }
        if is(&g.api, "Vulkan") || uses_dxvk(g, opt) || opt.vr || split(g, opt) {
            return format!(
                "Your own {what} cannot be used on this game: ReShade reaches it as a Vulkan/OpenXR layer or beside \
the 64-bit helper, and that needs ReShade's own setup."
            );
        }
    }
    String::new()
}

fn own_dict(opt: &Options) -> Option<&Dict> {
    match &opt.own_files {
        J::Dict(d) => Some(d),
        _ => None,
    }
}

/// The first own_file_problem() over every file picked, or "".
pub fn own_files_problem(g: &Game, opt: &Options) -> String {
    let Some(own) = own_dict(opt) else { return String::new() };
    for kind in OWN_KINDS {
        if let Some(v) = own.get_str(kind) {
            if !py::strip(&path_str(v)).is_empty() {
                let why = own_file_problem(kind, v, g, opt);
                if !why.is_empty() {
                    return why;
                }
            }
        }
    }
    for (k, v) in &own.0 {
        let ks = pyjson::py_str(k);
        if !matches!(k, J::Str(s) if OWN_KINDS.contains(&s.as_str())) {
            return own_file_problem(&ks, v, g, opt);
        }
    }
    String::new()
}

/// The person's file for `kind`, when this route installs that kind.
pub fn own(opt: &Options, kind: &str) -> Option<String> {
    let v = own_dict(opt).and_then(|d| d.get_str(kind)).map(path_str).unwrap_or_default();
    let v = py::strip(&v).to_string();
    if !v.is_empty() && own_routes(kind).contains(&opt.path.as_str()) {
        Some(pp::pathlib_str(&v))
    } else {
        None
    }
}

/// The person's OptiScaler archive, copied into the download cache under
/// its content hash.
pub fn own_package(src: &str) -> PyResult<String> {
    let cache = net().cache_dir()?.to_string_lossy().into_owned();
    let sha = own_hash(src)?;
    let dest = pp::pjoin(&cache, &format!("own-{}-{}", &sha[..12], pp::name(src)));
    if !pyfs::is_file(&dest)? {
        // Through a .part name: a copy cut short is never the cached file.
        let tmp = format!("{dest}.part");
        pyfs::copyfile(src, &tmp)?;
        pyfs::replace(&tmp, &dest)?;
    }
    Ok(dest)
}

/// A one-file ZIP_STORED archive, byte for byte as zipfile.writestr(ZipInfo(
/// name, date_time=(1980, 1, 1, 0, 0, 0)), data) writes it.
fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
    let nb = name.as_bytes();
    let flags: u16 = if name.is_ascii() { 0 } else { 0x800 };
    let crc = crc32(data);
    let (time, date) = (0u16, 0x21u16);
    let mut out = Vec::new();
    let head = |out: &mut Vec<u8>, central: bool| {
        if central {
            out.extend_from_slice(&0x02014b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0]);
        } else {
            out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        }
        out.extend_from_slice(&[20, 0]);
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&time.to_le_bytes());
        out.extend_from_slice(&date.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
    };
    head(&mut out, false);
    out.extend_from_slice(nb);
    out.extend_from_slice(data);
    let at = out.len();
    head(&mut out, true);
    // comment, disk, internal attributes (the extra length is in head());
    // then 0o600 << 16 and offset 0 - 14 bytes, as zipfile writes them
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0x80, 0x01, 0, 0, 0, 0]);
    out.extend_from_slice(nb);
    let size = out.len() - at;
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&(at as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut c: u32 = 0xFFFF_FFFF;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// A build-list entry for the person's nvngx_dlssnr.dll: a one-file zip in
/// the download cache under its content hash.
pub fn own_dlssnr_entry(src: &str) -> PyResult<Value> {
    let sha = own_hash(src)?[..12].to_string();
    let cache = net().cache_dir()?.to_string_lossy().into_owned();
    let z = pp::pjoin(&cache, &format!("own-{sha}-{DLSSNR}.zip"));
    if !pyfs::is_file(&z)? {
        let tmp = pp::pjoin(&cache, &format!("own-{sha}-{DLSSNR}.zip.part"));
        let data = pyfs::read_bytes(src)?;
        pyfs::write_bytes(&tmp, &stored_zip(DLSSNR, &data))?;
        pyfs::replace(&tmp, &z)?;
    }
    Ok(serde_json::json!({"label": format!("{OWN_PREFIX}{sha}"), "url": z}))
}

// ------------------------------------------------------- test without DLSS

pub const NR_OFF_ROUTES: [&str; 8] = [NATIVE, BRIDGE, FEEDER, ROUTE_RENODX, UPLIFT, OPTI, AMD, FOVEATED];

/// The ReShade routes' switch, by the add-on each installs.
pub fn nr_switch_of(path: &str) -> Option<&'static str> {
    match path {
        p if p == NATIVE || p == BRIDGE || p == FEEDER => Some("renodx-dlss5"),
        p if p == ROUTE_RENODX => Some("renodx-sf"),
        p if p == UPLIFT => Some("uplift"),
        _ => None,
    }
}

pub const NR_OFF_NOTE: &str = "Test without DLSS 5: everything this route needs is in place and the neural pass is \
switched off. If the game still crashes, DLSS 5 is not the cause; if it runs, install again with 'test without DLSS 5' \
unticked to switch the pass back on.";

pub fn nr_off_problem(opt: &Options) -> String {
    if !opt.nr_off || NR_OFF_ROUTES.contains(&opt.path.as_str()) {
        return String::new();
    }
    format!(
        "'test without DLSS 5' is not available on the {} route: its add-on has no off switch this tool can set. \
Untick it, or pick another route.",
        opt.path
    )
}

/// Where "HUD untouched" is read.
pub fn hud_applies(g: &Game, opt: &Options) -> bool {
    if opt.path == OPTI {
        return dlss5_optiscaler::is_presr(&opt.opti_build);
    }
    if opt.path == AMD {
        let api = if g.api.truthy() { Some(jstr(&g.api)) } else { None };
        let bits = if is_n(&g.bitness, 64) { Some(64) } else if is_n(&g.bitness, 32) { Some(32) } else { None };
        return dlss5_amdnr::sub_route(api.as_deref(), bits, opt.native_dlss, &opt.upscaler)
            == Some(dlss5_amdnr::SUB_OPTI);
    }
    false
}

/// renodx-dlss SF's look dials: the renodx route only.
pub fn look_applies(opt: &Options) -> bool {
    opt.path == ROUTE_RENODX
}

pub const AMD_SECTION: &str = "RenoDX";
pub const AMD_HOOK_KEY: &str = "NRHookPoint";
pub const AMD_SWITCH_KEY: &str = "NeuralUplift";

/// dlssnr-amd.ini with the two keys set as asked; the keys not found.
pub fn amd_switches(text: &str, hud: bool, nr_off: bool) -> (String, Vec<String>) {
    let mut want: Vec<(&str, &str)> = Vec::new();
    if hud {
        want.push((AMD_HOOK_KEY, "1"));
    }
    if nr_off {
        want.push((AMD_SWITCH_KEY, "0"));
    }
    if want.is_empty() {
        return (text.to_string(), Vec::new());
    }
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split(nl).map(String::from).collect();
    let mut section = String::new();
    let mut done: Vec<&str> = Vec::new();
    let head = regex::Regex::new(r"^\s*\[([^\]]+)\]").expect("regex");
    for line in lines.iter_mut() {
        if let Some(m) = head.captures(line) {
            section = m[1].to_string();
            continue;
        }
        if section.to_lowercase() != AMD_SECTION.to_lowercase() || !line.contains('=') {
            continue;
        }
        let k = py::strip(line.split('=').next().unwrap_or("")).to_string();
        if let Some((wk, wv)) = want.iter().find(|(wk, _)| *wk == k) {
            if !done.contains(wk) {
                *line = format!("{k} = {wv}");
                done.push(wk);
            }
        }
    }
    let lost = want.iter().filter(|(k, _)| !done.contains(k)).map(|(k, _)| k.to_string()).collect();
    (lines.join(nl), lost)
}

// ------------------------------------------------------- crash protection

static LAUNCH_FILE: Mutex<Option<PathBuf>> = Mutex::new(None);
static SIGHTINGS: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The probe's stand-ins for LAUNCH_CRASHES and watch.RECORD.
pub fn set_wave_b_files(crashes: Option<PathBuf>, sightings: Option<PathBuf>) {
    *LAUNCH_FILE.lock().unwrap_or_else(|e| e.into_inner()) = crashes;
    *SIGHTINGS.lock().unwrap_or_else(|e| e.into_inner()) = sightings;
}

pub const LAUNCH_KEEP: usize = 40;

pub fn launch_crashes_file() -> PathBuf {
    if let Some(p) = LAUNCH_FILE.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return p;
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(pp::home);
    base.join("dlss5-autopilot").join("launch-crashes.json")
}

fn sightings_file() -> PathBuf {
    SIGHTINGS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(dlss5_watch::record_path)
}

fn launch_records() -> Dict {
    let Ok(text) = pyos::read_text_py(&launch_crashes_file()) else { return Dict::new() };
    match pyjson::loads_py(&text) {
        Ok(J::Dict(d)) => d,
        _ => Dict::new(),
    }
}

fn folder_key(root: &str) -> String {
    pp::normcase(&pp::pathlib_str(root))
}

fn at_or_zero(v: &J) -> J {
    match v {
        J::Dict(d) => d.get_str("at").cloned().unwrap_or(J::Int(PyInt::from_i64(0))),
        _ => J::Int(PyInt::from_i64(0)),
    }
}

/// Write down that the game in `root` crashed on launch at `when`.
pub fn remember_launch_crash(root: &str, when: f64, module: &str, code: &str) -> PyResult<()> {
    let mut rec = launch_records();
    let mut d = Dict::new();
    d.set(J::s("at"), J::Float(when));
    d.set(J::s("module"), J::s(&module.chars().take(120).collect::<String>()));
    d.set(J::s("code"), J::s(&code.chars().take(20).collect::<String>()));
    rec.set(J::s(&folder_key(root)), J::Dict(d));
    if rec.0.len() > LAUNCH_KEEP {
        let mut keys: Vec<(J, J)> = rec.0.iter().map(|(k, v)| (k.clone(), at_or_zero(v))).collect();
        let mut bad: Option<PyErr> = None;
        // a stable sort on "at", Python's sorted()
        let mut i = 1;
        while i < keys.len() {
            let mut j = i;
            while j > 0 {
                match pyjson::py_lt(&keys[j].1, &keys[j - 1].1) {
                    Ok(true) => {
                        keys.swap(j, j - 1);
                        j -= 1;
                    }
                    Ok(false) => break,
                    Err(e) => {
                        bad.get_or_insert(e);
                        break;
                    }
                }
            }
            i += 1;
        }
        if let Some(e) = bad {
            return Err(e);
        }
        let drop_n = keys.len() - LAUNCH_KEEP;
        for (k, _) in keys.into_iter().take(drop_n) {
            rec.pop(&k);
        }
    }
    let f = launch_crashes_file();
    // Path(...).parent: a file name given with "/" in it (the diff's
    // {side}/lad/...) has its folder made too, as pathlib does
    let fs = pp::pathlib_str(&f.to_string_lossy());
    let r = (|| -> PyResult<()> {
        pyfs::mkdirs(&pp::parent(&fs))?;
        let text = pyjson::dumps(&J::Dict(rec), Some(1), true).map_err(|c| PyErr::new(c, ""))?;
        crate::route::write_atomic(&fs, &text)
    })();
    match r {
        Err(e) if e.isa("OSError") => Ok(()),
        other => other,
    }
}

/// The crash on launch recorded under this folder's current install, or {}.
pub fn launch_crash(root: &str) -> J {
    let empty = J::Dict(Dict::new());
    let rec = launch_records();
    let Some(got @ J::Dict(d)) = rec.get_str(&folder_key(root)) else { return empty };
    let at = match d.get_str("at") {
        Some(v @ (J::Int(_) | J::Float(_))) => v.clone(),
        _ => return empty,
    };
    let Ok(since) = pyos::mtime(Path::new(&pp::pjoin(root, MANIFEST))) else { return empty };
    match at.num_cmp(&J::Float(since)) {
        Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal) => got.clone(),
        _ => empty,
    }
}

pub const CRASH_OFFER: &str = "The game crashed on launch with DLSS 5 on. Install again with the neural pass \
switched off, to see whether it is DLSS 5 or the game?";
pub const CRASH_OFF_TOO: &str = "It crashed on launch with DLSS 5 switched off too, so the crash is not the neural \
pass: it is the game, ReShade or the loader. Try another proxy name or route, or uninstall.";

fn man_str(man: &J, k: &str) -> String {
    match man {
        J::Dict(d) => d.get_str(k).map(path_str).unwrap_or_default(),
        _ => String::new(),
    }
}

fn man_truthy(man: &J, k: &str) -> bool {
    match man {
        J::Dict(d) => d.get_str(k).is_some_and(|v| v.truthy()),
        _ => false,
    }
}

/// (offer, text): what crash protection would do on the next install.
pub fn crash_offer(g: &Game) -> PyResult<(bool, String)> {
    let root = g.install_dir();
    let rec = launch_crash(&root);
    let man = previous_manifest(&root)?.unwrap_or(J::Dict(Dict::new()));
    let route = man_str(&man, "path");
    if !rec.truthy() || !NR_OFF_ROUTES.contains(&route.as_str()) {
        return Ok((false, String::new()));
    }
    if man_truthy(&man, "nr_off") {
        return Ok((false, CRASH_OFF_TOO.into()));
    }
    Ok((true, CRASH_OFFER.into()))
}

/// The proxy names this route went in under on this folder, oldest first.
pub fn tried_proxies(man: &J) -> PyResult<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    if let J::Dict(d) = man {
        if let Some(v) = d.get_str("proxies_tried").filter(|v| v.truthy()) {
            for p in pyjson::iter_j(v)? {
                if let J::Str(s) = p {
                    out.push(s);
                }
            }
        }
    }
    let cur = man_str(man, "proxy");
    if !cur.is_empty() && !out.iter().any(|p| p.to_lowercase() == cur.to_lowercase()) {
        out.push(cur);
    }
    Ok(out)
}

/// The names a route can load under, in the order to try them.
pub fn proxy_choices(route: &str, api: &str) -> Vec<&'static str> {
    if route == OPTI {
        return dlss5_optiscaler::PROXY_NAMES.to_vec();
    }
    if [NATIVE, BRIDGE, FEEDER, ROUTE_RENODX, UPSTREAM, STANDALONE, UPLIFT].contains(&route) {
        return match api {
            "DX11" => vec!["dxgi.dll", "d3d11.dll"],
            "DX12" => vec!["dxgi.dll", "d3d12.dll"],
            "DX10" => vec!["dxgi.dll", "d3d10.dll"],
            _ => vec![],
        };
    }
    vec![]
}

/// (name, why) of the next proxy name to try when the watcher saw the game
/// run and the proxy never load, or ("", "").
pub fn alternate_proxy(g: &Game) -> PyResult<(String, String)> {
    let none = || Ok((String::new(), String::new()));
    let root = g.install_dir();
    let man = previous_manifest(&root)?.unwrap_or(J::Dict(Dict::new()));
    let (route, proxy) = (man_str(&man, "path"), man_str(&man, "proxy"));
    if proxy.is_empty() || proxy == VULKAN_LAYER {
        return none();
    }
    let Ok(since) = pyos::mtime(Path::new(&pp::pjoin(&root, MANIFEST))) else { return none() };
    let seen = dlss5_watch::last_sighting(&root, since, &sightings_file())?;
    let mut missing: Vec<String> = Vec::new();
    if let J::Dict(d) = &seen {
        if let Some(v) = d.get_str("missing").filter(|v| v.truthy()) {
            for n in pyjson::iter_j(v)? {
                if let J::Str(s) = n {
                    missing.push(s.to_lowercase());
                }
            }
        }
    }
    if !seen.truthy() || !missing.contains(&proxy.to_lowercase()) {
        return none();
    }
    let tried: Vec<String> = tried_proxies(&man)?.iter().map(|p| p.to_lowercase()).collect();
    let mut ours: Vec<String> = Vec::new();
    if let J::Dict(d) = &man {
        if let Some(v) = d.get_str("files").filter(|v| v.truthy()) {
            for f in pyjson::iter_j(v)? {
                if let J::Str(s) = f {
                    ours.push(s.replace('\\', "/").to_lowercase());
                }
            }
        }
    }
    for name in proxy_choices(&route, &man_str(&man, "api")) {
        if tried.contains(&name.to_lowercase()) {
            continue;
        }
        let p = pp::pjoin(&root, name);
        if pyfs::exists(&p).unwrap_or(false)
            && !ours.contains(&name.to_lowercase())
            && !(route == OPTI && dlss5_optiscaler::is_optiscaler(&p))
        {
            continue;
        }
        return Ok((
            name.to_string(),
            format!(
                "The game ran and never loaded {proxy}. The {route} route can also go in as {name} - install again \
under that name."
            ),
        ));
    }
    none()
}

// ------------------------------------------------------- install's side

/// What install() decided about the new modes before the first write.
#[derive(Clone, Debug, Default)]
pub struct OwnPrep {
    pub urls: Vec<String>,
    pub nr: Option<Value>,
    pub opti: Option<(Value, Value)>,
    pub nr_was_off: bool,
    /// the frame cap the previous install of ours set (0: none)
    pub fps_cap_was: i64,
}

pub const CRASH_NOTE: &str = "Crash protection: the last launch crashed with DLSS 5 on, so this install has the \
neural pass switched off. If the game now starts, DLSS 5 was the crash; install again with 'test without DLSS 5' \
unticked to switch it back on.";

/// install() 3948-3994: crash protection, the refusals and the own files.
pub fn wave_b_pre(
    g: &Game,
    opt: &mut Options,
    root: &str,
    rep: &mut Report,
    log: &mut dyn FnMut(&str),
) -> PyResult<(OwnPrep, bool)> {
    let man0 = previous_manifest(root)?.unwrap_or(J::Dict(Dict::new()));
    let nr_was_off = man_truthy(&man0, "nr_off");
    let mut replaced = false;
    if opt.crash_guard
        && !opt.nr_off
        && NR_OFF_ROUTES.contains(&opt.path.as_str())
        && !nr_was_off
        && launch_crash(root).truthy()
    {
        opt.nr_off = true;
        replaced = true;
        log("      the last launch crashed with DLSS 5 on - this install switches the neural pass off (crash protection)");
        rep.notes.push(CRASH_NOTE.into());
    }
    let why_off = nr_off_problem(opt);
    if !why_off.is_empty() {
        return Err(install_error(why_off));
    }
    let why_own = own_files_problem(g, opt);
    if !why_own.is_empty() {
        return Err(install_error(why_own));
    }
    let fps_cap_was = match &man0 {
        J::Dict(d) => crate::fps_cap_value(d.get(&J::s("fps_cap"))),
        _ => 0,
    };
    let mut prep = OwnPrep { nr_was_off, fps_cap_was, ..Default::default() };
    if let Some(src) = own(opt, "dlssnr") {
        let e = own_dlssnr_entry(&src)?;
        prep.urls.push(e["url"].as_str().unwrap_or("").to_string());
        prep.nr = Some(e);
    }
    if let Some(src) = own(opt, "optiscaler") {
        let n = net();
        let sys = dlss5_optiscaler::RealSys;
        let octx = dlss5_optiscaler::Ctx { net: &n, sys: &sys };
        let got = own_package(&src).and_then(|pkg| dlss5_optiscaler::unpacked(&octx, &pkg).map(|t| (pkg, t)));
        let (pkg, top) = match got {
            Ok(v) => v,
            Err(e) => {
                return Err(install_error(format!("Your own OptiScaler package could not be unpacked: {}", e.msg))
                    .from(e))
            }
        };
        if !pyfs::is_file(&pp::pjoin(&top, dlss5_optiscaler::MAIN_DLL)).unwrap_or(false) {
            return Err(install_error(format!(
                "Your own OptiScaler package carries no {} at its top: {}",
                dlss5_optiscaler::MAIN_DLL,
                pp::name(&src)
            )));
        }
        let pname = pp::name(&pkg);
        let tag = pname.split('-').nth(1).unwrap_or("").to_string();
        prep.opti = Some((Value::String(format!("{OWN_PREFIX}{tag}")), Value::String(pkg.clone())));
        prep.urls.push(pkg);
    }
    Ok((prep, replaced))
}

/// dl() with the person's own files handed back without a request.
pub fn dl_own(urls: &[String], prog: &mut dyn FnMut(i64, &str), url: &str, fname: &str) -> PyResult<String> {
    if urls.iter().any(|u| u == url) {
        return Ok(url.to_string());
    }
    crate::route::dl_with(prog, url, fname)
}
