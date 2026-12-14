//! probe-reshade_ini: core/reshade_ini.py's questions, answered by the port.
//!
//! "side" questions build this side's own folder (<dir>\rs; Python uses
//! <dir>\py) from the files in the request, run one function on it and
//! answer with its result and every byte left in the folder.

use std::fs;
use std::path::{Path, PathBuf};

use dlss5_core::probe::{arg, err, ok, serve};
use dlss5_core::py::path as pypath;
use dlss5_core::testkit::{set_attrs, unhex, walk};
use dlss5_prefs as prefs;
use dlss5_reshade_ini::{self as ri, Ini};
use serde_json::{json, Value};

fn sections(ini: &Ini) -> Value {
    json!(ini.sections.iter().map(|(n, kv)| json!([n, kv.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()])).collect::<Vec<_>>())
}

fn state(s: Option<ri::AddonState>) -> Value {
    match s {
        None => json!({}),
        Some(s) => json!({
            "switch": s.switch,
            "keys": s.keys.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
            "overlay_seen": s.overlay_seen,
        }),
    }
}

fn r<T: serde::Serialize>(x: prefs::R<T>) -> Value {
    match x {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

fn opt_i64(v: &Value) -> Option<i64> {
    v.as_i64()
}

fn call(name: &str, side: &Path, req: &Value) -> Value {
    match name {
        "write_reshade_ini" => r(ri::write_reshade_ini(side, req["provider"].as_i64().unwrap_or(3))),
        "set_overlay_key" => r(ri::set_overlay_key(side, req["vk"].as_i64().unwrap_or(0))),
        "carry_over" => {
            let me = side.to_string_lossy().into_owned();
            let others: Vec<String> = req["others"]
                .as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").replace("$self", &me)).collect())
                .unwrap_or_default();
            r(ri::carry_over(side, &others))
        }
        "write_addon_only_ini" => r(ri::write_addon_only_ini(side)),
        "write_shader_paths" => r(ri::write_shader_paths(side)),
        "addon_state" => ok(state(ri::addon_state(side))),
        "enable_dlss5_addon" => r(ri::enable_dlss5_addon(side)),
        "enable_renodx_dlss_nr" => r(ri::enable_renodx_dlss_nr(side, arg(req, "exe"))),
        "enable_uplift_start" => r(ri::enable_uplift_start(side)),
        "set_nr_switch" => r(ri::set_nr_switch(side, arg(req, "addon"), req["on"].as_bool().unwrap_or(false), arg(req, "exe"))),
        "write_look" => r(ri::write_look(side, &dlss5_core::py::json::from_serde(&req["look"]))),
        "write_preset" => r(ri::write_preset(side, req["provider"].as_i64().unwrap_or(3))),
        "write_highlight_protect" => r(ri::write_highlight_protect(
            side,
            req["on"].as_bool().unwrap_or(false),
            &dlss5_core::py::json::from_serde(&req["dials"]),
        )),
        "provider_in_preset" => r(ri::provider_in_preset(side).map(|v| v.map(|i| i.to_string()))),
        "remove_our_techniques" => r(ri::remove_our_techniques(side, opt_i64(&req["provider"]))),
        "overlay_key_name" => {
            prefs::set_file(side.join("settings.json"));
            prefs::reset_good();
            r(ri::overlay_key_name(req["default"].as_str().unwrap_or("Home")))
        }
        "load" => ok(json!({"sections": sections(&Ini::load(&side.join("ReShade.ini"))),
                            "dump": Ini::load(&side.join("ReShade.ini")).dump()})),
        other => err(&format!("unknown call {other}")),
    }
}

fn names(req: &Value, key: &str) -> Vec<String> {
    req[key].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "parse" => {
                let ini = Ini::parse(arg(req, "text"));
                ok(json!({"sections": sections(&ini), "dump": ini.dump()}))
            }
            "ini_ops" => {
                let mut ini = Ini::parse(arg(req, "text"));
                let mut out = Vec::new();
                for o in req["ops"].as_array().cloned().unwrap_or_default() {
                    let a = |i: usize| o[i].as_str().unwrap_or("").to_string();
                    match a(0).as_str() {
                        "get" => out.push(json!(ini.get(&a(1), &a(2)))),
                        "set" => {
                            ini.set(&a(1), &a(2), &a(3));
                            out.push(Value::Null)
                        }
                        "set_default" => {
                            ini.set_default(&a(1), &a(2), &a(3));
                            out.push(Value::Null)
                        }
                        "index" => out.push(json!(ini.index(&a(1)))),
                        _ => out.push(json!("?")),
                    }
                }
                ok(json!({"results": out, "sections": sections(&ini), "dump": ini.dump()}))
            }
            "split_list" => ok(ri::split_list(arg(req, "raw"))),
            "join_list" => ok(ri::join_list(&names(req, "items"))),
            "ensure_define" => ok(ri::ensure_define(arg(req, "raw"), arg(req, "define"))),
            "starts_off" => ok(ri::starts_off(arg(req, "exe"))),
            "read" => {
                let d = PathBuf::from(pypath::pathlib_str(arg(req, "path")));
                match arg(req, "call") {
                    "addon_state" => ok(state(ri::addon_state(&d))),
                    "provider_in_preset" => r(ri::provider_in_preset(&d).map(|v| v.map(|i| i.to_string()))),
                    "load" => {
                        let ini = Ini::load(&d.join("ReShade.ini"));
                        ok(json!({"sections": sections(&ini), "dump": ini.dump()}))
                    }
                    "load_preset" => {
                        let ini = Ini::load(&d.join("ReShadePreset.ini"));
                        ok(json!({"sections": sections(&ini), "dump": ini.dump()}))
                    }
                    other => err(&format!("unknown call {other}")),
                }
            }
            "side" => {
                let side = PathBuf::from(pypath::pjoin(arg(req, "dir"), "rs"));
                let _ = fs::create_dir_all(&side);
                for m in names(req, "mkdirs") {
                    let _ = fs::create_dir_all(side.join(m));
                }
                if let Some(files) = req["files"].as_object() {
                    for (name, hx) in files {
                        let p = side.join(name);
                        if let Some(parent) = p.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        let _ = fs::write(&p, unhex(hx.as_str().unwrap_or("")));
                    }
                }
                for (name, t) in req["mtimes"].as_object().cloned().unwrap_or_default() {
                    let p = side.join(&name);
                    if let (Ok(f), Some(t)) = (fs::File::options().write(true).open(&p), t.as_f64()) {
                        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(t);
                        let _ = f.set_modified(when);
                    }
                }
                for n in names(req, "ro") {
                    set_attrs(&side.join(n), true, false);
                }
                for n in names(req, "hidden") {
                    set_attrs(&side.join(n), false, true);
                }
                let result = call(arg(req, "call"), &side, req);
                ok(json!({"result": result, "files": walk(&side)}))
            }
            _ => return None,
        })
    });
}
