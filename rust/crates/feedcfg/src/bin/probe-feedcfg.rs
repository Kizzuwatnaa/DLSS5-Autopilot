//! probe-feedcfg: core/feedcfg.py's questions, answered by the port.
//!
//! A write question names a scratch folder and what to put there first
//! (`kind`: none, file, readonly, hidden, dir, nodir; `pre`: the file's
//! bytes in hex). Both sides build that same folder, write, and answer with
//! the path and the exact bytes on disk afterwards.


use dlss5_core::probe::{arg, err, ok, path, serve};
use dlss5_feedcfg as fc;
use dlss5_core::py::val as pyval;
use dlss5_core::testkit::{hex, set_attr_bits as set_attrs, unhex};
use serde_json::{json, Value};

/// Build the folder a write question describes.
fn setup(req: &Value, name: &str) -> std::path::PathBuf {
    let d = path(req, "dir");
    dlss5_core::testkit::wipe(&d);
    let kind = arg(req, "kind");
    if kind == "nodir" {
        if let Some(p) = d.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        return d;
    }
    let _ = std::fs::create_dir_all(&d);
    let f = d.join(name);
    match kind {
        "file" | "readonly" | "hidden" => {
            let _ = std::fs::write(&f, unhex(arg(req, "pre")));
            if kind == "readonly" {
                set_attrs(&f, 0x1);
            } else if kind == "hidden" {
                set_attrs(&f, 0x2);
            }
        }
        "dir" => {
            let _ = std::fs::create_dir_all(&f);
        }
        _ => {}
    }
    d
}

fn written(r: Result<std::path::PathBuf, &'static str>) -> Value {
    match r {
        Ok(p) => {
            let bytes = std::fs::read(&p).map(|b| Value::String(hex(&b))).unwrap_or(Value::Null);
            ok(json!({"path": p.to_string_lossy(), "bytes": bytes}))
        }
        Err(e) => err(e),
    }
}

fn opt(req: &Value, k: &str) -> Option<Value> {
    req.get(k).cloned()
}

fn table(t: &[(i64, &str)]) -> Value {
    Value::Array(t.iter().map(|(k, v)| json!([k, v])).collect())
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "number" => {
                let fb = req.get("fallback").and_then(Value::as_f64).unwrap_or(0.0);
                ok(pyval::float_json(fc::number(&req["v"], fb)))
            }
            "read" => {
                let d = setup(req, fc::NAME);
                ok(fc::read(&d.join(fc::NAME)))
            }
            "write" => {
                let d = setup(req, fc::NAME);
                let s = opt(req, "settings");
                let h = opt(req, "host_window");
                written(fc::write(&d, s.as_ref(), h.as_ref()))
            }
            "write_bridge" => {
                let d = setup(req, fc::BRIDGE_NAME);
                let s = opt(req, "settings");
                written(fc::write_bridge(&d, s.as_ref()))
            }
            "describe" => fc::describe(&req["settings"]).map(ok).unwrap_or_else(err),
            "describe_bridge" => fc::describe_bridge(&req["settings"]).map(ok).unwrap_or_else(err),
            "bridge_defaults" => ok(fc::bridge_defaults(pyval::truthy(&req["native"]))),
            "tables" => ok(json!({
                "defaults": fc::defaults(), "presets": table(fc::PRESETS), "hdr": table(fc::HDR),
                "depth": table(fc::DEPTH), "mode": table(fc::MODE), "ofa_grid": table(fc::OFA_GRID),
                "ofa_perf": table(fc::OFA_PERF), "carry": fc::BRIDGE_CARRY,
                "names": [fc::NAME, fc::BRIDGE_NAME, fc::BRIDGE_STAMP]})),
            _ => return None,
        })
    });
}
