//! dlss5_autopilot.py: the entry point - the command line, and how the
//! window starts.
//!
//! `main(argv, core, out, start_window)` is the whole entry: the CLI's
//! parsing and dispatch, and with no command the `start_window` callback
//! (the egui layer passes the real window in; its return is the exit code).
//! Every machine call goes through `AppCore` (`Real` is the ported crates);
//! output goes through `Out` (stdout, stderr, and attaching to the calling
//! terminal - the exe is built without a console of its own).

#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pj, J};
use dlss5_core::py::{self as py, path as pp};
use dlss5_dlss::{self as dlss, community};
use dlss5_games::Game;
use dlss5_installbase::Options;

pub const VERSION: &str = dlss5_update::VERSION;

/// The module docstring --help prints.
pub const DOC: &str = r#"DLSS 5 Autopilot - entry point.

GUI:            dlss5-autopilot.exe
Command line:   dlss5-autopilot.exe "D:\Games\Game" [--check | --remove]
                                                    [--route native|upstream|optiscaler|renodx|bridge|feeder|standalone|uplift|remix|amd|foveated]
                                                    [--dxvk | --no-dxvk] [--remix-swap] [--vr]
                                                    [--no-gpu-pref]
                                                    [--opti-build y4my4my4m|wilsjo2|wilsjo2-mfg|janblade|jlrouzies]
                                                    [--feed-helper]
                                                    [--own-fg "D:\Downloads\version.dll" | sm86 | enabler]
                                                    [--vr-headset | --no-vr-headset] [--fps-cap 60]
                                                    [--highlight-protect | --no-highlight-protect]
                                                    [--own dlssnr|optiscaler|reshade|feeder="D:\Downloads\file"]
                dlss5-autopilot.exe --video ["D:\DLSS5 Player"]  the video player
                dlss5-autopilot.exe --mirror "window title" | "screen 1"  (experimental)
                dlss5-autopilot.exe --clip "D:\Games\Game\game.exe" [--seconds 20]
                dlss5-autopilot.exe --self-check  what this build carries

--clip records a before/after MP4 of the running game into
Videos\DLSS5-Autopilot: DLSS 5 on, off, on, labelled, by pressing
ReShade's effect toggle key (Scroll Lock unless you changed it) twice.

--mirror (experimental) runs DLSS 5 over another window, or a whole
monitor ("screen 1"), through a click-through copy of it with the feeder
route installed beside it. It shares the graphics card with what it shows,
so it refuses to start while a game is running. Ctrl+Alt+Shift+M closes
it; --mirror --remove takes its install out again.

--route amd runs DLSS 5's neural-rendering network on an AMD Radeon card
through TheAutomatic's DLSSNR-AMD, on Vulkan - NVIDIA's runtime is not
used. A 64-bit game with a DLSS, FSR or XeSS option gets it as an
OptiScaler plugin (End opens NR Control); other DirectX 10/11/12 games get
it through ReShade. RDNA4 (RX 9000) is its main target; RDNA3 and RDNA3.5
run it as experimental.

--route foveated installs ClarkCheekyKent's CheekyFoveatedDLSS: the game's
own DLSS at full cost in the centre of the frame and cheaper at the edges,
for ultrawide screens and VR, with the neural pass in the same place (F8
opens its menu). It needs a 64-bit DirectX 11/12 or Vulkan game that
already uses DLSS (SR); VR games with DLSS work the same way, per its
author. Its OpenXR layer has an installer of its own, which this tool
does not run. No ReShade.

--dxvk runs a D3D11 game on Vulkan through DXVK, with ReShade as a Vulkan
layer instead of a DLL inside the game. Games known to need it (MGS V) get
it by default; --no-dxvk turns that off.

--remix-swap applies to --route remix only: when the game's RTX Remix mod
ships a runtime with no DLSS 5 neural pass, replace it with a community
build that has one. Experimental - it also replaces whatever game-specific
fixes the mod's own runtime carried.

--vr registers ReShade's OpenXR layer as well, for a game that draws
through OpenXR. The desktop window is only a mirror, so a proxy DLL on its
own changes nothing in the headset; OpenVR/SteamVR titles are not reached
either way. The registration is per user rather than per game, and the
last VR uninstall removes it.

--no-gpu-pref leaves Windows' graphics setting alone. By default, on a
machine with an NVIDIA card and another GPU (a laptop), the game - and the
feeder's helper process - are set to High performance so they draw on the
NVIDIA card; a choice already made there is kept, --remove takes it out.

--opti-build applies to --route optiscaler only and picks a fork other
than Dagherbou's: y4my4my4m (multi-pass, multi-frame generation),
wilsjo2 (the neural pass before the upscaler - installed with that
placement switched on, which is off in the fork's own default), or
wilsjo2-mfg (the same, from that fork's RTX 40 multi-frame generation
package; refused on a card known not to be an RTX 40), or janblade (a fork
of wilsjo2's, the same placement), or jlrouzies (wilsjo2's, with the
neural-rendering settings in OptiScaler.ini applied while the game runs).

--feed-helper applies to --route feeder on a 64-bit game: DLSS runs in
host64\dlss5-feed-host64.exe instead of the game's own process, for a game
whose process cannot start it (feeder 1.18.0 and newer).

--own-fg applies to --route optiscaler on a D3D12 game only: frame
generation files you downloaded yourself - dlssg_for_sm86 (its version.dll,
with dlssg_sm86.ini beside it, or one of its alternatives\ proxies with the
ini copied beside it) or DLSS Enabler (its version.dll). Give the path of
the dll the first time; the tool keeps a copy, and after that its name is
enough: sm86, sm86-winmm, sm86-dxgi, sm86-d3d12, sm86-dbghelp or enabler.
Experimental, and out again on --remove.

--vr-headset applies with --vr to a 64-bit game on the ReShade routes:
ReShade goes in as its OpenXR layer only, with no proxy DLL beside the
game. Untested.

--fps-cap applies to --route optiscaler only: OptiScaler holds the game at
that many frames per second (1-1000); 0 takes the cap off.

--highlight-protect applies to --route feeder and bridge only: a shader
after the neural pass that keeps bright skies, lamps and fire from being
flattened by it.

A reinstall keeps the last install's headset mode, frame cap and highlight
protection unless one of these flags is given.

--own puts a file you downloaded yourself in place of the download for
one component: --own dlssnr="D:\Downloads\nvngx_dlssnr.dll". The kinds are
dlssnr, optiscaler (its .zip or .7z), reshade (ReShade64.dll or
ReShade32.dll) and feeder (its .addon64 or .addon32); give --own once for
each. Every file is checked against the game, the route and the card
before anything is written.

--self-check says whether this build carries its translations, the
highlight shader, the probe add-ons and the mirror helper; exit code 1
when one is missing.
"#;

/// stdout, stderr and the console.
pub trait Out {
    /// _console(): attach to the calling terminal (the exe has no console)
    fn console(&mut self);
    fn out(&mut self, s: &str);
    fn err(&mut self, s: &str);
}

/// What dlss.detect answers, as far as the command line reads it.
#[derive(Clone, Debug, Default)]
pub struct Support {
    pub recommended: String,
    pub options: Vec<String>,
    pub native_dlss: bool,
    pub upscaler: String,
    pub reason: String,
    pub evidence: Vec<String>,
    pub upscaler_evidence: Vec<String>,
}

/// What install() reports back to the command line.
#[derive(Clone, Debug, Default)]
pub struct Installed {
    pub written: usize,
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
}

/// Every machine call the command line makes.
pub trait AppCore {
    fn games_manual(&self, target: &str) -> PyResult<Game>;
    fn wants_dxvk(&self, g: &Game) -> PyResult<Option<String>>;
    fn gpu_detect(&self) -> PyResult<(Option<String>, Option<i64>)>;
    fn driver_version(&self) -> PyResult<Option<String>>;
    fn community_cached(&self) -> PyResult<J>;
    fn dlss_detect(&self, g: &Game, sm: Option<i64>, driver: Option<&str>, shared: &J) -> PyResult<Support>;
    fn reliability(&self, g: &Game, route: &str) -> PyResult<(String, String)>;
    fn other_vendor(&self) -> PyResult<Option<String>>;
    fn check_supported(&self, g: &Game) -> PyResult<(bool, String)>;
    fn no_dlss_here(&self) -> PyResult<Option<String>>;
    fn own_fg_refusal(&self, root: &str, opt: &Options) -> PyResult<String>;
    fn launcher_warning(&self, g: &Game) -> PyResult<String>;
    /// prefs.find_renodx()'s local file, when there is one
    fn find_renodx(&self) -> PyResult<Option<String>>;
    fn plan(&self, g: &Game, opt: &Options) -> PyResult<Vec<String>>;
    fn mfg_warnings(&self, g: &Game, opt: &Options, root: &str) -> PyResult<Vec<String>>;
    fn gpu_pref_line(&self, root: &str, g: &Game, opt: &Options) -> PyResult<String>;
    fn overlay_key_name(&self, default: &str) -> PyResult<String>;
    fn ownfg_stored(&self, key: &str) -> PyResult<bool>;
    /// (key, files) for the dll the person gave
    fn ownfg_identify(&self, path: &str) -> PyResult<(String, Vec<(String, String)>)>;
    fn ownfg_store(&self, key: &str, files: &[(String, String)]) -> PyResult<()>;
    fn vulkan_games_or_none(&self) -> PyResult<J>;
    fn vulkan_cleanup_machine(&self, vulkan_games: &J) -> PyResult<bool>;
    fn uninstall(&self, g: &Game, log: &mut dyn FnMut(&str)) -> PyResult<()>;
    fn install(&self, g: &Game, opt: &mut Options, log: &mut dyn FnMut(&str), prog: &mut dyn FnMut(i64, &str))
               -> PyResult<Installed>;
    fn video_default_dir(&self) -> PyResult<String>;
    fn video_prepare(&self, folder: &str, log: &mut dyn FnMut(&str), prog: &mut dyn FnMut(i64, &str))
                     -> PyResult<Game>;
    fn mirror_default_dir(&self) -> PyResult<String>;
    fn mirror_targets(&self) -> PyResult<Vec<String>>;
    fn mirror_prepare(&self, folder: &str, log: &mut dyn FnMut(&str)) -> PyResult<Game>;
    fn mirror_ready(&self, folder: &str) -> PyResult<bool>;
    fn mirror_start(&self, folder: &str, target: &str) -> PyResult<()>;
    /// installer.options_from_manifest(): the last install's settings
    fn options_from_manifest(&self, root: &str) -> PyResult<Option<Options>>;
    /// installer.preview(g, opt).blockers
    fn preview_blockers(&self, g: &Game, opt: &Options) -> PyResult<Vec<String>>;
    /// clip.record(target, seconds): the MP4's path
    fn clip_record(&self, target: &str, seconds: f64, log: &mut dyn FnMut(&str)) -> PyResult<String>;
    /// (name, what, present) for each file the exe must carry
    fn self_check_rows(&self) -> PyResult<Vec<(String, String, bool)>>;
    /// installer.own_file_problem(kind, path, g, opt)
    fn own_file_problem(&self, kind: &str, path: &str, g: &Game, opt: &Options) -> PyResult<String>;
}

fn label_of(route: &str) -> PyResult<&'static str> {
    dlss::LABELS
        .iter()
        .find(|(k, _)| *k == route)
        .map(|(_, v)| *v)
        .ok_or_else(|| PyErr::new("KeyError", py::repr::repr_str(route)))
}

fn upscaler_name(k: &str) -> PyResult<&'static str> {
    dlss::UPSCALER_NAMES
        .iter()
        .find(|(a, _)| *a == k)
        .map(|(_, v)| *v)
        .ok_or_else(|| PyErr::new("KeyError", py::repr::repr_str(k)))
}

/// f"{s:<n}"
fn ljust(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len >= n {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(n - len))
    }
}

fn prog_line(p: i64, m: &str) -> String {
    format!("\r  {p:>3}%  {}", ljust(m, 60))
}

fn api_s(g: &Game) -> Option<String> {
    g.api.as_str().map(String::from)
}

/// The command line's options, as `main` parsed them.
#[derive(Clone, Debug, Default)]
pub struct Cli {
    pub remove: bool,
    pub check: bool,
    pub route: String,
    pub dxvk: Option<bool>,
    pub remix_swap: bool,
    pub vr: bool,
    pub opti_build: String,
    pub gpu_pref: bool,
    pub own_fg: String,
    pub feed_helper: bool,
    pub vr_headset: Option<bool>,
    pub fps_cap: Option<i64>,
    pub highlight_protect: Option<bool>,
    /// --own kind=path, in the order given (a kind given twice: the last)
    pub own_files: Vec<(String, String)>,
}

/// Headset mode, frame cap and highlight protect for this run: the flag
/// when one was given, else the last install's record - a command-line
/// reinstall used to drop what the window had set. Each only where it
/// applies. Returns (vr_headset, fps_cap, highlight_protect, strength,
/// threshold) and the lines to print.
pub fn settings(route: &str, vr: bool, prev: Option<&Options>, a: &Cli) -> ((bool, i64, bool, i64, i64), Vec<String>) {
    let hs = a.vr_headset.unwrap_or_else(|| prev.map(|p| p.vr_headset).unwrap_or(false));
    let cap = a.fps_cap.unwrap_or_else(|| prev.map(|p| p.fps_cap).unwrap_or(0));
    let hp = a.highlight_protect.unwrap_or_else(|| prev.map(|p| p.highlight_protect).unwrap_or(false));
    let applies_hs = vr && ![dlss::OPTI, dlss::REMIX, dlss::AMD].contains(&route);
    let applies_cap = route == dlss::OPTI;
    let applies_hp = dlss5_installer::HP_ROUTES.contains(&route);
    let mut lines = Vec::new();
    if a.vr_headset == Some(true) && !applies_hs {
        lines.push("note    : --vr-headset applies with --vr on the ReShade routes only; ignored here".to_string());
    }
    if a.fps_cap.unwrap_or(0) != 0 && !applies_cap {
        lines.push("note    : --fps-cap applies to --route optiscaler only; ignored here".to_string());
    }
    if a.highlight_protect == Some(true) && !applies_hp {
        lines.push("note    : --highlight-protect applies to --route feeder and bridge only; ignored here".to_string());
    }
    let (hs, cap, hp) = (hs && applies_hs, if applies_cap { cap } else { 0 }, hp && applies_hp);
    let mut kept = Vec::new();
    if hs && a.vr_headset.is_none() {
        kept.push("VR headset mode".to_string());
    }
    if cap != 0 && a.fps_cap.is_none() {
        kept.push(format!("frame cap {cap} fps"));
    }
    if hp && a.highlight_protect.is_none() {
        kept.push("highlight protect".to_string());
    }
    if !kept.is_empty() {
        lines.push(format!("kept    : {} (from the last install)", kept.join(", ")));
    }
    let dial = |f: fn(&Options) -> i64| if hp { prev.map(f).unwrap_or(-1) } else { -1 };
    ((hs, cap, hp, dial(|p| p.highlight_strength), dial(|p| p.highlight_threshold)), lines)
}

pub fn cli(c: &dyn AppCore, out: &mut dyn Out, target: &str, a: &Cli, game: Option<Game>) -> PyResult<i32> {
    let p = |out: &mut dyn Out, s: &str| out.out(&format!("{s}\n"));
    let g = match game {
        Some(g) => g,
        None => c.games_manual(target)?,
    };
    if g.exe.is_none() {
        out.err(&format!("error: no executable found in {target}\n"));
        return Ok(1);
    }
    let need = c.wants_dxvk(&g)?;
    let use_dxvk = a.dxvk.unwrap_or(need.as_deref().map(|n| !n.is_empty()).unwrap_or(false));
    let (card, sm) = c.gpu_detect()?;
    let driver = c.driver_version()?;
    let shared = c.community_cached()?;
    let mut sup = c.dlss_detect(&g, sm, driver.as_deref(), &shared)?;
    let (mut level, mut why_rel) = c.reliability(&g, &sup.recommended)?;
    p(out, &format!("game    : {}", g.name.py_str()));
    if let Some(card) = card.as_deref().filter(|c| !c.is_empty()) {
        let drv = c.driver_version()?;
        let tail = match drv.as_deref() {
            Some(d) if !d.is_empty() => format!("  driver {d}"),
            _ => String::new(),
        };
        p(out, &format!("gpu     : {card} ({}){tail}", dlss5_gpu::label(sm)));
        // ...the warning itself is printed after --route has had its say,
        // a few lines below: it depends on which route is actually used.
    } else {
        let vendor = c.other_vendor()?;
        if vendor.as_deref() == Some("AMD") {
            p(out, "gpu     : no NVIDIA card detected");
            for line in py::splitlines(dlss5_gpu::AMD_ANSWER) {
                p(out, &format!("          {}", py::strip(line)));
            }
        } else {
            p(out, "gpu     : no NVIDIA card detected - dlss5 will not run");
        }
    }
    let has_card = card.as_deref().map(|c| !c.is_empty()).unwrap_or(false);
    let exe = g.exe.clone().unwrap_or_default();
    p(out, &format!("exe     : {exe}"));
    p(out, &format!("arch    : {}   API: {} ({})", g.bit_label(), pj::py_str(&g.api), pj::py_str(&g.api_why)));
    if !a.route.is_empty() {
        if !sup.options.contains(&a.route) {
            out.err(&format!(
                "error: route '{}' is not available for this game (options: {})\n",
                a.route,
                sup.options.join(", ")
            ));
            return Ok(1);
        }
        sup.recommended = a.route.clone();
        // An explicit --route is the answer; the reason and the outlook
        // belong to the recommendation it just overrode - printing either
        // would describe a route this run is not taking.
        sup.reason = String::new();
        (level, why_rel) = c.reliability(&g, &sup.recommended)?;
    }
    if has_card {
        // The same warning the install page shows, for the route that will
        // actually be installed. A command-line install on a driver that
        // cannot run any of this used to proceed in silence.
        let drv = c.driver_version()?;
        if let Some(w) = dlss::driver_warning(&sup.recommended, drv.as_deref(), Some(&sup.options)) {
            if !w.is_empty() {
                p(out, &format!("driver  : {w}"));
            }
        }
        let cached = c.community_cached()?;
        let drv = c.driver_version()?.unwrap_or_default();
        let said = community::driver_note(&cached, &drv, &sup.recommended)?;
        if !said.is_empty() {
            p(out, &format!("shared  : {said}"));
        }
    }
    p(out, &format!("route   : {}", label_of(&sup.recommended)?));
    for o in &sup.options {
        let (usable, note) = dlss::fit(o, api_s(&g).as_deref(), sup.native_dlss, sm, &sup.upscaler);
        p(out, &format!(
            "          {} {}{}{note}",
            if *o == sup.recommended { "*" } else { " " },
            ljust(o, 11),
            if usable { "" } else { "NOT FOR THIS PC - " }
        ));
    }
    if sup.native_dlss {
        p(out, &format!("          this game ships its own DLSS ({})", sup.evidence.iter().take(3).cloned().collect::<Vec<_>>().join(", ")));
    } else if !sup.upscaler.is_empty() {
        p(out, &format!(
            "          this game ships {} and no DLSS ({})",
            upscaler_name(&sup.upscaler)?,
            sup.upscaler_evidence.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !sup.reason.is_empty() {
        p(out, &format!("          {}", sup.reason));
    }
    p(out, &format!("outlook : {level} - {why_rel}"));
    if use_dxvk {
        let n = match need.as_deref() {
            Some(n) if !n.is_empty() => format!("{n} closes itself when ReShade hooks it; "),
            _ => String::new(),
        };
        p(out, &format!(
            "dxvk    : yes - {n}the game will render on Vulkan and ReShade loads as a Vulkan layer (--no-dxvk to turn this off)"
        ));
    }
    let mut own_fg = a.own_fg.clone();
    if !own_fg.is_empty() && sup.recommended != dlss::OPTI {
        p(out, "note    : --own-fg applies to --route optiscaler only; ignored here");
        own_fg.clear();
    } else if !own_fg.is_empty() && api_s(&g).as_deref() != Some("DX12") {
        // the window shows the row on D3D12 games only: DLSS frame
        // generation is D3D12 (gate 2.0.7)
        p(out, &format!("note    : --own-fg applies to D3D12 games only ({} here); ignored", pj::py_str(&g.api)));
        own_fg.clear();
    } else if !own_fg.is_empty() {
        p(out, &format!(
            "fg files: {} - {} ({})",
            dlss5_ownfg::label(&own_fg),
            dlss5_ownfg::dests(&own_fg).join(", "),
            dlss5_ownfg::UNTRIED
        ));
    }
    let root = g.install_dir();
    let prev = c.options_from_manifest(&root)?;
    let ((hs, cap, hp, hp_s, hp_t), lines) = settings(&sup.recommended, a.vr, prev.as_ref(), a);
    for l in &lines {
        p(out, l);
    }
    let mut popt = Options {
        path: sup.recommended.clone(),
        native_dlss: sup.native_dlss,
        dxvk: use_dxvk,
        vr: a.vr,
        opti_build: a.opti_build.clone(),
        upscaler: sup.upscaler.clone(),
        remix_swap: a.remix_swap,
        gpu_pref: a.gpu_pref,
        own_fg: own_fg.clone(),
        feed_helper: a.feed_helper,
        vr_headset: hs,
        fps_cap: cap,
        highlight_protect: hp,
        highlight_strength: hp_s,
        highlight_threshold: hp_t,
        ..Default::default()
    };
    let mut own = pj::Dict::new();
    for (k, v) in &a.own_files {
        own.set(J::s(k), J::s(v));
    }
    popt.own_files = J::Dict(own);
    // --own: each file checked as the window checks it, before anything is
    // written (a wrong kind, a missing file, the wrong architecture or card)
    // dict order: a kind's first position, its last value
    let mut order: Vec<&str> = Vec::new();
    for (k, _) in &a.own_files {
        if !order.contains(&k.as_str()) {
            order.push(k);
        }
    }
    for k in order {
        let v = a.own_files.iter().rev().find(|(x, _)| x == k).map(|(_, v)| v.clone()).unwrap_or_default();
        let why = c.own_file_problem(k, &v, &g, &popt)?;
        if !why.is_empty() {
            out.err(&format!("error: --own {k}: {why}\n"));
            return Ok(2);
        }
    }
    let (ok, why) = c.check_supported(&g)?;
    if a.check {
        // The RTX 40 MFG package on another card is refused by install()
        // before a file is written; --check said "ready" over it (gate
        // 2.0.5). The same check, the same words.
        let smv = sm.map(|x| serde_json::json!(x)).unwrap_or(serde_json::Value::Null);
        let mut refused =
            if ok && sup.recommended == dlss::OPTI { dlss5_optiscaler::card_refusal(&a.opti_build, &smv) } else { String::new() };
        if ok && refused.is_empty() {
            // the card no route runs on (#770), refused by install() too
            refused = c.no_dlss_here()?.unwrap_or_default();
        }
        if ok && refused.is_empty() && !own_fg.is_empty() {
            let o = Options { path: sup.recommended.clone(), own_fg: own_fg.clone(), ..Default::default() };
            refused = c.own_fg_refusal(&root, &o)?;
        }
        // ...and everything else install() refuses before the first write
        // (an old Radeon, CheekyFoveatedDLSS's files, a mod manager's
        // folder, DLSS 5 built in, the game running): --check said "ready"
        // over all of them.
        let blockers = if ok && refused.is_empty() { c.preview_blockers(&g, &popt)? } else { Vec::new() };
        p(out, &format!("installed: {}", if g.installed().unwrap_or(false) { "yes" } else { "no" }));
        let status = if !refused.is_empty() {
            refused.clone()
        } else if !ok {
            why.clone()
        } else if let Some(b) = blockers.first() {
            b.clone()
        } else {
            "ready".into()
        };
        p(out, &format!("status   : {status}"));
        for b in blockers.iter().skip(1) {
            p(out, &format!("blocked  : {b}"));
        }
        // The one mode whose whole job is "look, write nothing" was the one
        // that never said the executable is a launcher.
        let launcher = c.launcher_warning(&g)?;
        if !launcher.is_empty() {
            p(out, &format!("warning  : {launcher}"));
        }
        let local = c.find_renodx()?;
        p(out, &format!(
            "renodx   : {}",
            local.map(|l| pp::name(&l)).unwrap_or_else(|| "will download from the mirror".into())
        ));
        if ok {
            p(out, &format!("plan     : {}", c.plan(&g, &popt)?.join(" -> ")));
            // ...and what the MFG package needs from the game, which only
            // the finished install used to say.
            for w in c.mfg_warnings(&g, &popt, &root)? {
                p(out, &format!("warning  : {w}"));
            }
            if popt.opti_build == dlss5_optiscaler::PRESR_MFG && popt.fg && api_s(&g).as_deref() == Some("DX12") {
                p(out, &format!("warning  : {}", dlss5_installer::MFG_FSR_FG));
            }
            let gp = c.gpu_pref_line(&root, &g, &popt)?;
            if !gp.is_empty() {
                p(out, &format!("outside  : {gp} (--no-gpu-pref to skip)"));
            }
        }
        // an unsupported game is not ready either: a script read
        // "status: <why>" with exit code 0 as fine
        return Ok(if refused.is_empty() && blockers.is_empty() && ok { 0 } else { 1 });
    }
    if !ok {
        out.err(&format!("error: {why}\n"));
        return Ok(1);
    }
    if a.remove {
        c.uninstall(&g, &mut |t| out.out(&format!("{t}\n")))?;
        return Ok(0);
    }
    let rep = {
        let out_cell = std::cell::RefCell::new(&mut *out);
        let r = c.install(
            &g,
            &mut popt,
            &mut |t| out_cell.borrow_mut().out(&format!("{t}\n")),
            &mut |pc, m| out_cell.borrow_mut().out(&prog_line(pc, m)),
        );
        match r {
            Ok(rep) => rep,
            Err(e) if e.cls == "InstallError" => {
                out_cell.borrow_mut().err(&format!("\nerror: {}\n", e.msg));
                return Ok(1);
            }
            Err(e) => return Err(e),
        }
    };
    let warns: Vec<J> = rep.warnings.iter().map(|w| J::s(w)).collect();
    if dlss5_installer::record_lost(&warns) {
        p(out, &format!("\n\nInstalled, but no record was saved - {} files written.", rep.written));
    } else {
        p(out, &format!("\n\nDone - {} files written.", rep.written));
    }
    for w in &rep.warnings {
        p(out, &format!("  ! {w}"));
    }
    // The remix route has no ReShade overlay at all - its settings live in
    // the Remix menu, so the usual advice would send people to a key that
    // does nothing there.
    if sup.recommended == dlss::REMIX || a.route == dlss::REMIX {
        p(out, "In game: press Alt+X, then 'Developer Settings Menu', then the Post-Processing tab: 'Enable Neural Uplift (DLSS-NR)'.");
    } else if sup.recommended == dlss::FOVEATED {
        // no ReShade on this route; CheekyFoveatedDLSS has its own menu
        p(out, "In game: turn DLSS on in the game's own settings - CheekyFoveatedDLSS works on the game's DLSS. F8 opens its menu, and what you change there is saved by it.");
    } else if sup.recommended == dlss::AMD {
        // DLSSNR-AMD has no DLSS 5 panel: its keys and settings depend on how
        // it went in (OptiScaler plugin or ReShade), which install() says
        for n in &rep.notes {
            p(out, &format!("  {n}"));
        }
    } else if a.route == dlss::UPLIFT {
        p(out, &format!(
            "In game: press {}, open the GITC Uplift tab and tick Enable - it starts switched off. The card at the top of the tab says whether it is working.",
            c.overlay_key_name("Home")?
        ));
    } else if sup.recommended == dlss::FEEDER && pj::py_eq(&g.bitness, &J::Int(dlss5_core::py::int::PyInt::from_i64(32))) {
        // the DLSS 5 page is in the game's own overlay and drives the 64-bit
        // helper; the helper's separate window must NOT be alt-tabbed to
        p(out, &format!(
            "In game: press {}, then turn on neural rendering in the DLSS 5 page (F6 toggles it) - it drives the 64-bit helper for you. Play BORDERLESS or true fullscreen at your display's own resolution: in a bordered window the game presents a few pixels short and the result never lands on screen. Do NOT alt-tab to the helper's window while playing. Turn the game's own MSAA/SSAA off.",
            c.overlay_key_name("Home")?
        ));
    } else {
        // The route's own key, not ReShade's: OptiScaler opens on Insert.
        let dflt = if sup.recommended == dlss::OPTI { dlss5_optiscaler::OVERLAY_KEY } else { "Home" };
        p(out, &format!(
            "In game: press {}, then enable neural rendering in the DLSS 5 panel. Turn the game's own MSAA/SSAA off.",
            c.overlay_key_name(dflt)?
        ));
    }
    Ok(0)
}

/// args.remove(x): the first element equal to x.
/// FIXED (app-args): the value after `flag`, taken out by its position.
/// core/ removed the first argument EQUAL to it (the game's path when the
/// two were the same text) and ignored a flag given last. None: no flag;
/// Some(None): the flag is the last argument.
fn take_value(args: &mut Vec<String>, flag: &str) -> Option<Option<String>> {
    let i = args.iter().position(|a| a == flag)?;
    if i + 1 >= args.len() {
        return Some(None);
    }
    Some(Some(args.remove(i + 1)))
}


/// The entry: argv without the program name.
pub fn main(argv: &[String], c: &dyn AppCore, out: &mut dyn Out, start_window: &mut dyn FnMut() -> PyResult<i32>)
            -> PyResult<i32> {
    let mut args: Vec<String> = argv.to_vec();
    let has = |args: &[String], f: &str| args.iter().any(|a| a == f);
    // --remove as administrator with no Vulkan install left also takes off
    // the all-users Vulkan layer an earlier uninstall could not - the
    // clean-up the window does at start. Only on --remove: --check looks
    // and writes nothing.
    if has(&args, "--remove") {
        if let Ok(true) = c.vulkan_games_or_none().and_then(|v| c.vulkan_cleanup_machine(&v)) {
            out.console();
            out.out("removed: our ReShade Vulkan layer from the all-users list (no Vulkan install left)\n");
        }
    }
    let mut route = String::new();
    match take_value(&mut args, "--route") {
        Some(Some(r)) => route = r,
        Some(None) => {
            out.console();
            out.err("error: --route takes the name of a route\n");
            return Ok(2);
        }
        None => {}
    }
    let mut opti_build = String::new();
    if let Some(b) = take_value(&mut args, "--opti-build") {
        out.console(); // the exe has no console of its own; errors below need one
        let b = b.unwrap_or_else(|| "\0".into()); // given last: no build is named that
        if !dlss5_optiscaler::BUILDS.iter().any(|(k, _)| *k == b) {
            let keys: Vec<&str> = dlss5_optiscaler::BUILDS.iter().map(|(k, _)| *k).filter(|k| !k.is_empty()).collect();
            out.err(&format!("error: --opti-build takes one of: {}\n", keys.join(", ")));
            return Ok(2);
        }
        if !route.is_empty() && route != "optiscaler" {
            out.err("note: --opti-build applies to --route optiscaler only; ignored here\n");
        }
        opti_build = b;
    }
    let mut own_fg = String::new();
    if has(&args, "--own-fg") {
        out.console();
        let Some(Some(mut picked)) = take_value(&mut args, "--own-fg") else {
            out.err("error: --own-fg takes the path of the .dll you downloaded, or a name you used before\n");
            return Ok(2);
        };
        let recipes: Vec<&str> = dlss5_ownfg::recipes().iter().map(|r| r.key.as_str()).collect();
        // a set's name in any case (SM86); anything else is a path
        if recipes.contains(&py::lower(&picked).as_str()) {
            picked = py::lower(&picked);
        }
        let r = (|| -> PyResult<String> {
            if recipes.contains(&picked.as_str()) {
                if !c.ownfg_stored(&picked)? {
                    let label = dlss5_ownfg::label(&picked);
                    return Err(PyErr::new(
                        "OwnFgError",
                        format!(
                            "no copy of {} is stored yet - give the path of the .dll you downloaded",
                            label.split(" (").next().unwrap_or("")
                        ),
                    ));
                }
                Ok(picked.clone())
            } else {
                let (key, files) = c.ownfg_identify(&py::norm(&picked).to_string_lossy())?;
                c.ownfg_store(&key, &files)?;
                Ok(key)
            }
        })();
        match r {
            Ok(k) => own_fg = k,
            Err(e) if e.cls == "OwnFgError" || e.isa("OSError") => {
                out.err(&format!("error: --own-fg: {}\n", e.msg));
                return Ok(2);
            }
            Err(e) => return Err(e),
        }
    }
    let mut own_files: Vec<(String, String)> = Vec::new();
    while let Some(i) = args.iter().position(|a| a == "--own") {
        out.console();
        let v = args.get(i + 1).cloned().unwrap_or_default();
        let (kind, path) = v.split_once('=').unwrap_or(("", ""));
        if kind.is_empty() || path.is_empty() {
            out.err(&format!("error: --own takes kind=path, the kind one of: {}\n", dlss5_installer::OWN_KINDS.join(", ")));
            return Ok(2);
        }
        own_files.push((kind.to_string(), path.to_string()));
        args.drain(i..i + 2);
    }
    let mut fps_cap = None;
    if has(&args, "--fps-cap") {
        out.console();
        let v = take_value(&mut args, "--fps-cap").flatten().unwrap_or_default();
        let max = dlss5_installer::FPS_CAP_MAX;
        let n = if (1..=4).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit()) { v.parse::<i64>().ok() } else { None };
        match n {
            Some(n) if n <= max => fps_cap = Some(n),
            _ => {
                out.err(&format!("error: --fps-cap takes frames per second, 1-{max}, or 0 for no cap\n"));
                return Ok(2);
            }
        }
    }
    if has(&args, "--clip") {
        out.console();
        let mut seconds = dlss5_clip::DEFAULT_SECONDS;
        if let Some(i) = args.iter().position(|a| a == "--seconds") {
            match args.get(i + 1).map(|v| py::ops::float_str(v)) {
                Some(Ok(s)) => {
                    seconds = s;
                    args.drain(i..i + 2);
                }
                _ => {
                    out.err("error: --seconds takes a number\n");
                    return Ok(2);
                }
            }
        }
        let i = args.iter().position(|a| a == "--clip").unwrap_or(0);
        let Some(target) = args.get(i + 1).filter(|a| !a.starts_with('-')).cloned() else {
            out.err("error: --clip takes the game's exe or folder\n");
            return Ok(2);
        };
        let r = {
            let cell = std::cell::RefCell::new(&mut *out);
            c.clip_record(&py::norm(&target).to_string_lossy(), seconds, &mut |t| cell.borrow_mut().out(&format!("{t}\n")))
        };
        return match r {
            Ok(_) => Ok(0),
            Err(e) if e.cls == "ClipError" || e.cls == "ValueError" || e.isa("OSError") => {
                out.err(&format!("error: {}\n", e.msg));
                Ok(1)
            }
            Err(e) => Err(e),
        };
    }
    if has(&args, "--seconds") {
        // without --clip its number was read as the game's folder
        out.console();
        out.err("error: --seconds applies to --clip only\n");
        return Ok(2);
    }
    if has(&args, "--self-check") {
        out.console();
        let rows = c.self_check_rows()?;
        for (name, what, present) in &rows {
            out.out(&format!("{}: {} - {what}\n", ljust(name, 8), if *present { "ok" } else { "MISSING" }));
        }
        return Ok(if rows.iter().all(|r| r.2) { 0 } else { 1 });
    }
    let positional: Vec<String> = args.iter().filter(|a| !a.starts_with('-')).cloned().collect();
    let opts = Cli {
        remove: has(&args, "--remove"),
        check: has(&args, "--check"),
        route: route.clone(),
        dxvk: if has(&args, "--dxvk") {
            Some(true)
        } else if has(&args, "--no-dxvk") {
            Some(false)
        } else {
            None
        },
        remix_swap: has(&args, "--remix-swap"),
        vr: has(&args, "--vr"),
        opti_build,
        gpu_pref: !has(&args, "--no-gpu-pref"),
        own_fg,
        feed_helper: has(&args, "--feed-helper"),
        vr_headset: if has(&args, "--vr-headset") {
            Some(true)
        } else if has(&args, "--no-vr-headset") {
            Some(false)
        } else {
            None
        },
        fps_cap,
        highlight_protect: if has(&args, "--highlight-protect") {
            Some(true)
        } else if has(&args, "--no-highlight-protect") {
            Some(false)
        } else {
            None
        },
        own_files,
    };
    if has(&args, "--video") {
        out.console();
        let folder = match positional.first() {
            Some(p) => py::norm(p).to_string_lossy().into_owned(),
            None => c.video_default_dir()?,
        };
        out.out(&format!("video player -> {folder}\n"));
        let g = {
            let cell = std::cell::RefCell::new(&mut *out);
            let r = c.video_prepare(
                &folder,
                &mut |t| cell.borrow_mut().out(&format!("{t}\n")),
                &mut |pc, m| cell.borrow_mut().out(&prog_line(pc, m)),
            );
            match r {
                Ok(g) => g,
                Err(e) => {
                    cell.borrow_mut().err(&format!("\nerror: {}\n", e.msg));
                    return Ok(1);
                }
            }
        };
        out.out("\n");
        let target = g.exe.clone().unwrap_or_else(|| "None".into());
        let video = Cli {
            remove: opts.remove,
            check: opts.check,
            route: if route.is_empty() { "feeder".into() } else { route },
            dxvk: Some(false),
            gpu_pref: true,
            ..Default::default()
        };
        return cli(c, out, &target, &video, Some(g));
    }
    if has(&args, "--mirror") {
        out.console();
        let folder = c.mirror_default_dir()?;
        out.out(&format!("{} -> {folder}\n", dlss5_mirror::LABEL));
        if positional.is_empty() && !opts.remove && !opts.check {
            let names: Vec<String> = c.mirror_targets()?.iter().map(|t| format!("'{t}'")).collect();
            out.err(&format!("error: --mirror takes a window title or one of: {}\n", names.join(", ")));
            return Ok(2);
        }
        let g = {
            let cell = std::cell::RefCell::new(&mut *out);
            let r = c.mirror_prepare(&folder, &mut |t| cell.borrow_mut().out(&format!("{t}\n")));
            match r {
                Ok(g) => g,
                Err(e) if e.cls == "MirrorError" || e.isa("OSError") => {
                    cell.borrow_mut().err(&format!("error: {}\n", e.msg));
                    return Ok(1);
                }
                Err(e) => return Err(e),
            }
        };
        let target = g.exe.clone().unwrap_or_else(|| "None".into());
        let feeder = Cli {
            remove: opts.remove,
            check: opts.check,
            route: "feeder".into(),
            dxvk: Some(false),
            gpu_pref: true,
            ..Default::default()
        };
        if opts.remove || opts.check {
            return cli(c, out, &target, &feeder, Some(g));
        }
        if !c.mirror_ready(&folder)? {
            let code = cli(c, out, &target, &feeder, Some(g))?;
            if code != 0 {
                return Ok(code);
            }
        }
        match c.mirror_start(&folder, &positional[0]) {
            Ok(()) => {}
            Err(e) if e.cls == "MirrorError" => {
                out.err(&format!("error: {}\n", e.msg));
                return Ok(1);
            }
            Err(e) => return Err(e),
        }
        out.out(&format!(
            "mirror running on '{}' - {} closes it (log: {})\n",
            positional[0],
            dlss5_mirror::HOTKEY,
            dlss5_core::py::path::pjoin(&folder, dlss5_mirror::HELPER_LOG)
        ));
        return Ok(0);
    }
    if let Some(first) = positional.first() {
        out.console();
        return cli(c, out, &py::norm(first).to_string_lossy(), &opts, None);
    }
    if has(&args, "--help") || has(&args, "-h") {
        out.console();
        out.out(&format!("{DOC}\n"));
        return Ok(0);
    }
    if has(&args, "--version") {
        out.console();
        out.out(&format!("{VERSION}\n"));
        return Ok(0);
    }
    start_window()
}

// ------------------------------------------------------------------ the real machine

/// The ported crates.
pub struct Real;

fn sv(v: &[std::path::PathBuf]) -> Vec<String> {
    v.iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

impl AppCore for Real {
    fn games_manual(&self, target: &str) -> PyResult<Game> {
        dlss5_games::games::manual(target)
    }
    fn wants_dxvk(&self, g: &Game) -> PyResult<Option<String>> {
        Ok(dlss5_installer::wants_dxvk(g).map(String::from))
    }
    fn gpu_detect(&self) -> PyResult<(Option<String>, Option<i64>)> {
        Ok(dlss5_gpu::detect())
    }
    fn driver_version(&self) -> PyResult<Option<String>> {
        Ok(dlss5_gpu::driver_version())
    }
    fn community_cached(&self) -> PyResult<J> {
        community::cached(&dlss5_net::net::Net::system())
    }
    fn dlss_detect(&self, g: &Game, sm: Option<i64>, driver: Option<&str>, shared: &J) -> PyResult<Support> {
        let bits = match &g.bitness {
            J::Int(i) if !i.is_zero() => i.to_i64(),
            _ => Some(0),
        };
        let exe = match &g.exe {
            Some(e) => dlss::Exe::Path(e),
            None => dlss::Exe::None,
        };
        let s = dlss::detect(&g.install_dir(), &g.folder, g.api.as_str(), bits, sm, driver, Some(shared), exe)?;
        Ok(Support {
            recommended: s.recommended,
            options: s.options,
            native_dlss: s.native_dlss,
            upscaler: s.upscaler,
            reason: s.reason,
            evidence: s.evidence,
            upscaler_evidence: s.upscaler_evidence,
        })
    }
    fn reliability(&self, g: &Game, route: &str) -> PyResult<(String, String)> {
        let (a, b) = dlss5_installer::reliability(g, route, "", false);
        Ok((a.to_string(), b))
    }
    fn other_vendor(&self) -> PyResult<Option<String>> {
        Ok(dlss5_gpu::other_vendor().map(String::from))
    }
    fn check_supported(&self, g: &Game) -> PyResult<(bool, String)> {
        let (ok, why) = dlss5_installer::check_supported(g);
        Ok((ok, pj::py_str(&why)))
    }
    fn no_dlss_here(&self) -> PyResult<Option<String>> {
        Ok(dlss5_gpu::no_dlss_here())
    }
    fn own_fg_refusal(&self, root: &str, opt: &Options) -> PyResult<String> {
        dlss5_installer::own_fg_refusal(root, opt)
    }
    fn launcher_warning(&self, g: &Game) -> PyResult<String> {
        Ok(dlss5_installer::launcher_warning(g))
    }
    fn find_renodx(&self) -> PyResult<Option<String>> {
        let (local, _all) = dlss5_prefs::find_renodx(false).map_err(|e| PyErr::new(e, ""))?;
        let _ = sv(&_all);
        Ok(local.map(|p| p.to_string_lossy().into_owned()))
    }
    fn plan(&self, g: &Game, opt: &Options) -> PyResult<Vec<String>> {
        dlss5_installer::plan(g, opt)
    }
    fn mfg_warnings(&self, g: &Game, opt: &Options, root: &str) -> PyResult<Vec<String>> {
        Ok(dlss5_installer::mfg_warnings(g, opt, root, &[]))
    }
    fn gpu_pref_line(&self, root: &str, g: &Game, opt: &Options) -> PyResult<String> {
        Ok(dlss5_installer::gpu_pref_line(root, g, opt))
    }
    fn overlay_key_name(&self, default: &str) -> PyResult<String> {
        dlss5_reshade_ini::overlay_key_name_py(default)
    }
    fn ownfg_stored(&self, key: &str) -> PyResult<bool> {
        Ok(!dlss5_ownfg::stored(key)?.is_empty())
    }
    fn ownfg_identify(&self, path: &str) -> PyResult<(String, Vec<(String, String)>)> {
        dlss5_ownfg::identify(&[path.to_string()])
    }
    fn ownfg_store(&self, key: &str, files: &[(String, String)]) -> PyResult<()> {
        dlss5_ownfg::store(key, files).map(|_| ())
    }
    fn vulkan_games_or_none(&self) -> PyResult<J> {
        Ok(match dlss5_prefs::vulkan_games_or_none().map_err(|e| PyErr::new(e, ""))? {
            Some(v) => J::List(v),
            None => J::Null,
        })
    }
    fn vulkan_cleanup_machine(&self, vulkan_games: &J) -> PyResult<bool> {
        Ok(dlss5_vulkan::Vulkan::default().cleanup_machine(vulkan_games))
    }
    fn uninstall(&self, g: &Game, log: &mut dyn FnMut(&str)) -> PyResult<()> {
        dlss5_installer::uninstall(g, log).map(|_| ())
    }
    fn install(&self, g: &Game, opt: &mut Options, log: &mut dyn FnMut(&str), prog: &mut dyn FnMut(i64, &str))
               -> PyResult<Installed> {
        let mut rep = None;
        dlss5_installer::install(g, opt, &mut |_, _, _| Ok(()), prog, log, &mut rep)?;
        let rep = rep.unwrap_or_default();
        Ok(Installed { written: rep.written.len(), warnings: rep.warnings, notes: rep.notes })
    }
    fn video_default_dir(&self) -> PyResult<String> {
        Ok(dlss5_video::default_dir())
    }
    fn video_prepare(&self, folder: &str, log: &mut dyn FnMut(&str), prog: &mut dyn FnMut(i64, &str))
                     -> PyResult<Game> {
        let log = std::cell::RefCell::new(log);
        let prog = std::cell::RefCell::new(prog);
        let pf = |p: i64, m: &str| (prog.borrow_mut())(p, m);
        let lf = |t: &str| (log.borrow_mut())(t);
        dlss5_video::prepare(&dlss5_net::net::Net::system(), folder, Some(&pf), Some(&lf))
    }
    fn mirror_default_dir(&self) -> PyResult<String> {
        Ok(dlss5_mirror::default_dir())
    }
    fn mirror_targets(&self) -> PyResult<Vec<String>> {
        Ok(dlss5_mirror::targets())
    }
    fn mirror_prepare(&self, folder: &str, log: &mut dyn FnMut(&str)) -> PyResult<Game> {
        dlss5_mirror::prepare(folder, log)
    }
    fn mirror_ready(&self, folder: &str) -> PyResult<bool> {
        Ok(dlss5_mirror::ready(folder))
    }
    fn mirror_start(&self, folder: &str, target: &str) -> PyResult<()> {
        dlss5_mirror::start(folder, target).map(|_| ())
    }
    fn options_from_manifest(&self, root: &str) -> PyResult<Option<Options>> {
        dlss5_installer::options_from_manifest(root)
    }
    fn preview_blockers(&self, g: &Game, opt: &Options) -> PyResult<Vec<String>> {
        Ok(dlss5_installer::preview(g, opt)?.blockers)
    }
    fn clip_record(&self, target: &str, seconds: f64, log: &mut dyn FnMut(&str)) -> PyResult<String> {
        dlss5_clip::record(target, seconds, None, log)
    }
    fn own_file_problem(&self, kind: &str, path: &str, g: &Game, opt: &Options) -> PyResult<String> {
        Ok(dlss5_installer::own_file_problem(kind, &J::s(path), g, opt))
    }
    fn self_check_rows(&self) -> PyResult<Vec<(String, String, bool)>> {
        let word = dlss5_i18n::t_in("en", "nav.games", None, &[]);
        Ok(vec![
            ("lang".into(), format!("nav.games = {word}"), word != "nav.games"),
            ("shader".into(), dlss5_reshade_ini::HP_EFFECT.into(), dlss5_installer::hp_source().is_some()),
            (
                "probe".into(),
                "dlss5-probe.addon64, dlss5-probe.addon32".into(),
                dlss5_installer::probe_source(true).is_some() && dlss5_installer::probe_source(false).is_some(),
            ),
            ("mirror".into(), dlss5_mirror::HELPER.into(), dlss5_mirror::helper_source().is_some()),
        ])
    }
}
