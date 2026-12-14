//! core/autopilot.py: install, watch the game start, and try the next route
//! when nothing loaded. One pass is
//!
//! ```text
//! install the route, start the game (or ask, when this tool may not),
//! wait for the process and let it settle, read its module list
//! ```
//!
//! and the module list decides. It does NOT decide whether the picture is
//! better, start a game with anti-cheat or a launcher executable, or keep
//! going forever: three routes, then it stops and says so.
//!
//! Everything that touches the world is a `Hooks` method or a `World`
//! method, so the diff hands in its own; nothing here launches a game.
#![allow(clippy::result_large_err)]

use std::path::Path;

use dlss5_core::log;
use dlss5_core::pe;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::py::path as pp;
use dlss5_games::games::Game;
use dlss5_installbase::{HOST_DIR, RECORD_LOST_HEAD, VULKAN_LAYER};
use dlss5_installer::{Options, Report};
use dlss5_watch::{self as watch, Sighting, Sys};
use serde_json::Value;

// Three, and the first one is the route the tool recommended. A fourth try
// has never rescued a game in the corpus, and every attempt costs a
// download, an install and a launch of somebody's game.
pub const MAX_ATTEMPTS: usize = 3;

// How long to wait for the game to appear before giving up on this pass.
// A cold start off a hard disk with a launcher in front of it is slow.
pub const START_SECONDS: f64 = 300.0;

// After the module list says ours is in, how long the in-game probe is
// given to say whether ReShade drew anything (it writes its heartbeat once
// a second from the first present). "Loaded" is not "drawing" (#252's class).
pub const PROBE_SECONDS: f64 = 20.0;
// The probe's states that mean this route did not reach the picture.
pub const NOT_DRAWING: [&str; 2] = ["no-frames", "frames-no-feed"];
// A "not drawing" at the end of the window is pending, not missing (the
// heartbeat starts at load with presents 0; a launcher, Denuvo or a first
// compile outlast the window). It decides only on the game's own shutdown
// heartbeat ("no-frames") or this many frames after the effects loaded
// ("frames-no-feed").
pub const DECISIVE_PRESENTS: i64 = 120;

// And how long to wait for it to close again before the next route. The
// installer cannot replace a DLL the running game has mapped in.
pub const CLOSE_SECONDS: f64 = 600.0;

/// One route, from install to what the process had loaded.
#[derive(Clone, Debug, Default)]
pub struct Attempt {
    pub route: String,
    pub installed: bool,
    pub started: bool,
    pub ours: Vec<String>,
    pub missing: Vec<String>,
    pub elsewhere: Vec<String>,
    /// advice about the launch, never a reason
    pub note: String,
    /// why this attempt could not answer
    pub why: String,
    /// installed, but nothing could record it
    pub no_record: bool,
    /// the in-game probe's word on this launch: "drawing", one of
    /// NOT_DRAWING, or "" when it said nothing
    pub drawing: String,
}

impl Attempt {
    /// Our files in the process, and none of them shadowed: a name loaded
    /// from somewhere else while ours sits beside the game is the exact
    /// fault this pass exists to find.
    pub fn loaded(&self) -> bool {
        !self.ours.is_empty() && self.elsewhere.is_empty() && !NOT_DRAWING.contains(&self.drawing.as_str())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub attempts: Vec<Attempt>,
    pub route: String,
    pub ok: bool,
    pub stopped: String,
    /// the route this pass installed and kept
    pub installed: String,
    /// what the folder's own record says is in it
    pub left: String,
}

impl Outcome {
    /// Whatever the last attempt had to say about starting the game.
    pub fn note(&self) -> String {
        self.attempts.last().map(|a| a.note.clone()).unwrap_or_default()
    }

    pub fn tried(&self) -> Vec<String> {
        self.attempts.iter().map(|a| a.route.clone()).collect()
    }
}

/// The machine as autopilot reads it: the process table and clock
/// (watch::Sys), whether this tool runs elevated, whether a ReShade layer
/// is on the machine's own list, where sightings are kept, and the launch.
pub trait World {
    fn sys(&self) -> &dyn Sys;
    fn elevated(&self) -> bool;
    fn reaches_elevated(&self, x64: bool) -> PyResult<bool>;
    /// watch.RECORD
    fn record(&self) -> std::path::PathBuf;
    /// child.popen([exe] + args, cwd=..., close_fds=True)
    fn popen(&self, argv: &[String], cwd: &str) -> PyResult<()>;
}

/// This machine: nothing in the diff uses it.
pub struct Live;

impl World for Live {
    fn sys(&self) -> &dyn Sys {
        &watch::Live
    }
    fn elevated(&self) -> bool {
        dlss5_wincrash::elevated()
    }
    fn reaches_elevated(&self, x64: bool) -> PyResult<bool> {
        dlss5_vulkan::Vulkan::default().reaches_elevated(x64)
    }
    fn record(&self) -> std::path::PathBuf {
        watch::record_path()
    }
    fn popen(&self, argv: &[String], cwd: &str) -> PyResult<()> {
        let opts = dlss5_child::Opts { cwd: Some(cwd.to_string()), ..Default::default() };
        dlss5_child::popen(argv, &opts).map(|_| ())
    }
}

/// Everything here that touches the world, so a test can hand in its own.
/// The defaults are `default_*` below.
pub trait Hooks {
    fn install(&self, game: &Game, opt: &Options) -> PyResult<Report>;
    /// Route by route, because half of Options is route-specific.
    fn options(&self, opt: &Options, route: &str) -> PyResult<Options> {
        let mut o = opt.clone();
        o.path = route.to_string();
        Ok(o)
    }
    fn wait(&self, root: &str, ours: &Value, exe: &str, seconds: f64, tick: &mut dyn FnMut() -> bool) -> PyResult<Vec<Sighting>>;
    fn start(&self, game: &Game) -> (bool, String);
    fn log(&self, text: &str, kind: &str);
    fn stop(&self) -> bool;
    fn seconds(&self) -> f64 {
        START_SECONDS
    }
    fn closed(&self, folder: &str, exe: &str) -> bool;
    /// The probe's heartbeat for a launch that started at or after `since`.
    fn probe(&self, folder: &str, since: f64) -> PyResult<Option<serde_json::Map<String, Value>>> {
        Ok(dlss5_probe::read(folder, Some(since), None))
    }
    fn probe_seconds(&self) -> f64 {
        PROBE_SECONDS
    }
}

/// A command line's arguments the way a Windows program reads them
/// (CommandLineToArgvW): blanks separate, double quotes group, 2n
/// backslashes before a quote are n and the quote counts, 2n+1 are n and a
/// literal quote; any other backslash is itself.
pub fn split_args(text: &str) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let n = c.len();
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut have, mut quoted) = (false, false);
    let mut i = 0;
    while i < n {
        let ch = c[i];
        if ch == '\\' {
            let mut j = i;
            while j < n && c[j] == '\\' {
                j += 1;
            }
            if j < n && c[j] == '"' {
                cur.push_str(&"\\".repeat((j - i) / 2));
                if (j - i) % 2 == 1 {
                    cur.push('"');
                    i = j + 1;
                } else {
                    i = j;
                }
                have = true;
                continue;
            }
            cur.extend(&c[i..j]);
            have = true;
            i = j;
            continue;
        }
        if ch == '"' {
            quoted = !quoted;
            have = true;
        } else if (ch == ' ' || ch == '\t') && !quoted {
            if have {
                out.push(std::mem::take(&mut cur));
                have = false;
            }
        } else {
            cur.push(ch);
            have = true;
        }
        i += 1;
    }
    if have {
        out.push(cur);
    }
    out
}

/// The game as community reads it.
fn cgame(g: &Game) -> dlss5_dlss::community::Game {
    dlss5_dlss::community::Game { exe: g.exe.clone(), name: Some(g.name.py_str()), api: g.api.as_str().map(String::from) }
}

/// The routes to try, in order, starting with the recommended one. Only
/// routes this game is actually offered (#148); what other people's
/// results say goes second.
pub fn plan(first: &str, offer: Option<&[String]>, data: Option<&J>, game: Option<&Game>, limit: i64, klass: &str, driver: &str) -> Vec<String> {
    let offer_v: Vec<String> = offer.map(|o| o.to_vec()).unwrap_or_default();
    // The amd route is offered on a Radeon only, where none of the NVIDIA
    // routes can run: it is the whole plan, whatever else a list holds.
    if offer_v.iter().any(|x| x == dlss5_dlss::AMD) {
        return vec![dlss5_dlss::AMD.to_string()];
    }
    let in_offer = if offer_v.is_empty() { true } else { offer_v.iter().any(|x| x == first) };
    let out: Vec<String> = if !first.is_empty() && in_offer { vec![first.to_string()] } else { vec![] };
    // A route offered but never recommended (GITC-Uplift) is tried only
    // when it is the person's own choice.
    let mut rest: Vec<String> = offer_v
        .iter()
        .filter(|n| !out.contains(n) && !dlss5_dlss::NEVER_AUTO.contains(&n.as_str()))
        .cloned()
        .collect();
    if let (Some(d), Some(g)) = (data, game) {
        // every remaining route in the order the shared results put them in
        if let Ok(r) = dlss5_dlss::community::rank_routes(d, &cgame(g), Some(&rest), klass, driver) {
            rest = r.into_iter().map(|(n, _)| n).collect();
        }
    }
    let mut all = out;
    all.extend(rest);
    all.truncate(limit.max(1) as usize);
    all
}

/// (route, why it is in that place) for a plan, for the log to print.
pub fn plan_reasons(offer: &[String], data: Option<&J>, game: Option<&Game>, klass: &str, driver: &str) -> Vec<(String, String)> {
    let (Some(d), Some(g)) = (data, game) else {
        return offer.iter().map(|n| (n.clone(), String::new())).collect();
    };
    let said = dlss5_dlss::community::rank_routes(d, &cgame(g), Some(offer), klass, driver).unwrap_or_default();
    offer
        .iter()
        .map(|n| {
            // dict(...): the last pair for a name wins
            let why = said.iter().rev().find(|(x, _)| x == n).map(|(_, w)| w.clone()).unwrap_or_default();
            (n.clone(), why)
        })
        .collect()
}

/// Does the install in this game's folder reach it as a Vulkan layer? Read
/// from the install record; anything unreadable answers False.
fn through_user_layer(game: &Game) -> bool {
    let r = (|| -> PyResult<bool> {
        let man = dlss5_installer::previous_manifest(&game.install_dir())?.unwrap_or(J::Dict(Default::default()));
        let man = if man.truthy() { man } else { J::Dict(Default::default()) };
        Ok(pyjson::py_eq(&pyjson::jget(&man, "proxy")?.cloned().unwrap_or(J::Null), &J::s(VULKAN_LAYER)))
    })();
    r.unwrap_or(false)
}

/// Is a ReShade layer this game can load on the machine's own list? False
/// when it cannot be read - the refusal it guards is the safe answer.
fn layer_reaches_elevated(w: &dyn World, game: &Game) -> bool {
    let b = &game.bitness;
    let is = |n: i64| pyjson::py_eq(b, &J::Int(dlss5_core::py::int::PyInt::from_i64(n)));
    (is(32) || is(64)) && w.reaches_elevated(is(64)).unwrap_or(false)
}

fn name_of(p: &str) -> String {
    pp::name(&pp::pathlib_str(p))
}

/// Whether this tool may start the game itself, and why not when it may
/// not. `check_running` asks the process table as well (#8, #18, #32).
pub fn may_start(w: &dyn World, game: &Game, check_running: bool) -> (bool, String) {
    let Some(exe) = game.exe.clone() else {
        return (false, "this game has no executable picked".into());
    };
    // A folder that cannot be read is a refusal, not a pass: one button
    // press against a ban.
    let found = dlss5_anticheat::detect(Path::new(&game.install_dir()), Path::new(&game.folder));
    if found.present() {
        let ev: Vec<String> = found.evidence.iter().take(2).cloned().collect();
        return (
            false,
            format!(
                "{} is in this folder ({}) - an anti-cheat can read a game started by another program as \
tampering, so start it yourself the way you always do",
                found.summary(),
                ev.join(", ")
            ),
        );
    }
    // Starting a second copy of a running game is never what was meant. Our
    // own 64-bit helper in host64 outlives the game by a few seconds and is
    // never the game (gate 1.9.1); a launcher in the folder starting the
    // real one is still this game running (#191).
    if check_running {
        let want = name_of(&exe).to_lowercase();
        let host = pp::pjoin(&game.install_dir(), HOST_DIR).to_lowercase();
        let is_the_game = |p: &watch::Proc| -> bool {
            let path = p.path.to_lowercase();
            if path.is_empty() || path.starts_with(&host) {
                return false;
            }
            if pp::basename(&path) == want {
                return true;
            }
            pe::looks_like_game(&dlss5_core::py::norm(&p.path))
        };
        let running: Vec<watch::Proc> =
            watch::from_folder(w.sys(), &game.install_dir(), None, &exe).into_iter().filter(|p| is_the_game(p)).collect();
        if let Some(p) = running.first() {
            return (false, format!("{} is already running - switch to it rather than starting a second copy", p.name));
        }
    }
    if pe::launcher_like(&dlss5_core::py::norm(&exe)) {
        return (
            false,
            format!("{} is a launcher, not the game - starting it would start the wrong thing", name_of(&exe)),
        );
    }
    // A program this tool starts inherits its token: elevated, the game gets
    // none of the per-user Vulkan layers ReShade's is among (#400, #348) -
    // unless the layer is on the machine's list as well (#562).
    if through_user_layer(game) && w.elevated() && !layer_reaches_elevated(w, game) {
        return (
            false,
            "this tool is running as administrator, and a game it starts would be too - the Vulkan loader \
gives an elevated game none of the per-user layers ReShade needs on this route. Install again from \
here to put the layer where an elevated game looks, or start the game yourself the way you always do"
                .into(),
        );
    }
    let src = if game.source.truthy() { pyjson::py_str(&game.source) } else { String::new() };
    let low = src.to_lowercase();
    if !src.is_empty() && low != "manual" && low != "emulator" {
        return (
            true,
            format!(
                "{src} game: it starts from the executable here, but if {src} wants to own the launch, \
start it there instead - the watching is the same either way"
            ),
        );
    }
    (true, String::new())
}

/// Start the game. (started, what to say about it.)
pub fn start(w: &dyn World, game: &Game) -> (bool, String) {
    let (ok, why) = may_start(w, game, true);
    if !ok {
        return (false, why);
    }
    let exe = pp::pathlib_str(game.exe.as_deref().unwrap_or(""));
    // with the arguments set for this game (request #15)
    let mut argv = vec![exe.clone()];
    argv.extend(split_args(&dlss5_prefs::launch_args(&game.install_dir()).unwrap_or_default()));
    match w.popen(&argv, &pp::parent(&exe)) {
        Ok(()) => (true, why),
        Err(e) => {
            // a store stub, a permission
            let n = pp::name(&exe);
            log::write(&format!("autopilot: could not start {n}: {}", e.msg), "warn");
            (false, format!("{n} would not start ({}) - start it the way you normally do", e.msg))
        }
    }
}

fn files(root: &str) -> PyResult<(Vec<J>, String)> {
    // FIXED (autopilot-record, #69's class): a record that is not a dict
    // raised AttributeError out of run(), "files": 5 TypeError, and a
    // string or dict there was read as its letters/keys. Not a dict is no
    // record; only a list's text entries are file names.
    let man = dlss5_installer::previous_manifest(root)?.unwrap_or(J::Null);
    let man = if matches!(man, J::Dict(_)) { man } else { J::Dict(Default::default()) };
    let f = match pyjson::jget(&man, "files")?.cloned() {
        Some(J::List(l)) => l.into_iter().filter(|x| matches!(x, J::Str(_))).collect(),
        _ => vec![],
    };
    let exe = match pyjson::jget(&man, "exe")? {
        Some(v) if v.truthy() => pyjson::py_str(v),
        _ => String::new(),
    };
    Ok((f, exe))
}

/// One route: install it, get the game up, read what it loaded.
pub fn attempt(w: &dyn World, game: &Game, opt: &Options, route: &str, hooks: &dyn Hooks) -> PyResult<Attempt> {
    let mut a = Attempt { route: route.into(), ..Default::default() };
    hooks.log(&format!("> {route}: installing"), "head");
    let r = hooks.options(opt, route).and_then(|o| hooks.install(game, &o));
    match r {
        Ok(rep) => {
            a.installed = true;
            if let Some(why) = rep.warnings.iter().find(|x| x.starts_with(RECORD_LOST_HEAD)) {
                // The next route would take these files for the game's own
                // and back them up; the message says how to undo it by hand.
                a.no_record = true;
                a.why = why.clone();
                hooks.log(&format!("  {route}: {}", a.why), "warn");
                return Ok(a);
            }
        }
        Err(e) => {
            // An install that stops is this route's answer, not the pass's.
            // The cause, not the first line (gate 2.0.7).
            a.why = dlss5_installer::cause_of(&e.msg, &e.cls);
            hooks.log(&format!("  {route}: the install stopped - {}", a.why), "warn");
            log::write(&format!("autopilot: {route} install failed: {}", e.msg), "warn");
            return Ok(a);
        }
    }
    let root = game.install_dir();
    let (ours, exe) = files(&root)?;
    let since = w.sys().time();
    let (started, note) = hooks.start(game);
    a.note = note.clone();
    if started {
        let Some(gexe) = game.exe.as_deref() else {
            return Err(PyErr::new("TypeError", "expected str, bytes or os.PathLike object, not NoneType"));
        };
        hooks.log(&format!("  started {} - watching", name_of(gexe)), "");
    } else if !note.is_empty() {
        // the reason the tool did not start it stands on its own (gate 1.9.1)
        hooks.log(&format!("  {note}"), "warn");
    } else {
        hooks.log("  start the game now - watching for it", "warn");
    }
    let ours_v = pyjson::to_serde(&J::List(ours.clone()));
    let seen = hooks.wait(&root, &ours_v, &exe, hooks.seconds(), &mut || !hooks.stop())?;
    if seen.is_empty() {
        a.why = "the game was never seen running".into();
        return Ok(a);
    }
    a.started = true;
    // seen[0] is the game; the rest are its children and our own helpers.
    let s = &seen[0];
    a.ours = s.ours.clone();
    a.missing = s.missing.clone();
    a.elsewhere = s.elsewhere.clone();
    let others: Vec<String> = seen[1..].iter().map(|p| p.proc.name.clone()).collect();
    if !others.is_empty() {
        hooks.log(&format!("  (also running from this folder: {})", others.iter().take(3).cloned().collect::<Vec<_>>().join(", ")), "");
    }
    // The report reads the module list back through watch.last_sighting().
    if let Err(e) = watch::remember(&root, s, w.sys().time(), &w.record()) {
        log::exception("recording what the game had loaded", &e);
    }
    if !a.ours.is_empty() && a.elsewhere.is_empty() {
        a.drawing = drawing(w, &root, route, &ours, since, hooks, Some(s.proc.pid as i64)).to_string();
    }
    Ok(a)
}

/// What the in-game probe says about this launch: "drawing", one of
/// NOT_DRAWING, or "" when it says nothing. Asked only where this install
/// put the probe add-on in; only "drawing" or the game's own shutdown ends
/// the wait early, and a "not drawing" counts only when decisive
/// (DECISIVE_PRESENTS): a game still loading is unknown, not failed.
fn drawing(w: &dyn World, root: &str, route: &str, ours: &[J], since: f64, hooks: &dyn Hooks, pid: Option<i64>) -> &'static str {
    let has = ours.iter().any(|f| {
        let n = pp::basename(&pyjson::py_str(f).replace('\\', "/")).to_lowercase();
        n == dlss5_probe::ADDON64 || n == dlss5_probe::ADDON32
    });
    if !has {
        return "";
    }
    let sys = w.sys();
    let end = sys.monotonic() + hooks.probe_seconds().max(0.0);
    let count = |v: Option<&serde_json::Value>| v.and_then(serde_json::Value::as_i64).filter(|x| *x >= 0).unwrap_or(0);
    let mut loaded_at: Option<i64> = None;
    let (mut st, mut presents, mut own_end): (&'static str, i64, bool);
    loop {
        let d = hooks.probe(root, since).unwrap_or(None).filter(|m| !m.is_empty());
        st = match &d {
            Some(m) => dlss5_probe::state(m, route, None, dlss5_probe::STALE_S),
            None => "",
        };
        if st == "drawing" {
            hooks.log(&format!("  {route}: the in-game probe sees frames drawn through it"), "ok");
            return "drawing";
        }
        presents = d.as_ref().map(|m| count(m.get("presents"))).unwrap_or(0);
        let loaded = d.as_ref().map(|m| count(m.get("techniques_total")) > 0).unwrap_or(false);
        if st == "frames-no-feed" && loaded {
            loaded_at = Some(loaded_at.unwrap_or(presents));
        } else {
            loaded_at = None;
        }
        own_end = match (&d, pid) {
            (Some(m), Some(p)) => {
                m.get("reason").and_then(serde_json::Value::as_str) == Some("shutdown")
                    && m.get("pid").and_then(serde_json::Value::as_i64) == Some(p)
            }
            _ => false,
        };
        if own_end || sys.monotonic() >= end || hooks.stop() {
            break;
        }
        sys.sleep(1.0);
    }
    if st == "no-frames" && own_end {
        return "no-frames";
    }
    if st == "frames-no-feed" && loaded_at.is_some_and(|l| presents - l >= DECISIVE_PRESENTS) {
        return "frames-no-feed";
    }
    if NOT_DRAWING.contains(&st) {
        hooks.log(&format!("  {route}: the game has not drawn through ReShade yet (still loading?) - not counted as a failure"), "");
    }
    ""
}

/// The person's own answer in the probe's overlay tab for a launch after
/// the current install, or None; a "works" records the versions that
/// worked (installer.remember_working), like "did it work?" yes.
pub fn probe_verdict(game: &Game) -> Option<(bool, String)> {
    let root = game.install_dir();
    let since = dlss5_core::py::os::mtime(Path::new(&pp::pjoin(&root, dlss5_installbase::MANIFEST))).ok()?;
    let ans = dlss5_probe::user_answer(dlss5_probe::read(&root, Some(since), None).as_ref());
    if let Some((true, _)) = &ans {
        dlss5_installer::remember_working(&root, "probe");
    }
    ans
}

/// The executable to wait for: the record's, or the game's own.
fn exe_name(game: &Game, root: &str) -> PyResult<String> {
    let name = files(root)?.1;
    if !name.is_empty() {
        return Ok(name);
    }
    Ok(game.exe.as_deref().map(name_of).unwrap_or_default())
}

/// Wait for the game to exit. True when it is gone.
pub fn wait_closed(w: &dyn World, folder: &str, exe: &str, hooks: &dyn Hooks, seconds: f64) -> bool {
    let sys = w.sys();
    let end = sys.monotonic() + seconds.max(1.0);
    let mut said = false;
    while sys.monotonic() < end {
        if watch::from_folder(sys, folder, None, exe).is_empty() {
            return true;
        }
        if hooks.stop() {
            return false;
        }
        if !said {
            hooks.log("  close the game and this carries on with the next route", "warn");
            said = true;
        }
        sys.sleep(2.0);
    }
    watch::from_folder(sys, folder, None, exe).is_empty()
}

const STILL_RUNNING: &str = "the game is still running - the files it has open cannot be replaced while it is up";

/// Try each route in turn until the game has our files in it.
pub fn run(game: &Game, opt: &Options, routes: &[String], w: &dyn World, hooks: &dyn Hooks) -> PyResult<Outcome> {
    let mut out = Outcome::default();
    let todo: Vec<&String> = routes.iter().take(MAX_ATTEMPTS).collect();
    let mut broke = false;
    for (i, route) in todo.iter().enumerate() {
        if hooks.stop() {
            out.stopped = "you pressed stop".into();
            broke = true;
            break;
        }
        let a = attempt(w, game, opt, route, hooks)?;
        out.attempts.push(a.clone());
        if a.loaded() {
            out.ok = true;
            out.route = route.to_string();
            hooks.log(&format!("  {route}: {} loaded in the game", names(&a.ours)), "ok");
            if a.drawing == "drawing" {
                // frames drawn through this install: its versions are worth
                // going back to, like a "works" answer (loaded alone is not)
                dlss5_installer::remember_working(&game.install_dir(), "autopilot");
            }
            out.stopped = "loaded".into();
            broke = true;
            break;
        }
        if a.no_record {
            out.stopped = a.why.clone();
            broke = true;
            break;
        }
        if !a.installed {
            // This route could not be put in place. The next one is a
            // different download and a different set of files.
            if i + 1 < todo.len() {
                if a.why.contains("refused to write") || a.why.contains("is running") || a.why.contains("being used by another process") {
                    // Windows refused the file because the game has it open,
                    // and the next route writes into the same folder.
                    let root = game.install_dir();
                    if !hooks.closed(&root, &exe_name(game, &root)?) {
                        out.stopped = if hooks.stop() { "you pressed stop".into() } else { STILL_RUNNING.into() };
                        broke = true;
                        break;
                    }
                }
                continue;
            }
            out.stopped = if a.why.is_empty() { "the install did not finish".into() } else { a.why.clone() };
            broke = true;
            break;
        }
        if !a.started {
            // Why it could not answer - never the launch advice. A stop
            // arrives here as "nothing came back", so it is asked about first.
            out.stopped = if hooks.stop() {
                "you pressed stop".into()
            } else if a.why.is_empty() {
                "the game was never seen running".into()
            } else {
                a.why.clone()
            };
            broke = true;
            break; // nothing to learn from a rerun
        }
        if let Some(e) = a.elsewhere.first() {
            hooks.log(&format!("  {route}: the game loaded {e} from somewhere else, not ours"), "warn");
        } else if !a.ours.is_empty() && NOT_DRAWING.contains(&a.drawing.as_str()) {
            hooks.log(&format!("  {route}: {} loaded, but {}", names(&a.ours), not_drawn(&a.drawing)), "warn");
        } else {
            hooks.log(&format!("  {route}: the game ran and loaded none of our files"), "warn");
        }
        if i + 1 < todo.len() {
            let root = game.install_dir();
            if !hooks.closed(&root, &exe_name(game, &root)?) {
                out.stopped = if hooks.stop() { "you pressed stop".into() } else { STILL_RUNNING.into() };
                broke = true;
                break;
            }
        }
    }
    if !broke {
        out.stopped = "every route tried".into();
    }
    // What is in the folder is what the RECORD says, whatever this pass
    // managed to finish.
    out.installed = out.attempts.iter().rev().find(|a| a.installed).map(|a| a.route.clone()).unwrap_or_default();
    let left = (|| -> PyResult<String> {
        let man = dlss5_installer::previous_manifest(&game.install_dir())?.unwrap_or(J::Null);
        let man = if man.truthy() { man } else { J::Dict(Default::default()) };
        // A failed fresh install is taken back out and may leave a record
        // holding only its reason (2.0.6): that route is not an install.
        let notes = pyjson::jget(&man, "notes")?.cloned().unwrap_or(J::Null);
        let notes = if notes.truthy() { notes } else { J::List(vec![]) };
        let rolled = dlss5_dlss::pyops::contains(&notes, dlss5_net::net::ROLLED_BACK_NOTE)?;
        let p = if rolled {
            String::new()
        } else {
            match pyjson::jget(&man, "path")? {
                Some(v) if v.truthy() => pyjson::py_str(v),
                _ => String::new(),
            }
        };
        Ok(if p.is_empty() { out.installed.clone() } else { p })
    })();
    out.left = left.unwrap_or_else(|_| out.installed.clone());
    Ok(out)
}

/// The file names of what was loaded, without their paths.
pub fn names(paths: &[String]) -> String {
    let mut seen: Vec<String> = paths.iter().map(|p| pp::basename(p)).collect();
    seen.sort();
    seen.dedup();
    if seen.len() <= 3 {
        return seen.join(", ");
    }
    format!("{} and {} more", seen[..3].join(", "), seen.len() - 3)
}

// The two ends of the pass. Anything else in `stopped` is a sentence about
// this person's machine, and saying it beats any summary written in advance.
const LOADED: &str = "loaded";

fn not_drawn(st: &str) -> &'static str {
    if st == "no-frames" {
        "the in-game probe saw no frame drawn through ReShade"
    } else {
        "the in-game probe saw frames, and the DLSS 5 feed never ran"
    }
}
const EXHAUSTED: &str = "every route tried";

/// One line for the window, and for the person who has to decide.
pub fn summary(out: &Outcome) -> String {
    if out.ok {
        let last = out.attempts.last().cloned().unwrap_or_default();
        let drawn = if last.drawing == "drawing" { " and the in-game probe sees frames drawn through it" } else { "" };
        return format!(
            "The {} install is loaded in the game ({}){drawn}. Play for a few minutes, then press 'did it work?'.",
            out.route,
            names(&last.ours)
        );
    }
    let Some(last) = out.attempts.last() else {
        return "Nothing was tried.".into();
    };
    // What is in the folder NOW is the first thing the person needs.
    let where_ = if last.no_record {
        String::new() // the stopped text already says what to remove by hand
    } else if !out.installed.is_empty() {
        format!(" The {} route is what is installed in the folder now - 'uninstall' takes it back out.", out.installed)
    } else if !out.left.is_empty() {
        format!(" The folder's record says a {} install is in it - 'uninstall' takes that back out.", out.left)
    } else {
        " Nothing of ours is in the folder.".into()
    };
    if out.stopped != LOADED && out.stopped != EXHAUSTED {
        // It stopped for a reason of this machine's; that sentence is the answer.
        let said = out.stopped.trim_end_matches(['.', ' ']);
        // The launch advice belongs only where nobody managed to start it.
        let advice = if !last.started { out.note() } else { String::new() };
        return format!("Stopped: {said}.{where_}") + &if advice.is_empty() { String::new() } else { format!(" {advice}") };
    }
    let what = if !last.elsewhere.is_empty() {
        format!("the game loaded {} from another folder, so the copy beside it is never reached", names(&last.elsewhere))
    } else if !last.ours.is_empty() && NOT_DRAWING.contains(&last.drawing.as_str()) {
        format!("ours loaded, but {}", not_drawn(&last.drawing))
    } else {
        "nothing of ours ended up running in the game".into()
    };
    format!(
        "Tried {} - {what}. Use 'report a bug' in the help menu: what the game had loaded is recorded and \
goes into the report.{where_}",
        out.tried().join(", ")
    )
}

/// PyErr for a hook the diff scripts to raise.
pub fn err(cls: &str, msg: &str) -> PyErr {
    PyErr::new(cls, msg)
}


// --- launch arguments outside this tool (request #15) ----------------------
// Steam rewrites its shortcut list from memory when it exits: the list is
// written only when Steam is closed, otherwise the person gets the steps.
pub const STEAM_RUNNING: &str = "Steam is running, and it writes its shortcut list back when it closes, so nothing \
was changed. In Steam: right-click {name} in the Library > Properties > Launch options, and enter: {args}";
pub const STEAM_UNREADABLE: &str = "{file} is not a Steam shortcut list this tool can read - nothing was changed.";
pub const SHORTCUTS_BACKUP: &str = ".dlss5-autopilot-backup";
pub const VDF_MAX: usize = 4 * 1024 * 1024;
pub const VDF_DEPTH: usize = 32;

// A game Steam itself owns keeps its launch options in the account's
// localconfig.vdf (UserLocalConfigStore > Software > Valve > Steam > apps >
// <appid> > LaunchOptions); the shortcut list made a second, non-Steam copy.
// Text Steam also writes: changed in place, one value replaced or one line
// added, only in a shape this reader knows.
pub const LOCALCONFIG: &str = "localconfig.vdf";
pub const LOCALCONFIG_MAX: usize = 64 * 1024 * 1024;
pub const STEAM_RUNNING_OWN: &str = "Steam is running, and it writes its settings back when it closes, so nothing \
was changed. In Steam: right-click {name} in the Library > Properties > Launch options, and enter: {args}";
pub const STEAM_CONFIG_UNREADABLE: &str = "{file} is not a Steam settings file this tool can read - nothing was \
changed. In Steam: right-click {name} in the Library > Properties > Launch options, and enter: {args}";
pub const STEAM_NO_APP: &str = "This Steam account has no settings for {name} yet, so nothing was changed. In \
Steam: right-click {name} in the Library > Properties > Launch options, and enter: {args}";
pub const STEAM_NO_ARGS: &str = "No launch arguments are set for {name} here, so its launch options in Steam were \
left as they are.";
const KV_PATH: [&str; 5] = ["userlocalconfigstore", "software", "valve", "steam", "apps"];

/// One text key-value: key, the value token's byte span, children or None.
#[derive(Debug)]
pub struct Kv {
    pub key: String,
    pub span: (usize, usize),
    pub kids: Option<Vec<Kv>>,
}

fn kv_unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(&n) = it.peek() {
                it.next();
                match n {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    _ => {
                        out.push(c);
                        out.push(n);
                    }
                }
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn kv_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Steam's text key-values, or None for anything else (unquoted words,
/// #include, conditionals, unbalanced braces, past VDF_DEPTH).
pub fn kv_tree(text: &str) -> Option<Vec<Kv>> {
    let b = text.as_bytes();
    let n = b.len();
    let mut toks: Vec<(u8, usize, usize)> = vec![];
    let mut i = 0;
    while i < n {
        let c = b[i];
        if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        } else if c == b'/' && b.get(i + 1) == Some(&b'/') {
            i = b[i..].iter().position(|x| *x == b'\n').map(|p| i + p).unwrap_or(n);
        } else if c == b'{' || c == b'}' {
            toks.push((c, i, i + 1));
            i += 1;
        } else if c == b'"' {
            let mut j = i + 1;
            while j < n && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            if j >= n {
                return None;
            }
            toks.push((b'"', i, j + 1));
            i = j + 1;
        } else {
            return None;
        }
    }
    fn block(text: &str, toks: &[(u8, usize, usize)], pos: &mut usize, depth: usize, top: bool) -> Option<Vec<Kv>> {
        if depth > VDF_DEPTH {
            return None;
        }
        let mut out = vec![];
        while *pos < toks.len() {
            let (kind, s, e) = toks[*pos];
            if kind == b'}' {
                return if top { None } else { Some(out) };
            }
            if kind != b'"' || *pos + 1 >= toks.len() {
                return None;
            }
            let key = kv_unescape(&text[s + 1..e - 1]);
            let (vk, vs, ve) = toks[*pos + 1];
            *pos += 2;
            if vk == b'"' {
                out.push(Kv { key, span: (vs, ve), kids: None });
            } else if vk == b'{' {
                let kids = block(text, toks, pos, depth + 1, false)?;
                if *pos >= toks.len() || toks[*pos].0 != b'}' {
                    return None;
                }
                out.push(Kv { key, span: (vs, toks[*pos].2), kids: Some(kids) });
                *pos += 1;
            } else {
                return None;
            }
        }
        if top {
            Some(out)
        } else {
            None
        }
    }
    let mut pos = 0;
    block(text, &toks, &mut pos, 0, true)
}

/// The one child named `key` (ASCII case ignored): Ok(None) when none,
/// Err(()) when several.
fn kv_one<'a>(nodes: &'a [Kv], key: &str) -> Result<Option<&'a Kv>, ()> {
    let got: Vec<&Kv> = nodes.iter().filter(|x| x.key.eq_ignore_ascii_case(key)).collect();
    match got.len() {
        0 => Ok(None),
        1 => Ok(Some(got[0])),
        _ => Err(()),
    }
}

/// Set a Steam-owned game's Launch options in one account's
/// localconfig.vdf. (written, what to say.) The caller has checked that
/// Steam is closed and that `args` is not empty.
pub fn steam_launch_options(vdf: &str, appid: &str, args: &str, name: &str) -> (bool, String) {
    let fill = |t: &str| t.replace("{file}", vdf).replace("{name}", name).replace("{args}", args);
    let unreadable = (false, fill(STEAM_CONFIG_UNREADABLE));
    let no_app = (false, fill(STEAM_NO_APP));
    let path = Path::new(vdf);
    if !path.is_file() {
        return no_app;
    }
    let Ok(raw) = std::fs::read(path) else { return unreadable };
    if raw.len() > LOCALCONFIG_MAX {
        return unreadable;
    }
    let Ok(text) = std::str::from_utf8(&raw) else { return unreadable };
    let Some(nodes) = kv_tree(text) else { return unreadable };
    if nodes.len() != 1 {
        return unreadable;
    }
    let mut node = &nodes[0];
    if !node.key.eq_ignore_ascii_case(KV_PATH[0]) || node.kids.is_none() {
        return unreadable;
    }
    for key in &KV_PATH[1..] {
        match kv_one(node.kids.as_deref().unwrap_or(&[]), key) {
            Ok(None) => return no_app, // a new account has no settings for any game yet
            Err(()) => return unreadable,
            Ok(Some(x)) if x.kids.is_some() => node = x,
            Ok(Some(_)) => return unreadable,
        }
    }
    let app: Vec<&Kv> = node.kids.as_deref().unwrap_or(&[]).iter().filter(|x| x.key == appid).collect();
    if app.is_empty() {
        return no_app;
    }
    if app.len() > 1 || app[0].kids.is_none() {
        return unreadable;
    }
    let app = app[0];
    let lo = match kv_one(app.kids.as_deref().unwrap_or(&[]), "launchoptions") {
        Err(()) => return unreadable,
        Ok(Some(x)) if x.kids.is_some() => return unreadable,
        Ok(x) => x,
    };
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let value = format!("\"{}\"", kv_escape(args));
    let new = if let Some(lo) = lo {
        let (s, e) = lo.span;
        if kv_unescape(&text[s + 1..e - 1]) == args {
            return (true, format!("{name}'s launch options in Steam are already: {args}"));
        }
        format!("{}{}{}", &text[..s], value, &text[e..])
    } else {
        let close = app.span.1 - 1; // the app block's "}"
        let line = text[..close].rfind('\n').map(|p| p + 1).unwrap_or(0);
        let indent = &text[line..close];
        if line == 0 || indent.chars().any(|c| c != ' ' && c != '\t') {
            return unreadable;
        }
        format!("{}{}\t\"LaunchOptions\"\t\t{}{}{}", &text[..line], indent, value, nl, &text[line..])
    };
    let write = || -> std::io::Result<()> {
        let bak = format!("{vdf}{SHORTCUTS_BACKUP}");
        if std::fs::symlink_metadata(&bak).is_err() {
            std::fs::write(&bak, &raw)?;
        }
        let tmp = format!("{vdf}.tmp");
        std::fs::write(&tmp, new.as_bytes())?;
        std::fs::rename(&tmp, vdf)
    };
    if write().is_err() {
        return (false, format!("Could not write {vdf} - nothing was changed."));
    }
    (true, format!("{name}'s launch options in Steam are now: {args}"))
}

/// One value of Steam's binary key-value file.
#[derive(Clone, Debug, PartialEq)]
pub enum Vdf {
    Map(Vec<(String, Vdf)>),
    Str(String),
    Int(i32),
}

/// Steam's binary key-value file as nested (key, value) lists, or None when
/// it is not one.
pub fn vdf_read(b: &[u8]) -> Option<Vec<(String, Vdf)>> {
    fn cstr(b: &[u8], pos: &mut usize) -> Option<String> {
        let end = *pos + b.get(*pos..)?.iter().position(|&c| c == 0)?;
        let s = std::str::from_utf8(&b[*pos..end]).ok()?.to_string();
        *pos = end + 1;
        Some(s)
    }
    fn node(b: &[u8], pos: &mut usize, depth: usize) -> Option<Vec<(String, Vdf)>> {
        if depth > VDF_DEPTH {
            return None;
        }
        let mut out = Vec::new();
        loop {
            let kind = *b.get(*pos)?;
            *pos += 1;
            if kind == 8 {
                return Some(out);
            }
            let key = cstr(b, pos)?;
            match kind {
                0 => {
                    let m = node(b, pos, depth + 1)?;
                    out.push((key, Vdf::Map(m)));
                }
                1 => {
                    let s = cstr(b, pos)?;
                    out.push((key, Vdf::Str(s)));
                }
                2 => {
                    let w = b.get(*pos..*pos + 4)?;
                    out.push((key, Vdf::Int(i32::from_le_bytes([w[0], w[1], w[2], w[3]]))));
                    *pos += 4;
                }
                _ => return None,
            }
        }
    }
    let mut pos = 0;
    let top = node(b, &mut pos, 0)?;
    (pos == b.len()).then_some(top)
}

pub fn vdf_write(nodes: &[(String, Vdf)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in nodes {
        let kind = match v {
            Vdf::Map(_) => 0u8,
            Vdf::Str(_) => 1,
            Vdf::Int(_) => 2,
        };
        out.push(kind);
        out.extend_from_slice(k.as_bytes());
        out.push(0);
        match v {
            Vdf::Map(m) => out.extend(vdf_write(m)),
            Vdf::Str(s) => {
                out.extend_from_slice(s.as_bytes());
                out.push(0);
            }
            Vdf::Int(i) => out.extend_from_slice(&i.to_le_bytes()),
        }
    }
    out.push(8);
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

/// The id Steam gives a non-Steam shortcut: crc32 of exe + name, top bit set.
pub fn shortcut_appid(exe_q: &str, name: &str) -> i32 {
    (crc32(format!("{exe_q}{name}").as_bytes()) | 0x8000_0000) as i32
}

/// Is Steam's client running for this account? (Cannot tell: yes.)
pub fn steam_running() -> bool {
    watch::procs().iter().any(|p| p.name.to_lowercase() == "steam.exe")
}

/// Every Steam account's shortcut list on this PC (userdata/<id>/config).
pub fn shortcut_files() -> Vec<String> {
    let Ok(Some(root)) = dlss5_games::games::steam_root() else {
        return vec![];
    };
    let Ok(rd) = std::fs::read_dir(pp::pjoin(&root, "userdata")) else {
        return vec![];
    };
    // An account that never added a non-Steam game has no shortcuts.vdf
    // yet; its config folder (localconfig.vdf) still says it is an account.
    let mut out: Vec<String> = rd
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && n != "0"
        })
        .map(|e| pp::pjoin(&e.path().to_string_lossy(), "config"))
        .filter(|c| {
            std::path::Path::new(&pp::pjoin(c, "shortcuts.vdf")).is_file()
                || std::path::Path::new(&pp::pjoin(c, LOCALCONFIG)).is_file()
        })
        .map(|c| pp::pjoin(&c, "shortcuts.vdf"))
        .collect();
    out.sort();
    out
}

fn game_args(game: &Game) -> String {
    dlss5_prefs::launch_args(&game.install_dir()).unwrap_or_default()
}

/// Put this game's launch arguments into a Steam shortcut list: the entry
/// for its exe gets them as Launch options, or a new entry is added.
/// (written, what to say.) Writes only when Steam is closed.
pub fn steam_shortcut(vdf: &str, game: &Game, running: bool) -> (bool, String) {
    let Some(exe) = game.exe.as_deref().filter(|e| !e.is_empty()) else {
        return (false, "No executable is known for this game, so there is nothing to add.".into());
    };
    let args = game_args(game);
    let exe = pp::pathlib_str(exe);
    let name = if game.name.truthy() { game.name.py_str() } else { pp::stem_of(&pp::name(&exe)) };
    let appid = dlss5_stream::steam_appid(&dlss5_stream::GameRef {
        name: name.clone(),
        folder: pp::pathlib_str(&game.folder),
        exe: Some(exe.clone()),
    });
    if !appid.is_empty() {
        // Steam's own game: its entry gets the options, never a second copy
        if running {
            let a = if args.is_empty() { "(none set)" } else { args.as_str() };
            return (false, STEAM_RUNNING_OWN.replace("{name}", &name).replace("{args}", a));
        }
        if args.is_empty() {
            return (false, STEAM_NO_ARGS.replace("{name}", &name));
        }
        let lc = pp::pjoin(&pp::parent(&pp::pathlib_str(vdf)), LOCALCONFIG);
        return steam_launch_options(&lc, &appid, &args, &name);
    }
    if running {
        let a = if args.is_empty() { "(none set)" } else { args.as_str() };
        return (false, STEAM_RUNNING.replace("{name}", &name).replace("{args}", a));
    }
    let vdf = pp::pathlib_str(vdf);
    let path = std::path::Path::new(&vdf);
    let raw: Option<Vec<u8>> = if path.is_file() {
        Some(std::fs::read(path).unwrap_or_default())
    } else {
        None
    };
    let raw = raw.map(|r| if r.len() > VDF_MAX { Vec::new() } else { r });
    let top = match &raw {
        None => Some(vec![("shortcuts".to_string(), Vdf::Map(vec![]))]),
        Some(r) => vdf_read(r),
    };
    let unreadable = (false, STEAM_UNREADABLE.replace("{file}", &vdf));
    let Some(mut top) = top else { return unreadable };
    if top.len() != 1 || top[0].0.to_lowercase() != "shortcuts" {
        return unreadable;
    }
    let Vdf::Map(items) = &mut top[0].1 else { return unreadable };
    let want = pp::normcase(&exe);
    let mut found = false;
    for (_, e) in items.iter_mut() {
        let Vdf::Map(entry) = e else { continue };
        let x = entry.iter().find(|(k, _)| k.to_lowercase() == "exe").map(|(_, v)| v.clone());
        let Some(Vdf::Str(x)) = x else { continue };
        if pp::normcase(dlss5_core::py::strip(&x).trim_matches('"')) != want {
            continue;
        }
        found = true;
        if entry.iter().any(|(k, _)| k.to_lowercase() == "launchoptions") {
            for (k, v) in entry.iter_mut() {
                if k.to_lowercase() == "launchoptions" {
                    *v = Vdf::Str(args.clone());
                }
            }
        } else {
            entry.push(("LaunchOptions".into(), Vdf::Str(args.clone())));
        }
    }
    if !found {
        let next = items
            .iter()
            .filter(|(k, _)| !k.is_empty() && k.len() < 10 && k.bytes().all(|c| c.is_ascii_digit()))
            .filter_map(|(k, _)| k.parse::<i64>().ok())
            .max()
            .map(|n| n + 1)
            .unwrap_or(0);
        let exe_q = format!("\"{exe}\"");
        let s = |v: &str| Vdf::Str(v.to_string());
        items.push((
            next.to_string(),
            Vdf::Map(vec![
                ("appid".into(), Vdf::Int(shortcut_appid(&exe_q, &name))),
                ("AppName".into(), s(&name)),
                ("Exe".into(), s(&exe_q)),
                ("StartDir".into(), s(&format!("\"{}\"", pp::parent(&exe)))),
                ("icon".into(), s("")),
                ("ShortcutPath".into(), s("")),
                ("LaunchOptions".into(), s(&args)),
                ("IsHidden".into(), Vdf::Int(0)),
                ("AllowDesktopConfig".into(), Vdf::Int(1)),
                ("AllowOverlay".into(), Vdf::Int(1)),
                ("OpenVR".into(), Vdf::Int(0)),
                ("Devkit".into(), Vdf::Int(0)),
                ("DevkitGameID".into(), s("")),
                ("DevkitOverrideAppID".into(), Vdf::Int(0)),
                ("LastPlayTime".into(), Vdf::Int(0)),
                ("FlatpakAppID".into(), s("")),
                ("tags".into(), Vdf::Map(vec![])),
            ]),
        ));
    }
    let data = vdf_write(&top);
    let write = || -> std::io::Result<()> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let bak = format!("{vdf}{SHORTCUTS_BACKUP}");
        if let Some(r) = raw.as_ref().filter(|r| !r.is_empty()) {
            if std::fs::symlink_metadata(&bak).is_err() {
                std::fs::write(&bak, r)?;
            }
        }
        let tmp = format!("{vdf}.tmp");
        std::fs::write(&tmp, &data)?;
        std::fs::rename(&tmp, &vdf)
    };
    if write().is_err() {
        return (false, format!("Could not write {vdf} - nothing was changed."));
    }
    let shown = if args.is_empty() { "(none)" } else { args.as_str() };
    if found {
        (true, format!("{name}'s launch options in Steam are now: {shown}"))
    } else {
        (true, format!("Added {name} to Steam as a non-Steam game, with launch options: {shown}"))
    }
}

/// The game's command line with its launch arguments, for any launcher.
pub fn launch_line(game: &Game) -> String {
    match game.exe.as_deref().filter(|e| !e.is_empty()) {
        Some(e) => dlss5_core::py::strip(&format!("\"{}\" {}", pp::pathlib_str(e), game_args(game))).to_string(),
        None => String::new(),
    }
}

/// The fields of a Playnite "File" play action that starts this game with
/// its launch arguments (Edit game > Actions > Add action).
pub fn playnite_action(game: &Game) -> Vec<(&'static str, String)> {
    let Some(e) = game.exe.as_deref().filter(|e| !e.is_empty()) else {
        return vec![];
    };
    let exe = pp::pathlib_str(e);
    vec![
        ("Type", "File".into()),
        ("Path", exe.clone()),
        ("Arguments", game_args(game)),
        ("WorkingDir", pp::parent(&exe)),
    ]
}
