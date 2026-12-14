//! probe-benchmark: core/benchmark.py's questions, answered by the port.
//! Every answer is json.dumps of the result (a string); values that came
//! from a file come in as JSON text and are read with json.loads' model.
#![allow(clippy::result_large_err)]

use dlss5_benchmark as b;
use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::json::{self as pyjson, J};
use serde_json::Value;

fn st<'a>(req: &'a Value, k: &str) -> &'a str {
    req[k].as_str().unwrap_or("")
}

fn opt<'a>(req: &'a Value, k: &str) -> Option<&'a str> {
    req[k].as_str()
}

fn jt(req: &Value, k: &str) -> Option<J> {
    req[k].as_str().and_then(|t| pyjson::loads_py(t).ok())
}

fn answer(a: b::Answer) -> J {
    J::List(vec![J::s(&a.0), a.1.unwrap_or(J::Null), J::s(&a.2)])
}

fn done(j: J) -> Value {
    match pyjson::dumps(&j, None, true) {
        Ok(t) => ok(t),
        Err(c) => err(c),
    }
}

fn main() {
    serve(|op, req| {
        let now = req["now"].as_f64();
        let since = req["since"].as_f64();
        Some(match op {
            "parse" => done(answer(b::parse(st(req, "text"), now.unwrap_or(0.0), since, st(req, "exe")))),
            "parse_request" => done(match b::parse_request(st(req, "text")) {
                Some((s, u)) => J::List(vec![pyjson::from_serde(&s.into()), pyjson::from_serde(&u.into())]),
                None => J::Null,
            }),
            "folder_of" => done(J::s(&b::folder_of(st(req, "game_dir"), opt(req, "exe")))),
            "state" => done(answer(b::state(st(req, "game_dir"), opt(req, "exe"), since, now))),
            "read" => done(b::read(st(req, "game_dir"), opt(req, "exe"), since, now).unwrap_or(J::Null)),
            "request" => {
                let seconds = req["seconds"].as_i64().unwrap_or(b::DEFAULT_SECONDS);
                match b::request(st(req, "game_dir"), opt(req, "exe"), seconds, req["now"].as_i64()) {
                    Ok(t) => {
                        let folder = b::folder_of(st(req, "game_dir"), opt(req, "exe"));
                        let p = dlss5_core::py::path::pjoin(&folder, b::REQUEST);
                        let body = std::fs::read_to_string(p).unwrap_or_default();
                        let tmp = std::path::Path::new(&folder).join(format!("{}.tmp", b::REQUEST)).exists();
                        done(J::List(vec![pyjson::from_serde(&t.into()), J::s(&body), J::Bool(tmp)]))
                    }
                    Err(e) => err(&e.cls),
                }
            }
            "request_msg" => match b::request(st(req, "game_dir"), opt(req, "exe"), req["seconds"].as_i64().unwrap_or(60), Some(1)) {
                Ok(_) => done(J::Null),
                Err(e) => done(J::s(&e.msg)),
            },
            "cancel" => {
                if req["seed"].as_bool().unwrap_or(false) {
                    let f = b::folder_of(st(req, "game_dir"), opt(req, "exe"));
                    let _ = std::fs::write(dlss5_core::py::path::pjoin(&f, b::REQUEST), "{}");
                }
                done(J::Bool(b::cancel(st(req, "game_dir"), opt(req, "exe"))))
            }
            "summary" => done(b::summary(jt(req, "result").as_ref()).map(|s| s.to_j()).unwrap_or(J::Dict(Default::default()))),
            "share_fields" => done(b::share_fields(jt(req, "result").as_ref())),
            "measured" => done(b::measured(jt(req, "result").as_ref(), st(req, "route")).unwrap_or(J::Null)),
            "available" => done(J::Bool(b::available(req["route"].as_str().unwrap_or("")))),
            "probe_failed" => done(match b::probe_failed(&req["heart"], &req["since"]) {
                Some(m) => J::s(&m),
                None => J::Null,
            }),
            _ => return None,
        })
    });
}
