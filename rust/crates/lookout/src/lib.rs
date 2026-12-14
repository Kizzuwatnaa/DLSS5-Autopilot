//! core/lookout.py: the watcher - which of our installed games starts, and
//! when it closes. Keeps watching every folder we installed into and says
//! two things through a callback:
//!
//! ```text
//! ("started", folder, sighting)   the game is up and settled
//! ("closed", folder, seconds)     it is gone again, after `seconds`
//! ```
//!
//! It only reads the process table and, once per start, one game's module
//! list. It writes nothing into any game folder; the sighting goes where
//! watch::remember always puts it. The process table and the clock come
//! through watch::Sys, the stop event through `Waiter`.
#![allow(clippy::result_large_err)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use dlss5_core::log;
use dlss5_core::py::err::PyResult;
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::py::path as pp;
use dlss5_games::games::Game;
use dlss5_watch::{self as watch, Sighting, Sys};
use serde_json::Value;

/// seconds between process snapshots
pub const POLL: f64 = 4.0;
/// after a start, before the module list is read
pub const SETTLE: f64 = 8.0;
/// a start shorter than this is a crash at launch or a launcher hop
pub const MIN_PLAY: f64 = 20.0;

#[derive(Clone, Debug)]
pub enum Event {
    Started { folder: String, sighting: Option<Box<Sighting>> },
    Closed { folder: String, seconds: f64 },
}

#[derive(Clone, Debug)]
pub struct Job {
    pub folder: String,
    pub ours: Value,
    pub exe: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Running {
    pub since: f64,
    pub read: bool,
    pub exe: String,
}

/// threading.Event: is_set / wait(timeout) / set.
pub trait Waiter: Send + Sync {
    fn is_set(&self) -> bool;
    fn wait(&self, secs: f64);
}

#[derive(Default)]
pub struct StopEvent {
    flag: Mutex<bool>,
    cv: Condvar,
}

impl StopEvent {
    pub fn set(&self) {
        *self.flag.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

impl Waiter for StopEvent {
    fn is_set(&self) -> bool {
        *self.flag.lock().unwrap()
    }
    fn wait(&self, secs: f64) {
        let g = self.flag.lock().unwrap();
        if *g {
            return;
        }
        let _ = self.cv.wait_timeout(g, std::time::Duration::from_secs_f64(secs.max(0.0)));
    }
}

/// the thread, its stop event, and whether it has ended
type Worker = (JoinHandle<()>, Arc<StopEvent>, Arc<AtomicBool>);

pub type OnEvent = Box<dyn Fn(&Event) -> PyResult<()> + Send + Sync>;

pub struct Lookout {
    pub on_event: OnEvent,
    pub poll: f64,
    pub settle: f64,
    pub sys: Arc<dyn Sys + Send + Sync>,
    /// watch.RECORD
    pub record: PathBuf,
    folders: Mutex<Vec<(String, Job)>>,
    tick_lock: Mutex<()>,
    /// key -> {"since", "read", "exe"}
    pub running: Mutex<Vec<(String, Running)>>,
    thread: Mutex<Option<Worker>>,
}

/// os.path.normcase(str(Path(folder)))
pub fn key(folder: &str) -> String {
    pp::normcase(&pp::pathlib_str(folder))
}

fn pymax(a: f64, b: f64) -> f64 {
    // max(a, b) keeps the first when they are equal or b is NaN
    if b > a {
        b
    } else {
        a
    }
}

impl Lookout {
    pub fn new(on_event: OnEvent, poll: f64, settle: f64, sys: Arc<dyn Sys + Send + Sync>, record: PathBuf) -> Lookout {
        Lookout {
            on_event,
            poll: pymax(1.0, poll),
            settle: pymax(0.0, settle),
            sys,
            record,
            folders: Mutex::new(Vec::new()),
            tick_lock: Mutex::new(()),
            running: Mutex::new(Vec::new()),
            thread: Mutex::new(None),
        }
    }

    /// Watch the install folders of these games that have our install record.
    pub fn set_games(&self, games: &[Game]) -> usize {
        let mut want: Vec<(String, Job)> = Vec::new();
        for g in games {
            let r = (|| -> PyResult<Option<(String, Job)>> {
                if g.exe.is_none() || !g.installed()? {
                    return Ok(None);
                }
                let root = g.install_dir();
                let man = match dlss5_installer::previous_manifest(&root)? {
                    Some(m) if m.truthy() => m,
                    _ => return Ok(None),
                };
                let files = pyjson::jget(&man, "files")?.cloned().unwrap_or(J::Null);
                let files = if files.truthy() { pyjson::iter_j(&files)? } else { vec![] };
                let exe = match pyjson::jget(&man, "exe")? {
                    Some(v) if v.truthy() => pyjson::py_str(v),
                    _ => String::new(),
                };
                let name = g.name.py_str();
                Ok(Some((key(&root), Job { folder: root, ours: pyjson::to_serde(&J::List(files)), exe, name })))
            })();
            if let Ok(Some((k, job))) = r {
                match want.iter_mut().find(|(x, _)| *x == k) {
                    Some(slot) => slot.1 = job,
                    None => want.push((k, job)),
                }
            }
        }
        let n = want.len();
        *self.folders.lock().unwrap() = want;
        n
    }

    pub fn count(&self) -> usize {
        self.folders.lock().unwrap().len()
    }

    pub fn jobs(&self) -> Vec<(String, Job)> {
        self.folders.lock().unwrap().clone()
    }

    pub fn start(self: &Arc<Self>) {
        let mut t = self.thread.lock().unwrap();
        if let Some((_, stop, done)) = t.as_ref() {
            if !done.load(Ordering::SeqCst) && !stop.is_set() {
                return;
            }
        }
        // A fresh event per thread: switched off and on again within one
        // poll, the old thread was still alive, start() returned, and the
        // old thread then woke to its set event and ended - the rail said
        // "watching" with nothing watching.
        let stop = Arc::new(StopEvent::default());
        let done = Arc::new(AtomicBool::new(false));
        let me = Arc::clone(self);
        let (s2, d2) = (Arc::clone(&stop), Arc::clone(&done));
        let h = std::thread::Builder::new()
            .name("dlss5-lookout".into())
            .spawn(move || {
                me.run(&*s2);
                d2.store(true, Ordering::SeqCst);
            })
            .expect("thread");
        *t = Some((h, stop, done));
    }

    pub fn stop(&self) {
        if let Some((_, stop, _)) = self.thread.lock().unwrap().as_ref() {
            stop.set();
        }
    }

    pub fn alive(&self) -> bool {
        match self.thread.lock().unwrap().as_ref() {
            Some((_, stop, done)) => !done.load(Ordering::SeqCst) && !stop.is_set(),
            None => false,
        }
    }

    pub fn run(&self, stop: &dyn Waiter) {
        while !stop.is_set() {
            {
                // one tick at a time: an old thread still finishing its last
                // tick must not read the same close as the new one
                let _g = self.tick_lock.lock().unwrap_or_else(|e| e.into_inner());
                if !stop.is_set() {
                    if let Err(e) = self.tick() {
                        log::exception("the watcher", &e); // never takes the tool down
                    }
                }
            }
            let pending = self.running.lock().unwrap().iter().any(|(_, r)| !r.read);
            stop.wait(if !pending { self.poll } else { self.poll.min(1.0) });
        }
    }

    pub fn tick(&self) -> PyResult<()> {
        let jobs = self.jobs();
        if jobs.is_empty() {
            return Ok(());
        }
        let ps = self.sys.procs();
        let now = self.sys.monotonic();
        for (k, job) in jobs {
            let up = !watch::from_folder(&*self.sys, &job.folder, Some(&ps), &job.exe).is_empty();
            let state = self.running.lock().unwrap().iter().find(|(x, _)| *x == k).map(|(_, r)| r.clone());
            if up && state.is_none() {
                self.running.lock().unwrap().push((k, Running { since: now, read: false, exe: job.exe.clone() }));
                continue;
            }
            if let (true, Some(st)) = (up, &state) {
                if !st.read && now - st.since >= self.settle {
                    if let Some(slot) = self.running.lock().unwrap().iter_mut().find(|(x, _)| *x == k) {
                        slot.1.read = true;
                    }
                    let found = watch::inspect(&*self.sys, &job.folder, &job.ours, &job.exe).unwrap_or_default();
                    if let Some(s) = found.first() {
                        if let Err(e) = watch::remember(&job.folder, s, self.sys.time(), &self.record) {
                            log::exception("recording what the game loaded", &e);
                        }
                    }
                    (self.on_event)(&Event::Started { folder: job.folder.clone(), sighting: found.into_iter().next().map(Box::new) })?;
                    continue;
                }
            }
            if let (false, Some(st)) = (up, state) {
                self.running.lock().unwrap().retain(|(x, _)| *x != k);
                let played = now - st.since;
                if played >= MIN_PLAY || st.read {
                    (self.on_event)(&Event::Closed { folder: job.folder.clone(), seconds: played })?;
                }
            }
        }
        Ok(())
    }
}
