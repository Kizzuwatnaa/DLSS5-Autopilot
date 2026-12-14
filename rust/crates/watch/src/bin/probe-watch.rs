//! probe-watch: core/watch.py's questions, answered by the port. The live
//! questions read this machine's process table; the rest run on a process
//! table, module lists and a clock the request describes.
#![allow(clippy::result_large_err)]

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Mutex;

use dlss5_core::probe::{arg, err, ok, serve};
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::py::err::PyResult;
use dlss5_core::testkit::{hex, unhex};
use dlss5_watch::{self as watch, Loaded, Proc, RecState, Sighting, Sys};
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

fn proc_json(p: &Proc) -> Value {
    json!([p.pid, p.ppid, p.name, p.path])
}

fn loaded_json(l: &Loaded) -> Value {
    json!([l.pid, l.exe, l.paths, l.refused])
}

fn sighting_json(s: &Sighting) -> Value {
    json!({"proc": proc_json(&s.proc), "loaded": loaded_json(&s.loaded), "ours": s.ours,
           "elsewhere": s.elsewhere, "missing": s.missing, "graphics": s.graphics})
}

fn loaded_of(pid: u32, v: &Value) -> Loaded {
    Loaded {
        pid,
        exe: v[0].as_str().unwrap_or("").into(),
        paths: v[1].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
        refused: v[2].as_str().unwrap_or("").into(),
    }
}

struct Fake<'a> {
    snaps: Vec<Vec<Proc>>,
    calls: Cell<usize>,
    mods: Value,
    clock: Cell<f64>,
    wall: Cell<f64>,
    sleeps: RefCell<Vec<f64>>,
    max_sleeps: usize,
    state: Option<&'a Mutex<RecState>>,
}

impl<'a> Fake<'a> {
    fn new(req: &Value, state: Option<&'a Mutex<RecState>>) -> Fake<'a> {
        let snaps = match req["snaps"].as_array() {
            Some(a) => a.iter().map(procs_of).collect(),
            None => vec![procs_of(&req["procs"])],
        };
        Fake {
            snaps,
            calls: Cell::new(0),
            mods: req["modules"].clone(),
            clock: Cell::new(req["clock"].as_f64().unwrap_or(1000.0)),
            wall: Cell::new(req["wall"].as_f64().unwrap_or(1.7e9)),
            sleeps: RefCell::new(Vec::new()),
            max_sleeps: req["max_sleeps"].as_u64().unwrap_or(50) as usize,
            state,
        }
    }
}

impl Sys for Fake<'_> {
    fn procs(&self) -> Vec<Proc> {
        let i = self.calls.get();
        self.calls.set(i + 1);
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
        loaded_of(pid, v)
    }
    fn monotonic(&self) -> f64 {
        self.clock.get()
    }
    fn time(&self) -> f64 {
        self.wall.get()
    }
    fn sleep(&self, s: f64) {
        self.sleeps.borrow_mut().push(s);
        self.clock.set(self.clock.get() + s);
        self.wall.set(self.wall.get() + s);
        if self.sleeps.borrow().len() >= self.max_sleeps {
            if let Some(st) = self.state {
                st.lock().unwrap().stop = true;
            }
        }
    }
}

fn sightings(r: PyResult<Vec<Sighting>>) -> Value {
    match r {
        Ok(v) => ok(v.iter().map(sighting_json).collect::<Vec<_>>()),
        Err(e) => err(&e.cls),
    }
}

/// The record file: req["record"] is its path; req["record_hex"] its
/// starting bytes (absent: no file), req["record_dir"] makes it a folder.
fn record_setup(req: &Value) -> PathBuf {
    let p = PathBuf::from(arg(req, "record"));
    let _ = std::fs::remove_file(&p);
    let _ = std::fs::remove_dir_all(&p);
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if req["record_dir"].as_bool() == Some(true) {
        let _ = std::fs::create_dir_all(&p);
    } else if let Some(h) = req["record_hex"].as_str() {
        let _ = std::fs::write(&p, unhex(h));
    }
    if req["record_hidden"].as_bool() == Some(true) {
        dlss5_core::testkit::set_attrs(&p, false, true);
    }
    p
}

fn record_after(p: &PathBuf) -> Value {
    dlss5_core::testkit::set_attrs(p, false, false);
    match std::fs::read(p) {
        Ok(b) => json!(hex(&b)),
        Err(_) => Value::Null,
    }
}

fn with_env<T>(req: &Value, f: impl FnOnce() -> T) -> T {
    let keys = ["SystemRoot", "windir"];
    let saved: Vec<Option<std::ffi::OsString>> = keys.iter().map(std::env::var_os).collect();
    for k in keys {
        let v = &req["env"][k];
        if v.is_string() {
            std::env::set_var(k, v.as_str().unwrap());
        } else if req["env"].get(k).is_some() {
            std::env::remove_var(k);
        }
    }
    let r = f();
    for (k, v) in keys.iter().zip(saved) {
        match v {
            Some(x) => std::env::set_var(k, x),
            None => std::env::remove_var(k),
        }
    }
    r
}

fn sighting_of(v: &Value) -> Sighting {
    let strs = |k: &str| -> Vec<String> {
        v[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
    };
    let l = &v["loaded"];
    Sighting {
        proc: proc_of(&v["proc"]),
        loaded: loaded_of(l[0].as_u64().unwrap_or(0) as u32, &json!([l[1], l[2], l[3]])),
        ours: strs("ours"),
        elsewhere: strs("elsewhere"),
        missing: strs("missing"),
        graphics: strs("graphics"),
    }
}

fn dumps(j: &J) -> Value {
    match pyjson::dumps(j, None, true) {
        Ok(s) => ok(s),
        Err(c) => err(c),
    }
}

fn main() {
    serve(|op, req| {
        with_env(req, || -> Option<Value> { Some(match op {
            "live_proc" => {
                let pid = req["pid"].as_u64().unwrap_or(0) as u32;
                ok(watch::procs().iter().find(|p| p.pid == pid).map(proc_json))
            }
            "live_image" => ok(watch::image_path(req["pid"].as_u64().unwrap_or(0) as u32)),
            "live_modules" => ok(loaded_json(&watch::modules(req["pid"].as_u64().unwrap_or(0) as u32))),
            "by_name" => ok(loaded_of(1, &json!(["", req["paths"], ""])).by_name(arg(req, "name"))),
            "graphics_of" => ok(watch::graphics_of(&loaded_of(1, &json!(["", req["paths"], ""])))),
            "under" => ok(watch::is_under(arg(req, "path"), arg(req, "folder"))),
            "same_file" => ok(watch::same_file(arg(req, "a"), arg(req, "b"))),
            "windows_file" => ok(watch::windows_file(arg(req, "path"))),
            "other_process" => ok(watch::other_process(arg(req, "rel"))),
            "normcase" => ok(watch::normcase(arg(req, "s"))),
            "process_names" => {
                let (a, b) = watch::process_names(&req["files"]);
                ok(json!([a, b]))
            }
            "essential" => match watch::essential(&req["name"], &req["proxy"], &req["also"]) {
                Ok(b) => ok(b),
                Err(e) => err(&e.cls),
            },
            "from_folder" => {
                let f = Fake::new(req, None);
                let all = if req["all_none"].as_bool() == Some(true) { None } else { Some(f.snaps[0].clone()) };
                let got = watch::from_folder(&f, arg(req, "folder"), all.as_deref(), arg(req, "exe"));
                ok(json!({"procs": got.iter().map(proc_json).collect::<Vec<_>>(), "calls": f.calls.get()}))
            }
            "inspect" => {
                let f = Fake::new(req, None);
                sightings(watch::inspect(&f, arg(req, "folder"), &req["ours"], arg(req, "exe")))
            }
            "settle" => match pyjson::loads(arg(req, "rec_text")) {
                Ok(rec) => dumps(&watch::settle(&rec, &req["files"])),
                Err(_) => err("JSONDecodeError"),
            },
            "remember" => {
                let p = record_setup(req);
                let r = watch::remember(arg(req, "folder"), &sighting_of(&req["sighting"]), req["now"].as_f64().unwrap_or(0.0), &p);
                let rec = record_after(&p);
                json!({"ok": r.is_ok(), "err": r.err().map(|e| e.cls), "record": rec})
            }
            "last_sighting" => {
                let p = record_setup(req);
                let r = watch::last_sighting(arg(req, "folder"), req["since"].as_f64().unwrap_or(0.0), &p);
                record_after(&p);
                match r {
                    Ok(j) => dumps(&j),
                    Err(e) => err(&e.cls),
                }
            }
            "recorder_run" => {
                let p = record_setup(req);
                let rec = watch::Recorder::new(req["every"].as_f64().unwrap_or(4.0), req["settle"].as_f64().unwrap_or(8.0));
                for j in req["jobs"].as_array().cloned().unwrap_or_default() {
                    if rec.add_job(j[0].as_str().unwrap_or(""), &j[1], j[2].as_str().unwrap_or("")).is_err() {
                        return Some(err("TypeError"));
                    }
                }
                let f = Fake::new(req, Some(&rec.state));
                watch::run_loop(&f, &rec.state, rec.every, rec.settle, &p);
                let st = rec.state.lock().unwrap();
                json!({"ok": {
                    "sleeps": *f.sleeps.borrow(),
                    "seen": st.seen.iter().map(|(k, t)| json!([k, t])).collect::<Vec<_>>(),
                    "want": st.want.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
                    "calls": f.calls.get(),
                    "record": record_after(&p),
                }})
            }
            "wait_for" => {
                let f = Fake::new(req, None);
                let script: Vec<Value> = req["ticks"].as_array().cloned().unwrap_or_default();
                let log: RefCell<Vec<Value>> = RefCell::new(Vec::new());
                let mut tick = |w: f64, p: Option<&Proc>| -> bool {
                    let n = log.borrow().len();
                    log.borrow_mut().push(json!([w, p.map(proc_json)]));
                    let v = script.get(n).or(script.last()).cloned().unwrap_or(Value::Null);
                    v != Value::Bool(false)
                };
                let use_tick = req["ticks"].is_array();
                let r = watch::wait_for(
                    &f,
                    arg(req, "folder"),
                    &req["ours"],
                    arg(req, "exe"),
                    req["seconds"].as_f64().unwrap_or(300.0),
                    req["settle"].as_f64().unwrap_or(6.0),
                    if use_tick { Some(&mut tick) } else { None },
                );
                let s = sightings(r);
                json!({"r": s, "ticks": *log.borrow(), "sleeps": *f.sleeps.borrow(), "calls": f.calls.get()})
            }
            _ => return None,
        })})
    });
}
