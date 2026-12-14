//! probe-openxr: core/openxr.py's questions, answered by the port. The
//! same set-up as probe-vulkan: a Memory registry from "reg", the real
//! HKCU scratch key ("real"), or this machine's lists read-only ("live").

use std::path::PathBuf;

use dlss5_core::probe::{arg, err, ok, serve};
use dlss5_openxr as xr;
use dlss5_core::testkit as tk;
use serde_json::{json, Value};

fn make(req: &Value) -> xr::OpenXr {
    if req["live"].as_bool() == Some(true) {
        return xr::OpenXr::default();
    }
    if let Some(key) = req["real"].as_str() {
        return xr::OpenXr { reg: Box::new(dlss5_vulkan::WinReg), key: key.into() };
    }
    xr::OpenXr { reg: Box::new(tk::memory(&req["reg"])), key: xr::LAYER_KEY.into() }
}

fn answer(x: &mut xr::OpenXr, op: &str, req: &Value, log: &mut Vec<String>) -> Option<Value> {
    let setup = PathBuf::from(arg(req, "setup"));
    let mut lg = |s: String| log.push(s);
    Some(match op {
        "layer_dir" => ok(xr::layer_dir()),
        "registrations" => ok(x.registrations()),
        "cheeky_layers" => ok(x.cheeky_layers()),
        "existing_registration" => ok(x.existing_registration()),
        "is_ours" => ok(x.is_ours(arg(req, "path"))),
        "install_layer" => match x.install_layer(&setup, &mut lg) {
            Ok(v) => ok(v),
            Err(e) => err(&e.cls),
        },
        "unregister" => ok(x.unregister()),
        _ => return None,
    })
}

fn main() {
    serve(|op, req| {
        tk::build(req);
        let env = tk::set_env(req);
        let real = req["real"].as_str().map(String::from);
        #[cfg(windows)]
        if let Some(k) = &real {
            assert!(k.starts_with(tk::SCRATCH));
            tk::real::seed(k, &req["seed"]);
        }
        let mut x = make(req);
        let mut log = Vec::new();
        let r = answer(&mut x, op, req, &mut log);
        let regs = match &real {
            #[cfg(windows)]
            Some(k) => tk::real::read_and_drop(k),
            _ => x.reg.as_memory().map(tk::dump).unwrap_or(Value::Null),
        };
        tk::restore_env(env);
        let files = tk::after(req);
        let r = r?;
        Some(json!({ "ok": { "r": r, "log": log, "reg": regs, "files": files } }))
    });
}
