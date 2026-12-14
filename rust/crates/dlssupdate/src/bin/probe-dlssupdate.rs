//! probe-dlssupdate: core/dlssupdate.py's questions, answered by the port.
//! Each question rebuilds req["dir"] (files copied from the fixture library,
//! text, hex, attributes), points the settings file and both net caches
//! into it, fixes the clock, and hands in a fake network and process table.
#![allow(clippy::result_large_err)]

use std::fs;
use std::path::{Path, PathBuf};

use dlss5_core::probe::serve;
use dlss5_core::py::err::PyResult;
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_dlssupdate as du;
use dlss5_games::testkit::game_of;
use dlss5_watch::{Loaded, Proc, Sys};
use serde_json::{json, Value};

struct Procs(Vec<Proc>);

impl Sys for Procs {
    fn procs(&self) -> Vec<Proc> {
        self.0.clone()
    }
    fn modules(&self, pid: u32) -> Loaded {
        Loaded { pid, refused: "gone".into(), ..Default::default() }
    }
    fn monotonic(&self) -> f64 {
        0.0
    }
    fn time(&self) -> f64 {
        0.0
    }
    fn sleep(&self, _s: f64) {}
}

fn setup(req: &Value) -> PathBuf {
    let Some(d) = req["dir"].as_str() else { return PathBuf::new() };
    let dir = PathBuf::from(d);
    if dir.exists() {
        clear_attrs(&dir);
    }
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    for it in req["setup"].as_array().cloned().unwrap_or_default() {
        let p = dir.join(it["path"].as_str().unwrap_or(""));
        if it["dir"].as_bool() == Some(true) {
            let _ = fs::create_dir_all(&p);
        } else {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Some(src) = it["copy"].as_str() {
                let _ = fs::copy(src, &p);
            } else if let Some(h) = it["hex"].as_str() {
                let _ = fs::write(&p, dlss5_core::testkit::unhex(h));
            } else {
                let _ = fs::write(&p, it["text"].as_str().unwrap_or(""));
            }
        }
        if let Some(a) = it["attrs"].as_u64().filter(|a| *a != 0) {
            dlss5_core::testkit::set_attr_bits(&p, a as u32);
        }
    }
    dir
}

fn clear_attrs(d: &Path) {
    let Ok(rd) = fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        dlss5_core::testkit::set_attr_bits(&p, 0x80);
        if p.is_dir() {
            clear_attrs(&p);
        }
    }
}

fn opt_j(req: &Value, k: &str) -> Option<J> {
    req[k].as_str().map(|t| pyjson::loads_py(t).unwrap_or(J::Null))
}

fn rep_json(r: &du::Report) -> Value {
    json!({"done": r.done, "skipped": r.skipped, "notes": r.notes, "error": r.error, "refused": r.refused, "ok": r.ok()})
}

fn entries(v: &[du::Entry]) -> Value {
    json!(v.iter().map(|e| { let mut j = e.to_json(); j["path"] = json!(e.path); j }).collect::<Vec<_>>())
}

fn dumps(v: &J) -> Value {
    json!(pyjson::dumps(v, None, true).unwrap_or_default())
}

fn res(r: PyResult<Value>) -> Value {
    match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e.cls }),
    }
}

fn answer(op: &str, req: &Value) -> Option<Value> {
    let dir = setup(req);
    let (net, fake) = dlss5_net::testkit::fake_net(req, &dir);
    dlss5_prefs::set_file(dir.join("settings.json"));
    dlss5_prefs::reset_good();
    let f2 = fake.clone();
    dlss5_prefs::set_sleep(Some(Box::new(move |s| dlss5_net::fetch::Fetcher::sleep(&f2, s))));
    du::set_clock(Some(req["clock"].as_f64().unwrap_or(1.7e9)));
    du::forget_newest();
    dlss5_dlss::forget_walk(None);
    dlss5_core::log::capture(true);
    let procs: Vec<Proc> = req["procs"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| Proc {
                    pid: v[0].as_u64().unwrap_or(0) as u32,
                    ppid: v[1].as_u64().unwrap_or(0) as u32,
                    name: v[2].as_str().unwrap_or("").into(),
                    path: v[3].as_str().unwrap_or("").into(),
                })
                .collect()
        })
        .unwrap_or_default();
    let sys = Procs(procs);
    let w = du::World { net: &net, sys: &sys };
    let g = game_of(&req["game"]);
    if req["prewalk"].as_bool() == Some(true) {
        let _ = dlss5_dlss::walked(&g.folder, Some(&g.install_dir()), &dlss5_dlss::DLSS_FILES);
    }
    let r: PyResult<Value> = match op {
        "seq" => {
            let mut out = Vec::new();
            for st in req["steps"].as_array().cloned().unwrap_or_default() {
                let o = st["do"].as_str().unwrap_or("").to_string();
                match o.as_str() {
                    "copy" => { let _ = fs::copy(s_of(&st, "src"), dir.join(s_of(&st, "path"))); out.push(Value::Null); }
                    "rm" => { let _ = fs::remove_file(dir.join(s_of(&st, "path"))); out.push(Value::Null); }
                    "attrs" => { dlss5_core::testkit::set_attr_bits(&dir.join(s_of(&st, "path")), st["n"].as_u64().unwrap_or(0x80) as u32); out.push(Value::Null); }
                    "text" => { let _ = fs::write(dir.join(s_of(&st, "path")), s_of(&st, "text")); out.push(Value::Null); }
                    _ => out.push(step(&o, &st, &w, &g).unwrap_or_else(|| json!({"err": "unknown"}))),
                }
            }
            Ok(json!(out))
        }
        _ => return step(op, req, &w, &g).map(|v| finish(v, &dir, &fake)),
    };
    Some(finish(res(r), &dir, &fake))
}

fn s_of(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn step(op: &str, req: &Value, w: &du::World, g: &dlss5_games::games::Game) -> Option<Value> {
    let g = g.clone();
    let fams = opt_j(req, "families");
    let cat = opt_j(req, "catalog");
    let s = |k: &str| req[k].as_str().unwrap_or("").to_string();
    let r: PyResult<Value> = match op {
        "load_record" => du::load_record(&g).map(|v| dumps(&J::List(v.iter().map(du::Row::to_j).collect()))),
        "scan" => du::scan(&g, req["fresh"].as_bool().unwrap_or(false)).map(|v| entries(&v)),
        "scan_newest" => du::scan(&g, false).and_then(|v| {
            let n = du::newest(w, cat.as_ref(), false)?;
            let mut out = Vec::new();
            for e in &v {
                let new = n.iter().find(|(f, _)| *f == e.family).map(|(_, x)| x.clone());
                out.push(du::outdated(e, new.as_ref())?);
            }
            Ok(json!({"entries": entries(&v), "outdated": out}))
        }),
        "settle" => du::settle(&g).map(|v| json!(v)),
        "update" => du::update(
            w,
            &g,
            fams.as_ref(),
            req["build"].as_str(),
            req["allow_anticheat"].as_bool().unwrap_or(false),
            cat.as_ref(),
            None,
        )
        .map(|r| rep_json(&r)),
        "restore" => du::restore(w, &g, fams.as_ref()).map(|r| rep_json(&r)),
        "newest" => {
            let mut out = Vec::new();
            for c in req["calls"].as_array().cloned().unwrap_or_default() {
                let catalog = c[0].as_str().map(|t| pyjson::loads_py(t).unwrap_or(J::Null));
                out.push(res(du::newest(w, catalog.as_ref(), c[1].as_bool().unwrap_or(false)).map(|v| {
                    let mut d = pyjson::Dict::new();
                    for (k, x) in v {
                        d.set(J::s(&k), x);
                    }
                    dumps(&J::Dict(d))
                })));
            }
            Ok(json!(out))
        }
        "held" => {
            let mut out = Vec::new();
            for step in req["steps"].as_array().cloned().unwrap_or_default() {
                let gg = game_of(&step["game"]);
                out.push(match step["do"].as_str().unwrap_or("") {
                    "set" => res(du::set_held(&gg, step["on"].as_bool().unwrap_or(false)).map(|_| Value::Null)),
                    _ => json!({"ok": du::held(&gg)}),
                });
            }
            Ok(json!(out))
        }
        "info" => Ok(json!({
            "ac": du::anticheat_info(&g), "running": du::running(w, &g, None),
            "probe": du::probe_write(&s("folder")).replace(&s("dir"), "{dir}"), "hint": du::games_hint(&s("folder")),
        })),
        "text" => Ok(json!({
            "number": du::number(&s("v")), "posix": du::posix_normpath(&s("v")),
            "rel": du::rel_of(&s("folder"), &s("v")), "key": du::key(&s("v")),
        })),
        "cache" => du::load_cache().and_then(|before| {
            if let Some(d) = opt_j(req, "save") {
                du::save_cache(&d)?;
            }
            Ok(json!([dumps(&before), dumps(&du::load_cache()?)]))
        }),
        _ => return None,
    };
    Some(res(r))
}

fn finish(mut v: Value, dir: &Path, fake: &dlss5_net::fetch::Fake) -> Value {
    let log: Vec<Value> = dlss5_core::log::capture(false).into_iter().map(|(l, t)| json!([l, t])).collect();
    v["log"] = json!(log);
    v["files"] = dlss5_net::testkit::listing(dir);
    v["calls"] = json!(fake.calls.lock().unwrap().len());
    let rec = dir.join("g").join(du::RECORD);
    v["record"] = match fs::read(&rec).ok().filter(|_| !dir.as_os_str().is_empty()).ok_or(()) {
        Ok(b) => json!(String::from_utf8_lossy(&b)),
        Err(_) => Value::Null,
    };
    v
}

fn main() {
    serve(answer);
}
