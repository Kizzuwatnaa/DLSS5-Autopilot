//! probe-probe: core/probe.py's questions, answered by the port.

use dlss5_core::probe::{arg, ok, serve};
use dlss5_probe as p;
use serde_json::{json, Map, Value};

fn heartbeat(req: &Value) -> Map<String, Value> {
    req["d"].as_object().cloned().unwrap_or_default()
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "utc" => ok(p::utc(arg(req, "text")).filter(|_| req["text"].is_string())),
            "parse" => ok(p::parse(arg(req, "text"))),
            "read" => ok(p::read(arg(req, "folder"), req["since"].as_f64(), req["pid"].as_i64())),
            "state" => {
                let now = req["now"].as_f64();
                ok(p::state(&heartbeat(req), arg(req, "route"), now, p::STALE_S))
            }
            "user_answer" => {
                let d = req["d"].as_object();
                ok(p::user_answer(d).map(|(w, n)| json!([w, n])))
            }
            "feed_techniques" => ok(p::feed_techniques(&heartbeat(req))),
            "vram_line" => ok(p::vram_line(&heartbeat(req))),
            "vram_tight" => ok(p::vram_tight(&heartbeat(req))),
            "report_lines" => ok(p::report_lines(p::parse(arg(req, "text")).as_ref())),
            _ => return None,
        })
    });
}
