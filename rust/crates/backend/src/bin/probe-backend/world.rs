//! What one question's world is: the side folder (every writer must stay in
//! it), the fixed clock, the fake network, and - around the calls that
//! install - the installer's own seams (registry, graphics preferences,
//! GPU, sleep) exactly as _tools/rustdiff/installer.py sets them. Nothing
//! is launched: the autopilot World's popen refuses.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use dlss5_backend::Backend;
use dlss5_core::py::err::{PyErr, PyResult};
use serde_json::{json, Value as V};

pub const NO_LAUNCH: &str = "the diff launches nothing";
pub const OUTSIDE: &str = "the diff writes nothing outside its scratch folder";

/// The calls that write into a game folder: arg 0 is the game (or folder).
const WRITERS: &[&str] = &[
    "installer.install", "installer.uninstall", "autopilot.run", "autopilot.start", "optiscaler.enable_nr",
    "feedcfg.write", "installer.repair", "installer.rollback", "installer.remember_working", "benchmark.request",
    "benchmark.cancel", "autopilot.steam_shortcut",
];

/// Calls that start a program of their own (ffmpeg): refused on both sides.
const LAUNCHES: &[&str] = &["clip.record"];
/// Around these the installer's seams are set (installer.py's world()).
const INSTALLS: &[&str] = &["installer.install", "installer.uninstall", "autopilot.run", "installer.repair", "installer.rollback"];

pub type Cb<'a> = dyn FnMut(&str, Vec<V>) -> PyResult<V> + 'a;
pub type Dispatch<'a> = dyn FnMut(&str, &[V], &mut Cb<'_>) -> PyResult<V> + 'a;

#[derive(Clone)]
pub struct Ctx {
    pub req: Arc<V>,
    /// installs in progress (autopilot.run's install hook is a call inside a call)
    pub depth: Arc<AtomicUsize>,
}

/// How much faster than the wall clock the autopilot's waits run (both
/// sides): a five-minute "watching for the game" is twelve seconds of polls.
pub const FAST: f64 = 25.0;

/// The live process table on a clock that only moves when slept on.
pub struct FastSys {
    clock: std::sync::Mutex<f64>,
}

impl dlss5_watch::Sys for FastSys {
    fn procs(&self) -> Vec<dlss5_watch::Proc> {
        dlss5_watch::Live.procs()
    }
    fn modules(&self, pid: u32) -> dlss5_watch::Loaded {
        dlss5_watch::Live.modules(pid)
    }
    fn monotonic(&self) -> f64 {
        *self.clock.lock().unwrap()
    }
    fn time(&self) -> f64 {
        dlss5_watch::Live.time()
    }
    fn sleep(&self, secs: f64) {
        *self.clock.lock().unwrap() += secs * FAST;
    }
}

/// The autopilot's World here: the live process table on a fast clock, the
/// installer's registry seam, and a launch that refuses.
struct NoLaunch {
    sys: FastSys,
}

impl dlss5_autopilot::World for NoLaunch {
    fn sys(&self) -> &dyn dlss5_watch::Sys {
        &self.sys
    }
    fn elevated(&self) -> bool {
        dlss5_wincrash::elevated()
    }
    fn reaches_elevated(&self, x64: bool) -> PyResult<bool> {
        dlss5_installer::vulkan().reaches_elevated(x64)
    }
    fn record(&self) -> std::path::PathBuf {
        dlss5_watch::record_path()
    }
    fn popen(&self, _argv: &[String], _cwd: &str) -> PyResult<()> {
        Err(PyErr::new("OSError", NO_LAUNCH))
    }
}

fn norm(p: &str) -> String {
    dlss5_core::py::path::abspath(p).trim_end_matches('\\').to_lowercase()
}

pub fn inside(root: &str, p: &str) -> bool {
    let (r, p) = (norm(root), norm(p));
    !r.is_empty() && (p == r || p.starts_with(&format!("{r}\\")))
}

impl Ctx {
    pub fn side(&self) -> String {
        self.req["side"].as_str().unwrap_or("").to_string()
    }

    pub fn backend(&self) -> Arc<Backend> {
        let clock = self.req["clock"].as_f64().unwrap_or(1700000000.5);
        let mono = self.req["mono"].as_f64().unwrap_or(500.0);
        Arc::new(Backend {
            world: Box::new(NoLaunch { sys: FastSys { clock: std::sync::Mutex::new(1000.0) } }),
            clock: Box::new(move || clock),
            mono: Box::new(move || mono),
            ..Backend::live()
        })
    }

    /// Set for the whole question: the fake network over the side's cache.
    pub fn enter(&self) {
        let w = &self.req["world"];
        let net = dlss5_installer::net();
        let fake = dlss5_net::fetch::Fake::new(w.get("net").cloned().unwrap_or(json!({})),
                                               json!({"exc": {"cls": "URLError", "reason": "no network in the diff"}}));
        dlss5_installer::set_net(Some(dlss5_net::Net::new(Box::new(fake), net.cache.clone(), net.api_cache.clone())));
    }

    fn writer_ok(&self, name: &str, args: &[V]) -> PyResult<()> {
        if !WRITERS.contains(&name) {
            return Ok(());
        }
        let a0 = args.first().cloned().unwrap_or(V::Null);
        let dirs: Vec<String> = match &a0 {
            V::Object(_) => {
                let g = dlss5_backend::game_of(&a0);
                vec![g.install_dir(), g.folder.clone()]
            }
            V::String(s) => vec![s.clone()],
            _ => vec![],
        };
        if dirs.iter().any(|d| !inside(&self.side(), d)) {
            return Err(PyErr::new("PermissionError", OUTSIDE));
        }
        Ok(())
    }

    fn seams(&self, on: bool) {
        let w = &self.req["world"];
        if !on {
            dlss5_installer::set_gpu(None, None);
            dlss5_installer::set_running(None);
            dlss5_installer::set_other_gpu(None);
            dlss5_installer::set_registry(None);
            dlss5_installer::set_gpupref(None);
            dlss5_installer::set_no_sleep(false);
            return;
        }
        let gpu = w.get("gpu").map(|g| (g[0].as_str().map(String::from), g[1].as_i64()));
        let nd = w.get("no_dlss").map(|v| v.as_str().map(String::from));
        dlss5_installer::set_gpu(gpu, nd);
        dlss5_installer::set_running(w["running"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()));
        dlss5_installer::set_other_gpu(w["other_gpu"].as_str().map(String::from));
        dlss5_installer::set_registry(Some((dlss5_core::testkit::memory(&w["reg"]), w["elevated"].as_bool().unwrap_or(false))));
        dlss5_installer::set_gpupref(Some(dlss5_gpupref::Memory::default()));
        dlss5_installer::set_no_sleep(true);
    }

    pub fn seams_on(&self) {
        self.seams(true);
    }

    pub fn seams_off(&self) {
        self.seams(false);
    }

    /// One core call in this world: the clock, the writer guard, the
    /// installer's seams around an install.
    pub fn call(
        &self,
        name: &str,
        args: &[V],
        dispatch: &mut Dispatch<'_>,
        cb: &mut dyn FnMut(&str, Vec<V>) -> PyResult<V>,
    ) -> PyResult<V> {
        self.writer_ok(name, args)?;
        if LAUNCHES.contains(&name) {
            return Err(PyErr::new("OSError", NO_LAUNCH));
        }
        let around = INSTALLS.contains(&name);
        if around && self.depth.fetch_add(1, Ordering::SeqCst) == 0 {
            self.seams(true);
        }
        let r = dispatch(name, args, cb);
        if around && self.depth.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.seams(false);
        }
        r
    }
}
