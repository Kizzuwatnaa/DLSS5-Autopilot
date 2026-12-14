//! probe-covers: core/covers.py's questions, answered by the port.
#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};

use dlss5_core::probe::serve;
use dlss5_core::py::err::PyErr;
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::testkit::{set_attrs, unhex};
use dlss5_covers as covers;
use dlss5_covers::{Game, LErr};
use dlss5_net::testkit::{fake_net, setup};
use regex::Regex;
use serde_json::{json, Value};

fn game(req: &Value) -> Game {
    let g = &req["game"];
    Game {
        name: g["name"].as_str().unwrap_or("").into(),
        folder: g["folder"].as_str().unwrap_or("").into(),
        source: g["source"].as_str().unwrap_or("").into(),
    }
}

/// json.loads of a request's text argument
fn jarg(req: &Value, k: &str) -> J {
    match req[k].as_str() {
        Some(t) => pyjson::loads(t).unwrap_or(J::Null),
        None => J::Null,
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn kv(v: Vec<(String, PathBuf)>) -> Value {
    json!(v.into_iter().map(|(k, p)| (k, s(&p))).collect::<Vec<_>>())
}

fn dict_ids(d: &Dict) -> Value {
    json!(d
        .0
        .iter()
        .map(|(k, v)| (pyjson::py_str(k), dlss5_core::py::hashlib::sha1_hexdigest(pyjson::dumps(v, None, true).unwrap_or_default().as_bytes())))
        .collect::<Vec<_>>())
}

fn listing(dir: &Path, stamp: &Regex) -> Value {
    fn walk(root: &Path, d: &Path, out: &mut Vec<(String, String)>, stamp: &Regex) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                walk(root, &p, out, stamp);
                continue;
            }
            let b = std::fs::read(&p).unwrap_or_default();
            let c = if rel.ends_with("meta.json") {
                stamp.replace_all(&String::from_utf8_lossy(&b), "${1}T").into_owned()
            } else {
                dlss5_core::py::hashlib::sha1_hexdigest(&b)[..16].to_string()
            };
            set_attrs(&p, false, false);
            out.push((rel, c));
        }
    }
    let mut out = Vec::new();
    if !dir.as_os_str().is_empty() {
        walk(dir, dir, &mut out, stamp);
    }
    out.sort();
    json!(out)
}

fn main() {
    let stamp = Regex::new(r#"("(?:miss|when)": )[-0-9.e+a-zA-Z]+"#).unwrap();
    serve(|op, req| {
        let dir = setup(req);
        if let Some(items) = req["setup"].as_array() {
            for it in items {
                if it["ro"].as_bool() == Some(true) {
                    set_attrs(&dir.join(it["path"].as_str().unwrap_or("")), true, false);
                }
            }
        }
        let (_n, fake) = fake_net(req, &dir);
        dlss5_prefs::set_file(dir.join("settings.json"));
        dlss5_prefs::reset_good();
        covers::set_root(Some(dir.join("art")));
        covers::set_epic_data(if req["real_epic"].as_bool() == Some(true) { None } else { Some(dir.join("epic")) });
        covers::reset_catalog();
        dlss5_core::log::capture(true);
        let g = game(req);
        let r: Result<Value, PyErr> = match op {
            "online" => covers::online().map(|v| json!(v)),
            "undecided" => covers::undecided().map(|v| json!(v)),
            "key" => Ok(json!(covers::key(req["folder"].as_str().unwrap_or("")))),
            "norm_path_many" => Ok(json!(req["names"].as_array().unwrap().iter().map(|x| covers::norm_path(x.as_str().unwrap_or(""))).collect::<Vec<_>>())),
            "norm_many" => Ok(json!(req["names"].as_array().unwrap().iter().map(|x| covers::norm(x.as_str().unwrap_or(""))).collect::<Vec<_>>())),
            "strip_edition" => Ok(json!(covers::strip_edition(req["n"].as_str().unwrap_or("")))),
            "splitext" => Ok(json!(covers::splitext(req["p"].as_str().unwrap_or("")))),
            "image_ext" => Ok(json!(covers::image_ext(&unhex(req["hex"].as_str().unwrap_or(""))))),
            "user" => Ok(kv(covers::user(&g))),
            "got" => Ok(kv(covers::got(&g))),
            "meta" => covers::meta(&g).map(|d| json!(pyjson::dumps(&J::Dict(d), None, true).unwrap_or_default())),
            "store" => covers::store(&g, req["prefix"].as_str().unwrap_or(""), req["kind"].as_str().unwrap_or(""), &unhex(req["hex"].as_str().unwrap_or("")))
                .map(|p| json!(p.map(|x| s(&x)))),
            "pending" => covers::pending(&g, req["now"].as_f64()).map(|v| json!(v)),
            "set_user" => {
                let rd = req["readable"].as_bool();
                let f = move |_: &Path| rd.unwrap_or(true);
                let cb: Option<&dyn Fn(&Path) -> bool> = if rd.is_some() { Some(&f) } else { None };
                covers::set_user(&g, req["kind"].as_str().unwrap_or(""), req["src"].as_str().unwrap_or(""), cb).map(|v| json!(v))
            }
            "reset_user" => {
                covers::reset_user(&g);
                Ok(Value::Null)
            }
            "xbox_file" => Ok(json!(covers::xbox_file(&dlss5_core::py::path::pathlib_str(req["folder"].as_str().unwrap_or("")), req["rel"].as_str().unwrap_or("")))),
            "xbox" => Ok(json!(covers::xbox(req["folder"].as_str().unwrap_or("")))),
            "parse_catcache" => covers::parse_catcache(&unhex(req["hex"].as_str().unwrap_or(""))).map(|d| dict_ids(&d)),
            "catalog_items" => covers::catalog_items().map(|d| dict_ids(&d)),
            "catalog_twice" => covers::catalog_items().and_then(|_| covers::catalog_items()).map(|d| dict_ids(&d)),
            "epic_manifest" => {
                let m = req["manifests"].as_str().map(PathBuf::from);
                covers::epic_manifest(req["folder"].as_str().unwrap_or(""), m.as_deref())
                    .map(|v| json!(v.map(|x| pyjson::dumps(&x, None, true).unwrap_or_default())))
            }
            "epic_urls" => {
                let cat = if req["real_epic"].as_bool() == Some(true) {
                    covers::catalog_items().map(|a| (*a).clone())
                } else {
                    covers::parse_catcache(&unhex(req["hex"].as_str().unwrap_or("")))
                };
                cat.and_then(|c| covers::epic_urls(&jarg(req, "manifest"), &c)).map(|v| json!(v))
            }
            "match" => covers::match_(req["name"].as_str().unwrap_or(""), &jarg(req, "items")).map(|v| json!(v.map(|a| a.to_string()))),
            "steam_urls" => {
                let assets = req["assets"].as_str().map(|_| jarg(req, "assets"));
                covers::steam_urls(&jarg(req, "appid"), assets.as_ref()).map(|v| json!(v))
            }
            "steam_assets" | "get" | "lookup" => {
                let r: Result<Value, LErr> = match op {
                    "steam_assets" => covers::steam_assets(&jarg(req, "appid"), &fake)
                        .map(|v| json!(v.map(|x| pyjson::dumps(&x, None, true).unwrap_or_default()))),
                    "get" => covers::get(req["url"].as_str().unwrap_or(""), req["limit"].as_u64().unwrap_or(0) as usize, &fake)
                        .map(|v| json!(v.map(|b| dlss5_core::testkit::hex(&b)))),
                    _ => covers::lookup(&g, &jarg(req, "appid"), &fake).map(|v| json!(v)).map_err(LErr::Py),
                };
                match r {
                    Ok(v) => Ok(v),
                    Err(LErr::Off) => Ok(json!({"raised": "_SwitchedOff"})),
                    Err(LErr::Offline(m)) => Ok(json!({"raised": "_Offline", "msg": m})),
                    Err(LErr::Py(e)) => Err(e),
                }
            }
            _ => return None,
        };
        let mut v = match r {
            Ok(x) => json!({ "ok": x }),
            Err(e) => json!({ "err": e.cls }),
        };
        let lines: Vec<String> = dlss5_core::log::capture(false).into_iter().map(|(_, t)| t).collect();
        v["log"] = json!(lines);
        v["calls"] = json!(*fake.calls.lock().unwrap());
        v["files"] = listing(&dir, &stamp);
        Some(v)
    });
}
