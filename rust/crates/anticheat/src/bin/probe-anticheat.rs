//! probe-anticheat: core/anticheat.py's questions, answered by the port.

use dlss5_anticheat as ac;
use dlss5_core::probe::{arg, ok, path, serve};
use serde_json::json;

fn main() {
    serve(|op, req| {
        Some(match op {
            "match" => ok(ac::match_name(arg(req, "name"))),
            "detect" => {
                let f = ac::detect(&path(req, "install"), &path(req, "folder"));
                ok(json!({"products": f.products, "evidence": f.evidence, "present": f.present(),
                    "summary": f.summary(), "found": f.found(), "message": ac::message(&f)}))
            }
            "message" => {
                let list = |k: &str| -> Vec<String> {
                    req[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default()
                };
                let f = ac::Finding { products: list("products"), evidence: list("evidence") };
                ok(json!({"present": f.present(), "summary": f.summary(), "found": f.found(),
                    "message": ac::message(&f)}))
            }
            "swap_message" => ok(ac::swap_message(arg(req, "name"))),
            _ => return None,
        })
    });
}
