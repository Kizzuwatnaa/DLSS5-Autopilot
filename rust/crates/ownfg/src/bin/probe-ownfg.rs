//! probe-ownfg: core/ownfg.py's questions, answered by the port.
//!
//! A question with "dir" runs in its own side folder (<dir>\rs; Python uses
//! <dir>\py) built from "files"/"attrs", with the settings file at
//! {side}\app\settings.json unless "prefs" names another; "steps" run one
//! after another there and the answer is every step's result plus every
//! byte left in the folder.

use dlss5_core::probe::{ok, serve};
use dlss5_core::testkit::{side_out, side_setup};
use dlss5_ownfg as o;
use dlss5_prefs as prefs;
use serde_json::{json, Value};

fn e(x: dlss5_core::py::err::PyErr) -> Value {
    json!({"err": x.cls, "msg": x.msg})
}

fn r<T: serde::Serialize>(x: dlss5_core::py::err::PyResult<T>) -> Value {
    match x {
        Ok(v) => json!({ "ok": v }),
        Err(x) => e(x),
    }
}

fn st(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn pairs(v: &[(String, String)]) -> Value {
    json!(v.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>())
}

fn step(s: &Value) -> Value {
    let key = st(&s["key"]);
    match s["op"].as_str().unwrap_or("") {
        "store_dir" => json!({"ok": o::store_dir(&key)}),
        "dests" => json!({"ok": o::dests(&key)}),
        "label" => json!({"ok": o::label(&key)}),
        "stored" => r(o::stored(&key).map(|v| pairs(&v))),
        "available" => r(o::available()),
        "identify" => {
            let picked: Vec<String> = s["picked"].as_array().into_iter().flatten().map(st).collect();
            r(o::identify(&picked).map(|(k, f)| json!([k, pairs(&f)])))
        }
        "store" => {
            let files: Vec<(String, String)> =
                s["files"].as_array().into_iter().flatten().map(|p| (st(&p[0]), st(&p[1]))).collect();
            r(o::store(&key, &files))
        }
        "forgotten" => json!({"ok": o::forgotten(&key)}),
        "forget" => {
            o::forget(&key);
            json!({"ok": null})
        }
        "recorded" => r(o::recorded(&s["man"]).map(|(a, b)| json!([a, b]))),
        "refusal" => {
            let names: Option<Vec<String>> =
                s["optis"].as_array().map(|a| a.iter().map(|x| st(x).to_lowercase()).collect());
            let f = |p: &str| -> bool {
                let n = dlss5_core::py::path::name(p).to_lowercase();
                names.as_ref().map(|v| v.contains(&n)).unwrap_or(false)
            };
            let fr: Option<&dyn Fn(&str) -> bool> = if names.is_some() { Some(&f) } else { None };
            r(o::refusal(
                &st(&s["root"]),
                &key,
                &st(&s["opti_proxy"]),
                &s["man"],
                s["route_changes"].as_bool().unwrap_or(false),
                fr,
            ))
        }
        "remove_leftovers" => {
            let mut lines: Vec<String> = Vec::new();
            let res = o::remove_leftovers(&st(&s["root"]), &s["man"], &st(&s["keep_key"]), &mut |l| lines.push(l.to_string()));
            match res {
                Ok(g) => json!({"ok": [g, lines]}),
                Err(x) => json!({"err": x.cls, "msg": x.msg, "log": lines}),
            }
        }
        "settings" => {
            let f = prefs::file();
            json!({"ok": std::fs::read(&f).ok().map(|b| String::from_utf8_lossy(&b).into_owned())})
        }
        op => json!({"err": format!("unknown step {op}")}),
    }
}

fn consts() -> Value {
    let recs: Vec<Value> = o::recipes()
        .iter()
        .map(|r| {
            json!({
                "key": r.key, "label": r.label,
                "files": r.files.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
                "markers": r.markers.iter().map(|m| String::from_utf8_lossy(m).into_owned()).collect::<Vec<_>>(),
                "names": r.names, "tip": r.tip,
            })
        })
        .collect();
    json!({
        "recipes": recs, "alts": o::SM86_ALTERNATIVES, "store": o::STORE,
        "untried": o::UNTRIED, "forgotten": o::FORGOTTEN,
    })
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "consts" => ok(consts()),
            "steps" => {
                if req.get("dir").is_none() {
                    if let Some(p) = req["prefs"].as_str() {
                        prefs::set_file(std::path::PathBuf::from(p));
                        prefs::reset_good();
                    }
                    // read-only: no folder of its own (real game folders)
                    let out: Vec<Value> = req["steps"].as_array().into_iter().flatten().map(step).collect();
                    return Some(ok(out));
                }
                let (req, root) = side_setup(req)?;
                let pf = match req["prefs"].as_str() {
                    Some(p) => p.to_string(),
                    None => dlss5_core::py::path::pjoin(&root, "app\\settings.json"),
                };
                prefs::set_file(std::path::PathBuf::from(pf));
                prefs::reset_good();
                let out: Vec<Value> = req["steps"].as_array().into_iter().flatten().map(step).collect();
                side_out(json!(out), &root)
            }
            _ => return None,
        })
    });
}
