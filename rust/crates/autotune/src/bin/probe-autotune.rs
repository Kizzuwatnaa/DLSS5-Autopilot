//! probe-autotune: core/autotune.py's questions, answered by the port.
//!
//! Floats that JSON cannot carry (nan, inf) travel as strings and ints past
//! i64 as their digits, on both sides. History questions are scripts on a
//! settings file in this side's own folder (<dir>\rs).

use std::path::PathBuf;

use dlss5_autotune::{self as at, Measured};
use dlss5_core::probe::{arg, err, ok, serve};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::py::path as pypath;
use dlss5_core::testkit::{unhex, walk};
use dlss5_prefs::{self as prefs, R};
use serde_json::{json, Value};

fn fj(f: f64) -> Value {
    if f.is_nan() {
        json!("nan")
    } else if f.is_infinite() {
        json!(if f > 0.0 { "inf" } else { "-inf" })
    } else {
        json!(f)
    }
}

fn of(f: Option<f64>) -> Value {
    f.map(fj).unwrap_or(Value::Null)
}

fn ij(i: &PyInt) -> Value {
    match i.to_i64() {
        Some(v) => json!(v),
        None => json!(i.to_string()),
    }
}

fn measured_out(m: &Measured) -> Value {
    json!({"route": m.route, "resolution": m.resolution, "fps": of(m.fps), "model_ms": of(m.model_ms),
           "frames": ij(&m.frames), "source": m.source, "from_config": m.from_config})
}

fn num_in(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => match s.as_str() {
            "nan" => Some(f64::NAN),
            "inf" => Some(f64::INFINITY),
            "-inf" => Some(f64::NEG_INFINITY),
            _ => None,
        },
        _ => None,
    }
}

fn measured_in(v: &Value) -> Option<Measured> {
    if v.is_null() {
        return None;
    }
    let mut m = Measured::new(v["route"].as_str().unwrap_or(""), v["resolution"].as_i64().unwrap_or(0));
    m.fps = num_in(&v["fps"]);
    m.model_ms = num_in(&v["model_ms"]);
    m.frames = PyInt::from_i64(v["frames"].as_i64().unwrap_or(0));
    m.source = v["source"].as_str().unwrap_or("").into();
    m.from_config = v["from_config"].as_bool().unwrap_or(true);
    Some(m)
}

fn rows_in(req: &Value) -> Vec<J> {
    let v = if let Some(t) = req["rows_text"].as_str() {
        pyjson::loads(t).unwrap_or(J::Null)
    } else {
        pyjson::from_serde(&req["rows"])
    };
    match v {
        J::List(l) => l,
        _ => Vec::new(),
    }
}

fn r(x: R<Value>) -> Value {
    match x {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

fn hist_step(s: &Value) -> Value {
    let dir = arg(s, "d");
    match arg(s, "do") {
        "remember" => {
            let m = measured_in(&s["m"]).unwrap_or_else(|| Measured::new("", 0));
            r(at::remember_at(dir, &m, s["now"].as_f64().unwrap_or(0.0)).map(|_| Value::Null))
        }
        "history" => r(at::history(dir).map(|rows| json!(pyjson::dumps(&J::List(rows), None, true).unwrap_or_default()))),
        "forget" => r(at::forget(dir).map(|_| Value::Null)),
        other => err(&format!("unknown step {other}")),
    }
}

fn main() {
    serve(|op, req| {
        let rows = || rows_in(req);
        let latest = || measured_in(&req["latest"]);
        Some(match op {
            "measure" => r(at::measure(arg(req, "feed"), arg(req, "opti"), arg(req, "route"),
                                       req["resolution"].as_i64().unwrap_or(0))
                .map(|m| m.as_ref().map(measured_out).unwrap_or(Value::Null))),
            "num" => ok(at::num(arg(req, "s")).map(fj)),
            "clamp" => r(at::clamp_f(num_in(&req["r"]).unwrap_or(0.0)).map(|v| json!(v))),
            "config_name" => ok(at::config_name(arg(req, "route"))),
            "written_after" => ok(at::written_after(arg(req, "dir"), arg(req, "route"), arg(req, "log"))),
            "ran_at_exact" => r(at::ran_at_exact(arg(req, "dir"), arg(req, "route")).map(|v| json!(v))),
            "ran_at" => r(at::ran_at(arg(req, "dir"), arg(req, "route"), req["fallback"].as_i64().unwrap_or(0)).map(|v| json!(v))),
            "points" => r(at::points(&rows(), arg(req, "route"))
                .map(|p| json!(p.iter().map(|(a, b)| json!([ij(a), fj(*b)])).collect::<Vec<_>>()))),
            "solve" => {
                let pts: Vec<(PyInt, f64)> = req["points"]
                    .as_array()
                    .map(|a| a.iter().map(|p| (PyInt::from_i64(p[0].as_i64().unwrap_or(0)), num_in(&p[1]).unwrap_or(0.0))).collect())
                    .unwrap_or_default();
                r(at::solve(&pts).map(|v| v.map(|(b, k)| json!([fj(b), fj(k)])).unwrap_or(Value::Null)))
            }
            "split" => r(at::split(&rows(), latest().as_ref())
                .map(|v| v.map(|(b, k)| json!([of(b), fj(k)])).unwrap_or(Value::Null))),
            "costs" => {
                let areas: Vec<i64> = req["areas"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_else(|| at::SHOWN_AREAS.to_vec());
                r(at::costs(&rows(), latest().as_ref(), &areas).map(|cs| {
                    json!(cs.iter().map(|c| json!({"resolution": c.resolution, "model_ms": fj(c.model_ms),
                                                    "fps": of(c.fps), "played": c.played})).collect::<Vec<_>>())
                }))
            }
            "cost_lines" => r(at::cost_lines(&rows(), latest().as_ref()).map(|v| json!(v))),
            "shared" => r(at::shared(&rows(), latest().as_ref()).map(|v| {
                let mut o = serde_json::Map::new();
                for (k, x) in v {
                    o.insert(k.into(), match x {
                        J::Int(i) => ij(&i),
                        J::Float(f) => fj(f),
                        _ => Value::Null,
                    });
                }
                Value::Object(o)
            })),
            "suggest" => r({
                let entry = req["entry_text"].as_str().map(|t| pyjson::loads(t).unwrap_or(J::Null));
                at::suggest_with(&rows(), num_in(&req["target"]).unwrap_or(0.0), req["current"].as_i64().unwrap_or(0),
                                 arg(req, "route"), latest().as_ref(), entry.as_ref())
            }
                .map(|s| s.map(|s| json!({"resolution": s.resolution, "lines": s.lines, "exact": s.exact})).unwrap_or(Value::Null))),
            "hist" => {
                let side = PathBuf::from(pypath::pjoin(arg(req, "dir"), "rs"));
                let _ = std::fs::create_dir_all(&side);
                let f = side.join("settings.json");
                if let Some(h) = req["settings"].as_str() {
                    let _ = std::fs::write(&f, unhex(h));
                }
                prefs::set_file(f);
                prefs::reset_good();
                let steps: Vec<Value> = req["steps"].as_array().cloned().unwrap_or_default();
                let results: Vec<Value> = steps.iter().map(hist_step).collect();
                ok(json!({"steps": results, "files": walk(&side)}))
            }
            _ => return None,
        })
    });
}
