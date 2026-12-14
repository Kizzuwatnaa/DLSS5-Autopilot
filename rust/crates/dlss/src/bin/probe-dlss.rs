//! probe-dlss: core/dlss.py's questions, answered by the port.
#![allow(clippy::result_large_err)]

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::err::PyResult;
use dlss5_core::py::json as pyjson;
use dlss5_dlss as dlss;
use serde_json::{json, Value};

fn opt<'a>(req: &'a Value, k: &str) -> Option<&'a str> {
    req[k].as_str()
}

fn opt_i(req: &Value, k: &str) -> Option<i64> {
    req[k].as_i64()
}

fn strs(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
}

fn exe(req: &Value) -> dlss::Exe<'_> {
    match (opt(req, "exe"), opt(req, "exe_kind")) {
        (Some(e), Some("str")) => dlss::Exe::Str(e),
        (Some(e), _) => dlss::Exe::Path(e),
        (None, _) => dlss::Exe::None,
    }
}

fn pairs(v: &[(&str, &str)]) -> Value {
    json!(v.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>())
}

fn consts() -> Value {
    let mut skip: Vec<&str> = dlss::SKIP_DIRS.to_vec();
    skip.sort();
    let mut homes: Vec<&str> = dlss::RUNTIME_HOMES.to_vec();
    homes.sort();
    json!({
        "ALL_ROUTES": dlss::ALL_ROUTES, "NEVER_AUTO": dlss::NEVER_AUTO, "STREAMLINE": dlss::STREAMLINE,
        "OWN_RUNTIME": dlss::OWN_RUNTIME, "DLSS_FILES": dlss::DLSS_FILES, "SKIP_DIRS": skip,
        "RUNTIME_HOMES": homes, "WALK": [dlss::WALK_DEPTH, dlss::WALK_DIRS, dlss::WALK_SECONDS],
        "FSR_FILES": dlss::FSR_FILES, "XESS_FILES": dlss::XESS_FILES, "UPSCALER_FILES": dlss::UPSCALER_FILES,
        "UPSCALER_NAMES": pairs(&dlss::UPSCALER_NAMES), "UPSCALER_SKIP": dlss::UPSCALER_SKIP,
        "DLSS5_MARKERS": dlss::DLSS5_MARKERS, "DLSSD_NAME": dlss::DLSSD_NAME, "DLSSG_NAME": dlss::DLSSG_NAME,
        "LABELS": pairs(&dlss::LABELS), "BLURB": pairs(&dlss::BLURB), "QUIRKS": pairs(&dlss::QUIRKS),
        "CONFLICTS": dlss::CONFLICTS.iter().map(|(r, l)| json!([r, l.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>()])).collect::<Vec<_>>(),
        "NGX_ROUTES": dlss::NGX_ROUTES, "RENODX_ROUTES": dlss::RENODX_ROUTES,
        "DRIVER_KNOWN_GOOD": dlss::DRIVER_KNOWN_GOOD,
        "NR": [dlss::NR_PLUGIN, dlss::NR_RUNTIME], "UNREAL_SL_HOME": dlss::UNREAL_SL_HOME,
        "NR_MOD_MARKS": dlss::nr_mod_marks(),
        "NR_TEXT": [dlss::BUILT_IN_NR_NOTE, dlss::BUILT_IN_NR_OLD_CARD, dlss::BUILT_IN_NR_CONFIRM],
    })
}

fn script(req: &Value) -> Value {
    dlss::forget_walk(None);
    let mut out = Vec::new();
    for st in req["steps"].as_array().into_iter().flatten() {
        match st["do"].as_str().unwrap_or("") {
            "walked" => {
                let names = strs(&st["names"]);
                let names: Vec<&str> = match &names {
                    Some(n) => n.iter().map(|s| s.as_str()).collect(),
                    None => dlss::DLSS_FILES.to_vec(),
                };
                out.push(json!(dlss::walked(st["folder"].as_str().unwrap_or(""), st["skip"].as_str(), &names)));
            }
            "forget" => {
                dlss::forget_walk(st["folder"].as_str());
                out.push(Value::Null);
            }
            "touch" => {
                let p = st["path"].as_str().unwrap_or("");
                if let Some(parent) = std::path::Path::new(p).parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(p, b"x");
                out.push(Value::Null);
            }
            "rm" => {
                let _ = std::fs::remove_file(st["path"].as_str().unwrap_or(""));
                out.push(Value::Null);
            }
            "keys" => out.push(json!(dlss::walk_cache_keys().into_iter().map(|(a, b, c)| json!([a, b, c])).collect::<Vec<_>>())),
            _ => out.push(json!("?")),
        }
    }
    json!(out)
}

fn answer(op: &str, req: &Value) -> Option<PyResult<Value>> {
    let a = |k| opt(req, k);
    Some(match op {
        "consts" => Ok(consts()),
        "detect" => {
            let shared = a("shared").map(pyjson::loads_py);
            let shared = match shared {
                Some(Ok(j)) => Some(j),
                Some(Err(e)) => return Some(Err(e)),
                None => None,
            };
            // the harness's adapter list, as Python patches gpu._adapters
            dlss5_gpu::set_adapters(req["adapters"].as_array().map(|v| {
                v.iter().filter_map(|x| x.as_str().map(String::from)).collect()
            }));
            dlss::detect(
                a("install_dir").unwrap_or(""),
                a("folder").unwrap_or(""),
                a("api"),
                opt_i(req, "bitness"),
                opt_i(req, "sm"),
                a("driver"),
                shared.as_ref(),
                exe(req),
            )
            .map(|s| s.to_json())
        }
        "detect_routes" => dlss::detect_routes(a("install_dir").unwrap_or(""), a("folder").unwrap_or(""), a("api"), opt_i(req, "bitness"))
            .map(|s| s.to_json()),
        "fit" => {
            let (u, n) = dlss::fit(a("route").unwrap_or(""), a("api"), req["native"].as_bool().unwrap_or(false), opt_i(req, "sm"), a("upscaler").unwrap_or(""));
            Ok(json!([u, n]))
        }
        "uplift_fits" => Ok(json!(dlss::uplift_fits(a("api"), opt_i(req, "bitness")))),
        "standalone_fits" => Ok(json!(dlss::standalone_fits(a("api"), opt_i(req, "bitness")))),
        "driver_warning" => {
            let off = strs(&req["offered"]);
            Ok(json!(dlss::driver_warning(a("route").unwrap_or(""), a("driver"), off.as_deref())))
        }
        "quirks" => Ok(json!(dlss::quirks(exe(req), a("api")))),
        "upscaler_kind" => Ok(json!(dlss::upscaler_kind(&strs(&req["evidence"]).unwrap_or_default()))),
        "ours" => dlss::ours(&dlss5_core::py::path::pathlib_str(a("folder").unwrap_or("")), a("name").unwrap_or("")).map(|b| json!(b)),
        "theirs" => dlss::theirs(&dlss5_core::py::path::pathlib_str(a("folder").unwrap_or("")), a("name").unwrap_or("")).map(|b| json!(b)),
        "install_here" => dlss::dlss5_install_here(&dlss5_core::py::path::pathlib_str(a("folder").unwrap_or(""))).map(|b| json!(b)),
        "holds_runtime" => Ok(json!(dlss::holds_runtime(&dlss5_core::py::path::pathlib_str(a("path").unwrap_or(""))))),
        "find" => {
            let names = strs(&req["names"]);
            let names: Vec<&str> = match &names {
                Some(n) => n.iter().map(|s| s.as_str()).collect(),
                None => dlss::DLSS_FILES.to_vec(),
            };
            let extra = strs(&req["extra_skip"]).unwrap_or_default();
            let extra: Vec<&str> = extra.iter().map(|s| s.as_str()).collect();
            Ok(json!(dlss::find_dlss_files(a("folder").unwrap_or(""), a("skip"), &names, &extra)))
        }
        "find_upscaler" => Ok(json!(dlss::find_upscaler_files(a("folder").unwrap_or(""), a("skip")))),
        "walk_key" => Ok(json!(dlss::walk_key(a("path").unwrap_or("")))),
        "built_in_nr" => {
            let ev = strs(&req["evidence"]);
            dlss::built_in_nr(a("install_dir").unwrap_or(""), a("folder").unwrap_or(""), ev.as_deref()).map(|v| json!(v))
        }
        "built_in_nr_note" => Ok(json!(dlss::built_in_nr_note(opt_i(req, "sm")))),
        "script" => Ok(script(req)),
        _ => return None,
    })
}

fn main() {
    serve(|op, req| {
        answer(op, req).map(|r| match r {
            Ok(v) => ok(v),
            Err(e) => err(&e.cls),
        })
    });
}
