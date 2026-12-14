//! probe-mfg: core/mfg.py's questions, answered by the port.
//!
//! "steps" with "dir" run in this side's own folder (<dir>\rs; Python uses
//! <dir>\py) built from "files"/"attrs"/"copies", on the fake network of
//! "net" with the download cache at {side}\cache. The answer is every
//! step's result, the requests the network saw, and every byte left in the
//! folder (a long file as the sha256 of its hex). Without "dir" the steps
//! only read (the game folders on this machine).

use dlss5_core::probe::{ok, serve};
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::testkit::{side_out, side_setup};
use dlss5_mfg as m;
use dlss5_net::{testkit as nt, Net};
use serde_json::{json, Value};

fn e(x: PyErr) -> Value {
    json!({"err": x.cls, "msg": x.msg})
}

fn res(x: PyResult<Value>) -> Value {
    match x {
        Ok(v) => json!({ "ok": v }),
        Err(x) => e(x),
    }
}

fn st(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn opt(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(dlss5_core::py::val::str_of).collect()
}

fn step(s: &Value, net: Option<&Net>) -> Value {
    let mut lines: Vec<String> = Vec::new();
    let out = match s["op"].as_str().unwrap_or("") {
        "ours" => res(m::ours(&dlss5_core::py::path::pathlib_str(&st(&s["dir"]))).map(|o| {
            let mut v: Vec<String> = o.into_iter().collect();
            v.sort();
            json!(v)
        })),
        "has_dlssg" => {
            let w: Vec<Value> = s["written"].as_array().cloned().unwrap_or_default();
            res(m::has_dlssg(&st(&s["game"]), opt(&s["install"]).as_deref(), &w).map(Value::from))
        }
        "find" => json!({"ok": dlss5_dlss::find_dlss_files(&dlss5_core::py::path::pathlib_str(&st(&s["game"])), None, &m::DLSSG_FILES, &[])}),
        "applies" => {
            let sm = if dlss5_core::py::val::eq(&s["sm"], &json!(89)) { Some(89) } else { None };
            res(m::applies(sm, s["api"].as_str().unwrap_or(""), &st(&s["install"]), opt(&s["game"]).as_deref())
                .map(|(a, b)| json!([a, b])))
        }
        "free_for_loader" => res(m::free_for_loader(&st(&s["dir"]), &st(&s["name"]), &strs(&s["ours"])).map(Value::from)),
        "loader_name" => res(m::loader_name(
            opt(&s["exe"]).as_deref(),
            &strs(&s["taken"]),
            opt(&s["exe_dir"]).as_deref(),
            &strs(&s["ours"]),
        )
        .map(|x| json!(x))),
        "existing_plugins" => res(m::existing_plugins(&st(&s["dir"])).map(|x| json!(x))),
        "is_loader" => json!({"ok": m::is_loader(&dlss5_core::py::path::pathlib_str(&st(&s["path"])))}),
        "ini_set" => {
            let vals: Vec<(String, String)> =
                s["values"].as_array().into_iter().flatten().map(|p| (st(&p[0]), st(&p[1]))).collect();
            json!({"ok": dlss5_optiscaler::ini_set(&st(&s["text"]), &st(&s["section"]), &vals)})
        }
        "check_zip" => {
            let names = strs(&s["names"]);
            let n: Vec<&str> = names.iter().map(String::as_str).collect();
            res(m::check_zip(&dlss5_core::py::path::pathlib_str(&st(&s["zip"])), &n, &st(&s["what"])).map(|_| Value::Null))
        }
        "resolve" => match net {
            Some(n) => res(m::resolve(n).map(|(a, b)| json!([a, b]))),
            None => json!({"err": "no net"}),
        },
        "resolve_loader" => match net {
            Some(n) => res(m::resolve_loader(n).map(|(a, b)| json!([a, b]))),
            None => json!({"err": "no net"}),
        },
        "install" => match net {
            Some(n) => {
                let x = m::install(
                    n,
                    &st(&s["exe_dir"]),
                    opt(&s["exe"]).as_deref(),
                    &mut |l| lines.push(l.to_string()),
                    &strs(&s["taken"]),
                    &strs(&s["preinstalled"]),
                );
                res(x.map(|(t, w)| json!([t, w])))
            }
            None => json!({"err": "no net"}),
        },
        "remove_leftovers" => {
            let x = m::remove_leftovers(&st(&s["exe_dir"]), &strs(&s["preinstalled"]), &mut |l| lines.push(l.to_string()));
            res(x.map(|g| json!(g)))
        }
        op => json!({"err": format!("unknown step {op}")}),
    };
    let mut out = out;
    if matches!(s["op"].as_str(), Some("install") | Some("remove_leftovers")) {
        out["log"] = json!(lines);
    }
    out
}

/// A file listed longer than this is answered by the sha256 of its hex.
const LONG: usize = 4096;

fn shorten(v: &mut Value) {
    use sha2::Digest;
    let Some(files) = v["files"].as_array_mut() else { return };
    for f in files {
        if let Some(h) = f[1].as_str() {
            if h.len() > LONG {
                let d: String = sha2::Sha256::digest(h.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
                f[1] = json!(format!("sha:{d}:{}", h.len() / 2));
            }
        }
    }
}

fn consts() -> Value {
    json!({
        "API": m::API, "ASSET_PREFIX": m::ASSET_PREFIX, "PIN_TAG": m::PIN_TAG, "PIN_API": m::PIN_API,
        "LOADER_API": m::LOADER_API, "LOADER_ASSET": m::LOADER_ASSET, "FILES": m::FILES,
        "UI_ADDON": m::UI_ADDON, "LOADER_DLL": m::LOADER_DLL, "LOADER_NAMES": m::LOADER_NAMES,
        "GLOBAL_SETS": m::GLOBAL_SETS.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
        "BACKUP_SUFFIX": m::BACKUP_SUFFIX, "MANIFEST": m::MANIFEST, "ADA": m::ADA,
        "DLSSG_FILES": m::DLSSG_FILES, "PLUGINS_DIR": m::PLUGINS_DIR, "PLUGIN_FILES": m::PLUGIN_FILES,
        "same_backup_suffix": m::BACKUP_SUFFIX == dlss5_installbase::BACKUP_SUFFIX,
    })
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "consts" => ok(consts()),
            "steps" => {
                if req.get("dir").is_none() {
                    let out: Vec<Value> = req["steps"].as_array().into_iter().flatten().map(|s| step(s, None)).collect();
                    return Some(ok(out));
                }
                let (req, root) = side_setup(req)?;
                for c in req["copies"].as_array().into_iter().flatten() {
                    let dst = dlss5_core::py::path::pjoin(&root, &st(&c[0]));
                    let _ = std::fs::create_dir_all(dlss5_core::py::path::parent(&dst));
                    let _ = std::fs::copy(st(&c[1]), &dst);
                }
                let (net, fake) = nt::fake_net(&req, std::path::Path::new(&root));
                let out: Vec<Value> = req["steps"].as_array().into_iter().flatten().map(|s| step(s, Some(&net))).collect();
                let calls: Vec<Value> = fake.calls.lock().unwrap().iter().map(|c| c["url"].clone()).collect();
                let sleeps = fake.sleeps.lock().unwrap().clone();
                let mut v = side_out(json!({"steps": out, "calls": calls, "sleeps": sleeps, "fallback": net.last_fallback()}), &root);
                shorten(&mut v);
                v
            }
            _ => return None,
        })
    });
}
