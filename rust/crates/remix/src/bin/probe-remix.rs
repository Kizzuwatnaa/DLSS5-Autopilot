//! probe-remix: core/remix.py's questions, answered by the port.

use std::path::PathBuf;

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py;
use dlss5_remix as remix;
use dlss5_core::py::val::{str_of as py_str, truthy};
use serde_json::{json, Value};

fn s(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Path(x): a str is read the way pathlib reads it, anything else is a
/// TypeError.
fn path(req: &Value, key: &str) -> Result<PathBuf, Value> {
    match &req[key] {
        Value::String(x) => Ok(py::norm(x)),
        _ => Err(err("TypeError")),
    }
}

/// The file's bytes after a write, as latin-1 text; None when absent.
fn after(p: &std::path::Path) -> Value {
    match std::fs::read(p) {
        Ok(b) => Value::String(b.iter().map(|&c| c as char).collect()),
        Err(_) => Value::Null,
    }
}

fn pyerr(e: remix::PyErr) -> Value {
    err(e.0)
}

fn answer(op: &str, req: &Value) -> Result<Value, Value> {
    Ok(match op {
        "find_runtime" => ok(remix::find_runtime(&path(req, "path")?).map(|p| s(&p))),
        "is_remix_game" => ok(remix::is_remix_game(&path(req, "path")?)),
        "runtime_flavour" => ok(remix::runtime_flavour(&path(req, "path")?)),
        "enable_key" => match &req["flavour"] {
            Value::String(f) => remix::enable_key(f).map(ok).unwrap_or_else(pyerr),
            Value::Array(_) | Value::Object(_) => err("TypeError"),
            _ => err("ValueError"),
        },
        "conf_path" => ok(s(&remix::conf_path(&path(req, "game")?, &path(req, "trex")?))),
        "log_path" => ok(s(&remix::log_path(&path(req, "path")?))),
        "set_option" => {
            let p = path(req, "path")?;
            let value = if req.get("value").is_some() { py_str(&req["value"]) } else { "True".into() };
            match remix::set_option_k(&p, req["key"].as_str(), &value) {
                Ok(b) => ok(json!([b, after(&p)])),
                Err(e) => pyerr(e),
            }
        }
        "remove_option" => {
            let p = path(req, "path")?;
            let had = req.get("had").map(truthy).unwrap_or(true);
            match remix::remove_option_k(&p, req["key"].as_str(), had) {
                Ok(b) => ok(json!([b, after(&p)])),
                Err(e) => pyerr(e),
            }
        }
        "ends_with_newline" => ok(remix::ends_with_newline(&path(req, "path")?)),
        "option_set" => remix::option_set_k(&path(req, "path")?, req["key"].as_str()).map(ok).unwrap_or_else(pyerr),
        "consts" => ok(json!({
            "TREX": remix::TREX, "RUNTIME_DLL": remix::RUNTIME_DLL,
            "REMIX_NVNGX": remix::REMIX_NVNGX, "DLSSNR": remix::DLSSNR,
            "CONF": remix::CONF, "LOG": remix::LOG,
            "UPLIFT": remix::UPLIFT, "NEURAL": remix::NEURAL,
            "PREFIX": remix::PREFIX.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            "LOADED": remix::LOADED, "INITIALISED": remix::INITIALISED,
            "NR_LOADED": remix::NR_LOADED, "NR_INACTIVE": remix::NR_INACTIVE,
            "FAILURES": remix::FAILURES.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        })),
        "findall" => {
            let re = match req["re"].as_str().unwrap_or("") {
                "created" => remix::created_re(),
                "evaluated" => remix::nr_evaluated_re(),
                _ => remix::nr_skipped_re(),
            };
            let text = req["text"].as_str().unwrap_or("");
            let all = remix::findall(re, text);
            // findall with one group gives the strings, not 1-tuples
            if re.captures_len() == 2 {
                ok(all.into_iter().map(|mut g| g.remove(0)).collect::<Vec<_>>())
            } else {
                ok(all)
            }
        }
        _ => return Ok(Value::Null),
    })
}

fn main() {
    serve(|op, req| match answer(op, req) {
        Ok(Value::Null) => None,
        Ok(v) => Some(v),
        Err(e) => Some(e),
    });
}
