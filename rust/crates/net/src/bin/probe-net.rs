//! probe-net: core/net.py's questions, answered by the port.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::path::{Path, PathBuf};

use dlss5_core::probe::{arg, serve};
use dlss5_net::net::{self, Failure};
use dlss5_net::testkit::{answer, chain, err_json, fake_net, setup};
use dlss5_net::PyResult;
use serde_json::{json, Value};

fn strs(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
}

fn plain(r: PyResult<Value>) -> Value {
    match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => err_json(&e),
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn main() {
    serve(|op, req| {
        let dir = setup(req);
        let (n, fake) = fake_net(req, &dir);
        let p = |k: &str| PathBuf::from(arg(req, k));
        let pure = match op {
            "human" => Some(plain(Ok(json!(net::human(req["n"].as_f64().unwrap_or(0.0)))))),
            "untrusted" => Some(plain(Ok(match net::untrusted(arg(req, "name"), arg(req, "text")) {
                Some(e) => json!([e.cls, e.msg]),
                None => Value::Null,
            }))),
            "net_kind" => Some(plain(Ok(json!(match req.get("text") {
                Some(t) => net::net_kind(Failure::Text(t.as_str().unwrap_or(""))),
                None => net::net_kind(Failure::Err(&chain(&json!([req["exc"]])).unwrap())),
            })))),
            "net_explain" => Some(plain(Ok(json!(net::net_explain(arg(req, "kind"), arg(req, "host")))))),
            "unreachable" => {
                let e = chain(&json!([req["exc"]])).unwrap();
                Some(plain(Ok(match net::unreachable(arg(req, "host"), &e) {
                    Some(u) => json!([u.cls, u.msg]),
                    None => Value::Null,
                })))
            }
            "is_disk_full" => Some(plain(Ok(json!(net::is_disk_full(chain(&req["chain"]).as_ref()))))),
            "disk_full_message" => {
                let e = chain(&req["chain"]).unwrap();
                Some(plain(Ok(json!(net::disk_full_message(&e, req["game_dir"].as_str(), req["cache_dir"].as_str())))))
            }
            "looks_right" => Some(plain(net::looks_right(&p("path"), arg(req, "suffix")).map(|b| json!(b)))),
            "sha256" => Some(plain(net::sha256(&p("path")).map(|b| json!(b)))),
            "inside" => Some(plain(
                net::inside(arg(req, "root"), arg(req, "rel"), req["absolute_ok"].as_bool().unwrap_or(false))
                    .map(|t| json!(s(&t))),
            )),
            "zip_members" => Some(plain(net::zip_members(&p("zip")).map(|v| json!(v)))),
            _ => None,
        };
        if let Some(v) = pure {
            return Some(v);
        }
        let r: PyResult<Value> = match op {
            "unzip_inside" => net::unzip_inside(&p("zip"), &p("dest")).map(|_| Value::Null),
            "refuse_links" => net::refuse_links(&p("root")).map(|_| Value::Null),
            "extract_one" => net::extract_one(&p("zip"), arg(req, "suffix"), &p("dest")).map(|_| Value::Null),
            "extract_tree" => {
                let ext = strs(&req["only_ext"]);
                let names = strs(&req["only_names"]);
                net::extract_tree(
                    &p("zip"),
                    arg(req, "inner"),
                    arg(req, "dest_dir"),
                    arg(req, "out_root"),
                    ext.as_deref(),
                    names.as_deref(),
                )
                .map(|v| json!(v))
            }
            "download" => {
                let mut prog: Vec<(i64, i64)> = Vec::new();
                let mut cb = |d: i64, t: i64| prog.push((d, t));
                let r = n.download(
                    arg(req, "url"),
                    arg(req, "name"),
                    if req["progress"].as_bool() == Some(false) { None } else { Some(&mut cb) },
                    req["force"].as_bool().unwrap_or(false),
                    req["attempts"].as_i64().unwrap_or(4),
                );
                r.map(|p| json!([s(&p), prog]))
            }
            "fetch_text" => n.fetch_text(arg(req, "url")).map(|b| json!(String::from_utf8_lossy(&b))),
            "json_get" => n.json_get(arg(req, "url")),
            "cache_size" => Ok(json!(n.cache_size())),
            "clear_cache" => {
                n.clear_cache();
                Ok(Value::Null)
            }
            "cache_dir" => n.cache_dir().map(|p| json!(s(&p))),
            _ => return None,
        };
        let fname = r.as_ref().err().map(|e| e.filename.clone());
        let mut v = answer(&n, &fake, &dir, r);
        if req["want_filename"].as_bool() == Some(true) {
            if let Some(f) = fname {
                v["filename"] = json!(f.map(|f| f.replace(arg(req, "dir"), "{dir}")));
            }
        }
        Some(v)
    });
}
