//! probe-autopilot: core/autopilot.py's questions, answered by the port.
//! The install, the wait, the stop button and (optionally) the start and
//! the close-wait are scripted; the real start() and wait_closed() run on a
//! scripted process table and clock. Nothing is launched: popen is recorded.
#![allow(clippy::result_large_err)]

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use dlss5_autopilot as ap;
use dlss5_core::probe::serve;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_games::games::Game;
use dlss5_games::testkit::game_of;
use dlss5_installer::{Options, Report};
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

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn sighting_of(v: &Value) -> Sighting {
    let l = &v["loaded"];
    Sighting {
        proc: proc_of(&v["proc"]),
        loaded: Loaded {
            pid: l[0].as_u64().unwrap_or(0) as u32,
            exe: l[1].as_str().unwrap_or("").into(),
            paths: strs(&l[2]),
            refused: l[3].as_str().unwrap_or("").into(),
        },
        ours: strs(&v["ours"]),
        elsewhere: strs(&v["elsewhere"]),
        missing: strs(&v["missing"]),
        graphics: strs(&v["graphics"]),
    }
}

struct Fake {
    snaps: Vec<Vec<Proc>>,
    calls: Cell<usize>,
    clock: Cell<f64>,
    wall: Cell<f64>,
    sleeps: RefCell<Vec<f64>>,
}

impl Sys for Fake {
    fn procs(&self) -> Vec<Proc> {
        let i = self.calls.get();
        self.calls.set(i + 1);
        if self.snaps.is_empty() {
            return Vec::new();
        }
        self.snaps[i.min(self.snaps.len() - 1)].clone()
    }
    fn modules(&self, pid: u32) -> Loaded {
        Loaded { pid, refused: "gone".into(), ..Default::default() }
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
    }
}

struct W<'a> {
    sys: Fake,
    req: &'a Value,
    record: PathBuf,
    popens: RefCell<Vec<Value>>,
}

impl ap::World for W<'_> {
    fn sys(&self) -> &dyn Sys {
        &self.sys
    }
    fn elevated(&self) -> bool {
        self.req["elevated"].as_bool().unwrap_or(false)
    }
    fn reaches_elevated(&self, x64: bool) -> PyResult<bool> {
        let v = &self.req["reaches"];
        if v.as_str() == Some("raise") {
            return Err(PyErr::new("OSError", "registry"));
        }
        Ok(v[if x64 { 1 } else { 0 }].as_bool().unwrap_or(false))
    }
    fn record(&self) -> PathBuf {
        self.record.clone()
    }
    fn popen(&self, argv: &[String], cwd: &str) -> PyResult<()> {
        let mut rec = vec![json!(argv.first().cloned().unwrap_or_default()), json!(cwd)];
        rec.extend(argv.iter().skip(1).map(|a| json!(a)));
        self.popens.borrow_mut().push(Value::Array(rec));
        if let Some(e) = self.req["popen_exc"].as_array() {
            return Err(PyErr::os(e[0].as_str().unwrap_or("OSError"), e[1].as_i64(), None, e[2].as_str().unwrap_or("")));
        }
        Ok(())
    }
}

struct H<'a> {
    req: &'a Value,
    w: &'a W<'a>,
    logs: RefCell<Vec<Value>>,
    installs: RefCell<Vec<Value>>,
    waits: RefCell<Vec<Value>>,
    stops: Cell<usize>,
    closes: Cell<usize>,
    starts: Cell<usize>,
    probed: RefCell<Vec<f64>>,
}

fn nth(v: &Value, i: usize) -> Value {
    match v.as_array() {
        Some(a) if !a.is_empty() => a[i.min(a.len() - 1)].clone(),
        _ => Value::Null,
    }
}

impl ap::Hooks for H<'_> {
    fn install(&self, game: &Game, opt: &Options) -> PyResult<Report> {
        let i = self.installs.borrow().len();
        self.installs.borrow_mut().push(json!([opt.path, opt.opti_proxy]));
        let step = nth(&self.req["installs"], i);
        let man = PathBuf::from(game.install_dir()).join("dlss5-autopilot.json");
        match &step["record"] {
            Value::String(t) => {
                let _ = std::fs::write(&man, t);
            }
            Value::Bool(false) => {
                let _ = std::fs::remove_file(&man);
            }
            _ => {}
        }
        if let Some(e) = step["exc"].as_array() {
            return Err(PyErr::new(e[0].as_str().unwrap_or("RuntimeError"), e[1].as_str().unwrap_or("")));
        }
        Ok(Report { warnings: strs(&step["warnings"]), ..Default::default() })
    }
    fn options(&self, opt: &Options, route: &str) -> PyResult<Options> {
        if self.req["options_exc"].as_str() == Some(route) {
            return Err(PyErr::new("ValueError", "bad options"));
        }
        let mut o = opt.clone();
        o.path = route.to_string();
        Ok(o)
    }
    fn wait(&self, root: &str, ours: &Value, exe: &str, seconds: f64, tick: &mut dyn FnMut() -> bool) -> PyResult<Vec<Sighting>> {
        let i = self.waits.borrow().len();
        self.waits.borrow_mut().push(json!([root, ours, exe, seconds]));
        let step = nth(&self.req["waits"], i);
        for _ in 0..step["ticks"].as_u64().unwrap_or(0) {
            if !tick() {
                return Ok(vec![]);
            }
        }
        Ok(step["seen"].as_array().map(|a| a.iter().map(sighting_of).collect()).unwrap_or_default())
    }
    fn start(&self, game: &Game) -> (bool, String) {
        let i = self.starts.get();
        self.starts.set(i + 1);
        match self.req["starts"].as_array() {
            Some(_) => {
                let s = nth(&self.req["starts"], i);
                (s[0].as_bool().unwrap_or(false), s[1].as_str().unwrap_or("").into())
            }
            None => ap::start(self.w, game),
        }
    }
    fn log(&self, text: &str, kind: &str) {
        self.logs.borrow_mut().push(json!([text, kind]));
    }
    fn stop(&self) -> bool {
        let i = self.stops.get();
        self.stops.set(i + 1);
        nth(&self.req["stops"], i).as_bool().unwrap_or(false)
    }
    fn seconds(&self) -> f64 {
        self.req["seconds"].as_f64().unwrap_or(ap::START_SECONDS)
    }
    fn probe(&self, folder: &str, since: f64) -> PyResult<Option<serde_json::Map<String, Value>>> {
        if self.req["probes"].as_array().is_none() {
            return Ok(dlss5_probe::read(folder, Some(since), None));
        }
        let i = self.probed.borrow().len();
        self.probed.borrow_mut().push(since);
        match nth(&self.req["probes"], i) {
            Value::String(s) if s == "raise" => Err(PyErr::new("OSError", "probe")),
            Value::Object(m) => Ok(Some(m)),
            _ => Ok(None),
        }
    }
    fn probe_seconds(&self) -> f64 {
        self.req["probe_seconds"].as_f64().unwrap_or(ap::PROBE_SECONDS)
    }
    fn closed(&self, folder: &str, exe: &str) -> bool {
        let i = self.closes.get();
        self.closes.set(i + 1);
        match self.req["closes"].as_array() {
            Some(_) => nth(&self.req["closes"], i).as_bool().unwrap_or(false),
            None => ap::wait_closed(self.w, folder, exe, self, ap::CLOSE_SECONDS),
        }
    }
}

fn attempt_json(a: &ap::Attempt) -> Value {
    json!({"route": a.route, "installed": a.installed, "started": a.started, "ours": a.ours, "missing": a.missing,
           "elsewhere": a.elsewhere, "note": a.note, "why": a.why, "no_record": a.no_record, "loaded": a.loaded(),
           "drawing": a.drawing})
}

fn outcome_json(o: &ap::Outcome) -> Value {
    json!({"attempts": o.attempts.iter().map(attempt_json).collect::<Vec<_>>(), "route": o.route, "ok": o.ok,
           "stopped": o.stopped, "installed": o.installed, "left": o.left, "note": o.note(), "tried": o.tried(),
           "summary": ap::summary(o)})
}

fn res(r: PyResult<Value>) -> Value {
    match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e.cls }),
    }
}

fn opt_strs(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|_| strs(v))
}

fn main() {
    serve(|op, req| {
        let _dir = dlss5_net::testkit::setup(req);
        dlss5_core::log::capture(true);
        dlss5_prefs::set_file(PathBuf::from(req["prefs"].as_str().filter(|p| !p.is_empty()).unwrap_or("C:\\dlss5-rustdiff-no-prefs\\settings.json")));
        dlss5_prefs::reset_good();
        let snaps = match req["snaps"].as_array() {
            Some(a) => a.iter().map(|s| s.as_array().map(|x| x.iter().map(proc_of).collect()).unwrap_or_default()).collect(),
            None => vec![],
        };
        let record = PathBuf::from(req["record"].as_str().unwrap_or(""));
        if !record.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&record);
            if let Some(h) = req["record_hex"].as_str().filter(|h| !h.is_empty()) {
                let _ = std::fs::write(&record, dlss5_core::testkit::unhex(h));
            }
        }
        let w = W {
            sys: Fake {
                snaps,
                calls: Cell::new(0),
                clock: Cell::new(req["clock"].as_f64().unwrap_or(1000.0)),
                wall: Cell::new(req["wall"].as_f64().unwrap_or(1.7e9)),
                sleeps: RefCell::new(vec![]),
            },
            req,
            record: record.clone(),
            popens: RefCell::new(vec![]),
        };
        let g = game_of(&req["game"]);
        let data = req["data"].as_str().map(|t| pyjson::loads_py(t).unwrap_or(J::Null));
        let r: PyResult<Value> = match op {
            "plan" => {
                let offer = opt_strs(&req["offer"]);
                let gg = req.get("game").map(|_| &g);
                Ok(json!(ap::plan(
                    req["first"].as_str().unwrap_or(""),
                    offer.as_deref(),
                    data.as_ref(),
                    gg,
                    req["limit"].as_i64().unwrap_or(ap::MAX_ATTEMPTS as i64),
                    req["klass"].as_str().unwrap_or(""),
                    req["driver"].as_str().unwrap_or("")
                )))
            }
            "plan_reasons" => {
                let gg = req.get("game").map(|_| &g);
                Ok(json!(ap::plan_reasons(&strs(&req["offer"]), data.as_ref(), gg, req["klass"].as_str().unwrap_or(""), req["driver"].as_str().unwrap_or(""))))
            }
            "may_start" => {
                let (a, b) = ap::may_start(&w, &g, req["check_running"].as_bool().unwrap_or(false));
                Ok(json!([a, b]))
            }
            "start" => {
                let (a, b) = ap::start(&w, &g);
                Ok(json!([a, b]))
            }
            "names" => Ok(json!(ap::names(&strs(&req["paths"])))),
            "vdf" => {
                fn vj(n: &[(String, ap::Vdf)]) -> Value {
                    Value::Array(
                        n.iter()
                            .map(|(k, v)| match v {
                                ap::Vdf::Map(m) => json!([k, vj(m)]),
                                ap::Vdf::Str(s) => json!([k, s]),
                                ap::Vdf::Int(i) => json!([k, i]),
                            })
                            .collect(),
                    )
                }
                let b = dlss5_core::testkit::unhex(req["hex"].as_str().unwrap_or(""));
                Ok(match ap::vdf_read(&b) {
                    None => Value::Null,
                    Some(top) => {
                        let w: String = ap::vdf_write(&top).iter().map(|x| format!("{x:02x}")).collect();
                        json!([vj(&top), w])
                    }
                })
            }
            "steam_shortcut" => {
                let vdf = req["vdf"].as_str().unwrap_or("").to_string();
                let (ok, text) = ap::steam_shortcut(&vdf, &g, req["running"].as_bool().unwrap_or(false));
                let hx = |p: &str| -> Value {
                    match std::fs::read(p) {
                        Ok(b) if std::path::Path::new(p).is_file() => {
                            json!(b.iter().map(|x| format!("{x:02x}")).collect::<String>())
                        }
                        _ => Value::Null,
                    }
                };
                let mut pa: Vec<(&str, String)> = ap::playnite_action(&g);
                pa.sort();
                let lc = format!("{}\\{}", &vdf[..vdf.rfind('\\').unwrap_or(0)], ap::LOCALCONFIG);
                Ok(json!([ok, text, hx(&vdf), hx(&format!("{vdf}{}", ap::SHORTCUTS_BACKUP)), ap::launch_line(&g),
                          pa.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
                          hx(&lc), hx(&format!("{lc}{}", ap::SHORTCUTS_BACKUP))]))
            }
            "probe_verdict" => {
                dlss5_installer::set_worked_file(req["worked"].as_str().map(PathBuf::from));
                let a = ap::probe_verdict(&g);
                let w = dlss5_installer::worked_file();
                let rec: Option<Value> = std::fs::read(&w).ok().and_then(|b| serde_json::from_slice(&b).ok());
                dlss5_installer::set_worked_file(None);
                let recs = rec.and_then(|r| r.as_object().map(|m| {
                    m.values().map(|v| json!([v["source"], v["versions"]])).collect::<Vec<_>>()
                }));
                Ok(json!([a.map(|(ok, n)| json!([ok, n])), recs]))
            }
            "run" => {
                let h = H {
                    req,
                    w: &w,
                    logs: RefCell::new(vec![]),
                    installs: RefCell::new(vec![]),
                    waits: RefCell::new(vec![]),
                    stops: Cell::new(0),
                    closes: Cell::new(0),
                    starts: Cell::new(0),
                    probed: RefCell::new(vec![]),
                };
                dlss5_installer::set_worked_file(req["worked"].as_str().map(PathBuf::from));
                let r = ap::run(&g, &Options::default(), &strs(&req["routes"]), &w, &h);
                let wf = dlss5_installer::worked_file();
                let rec: Option<Value> = std::fs::read(&wf).ok().and_then(|b| serde_json::from_slice(&b).ok());
                dlss5_installer::set_worked_file(None);
                let worked = rec.and_then(|r| r.as_object().map(|m| {
                    m.values().map(|v| json!([v["source"], v["versions"], v["path"]])).collect::<Vec<_>>()
                }));
                let out = res(r.map(|o| outcome_json(&o)));
                Ok(json!({"out": out, "hooks": *h.logs.borrow(), "installs": *h.installs.borrow(),
                          "waits": *h.waits.borrow(), "stops": h.stops.get(), "closes": h.closes.get(),
                          "probed": *h.probed.borrow(), "worked": worked}))
            }
            _ => return None,
        };
        let log: Vec<Value> = dlss5_core::log::capture(false).into_iter().map(|(l, t)| json!([l, t])).collect();
        let mut v = res(r);
        v["log"] = json!(log);
        v["popens"] = json!(*w.popens.borrow());
        v["sleeps"] = json!(*w.sys.sleeps.borrow());
        v["procs_calls"] = json!(w.sys.calls.get());
        v["record"] = match std::fs::read(&record) {
            Ok(b) if !record.as_os_str().is_empty() => json!(String::from_utf8_lossy(&b)),
            _ => Value::Null,
        };
        Some(v)
    });
}
