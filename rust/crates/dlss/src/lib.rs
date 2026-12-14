//! Does this game ship its own DLSS, and which install path suits it? The
//! port of core/dlss.py (the route catalogue and the recommendation), with
//! core/community.py beside it in `community` - the two import each other.
//!
//! Paths are held as str(Path) strings and joined the way pathlib joins
//! them; every file test goes through py::fs, so a stat that pathlib
//! refuses to swallow raises here too.

#![allow(clippy::result_large_err)] // PyErr is a whole Python exception

pub mod community;
pub use dlss5_core::py::ops as pyops;

use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dlss5_core::log;
use dlss5_core::py::err::PyResult;
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::py::path as pp;
use dlss5_core::py::{fs as pyfs, scandir::scandir};
use dlss5_installbase as installer;
use dlss5_net::sources;
use serde_json::{json, Value};

pub const NATIVE: &str = "native";
pub const BRIDGE: &str = "bridge";
pub use dlss5_installbase::FEEDER;
pub const OPTI: &str = "optiscaler";
pub const RENODX: &str = "renodx";
pub const UPSTREAM: &str = "upstream";
pub const STANDALONE: &str = "standalone";
pub const REMIX: &str = "remix";
pub const UPLIFT: &str = "uplift";
pub const AMD: &str = "amd";
pub const FOVEATED: &str = "foveated";
pub const ALL_ROUTES: [&str; 11] = [RENODX, NATIVE, UPSTREAM, OPTI, BRIDGE, FEEDER, STANDALONE, REMIX, UPLIFT, AMD, FOVEATED];
/// Offered, never chosen for the person: not by auto, not by the shared
/// results' steer, not as the autopilot's next try.
pub const NEVER_AUTO: [&str; 2] = [UPLIFT, FOVEATED];

/// Streamline is NVIDIA's own plugin layer; if a game ships it, it ships DLSS.
pub const STREAMLINE: [&str; 5] = ["sl.interposer.dll", "sl.dlss.dll", "sl.common.dll", "sl.dlss_g.dll", "sl.reflex.dll"];
/// A game's own runtime, or one renamed by a user to disable it.
pub const OWN_RUNTIME: [&str; 3] = ["nvngx_dlss.dlsss", "nvngx_dlss.dll.bak", "_nvngx.dll"];

/// Games do not keep DLSS next to the executable (Unreal: Engine/Plugins/...,
/// CryEngine: Bin/Win64Shared). A bounded walk finds them; the folders
/// below never hold DLLs and can be huge, so they are skipped outright.
pub const DLSS_FILES: [&str; 5] = ["nvngx_dlss.dll", "sl.interposer.dll", "sl.dlss.dll", "nvngx_dlssg.dll", "nvngx_dlssd.dll"];
pub const SKIP_DIRS: [&str; 25] = [
    "content", "paks", "saved", "logs", "movies", "sounds", "music", "videos", "localization", "shadercache",
    "derivedcache", "cache", "textures", "maps", "levels", "audio", "data", "assets", "mods", "screenshots",
    "steamapps", "redist", "_commonredist", "host64", "reshade-shaders",
];
/// ...but a skipped folder is still entered when one of its own children is
/// named like a place runtimes live: NBA 2K27 keeps Streamline in
/// `data\streamline` (#119).
pub const RUNTIME_HOMES: [&str; 10] = ["streamline", "dlss", "nvidia", "ngx", "nvngx", "binaries", "plugins", "win64", "x64", "bin"];
pub const WALK_DEPTH: usize = 9;
pub const WALK_DIRS: usize = 6000;
pub const WALK_SECONDS: f64 = 6.0;

/// FSR 2/3 and XeSS runtimes: OptiScaler hooks those calls as its input and
/// runs DLSS in their place, so such a game can take the OPTI route.
pub const FSR_FILES: [&str; 8] = [
    "ffx_fsr2_api_x64.dll", "ffx_fsr2_api_dx12_x64.dll", "ffx_fsr2_api_vk_x64.dll", "ffx_fsr3upscaler_x64.dll",
    "ffx_fsr3_x64.dll", "amd_fidelityfx_dx12.dll", "amd_fidelityfx_vk.dll", "ffx_backend_dx12_x64.dll",
];
pub const XESS_FILES: [&str; 3] = ["libxess.dll", "libxess_dx11.dll", "libxess_fg.dll"];
pub const UPSCALER_FILES: [&str; 11] = [
    "ffx_fsr2_api_x64.dll", "ffx_fsr2_api_dx12_x64.dll", "ffx_fsr2_api_vk_x64.dll", "ffx_fsr3upscaler_x64.dll",
    "ffx_fsr3_x64.dll", "amd_fidelityfx_dx12.dll", "amd_fidelityfx_vk.dll", "ffx_backend_dx12_x64.dll",
    "libxess.dll", "libxess_dx11.dll", "libxess_fg.dll",
];
pub const UPSCALER_NAMES: [(&str, &str); 2] = [("fsr", "AMD FSR 2/3"), ("xess", "Intel XeSS")];
/// OptiScaler's own package carries libxess.dll and amd_fidelityfx_*.dll
/// under OptiScaler/ - its bundled upscalers, not the game's. Never evidence.
pub const UPSCALER_SKIP: [&str; 2] = ["optiscaler", "licenses"];

pub fn upscaler_name(k: &str) -> Option<&'static str> {
    UPSCALER_NAMES.iter().find(|(a, _)| *a == k).map(|(_, b)| *b)
}

// ------------------------------------------------------------ the walk cache

type WalkKey = (String, String, Vec<String>);

/// folder -> what the bounded walk found, for this run of the program.
/// Cleared by forget_walk() after an install writes into the folder.
static WALK_CACHE: Mutex<Vec<(WalkKey, Vec<String>)>> = Mutex::new(Vec::new());

/// Drop the remembered walk - for one folder, or all of them.
pub fn forget_walk(folder: Option<&str>) {
    let mut c = WALK_CACHE.lock().unwrap();
    match folder {
        None => c.clear(),
        Some(f) => {
            let key = walk_key(f);
            c.retain(|(k, _)| k.0 != key);
        }
    }
}

/// The cache's keys, in insertion order (for the diff).
pub fn walk_cache_keys() -> Vec<WalkKey> {
    WALK_CACHE.lock().unwrap().iter().map(|(k, _)| k.clone()).collect()
}

/// One spelling of a folder, so forget_walk() clears what walked() set: a
/// trailing separator, an 8.3 name or a junction would otherwise make two
/// entries for one folder and leave a stale answer behind.
pub fn walk_key(p: &str) -> String {
    match pp::resolve(p) {
        Ok(r) => r.to_lowercase(),
        Err(_) => pp::pathlib_str(p).to_lowercase(),
    }
}

/// find_dlss_files, remembered for as long as the program runs. `names` is
/// part of the key: the walk stops after six matches, so a six-name search
/// and a one-name search are not the same question.
pub fn walked(folder: &str, skip_dir: Option<&str>, names: &[&str]) -> Vec<String> {
    let key: WalkKey = (
        walk_key(folder),
        skip_dir.map(walk_key).unwrap_or_default(),
        names.iter().map(|s| s.to_string()).collect(),
    );
    let hit = WALK_CACHE.lock().unwrap().iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone());
    if let Some(h) = hit {
        return h;
    }
    let hit = find_dlss_files(folder, skip_dir, names, &[]);
    // The walk bails out and returns nothing when the folder cannot be
    // resolved - an offline network drive, a sharing violation. Nothing is
    // not an answer worth keeping for the session.
    if pp::resolve(folder).is_ok() {
        WALK_CACHE.lock().unwrap().push((key, hit.clone()));
    }
    hit
}

/// Does this folder have a child named like a place runtimes live? (#119)
pub fn holds_runtime(d: &str) -> bool {
    match scandir(Path::new(d)) {
        Ok(es) => es.iter().any(|e| e.is_dir() && RUNTIME_HOMES.contains(&e.name_str().to_lowercase().as_str())),
        Err(_) => false,
    }
}

/// Relative paths of the game's own DLSS files anywhere under `folder`.
/// `skip_dir` is the folder this tool installs into: a runtime we put there
/// must not count as the game's own. `names` lets the same bounded walk
/// look for other runtimes (FSR, XeSS).
pub fn find_dlss_files(folder: &str, skip_dir: Option<&str>, names: &[&str], extra_skip: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // Resolve the roots once: resolving every directory made large engine
    // trees take minutes on Windows.
    let Ok(folder) = pp::resolve(folder) else { return out };
    let skip = match skip_dir {
        Some(s) => match pp::resolve(s) {
            Ok(r) => Some(r),
            Err(_) => return out,
        },
        None => None,
    };
    let deadline = Instant::now() + Duration::from_secs_f64(WALK_SECONDS);
    // Skipped folders entered only for a runtime-named child: inside one,
    // only those children are followed.
    let mut narrow: HashSet<String> = HashSet::new();
    // os.walk(folder): (top, depth, path relative to folder)
    let mut stack: Vec<(String, usize, String)> = vec![(folder.clone(), 0, String::new())];
    let mut seen = 0usize;
    while let Some((root, depth, rel)) = stack.pop() {
        let Ok(entries) = scandir(Path::new(&root)) else { continue };
        let mut dirs: Vec<(String, bool)> = Vec::new();
        let mut files: Vec<String> = Vec::new();
        for e in &entries {
            if e.is_dir() {
                dirs.push((e.name_str(), e.is_symlink()));
            } else {
                files.push(e.name_str());
            }
        }
        seen += 1;
        // A depth limit and a match limit do not bound trees with thousands
        // of directories and no runtime DLLs. Check even in the skipped root.
        if seen > WALK_DIRS || Instant::now() >= deadline {
            log::write(
                &format!(
                    "stopped looking for runtime DLLs under {folder} after {} folders - search budget reached",
                    seen - 1
                ),
                "warn",
            );
            break;
        }
        if depth >= WALK_DEPTH {
            dirs.clear();
        } else if narrow.contains(&root) {
            dirs.retain(|(d, _)| RUNTIME_HOMES.contains(&d.to_lowercase().as_str()));
        } else {
            let mut keep = Vec::new();
            for (d, link) in dirs {
                let low = d.to_lowercase();
                if extra_skip.contains(&low.as_str()) || d.starts_with('.') {
                    continue;
                }
                if SKIP_DIRS.contains(&low.as_str()) {
                    if !holds_runtime(&pp::join(&root, &d)) {
                        continue;
                    }
                    narrow.insert(pp::join(&root, &d));
                }
                keep.push((d, link));
            }
            dirs = keep;
        }
        let skipped = skip.as_deref().map(|s| pp::eq(&pp::pathlib_str(&root), s)).unwrap_or(false);
        if !skipped {
            for f in &files {
                if names.contains(&f.to_lowercase().as_str()) {
                    out.push(if rel.is_empty() { pp::pathlib_str(f) } else { pp::pjoin(&rel, f) });
                }
            }
            if out.len() >= 6 {
                break;
            }
        }
        for (d, link) in dirs.iter().rev() {
            if !link {
                let r = if rel.is_empty() { d.clone() } else { format!("{rel}\\{d}") };
                stack.push((pp::join(&root, d), depth + 1, r));
            }
        }
    }
    out
}

/// Relative paths of the game's own FSR 2/3 and XeSS runtimes.
pub fn find_upscaler_files(folder: &str, skip_dir: Option<&str>) -> Vec<String> {
    find_dlss_files(folder, skip_dir, &UPSCALER_FILES, &UPSCALER_SKIP)
}

/// "fsr", "xess" or "" for a list of runtime files seen. A game shipping
/// both gets "fsr": OptiScaler's FSR 2/3 input hooks are its oldest.
pub fn upscaler_kind(evidence: &[String]) -> &'static str {
    let names: Vec<String> = evidence.iter().map(|e| pp::name(&pp::pathlib_str(e)).to_lowercase()).collect();
    if names.iter().any(|n| FSR_FILES.contains(&n.as_str())) {
        return "fsr";
    }
    if names.iter().any(|n| XESS_FILES.contains(&n.as_str())) {
        return "xess";
    }
    ""
}

// ------------------------------------------------------------------ Support

#[derive(Clone, Debug)]
pub struct Support {
    pub native_dlss: bool,
    pub evidence: Vec<String>,
    pub recommended: String,
    /// Set by driver_steer: the route it moved off (the library shows why).
    pub steered_from: String,
    /// Set by shared_steer: the route the tool's own rules picked.
    pub shared_from: String,
    pub reason: String,
    pub options: Vec<String>,
    /// False: no component reaches this API
    pub supported: bool,
    pub why_not: String,
    /// "fsr" / "xess" / "": the upscaler the game ships when it has no DLSS.
    pub upscaler: String,
    pub upscaler_evidence: Vec<String>,
    /// Where DLSS comes from on the OPTI route, for the reason texts.
    pub dlss_source: String,
}

impl Default for Support {
    fn default() -> Self {
        Support {
            native_dlss: false,
            evidence: Vec::new(),
            recommended: FEEDER.into(),
            steered_from: String::new(),
            shared_from: String::new(),
            reason: String::new(),
            options: Vec::new(),
            supported: true,
            why_not: String::new(),
            upscaler: String::new(),
            upscaler_evidence: Vec::new(),
            dlss_source: String::new(),
        }
    }
}

impl Support {
    /// dataclasses.asdict, in field order.
    pub fn to_json(&self) -> Value {
        json!({
            "native_dlss": self.native_dlss,
            "evidence": self.evidence,
            "recommended": self.recommended,
            "steered_from": self.steered_from,
            "shared_from": self.shared_from,
            "reason": self.reason,
            "options": self.options,
            "supported": self.supported,
            "why_not": self.why_not,
            "upscaler": self.upscaler,
            "upscaler_evidence": self.upscaler_evidence,
            "dlss_source": self.dlss_source,
        })
    }

    fn set_options(&mut self, o: &[&str]) {
        self.options = o.iter().map(|s| s.to_string()).collect();
    }

    fn offers(&self, r: &str) -> bool {
        self.options.iter().any(|o| o == r)
    }
}

/// Files that only a DLSS 5 install puts in a game folder. No game ever
/// shipped any of these.
pub const DLSS5_MARKERS: [&str; 9] = [
    "dlss5-feed.addon64", "dlss5-feed.addon32", "dlss5-feed-helper.addon64", "dlss5-feed.cfg", "dlss5-bridge.addon64",
    "dlss5-bridge.cfg", "standalone-dlssnr.addon64", "renodx-dlss5.addon64", "nvngx_dlssnr.dll",
];

fn is_file(dir: &str, name: &str) -> PyResult<bool> {
    pyfs::is_file(&pp::pjoin(dir, name))
}

/// Does this folder plainly carry a DLSS 5 install, record or no record?
pub fn dlss5_install_here(folder: &str) -> PyResult<bool> {
    if is_file(folder, installer::MANIFEST)? {
        return Ok(true);
    }
    for name in DLSS5_MARKERS {
        if is_file(folder, name)? {
            return Ok(true);
        }
    }
    pyfs::is_dir(&pp::pjoin(folder, installer::HOST_DIR))
}

/// `name in data.get("files", [])` for the record, False for anything the
/// Python's `except Exception` would swallow.
fn listed_in_record(man: &str, name: &str) -> bool {
    let Ok(text) = dlss5_core::py::os::read_text_py(Path::new(man)) else { return false };
    let Ok(data) = pyjson::loads(&text) else { return false };
    let J::Dict(d) = &data else { return false };
    let files = d.get_str("files").cloned().unwrap_or(J::List(Vec::new()));
    pyops::contains(&files, name).unwrap_or(false)
}

/// Is this file one we installed, rather than the game's own? The game's
/// copy kept as a backup, our install record, and - with neither - the
/// unmistakable files of a DLSS 5 install in the same folder: a removed or
/// half-finished install left our own nvngx_dlss.dll behind and it sent
/// MGS V down a route meant for games that have DLSS. "Own files are never
/// game evidence."
pub fn ours(folder: &str, name: &str) -> PyResult<bool> {
    if is_file(folder, &format!("{name}{}", installer::BACKUP_SUFFIX))? {
        return Ok(true); // we replaced the game's copy
    }
    let man = pp::pjoin(folder, installer::MANIFEST);
    if pyfs::is_file(&man)? {
        return Ok(listed_in_record(&man, name));
    }
    Ok(name.to_lowercase().starts_with("nvngx_") && dlss5_install_here(folder)?)
}

/// What a caller passed as `exe`: a Path, a plain string, or nothing.
#[derive(Clone, Copy, Debug)]
pub enum Exe<'a> {
    None,
    Path(&'a str),
    Str(&'a str),
}

impl Exe<'_> {
    /// getattr(exe, "name", exe or "") or ""
    pub fn name(&self) -> String {
        match self {
            Exe::None => String::new(),
            Exe::Path(p) => pp::name(&pp::pathlib_str(p)),
            Exe::Str(s) => s.to_string(),
        }
    }
}

/// Work out what the game supports and which path to recommend. On any RTX
/// card a D3D12 game with DLSS is steered to OptiScaler (its dial is the
/// biggest fps lever); an FSR/XeSS game only on RTX 50, the cards the
/// author tested. `shared` (the compatibility list) and `exe` let the
/// shared results for games like this one move it (shared_steer).
#[allow(clippy::too_many_arguments)]
pub fn detect(
    install_dir: &str,
    folder: &str,
    api: Option<&str>,
    bitness: Option<i64>,
    sm: Option<i64>,
    driver: Option<&str>,
    shared: Option<&J>,
    exe: Exe,
) -> PyResult<Support> {
    let mut s = detect_inner(install_dir, folder, api, bitness)?;
    if s.offers(OPTI) && s.recommended == NATIVE && sm.is_none_or(|v| v >= 75) {
        s.recommended = OPTI.into();
        let sm_or = match sm {
            Some(v) if v != 0 => v,
            _ => 120,
        };
        s.reason = String::from(
            "This game ships its own DLSS and renders with D3D12: OptiScaler runs the model with a model-resolution dial - 75% costs about half of full size, and the frame itself stays full detail. The native route is the simpler, most proven alternative.",
        ) + if sm_or >= 120 {
            ""
        } else {
            " The author tested RTX 50 only; on your card it runs on the community runtime this tool installs."
        };
    } else if s.offers(OPTI)
        && !s.upscaler.is_empty()
        && !s.native_dlss
        && api == Some("DX12")
        && sm.is_some_and(|v| v >= 120)
    {
        // An FSR/XeSS game is a step further from what the author tested
        // (OptiScaler must hook the game's upscaler first), so only the
        // cards they used are steered off the feeder.
        s.recommended = OPTI.into();
        let ev: Vec<&str> = s.upscaler_evidence.iter().take(3).map(|x| x.as_str()).collect();
        s.reason = format!(
            "This game has no DLSS but ships {} ({}). OptiScaler takes those calls as its input - once FSR/XeSS is switched on in the game's own settings; with no such setting it has nothing to hook - runs DLSS in their place and then neural rendering, with the model-resolution dial. Works in many games, not all - the feeder is the proven fallback.",
            upscaler_name(&s.upscaler).unwrap_or(""),
            ev.join(", ")
        );
    }
    // The shared list is fetched from the web and cached: a malformed copy
    // must not cost the whole game page its routes (gate 2.0.6).
    let _ = shared_steer(&mut s, api, sm, shared, exe);
    driver_steer(&mut s, driver, Some(folder), Some(install_dir))?;
    Ok(s)
}

/// Move the recommendation when games like this one say so, clearly. The
/// per-game rule comes first: a game with MIN_REPORTS results of its own is
/// steered by those, not by its class. The bar is class_pick's, and the
/// route has to fit this card.
pub fn shared_steer(s: &mut Support, api: Option<&str>, sm: Option<i64>, shared: Option<&J>, exe: Exe) -> PyResult<()> {
    let Some(shared) = shared.filter(|j| j.truthy()) else { return Ok(()) };
    if s.options.is_empty() || !s.offers(&s.recommended) {
        return Ok(());
    }
    if s.recommended == REMIX {
        return Ok(()); // a Remix game is never recommended anything else
    }
    if community::reports_for(shared, exe)?.cmp_i64(community::MIN_REPORTS) != std::cmp::Ordering::Less {
        return Ok(());
    }
    let klass = community::game_class(api, s.native_dlss, &s.upscaler);
    let offer: Vec<String> = s.options.iter().filter(|o| !NEVER_AUTO.contains(&o.as_str())).cloned().collect();
    let (pick, why) = community::class_pick(shared, &klass, Some(&offer), &s.recommended)?;
    if pick.is_empty() || !fit(&pick, api, s.native_dlss, sm, &s.upscaler).0 {
        return Ok(());
    }
    let was = std::mem::replace(&mut s.recommended, pick);
    s.reason = format!("{why} Without those results the tool would pick {was}; it stays in the list.");
    s.shared_from = was;
    Ok(())
}

/// On 616.64 and newer, off the routes that load renodx-dlss5: that path
/// faults inside D3D12Core.dll on every evaluate in a good number of games,
/// and the 4.55 pin passes on most and not all (#37, #92, #107, #173). The
/// standalone add-on does not load renodx-dlss5 at all. Only where that
/// route is on offer, never for a game with its own DLSS.
pub fn driver_steer(s: &mut Support, driver: Option<&str>, folder: Option<&str>, install_dir: Option<&str>) -> PyResult<()> {
    let Some(driver) = driver.filter(|d| !d.is_empty()) else { return Ok(()) };
    if !RENODX_ROUTES.contains(&s.recommended.as_str()) {
        return Ok(());
    }
    if !s.offers(STANDALONE) {
        return Ok(());
    }
    // The routes recommended for a game with its own DLSS run its quality
    // mode; standalone ignores it - a different thing, not a safer one.
    if s.native_dlss {
        return Ok(());
    }
    if dlss5_gpu::driver_at_least(sources::DRIVER_FAULT_MIN, Some(driver)) != Some(true) {
        return Ok(());
    }
    // A game that closes itself the moment ReShade hooks it reaches DLSS 5
    // only through DXVK, which the standalone route does not use: steering
    // MGS V there named the one route that cannot work in that game.
    for (name, _) in dlss5_dxvk::NEEDS_DXVK {
        for w in [folder, install_dir].into_iter().flatten() {
            if is_file(w, name)? {
                return Ok(());
            }
        }
    }
    let was = label(&s.recommended).unwrap_or(&s.recommended).split(" - ").next().unwrap_or("").to_string();
    s.steered_from = std::mem::replace(&mut s.recommended, STANDALONE.into());
    let (min, pin) = (sources::DRIVER_FAULT_MIN, sources::DRIVER_FAULT_RENODX_PIN);
    s.reason = format!(
        "Driver {driver} is one of the {min}+ builds that fault inside NVIDIA's own NGX runtime on every evaluate, and every route that loads the renodx-dlss5 add-on - {was} included - goes through the path that faults. The tool pins that add-on to {pin} on this driver, which gets most games through and not all. standalone-dlssnr does not load it at all, so it never takes that path: it brings its own feed and presents through a window of its own. At native resolution that needs nothing from you; to run below native there is an option for reduced-resolution fullscreen and borderless swap chains on its 'Standalone DLSS-NR + SR' tab in the ReShade overlay (reported by the person who got it working, #173). It is the less tested of the two and the reports behind this are a handful, so if it does not suit the game, {was} is one dropdown away - and rolling the driver back to 616.56 is the other answer."
    );
    Ok(())
}

/// (usable on this machine, short note) for a route the game offers. With
/// no DLSS in the game, OptiScaler is usable only when there is an FSR/XeSS
/// call for it to redirect.
pub fn fit(route: &str, api: Option<&str>, native_dlss: bool, sm: Option<i64>, upscaler: &str) -> (bool, String) {
    let t = |s: &str| (true, s.to_string());
    match route {
        OPTI => {
            if !native_dlss && upscaler.is_empty() {
                return (false, "the game must already use DLSS, FSR 2/3 or XeSS".into());
            }
            let mut note = String::from("model resolution dial: the fps lever");
            if !native_dlss {
                // A DLL on disk is not an upscaler the player can switch on:
                // Risk of Rain 2 ships one and exposes no setting (#116).
                let kind = if upscaler == "fsr" { "FSR" } else { "XeSS" };
                note = format!(
                    "the game's {kind} calls are redirected into DLSS, then neural rendering - so {kind} has to be on in the game's own settings, and if it has no such setting this route has nothing to hook and the feeder route is the one to use; {note}"
                );
            }
            if api == Some("DX11") {
                // Added to, not replaced: a D3D11 game offered this route for
                // its FSR or XeSS still needs to hear the upscaler has to be on.
                note = String::from("on D3D11 the upscaler becomes FSR on D3D12")
                    + &(if !native_dlss { format!("; {note}") } else { String::new() });
            }
            if api == Some("Vulkan") {
                // OptiScaler replaces the upscaler through NGX, a Direct3D
                // path; on Vulkan its overlay keeps asking (RDR2, #66 #70).
                note = "on Vulkan the model has had nothing to attach to in the reports received on this route - set the game to DirectX 12 if it offers the choice, or use the feeder route".into();
            }
            if sm.is_some_and(|v| v < 120) {
                note += "; author tested RTX 50 only, works here on the community runtime";
            }
            (true, note)
        }
        REMIX => t("runs inside the Remix runtime, after DLSS - no ReShade, no add-on"),
        NATIVE => t("most proven for D3D12 games with DLSS"),
        UPSTREAM => {
            if !native_dlss {
                return (false, "the game must already use DLSS".into());
            }
            t("runs the network before the game's DLSS, at render resolution - cheaper; tested on two games")
        }
        STANDALONE => t("own feed: DLAA at native resolution, DLSS SR below it, frame generation; experimental - presents through a window of its own"),
        UPLIFT => t("one add-on, every API, 32- and 64-bit; switched on in its own tab in ReShade"),
        FOVEATED => {
            if !native_dlss {
                return (false, "the game must already use DLSS (SR)".into());
            }
            t("full DLSS in the centre of the frame, cheaper at the edges; its own menu on F8")
        }
        AMD => {
            if !matches!(api.unwrap_or("").to_uppercase().as_str(), "DX10" | "DX11" | "DX12" | "VULKAN") {
                return (false, "DLSSNR-AMD runs on DirectX 10/11/12 and Vulkan games".into());
            }
            t("the network on Radeon through Vulkan - RDNA4, or RDNA3 and RDNA3.5 as experimental")
        }
        RENODX => t("unproven - reported not working in many games; try the others first"),
        BRIDGE => {
            if api == Some("Vulkan") {
                return t("mirrors the game's DLSS onto D3D12");
            }
            t("mirrors the game's DLSS onto D3D12 - maintained, every release tested on D3D11 and Vulkan")
        }
        FEEDER => {
            if matches!(api, Some("Vulkan") | Some("OpenGL")) || !native_dlss {
                return t("always DLAA, shader motion vectors");
            }
            t("always DLAA; ignores the game's DLSS")
        }
        _ => t(""),
    }
}

/// The route list, then the Remix override: a Remix game is a Remix game,
/// and every ReShade route would inject a proxy DLL into a process that
/// dies on one. The other routes are still listed.
pub fn detect_inner(install_dir: &str, folder: &str, api: Option<&str>, bitness: Option<i64>) -> PyResult<Support> {
    let mut s = detect_routes(install_dir, folder, api, bitness)?;
    // GITC-Uplift is offered beside the others and never recommended (#946).
    if uplift_fits(api, bitness) && !s.offers(UPLIFT) {
        s.options.push(UPLIFT.into());
    }
    // CheekyFoveatedDLSS foveates the game's own DLSS SR: nothing to hook in
    // a game without it, in VR or not.
    if foveated_fits(api, bitness, s.native_dlss, false) && !s.offers(FOVEATED) {
        s.options.push(FOVEATED.into());
    }
    // A Radeon PC: every other route ends in NVIDIA's runtime, so
    // DLSSNR-AMD is the only route and the recommendation, or none is.
    if dlss5_gpu::amd_card().0.is_some_and(|n| !n.is_empty()) {
        return Ok(for_amd(s, api, bitness));
    }
    let trex = dlss5_remix::find_runtime(Path::new(install_dir)).or_else(|| dlss5_remix::find_runtime(Path::new(folder)));
    let Some(trex) = trex else { return Ok(s) };
    let mut o = vec![REMIX.to_string()];
    o.extend(s.options.iter().filter(|x| *x != REMIX).cloned());
    s.options = o;
    s.recommended = REMIX.into();
    s.supported = true;
    s.why_not = String::new();
    s.reason = format!(
        "This game has an RTX Remix mod installed (found {}). Remix path traces the frame in its own runtime, and DLSS 5 runs INSIDE that runtime, after DLSS - no ReShade, no feeder, no add-on. The other routes are listed for completeness only: they all install a ReShade proxy DLL, and a ReShade proxy in a Remix game's folder crashes it before it draws a frame.",
        pp::name(&pp::pathlib_str(&trex.to_string_lossy()))
    );
    Ok(s)
}

fn for_amd(mut s: Support, api: Option<&str>, bitness: Option<i64>) -> Support {
    let sub = dlss5_amdnr::sub_route(api, bitness, s.native_dlss, &s.upscaler);
    s.recommended = AMD.into();
    s.steered_from = String::new();
    s.shared_from = String::new();
    let Some(sub) = sub else {
        s.options = vec![];
        s.supported = false;
        s.why_not = dlss5_amdnr::why_not(api, bitness);
        s.reason = s.why_not.clone();
        return s;
    };
    s.options = vec![AMD.into()];
    s.supported = true;
    s.why_not = String::new();
    s.reason = format!(
        "This PC's card is a Radeon. DLSSNR-AMD runs DLSS 5's network on it through Vulkan{}. Every other route needs NVIDIA's runtime.",
        if sub == dlss5_amdnr::SUB_OPTI {
            ", as an OptiScaler plugin on the game's own upscaler (turn DLSS, FSR or XeSS on in the game)"
        } else {
            ", through ReShade with shader motion vectors"
        }
    );
    s
}

pub const DLSSD_NAME: &str = "nvngx_dlssd.dll";
pub const DLSSG_NAME: &str = "nvngx_dlssg.dll";

/// Did the GAME ship this runtime, rather than this tool writing it? Not
/// `not ours`: a ray-reconstruction swap leaves the game's own file beside
/// it as a backup, which proves the game shipped it.
pub fn theirs(folder: &str, name: &str) -> PyResult<bool> {
    if is_file(folder, &format!("{name}{}", installer::BACKUP_SUFFIX))? {
        return Ok(true);
    }
    Ok(!ours(folder, name)?)
}

// ------------------------------------------- DLSS 5 the game ships itself
// NVIDIA's own DLSS 5 (3D-Guided Neural Rendering) reaches a game through
// Streamline: its changelog adds the plugin `sl.dlss_nr` (kFeatureDLSS_NR),
// with the runtime nvngx_dlssnr.dll beside it. Hogwarts Legacy keeps that
// runtime in Engine\Plugins\Runtime\Nvidia\StreamlineCore\Binaries\
// ThirdParty\Win64 (GITC-Uplift #14's screenshot) and loads it even with its
// own switch off: GITC-Uplift and DFC stopped there until the file was moved.
// AiO Swapper 3.0.17 reads the same two files (its #7).
// A file name alone is not the renderer: every NR mod, and every route of
// this tool, puts nvngx_dlssnr.dll beside the exe. So the runtime counts
// only in a folder that also holds the game's Streamline, and only when no
// install (ours on our record, anyone's by its marks) explains it. The
// sl.dlss_nr.dll plugin, which no mod ships, counts on its own.
pub const NR_PLUGIN: &str = "sl.dlss_nr.dll";
pub const NR_RUNTIME: &str = "nvngx_dlssnr.dll";
/// Unreal's Streamline plugin folder, looked at directly: the bounded walk
/// stops after six runtime files and may spend them on the DLSS plugin.
pub const UNREAL_SL_HOME: [&str; 8] = ["Engine", "Plugins", "Runtime", "Nvidia", "StreamlineCore", "Binaries", "ThirdParty", "Win64"];
const NR_MOD_EXTRA: [&str; 4] = ["reshade.ini", "optiscaler.ini", "nvngx_dlssnr.ini", "dlss5-feed.log"];
pub const BUILT_IN_NR_NOTE: &str = "This game has DLSS 5 built in - turn it on in the game's graphics settings (Neural Rendering).";
// NVIDIA lists its in-game DLSS 5 for RTX 50 cards (Hogwarts Legacy
// announcement); on an RTX 40 card GITC-Uplift's author saw the game never
// load the runtime at all - there a mod is the way (#14).
pub const BUILT_IN_NR_OLD_CARD: &str = " NVIDIA offers it on RTX 50 cards; on this card a mod is the way.";
pub const BUILT_IN_NR_CONFIRM: &str = "This game has DLSS 5 built in ({files}). Turn it on in the game's graphics settings instead of a mod? A mod on top gives a second pass when the game's own is on, and some mods stop while the game's runtime is loaded even when it is off. Install the mod anyway?";

/// What a mod leaves in a folder it put nvngx_dlssnr.dll into (DLSS5_MARKERS
/// but the runtime itself, plus the extras).
pub fn nr_mod_marks() -> Vec<&'static str> {
    DLSS5_MARKERS.iter().copied().filter(|m| *m != NR_RUNTIME).chain(NR_MOD_EXTRA).collect()
}

fn nr_mod_here(d: &str) -> bool {
    let marks = nr_mod_marks();
    match scandir(Path::new(d)) {
        Ok(es) => es.iter().any(|e| {
            let low = e.name_str().to_lowercase();
            marks.contains(&low.as_str()) || low.ends_with(".addon") || low.ends_with(".addon64") || low.ends_with(".addon32")
        }),
        Err(_) => false,
    }
}

/// Is the nvngx_dlssnr.dll in this Streamline folder the game's own?
fn games_nr_runtime(d: &str) -> PyResult<bool> {
    if is_file(d, &format!("{NR_RUNTIME}{}", installer::BACKUP_SUFFIX))? {
        return Ok(true); // we replaced the game's copy
    }
    // Every route of ours writes the runtime and records it, or backs the
    // game's own up first (above). One that is neither, beside our record,
    // came from somebody else - another mod as likely as the game - so it
    // proves nothing.
    if is_file(d, installer::MANIFEST)? {
        return Ok(false);
    }
    Ok(!nr_mod_here(d))
}

/// The files that say the GAME ships DLSS 5 itself, or []. Paths are
/// relative to `folder` where they are under it. `evidence` is
/// Support.evidence (the walk's DLSS files); None walks - bounded and
/// remembered, the same walk detection makes, so call it off the UI thread.
pub fn built_in_nr(install_dir: &str, folder: &str, evidence: Option<&[String]>) -> PyResult<Vec<String>> {
    let install_dir = pp::pathlib_str(install_dir);
    let folder = pp::pathlib_str(folder);
    let walked_ev;
    let evidence: &[String] = match evidence {
        Some(e) => e,
        None => {
            walked_ev = walked(&folder, Some(&install_dir), &DLSS_FILES);
            &walked_ev
        }
    };
    let mut cands = vec![install_dir.clone(), folder.clone(), pp::pjoin_all(&folder, &UNREAL_SL_HOME)];
    for e in evidence {
        cands.push(pp::pjoin(&folder, &pp::parent(&pp::pathlib_str(e))));
    }
    let mut dirs: Vec<String> = Vec::new();
    for d in cands {
        if !dirs.iter().any(|x| pp::eq(&d, x)) {
            dirs.push(d);
        }
    }
    let mut out = Vec::new();
    for d in &dirs {
        let mut hits: Vec<&str> = Vec::new();
        if is_file(d, NR_PLUGIN)? {
            hits.push(NR_PLUGIN);
        }
        if is_file(d, NR_RUNTIME)? {
            let mut sl = !hits.is_empty();
            if !sl {
                for m in STREAMLINE {
                    if is_file(d, m)? {
                        sl = true;
                        break;
                    }
                }
            }
            if sl && games_nr_runtime(d)? {
                hits.push(NR_RUNTIME);
            }
        }
        for h in hits {
            let full = pp::pjoin(d, h);
            out.push(pp::relative_to(&full, &folder).unwrap_or(full));
        }
    }
    Ok(out)
}

/// The game page's line for a game with DLSS 5 built in.
pub fn built_in_nr_note(sm: Option<i64>) -> String {
    let old = matches!(sm, Some(s) if s < 120);
    format!("{BUILT_IN_NR_NOTE}{}", if old { BUILT_IN_NR_OLD_CARD } else { "" })
}

fn sorted_set(v: &[String]) -> Vec<String> {
    let mut o: Vec<String> = v.to_vec();
    o.sort();
    o.dedup();
    o
}

pub fn detect_routes(install_dir: &str, folder: &str, api: Option<&str>, bitness: Option<i64>) -> PyResult<Support> {
    let mut s = Support::default();
    let install_dir = pp::pathlib_str(install_dir);
    let folder = pp::pathlib_str(folder);
    // {install_dir, folder}: one entry when the two are the same folder
    let mut dirs = vec![install_dir.clone()];
    if !pp::eq(&install_dir, &folder) {
        dirs.push(folder.clone());
    }

    for d in &dirs {
        for m in STREAMLINE.iter().chain(OWN_RUNTIME.iter()) {
            if is_file(d, m)? {
                s.native_dlss = true;
                s.evidence.push(m.to_string());
            }
        }
        // A plain nvngx_dlss.dll counts only when we did not put it there;
        // a swap leaves the game's own beside it as a backup (gate 1.9.1).
        if is_file(d, "nvngx_dlss.dll")? && theirs(d, "nvngx_dlss.dll")? {
            s.native_dlss = true;
            s.evidence.push("nvngx_dlss.dll".into());
        }
        // The GUI reads the ray-reconstruction one out of here to decide
        // whether to offer the swap.
        for m in [DLSSD_NAME, DLSSG_NAME] {
            if is_file(d, m)? && theirs(d, m)? {
                s.evidence.push(m.into());
            }
        }
    }
    // The walk runs when the loop above left something to find: no DLSS
    // beside the executable, or no ray-reconstruction runtime seen (an
    // Unreal game keeps sl.interposer.dll by the exe and the runtimes under
    // Engine/Plugins). `walked` pays the budget once per game (#8 #18 #32).
    let answered = s.native_dlss;
    let seen_rr = s.evidence.iter().any(|e| e.to_lowercase().ends_with(DLSSD_NAME));
    if !answered || !seen_rr {
        // Only the install folder is excluded - anything we wrote lives there.
        for rel in walked(&folder, Some(&install_dir), &DLSS_FILES) {
            let r = rel.replace('\\', "/");
            let base = r.rsplit('/').next().unwrap_or("").to_lowercase();
            // `answered` is the state BEFORE this loop: reading the flag as
            // the loop set it dropped every hit after the first.
            if answered && base != DLSSD_NAME && base != DLSSG_NAME {
                continue;
            }
            s.native_dlss = true;
            s.evidence.push(rel);
        }
    }
    s.evidence = sorted_set(&s.evidence);

    if !s.native_dlss {
        // No DLSS: does the game ship FSR 2/3 or XeSS for OptiScaler to hook?
        for d in &dirs {
            for m in UPSCALER_FILES {
                if is_file(d, m)? && !ours(d, m)? {
                    s.upscaler_evidence.push(m.into());
                }
            }
        }
        if s.upscaler_evidence.is_empty() {
            s.upscaler_evidence = find_upscaler_files(&folder, Some(&install_dir));
        }
        s.upscaler_evidence = sorted_set(&s.upscaler_evidence);
        s.upscaler = upscaler_kind(&s.upscaler_evidence).into();
    }
    if s.native_dlss {
        s.dlss_source = "the game's own DLSS".into();
    } else if !s.upscaler.is_empty() {
        s.dlss_source = format!(
            "the game's {} calls, redirected into DLSS by OptiScaler",
            if s.upscaler == "fsr" { "FSR 2/3" } else { "XeSS" }
        );
    }

    // --- pick a path
    if api == Some("DX10") {
        // The feeder reaches D3D10 from 0.13.1 through a private D3D11 relay
        // device; nothing else will ever see a D3D10 device.
        s.set_options(&[FEEDER]);
        s.recommended = FEEDER.into();
        s.reason = "Direct3D 10: the feeder reaches it from build 0.13.1 on (it relays the frame through a private D3D11 device inside the game). Older feeder builds refuse D3D10, so the install checks the build it picked. GITC-Uplift reaches it too, as an add-on of its own.".into();
        return Ok(s);
    }
    if bitness != Some(64) {
        // Every add-on that hooks the game directly is 64-bit only; the
        // feeder's host64 helper is the only way in.
        s.set_options(&[FEEDER]);
        s.recommended = FEEDER.into();
        s.reason = String::from("32-bit games: most DLSS 5 add-ons are 64-bit only and a 32-bit process cannot load them, so the feeder runs the network in its host64 helper process.")
            + if uplift_fits(api, bitness) {
                " GITC-Uplift has a 32-bit add-on that hands the network to a 64-bit helper of its own."
            } else {
                ""
            }
            + match api {
                Some("DX9") => " DirectX 9 is translated to Vulkan by DXVK first.",
                Some("DX8") => " DirectX 8 is translated to Vulkan by DXVK first (its d3d8.dll on its d3d9.dll).",
                _ => "",
            };
        return Ok(s);
    }
    if api == Some("DX9") {
        // 64-bit D3D9 is rare, and only ShortFuse's add-on reaches it.
        s.set_options(&[RENODX]);
        s.recommended = RENODX.into();
        s.reason = "64-bit DirectX 9: the renodx-dlss add-on hooks this directly (D3D9Ex, presentation backbuffer). No motion vectors on this path, so expect the result to be softer. GITC-Uplift reaches DirectX 9 too.".into();
        return Ok(s);
    }
    if api == Some("Vulkan") {
        if s.native_dlss {
            s.set_options(&[BRIDGE, FEEDER]);
            s.recommended = BRIDGE.into();
            s.reason = "Vulkan game with its own DLSS: the bridge mirrors its DLSS contract onto a private D3D12 session, so the game's quality mode still applies. The feeder is the fallback - always DLAA, with shader motion vectors.".into();
        } else {
            s.set_options(&[FEEDER, BRIDGE]);
            s.recommended = FEEDER.into();
            s.reason = "Vulkan without DLSS: the feeder builds a DLAA contract through its own Vulkan interop (no launcher needed since 0.5.2). The bridge can instead synthesise one from the driver's optical flow - fewer parts, less proven.".into();
        }
        return Ok(s);
    }
    if api == Some("OpenGL") {
        s.set_options(&[FEEDER]);
        s.recommended = FEEDER.into();
        s.reason = "OpenGL is only reachable through the feeder path, which shares a D3D12 device's textures into GL. The game must actually render on the NVIDIA card.".into();
        return Ok(s);
    }
    // 64-bit D3D11 / D3D12 / unknown-but-DXGI from here on.
    if s.native_dlss {
        if api == Some("DX11") {
            s.set_options(&[BRIDGE, OPTI, FEEDER, STANDALONE, RENODX]);
            s.recommended = BRIDGE.into();
            s.reason = "This game has its own DLSS but renders with D3D11, which the add-on cannot hook directly. The bridge reproduces the contract on a private D3D12 session and the game's own quality mode still applies. OptiScaler works too but replaces DLSS with FSR on D3D11. The renodx-dlss add-on is reported working in few games.".into();
        } else {
            s.set_options(&[NATIVE, UPSTREAM, OPTI, BRIDGE, FEEDER, STANDALONE, RENODX]);
            s.recommended = NATIVE.into();
            s.reason = "This game ships its own DLSS and renders with D3D12, so the DLSS 5 add-on hooks it directly. No synthetic contract, and your in-game DLSS quality setting (Quality / Balanced / Performance) still applies. OptiScaler adds a model-resolution dial for more fps; neural-upstream runs the network before the game's DLSS instead, at render resolution, for much less.".into();
        }
        return Ok(s);
    }
    if !s.upscaler.is_empty() {
        // OptiScaler's founding trick: hook the game's FSR 2/3 or XeSS calls
        // and run DLSS in their place. Vulkan is not offered: the tool
        // installs OptiScaler as a DXGI proxy, which Vulkan never loads.
        s.set_options(&[FEEDER, OPTI, BRIDGE, STANDALONE, RENODX]);
        s.recommended = FEEDER.into();
        let ev: Vec<&str> = s.upscaler_evidence.iter().take(3).map(|x| x.as_str()).collect();
        s.reason = format!(
            "No DLSS in this game, but it ships {} ({}). The feeder builds a DLAA contract from ReShade's depth and shader motion vectors - the most proven way. OptiScaler can instead take the game's {} calls as its input and run DLSS in their place, then neural rendering - real upscaling, works in many games, not all. The bridge and the renodx-dlss add-on are the less proven alternatives.",
            upscaler_name(&s.upscaler).unwrap_or(""),
            ev.join(", "),
            if s.upscaler == "fsr" { "FSR" } else { "XeSS" }
        );
        return Ok(s);
    }
    s.set_options(&[FEEDER, BRIDGE, STANDALONE, RENODX]);
    s.recommended = FEEDER.into();
    s.reason = "No DLSS in this game. The feeder builds a DLAA contract from ReShade's depth and shader motion vectors - the most proven way. The bridge can instead build one from the driver's optical flow. standalone-dlssnr brings its own feed with real DLSS upscaling and frame generation, but presents through a window of its own - experimental. The renodx-dlss add-on is the least proven of the four.".into();
    Ok(s)
}

pub const LABELS: [(&str, &str); 11] = [
    (NATIVE, "native - hooks the game's own DLSS (D3D12)"),
    (UPSTREAM, "neural-upstream - runs before the game's DLSS, cheaper"),
    (OPTI, "optiscaler - replaces the upscaler, no ReShade"),
    (BRIDGE, "bridge - the game's DLSS mirrored onto D3D12 (D3D11, Vulkan)"),
    (FEEDER, "feeder - for games without DLSS (depth + shader motion vectors)"),
    (STANDALONE, "standalone-dlssnr - own feed, DLSS SR and frame generation"),
    (RENODX, "renodx-dlss - in-process hook (D3D9/11/12), unproven"),
    (REMIX, "remix - DLSS 5 inside RTX Remix (path tracing)"),
    (UPLIFT, "gitc-uplift - one add-on for every API, 32- and 64-bit"),
    (AMD, "amd - DLSSNR-AMD, the network on a Radeon card (Vulkan)"),
    (FOVEATED, "foveated - CheekyFoveatedDLSS, full DLSS in the centre only"),
];

pub fn label(route: &str) -> Option<&'static str> {
    LABELS.iter().find(|(k, _)| *k == route).map(|(_, v)| *v)
}

/// One paragraph per route, shown under the dropdown. What it does, what it
/// needs, what it costs - in that order.
pub const BLURB: [(&str, &str); 11] = [
    (NATIVE, "Krish's renodx-dlss5 add-on hooks the DLSS calls the game already makes and adds the neural pass after them. Nothing synthetic, no shaders; the game's own DLSS quality mode still applies. 64-bit D3D12 games with DLSS."),
    (UPSTREAM, "matiasLombo's neural-upstream add-on runs the network at render resolution, BEFORE the game's DLSS upscales - the same result on a smaller image, so it costs a fraction. Does the neural pass itself, so no renodx add-on goes in beside it. Configured from its own tab in ReShade. Its author tested GTA V Enhanced and Bright Memory Infinite."),
    (OPTI, "No ReShade. OptiScaler takes over the game's upscaler (DLSS, or FSR 2/3 and XeSS redirected into DLSS) and runs the model over its output. Its model-resolution dial is the biggest fps lever there is: the cost falls with the square of it and the frame keeps full detail. The author tested RTX 50; on RTX 20/30/40 it runs on the community runtime this tool installs."),
    (BRIDGE, "NIGos' dlss5-bridge mirrors the game's own DLSS contract onto a private D3D12 session, so a D3D11 or Vulkan game keeps its DLSS quality mode. Actively maintained; every release is tested on both APIs."),
    (FEEDER, "jlrouzies-fr's DLSS5-Feeder builds a DLAA contract out of ReShade's depth buffer and shader-estimated motion vectors, for games that have no DLSS at all. Always DLAA, never upscaling. D3D10/11/12, Vulkan, OpenGL, 32-bit (through a host64 helper) and DirectX 9 (through DXVK)."),
    (STANDALONE, "kibblerz's standalone-dlssnr add-on does the whole pipeline itself: its own feed (VORT motion vectors, ReShade depth), the network, then DLAA at native resolution or real DLSS Super Resolution below it, and frame generation on top. Presents through a window of its own, which is the fragile part: a resolution or display mode change needs a restart. F10 compares. Experimental."),
    (RENODX, "ShortFuse's renodx-dlss add-on hooks D3D9, D3D11 and D3D12 presentation in-process - no bridge, no shaders. Reported not working in many games; one of two routes for 64-bit DirectX 9, otherwise try the recommended one first."),
    (REMIX, "This game has an RTX Remix mod. Remix path traces the frame in its own runtime (the '.trex' folder) and the neural pass runs there, after DLSS, so the game's DLSS quality setting applies. Nothing is injected into the game - no ReShade, no feeder, no add-on; a ReShade proxy DLL in a Remix folder crashes the game before it draws. The tool puts nvngx_dlssnr.dll into .trex and switches the pass on in rtx.conf. If the runtime has no neural pass (NVIDIA's own has none), 'swap the Remix runtime' puts in a community build that does - experimental, it can undo fixes the mod's own runtime carried."),
    (UPLIFT, "ghostinthecamera's GITC-Uplift add-on runs the network itself, on the finished frame (every game) or inside the game's own DLSS where there is one. One add-on for Direct3D 9 to 12, Vulkan and OpenGL, 32- and 64-bit: a 64-bit helper runs the network for 32-bit games. Switched on in its own 'GITC Uplift' tab in ReShade, where it also has resolution, look and pass count. Single-player games only."),
    (FOVEATED, "ClarkCheekyKent's CheekyFoveatedDLSS hooks the game's own DLSS and runs it at full cost only in the centre of the frame, cheaper at the edges - for ultrawide screens and VR. Its DLSS-NR (neural rendering) runs in the same place on the nvngx_dlssnr.dll this tool puts beside it; switch it on in its F8 menu. Its own loader, no ReShade. 64-bit games that already use DLSS (SR) on DirectX 11/12 or Vulkan; VR games with DLSS work the same way, per its author. Its OpenXR layer has an installer of its own, which this tool does not run. GPL-3.0."),
    (AMD, "TheAutomatic's DLSSNR-AMD runs DLSS 5's neural-rendering network on a Radeon card through Vulkan - NVIDIA's runtime is neither needed nor called. 64-bit games with a DLSS, FSR or XeSS option get it as an OptiScaler plugin (End opens NR Control); other DirectX 10/11/12 games get it through ReShade, with shader motion vectors and its settings on ReShade's Add-ons page. The model is read out of NVIDIA's nvngx_dlssnr.dll at install. RDNA4 (RX 9000) is its main target; RDNA3 and RDNA3.5 run it as experimental."),
];

/// Per-executable facts the route texts cannot know, found by people who
/// did the install by hand. Keys are lower-case executable names.
pub const QUIRKS: [(&str, &str); 4] = [
    ("quake3.exe", "this Quake III executable loads opengl32.dll from System32 and never sees ReShade's copy beside it - use the ioquake3 build (ioquake3.org), which loads from its own folder"),
    ("openmw.exe", "OpenGL: the renodx-dlss5 add-on is pinned to 4.60 here (4.70 stalls after four frames on GL) and motion vectors come from VORT - LumeniteFX reads none on OpenGL"),
    ("mafia ii definitive edition.exe", "Mafia II (Definitive Edition) closes itself when the renodx add-on hooks neural rendering at start: the install sets DirectNeuralRenderingHookStage=0, so start the game and switch neural rendering on from the ReShade overlay"),
    ("forspoken.exe", "Forspoken checks the signature of the dxgi.dll in its folder and closes on ReShade's. On a ReShade route set 'reshade loads as' to d3d12.dll; if it refuses that too, the optiscaler route with 'loads as' winmm.dll goes through a different file"),
];

/// Every route on this list ends up inside the driver's own NGX runtime.
/// The Remix route does not: its runtime carries the neural pass itself.
pub const NGX_ROUTES: [&str; 9] = [NATIVE, BRIDGE, FEEDER, OPTI, RENODX, UPSTREAM, STANDALONE, UPLIFT, FOVEATED];
/// ...and these get a renodx-dlss5 add-on, so they are the only ones the
/// 4.55 pin says anything about.
pub const RENODX_ROUTES: [&str; 4] = [NATIVE, BRIDGE, FEEDER, RENODX];
/// The first driver documented to ship the neural-rendering runtime.
pub const DRIVER_KNOWN_GOOD: &str = "616.56";

/// Is GITC-Uplift offered for this game? Direct3D 9 to 12, Vulkan and
/// OpenGL, 32- or 64-bit; not DirectX 8, not an unread architecture.
pub fn uplift_fits(api: Option<&str>, bitness: Option<i64>) -> bool {
    matches!(bitness, Some(32) | Some(64))
        && ["DX9", "DX10", "DX11", "DX12", "VULKAN", "OPENGL", "UNKNOWN", "", "?"]
            .contains(&api.unwrap_or("").to_uppercase().as_str())
}

/// Is CheekyFoveatedDLSS offered for this game? 64-bit D3D11, D3D12 or
/// Vulkan with the game's own DLSS SR.
///
/// LIMIT: `vr` changes nothing. A game without DLSS in VR (the add-on's
/// Universal mode) was allowed here, but the route list never offers the
/// route to a game without DLSS, so no install could reach that branch;
/// the parameter stays only for install()'s call.
pub fn foveated_fits(api: Option<&str>, bitness: Option<i64>, native_dlss: bool, _vr: bool) -> bool {
    let a = api.unwrap_or("").to_uppercase();
    bitness == Some(64) && native_dlss && ["DX11", "DX12", "VULKAN"].contains(&a.as_str())
}

/// Is the standalone route one this game is offered at all? 64-bit, and
/// D3D11 or D3D12 (or not yet known). It was being suggested to 32-bit and
/// Vulkan games whose dropdown has no such entry.
pub fn standalone_fits(api: Option<&str>, bitness: Option<i64>) -> bool {
    bitness == Some(64) && ["DX11", "DX12", "UNKNOWN", "", "?"].contains(&api.unwrap_or("").to_uppercase().as_str())
}

/// What to say about this driver BEFORE the install, or None. 616.64 is
/// behind 31 of the first 87 reports; 4.55 faults in some games too (#37),
/// so the pin is a mitigation and saying otherwise would be a promise.
pub fn driver_warning(route: &str, driver: Option<&str>, offered: Option<&[String]>) -> Option<String> {
    let driver = driver.filter(|d| !d.is_empty())?;
    if !NGX_ROUTES.contains(&route) {
        return None;
    }
    let (min, pin) = (sources::DRIVER_FAULT_MIN, sources::DRIVER_FAULT_RENODX_PIN);
    // A driver from before DLSS 5 cannot create the feature at all: DOOM on
    // 475.14 got "the game has not been started since the install" (#16).
    if dlss5_gpu::driver_at_least(DRIVER_KNOWN_GOOD, Some(driver)) == Some(false) {
        return Some(format!(
            "driver {driver} is older than DLSS 5 itself. The neural-rendering runtime first appears in {DRIVER_KNOWN_GOOD}: the install will finish and the model will not run. Update the driver before trying anything else here."
        ));
    }
    if dlss5_gpu::driver_at_least(min, Some(driver)) != Some(true) {
        return None;
    }
    let tail = "If this game crashes the moment neural rendering comes on, the driver is the first thing to roll back - 616.56 is the newest one with no reports of this fault.";
    if route == RENODX {
        // ShortFuse's renodx-dlss, not renodx-dlss5: the pin lives in the
        // other branch of the installer and does not apply here.
        return Some(format!(
            "driver {driver}: this route loads ShortFuse's own add-on rather than renodx-dlss5, so the {pin} pin that works around the {min}+ fault elsewhere does not apply here, and nothing is known either way about this add-on on those drivers. {tail}"
        ));
    }
    if RENODX_ROUTES.contains(&route) {
        // A game failed three times on the feeder route on 616.92 and then
        // worked on standalone. Only where standalone is on offer: naming a
        // route that is not in the dropdown is worse than naming none.
        let sa = match offered {
            Some(o) => o.iter().any(|x| x == STANDALONE),
            None => route == FEEDER,
        };
        let other = if sa {
            "The standalone route does not load renodx-dlss5 at all, and is worth trying before the driver. If that crashes too the moment neural rendering comes on, roll the driver back - 616.56 is the newest one with no reports of this fault."
        } else {
            tail
        };
        return Some(format!(
            "driver {driver}: the 4.6/4.7 renodx-dlss5 builds fault inside the driver's NGX runtime on {min} and newer, on every evaluate - the tool pins {pin} here instead. That is a way round it, not a fix: some games fault on {pin} too. {other}"
        ));
    }
    if route == STANDALONE {
        // It does not load that add-on; it still runs NVIDIA's runtime, so
        // the tail stays - but the scare does not.
        return Some(format!(
            "driver {driver}: the fault known on {min} and newer is reached through the renodx-dlss5 add-on, which this route does not load - so on these drivers this is the route to try when a route that loads it (native, bridge, feeder) faults. It still runs NVIDIA's runtime: if the game crashes the moment neural rendering comes on, roll the driver back to 616.56."
        ));
    }
    Some(format!(
        "driver {driver}: {min} and newer fault inside the driver's own NGX runtime in a good number of games, and {min} itself is named in more reports here than any other single cause. This route does not install the renodx add-on, so the pin that works around it elsewhere does not apply. {tail}"
    ))
}

/// The QUIRKS lines for this executable and API, if any.
pub fn quirks(exe: Exe, api: Option<&str>) -> Vec<String> {
    let name = exe.name();
    let mut out: Vec<String> = Vec::new();
    if api == Some("OpenGL") {
        out.push("OpenGL: motion vectors come from VORT (LumeniteFX reads none here) and the renodx-dlss5 add-on is pinned to 4.60 - both applied at install, whatever the dropdowns say".into());
    }
    let low = name.to_lowercase();
    if let Some((_, hit)) = QUIRKS.iter().find(|(k, _)| *k == low) {
        if !out.iter().any(|o| o == hit) {
            out.push(hit.to_string());
        }
    }
    out
}

/// What must NOT sit in the folder or run beside each route: (kind, text),
/// kind "folder" (checked, named when there), "ingame" (always shown) or
/// "note" (what the route does).
pub const CONFLICTS: [(&str, &[(&str, &str)]); 11] = [
    (NATIVE, &[
        ("folder", "not with OptiScaler or a frame-gen unlocker in the same folder - two NGX hooks: flicker, greyed-out frame-gen or nothing"),
        ("ingame", "NVIDIA Smooth Motion off for this game"),
    ]),
    (UPSTREAM, &[
        ("folder", "not with the renodx-dlss5 add-on, OptiScaler or another NGX hook in the folder - installing removes ours, name theirs"),
        ("ingame", "with DLSS Frame Generation set its cadence to Quality in the overlay, or expect stutter"),
        ("note", "does not upscale - the game's own DLSS still does"),
    ]),
    (OPTI, &[
        ("folder", "no ReShade at all on this route; other RenoDX add-ons will not load"),
        ("note", "the game must already use DLSS, FSR 2/3 or XeSS"),
        ("folder", "not with a frame-gen unlocker or dlss-enabler in the folder"),
        ("ingame", "with 'frame generation' on (D3D12): the game's own frame generation must be OFF"),
    ]),
    (BRIDGE, &[
        ("folder", "not with the feeder or renodx-dlss add-on in the same folder - both build a contract and the game dies before its swap chain"),
        ("ingame", "NVIDIA Smooth Motion off for this game"),
        ("note", "an older dlss5-dx11-bridge.addon64 is removed - the two conflict"),
    ]),
    (FEEDER, &[
        ("note", "always DLAA; the game's own DLSS is ignored"),
        ("ingame", "NVIDIA Smooth Motion off"),
        ("folder", "not with the bridge or renodx-dlss add-on in the same folder"),
    ]),
    (RENODX, &[
        ("folder", "not with the renodx-dlss5 add-on, the feeder or the bridge in the folder - they all hook NGX"),
        ("note", "reported not working in many games; nothing to tune if it does nothing, switch route"),
    ]),
    (AMD, &[
        ("ingame", "OptiScaler route: turn DLSS, FSR or XeSS on in the game's settings; End opens NR Control"),
        ("folder", "no other ReShade add-on and no OptiScaler of its own in the folder"),
        ("note", "Radeon RX 9000 (RDNA4); RX 7000 and Radeon 700M/800M (RDNA3/3.5) as experimental"),
    ]),
    (UPLIFT, &[
        ("ingame", "open ReShade, go to the GITC Uplift tab and tick Enable - it starts off"),
        ("folder", "no other neural add-on in the folder - it refuses to run beside one"),
        ("note", "single-player games only"),
    ]),
    (STANDALONE, &[
        ("ingame", "the game's own DLSS, frame generation and anti-aliasing must be OFF - it brings its own"),
        ("note", "presents through its own topmost window; resolution or display-mode changes need a restart"),
        ("folder", "not with the renodx add-on, OptiScaler or neural-upstream in the folder"),
    ]),
    (FOVEATED, &[
        ("ingame", "the game's own DLSS must be on; F8 opens CheekyFoveatedDLSS's menu, where NR is switched on"),
        ("folder", "no other DLSS 5 route and no second CheekyFoveatedDLSS in the folder - two NR passes, or two hosts in one game"),
        ("note", "by ClarkCheekyKent (github.com/ClarkCheekyKent/CheekyFoveatedDLSS, GPL-3.0); for VR its OpenXR layer needs its own installer, which this tool never runs"),
    ]),
    (REMIX, &[
        ("folder", "no ReShade, no feeder, no add-ons in the folder - a ReShade proxy DLL crashes a Remix game before it draws"),
        ("note", "the neural pass runs inside the Remix runtime, after DLSS, so the game's own DLSS/RR settings still apply"),
        ("ingame", "toggle it in the Remix menu: Alt+X -> Developer Settings Menu -> Post-Processing"),
    ]),
];
