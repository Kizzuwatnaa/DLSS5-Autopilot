//! probe-i18n: core/i18n.py's questions, answered by the port.

use dlss5_core::probe::{ok, serve};
use dlss5_core::py::val::str_of;
use dlss5_i18n as i;
use serde_json::Value;

/// A code as Python's normalise sees it: anything not a string is unknown.
fn code_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "t" => {
                let fmt: Vec<(String, String)> = match &req["fmt"] {
                    Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), str_of(v))).collect(),
                    _ => Vec::new(),
                };
                let n = req.get("n").filter(|v| !v.is_null());
                let code = code_of(&req["code"]);
                ok(i::get(Some(&code), &str_of(&req["key"]), n, &fmt))
            }
            "plural" => ok(i::plural_category(&code_of(&req["code"]), &req["n"])),
            "normalise" => ok(match &req["code"] {
                Value::String(s) => i::normalise(s),
                _ => None,
            }),
            "langid" => ok(i::from_langid(req["n"].as_i64().unwrap_or(-1))),
            "verdict" => {
                let text = match &req["text"] {
                    Value::Null => String::new(),
                    v => str_of(v),
                };
                ok(i::verdict(&text, Some(&code_of(&req["code"]))))
            }
            _ => return None,
        })
    });
}
