//! probe-sharecard: core/sharecard.py's questions, answered by the port.
//! An answer is json.dumps of the result; a raised error is its class, and
//! a CardError's sentence where the question asks for it.
#![allow(clippy::result_large_err)]

use std::collections::HashMap;

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_sharecard as c;
use serde_json::Value;

fn st<'a>(req: &'a Value, k: &str) -> &'a str {
    req[k].as_str().unwrap_or("")
}

fn done(r: Result<J, dlss5_core::py::err::PyErr>) -> Value {
    match r {
        Ok(j) => match pyjson::dumps(&j, None, true) {
            Ok(t) => ok(t),
            Err(e) => err(e),
        },
        Err(e) => err(&e.cls),
    }
}

fn opt_s(v: Option<String>) -> J {
    v.map(|s| J::s(&s)).unwrap_or(J::Null)
}

fn pic(v: &Value) -> Option<c::Pic> {
    let a = v.as_array()?;
    Some(c::Pic { path: a.first()?.as_str()?.to_string(), w: a.get(1)?.as_i64()?, h: a.get(2)?.as_i64()? })
}

fn int(v: i64) -> J {
    pyjson::from_serde(&v.into())
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "safe_name" => done(Ok(J::s(&c::safe_name(st(req, "name"))))),
            "place" => {
                let env: HashMap<String, String> = req["env"]
                    .as_object()
                    .map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
                    .unwrap_or_default();
                done(Ok(J::s(&c::place(st(req, "kind"), Some(&env)))))
            }
            "find_shot" => done(Ok(opt_s(c::find_shot(st(req, "folder"), st(req, "stem"))))),
            "find_clip" => done(Ok(opt_s(c::find_clip(st(req, "folder"), st(req, "stem"))))),
            "stamp" => done(c::stamp(req["now"].as_i64().unwrap_or(-1)).map(|s| J::s(&s))),
            "out_path" => done(c::out_path(st(req, "folder"), st(req, "stem"), req["now"].as_i64().unwrap_or(-1)).map(|s| J::s(&s))),
            "fit" => {
                let b: Vec<i64> = req["box"].as_array().map(|a| a.iter().map(|x| x.as_i64().unwrap_or(0)).collect()).unwrap_or_default();
                let r = c::fit(req["iw"].as_i64().unwrap_or(1), req["ih"].as_i64().unwrap_or(1), [b[0], b[1], b[2], b[3]]);
                done(Ok(J::List(r.iter().map(|v| int(*v)).collect())))
            }
            "plan" => {
                let bench = req["bench"].as_str().and_then(|t| pyjson::loads_py(t).ok());
                done(c::plan(
                    st(req, "game"),
                    st(req, "stem"),
                    st(req, "gpu"),
                    st(req, "driver"),
                    st(req, "route"),
                    bench.as_ref(),
                    pic(&req["shot"]).as_ref(),
                    pic(&req["clip"]).as_ref(),
                    st(req, "version"),
                    req["now"].as_i64().unwrap_or(-1),
                ))
            }
            "font_file" => done(Ok(J::Bool(c::font_file(req["bold"].as_bool().unwrap_or(false), req["windir"].as_str()).is_some()))),
            "load" => done(Ok(match c::load(st(req, "path")) {
                Some(im) => J::List(vec![int(im.width() as i64), int(im.height() as i64)]),
                None => J::Null,
            })),
            "make" | "make_keep" => {
                let bench = req["bench"].as_str().and_then(|t| pyjson::loads_py(t).ok());
                let clip = match req["clip"].as_str() {
                    Some(p) => c::Clip::Frame(p.to_string()),
                    None => c::Clip::Off,
                };
                let r = c::make(
                    st(req, "game"),
                    req["exe"].as_str(),
                    st(req, "route"),
                    st(req, "gpu"),
                    st(req, "driver"),
                    bench.as_ref(),
                    st(req, "version"),
                    req["pictures"].as_str(),
                    req["videos"].as_str(),
                    clip,
                    req["now"].as_i64(),
                );
                match r {
                    Ok(out) => {
                        let dims = c::load(&out).map(|im| (im.width() as i64, im.height() as i64)).unwrap_or((0, 0));
                        let tmp = std::path::Path::new(&format!("{out}.tmp")).exists();
                        if op == "make" {
                            let _ = std::fs::remove_file(&out);
                        }
                        let name = dlss5_core::py::path::name(&out);
                        done(Ok(J::List(vec![J::s(&name), int(dims.0), int(dims.1), J::Bool(tmp)])))
                    }
                    Err(e) if e.cls == "CardError" => done(Ok(J::List(vec![J::s("CardError"), J::s(&e.msg)]))),
                    Err(e) => err(&e.cls),
                }
            }
            _ => return None,
        })
    });
}
