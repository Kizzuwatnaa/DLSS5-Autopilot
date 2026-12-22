//! probe-gpu: core/gpu.py's questions, answered by the port. The request
//! carries Python's dynamic typing where the diff feeds wrong types: a
//! non-str name, an sm that is a str or a list.

use dlss5_core::probe::{arg, err, ok, path, serve};
use dlss5_gpu as gpu;
use dlss5_core::py::val::truthy;
use serde_json::{json, Value};

/// name.upper() on anything: only a str has it.
fn name_str(v: &Value) -> Result<&str, Value> {
    v.as_str().ok_or_else(|| err("AttributeError"))
}

/// (name or "").upper(): a falsy non-str is "", a truthy one raises.
fn name_or_empty(v: &Value) -> Result<Option<&str>, Value> {
    match v {
        Value::String(s) => Ok(Some(s)),
        v if !truthy(v) => Ok(None),
        _ => Err(err("AttributeError")),
    }
}

enum Sm {
    N(Option<i64>),
    Str,
    Unhashable,
}

fn sm_arg(v: &Value) -> Sm {
    match v {
        Value::Null => Sm::N(None),
        Value::Bool(b) => Sm::N(Some(*b as i64)),
        Value::Number(n) => Sm::N(n.as_i64().or_else(|| n.as_f64().map(|f| f as i64))),
        Value::String(_) => Sm::Str,
        _ => Sm::Unhashable,
    }
}

fn names(req: &Value) -> Vec<String> {
    req["names"]
        .as_array()
        .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
        .unwrap_or_default()
}

fn order(req: &Value) -> Value {
    let entries = &req["entries"];
    if !truthy(entries) {
        return ok(entries.clone());
    }
    let sm = match sm_arg(&req["sm"]) {
        Sm::N(s) => s,
        _ => return err("TypeError"),
    };
    let prefers = matches!(sm, Some(s) if s >= 120 || s == 89 || s == 75 || s == 86);
    let list: Vec<Value> = match entries {
        Value::Array(a) => a.clone(),
        Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
        _ => return err("TypeError"),
    };
    if !prefers {
        return ok(list);
    }
    match gpu::order_dlssnr(&list, sm) {
        Ok(v) => ok(v),
        Err(c) => err(c),
    }
}

fn check(req: &Value) -> Value {
    let archs = gpu::dll_architectures(&path(req, "path"));
    match sm_arg(&req["sm"]) {
        Sm::N(sm) => ok(gpu::check_archs(&archs, sm)),
        _ if archs.is_empty() => ok(gpu::check_archs(&archs, None)),
        Sm::Unhashable => err("TypeError"),
        Sm::Str => {
            let l = gpu::listed(&archs);
            ok((false, format!("THIS BUILD WILL NOT RUN ON YOUR CARD. It contains no code for unknown. File supports: {l}")))
        }
    }
}

fn driver_at_least(req: &Value) -> Value {
    let have_v = &req["have"];
    let have: String = match have_v {
        Value::String(s) if !s.is_empty() => s.clone(),
        v if truthy(v) => return err("AttributeError"),
        _ => match gpu::driver_version() {
            Some(s) if !s.is_empty() => s,
            _ => return ok(Value::Null),
        },
    };
    let Some(want) = req["want"].as_str() else { return err("AttributeError") };
    ok(gpu::driver_at_least(want, Some(&have)))
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "sm_for_name" => match name_str(&req["name"]) {
                Ok(n) => ok(gpu::sm_for_name(n)),
                Err(e) => e,
            },
            "no_tensor_cores" => match name_or_empty(&req["name"]) {
                Ok(n) => ok(gpu::no_tensor_cores(n)),
                Err(e) => e,
            },
            "no_dlss" => match name_or_empty(&req["name"]) {
                Err(e) => e,
                Ok(n) if gpu::no_tensor_cores(n) => ok(gpu::no_dlss(n, None)),
                Ok(n) => match sm_arg(&req["sm"]) {
                    Sm::N(sm) => {
                        // f"{name or 'This card'}": a falsy non-str name is 'This card'
                        ok(gpu::no_dlss(n, sm))
                    }
                    _ => err("TypeError"),
                },
            },
            "detect_from" => {
                let (n, s) = gpu::detect_from(&names(req));
                ok(json!([n, s]))
            }
            "no_dlss_here_from" => ok(gpu::no_dlss_here_from(&names(req))),
            "other_vendor_from" => ok(gpu::other_vendor_from(&names(req))),
            "amd_arch" => match &req["name"] {
                Value::String(n) => ok(gpu::amd_arch(n)),
                Value::Null => ok(gpu::amd_arch("")),
                v if !truthy(v) => ok(gpu::amd_arch("")),
                _ => err("AttributeError"),
            },
            "amd_card_from" => {
                let (n, a) = gpu::amd_card_from(&names(req));
                ok(json!([n, a]))
            }
            "amd_refusal" => ok(gpu::amd_refusal(req["name"].as_str(), req["arch"].as_str())),
            "label" => match sm_arg(&req["sm"]) {
                Sm::N(sm) => ok(gpu::label(sm)),
                Sm::Str => ok("unknown"),
                Sm::Unhashable => err("TypeError"),
            },
            "build_words" => {
                let n = req["name"].as_str().unwrap_or("");
                ok([gpu::build_label(n, &[]), gpu::other_build(n), gpu::build_label(n, &["310.9.16-nvidia", "310.8.0"])])
            }
            "tier_note" => match sm_arg(&req["sm"]) {
                Sm::N(sm) => ok(gpu::tier_note(sm, req["chosen"].as_str().unwrap_or(""))),
                _ => err("TypeError"),
            },
            "marketing" => ok(gpu::marketing(arg(req, "raw"))),
            "as_number" => ok(gpu::as_number(arg(req, "v")).iter().map(|x| x.to_string()).collect::<Vec<_>>()),
            "driver_at_least" => driver_at_least(req),
            "order_dlssnr" => order(req),
            "dll_architectures" => ok(gpu::dll_architectures(&path(req, "path"))),
            "check" => check(req),
            "adapters_reg" => ok(gpu::adapters_from(&gpu::reg::Recorded(&req["reg"]))),
            "driver_version_reg" => ok(gpu::driver_version_with(&gpu::reg::Recorded(&req["reg"]), &path(req, "sysroot"))),
            "adapters" => ok(gpu::adapters()),
            "detect" => {
                let (n, s) = gpu::detect();
                ok(json!([n, s]))
            }
            "no_dlss_here" => ok(gpu::no_dlss_here()),
            "other_vendor" => ok(gpu::other_vendor()),
            "driver_version" => ok(gpu::driver_version()),
            "hdr_on" => ok(gpu::hdr_on()),
            "amd_answer" => ok(gpu::AMD_ANSWER),
            "adapter_entry" => match &req["desc"] {
                Value::Object(d) => ok(gpu::adapter_entry(d)),
                _ => err("AttributeError"),
            },
            "luid_text" => ok(gpu::luid_text(gpu::whole(&req["high"]), gpu::whole(&req["low"]))),
            "list_adapters" => ok(gpu::list_adapters()),
            "second_gpu_nr" => match &req["adapters"] {
                Value::Array(a) => ok(gpu::second_gpu_nr(a)),
                // a str iterates as characters and a dict as its keys: no adapters
                Value::String(_) | Value::Object(_) => ok(gpu::second_gpu_nr(&[])),
                _ => err("TypeError"),
            },
            "log_adapters" => ok(gpu::log_adapters(req["text"].as_str().unwrap_or(""))
                .into_iter()
                .map(|(w, n, l)| json!({"who": w, "name": n, "luid": l}))
                .collect::<Vec<_>>()),
            "adapter_split" => ok(gpu::adapter_split(req["text"].as_str().unwrap_or(""))),
            _ => return None,
        })
    });
}
