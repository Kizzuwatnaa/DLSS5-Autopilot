//! core/diagnose/routes.py: one reader per route - OptiScaler, Remix,
//! upstream, standalone, GITC-Uplift. Each takes a half-filled Report and
//! finishes it, because the evidence that matters is different on every
//! route.

use std::path::Path;
use std::sync::LazyLock;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{Dict, J};
use dlss5_core::py::path as pp;
use dlss5_core::py::re::{ci, Pat, Tail};
use serde_json::Value;

use crate::evidence::{self as ev, pat, TAIL_OPTI, TAIL_REMIX, TAIL_STANDALONE};
use crate::model::{self, Report, STANDALONE_PANEL, UPSTREAM_PANEL};
use crate::{
    cut, dec, dec_big, g, is_file, items_or_empty, join, s_or, tail_chars, when, Machine, BAD, INFO, OK, WARN,
};

pat!(OPTI_CLOCK, r"^\[(\d{2}):(\d{2}):(\d{2})", r"(?m)^\[(\d{2}):(\d{2}):(\d{2})");

/// The last run in a log whose lines are stamped with a clock time: a
/// clock that jumps a LONG way backwards can only mean a new run (several
/// threads write the file, so a small step back is ordinary).
pub fn last_run(text: &str) -> &str {
    let mut cutp = 0usize;
    let mut prev: Option<i64> = None;
    for m in OPTI_CLOCK.finditer(text) {
        let now = dec(m.group(text, 1).unwrap_or("")) * 3600
            + dec(m.group(text, 2).unwrap_or("")) * 60
            + dec(m.group(text, 3).unwrap_or(""));
        // A clock that goes back over midnight is one run crossing a day.
        let wrapped = prev.is_some_and(|p| p > 86_100) && now < 300;
        if prev.is_some_and(|p| now < p - 60) && !wrapped {
            cutp = m.start;
        }
        prev = Some(now);
    }
    &text[cutp..]
}

/// Did the game's FSR/XeSS calls ever reach OptiScaler?
pub fn check_inputs(text: &str, upscaler: &str, rep: &mut Report) {
    if upscaler.is_empty() {
        return;
    }
    let name = if upscaler == "fsr" { "FSR" } else { "XeSS" };
    let dead: Vec<&str> = model::INPUT_NEVER.iter().copied().filter(|k| text.contains(k)).collect();
    if let Some(d) = dead.first() {
        rep.add(
            BAD,
            &format!("OptiScaler never saw the game's {name} calls."),
            &format!(
                "The log says '{d}' - the game loads no \
{name} runtime OptiScaler can hook, so it may link its own \
statically. Try the feeder route."
            ),
        );
    } else if !model::INPUT_SEEN.iter().any(|k| text.contains(k)) {
        rep.add(
            WARN,
            &format!("OptiScaler never saw the game's {name} calls."),
            &format!(
                "No {name} context was created through OptiScaler. Make \
sure {name} is selected in the game's own menu; if it is, \
the game may load its own {name} statically and there is \
nothing to hook - try the feeder route."
            ),
        );
    }
}

/// A DLSS-NR line with a failure word in it that reports no failure
/// (wilsjo2 0.8.4's own format strings, #311).
pub fn is_note(line: &str) -> bool {
    line.contains("NR diagnostic") || line.contains("falling back")
}

/// "did not run ... this frame": one skipped frame, not a failure (#311).
pub fn one_frame(line: &str) -> bool {
    line.contains("did not run") && line.contains("this frame")
}

// When wilsjo2's page had display-filter as its newest release (#364): from
// its publication to 2.0.4, which refuses a package with no OptiScaler.dll.
// datetime(2026, 9, 20, 13, 25, tzinfo=timezone.utc).timestamp()
const DISPLAY_FILTER_FROM: f64 = 1789910700.0;

/// Could this install have taken the release that was not OptiScaler?
pub fn display_filter_window(man: &Dict, install_dir: &str) -> bool {
    let build = s_or(g(man, "opti_build"));
    if build.is_empty() || (build != dlss5_optiscaler::PRESR && build != dlss5_optiscaler::PRESR_MFG) {
        return false;
    }
    ev::installed_at(install_dir) >= DISPLAY_FILTER_FROM
}

static LOG_TO_FILE: LazyLock<Pat> = LazyLock::new(|| {
    Pat::new(
        r"^\s*LogToFile\s*=\s*true\b",
        &format!(r"(?m)^\s*{}\s*=\s*{}\b", ci("logtofile"), ci("true")),
        Tail::None,
    )
});
pat!(SETTING, r"DlssNr\.\w+:");
pat!(FINISHED, r"finished picture:\s*[1-9]\d* frames");
pat!(PRESENT_RESULT, r"Original present result:\s*([0-9A-Fa-f]{8})");
pat!(DUMP_AT, r"\]\[(\d+)s:");

fn dict_get<'a>(v: &'a J, k: &str) -> PyResult<&'a J> {
    crate::jg(v, k)
}

/// The OptiScaler route has no ReShade: its own log says everything.
pub fn analyse_optiscaler(m: &dyn Machine, install_dir: &str, rep: &mut Report, since: f64, man: Option<&Dict>) -> PyResult<()> {
    let empty = Dict::new();
    let man_in = man;
    let man = man.unwrap_or(&empty);
    let p = ev::opti_log(install_dir);
    let full;
    let text: &str = match &p {
        Some(p) => {
            full = ev::tail(p, TAIL_OPTI);
            last_run(&full)
        }
        None => "",
    };
    if text.is_empty() {
        // An absent log is not proof of an absent OptiScaler (#110).
        let proxy = s_or(g(man, "proxy"));
        let proxy_there = !proxy.is_empty() && is_file(&join(install_dir, &proxy));
        let ini = join(install_dir, "OptiScaler.ini");
        let ini_there = is_file(&ini);
        let logging_on = dlss5_core::py::os::read_text_replace(Path::new(&ini))
            .map(|t| LOG_TO_FILE.search(&t).is_some())
            .unwrap_or(false);
        // What the game had loaded answers what the absent log only guesses
        // at (#577).
        if proxy_there && ev::opti_sighting(m, install_dir, man, rep, logging_on)? {
            return Ok(());
        }
        if proxy_there && !ini_there {
            rep.add(
                BAD,
                "OptiScaler.ini is missing.",
                &format!(
                    "The proxy this install wrote ({proxy}) is in the folder \
but OptiScaler's own settings file is not: the install \
writes it, so something has removed it since. Without \
it OptiScaler runs on its own defaults, and the \
neural-rendering and log settings this install wrote \
are gone. Install again."
                ),
            );
            rep.verdict = "OptiScaler.ini is missing - install again.".into();
        } else if proxy_there && !logging_on {
            rep.add(
                WARN,
                "OptiScaler's log is switched off.",
                &format!(
                    "The proxy this install wrote ({proxy}) is in the folder, \
and OptiScaler.ini does not ask for a log file - one of \
the builds this tool installs ships that way. So a \
missing log says nothing about whether it loaded. \
Install again - the install sets [Log] LogToFile=true - \
play once, and press 'did it work?' again. If the game is running well, nothing is wrong: \
the log is how this tool checks, not how the feature \
works."
                ),
            );
            rep.verdict = "OptiScaler's log is off - install again to switch it on, then play once.".into();
            // Also read off an absent log (#171).
            rep.never_ran = true;
        } else if proxy_there {
            rep.add(
                WARN,
                "No OptiScaler log from this install yet.",
                &format!(
                    "The proxy this install wrote ({proxy}) is in the folder \
and logging is on, so either the game has not been run \
since installing, or OptiScaler did not load - check \
that {proxy} sits next to the executable the game \
actually launches."
                ),
            );
            rep.verdict = "Not run yet, or OptiScaler did not load.".into();
            // Rests on the absent log: Windows' own fault record outranks it (#171).
            rep.never_ran = true;
        } else {
            // What the manifest says was installed decides the answer before
            // antivirus does (#364).
            let comp = g(man, "components");
            let otag_v = if let J::Dict(c) = comp { g(c, "optiscaler").clone() } else { J::s("") };
            let otag = if otag_v.truthy() { crate::s(&otag_v) } else { String::new() };
            if !dlss5_optiscaler::is_package_tag(&Value::String(otag.clone())) {
                rep.add(
                    BAD,
                    &format!(
                        "No proxy in the folder, and the release this install took ({otag}) is not an OptiScaler version."
                    ),
                    "A release page can carry a different program of its \
author's, and one did: it holds no OptiScaler.dll, \
so no proxy was written here. Install again - a \
package with no OptiScaler.dll in it is refused \
now, and the newest real OptiScaler release is \
taken instead.",
                );
                rep.verdict = "The release installed here was not an OptiScaler build - install again.".into();
            } else if otag.is_empty() && display_filter_window(man, install_dir) {
                // The same shape with the release unrecorded (#385).
                rep.add(
                    BAD,
                    "No OptiScaler log, and no proxy in the folder.",
                    "This install took wilsjo2's build after 20 September \
13:25 UTC, when the newest release on that page was \
display-filter - a different program with no \
OptiScaler.dll in it - and tool versions before 2.0.4 \
installed it without a proxy. Install again: this \
version refuses a package with no OptiScaler.dll and \
takes the newest real OptiScaler release.",
                );
                rep.verdict = "OptiScaler is not in the game folder - install again.".into();
            } else {
                rep.add(
                    BAD,
                    "No OptiScaler log, and no proxy in the folder.",
                    &format!(
                        "{}the executable - check that it is next to the .exe the \
game actually launches, and that antivirus did not \
quarantine it.",
                        if proxy.is_empty() {
                            "The proxy this install wrote is not beside ".to_string()
                        } else {
                            format!("The proxy this install wrote ({proxy}) is not beside ")
                        }
                    ),
                );
                rep.verdict = "OptiScaler is not in the game folder - install again.".into();
            }
        }
        return Ok(());
    }
    let p = p.unwrap();
    rep.ran = true;
    if let Some(t) = crate::mtime(&p) {
        rep.log_time = when(t)?;
    }
    if since != 0.0 && !ev::fresh(&p, since) {
        rep.add(WARN, "The log predates the current install.", "Play once and check again.");
    }
    check_inputs(text, &s_or(g(man, "upscaler")), rep);
    let lines: Vec<&str> = dlss5_core::py::splitlines(text);
    let nr: Vec<(usize, &str)> =
        lines.iter().enumerate().filter(|(_, ln)| ln.contains("DLSS-NR") || ln.to_lowercase().contains("dlssnr")).map(|(i, l)| (i, *l)).collect();
    // A timing is the strongest proof there is: the model cannot report a
    // time for work it did not do (#81). The word in front of the number is
    // the fork author's and it changes (#168, #311).
    let fail_words = [
        "create failed",
        "unavailable",
        "did not run",
        "not found beside",
        "would not load",
        "disabling for this session",
        "refused",
    ];
    let mut failed: Vec<(usize, &str)> =
        nr.iter().copied().filter(|(_, l)| fail_words.iter().any(|k| l.contains(k)) && !is_note(l)).collect();
    // Settings echoed at startup say what was asked for, not what happened.
    let settings_only: Vec<(usize, &str)> = nr.iter().copied().filter(|(_, l)| SETTING.search(l).is_some()).collect();
    let not_work = ["skip", "fail", "refus", "abort", "cancel", "no motion"];
    let running: Vec<(usize, &str)> = nr
        .iter()
        .copied()
        .filter(|x| {
            !failed.contains(x)
                && !settings_only.contains(x)
                && !not_work.iter().any(|k| x.1.to_lowercase().contains(k))
                && (x.1.contains("running at")
                    || (x.1.contains("DLSS-NR") && model::DISPATCH_MS.search(x.1).is_some())
                    || FINISHED.search(x.1).is_some())
        })
        .collect();
    if !running.is_empty() {
        // A skipped frame in a session that drew is a skipped frame.
        failed.retain(|x| !one_frame(x.1));
    }
    if text.contains("forwarder loaded") {
        rep.add(OK, "OptiScaler loaded and found the neural-rendering forwarder.", "");
    }
    // The game is running on Vulkan while this route was installed for D3D12
    // (#66 and #70).
    let api = s_or(g(man, "api")).to_uppercase();
    if text.contains("Vulkan is creating swapchain") && (api == "DX11" || api == "DX12") {
        rep.add(
            BAD,
            "The game is drawing with Vulkan, and this route was installed for a Direct3D game.",
            "OptiScaler replaces the game's own upscaler through NGX, \
which is a Direct3D path: on Vulkan it never finds one, \
which is what its overlay means by 'select FSR or DLSS or \
XeSS as upscaler' even with DLSS already on in the game. \
Set the game's graphics settings to DirectX 12 and start it \
again. If it has to stay on Vulkan, switch the route to \
feeder - that goes through ReShade's Vulkan layer and does \
not touch the game's upscaler.",
        );
        rep.verdict = "The game is on Vulkan; the optiscaler route needs a Direct3D renderer - or use the feeder route.".into();
        return Ok(());
    }
    // The game's own Present refusing the swapchain OptiScaler wrapped (#58).
    let pres = PRESENT_RESULT.finditer(text).into_iter().last();
    // The same failed result AFTER the model drew is not a refusal (#768);
    // only when nothing drew after it (gate 2.0.9).
    let pres_line: i64 = pres.as_ref().map_or(-1, |p| text[..p.start].matches('\n').count() as i64);
    let pres_code = pres.as_ref().map(|p| p.group(text, 1).unwrap_or("").to_string());
    if let Some(code0) = &pres_code {
        if !code0.starts_with('0') && !running.is_empty() && (running.last().unwrap().0 as i64) < pres_line {
            let code = code0.to_uppercase();
            let fg_present = lines.iter().any(|ln| ln.contains("dlfgPresent") && ln.to_lowercase().contains("present failed"));
            rep.add(OK, "Neural rendering ran.", tail_chars(dlss5_core::py::strip(running.last().unwrap().1), 160));
            rep.add(
                BAD,
                &format!("Later a Present failed (0x{code}){}", if fg_present { " in the game's frame generation." } else { "." }),
                // 887A0005/6/7: the device was removed, hung or reset (#89's shape)
                if ["887A0005", "887A0006", "887A0007"].contains(&code.as_str()) {
                    "The model had been drawing, and then the graphics device was \
lost (removed, hung or reset). That is the driver or the card \
giving up - a driver update or a lower load (a lower model \
resolution, frame generation off) is where to start."
                } else {
                    "The model had been drawing, so the swapchain was accepted; the \
failure came later. A window or mode change (alt-tab, \
fullscreen to windowed, a resolution change) is the usual \
moment. One at a time: turn the game's DLSS Frame Generation \
off, put back the game's own nvngx_dlssg.dll with 'restore \
original' on the dlss page if it was swapped, and play in \
borderless."
                },
            );
            rep.verdict = format!(
                "Neural rendering ran; a Present failed later{} - see below.",
                if fg_present { " in the game's frame generation" } else { "" }
            );
            return Ok(());
        }
        if !code0.starts_with('0') {
            rep.add(
                BAD,
                &format!("The game refused the swapchain OptiScaler wrapped (0x{}).", code0.to_uppercase()),
                "OptiScaler replaces the swapchain to put its upscaler in the \
frame, and this game's own Present call would not accept it, \
so the engine stops. Two things in the game's settings, one at \
a time: the 'loads as' dropdown (winmm.dll instead of \
dxgi.dll, so OptiScaler enters later), then another entry in \
'optiscaler build'. If both close the same way, the feeder \
route goes through ReShade and does not replace the game's \
upscaler at all.",
            );
            rep.verdict = "The game refused OptiScaler's swapchain - try another name in 'loads as', or the feeder route.".into();
            return Ok(());
        }
    }
    // Streamline's crash handler writing a dump (#20, #420). After a dispatch
    // that kept going it is only a warning (gate 2.0.5).
    let dump: Vec<(usize, &str)> =
        lines.iter().enumerate().filter(|(_, l)| l.contains("[writeMiniDump] Exception detected")).map(|(i, l)| (i, *l)).collect();
    if let Some(&(di, dl)) = dump.last() {
        let after = match DUMP_AT.search(dl) {
            Some(w) => format!(" {} s into the session", w.group(dl, 1).unwrap_or("")),
            None => String::new(),
        };
        let crash_detail = format!(
            "Streamline - NVIDIA's DLSS, Reflex and frame-generation \
framework, which this game ships - writes this from its crash \
handler: the game hit an exception it could not recover from\
{after}, and Streamline caught it. The line does not name the \
module; Windows' own record does, if it wrote one. One at a \
time: take out any other DLSS tool named below, turn frame \
generation and Reflex off in the game, try the next name in \
'loads as', then another entry in 'optiscaler build'. If it \
closes the same way every time, the feeder route leaves the \
game's upscaler alone."
        );
        let tail_after = lines[di + 1..].iter().filter(|l| !dlss5_core::py::strip(l).is_empty()).count();
        if running.last().is_some_and(|r| r.0 > di) || tail_after > 40 {
            rep.add(WARN, "Streamline recorded an exception earlier in the session.", tail_chars(dlss5_core::py::strip(dl), 160));
        } else {
            if let Some(r) = running.last() {
                rep.add(OK, "Neural rendering started.", tail_chars(dlss5_core::py::strip(r.1), 160));
            }
            rep.add(BAD, "The game crashed - Streamline wrote a crash dump.", &crash_detail);
            rep.verdict = "The game crashed with OptiScaler loaded - Streamline caught the exception.".into();
            return Ok(());
        }
    }
    // A failure logged AFTER the last "running at" is what the person saw
    // last: the model started and then stopped.
    if !running.is_empty() && (failed.is_empty() || failed.last().unwrap().0 < running.last().unwrap().0) {
        rep.add(OK, "Neural rendering is running.", tail_chars(dlss5_core::py::strip(running.last().unwrap().1), 160));
        rep.verdict = "Working.".into();
    } else if let Some(f) = failed.last() {
        if let Some(r) = running.last() {
            rep.add(OK, "Neural rendering started.", tail_chars(dlss5_core::py::strip(r.1), 160));
        }
        rep.add(BAD, "Neural rendering did not start.", tail_chars(dlss5_core::py::strip(f.1), 220));
        if f.1.contains("refuse") || f.1.contains("unavailable") {
            rep.add(
                INFO,
                "OptiScaler needs driver 616.56 or newer, and a \
nvngx_dlssnr build for your card (the tool picks \
one). If it keeps refusing, the native or \
renodx-dlss route is one click away.",
                "",
            );
        }
        rep.verdict = if running.is_empty() {
            "OptiScaler loaded, but the model refused or failed."
        } else {
            "Neural rendering stopped after it started."
        }
        .into();
    } else if !nr.is_empty() && settings_only.len() == nr.len() {
        // Every neural-rendering line is a setting being read back: the model
        // was switched on and then never asked to draw a frame (#85, #70).
        rep.add(
            BAD,
            "Neural rendering was switched on, but the model never drew a frame.",
            tail_chars(dlss5_core::py::strip(settings_only.last().unwrap().1), 160),
        );
        rep.add(
            INFO,
            "OptiScaler runs the model around the game's own \
upscaler. Turn DLSS (or FSR 2 or later, or XeSS) on in \
the game's graphics menu - FSR 1.0 does not count, it \
makes no call OptiScaler can take over. With \
no upscaler running there is nothing for neural \
rendering to attach to, which is what the overlay \
means by 'waiting for the upscaler to run'. If the \
game has no upscaler at all, use the feeder route.",
            "",
        );
        rep.verdict = "Neural rendering never ran - the game's own upscaler has to be on for this route.".into();
    } else if let Some(last) = nr.last() {
        rep.add(
            WARN,
            "OptiScaler mentions neural rendering but never reports it running.",
            tail_chars(dlss5_core::py::strip(last.1), 160),
        );
        rep.verdict = format!(
            "Inconclusive - open the overlay ({}) and read the status under the Neural Rendering checkbox.",
            overlay_key("Insert")
        );
        // _loaded_note(install_dir, None, rep) stops at man.get inside its try
        if let Some(mi) = man_in {
            crate::process::loaded_note(m, install_dir, mi, rep)?;
        }
    } else {
        rep.add(
            WARN,
            "OptiScaler ran, but neural rendering was never asked for.",
            &format!(
                "Press {} in game and tick Neural Rendering; \
the tool writes Enabled=true, but a hand-edited \
OptiScaler.ini can override it.",
                overlay_key("Insert")
            ),
        );
        rep.verdict = "OptiScaler loaded; neural rendering not switched on.".into();
        // ...and then say which of its four requirements are actually met.
        for line in opti_checklist(m, install_dir, man)? {
            rep.add(INFO, &line, "");
        }
    }
    Ok(())
}

/// What this person actually has to press (#88 made it configurable).
pub fn overlay_key(default: &str) -> String {
    dlss5_reshade_ini::overlay_key_name_py(default).unwrap_or_else(|_| default.to_string())
}

static ENABLED: LazyLock<Pat> = LazyLock::new(|| {
    Pat::new(r"^\s*Enabled\s*=\s*(\S+)", &format!(r"(?m)^\s*{}\s*=\s*(\S+)", ci("enabled")), Tail::None)
});

/// The four things the OptiScaler route needs, each answered from disk.
pub fn opti_checklist(m: &dyn Machine, install_dir: &str, man: &Dict) -> PyResult<Vec<String>> {
    use dlss5_optiscaler as o;
    let mut out = Vec::new();
    // 1. Neural rendering switched on in the file OptiScaler actually reads.
    let ini = join(install_dir, o::INI);
    let enabled: Option<String> = match dlss5_core::py::os::read_text_replace(Path::new(&ini)) {
        Ok(text) => {
            let sec = section(&text, o::NR_SECTION);
            ENABLED.search(&sec).map(|mm| dlss5_core::py::strip(mm.group(&sec, 1).unwrap_or("")).to_lowercase())
        }
        Err(_) => None,
    };
    match &enabled {
        None => out.push(format!(
            "{}: no [{}] Enabled line ({}).",
            o::INI,
            o::NR_SECTION,
            if !is_file(&ini) {
                "the file is not there"
            } else {
                "the install writes one, so it has been changed since"
            }
        )),
        Some(e) => out.push(format!("{}: [{}] Enabled={e}.", o::INI, o::NR_SECTION)),
    }
    // 2. The runtime, and the forwarder the model insists on being called
    //    through. The forwarder is only "missing" if this install recorded
    //    writing it.
    let recorded: Vec<String> = items_or_empty(g(man, "files"))?
        .iter()
        .filter_map(|f| f.as_str())
        .map(|f| f.replace('\\', "/").rsplit('/').next().unwrap_or("").to_lowercase())
        .collect();
    for name in ["nvngx_dlssnr.dll", o::FORWARDER] {
        if is_file(&join(install_dir, name)) {
            out.push(format!("{name}: present."));
        } else if recorded.contains(&name.to_lowercase()) || name == "nvngx_dlssnr.dll" {
            out.push(format!("{name}: MISSING - the install wrote it."));
        } else {
            out.push(format!("{name}: not in this folder (this build may not use one)."));
        }
    }
    // 3. The game's own upscaler - the thing the model attaches to.
    let up = s_or(g(man, "upscaler"));
    out.push(format!(
        "the game's own upscaler, recorded at install: {}. It has to be running for the model to have anything to attach to.",
        if up.is_empty() { "none recorded - the game was expected to use DLSS" } else { &up }
    ));
    // 4. The driver, which is where the model itself lives.
    let drv = m.driver_version().unwrap_or_default();
    let okd = if drv.is_empty() { None } else { dlss5_gpu::driver_at_least(o::DRIVER_MIN, Some(&drv)) };
    out.push(format!(
        "driver {}: {}",
        if drv.is_empty() { "unknown" } else { &drv },
        match okd {
            Some(true) => "new enough".to_string(),
            Some(false) => format!(
                "older than {}, the first driver documented to carry the neural-rendering runtime",
                o::DRIVER_MIN
            ),
            None => "could not be read".to_string(),
        }
    ));
    Ok(out)
}

/// One [section] out of an ini, without the ones after it:
/// re.search(rf"^\[{name}\]\s*$(.*?)(?=^\[|\Z)", text, M|S|I), walked by
/// hand past the header.
pub fn section(text: &str, name: &str) -> String {
    let head = Pat::new(
        "section header",
        &format!(r"(?m)^\[{}\][{}]*$", ci(&name.to_lowercase()), dlss5_core::py::chars::SPACE_CLASS),
        Tail::None,
    );
    let Some(h) = head.search(text) else { return String::new() };
    let start = h.end;
    let mut p = start;
    let b = text.as_bytes();
    while p < text.len() {
        if b[p] == b'[' && (p == 0 || b[p - 1] == b'\n') {
            break;
        }
        p += 1;
    }
    text[start..p].to_string()
}

/// Read the Remix runtime's own log, which is the only one that applies.
pub fn analyse_remix(install_dir: &str, rep: &mut Report, since: f64, man: &Dict) -> PyResult<()> {
    use dlss5_remix as rx;
    let remix = g(man, "remix");
    let empty = J::Dict(Dict::new());
    let remix = if remix.truthy() { remix } else { &empty };
    let key = s_or(dict_get(remix, "key")?);
    let conf_v = dict_get(remix, "conf")?;
    let conf_s = match conf_v {
        J::Str(s) if !s.is_empty() => s.clone(),
        v if !v.truthy() => String::new(),
        v => {
            return Err(PyErr::new(
                "TypeError",
                format!("argument should be a str or an os.PathLike object, not '{}'", v.type_name()),
            ))
        }
    };
    let mut conf = pp::pathlib_str(&conf_s);
    if !pp::is_absolute(&conf) {
        conf = join(install_dir, &conf);
    }
    // The two things that are true whether or not the game has been run.
    let Some(trex) = rx::find_runtime(Path::new(install_dir)) else {
        rep.add(
            BAD,
            "The RTX Remix runtime is gone from this game.",
            "There is no '.trex' folder any more. The mod was removed or \
the game verified its files; nothing on this route can work \
without it.",
        );
        rep.verdict = "No Remix runtime in the folder any more.".into();
        return Ok(());
    };
    let tname = dlss5_core::py::name(&trex);
    if !dlss5_core::py::os::is_file(&trex.join(rx::DLSSNR)) {
        rep.add(
            BAD,
            &format!("nvngx_dlssnr.dll is missing from {tname}."),
            "It was installed into the Remix runtime folder and is no \
longer there - almost always antivirus quarantine. Restore \
it, exclude the folder, and install again.",
        );
    }
    let flavour = rx::runtime_flavour(&trex);
    if flavour.is_empty() {
        rep.add(
            BAD,
            "This Remix runtime has no DLSS 5 neural pass.",
            "NVIDIA's own runtime has none, and neither does this one, so \
there is nothing to switch on. Turn on 'swap the Remix \
runtime' and install again to replace it with a community \
build that has the pass.",
        );
        rep.verdict = "The Remix runtime here has no neural pass - use the swap option.".into();
        return Ok(());
    }
    if !key.is_empty() && is_file(&conf) && !rx::option_set(Path::new(&conf), &key).map_err(|e| PyErr::new(e.0, ""))? {
        rep.add(
            BAD,
            "Neural rendering is switched off in rtx.conf.",
            &format!(
                "'{key}' is not in {} any more. The Remix menu \
writes that file back when you save settings, so turning \
the pass off in game (Alt+X -> Developer Settings Menu -> \
Post-Processing) removes it. Turn it back on there, or \
install again.",
                pp::name(&conf)
            ),
        );
    }
    let p = rx::log_path(Path::new(install_dir)).to_string_lossy().into_owned();
    let text = ev::tail(&p, TAIL_REMIX);
    // A log from before the install is the runtime that was here THEN (#211).
    let stale = !text.is_empty() && since != 0.0 && !ev::fresh(&p, since);
    if text.is_empty() || stale {
        // A runtime we swapped in is the first thing to suspect when the
        // game stopped starting (#218, Max Payne).
        let comps = g(man, "components");
        let swapped = if comps.truthy() { dict_get(comps, "remix_runtime")?.truthy() } else { false };
        let logname = pp::name(rx::LOG);
        if stale {
            rep.add(
                WARN,
                "The Remix log predates the current install.",
                &format!(
                    "{logname} is older than this install, so nothing in it is about this install.{}",
                    if swapped { "" } else { " Play once and check again." }
                ),
            );
        } else {
            rep.add(
                WARN,
                "The Remix runtime has not written a log yet.",
                &format!(
                    "It writes {} the moment it starts, and there is none.{}",
                    pp::pathlib_str(rx::LOG),
                    if swapped {
                        ""
                    } else {
                        " Either the game has not been run since installing, or \
Remix is not loading at all - check the game's own \
d3d9.dll (the Remix bridge) is still beside the \
executable."
                    }
                ),
            );
        }
        if swapped {
            rep.add(
                BAD,
                "This install swapped the mod's own Remix runtime.",
                "If the game stopped starting after the install, that is \
the first thing to undo: the community runtime is a \
different d3d9.dll from the one the mod ships, and a \
game that reaches Remix through a translator of its own \
(d3d8to9, dgVoodoo) is not a case it is tested on. \
Press uninstall - the mod's runtime comes back - and \
install again with 'swap the Remix runtime' off.",
            );
            rep.verdict = "The swapped Remix runtime is the first suspect - uninstall puts the mod's own back.".into();
            // The Windows fault record may still rewrite this.
            rep.never_ran = true;
            return Ok(());
        }
        rep.verdict = "Not run yet, or the Remix runtime never loaded.".into();
        rep.never_ran = true;
        return Ok(());
    }
    rep.ran = true;
    if let Some(t) = crate::mtime(&p) {
        rep.log_time = when(t)?;
    }
    if text.contains(rx::LOADED) && text.contains("nvngx_dlssnr.dll") {
        rep.add(OK, "The runtime loaded nvngx_dlssnr.dll from the .trex folder.", "");
    }
    if text.contains(rx::NR_LOADED) {
        rep.add(OK, "The runtime loaded the DLSS-NR snippet.", "");
    }
    if text.contains(rx::INITIALISED) {
        rep.add(OK, "The DLSS-NR snippet initialised.", "");
    }
    let bad: Vec<(&str, &str)> = rx::FAILURES.iter().copied().filter(|(k, _)| text.contains(k)).collect();
    let created: Vec<[String; 4]> = rx::created_re()
        .captures_iter(&text)
        .map(|c| {
            let f = |i: usize| c.get(i).map_or(String::new(), |x| x.as_str().to_string());
            [f(1), f(2), f(3), f(4)]
        })
        .collect();
    let mut evaluated = PyInt::zero();
    for c in rx::nr_evaluated_re().captures_iter(&text) {
        let n = dec_big(c.get(1).map_or("", |x| x.as_str()));
        if n > evaluated {
            evaluated = n;
        }
    }
    if let Some([name, fid, preset, extent]) = created.last() {
        rep.add(
            OK,
            &format!("DLSS 5 is running inside Remix (feature {fid})."),
            &format!(
                "{} feature, preset {preset}{}.",
                dlss5_core::py::strip(name),
                if extent.is_empty() { String::new() } else { format!(", at {extent}") }
            ),
        );
        rep.verdict = "Working.".into();
        return Ok(());
    }
    if !evaluated.is_zero() {
        rep.add(OK, "DLSS 5 is running inside Remix.", &format!("The runtime logged {evaluated} evaluated frame(s)."));
        rep.verdict = "Working.".into();
        return Ok(());
    }
    if !bad.is_empty() {
        // The last failure, with the rest of its line (max keeps the first
        // of equal ones).
        let mut best = bad[0];
        let mut best_at = text.rfind(best.0);
        for b in &bad[1..] {
            let at = text.rfind(b.0);
            if at > best_at {
                best = *b;
                best_at = at;
            }
        }
        let (k, fix) = best;
        let line = match text.rfind(k) {
            Some(at) => dlss5_core::py::splitlines(&text[at..]).first().map(|l| dlss5_core::py::strip(l).to_string()).unwrap_or_default(),
            None => k.to_string(),
        };
        rep.add(BAD, &format!("The neural pass did not start: {}", cut(&line, 200)), fix);
        rep.verdict = "Remix ran, but the DLSS 5 snippet never started.".into();
        return Ok(());
    }
    let skipped: Vec<String> =
        rx::nr_skipped_re().captures_iter(&text).map(|c| c.get(1).map_or(String::new(), |x| x.as_str().to_string())).collect();
    if let Some(sk) = skipped.last() {
        rep.add(BAD, "The neural pass skipped its frames.", &format!("The runtime said: {}", cut(dlss5_core::py::strip(sk), 200)));
        rep.verdict = "Remix ran; the neural pass skipped its frames - see why below.".into();
        return Ok(());
    }
    if text.contains(rx::NR_INACTIVE) {
        rep.add(
            WARN,
            "The neural pass is switched off.",
            "The runtime logged that the pass is not enabled. Turn it on \
in the Remix menu: Alt+X -> Neural Rendering (beside Bloom).",
        );
        rep.verdict = "Remix ran with the neural pass switched off - turn it on in Alt+X -> Neural Rendering.".into();
        return Ok(());
    }
    if flavour == rx::NEURAL {
        // A log level set above info keeps every line out: silence is not a
        // failure here.
        rep.add(
            INFO,
            "The Remix log has no evaluated frame.",
            &format!(
                "{}this runtime logs every evaluated frame at info level, and \
the picture can look right while the pass does nothing, so \
the log is the check. If rtx.conf sets the log level above \
info, set it back to info, play once and press 'did it \
work?' again.",
                if text.contains(rx::NR_LOADED) { "The DLSS-NR snippet loaded; " } else { "" }
            ),
        );
        rep.verdict = "Inconclusive - the Remix log shows no neural frame; set the log level in rtx.conf to info and check again.".into();
        return Ok(());
    }
    if let Some(at) = text.rfind("[DLSS-NR]") {
        let piece = cut(&text[at..], 200);
        let first = dlss5_core::py::splitlines(piece).first().map(|s| s.to_string()).unwrap_or_default();
        rep.add(WARN, "Remix mentions DLSS-NR but never created the feature.", &first);
        rep.verdict = "Inconclusive - open Alt+X -> Developer Settings Menu -> Post-Processing and read the Neural Uplift line.".into();
        return Ok(());
    }
    rep.add(
        WARN,
        "The Remix runtime ran but says nothing about DLSS-NR.",
        &format!(
            "With '{}' set in rtx.conf the runtime \
logs a [DLSS-NR] line on every start. Nothing here means this \
runtime does not know the option - install again, or use the \
'swap the Remix runtime' option.",
            if key.is_empty() { "the enable key" } else { &key }
        ),
    );
    rep.verdict = "Remix ran; the neural pass was never even attempted.".into();
    Ok(())
}

pat!(UP_REG, r"Uplift (\S+)( \(32-bit\))? registered");
pat!(UP_OTHER, r"\[Uplift\] (?:warning: |error: |trace: )?([^\n]+?) is loaded and runs NR too");
pat!(UP_GAMES_COPY, r"NVIDIA's DLSS loaded nvngx_dlssnr\.dll from the game's folder");
pat!(UP_NOT_FOUND, r"nvngx_dlssnr\.dll not found next to");
pat!(UP_HELPER, r"Uplift's 64-bit helper (?:could not start|stopped|did not answer)[^\n]*");
pat!(UP_START, r"Uplift could not start on this [^\n]*");
pat!(
    UP_LOST,
    r"\[Uplift\] (?:warning: |error: )?((?:The game's device was removed|Device removed|The device was removed|Vulkan device lost|The game shut NVIDIA's NGX down)[^\n]*?(?:soon after|while) NR ran[^\n]*)"
);
pat!(UP_RAN, r"NR ran on the game's frame \(([^)\n]*)\)");
pat!(UP_RUNNING, r"NR running: (\d+) frames with ([^\n]+?) in (\d+) s\b", r"NR running: (\d+) frames with ([^\n]+?) in (\d+) s\b");
pat!(UP_DIAG, r"NR diagnostic: enabled (D3D12|Vulkan) evaluation recorded");
pat!(UP_ENABLED, r"Enabled set to (\w+) in ReShade\.ini|Hotkey: NR (enabled|disabled)");
pat!(UP_HELD, r"NR starts disabled: Enabled was 1 in ReShade\.ini and StartEnabled is off");

/// GITC-Uplift's own lines in ReShade.log ([Uplift] ...), worst first.
/// The amd route: DLSSNR-AMD writes dlssnr-amd.log beside the game.
pub fn analyse_amd(install_dir: &str, rep: &mut Report, since: f64) {
    use dlss5_amdnr as amd;
    rep.ran = false;
    let log = join(install_dir, amd::LOG);
    let crash = join(install_dir, amd::CRASH);
    let text = if ev::fresh(&log, since) { ev::tail(&log, crate::evidence::TAIL_FEED) } else { String::new() };
    let opti = is_file(&join(install_dir, "OptiScaler.ini"))
        && !is_file(&join(install_dir, amd::ADDON64))
        && !is_file(&join(install_dir, amd::ADDON32));
    let sub = if opti { "OptiScaler plugin" } else { "ReShade add-on" };
    if ev::fresh(&crash, since) {
        rep.ran = true;
        rep.add(
            BAD,
            &format!("DLSSNR-AMD wrote a crash dump since the install ({}).", amd::CRASH),
            "The game closed while DLSSNR-AMD was running. Its log, the dump and the game's name belong in a report \
on TheAutomatic/DLSSNR-AMD. To play meanwhile, uninstall from here.",
        );
        rep.verdict = "DLSSNR-AMD crashed the game - see below.".into();
        return;
    }
    if text.is_empty() {
        let other_name = if opti { "OptiScaler.log" } else { "ReShade.log" };
        let other = join(install_dir, other_name);
        if ev::fresh(&other, since) {
            rep.ran = true;
            let detail = format!(
                "{other_name} is new since the install, so the {} it came with loaded; its {sub} did not. {}",
                if opti { "OptiScaler" } else { "ReShade" },
                if opti {
                    "OptiScaler loads plugins only with LoadAsiPlugins=true in OptiScaler.ini and only once the game \
turns DLSS, FSR or XeSS on - turn it on in the game's settings."
                } else {
                    "ReShade lists the add-on on its Add-ons page; if it is missing there, install again."
                }
            );
            rep.add(BAD, &format!("The game ran, but DLSSNR-AMD wrote no {}.", amd::LOG), &detail);
            rep.verdict = format!("DLSSNR-AMD's {sub} never loaded - see below.");
            return;
        }
        rep.never_ran = true;
        rep.add(
            INFO,
            "The game has not been started since the install.",
            &format!(
                "DLSSNR-AMD writes {} in the game folder on every start; there is none yet. Start the game once, then \
press 'did it work?' again.",
                amd::LOG
            ),
        );
        rep.verdict = "Nothing to read yet - start the game once, then ask again.".into();
        return;
    }
    rep.ran = true;
    let seen = amd::read_log(&text);
    if !seen.why.is_empty() {
        let why = seen.why.trim_end_matches('.');
        let detail = format!(
            "Its own words from {}. {}",
            amd::LOG,
            if seen.why.contains("ACO") {
                "RX 7000 and the Radeon 700M/800M graphics run NR only with ACO Mode on (End opens NR Control; in the \
ReShade route it is on the Add-ons page)."
            } else {
                "Install again if it names a missing file; anything else belongs in a report on \
TheAutomatic/DLSSNR-AMD with this log."
            }
        );
        rep.add(BAD, &format!("DLSSNR-AMD did not run NR: {why}."), &detail);
        rep.verdict = "DLSSNR-AMD loaded and said why it would not run - see below.".into();
        return;
    }
    if seen.ran {
        rep.add(OK, "DLSSNR-AMD ran NR on the game's frames.", "");
        rep.verdict = "Working: DLSSNR-AMD ran NR.".into();
        return;
    }
    if seen.loaded {
        rep.add(
            INFO,
            &format!("DLSSNR-AMD's {sub} loaded; its log shows no NR frame yet."),
            &format!(
                "NR starts once the game draws its 3D scene{}. Play past the menus for a minute, then ask again.",
                if opti { " with DLSS, FSR or XeSS on" } else { "" }
            ),
        );
        rep.verdict = "DLSSNR-AMD loaded - play past the menus, then ask again.".into();
        return;
    }
    rep.add(
        INFO,
        &format!("{} is new since the install and names neither a loaded {sub} nor an NR frame.", amd::LOG),
        "This tool does not know every line this preview writes. Open the log; NR Control (End) shows whether NR runs.",
    );
    rep.verdict = "DLSSNR-AMD wrote a log this tool cannot read - see below.".into();
}

pub fn analyse_uplift(rep: &mut Report, rtext: &str, install_dir: Option<&str>) {
    let last = |p: &Pat| p.finditer(rtext).into_iter().last();
    let reg = last(&UP_REG);
    if let Some(r) = &reg {
        rep.add(
            OK,
            &format!(
                "GITC-Uplift {}{} loaded.",
                r.group(rtext, 1).unwrap_or(""),
                if r.group(rtext, 2).is_some_and(|x| !x.is_empty()) { " (32-bit)" } else { "" }
            ),
            "",
        );
    }
    if let Some(o) = last(&UP_OTHER) {
        let who = dlss5_core::py::strip(o.group(rtext, 1).unwrap_or("")).to_string();
        rep.add(
            BAD,
            &format!("GITC-Uplift refuses to run beside {who}."),
            "It runs the network itself and stands down when another \
neural add-on is loaded. Move that add-on out of the game's \
folder, or install the route it belongs to instead.",
        );
        rep.verdict = format!("GITC-Uplift refuses to run beside {who} - move it out of the folder.");
        return;
    }
    if last(&UP_GAMES_COPY).is_some() {
        rep.add(
            BAD,
            "The game's DLSS loaded the nvngx_dlssnr.dll beside the executable first, and GITC-Uplift cannot use that copy.",
            "On RTX 50 NVIDIA's DLSS loads it from the game's folder. \
Install again: the install moves that file aside and puts \
the runtime in the GITC-Uplift folder.",
        );
        rep.verdict = "The game's DLSS loaded an nvngx_dlssnr.dll from beside the executable - install again, which moves it aside.".into();
        return;
    }
    if last(&UP_NOT_FOUND).is_some() {
        rep.add(
            BAD,
            "GITC-Uplift found no nvngx_dlssnr.dll.",
            "The install puts it in the GITC-Uplift folder beside the \
add-on; it is not there. Install again.",
        );
        rep.verdict = "GITC-Uplift found no nvngx_dlssnr.dll - install again.".into();
        return;
    }
    let helper = last(&UP_HELPER);
    let start = last(&UP_START);
    // A lost device after NR ran is written in four shapes; it comes before
    // "ran", which every one of these follows.
    if let Some(l) = last(&UP_LOST) {
        let t = dlss5_core::py::strip(l.group(rtext, 1).unwrap_or("")).trim_end_matches('.').to_string();
        rep.add(
            BAD,
            &format!("{t}."),
            "GITC-Uplift's own words: NR ran, then the game's graphics \
device was lost. It keeps its DLSS placements off from the \
next start; its tab in ReShade has 'Clear latch for next launch' to try again.",
        );
        rep.verdict = "GITC-Uplift ran NR and then the game's device was lost - press 'Clear latch for next launch' in its tab to try again.".into();
        return;
    }
    // 1.7.0 wrote "NR ran on the game's frame (API, bits)" once; 1.8.0 and
    // 2.0.0 mostly write the running and diagnostic lines instead (#1001).
    let ran = last(&UP_RAN);
    let running: Vec<_> = UP_RUNNING
        .finditer(rtext)
        .into_iter()
        .filter(|m| !dec_big(m.group(rtext, 1).unwrap_or("")).is_zero())
        .collect();
    let diag = last(&UP_DIAG);
    if ran.is_some() || !running.is_empty() || diag.is_some() {
        let api = match (&ran, &diag) {
            (Some(r), _) => r.group(rtext, 1).unwrap_or("").to_string(),
            (None, Some(d)) => d.group(rtext, 1).unwrap_or("").to_string(),
            _ => String::new(),
        };
        if let Some(m) = running.last() {
            rep.add(
                OK,
                &format!(
                    "NR ran: {} frames in {} s with {}{}",
                    m.group(rtext, 1).unwrap_or(""),
                    m.group(rtext, 3).unwrap_or(""),
                    m.group(rtext, 2).unwrap_or(""),
                    if api.is_empty() { ".".to_string() } else { format!(" ({api}).") }
                ),
                "",
            );
        } else {
            rep.add(OK, &format!("NR ran on the game's frame ({api})."), "");
        }
        rep.verdict = "Working.".into();
        return;
    }
    if let Some(w) = helper.as_ref().or(start.as_ref()) {
        let what = dlss5_core::py::strip(w.group(rtext, 0).unwrap_or("")).to_string();
        rep.add(
            BAD,
            &format!("{what}."),
            "GITC-Uplift's own words. Its tab in ReShade has a Retry \
button; ReShade.log has the details under [Uplift].",
        );
        rep.verdict = if helper.is_some() {
            "GITC-Uplift's helper did not run - see its tab in ReShade."
        } else {
            "GITC-Uplift could not start on the game's device - see its tab in ReShade."
        }
        .into();
        return;
    }
    if reg.is_some() {
        // Its switch is [Uplift] Enabled in the game's ReShade.ini; the log
        // line is this session's, the file is the state now. The hotkey says
        // "Hotkey: NR enabled|disabled" instead.
        let swm = last(&UP_ENABLED);
        let mut switch: Option<String> = swm.as_ref().map(|m| match m.group(rtext, 1) {
            Some(v) => v.to_string(),
            None => if m.group(rtext, 2) == Some("enabled") { "1" } else { "0" }.to_string(),
        });
        let mut start: Option<String> = None;
        if let Some(d) = install_dir {
            let ini = dlss5_reshade_ini::Ini::load(Path::new(&join(d, "ReShade.ini")));
            start = ini.get("Uplift", "StartEnabled").map(str::to_string);
            if switch.is_none() {
                switch = ini.get("Uplift", "Enabled").map(str::to_string);
            }
        }
        let sw = switch.clone().unwrap_or_default();
        let on = ["1", "true", "on"].contains(&dlss5_core::py::strip(&sw).to_lowercase().as_str());
        // 2.0.0+ switches NR off at every start unless [Uplift]
        // StartEnabled=1 (its own words below, src/addon/host_common.hpp),
        // and writes Enabled=0 back. Only a later switch line that says on
        // means it came back on in this session.
        if let Some(held) = last(&UP_HELD) {
            if !(swm.as_ref().is_some_and(|m| m.start > held.start) && on) {
                rep.add(
                    WARN,
                    "GITC-Uplift switched NR off at start: [Uplift] StartEnabled is not 1 in ReShade.ini.",
                    "It starts every session with NR off unless that key is 1. Install again (it writes \
StartEnabled=1), or tick Enable in the GITC Uplift tab each time the game starts.",
                );
                rep.verdict = "Loaded and set up; no neural frame yet - GITC-Uplift switched NR off at start \
([Uplift] StartEnabled is not 1): install again, or tick Enable in its tab each session."
                    .into();
                return;
            }
        }
        let ver = reg.as_ref().and_then(|r| r.group(rtext, 1)).unwrap_or("");
        let digits: String = ver.strip_prefix('v').unwrap_or(ver).chars().take_while(|c| c.is_ascii_digit()).collect();
        let major_ge2 = !digits.is_empty() && {
            let t = digits.trim_start_matches('0');
            t.len() > 1 || t.parse::<u8>().unwrap_or(0) >= 2
        };
        let start_off = install_dir.is_some()
            && major_ge2
            && !["1", "true"].contains(&dlss5_core::py::strip(start.as_deref().unwrap_or("")).to_lowercase().as_str());
        if on {
            rep.add(INFO, &format!("Enable is ticked in the GITC Uplift tab ([Uplift] Enabled={sw})."), "");
            rep.verdict = "Switched on, but no frame got NR in this session - the card at the top of the GITC Uplift tab says why.".into();
            return;
        }
        if start_off {
            rep.add(
                WARN,
                "[Uplift] StartEnabled=1 is not in ReShade.ini.",
                "GITC-Uplift starts every session with NR off unless that key is 1. Install again (it \
writes it), or tick Enable in the GITC Uplift tab each time the game starts.",
            );
            rep.verdict = "Loaded and set up; no neural frame yet - tick Enable in the GITC Uplift tab; without \
[Uplift] StartEnabled=1 (install again) it is off at every start."
                .into();
            return;
        }
        rep.verdict = "Loaded and set up; no neural frame yet - open the GITC Uplift tab in ReShade and tick Enable.".into();
        return;
    }
    rep.verdict = "Inconclusive - open the overlay and check the GITC Uplift tab: its card says whether NR is running.".into();
}

pat!(NR_ON, r"\[NRPRE\] settings loaded: enabled=(\d)");
pat!(NR_HOOK, r"\[NRPRE\] hook \d+ on NVSDK_NGX_\w+_EvaluateFeature: OK");
pat!(NR_CREATED, r"\[NRPRE\] CreateFeature id=18 -> res=(0x[0-9A-Fa-f]+)");
pat!(NR_HB, r"\[NRPRE\] HB #(\d+) [^\n]*?finalvalid=(\d)[^\n]*?erfail=(\d+) grfail=(\d+) passthru=(\d+)");
pat!(NR_EXPO, r"\[NRPRE\] HB #\d+ [^\n]*?meas=([\d.]+) valid=(\d)[^\n]*?fromgame=(\d)");
pat!(NR_DIAG, r"\[NRPRE\] DIAG tick=\d+ run=(\d+) skip=(\d+)");
pat!(NR_NET, r"\[NRPRE\] HB #\d+ [^\n]*?net=(\d+x\d+|0x0)");
pat!(NR_EV, r"\[NRPRE\] eval feat=\d+\s+render_subrect=(\d+x\d+)[^\n]*?Output=(\d+x\d+)");
pat!(NR_LINES, r"\[NRPRE\] ([^\n]*)");
pat!(NR_SHUTDOWN, r"Unloading add-on|Exiting|Destroyed .* object|Uninstalling .* hook");

/// int(code, 16) == 1 for "0x..." out of the pattern
fn hex_is_one(code: &str) -> bool {
    let h = code.strip_prefix("0x").or_else(|| code.strip_prefix("0X")).unwrap_or(code);
    h.trim_start_matches('0') == "1"
}

/// Read the neural-upstream add-on's own lines out of ReShade.log
/// (#39, #51, #64: every step is there under [NRPRE]).
pub fn analyse_upstream(rep: &mut Report, rtext: &str) -> PyResult<()> {
    let last = |p: &Pat| p.finditer(rtext).into_iter().last();
    let on = last(&NR_ON);
    let on_v = on.as_ref().map(|m| m.group(rtext, 1).unwrap_or("").to_string());
    let hooks = NR_HOOK.finditer(rtext).len();
    let created = last(&NR_CREATED).map(|m| m.group(rtext, 1).unwrap_or("").to_string());
    let snippet = rtext.contains("[NRPRE] 2b: snippet route");
    let hb = last(&NR_HB);
    let expo = last(&NR_EXPO);
    let diag = last(&NR_DIAG);
    let net = last(&NR_NET).map(|m| m.group(rtext, 1).unwrap_or("").to_string());
    let evm = last(&NR_EV).map(|m| (m.group(rtext, 1).unwrap_or("").to_string(), m.group(rtext, 2).unwrap_or("").to_string()));
    // A device or swapchain re-creation as the final word, with heartbeats
    // before it, is the add-on going down inside the rebuild (#64); only
    // when ReShade never got to its own orderly shutdown afterwards.
    let lines: Vec<String> = NR_LINES.finditer(rtext).iter().map(|m| m.group(rtext, 1).unwrap_or("").to_string()).collect();
    let mut ended_on_reset = lines.last().is_some_and(|l| {
        l.starts_with("resetting state (new device)") || l.starts_with("resetting state (swapchain recreated)")
    });
    if ended_on_reset {
        let l = lines.last().unwrap();
        let at = rtext.rfind(&format!("[NRPRE] {l}")).unwrap_or(0);
        if NR_SHUTDOWN.search(&rtext[at..]).is_some() {
            ended_on_reset = false;
        }
    }
    if hooks > 0 {
        rep.add(
            OK,
            &format!("The add-on hooked the game's DLSS call ({hooks} entry point{}).", if hooks > 1 { "s" } else { "" }),
            "",
        );
    }
    if let Some(code) = &created {
        if hex_is_one(code) {
            rep.add(OK, "NGX created the neural feature.", "");
        } else if snippet {
            rep.add(
                WARN,
                &format!("NGX refused the neural feature ({code}); the add-on ran its own snippet instead."),
                "Its fallback path does the same work without asking the \
driver for the feature, so this alone is not a fault - \
though the one freeze traced on this route was on \
a game that took it.",
            );
        } else {
            rep.add(
                BAD,
                &format!("NGX refused the neural feature ({code})."),
                "The driver would not create the neural pass for this \
game. Try the native or optiscaler route in the \
dropdown; both reach the same network another way.",
            );
            rep.verdict = format!("The neural feature was refused by NGX ({code}).");
            return Ok(());
        }
    }
    if let Some(e) = &expo {
        let meas = e.group(rtext, 1).unwrap_or("");
        if e.group(rtext, 3) == Some("0") {
            // FIXED (diagnose-meas): a heartbeat `meas=1.2.3` is no
            // measurement; core/'s float() raised ValueError out of the whole
            // diagnosis. An unreadable value says nothing, so no warning.
            let f = if meas.is_empty() { Some(0.0) } else { dlss5_core::py::ops::float_str(meas).ok() };
            if f == Some(0.0) {
                rep.add(
                    WARN,
                    "The game hands the add-on no exposure value.",
                    "This route normalises the frame against the game's own \
exposure buffer and this game does not expose one, so it \
estimates instead - that is the route where the picture only \
gets darker. The native route runs after the game's tone \
mapping and does not need it.",
                );
            }
        }
    }
    if let Some((a, b)) = &evm {
        rep.add(INFO, &format!("Neural pass at {a}, the game presents {b}."), "");
    }
    if let Some(h) = &hb {
        let gi = |i: usize| h.group(rtext, i).unwrap_or("").to_string();
        let (n, valid, erfail, grfail, passthru) = (gi(1), gi(2), gi(3), gi(4), gi(5));
        if !dec_big(&passthru).is_zero() {
            rep.add(
                WARN,
                &format!("{passthru} of {n} frames went through untouched."),
                "The add-on was in the frame and handed it on without \
running the network - a few around a load or a menu is \
normal.",
            );
        }
        if !dec_big(&erfail).is_zero() || !dec_big(&grfail).is_zero() {
            rep.add(WARN, &format!("The add-on logged failures ({erfail} exposure, {grfail} guides)."), "");
        }
        if valid == "1" {
            rep.add(
                OK,
                &format!(
                    "Neural rendering is running ({n} heartbeats{}).",
                    match &net {
                        Some(x) if x != "0x0" => format!(", {x}"),
                        _ => String::new(),
                    }
                ),
                "",
            );
            // Frames went through: only what came after can still be said.
            if !ended_on_reset {
                rep.verdict = "Working.".into();
                return Ok(());
            }
        } else {
            rep.add(
                BAD,
                &format!("The add-on is in the frame but produces nothing ({n} heartbeats, no valid result)."),
                "Switch the route to native in the dropdown and install \
again - it runs the same network after the game's own \
upscaler instead of before it.",
            );
            rep.verdict = "The add-on runs but never produces a frame.".into();
            return Ok(());
        }
    }
    if ended_on_reset {
        rep.add(
            BAD,
            &format!("The add-on's log stops at a device re-creation ({}).", cut(lines.last().unwrap(), 60)),
            "The game threw its D3D12 device away and built a new one - \
loading a save, or changing a display setting - and the \
add-on wrote nothing after that. If the game hung or died \
at that moment, this is where. Nothing here can be set to \
avoid it: switch the route to native or optiscaler in the \
dropdown, or take nvngx.dll.addon64 out of the folder while \
you load. (If the game was only minimised or alt-tabbed \
when this was taken, it stops here for that reason and \
there is nothing wrong.)",
        );
        rep.verdict = "Neural rendering ran, then the add-on stopped at a device re-creation.".into();
        return Ok(());
    }
    if on_v.as_deref() == Some("0") {
        rep.add(
            BAD,
            "Neural rendering is switched off.",
            &format!(
                "The add-on loaded with enabled=0. Open the ReShade overlay ({}) and switch it on in the {UPSTREAM_PANEL}.",
                overlay_key("Home")
            ),
        );
        rep.verdict = format!("Loaded, but switched off in the {UPSTREAM_PANEL}.");
        return Ok(());
    }
    if hooks == 0 {
        rep.add(
            BAD,
            "The add-on never found the game's DLSS call.",
            "This route rewrites the game's own DLSS; with no hook on it \
there is nothing to rewrite. Either the game does not ship \
DLSS, or it loads it after the add-on looked. The optiscaler \
route also works on DirectX 11, with DLSS - or FSR 2/3 or \
XeSS - still switched on in the game.",
        );
        rep.verdict = "The game's DLSS call was never hooked - nothing to run on.".into();
        return Ok(());
    }
    if hb.is_some() || diag.as_ref().is_some_and(|d| !dec_big(d.group(rtext, 1).unwrap_or("")).is_zero()) {
        rep.verdict = "Working.".into();
        return Ok(());
    }
    // Switched on, hooked, and still nothing (#390). Only while the log has
    // no trace of a call either (gate 2.0.5).
    if on_v.as_deref() == Some("1") && (created.is_some() || evm.is_some()) {
        let what = match (&created, &evm) {
            (Some(c), _) if hex_is_one(c) => "created the neural feature".to_string(),
            (Some(c), _) => format!("asked for the neural feature (res={c})"),
            (None, Some((a, _))) => format!("evaluated at {a}"),
            _ => String::new(),
        };
        rep.add(
            WARN,
            "The game called DLSS, and the add-on logged no frame after that.",
            &format!(
                "The add-on {what} and then wrote no heartbeat - the session ended, or the \
game stopped calling DLSS (a menu, a load). Play a minute in \
the game itself and read the report again. If the game \
closed itself at that moment, say so in 'report a bug' (did \
the game start?) and the report names what to take out."
            ),
        );
        rep.verdict = "DLSS was called, and no neural frame followed - play a minute in the game and check again.".into();
        return Ok(());
    }
    if on_v.as_deref() == Some("1") {
        rep.add(
            BAD,
            "Switched on and hooked, but the game made no D3D12 DLSS call.",
            "The add-on's own log says enabled=1 and that it hooked the \
game's D3D12 DLSS call, and nothing came through it: the \
game made no D3D12 DLSS call. Turn DLSS (DLAA, or any DLSS quality \
mode) on in the game's own graphics settings and play a \
minute in the game itself - a main menu often runs no DLSS \
at all. If DLSS is already on, the game may draw with \
DirectX 11, where these D3D12 hooks are never reached: \
switch the route to optiscaler, which also works on \
DirectX 11 (DLSS still has to be on in the game).",
        );
        rep.verdict = "The game made no D3D12 DLSS call - turn DLSS on in the game's own settings, or use the optiscaler route.".into();
        return Ok(());
    }
    rep.add(
        INFO,
        "The add-on loaded and set itself up, but never ran.",
        &format!(
            "Open the ReShade overlay ({}), the {UPSTREAM_PANEL}, and check it is switched on; then play a few seconds and check again.",
            overlay_key("Home")
        ),
    );
    rep.verdict = "Loaded and set up; no neural frame yet.".into();
    Ok(())
}

pat!(NATIVE_FAILED, r"native presentation (?:initialization )?(?:failed|rejected)");
pat!(SA_FAILED, r"standalone pipeline FAILED at ([^\n]+)");
pat!(SA_CONTRACT, r"standalone contract ready: ([^\n]+)");
pat!(SA_FRAME, r"on-present frame (\d+):");

/// Read the standalone add-on's own log and say what it got to.
pub fn analyse_standalone(
    m: &dyn Machine,
    rep: &mut Report,
    since: f64,
    reshade_ran: bool,
    install_dir: Option<&str>,
    man: Option<&Dict>,
) -> PyResult<()> {
    let p = m.standalone_log()?;
    let full = if is_file(&p) { ev::tail(&p, TAIL_STANDALONE) } else { String::new() };
    if full.is_empty() {
        rep.add(
            if reshade_ran { WARN } else { INFO },
            "The add-on has not written its own log yet.",
            &if reshade_ran {
                format!(
                    "standalone-dlssnr writes {p} the moment it attaches. ReShade \
loaded, so if the game ran and the file is not there, the \
add-on never initialised: check standalone-dlssnr.addon64 \
AND nvngx.dll are beside the executable (antivirus), then \
install again."
                )
            } else {
                format!("standalone-dlssnr writes {p} the moment it attaches; play once and check again.")
            },
        );
        rep.verdict = "Add-on loaded, but its own log has nothing yet - play once and check again.".into();
        // A fresh ReShade.log is a record of this session.
        rep.never_ran = !reshade_ran;
        return Ok(());
    }
    if let Some(t) = crate::mtime(&p) {
        rep.log_time = when(t)?;
    }
    if since != 0.0 && !ev::fresh(&p, since) {
        rep.add(
            WARN,
            "The standalone-dlssnr log predates this install.",
            "It is one file for every game the add-on ran in, and it was \
last written before this install. Play once and check again.",
        );
        rep.verdict = "Installed after the last run - play once and check again.".into();
        rep.never_ran = !reshade_ran;
        return Ok(());
    }
    // One log for every game: only the last session can describe this one.
    let text: &str = match full.rfind(model::STANDALONE_SESSION) {
        Some(c) => &full[full[..c].rfind('\n').map_or(0, |i| i + 1)..],
        None => &full,
    };
    if text.contains(model::STANDALONE_NO_RUNTIME) {
        rep.add(
            BAD,
            "The add-on found no private runtime beside it.",
            "Its log says 'required private runtime dependency missing': \
nvngx.dll (the caller bridge) as well as the add-on, plus \
nvngx_dlssnr.dll and nvngx_dlss.dll, must all sit beside the \
executable. Installing again puts every one of them back; \
antivirus quarantine is the usual reason one is gone.",
        );
        rep.verdict = "The add-on loaded but is missing a runtime file - reinstall.".into();
        return Ok(());
    }
    if text.contains("NGX core: no _nvngx.dll found") {
        rep.add(
            BAD,
            "The add-on found no NGX core in the NVIDIA driver.",
            "It scans the driver store for _nvngx.dll and found none: \
not an NVIDIA driver, or a very old one. Update the driver.",
        );
        rep.verdict = "No NGX core in the driver - update the NVIDIA driver.".into();
        return Ok(());
    }
    if text.contains("same-frame VORT optical flow") {
        rep.add(OK, "Motion vectors: VORT optical flow is feeding the network.", "");
    } else if text.contains("zero-motion") || text.contains("fallback guides") {
        // A shader that is no longer there is a fact, not something to send
        // somebody looking for (#212).
        let (recorded, gone) = ev::feed_shaders(install_dir, man)?;
        if !gone.is_empty() {
            rep.add(
                BAD,
                &format!(
                    "{} {} gone from reshade-shaders\\Shaders.",
                    gone.join(", "),
                    if gone.len() == 1 { "is" } else { "are" }
                ),
                if gone.len() == 1 {
                    "The install wrote it there and it is no longer in the folder - antivirus quarantine, or the \
shader pack was tidied up. Without it the add-on runs on zero-motion guides and the picture ghosts. Install again."
                } else {
                    "The install wrote them there and they are no longer in the folder - antivirus quarantine, or \
the shader pack was tidied up. Without them the add-on runs on zero-motion guides and the picture ghosts. Install again."
                },
            );
            rep.verdict = if gone.len() == 1 {
                "The motion-vector shader was removed after the install - install again."
            } else {
                "The motion-vector shaders were removed after the install - install again."
            }
            .into();
            return Ok(());
        }
        rep.add(
            WARN,
            "Running on zero-motion guides - expect ghosting.",
            if recorded.len() == 2 {
                "Both shaders are in the folder, so this is not a missing \
file: open the ReShade overlay and look for a compile error \
on DLSS5_AIO_Feed.fx or vort_Motion.fx (VORT needs its \
Includes folder), and check the effect search path covers \
reshade-shaders\\Shaders."
            } else {
                "The add-on did not get VORT and DLSS5_AIO_Feed.fx: check both \
are under reshade-shaders\\Shaders (vort_Motion.fx with its \
Includes folder) and that the ReShade overlay shows no \
compile error for them. Installing again puts them back."
            },
        );
    }
    if text.contains("DLSS-G runtime unavailable") {
        rep.add(
            INFO,
            "Frame generation is off: no usable nvngx_dlssg.dll.",
            "Neural rendering and DLAA/DLSS SR still run. The runtime \
needs an RTX 40 or 50 card; installing again fetches it \
when the mirror has one.",
        );
    } else if text.contains("falling back to real frames") || text.contains("frame generation disabled") {
        let d = match text.rfind("DLSS-G") {
            Some(at) => dlss5_core::py::splitlines(cut(&text[at..], 160)).first().map(|s| s.to_string()).unwrap_or_default(),
            None => String::new(),
        };
        rep.add(WARN, "Frame generation failed and was switched off.", &d);
    }
    // The add-on's own words, on one line (#309).
    if NATIVE_FAILED.search(text).is_some() {
        rep.add(
            BAD,
            "The add-on's own output window could not be created.",
            "It presents through a topmost window of its own; that \
failed here. Try borderless instead of fullscreen, or the \
'Early proxy initialization' option in its add-on tab for a \
D3D12 game that hangs at start.",
        );
    }
    if text.contains("waiting for a valid") && text.contains("shared frame") {
        rep.add(
            WARN,
            "Vulkan: the add-on is waiting for a shared frame.",
            "ReShade's Vulkan layer must be active, and at least one \
effect loaded, for the frame handoff.",
        );
    }
    let failed: Vec<String> = SA_FAILED.finditer(text).iter().map(|m| m.group(text, 1).unwrap_or("").to_string()).collect();
    let contract: Vec<String> = SA_CONTRACT.finditer(text).iter().map(|m| m.group(text, 1).unwrap_or("").to_string()).collect();
    let frames: Vec<String> = SA_FRAME.finditer(text).iter().map(|m| m.group(text, 1).unwrap_or("").to_string()).collect();
    if let Some(f) = failed.last() {
        rep.add(
            BAD,
            &format!("The pipeline failed at {}.", cut(dlss5_core::py::strip(f), 160)),
            "The add-on says which stage died; the usual ones are a \
nvngx_dlssnr build that does not match the card and a \
resolution change while it was running. Restart the game \
with the resolution set before loading gameplay.",
        );
        rep.verdict = "The add-on's pipeline failed - see the stage it names.".into();
    } else if let Some(fr) = frames.last() {
        rep.add(OK, &format!("Frames are going through the pipeline ({} logged, last was frame {fr}).", frames.len()), "");
        if let Some(c) = contract.last() {
            rep.add(INFO, &format!("Active contract: {}", cut(dlss5_core::py::strip(c), 200)), "");
        }
        rep.verdict = "Working.".into();
    } else if let Some(c) = contract.last() {
        rep.add(
            WARN,
            "The feature set was created but no frame was logged.",
            &format!(
                "Contract: {}. Play a little longer, or press F10 to see whether the proxy window shows.",
                cut(dlss5_core::py::strip(c), 200)
            ),
        );
        rep.verdict = "Set up, no frame through yet.".into();
    } else {
        rep.add(
            WARN,
            "The add-on attached but never reached a contract.",
            &format!(
                "Open the {STANDALONE_PANEL} in the ReShade overlay: it \
reports the stage it is at and why. The tail of its log \
is in the bug report."
            ),
        );
        rep.verdict = "Inconclusive - the add-on attached but built nothing.".into();
    }
    Ok(())
}


pub const FOV_DIR: &str = "CheekyFoveatedDLSS";
pub const FOV_LOADER_LOG: &str = "CheekyFoveatedDLSS-Loader.log";
pub const FOV_LOGS: [&str; 2] = ["CheekyFoveatedDLSS-Host.log", "CheekyFoveatedDLSS-Standalone.log"];
/// the words of the lines the reader below uses, for the report's excerpt
pub const FOV_KEEP: [&str; 6] = ["cheeky:", "feature_create", "canonical", "another cheeky", "startup stage", "dxgi2.dll"];

/// The last line holding every word (case ignored), or "".
fn fov_line(text: &str, words: &[&str]) -> String {
    let mut hit = String::new();
    for line in dlss5_core::py::splitlines(text) {
        let low = line.to_lowercase();
        if words.iter().all(|w| low.contains(w)) {
            hit = dlss5_core::py::strip(line).to_string();
        }
    }
    hit
}

/// The foveated route: CheekyFoveatedDLSS's loader log beside the loader,
/// its host/standalone logs in its own folder or beside the exe. Words from
/// its v0.7.0 format strings; no session read yet (pending, not failed).
pub fn analyse_foveated(install_dir: &str, rep: &mut Report, since: f64) {
    rep.ran = false;
    let loader = join(install_dir, FOV_LOADER_LOG);
    let ltext = if ev::fresh(&loader, since) { ev::tail(&loader, crate::evidence::TAIL_FEED) } else { String::new() };
    let mut texts: Vec<String> = Vec::new();
    for n in FOV_LOGS {
        for p in [join(&join(install_dir, FOV_DIR), n), join(install_dir, n)] {
            if ev::fresh(&p, since) {
                texts.push(ev::tail(&p, crate::evidence::TAIL_FEED));
            }
        }
    }
    let text = texts.join("\n");
    if ltext.is_empty() && text.is_empty() {
        rep.never_ran = true;
        rep.add(
            INFO,
            "The game has not been started since the install.",
            &format!(
                "CheekyFoveatedDLSS writes {FOV_LOADER_LOG} beside the game on every start; there is none yet. Start \
the game once, then press 'did it work?' again."
            ),
        );
        rep.verdict = "Nothing to read yet - start the game once, then ask again.".into();
        return;
    }
    rep.ran = true;
    let llow = ltext.to_lowercase();
    if llow.contains("cannot locate bootstrap dll") || llow.contains("bootstrap path is too long") {
        let words = fov_line(&ltext, &["cheeky:", "bootstrap"]);
        rep.add(
            BAD,
            "CheekyFoveatedDLSS's loader could not find its host.",
            &format!(
                "Its own words from {FOV_LOADER_LOG}: {}. The {FOV_DIR} folder must sit beside the loader; install again.",
                cut(&words, 200)
            ),
        );
        rep.verdict = "CheekyFoveatedDLSS's loader ran but its host is missing - install again.".into();
        return;
    }
    if text.is_empty() {
        rep.add(
            BAD,
            "The loader ran, but CheekyFoveatedDLSS's host wrote no log.",
            &format!(
                "{FOV_LOADER_LOG} is new since the install and neither {} nor {} is. The tail of the loader log is in \
the bug report; it belongs in a report on ClarkCheekyKent/CheekyFoveatedDLSS.",
                FOV_LOGS[0], FOV_LOGS[1]
            ),
        );
        rep.verdict = "CheekyFoveatedDLSS's host never started - see below.".into();
        return;
    }
    let other = fov_line(&text, &["another cheeky integration is loaded"]);
    if !other.is_empty() {
        rep.add(
            BAD,
            "Two Cheeky integrations are loaded in this game.",
            &format!(
                "Its own words: {} Keep this one: remove the other (a ReShade add-on, an OptiScaler plugin or UEVR's).",
                cut(&other, 200)
            ),
        );
        rep.verdict = "Two CheekyFoveatedDLSS integrations - keep one, then restart the game.".into();
        return;
    }
    let bad = fov_line(&text, &["canonical create", "result=0xbad0000b"]);
    if !bad.is_empty() {
        rep.add(
            BAD,
            "CheekyFoveatedDLSS could not create its DLSS feature.",
            &format!(
                "Its own words: {}. Its docs read 0xBAD0000B here as a private feature creation failure, not a missing \
NR DLL; the log belongs in a report on ClarkCheekyKent/CheekyFoveatedDLSS.",
                cut(&bad, 200)
            ),
        );
        rep.verdict = "CheekyFoveatedDLSS attached but its DLSS feature failed - see below.".into();
        return;
    }
    let made = fov_line(&text, &["feature_create end", "result=0x00000000"]);
    let failed = fov_line(&text, &["canonical evaluate failed"]);
    if !made.is_empty() && failed.is_empty() {
        rep.add(
            OK,
            "CheekyFoveatedDLSS hooked the game's DLSS.",
            &format!(
                "Its own words: {}. F8 opens its menu; Alt+Shift+> switches its NR on and off.",
                cut(&made, 200)
            ),
        );
        rep.verdict = "Working: CheekyFoveatedDLSS hooked the game's DLSS.".into();
        return;
    }
    if !failed.is_empty() {
        rep.add(
            WARN,
            "CheekyFoveatedDLSS hooked the game's DLSS, but a frame failed.",
            &format!("Its own words: {}. The tail of its log is in the bug report.", cut(&failed, 200)),
        );
        rep.verdict = "CheekyFoveatedDLSS attached and a DLSS frame failed - see below.".into();
        return;
    }
    let refused = fov_line(&text, &["feature_create end", "result=0x"]);
    if !refused.is_empty() {
        rep.add(
            WARN,
            "CheekyFoveatedDLSS saw the game create DLSS, and the creation failed.",
            &format!(
                "Its own words: {}. The game's own DLSS did not start, so there was nothing to foveate; the tail of its log is in the bug report.",
                cut(&refused, 200)
            ),
        );
        rep.verdict = "The game's DLSS failed to start under CheekyFoveatedDLSS - see below.".into();
        return;
    }
    rep.add(
        INFO,
        "CheekyFoveatedDLSS started; its log shows no DLSS feature yet.",
        "It works on the game's own DLSS: turn DLSS on in the game's settings and play past the menus, then ask \
again. F8 opens its menu.",
    );
    rep.verdict = "CheekyFoveatedDLSS started - turn DLSS on in the game, then ask again.".into();
}
