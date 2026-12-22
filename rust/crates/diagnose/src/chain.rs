//! core/diagnose/chain.py: analyse(), and the order it reads things in.

use std::path::Path;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{py_eq, Dict, J};
use dlss5_core::py::path as pp;
use dlss5_core::py::re::{ci, Pat, Tail};

use crate::evidence::{self as ev, pat, TAIL_FEED, TAIL_HOST, TAIL_RESHADE, TAIL_STANDALONE};
use crate::live::BridgeRun;
use crate::model::{self, Report, NATIVE_ADDON_NAME, STANDALONE_ADDON_NAME, UPLIFT_ADDON_NAME, UPSTREAM_ADDON_NAME};
use crate::process::{foreign_hooks, name_foreign_hooks, route_owns};
/// installer.install's refusal of a build the card has no code for, lower case.
const CARD_REFUSAL: &str = "will not run on your card";

/// This tool's own add-on: never "another add-on" beside ours (#1104).
fn is_probe(name: &str) -> bool {
    dlss5_core::py::strip(name).to_lowercase() == dlss5_probe::ADDON_NAME
}

use crate::{cut, g, is_file, is_str, items_or_empty, join, s, s_or, when, Machine, BAD, INFO, OK, WARN};

fn int32() -> J {
    J::Int(dlss5_core::py::int::PyInt::from_i64(32))
}

/// Where a feeder install's work area can be lowered. "control" when the
/// game's settings show it (64-bit D3D11, no DXVK, no helper process);
/// "file" on 32-bit D3D11, where the feeder reads work_resolution from
/// dlss5-feed.cfg but the settings do not offer it; "" where the feeder
/// runs at full size whatever the file says.
pub(crate) fn feed_dial(man: &Dict) -> &'static str {
    if s_or(g(man, "api")).to_uppercase() != "DX11" || g(man, "dxvk").truthy() || g(man, "feed_helper").truthy() {
        return "";
    }
    let bits = g(man, "bitness");
    if py_eq(bits, &J::Int(dlss5_core::py::int::PyInt::from_i64(64))) {
        return "control";
    }
    if py_eq(bits, &int32()) {
        return "file";
    }
    ""
}

fn drive_of(p: &str) -> String {
    let d = pp::splitroot(p).0;
    let b = d.as_bytes();
    if b.len() == 2 && b[1] == b':' && b[0].is_ascii() { d.to_ascii_uppercase() } else { d }
}

/// The drives a full-disk install needs space on, named: the game's and
/// the one %LOCALAPPDATA% (the tool's download cache) is on.
fn full_drives(install_dir: &str) -> String {
    let gd = drive_of(&pp::pathlib_str(install_dir));
    let ld = drive_of(&std::env::var("LOCALAPPDATA").unwrap_or_default());
    if gd.is_empty() {
        return format!(
            "the game's drive{}",
            if ld.is_empty() { " and on the one %LOCALAPPDATA% is on".to_string() } else { format!(" and on {ld} (where %LOCALAPPDATA% is)") }
        );
    }
    if ld.is_empty() || ld == gd {
        return format!("drive {gd}");
    }
    format!("drive {gd} (the game's) and on drive {ld} (where %LOCALAPPDATA% is)")
}

/// What a feeder crash can be tried with, naming only what this game has.
fn feed_crash_tries(dial: &str) -> String {
    let build = "another 'feeder build' from the list ('newest release' is the long-tested 32-bit path)";
    match dial {
        "control" => format!(" Two things to try in the game's settings: {build}, and a lower 'work area'."),
        "file" => format!(
            " Two things to try: {build} in the game's settings, and a lower work_resolution (50-100) in dlss5-feed.cfg beside the game."
        ),
        _ => format!(" One thing to try in the game's settings: {build}."),
    }
}

/// Every other folder this tool installed the standalone route into. Its
/// log is one file in %LOCALAPPDATA% for all of them.
pub fn other_standalone(m: &dyn Machine, install_dir: &str) -> Vec<String> {
    if let Some(v) = m.other_standalone(install_dir) {
        return v;
    }
    let here = pp::normcase(&pp::pathlib_str(install_dir));
    let Ok(all) = m.installs() else { return vec!["?".into()] };
    let mut out = Vec::new();
    for d in all {
        if pp::normcase(&d) != here && s_or(g(&ev::manifest(&pp::pathlib_str(&d)), "path")) == "standalone" {
            out.push(d);
        }
    }
    out
}

/// The standalone add-on's own log holds a session after this install, and
/// no other folder could have written it.
pub fn standalone_ran_here(m: &dyn Machine, install_dir: &str, since: f64) -> bool {
    let Ok(sa) = m.standalone_log() else { return false };
    if !(since != 0.0 && is_file(&sa) && ev::fresh(&sa, since)) {
        return false;
    }
    if !other_standalone(m, install_dir).is_empty() {
        return false;
    }
    let t = ev::tail(&sa, TAIL_STANDALONE);
    t.contains(model::STANDALONE_SESSION) || t.contains("contract ready:")
}

/// No current log: read the folder instead and name the likeliest cause.
/// The order matters: a missing proxy DLL or add-on explains everything
/// downstream, so it wins.
pub fn explain_no_log(m: &dyn Machine, install_dir: &str, man: &Dict, rep: &mut Report, stale_reshade: bool) -> PyResult<()> {
    rep.ran = false;
    let proxy_j = g(man, "proxy").clone();
    let proxy = if proxy_j.truthy() { s(&proxy_j) } else { String::new() };
    let exe_j = g(man, "exe");
    let exe = if exe_j.truthy() { s(exe_j) } else { "the game's executable".to_string() };
    let app = if is_str(g(man, "kind"), "video") { "app" } else { "game" };
    let missing = ev::missing_core(install_dir, man)?;
    let is_layer = is_str(&proxy_j, model::VULKAN_LAYER);
    if is_layer {
        // Never a file (1.6.1).
        if let Some((t, d, v)) = ev::layer_gone(m, man)? {
            rep.add(BAD, &t, &d);
            rep.verdict = v;
            return Ok(());
        }
    } else if proxy_j.truthy() {
        let J::Str(pstr) = &proxy_j else {
            return Err(PyErr::new("TypeError", "unsupported operand type(s) for /"));
        };
        if !is_file(&join(install_dir, pstr)) {
            rep.add(
                BAD,
                &format!("ReShade's {proxy} is gone from the folder."),
                "The install wrote it and it is no longer there: antivirus \
quarantined it, or the game verified its files and removed \
it. Restore it from quarantine (and exclude the folder), \
then install again.",
            );
            rep.verdict = format!("ReShade's {proxy} is missing from the folder - reinstall.");
            return Ok(());
        }
    }
    let dxvk_gone = ev::dxvk_gone(install_dir, man)?;
    if !dxvk_gone.is_empty() {
        rep.add(
            BAD,
            &format!("DXVK is gone from the folder: {}.", dxvk_gone.join(", ")),
            "The install put DXVK there so the game renders on Vulkan and \
ReShade can reach it as a layer. Without it the game is back \
on DirectX and nothing loads. Antivirus quarantine or the \
game verifying its files removes it - restore it (and \
exclude the folder), then install again.",
        );
        rep.verdict = "DXVK is missing from the folder - reinstall.".into();
        return Ok(());
    }
    // Dated, like every other log this file reads.
    let dxvk_logs: Vec<String> = {
        let exe_path = dlss5_core::py::norm(&s_or(g(man, "exe")));
        let since = ev::installed_at(install_dir);
        let has_name = !crate::pname(&s_or(g(man, "exe"))).is_empty();
        dlss5_dxvk::logs_for(if has_name { Some(exe_path.as_path()) } else { None })
            .into_iter()
            .filter(|n| ev::fresh(&join(install_dir, n), since))
            .collect()
    };
    let dx_layer = !dxvk_logs.is_empty() && is_layer;
    // Read above the rule below rather than beside its own: DXVK's log is
    // the harder evidence (#31).
    if !missing.is_empty() && !dx_layer {
        let many = missing.len() > 1;
        rep.add(
            BAD,
            &format!(
                "Written by the install and no longer in the folder: {}{}.",
                missing.iter().take(5).cloned().collect::<Vec<_>>().join(", "),
                if missing.len() > 5 { ", ..." } else { "" }
            ),
            &format!(
                "The install put {} there and {} gone - a missing dll is almost always antivirus \
quarantine; a missing shader is more often the game's own \
launcher verifying its files, or a mod manager tidying up. \
Installing again \
writes the same files for the same thing to remove: \
restore them from quarantine first (Windows Security -> \
Protection history -> Restore), add this folder to the \
exclusions, and only then install again.",
                if many { "these files" } else { "it" },
                if many { "they are" } else { "it is" }
            ),
        );
        rep.verdict = "Files the install wrote are gone from the folder - \
restore them and exclude the folder before \
reinstalling."
            .into();
        return Ok(());
    }
    // DXVK's own log proves the game HAS been started since the install.
    if stale_reshade && !dx_layer {
        rep.add(
            WARN,
            "ReShade.log is older than the install.",
            &format!("The {app} was last run before this install, so nothing has loaded the new files yet. Play once and check again."),
        );
        rep.verdict = "Installed after the last run - play once and check again.".into();
        rep.never_ran = true;
        return Ok(());
    }
    // DXVK writes its own log beside the game the moment it loads (#31).
    if dx_layer {
        let bits = if py_eq(g(man, "bitness"), &int32()) { 32 } else { 64 };
        // Both of ReShade's manifests call themselves VK_LAYER_reshade (#31, #2).
        let clash = if bits == 32 { m.name_clash().ok().flatten() } else { None };
        if clash.is_some() {
            rep.add(
                BAD,
                "The 32-bit ReShade layer carries the layer name \
the 64-bit one uses, so the Vulkan loader \
throws it away.",
                &format!(
                    "{} proves the game ran and DXVK translated \
it, and there is still no ReShade.log. Both of \
ReShade's layer manifests are called \
VK_LAYER_reshade, and an implicit layer name may only \
appear once: the loader keeps the 64-bit one, then \
refuses it because a 32-bit game cannot load it. \
Install again with this version - it gives the 32-bit \
layer its own name.",
                    dxvk_logs[0]
                ),
            );
            rep.verdict = "The 32-bit Vulkan layer was being discarded as a \
duplicate name - install again to rewrite it."
                .into();
            return Ok(());
        }
        // How Windows starts the exe decides whether the layer can load at
        // all (#238, #348, #400); said as THE cause only from the exe's own
        // compatibility setting (gate 2.0.5).
        let exe_name = s_or(g(man, "exe"));
        let flags = if exe_name.is_empty() { String::new() } else { m.start_flags(&join(install_dir, &exe_name)) };
        // ...and none of that once a layer is on the machine's list (#562).
        let reaches = m.reaches_elevated(bits == 64).unwrap_or(false);
        let d0 = &dxvk_logs[0];
        if reaches {
            rep.add(
                BAD,
                "DXVK ran, and ReShade did not.",
                &format!(
                    "{d0} was written since the install, so the \
{app} was started and DXVK loaded - but ReShade writes \
ReShade.log the moment it loads, and there is none. A \
ReShade layer the {app} can load is registered for \
this user and on the machine's list, the one a program \
started as administrator reads, so how the {app} is \
started is unlikely to be the reason. Press 'report a bug' under \
help: a {bits}-bit layer that is registered in both \
places and does not load is worth knowing about."
                ),
            );
            rep.verdict = "DXVK ran and ReShade did not, with ReShade's \
layer registered for elevated programs too - \
report it."
                .into();
            return Ok(());
        }
        if dlss5_wincrash::runs_as_admin(&flags) {
            rep.add(
                BAD,
                &format!("{exe_name} is set to run as administrator ({flags})."),
                &format!(
                    "{d0} proves the {app} started and DXVK \
loaded, and there is no ReShade.log. Windows starts \
this exe elevated every time, and an elevated process \
does not get the Vulkan layers registered per user - \
which is where ReShade's layer is. Right-click \
{exe_name} -> Properties -> Compatibility, untick 'Run \
this program as an administrator' (also under 'Change \
settings for all users'), then start the {app} again. \
Or leave it ticked, start this tool as administrator \
and install again: the layer then goes on the \
machine's list as well, which an elevated program \
does read."
                ),
            );
            rep.verdict = format!(
                "{exe_name} runs as administrator, so ReShade's \
Vulkan layer is skipped - untick 'Run as \
administrator' on the exe."
            );
            return Ok(());
        }
        let self_elevated = m.elevated();
        rep.add(
            BAD,
            "DXVK ran, and ReShade did not.",
            &format!(
                "{d0} was written since the install, so the {app} \
was started and DXVK loaded and translated it to Vulkan - \
but ReShade writes ReShade.log the moment it loads, and \
there is none, so ReShade is not in the chain. One \
possible cause: the {app} was started elevated - by a launcher, \
a shortcut or a program running as administrator{}. An elevated process does not get the Vulkan layers \
registered per user, which is where ReShade's is. Start \
the {app} the way you normally do, not as administrator. \
When that is not on offer - the {app} asks for \
administrator rights itself, or Windows runs with UAC off \
and starts everything that way - install again with \
this tool running as administrator: it then puts the \
layer on the machine's list too, the one an elevated \
program does read. \
If there is still no ReShade.log, say so in an issue with \
this report - a {bits}-bit layer that registers and does \
not load is worth knowing about.",
                if self_elevated { ", and this tool is running as administrator right now" } else { "" }
            ),
        );
        rep.verdict = format!(
            "DXVK ran and ReShade did not - if anything starts \
the {app} as administrator, start it normally, or \
install again with this tool run as administrator."
        );
        return Ok(());
    }
    // VR headset mode (#81): no proxy DLL, ReShade only through its OpenXR
    // layer, so a run on the monitor loads nothing and writes no log.
    if g(man, "vr_headset").truthy() && g(man, "vr").truthy() && proxy.is_empty() {
        rep.add(
            INFO,
            "VR headset mode is on: ReShade loads only through its OpenXR layer, in the headset.",
            &format!(
                "This install put no proxy DLL beside the {app}, so the window on the monitor never \
gets ReShade and a run there writes no ReShade.log. Through ReShade's OpenXR layer the DLSS 5 pass \
does not run on the headset's picture either (the foveated route has its own headset support). To see DLSS 5 on the monitor, untick 'headset mode (no proxy DLL)' \
and install again."
            ),
        );
        rep.verdict = "VR headset mode is on - the picture on the monitor is not where ReShade runs.".into();
        return Ok(());
    }
    // Did the game itself run? Its own files answer that (#182 and 33 others).
    let ours_files: Vec<String> = items_or_empty(g(man, "files"))?
        .iter()
        .filter_map(|f| f.as_str())
        .map(|f| f.replace('\\', "/").rsplit('/').next().unwrap_or("").to_lowercase())
        .collect();
    let (ran_what, ran_when) = ev::game_ran(m, install_dir, &s_or(g(man, "exe")), ev::installed_at(install_dir), &ours_files);
    if !ran_what.is_empty() {
        let clock = when(ran_when)?;
        rep.add(
            BAD,
            &format!("Something in the {app}'s own files changed after the install."),
            &format!(
                "{ran_what}, {clock} - so it looks as though it has been \
run since, though a store update writes into a game folder \
too. ReShade writes ReShade.log the moment it loads and \
there is none, and everything is still in place: if it did \
run, it is the loading that failed rather than the \
install."
            ),
        );
    } else if rep.no_record {
        // Without the record there is no install time.
        rep.add(
            WARN,
            "Nothing has loaded ReShade in this folder.",
            "ReShade writes ReShade.log the moment it loads, and there is \
none here. With the install record gone there is no install \
time to measure against either, so this cannot tell an \
install that was never run from one whose files were \
removed. Install again, play once, and press this again.",
        );
    } else {
        rep.add(
            WARN,
            &format!("The {app} has not been started since the install."),
            "ReShade writes ReShade.log the moment it loads, and there is \
none in the folder. Nothing the game itself writes has \
changed since the install either. All the files are still in \
place.",
        );
    }
    // Before any of the guesses: if the game is up right now, none of this
    // has to be guessed at all (gate 1.9.1).
    if ev::live_evidence(m, install_dir, man, rep)? {
        rep.findings = model::drop_never_ran(&rep.findings);
        return Ok(());
    }
    // An executable that is a launcher explains all of them (#191).
    if ev::launcher_installed(install_dir, &s_or(g(man, "exe"))) {
        let real = {
            let exe_s = s(g(man, "exe"));
            let p = join(install_dir, &crate::pname(&exe_s));
            dlss5_core::pe::real_exe_for(Path::new(&p), None)
        };
        rep.add(
            BAD,
            &format!("{exe} is a launcher, not the {app} itself."),
            &format!(
                "A launcher starts the {app} as a separate program and then \
hands over, so nothing put beside it is ever loaded by the \
{app} - which is why every file here is in place and no log \
was written. {}",
                match &real {
                    Some(r) => format!(
                        "{} in this folder looks like the executable \
that draws: pick it in the game's details and install \
again.",
                        dlss5_core::py::name(r)
                    ),
                    None => format!(
                        "Point the tool at the executable the {app} itself runs \
from - usually under a Binaries or Bin folder - and \
install there."
                    ),
                }
            ),
        );
        rep.verdict = format!("The install went beside a launcher, not the {app} - install again beside the executable that draws.");
        rep.never_ran = true;
        return Ok(());
    }
    rep.add(
        INFO,
        &if ran_what.is_empty() {
            format!("If you DID start it, it launches something other than {exe}.")
        } else {
            format!("The likeliest reason: it launches something other than {exe}.")
        },
        "A launcher or a different executable in another folder does not \
pick up the files here. Point the tool at the folder holding the \
executable that actually runs.",
    );
    if is_layer {
        rep.add(
            INFO,
            &format!("Or the {app} is not running on Vulkan."),
            "ReShade reaches this install as a Vulkan layer, so the game \
(or emulator) has to render with Vulkan - check its renderer \
setting. A game that shipped through DXVK does; an emulator \
left on OpenGL or D3D does not, and no ReShade.log appears.",
        );
    } else if !proxy.is_empty() && proxy.to_lowercase() == "opengl32.dll" {
        rep.add(
            INFO,
            &format!("Or the {app} does not render with OpenGL."),
            "This install went in as opengl32.dll, which only loads when \
the game draws with OpenGL. Unity and other engines name \
OpenGL among their backends yet draw with Direct3D on \
Windows, and then nothing here is ever loaded. Pick \
DirectX 11 or DirectX 12 in the 'graphics api' dropdown in the \
game's settings and install again.",
        );
    } else if !proxy.is_empty() {
        let alt = if proxy.to_lowercase() == "dxgi.dll" { "d3d11.dll" } else { "dxgi.dll" };
        // The same mapping the crash override uses (ctl_game.crash_overrides);
        // naming a control that is not on the screen is #148's shape.
        let drop = match rep.route.as_str() {
            "optiscaler" => "'loads as'",
            "remix" => "",
            _ => "'reshade loads as'",
        };
        rep.add(
            INFO,
            &format!("Or the {app} ignores {proxy}."),
            &format!(
                "Some load the graphics DLLs in a way that skips {proxy}. {}",
                if drop.is_empty() {
                    format!(
                        "This route does not offer the proxy name on the page; \
if the {app} starts with nothing else in the folder, \
say so in an issue with this report."
                    )
                } else {
                    format!("Set {drop} to {alt} in the game's settings and install again.")
                }
            ),
        );
    }
    rep.verdict = if !ran_what.is_empty() {
        "It looks as though it ran and nothing this install \
wrote was loaded - most likely the proxy name or the \
executable."
            .to_string()
    } else if rep.no_record {
        format!("No install record here and no ReShade.log - install again, then run the {app} once.")
    } else {
        format!("Not started since the install - run the {app} once, then check again.")
    };
    // Windows' own fault record for this executable outranks "there is no
    // log" (#171).
    rep.never_ran = true;
    Ok(())
}

// Names our own add-ons and their helpers write in brackets in ReShade.log.
const OUR_VOICES: &[&str] =
    &["dlss 5 neural rendering", "dlss5 nr pre-upscale", "renodx", "mfg unlock", "dlss 5 feed", "bridge", "neural-upstream"];

pat!(VOICE, r"\| (?:INFO|WARN|ERROR|DEBUG) *\| \[([^\]\n]{2,60})\] ");

/// Add-ons that wrote "| WARN | [Name] ..." lines and are not ours.
pub fn addon_voices(rtext: &str, route: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for mm in VOICE.finditer(rtext) {
        let name = dlss5_core::py::strip(mm.group(rtext, 1).unwrap_or("")).to_string();
        let low = name.to_lowercase();
        if OUR_VOICES.iter().any(|o| low.contains(o))
            || ev::standalone_named(&name)
            || (route == "uplift" && low == "uplift")
            || ev::upstream_named(&name)
            || out.contains(&name)
        {
            continue;
        }
        out.push(name);
    }
    out
}

pat!(REGISTERED_NAME, r#"Registered add-on "([^"]+)" v\S+"#);

/// Name the DLSS hooks a ReShade loaded on a route that installs none
/// (#420). OptiScaler and Remix both return before the add-on read.
pub fn foreign_reshade(install_dir: &str, since: f64, rep: &mut Report, foreign: &mut Vec<String>) -> PyResult<()> {
    let (who, what) = if rep.route == "remix" {
        ("the Remix runtime", "the Remix runtime's neural pass")
    } else {
        ("OptiScaler", "OptiScaler's neural rendering")
    };
    let reshade = join(install_dir, model::RESHADE_LOG);
    if !is_file(&reshade) || (since != 0.0 && !ev::fresh(&reshade, since)) {
        return Ok(());
    }
    let full = ev::tail(&reshade, TAIL_RESHADE);
    let rtext = ev::last_session(&full);
    let loaded = crate::dedup(REGISTERED_NAME.finditer(rtext).iter().map(|x| x.group(rtext, 1).unwrap_or("").to_string()).collect());
    let hooks = foreign_hooks(&loaded, &rep.route);
    if hooks.is_empty() {
        return Ok(());
    }
    // "DLSS 5 Neural Rendering" is renodx-dlss5, which other tools ship too
    // (#420); only the record's "replaced a previous" note says it was this
    // tool's (gate 2.0.5).
    let routes = ["feeder", "bridge", "native", "renodx", "upstream", "standalone", "uplift"];
    let ours: Vec<String> = hooks.iter().filter(|n| routes.iter().any(|r| route_owns(n, r))).cloned().collect();
    let theirs: Vec<String> = hooks.iter().filter(|n| !ours.contains(n)).cloned().collect();
    *foreign = theirs.clone();
    if !theirs.is_empty() {
        rep.add(
            BAD,
            &format!("Another DLSS tool's add-on was loaded beside {who}: {}", theirs.join(", ")),
            &format!(
                "A ReShade is in this game too - its ReShade.log is beside \
the executable, written since this install, and this route \
installs none - and it loaded these, which work on the same \
frame and the same NGX calls as {what}. Two at once end in \
nothing happening, flicker or a crash. Uninstall the tool \
that put them there (or move that ReShade out of the folder) \
and test with {who} alone."
            ),
        );
    }
    if !ours.is_empty() {
        let notes: Vec<String> = items_or_empty(g(&ev::manifest(install_dir), "notes"))?
            .into_iter()
            .filter_map(|n| match n {
                J::Str(t) if t.starts_with("replaced a previous") => Some(t),
                _ => None,
            })
            .collect();
        // renodx-dlss5 by its own name (gate 2.0.5, pass 2).
        let renodx = ours.iter().all(|n| dlss5_core::py::strip(n).to_lowercase() == NATIVE_ADDON_NAME.to_lowercase());
        let called = if renodx {
            "renodx-dlss5"
        } else if ours.len() == 1 {
            "an add-on this tool installs"
        } else {
            "add-ons this tool installs"
        };
        let lead = if renodx {
            "renodx-dlss5 is the add-on this tool's ReShade routes install, and other DLSS 5 tools ship it too".to_string()
        } else {
            format!(
                "{} {} what this tool's ReShade routes install",
                ours.join(", "),
                if ours.len() == 1 { "is" } else { "are" }
            )
        };
        let mid = match notes.last() {
            Some(nt) => format!(" - this folder had one of this tool's earlier installs ({nt})"),
            None if !theirs.is_empty() => format!(" - loaded beside {}, it most likely came with that", theirs.join(", ")),
            None => String::new(),
        };
        let route = rep.route.clone();
        rep.add(
            BAD,
            &format!("A ReShade with {called} is still loading in this game: {}", ours.join(", ")),
            &format!(
                "{lead}{mid}. A ReShade is still beside the executable and loaded it \
after this {route} install, and it hooks the same NGX \
calls as {what}. Press uninstall, take out that ReShade \
(a dxgi.dll, d3d9.dll or d3d12.dll with ReShade.ini next \
to it, and its .addon64 files), then install \
{route} again."
            ),
        );
        if rep.verdict.starts_with("Working") {
            rep.findings.last_mut().unwrap().level = WARN.into();
        } else if !rep.verdict.is_empty() {
            rep.verdict = format!(
                "{} A ReShade with {called} is loading as well - take that ReShade out, then install again.",
                crate::rstrip(&rep.verdict)
            );
        }
    }
    Ok(())
}

/// Read whatever logs apply to this install and explain the outcome.
/// `last_error` is the tool's own last traceback, consulted only for a
/// folder nothing arrived in.
pub fn analyse(m: &dyn Machine, install_dir: &str, last_error: &str) -> PyResult<Report> {
    // A second DLSS hook in the session is said in the verdict, whichever of
    // the returns below produced it (#250).
    let install_dir = pp::pathlib_str(install_dir);
    let mut foreign: Vec<String> = Vec::new();
    let mut rep = Report::default();
    analyse_(m, &install_dir, last_error, &mut foreign, &mut rep)?;
    name_foreign_hooks(&mut rep, &foreign);
    // Stacked on the game's own DLSS 5, or on CheekyFoveatedDLSS's NR: the
    // same rule, said in the verdict (Dalga G).
    crate::process::name_stacked_nr(&mut rep, &install_dir);
    crate::process::probe_findings(&mut rep, &install_dir);
    Ok(rep)
}

static INVALID_REDIST: std::sync::LazyLock<Pat> = std::sync::LazyLock::new(|| {
    Pat::new(
        r"D3D12CreateDevice failed (?:with error code )?0x887e0003",
        &format!("{}(?:{})?{}", ci("d3d12createdevice failed "), ci("with error code "), ci("0x887e0003")),
        Tail::None,
    )
});

pat!(PROVIDER, r"DLSS5_MV_PROVIDER=(\d+) \(([^)]+)\) -> (?:DLSS5_Feed\.fx's own estimator|(\S+) \(([^)]+)\))");
pat!(REGISTERED_V, r#"Registered add-on "([^"]+)" v(\S+)"#);
static RS_D3D9: std::sync::LazyLock<Pat> = std::sync::LazyLock::new(|| {
    Pat::new(r"loaded from '(.*?\\d3d9\.dll)' into", &format!(r"{}'(.*?\\{})' {}", ci("loaded from "), ci("d3d9.dll"), ci("into")), Tail::None)
});
pat!(DREW, r"frame \d+ (?:delivered|evaluated)|first frame fed|\d+ frames: feed CPU");
pat!(WROTE, r"\|\s*(?:INFO|WARN|ERROR)\s*\|\s*\[[^\]]+\]");

fn analyse_(m: &dyn Machine, install_dir: &str, last_error: &str, foreign: &mut Vec<String>, rep: &mut Report) -> PyResult<()> {
    let since = ev::installed_at(install_dir);
    let mut man = ev::manifest(install_dir);
    rep.route = s_or(g(&man, "path"));

    // No install record in this folder (#43, #194).
    if ev::manifest_file(install_dir).is_none() {
        let ours = ev::anything_of_ours(install_dir);
        if ours.is_empty() {
            // An install that crashed says so itself.
            if ev::crash_verdict(rep, last_error) {
                return Ok(());
            }
            rep.add(
                BAD,
                "Nothing of this tool is in this folder.",
                "There is no install record here and none of the files an \
install writes. Either nothing has been installed for \
this game yet, or it went to a different folder - the \
one the executable that actually runs sits in. Pick the \
game and press install, then play once and press did it \
work? again.",
            );
            rep.verdict = "Nothing is installed in this folder - install first.".into();
            rep.ran = false;
            rep.never_ran = true;
            return Ok(());
        }
        rep.no_record = true;
        // The files say which route it was.
        let r = ev::route_from_files(install_dir);
        man.set(J::s("path"), J::Str(r.clone()));
        rep.route = r;
        rep.add(
            WARN,
            "The install record is gone from this folder.",
            &format!(
                "{ours} is here, so an install was made, but \
{} - which records what was written, for which \
game and by which route - is not. Something removed it: a \
cleanup tool, the game's own file verification, or a \
partial uninstall. What is read below is only what the logs \
say; install again to restore the record.",
                model::MANIFEST
            ),
        );
    }

    // The install itself did not finish (#74).
    if matches!(g(&man, "complete"), J::Bool(false)) {
        use dlss5_net::net as n;
        let notes = g(&man, "notes").clone();
        let notes_or = if notes.truthy() { notes.clone() } else { J::List(Vec::new()) };
        // 2.0.6 takes a failed fresh install back out.
        let rolled = dlss5_core::py::ops::contains(&notes_or, n::ROLLED_BACK_NOTE)?;
        if dlss5_core::py::ops::contains(&notes_or, n::DISK_FULL_NOTE)? {
            rep.add(
                BAD,
                "The install stopped because the drive was full.",
                &format!(
                    "{}Free up space on {} - a few hundred MB for most installs, \
about 2 GB and 3 GB for wilsjo2's OptiScaler build - \
then install again.",
                    if rolled {
                        "What it had written was taken back out again. "
                    } else {
                        "Whatever had not been written yet is missing, which is \
why files are listed as gone. "
                    },
                    full_drives(install_dir)
                ),
            );
            rep.verdict = "The drive was full - free up space and install again.".into();
            return Ok(());
        }
        let note_items = items_or_empty(&notes)?;
        let stopped = note_items
            .iter()
            .find_map(|x| match x {
                J::Str(t) if t.starts_with(n::STOP_NOTE) => Some(t[n::STOP_NOTE.len()..].to_string()),
                _ => None,
            })
            .unwrap_or_default();
        // The build picked does not run on this card (#1088).
        let mut card_ = if stopped.to_lowercase().contains(CARD_REFUSAL) { stopped.clone() } else { String::new() };
        if card_.is_empty() {
            // any line of it: what to pick instead comes after the refusal
            let line_ = dlss5_core::py::splitlines(last_error)
                .into_iter()
                .rev()
                .find(|ln| ln.to_lowercase().contains(CARD_REFUSAL))
                .map(|ln| dlss5_core::py::strip(ln).to_string())
                .unwrap_or_default();
            if !line_.is_empty() && !ev::install_crash(last_error).0.is_empty() {
                card_ = line_.chars().take(200).collect();
            }
        }
        if !card_.is_empty() {
            let other_ = if stopped.contains("310.9.16-nvidia") || last_error.contains("310.9.16-nvidia") {
                "310.9.16 (without -nvidia) is the same model with code for RTX 20 to 50: pick that, or set"
            } else {
                "Set"
            };
            rep.add(
                BAD,
                "The build picked for this install does not run on this card.",
                &format!(
                    "It said: {}. {other_} 'nvngx_dlssnr' back to auto - the tool then picks one that runs on your card - and install again.",
                    card_.trim_end_matches('.')
                ),
            );
            rep.verdict = "The build picked will not run on this card - set 'nvngx_dlssnr' to auto and install again.".into();
            return Ok(());
        }
        if !stopped.is_empty() {
            rep.add(
                BAD,
                "The install was stopped before it finished.",
                &format!(
                    "It said: {}. {}",
                    stopped.trim_end_matches('.'),
                    if rolled {
                        "What it had written before that step was taken back \
out, so nothing of it is in this folder."
                    } else {
                        "Whatever came before that step is in \
place; nothing after it was written."
                    }
                ),
            );
            rep.verdict = "The install stopped for a reason of its own - see below.".into();
            return Ok(());
        }
        // An uninstall that could not remove everything records itself the
        // same way.
        if crate::join_j(" ", &note_items)?.contains("uninstall left") {
            rep.add(
                BAD,
                "The uninstall did not finish.",
                "Some files could not be removed because the game or its \
launcher still had them open. Close the game and press \
uninstall again.",
            );
            rep.verdict = "The uninstall left files behind - close the game and uninstall again.".into();
            return Ok(());
        }
        // The install's own traceback, when it names the connection fault (#434).
        if ev::net_stop(rep, last_error) {
            return Ok(());
        }
        // Only files that were written and have since gone can be named.
        let missing: Vec<String> = items_or_empty(g(&man, "files"))?
            .into_iter()
            .filter_map(|f| match f {
                J::Str(t) if !is_file(&join(install_dir, &t)) => Some(t),
                _ => None,
            })
            .collect();
        rep.add(
            BAD,
            "The install did not finish.",
            &format!(
                "This folder was set up part of the way and the install \
stopped - the log says why, and it is \
usually a download that was cut off. {}Install again (whatever downloaded is kept, so it \
carries on), or 'uninstall' first if you would rather \
start from a clean folder.",
                if missing.is_empty() {
                    String::new()
                } else {
                    format!(
                        "Written and now gone: {}{}. ",
                        missing.iter().take(4).cloned().collect::<Vec<_>>().join(", "),
                        if missing.len() > 4 { ", ..." } else { "" }
                    )
                }
            ),
        );
        rep.verdict = "The install never finished - install again.".into();
        return Ok(());
    }

    // The record says it finished, and the folder is empty anyway (#213).
    if ev::anything_of_ours(install_dir).is_empty() && ev::crash_verdict(rep, last_error) {
        return Ok(());
    }

    // Which build of this tool set the folder up: a finding, never a verdict.
    ev::stale_install(rep, &man);

    if rep.route == "optiscaler" {
        crate::routes::analyse_optiscaler(m, install_dir, rep, since, Some(&man))?;
        // This route installs no ReShade, so a ReShade.log beside the game
        // is somebody else's ReShade (#420).
        foreign_reshade(install_dir, since, rep, foreign)?;
        return Ok(());
    }
    if rep.route == "remix" {
        crate::routes::analyse_remix(install_dir, rep, since, &man)?;
        foreign_reshade(install_dir, since, rep, foreign)?;
        return Ok(());
    }
    if rep.route == "amd" {
        // DLSSNR-AMD keeps its own log; none of the NVIDIA routes' logs below
        // can describe it.
        crate::routes::analyse_amd(install_dir, rep, since);
        return Ok(());
    }
    if rep.route == "foveated" {
        // CheekyFoveatedDLSS keeps its own logs and installs no ReShade.
        crate::routes::analyse_foveated(install_dir, rep, since);
        return Ok(());
    }

    let feed = join(install_dir, model::FEED_LOG);
    let host = join(install_dir, model::HOST_LOG);
    let reshade = join(install_dir, model::RESHADE_LOG);

    // Which log can possibly describe THIS install is decided by the route.
    let feeder_route = !["native", "bridge", "renodx", "upstream", "standalone"].contains(&rep.route.as_str());
    let (text, htext) = if feeder_route {
        // 1.18.0-beta copies NGX's own log into the feed log after a failure.
        (
            ev::strip_ngx(ev::last_feed_session(&ev::tail(&feed, TAIL_FEED))),
            ev::strip_ngx(ev::last_feed_session(&ev::tail(&host, TAIL_HOST))),
        )
    } else {
        if is_file(&feed) {
            rep.add(
                INFO,
                "An old dlss5-feed.log is still in the folder.",
                "It is from a previous feeder install and says nothing \
about this one, so it is ignored.",
            );
        }
        (String::new(), String::new())
    };
    // Only the last launch describes what the person just saw.
    let rfull = ev::tail(&reshade, TAIL_RESHADE);
    let mut rtext = ev::last_session(&rfull).to_string();
    // A file with nothing in it is not a log (#182, #155).
    if dlss5_core::py::strip(&rtext).is_empty() {
        rtext = String::new();
    }
    if !text.is_empty() && since != 0.0 && !ev::fresh(&feed, since) {
        rep.add(
            WARN,
            "The log predates the current install.",
            "You have reinstalled since this was written, so it may \
describe the previous setup. Play once and check again.",
        );
    }
    // A ReShade.log from before the install, with no newer log beside it,
    // describes the previous setup.
    let stale_reshade = !rtext.is_empty() && since != 0.0 && !ev::fresh(&reshade, since);
    if stale_reshade && text.is_empty() && htext.is_empty() {
        rtext = String::new();
    }
    // The bridge's own log, only when its clock puts it in ReShade's last
    // session (live.py).
    let brun: Option<BridgeRun> = if rep.route == "bridge" { crate::live::bridge_run(install_dir, &rtext) } else { None };
    for (p, t) in [(&feed, &text), (&reshade, &rtext), (&host, &htext)] {
        if !t.is_empty() {
            if let Some(mt) = crate::mtime(p) {
                rep.log_time = when(mt)?;
            }
            break;
        }
    }
    // Another NGX hook in the folder is a conflict whatever the logs say.
    let hooks = dlss5_installer::other_ngx_hooks(install_dir, &rep.route);
    if !hooks.is_empty() {
        rep.add(
            WARN,
            &format!("Another DLSS hook shares this folder: {}", hooks.iter().take(5).cloned().collect::<Vec<_>>().join(", ")),
            "OptiScaler, a frame-gen unlocker or another RenoDX build \
rewrites the same NGX calls as the DLSS 5 add-on. Flicker \
and greyed-out frame-gen multipliers are the usual result. \
Try one at a time.",
        );
    }
    if text.is_empty() && rtext.is_empty() && htext.is_empty() && rep.route == "standalone" && standalone_ran_here(m, install_dir, since) {
        // ReShade ran here and could not write its own log (#744).
        rep.ran = true;
        let at = m.standalone_log().ok().and_then(|p| crate::mtime(&p)).map(when).transpose()?.unwrap_or_default();
        rep.add(
            WARN,
            "ReShade ran here and left no ReShade.log.",
            &format!(
                "The standalone add-on, which only ReShade loads, wrote its own \
log{}, after this install. ReShade \
writes ReShade.log beside the game, so most likely the game \
cannot write to this folder - one known case is a folder only \
an administrator can write to (Program Files outside a Steam \
library) with the game started normally.",
                if at.is_empty() { String::new() } else { format!(" at {at}") }
            ),
        );
        return crate::routes::analyse_standalone(m, rep, since, true, Some(install_dir), Some(&man));
    }
    if text.is_empty() && rtext.is_empty() && htext.is_empty() {
        return explain_no_log(m, install_dir, &man, rep, stale_reshade);
    }
    rep.ran = true;
    chain_rest(m, install_dir, last_error, foreign, rep, &man, since, &text, &htext, &rtext, &feed, &host, &reshade, &hooks, brun.as_ref())
}

/// (components or {}).get(k): AttributeError on a truthy non-dict
fn comp_get(man: &Dict, k: &str) -> PyResult<J> {
    let c = g(man, "components");
    if !c.truthy() {
        return Ok(J::Null);
    }
    Ok(crate::jg(c, k)?.clone())
}

pat!(FEED_ADDON, r"DLSS 5 add-on: \S+ (v[\d.]+) -- (\S+)");
pat!(TECH_STATE, r"DLSS5_Feed\.fx technique (found|MISSING)");
pat!(TECH_MISSING, r"DLSS5_Feed\.fx technique MISSING");
pat!(FRAME_DONE, r"frame \d+ (?:delivered|evaluated)");
pat!(MV_PROBE, r"MV probe[^\n]*?(\d+)% non-zero");
pat!(DEPTH_PROBE, r"Depth probe[^\n]*");
pat!(PROTOCOL, r"speaks protocol v(\d+), this (?:add-on|host) v(\d+)");
pat!(BUILDING, r"building: (\d+)x(\d+)");
pat!(EVAL_AV, r"evaluate raised 0xC0000005");
pat!(DRV_CHAIN, r"D3D12Core\.dll\s*<-\s*nvngx_dlssnr\.dll\s*<-\s*_nvngx\.dll\s*<-\s*renodx-dlss5");
pat!(PACER, r"an external frame pacer is presenting this swapchain:\s*([^\n]*)");
pat!(RECORDED, r"### (?:CRASH|EXCEPTION) RECORDED ###\s+exception (0x[0-9A-Fa-f]+)[^\n]*?last doing: ([^\n]+)");
pat!(DUMP_WRITTEN, r"crash dump written: ([^\n]+?)\s+--");
pat!(BAD_ALLOC, r"std::bad_alloc|bad allocation");
pat!(REC_AT, r"### (?:CRASH|EXCEPTION) RECORDED ###[^\n]*? at [0-9A-Fa-f]+ in ([^;\n]+?);");
pat!(CF_CRASH, r"CreateFeature raised exception (0x[0-9A-Fa-f]+)");
pat!(READY, r"feature ready[:\s]");
pat!(DELIVERED, r"frame (\d+) (?:delivered|evaluated)");
pat!(PERF_LINE, r"(\d+) frames: feed CPU ([\d.]+) ms/frame[^\n]*?([\d.]+) fps");
pat!(OLD_COMPILER, r"is too old for Shader Model 5\.1|rejects cs_5_1|unrecognized compiler target 'cs_5_1'");
pat!(HOOKFAIL, r"vtable::Hook\(Failed to find (NVSDK_NGX_\w+_EvaluateFeature\w*)");
pat!(PLAIN_HOOKED, r"vtable::Hook\(NVSDK_NGX_\w+_EvaluateFeature\w*\s*hooked");
pat!(STANDS_DOWN, r"dlss5-feed\.addon64 stands down");
pat!(NGX_RES, r"SuperSampling\.FeatureInitResult:? (0x[0-9A-Fa-f]{8}) \(([^)\n]*)\)");
pat!(STOPPED, r"stopped: ([^\n]+)");

fn split_last(s: &str) -> String {
    s.rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

/// `x in names` for a json.loads list of strings
fn jcontains(v: &[String], x: &str) -> bool {
    v.iter().any(|n| n == x)
}

fn bitness_i(man: &Dict) -> Option<i64> {
    py_eq(g(man, "bitness"), &J::Int(dlss5_core::py::int::PyInt::from_i64(64))).then_some(64)
}

/// The rest of _analyse, from "rep.ran = True" on: what loaded, the
/// feeder path, and the decisive part from whichever log has it.
fn chain_rest(
    m: &dyn Machine,
    install_dir: &str,
    _last_error: &str,
    foreign: &mut Vec<String>,
    rep: &mut Report,
    man: &Dict,
    since: f64,
    text: &str,
    htext: &str,
    rtext: &str,
    feed: &str,
    host: &str,
    reshade: &str,
    hooks: &[String],
    brun: Option<&BridgeRun>,
) -> PyResult<()> {
    // Files that went missing after the install are worth saying even when
    // a log exists: the log is from before the quarantine.
    for f in ev::missing_addons(install_dir, man)? {
        rep.add(
            BAD,
            &format!("Add-on missing from the folder: {f}."),
            "It was installed and is no longer there - antivirus \
quarantine, most likely. Restore it and install again.",
        );
    }
    // The motion-vector provider is named several times; the last is real.
    // Feeder 2.0.0's built-in estimator (provider 5) has no technique to name
    // (2.1.1).
    let prov: Vec<(String, String, String, String)> = if text.is_empty() {
        Vec::new()
    } else {
        PROVIDER
            .finditer(text)
            .iter()
            .map(|x| {
                let gi = |i| x.group(text, i).unwrap_or("").to_string();
                let st = gi(4);
                (gi(1), gi(2), gi(3), if st.is_empty() { "builtin".into() } else { st })
            })
            .collect()
    };
    let provider_tech = match prov.last() {
        Some(p) if p.2 != "none" => p.2.clone(),
        _ => String::new(),
    };
    // ReShade attaching to a D3D9 device while the install is for DXGI means
    // the app renders with D3D9 here.
    let d3d9_only = !rtext.is_empty() && rtext.contains("Direct3DCreate9") && !rtext.contains("CreateSwapChain");
    // Set when ReShade's own d3d9.dll stands in front of DXVK (#348).
    let mut rs_verdict = String::new();
    // The feeder's devices on two GPUs (3.0): the frame and the fences never
    // cross between adapters (feeder #100), so that is the cause whatever
    // the next failure line says - a finding AND the headline.
    let feeder_route = !["native", "bridge", "renodx", "upstream", "standalone"].contains(&rep.route.as_str());
    // The helper's log speaks only when it is from the same launch.
    let hsame = !htext.is_empty()
        && crate::helper::helper_same_launch(text, htext, feed, host)
        && (since == 0.0 || ev::fresh(host, since));
    if feeder_route && (!text.is_empty() || hsame) {
        let both: Vec<&str> = [text, if hsame { htext } else { "" }].into_iter().filter(|x| !x.is_empty()).collect();
        if let Some(split) = dlss5_gpu::adapter_split(&both.join("\n")) {
            rep.add(BAD, "The feeder's devices are on two different GPUs.", &split);
            rs_verdict = split;
        }
    }
    let proxy_v = g(man, "proxy");

    // --- what loaded ----------------------------------------------------
    if !rtext.is_empty() {
        let mut loaded: Vec<String> = Vec::new();
        let mut seen_addons: Vec<String> = Vec::new();
        for x in REGISTERED_V.finditer(rtext) {
            // ReShade.log accumulates one line per session (issue #22).
            let (a, b) = (x.group(rtext, 1).unwrap_or(""), x.group(rtext, 2).unwrap_or(""));
            let key = format!("{a}{b}");
            if seen_addons.contains(&key) {
                continue;
            }
            seen_addons.push(key);
            rep.add(OK, &format!("ReShade loaded add-on: {a} {b}"), "");
            loaded.push(a.to_string());
        }
        // Did OUR add-on load? Everything downstream assumes it did (#3).
        let want = match rep.route.as_str() {
            "renodx" => "RenoDX DLSS",
            "upstream" => UPSTREAM_ADDON_NAME,
            "standalone" => STANDALONE_ADDON_NAME,
            "uplift" => UPLIFT_ADDON_NAME,
            _ => NATIVE_ADDON_NAME,
        };
        let mut ours: Vec<String> = match rep.route.as_str() {
            "upstream" => loaded.iter().filter(|n| ev::upstream_named(n)).cloned().collect(),
            "standalone" => loaded.iter().filter(|n| ev::standalone_named(n)).cloned().collect(),
            "uplift" => loaded.iter().filter(|n| n.to_lowercase().contains("uplift")).cloned().collect(),
            _ => loaded.iter().filter(|n| dlss5_core::py::strip(n).to_lowercase() == want.to_lowercase()).cloned().collect(),
        };
        // The feed log names the add-on it found; that counts as loaded too.
        if ours.is_empty() && text.contains("DLSS 5 add-on: renodx") {
            ours = vec![want.to_string()];
        }
        let mut others: Vec<String> =
            loaded.iter().filter(|n| !jcontains(&ours, n) && !n.contains("Feed") && !n.contains("Bridge") && !is_probe(n)).cloned().collect();
        // An add-on also speaks in ReShade.log under its own name (#944).
        let registered = others.clone();
        for v in addon_voices(rtext, &rep.route) {
            if !jcontains(&loaded, &v) && !jcontains(&others, &v) && !is_probe(&v) {
                others.push(v);
            }
        }
        // "Beside ours" only when ours is in the session.
        let feed_loaded = loaded.iter().any(|n| n.contains("Feed"));
        if !ours.is_empty() || feed_loaded {
            *foreign = foreign_hooks(&loaded, &rep.route);
        }
        if !loaded.is_empty() && ours.is_empty() && rep.route != "optiscaler" && !feed_loaded {
            rep.add(
                BAD,
                &format!("The '{want}' add-on did not load."),
                &format!(
                    "ReShade registered {} but not the DLSS 5 add-on this route \
needs. Check the .addon64 is still in the folder \
(antivirus), then reinstall.",
                    if registered.is_empty() { "nothing else".to_string() } else { registered.join(", ") }
                ),
            );
        }
        let native_l = NATIVE_ADDON_NAME.to_lowercase();
        if !ours.is_empty() && others.iter().any(|n| dlss5_core::py::strip(n).to_lowercase() == "renodx dlss") {
            rep.add(
                BAD,
                "Two DLSS add-ons are loaded: ours and ShortFuse's renodx-dlss.",
                "Both hook the same NGX calls. Keep one: uninstall here, \
delete the other .addon64, install again.",
            );
        } else if rep.route == "upstream" && others.iter().any(|n| dlss5_core::py::strip(n).to_lowercase() == native_l) {
            rep.add(
                BAD,
                "Two NGX hooks are loaded: neural-upstream and the renodx-dlss5 add-on.",
                "neural-upstream runs the network itself; renodx-dlss5 \
hooks the same EvaluateFeature call, so both rewrite it. \
Install this route again - it removes \
renodx-dlss5.addon64 - or switch to the native route.",
            );
        } else if rep.route != "upstream" && others.iter().any(|n| ev::upstream_named(n)) {
            rep.add(
                BAD,
                "Two NGX hooks are loaded: the DLSS 5 add-on and neural-upstream.",
                "nvngx.dll.addon64 belongs to the neural-upstream route. \
Install this route again - it moves that add-on aside - \
or switch to the neural-upstream route.",
            );
        } else if rep.route == "standalone" && others.iter().any(|n| dlss5_core::py::strip(n).to_lowercase() == native_l) {
            rep.add(
                BAD,
                "Two add-ons process the frame: standalone-dlssnr and the renodx-dlss5 add-on.",
                "standalone-dlssnr runs the network itself on its own NGX \
session; renodx-dlss5 runs it again on the game's. Install \
this route again - it removes renodx-dlss5.addon64 - or \
switch route.",
            );
        } else if rep.route != "standalone" && others.iter().any(|n| ev::standalone_named(n)) {
            rep.add(
                BAD,
                "Two add-ons process the frame: the DLSS 5 add-on and standalone-dlssnr.",
                "standalone-dlssnr.addon64 (with its nvngx.dll) belongs to \
the standalone route. Install this route again - it moves \
them aside - or switch to the standalone route.",
            );
        } else if !others.is_empty() {
            let files: Vec<&String> = hooks
                .iter()
                .filter(|h| {
                    let l = h.to_lowercase();
                    l.ends_with(".addon64") || l.ends_with(".addon32")
                })
                .collect();
            if !foreign.is_empty() {
                rep.add(
                    BAD,
                    &format!("Another DLSS hook was loaded beside ours: {}", foreign.join(", ")),
                    &format!(
                        "ReShade loads every add-on in the game folder, and \
this one is another DLSS tool's: it works on the same \
frame and the same NGX calls as this route's add-on, \
and two at once end in nothing happening, flicker or \
a crash. Move it out of the folder (or uninstall the \
tool that put it there) and test with ours alone.{}",
                        if files.is_empty() {
                            String::new()
                        } else {
                            format!(
                                " In this folder: {}.",
                                files.iter().take(3).map(|x| x.as_str()).collect::<Vec<_>>().join(", ")
                            )
                        }
                    ),
                );
            }
            let plain: Vec<String> = others.iter().filter(|n| !jcontains(foreign, n)).cloned().collect();
            if !plain.is_empty() {
                rep.add(
                    WARN,
                    &format!("Other ReShade add-ons are loaded: {}", plain.join(", ")),
                    "They share the swap chain with the DLSS 5 add-on. If the \
picture flickers or nothing happens, move their add-on \
files out of the folder and test with ours alone.",
                );
            }
        }
        // Two builds of one add-on in the same launch: a copy left behind
        // under another name establishes a second contract on the same frame.
        let mut families: Vec<(String, Vec<String>)> = Vec::new();
        for n in &loaded {
            let f = ev::family(n);
            match families.iter_mut().find(|(k, _)| *k == f) {
                Some(e) => e.1.push(n.clone()),
                None => families.push((f, vec![n.clone()])),
            }
        }
        for (_, names) in &families {
            // Only worth saying about an add-on this tool installs.
            if names.len() > 1 && names.iter().any(|n| jcontains(&ours, n) || n.contains("Feed") || n.contains("Bridge")) {
                rep.add(
                    BAD,
                    &format!("{} builds of the same add-on are loaded: {}.", names.len(), names.join(", ")),
                    "ReShade loads every .addon64 in the game folder. Two \
of them process the same frame and fight over the \
same DLSS contract, which ends in a freeze or a \
crash. One of them is this tool's - look in the game \
folder for the other .addon64 (an older build kept \
under another name) and move it out, then start the \
game again.",
                );
            }
        }
        let feeder_on = loaded.iter().any(|n| n.contains("Feed"));
        let bridge_on = loaded.iter().any(|n| n.contains("Bridge"));
        if feeder_on && bridge_on {
            // "DLSS 5 DX11 Bridge" is the bridge's name up to 1.1.0 (#439).
            let old_bridge = loaded.iter().any(|n| n.contains("DX11 Bridge"));
            rep.add(
                BAD,
                "Both the feeder and the bridge add-on are loaded.",
                &format!(
                    "Only one route may be installed at a time. This is \
usually an orphan from an earlier install that the \
manifest never recorded. {}",
                    if old_bridge {
                        "The bridge here is an older build, \
dlss5-dx11-bridge.addon64 - install again and it is \
moved aside (uninstall puts it back)."
                    } else {
                        "Uninstall, check no dlss5-feed.addon64, \
dlss5-bridge.addon64 or dlss5-dx11-bridge.addon64 is \
left in the folder, then install again."
                    }
                ),
            );
        }
        // ReShade saying it was loaded from a d3d9.dll means its own copy sits
        // first in the search order, so DXVK never runs (#348). ".*?" up to
        // "' into": a game folder may hold an apostrophe.
        let rs_d3d9 = RS_D3D9.search(rtext);
        let via_dxvk = g(man, "dxvk").truthy() && ["feeder", "native", "bridge"].contains(&s_or(g(man, "path")).as_str());
        if let (true, Some(rd), true) = (d3d9_only, &rs_d3d9, via_dxvk) {
            let g1 = rd.group(rtext, 1).unwrap_or("");
            // The loaded copy's path under the install folder, against the record.
            let loaded_at = g1.replace('\\', "/").to_lowercase();
            let base_at = format!("{}/", install_dir.replace('\\', "/").to_lowercase().trim_end_matches('/'));
            let rel_at = loaded_at.strip_prefix(&base_at).unwrap_or("").to_string();
            let mut mine = false;
            if !rel_at.is_empty() {
                for f in items_or_empty(g(man, "files"))? {
                    if s(&f).replace('\\', "/").to_lowercase() == rel_at {
                        mine = true;
                        break;
                    }
                }
            }
            rep.add(
                BAD,
                "ReShade is loading as d3d9.dll, in front of DXVK.",
                &format!(
                    "ReShade logged that it was loaded from {g1}. \
On a DirectX 9 install DXVK is the game's d3d9.dll and \
ReShade runs as a Vulkan layer; with ReShade's own \
d3d9.dll found first the game draws with Direct3D 9, and \
the feed cannot run on that. {}",
                    if mine {
                        "This install's record lists that file - press \
uninstall, then install again. "
                    } else {
                        "This install did not write that file. Move it out of \
the folder (keep a copy if another mod needs it), then \
install again with 'graphics api' set to DirectX 9. "
                    }
                ),
            );
            rs_verdict = "ReShade loaded as the game's d3d9.dll in front of DXVK, so \
the game stays on DirectX 9 - take that d3d9.dll out and \
install again."
                .into();
            rep.verdict = rs_verdict.clone();
        } else if d3d9_only && ["DX11", "DX12"].contains(&s_or(g(man, "api")).to_uppercase().as_str()) {
            // Nothing after this can work (#479).
            rs_verdict = if is_str(g(man, "kind"), "video") {
                "ReShade found a Direct3D 9 device, not the D3D11/12 this \
install set up - the player is on its Direct3D 9 renderer; in \
MPC-HC's options (Playback > Output) choose MPC Video \
Renderer, then play again."
            } else {
                "ReShade found a Direct3D 9 device, not the D3D11/12 this \
install set up - set 'graphics api' to DirectX 9 and install \
again."
            }
            .into();
            rep.add(
                WARN,
                "ReShade attached to a Direct3D 9 device, not DXGI.",
                "The app renders with D3D9 here (a video player on the EVR \
renderer, or a game that links D3D11 but draws with \
D3D9); the feed needs D3D11/12. Either switch the game \
or player to D3D11/12, or set 'graphics api' to DirectX 9 \
in the game's settings and install again - the game then \
goes through DXVK like any DirectX 9 title.",
            );
        }
        // The game exiting before a swapchain exists means it never got to
        // rendering at all. Vulkan logs vkCreateSwapchainKHR; whatever the
        // API, a frame the feed delivered was drawn (#156, #482).
        let drew = DREW.search(text).is_some() || brun.is_some_and(|b| b.frames != 0);
        if rtext.contains("Registered add-on")
            && rtext.contains("Exiting")
            && !rtext.contains("CreateSwapChain")
            && !rtext.contains("Presenting")
            && !rtext.contains("vkCreateSwapchainKHR")
            && !d3d9_only
            && !drew
        {
            rep.add(
                BAD,
                "The game closed before it drew a single frame.",
                "ReShade attached and the device was created, but no swap \
chain ever was, so the game quit during start-up. That \
points at something in the folder stopping it rather \
than at the DLSS setup. Uninstall and check the game \
starts on its own first.",
            );
        }
        // An add-on's own bracketed lines are proof it loaded (#51), and so
        // is the feed log of this session (#164) - not another launch's or
        // an older install's.
        let wrote = WROTE.search(rtext).is_some();
        let mut attached = ev::attached(text) || ev::attached(htext);
        if attached && since != 0.0 && !ev::fresh(feed, since) {
            attached = false;
        }
        if attached && !ev::same_launch(feed, reshade, 300.0) {
            attached = false;
        }
        // The standalone route has no feed log; its add-on keeps one of its own.
        if !attached && rep.route == "standalone" {
            let sa = m.standalone_log().unwrap_or_default();
            let stext = ev::tail(&sa, TAIL_STANDALONE);
            attached = stext.contains(model::STANDALONE_SESSION);
            if attached && since != 0.0 && !ev::fresh(&sa, since) {
                attached = false;
            }
        }
        let no_reg = !rtext.contains("Registered add-on");
        if no_reg && !wrote && attached {
            rep.add(
                OK,
                "The add-on loaded - it wrote its own log in the session this report reads.",
                "ReShade's own log no longer holds the registration line \
(a long log is read from its tail), but nothing except \
ReShade loads this add-on.",
            );
        }
        if no_reg && !wrote && !attached {
            if ev::reshade_died_early(rtext) {
                rep.add(
                    BAD,
                    "ReShade attached and the session ended before anything else happened.",
                    &format!(
                        "Its log holds nothing but the start-up lines - no \
add-on, no runtime, no swap chain - so the game was \
gone a moment later. That is the game closing during \
start-up rather than anything about the add-ons. \
Uninstall (the game's own files go back), check it \
starts on its own, then install again{}",
                        if ["feeder", "remix", "optiscaler"].contains(&rep.route.as_str()) {
                            "."
                        } else {
                            " and try another name in the 'reshade loads as' dropdown in the game's settings."
                        }
                    ),
                );
            } else {
                rep.add(
                    BAD,
                    "ReShade loaded no add-ons.",
                    "Add-on support requires the ReShade build WITH \
add-ons, and AddonPath must point at the game \
folder.",
                );
            }
            let pl = match proxy_v {
                J::Str(p) => p.to_lowercase(),
                v if !v.truthy() => String::new(),
                v => {
                    return Err(PyErr::new("AttributeError", format!("'{}' object has no attribute 'lower'", v.type_name())))
                }
            };
            if pl == "opengl32.dll" {
                rep.add(
                    INFO,
                    "Or this log is from another program's ReShade.",
                    "This install went in as opengl32.dll, which only \
loads when the game draws with OpenGL; Unity and \
other engines name OpenGL among their backends yet \
draw with Direct3D on Windows. Pick DirectX 11 or \
DirectX 12 in the 'graphics api' dropdown in the \
game's settings and install again.",
                );
            }
        }
        ev::shader_failures(rtext, &provider_tech, rep);
        if rtext.contains("untested build") {
            rep.add(
                WARN,
                "The add-on flagged your nvngx_dlssnr as a build it does not list.",
                "It accepted it, but failures may be specific to that file.",
            );
        }
        if rtext.contains("focus window is the desktop window") {
            rep.add(
                INFO,
                "ReShade skipped a device whose window is the desktop.",
                "Harmless: the app created a throwaway device before its \
real one.",
            );
        }
    }

    // --- the feeder path -------------------------------------------------
    let mut pending = false;
    if !text.is_empty() {
        if let Some(x) = FEED_ADDON.search(text) {
            if x.group(text, 2) == Some("classic") {
                rep.add(
                    INFO,
                    &format!("DLSS 5 add-on {}, classic engine", x.group(text, 1).unwrap_or("")),
                    "An older add-on build. Feeder behaviour differs from the \
newer 'v45+' engine.",
                );
            }
        }
        // Only the last runtime's effect report describes reality.
        let states: Vec<String> = TECH_STATE.finditer(text).iter().map(|x| x.group(text, 1).unwrap_or("").to_string()).collect();
        let found: Option<bool> = if let Some(last) = states.last() {
            Some(last == "found")
        } else if text.contains("technique found") {
            Some(true)
        } else if text.contains("is not loaded") {
            Some(false)
        } else {
            None
        };
        // "MISSING" right after a runtime starts is often just "not compiled
        // yet" (#142).
        let last_missing = TECH_MISSING.finditer(text).iter().map(|x| x.end).max();
        let tail = match last_missing {
            Some(e) => &text[e..],
            None => "",
        };
        pending = found == Some(false)
            && tail.contains("DLSS5_Feed.fx has not resolved yet")
            && !tail.contains("is not loaded")
            && !tail.contains("technique found")
            && FRAME_DONE.search(tail).is_none();
        if found == Some(true) {
            rep.add(OK, "DLSS5_Feed.fx loaded and its textures were found.", "");
        } else if pending {
            rep.add(
                WARN,
                "The game closed while ReShade was still compiling the effects.",
                &format!(
                    "The feed waits a few seconds for DLSS5_Feed.fx to compile \
before it calls it missing, and the session ended inside \
that wait - so nothing here says the shader is broken. \
{} it again and give it that time, and check it \
starts without the install if it closes again.",
                    if FRAME_DONE.search(text).is_some() {
                        "Start"
                    } else {
                        "If the game closed on its own, it closed before the \
feed handed DLSS 5 a single frame: start"
                    }
                ),
            );
        } else if found == Some(false) {
            let gone_ = ev::feeder_shaders_gone(Some(install_dir), Some(man))?;
            if !gone_.is_empty() {
                rep.add(
                    BAD,
                    &format!(
                        "{} {} gone from reshade-shaders\\Shaders.",
                        gone_.join(", "),
                        if gone_.len() == 1 { "is" } else { "are" }
                    ),
                    &if gone_.len() == 1 {
                        "The install wrote it there and it is no longer in the folder - antivirus quarantine, or the \
shader pack was tidied up. Without it the feed never comes up and nothing reaches DLSS 5. Install again."
                    } else {
                        "The install wrote them there and they are no longer in the folder - antivirus quarantine, or \
the shader pack was tidied up. Without them the feed never comes up and nothing reaches DLSS 5. Install again."
                    },
                );
                rs_verdict = if gone_.len() == 1 {
                    "A shader the feed needs was removed after the install - install again."
                } else {
                    "Shaders the feed needs were removed after the install - install again."
                }
                .to_string();
            } else {
                rep.add(
                    BAD,
                    "DLSS5_Feed.fx never loaded.",
                    "Check the ReShade overlay for a compile error and that \
reshade-shaders\\Shaders holds DLSS5_Feed.fx.",
                );
            }
        }
        if let (Some((_n, name, t, state)), false) = (prov.last(), pending) {
            if state == "builtin" {
                rep.add(OK, "Motion vectors: the feeder's built-in estimator (nothing to enable).", "");
            } else if state.contains("enabled") {
                rep.add(OK, &format!("Motion vectors: {name} is enabled."), "");
            } else if state.contains("not installed") {
                // Issue #101: "not installed" over a file list that showed
                // the shader in the folder. Look before repeating it.
                let shader = match t.split_once('@') {
                    Some((_, b)) => b.to_string(),
                    None => String::new(),
                };
                let on_disk = !shader.is_empty() && is_file(&join(&join(&join(install_dir, "reshade-shaders"), "Shaders"), &shader));
                if on_disk {
                    rep.add(
                        BAD,
                        &format!("Motion vectors: {name} is installed but not switched on."),
                        &format!(
                            "{shader} is in reshade-shaders\\Shaders, so \
nothing is missing - the technique itself is \
off, or another motion-vector technique is on \
in its place. This build of DLSS5_Feed.fx reads \
{name} and nothing else. Open the ReShade \
overlay, tick {name} and put it ABOVE \
'DLSS 5 Feed' in the list, or install again to \
have the tool write the order itself."
                        ),
                    );
                } else {
                    rep.add(BAD, &format!("Motion vectors: {name} is not installed."), "");
                }
            } else {
                rep.add(
                    BAD,
                    &format!("Motion vectors: {name} is {state}."),
                    "Enable that technique in the ReShade overlay, ABOVE \
'DLSS 5 Feed' in the list.",
                );
            }
        }
        if let Some(last) = MV_PROBE.finditer(text).iter().map(|x| x.group(text, 1).unwrap_or("").to_string()).next_back() {
            let v = crate::dec_big(&last);
            if v.is_zero() {
                rep.add(
                    WARN,
                    "Motion vectors measured 0% non-zero.",
                    "If you were moving, the provider is producing nothing \
and you will see smearing.",
                );
            } else {
                rep.add(OK, &format!("Motion vectors look alive ({v}% non-zero)."), "");
            }
        }
        // Flat depth means ReShade handed the feed no depth buffer.
        if let Some(d) = DEPTH_PROBE.finditer(text).iter().map(|x| x.group(text, 0).unwrap_or("").to_string()).next_back() {
            if d.contains("sampled depth is flat") {
                if is_str(g(man, "kind"), "video") {
                    rep.add(INFO, "No depth in a video player - expected.", "");
                } else {
                    rep.add(
                        WARN,
                        "ReShade is not giving the feed a depth buffer.",
                        &format!("The sampled depth is flat. {}", model::DEPTH_HINT),
                    );
                }
            }
        }
        if text.contains("host spawned") {
            rep.add(OK, "The helper process (host64) started.", "");
            if text.contains("host connected") {
                rep.add(OK, "The game and the helper are talking.", "");
            } else {
                let both = [text, htext].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join("\n");
                if let Some(mis) = PROTOCOL.search(&both) {
                    // Feeder 2.0.0 (IPC v12): two releases refuse each other.
                    rep.add(
                        BAD,
                        "The add-on and host64\\dlss5-feed-host64.exe are from different DLSS5-Feeder releases.",
                        &format!(
                            "One side speaks protocol v{}, the other \
v{}, and they refuse each other. Close \
the game, wait until dlss5-feed-host64.exe has \
exited, and install again.",
                            mis.group(&both, 1).unwrap_or(""),
                            mis.group(&both, 2).unwrap_or("")
                        ),
                    );
                    rs_verdict = "The feeder's add-on and its helper are from \
different releases - close the game and \
install again."
                        .into();
                } else {
                    rep.add(BAD, "The helper started but never connected.", "");
                }
            }
            // #987: the game threw its device away seconds after start.
            if text.contains("rejected late add-on registration") {
                rep.add(
                    WARN,
                    "The game rebuilt its graphics device during start-up, and ReShade refused the add-on on the new one.",
                    "The feeder's log: 'a new Vulkan device generation \
appeared, but ReShade rejected late add-on \
registration'. Start the game in fullscreen or \
borderless at the display's own resolution, so it \
starts in the mode it ends up in and does not rebuild.",
                );
            }
            rep.add(
                INFO,
                "On 32-bit the DLSS 5 page in the game's overlay \
drives the 64-bit helper; the helper's own window \
is there too, but do not alt-tab to it while \
playing - that minimizes the game and tears the \
feature down.",
                "",
            );
        }
        // A minimized window has a 160x28 client area on Windows (Bayonetta);
        // a bordered window presents a few pixels short of the display.
        let mut sizes: Vec<String> = BUILDING
            .finditer(text)
            .iter()
            .map(|x| format!("{}x{}", x.group(text, 1).unwrap_or(""), x.group(text, 2).unwrap_or("")))
            .collect();
        sizes.sort();
        sizes.dedup();
        let small = |sz: &str| -> bool {
            let (w, h) = sz.split_once('x').unwrap_or(("", ""));
            crate::dec_big(w).cmp_i64(640).is_lt() || crate::dec_big(h).cmp_i64(360).is_lt()
        };
        let tiny: Vec<String> = sizes.iter().filter(|x| small(x)).cloned().collect();
        let rest: Vec<String> = sizes.iter().filter(|x| !small(x)).cloned().collect();
        let big = ev::biggest(&rest);
        let mut short: Vec<String> = Vec::new();
        for x in &rest {
            if ev::near(x, &big, 0.10)? {
                short.push(x.clone());
            }
        }
        if !short.is_empty() {
            rep.add(
                WARN,
                &format!(
                    "The game was presenting a few pixels short of its display size ({} against {big}).",
                    short.join(", ")
                ),
                "That is a bordered window: the swap chain is the client \
area, and the neural result does not land on the screen \
- everything reports success and nothing changes, \
whatever you set. Use borderless or true fullscreen so \
the game presents at the full display size, then switch \
neural rendering on (F6).",
            );
        }
        if !tiny.is_empty() {
            rep.add(
                WARN,
                &format!("The game window was minimized while the feed was running (rebuilt at {}).", tiny.join(", ")),
                "DLSS cannot be created that small, so every attempt fails \
until the window comes back. Alt-tabbing out of an \
exclusive-fullscreen game minimizes it - and on 32-bit \
the DLSS 5 panel is a separate window, so opening it does \
exactly that. The panel's settings are saved, so set them \
once, then restart and play without alt-tabbing - or run \
the game windowed / borderless.",
            );
        }
        if rest.len() > 1 && short.is_empty() {
            rep.add(
                WARN,
                &format!("Rebuilt at {} different resolutions ({}).", rest.len(), rest.join(", ")),
                "Changing resolution while neural rendering is on forces a \
rebuild and is a common cause of freezes.",
            );
        }
    }
    let _ = pending;

    // D3D12_ERROR_INVALID_REDIST (#1035): Windows refused every Direct3D 12
    // device in this process. Not answered for a helper install (gate 2.1.1).
    let all3 = [text, htext, rtext].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join("\n");
    if !g(man, "feed_helper").truthy() && INVALID_REDIST.search(&all3).is_some() {
        let exe = join(install_dir, &s_or(g(man, "exe")));
        let why = if g(man, "exe").truthy() { dlss5_core::pe::agility_unmet(Path::new(&exe)) } else { String::new() };
        rep.add(
            BAD,
            "Windows would not create a Direct3D 12 device in this game's process (D3D12_ERROR_INVALID_REDIST, 0x887E0003).",
            &format!(
                "{}The game itself does not draw with Direct3D 12 and never \
notices; every route that needs a Direct3D 12 device inside \
the game fails the same way. Nothing this install wrote \
causes it. The feeder route can run DLSS outside the game, \
which may get past this: pick the feeder route, tick 'run \
DLSS in a helper process' in the game's settings, install \
again and press 'did it work?'.",
                if why.is_empty() {
                    "The usual cause: the game asks Windows for a Direct3D 12 \
Agility SDK it does not ship, and this Windows' own is \
older. "
                        .to_string()
                } else {
                    format!("{why} ")
                }
            ),
        );
        rep.verdict = "Direct3D 12 cannot start inside this game on this Windows - see below for the feeder's helper mode.".into();
        return Ok(());
    }
    // The standalone add-on keeps a log of its own, outside the folder.
    if rep.route == "standalone" {
        return crate::routes::analyse_standalone(m, rep, since, !rtext.is_empty(), Some(install_dir), Some(man));
    }
    // neural-upstream writes its whole run into ReShade.log under [NRPRE].
    if rep.route == "upstream" && rtext.contains("[NRPRE]") {
        return crate::routes::analyse_upstream(rep, rtext);
    }
    // GITC-Uplift says in ReShade.log what it is doing (#946).
    if rep.route == "uplift" && rtext.contains("Uplift") {
        crate::routes::analyse_uplift(rep, rtext, Some(install_dir));
        return Ok(());
    }

    // --- the decisive part, from whichever log has it --------------------
    let joined = all3;
    let sa_fits = || {
        let api = s_or(g(man, "api"));
        dlss5_dlss::standalone_fits(Some(&api), bitness_i(man))
    };
    // Driver 616.64+ with renodx-dlss5 4.6/4.7: an access violation inside
    // D3D12Core.dll on every evaluate; the chain is the signature (#37).
    if EVAL_AV.search(&joined).is_some() && DRV_CHAIN.search(&joined).is_some() {
        let have_v = comp_get(man, "renodx")?;
        let have = if have_v.truthy() { s(&have_v) } else { String::new() };
        let pinned = have.starts_with("4.5");
        let sa = sa_fits();
        rep.add(
            BAD,
            "Every DLSS evaluate faults inside NVIDIA's NGX runtime (D3D12Core.dll <- nvngx_dlssnr.dll <- _nvngx.dll <- renodx-dlss5).",
            &format!(
                "This is NVIDIA driver 616.64 or newer: the driver routes the \
feature into the runtime itself and the renodx-dlss5 add-on \
does not survive it (measured by the feeder's author, \
DLSS5-Feeder #54). {}{}",
                if pinned {
                    format!(
                        "This install already carries {have}, the build that \
passes on most games there, so on this one the fault is \
in the driver's runtime itself and no renodx-dlss5 \
build this tool can install changes it. "
                    )
                } else {
                    "Install again: the tool pins the add-on to 4.55 on these \
drivers, which passes on most games. "
                        .to_string()
                },
                if sa {
                    "Worth trying before the driver: the standalone route, \
which runs its own feed and never goes through \
renodx-dlss5, and for games that ship DLSS the bridge \
route, which works around the fault in memory. Rolling \
the driver back to 616.56 is the surer test."
                } else {
                    "The bridge route works around it in memory for games that \
ship DLSS; otherwise rolling the driver back to 616.56 is \
the answer."
                }
            ),
        );
        // The shared results are what put standalone first here.
        let alt = if sa { "try the standalone route, or " } else { "" };
        rep.verdict = if pinned {
            format!("Driver 616.64+ faults inside NGX even with renodx-dlss5 {have} - {alt}roll the driver back to 616.56.")
        } else {
            format!(
                "Driver 616.64+ faults with renodx-dlss5 4.6/4.7 - install again (the tool pins 4.55){}",
                if sa { ", or try the standalone route." } else { "." }
            )
        };
        return Ok(());
    }
    // An external frame pacer between the feed and the screen (#63).
    let pacer = PACER.search(&joined);
    if let Some(p) = &pacer {
        rep.add(
            WARN,
            "Something else is pacing the frames this game presents.",
            &format!(
                "The feed counted more presents than frames it fed ({}). NVIDIA Smooth Motion does exactly this. Turn it off for \
this game in the NVIDIA app (Graphics -> this game -> Smooth \
Motion) and start it again: where a game draws with Vulkan, \
this combination has been reported to take it down.",
                cut(dlss5_core::py::strip(p.group(&joined, 1).unwrap_or("")), 120)
            ),
        );
    }
    // Feeder 1.19 prints EXCEPTION RECORDED where it used to print CRASH
    // RECORDED with a stack line (#562).
    if let Some(rec) = RECORDED.search(&joined) {
        let code = rec.group(&joined, 1).unwrap_or("").to_string();
        let doing = rec.group(&joined, 2).unwrap_or("").to_string();
        let where_ = match DUMP_WRITTEN.search(&joined) {
            Some(d) => format!(
                " and the dump ({}; zip it, it shrinks to a few MB)",
                dlss5_core::py::strip(d.group(&joined, 1).unwrap_or(""))
            ),
            None => String::new(),
        };
        // Whose crash is it? The handler catches every crash in the process.
        let mut chain = ev::fault_chain(&joined, Some("crash"));
        if chain.is_empty() {
            // No stack line: the new shape names the faulting module only.
            if let Some(a) = REC_AT.search(&joined) {
                chain = vec![split_last(dlss5_core::py::strip(a.group(&joined, 1).unwrap_or("")))];
            }
        }
        let inner = chain.first().cloned().unwrap_or_default();
        let mine: Vec<String> = chain.iter().filter(|c| ev::in_(c, model::OURS_IN_STACK)).cloned().collect();
        let pacer_note = if pacer.is_some() {
            " The feed also measured an external frame pacer on \
this swapchain (above): that is the first thing to \
turn off."
        } else {
            ""
        };
        let exe_name = crate::pname(&s_or(g(man, "exe"))).to_lowercase();
        let inner_is_game = !exe_name.is_empty() && inner.to_lowercase() == exe_name;
        let first4 = chain.iter().take(4).cloned().collect::<Vec<_>>().join(" <- ");
        let doing_s = dlss5_core::py::strip(&doing).to_string();
        let files_named = |inner: &str| -> PyResult<bool> {
            for f in items_or_empty(g(man, "files"))? {
                if crate::pname(&s(&f)).to_lowercase() == inner.to_lowercase() {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        if !chain.is_empty() && inner_is_game && mine.is_empty() {
            // The innermost frame is the game, and nothing of ours below it.
            rep.add(
                BAD,
                &format!("The game crashed ({code}), and the feed recorded it while {doing_s}."),
                &format!(
                    "The stack the feeder wrote down is {first4} - the game's own code, with no add-on of ours in it. \
Nothing of ours raised this fault, so another feeder \
build is unlikely to change it.{pacer_note} Next, one at a time: turn off any overlay that draws \
in this game (Smooth Motion, the NVIDIA overlay, \
Discord, RivaTuner), and if it still happens, uninstall \
here and confirm the game is stable on its own."
                ),
            );
            rep.verdict = "The crash is in the game's own code - no add-on in the stack.".into();
        } else if !chain.is_empty()
            && mine.is_empty()
            && !ev::in_(&inner, model::NGX_IN_STACK)
            && inner.to_lowercase().ends_with(".asi")
            && !files_named(&inner)?
        {
            // A mod or hook another program put in the folder.
            let early = doing.contains("nothing yet");
            rep.add(
                BAD,
                &format!("The crash ({code}) is inside {inner}, a file this tool did not install."),
                &format!(
                    "The feed's own handler recorded it{}{}Take {inner} (or the mod that owns it) out of \
the game's folder, start the game once, and put it back \
only if the crash stays away.{pacer_note}",
                    if early {
                        " before the feeder had done any work, so the fault is \
in that file's own code. "
                    } else {
                        ". "
                    },
                    if inner.to_lowercase().ends_with(".asi") {
                        "An .asi file is a plugin loaded into the game by a \
mod loader. "
                    } else {
                        ""
                    }
                ),
            );
            rep.verdict = format!("The crash is in {inner}, not in this install - take that file out and try again.");
        } else if !chain.is_empty() && ev::in_(&inner, model::NGX_IN_STACK) {
            let sa = sa_fits();
            rep.add(
                BAD,
                &format!(
                    "The crash ({code}) is inside the Direct3D 12 / NGX runtime ({inner}), reached through {}.",
                    mine.first().map(String::as_str).unwrap_or("the DLSS 5 add-on")
                ),
                &format!(
                    "The stack is {}. The feed \
asked the runtime for a neural frame and the runtime \
faulted, so no feeder build changes it. Try another \
'dlss5 add-on' build in the game's settings, and if the \
driver is 616.64 or newer, {}roll it back to 616.56.",
                    chain.iter().take(5).cloned().collect::<Vec<_>>().join(" <- "),
                    if sa {
                        "try the standalone route (it does not load \
renodx-dlss5), or "
                    } else {
                        ""
                    }
                ),
            );
            rep.verdict = "The crash is in the graphics runtime, not in the feed - try another DLSS 5 add-on build.".into();
        } else if BAD_ALLOC.search(rec.group(&joined, 0).unwrap_or("")).is_some() {
            // #1104: a C++ bad_alloc is an allocation that failed, whichever
            // module raised it. Another feeder build does not add memory.
            let x86 = py_eq(g(man, "bitness"), &J::Int(dlss5_core::py::int::PyInt::from_i64(32)));
            rep.add(
                BAD,
                &format!("The game ran out of memory ({code}, std::bad_alloc)."),
                &format!(
                    "{} If it still closes, uninstall here and start the game \
once: that shows whether it closes on its own.",
                    if x86 {
                        "A 32-bit game can use 2 GB, or 4 GB when its exe is \
large address aware, however much memory the PC has. \
The game, ReShade and the feed share it. Lower the \
game's texture quality, anti-aliasing and resolution, \
take other mods and overlays out, and start it again."
                    } else {
                        "An allocation failed in the game's process. Close other \
programs, let Windows manage the page file, lower the \
game's texture quality, and start it again."
                    }
                ),
            );
            rep.verdict =
                "The game ran out of memory - lower its texture quality and anti-aliasing, then start it again.".into();
        } else {
            let named = if chain.is_empty() { String::new() } else { format!(" The stack is {first4}.") };
            rep.add(
                BAD,
                &format!("The feed recorded a crash ({code}) while {doing_s}."),
                &format!(
                    "That is the feeder itself going down, not the install.{named}{pacer_note}{} Then report it to the \
DLSS5-Feeder project with this log{where_}.",
                    feed_crash_tries(feed_dial(man))
                ),
            );
            rep.verdict = "The feed crashed after starting - a feeder bug; try another feeder build.".into();
        }
        return Ok(());
    }
    // The helper's own fault outranks everything the game's side says after
    // it (#252). Only its log from the same launch speaks.
    if !htext.is_empty()
        && crate::helper::helper_same_launch(text, htext, feed, host)
        && (since == 0.0 || ev::fresh(host, since))
        && crate::helper::helper_verdict(rep, htext)
    {
        return Ok(());
    }
    let crash = CF_CRASH.search(&joined).map(|x| x.group(&joined, 1).unwrap_or("").to_string());
    let ready = READY.search(&joined).is_some();
    let delivered: Vec<String> = DELIVERED.finditer(&joined).iter().map(|x| x.group(&joined, 1).unwrap_or("").to_string()).collect();
    let perf = PERF_LINE.search(&joined).map(|x| {
        (
            x.group(&joined, 1).unwrap_or("").to_string(),
            x.group(&joined, 2).unwrap_or("").to_string(),
            x.group(&joined, 3).unwrap_or("").to_string(),
        )
    });
    // The neural pass is cs_5_1; a game's bundled d3dcompiler_47.dll that
    // predates it fails the compile.
    let old_compiler = OLD_COMPILER.search(&joined).is_some();

    if joined.contains("NVSDK_NGX") && joined.contains("-> 0x00000001") {
        rep.add(OK, "NGX initialised successfully.", "");
    }
    if joined.contains("SuperSampling.Available=1") {
        rep.add(OK, "The driver reports DLSS as available.", "");
    } else if joined.contains("SuperSampling.Available=0") {
        rep.add(
            BAD,
            "The driver reports DLSS as NOT available.",
            "Usually a driver too old for this NGX runtime, or the game \
running on the wrong GPU.",
        );
    }
    // A failed hook of NVSDK_NGX_..._EvaluateFeature: the driver's age is
    // read whenever the line is there, and it decides (#75, #127).
    let hookfail = HOOKFAIL.search(rtext).map(|x| x.group(rtext, 1).unwrap_or("").to_string());
    let plain_hooked = PLAIN_HOOKED.search(rtext).is_some();
    let mut drv = String::new();
    let mut old_driver: Option<bool> = None;
    if hookfail.is_some() {
        drv = m.driver_version().unwrap_or_default();
        if !drv.is_empty() {
            old_driver = dlss5_gpu::driver_at_least("616.56", Some(&drv)).map(|ok| !ok);
        }
    }
    let too_old = old_driver == Some(true) || (old_driver.is_none() && !plain_hooked);
    // ...and only when nothing else worked.
    if let Some(hf) = &hookfail {
        if too_old && delivered.is_empty() && !ready && crash.is_none() {
            let od = old_driver == Some(true);
            rep.add(
                BAD,
                &if od {
                    format!("This machine's driver, {drv}, is older than DLSS 5 itself.")
                } else {
                    "The driver's NGX runtime does not export the call the add-on hooks.".to_string()
                },
                &format!(
                    "The add-on logged 'Failed to find {hf}'. \
616.56 is the first driver documented to carry the \
neural-rendering runtime{}",
                    if od {
                        format!(
                            ", and this machine reports {drv} - if that is the \
driver the game ran with, nothing else in this folder \
can make up for it. Update the graphics driver and \
install again."
                        )
                    } else {
                        ", and this machine's driver version could not be read - \
if it is older than that, nothing else in this folder can \
make up for it. Check the driver is 616.56 or newer."
                            .to_string()
                    }
                ),
            );
            rep.verdict = if od {
                "The driver has no DLSS 5 entry point - update the graphics driver."
            } else {
                "The add-on found no DLSS 5 entry point to hook - check the driver is 616.56 or newer."
            }
            .into();
            return Ok(());
        }
        if old_driver == Some(false) && !plain_hooked && delivered.is_empty() && !ready && crash.is_none() {
            // A driver that carries DLSS 5, and nothing of this entry point
            // was hooked at all.
            rep.add(
                WARN,
                &format!("The add-on could not hook {hf}."),
                &format!(
                    "On driver {drv} this is not the driver being too old. No \
other EvaluateFeature call shows as hooked either, so this \
session may have had nothing to run the model on - the \
add-on's panel in the game says for certain."
                ),
            );
        }
    }
    // 1.18.0-beta: both feeder add-ons beside the game.
    if STANDS_DOWN.search(&joined).is_some() && delivered.is_empty() && !ready && crash.is_none() {
        rep.add(
            BAD,
            "Two feeder add-ons are in the folder: dlss5-feed.addon64 and dlss5-feed-helper.addon64.",
            "The feed logged that dlss5-feed-helper.addon64 is beside \
it, so dlss5-feed.addon64 stood down and did nothing in the \
game's process. For the helper mode, tick 'run DLSS in a \
helper process' in the game's settings and install again - \
it puts in the helper add-on alone. Otherwise delete \
dlss5-feed-helper.addon64. Then start the game again.",
        );
        rep.verdict = "Two feeder add-ons in one folder - keep one of the two.".into();
        return Ok(());
    }
    // 1.18.0-beta prints NGX's own result when DLSS cannot be created; the
    // last one counts.
    let ngx_res = NGX_RES
        .finditer(&joined)
        .into_iter()
        .last()
        .map(|x| (x.group(&joined, 1).unwrap_or("").to_string(), x.group(&joined, 2).unwrap_or("").to_string()));
    let in_process = joined.contains("would not set DLSS up inside this game's process");
    if (in_process || ngx_res.as_ref().is_some_and(|r| r.0.to_uppercase().starts_with("0XBAD")))
        && delivered.is_empty()
        && !ready
        && crash.is_none()
    {
        let code = match &ngx_res {
            Some((c, nm)) => format!(" ({}, {c})", if nm.is_empty() { "no name" } else { nm }),
            None => String::new(),
        };
        if in_process {
            rep.add(
                BAD,
                &format!("The feeder logged that NGX would not set DLSS up inside this game's process{code}."),
                "That is the feeder's own reading: this game's process \
is the problem, not necessarily the GPU or driver. Try \
the standalone-dlssnr or optiscaler route for this game, \
or keep the feeder and tick 'run DLSS in a helper \
process' in the game's settings: DLSS then runs in \
host64\\dlss5-feed-host64.exe, outside the game.",
            );
            rep.verdict = "DLSS could not start inside this game's process - \
tick 'run DLSS in a helper process', or try another \
route."
                .into();
        } else {
            rep.add(
                BAD,
                &format!("NGX refused to set DLSS up{code}."),
                "Try another route for this game. If you press 'report a \
bug', this report goes with it: the name above is the \
reason NGX gave.",
            );
            rep.verdict = "NGX refused to create DLSS - see its reason below.".into();
        }
        return Ok(());
    }

    let mut bridged = false; // the bridge's own log gave the verdict
    if let Some(c) = &crash {
        rep.add(
            BAD,
            &format!("Creating the DLSS feature crashed ({c})."),
            "The add-on and the nvngx_dlssnr build disagree. Nothing the \
install did wrong - try another combination: a different \
renodx build, or another nvngx_dlssnr that still supports \
your card.",
        );
        rep.verdict = "DLSS never started - the add-on crashed creating the feature.".into();
    } else if let Some(lastd) = delivered.last() {
        rep.add(OK, &format!("Frames are being processed ({} logged, last was frame {lastd}).", delivered.len()), "");
        if let Some((a, b, c)) = &perf {
            rep.add(INFO, &format!("{a} frames at {c} fps, {b} ms/frame spent on the feed."), "");
        }
        // Frames came, and then the feed said it stopped (#156).
        let last_frame = FRAME_DONE.finditer(text).iter().map(|x| x.end as i64).max().unwrap_or(-1);
        let mut stop: Option<String> = None;
        for x in STOPPED.finditer(text) {
            if (x.start as i64) > last_frame {
                stop = Some(x.group(text, 1).unwrap_or("").to_string());
            }
        }
        if old_compiler {
            rep.add(BAD, "The game's own d3dcompiler_47.dll is too old for the neural pass.", model::COMPILER_FIX);
            rep.verdict = "Frames flow, but neural rendering is silently doing nothing - old d3dcompiler_47.dll in the game folder.".into();
        } else if let Some(st) = stop {
            let why = dlss5_core::py::strip(st.split(" -- ").next().unwrap_or("")).trim_end_matches('.').to_string();
            rep.add(
                BAD,
                &format!("The feed stopped after frame {lastd}: {why}."),
                &format!(
                    "The game kept running without the pass from that point. {}",
                    if why.contains("host") {
                        "On a 32-bit game the pass runs in a 64-bit helper; \
host64\\dlss5-feed-host.log, when it is there, says why \
it ended. If that is a crash inside NVIDIA's runtime \
on driver 616.64 or newer, 616.56 is the test."
                    } else {
                        "dlss5-feed.log has the lines just before it."
                    }
                ),
            );
            rep.verdict = "It started, then the feed stopped - see why below.".into();
        } else {
            rep.verdict = "Working.".into();
        }
    } else if ready {
        rep.add(
            WARN,
            "The feature was created but no frames were delivered.",
            "Neural rendering may still be switched off in the DLSS 5 panel.",
        );
        // A display mode change can leave ReShade without a depth buffer.
        rep.add(INFO, "If it is switched on and still does nothing, check the depth buffer.", model::DEPTH_HINT);
        rep.verdict = "Set up correctly, but not switched on yet.".into();
    } else if joined.contains("failure: resource build") {
        rep.add(BAD, "Building the feed resources failed.", "");
        rep.verdict = "DLSS never started.".into();
    } else if old_compiler {
        rep.add(BAD, "The game's own d3dcompiler_47.dll is too old for the neural pass.", model::COMPILER_FIX);
        rep.verdict = "The neural pass cannot compile - old d3dcompiler_47.dll in the game folder.".into();
    } else if ["native", "bridge", "renodx", "upstream"].contains(&rep.route.as_str()) {
        let panel = match rep.route.as_str() {
            "renodx" => "RenoDX DLSS tab",
            "upstream" => model::UPSTREAM_PANEL,
            _ => "DLSS 5 Neural Rendering panel",
        };
        // Half of what that overlay would show is in ReShade.ini; only where
        // that add-on is the one installed.
        let switch = if rep.route == "native" || rep.route == "bridge" { ev::addon_switch(install_dir, rep) } else { String::new() };
        if brun.is_none() && rep.route == "bridge" {
            rep.add(
                INFO,
                &format!("{} has nothing from this launch.", model::BRIDGE_LOG),
                &format!(
                    "The bridge did not load, or the file is from an earlier \
launch. Open the ReShade overlay and check the {panel}: \
it shows the live state."
                ),
            );
        } else if brun.is_none() {
            rep.add(
                INFO,
                "This route leaves no frame log of its own.",
                &if switch.is_empty() {
                    format!("Open the ReShade overlay and check the {panel}: it shows the live state and whether it is switched on.")
                } else {
                    format!("Open the ReShade overlay and check the {panel}: it shows the live state, frame by frame.")
                },
            );
        }
        if rep.route == "upstream" {
            rep.add(
                INFO,
                "If the picture only gets darker, switch the route to native.",
                "neural-upstream normalises the frame against the game's \
exposure buffer, and some games do not expose one; the \
native route runs after the game's own tone mapping.",
            );
        }
        let nolog = if rep.route == "bridge" { "The bridge's log has nothing from this launch" } else { "This route logs no frames" };
        rep.verdict = if switch == "off" {
            "The add-ons are loaded and the neural pass is switched off in \
the add-on itself - turn it on in the overlay."
                .to_string()
        } else if switch == "on" {
            format!("Add-ons loaded and the switch is on. {nolog}, so the {panel} is the only live picture.")
        } else {
            format!(
                "Add-ons loaded. Confirm in the {panel} - {}",
                if rep.route == "bridge" {
                    "the bridge's log has nothing from this launch."
                } else {
                    "this route does not log frames."
                }
            )
        };
        // Half of that confirmation is a fact we already have.
        crate::process::loaded_note(m, install_dir, man, rep)?;
        let mut sub_off = false;
        let synthetic = matches!(g(man, "native_dlss"), J::Bool(false));
        if rep.route == "bridge" && synthetic {
            // #127: an unstamped settings file is replaced by the bridge with
            // its defaults, substitute off.
            use dlss5_feedcfg as fc;
            let cfgp = join(install_dir, fc::BRIDGE_NAME);
            let (first, on) = match dlss5_core::py::os::read_text_replace(Path::new(&cfgp)) {
                Err(_) => (fc::BRIDGE_STAMP.to_string(), true),
                Ok(t) => {
                    let first = dlss5_core::py::strip(t.split('\n').next().unwrap_or("")).to_string();
                    let vals = fc::read(Path::new(&cfgp));
                    let v = vals
                        .iter()
                        .rev()
                        .find(|(k, _)| k == "synth")
                        .map(|(_, v)| serde_json::Value::String(v.clone()))
                        .unwrap_or(serde_json::Value::from(0));
                    let x = fc::number(&v, 0.0);
                    if !x.is_finite() {
                        (fc::BRIDGE_STAMP.to_string(), true)
                    } else {
                        (first, x.trunc() != 0.0)
                    }
                }
            };
            if first != fc::BRIDGE_STAMP && !on {
                rep.add(
                    BAD,
                    "The bridge replaced the settings this install wrote.",
                    &format!(
                        "This game has no DLSS of its own, so the bridge needs \
its substitute contract, which the install switches \
on in {}. That file does not start \
with '{}', so the bridge replaced it \
with its defaults, where the substitute is off. \
Install the bridge route again.",
                        fc::BRIDGE_NAME,
                        fc::BRIDGE_STAMP
                    ),
                );
                rep.verdict = "The bridge's substitute is off - install the bridge route again.".into();
                sub_off = true;
            }
        }
        if let Some(b) = brun {
            // A switch turned off in the add-on still comes first (gate 2.0.7).
            let was = rep.verdict.clone();
            bridged = crate::live::bridge_verdict(rep, b, panel, rtext, synthetic);
            if switch == "off" || (sub_off && !(!b.stop.is_empty() || b.crashed)) {
                rep.verdict = was;
                bridged = false;
            }
        }
    } else {
        // A log that stops at the hooks it installed (#164); frames shipped
        // to the 64-bit helper prove a runtime existed (#252, gate 2.0.6).
        if crate::helper::fed_the_helper(rep, text, htext, false) {
        } else if ev::attached(text) && model::FEED_GOT_RUNTIME.search(text).is_none() && model::FEED_GOT_RUNTIME.search(htext).is_none() {
            rep.add(
                WARN,
                "The add-on loaded, and ReShade never handed it an effect runtime.",
                "Everything the feed does starts from that runtime, and \
its log stops at the hooks it installed. Open the \
ReShade overlay in the game and check that 'DLSS 5 Feed' \
is ticked in the effect list - and if it is, send \
dlss5-feed.log and ReShade.log whole: this pair of logs \
cannot say which side stopped.",
            );
            rep.verdict = "The add-on loaded but ReShade never gave it an \
effect runtime - check 'DLSS 5 Feed' is ticked in \
the overlay."
                .into();
        } else if ev::reshade_died_early(rtext) {
            rep.verdict = "It started and closed during start-up - ReShade attached and nothing else got to run.".into();
        } else {
            rep.verdict = "Inconclusive - the feed did not get far enough to tell.".into();
        }
    }
    // Frames the bridge delivered say the game drew with the device this
    // install set up, so the D3D9 answers do not replace what it said.
    if !rs_verdict.is_empty() && !rep.verdict.starts_with("Working") && !(bridged && brun.is_some_and(|b| b.frames != 0)) {
        rep.verdict = rs_verdict;
    }
    Ok(())
}
