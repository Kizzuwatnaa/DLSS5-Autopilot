#![allow(clippy::result_large_err, clippy::type_complexity)]
//! probe-reportout: core/reportout.py's questions, answered by the port.
//! File names carry the clock; the diff masks the stamp on both sides.

use std::path::{Path, PathBuf};

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pj, J};
use dlss5_core::testkit as tk;
use dlss5_reportout as r;
use serde_json::{json, Value};

struct Sa(String);

impl dlss5_diagnose::Machine for Sa {
    fn standalone_log(&self) -> PyResult<String> {
        Ok(dlss5_core::py::path::pathlib_str(&self.0))
    }
    fn layer_state(&self, _: &J) -> PyResult<(bool, bool)> {
        Ok((true, true))
    }
    fn user_data_roots(&self) -> Vec<String> {
        Vec::new()
    }
    fn name_clash(&self) -> PyResult<Option<String>> {
        Ok(None)
    }
    fn reaches_elevated(&self, _: bool) -> PyResult<bool> {
        Ok(false)
    }
    fn start_flags(&self, _: &str) -> String {
        String::new()
    }
    fn elevated(&self) -> bool {
        false
    }
    fn driver_version(&self) -> Option<String> {
        None
    }
    fn watch_record(&self) -> PathBuf {
        PathBuf::from("nope")
    }
    fn inspect(&self, _: &str, _: &Value, _: &str) -> PyResult<Vec<dlss5_watch::Sighting>> {
        Ok(Vec::new())
    }
    fn installs(&self) -> PyResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn last_crash(&self, _: &str, _: f64) -> Option<dlss5_wincrash::Crash> {
        None
    }
    fn now(&self) -> f64 {
        0.0
    }
}

/// report-<slug>-YYYYMMDD-HHMMSS.<ext> with the stamp masked
fn mask(p: &Path) -> Value {
    let n = dlss5_core::py::name(p);
    let masked = match n.rfind('.') {
        Some(dot) if dot >= 16 => format!("{}STAMP{}", &n[..dot - 15], &n[dot..]),
        _ => n.clone(),
    };
    json!([dlss5_core::py::name(p.parent().unwrap_or(Path::new(""))), masked])
}

fn entries(p: &Path) -> Value {
    match dlss5_core::py::zip::ZipFile::open(p) {
        Ok(mut z) => {
            let names = z.namelist();
            let mut out = Vec::new();
            for n in names {
                let ct = z.getinfo(&n).map(|i| i.compress_type).unwrap_or(0);
                let data = z.read(&n).map(|d| tk::hex(&d)).unwrap_or_else(|e| format!("!{}", e.cls));
                out.push(json!([n, ct, data]));
            }
            Value::Array(out)
        }
        Err(e) => json!(format!("!{}", e.cls)),
    }
}

fn outcome(v: &Value) -> Result<bool, PyErr> {
    match v {
        Value::String(s) if s == "raise" => Err(PyErr::new("RuntimeError", "x")),
        other => Ok(dlss5_core::py::val::truthy(other)),
    }
}

fn main() {
    serve(|op, req| {
        let a = |k: &str| req[k].as_str().unwrap_or("").to_string();
        Some(match op {
            "slug" => ok(r::slug(&{
                let v = pj::from_serde(&req["name"]);
                if v.truthy() {
                    pj::py_str(&v)
                } else {
                    String::new()
                }
            })),
            "line_for" => ok(r::line_for(
                req["cut"].as_bool().unwrap_or(false),
                req["opened"].as_bool().unwrap_or(false),
                req["clip_ok"].as_bool().unwrap_or(false),
                None,
            )),
            "save_text" => match r::save_text(&a("body"), &a("name")) {
                Ok(Some(p)) => {
                    let data = std::fs::read(&p).map(|d| tk::hex(&d)).unwrap_or_default();
                    ok(json!([mask(&p), data]))
                }
                Ok(None) => ok(Value::Null),
                Err(e) => err(&e.cls),
            },
            "save_zip" => {
                let m = Sa(a("standalone_log"));
                let dir = req["dir"].as_str();
                match r::save_zip(&m, &a("body"), dir, &a("name")) {
                    Ok(Some(p)) => ok(json!([mask(&p), entries(&p)])),
                    Ok(None) => ok(Value::Null),
                    Err(e) => err(&e.cls),
                }
            }
            "probe_excerpt" => ok(r::probe_excerpt(req["dir"].as_str())),
            "read_cross" => {
                // the zip the Python side wrote, read with the port's reader
                let d = r::reports_dir();
                let tag = format!("report-{}-", a("tag"));
                let mut hits: Vec<PathBuf> = std::fs::read_dir(&d)
                    .map(|rd| {
                        rd.flatten()
                            .map(|e| e.path())
                            .filter(|p| {
                                let n = dlss5_core::py::name(p);
                                n.starts_with(&tag) && n.ends_with(".py.zip")
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                hits.sort();
                match hits.last() {
                    Some(p) => ok(entries(p)),
                    None => ok(Value::Null),
                }
            }
            "deliver" => {
                let clip_v = req["clip"].clone();
                let open_v = req["opener"].clone();
                let link_v = req["link"].clone();
                let clip = move |_: &str| outcome(&clip_v);
                let opener = move |_: &str| outcome(&open_v);
                let link = move |_: bool| -> Result<(String, bool), PyErr> {
                    match &link_v {
                        Value::Array(x) => Ok((x[0].as_str().unwrap_or("").to_string(), x[1].as_bool().unwrap_or(false))),
                        _ => Err(PyErr::new("RuntimeError", "x")),
                    }
                };
                let lk: Option<&dyn Fn(bool) -> Result<(String, bool), PyErr>> =
                    if req["link"].is_null() { None } else { Some(&link) };
                match r::deliver(&a("body"), &a("url"), req["cut"].as_bool().unwrap_or(false), &clip, &opener, &a("name"), lk) {
                    Ok(d) => ok(json!({
                        "cut": d.cut, "opened": d.opened, "clip_ok": d.clip_ok,
                        "saved": d.saved.as_deref().map(mask), "text": d.text,
                    })),
                    Err(e) => err(&e.cls),
                }
            }
            _ => return None,
        })
    });
}
