//! probe-components: core/components.py's questions, answered by the port.
#![allow(clippy::result_large_err)]

use std::cell::RefCell;

use dlss5_components as c;
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::probe::serve;
use serde_json::{json, Value};

/// The resolvers as a table: {name: {"v": value} | {"exc": [cls, msg]}},
/// "rhi" for the catalog; every call is counted.
struct Table {
    t: Value,
    driver: String,
    calls: RefCell<Vec<String>>,
}

impl Table {
    fn one(&self, name: &str) -> PyResult<J> {
        self.calls.borrow_mut().push(name.to_string());
        let e = &self.t[name];
        if let Some(x) = e["exc"].as_array() {
            return Err(PyErr::new(x[0].as_str().unwrap_or("RuntimeError"), x[1].as_str().unwrap_or("")));
        }
        if e.is_null() {
            return Err(PyErr::new("RuntimeError", "not in the table"));
        }
        Ok(jv(&e["v"]))
    }
}

impl c::Sources for Table {
    fn resolve(&self, name: &str) -> PyResult<J> {
        self.one(name)
    }
    fn rhi_catalog(&self) -> PyResult<J> {
        self.one("rhi")
    }
    fn driver(&self) -> String {
        self.driver.clone()
    }
}

/// A JSON value handed in as text (so Infinity, NaN and big ints survive).
fn jv(v: &Value) -> J {
    match v.as_str() {
        Some(t) => pyjson::loads_py(t).unwrap_or(J::Null),
        None => J::Null,
    }
}

fn shown(v: &J) -> Value {
    match v {
        J::Str(s) => json!(s),
        other => json!({"repr": pyjson::repr(other)}),
    }
}

fn items(v: &[c::Item]) -> Value {
    json!(v.iter().map(|i| json!([i.name, shown(&i.installed), shown(&i.latest), i.outdated, i.note])).collect::<Vec<_>>())
}

fn res(r: PyResult<Value>) -> Value {
    match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e.cls }),
    }
}

fn main() {
    serve(|op, req| {
        let _dir = dlss5_net::testkit::setup(req);
        c::forget_latest();
        dlss5_core::log::capture(true);
        let tbl = Table { t: req["src"].clone(), driver: req["driver"].as_str().unwrap_or("").into(), calls: RefCell::new(vec![]) };
        let root = req["root"].as_str().unwrap_or("").to_string();
        let r: PyResult<Value> = match op {
            "check" => c::check(&tbl, &root).map(|v| json!({"items": items(&v), "summary": c::summary(&v)})),
            "files_gone" => c::files_gone(&root, &jv(&req["man"])).map(|v| json!(v)),
            "proxy_gone" => c::proxy_gone(&root, &jv(&req["man"])).map(|v| json!(v)),
            "key" => c::key(&jv(&req["v"])).map(|v| json!(v.iter().map(|i| i.to_string()).collect::<Vec<_>>())),
            "before_191" => c::before_191(Some(&jv(&req["v"]))).map(|v| json!(v)),
            "latest" => {
                let mut got = Vec::new();
                for n in req["names"].as_array().cloned().unwrap_or_default() {
                    let n = n.as_str().unwrap_or("").to_string();
                    got.push(match c::latest(&tbl, &n) {
                        Ok(v) => json!({"ok": shown(&v)}),
                        Err(e) => json!({"err": e.cls, "msg": e.msg}),
                    });
                }
                Ok(json!(got))
            }
            "stale" => {
                let roots: Vec<String> =
                    req["roots"].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default();
                Ok(json!(c::stale_counts(&tbl, &roots)))
            }
            _ => return None,
        };
        let log: Vec<Value> = dlss5_core::log::capture(false).into_iter().map(|(l, t)| json!([l, t])).collect();
        let mut v = res(r);
        v["log"] = json!(log);
        v["calls"] = json!(*tbl.calls.borrow());
        Some(v)
    });
}
