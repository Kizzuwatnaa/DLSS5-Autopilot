//! probe-child: core/child.py's questions, answered by the port: real
//! harmless programs (cmd, findstr, ping) started both ways.
#![allow(clippy::result_large_err)]

use dlss5_child::{self as child, Io, Opts};
use dlss5_core::probe::serve;
use dlss5_core::py::err::PyErr;
use dlss5_core::testkit::{hex, unhex};
use serde_json::{json, Value};

fn io(v: &Value) -> Io {
    match v.as_str() {
        Some("pipe") => Io::Pipe,
        Some("null") => Io::Null,
        Some("stdout") => Io::Stdout,
        _ => Io::Inherit,
    }
}

fn main() {
    serve(|op, req| {
        let args: Vec<String> = req["args"].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default();
        let opts = Opts {
            env: req["env"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect()),
            cwd: req["cwd"].as_str().map(String::from),
            creationflags: req["creationflags"].as_u64().unwrap_or(0) as u32,
            stdin: io(&req["stdin"]),
            stdout: io(&req["stdout"]),
            stderr: io(&req["stderr"]),
        };
        let setenv = req["setenv"].as_object().cloned().unwrap_or_default();
        for (k, v) in &setenv {
            std::env::set_var(k, v.as_str().unwrap_or(""));
        }
        let txt = req["text"].as_bool() == Some(true);
        let enc = req["encoding"].as_str();
        let replace = req["errors"].as_str() == Some("replace");
        let show = |b: Option<Vec<u8>>| -> Result<Value, PyErr> {
            Ok(match b {
                None => Value::Null,
                Some(b) if txt => json!(child::text(&b, enc, replace)?),
                Some(b) => json!(hex(&b)),
            })
        };
        let r: Result<Value, PyErr> = match op {
            "run" if txt => {
                let input = req["input"].as_str().map(|h| String::from_utf8_lossy(&unhex(h)).into_owned());
                child::run_text(&args, &opts, input.as_deref(), req["capture"].as_bool() == Some(true), req["timeout"].as_f64(),
                                req["check"].as_bool() == Some(true), enc, replace)
                    .map(|c| json!({"returncode": c.returncode, "stdout": c.stdout, "stderr": c.stderr}))
            }
            "run" => {
                let input = req["input"].as_str().map(unhex);
                child::run(&args, &opts, input.as_deref(), req["capture"].as_bool() == Some(true), req["timeout"].as_f64(), req["check"].as_bool() == Some(true))
                    .and_then(|c| Ok(json!({"returncode": c.returncode, "stdout": show(c.stdout)?, "stderr": show(c.stderr)?})))
            }
            "popen" => child::popen(&args, &opts).and_then(|mut p| {
                use std::io::Read;
                let mut out = Vec::new();
                if let Some(mut m) = p.merged.take() {
                    let _ = m.read_to_end(&mut out);
                } else if let Some(mut s) = p.child.stdout.take() {
                    let _ = s.read_to_end(&mut out);
                }
                let st = p.child.wait().map_err(|e| PyErr::io(&e, None))?;
                let shown = if txt {
                    json!(child::decode_stream(Some(out), child::pipes(&opts, false, false), enc, replace)?)
                } else {
                    show(Some(out))?
                };
                Ok(json!({"returncode": st.code().map(|c| c as u32 as i64), "stdout": shown}))
            }),
            _ => return None,
        };
        for k in setenv.keys() {
            std::env::remove_var(k);
        }
        Some(match r {
            Ok(v) => json!({"ok": v}),
            Err(e) => json!({"err": e.cls, "msg": e.msg}),
        })
    });
}
