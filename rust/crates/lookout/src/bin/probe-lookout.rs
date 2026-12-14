//! probe-lookout: core/lookout.py's questions, answered by the port.
//! The process table is scripted (one snapshot per procs() call), the clock
//! moves only when the run loop waits, and the stop event sets itself
//! after req["waits"] waits.
#![allow(clippy::result_large_err)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use dlss5_core::probe::serve;
use dlss5_core::py::err::PyErr;
use dlss5_games::testkit::game_of;
use dlss5_lookout::{Event, Lookout, Waiter};
use dlss5_watch::{Loaded, Proc, Sighting, Sys};
use serde_json::{json, Value};

fn proc_of(v: &Value) -> Proc {
    Proc {
        pid: v[0].as_u64().unwrap_or(0) as u32,
        ppid: v[1].as_u64().unwrap_or(0) as u32,
        name: v[2].as_str().unwrap_or("").into(),
        path: v[3].as_str().unwrap_or("").into(),
    }
}

fn procs_of(v: &Value) -> Vec<Proc> {
    v.as_array().map(|a| a.iter().map(proc_of).collect()).unwrap_or_default()
}

fn sighting_json(s: &Sighting) -> Value {
    let p = &s.proc;
    let l = &s.loaded;
    json!({"proc": [p.pid, p.ppid, p.name, p.path], "loaded": [l.pid, l.exe, l.paths, l.refused],
           "ours": s.ours, "elsewhere": s.elsewhere, "missing": s.missing, "graphics": s.graphics})
}

struct Clock {
    clock: f64,
    wall: f64,
}

struct Fake {
    snaps: Vec<Vec<Proc>>,
    calls: Mutex<usize>,
    mods: Value,
    t: Arc<Mutex<Clock>>,
}

impl Sys for Fake {
    fn procs(&self) -> Vec<Proc> {
        let mut c = self.calls.lock().unwrap();
        let i = *c;
        *c += 1;
        if self.snaps.is_empty() {
            return Vec::new();
        }
        self.snaps[i.min(self.snaps.len() - 1)].clone()
    }
    fn modules(&self, pid: u32) -> Loaded {
        let v = &self.mods[pid.to_string()];
        if v.is_null() {
            return Loaded { pid, refused: "gone".into(), ..Default::default() };
        }
        Loaded {
            pid,
            exe: v[0].as_str().unwrap_or("").into(),
            paths: v[1].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            refused: v[2].as_str().unwrap_or("").into(),
        }
    }
    fn monotonic(&self) -> f64 {
        self.t.lock().unwrap().clock
    }
    fn time(&self) -> f64 {
        self.t.lock().unwrap().wall
    }
    fn sleep(&self, s: f64) {
        let mut t = self.t.lock().unwrap();
        t.clock += s;
        t.wall += s;
    }
}

struct FakeStop {
    left: Mutex<i64>,
    waits: Mutex<Vec<f64>>,
    t: Arc<Mutex<Clock>>,
}

impl Waiter for FakeStop {
    fn is_set(&self) -> bool {
        *self.left.lock().unwrap() <= 0
    }
    fn wait(&self, secs: f64) {
        self.waits.lock().unwrap().push(secs);
        let mut t = self.t.lock().unwrap();
        t.clock += secs;
        t.wall += secs;
        *self.left.lock().unwrap() -= 1;
    }
}

fn record_setup(req: &Value) -> PathBuf {
    let p = PathBuf::from(req["record"].as_str().unwrap_or(""));
    dlss5_core::testkit::set_attrs(&p, false, false);
    let _ = std::fs::remove_file(&p);
    let _ = std::fs::remove_dir_all(&p);
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Some(h) = req["record_hex"].as_str() {
        let _ = std::fs::write(&p, dlss5_core::testkit::unhex(h));
    }
    p
}

fn record_after(p: &PathBuf) -> Value {
    match std::fs::read(p) {
        Ok(b) => json!(String::from_utf8_lossy(&b)),
        Err(_) => Value::Null,
    }
}

fn event_json(e: &Event) -> Value {
    match e {
        Event::Started { folder, sighting } => json!(["started", folder, sighting.as_deref().map(sighting_json)]),
        Event::Closed { folder, seconds } => json!(["closed", folder, seconds]),
    }
}

fn main() {
    serve(|op, req| {
        let _dir = dlss5_net::testkit::setup(req);
        dlss5_core::log::capture(true);
        let t = Arc::new(Mutex::new(Clock {
            clock: req["clock"].as_f64().unwrap_or(1000.0),
            wall: req["wall"].as_f64().unwrap_or(1.7e9),
        }));
        let snaps = match req["snaps"].as_array() {
            Some(a) => a.iter().map(procs_of).collect(),
            None => vec![procs_of(&req["procs"])],
        };
        let sys = Arc::new(Fake { snaps, calls: Mutex::new(0), mods: req["modules"].clone(), t: t.clone() });
        let record = record_setup(req);
        let events: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let ev2 = events.clone();
        let raise_on: Vec<u64> = req["raise_on"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).collect()).unwrap_or_default();
        let on_event = Box::new(move |e: &Event| {
            let mut v = ev2.lock().unwrap();
            v.push(event_json(e));
            if raise_on.contains(&(v.len() as u64 - 1)) {
                return Err(PyErr::new("RuntimeError", "the window is gone"));
            }
            Ok(())
        });
        let lk = Arc::new(Lookout::new(
            on_event,
            req["poll"].as_f64().unwrap_or(dlss5_lookout::POLL),
            req["settle"].as_f64().unwrap_or(dlss5_lookout::SETTLE),
            sys,
            record.clone(),
        ));
        let games: Vec<_> = req["games"].as_array().map(|a| a.iter().map(game_of).collect()).unwrap_or_default();
        let n = lk.set_games(&games);
        let jobs: Vec<Value> = lk.jobs().iter().map(|(k, j)| json!([k, j.folder, j.ours, j.exe])).collect();
        let r = match op {
            "set_games" => json!({"n": n, "count": lk.count(), "jobs": jobs}),
            "run" => {
                let stop = FakeStop { left: Mutex::new(req["waits"].as_i64().unwrap_or(10)), waits: Mutex::new(vec![]), t: t.clone() };
                lk.run(&stop);
                let running: Vec<Value> =
                    lk.running.lock().unwrap().iter().map(|(k, r)| json!([k, r.since, r.read, r.exe])).collect();
                let waits = stop.waits.lock().unwrap().clone();
                json!({"n": n, "jobs": jobs, "events": *events.lock().unwrap(), "waits": waits,
                       "running": running, "record": record_after(&record)})
            }
            "threads" => {
                let mut seen = vec![lk.alive()];
                lk.start();
                seen.push(lk.alive());
                lk.start();
                seen.push(lk.alive());
                lk.stop();
                seen.push(lk.alive());
                lk.start();
                seen.push(lk.alive());
                lk.stop();
                seen.push(lk.alive());
                json!(seen)
            }
            _ => return None,
        };
        let log: Vec<Value> = dlss5_core::log::capture(false).into_iter().map(|(l, t)| json!([l, t])).collect();
        Some(json!({"ok": r, "log": log}))
    });
}
