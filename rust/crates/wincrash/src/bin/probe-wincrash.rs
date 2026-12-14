//! probe-wincrash: core/wincrash.py's questions, answered by the port.

use std::cell::RefCell;

use dlss5_core::probe::{arg, err, ok, serve};
use dlss5_core::py;
use dlss5_wincrash as wc;
use dlss5_core::py::val::{str_of as py_str, truthy};
use serde_json::{json, Value};

fn crash(v: &Value) -> Option<wc::Crash> {
    if v.is_null() {
        return None;
    }
    let f = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Some(wc::Crash { when: f("when"), exe: f("exe"), module: f("module"), code: f("code"), provider: f("provider") })
}

fn written(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().map(py_str).collect()).unwrap_or_default()
}

/// (exe_name or "").strip(), or the AttributeError a non-str raises.
fn exe_arg(v: &Value) -> Result<String, &'static str> {
    if !truthy(v) {
        return Ok(String::new());
    }
    v.as_str().map(|s| py::strip(s).to_string()).ok_or("AttributeError")
}

fn since_arg(v: &Value) -> wc::Since {
    if !truthy(v) {
        return wc::Since::Off;
    }
    match v {
        Value::Bool(_) => wc::Since::At(1.0),
        Value::Number(n) => wc::Since::At(n.as_f64().unwrap_or(0.0)),
        _ => wc::Since::NotANumber,
    }
}

/// int(within_days), as a float to keep huge values; default 14.
fn days_arg(req: &Value) -> Result<f64, &'static str> {
    let Some(v) = req.get("days") else { return Ok(14.0) };
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i as f64);
            }
            let f = n.as_f64().unwrap_or(0.0);
            if f.is_nan() {
                Err("ValueError")
            } else if f.is_infinite() {
                Err("OverflowError")
            } else {
                Ok(f.trunc())
            }
        }
        Value::String(s) => wc::py_int_str(s),
        _ => Err("TypeError"),
    }
}

fn crash_json(c: Option<wc::Crash>) -> Value {
    c.map(|c| serde_json::to_value(c).unwrap()).unwrap_or(Value::Null)
}

fn last(req: &Value, fetch: impl FnOnce(&str) -> String) -> Result<Option<wc::Crash>, &'static str> {
    let exe = exe_arg(&req["exe"])?;
    wc::last_crash_with(&exe, since_arg(&req["since"]), days_arg(req), fetch)
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "base" => ok(wc::base(arg(req, "name"))),
            "made_by" => ok(wc::made_by(arg(req, "module"))),
            "runs_as_admin" => {
                let f = &req["flags"];
                ok(wc::runs_as_admin(&if truthy(f) { py_str(f) } else { String::new() }))
            }
            "ours" => ok(crash(&req["crash"]).map(|c| c.ours(&written(&req["written"])))),
            "ambiguous" => ok(crash(&req["crash"]).map(|c| c.ambiguous(arg(req, "proxy")))),
            "describe" => {
                let c = crash(&req["crash"]);
                ok(wc::describe(c.as_ref(), arg(req, "proxy"), &written(&req["written"])))
            }
            "script" => ok(wc::script(req["days"].as_i64().unwrap_or(14))),
            "last_crash_rec" => {
                let out = arg(req, "out").to_string();
                let seen = RefCell::new(None::<String>);
                let r = last(req, |s| {
                    *seen.borrow_mut() = Some(s.to_string());
                    out
                });
                match r {
                    Ok(c) => ok(json!({"crash": crash_json(c), "script": seen.into_inner()})),
                    Err(e) => err(e),
                }
            }
            "last_crash_live" => {
                let raw = RefCell::new(None::<String>);
                let r = last(req, |s| {
                    let o = wc::ps(s);
                    *raw.borrow_mut() = Some(o.clone());
                    o
                });
                match r {
                    Ok(c) => ok(json!({"crash": crash_json(c), "raw": raw.into_inner()})),
                    Err(e) => err(e),
                }
            }
            "start_flags" => {
                let p = &req["path"];
                ok(wc::start_flags(&if truthy(p) { py_str(p) } else { String::new() }))
            }
            "elevated" => ok(wc::elevated()),
            _ => return None,
        })
    });
}
