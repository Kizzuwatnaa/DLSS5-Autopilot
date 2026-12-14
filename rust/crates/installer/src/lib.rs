//! core/installer.py: the install engine. Phase 1 (this file so far): the
//! decisions - Options, reliability, the proxy/DXVK/split choices, the
//! refusals, the record readers and every message. See HANDOFF.md for what
//! is ported and what is next.

#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dlss5_core::pe;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::py::{self as py, chars, fs as pyfs, path as pp};
use dlss5_games::games::{self as games, Game};
use dlss5_net::sources;

pub use dlss5_installbase::{
    BACKUP_SUFFIX, HOST_DIR, LEGACY_BACKUP_SUFFIXES, LEGACY_MANIFESTS, MANIFEST, NO_RECORD_HEAD, RECORD_LOST_HEAD,
    SIDELINE, SIDELINE_SUFFIX, VULKAN_LAYER,
};

pub use dlss5_dlss::{AMD, BRIDGE, FEEDER, FOVEATED, NATIVE, OPTI, STANDALONE, UPLIFT, UPSTREAM};
pub use dlss5_dlss::{REMIX as ROUTE_REMIX, RENODX as ROUTE_RENODX};

// ------------------------------------------------------------------ names

// GITC-Uplift's README: "Vulkan and OpenGL games need 6.8 or newer".
pub const UPLIFT_RESHADE_MIN: &str = "6.8.0";

pub const FEEDER_ADDON64: &str = "dlss5-feed.addon64";
pub const FEEDER_ADDON32: &str = "dlss5-feed.addon32";
pub const FEEDER_HOST: &str = "dlss5-feed-host64.exe";
pub const FEEDER_FX: &str = "DLSS5_Feed.fx";
pub const RENODX: &str = "renodx-dlss5.addon64";
/// ShortFuse's add-on - the "SF" build - which hooks D3D9/D3D11/D3D12 itself.
pub const RENODX_SF: &str = "renodx-dlss.addon64";
pub const UPSTREAM_ADDON: &str = "nvngx.dll.addon64";
pub const STANDALONE_ADDON: &str = "standalone-dlssnr.addon64";
/// kibblerz's caller-identity bridge: the add-on logs "required private
/// runtime dependency missing" without it.
pub const STANDALONE_BRIDGE: &str = "nvngx.dll";
pub const STANDALONE_FX: &str = "DLSS5_AIO_Feed.fx";
/// Never beside the exe: on RTX 50 NVIDIA's DLSS loads nvngx_dlssnr.dll
/// from there first, and the add-on cannot use that copy.
pub const UPLIFT_DIR: &str = "GITC-Uplift";
pub const DLSSG: &str = "nvngx_dlssg.dll";
/// Ray reconstruction. Only ever swapped, never added.
pub const DLSSD: &str = "nvngx_dlssd.dll";
pub const VORT_FX: &str = "vort_Motion.fx";
pub const VORT_TEXTURE: &str = "vort_BlueNoise.png";

/// Other hooks on the same NGX entry points (#3): stated, not refused.
/// dlssg_sm86.ini: sdli1995's version.dll proxy; dlssnr-companion /
/// nvngx_dlssnr.ini: xenmods' cost scaler; the GITC helpers (#946); a
/// plain nvngx.dll NGX loads ahead of the driver's.
pub const OTHER_NGX_HOOKS: [&str; 15] = [
    "OptiScaler.ini",
    "nvngx.ini",
    "fakenvapi.ini",
    "dlss-enabler.dll",
    "dlss-enabler-upscaler.dll",
    "nvngx-wrapper.dll",
    "dlssg_to_fsr3_amd_is_better.dll",
    "dlssg_to_fsr3.ini",
    "nvngx.dll_dlssnr.dll",
    "dlssg_sm86.ini",
    "dlssnr-companion.addon64",
    "nvngx_dlssnr.ini",
    "gitc-uplift-helper64.exe",
    "uplift-helper64.exe",
    STANDALONE_BRIDGE,
];

pub const DLSSNR: &str = "nvngx_dlssnr.dll";
pub const DLSS: &str = "nvngx_dlss.dll";
/// Feeder's 64-bit helper mode: the in-game half of the 32-bit path, built x64.
pub const FEEDER_HELPER64: &str = "dlss5-feed-helper.addon64";
pub const FEEDER_HELPER_MIN: &str = "v1.18.0-beta.1";

pub const REMIX_RUNTIME: &str = dlss5_remix::RUNTIME_DLL;
pub const REMIX_NVNGX: &str = dlss5_remix::REMIX_NVNGX;

pub const SHADERS: &str = "reshade-shaders\\Shaders";
pub const INCLUDE: &str = "reshade-shaders\\Shaders\\include";
/// VORT's own folder name, its .fx includes it
pub const VORT_INCLUDE: &str = "reshade-shaders\\Shaders\\Includes";
pub const TEXTURES: &str = "reshade-shaders\\Textures";

pub const BRIDGE_ADDON: &str = "dlss5-bridge.addon64";
/// The bridge's 1.0.x name; every ReShade route takes it out of the way (#439).
pub const LEGACY_BRIDGE_ADDON: &str = "dlss5-dx11-bridge.addon64";
pub const BRIDGE_CFG: &str = "dlss5-bridge.cfg";
/// A backup of a runtime a mod has since replaced: kept, never restored.
pub const SUPERSEDED_SUFFIX: &str = ".dlss5-autopilot-superseded";
/// An add-on from another route, moved out of the way. Not BACKUP_SUFFIX:
/// that one means "put this back on uninstall".
pub const ORPHAN_SUFFIX: &str = ".dlss5-autopilot-orphan";

/// Written by the components while the game runs; uninstall removes them.
pub const RUNTIME_ARTIFACTS: [&str; 18] = [
    "ReShade.log",
    "dlss5-feed.log",
    "dlss5-feed-host.log",
    "dlss5-bridge.log",
    "OptiScaler.log",
    "nvngx.log",
    "nvngx_dlssnr.log",
    "nvngx_dlss.log",
    dlss5_amdnr::LOG,
    dlss5_amdnr::CRASH,
    // the in-game probe's heartbeat, bench and requests (probe.FILES)
    dlss5_probe::FILES[0],
    dlss5_probe::FILES[1],
    dlss5_probe::FILES[2],
    dlss5_probe::FILES[3],
    dlss5_probe::FILES[4],
    dlss5_probe::FILES[5],
    dlss5_probe::FILES[6],
    dlss5_probe::FILES[7],
];
pub const OPTI_LOG_DIR: &str = "Logs";

pub const STABLE: &str = "stable";
pub const BETA: &str = "beta";
pub const EXPERIMENTAL: &str = "experimental";

/// The names ReShade can be installed under; when a game will not start,
/// the name it comes in under is the first thing to try. dinput8.dll is
/// not one: REFramework owns that name (refw.py).
pub const RESHADE_PROXIES: [&str; 6] = ["dxgi.dll", "d3d11.dll", "d3d12.dll", "d3d10.dll", "d3d9.dll", "opengl32.dll"];
pub const RESHADE_PROXY_HELP: [(&str, &str); 6] = [
    ("dxgi.dll", "default for Direct3D 10/11/12"),
    ("d3d11.dll", "try this if a D3D11 game will not start with dxgi"),
    ("d3d12.dll", "D3D12 alternative to dxgi"),
    ("d3d10.dll", "D3D10 only"),
    ("d3d9.dll", "default for DirectX 9 on the routes that do not go through DXVK"),
    ("opengl32.dll", "the only option for OpenGL"),
];

pub const LUMENITE_MARKER: &str = "lumenite_Kernel.fx";
/// Only the provider the feed reads: the whole pack's compile stall
/// crashed Bayonetta (#2).
pub const LUMENITE_PROVIDER_FX: [(i64, &str); 2] = [(3, "lumenite_Kernel.fx"), (4, "lumenite_QuantMotion.fx")];
pub const LUMENITE_INCLUDES: [&str; 4] =
    ["lumenite_Projections.fxh", "lumenite_Helpers.fxh", "lumenite_Compute.fxh", "lumenite_ColorManagement.fxh"];
pub const LUMENITE_TEXTURES: [&str; 1] = ["lumenite_bluenoise256.png"];

pub const MFG_NO_DLSSG: &str = "the RTX 40 MFG unlock acts on the game's own DLSS \
frame generation, and this game ships none - the \
neural pass still runs, multi-frame generation \
will not appear";
pub const MFG_FSR_FG: &str = "'frame generation' (FSR 3.1) is on: FSR \
frame generation takes the place of DLSS \
frame generation, so the RTX 40 MFG unlock \
has nothing to act on - untick it to use MFG";

pub const FAILURE_KEEP: f64 = 3600.0;

/// The sentences _roll_back opens an install error with (cause_of).
pub const ROLLBACK_HEADS: [&str; 6] = [
    "Nothing of it was left",
    "Nothing of the new install was left",
    "What was written so far is recorded",
    NO_RECORD_HEAD,
    "Part of what it wrote could not be removed",
    "Nothing was written into the game folder",
];

/// ROUTE_ADDONS: every add-on this tool installs, and its route.
pub fn route_addons() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        (FEEDER, vec![FEEDER_ADDON64, FEEDER_ADDON32, FEEDER_HELPER64]),
        (BRIDGE, vec![BRIDGE_ADDON]),
        (ROUTE_RENODX, vec![RENODX_SF]),
        (UPSTREAM, vec![UPSTREAM_ADDON]),
        (STANDALONE, vec![STANDALONE_ADDON, STANDALONE_BRIDGE]),
        (UPLIFT, sources::UPLIFT_ADDONS.to_vec()),
        (AMD, vec![dlss5_amdnr::ADDON64, dlss5_amdnr::ADDON32]),
    ]
}

// ------------------------------------------------------------- the machine

/// The card as gpu.detect() answers; the probe sets it, the tool reads it.
type GpuSeam = (Option<String>, Option<i64>);
static GPU: Mutex<Option<GpuSeam>> = Mutex::new(None);
static NO_DLSS: Mutex<Option<Option<String>>> = Mutex::new(None);

pub fn set_gpu(v: Option<GpuSeam>, no_dlss: Option<Option<String>>) {
    *GPU.lock().unwrap_or_else(|e| e.into_inner()) = v;
    *NO_DLSS.lock().unwrap_or_else(|e| e.into_inner()) = no_dlss;
}

pub fn gpu_detect() -> GpuSeam {
    GPU.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(dlss5_gpu::detect)
}

pub fn gpu_no_dlss() -> Option<String> {
    NO_DLSS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(dlss5_gpu::no_dlss_here)
}

// ------------------------------------------------------- Python's value model

pub const AMD_STEP_PREPARE: &str = "DLSSNR-AMD package and model";
pub const AMD_STEP_FILES: &str = "DLSSNR-AMD files";

// --------------------------------------------------- CheekyFoveatedDLSS
// ClarkCheekyKent/CheekyFoveatedDLSS (GPL-3.0, vetted CLEAN 2026-12-13,
// _research/FOVEATED-VETTING.md): the game's own DLSS SR at full cost in the
// centre only, and its own DLSS-NR on the nvngx_dlssnr.dll put beside it.
// Its loader beside the executable, no ReShade. Its OpenXR installer (a
// machine-wide HKLM layer) is never run, and nothing of it is copied.
pub const FOVEATED_STEP_PREPARE: &str = "CheekyFoveatedDLSS package";
pub const FOVEATED_STEP_FILES: &str = "CheekyFoveatedDLSS files";
pub const FOVEATED_DIR: &str = pe::CHEEKY;
pub const FOVEATED_HOST: &str = "CheekyFoveatedDLSS/CheekyFoveatedDLSSHost.dll";
pub const FOVEATED_INI: &str = "CheekyFoveatedDLSS/CheekyFoveatedDLSS.ini";
pub const FOVEATED_LAYER: &str = "CheekyVulkanLayer.dll";
pub const FOVEATED_LAYER_JSON: &str = "CheekyFoveatedDLSS/Vulkan/Cheeky.json";
/// The settings rows the window offers, and the values its reader accepts
/// (settings_io.cpp: one bad value rejects the whole file): (key, low,
/// high, a decimal?). Anything else is not written.
pub const FOVEATED_KEYS: [(&str, f64, f64, bool); 4] = [
    ("NrWorkingScale", 0.1, 1.0, true),
    ("NrPreset", 0.0, 7.0, false),
    ("NrPasses", 1.0, 3.0, false),
    ("NrFoveated", 0.0, 1.0, false),
];
pub const FOVEATED_CREDIT: &str = "CheekyFoveatedDLSS is ClarkCheekyKent's work (GPL-3.0): \
github.com/ClarkCheekyKent/CheekyFoveatedDLSS - its licences are in CheekyFoveatedDLSS\\licenses.";

/// CheekyFoveatedDLSS.ini as an install writes it: documented keys and
/// values only, NR on in the centre unless "test without DLSS".
pub fn foveated_ini(fov: &J, api: &J, nr_off: bool) -> String {
    let empty = Dict::new();
    let d = match fov {
        J::Dict(d) => d,
        _ => &empty,
    };
    let mut rows: Vec<(String, String)> = vec![
        ("SchemaVersion".into(), "1".into()),
        ("Enabled".into(), "1".into()),
        ("NrEnabled".into(), if nr_off { "0" } else { "1" }.into()),
    ];
    for (key, lo, hi, dec) in FOVEATED_KEYS {
        let mut v = d.get_str(key).cloned();
        if key == "NrFoveated" {
            match &v {
                Some(J::Bool(b)) => v = Some(J::Int(PyInt::from_i64(i64::from(*b)))),
                None | Some(J::Null) => v = Some(J::Int(PyInt::from_i64(1))),
                _ => {}
            }
        }
        // a whole number for the whole-number keys, a number in range for all
        let (num, text) = match &v {
            Some(J::Int(i)) => match i.to_i64() {
                Some(n) => (n as f64, n.to_string()),
                None => continue,
            },
            Some(J::Float(f)) if dec => (*f, String::new()),
            _ => continue,
        };
        if !(lo <= num && num <= hi) {
            continue;
        }
        rows.push((key.into(), if dec { format!("{num:.2}") } else { text }));
    }
    // Direct3D 11 reaches its NR through a D3D12 transport only.
    if is(api, "DX11") && !nr_off {
        rows.push(("D3D11D3D12Transport".into(), "1".into()));
    }
    let mut out = format!("[{}]\n", pe::CHEEKY);
    for (k, v) in rows {
        out.push_str(&format!("{k}={v}\n"));
    }
    out
}

/// Is this folder's record one of the foveated route? Its
/// CheekyFoveatedDLSS files are then the install itself.
pub fn is_foveated_record(root: &str) -> PyResult<bool> {
    Ok(match previous_manifest(root)? {
        Some(J::Dict(d)) => matches!(d.get_str("path"), Some(J::Str(p)) if p == FOVEATED),
        _ => false,
    })
}

/// The "foveated" part of this folder's record when it is a foveated
/// install ({"loader", "ini"}), else {}.
pub fn foveated_record(root: &str) -> PyResult<J> {
    if !is_foveated_record(root)? {
        return Ok(J::Dict(Dict::new()));
    }
    Ok(match previous_manifest(root)? {
        Some(J::Dict(d)) => match d.get_str("foveated") {
            Some(J::Dict(f)) => J::Dict(f.clone()),
            _ => J::Dict(Dict::new()),
        },
        _ => J::Dict(Dict::new()),
    })
}

/// The name CheekyFoveatedDLSS's loader goes in under, or "": dxgi.dll
/// when that slot is free or ours, else version.dll.
pub fn foveated_loader(root: &str) -> PyResult<String> {
    let ours: Vec<String> = previously_ours(root)?.iter().map(|x| x.replace('\\', "/").to_lowercase()).collect();
    for n in pe::CHEEKY_LOADERS {
        if !pyfs::exists(&join(root, n))? || ours.iter().any(|o| o == n) {
            return Ok(n.to_string());
        }
    }
    Ok(String::new())
}

/// install()'s and preview()'s refusal for the foveated route, or "".
pub fn foveated_refusal(g: &Game, opt: &Options) -> PyResult<String> {
    let root = g.install_dir();
    let api_s = if g.api.truthy() { jstr(&g.api) } else { String::new() };
    let bits = if is_n(&g.bitness, 64) { Some(64) } else { None };
    if !dlss5_dlss::foveated_fits(Some(&api_s), bits, opt.native_dlss, opt.vr) {
        let reads = if g.api.truthy() { jstr(&g.api) } else { "an unknown API".to_string() };
        let without = if opt.native_dlss { "" } else { " without DLSS" };
        return Ok(format!(
            "CheekyFoveatedDLSS foveates the game's own DLSS: it needs a 64-bit DirectX 11, DirectX 12 or Vulkan \
game with DLSS. This game reads as {reads}{without}. Nothing \
was changed."
        ));
    }
    if !is_foveated_record(&root)? {
        let hand = pe::cheeky_files(Path::new(&pp::pathlib_str(&root)));
        if !hand.is_empty() {
            let shown: Vec<&str> = hand.iter().take(3).map(|s| s.as_str()).collect();
            return Ok(format!(
                "CheekyFoveatedDLSS is already in this folder ({}), put there by hand - one Cheeky host per game. \
Nothing was changed: remove that one first, or keep it.",
                shown.join(", ")
            ));
        }
    }
    let ours: Vec<String> = previously_ours(&root)?.iter().map(|x| pp::name(x).to_lowercase()).collect();
    let others: Vec<String> =
        other_ngx_hooks(&root, FOVEATED).into_iter().filter(|n| !ours.contains(&n.to_lowercase())).collect();
    if !others.is_empty() {
        let shown: Vec<&str> = others.iter().take(3).map(|s| s.as_str()).collect();
        return Ok(format!(
            "Another DLSS hook is in this folder ({}). CheekyFoveatedDLSS runs its own NR on the game's DLSS, and \
beside another one the frame gets two NR passes. Nothing was changed: remove it first.",
            shown.join(", ")
        ));
    }
    if foveated_loader(&root)?.is_empty() {
        return Ok("dxgi.dll and version.dll are both taken in this folder by files that are not ours, and \
CheekyFoveatedDLSS's loader needs one of them. Nothing was changed."
            .into());
    }
    Ok(String::new())
}

/// (member, relative destination) of what goes into the game folder: its
/// folder (the Vulkan manifest only for a Vulkan game), its licences and
/// README into that folder, the one loader, and the Vulkan layer. The
/// OpenXR installer is left in the archive.
pub fn foveated_members(names: &[String], base: &str, loader: &str, vulkan: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let pre = format!("{base}{FOVEATED_DIR}/").to_lowercase();
    let lic = format!("{base}licenses/").to_lowercase();
    let vk_dir = format!("{FOVEATED_DIR}/vulkan/").to_lowercase();
    for n in names {
        // ASCII names only: a lowered name then keeps its length
        if !n.is_ascii() {
            continue;
        }
        let low = n.to_lowercase();
        if low.ends_with('/') {
            continue;
        }
        let rel = if low.starts_with(&pre) {
            let r = format!("{FOVEATED_DIR}/{}", &n[pre.len()..]);
            if !vulkan && r.to_lowercase().starts_with(&vk_dir) {
                continue;
            }
            r
        } else if low.starts_with(&lic) {
            format!("{FOVEATED_DIR}/licenses/{}", &n[lic.len()..])
        } else if low == format!("{base}{loader}").to_lowercase() {
            loader.to_string()
        } else if vulkan && low == format!("{base}{FOVEATED_LAYER}").to_lowercase() {
            FOVEATED_LAYER.to_string()
        } else if low == format!("{base}readme.md").to_lowercase() {
            format!("{FOVEATED_DIR}/README.md")
        } else {
            continue;
        };
        if rel.contains(':') || rel.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
            continue;
        }
        out.push((n.clone(), rel));
    }
    out
}

/// install()'s and preview()'s refusal for the amd route, or "".
pub fn amd_refusal(g: &Game, opt: &Options) -> String {
    let (card, arch) = dlss5_gpu::amd_card();
    let api = if g.api.truthy() { Some(jstr(&g.api)) } else { None };
    let bits = if is_n(&g.bitness, 64) { Some(64) } else if is_n(&g.bitness, 32) { Some(32) } else { None };
    dlss5_amdnr::refusal(
        api.as_deref(),
        bits,
        opt.native_dlss,
        &opt.upscaler,
        Path::new(&g.install_dir()),
        card.as_deref(),
        arch,
        opt.ignore_gpu_mismatch,
    )
}

fn is(j: &J, s: &str) -> bool {
    matches!(j, J::Str(x) if x == s)
}

fn is_n(j: &J, n: i64) -> bool {
    pyjson::py_eq(j, &J::Int(PyInt::from_i64(n)))
}

fn in_strs(j: &J, list: &[&str]) -> bool {
    list.iter().any(|s| is(j, s))
}

fn js(s: &str) -> J {
    J::Str(s.to_string())
}

fn jstr(j: &J) -> String {
    pyjson::py_str(j)
}

/// `x in container` for a str x.
fn py_in(x: &str, c: &J) -> PyResult<bool> {
    match c {
        J::Str(s) => Ok(s.contains(x)),
        J::List(l) => Ok(l.iter().any(|v| is(v, x))),
        J::Dict(d) => Ok(d.get_str(x).is_some()),
        other => Err(PyErr::new("TypeError", format!("argument of type '{}' is not iterable", other.type_name()))),
    }
}

/// `a or b`
fn or<'a>(a: Option<&'a J>, b: &'a J) -> &'a J {
    match a {
        Some(v) if v.truthy() => v,
        _ => b,
    }
}

fn get<'a>(d: &'a J, k: &str) -> PyResult<Option<&'a J>> {
    pyjson::jget(d, k)
}

fn exe_path(g: &Game) -> Option<PathBuf> {
    g.exe.as_ref().map(PathBuf::from)
}

fn join(a: &str, b: &str) -> String {
    pp::pjoin(a, b)
}

fn is_file(p: &str) -> bool {
    pyfs::is_file(p).unwrap_or(false)
}

/// str.endswith(tuple)
fn ends_any(s: &str, ends: &[&str]) -> bool {
    ends.iter().any(|e| s.ends_with(e))
}

fn backup_suffixes() -> Vec<&'static str> {
    let mut v = vec![BACKUP_SUFFIX];
    v.extend(LEGACY_BACKUP_SUFFIXES);
    v
}

pub use dlss5_installbase::Options;

// --------------------------------------------------------------- reliability

/// (level, explanation) - how likely this route is to actually work.
pub fn reliability(g: &Game, path: &str, upscaler: &str, remix_swap: bool) -> (&'static str, String) {
    let api = &g.api;
    if path == ROUTE_REMIX {
        if remix_swap {
            return (EXPERIMENTAL, "The Remix runtime installed by this mod has no neural pass, \
so it is being replaced with a community build that does. \
That build is not the mod author's: a mod's runtime is often \
a fork carrying fixes for this exact game, and swapping it \
can break them. Its author reports it running in Portal \
with RTX (RTX 4090, Linux); it has not been run on this \
tool's test machine. Reports say the game did not start \
after the swap, or stopped at the Remix console. The old \
one is backed up and \
'uninstall' puts it back."
                .into());
        }
        return (BETA, "The Remix runtime already installed here has the DLSS 5 neural \
pass built in; all this does is put nvngx_dlssnr.dll beside it \
and switch the pass on in rtx.conf. Nothing is injected into \
the game. Only a handful of Remix mods ship a runtime \
with the pass at all."
            .into());
    }
    if is(api, "DX10") {
        return (BETA, "Direct3D 10 through the feeder's private D3D11 relay \
device (feeder 0.13.1 and newer). A D3D10 game \
installs like a D3D11 one."
            .into());
    }
    if path == NATIVE {
        return (STABLE, "The game's own DLSS is hooked directly - no synthetic \
contract, no motion-vector shaders, and your in-game \
DLSS quality setting still applies."
            .into());
    }
    if path == UPSTREAM {
        return (BETA, "neural-upstream runs the network at render resolution, \
before the game's own DLSS. Its author tested two \
games (GTA V Enhanced, Bright Memory Infinite)."
            .into());
    }
    if path == STANDALONE {
        return (EXPERIMENTAL, "standalone-dlssnr does everything itself - own \
feed, DLAA or DLSS Super Resolution, frame \
generation - and shows the result through a \
topmost window of its own. That window trick \
is the fragile part: resolution or display-mode \
changes need a restart, and some games hang at \
start. Few games tested."
            .into());
    }
    if path == AMD {
        return (EXPERIMENTAL, "DLSSNR-AMD runs DLSS 5's network on a Radeon \
card through Vulkan: RX 9000 (RDNA4) is its \
main target, RX 7000 and the Radeon 700M/800M \
graphics (RDNA3/3.5) run it as experimental. \
Its preview releases change settings and log \
lines between versions."
            .into());
    }
    if path == FOVEATED {
        return (EXPERIMENTAL, "CheekyFoveatedDLSS hooks the game's own DLSS calls and runs its own NR in the centre \
of the frame; its NR is labelled experimental by its author, and its settings change between releases."
            .into());
    }
    if path == UPLIFT {
        return (EXPERIMENTAL, "GITC-Uplift runs the network itself, on the \
finished frame or inside the game's own DLSS \
where there is one; 32-bit games go through \
its 64-bit helper. Its settings and log \
lines can change between releases."
            .into());
    }
    if path == ROUTE_RENODX {
        if is(api, "DX9") {
            return (BETA, "64-bit DirectX 9 through the renodx-dlss add-on: it \
evaluates the presentation backbuffer with no \
motion vectors, so expect a softer result."
                .into());
        }
        return (EXPERIMENTAL, "The renodx-dlss add-on hooks the game in-process. \
Reported not working in many \
games. Try the recommended route first."
            .into());
    }
    let dx11 = if is(api, "DX11") {
        " On D3D11 it needs a bridged upscaler (FSR on D3D12) in place of DLSS."
    } else {
        ""
    };
    if path == OPTI && !upscaler.is_empty() {
        return (
            BETA,
            format!(
                "FSR/XeSS redirected into DLSS by OptiScaler - works in \
many games, not all. OptiScaler has to hook the game's \
{} calls \
first; a game that links its upscaler statically gives \
it nothing to hook, and the feeder is the fallback.{dx11}",
                if upscaler == "fsr" { "FSR 2/3" } else { "XeSS" }
            ),
        );
    }
    if path == OPTI {
        return (
            BETA,
            format!(
                "OptiScaler replaces the upscaler and runs the model over \
its output. The game must already use DLSS; the author \
tested RTX 50 only, older cards run the community runtime.{dx11}"
            ),
        );
    }
    if path == BRIDGE {
        if is(api, "Vulkan") {
            return (BETA, "The bridge mirrors the game's DLSS contract onto a \
private D3D12 session - the route for Vulkan games \
that ship DLSS; the feeder is the fallback."
                .into());
        }
        return (BETA, "The bridge reproduces the DLSS contract on a private \
D3D12 session. Fewer moving parts than the feeder, but \
less proven."
            .into());
    }
    if is(api, "DX8") {
        return (EXPERIMENTAL, "DirectX 8 through DXVK's d3d8.dll, then the same path as a 32-bit \
DirectX 9 game. If you try it, \
'share the result' under \
'did it work?' tells the next person how it went."
            .into());
    }
    if is(api, "DX9") {
        return (EXPERIMENTAL, "DirectX 9 is the least reliable path. The game runs through \
DXVK translation and then the 32-bit helper process; the \
DLSS feature frequently fails to create on top of that. Expect \
it not to work."
            .into());
    }
    if is(api, "Vulkan") {
        return (BETA, "Vulkan works through ReShade's layer registration and \
the component's own D3D12 interop. Newer than the \
DirectX paths, and it has met fewer real games."
            .into());
    }
    if is_n(&g.bitness, 32) {
        return (EXPERIMENTAL, "32-bit games go through a cross-process helper (host64). \
Upstream marks this beta and it often fails to start the DLSS \
feature."
            .into());
    }
    if is(api, "OpenGL") {
        return (BETA, "OpenGL needs interop extensions the driver may not expose to \
this game, and the game must render on the NVIDIA card. Verified \
on six games with VORT motion vectors and add-on 4.60, which the \
tool applies."
            .into());
    }
    if in_strs(api, &["DX11", "DX12", "Unknown"]) {
        return (STABLE, "DirectX 11/12 is the path DLSS 5 feeding is built around.".into());
    }
    (BETA, "Untested path.".into())
}

// ------------------------------------------------------------------ helpers

/// '6.7.3' -> (6, 7, 3); anything that is not a number counts as 0.
pub fn vkey(ver: &str) -> PyResult<Vec<PyInt>> {
    let mut out = Vec::new();
    for x in ver.split('.').take(3) {
        if chars::isdigit(x) {
            out.push(PyInt::parse_str(x).map_err(|_| dlss5_core::py::int::invalid_literal(x))?);
        } else {
            out.push(PyInt::zero());
        }
    }
    Ok(out)
}

/// A ReShade proxy DLL carries the literal string "ReShade" and is >1 MB.
pub fn is_reshade(path: &str) -> bool {
    let Ok(m) = std::fs::metadata(path) else { return false };
    if !m.is_file() || m.len() < (1 << 20) {
        return false;
    }
    match std::fs::read(path) {
        Ok(b) => memfind(&b, b"ReShade"),
        Err(_) => false,
    }
}

fn memfind(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

pub fn proxy_name(api: &J, chosen: &str) -> String {
    if is(api, "Vulkan") {
        // No proxy DLL at all: ReShade reaches a Vulkan game as a layer.
        return VULKAN_LAYER.into();
    }
    if RESHADE_PROXIES.contains(&chosen) {
        return chosen.into();
    }
    // A DirectX 9 game not translated by DXVK never loads dxgi.dll (#77 #171).
    if is(api, "DX9") {
        return "d3d9.dll".into();
    }
    if is(api, "OpenGL") { "opengl32.dll" } else { "dxgi.dll" }.into()
}

/// The API to fall back on when the shown one cannot be used: DX11 for the
/// games known to close on a ReShade DLL, whatever detection managed.
pub fn known_api(g: &Game) -> J {
    let empty = js("");
    let detected = or(Some(&g.api_detected), &empty).clone();
    if in_strs(&detected, dlss5_dxvk::APIS) {
        return detected;
    }
    if dlss5_dxvk::wanted(exe_path(g).as_deref()).is_some() {
        js("DX11")
    } else {
        detected
    }
}

/// The game's name when it is known to need DXVK, else None. A hand-set
/// API hides it (MGS V arrived with DX10 and Vulkan set by hand).
pub fn wants_dxvk(g: &Game) -> Option<&'static str> {
    let mut api = g.api.clone();
    let detected = known_api(g);
    let w = dlss5_dxvk::wanted(exe_path(g).as_deref());
    if !in_strs(&api, dlss5_dxvk::APIS) && in_strs(&detected, dlss5_dxvk::APIS) && w.is_some() {
        api = detected;
    }
    if in_strs(&api, dlss5_dxvk::APIS) {
        w
    } else {
        None
    }
}

/// Is this install going through DXVK? D3D11 by choice, D3D9/D3D8 always,
/// on the ReShade routes only (#403).
pub fn uses_dxvk(g: &Game, opt: &Options) -> bool {
    !dxvk_api(g, opt).is_empty()
}

/// Which DirectX this install translates to Vulkan, or "". A game whose API
/// was set to Vulkan by hand keeps its detected API (MGS V).
pub fn dxvk_api(g: &Game, opt: &Options) -> String {
    // GITC-Uplift reaches Direct3D 9 and 11 itself, through ReShade.
    if [OPTI, ROUTE_RENODX, UPSTREAM, STANDALONE, ROUTE_REMIX, UPLIFT, AMD, FOVEATED].contains(&opt.path.as_str()) {
        return String::new();
    }
    let mut api = g.api.clone();
    if !in_strs(&api, dlss5_dxvk::APIS) {
        let detected = known_api(g);
        let known = dlss5_dxvk::wanted(exe_path(g).as_deref()).is_some();
        if in_strs(&detected, dlss5_dxvk::APIS) && (known || (is(&api, "Vulkan") && opt.dxvk)) {
            api = detected;
        } else {
            return String::new();
        }
    }
    // the tick still decides; what the fix above restores is the default
    if opt.dxvk || in_strs(&api, &["DX9", "DX8"]) {
        jstr(&api)
    } else {
        String::new()
    }
}

/// The game as the rest of the install sees it: a Vulkan game.
pub fn via_dxvk(g: &Game, opt: &Options) -> Game {
    if !uses_dxvk(g, opt) {
        return g.clone();
    }
    let mut v = g.clone();
    let from = dxvk_api(g, opt);
    v.api = js("Vulkan");
    v.api_why = J::Str(format!("DXVK: {} -> Vulkan", if from.is_empty() { jstr(&g.api) } else { from }));
    v
}

/// Can this game be set up automatically?
pub fn check_supported(g: &Game) -> (bool, J) {
    if g.exe.is_none() {
        return (false, js("No game executable found."));
    }
    if g.error.truthy() {
        return (false, g.error.clone());
    }
    let bits_ok = is_n(&g.bitness, 32) || is_n(&g.bitness, 64);
    if g.exe_warning.truthy() && (!bits_ok || !in_strs(&g.api, games::APIS)) {
        return (
            false,
            js("Choose this game's 'architecture' and 'graphics api' in \
the game's settings - Windows protects its \
executable, so they cannot be read from it."),
        );
    }
    if !bits_ok {
        return (false, js("Could not read the architecture."));
    }
    if is(&g.api, "DX8") && is_n(&g.bitness, 64) {
        // Set by hand: there is no 64-bit Direct3D 8 (gate 2.0.5).
        return (
            false,
            js("DirectX 8 is 32-bit only, and this executable is \
64-bit - set 'graphics api' to the one it really \
draws with in the game's settings."),
        );
    }
    (true, js(""))
}

/// The feeder runs NGX in the host64 folder - a 32-bit game, or the helper mode.
pub fn split(g: &Game, opt: &Options) -> bool {
    opt.path == FEEDER && (!is_n(&g.bitness, 64) || opt.feed_helper)
}

/// A 64-bit feeder install switching between in-process and the helper
/// mode (gate 2.1.1). Taken out like a route change.
pub fn mode_switch(root: &str, g: &Game, opt: &Options) -> PyResult<bool> {
    if opt.path != FEEDER || !is_n(&g.bitness, 64) {
        return Ok(false);
    }
    let empty = J::Dict(Dict::new());
    let man = previous_manifest(root)?;
    let data = or(man.as_ref(), &empty);
    let feeder = js(FEEDER);
    if !is(or(get(data, "path")?, &feeder), FEEDER) {
        return Ok(false);
    }
    let fh = get(data, "feed_helper")?.map(|v| v.truthy()).unwrap_or(false);
    Ok(fh != opt.feed_helper)
}

pub fn feeder_addon(g: &Game, opt: &Options) -> &'static str {
    if !is_n(&g.bitness, 64) {
        return FEEDER_ADDON32;
    }
    if opt.feed_helper {
        FEEDER_HELPER64
    } else {
        FEEDER_ADDON64
    }
}

// --------------------------------------------------------- the record readers

/// The install record already in this folder, ours or an older release's.
/// A file another program could write (#69): JSONDecodeError and OSError
/// move on to the next name; a UnicodeDecodeError escapes, as in Python.
pub fn previous_manifest(root: &str) -> PyResult<Option<J>> {
    let mut names = vec![MANIFEST];
    names.extend(LEGACY_MANIFESTS);
    for name in names {
        let p = join(root, name);
        if !is_file(&p) {
            continue;
        }
        // FIXED (record-shape): a record that is not UTF-8, nests past the
        // parser's limit or is not a dict is no record; core/ let the first
        // two escape and handed the third to callers that read it as a dict.
        // core/ does the same since 3.0 (_previous_manifest), so no proof.
        let Ok(text) = dlss5_core::py::os::read_text_py(Path::new(&p)) else { continue };
        match pyjson::loads_py(&text) {
            // json "null" is None: no record, and no legacy name either
            Ok(J::Null) => return Ok(None),
            Ok(v @ J::Dict(_)) => return Ok(Some(v)),
            Ok(_) => continue,
            Err(_) => continue,
        }
    }
    Ok(None)
}

/// Which route is recorded as installed here, if any. A record holding
/// only a rolled-back install's reason is no route (gate 2.0.7).
pub fn previous_route(root: &str) -> PyResult<Option<J>> {
    let Some(data) = previous_manifest(root)? else { return Ok(None) };
    let empty = J::List(vec![]);
    let notes = or(get(&data, "notes")?, &empty);
    if py_in(dlss5_net::net::ROLLED_BACK_NOTE, notes)? {
        let files = match get(&data, "files")? {
            Some(f) if f.truthy() => true,
            _ => get(&data, "dosyalar")?.map(|v| v.truthy()).unwrap_or(false),
        };
        if !files {
            return Ok(None);
        }
    }
    // v1.0-v1.2 wrote no route at all; everything then was the feeder.
    let feeder = js(FEEDER);
    Ok(Some(or(get(&data, "path")?, &feeder).clone()))
}

fn record_files(data: &J) -> PyResult<Vec<J>> {
    let empty = J::List(vec![]);
    let f = get(data, "files")?;
    let files = match f {
        Some(v) if v.truthy() => v.clone(),
        _ => or(get(data, "dosyalar")?, &empty).clone(),
    };
    pyjson::iter_j(&files)
}

/// Relative paths an earlier install of ours wrote here, never a backup.
/// Sorted (a set in Python; its order is not observable).
pub fn previously_ours(root: &str) -> PyResult<Vec<String>> {
    let empty = J::Dict(Dict::new());
    let man = previous_manifest(root)?;
    let data = or(man.as_ref(), &empty);
    let mut out: Vec<String> = Vec::new();
    let suf = backup_suffixes();
    for f in record_files(data)? {
        let f = jstr(&f).replace('\\', "/");
        if ends_any(&f, &suf) {
            continue;
        }
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out.sort();
    Ok(out)
}

fn man_value(m: &Option<J>) -> serde_json::Value {
    m.as_ref().map(pyjson::to_serde).unwrap_or(serde_json::Value::Null)
}

/// Files in the folder that belong to another DLSS/NGX hook. `path` is the
/// route looked at: the standalone route's own nvngx.dll is part of it.
pub fn other_ngx_hooks(root: &str, path: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let Ok(entries) = pyfs::scandir_files(root) else { return found };
    // {lower: name}, insertion order, a later duplicate overwriting
    let mut names: Vec<(String, String)> = Vec::new();
    for (n, f) in entries {
        if !f {
            continue;
        }
        let low = n.to_lowercase();
        if let Some(slot) = names.iter_mut().find(|(l, _)| *l == low) {
            slot.1 = n;
        } else {
            names.push((low, n));
        }
    }
    // Frame generation files the person added through this tool (#370) are
    // on its own record.
    if let Ok(man) = previous_manifest(root) {
        if let Ok((_, files)) = dlss5_ownfg::recorded(&man_value(&man)) {
            for n in files {
                let low = n.to_lowercase();
                names.retain(|(l, _)| *l != low);
            }
        }
    }
    let mut mine: Vec<String> =
        if path == UPLIFT { sources::UPLIFT_ADDONS.iter().map(|n| n.to_lowercase()).collect() } else { vec![] };
    if path == AMD {
        mine.push(dlss5_amdnr::ADDON64.to_lowercase());
        mine.push(dlss5_amdnr::ADDON32.to_lowercase());
    }
    // ...nor on another route while they are still on our record (gate 2.1.0)
    if let Ok(prev) = previously_ours(root) {
        for x in prev {
            let n = pp::name(&x);
            if sources::UPLIFT_ADDONS.contains(&n.as_str()) || n == dlss5_amdnr::ADDON64 || n == dlss5_amdnr::ADDON32 {
                mine.push(n.to_lowercase());
            }
        }
    }
    let lookup = |low: &str| names.iter().find(|(l, _)| l == low).map(|(_, n)| n.clone());
    for n in OTHER_NGX_HOOKS {
        let low = n.to_lowercase();
        if path == STANDALONE && low == STANDALONE_BRIDGE.to_lowercase() {
            continue;
        }
        if mine.contains(&low) {
            continue;
        }
        if let Some(orig) = lookup(&low) {
            found.push(orig);
        }
    }
    // A ReShade add-on we did not write is loaded by ReShade regardless.
    let mut ours: Vec<String> = [
        "dlss5-feed.addon64",
        "dlss5-bridge.addon64",
        RENODX,
        RENODX_SF,
        UPSTREAM_ADDON,
        STANDALONE_ADDON,
        "rtx40mfg-ui.addon64",
        FEEDER_ADDON32,
        FEEDER_HELPER64,
        dlss5_probe::ADDON64,
        dlss5_probe::ADDON32,
    ]
    .iter()
    .map(|s| s.to_lowercase())
    .collect();
    ours.extend(mine);
    for (low, orig) in &names {
        if ends_any(low, &[".addon64", ".addon32", ".addon"]) && !ours.contains(low) {
            found.push(orig.clone());
        }
    }
    // counted twice read "dlssnr-companion.addon64, ..., dlssnr-companion.addon64" (#190)
    let mut out: Vec<String> = Vec::new();
    for f in found {
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// One sentence, or "" when the folder is clean.
pub fn hook_warning(root: &str, path: &str) -> String {
    let found: Vec<String> = if path == OPTI {
        other_ngx_hooks(root, "")
            .into_iter()
            .filter(|n| n.to_lowercase() != "optiscaler.ini" && n.to_lowercase() != "nvngx.dll_dlssnr.dll")
            .collect()
    } else if path == AMD {
        // The amd route's OptiScaler.ini, on our record, is its own.
        let mine: Vec<String> =
            previously_ours(root).unwrap_or_default().iter().map(|x| pp::name(x).to_lowercase()).collect();
        other_ngx_hooks(root, path)
            .into_iter()
            .filter(|n| !(n.to_lowercase() == "optiscaler.ini" && mine.contains(&n.to_lowercase())))
            .collect()
    } else {
        other_ngx_hooks(root, path)
    };
    // The foveated route's own CheekyFoveatedDLSS, on our record, is the
    // install itself - or, on a switch to another route, what the
    // previous-route uninstall takes out first.
    let cheeky = if is_foveated_record(root).unwrap_or(false) {
        String::new()
    } else {
        dlss5_core::pe::cheeky_warning(Path::new(&pp::pathlib_str(root)))
    };
    if found.is_empty() {
        return cheeky;
    }
    let shown: Vec<&str> = found.iter().take(5).map(|s| s.as_str()).collect();
    format!(
        "another DLSS hook is already in this folder ({}{}). Two things rewriting the \
same NGX calls means flicker, greyed-out frame-gen multipliers \
or nothing happening. If it misbehaves, remove that mod (or \
uninstall this) and try one at a time.{}",
        shown.join(", "),
        if found.len() > 5 { ", ..." } else { "" },
        if cheeky.is_empty() { String::new() } else { format!(" {cheeky}") }
    )
}

/// A highlight-protect dial as recorded: a whole number 0-100, or -1.
pub fn hp_dial(v: Option<&J>) -> i64 {
    match v {
        Some(J::Int(i)) => i.to_i64().filter(|n| (0..=100).contains(n)).unwrap_or(-1),
        _ => -1,
    }
}

pub const VR_HEADSET_NOTE: &str = "VR headset mode: no proxy DLL beside the game - ReShade reaches it only through its OpenXR layer, the recipe that reached the headset in iRacing under VDXR/SteamVR (#81). The window on the monitor gets no ReShade, and the DLSS 5 pass does not run on the headset image with ReShade's OpenXR layer.";

/// VR headset mode (faisalkindi #81): ReShade through its OpenXR layer and
/// no proxy DLL. `g` as via_dxvk() leaves it.
pub fn headset_only(g: &Game, opt: &Options) -> bool {
    opt.vr_headset
        && opt.vr
        && opt.path != OPTI
        && opt.path != ROUTE_REMIX
        && opt.path != AMD
        && is_n(&g.bitness, 64)
        && !is(&g.api, "Vulkan")
}

// Mod managers (3.0): an install into a manager's own folder never reaches
// the game; one into a game a manager runs gets a sentence.
pub const MO2_INI: &str = "ModOrganizer.ini";
pub const VORTEX_STAGING: &str = "__folder_managed_by_vortex";
pub const MO2_REFUSAL: &str = "This folder is inside a Mod Organizer 2 instance ({inst}), not the game's own folder - nothing was changed. Pick the game's real install folder: the proxy DLL and the add-ons have to sit beside the real exe.";
pub const VORTEX_REFUSAL: &str = "This folder is Vortex's mod staging folder, not the game's own folder - nothing was changed. Pick the game's real install folder.";
pub const MO2_WARNING: &str = "Mod Organizer 2 manages this game ({inst}): keep starting it from MO2. These files go into the real game folder, which MO2's virtual folder shows through; a mod in MO2 that brings its own {names} would cover them.";
pub const VORTEX_WARNING: &str = "Vortex deploys mods into this folder ({file}): these files are not Vortex's. If it asks about files it did not place, leave them; a Vortex purge removes only its own links.";
const MM_UP: usize = 4;
const MM_INI_MAX: u64 = 1024 * 1024;

fn ancestors(root: &str, up: usize) -> Vec<String> {
    let mut out = vec![pp::pathlib_str(root)];
    for _ in 0..up {
        let last = out.last().cloned().unwrap_or_default();
        let p = pp::parent(&last);
        if p == last {
            break;
        }
        out.push(p);
    }
    out
}

fn mo2_instance(root: &str) -> Option<String> {
    ancestors(root, MM_UP).into_iter().find_map(|a| {
        let n = pp::name(&a).to_lowercase();
        let parent = pp::parent(&a);
        ((n == "mods" || n == "overwrite") && Path::new(&pp::pjoin(&parent, MO2_INI)).is_file()).then_some(parent)
    })
}

/// Why an install into this folder stops before its first write, or "".
pub fn mod_manager_refusal(root: &str) -> String {
    if let Some(inst) = mo2_instance(root) {
        return MO2_REFUSAL.replace("{inst}", &inst);
    }
    if ancestors(root, 2).iter().any(|a| Path::new(&pp::pjoin(a, VORTEX_STAGING)).is_file()) {
        return VORTEX_REFUSAL.to_string();
    }
    String::new()
}

fn mo2_game_path(ini: &str) -> String {
    let Ok(m) = std::fs::metadata(ini) else { return String::new() };
    if !m.is_file() || m.len() > MM_INI_MAX {
        return String::new();
    }
    let Ok(b) = std::fs::read(ini) else { return String::new() };
    let text = String::from_utf8_lossy(&b).into_owned();
    for line in dlss5_core::py::splitlines(&text) {
        let Some((k, v)) = line.split_once('=') else { continue };
        if dlss5_core::py::strip(k).to_lowercase() == "gamepath" {
            let mut v = dlss5_core::py::strip(v).to_string();
            if v.starts_with("@ByteArray(") && v.ends_with(')') {
                v = v["@ByteArray(".len()..v.len() - 1].to_string();
            }
            return dlss5_core::py::strip(&v.replace("\\\\", "\\")).to_string();
        }
    }
    String::new()
}

/// One sentence when Mod Organizer 2 (a global instance) or Vortex manages
/// this game, or "".
pub fn mod_manager_warning(root: &str, names: &[String]) -> String {
    let root = pp::pathlib_str(root);
    let want = pp::normcase(&root).trim_end_matches(['\\', '/']).to_string();
    if let Some(lad) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        let base = pp::pjoin(&pp::pathlib_str(&lad.to_string_lossy()), "ModOrganizer");
        let mut insts: Vec<String> = std::fs::read_dir(&base)
            .map(|rd| {
                rd.flatten()
                    .map(|e| pp::pjoin(&e.path().to_string_lossy(), MO2_INI))
                    .filter(|p| Path::new(p).is_file())
                    .collect()
            })
            .unwrap_or_default();
        insts.sort();
        for ini in insts.iter().take(32) {
            let gp = mo2_game_path(ini);
            if gp.is_empty() {
                continue;
            }
            let gp = pp::normcase(&gp).trim_end_matches(['\\', '/']).to_string();
            if want == gp || want.starts_with(&format!("{gp}\\")) {
                let shown: Vec<&str> = names.iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect();
                let shown = if shown.is_empty() { "proxy DLL".to_string() } else { shown.join(", ") };
                return MO2_WARNING.replace("{inst}", &pp::parent(ini)).replace("{names}", &shown);
            }
        }
    }
    for (i, d) in [root.clone(), pp::pjoin(&root, "Data")].iter().enumerate() {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        let mut hit: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| {
                let l = n.to_lowercase();
                l.starts_with("vortex.deployment") && l.ends_with(".json")
            })
            .collect();
        hit.sort();
        if let Some(h) = hit.first() {
            let rel = if i == 0 { h.clone() } else { format!("Data\\{h}") };
            return VORTEX_WARNING.replace("{file}", &rel);
        }
    }
    String::new()
}

/// The file names in the install folder this install writes as a loader,
/// where CheekyFoveatedDLSS's loaders or its dxgi2.dll chain must not be.
pub fn cheeky_names(g: &Game, opt: &Options) -> PyResult<Vec<String>> {
    if opt.path == ROUTE_REMIX {
        return Ok(vec![]);
    }
    let root = g.install_dir();
    if opt.path == FOVEATED {
        // Its own loader names: a Cheeky loader of ours (the record says
        // foveated) is overwritten, one put there by hand stops the install.
        let ours: Vec<String> = if is_foveated_record(&root)? {
            previously_ours(&root)?.iter().map(|x| pp::name(x).to_lowercase()).collect()
        } else {
            vec![]
        };
        return Ok(pe::CHEEKY_LOADERS
            .iter()
            .chain(std::iter::once(&pe::CHEEKY_CHAIN))
            .filter(|n| !ours.contains(&n.to_lowercase()))
            .map(|n| n.to_string())
            .collect());
    }
    let mut names = if opt.path == OPTI {
        let mut v = vec![crate::preview::opti_proxy_for(&root, opt)?];
        v.extend(dlss5_ownfg::dests(&opt.own_fg));
        v
    } else if opt.path == AMD {
        vec!["dxgi.dll".to_string()]
    } else if headset_only(&via_dxvk(g, opt), opt) {
        vec![]
    } else {
        vec![proxy_name(&via_dxvk(g, opt).api, &opt.reshade_proxy)]
    };
    if opt.mfg {
        names.push("version.dll".into());
    }
    if is_foveated_record(&root)? {
        // Switching away from a foveated install: its Cheeky loader is ours,
        // and the previous-route uninstall takes it out before these go in.
        let ours: Vec<String> = previously_ours(&root)?.iter().map(|x| pp::name(x).to_lowercase()).collect();
        names.retain(|n| !ours.contains(&n.to_lowercase()));
    }
    Ok(names)
}

/// Why an install stops on a game that ships DLSS 5 itself, or "": the
/// person is asked first (dlss.BUILT_IN_NR_CONFIRM) and
/// opt.confirm_builtin_nr carries the answer.
pub fn builtin_nr_refusal(g: &Game, opt: &Options) -> String {
    if opt.confirm_builtin_nr {
        return String::new();
    }
    // A folder this tool already installed into was asked (or predates the
    // question): an update or a repair does not ask again.
    if matches!(previous_manifest(&g.install_dir()), Ok(Some(J::Dict(_)))) {
        return String::new();
    }
    let files = match dlss5_dlss::built_in_nr(&g.install_dir(), &g.folder, None) {
        Ok(f) if !f.is_empty() => f,
        _ => return String::new(),
    };
    let shown: Vec<&str> = files.iter().take(3).map(|s| s.as_str()).collect();
    format!(
        "This game has DLSS 5 built in ({}). Turn it on in the game's graphics settings - nothing was changed. \
To put the mod on top anyway, confirm it when the tool asks.",
        shown.join(", ")
    )
}

/// (route, filename) of every add-on that must not sit beside `keep`.
pub fn foreign_addons(keep: &str) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    for (r, names) in route_addons() {
        if r != keep {
            for n in names {
                out.push((r, n));
            }
        }
    }
    // renodx-dlss5 is shared by native/bridge/feeder; beside these it hooks twice.
    if [ROUTE_RENODX, UPSTREAM, STANDALONE, ROUTE_REMIX, UPLIFT, AMD, FOVEATED].contains(&keep) {
        out.push((NATIVE, RENODX));
    }
    out
}

/// A LumeniteFX (or with `marker`, a VORT) the person installed themselves
/// anywhere under reshade-shaders, or None. A copy on our record is not.
pub fn foreign_lumenite(root: &str, preinstalled: &[String], marker: &str) -> Option<String> {
    let base = join(root, "reshade-shaders");
    let mut hits = pyfs::rglob_name(&base, marker);
    hits.sort_by_key(|a| pp::path_key(a));
    let ours: Vec<String> = preinstalled.iter().map(|p| pp::pathlib_str(p).replace('\\', "/").to_lowercase()).collect();
    let shaders = join(root, SHADERS);
    for h in hits {
        let rel = h[root.len()..].trim_start_matches('\\').replace('\\', "/").to_lowercase();
        if ours.contains(&rel) {
            continue;
        }
        let parent = pp::parent(&h);
        let same = pp::eq(&parent, &shaders);
        if same && preinstalled.is_empty() {
            // Same place we would write to, and no record of ours: theirs.
            return Some(h);
        }
        if !same {
            return Some(h);
        }
    }
    None
}


/// The motion-vector provider an update keeps: the preset's, when the
/// person switched it in the feeder's own menu, else the recorded one.
pub fn carried_provider(root: &str, data: &J) -> PyResult<PyInt> {
    let rec = get(data, "provider")?;
    let three = PyInt::from_i64(3);
    let rec = match rec {
        Some(v @ (J::Int(_) | J::Bool(_) | J::Str(_))) => {
            let s = jstr(v);
            if chars::isdigit(&s) {
                match v {
                    // FIXED (carried-provider, MEDIUM): a superscript two
                    // passes isdigit() and int() refused it, so "update all"
                    // broke for that game; one int() cannot read is the default.
                    J::Str(x) => PyInt::parse_str(x).unwrap_or_else(|_| three.clone()),
                    other => other.to_int().map_err(|c| PyErr::new(c, ""))?,
                }
            } else {
                three
            }
        }
        _ => three,
    };
    let now = dlss5_reshade_ini::provider_in_preset(Path::new(root)).ok().flatten();
    if let Some(n) = now {
        let known = dlss5_reshade_ini::PROVIDERS.iter().any(|p| n.cmp_i64(p.0) == std::cmp::Ordering::Equal);
        if known && n != rec {
            return Ok(n);
        }
    }
    Ok(rec)
}

fn jbool(d: &J, k: &str, default: bool) -> PyResult<bool> {
    Ok(get(d, k)?.map(|v| v.truthy()).unwrap_or(default))
}

fn jstr_or_empty(d: &J, k: &str) -> PyResult<String> {
    let e = js("");
    Ok(jstr(or(get(d, k)?, &e)))
}

fn jdict(d: &J, k: &str) -> PyResult<J> {
    let e = J::Dict(Dict::new());
    let v = or(get(d, k)?, &e);
    let cls_of = |c: &str| {
        let msg = match c {
            "TypeError" => format!("'{}' object is not iterable", v.type_name()),
            _ => "dictionary update sequence element #0 has length 1; 2 is required".to_string(),
        };
        PyErr::new(c, msg)
    };
    v.to_dict().map(J::Dict).map_err(cls_of)
}

/// Rebuild the choices an earlier install was made with ("update"): the
/// same route, provider, dials and add-on family; versions are not pinned.
pub fn options_from_manifest(root: &str) -> PyResult<Option<Options>> {
    let Some(data) = previous_manifest(root)? else { return Ok(None) };
    options_from_data(root, &data)
}

/// options_from_manifest() over a record already read: the folder's own,
/// or the copy remember_working() kept of the one that worked.
pub fn options_from_data(root: &str, data: &J) -> PyResult<Option<Options>> {
    let data = data.clone();
    if !data.truthy() {
        return Ok(None);
    }
    let feeder = js(FEEDER);
    let pathj = or(get(&data, "path")?, &feeder).clone();
    let routes = [NATIVE, BRIDGE, FEEDER, OPTI, ROUTE_RENODX, UPSTREAM, STANDALONE, ROUTE_REMIX, UPLIFT, AMD, FOVEATED];
    if !in_strs(&pathj, &routes) {
        return Ok(None);
    }
    let path = jstr(&pathj);
    let upscaler = jstr_or_empty(&data, "upscaler")?;
    let mut o = Options { upscaler: upscaler.clone(), ..Default::default() };
    // 0 is a provider, not "unset"; a switch in feeder 2.0.0's menu lives in the preset (2.1.1)
    o.provider = carried_provider(root, &data)?;
    o.feed = jdict(&data, "feed_cfg")?;
    o.nr = jdict(&data, "nr")?;
    o.fg = jbool(&data, "fg", false)?;
    o.mfg = jbool(&data, "mfg", false)?;
    o.vr = jbool(&data, "vr", false)?;
    o.path = path.clone();
    o.keep_game_dlss = jbool(&data, "keep_game_dlss", true)?;
    o.feeder_prerelease = jbool(&data, "feeder_prerelease", false)?;
    o.feeder_tag = jstr_or_empty(&data, "feeder_tag")?;
    o.feed_helper = jbool(&data, "feed_helper", false)?;
    o.native_dlss = [NATIVE, UPSTREAM].contains(&path.as_str())
        || (path == OPTI && upscaler.is_empty())
        || jbool(&data, "native_dlss", false)?;
    let proxy_j = get(&data, "proxy")?.cloned();
    if path == OPTI {
        o.opti_proxy = match &proxy_j {
            // FIXED (carried-proxy): only a bare file name is carried; a
            // number or a path in a hand-edited record is no choice (the
            // install picks the proxy itself). core/ carried it unchanged
            // and it failed later as a file name.
            Some(J::Str(s)) if !s.is_empty() && !s.contains(['/', '\\', ':']) => s.clone(),
            _ => String::new(),
        };
        o.opti_build = jstr_or_empty(&data, "opti_build")?;
        // A set the person pressed 'forget them' on reads as none (gate 2.0.7).
        let rec = dlss5_ownfg::recorded(&pyjson::to_serde(&data))?.0;
        if dlss5_ownfg::recipe(&rec).is_some() && !dlss5_ownfg::forgotten(&rec) {
            o.own_fg = rec;
        }
    }
    let empty = J::Dict(Dict::new());
    let comp = or(get(&data, "components")?, &empty).clone();
    o.remix_swap = get(&comp, "remix_runtime")?.map(|v| v.truthy()).unwrap_or(false);
    let e = js("");
    o.dlssd = jstr(or(get(&comp, "dlssd")?, &e));
    o.dxvk = jbool(&data, "dxvk", false)? && [NATIVE, BRIDGE, FEEDER].contains(&path.as_str());
    // ...except dxgi.dll on a DirectX 9 game: the default before 2.1.0 (#77 #171).
    if path != OPTI && path != ROUTE_REMIX && path != FOVEATED {
        let proxy = jstr_or_empty(&data, "proxy")?;
        if RESHADE_PROXIES.contains(&proxy.as_str()) {
            let api = jstr_or_empty(&data, "api")?;
            if !((api == "DX9" || api == "DX8") && proxy == "dxgi.dll") {
                o.reshade_proxy = proxy;
            }
        }
    }
    o.gpu_pref = jbool(&data, "gpu_pref_on", true)?;
    // 3.0: a file of the person's own that is gone is not carried - the
    // update then fetches the component like any other.
    let mut ownd = Dict::new();
    if let Some(J::Dict(od)) = get(&data, "own_files")? {
        for (k, v) in &od.0 {
            if let (J::Str(ks), J::Str(vs)) = (k, v) {
                if OWN_KINDS.contains(&ks.as_str()) && pyfs::is_file(&pp::pathlib_str(vs)).unwrap_or(false) {
                    ownd.set(k.clone(), v.clone());
                }
            }
        }
    }
    o.own_files = J::Dict(ownd);
    o.hud_untouched = jbool(&data, "hud_untouched", false)?;
    o.look = match get(&data, "look")? {
        Some(J::Dict(d)) => J::Dict(d.clone()),
        _ => J::Dict(Dict::new()),
    };
    o.nr_off = jbool(&data, "nr_off", false)?;
    o.crash_guard = jbool(&data, "crash_guard", false)?;
    // a record from before 3.0 has no key: the update brings the probe
    o.probe = jbool(&data, "probe", true)?;
    o.vr_headset = jbool(&data, "vr_headset", false)?;
    o.fps_cap = fps_cap_value(get(&data, "fps_cap")?);
    o.confirm_builtin_nr = jbool(&data, "confirm_builtin_nr", false)?;
    o.highlight_protect = jbool(&data, "highlight_protect", false)?;
    o.highlight_strength = hp_dial(get(&data, "highlight_strength")?);
    o.highlight_threshold = hp_dial(get(&data, "highlight_threshold")?);
    o.fov = match get(&data, "fov")? {
        Some(J::Dict(d)) if path == FOVEATED => J::Dict(d.clone()),
        _ => J::Dict(Dict::new()),
    };
    Ok(Some(o))
}

pub const FPS_CAP_MAX: i64 = 1000;

/// A frame cap from a record or a setting: a whole number of frames per
/// second, 1-1000, else 0 (off). The record is a file anybody can edit.
pub fn fps_cap_value(v: Option<&J>) -> i64 {
    match v {
        Some(J::Int(i)) => match i.to_i64() {
            Some(n) if n > 0 && n <= FPS_CAP_MAX => n,
            _ => 0,
        },
        _ => 0,
    }
}

/// "Done" must not be said when the record could not be saved (gate 2.0.7).
pub fn finish_record_text(rep: &Report) -> String {
    let mut head = String::from("n");
    head.push_str(&NO_RECORD_HEAD[1..]);
    format!("{RECORD_LOST_HEAD}{head}{}", no_record_text(rep))
}

pub fn record_lost(warnings: &[J]) -> bool {
    warnings.iter().any(|w| jstr(w).starts_with(RECORD_LOST_HEAD))
}

/// What a failed install without a record left, and how to undo it by hand.
pub fn no_record_text(rep: &Report) -> String {
    let backups = backup_suffixes();
    let ours: Vec<&str> = rep.written.iter().filter(|n| !ends_any(n, &backups)).map(|s| s.as_str()).collect();
    let kept: Vec<&str> = rep.written.iter().filter(|n| n.ends_with(BACKUP_SUFFIX)).map(|s| s.as_str()).collect();
    let mut out: Vec<String> = Vec::new();
    if !ours.is_empty() {
        out.push(format!("Delete what it wrote: {}.", ours.join(", ")));
    }
    if !kept.is_empty() {
        out.push(format!(
            "Then rename the backups it made of the game's own files, \
taking '{BACKUP_SUFFIX}' off the end: {}.",
            kept.join(", ")
        ));
    }
    if !rep.sidelined.is_empty() {
        out.push(format!(
            "It also renamed {} by adding \
'{SIDELINE_SUFFIX}' - rename {} back.",
            rep.sidelined.join(", "),
            if rep.sidelined.len() > 1 { "them" } else { "it" }
        ));
    }
    if let J::Dict(d) = &rep.remix {
        if d.get_str("conf").map(|v| v.truthy()).unwrap_or(false) {
            let key = d.get_str("key").map(jstr).unwrap_or_else(|| "None".into());
            out.push(format!(
                "It added the line '{key} = True' to \
{} - take that one line out.",
                jstr(d.get_str("conf").unwrap())
            ));
        }
    }
    for note in &rep.notes {
        if note.starts_with("registered ReShade as a Vulkan layer") {
            out.push(
                "It also registered ReShade as a Vulkan layer for this \
Windows user, which loads into every Vulkan application."
                    .into(),
            );
        } else if note.starts_with("registered ReShade as an OpenXR layer") {
            out.push(
                "It also registered ReShade as an OpenXR layer for this \
Windows user, which loads into every OpenXR application."
                    .into(),
            );
        }
    }
    if out.is_empty() {
        out.push(
            "It may have changed a setting of RTX Remix or of the \
emulator, and wrote no file into the game folder."
                .into(),
        );
    }
    out.join(" ")
}

/// What an install did; the manifest and the result card are made of it.
#[derive(Clone, Debug)]
pub struct Report {
    pub written: Vec<String>,
    pub skipped: Vec<String>,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    pub components: J,
    pub preinstalled: Vec<String>,
    pub sidelined: Vec<String>,
    /// REMIX route: {"conf", "key", "trex", "flavour"}
    pub remix: J,
    pub gpu_pref: Option<J>,
    /// FOVEATED route: {"loader", "ini"} - the loader's name and the
    /// SHA-256 of the ini as we wrote it.
    pub foveated: J,
}

impl Default for Report {
    fn default() -> Self {
        Report {
            written: vec![],
            skipped: vec![],
            notes: vec![],
            warnings: vec![],
            components: J::Dict(Dict::new()),
            preinstalled: vec![],
            sidelined: vec![],
            remix: J::Dict(Dict::new()),
            gpu_pref: None,
            foveated: J::Dict(Dict::new()),
        }
    }
}

/// re.split(r"\n\s*\n", text)
fn split_paras(text: &str) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\n' {
            let mut j = i + 1;
            let mut last = None;
            while j < c.len() && py::isspace(c[j]) {
                if c[j] == '\n' {
                    last = Some(j);
                }
                j += 1;
            }
            if let Some(k) = last {
                out.push(c[start..i].iter().collect());
                start = k + 1;
                i = k + 1;
                continue;
            }
        }
        i += 1;
    }
    out.push(c[start..].iter().collect());
    out
}

/// One line that says why an install stopped; the rollback sentence that
/// opens the message is skipped (gate 2.0.7).
pub fn cause_of(text: &str, cls: &str) -> String {
    let text = py::strip(text);
    if text.is_empty() {
        return cls.into();
    }
    let paras: Vec<String> =
        split_paras(text).iter().map(|p| py::strip(p).to_string()).filter(|p| !p.is_empty()).collect();
    if paras.len() > 1 && ROLLBACK_HEADS.iter().any(|h| paras[0].starts_with(h)) {
        let lines: Vec<&str> = py::splitlines(&paras[1]).into_iter().map(py::strip).filter(|l| !l.is_empty()).collect();
        return lines.join(" ");
    }
    py::splitlines(&paras[0])[0].to_string()
}

/// \d+ runs, Unicode decimals as Python's re reads them.
fn digit_runs(s: &str) -> Vec<PyInt> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        if let Some(d) = chars::decimal(c) {
            cur.push(char::from_digit(d, 10).unwrap());
        } else if !cur.is_empty() {
            out.push(PyInt::parse_str(&cur).unwrap());
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.push(PyInt::parse_str(&cur).unwrap());
    }
    out
}

/// (310, 10, 0) from "310.10.0.0" - trailing zeroes dropped; numbers, not text.
pub fn ver(s: &str) -> Vec<PyInt> {
    let mut parts = digit_runs(s);
    while parts.len() > 1 && parts.last().map(|p| p.is_zero()).unwrap_or(false) {
        parts.pop();
    }
    parts
}

/// "310.2.1 -> 310.9.1 (NVIDIA SDK)", or the build alone when nothing moved.
pub fn swapped(was: &str, label: &str) -> String {
    let lead: String = label.chars().take_while(|c| *c == '.' || chars::decimal(*c).is_some()).collect();
    if was.is_empty() || (!lead.is_empty() && ver(was) == ver(&lead)) {
        label.into()
    } else {
        format!("{was} -> {label}")
    }
}

/// (ok, why not) - is this really a 64-bit Windows DLL of a sane size?
/// Runs before anything overwrites a runtime the game needs to start.
pub fn is_win64_dll(p: &str, least: u64) -> (bool, String) {
    let size = match pyfs::stat_raw(p) {
        Ok((_, s)) => s,
        Err(e) => return (false, format!("the download could not be read ({})", e.msg)),
    };
    if size < least {
        return (
            false,
            format!(
                "the download is only {size} bytes, which is not a \
runtime - usually an error page from the download \
server, or a connection that was cut"
            ),
        );
    }
    use std::io::{Read, Seek, SeekFrom};
    let not_bin = || (false, "the download is not a Windows binary at all".to_string());
    let mut f = match std::fs::File::open(p) {
        Ok(f) => f,
        Err(e) => return (false, format!("the download could not be read ({})", pyfs::crt_err(&e, p).msg)),
    };
    let mut head = Vec::new();
    if let Err(e) = (&mut f).take(0x40).read_to_end(&mut head) {
        return (false, format!("the download could not be read ({})", PyErr::io(&e, None).msg));
    }
    if head.len() < 0x40 || &head[..2] != b"MZ" {
        return not_bin();
    }
    let off = u32::from_le_bytes([head[0x3C], head[0x3D], head[0x3E], head[0x3F]]);
    let _ = f.seek(SeekFrom::Start(off as u64));
    let mut sig = Vec::new();
    let _ = (&mut f).take(6).read_to_end(&mut sig);
    if sig.len() != 6 || &sig[..4] != b"PE\0\0" {
        return not_bin();
    }
    if u16::from_le_bytes([sig[4], sig[5]]) != 0x8664 {
        return (false, "the download is not an x64 binary".into());
    }
    (true, String::new())
}

/// OptiScaler running DLSS in place of the game's FSR/XeSS: the game ships
/// no nvngx_dlss.dll, so the route has to bring one.
pub fn opti_needs_dlss(opt: &Options) -> bool {
    opt.path == OPTI && !opt.upscaler.is_empty() && !opt.native_dlss
}

/// Said before and after an install going in front of a launcher (#191).
pub fn launcher_warning(g: &Game) -> String {
    let Some(exe) = exe_path(g) else { return String::new() };
    if !pe::launcher_like(&exe) {
        return String::new();
    }
    // `or None`: an empty list would skip the walk that finds the real exe
    let cands: Vec<PathBuf> = g.candidates.iter().map(PathBuf::from).collect();
    let real = pe::real_exe_for(&exe, if cands.is_empty() { None } else { Some(&cands) });
    let name = py::name(&exe);
    format!(
        "{name} looks like a launcher, not the game. A launcher \
starts the game as a separate program, and nothing installed \
beside it is loaded by the game.{}",
        match real {
            Some(r) => format!(
                " {} in this folder looks like the one that draws: \
pick it in the game's details and install again.",
                py::name(&r)
            ),
            None => " Find the executable the game itself runs from - it is \
usually under a Binaries or Bin folder - and install \
there."
                .to_string(),
        }
    )
}

// --------------------------------------------------------------------- remix

/// The game's `.trex` folder, looked for beside the executable first.
pub fn remix_runtime(g: &Game) -> Option<String> {
    dlss5_remix::find_runtime(Path::new(&g.install_dir()))
        .or_else(|| dlss5_remix::find_runtime(Path::new(&g.folder)))
        .map(|p| p.to_string_lossy().into_owned())
}

/// (.trex folder, fork flavour, are we replacing the runtime?)
pub fn remix_state(g: &Game, opt: &Options) -> (Option<String>, &'static str, bool) {
    let Some(trex) = remix_runtime(g) else { return (None, "", false) };
    let flavour = dlss5_remix::runtime_flavour(Path::new(&trex));
    if !opt.remix_swap {
        return (Some(trex), flavour, false);
    }
    // One we put there is ours to renew; a mod's own with the pass never is.
    let swap = flavour.is_empty() || remix_runtime_is_ours(g, &trex);
    (Some(trex), flavour, swap)
}

/// [size, mtime_ns]: cheap, and enough to see a file replaced.
pub fn runtime_stamp(p: &str) -> Option<(u64, i128)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?;
    let ns = match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    };
    Some((m.len(), ns))
}

pub fn remix_swap_record(g: &Game) -> J {
    let empty = J::Dict(Dict::new());
    let r = (|| -> PyResult<J> {
        let man = previous_manifest(&g.install_dir())?;
        let prev = or(man.as_ref(), &empty).clone();
        let comp = or(get(&prev, "components")?, &empty).clone();
        Ok(if get(&comp, "remix_runtime")?.map(|v| v.truthy()).unwrap_or(false) { comp } else { empty.clone() })
    })();
    r.unwrap_or(empty)
}

pub fn remix_runtime_is_ours(g: &Game, trex: &str) -> bool {
    if !remix_swap_record(g).truthy() {
        return false;
    }
    !remix_runtime_replaced(g, trex)
}

/// We swapped it once, and the mod has put its own runtime there since -
/// by size alone (the time moves without the file changing).
pub fn remix_runtime_replaced(g: &Game, trex: &str) -> bool {
    let rec = remix_swap_record(g);
    let want = match &rec {
        J::Dict(d) => d.get_str("remix_runtime_stamp").cloned(),
        _ => None,
    };
    let w0 = match &want {
        Some(J::List(l)) if !l.is_empty() => match &l[0] {
            J::Int(i) => i.clone(),
            J::Bool(b) => PyInt::from_i64(*b as i64),
            _ => return false,
        },
        _ => return false,
    };
    match runtime_stamp(&join(trex, dlss5_remix::RUNTIME_DLL)) {
        Some((size, _)) => w0.cmp_i64(size as i64) != std::cmp::Ordering::Equal,
        None => false,
    }
}

// ---------------------------------------------------------------------- plan

fn opti_build_label(build: &str) -> String {
    let l = dlss5_optiscaler::build_label(build).or_else(|| dlss5_optiscaler::build_label("")).unwrap_or("");
    l.split("  -  ").next().unwrap_or("").to_string()
}

fn first_paren(s: &str) -> String {
    s.split(" (").next().unwrap_or("").to_string()
}

fn mfg_steps_apply(g: &Game, root: &str) -> PyResult<bool> {
    let sm = gpu_detect().1;
    let api = jstr(&g.api);
    if !dlss5_mfg::applies(sm, &api, root, Some(&g.folder))?.0 {
        return Ok(false);
    }
    let taken: Vec<String> =
        if dlss5_reengine::detected(Path::new(root)) { vec![dlss5_refw::DINPUT8.to_string()] } else { vec![] };
    if dlss5_mfg::loader_name(g.exe.as_deref(), &taken, Some(root), &[])?.is_some() {
        return Ok(true);
    }
    Ok(dlss5_mfg::existing_plugins(root)?.is_some())
}

/// The steps for this game on the selected path.
pub fn plan(g: &Game, opt: &Options) -> PyResult<Vec<String>> {
    if opt.path == ROUTE_REMIX {
        let (_, _, swap) = remix_state(g, opt);
        let mut v: Vec<String> = if swap { vec!["RTX Remix runtime (DLSS 5 build)".into()] } else { vec![] };
        v.push(DLSSNR.into());
        v.push(dlss5_remix::CONF.into());
        return Ok(v);
    }
    if opt.path == AMD {
        return Ok(vec![AMD_STEP_PREPARE.into(), AMD_STEP_FILES.into(), dlss5_amdnr::INI.into()]);
    }
    if opt.path == FOVEATED {
        // The package is fetched and checked before anything is written.
        return Ok(vec![
            FOVEATED_STEP_PREPARE.into(),
            FOVEATED_STEP_FILES.into(),
            DLSSNR.into(),
            "CheekyFoveatedDLSS.ini".into(),
        ]);
    }
    let root = g.install_dir();
    let mut steps: Vec<String> = Vec::new();
    if dlss5_reengine::detected(Path::new(&root)) {
        steps.push("REFramework (RE Engine - so ReShade survives)".into());
    }
    let mut gv = g.clone();
    if uses_dxvk(g, opt) {
        let a = dxvk_api(g, opt);
        steps.push(format!("DXVK ({} -> Vulkan)", if a.is_empty() { jstr(&g.api) } else { a }));
        gv = via_dxvk(g, opt);
    }
    let g = &gv;
    if opt.path == OPTI {
        // OptiScaler is the proxy DLL itself; REFramework still goes in first.
        let mut v: Vec<String> = match steps.first() {
            Some(s) if s.starts_with("REFramework") => vec![s.clone()],
            _ => vec![],
        };
        v.push(format!("OptiScaler ({})", opti_build_label(&opt.opti_build)));
        v.push("nvngx_dlssnr.dll".into());
        if opti_needs_dlss(opt) {
            v.push("nvngx_dlss.dll".into());
        }
        v.push("OptiScaler configuration".into());
        if dlss5_ownfg::recipe(&opt.own_fg).is_some() {
            v.push(format!("frame generation files ({})", first_paren(&dlss5_ownfg::label(&opt.own_fg))));
        }
        return Ok(v);
    }
    steps.push(if is(&g.api, "Vulkan") { "ReShade (Vulkan layer)" } else { "ReShade" }.into());
    let dlssd: Vec<String> = if opt.dlssd.is_empty() { vec![] } else { vec![DLSSD.into()] };
    let extend = |mut s: Vec<String>, more: &[&str], tail: &[&str]| {
        s.extend(more.iter().map(|x| x.to_string()));
        s.extend(dlssd.iter().cloned());
        s.extend(tail.iter().map(|x| x.to_string()));
        s
    };
    if opt.path == UPSTREAM {
        return Ok(extend(steps, &["neural-upstream", "nvngx_dlssnr.dll"], &["ReShade configuration"]));
    }
    if opt.path == UPLIFT {
        return Ok(extend(steps, &["GITC-Uplift", "nvngx_dlssnr.dll"], &["ReShade configuration"]));
    }
    if opt.path == STANDALONE {
        return Ok(extend(
            steps,
            &[
                "ReShade shader headers",
                "standalone-dlssnr",
                "VORT Motion (motion vectors)",
                "nvngx_dlssnr.dll",
                "nvngx_dlss.dll",
                "nvngx_dlssg.dll",
            ],
            &["ReShade configuration"],
        ));
    }
    if opt.path == FEEDER {
        steps.push("ReShade shader headers".into());
        steps.push("DLSS5-Feeder".into());
        let gl = is(&g.api, "OpenGL") && opt.provider_is(&[3, 4]);
        if !gl && opt.provider_is(&[3, 4]) {
            steps.push("LumeniteFX (motion vectors)".into());
        } else if gl || opt.provider_is(&[2]) {
            steps.push("VORT Motion (motion vectors)".into());
        }
    } else if opt.path == BRIDGE {
        steps.push("dlss5-bridge".into());
    }
    steps.push(if opt.path == ROUTE_RENODX { "DLSS 5 add-on (renodx-dlss SF)" } else { "DLSS 5 add-on (renodx)" }.into());
    steps.push("nvngx_dlssnr.dll".into());
    steps.push("nvngx_dlss.dll".into());
    steps.extend(dlssd.iter().cloned());
    if split(g, opt) {
        steps.push("host64 helper process".into());
    }
    if opt.mfg && mfg_steps_apply(g, &g.install_dir())? {
        steps.push("RTX 40 multi-frame generation".into());
    }
    steps.push("ReShade configuration".into());
    if opt.path == FEEDER {
        steps.push("dlss5-feed.cfg".into());
    } else if opt.path == BRIDGE {
        steps.push("dlss5-bridge.cfg".into());
    }
    Ok(steps)
}

/// Phase 1 preview data: what an install would do, without doing it.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub steps: Vec<String>,
    pub writes: Vec<String>,
    pub backups: Vec<String>,
    pub removes: Vec<String>,
    pub outside: Vec<String>,
    pub blockers: Vec<String>,
    pub warnings: Vec<String>,
}

/// The preview as short lines for the log widget.
pub fn preview_lines(pv: &Preview) -> Vec<String> {
    let mut out: Vec<String> = pv.blockers.iter().map(|b| format!("cannot install: {b}")).collect();
    if !pv.blockers.is_empty() {
        return out;
    }
    for w in &pv.warnings {
        out.push(format!("warning: {w}"));
    }
    if !pv.removes.is_empty() {
        out.push(format!("will clean up first: {}", pv.removes.join(", ")));
    }
    let n = pv.writes.len();
    let shown = pv.writes.iter().take(3).cloned().collect::<Vec<_>>().join(", ") + if n > 3 { ", ..." } else { "" };
    out.push(format!("will write {n} file{} ({shown})", if n != 1 { "s" } else { "" }));
    if !pv.backups.is_empty() {
        out.push(format!("will back up: {}", pv.backups.join(", ")));
    } else {
        out.push("nothing of yours is overwritten - no backups needed".into());
    }
    if !pv.outside.is_empty() {
        for o in &pv.outside {
            out.push(format!("outside: {o}"));
        }
    } else {
        out.push("nothing is written outside this folder".into());
    }
    out
}

mod preview;
pub use preview::*;

mod failure;
pub use failure::*;

mod install;
pub use install::*;

mod writes;
pub use writes::*;

mod uninstall;
pub use uninstall::*;

mod routes;

mod route;
pub use route::*;

mod updateall;
pub use updateall::*;

mod own;
mod dalgaf;
pub use dalgaf::*;
mod probeaddon;
pub use probeaddon::*;
pub use own::*;
