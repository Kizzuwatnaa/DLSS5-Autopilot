//! `deck install`: the Steam Deck route, EXPERIMENTAL.
//!
//! Three parts, each switchable:
//! - NR on the Deck's own GPU (gfx1033): TheAutomatic's DLSSNR-AMD, branch
//!   dlssnr_rdna2_port_evaluation (PolyForm Noncommercial), packaged by
//!   this project's release (_research/decknr/ROUTE.md). The package's
//!   SHA-256 is pinned at build time (DLSS5_DECK_NR_SHA256); a build without
//!   it refuses NR before anything is written. The model is made on the
//!   Deck from the user's nvngx_dlssnr.dll 310.9.16 and never shipped.
//! - Upscale: upstream OptiScaler v0.9.5 (GPL-3.0, CLEAN per
//!   _research/DECK-FG.md), pinned by the archive's SHA-256, FSR 3.1.
//! - Frame generation: OptiScaler's FSR FG on Direct3D 12; lsfg-vk on
//!   Direct3D 11 / Vulkan, detected and explained, never downloaded. Off
//!   unless the game's base frame rate is 30 or more (or `--fg on`).
//!
//! Every refusal is decided in plan(), before the first download; every
//! download is verified and every file edit prepared before the previous
//! install is taken out and the first file is written.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

use crate::deck_fg::{self, Lsfg};
use crate::download::{member, Dl};
use crate::install::Target;
use crate::launch;
use crate::record::{self, Rec};
use crate::scan::{Found, Store};

pub const ROUTE: &str = "deck";
pub const TRACKING: &str = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/issues/1099";

pub const EXPERIMENTAL: &str = "EXPERIMENTAL: every combination of the Steam Deck route's parts is unproven on a \
Deck. Please tell us the fps - the game's frame rate with NR off and on (End opens NR Control), and with frame \
generation on if you use it - in https://github.com/Kizzuwatnaa/DLSS5-Autopilot/issues/1099, working or not.";

pub const CREDIT: &str = "Credits: Deck NR is TheAutomatic's DLSSNR-AMD (https://github.com/TheAutomatic/DLSSNR-AMD, \
branch dlssnr_rdna2_port_evaluation, PolyForm Noncommercial 1.0.0, noncommercial use only); its RDNA2 port is based \
on work by Matheus Ferreira de Souza and was ported by Haoz, and it builds on mochizuki0323's DLSSNR-AMD (MIT). This \
tool packages and installs it and adds int8 ViT kernels, a lower resolution floor and the Deck defaults. Upscale and \
frame generation: OptiScaler (https://github.com/optiscaler/OptiScaler, GPL-3.0). lsfg-vk is PancakeTAS's, its Decky \
plugin xXJSONDeruloXx's; this tool only points to them.";

// ---------------------------------------------------------------- OptiScaler

pub const OPTI_VERSION: &str = "0.9.5";
pub const OPTI_ASSET: &str = "Optiscaler_0.9.5-final.20261116.7z";
pub const OPTI_URL: &str =
    "https://github.com/optiscaler/OptiScaler/releases/download/v0.9.5/Optiscaler_0.9.5-final.20261116.7z";
/// Checked 2026-12-13 (DECK-FG.md section 1, and again for this route).
pub const OPTI_SHA256: &str = "77e3ed76bed04e1fb32bacb5a72799ff172f3da22ed5231c0cf3e84fe6761662";

/// Upstream ran its NR plugin inside an OptiScaler v10 nightly
/// (optiscaler/OptiScaler-nightly, a separate repository with no licence
/// file). This route keeps the vetted 0.9.5, whose ini has the same
/// [Plugins] LoadAsiPlugins switch; nobody has run that pairing yet.
pub const OPTI_NR_PAIRING: &str = "NR runs as a plugin inside OptiScaler 0.9.5 here; DLSSNR-AMD tested its plugin \
with an OptiScaler 10 nightly, so this pairing is new. If NR does not start, say so in the issue.";

// ------------------------------------------------------------------- NR runtime

/// The packaged NR runtime: where it comes from and its pin.
pub struct NrRuntime {
    pub label: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

/// The release job `deck-nr-runtime` hands the zip's SHA-256 to the linux
/// job at build time (ROUTE.md section 9). Without it: None, NR refuses.
pub const NR_RUNTIME: Option<NrRuntime> = match option_env!("DLSS5_DECK_NR_SHA256") {
    Some(h) if h.len() == 64 => Some(NrRuntime {
        label: "DLSSNR-AMD RDNA2 (TheAutomatic, dlssnr_rdna2_port_evaluation 17816da) + decknr ViT kernels",
        url: concat!(
            "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/releases/download/v",
            env!("CARGO_PKG_VERSION"),
            "/dlss5-deck-nr-runtime-v",
            env!("CARGO_PKG_VERSION"),
            ".zip"
        ),
        sha256: h,
    }),
    _ => None,
};

/// The zip's one top folder.
pub const NR_TOP: &str = concat!("dlss5-deck-nr-runtime-v", env!("CARGO_PKG_VERSION"));
pub const NR_ZIP: &str = concat!("dlss5-deck-nr-runtime-v", env!("CARGO_PKG_VERSION"), ".zip");

pub const NR_NOT_PACKAGED: &str = "[NR] DLSS 5 NR for the Deck: runtime not packaged in this build. This copy of the \
tool was built without the NR package's pin, so it cannot verify the download and installs nothing. Use the release \
build from https://github.com/Kizzuwatnaa/DLSS5-Autopilot/releases, or run the same command with --nr off to install \
the FSR upscale and frame generation alone.";

/// The only network with RDNA2 kernels.
pub const MODEL: &str = "CC_SMALL_FP8";
pub const MODEL_FILE: &str = "CC_SMALL_FP8.bin";
/// The nvngx_dlssnr build the model is read from (holds CC_SMALL_FP8).
pub const MODEL_DLL: &str = "310.9.16-nvidia";
pub const NR_DIR: &str = "dlssnr-amd";
pub const NR_INI: &str = "dlssnr-amd.ini";
pub const NR_ASI: &str = "OptiScaler/plugins/dlssnr-amd.asi";
/// What the runtime and ReShade write beside the game; uninstall removes them.
pub const NR_LOGS: [&str; 3] = ["dlssnr-amd.log", "dlssnr-amd-crash.dmp", "ReShade.log"];
/// Our two additions, switched on in the launch line (ROUTE.md section 6).
pub const NR_ENV: &str = "NR_DECKNR_VIT=1 NR_DECKNR_LOWRES=1";

/// Where NR sits: inside OptiScaler (Direct3D) or a ReShade layer (Vulkan).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {
    /// ROUTE.md 3A: OptiScaler plugin, before the upscaler, at render res
    OptiScaler,
    /// ROUTE.md 3B: ReShade Vulkan layer at Present, full 1280x800
    VulkanLayer,
}

pub fn layout_for(api: &str) -> Layout {
    if api == "Vulkan" {
        Layout::VulkanLayer
    } else {
        Layout::OptiScaler
    }
}

// ------------------------------------------------------------------- options

/// The Deck's panel; --scale is a share of it.
pub const PANEL: (u32, u32) = (1280, 800);
/// 20 % of 1280x800 is 256x160, the lightest working size (decknr README 3).
pub const DEFAULT_SCALE: u32 = 20;
pub const SCALE_RANGE: (u32, u32) = (10, 100);
/// NRResolutionScale's range (below 0.33 needs NR_DECKNR_LOWRES=1).
pub const NR_SCALE_RANGE: (f64, f64) = (0.20, 1.0);
/// The network on every Nth frame (NR_DECKNR_INTERLEAVE, ROUTE.md section
/// 4): the frames between move the last edit along the motion vectors.
/// 1 = upstream's path, every frame. Needs NRPasses = 1 and Passes (fast)
/// off, which the package's ini templates ship.
pub const DEFAULT_INTERLEAVE: u32 = 2;
pub const INTERLEAVE_MAX: u32 = 8;

/// The NR variables for the launch line: ours, plus the interleave when N > 1.
pub fn nr_env(interleave: u32) -> String {
    if interleave > 1 {
        format!("{NR_ENV} NR_DECKNR_INTERLEAVE={interleave}")
    } else {
        NR_ENV.to_string()
    }
}

pub fn every(n: u32) -> String {
    match n {
        1 => "every frame".into(),
        2 => "every 2nd frame".into(),
        3 => "every 3rd frame".into(),
        n => format!("every {n}th frame"),
    }
}
/// AMD: frame generation under a 30 fps base is to be avoided.
pub const FG_MIN_BASE: u32 = 30;

/// FSR quality modes: the render resolution's share of the output.
pub const UPSCALE_MODES: [(&str, f64); 4] = [("quality", 0.667), ("balanced", 0.588), ("performance", 0.5), ("ultra", 0.333)];
pub const DEFAULT_UPSCALE: &str = "performance";

#[derive(Clone, Debug, PartialEq)]
pub struct Opts {
    pub game: String,
    /// percent of the 1280x800 panel, per side: the working size NR runs at
    pub scale: u32,
    pub interleave: u32,
    /// the FSR mode picked in the game (decides the render resolution NR gets)
    pub upscale: &'static str,
    /// --fg on|off; None = decided by the base frame rate
    pub fg: Option<bool>,
    pub base_fps: Option<u32>,
    pub nr: bool,
    pub exe: Option<PathBuf>,
}

pub const USAGE: &str = "deck install <game> [--scale 20|256x160] [--upscale performance] [--interleave 2] \
[--fg on|off] [--base-fps N] [--nr on|off] [--exe <path>]";

fn on_off(flag: &str, v: &str) -> Result<bool, String> {
    match v {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("{flag} takes on or off, not '{v}'")),
    }
}

/// "20", "20%", "0.2" or "256x160" (of the 1280x800 panel) -> 20.
pub fn parse_scale(s: &str) -> Result<u32, String> {
    let bad = || format!("--scale '{s}': give a percent of the 1280x800 screen ({}-{}), like 20, or a size like 256x160", SCALE_RANGE.0, SCALE_RANGE.1);
    let t = s.trim().trim_end_matches('%');
    let pct = if let Some((w, h)) = t.split_once(['x', 'X']) {
        let w: u32 = w.trim().parse().map_err(|_| bad())?;
        let h: u32 = h.trim().parse().map_err(|_| bad())?;
        // a size must keep the panel's shape (1.6:1) within a pixel; in u64
        // and checked, so a huge width is refused rather than wrapped
        let p = (w as u64).checked_mul(100).and_then(|x| x.checked_add(PANEL.0 as u64 / 2)).ok_or_else(bad)? / PANEL.0 as u64;
        let tall = (PANEL.1 as u64).checked_mul(p).ok_or_else(bad)? / 100;
        if p == 0 || (h as i64 - tall as i64).abs() > 1 {
            return Err(bad());
        }
        u32::try_from(p).map_err(|_| bad())?
    } else if t.contains('.') {
        let f: f64 = t.parse().map_err(|_| bad())?;
        if !(0.0..=1.0).contains(&f) {
            return Err(bad());
        }
        (f * 100.0).round() as u32
    } else {
        t.parse().map_err(|_| bad())?
    };
    if pct < SCALE_RANGE.0 || pct > SCALE_RANGE.1 {
        return Err(bad());
    }
    Ok(pct)
}

/// The working size a scale gives on the Deck's panel.
pub fn work_res(scale: u32) -> (u32, u32) {
    (PANEL.0 * scale / 100, PANEL.1 * scale / 100)
}

pub fn render_share(upscale: &str) -> f64 {
    UPSCALE_MODES.iter().find(|(n, _)| *n == upscale).map(|x| x.1).unwrap_or(0.5)
}

/// NRResolutionScale is a share of the picture NR receives, not of the
/// panel. Layout A gets the render resolution (before the upscaler), so a
/// panel share is divided by the render share; layout B gets 1280x800.
/// Clamped to 0.20..1. Returns (NRResolutionScale, working size).
pub fn nr_scale(panel_pct: u32, layout: Layout, upscale: &str) -> (f64, (u32, u32)) {
    let input = match layout {
        Layout::OptiScaler => render_share(upscale),
        Layout::VulkanLayer => 1.0,
    };
    let s = (panel_pct as f64 / 100.0 / input).clamp(NR_SCALE_RANGE.0, NR_SCALE_RANGE.1);
    let s = (s * 100.0).round() / 100.0;
    let w = (PANEL.0 as f64 * input * s).round() as u32;
    let h = (PANEL.1 as f64 * input * s).round() as u32;
    (s, (w, h))
}

pub fn parse_opts(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        game: String::new(),
        scale: DEFAULT_SCALE,
        interleave: DEFAULT_INTERLEAVE,
        upscale: DEFAULT_UPSCALE,
        fg: None,
        base_fps: None,
        nr: true,
        exe: None,
    };
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let val = || args.get(i + 1).cloned().ok_or_else(|| format!("{a} needs a value"));
        match a {
            "--scale" => o.scale = parse_scale(&val()?)?,
            "--interleave" => {
                let v = val()?;
                o.interleave = v
                    .parse()
                    .ok()
                    .filter(|n| (1..=INTERLEAVE_MAX).contains(n))
                    .ok_or_else(|| format!("--interleave '{v}': the network on every Nth frame, N from 1 (every frame) to {INTERLEAVE_MAX}"))?;
            }
            "--upscale" => {
                let v = val()?;
                o.upscale = UPSCALE_MODES
                    .iter()
                    .find(|(n, _)| *n == v)
                    .map(|x| x.0)
                    .ok_or_else(|| format!("--upscale '{v}': the FSR mode you pick in the game: quality, balanced, performance or ultra"))?;
            }
            "--fg" => o.fg = Some(on_off(a, &val()?)?),
            "--nr" => o.nr = on_off(a, &val()?)?,
            "--base-fps" => {
                let v = val()?;
                o.base_fps = Some(v.parse().ok().filter(|n| (1..=1000).contains(n)).ok_or_else(|| format!("--base-fps '{v}': the game's frame rate without frame generation, like 35"))?);
            }
            "--exe" => o.exe = Some(PathBuf::from(val()?)),
            _ if a.starts_with("--") => return Err(format!("unknown option {a}\n  {USAGE}")),
            _ if o.game.is_empty() => {
                o.game = a.to_string();
                i += 1;
                continue;
            }
            _ => return Err(format!("one game at a time ('{}' and '{a}')\n  {USAGE}", o.game)),
        }
        i += 2;
    }
    if o.game.is_empty() {
        return Err(format!("deck install needs a game\n  {USAGE}"));
    }
    Ok(o)
}

// ----------------------------------------------------------------------- plan

#[derive(Clone, Debug, PartialEq)]
pub enum Fg {
    /// OptiScaler FSR FG (Direct3D 12)
    OptiScaler,
    /// lsfg-vk, set up by the person (Direct3D 11 / Vulkan)
    Lsfg,
    Off,
}

/// Which frame generation, and the lines that explain the choice.
pub fn fg_choice(o: &Opts, api: &str, lsfg_profile: bool) -> (Fg, Vec<String>) {
    let mut why = Vec::new();
    let want = match (o.fg, o.base_fps) {
        (Some(v), b) => {
            if v && b.is_some_and(|b| b < FG_MIN_BASE) {
                why.push(format!("frame generation forced on below a {FG_MIN_BASE} fps base: expect artifacts and lag"));
            }
            v
        }
        (None, Some(b)) if b >= FG_MIN_BASE => {
            why.push(format!("frame generation on: base {b} fps is {FG_MIN_BASE} or more"));
            true
        }
        (None, Some(b)) => {
            why.push(format!("frame generation off: base {b} fps is under {FG_MIN_BASE} (artifacts and lag); --fg on forces it"));
            false
        }
        (None, None) => {
            why.push(format!(
                "frame generation off: it goes on at a base of {FG_MIN_BASE} fps or more. Read the game's fps without \
it (Steam's performance overlay) and run again with --base-fps <fps>, or force it with --fg on"
            ));
            false
        }
    };
    if !want {
        return (Fg::Off, why);
    }
    if api == "DX12" {
        if lsfg_profile {
            why.push("lsfg-vk already has a profile for this game, so OptiScaler's frame generation stays off (never two at once)".into());
            return (Fg::Lsfg, why);
        }
        return (Fg::OptiScaler, why);
    }
    why.push(format!("OptiScaler's frame generation is Direct3D 12 only; on {api} it comes from lsfg-vk"));
    (Fg::Lsfg, why)
}

/// OptiScaler's loader name: dxgi.dll for Direct3D, winmm.dll for Vulkan.
pub fn proxy_for(api: &str) -> &'static str {
    if api == "Vulkan" {
        "winmm.dll"
    } else {
        "dxgi.dll"
    }
}

pub const APIS: [&str; 3] = ["DX11", "DX12", "Vulkan"];

/// What the machine offers, read before plan() decides.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub deck: bool,
    pub unpacker: Option<Unpacker>,
    /// this build carries the NR package's pin
    pub nr_packaged: bool,
    /// a verified model is cached, or bash + python3 can make one
    pub model_ready: bool,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub root: PathBuf,
    pub exe: String,
    pub api: String,
    pub proxy: &'static str,
    pub layout: Layout,
    pub fg: Fg,
    pub opts: Opts,
    /// NRResolutionScale and the working size it gives
    pub nr_scale: (f64, (u32, u32)),
    pub lines: Vec<String>,
    pub warnings: Vec<String>,
}

/// An OptiScaler that is not ours: a file named like a loader that carries
/// OptiScaler's name, or its ini, and is not in this folder's record.
pub fn foreign_optiscaler(root: &Path) -> Vec<String> {
    let ours: Vec<String> = record::load(root)
        .and_then(|(_, v)| v.get("files").and_then(|f| f.as_array()).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|x| x.as_str().map(|s| s.replace('\\', "/").to_lowercase()))
        .collect();
    let needle: Vec<u8> = "OptiScaler.dll".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let mut hits = Vec::new();
    for n in dlss5_optiscaler::PROXY_NAMES.iter().chain([dlss5_optiscaler::MAIN_DLL, dlss5_optiscaler::INI].iter()) {
        let p = root.join(n);
        if !p.is_file() || ours.contains(&n.to_lowercase()) {
            continue;
        }
        let is_opti = *n == dlss5_optiscaler::INI
            || fs::read(&p).map(|b| b.len() > (1 << 20) && b.windows(needle.len()).any(|w| w == needle.as_slice())).unwrap_or(false);
        if is_opti {
            hits.push(n.to_string());
        }
    }
    hits
}

/// Every refusal, before anything is downloaded or written.
pub fn plan(t: &Target, env: &Env, o: &Opts, lsfg: &Lsfg, fgmod: Option<&Path>) -> Result<Plan, String> {
    if !env.deck {
        return Err("This is not a Steam Deck (no Jupiter/Galileo board, no gfx1033 GPU found). `deck install` is for \
the Deck's own GPU; on an NVIDIA PC use `install`."
            .into());
    }
    let Some(exe_path) = t.det.exe.as_ref() else {
        return Err(format!("{}: {}.", t.game.name, t.det.why));
    };
    let root = t.root().ok_or("no exe folder")?;
    let exe = exe_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if t.det.bits != Some(64) {
        return Err(format!(
            "{} is not a 64-bit game ({}). OptiScaler and the Deck NR runtime are 64-bit only here.",
            t.game.name,
            t.det.bits.map(|b| format!("{b}-bit")).unwrap_or_else(|| "bitness unknown".into())
        ));
    }
    let api = t.det.api.clone();
    if !APIS.contains(&api.as_str()) {
        return Err(format!(
            "{} draws with {api} ({}). The Deck route reaches Direct3D 11, Direct3D 12 and Vulkan games.",
            t.game.name, t.det.why
        ));
    }
    if o.nr && !env.nr_packaged {
        return Err(NR_NOT_PACKAGED.into());
    }
    if o.nr && !env.model_ready {
        return Err("NR needs its model, made on this Deck from NVIDIA's nvngx_dlssnr.dll by a script that needs bash \
and python3 (SteamOS has both). Neither a made model nor python3 was found. Nothing was written."
            .into());
    }
    let foreign = foreign_optiscaler(&root);
    if !foreign.is_empty() {
        let by = if fgmod.is_some() { " (Decky-Framegen's fgmod puts one there)" } else { "" };
        return Err(format!(
            "An OptiScaler that this tool did not install is already in {}{by}: {}. Remove it first (Decky-Framegen: \
its own uninstall in the plugin; by hand: remove_optiscaler.sh), then run this again. Nothing was written.",
            root.display(),
            foreign.join(", ")
        ));
    }
    if env.unpacker.is_none() {
        return Err("OptiScaler comes as a .7z archive and no unpacker was found: install one of 7zz, 7z, 7za or bsdtar \
(SteamOS has bsdtar with libarchive). Nothing was written."
            .into());
    }
    let layout = layout_for(&api);
    let lsfg_profile = lsfg.conf.as_ref().and_then(|c| fs::read_to_string(c).ok()).is_some_and(|t| deck_fg::profile_for(&t, &exe));
    let (fg, why) = fg_choice(o, &api, lsfg_profile);
    let ns = nr_scale(o.scale, layout, o.upscale);
    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    lines.push(format!("upscale: OptiScaler {OPTI_VERSION} as {} (FSR 3.1)", proxy_for(&api)));
    if o.nr {
        let (w, h) = ns.1;
        let at = match layout {
            Layout::OptiScaler => format!(
                "inside OptiScaler, before the upscaler; with FSR {} in the game the render size is {}x{}",
                o.upscale,
                (PANEL.0 as f64 * render_share(o.upscale)).round(),
                (PANEL.1 as f64 * render_share(o.upscale)).round()
            ),
            Layout::VulkanLayer => "as a ReShade Vulkan layer, on the 1280x800 picture".into(),
        };
        lines.push(format!(
            "NR: {MODEL}, network {} (--interleave {}), working size {w}x{h} (NRResolutionScale {:.2}), {at}",
            every(o.interleave),
            o.interleave,
            ns.0
        ));
        if layout == Layout::OptiScaler {
            lines.push("    pick that FSR mode in the game, or pass --upscale quality|balanced|performance|ultra".into());
            warnings.push(OPTI_NR_PAIRING.into());
        }
    } else {
        lines.push("NR: off (--nr off)".into());
    }
    lines.extend(why);
    if fg == Fg::Lsfg {
        lines.extend(deck_fg::lsfg_lines(lsfg, &exe, lsfg_profile));
    }
    if let Some(p) = fgmod {
        warnings.push(deck_fg::fgmod_warning(p));
    }
    Ok(Plan { root, exe, api, proxy: proxy_for(&t.det.api), layout, fg, opts: o.clone(), nr_scale: ns, lines, warnings })
}

// ------------------------------------------------------------------ unpacking

#[derive(Clone, Debug, PartialEq)]
pub struct Unpacker {
    pub path: PathBuf,
    pub bsdtar: bool,
}

/// A program on PATH.
pub fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

/// The first of 7zz, 7z, 7za, bsdtar on PATH.
pub fn find_unpacker() -> Option<Unpacker> {
    ["7zz", "7z", "7za", "bsdtar"].iter().find_map(|n| on_path(n).map(|path| Unpacker { path, bsdtar: *n == "bsdtar" }))
}

impl Unpacker {
    pub fn args(&self, archive: &Path, dest: &Path) -> Vec<String> {
        let (a, d) = (archive.to_string_lossy().into_owned(), dest.to_string_lossy().into_owned());
        if self.bsdtar {
            vec!["-xf".into(), a, "-C".into(), d]
        } else {
            vec!["x".into(), "-y".into(), format!("-o{d}"), a]
        }
    }

    pub fn unpack(&self, archive: &Path, dest: &Path) -> Result<(), String> {
        let _ = fs::remove_dir_all(dest);
        fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let out = Command::new(&self.path)
            .args(self.args(archive, dest))
            .output()
            .map_err(|e| format!("{} could not be started ({e})", self.path.display()))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("{} could not unpack {}: {}", self.path.display(), archive.display(), err.trim()));
        }
        dlss5_net::net::refuse_links(dest).map_err(|e| e.to_string())
    }
}

// -------------------------------------------------------------------- ini edits

/// OptiScaler.ini for this route, from the package's own.
pub fn opti_ini(text: &str, fg: &Fg, nr_plugin: bool) -> String {
    let kv = |a: &[(&str, &str)]| a.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
    // FSR 3.1 everywhere, native on each API (DX11 through 11on12 costs
    // 10-15 % more, too much on the Deck)
    let mut t = dlss5_optiscaler::ini_set(text, "Upscalers", &kv(&[("Dx11Upscaler", "fsr31"), ("Dx12Upscaler", "fsr31"), ("VulkanUpscaler", "fsr31")]));
    t = if *fg == Fg::OptiScaler {
        let t = dlss5_optiscaler::ini_set(&t, "FrameGen", &kv(&[("Enabled", "true"), ("FGInput", "upscaler"), ("FGOutput", "fsrfg")]));
        dlss5_optiscaler::ini_set(&t, "OptiFG", &kv(&[("HUDFix", "true")]))
    } else {
        dlss5_optiscaler::ini_set(&t, "FrameGen", &kv(&[("Enabled", "false")]))
    };
    if nr_plugin {
        t = dlss5_optiscaler::ini_set(&t, "Plugins", &kv(&[("LoadAsiPlugins", "true")]));
    }
    let log = dlss5_optiscaler::log_values(&t);
    if log.is_empty() {
        t
    } else {
        dlss5_optiscaler::ini_set(&t, "Log", &log)
    }
}

/// Set `key` in `section` the way dlssnr-amd.ini writes it (`Key = value`),
/// keeping the file's line ends. A key the template lacks is an error: the
/// package's layout changed.
pub fn nr_ini_set(text: &str, edits: &[(&str, &str, String)]) -> Result<String, String> {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split(nl).map(str::to_string).collect();
    let mut section = String::new();
    let mut done = vec![false; edits.len()];
    for line in lines.iter_mut() {
        let s = line.trim().to_string();
        if s.starts_with('[') && s.ends_with(']') {
            section = s[1..s.len() - 1].to_string();
            continue;
        }
        if s.starts_with(';') || s.starts_with('#') {
            continue;
        }
        let Some((k, _)) = s.split_once('=') else { continue };
        for (j, (sec, key, v)) in edits.iter().enumerate() {
            if !done[j] && section == *sec && k.trim() == *key {
                *line = format!("{key} = {v}");
                done[j] = true;
            }
        }
    }
    if let Some(j) = done.iter().position(|d| !d) {
        return Err(format!(
            "The Deck NR package's {NR_INI} has no [{}] {} - its layout changed. Nothing was written.",
            edits[j].0, edits[j].1
        ));
    }
    Ok(lines.join(nl))
}

pub fn nr_template(layout: Layout) -> &'static str {
    match layout {
        Layout::OptiScaler => "dlssnr-amd-optiscaler-renodx.ini",
        Layout::VulkanLayer => "dlssnr-amd-addon.ini",
    }
}

/// dlssnr-amd.ini with the Deck values (ROUTE.md section 4).
pub fn nr_ini(template: &str, layout: Layout, scale: f64) -> Result<String, String> {
    let mut e: Vec<(&str, &str, String)> = vec![
        ("Network", "Model", MODEL.into()),
        ("Network", "Rdna2Int8", "1".into()),
        ("GPU", "Architecture", "rdna2".into()),
        ("RenoDX", "Enabled", "1".into()),
        ("RenoDX", "NeuralUplift", "1".into()),
        ("RenoDX", "NRResolutionScale", format!("{scale:.2}")),
        ("RenoDX", "NRFollowInputRes", "0".into()),
    ];
    if layout == Layout::OptiScaler {
        e.push(("RenoDX", "NRHookPoint", "1".into()));
    }
    nr_ini_set(template, &e)
}

// -------------------------------------------------------------------- install

/// Every file under `dir`, relative, sorted.
pub fn tree(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else if let Ok(rel) = p.strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut v = Vec::new();
    walk(dir, dir, &mut v);
    v.sort();
    v
}

/// OptiScaler's files that go into the game folder.
pub fn package_files(dir: &Path) -> Vec<String> {
    tree(dir).into_iter().filter(|r| !dlss5_optiscaler::skipped(r.rsplit('/').next().unwrap_or(r))).collect()
}

/// The overrides and variables the launch line needs.
pub fn overrides(p: &Plan) -> String {
    let dll = p.proxy.trim_end_matches(".dll");
    if p.opts.nr && p.layout == Layout::VulkanLayer {
        format!("vulkan-1=n,b;{dll}=n,b")
    } else {
        format!("{dll}=n,b")
    }
}

/// The launch options line for Steam (or the variables elsewhere).
pub fn launch_lines(p: &Plan, g: &Found, lsfg: &Lsfg) -> Vec<String> {
    let ov = overrides(p);
    let nr = if p.opts.nr { format!("{} ", nr_env(p.opts.interleave)) } else { String::new() };
    let wrap = if p.fg == Fg::Lsfg { deck_fg::wrapper_prefix(lsfg) } else { None };
    match g.store {
        Store::Steam => vec![
            "Steam: the game's Properties > General > Launch Options, paste:".into(),
            format!("  WINEDLLOVERRIDES=\"{ov}\" {nr}{}%command%", wrap.map(|w| format!("{w} ")).unwrap_or_default()),
        ],
        _ => {
            let mut v = vec![format!("{}: add these environment variables to the game's settings:", g.store.label())];
            v.push(format!("  WINEDLLOVERRIDES = {ov}"));
            if p.opts.nr {
                v.extend(nr_env(p.opts.interleave).split(' ').map(|kv| format!("  {}", kv.replace('=', " = "))));
            }
            v
        }
    }
}

/// What the fetch step hands over: everything downloaded and verified.
pub struct Fetched {
    /// the unpacked OptiScaler folder
    pub opti: PathBuf,
    /// the NR package's top folder and the verified model, when NR is on
    pub nr: Option<(PathBuf, PathBuf)>,
}

pub struct Done {
    pub root: PathBuf,
    pub lines: Vec<String>,
}

pub type Fetch<'a> = dyn FnMut(&mut dyn FnMut(&str)) -> Result<Fetched, String> + 'a;

/// Download and verify everything, prepare every edit, then write.
pub fn install(p: &Plan, g: &Found, lsfg: &Lsfg, fetch: &mut Fetch, log: &mut dyn FnMut(&str)) -> Result<Done, String> {
    log("[1] downloads (each checked against its pin)");
    let f = fetch(log)?;
    let files = package_files(&f.opti);
    if !files.iter().any(|x| x == dlss5_optiscaler::MAIN_DLL) || !files.iter().any(|x| x == dlss5_optiscaler::INI) {
        return Err(format!("The OptiScaler {OPTI_VERSION} package has no {} / {}. Nothing was written.", dlss5_optiscaler::MAIN_DLL, dlss5_optiscaler::INI));
    }
    let nr = match (p.opts.nr, &f.nr) {
        (false, _) => None,
        (true, None) => return Err(NR_NOT_PACKAGED.into()),
        (true, Some((pkg, model))) => Some(prepare_nr(p, pkg, model)?),
    };
    let root = &p.root;
    if record::load(root).is_some() {
        log("[2] taking the previous install out first");
        for l in record::uninstall(root)? {
            log(&format!("      {l}"));
        }
    }
    let mut rec = Rec::default();
    let launch = launch_lines(p, g, lsfg).join("\n");
    let r = write_opti(p, &f.opti, &files, &mut rec, log).and_then(|_| match &nr {
        Some(n) => write_nr(p, n, &mut rec, log),
        None => Ok(()),
    });
    match r {
        Ok(()) => {
            rec.warnings.push(EXPERIMENTAL.into());
            rec.warnings.extend(p.warnings.iter().cloned());
            rec.notes.push(CREDIT.into());
            let mut v = rec.to_json(&p.exe, 64, &p.api, ROUTE, true, &launch);
            v["proxy"] = json!(p.proxy);
            v["reliability"] = json!("experimental");
            v["deck"] = json!({
                "nr": p.opts.nr, "scale": p.opts.scale, "upscale": p.opts.upscale, "interleave": p.opts.interleave,
                "nr_resolution_scale": p.nr_scale.0, "work_size": format!("{}x{}", p.nr_scale.1 .0, p.nr_scale.1 .1),
                "layout": match p.layout { Layout::OptiScaler => "optiscaler", Layout::VulkanLayer => "vulkan-layer" },
                "fg": match p.fg { Fg::OptiScaler => "optiscaler", Fg::Lsfg => "lsfg-vk", Fg::Off => "off" },
                "base_fps": p.opts.base_fps,
            });
            rec.save(root, &v)?;
            let mut lines: Vec<String> = rec.warnings.iter().filter(|w| *w != EXPERIMENTAL).map(|w| format!("warning: {w}")).collect();
            lines.extend(launch.lines().map(str::to_string));
            Ok(Done { root: root.clone(), lines })
        }
        Err(e) => {
            let v = rec.to_json("", 64, &p.api, ROUTE, false, "");
            let back = rec.save(root, &v).and_then(|_| record::uninstall(root));
            Err(match back {
                Ok(_) => format!("{e}\n\nEverything this install wrote was taken out again."),
                Err(b) => format!("{e}\n\nTaking the install back out failed too ({b}); run `deck uninstall` for this game."),
            })
        }
    }
}

fn write_opti(p: &Plan, src: &Path, files: &[String], rec: &mut Rec, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    log(&format!("[3] OptiScaler {OPTI_VERSION} into {}", p.root.display()));
    let plugin = p.opts.nr && p.layout == Layout::OptiScaler;
    for f in files {
        let data = fs::read(src.join(f)).map_err(|e| format!("{f}: {e}"))?;
        if f == dlss5_optiscaler::MAIN_DLL {
            rec.put(&p.root, p.proxy, &data)?;
            log(&format!("      {} <- OptiScaler.dll", p.proxy));
        } else if f == dlss5_optiscaler::INI {
            let text = opti_ini(&String::from_utf8_lossy(&data), &p.fg, plugin);
            rec.put(&p.root, f, text.as_bytes())?;
            log(&format!(
                "      {f}: FSR 3.1, frame generation {}{}",
                if p.fg == Fg::OptiScaler { "on (FSR FG, HUD fix)" } else { "off" },
                if plugin { ", ASI plugins on (NR)" } else { "" }
            ));
        } else {
            rec.put(&p.root, f, &data)?;
        }
    }
    rec.components.insert("optiscaler".into(), json!(OPTI_VERSION));
    Ok(())
}

/// The NR files, read and checked before anything is written.
pub struct NrPrepared {
    /// (source file, game-relative destination)
    pub copies: Vec<(PathBuf, String)>,
    pub ini: String,
}

/// ROUTE.md sections 2 and 3: what goes where for this layout.
pub fn prepare_nr(p: &Plan, pkg: &Path, model: &Path) -> Result<NrPrepared, String> {
    let need = |rel: &str| -> Result<PathBuf, String> {
        let q = pkg.join(rel);
        if q.is_file() {
            Ok(q)
        } else {
            Err(format!("The Deck NR package has no {rel} - its layout changed. Nothing was written."))
        }
    };
    let mut copies: Vec<(PathBuf, String)> = Vec::new();
    let nr_tree = tree(&pkg.join(NR_DIR));
    if nr_tree.is_empty() {
        return Err(format!("The Deck NR package has no {NR_DIR}/ folder. Nothing was written."));
    }
    copies.extend(nr_tree.iter().map(|r| (pkg.join(NR_DIR).join(r), format!("{NR_DIR}/{r}"))));
    copies.push((model.to_path_buf(), format!("{NR_DIR}/{MODEL_FILE}")));
    for n in ["LICENSE", "NOTICE", "CREDITS.txt"] {
        copies.push((need(n)?, format!("{NR_DIR}/{n}")));
    }
    match p.layout {
        Layout::OptiScaler => {
            copies.push((need("optiscaler/asi/dlssnr-amd.asi")?, NR_ASI.into()));
            copies.push((need("optiscaler/asi/nr_present_probe.exe")?, format!("{NR_DIR}/nr_present_probe.exe")));
        }
        Layout::VulkanLayer => {
            copies.push((need("vulkan/vulkan-1.dll")?, "vulkan-1.dll".into()));
            for n in ["ReShade64.dll", "ReShade.ini", "ReShadePreset.ini", "dlssnr_amd.addon64"] {
                copies.push((need(&format!("reshade/{n}"))?, n.into()));
            }
            copies.push((need("reshade/vk-override/implicit_layer/ReShade64.json")?, "vk-override/implicit_layer/ReShade64.json".into()));
            let shaders = pkg.join("reshade/reshade-shaders");
            copies.extend(tree(&shaders).into_iter().map(|r| (shaders.join(&r), format!("reshade-shaders/{r}"))));
        }
    }
    let tpl = fs::read_to_string(need(&format!("ini/{}", nr_template(p.layout)))?).map_err(|e| e.to_string())?;
    let ini = nr_ini(&tpl, p.layout, p.nr_scale.0)?;
    Ok(NrPrepared { copies, ini })
}

fn write_nr(p: &Plan, n: &NrPrepared, rec: &mut Rec, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    log(&format!("[4] DLSS 5 NR (DLSSNR-AMD RDNA2) into {}", p.root.display()));
    // logs it will write: listed first so uninstall takes them out, unless the game already had one
    for l in NR_LOGS {
        if !p.root.join(l).exists() {
            rec.note_file(l);
        }
    }
    for (src, rel) in &n.copies {
        let data = fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
        rec.put(&p.root, rel, &data)?;
    }
    rec.put(&p.root, NR_INI, n.ini.as_bytes())?;
    rec.put(&p.root, &format!("{NR_DIR}/dlssnr-amd.default.ini"), n.ini.as_bytes())?;
    log(&format!("      {} files, {NR_INI}: {MODEL}, int8, rdna2, NRResolutionScale {:.2}", n.copies.len() + 2, p.nr_scale.0));
    rec.components.insert("deck_nr".into(), json!(NR_TOP));
    Ok(())
}

// ------------------------------------------------------------------- fetching

/// The real OptiScaler fetch: the pinned archive into the cache, its
/// SHA-256 checked, unpacked into a fresh folder.
pub fn fetch_optiscaler(dl: &Dl, unpacker: &Unpacker, log: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
    let a = dl.file(OPTI_URL, OPTI_ASSET)?;
    let got = dlss5_net::net::sha256(&a).map_err(|e| e.to_string())?;
    if got != OPTI_SHA256 {
        let _ = fs::remove_file(&a);
        return Err(format!("{OPTI_ASSET} does not match its pinned SHA-256 (got {got}); it was deleted and nothing was written."));
    }
    log(&format!("      {OPTI_ASSET}: SHA-256 matches the pin"));
    let dest = dl.cache.join("unpacked").join(format!("optiscaler-{OPTI_VERSION}"));
    unpacker.unpack(&a, &dest)?;
    Ok(dest)
}

/// The NR package: downloaded, checked against the build's pin, unzipped
/// (no link, nothing outside the folder). Returns its top folder.
pub fn fetch_nr_runtime(dl: &Dl, rt: &NrRuntime, log: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
    log(&format!("      {NR_ZIP} (about 700 MB the first time)"));
    let z = dl.file(rt.url, NR_ZIP)?;
    let got = dlss5_net::net::sha256(&z).map_err(|e| e.to_string())?;
    if got != rt.sha256 {
        let _ = fs::remove_file(&z);
        return Err(format!("{NR_ZIP} does not match its pinned SHA-256 (got {got}); it was deleted and nothing was written."));
    }
    log(&format!("      {NR_ZIP}: SHA-256 matches the pin"));
    let dest = dl.cache.join("unpacked").join("deck-nr");
    unzip(&z, &dest)?;
    let top = dest.join(NR_TOP);
    if !top.is_dir() {
        return Err(format!("{NR_ZIP} has no {NR_TOP}/ folder. Nothing was written."));
    }
    Ok(top)
}

/// Unpack a whole zip into a fresh `dest` with std paths. dlss5-net's
/// unzip_inside goes through dlss5-core's ntpath and on Linux writes
/// "\tmp\x\file" as one file name in the current folder (see Cargo.toml).
/// A link member or a name that leaves `dest` refuses the whole archive
/// before its first file is written.
pub fn unzip(zip: &Path, dest: &Path) -> Result<(), String> {
    let name = zip.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut z = dlss5_core::py::zip::ZipFile::open(zip).map_err(|e| format!("{name}: {e}"))?;
    let mut plan = Vec::new();
    for info in &z.filelist {
        if (info.external_attr >> 16) & 0o170000 == 0o120000 {
            return Err(format!("{name}: {} is a link - refused, nothing was unpacked.", info.filename));
        }
        if info.filename.ends_with('/') {
            continue;
        }
        let rel = record::safe_rel(&info.filename).ok_or_else(|| format!("{name}: {} leaves the folder - refused, nothing was unpacked.", info.filename))?;
        plan.push((info.filename.clone(), rel));
    }
    let _ = fs::remove_dir_all(dest);
    for (member, rel) in plan {
        let out = dest.join(rel);
        if let Some(d) = out.parent() {
            fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let data = z.read(&member).map_err(|e| format!("{name}: {member}: {e}"))?;
        fs::write(&out, data).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    Ok(())
}

/// The expected SHA-256 of the made model (the Windows amd route's list).
pub fn model_sha() -> &'static str {
    dlss5_amdnr::MODEL_SHA.iter().find(|(n, _)| *n == MODEL_FILE).map(|x| x.1).unwrap_or("")
}

/// Where a made model is kept, so later installs need no DLL.
pub fn model_cache(cache: &Path) -> PathBuf {
    cache.join("deck-nr-model").join(MODEL_FILE)
}

pub fn model_cached(cache: &Path) -> bool {
    dlss5_net::net::sha256(&model_cache(cache)).map(|h| h == model_sha()).unwrap_or(false)
}

/// The model: from the cache, or made here from nvngx_dlssnr.dll 310.9.16
/// with the package's own extractor (ROUTE.md section 5).
pub fn fetch_model(dl: &Dl, pkg: &Path, log: &mut dyn FnMut(&str)) -> Result<PathBuf, String> {
    let keep = model_cache(&dl.cache);
    if model_cached(&dl.cache) {
        log(&format!("      {MODEL_FILE}: made earlier, checked"));
        return Ok(keep);
    }
    let catalog = dl.resolve(|n| n.rhi_catalog(false))?;
    let fam: Vec<serde_json::Value> =
        catalog.iter().find(|(k, _)| k == "dlssnr").map(|(_, v)| v.iter().map(|e| e.to_json()).collect()).unwrap_or_default();
    let e = dlss5_amdnr::dlssnr_entry(&json!(fam), MODEL_DLL)
        .ok_or_else(|| format!("The build list has no nvngx_dlssnr {MODEL_DLL}, which the model is made from. Nothing was written."))?;
    let url = e["url"].as_str().unwrap_or("").to_string();
    log(&format!("      nvngx_dlssnr {MODEL_DLL} (NVIDIA's, to read the model from; it is not installed)"));
    let z = dl.file(&url, &format!("dlssnr-{MODEL_DLL}.zip"))?;
    let work = dl.cache.join("unpacked").join("deck-nr-model-work");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let dll = work.join(dlss5_installer::DLSSNR);
    fs::write(&dll, member(&z, dlss5_installer::DLSSNR)?.1).map_err(|e| format!("{}: {e}", dll.display()))?;
    log("      making the model (python3, about 40 seconds)");
    let out = Command::new("bash")
        .arg(pkg.join("model-tools-linux/extract_model.sh"))
        .arg(&dll)
        .arg(&work)
        .output()
        .map_err(|e| format!("bash could not be started ({e})"))?;
    if !out.status.success() {
        return Err(format!(
            "Making the model failed: {}. Nothing was written.",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let made = work.join(MODEL_FILE);
    let got = dlss5_net::net::sha256(&made).map_err(|e| e.to_string())?;
    if got != model_sha() {
        return Err(format!("The made {MODEL_FILE} does not match its known SHA-256 (got {got}). Nothing was written."));
    }
    if let Some(d) = keep.parent() {
        fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    fs::rename(&made, &keep).or_else(|_| fs::copy(&made, &keep).map(|_| ())).map_err(|e| format!("{}: {e}", keep.display()))?;
    let _ = fs::remove_dir_all(&work);
    Ok(keep)
}

/// Everything, for the real command.
pub fn fetch_all(dl: &Dl, unpacker: &Unpacker, nr: bool, log: &mut dyn FnMut(&str)) -> Result<Fetched, String> {
    let opti = fetch_optiscaler(dl, unpacker, log)?;
    let nr = match (nr, NR_RUNTIME) {
        (false, _) => None,
        (true, None) => return Err(NR_NOT_PACKAGED.into()),
        (true, Some(rt)) => {
            let pkg = fetch_nr_runtime(dl, &rt, log)?;
            let model = fetch_model(dl, &pkg, log)?;
            Some((pkg, model))
        }
    };
    Ok(Fetched { opti, nr })
}

/// What to say after `deck uninstall`.
pub const UNINSTALL_AFTER: &str = "Remove WINEDLLOVERRIDES and the NR_DECKNR_ variables from the game's launch \
options, and the dlss5- profile from lsfg-vk's conf.toml if you added one.";

pub fn d3dcompiler_hint(g: &Found) -> String {
    format!("If OptiScaler's overlay (Insert) shows shader errors, add the native d3dcompiler_47: {}", launch::d3dcompiler_step(g))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::Detected;
    use crate::record::MANIFEST;
    use crate::testdir::TestDir;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn options_and_defaults() {
        let o = parse_opts(&s(&["Elden Ring"])).unwrap();
        assert_eq!((o.scale, o.interleave, o.fg, o.nr, o.upscale), (20, 2, None, true, "performance"));
        assert_eq!(work_res(o.scale), (256, 160));
        let o = parse_opts(&s(&["g", "--scale", "320x200", "--interleave", "1", "--fg", "on", "--nr", "off", "--base-fps", "35", "--upscale", "quality"])).unwrap();
        assert_eq!((o.scale, o.interleave, o.fg, o.nr, o.base_fps, o.upscale), (25, 1, Some(true), false, Some(35), "quality"));
        assert_eq!(parse_scale("0.15").unwrap(), 15);
        assert_eq!(parse_scale("30%").unwrap(), 30);
        // 3.0 gate: w*100 overflowed u32 (a panic in debug, a wrap in release)
        for bad in ["5", "101", "256x200", "abc", "1.5", "4294967295x1", "42949673x26843546", "99999999x62499999"] {
            assert!(parse_scale(bad).is_err(), "{bad}");
        }
        assert!(parse_opts(&s(&["g", "--interleave", "9"])).unwrap_err().contains("1 (every frame) to 8"));
        assert!(parse_opts(&s(&["g", "--interleave", "0"])).is_err());
        assert_eq!(parse_opts(&s(&["g", "--interleave", "3"])).unwrap().interleave, 3);
        assert_eq!(nr_env(1), NR_ENV);
        assert_eq!(nr_env(3), "NR_DECKNR_VIT=1 NR_DECKNR_LOWRES=1 NR_DECKNR_INTERLEAVE=3");
        assert!(parse_opts(&s(&["g", "--upscale", "native"])).is_err());
        assert!(parse_opts(&s(&["g", "--fg", "yes"])).is_err());
        assert!(parse_opts(&s(&["g", "--bogus", "1"])).is_err());
        assert!(parse_opts(&s(&["--scale", "20"])).is_err());
        assert!(parse_opts(&s(&["g", "--scale"])).is_err());
    }

    #[test]
    fn scale_is_a_share_of_what_nr_receives() {
        // ROUTE.md 4: FSR Performance renders 640x400; 256x160 of it is 0.40
        assert_eq!(nr_scale(20, Layout::OptiScaler, "performance"), (0.40, (256, 160)));
        // the Vulkan layer gets 1280x800: 0.20
        assert_eq!(nr_scale(20, Layout::VulkanLayer, "performance"), (0.20, (256, 160)));
        // quality renders 854x534: 256/854 = 0.30
        assert_eq!(nr_scale(20, Layout::OptiScaler, "quality").0, 0.30);
        // clamped at 0.20 and 1
        assert_eq!(nr_scale(10, Layout::VulkanLayer, "performance").0, 0.20);
        assert_eq!(nr_scale(100, Layout::OptiScaler, "performance").0, 1.0);
    }

    #[test]
    fn fg_only_at_30_and_never_two() {
        let o = |fg, b| Opts { fg, base_fps: b, ..parse_opts(&s(&["g"])).unwrap() };
        assert_eq!(fg_choice(&o(None, None), "DX12", false).0, Fg::Off);
        assert_eq!(fg_choice(&o(None, Some(29)), "DX12", false).0, Fg::Off);
        assert_eq!(fg_choice(&o(None, Some(30)), "DX12", false).0, Fg::OptiScaler);
        assert_eq!(fg_choice(&o(None, Some(40)), "DX11", false).0, Fg::Lsfg);
        assert_eq!(fg_choice(&o(None, Some(40)), "DX12", true).0, Fg::Lsfg);
        assert_eq!(fg_choice(&o(Some(false), Some(60)), "DX12", false).0, Fg::Off);
        let (f, why) = fg_choice(&o(Some(true), Some(20)), "DX12", false);
        assert_eq!(f, Fg::OptiScaler);
        assert!(why[0].contains("artifacts"));
    }

    #[test]
    fn ini_values() {
        let pkg = "[Upscalers]\nDx11Upscaler=auto\nDx12Upscaler=auto\nVulkanUpscaler=auto\n\n[FrameGen]\nEnabled=auto\nFGInput=auto\nFGOutput=auto\n[OptiFG]\nHUDFix=auto\n[Plugins]\nLoadAsiPlugins=auto\n[Log]\nLogToFile=auto\nLogLevel=auto\n";
        let on = opti_ini(pkg, &Fg::OptiScaler, true);
        for (sec, k, v) in [("Upscalers", "Dx12Upscaler", "fsr31"), ("Upscalers", "Dx11Upscaler", "fsr31"), ("FrameGen", "Enabled", "true"), ("FrameGen", "FGInput", "upscaler"), ("FrameGen", "FGOutput", "fsrfg"), ("OptiFG", "HUDFix", "true"), ("Log", "LogToFile", "true"), ("Plugins", "LoadAsiPlugins", "true")] {
            assert_eq!(dlss5_optiscaler::ini_get(&on, sec, k).as_deref(), Some(v), "{sec}.{k}");
        }
        let off = opti_ini(pkg, &Fg::Lsfg, false);
        assert_eq!(dlss5_optiscaler::ini_get(&off, "FrameGen", "Enabled").as_deref(), Some("false"));
        assert_eq!(dlss5_optiscaler::ini_get(&off, "FrameGen", "FGInput").as_deref(), Some("auto"));
        assert_eq!(dlss5_optiscaler::ini_get(&off, "Plugins", "LoadAsiPlugins").as_deref(), Some("auto"));
    }

    const NR_TPL_A: &str = "[Network]\r\n; the network\r\nModel = CC_SILVER_AARDWOLD\r\nRdna2Int8 = 0\r\n[RenoDX]\r\nEnabled = 0\r\nNeuralUplift = 0\r\nNRHookPoint = 2\r\nNRResolutionScale = 1.00\r\n; NRFollowInputRes = 1 means ...\r\nNRFollowInputRes = 0\r\n[GPU]\r\nArchitecture = auto\r\n";

    #[test]
    fn nr_ini_keys_and_line_ends() {
        let t = nr_ini(NR_TPL_A, Layout::OptiScaler, 0.4).unwrap();
        for want in ["Model = CC_SMALL_FP8", "Rdna2Int8 = 1", "Architecture = rdna2", "NRHookPoint = 1", "NRResolutionScale = 0.40", "Enabled = 1", "NeuralUplift = 1"] {
            assert!(t.split("\r\n").any(|l| l == want), "{want}");
        }
        assert!(t.contains("; NRFollowInputRes = 1 means"));
        assert!(!t.replace("\r\n", "").contains('\n'));
        // the Vulkan layer keeps hook point 2 (Present)
        assert!(nr_ini(NR_TPL_A, Layout::VulkanLayer, 0.2).unwrap().contains("NRHookPoint = 2"));
        // a template without a key: refused
        assert!(nr_ini("[Network]\nModel = x\n", Layout::OptiScaler, 0.4).unwrap_err().contains("layout changed"));
    }

    /// A fake Deck: a game folder, an unpacked OptiScaler, an NR package and a model.
    struct Fake {
        t: TestDir,
        game: Found,
        det: Detected,
        pkg: PathBuf,
        nr: PathBuf,
        model: PathBuf,
    }

    fn fake(tag: &str, api: &str) -> Fake {
        let t = TestDir::new(tag);
        let folder = t.path("home/.local/share/Steam/steamapps/common/Game");
        t.write(&folder.join("Game.exe"), "MZ");
        t.write(&folder.join("dxgi.dll"), "GAME'S OWN");
        t.write(&folder.join("Licenses/README.txt"), "game licence");
        let pkg = t.path("pkg");
        t.write(&pkg.join("OptiScaler.dll"), "OPTI");
        t.write(&pkg.join("OptiScaler.ini"), "[Upscalers]\nDx12Upscaler=auto\n[FrameGen]\nEnabled=auto\n[Plugins]\nLoadAsiPlugins=auto\n");
        t.write(&pkg.join("D3D12_Optiscaler/D3D12Core.dll"), "core");
        t.write(&pkg.join("Licenses/FidelityFX_v2_LICENSE.md"), "mit");
        t.write(&pkg.join("setup_linux.sh"), "#!/bin/sh");
        t.write(&pkg.join("!! EXTRACT ALL FILES TO GAME FOLDER !!"), "");
        let nr = t.path("nrpkg");
        for (rel, body) in [
            ("dlssnr-amd/shaders-rdna2-int8/g_gemmdk0.spv", "spv"),
            ("dlssnr-amd/lang/en.txt", "en"),
            ("LICENSE", "PolyForm"),
            ("NOTICE", "Required Notice"),
            ("CREDITS.txt", "credits"),
            ("optiscaler/asi/dlssnr-amd.asi", "ASI"),
            ("optiscaler/asi/nr_present_probe.exe", "MZ"),
            ("vulkan/vulkan-1.dll", "LOADER"),
            ("reshade/ReShade64.dll", "RS"),
            ("reshade/ReShade.ini", "[GENERAL]"),
            ("reshade/ReShadePreset.ini", "Techniques="),
            ("reshade/dlssnr_amd.addon64", "ADDON"),
            ("reshade/vk-override/implicit_layer/ReShade64.json", "{}"),
            ("reshade/reshade-shaders/Shaders/x.fx", "fx"),
            ("ini/dlssnr-amd-optiscaler-renodx.ini", NR_TPL_A),
            ("ini/dlssnr-amd-addon.ini", NR_TPL_A),
        ] {
            t.write(&nr.join(rel), body);
        }
        let model = t.path("model/CC_SMALL_FP8.bin");
        t.write(&model, "WEIGHTS");
        let game = Found { name: "Game".into(), id: "1245620".into(), folder: folder.clone(), store: Store::Steam, prefix: None, flatpak: false };
        let det = Detected { exe: Some(folder.join("Game.exe")), api: api.into(), why: "test".into(), bits: Some(64) };
        Fake { t, game, det, pkg, nr, model }
    }

    fn target(f: &Fake) -> Target {
        Target { game: f.game.clone(), det: f.det.clone() }
    }

    fn nr_off() -> Opts {
        Opts { nr: false, base_fps: Some(40), ..parse_opts(&s(&["Game"])).unwrap() }
    }

    fn nr_on() -> Opts {
        Opts { base_fps: Some(40), ..parse_opts(&s(&["Game"])).unwrap() }
    }

    fn env() -> Env {
        Env { deck: true, unpacker: Some(Unpacker { path: PathBuf::from("/usr/bin/bsdtar"), bsdtar: true }), nr_packaged: true, model_ready: true }
    }

    fn fetched(f: &Fake, nr: bool) -> Fetched {
        Fetched { opti: f.pkg.clone(), nr: nr.then(|| (f.nr.clone(), f.model.clone())) }
    }

    #[test]
    fn refusals_come_before_anything_is_written() {
        let f = fake("deck-refuse", "DX12");
        let t = target(&f);
        let l = Lsfg::default();
        let before = fs::read_dir(&f.game.folder).unwrap().count();
        assert!(plan(&t, &Env { deck: false, ..env() }, &nr_off(), &l, None).unwrap_err().contains("not a Steam Deck"));
        // a build without the NR pin: the honest refusal, and --nr off still works
        let e = plan(&t, &Env { nr_packaged: false, ..env() }, &nr_on(), &l, None).unwrap_err();
        assert!(e.contains("not packaged") && e.contains("--nr off"));
        assert!(plan(&t, &Env { nr_packaged: false, ..env() }, &nr_off(), &l, None).is_ok());
        assert!(plan(&t, &Env { model_ready: false, ..env() }, &nr_on(), &l, None).unwrap_err().contains("python3"));
        assert!(plan(&t, &Env { unpacker: None, ..env() }, &nr_off(), &l, None).unwrap_err().contains("bsdtar"));
        let mut t32 = target(&f);
        t32.det.bits = Some(32);
        assert!(plan(&t32, &env(), &nr_off(), &l, None).unwrap_err().contains("64-bit"));
        let mut gl = target(&f);
        gl.det.api = "OpenGL".into();
        assert!(plan(&gl, &env(), &nr_off(), &l, None).unwrap_err().contains("OpenGL"));
        // a foreign OptiScaler (fgmod's) in the folder
        f.t.write(&f.game.folder.join("OptiScaler.ini"), "[Upscalers]");
        let fgm = f.t.path("home/fgmod");
        f.t.mkdir(&fgm);
        let e = plan(&t, &env(), &nr_off(), &l, Some(&fgm)).unwrap_err();
        assert!(e.contains("Decky-Framegen") && e.contains("OptiScaler.ini"));
        fs::remove_file(f.game.folder.join("OptiScaler.ini")).unwrap();
        assert_eq!(fs::read_dir(&f.game.folder).unwrap().count(), before);
        let p = plan(&t, &env(), &nr_off(), &l, Some(&fgm)).unwrap();
        assert!(p.warnings[0].contains("fgmod"));
    }

    fn assert_restored(root: &Path) {
        assert_eq!(fs::read(root.join("dxgi.dll")).unwrap(), b"GAME'S OWN");
        assert_eq!(fs::read(root.join("Licenses/README.txt")).unwrap(), b"game licence");
        for gone in ["Licenses/FidelityFX_v2_LICENSE.md", "D3D12_Optiscaler", "OptiScaler.ini", "OptiScaler", NR_DIR, NR_INI, "vulkan-1.dll", "winmm.dll", "reshade-shaders", "vk-override", "ReShade.ini", MANIFEST] {
            assert!(!root.join(gone).exists(), "{gone}");
        }
    }

    #[test]
    fn nr_off_install_then_uninstall_restores_everything() {
        let f = fake("deck-install", "DX12");
        let p = plan(&target(&f), &env(), &nr_off(), &Lsfg::default(), None).unwrap();
        assert_eq!(p.fg, Fg::OptiScaler);
        let mut out = Vec::new();
        let done = install(&p, &f.game, &Lsfg::default(), &mut |_| Ok(fetched(&f, false)), &mut |l| out.push(l.to_string())).unwrap();
        let root = &done.root;
        assert_eq!(fs::read(root.join("dxgi.dll")).unwrap(), b"OPTI");
        assert!(root.join("D3D12_Optiscaler/D3D12Core.dll").is_file());
        assert!(!root.join("setup_linux.sh").exists() && !root.join(NR_DIR).exists());
        let ini = fs::read_to_string(root.join("OptiScaler.ini")).unwrap();
        assert_eq!(dlss5_optiscaler::ini_get(&ini, "FrameGen", "FGOutput").as_deref(), Some("fsrfg"));
        assert_eq!(dlss5_optiscaler::ini_get(&ini, "Plugins", "LoadAsiPlugins").as_deref(), Some("auto"));
        let (_, v) = record::load(root).unwrap();
        assert_eq!((v["path"].as_str(), v["deck"]["fg"].as_str(), v["deck"]["nr"].as_bool()), (Some(ROUTE), Some("optiscaler"), Some(false)));
        assert!(done.lines.iter().any(|l| l.ends_with("WINEDLLOVERRIDES=\"dxgi=n,b\" %command%")));
        install(&p, &f.game, &Lsfg::default(), &mut |_| Ok(fetched(&f, false)), &mut |_| {}).unwrap();
        let lines = record::uninstall(root).unwrap();
        assert!(lines.iter().any(|l| l.contains("restored the game's dxgi.dll")));
        assert_restored(root);
    }

    #[test]
    fn nr_layout_a_optiscaler_plugin() {
        let f = fake("deck-nr-a", "DX12");
        let p = plan(&target(&f), &env(), &nr_on(), &Lsfg::default(), None).unwrap();
        assert_eq!(p.layout, Layout::OptiScaler);
        assert!(p.lines.iter().any(|l| l.contains("256x160") && l.contains("0.40")));
        let done = install(&p, &f.game, &Lsfg::default(), &mut |_| Ok(fetched(&f, true)), &mut |_| {}).unwrap();
        let root = &done.root;
        assert_eq!(fs::read(root.join(NR_ASI)).unwrap(), b"ASI");
        assert_eq!(fs::read(root.join("dlssnr-amd/CC_SMALL_FP8.bin")).unwrap(), b"WEIGHTS");
        for f in ["dlssnr-amd/shaders-rdna2-int8/g_gemmdk0.spv", "dlssnr-amd/LICENSE", "dlssnr-amd/NOTICE", "dlssnr-amd/CREDITS.txt", "dlssnr-amd/nr_present_probe.exe", "dlssnr-amd/dlssnr-amd.default.ini"] {
            assert!(root.join(f).is_file(), "{f}");
        }
        assert!(!root.join("vulkan-1.dll").exists());
        let nri = fs::read_to_string(root.join(NR_INI)).unwrap();
        assert!(nri.contains("NRHookPoint = 1") && nri.contains("NRResolutionScale = 0.40"));
        let oi = fs::read_to_string(root.join("OptiScaler.ini")).unwrap();
        assert_eq!(dlss5_optiscaler::ini_get(&oi, "Plugins", "LoadAsiPlugins").as_deref(), Some("true"));
        assert!(done.lines.iter().any(|l| l.contains("WINEDLLOVERRIDES=\"dxgi=n,b\" NR_DECKNR_VIT=1 NR_DECKNR_LOWRES=1 NR_DECKNR_INTERLEAVE=2 %command%")));
        assert!(done.lines.iter().any(|l| l.contains("OptiScaler 10 nightly")));
        // the runtime's logs go with the uninstall
        fs::write(root.join("dlssnr-amd.log"), "log").unwrap();
        record::uninstall(root).unwrap();
        assert!(!root.join("dlssnr-amd.log").exists());
        assert_restored(root);
    }

    #[test]
    fn nr_layout_b_vulkan_layer() {
        let f = fake("deck-nr-b", "Vulkan");
        f.t.write(&f.game.folder.join("ReShade.ini"), "THE GAME'S");
        let p = plan(&target(&f), &env(), &nr_on(), &Lsfg::default(), None).unwrap();
        assert_eq!((p.layout, p.proxy, p.nr_scale.0), (Layout::VulkanLayer, "winmm.dll", 0.20));
        let done = install(&p, &f.game, &Lsfg::default(), &mut |_| Ok(fetched(&f, true)), &mut |_| {}).unwrap();
        let root = &done.root;
        for f in ["vulkan-1.dll", "ReShade64.dll", "dlssnr_amd.addon64", "vk-override/implicit_layer/ReShade64.json", "reshade-shaders/Shaders/x.fx", "winmm.dll", "dlssnr-amd/CC_SMALL_FP8.bin"] {
            assert!(root.join(f).is_file(), "{f}");
        }
        assert!(!root.join(NR_ASI).exists());
        assert!(fs::read_to_string(root.join(NR_INI)).unwrap().contains("NRHookPoint = 2"));
        assert!(done.lines.iter().any(|l| l.contains("WINEDLLOVERRIDES=\"vulkan-1=n,b;winmm=n,b\" NR_DECKNR_VIT=1")));
        record::uninstall(root).unwrap();
        assert_eq!(fs::read(root.join("ReShade.ini")).unwrap(), b"THE GAME'S");
        fs::remove_file(root.join("ReShade.ini")).unwrap();
        assert_restored(root);
    }

    #[test]
    fn a_bad_download_or_package_writes_nothing() {
        let f = fake("deck-baddl", "DX12");
        let p = plan(&target(&f), &env(), &nr_on(), &Lsfg::default(), None).unwrap();
        let e = install(&p, &f.game, &Lsfg::default(), &mut |_| Err("SHA-256 mismatch".into()), &mut |_| {}).err().unwrap();
        assert!(e.contains("SHA-256"));
        // an NR package missing its asi is caught before the first write
        fs::remove_file(f.nr.join("optiscaler/asi/dlssnr-amd.asi")).unwrap();
        let e = install(&p, &f.game, &Lsfg::default(), &mut |_| Ok(fetched(&f, true)), &mut |_| {}).err().unwrap();
        assert!(e.contains("dlssnr-amd.asi") && e.contains("Nothing was written"));
        let empty = f.t.path("empty");
        f.t.mkdir(&empty);
        assert!(install(&p, &f.game, &Lsfg::default(), &mut |_| Ok(Fetched { opti: empty.clone(), nr: None }), &mut |_| {}).is_err());
        assert_eq!(fs::read(f.game.folder.join("dxgi.dll")).unwrap(), b"GAME'S OWN");
        assert!(!f.game.folder.join(MANIFEST).exists());
    }

    #[test]
    fn vulkan_game_gets_winmm_and_lsfg() {
        let f = fake("deck-vk", "Vulkan");
        let h = crate::scan::Home::at(&f.t.path("home"));
        f.t.write(&h.home.join(".lsfg"), "#!/bin/sh");
        let l = deck_fg::detect_lsfg(&h, &f.t.path("root"), &[]);
        let p = plan(&target(&f), &env(), &nr_off(), &l, None).unwrap();
        assert_eq!((p.proxy, &p.fg), ("winmm.dll", &Fg::Lsfg));
        assert!(launch_lines(&p, &f.game, &l)[1].contains("WINEDLLOVERRIDES=\"winmm=n,b\" ~/.lsfg %command%"));
        assert!(p.lines.iter().any(|x| x.contains("active_in = \"Game.exe\"")));
    }

    #[test]
    fn pin_comes_from_the_build() {
        // tests are built without DLSS5_DECK_NR_SHA256 unless the release sets it
        match option_env!("DLSS5_DECK_NR_SHA256") {
            Some(h) if h.len() == 64 => assert_eq!(NR_RUNTIME.unwrap().sha256, h),
            _ => assert!(NR_RUNTIME.is_none()),
        }
        assert!(NR_ZIP.starts_with("dlss5-deck-nr-runtime-v") && NR_ZIP.ends_with(".zip"));
        assert_eq!(model_sha().len(), 64);
    }

    /// Live: the pinned archive downloads, matches its SHA-256 and unpacks
    /// with whatever unpacker PATH has. `cargo test -- --ignored live_`
    #[test]
    #[ignore]
    fn live_optiscaler_fetch() {
        let t = TestDir::new("deck-live");
        let dl = Dl::new(t.path("cache")).unwrap();
        let u = find_unpacker().expect("7zz, 7z, 7za or bsdtar on PATH");
        let dir = fetch_optiscaler(&dl, &u, &mut |l| println!("{l}")).unwrap();
        let files = package_files(&dir);
        println!("{files:?}");
        for want in ["OptiScaler.dll", "OptiScaler.ini", "amd_fidelityfx_framegeneration_dx12.dll", "D3D12_Optiscaler/D3D12Core.dll"] {
            assert!(files.iter().any(|f| f == want), "{want}");
        }
        assert!(!files.iter().any(|f| f.ends_with(".sh") || f.ends_with(".bat")));
        let ini = opti_ini(&fs::read_to_string(dir.join("OptiScaler.ini")).unwrap(), &Fg::OptiScaler, true);
        assert_eq!(dlss5_optiscaler::ini_get(&ini, "FrameGen", "FGInput").as_deref(), Some("upscaler"));
        assert_eq!(dlss5_optiscaler::ini_get(&ini, "Plugins", "LoadAsiPlugins").as_deref(), Some("true"));
    }

    /// Live, against the locally built NR zip (DECK_NR_ZIP=<path>): the
    /// real templates take every Deck key, and the files ROUTE.md names exist.
    #[test]
    #[ignore]
    fn live_nr_package_layout() {
        let Some(zip) = std::env::var_os("DECK_NR_ZIP") else { panic!("set DECK_NR_ZIP") };
        let t = TestDir::new("deck-live-nr");
        unzip(Path::new(&zip), &t.path("x")).unwrap();
        let top = fs::read_dir(t.path("x")).unwrap().flatten().next().unwrap().path();
        let model = t.path("CC_SMALL_FP8.bin");
        fs::write(&model, "m").unwrap();
        let f = fake("deck-live-nr-game", "DX12");
        for (api, layout) in [("DX12", Layout::OptiScaler), ("Vulkan", Layout::VulkanLayer)] {
            let mut tg = target(&f);
            tg.det.api = api.into();
            let p = plan(&tg, &env(), &nr_on(), &Lsfg::default(), None).unwrap();
            assert_eq!(p.layout, layout);
            let n = prepare_nr(&p, &top, &model).unwrap();
            println!("{api}: {} files", n.copies.len());
            assert!(n.ini.contains("Rdna2Int8 = 1") && n.ini.contains("Architecture = rdna2"));
        }
    }

    #[test]
    fn unzip_uses_real_paths_and_refuses_escapes() {
        use dlss5_core::py::zip::ZipOut;
        let t = TestDir::new("deck-unzip");
        let good = t.path("good.zip");
        let mut z = ZipOut::create(&good).unwrap();
        z.writestr("top/dlssnr-amd/a.spv", b"spv").unwrap();
        z.writestr("top/LICENSE", b"L").unwrap();
        z.close().unwrap();
        let dest = t.path("out dir");
        unzip(&good, &dest).unwrap();
        assert_eq!(fs::read(dest.join("top/dlssnr-amd/a.spv")).unwrap(), b"spv");
        let bad = t.path("bad.zip");
        let mut z = ZipOut::create(&bad).unwrap();
        z.writestr("top/ok.txt", b"x").unwrap();
        z.writestr("../escape.txt", b"x").unwrap();
        z.close().unwrap();
        let dest2 = t.path("out2");
        assert!(unzip(&bad, &dest2).unwrap_err().contains("leaves the folder"));
        assert!(!dest2.exists() && !t.path("escape.txt").exists());
    }

    #[test]
    fn unpacker_arguments() {
        let a = Unpacker { path: PathBuf::from("/usr/bin/bsdtar"), bsdtar: true }.args(Path::new("/c/o.7z"), Path::new("/c/out"));
        assert_eq!(a, ["-xf", "/c/o.7z", "-C", "/c/out"]);
        let z = Unpacker { path: PathBuf::from("/usr/bin/7z"), bsdtar: false };
        assert_eq!(z.args(Path::new("/c/o.7z"), Path::new("/c/out")), ["x", "-y", "-o/c/out", "/c/o.7z"]);
    }
}
