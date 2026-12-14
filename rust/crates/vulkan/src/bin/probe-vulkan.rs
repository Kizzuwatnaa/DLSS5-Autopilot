//! probe-vulkan: core/vulkan.py's questions, answered by the port.
//!
//! A question runs on a Memory registry seeded from "reg" (the default),
//! on the real HKCU under the scratch key ("real": the list's key is
//! "key", reset before and deleted after), or read-only on this machine's
//! own lists ("live"). Its folder ("dir", built from "files") and its
//! environment ("env") are set up first and read back after.

use std::path::PathBuf;

use dlss5_core::probe::{arg, err, ok, serve};
use dlss5_core::py::json::from_serde;
use dlss5_core::py::err::PyResult;
use dlss5_vulkan as vk;
use serde_json::{json, Value};
use dlss5_core::testkit::{self as tk, regval_json};

pub fn make(req: &Value) -> vk::Vulkan {
    if req["live"].as_bool() == Some(true) {
        return vk::Vulkan::default();
    }
    let elevated = req["elevated"].as_bool().unwrap_or(false);
    if let Some(key) = req["real"].as_str() {
        return vk::Vulkan { reg: Box::new(vk::WinReg), key: key.into(), elevated };
    }
    vk::Vulkan { reg: Box::new(tk::memory(&req["reg"])), key: vk::LAYER_KEY.into(), elevated }
}

fn res<T: serde::Serialize>(r: PyResult<T>) -> Value {
    match r {
        Ok(v) => ok(v),
        Err(e) => err(&e.cls),
    }
}

fn x64(req: &Value) -> bool {
    req["x64"].as_bool().unwrap_or(true)
}

fn answer(v: &mut vk::Vulkan, op: &str, req: &Value, log: &mut Vec<String>) -> Option<Value> {
    let setup = PathBuf::from(arg(req, "setup"));
    let mut lg = |s: String| log.push(s);
    Some(match op {
        "layer_dir" => ok(vk::layer_dir()),
        "registrations" => ok(v.registrations()),
        "existing_registration" => ok(v.existing_registration()),
        "registered_for" => res(v.registered_for(x64(req))),
        "manifest_x64" => res(vk::manifest_x64(&vk::pstr(arg(req, "path")))),
        "layer_name" => res(vk::layer_name(arg(req, "path"))),
        "is_ours" => ok(v.is_ours(arg(req, "path"))),
        "name_clash" => res(v.name_clash()),
        "machine_dir" => ok(v.machine_dir()),
        "machine_value" => ok(v.machine_value(x64(req)).map(|x| regval_json(&x))),
        "machine_registered" => ok(v.machine_registered(x64(req))),
        "reaches_elevated" => res(v.reaches_elevated(x64(req))),
        "foreign_machine" => res(v.foreign_machine(x64(req))),
        "will_do" => res(v.will_do(x64(req))),
        "machine_leftover" => ok(v.machine_leftover()),
        "install_layer" => res(v.install_layer(&setup, &mut lg, req["also32"].as_bool().unwrap_or(false))),
        "for_elevated" => ok(v.for_elevated(&setup, arg(req, "manifest"), x64(req), &mut lg)),
        "unregister_machine" => ok(v.unregister_machine()),
        "unregister" => ok(v.unregister()),
        "cleanup_machine" => ok(v.cleanup_machine(&from_serde(&req["games"]))),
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
        let mut v = make(req);
        let mut log = Vec::new();
        let r = answer(&mut v, op, req, &mut log);
        let regs = match &real {
            #[cfg(windows)]
            Some(k) => tk::real::read_and_drop(k),
            _ => v.reg.as_memory().map(tk::dump).unwrap_or(Value::Null),
        };
        tk::restore_env(env);
        let files = tk::after(req);
        let r = r?;
        Some(json!({ "ok": { "r": r, "log": log, "reg": regs, "files": files } }))
    });
}
