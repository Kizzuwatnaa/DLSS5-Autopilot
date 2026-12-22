//! core/diagnose/process.py: what was in the game's process - ours, what was
//! not yet, and whose else.
//!
//! A second hook in the frame was a warning under a verdict that said
//! "Add-ons loaded, confirm in the overlay" (#250, #55). People act on the
//! verdict, not on the warnings under it, so it is now said IN it.

use std::sync::LazyLock;

use dlss5_core::py::err::PyResult;
use dlss5_core::py::json::{to_serde, Dict, J};
use dlss5_core::py::re::{ci, Pat, Tail};
use serde_json::Value;

use crate::evidence::{installed_at, pat, standalone_named, upstream_named, TAIL_RESHADE};
use crate::model::{Report, NATIVE_ADDON_NAME};
use crate::{dec, g, items_or_empty, join, join_j, s, s_or, tail_chars, when, Machine, BAD, INFO, OK, WARN};

// NGX loads the neural runtime when the feature is CREATED, not when the
// game starts. Not loaded at a sighting is what a session looks like before
// that moment (#250).
const LOADS_ON_CREATE: &[&str] = &["nvngx_dlssnr.dll"];

// The clock of a line that belongs to a LAUNCH. Not any line: the log's last
// one is written when the game closes, and measuring from it called every
// session longer than two minutes "started again".
pat!(
    LOG_CLOCK,
    r"^(\d{2}):(\d{2}):(\d{2}):\d+ [^\n]*(?:Initializing crosire's ReShade|Registered add-on)",
    r"(?m)^(\d{2}):(\d{2}):(\d{2}):\d+ [^\n]*(?:Initializing crosire's ReShade|Registered add-on)"
);

// A launch later than the sighting by less than this is the same launch seen
// from its two ends (#250: 49 s apart). Beyond it, the game was started
// again after the snapshot was taken (#287).
const SAME_LAUNCH_S: f64 = 120.0;

/// Did the game start again after this snapshot was taken (#287)? ReShade's
/// own clock carries no date, so this compares times of day and says
/// nothing when they are hours apart rather than guessing a day.
pub fn sighting_is_older_than_the_last_launch(install_dir: &str, at: &J) -> bool {
    let gap = (|| -> PyResult<Option<f64>> {
        if !at.truthy() {
            return Ok(None);
        }
        let log = join(install_dir, "ReShade.log");
        if !crate::is_file(&log) {
            return Ok(None);
        }
        // A launch after the snapshot wrote the log after it.
        let Some(mt) = crate::mtime(&log) else { return Ok(None) };
        let a = dlss5_core::py::ops::float_of(at)?;
        if mt <= a {
            return Ok(None);
        }
        let Ok(text) = dlss5_core::py::os::read_text_replace(std::path::Path::new(&log)) else { return Ok(None) };
        let text = tail_chars(&text, TAIL_RESHADE as usize);
        let Some(m) = LOG_CLOCK.finditer(text).into_iter().last() else { return Ok(None) };
        let (h, mi, sec) = (
            dec(m.group(text, 1).unwrap_or("")),
            dec(m.group(text, 2).unwrap_or("")),
            dec(m.group(text, 3).unwrap_or("")),
        );
        let (_, _, _, sh, smi, ss, us) = dlss5_core::py::time::fromtimestamp(a)?;
        if h > 23 || mi > 59 || sec > 59 {
            return Ok(None); // datetime.replace's ValueError
        }
        let us_gap = ((h * 3600 + mi * 60 + sec) - (sh * 3600 + smi * 60 + ss)) * 1_000_000 - us;
        Ok(Some(us_gap as f64 / 1e6))
    })();
    match gap {
        Ok(Some(gap)) => SAME_LAUNCH_S < gap && gap < 3.0 * 3600.0,
        _ => false,
    }
}

// A file this tool writes -> what its add-on calls itself when ReShade
// registers it. A file that is not here is never taken for registered.
const REGISTERS_AS: &[(&str, &[&str])] = &[
    ("bridge", &["dlss 5 bridge"]),
    ("feed", &["dlss 5 feed"]),
    ("renodx-dlss5.", &["dlss 5 neural rendering"]),
    ("renodx-dlss.", &["renodx dlss"]),
    ("nvngx.dll.addon", &["pre-upscale", "upstream"]),
    ("standalone-dlssnr", &["standalone dlss-nr"]),
    ("gitc-uplift", &["gitc uplift"]),
    // DLSSNR-AMD 0.1.1m1's add-on, by the name in its binary
    ("dlssnr_amd", &["dlss 5 nr on amd"]),
    ("rtx40mfg", &["mfg unlock"]),
];

/// Say what the process really had in it, where the log cannot. Only the
/// sighting's own reading errors are swallowed; a bad "at" raises as in
/// the Python.
pub fn loaded_note(m: &dyn Machine, install_dir: &str, man: &Dict, rep: &mut Report) -> PyResult<()> {
    let got = (|| -> PyResult<(J, Vec<J>)> {
        let rec = dlss5_watch::last_sighting(install_dir, installed_at(install_dir), &m.watch_record())?;
        let seen = dlss5_watch::settle(&rec, &to_serde(g(man, "files")));
        let proxy = Value::String(s_or(g(man, "proxy")));
        let also: Value = if g(man, "dxvk").truthy() {
            Value::Array(dlss5_dxvk::ALL_FILES.iter().map(|x| Value::String(x.to_string())).collect())
        } else {
            Value::Array(Vec::new())
        };
        let mut need = Vec::new();
        let missing = match &seen {
            J::Dict(d) => g(d, "missing").clone(),
            _ => J::Null,
        };
        for n in items_or_empty(&missing)? {
            if dlss5_watch::essential(&to_serde(&n), &proxy, &also)? {
                need.push(n);
            }
        }
        Ok((seen, need))
    })();
    let Ok((seen, need)) = got else { return Ok(()) };
    let J::Dict(sd) = &seen else { return Ok(()) };
    if sd.is_empty() || g(sd, "refused").truthy() {
        return Ok(());
    }
    if sighting_is_older_than_the_last_launch(install_dir, g(sd, "at")) {
        return Ok(());
    }
    // The session's own log outranks an early look (#352). File by file:
    // the bridge registering says nothing about the feed.
    let reg: Vec<String> = rep
        .findings
        .iter()
        .filter(|f| f.level == OK && f.title.starts_with("ReShade loaded add-on"))
        .map(|f| f.title.to_lowercase())
        .collect();
    let registered = |n: &str| -> bool {
        let said: &[&str] = REGISTERS_AS.iter().find(|(k, _)| n.contains(k)).map_or(&[], |(_, t)| t);
        said.iter().any(|x| reg.iter().any(|t| t.contains(x)))
    };
    let need: Vec<J> = need
        .into_iter()
        .filter(|n| {
            let l = s(n).to_lowercase();
            !((l.ends_with(".addon64") || l.ends_with(".addon32")) && registered(&l))
        })
        .collect();
    let later: Vec<J> = need.iter().filter(|n| LOADS_ON_CREATE.contains(&s(n).to_lowercase().as_str())).cloned().collect();
    let need: Vec<J> =
        need.into_iter().filter(|n| !later.iter().any(|l| dlss5_core::py::json::py_eq(l, n))).collect();
    let loaded: Vec<J> = items_or_empty(g(sd, "ours"))?;
    if loaded.is_empty() && need.is_empty() && later.is_empty() {
        return Ok(());
    }
    let at = sd.get_str("at").cloned().unwrap_or(J::Int(dlss5_core::py::int::PyInt::zero()));
    let w = when(crate::ts_of(&at)?)?;
    if !loaded.is_empty() {
        rep.add(
            OK,
            &format!("When it last ran ({w}), the process had {} loaded.", join_j(", ", &loaded)?),
            "Read out of the running game, not out of a log: those are \
in it. What the overlay still answers is whether the model \
is switched on and drawing.",
        );
    }
    if !need.is_empty() {
        // Only what the game has to load. The rest of a package is loaded
        // on demand (#231).
        let names = join_j(", ", &need)?;
        rep.add(
            WARN,
            &if !loaded.is_empty() {
                format!("...and not {names}.")
            } else {
                format!("When it last ran ({w}), the process did not have {names} loaded.")
            },
            "Written here, and not in the process when it last ran.",
        );
    }
    if !later.is_empty() {
        rep.add(
            INFO,
            &format!("{} was not loaded yet when the game was seen.", join_j(", ", &later)?),
            "NVIDIA's runtime loads it when the neural feature is \
created, not when the game starts. A look taken before that, \
or a session that never created the feature, both show this \
- on its own it is not a missing file.",
        );
    }
    Ok(())
}

// What a registered add-on's name has to carry to be a DLSS hook, rather
// than an HDR mod, a limiter or a shader tool. The RTX 40 MFG unlock this
// tool installs ("Universal RTX 40 MFG Unlock V1.2") carries none of them.
static HOOK_WORDS: LazyLock<Pat> = LazyLock::new(|| {
    Pat::new(
        r"dlss|\bngx\b|nvngx|neural|optiscaler|uplift",
        &format!(
            r"{}|\b{}\b|{}|{}|{}|{}",
            ci("dlss"),
            ci("ngx"),
            ci("nvngx"),
            ci("neural"),
            ci("optiscaler"),
            ci("uplift")
        ),
        Tail::None,
    )
});

/// Is this add-on one the route itself installs into the game?
pub fn route_owns(name: &str, route: &str) -> bool {
    let low = dlss5_core::py::strip(name).to_lowercase();
    if low == dlss5_probe::ADDON_NAME {
        return true; // this tool's own, on every ReShade route (#1104)
    }
    let native = low == NATIVE_ADDON_NAME.to_lowercase();
    match route {
        "feeder" => low.contains("feed") || native,
        "bridge" => low.contains("bridge") || native,
        "native" => native,
        "renodx" => low == "renodx dlss",
        "upstream" => upstream_named(name),
        "standalone" => standalone_named(name),
        "uplift" => low.contains("uplift"),
        "amd" => low.contains("nr on amd") || low.contains("dlssnr-amd"),
        "foveated" => low.contains("cheeky"),
        _ => false,
    }
}

/// The DLSS hooks ReShade loaded in this session that the route did not.
pub fn foreign_hooks(loaded: &[String], route: &str) -> Vec<String> {
    crate::dedup(
        loaded.iter().filter(|n| HOOK_WORDS.search(n).is_some() && !route_owns(n, route)).cloned().collect(),
    )
}

// Verdicts that only say "we cannot see from here". A second hook in the
// frame is a better answer than any of them, so it replaces them.
const CANNOT_SEE: &[&str] = &[
    "Add-ons loaded",
    "Inconclusive",
    "Loaded and set up",
    "Set up correctly, but not switched on",
    // 2.0.7: the bridge's own log counted frames and nothing more
    "The bridge delivered at least",
];

/// Put a second DLSS hook into the verdict, not only under it.
pub fn name_foreign_hooks(rep: &mut Report, foreign: &[String]) {
    if foreign.is_empty() || rep.verdict.is_empty() {
        return;
    }
    let names = foreign.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if rep.verdict.starts_with("Working") {
        // Frames came through with it loaded; it did not stop the pass.
        for f in rep.findings.iter_mut() {
            if f.level == BAD
                && (f.title.starts_with("Another DLSS hook was loaded")
                    || f.title.starts_with("Another DLSS tool's add-on"))
            {
                f.level = WARN.into();
            }
        }
        return;
    }
    let cannot = CANNOT_SEE.iter().any(|c| rep.verdict.starts_with(c));
    if cannot && foreign.iter().all(|n| n.contains("DX11 Bridge")) {
        // The bridge route's own add-on under its 1.0.x name: every ReShade
        // route now moves it aside on install, so that is the step (#439).
        rep.verdict = format!(
            "An older bridge add-on was loaded beside ours ({names}, dlss5-dx11-bridge.addon64) - install again and it is moved aside."
        );
    } else if cannot {
        rep.verdict = format!(
            "Another DLSS hook was loaded beside ours ({names}) - move it out of the game folder and test with ours alone."
        );
    } else {
        rep.verdict = format!(
            "{} Another DLSS hook was loaded beside ours too ({names}) - test without it.",
            crate::rstrip(&rep.verdict)
        );
    }
}

/// The game's top folder: Unreal runs from <Project>\Binaries\Win64 and
/// keeps Streamline under <root>\Engine\Plugins (Hogwarts Legacy).
pub fn game_root(install_dir: &str) -> String {
    use dlss5_core::py::path as pp;
    let up = pp::parent(install_dir);
    if dlss5_core::pe::UNREAL_BIN.contains(&pp::name(install_dir).to_lowercase().as_str())
        && pp::name(&up).to_lowercase() == "binaries"
    {
        return pp::parent(&pp::parent(&up));
    }
    install_dir.to_string()
}

/// A DLSS 5 route stacked on the game's own DLSS 5, or beside
/// CheekyFoveatedDLSS with its own NR on: said in the verdict, as a second
/// hook is (#250). The game's own runtime is loaded even with its switch
/// off, and GITC-Uplift and DFC stopped while it was (GITC-Uplift #14).
/// Where the game does not offer DLSS 5 on the card the mod is the way, so
/// the verdict offers both and a working one only gains a finding.
pub fn name_stacked_nr(rep: &mut Report, install_dir: &str) {
    use dlss5_core::pe;
    if rep.verdict.starts_with("Nothing is installed") {
        return;
    }
    let built = dlss5_dlss::built_in_nr(install_dir, &game_root(install_dir), None).unwrap_or_default();
    let cannot = |v: &str| v.is_empty() || CANNOT_SEE.iter().any(|c| v.starts_with(c));
    if !built.is_empty() {
        rep.add(
            WARN,
            &format!("This game has DLSS 5 built in: {}", built.iter().take(2).cloned().collect::<Vec<_>>().join(", ")),
            "Its own runtime loads even with the game's switch off, and \
some mods stop while it is loaded. Turn on Neural Rendering in \
the game's graphics settings and uninstall the mod; where the \
game does not offer it on this card, keep the mod and the \
game's own switched off.",
        );
        if cannot(&rep.verdict) {
            rep.verdict = "This game has DLSS 5 built in and a mod is installed on top - turn on Neural Rendering in the game's graphics settings and uninstall the mod, or keep the mod with the game's own switched off.".into();
        } else if !rep.verdict.starts_with("Working") {
            rep.verdict = format!(
                "{} This game has DLSS 5 built in - turn it on in the game's graphics settings instead.",
                crate::rstrip(&rep.verdict)
            );
        }
    }
    let dir = std::path::Path::new(install_dir);
    if rep.route == "foveated" {
        // CheekyFoveatedDLSS is this install: its NR is the route's own
        return;
    }
    let warn = pe::cheeky_warning(dir);
    if warn.is_empty() {
        return;
    }
    rep.add(WARN, "CheekyFoveatedDLSS shares this folder.", &warn);
    if pe::cheeky_nr(dir) != "on" {
        return;
    }
    if cannot(&rep.verdict) {
        rep.verdict = format!(
            "CheekyFoveatedDLSS's own NR is on beside ours - two NR passes on one frame; switch one off (F8 in the game, or NrEnabled=0 in {}).",
            pe::CHEEKY_INI
        );
    } else {
        rep.verdict = format!(
            "{} CheekyFoveatedDLSS's own NR is on as well - two NR passes; test with one of them.",
            crate::rstrip(&rep.verdict)
        );
    }
}

/// The no-log guesses at why ReShade never loaded: a probe heartbeat - itself
/// a ReShade add-on - proves every one of them wrong.
const PROBE_DISPROVES: [&str; 3] = ["If you DID start it, it launches something other than", "Or the game ", "Or the app "];

/// What the in-game probe saw in the last launch, as findings (process.py
/// _probe_findings). dlss5-probe.json is the only witness of whether the game
/// presented frames through ReShade and whether the feed technique ran. A
/// file from before the install, or from a launch older than the one
/// ReShade.log ends with, says nothing. Findings only: the verdict stays the
/// logs', and no file is no evidence - except a "not started" verdict, which
/// the heartbeat itself disproves.
pub fn probe_findings(rep: &mut Report, install_dir: &str) {
    use dlss5_probe as pr;
    if crate::evidence::manifest_file(install_dir).is_none() {
        return;
    }
    let Some(d) = pr::read(install_dir, Some(installed_at(install_dir)), None) else { return };
    let started = d.get("started_utc").and_then(Value::as_str).and_then(pr::utc);
    let at = match started {
        Some(f) => J::Float(f),
        None => J::Null,
    };
    if sighting_is_older_than_the_last_launch(install_dir, &at) {
        return;
    }
    // A heartbeat from after the install proves the game started with
    // ReShade in it: the "not started" lines and the no-log guesses go, and
    // the verdict that said so is reprinted (#171).
    if rep.never_ran {
        rep.findings = crate::model::drop_never_ran(&rep.findings)
            .into_iter()
            .filter(|f| !PROBE_DISPROVES.iter().any(|p| f.title.starts_with(p)))
            .collect();
        rep.never_ran = false;
        rep.ran = true;
        if rep.verdict.starts_with("Not started since the install") || rep.verdict.starts_with("Nothing to read yet") {
            rep.verdict = "Started since the install - the in-game probe saw ReShade in the game; what it saw is below.".into();
        }
    }
    let st = pr::state(&d, &rep.route, None, pr::STALE_S);
    let n = d.get("presents").and_then(Value::as_i64).unwrap_or(0);
    let feeds = pr::feed_techniques(&d);
    match st {
        "no-frames" if d.get("reason").and_then(Value::as_str) == Some("shutdown") => rep.add(
            BAD,
            "The game never presented a frame through ReShade.",
            "The in-game probe loaded with ReShade and counted no frame: ReShade was in the process, but the game \
drew nothing through it - it closed in a launcher or the first menu, or it draws on a swap chain ReShade never saw. \
Play past the menus, then press 'did it work?' again.",
        ),
        // No shutdown record: the game may still be loading (Pending is not
        // missing) - "never" is only for a launch that ended.
        "no-frames" => rep.add(
            INFO,
            "The game has not presented a frame through ReShade yet.",
            "The in-game probe loaded with ReShade and has counted no frame so far - the game may still be \
loading, or it waits in a launcher. Play past the menus, then press 'did it work?' again.",
        ),
        "frames-no-feed" => {
            let first = if feeds.is_empty() {
                "No DLSS5_Feed technique was enabled in ReShade's list. "
            } else {
                "Effects were off for the whole launch (ReShade's effect toggle key). "
            };
            rep.add(
                WARN,
                &format!("ReShade drew {n} frames, but the DLSS 5 feed technique did not run."),
                &format!(
                    "{first}Open ReShade's overlay, tick DLSS5_Feed on the Home page, and make sure effects are on."
                ),
            );
        }
        "drawing" => {
            let ran = if feeds.is_empty() {
                String::new()
            } else {
                format!(" and ran {}", feeds.iter().take(3).cloned().collect::<Vec<_>>().join(", "))
            };
            rep.add(
                OK,
                &format!("ReShade drew {n} frames{ran}."),
                "Seen by the in-game probe. Whether DLSS 5 itself made the picture is what the logs above say.",
            );
        }
        _ => {}
    }
    if pr::vram_tight(&d) {
        // Only offer 'work area' where the game's settings show it:
        // OptiScaler, and the feeder on its 64-bit D3D11 path.
        let work = rep.route == "optiscaler"
            || (rep.route == "feeder" && crate::chain::feed_dial(&crate::evidence::manifest(install_dir)) == "control");
        rep.add(
            WARN,
            &format!("{} - near the VRAM limit.", pr::vram_line(&d)),
            &format!(
                "Above 90 % of the video memory the driver gives the game, frames stall or the game crashes. {}",
                if work { "A lower 'work area' or another route may help." } else { "Another route may help." }
            ),
        );
    }
    if let Some((worked, note)) = pr::user_answer(Some(&d)) {
        let title = format!("In the game you answered: {}", if worked { "it works." } else { "it does not work." });
        let detail = if note.is_empty() { String::new() } else { format!("Your note: \"{note}\"") };
        rep.add(if worked { OK } else { BAD }, &title, &detail);
    }
}
