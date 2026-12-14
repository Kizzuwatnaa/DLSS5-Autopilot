//! probe-mirror: core/mirror.py's questions, answered by the port.

use dlss5_core::probe::{arg, err, ok, serve};
use dlss5_mirror as m;
use serde_json::Value;

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "game_running" => {
                let procs: Vec<(String, String, bool)> = req["procs"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|p| {
                                (
                                    p[0].as_str().unwrap_or("").to_string(),
                                    p[1].as_str().unwrap_or("").to_string(),
                                    p.get(2).and_then(|x| x.as_bool()).unwrap_or(true),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                ok(m::game_running(&procs, &strings(&req["installs"]), &strings(&req["exclude"])))
            }
            "refusal" => ok(m::refusal(arg(req, "name"))),
            "target_args" => {
                let mons: Vec<(i32, i32, i32, i32)> = req["monitors"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|r| {
                                let g = |i: usize| r[i].as_i64().unwrap_or(0) as i32;
                                (g(0), g(1), g(2), g(3))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let wins: Vec<(String, isize)> = req["windows"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|w| (w[0].as_str().unwrap_or("").to_string(), w[1].as_i64().unwrap_or(0) as isize))
                            .collect()
                    })
                    .unwrap_or_default();
                match m::target_args(arg(req, "target"), &mons, &wins) {
                    Ok(v) => ok(v),
                    Err(e) => ok(serde_json::json!({"error": e.cls, "msg": e.msg})),
                }
            }
            "ready" => ok(m::ready(arg(req, "folder"))),
            "default_dir" => ok(m::default_dir()),
            "consts" => ok(serde_json::json!([m::HELPER, m::HELPER_LOG, m::DIR_NAME, m::ROUTE, m::RECORD, m::HOTKEY,
                                              m::LABEL, m::BLURB, m::SCREEN_PREFIX, m::WINDOW_PREFIX,
                                              m::GAME_DIR_MARKS, m::NOT_GAME_MARKS])),
            _ => return Some(err("unknown op")),
        })
    });
}
