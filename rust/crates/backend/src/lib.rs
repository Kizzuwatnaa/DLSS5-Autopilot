#![allow(clippy::result_large_err)]
//! The real core behind the window's controllers.
//!
//! - `dlss5_ctl_game::Core`: the game page asks by Python name
//!   (`call("installer.install", args)`); `calls.rs` dispatches every name
//!   the page uses to the ported crate. An unknown name is a LookupError,
//!   never a silent default (`tests` checks the page's sources against the
//!   table).
//! - `dlss5_ctl::Backend` (Core + LibraryCore + DlssCore + VideoCore +
//!   WatchCore): the library, DLSS, video and watch controllers; `ctl.rs`.
//!
//! What touches the world sits behind seams so a diff (or a test) can hand
//! in its own: the autopilot `World` (process table, launch), the
//! diagnosis `Machine`, video's `Sys`/`Desktop`, the window's pictures and
//! cover art (`Visual`, which the egui layer implements over
//! dlss5_ui::art/imaging), and the clock. Downloads go through the
//! installer's one `Net` (`dlss5_installer::net()`), as Python's net and
//! sources are module globals.

use std::sync::{Arc, Mutex};

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pj, from_serde, to_serde, J};
use dlss5_games::{Game, Name};
use serde_json::{json, Value as V};

mod calls;
mod ctl;
mod v30;
mod window;

pub use calls::NAMES;
pub use v30::{server_json, server_of, V30_ACTS, V30_NAMES};
pub use window::{dreport_of, shell_open, REPO_URL, WINDOW_NAMES};

/// The window's own pictures and cover art (core/ui/imaging.py, art.py):
/// the egui layer implements this over dlss5_ui. None in a Backend means
/// "no window": these calls raise RuntimeError.
pub trait Visual: Send + Sync {
    /// art.find(game) as {accent, cover, ...}
    fn art_find(&self, g: &Game) -> PyResult<J>;
    /// art.peek(game): None, or {chosen, ...}
    fn art_peek(&self, g: &Game) -> PyResult<J>;
    fn art_choose(&self, g: &Game, kind: &str, path: &str) -> PyResult<J>;
    fn art_reset(&self, g: &Game) -> PyResult<()>;
    fn art_retry(&self) -> PyResult<()>;
    fn art_forget(&self) -> PyResult<()>;
    fn picture(&self, path: &str, w: i64, h: i64) -> PyResult<Option<Vec<u8>>>;
    fn exe_icon(&self, exe: &str, size: i64) -> PyResult<Option<Vec<u8>>>;
    fn brightness(&self, buf: &[u8], k: f64) -> Vec<u8>;
    /// the clipboard's text (video.clipboard_url reads it through Tk)
    fn clipboard(&self) -> Option<String>;
    /// app._to_clipboard: put `text` there and read it back; true only when
    /// it reads back the same (line ends aside)
    fn set_clipboard(&self, text: &str) -> bool;
}

/// webbrowser.open
pub type Opener = Box<dyn Fn(&str) -> bool + Send + Sync>;

/// Called (from the Lookout's thread) after it queued an event, so the
/// window drains `lookout_msgs()` at once instead of polling.
pub type Wake = Box<dyn Fn() + Send + Sync>;

pub type Clock = Box<dyn Fn() -> f64 + Send + Sync>;

pub struct Backend {
    pub world: Box<dyn dlss5_autopilot::World + Send + Sync>,
    pub machine: Box<dyn dlss5_diagnose::Machine + Send + Sync>,
    pub visual: Option<Arc<dyn Visual>>,
    pub video: Arc<dlss5_video::Video>,
    /// time.time
    pub clock: Clock,
    /// time.monotonic
    pub mono: Clock,
    /// the game page's watch.Recorder, made on its first use
    pub recorder: Mutex<Option<Arc<dlss5_watch::Recorder>>>,
    /// ctl_watch's Lookout
    pub lookout: Mutex<Option<Arc<dlss5_lookout::Lookout>>>,
    /// what the Lookout tells the window (drained by `lookout_events`)
    pub events: Arc<Mutex<Vec<dlss5_lookout::Event>>>,
    /// set by the window (WatchCore::lookout_wake)
    pub wake: Arc<Mutex<Option<Wake>>>,
    /// the report's browser (webbrowser.open)
    pub opener: Opener,
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn mono_now() -> f64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() + 1000.0
}

impl Backend {
    /// This machine: the live process table and launch, the real diagnosis
    /// reads, the real video player, the system clock.
    pub fn live() -> Backend {
        Backend {
            world: Box::new(dlss5_autopilot::Live),
            machine: Box::new(dlss5_diagnose::Real),
            visual: None,
            video: dlss5_video::Video::real(),
            clock: Box::new(now),
            mono: Box::new(mono_now),
            recorder: Mutex::new(None),
            lookout: Mutex::new(None),
            events: Arc::new(Mutex::new(vec![])),
            wake: Arc::new(Mutex::new(None)),
            opener: Box::new(window::shell_open),
        }
    }

    /// What the Lookout reported since the last call (the window turns
    /// each into a watch toast).
    pub fn lookout_events(&self) -> Vec<dlss5_lookout::Event> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn net(&self) -> Arc<dlss5_net::Net> {
        dlss5_installer::net()
    }
}

// ------------------------------------------------------------------ games

/// A game out of ctl_game's `gj` (every field).
pub fn game_of(v: &V) -> Game {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str());
    let name = match v.get("name") {
        Some(V::String(n)) => Name::s(n),
        Some(other) if !other.is_null() => Name::J(from_serde(other)),
        _ => Name::s(""),
    };
    let mut g = Game::new(name, s("folder").unwrap_or(""), s("source").unwrap_or("Manual"));
    g.exe = s("exe").map(String::from);
    g.install_root = s("install_root").map(String::from);
    g.candidates = v.get("candidates").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect()).unwrap_or_default();
    g.emu = s("emu").and_then(dlss5_games::emulators::by_key);
    for (k, slot) in [
        ("bitness", &mut g.bitness),
        ("api", &mut g.api),
        ("api_why", &mut g.api_why),
        ("api_detected", &mut g.api_detected),
        ("source", &mut g.source),
        ("error", &mut g.error),
        ("exe_warning", &mut g.exe_warning),
        ("kind", &mut g.kind),
    ] {
        if let Some(x) = v.get(k) {
            *slot = from_serde(x);
        }
    }
    g
}

/// A game as Python's jv gives it (the same keys as ctl_game's gj).
pub fn game_json(g: &Game) -> V {
    dlss5_ctl_game::gj(g)
}

pub(crate) fn community_game(g: &Game) -> dlss5_dlss::community::Game {
    dlss5_dlss::community::Game { exe: g.exe.clone(), name: Some(g.name.py_str()), api: g.api.as_str().map(String::from) }
}

// ------------------------------------------------------------------ JSON shapes (dataclasses.asdict)

fn strs(v: &[String]) -> V {
    json!(v)
}

fn sl(v: &V) -> Vec<String> {
    v.as_array().map(|a| a.iter().map(dlss5_ctl_game::pstr).collect()).unwrap_or_default()
}

fn bl(v: &V, k: &str) -> bool {
    v.get(k).map(dlss5_ctl_game::truthy).unwrap_or(false)
}

fn st(v: &V, k: &str) -> String {
    v.get(k).map(dlss5_ctl_game::pstr).unwrap_or_default()
}

pub fn support_json(s: &dlss5_dlss::Support) -> V {
    json!({
        "native_dlss": s.native_dlss, "evidence": strs(&s.evidence), "recommended": s.recommended,
        "steered_from": s.steered_from, "shared_from": s.shared_from, "reason": s.reason,
        "options": strs(&s.options), "supported": s.supported, "why_not": s.why_not, "upscaler": s.upscaler,
        "upscaler_evidence": strs(&s.upscaler_evidence), "dlss_source": s.dlss_source,
    })
}

/// anticheat.Finding with its three properties, which the pages read.
pub fn finding_json(f: &dlss5_anticheat::Finding) -> V {
    json!({"products": strs(&f.products), "evidence": strs(&f.evidence), "present": f.present(),
           "summary": f.summary(), "found": f.found()})
}

pub fn report_json(r: &dlss5_installer::Report) -> V {
    let mut pre = r.preinstalled.clone();
    pre.sort();
    pre.dedup();
    json!({
        "written": strs(&r.written), "skipped": strs(&r.skipped), "notes": strs(&r.notes),
        "warnings": strs(&r.warnings), "components": to_serde(&r.components), "preinstalled": pre,
        "sidelined": strs(&r.sidelined), "remix": to_serde(&r.remix),
        "gpu_pref": r.gpu_pref.as_ref().map(to_serde).unwrap_or(V::Null), "foveated": to_serde(&r.foveated),
    })
}

pub fn report_of(v: &V) -> dlss5_installer::Report {
    let j = |k: &str| v.get(k).map(from_serde);
    dlss5_installer::Report {
        written: sl(&v["written"]),
        skipped: sl(&v["skipped"]),
        notes: sl(&v["notes"]),
        warnings: sl(&v["warnings"]),
        components: j("components").unwrap_or_else(|| J::Dict(Default::default())),
        preinstalled: sl(&v["preinstalled"]),
        sidelined: sl(&v["sidelined"]),
        remix: j("remix").unwrap_or_else(|| J::Dict(Default::default())),
        gpu_pref: j("gpu_pref").filter(|x| !matches!(x, J::Null)),
        foveated: j("foveated").unwrap_or_else(|| J::Dict(Default::default())),
    }
}

pub fn preview_json(p: &dlss5_installer::Preview) -> V {
    json!({"steps": strs(&p.steps), "writes": strs(&p.writes), "backups": strs(&p.backups),
           "removes": strs(&p.removes), "outside": strs(&p.outside), "blockers": strs(&p.blockers),
           "warnings": strs(&p.warnings)})
}

pub fn preview_of(v: &V) -> dlss5_installer::Preview {
    dlss5_installer::Preview {
        steps: sl(&v["steps"]),
        writes: sl(&v["writes"]),
        backups: sl(&v["backups"]),
        removes: sl(&v["removes"]),
        outside: sl(&v["outside"]),
        blockers: sl(&v["blockers"]),
        warnings: sl(&v["warnings"]),
    }
}

pub fn crash_json(c: &dlss5_wincrash::Crash) -> V {
    json!({"when": c.when, "exe": c.exe, "module": c.module, "code": c.code, "provider": c.provider})
}

pub fn crash_of(v: &V) -> Option<dlss5_wincrash::Crash> {
    if !v.is_object() {
        return None;
    }
    Some(dlss5_wincrash::Crash { when: st(v, "when"), exe: st(v, "exe"), module: st(v, "module"), code: st(v, "code"), provider: st(v, "provider") })
}

fn opt_f(v: Option<f64>) -> V {
    v.map(|x| json!(x)).unwrap_or(V::Null)
}

pub fn measured_json(m: &dlss5_autotune::Measured) -> V {
    json!({"route": m.route, "resolution": m.resolution, "fps": opt_f(m.fps), "model_ms": opt_f(m.model_ms),
           "frames": to_serde(&J::Int(m.frames.clone())), "source": m.source, "from_config": m.from_config})
}

pub fn measured_of(v: &V) -> Option<dlss5_autotune::Measured> {
    if !v.is_object() {
        return None;
    }
    let frames = match from_serde(&v["frames"]) {
        J::Int(i) => i,
        _ => dlss5_core::py::int::PyInt::from_i64(0),
    };
    Some(dlss5_autotune::Measured {
        route: st(v, "route"),
        resolution: v["resolution"].as_i64().unwrap_or(0),
        fps: v["fps"].as_f64(),
        model_ms: v["model_ms"].as_f64(),
        frames,
        source: st(v, "source"),
        from_config: v.get("from_config").and_then(|x| x.as_bool()).unwrap_or(true),
    })
}

pub fn suggestion_json(s: &dlss5_autotune::Suggestion) -> V {
    json!({"resolution": s.resolution, "lines": strs(&s.lines), "exact": s.exact})
}

pub fn item_json(i: &dlss5_components::Item) -> V {
    json!({"name": i.name, "installed": to_serde(&i.installed), "latest": to_serde(&i.latest), "outdated": i.outdated,
           "note": i.note})
}

pub fn item_of(v: &V) -> dlss5_components::Item {
    dlss5_components::Item {
        name: st(v, "name"),
        installed: from_serde(&v["installed"]),
        latest: from_serde(&v["latest"]),
        outdated: bl(v, "outdated"),
        note: st(v, "note"),
    }
}

pub fn attempt_json(a: &dlss5_autopilot::Attempt) -> V {
    json!({"route": a.route, "installed": a.installed, "started": a.started, "ours": strs(&a.ours),
           "missing": strs(&a.missing), "elsewhere": strs(&a.elsewhere), "note": a.note, "why": a.why,
           "no_record": a.no_record, "drawing": a.drawing})
}

pub fn outcome_json(o: &dlss5_autopilot::Outcome) -> V {
    json!({"attempts": o.attempts.iter().map(attempt_json).collect::<Vec<_>>(), "route": o.route, "ok": o.ok,
           "stopped": o.stopped, "installed": o.installed, "left": o.left})
}

pub fn outcome_of(v: &V) -> dlss5_autopilot::Outcome {
    let attempts = v["attempts"]
        .as_array()
        .map(|l| {
            l.iter()
                .map(|a| dlss5_autopilot::Attempt {
                    route: st(a, "route"),
                    installed: bl(a, "installed"),
                    started: bl(a, "started"),
                    ours: sl(&a["ours"]),
                    missing: sl(&a["missing"]),
                    elsewhere: sl(&a["elsewhere"]),
                    note: st(a, "note"),
                    why: st(a, "why"),
                    no_record: bl(a, "no_record"),
                    drawing: st(a, "drawing"),
                })
                .collect()
        })
        .unwrap_or_default();
    dlss5_autopilot::Outcome {
        attempts,
        route: st(v, "route"),
        ok: bl(v, "ok"),
        stopped: st(v, "stopped"),
        installed: st(v, "installed"),
        left: st(v, "left"),
    }
}

pub fn dreport_json(r: &dlss5_diagnose_model::Report) -> V {
    json!({"ran": r.ran, "verdict": r.verdict, "route": r.route,
           "findings": r.findings.iter().map(|f| json!({"level": f.level, "title": f.title, "detail": f.detail})).collect::<Vec<_>>(),
           "log_time": r.log_time, "never_ran": r.never_ran, "no_record": r.no_record})
}

pub use dlss5_core::py::val::obj;

pub(crate) fn jstr(j: &J) -> String {
    pj::py_str(j)
}

pub(crate) fn not_here(what: &str) -> PyErr {
    PyErr::new("RuntimeError", format!("{what}: no window to ask"))
}

#[cfg(test)]
mod tests;
