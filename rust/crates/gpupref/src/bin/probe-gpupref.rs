//! probe-gpupref: core/gpupref.py's questions, answered by the port.
//!
//! apply/restore run on a Memory backend seeded from "init", or - when the
//! request names a "key" - on the real registry under HKCU\<key>, which the
//! diff only ever points at Software\dlss5-rustdiff-test. That key is reset
//! before the call, read back after it, and deleted.

use dlss5_core::probe::{err, ok, serve};
use dlss5_gpupref as gp;
use gp::{py_str, Backend, Memory, WinReg};
use dlss5_core::py::val::truthy;
use serde_json::{json, Value};

const SCRATCH: &str = r"Software\dlss5-rustdiff-test";

/// `for x in v`: a list's items, a str's characters, a dict's keys; any
/// other value cannot be iterated (TypeError).
fn iterate(v: &Value) -> Option<Vec<Value>> {
    match v {
        Value::Array(a) => Some(a.clone()),
        Value::String(s) => Some(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(o) => Some(o.keys().map(|k| Value::String(k.clone())).collect()),
        _ => None,
    }
}

/// `v or ()` then iterate it.
fn or_empty(v: &Value) -> Option<Vec<Value>> {
    if truthy(v) {
        iterate(v)
    } else {
        Some(Vec::new())
    }
}

fn memory(req: &Value) -> Memory {
    let mut m = Memory::default();
    if let Some(o) = req["init"].as_object() {
        for (k, v) in o {
            m.values.push((k.clone(), v.as_str().unwrap_or("").to_string()));
        }
    }
    if let Some(f) = req["fail"].as_array() {
        m.fail = f.iter().filter_map(|x| x.as_str().map(String::from)).collect();
    }
    m
}

fn run(b: &mut dyn Backend, op: &str, req: &Value) -> Value {
    match op {
        "apply" => {
            let Some(exes) = iterate(&req["exes"]) else { return err("TypeError") };
            let exes: Vec<String> = exes.iter().map(py_str).collect();
            let before = or_empty(&req["before"]);
            match gp::apply_py(b, &exes, before.as_deref()) {
                Ok((r, t)) => json!([r, t]),
                Err(c) => err(c),
            }
        }
        "restore" => {
            let Some(records) = or_empty(&req["records"]) else { return err("TypeError") };
            match gp::restore(b, &records) {
                Ok(d) => json!(d),
                Err(c) => err(c),
            }
        }
        "chosen" => json!(gp::chosen(b, &py_str(&req["exe"]))),
        _ => err("unknown"),
    }
}

fn is_err(v: &Value) -> bool {
    v.get("err").is_some() && v.as_object().is_some_and(|o| o.len() == 1)
}

fn on_memory(op: &str, req: &Value) -> Value {
    let mut m = memory(req);
    let r = run(&mut m, op, req);
    if is_err(&r) {
        return r;
    }
    let values: Vec<Value> = m.values.iter().map(|(k, v)| json!([k, v])).collect();
    ok(json!({"result": r, "values": values}))
}

#[cfg(windows)]
mod scratch {
    use super::*;
    use gp::win;
    use windows_sys::Win32::System::Registry::*;

    pub fn reset(key: &str, init: &Value) {
        let w = win::wide(key);
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, w.as_ptr()) };
        let Some(o) = init.as_object() else { return };
        let Ok(k) = win::create(key, KEY_ALL_ACCESS) else { return };
        for (name, v) in o {
            let n = win::wide(name);
            match v {
                Value::Number(x) => {
                    let d = x.as_u64().unwrap_or(0) as u32;
                    unsafe { RegSetValueExW(k.0, n.as_ptr(), 0, REG_DWORD, (&d as *const u32).cast(), 4) };
                }
                other => {
                    let _ = win::set_sz(&k, name, other.as_str().unwrap_or(""));
                }
            }
        }
    }

    /// Every value under the key, in the order the registry lists them,
    /// then the key is gone.
    pub fn read_and_drop(key: &str) -> Value {
        let mut out = Vec::new();
        if let Ok(k) = win::open(key, KEY_READ) {
            let mut i = 0u32;
            loop {
                let mut name = [0u16; 16384];
                let mut nlen = name.len() as u32;
                let mut kind = 0u32;
                let mut data = vec![0u8; 65536];
                let mut dlen = data.len() as u32;
                let rc = unsafe {
                    RegEnumValueW(k.0, i, name.as_mut_ptr(), &mut nlen, std::ptr::null(), &mut kind, data.as_mut_ptr(), &mut dlen)
                };
                if rc != 0 {
                    break;
                }
                let n = String::from_utf16_lossy(&name[..nlen as usize]);
                let v = if kind == REG_DWORD && dlen >= 4 {
                    json!(u32::from_le_bytes(data[..4].try_into().unwrap()))
                } else {
                    json!(win::get_str(&k, &n))
                };
                out.push(json!([n, v]));
                i += 1;
            }
        }
        for k in [key, SCRATCH] {
            let w = win::wide(k);
            unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, w.as_ptr()) };
        }
        Value::Array(out)
    }
}

#[cfg(windows)]
fn on_registry(op: &str, req: &Value, key: &str) -> Value {
    if !key.starts_with(SCRATCH) {
        return err("refused: not the scratch key");
    }
    scratch::reset(key, &req["init"]);
    let mut b = WinReg { key: key.to_string() };
    let r = run(&mut b, op, req);
    let values = scratch::read_and_drop(key);
    if is_err(&r) {
        return r;
    }
    ok(json!({"result": r, "values": values}))
}

#[cfg(not(windows))]
fn on_registry(_op: &str, _req: &Value, _key: &str) -> Value {
    err("OSError")
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "apply" | "restore" | "chosen" => match req["key"].as_str() {
                Some(k) => on_registry(op, req, k),
                None => on_memory(op, req),
            },
            "chosen_real" => {
                // the machine's own key, read only: get(exe) and chosen(exe)
                let b = WinReg::default();
                let exe = py_str(&req["exe"]);
                match b.get(&exe) {
                    Some(v) if !v.is_empty() => ok(gp::chosen(&b, &exe)),
                    other => ok(other),
                }
            }
            "tokens" => {
                let v = &req["value"];
                let s = if truthy(v) { py_str(v) } else { String::new() };
                ok(gp::tokens(&s))
            }
            "same" => ok(gp::same(&py_str(&req["a"]), &py_str(&req["b"]))),
            "other_gpu_from" => {
                let v: Vec<u32> = req["vendors"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).map(|x| x as u32).collect()).unwrap_or_default();
                ok(gp::other_gpu_from(&v))
            }
            "registry_vendors_from" => {
                let names: Vec<String> = req["names"].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default();
                ok(gp::registry_vendors_from(&names))
            }
            "dxgi_vendors" => ok(gp::dxgi_vendors()),
            "registry_vendors" => ok(gp::registry_vendors()),
            "other_gpu" => ok(gp::other_gpu()),
            "hybrid" => ok(gp::hybrid()),
            _ => return None,
        })
    });
}
