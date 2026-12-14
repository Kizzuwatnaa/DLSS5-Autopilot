//! core/ui/ctl_game.py: one game - its routes, its settings, and everything
//! done to it. Logic only; the window draws it.
//!
//! # How the window talks to this controller
//!
//! The controller owns the page's state and never touches a widget. The
//! window does three things:
//!
//! 1. **Reads state** to draw the page. Everything the Python page read off
//!    `self` is a pub field or a query on [`GameControl`]:
//!    - fields: `game`, `support`, `route`, `settings` (a JSON object, the
//!      one source of truth for every setting row), `notes` (kind, text),
//!      `result` (the card after an action: `{"kind": "installed" |
//!      "failed" | "autopilot" | "removed" | "diagnosis", "title", ...}`),
//!      `steps` (kind, text), `progress` (percent, text), `action`
//!      ("installing", "autopilot", "stopping", "uninstalling",
//!      "preview", "checking", "diagnosing" or ""), `busy`, `entering`,
//!      `launching`, `profile`, `feeder_tags`, `catalog`, `seen_exe`,
//!      `target_fps`, `entry` (what was read once on entry), `others`.
//!    - queries: `shown_setting(key)` (is the row on the page for this
//!      route), `changed(key)` (draw it as changed), `choices(key)`
//!      ((value, label) for a dropdown), `auto_says(key)` (what auto
//!      resolves to), `route_label(route)`, `level()`, `has_rr()`,
//!      `work_applies()`, `overlay_key()`, `profile_names()`, `target()`,
//!      `opts()` (the install contract), `game_class()`,
//!      `measured_for(route)`, `waiting` helpers below.
//! 2. **Calls handlers** when the person acts: `enter_game`,
//!    `set_setting(key, value)` (every row, the route included),
//!    `set_api`, `set_bitness`, `set_exe`, `reset_settings`, `install`,
//!    `autopilot`, `stop_autopilot`, `uninstall`, `start_game`, `preview`,
//!    `check_versions`, `compare`, `open_folder`, `pick_renodx`,
//!    `pick_own_fg`, `forget_own_fg`, `load_profile`, `save_profile`,
//!    `delete_profile`, `diagnose`, `apply_tune`, `share_result`,
//!    `use_seen_exe`. Each takes the window as `&mut dyn View`.
//! 3. **Implements [`View`]**: what the controller writes and asks. Writes
//!    (`write` a log line with a tag "", "head", "ok", "warn" or "err";
//!    `refresh(page, soft)`; `status`; `busy` text; `toggle_log`;
//!    `open_settings`; `paint_progress`), dialogs it waits on (`ask`,
//!    `ask_text`, `error`, `info`, `pick_file`, `pick_files`), things it
//!    opens (`open_url`, `open_compare`), timers (`after(ms, Timer)` -
//!    when one fires the window calls `GameControl::timer`), background
//!    work (`spawn(Job)`), and the rest of the app the Python reached
//!    through `self` (`forget_row`, `dlss_reread`, `remember_library`,
//!    `watch_refresh`, `check_stale`, `watch_on`, `offer_crash_report`,
//!    `remember_plan`).
//!
//! Background work: a [`Job`] runs off the UI thread and posts [`Msg`]s
//! through the [`Post`] it is given; the window queues them and hands each
//! one back to `GameControl::handle` on the UI thread, in order - Tk's
//! `_pump`. An error out of `handle` is what `_pump` caught: the window
//! sets `busy` false for [`job_ends`] kinds, writes the internal-error
//! line and offers the crash report (see [`pump`]).
//!
//! Everything that reads the machine, the disk beyond the folder's own
//! logs, the settings file or the network goes through [`Core`]: one
//! `call(name, args)` named after the Python function (`"dlss.detect"`,
//! `"installer.install"`, ...). The app's Core dispatches to the ported
//! crates; the probe's is scripted. See HANDOFF.md for the call table.

#![allow(clippy::result_large_err, clippy::large_enum_variant)]

mod actions;
mod control;
mod diag;
pub mod v30;

pub use control::{seen_other_exe_for, Entry, GameControl};

use std::sync::Arc;

use dlss5_core::py;
pub use dlss5_core::py::err::{PyErr, PyResult};

// PyErr is a whole Python exception: class, text, chain. A Msg carries a
// whole game and its answer, one per queue message.
pub use dlss5_games::Game;
pub use serde_json::Value as V;
use serde_json::json;

pub const AUTO: &str = "auto";
pub const DLSSD_KEEP: &str = "keep";
/// 'try work area 50%' under a crash
pub const WORK_TRY: i64 = 50;
pub const F10_CLASH: &str = "!! the overlay key is F10, which is also the standalone add-on's \
before/after key - pick another one under 'overlay key'";

// ------------------------------------------------------------ the seams

/// The core functions the controller calls, by their Python names. args
/// are JSON (a game is {"name", "dir"}, Options are dataclasses.asdict, a
/// path is its str()); the answer is JSON in the shape the Python returns
/// (an object for a dataclass). An Err is the exception the Python raised.
pub trait Core: Send + Sync {
    fn call(&self, name: &str, args: Vec<V>) -> PyResult<V>;
    /// A call that reports back while it runs: installer.install's on_step
    /// ("step", [i, n, name]), on_prog ("prog", [p, m]) and on_log ("log",
    /// [text]); installer.uninstall's and optiscaler.enable_nr's on_log;
    /// autopilot.run's hooks ("options", [route]) -> Options, ("log",
    /// [text, kind]), ("stop", []) -> bool, ("install", [route, options]).
    fn call_with(&self, name: &str, args: Vec<V>, cb: &mut dyn FnMut(&str, Vec<V>) -> PyResult<V>) -> PyResult<V> {
        let _ = cb;
        self.call(name, args)
    }
}

pub type CoreRef = Arc<dyn Core>;

/// A timer the controller asked for with View::after; the window calls
/// GameControl::timer with it when it fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    RememberLibrary,
    PaintProgress,
    /// ten seconds after a launch (or at once when it failed): the start
    /// button is usable again
    Launched,
    /// the benchmark's poll (ctl_game._bench_tick)
    BenchTick,
}

/// Where a background job sends what it found.
pub trait Post {
    fn post(&self, m: Msg);
}

/// Background work: run it off the UI thread, give it a Post.
pub type Job = Box<dyn FnOnce(&dyn Post) + Send>;

/// The answers jobs send back, one per Python queue kind.
#[derive(Clone, Debug)]
pub enum Msg {
    Entered { g: Game, sup: V, fit: Vec<(String, (bool, String))>, extra: Entry },
    EnterFail { g: Game, text: String },
    Catalog(V),
    Feeders(Vec<(String, bool)>),
    /// ("log", text) or ("log", (text, tag))
    Log(String, String),
    Step(V, V, V),
    Prog(V, V),
    Installed { g: Game, rep: V, route: String },
    Fail { g: Option<Game>, text: String },
    Autopilot { g: Game, out: V, plan: Option<(Vec<String>, Vec<String>)>, offered: Option<Vec<String>> },
    Autofail { g: Game, text: String, plan: Option<(Vec<String>, Vec<String>)>, offered: Option<Vec<String>> },
    Removed { g: Game, items: V },
    Launched { g: Game, ok: bool, said: String },
    Preview(Result<V, PyErr>),
    Components(V),
    /// worked: (route, page settings, agreeing, of) from community_note;
    /// None from what_next or when nothing was found
    Community { at: String, data: Option<V>, lines: Vec<String>, rows: Option<Vec<(String, i64, i64)>>, worked: Option<(String, V, V, V)>, untried: Option<Vec<String>> },
    /// ("clipped", (g, out, err)): a 'record before/after' clip ended
    Clipped { g: Game, out: String, err: String },
    Diagnosed { at: String, rep: V, measured: Option<V> },
    Diagfail(String),
    Wincrash { at: String, crash: V, said: (String, String) },
    /// ("session30", (dir, reads)): the probe and crash reads after a session
    Session30 { at: String, out: serde_json::Map<String, V> },
    /// ("bench", (dir, since, state, result, why))
    Bench { at: String, since: V, st: String, res: V, why: String },
    /// ("card", (game, path, error))
    Card { name: String, path: String, said: String },
    /// ("slugs", {exe: address}): the site's own /games/index.json
    Slugs(serde_json::Map<String, V>),
}

impl Msg {
    /// The Python queue kind.
    pub fn kind(&self) -> &'static str {
        match self {
            Msg::Entered { .. } => "entered",
            Msg::EnterFail { .. } => "enterfail",
            Msg::Catalog(_) => "catalog",
            Msg::Feeders(_) => "feeders",
            Msg::Log(..) => "log",
            Msg::Step(..) => "step",
            Msg::Prog(..) => "prog",
            Msg::Installed { .. } => "installed",
            Msg::Fail { .. } => "fail",
            Msg::Autopilot { .. } => "autopilot",
            Msg::Autofail { .. } => "autofail",
            Msg::Removed { .. } => "removed",
            Msg::Launched { .. } => "launched",
            Msg::Preview(_) => "preview",
            Msg::Components(_) => "components",
            Msg::Community { .. } => "community",
            Msg::Clipped { .. } => "clipped",
            Msg::Diagnosed { .. } => "diagnosed",
            Msg::Diagfail(_) => "diagfail",
            Msg::Wincrash { .. } => "wincrash",
            Msg::Session30 { .. } => "session30",
            Msg::Bench { .. } => "bench",
            Msg::Card { .. } => "card",
            Msg::Slugs(_) => "slugs",
        }
    }
}

/// app.JOB_ENDS: a kind whose handler failing must still free the window.
pub fn job_ends(kind: &str) -> bool {
    matches!(
        kind,
        "installed" | "fail" | "autopilot" | "autofail" | "removed" | "preview" | "components" | "diagnosed"
            | "diagfail" | "updated_all" | "dlssdone" | "updfail" | "swap"
    )
}

/// What the window draws and asks. Every method is the Python's call on
/// the shell, the root or the app (named in each line).
pub trait View {
    /// shell.write: one line in the log drawer; tag "", "head", "ok", "warn", "err"
    fn write(&mut self, text: &str, tag: &str);
    /// app.refresh: redraw `page` ("game" or "library") if it is on screen
    fn refresh(&mut self, page: &str, soft: bool);
    /// game_page.paint_progress: repaint the progress in place; false = redraw instead
    fn paint_progress(&mut self) -> bool;
    /// game_page.settings_open = True
    fn open_settings(&mut self);
    /// shell.status
    fn status(&mut self, text: &str);
    /// shell.busy ("" clears it)
    fn busy(&mut self, text: &str);
    /// shell.toggle_log(True)
    fn toggle_log(&mut self, open: bool);
    /// shell.ask: a modal question; true = `ok` pressed
    fn ask(&mut self, title: &str, text: &str, ok: &str, cancel: &str, danger: bool) -> bool;
    /// shell.ask_text: None when cancelled
    fn ask_text(&mut self, title: &str, prompt: &str) -> Option<String>;
    /// shell.ask_text with the box filled in
    fn ask_text_initial(&mut self, title: &str, prompt: &str, initial: &str) -> Option<String> {
        let _ = initial;
        self.ask_text(title, prompt)
    }
    /// app._to_clipboard: false when the clipboard did not take it
    fn clipboard(&mut self, text: &str) -> bool {
        let _ = text;
        false
    }
    fn error(&mut self, title: &str, text: &str);
    fn info(&mut self, title: &str, text: &str);
    /// filedialog.askopenfilename: "" or None when cancelled
    fn pick_file(&mut self, title: &str, filetypes: &[(&str, &str)]) -> Option<String>;
    /// filedialog.askopenfilenames: empty when cancelled
    fn pick_files(&mut self, title: &str, filetypes: &[(&str, &str)]) -> Vec<String>;
    /// webbrowser.open; Err(str(e)) when it raised
    fn open_url(&mut self, url: &str) -> Result<(), String>;
    /// compareui.show; Err(str(e)) when it raised
    fn open_compare(&mut self, dir: &str, name: &str) -> Result<(), String>;
    /// root.after: an id for after_cancel
    fn after(&mut self, ms: u64, t: Timer) -> u64;
    fn after_cancel(&mut self, id: u64);
    /// threading.Thread(target=work).start()
    fn spawn(&mut self, job: Job);
    // ---- the rest of the app (LibraryControl, WatchControl, DlssControl)
    /// the game's row in the library is stale; the game is the controller's copy
    fn forget_row(&mut self, g: Option<&Game>);
    fn dlss_reread(&mut self, g: Option<&Game>);
    fn remember_library(&mut self);
    fn watch_refresh(&mut self);
    fn check_stale(&mut self);
    fn watch_on(&mut self) -> bool;
    fn offer_crash_report(&mut self);
    fn remember_plan(&mut self, g: &Game, plan: &[String], tried: &[String]);
    /// WatchControl.is_running: the watcher sees this game running
    fn is_running(&mut self, g: &Game) -> bool {
        let _ = g;
        false
    }
}

/// app._pump's wrapper around one handler: an error frees the window for a
/// job-ending kind, says so, and offers the crash report. The error is
/// handed back for the caller's own record.
pub fn pump(ctl: &mut GameControl, v: &mut dyn View, m: Msg, log_path: &str) -> Result<(), PyErr> {
    let kind = m.kind();
    match ctl.handle(v, m) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = ctl.core.call("log.exception", vec![json!(format!("handling '{kind}'"))]);
            if job_ends(kind) {
                ctl.busy = false;
            }
            v.write(&format!("!! internal error - see the log file ({log_path})"), "err");
            v.offer_crash_report();
            Err(e)
        }
    }
}

// ------------------------------------------------------------ JSON helpers

pub use py::val::{at, dget, items, obj, or_dict, or_list, str_of as pstr, truthy, txt};

/// A game as a Core argument: every field, because the real Core
/// (rust/crates/backend) installs, plans and records from the whole game -
/// its exe, api, bitness, emulator and earlier install root - and Python
/// hands the same object on.
pub fn gj(g: &Game) -> V {
    let j = py::json::to_serde;
    json!({"name": g.name.to_string(), "dir": g.install_dir(), "folder": g.folder, "exe": g.exe,
           "bitness": j(&g.bitness), "api": j(&g.api), "api_why": j(&g.api_why), "api_detected": j(&g.api_detected),
           "source": j(&g.source), "candidates": g.candidates, "error": j(&g.error), "emu": g.emu.map(|p| p.key),
           "install_root": g.install_root, "kind": j(&g.kind), "exe_warning": j(&g.exe_warning)})
}

pub fn gj_opt(g: Option<&Game>) -> V {
    g.map(gj).unwrap_or(V::Null)
}

/// traceback.format_exc() of an error that carries no frames.
pub fn tb(e: &PyErr) -> String {
    format!("Traceback (most recent call last):\n{}", py::err::exc_text(e))
}

/// The last line of a text, as text.strip().splitlines()[-1].
pub fn last_line(text: &str) -> String {
    py::splitlines(py::strip(text)).last().map(|s| s.to_string()).unwrap_or_default()
}

// ------------------------------------------------------------ module functions

/// Why the last install here was taken back out, from the record it left
/// holding only its reason; "" for a folder with an install, or none.
pub fn stopped_reason(core: &dyn Core, g: Option<&Game>) -> String {
    let r = (|| -> PyResult<String> {
        let Some(g) = g else { return Ok(String::new()) };
        if g.installed()? {
            return Ok(String::new());
        }
        let man = or_dict(core.call("installer._previous_manifest", vec![json!(g.install_dir())])?);
        let raw = or_list(dget(&man, "notes")?);
        if !crate::control::contains(&raw, dlss5_net::net::ROLLED_BACK_NOTE) {
            return Ok(String::new());
        }
        let notes = py_list(&raw)?;
        for n in &notes {
            let s = pstr(n);
            if s.starts_with(dlss5_net::net::STOP_NOTE) {
                return Ok(s.chars().skip(dlss5_net::net::STOP_NOTE.chars().count()).collect());
            }
        }
        Ok("it did not finish".into())
    })();
    r.unwrap_or_default()
}

fn split_ws(t: &str) -> String {
    t.split(py::isspace).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")
}

pub fn first_sentence(text: &str, limit: usize) -> String {
    let t: Vec<char> = split_ws(text).chars().collect();
    for stop in [". ", "; "] {
        let s: Vec<char> = stop.chars().collect();
        if let Some(i) = t.windows(2).position(|w| w == s.as_slice()) {
            if 0 < i && i < limit {
                return t[..i + 1].iter().collect();
            }
        }
    }
    if t.len() <= limit {
        return t.iter().collect();
    }
    let head: String = t[..limit.saturating_sub(1)].iter().collect();
    format!("{}\u{2026}", head.trim_end_matches(py::isspace))
}

/// calendar.timegm(time.strptime(when[:19], "%Y-%m-%d %H:%M:%S")), 0.0 on any failure.
pub fn event_epoch(when: &str) -> f64 {
    let s: String = when.chars().take(19).collect();
    match py::time::strptime_ymd_hms(&s, " ") {
        Some((y, mo, d, h, mi, se)) => py::time::timegm(y, mo, d, h, mi, se) as f64,
        None => 0.0,
    }
}

fn is_file(p: &str) -> bool {
    py::fs::is_file(p).unwrap_or(false)
}

fn mtime(p: &str) -> Option<f64> {
    py::os::mtime(std::path::Path::new(p)).ok()
}

fn pj(a: &str, b: &str) -> String {
    py::path::pjoin(a, b)
}

/// When the game's own logs were last written (the crash-window bound).
pub fn last_log_write(core: &dyn Core, install_dir: &str) -> f64 {
    let d = install_dir;
    let mut names = vec![
        pj(d, "ReShade.log"),
        pj(d, "dlss5-feed.log"),
        pj(d, "OptiScaler.log"),
        pj(&pj(d, "host64"), "dlss5-feed-host.log"),
        pj(d, "dlss5-bridge.log"),
    ];
    let _ = (|| -> PyResult<()> {
        let extra = core.call("diagnose._opti_log", vec![json!(d)])?;
        if truthy(&extra) {
            names.push(pstr(&extra));
        }
        names.push(pj(d, dlss5_remix::LOG));
        // the standalone add-on's own log, when no other folder shares it (#744)
        let man = or_dict(core.call("diagnose._manifest", vec![json!(d)])?);
        if txt(&dget(&man, "path")?) == "standalone"
            && !truthy(&core.call("diagnose.chain._other_standalone", vec![json!(d)])?)
        {
            names.push(dlss5_diagnose_model::standalone_log()?);
        }
        Ok(())
    })();
    let mut newest = 0.0f64;
    for f in &names {
        if is_file(f) {
            if let Some(m) = mtime(f) {
                newest = newest.max(m);
            }
        }
    }
    if newest == 0.0 {
        newest = match core.call("diagnose._installed_at", vec![json!(d)]) {
            Ok(v) if truthy(&v) => v.as_f64().unwrap_or(0.0),
            _ => 0.0,
        };
    }
    newest
}

/// When the last ReShade session began, or 0.0 when the log cannot say.
///
/// ReShade rewrites its log on every launch and stamps each line with the
/// local time of day only, so the start is the file's last write minus the
/// span between its first and last stamped lines.
pub fn session_start(install_dir: &str) -> f64 {
    use std::io::{Read, Seek, SeekFrom};
    let f = pj(install_dir, "ReShade.log");
    // Only the first and the last stamped line matter: two small reads.
    let part: u64 = 64 * 1024;
    let read = || -> std::io::Result<(f64, Vec<u8>, Vec<u8>, u64)> {
        let md = std::fs::metadata(&f)?;
        let mt = py::os::mtime(std::path::Path::new(&f))?;
        let size = md.len();
        let mut fh = std::fs::File::open(&f)?;
        let mut head = Vec::new();
        (&mut fh).take(part).read_to_end(&mut head)?;
        let tail_at = size.saturating_sub(part);
        let tail = if tail_at > 0 {
            fh.seek(SeekFrom::Start(tail_at))?;
            let mut t = Vec::new();
            (&mut fh).take(part).read_to_end(&mut t)?;
            t
        } else {
            head.clone()
        };
        Ok((mt, head, tail, tail_at))
    };
    let Ok((mtime, head, tail, tail_at)) = read() else { return 0.0 };
    let stamped = |blob: &[u8], base: u64, skip_first: bool| -> Vec<(u64, f64)> {
        use std::sync::OnceLock;
        static RE: OnceLock<regex::Regex> = OnceLock::new();
        let re = RE.get_or_init(|| {
            let d = py::chars::decimal_class();
            regex::Regex::new(&format!("^([{d}][{d}]):([{d}][{d}]):([{d}][{d}]):([{d}]{{3}})")).unwrap()
        });
        let mut out = vec![];
        let mut at = base;
        for (i, raw) in blob.split(|b| *b == b'\n').enumerate() {
            let here = at;
            at += raw.len() as u64 + 1;
            if i == 0 && skip_first {
                continue; // a chunk read from the middle starts inside a line
            }
            let line = py::text::decode_replace(raw);
            if let Some(c) = re.captures(&line) {
                let g = |k: usize| py::int::PyInt::parse_str(&c[k]).ok().and_then(|i| i.to_i64()).unwrap_or(0) as f64;
                out.push((here, g(1) * 3600.0 + g(2) * 60.0 + g(3) + g(4) / 1000.0));
            }
        }
        out
    };
    let first = stamped(&head, 0, false);
    let last = stamped(&tail, tail_at, tail_at > 0);
    let (Some(first), Some(last)) = (first.first(), last.last()) else { return 0.0 };
    if first.0 >= last.0 {
        return 0.0;
    }
    mtime - (last.1 - first.1).rem_euclid(86400.0)
}

pub fn crash_is_this_session(core: &dyn Core, crash: &V, install_dir: &str) -> bool {
    let when = event_epoch(&txt(at(crash, "when")));
    let ran = last_log_write(core, install_dir);
    if when == 0.0 || ran == 0.0 {
        return true;
    }
    // A fault from before the session began belongs to an earlier launch:
    // #250's GameWorks crash came 21 seconds before ReShade's first line and
    // the old five-minute window took it for this session.
    let start = session_start(install_dir);
    if start != 0.0 && start <= ran {
        return when >= start - 5.0;
    }
    when >= ran - 300.0
}

pub fn fault_in_this_folder(crash: &V, install_dir: &str) -> bool {
    let module = txt(at(crash, "module")).replace('/', "\\");
    if !(module.contains('\\') || module.contains(':')) {
        return true;
    }
    let Ok(here) = py::path::resolve(install_dir) else { return true };
    let here = here.replace('/', "\\").to_lowercase();
    // ctl-fault-folder: the folder must be followed by a separator; a bare
    // substring test read C:\Games\X2\a.dll as inside C:\Games\X, and a
    // fault in another game overrode "never ran". core/ does the same.
    module.to_lowercase().contains(&format!("{}\\", here.trim_end_matches('\\')))
}

/// OptiScaler's own unload. A process that faults does not write it.
const OPTI_UNLOAD: [&str; 2] = ["DLL_PROCESS_DETACH", "Unloading OptiScaler"];
/// The standalone add-on's: the game destroying its graphics device.
const SA_CLOSING: [&str; 1] = ["standalone session ending"];
/// A fault this long after the log's last write still belongs to those lines (#289).
const CLOSING_WINDOW_S: f64 = 30.0;

/// A verdict that only asks for one more launch (#748).
pub fn waiting_verdict(rep: Option<&V>) -> bool {
    rep.map(|r| txt(at(r, "verdict"))).unwrap_or_default().ends_with("play once and check again.")
}

pub fn crashed_waiting(module: &str) -> String {
    format!(
        "ReShade loaded, and the game crashed before the add-on got going - Windows recorded the fault{}",
        if module.is_empty() { ".".to_string() } else { format!(" in {module}.") }
    )
}

/// Was the game on its way out when Windows recorded this fault? (#289)
///
/// LIMIT: an engine that catches its own crash and exits in order writes the
/// same ending, and a fault in its teardown then reads as one from closing.
pub fn fault_while_closing(core: &dyn Core, install_dir: &str, crash: &V) -> PyResult<bool> {
    let d = install_dir;
    let caught = |e: &PyErr| e.isa("OSError") || e.isa("TypeError") || e.isa("ValueError");
    let route;
    let lines: Vec<String>;
    {
        let r = (|| -> PyResult<Option<(String, Vec<String>)>> {
            let route = txt(&dget(&or_dict(core.call("diagnose._manifest", vec![json!(d)])?), "path")?);
            let f = if route == "standalone" {
                // #744: one file for every game: only this folder's when it
                // is the only standalone install.
                if truthy(&core.call("diagnose.chain._other_standalone", vec![json!(d)])?) {
                    return Ok(None);
                }
                dlss5_diagnose_model::standalone_log()?
            } else if route == "optiscaler" {
                let o = core.call("diagnose._opti_log", vec![json!(d)])?;
                if truthy(&o) {
                    pstr(&o)
                } else {
                    pj(d, "OptiScaler.log")
                }
            } else {
                return Ok(None);
            };
            // Windows gives the fault in whole seconds and the file's time
            // has a fraction.
            let st = py::os::mtime(std::path::Path::new(&f)).map_err(|e| PyErr::new("OSError", e.to_string()))?;
            let after = event_epoch(&txt(at(crash, "when"))) - st;
            if !(-1.0..=CLOSING_WINDOW_S).contains(&after) {
                return Ok(None);
            }
            let data = (|| -> std::io::Result<Vec<u8>> {
                use std::io::{Read, Seek, SeekFrom};
                let mut fh = std::fs::File::open(&f)?;
                let end = fh.seek(SeekFrom::End(0))?;
                fh.seek(SeekFrom::Start(end.saturating_sub(4096)))?;
                let mut b = vec![];
                fh.read_to_end(&mut b)?;
                Ok(b)
            })()
            .map_err(|e| PyErr::new("OSError", e.to_string()))?;
            let text = py::text::decode_replace(&data);
            let ls = py::splitlines(&text).into_iter().filter(|l| !py::strip(l).is_empty()).map(String::from).collect();
            Ok(Some((route, ls)))
        })();
        match r {
            Ok(Some((a, b))) => {
                route = a;
                lines = b;
            }
            Ok(None) => return Ok(false),
            Err(e) if caught(&e) => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    let last = &lines[lines.len().saturating_sub(4)..];
    if route == "standalone" {
        return Ok(last.iter().any(|ln| SA_CLOSING.iter().any(|k| ln.contains(k))));
    }
    if last.iter().any(|ln| OPTI_UNLOAD.iter().any(|k| ln.contains(k))) {
        return Ok(true);
    }
    Ok(last.iter().any(|ln| ln.contains("TryDestroyNGXParameters"))
        && lines[lines.len().saturating_sub(40)..].iter().any(|ln| ln.contains("ReleaseFeature")))
}

pub const CLOSING_FAULT_NOTE: &str = "        OptiScaler's log or the standalone add-on's ends with the game releasing its DLSS resources, tearing its graphics device down, or OptiScaler unloading - what the log shows when a game is on its way out - and Windows recorded the fault within seconds of that. It is read as a fault from closing, after the session, and does not count against the result.";

/// Report.add(level, title, detail) on a report held as JSON.
pub fn rep_add(rep: &mut V, level: &str, title: &str, detail: &str) -> PyResult<()> {
    match rep.get_mut("findings") {
        Some(V::Array(a)) => {
            a.push(json!({"level": level, "title": title, "detail": detail}));
            Ok(())
        }
        _ => Err(PyErr::new("AttributeError", "findings")),
    }
}

/// The fault that is not counted still goes on the record: a finding, and
/// the sentence for the screen.
pub fn note_closing_fault(rep: Option<&mut V>, crash: &V) -> String {
    let m = txt(at(crash, "module"));
    let exe = crash.get("exe").map(pstr).unwrap_or_else(|| "the game".into());
    let when = crash.get("when").map(pstr).unwrap_or_else(|| "?".into());
    let said = format!(
        "Windows recorded {exe} faulting{} at {when} UTC, as the game closed - not counted.",
        if m.is_empty() { String::new() } else { format!(" in {m}") }
    );
    if let Some(rep) = rep {
        // once: the watcher's answer and a late "did it work?" can meet on one report
        let have = items(at(rep, "findings")).iter().any(|f| at(f, "title").as_str() == Some(said.as_str()));
        if !have {
            let _ = rep_add(rep, "info", &said, &split_ws(CLOSING_FAULT_NOTE));
        }
    }
    said
}

/// A fault of this session that ended it - not one recorded as it closed.
pub fn crash_counts(core: &dyn Core, crash: &V, install_dir: &str) -> PyResult<bool> {
    Ok(crash_is_this_session(core, crash, install_dir) && !fault_while_closing(core, install_dir, crash)?)
}

pub fn api_label(api: &str) -> String {
    match api {
        "DX8" => "DirectX 8",
        "DX9" => "DirectX 9",
        "DX10" => "DirectX 10",
        "DX11" => "DirectX 11",
        "DX12" => "DirectX 12",
        _ => api,
    }
    .to_string()
}

/// (route, worked, reports) from a compatibility entry, most reports first.
pub fn route_rows(entry: &V) -> Option<Vec<(String, i64, i64)>> {
    if !truthy(entry) {
        return None;
    }
    let mut rows = vec![];
    if let Some(V::Object(routes)) = entry.get("routes") {
        for (r, v) in routes {
            if let V::Object(_) = v {
                let num = |k: &str| -> Option<i64> {
                    let x = at(v, k);
                    if !truthy(x) {
                        return Some(0);
                    }
                    match x {
                        V::Bool(b) => Some(*b as i64),
                        V::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64)),
                        V::String(s) => py::int::PyInt::parse_str(s).ok().and_then(|i| i.to_i64()),
                        _ => None,
                    }
                };
                let (Some(ok), Some(bad)) = (num("worked"), num("failed")) else { return None };
                let n = ok + bad;
                if n != 0 {
                    rows.push((r.clone(), ok, n));
                }
            }
        }
    }
    rows.sort_by_key(|a| (-a.1, -a.2));
    if rows.is_empty() {
        None
    } else {
        Some(rows)
    }
}

/// list(x or []): TypeError for a truthy non-iterable
pub fn py_list(v: &V) -> PyResult<Vec<V>> {
    match v {
        V::Number(_) | V::Bool(true) => Err(PyErr::new("TypeError", format!("'{}' object is not iterable", py::val::type_name(v)))),
        _ => Ok(items(v)),
    }
}
