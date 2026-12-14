//! probe-profiles: core/profiles.py's questions, answered by the port.
//! A question names "dir" (its scratch side, testkit::side_setup) and
//! "pdir" (profiles.DIR inside it); options travel as JSON text so NaN,
//! huge ints and lone surrogates arrive as Python reads them.

use dlss5_core::py::err::PyErr;
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::testkit::{mark, side_out, side_setup};
use dlss5_profiles as pr;
use serde_json::{json, Map, Value};

/// A Python value as the answer's JSON: non-finite floats by repr, ints
/// outside 64 bits as text, lone surrogates marked.
fn out(v: &J) -> Value {
    match v {
        J::Null => Value::Null,
        J::Bool(b) => json!(b),
        J::Int(i) => i.to_i64().map(|x| json!(x)).unwrap_or_else(|| json!(i.to_string())),
        J::Float(f) if !f.is_finite() => json!(pyjson::float_repr(*f)),
        J::Float(f) => json!(f),
        J::Str(s) => json!(mark(s)),
        J::List(l) => Value::Array(l.iter().map(out).collect()),
        J::Dict(d) => {
            let mut m = Map::new();
            for (k, x) in &d.0 {
                m.insert(mark(&pyjson::py_str(k)), out(x));
            }
            Value::Object(m)
        }
    }
}

fn opt_json(o: &pr::Options) -> Value {
    let mut v = out(&o.asdict());
    v["provider"] = json!(o.provider.to_string());
    v
}

/// Options(**kw) from the question's typed keywords.
fn opt_of(text: &str) -> pr::Options {
    let mut o = pr::Options::default();
    let Ok(J::Dict(d)) = pyjson::loads(if text.is_empty() { "{}" } else { text }) else { return o };
    for (k, v) in d.0 {
        let s = || v.as_str().unwrap_or("").to_string();
        let os = || v.as_str().map(String::from);
        let b = || v.truthy();
        match k.as_str().unwrap_or("") {
            "provider" => o.provider = pyjson::int_of(&v).unwrap_or(PyInt::zero()),
            "renodx" => o.renodx = os(),
            "renodx_local" => o.renodx_local = os(),
            "dlssnr" => o.dlssnr = os(),
            "dlss" => o.dlss = os(),
            "dlssd" => o.dlssd = s(),
            "keep_game_dlss" => o.keep_game_dlss = b(),
            "feed" => o.feed = v.clone(),
            "ignore_gpu_mismatch" => o.ignore_gpu_mismatch = b(),
            "path" => o.path = s(),
            "opti_proxy" => o.opti_proxy = s(),
            "opti_build" => o.opti_build = s(),
            "reshade_proxy" => o.reshade_proxy = s(),
            "native_dlss" => o.native_dlss = b(),
            "upscaler" => o.upscaler = s(),
            "feeder_prerelease" => o.feeder_prerelease = b(),
            "feeder_tag" => o.feeder_tag = s(),
            "feed_helper" => o.feed_helper = b(),
            "dxvk" => o.dxvk = b(),
            "nr" => o.nr = v.clone(),
            "fg" => o.fg = b(),
            "mfg" => o.mfg = b(),
            "vr" => o.vr = b(),
            "remix_swap" => o.remix_swap = b(),
            "own_fg" => o.own_fg = s(),
            "gpu_pref" => o.gpu_pref = b(),
            "hud_untouched" => o.hud_untouched = b(),
            "look" => o.look = v.clone(),
            "fov" => o.fov = v.clone(),
            "highlight_protect" => o.highlight_protect = b(),
            "fps_cap" => o.fps_cap = pyjson::int_of(&v).ok().and_then(|n| n.to_i64()).unwrap_or(0),
            "highlight_strength" => {
                o.highlight_strength = pyjson::int_of(&v).ok().and_then(|n| n.to_i64()).unwrap_or(-1)
            }
            "highlight_threshold" => {
                o.highlight_threshold = pyjson::int_of(&v).ok().and_then(|n| n.to_i64()).unwrap_or(-1)
            }
            "vr_headset" => o.vr_headset = b(),
            "nr_off" => o.nr_off = b(),
            _ => {}
        }
    }
    o
}

fn e(x: PyErr) -> Value {
    if x.cls == "ValueError" {
        json!({ "err": x.cls, "msg": mark(&x.msg) })
    } else {
        json!({ "err": x.cls })
    }
}

fn okv(v: Value) -> Value {
    json!({ "ok": v })
}

/// A name from the question: JSON text, so a lone surrogate can travel.
fn name_of(req: &Value) -> String {
    match pyjson::loads(req["name"].as_str().unwrap_or("\"\"")) {
        Ok(J::Str(s)) => s,
        _ => String::new(),
    }
}

fn one(req: &Value) -> Value {
    let name = name_of(req);
    let s = |p: String| json!(mark(&p));
    match req["op"].as_str().unwrap_or("") {
        "is_builtin" => okv(json!(pr::is_builtin(&name))),
        "safe_name" => okv(json!(pr::safe_name(&name))),
        "path" => okv(s(pr::path_of(&name))),
        "fields" => okv(json!(pr::FIELDS)),
        "list" => pr::list_profiles().map(|v| okv(json!(v.iter().map(|x| mark(x)).collect::<Vec<_>>()))).unwrap_or_else(e),
        "save" => pr::save(&name, &opt_of(req["opt"].as_str().unwrap_or(""))).map(|p| okv(s(p))).unwrap_or_else(e),
        "load" => pr::load(&name).map(|o| okv(opt_json(&o))).unwrap_or_else(e),
        "delete" => pr::delete(&name).map(|_| okv(Value::Null)).unwrap_or_else(e),
        "apply" => okv(opt_json(&pr::apply(
            &opt_of(req["base"].as_str().unwrap_or("")),
            &opt_of(req["opt"].as_str().unwrap_or("")),
        ))),
        "describe" => pr::describe(&opt_of(req["opt"].as_str().unwrap_or("")))
            .map(|v| okv(json!(v.iter().map(|x| mark(x)).collect::<Vec<_>>())))
            .unwrap_or_else(e),
        "from_dict" => match pyjson::loads(req["data"].as_str().unwrap_or("{}")) {
            Ok(J::Dict(d)) => pr::from_dict(&d).map(|o| okv(opt_json(&o))).unwrap_or_else(e),
            _ => pr::from_dict(&Dict::new()).map(|o| okv(opt_json(&o))).unwrap_or_else(e),
        },
        "steps" => {
            let v: Vec<Value> = req["steps"].as_array().into_iter().flatten().map(one).collect();
            okv(json!(v))
        }
        op => json!({ "err": format!("unknown op {op}") }),
    }
}

fn main() {
    pr::set_now(Some("2026-01-02T03:04:05+00:00".into()));
    dlss5_core::probe::serve(|_op, req| {
        let Some((req, root)) = side_setup(req) else {
            return Some(one(req));
        };
        pr::set_dir(req["pdir"].as_str().map(String::from));
        let a = one(&req);
        pr::set_dir(None);
        Some(side_out(a, &root))
    });
}
