//! The window's decisions, without the window: core/ui/ctl_library.py,
//! ctl_dlss.py, ctl_video.py and ctl_watch.py.
//!
//! In Python these are mixins of one App object; here they are one `Ctl`
//! with a part per module (`lib`, `dlss`, `video`, `watch`) and an `impl Ctl`
//! block in each module file. A controller never draws: it talks to the
//! window through the View traits and to the machine through the Core
//! traits, and both are passed into every call.
//!
//! - `View` (here) is what every controller needs from the window: the
//!   shell's status/busy lines, dialogs, the log pane, redraws, the page on
//!   screen, starting background work (`spawn`) and timers (`after`), and
//!   the few things the game page (ctl_game, another crate) owns - the
//!   shown game, the job flag, open_game, forget_diagnosis. Each module
//!   adds its own trait on top (LibraryView, DlssView, VideoView, WatchView);
//!   the egui layer implements `Window`, all of them.
//! - `Core` (here) is what every controller asks the machine; each module
//!   adds LibraryCore, DlssCore, VideoCore, WatchCore. `Backend` is all of
//!   them. Values the Python code tests for truth or indexes come back as
//!   `J` (Python's value model), so a hand-edited or odd answer is read the
//!   way Python reads it.
//!
//! Threads and `root.after` are a worker abstraction: `View::spawn` takes a
//! `Job` that runs off the window thread with the Backend and a poster;
//! what it posts is a `Msg`, handed back to `Ctl::handle` on the window
//! thread (app.py's _pump). `View::after` takes a `Timer`, handed back to
//! `Ctl::timer` when due. probe-ctl runs both synchronously, step by step.

#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

pub mod dlss;
pub mod library;
pub mod media;
pub mod video;
pub mod watch;

use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

pub use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json as pj;
pub use dlss5_core::py::json::{Dict, J};
pub use dlss5_diagnose_model::{Finding, Report};
pub use dlss5_dlssupdate::{Entry, Report as UReport};
pub use dlss5_games::{Game, Name};

// ------------------------------------------------------------------ games

/// A game as the window holds it: one object shared by the library, the
/// workers and the pages, so a worker's enrich() is seen everywhere and
/// `is` is pointer identity - as in Python.
#[derive(Clone)]
pub struct G(pub Arc<RwLock<Game>>);

impl G {
    pub fn new(g: Game) -> G {
        G(Arc::new(RwLock::new(g)))
    }
    /// Python's `is`.
    pub fn is(&self, o: &G) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
    pub fn r(&self) -> RwLockReadGuard<'_, Game> {
        self.0.read().unwrap_or_else(|e| e.into_inner())
    }
    pub fn w(&self) -> RwLockWriteGuard<'_, Game> {
        self.0.write().unwrap_or_else(|e| e.into_inner())
    }
    pub fn name(&self) -> String {
        self.r().name.py_str()
    }
    pub fn folder(&self) -> String {
        self.r().folder.clone()
    }
    pub fn exe(&self) -> Option<String> {
        self.r().exe.clone()
    }
    pub fn has_exe(&self) -> bool {
        self.r().exe.is_some()
    }
    /// str(g.exe)
    pub fn exe_str(&self) -> String {
        self.exe().unwrap_or_else(|| "None".into())
    }
    pub fn install_dir(&self) -> String {
        self.r().install_dir()
    }
    pub fn installed(&self) -> bool {
        self.r().installed().unwrap_or(false)
    }
    pub fn bitness(&self) -> J {
        self.r().bitness.clone()
    }
    pub fn api(&self) -> J {
        self.r().api.clone()
    }
    pub fn source(&self) -> J {
        self.r().source.clone()
    }
    pub fn kind_is(&self, k: &str) -> bool {
        self.r().kind.as_str() == Some(k)
    }
    /// The rows' key: (str(folder), str(exe)).
    pub fn key(&self) -> (String, String) {
        (self.folder(), self.exe_str())
    }
}

/// WindowsPath ==
pub fn same_path(a: &str, b: &str) -> bool {
    dlss5_core::py::path::eq(a, b)
}

pub fn opt_path_eq(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => same_path(x, y),
        (None, None) => true,
        _ => false,
    }
}

// ------------------------------------------------------------------ rows

/// The compatibility rows: (folder, exe) -> False or the 6-tuple, in
/// insertion order (library.save writes them in this order).
pub type Rows = Vec<((String, String), J)>;

pub fn row_get<'a>(rows: &'a Rows, k: &(String, String)) -> Option<&'a J> {
    rows.iter().find(|(x, _)| x == k).map(|(_, v)| v)
}

pub fn row_set(rows: &mut Rows, k: (String, String), v: J) {
    if let Some(slot) = rows.iter_mut().find(|(x, _)| *x == k) {
        slot.1 = v;
    } else {
        rows.push((k, v));
    }
}

pub fn row_pop(rows: &mut Rows, k: &(String, String)) {
    rows.retain(|(x, _)| x != k);
}

// ------------------------------------------------------------------ J helpers

pub fn ji(v: i64) -> J {
    J::Int(PyInt::from_i64(v))
}

pub fn js(v: &str) -> J {
    J::s(v)
}

pub fn jdict(pairs: Vec<(&str, J)>) -> J {
    let mut d = Dict::new();
    for (k, v) in pairs {
        d.set(js(k), v);
    }
    J::Dict(d)
}

/// d.get(k) on a value known to be a dict; None for anything else.
pub fn dget<'a>(d: &'a J, k: &str) -> Option<&'a J> {
    match d {
        J::Dict(x) => x.get_str(k),
        _ => None,
    }
}

/// d.get(k) with Python's AttributeError on a non-dict.
pub fn get_py<'a>(d: &'a J, k: &str) -> PyResult<Option<&'a J>> {
    match d {
        J::Dict(x) => Ok(x.get_str(k)),
        o => Err(PyErr::new("AttributeError", format!("'{}' object has no attribute 'get'", o.type_name()))),
    }
}

pub fn dset(d: &mut J, k: &str, v: J) {
    if let J::Dict(x) = d {
        x.set(js(k), v);
    }
}

pub fn is_dict(v: &J) -> bool {
    matches!(v, J::Dict(_))
}

pub fn truthy(v: Option<&J>) -> bool {
    v.map(|x| x.truthy()).unwrap_or(false)
}

/// str(v)
pub fn pstr(v: &J) -> String {
    pj::py_str(v)
}

/// `x or ""` then str(): what `str(d.get(k) or "")` reads.
pub fn str_or_empty(v: Option<&J>) -> String {
    match v {
        Some(x) if x.truthy() => pstr(x),
        _ => String::new(),
    }
}

pub fn jeq(a: &J, b: &J) -> bool {
    pj::py_eq(a, b)
}

/// An object from a JSON answer read by attribute (SimpleNamespace):
/// a missing attribute is AttributeError.
pub fn attr<'a>(ns: &'a J, name: &str) -> PyResult<&'a J> {
    dget(ns, name).ok_or_else(|| PyErr::new("AttributeError", format!("object has no attribute '{name}'")))
}

/// `for x in v` over a JSON value.
pub fn iter_j(v: &J) -> PyResult<Vec<J>> {
    pj::iter_j(v)
}

/// `a, b = v`
pub fn unpack2(v: &J) -> PyResult<(J, J)> {
    let items = iter_j(v)?;
    if items.len() != 2 {
        return Err(PyErr::new("ValueError", "unpack"));
    }
    let mut it = items.into_iter();
    Ok((it.next().unwrap(), it.next().unwrap()))
}

pub fn plural(n: usize) -> &'static str {
    if n != 1 {
        "s"
    } else {
        ""
    }
}

/// installer.cause_of(e): why it stopped, in one line.
pub fn first_line(e: &PyErr) -> String {
    dlss5_installer::cause_of(&e.msg, &e.cls)
}

/// isinstance(e, (sources.RateLimited, sources.Unavailable))
pub fn is_fetch_refusal(e: &PyErr) -> bool {
    e.cls == "RateLimited" || e.cls == "Unavailable"
}

// ------------------------------------------------------------------ messages

/// A cover read on a worker, for `_on_cover`.
pub struct CoverDone {
    pub key: String,
    pub buf: Option<Vec<u8>>,
    pub w: i64,
    pub h: i64,
    pub accent: J,
    pub kind: String,
    /// an icon's own size (the icon's buf is (bytes, size, size))
    pub icon: i64,
}

/// What a worker hands back to the window thread: app.py's queue
/// messages, one variant per `_on_<kind>`.
pub enum Msg {
    Log(String, String),
    Rechecked(u64, Rows, Vec<String>),
    Shared(J),
    Art(String),
    Cover(CoverDone),
    Picture(String, String, String),
    Scan(String),
    Scanned(Vec<G>, Rows),
    ScanFail(String),
    Stale(J),
    UpdatedAll(usize, Vec<G>, usize, String),
    DlssRunning(J),
    DlssOne(String, J),
    DlssSeen(J),
    DlssScanned(J),
    DlssProg(String, i64),
    DlssDone(String, String, UReport, Option<J>),
    VProg(J),
    VFail(String),
    VideoReady(G),
    VDone(String, J),
    Sources(J, J),
    Captured(String, f64),
    CapFail(String),
    Look(String, String),
    LookDiag(String, Report, J, Option<J>, J),
    Tray(String),
    /// ("clippoll", (folder, clip or "", error or "")): one in-game clip check
    ClipPoll(String, String, String),
    /// ("mirror", (what, data)): DLSS 5 on any window (video.rs)
    Mirror(video::MirrorMsg),
}

impl Msg {
    /// The queue message's kind in app.py.
    pub fn kind(&self) -> &'static str {
        match self {
            Msg::Log(..) => "log",
            Msg::Rechecked(..) => "rechecked",
            Msg::Shared(..) => "shared",
            Msg::Art(..) => "art",
            Msg::Cover(..) => "cover",
            Msg::Picture(..) => "picture",
            Msg::Scan(..) => "scan",
            Msg::Scanned(..) => "scanned",
            Msg::ScanFail(..) => "scanfail",
            Msg::Stale(..) => "stale",
            Msg::UpdatedAll(..) => "updated_all",
            Msg::DlssRunning(..) => "dlssrunning",
            Msg::DlssOne(..) => "dlssone",
            Msg::DlssSeen(..) => "dlssseen",
            Msg::DlssScanned(..) => "dlssscanned",
            Msg::DlssProg(..) => "dlssprog",
            Msg::DlssDone(..) => "dlssdone",
            Msg::VProg(..) => "vprog",
            Msg::VFail(..) => "vfail",
            Msg::VideoReady(..) => "video_ready",
            Msg::VDone(..) => "vdone",
            Msg::Sources(..) => "sources",
            Msg::Captured(..) => "captured",
            Msg::CapFail(..) => "capfail",
            Msg::Look(..) => "look",
            Msg::LookDiag(..) => "lookdiag",
            Msg::Tray(..) => "tray",
            Msg::ClipPoll(..) => "clippoll",
            Msg::Mirror(..) => "mirror",
        }
    }
}

/// Background work: runs off the window thread with the Backend, posts
/// what it found.
pub type Job = Box<dyn FnOnce(&dyn Backend, &mut dyn FnMut(Msg)) + Send>;

/// A `root.after` callback.
pub enum Timer {
    LibrarySoon,
    RememberLibrary,
    DlssBackground,
    DlssAfterLibrary,
    VideoPaint,
    CaptureVerify { target: String, folder: String, t0: f64 },
    TryGo { token: u64, g: G, route: String, routes: Vec<J>, deadline: f64 },
    CheckGo { token: u64, g: G, deadline: f64 },
    TrayToast(watch::Toast),
    /// the watcher's once-a-second look for an in-game clip request
    ClipPoll { folder: String },
    /// the mirror's own timers (video.rs)
    Mirror(video::MirrorTimer),
}

// ------------------------------------------------------------------ the traits

/// What every controller needs from the window.
pub trait View {
    fn status(&mut self, text: &str);
    /// the shell's busy line; "" clears it
    fn busy(&mut self, text: &str);
    fn error(&mut self, title: &str, text: &str);
    fn info(&mut self, title: &str, text: &str);
    /// a modal yes/no; true for yes
    fn ask(&mut self, title: &str, text: &str, yes: &str, no: &str, danger: bool) -> bool;
    fn show(&mut self, page: &str);
    /// a line in the log pane, tag "", "ok", "warn", "err", "head"
    fn write(&mut self, text: &str, tag: &str);
    /// redraw `page` when it is on screen; soft keeps the scroll place
    fn refresh(&mut self, page: &str, soft: bool);
    /// the page on screen, "" for none
    fn page(&self) -> String;
    fn spawn(&mut self, job: Job);
    fn after(&mut self, ms: u64, t: Timer);
    // what the app and the game page (ctl_game) hold
    /// the window-wide job flag (App.busy)
    fn job_busy(&self) -> bool;
    fn set_job_busy(&mut self, on: bool);
    /// what that job is (App.action); "" with busy on is "update all"
    fn job_action(&self) -> String;
    fn set_job_action(&mut self, a: &str);
    /// the game whose page is open (App.game)
    fn shown_game(&self) -> Option<G>;
    fn open_game(&mut self, g: &G);
    fn offer_crash_report(&mut self);
    fn forget_diagnosis(&mut self);
}

pub trait Window: View + library::LibraryView + dlss::DlssView + video::VideoView + watch::WatchView {}
impl<T: View + library::LibraryView + dlss::DlssView + video::VideoView + watch::WatchView + ?Sized> Window for T {}

/// What every controller asks the machine.
pub trait Core: Send + Sync {
    fn log_exception(&self, msg: &str);
    fn log_write(&self, text: &str);
    fn time(&self) -> f64;
    fn monotonic(&self) -> f64;
    /// traceback.format_exc() for an error a worker caught; the window
    /// offers a crash report when the text holds "Traceback"
    fn format_exc(&self, e: &PyErr) -> String;
    /// prefs.get(key); None when the key is absent (the caller's default)
    fn prefs_get(&self, key: &str) -> Option<J>;
    fn prefs_set(&self, key: &str, v: &J) -> PyResult<()>;
    /// gpu.detect() as (card, sm)
    fn gpu_detect(&self) -> PyResult<J>;
    fn driver_version(&self) -> PyResult<J>;
    fn community_cached(&self) -> PyResult<J>;
    /// dlss.detect(...) as a dict of the Support's fields
    #[allow(clippy::too_many_arguments)]
    fn dlss_detect(&self, install_dir: &str, folder: &str, api: &J, bits: &J, sm: &J, driver: &J, shared: &J,
                   exe: &str) -> PyResult<J>;
    /// diagnose._manifest(folder)
    fn manifest(&self, install_dir: &str) -> PyResult<J>;
}

pub trait Backend: Core + library::LibraryCore + dlss::DlssCore + video::VideoCore + watch::WatchCore {}
impl<T: Core + library::LibraryCore + dlss::DlssCore + video::VideoCore + watch::WatchCore + ?Sized> Backend for T {}

// ------------------------------------------------------------------ the controller

pub struct Ctl {
    pub lib: library::Lib,
    pub dlss: dlss::Dlss,
    pub video: video::Video,
    pub watch: watch::Watch,
}

impl Ctl {
    /// The four inits in App's order.
    pub fn new(c: &dyn Backend) -> PyResult<Ctl> {
        let lib = library::Lib::new(c);
        let video = video::Video::default();
        let watch = watch::Watch::new(c);
        let dlss = dlss::Dlss::default();
        Ok(Ctl { lib, dlss, video, watch })
    }

    /// One queue message, as app.py's _pump hands it to `_on_<kind>`.
    pub fn handle(&mut self, m: Msg, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        match m {
            Msg::Log(t, tag) => {
                v.write(&t, &tag);
                Ok(())
            }
            Msg::Rechecked(gen, rows, folders) => self.on_rechecked(v, c, gen, rows, folders),
            Msg::Shared(d) => self.on_shared(v, d),
            Msg::Art(f) => self.on_art(v, &f),
            Msg::Cover(cd) => self.on_cover(v, c, cd),
            Msg::Picture(n, k, s) => self.on_picture(v, &n, &k, &s),
            Msg::Scan(t) => {
                v.busy(&t.to_lowercase());
                Ok(())
            }
            Msg::Scanned(gs, rows) => self.on_scanned(v, c, gs, rows),
            Msg::ScanFail(t) => self.on_scanfail(v, &t),
            Msg::Stale(d) => self.on_stale(v, d),
            Msg::UpdatedAll(n, done, sk, st) => self.on_updated_all(v, c, n, done, sk, st),
            Msg::DlssRunning(now) => self.on_dlssrunning(v, c, now),
            Msg::DlssOne(f, row) => self.on_dlssone(v, c, f, row),
            Msg::DlssSeen(p) => {
                self.on_dlssseen(v, p);
                Ok(())
            }
            Msg::DlssScanned(d) => self.on_dlssscanned(v, c, d),
            Msg::DlssProg(f, p) => {
                self.on_dlssprog(v, &f, p);
                Ok(())
            }
            Msg::DlssDone(f, w, rep, row) => self.on_dlssdone(v, c, f, w, rep, row),
            Msg::VProg(p) => {
                self.on_vprog(v, p);
                Ok(())
            }
            Msg::VFail(t) => self.on_vfail(v, &t),
            Msg::VideoReady(g) => self.on_video_ready(v, c, g),
            Msg::VDone(w, p) => self.on_vdone(v, c, &w, &p),
            Msg::Sources(a, b) => self.on_sources(v, a, b),
            Msg::Captured(t, t0) => self.on_captured(v, c, t, t0),
            Msg::CapFail(t) => {
                v.write(&format!("!! capture: {t}"), "err");
                v.error(&dlss5_i18n::t!("video.capture_title"), &t);
                Ok(())
            }
            Msg::Look(kind, folder) => self.on_look(v, c, &kind, &folder),
            Msg::LookDiag(f, rep, off, crash, meas) => self.on_lookdiag(v, c, f, rep, off, crash, meas),
            Msg::Tray(ev) => self.on_tray(v, c, &ev),
            Msg::ClipPoll(f, out, err) => self.on_clippoll(v, f, out, err),
            Msg::Mirror(m) => self.on_mirror(v, c, m),
        }
    }

    /// A `root.after` callback, due.
    pub fn timer(&mut self, t: Timer, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        match t {
            Timer::LibrarySoon => {
                self.lib.lib_job = false;
                v.refresh("library", true);
                Ok(())
            }
            Timer::RememberLibrary => self.remember_library(c),
            Timer::DlssBackground => {
                self.dlss_background(v, c);
                Ok(())
            }
            Timer::DlssAfterLibrary => {
                self.dlss_after_library_again(v, c);
                Ok(())
            }
            Timer::VideoPaint => {
                self.video_paint(v);
                Ok(())
            }
            Timer::CaptureVerify { target, folder, t0 } => self.capture_verify(v, c, &target, &folder, t0),
            Timer::TryGo { token, g, route, routes, deadline } => {
                self.try_go(v, c, token, g, route, routes, deadline);
                Ok(())
            }
            Timer::CheckGo { token, g, deadline } => {
                self.check_go(v, c, token, g, deadline);
                Ok(())
            }
            Timer::TrayToast(t) => {
                v.toast(&t);
                Ok(())
            }
            Timer::ClipPoll { folder } => {
                self.clip_tick(v, &folder);
                Ok(())
            }
            Timer::Mirror(t) => self.mirror_timer(v, c, t),
        }
    }
}
