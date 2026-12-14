//! probe-setcode: core/setcode.py's questions, answered by the port.
//! An answer is json.dumps of the result, or the CodeError's sentence as
//! {"code_error": ...} inside it.

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_setcode as c;

fn done(j: J) -> serde_json::Value {
    match pyjson::dumps(&j, None, true) {
        Ok(t) => ok(t),
        Err(e) => err(e),
    }
}

fn code_err(m: &str) -> J {
    let mut d = pyjson::Dict::new();
    d.set(J::s("code_error"), J::s(m));
    J::Dict(d)
}

fn main() {
    serve(|op, req| {
        let settings = req["settings"].as_str().and_then(|t| pyjson::loads_py(t).ok());
        Some(match op {
            "encode" => done(match c::encode(req["route"].as_str().unwrap_or(""), settings.as_ref()) {
                Ok(s) => J::s(&s),
                Err(m) => code_err(m),
            }),
            "decode" => done(match c::decode(req["code"].as_str()) {
                Ok((r, s)) => J::List(vec![J::s(&r), s]),
                Err(m) => code_err(m),
            }),
            "normal" => done(J::s(&c::normal(req["code"].as_str()))),
            "roundtrip" => done(match c::encode(req["route"].as_str().unwrap_or(""), settings.as_ref()) {
                Ok(s) => match c::decode(Some(&s)) {
                    Ok((r, d)) => J::List(vec![J::s(&s), J::s(&r), d]),
                    Err(m) => code_err(m),
                },
                Err(m) => code_err(m),
            }),
            _ => return None,
        })
    });
}
