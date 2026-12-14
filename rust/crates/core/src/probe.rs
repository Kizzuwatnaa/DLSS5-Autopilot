//! The stdin/stdout loop every probe-<module> binary runs: one JSON request
//! per line in, one JSON answer per line out. _tools/rust_diff.py puts the
//! same request to the Python module and compares the two answers.
//!
//! An answer is {"ok": value} or {"err": "<Python exception class>"}, so a
//! port that raises where Python raises is equal too.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

/// A request's string argument, "" when absent.
pub fn arg<'a>(req: &'a Value, key: &str) -> &'a str {
    req[key].as_str().unwrap_or("")
}

/// A request's path argument, read the way Path(s) reads it.
pub fn path(req: &Value, key: &str) -> std::path::PathBuf {
    crate::py::norm(arg(req, key))
}

pub fn ok<T: serde::Serialize>(v: T) -> Value {
    json!({ "ok": v })
}

pub fn err(class: &str) -> Value {
    json!({ "err": class })
}

/// Serve until stdin closes. `answer` gets the op name and the request;
/// None means the op is not known.
pub fn serve(answer: impl Fn(&str, &Value) -> Option<Value>) {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(req) => {
                let op = req["op"].as_str().unwrap_or("").to_string();
                answer(&op, &req).unwrap_or_else(|| json!({ "err": format!("unknown op {op}") }))
            }
            Err(e) => json!({ "err": format!("bad request: {e}") }),
        };
        let _ = writeln!(out, "{reply}");
        let _ = out.flush();
    }
}
