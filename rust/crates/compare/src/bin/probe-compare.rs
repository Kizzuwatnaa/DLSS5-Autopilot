//! probe-compare: core/compare.py's questions, answered by the port.

use dlss5_compare as cmp;
use dlss5_core::probe::{arg, err, ok, serve};
use dlss5_core::py::int::PyInt;
use dlss5_prefs::R;
use serde_json::{json, Value};

fn r(x: R<Value>) -> Value {
    match x {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

fn ij(i: &PyInt) -> Value {
    match i.to_i64() {
        Some(v) => json!(v),
        None => json!(i.to_string()),
    }
}

fn main() {
    serve(|op, req| {
        let p = || arg(req, "path");
        Some(match op {
            "save_path" => ok(cmp::save_path(p())),
            "taken" => r(cmp::taken(p()).map(|t| json!(t))),
            "find" => r(cmp::find_screenshots(p()).map(|v| json!(v))),
            "pair" => {
                let files: Vec<String> = req["files"]
                    .as_array()
                    .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                    .unwrap_or_default();
                r(cmp::pair(&files).map(|v| v.map(|(a, b)| json!([a, b])).unwrap_or(Value::Null)))
            }
            "when" => r(cmp::when(p()).map(|s| json!(s))),
            "key_name" => ok(cmp::key_name(req["spec"].as_str())),
            "screenshot_key" => ok(cmp::screenshot_key(p())),
            "is_png" => ok(cmp::is_png(p())),
            "is_ours" => ok(cmp::is_ours(p())),
            "fit_factor" => ok(ij(&cmp::fit_factor(req["w"].as_i64().unwrap_or(0), req["l"].as_i64().unwrap_or(0)))),
            "export_name" => r(cmp::export_name_at(p(), req["now"].as_f64().unwrap_or(0.0))
                .map(|x| json!(x.to_string_lossy()))),
            "naive_timestamp" => {
                let g = |k: &str| req[k].as_i64().unwrap_or(0);
                r(cmp::naive_timestamp(g("y"), g("mo"), g("d"), g("h"), g("mi"), g("s")).map(|t| json!(t)))
            }
            _ => return None,
        })
    });
}
