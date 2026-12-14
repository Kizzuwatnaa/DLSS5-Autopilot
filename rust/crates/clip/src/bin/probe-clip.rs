//! probe-clip: core/clip.py's questions, answered by the port.

use dlss5_clip as clip;
use dlss5_core::probe::{arg, err, ok, serve};
use serde_json::{json, Value};

/// The seconds argument the way clip.timeline() takes it: an int or a
/// float, never a bool; "special" builds the floats JSON cannot carry.
fn secs(req: &Value) -> Result<f64, &'static str> {
    match req["special"].as_str() {
        Some("nan") => return Ok(f64::NAN),
        Some("inf") => return Ok(f64::INFINITY),
        Some("-inf") => return Ok(f64::NEG_INFINITY),
        _ => {}
    }
    let v = &req["s"];
    if v.is_boolean() {
        return Err("ValueError");
    }
    v.as_f64().ok_or("ValueError")
}

fn rect(v: &Value) -> Option<clip::Rect> {
    let a = v.as_array()?;
    let g = |i: usize| a.get(i).and_then(Value::as_i64).unwrap_or(0);
    Some((g(0), g(1), g(2), g(3)))
}

fn r<T: serde::Serialize>(x: Result<T, &'static str>) -> Value {
    match x {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

fn key(k: clip::Key) -> Value {
    json!([k.0, k.1, k.2, k.3])
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "effect_key" => ok(key(clip::effect_key(req["spec"].as_str()))),
            "read_effect_key" => ok(key(clip::read_effect_key(arg(req, "path")))),
            "timeline" => r(secs(req).and_then(clip::timeline)
                .map(|v| v.iter().map(|(a, b, on)| json!([a, b, on])).collect::<Vec<_>>())),
            "toggles" => r(secs(req).and_then(clip::toggles)),
            "label_filter" => r(secs(req).and_then(|s| clip::label_filter(s, arg(req, "font")))),
            "font_arg" => ok(clip::font_arg(arg(req, "windir"))),
            "region_for" => {
                let mons: Vec<clip::Rect> = req["mons"].as_array()
                    .map(|a| a.iter().filter_map(rect).collect()).unwrap_or_default();
                let got = clip::region_for(rect(&req["rect"]).unwrap_or((0, 0, 0, 0)), &mons,
                                           req["gdi"].as_bool().unwrap_or(false));
                ok(got.map(|(i, (x, y, w, h))| json!([i, [x, y, w, h]])))
            }
            "ffmpeg_command" => {
                let o = clip::Opts {
                    dda: req["dda"].as_bool().unwrap_or(true),
                    nvenc: req["nvenc"].as_bool().unwrap_or(true),
                    output_idx: req["idx"].as_i64().unwrap_or(0),
                    region: rect(&req["region"]),
                    font: arg(req, "font").to_string(),
                };
                r(secs(req).and_then(|s| clip::ffmpeg_command(arg(req, "ff"), arg(req, "out"), s, &o)))
            }
            "progress_time" => ok(clip::progress_time(arg(req, "line"))),
            "safe_name" => ok(clip::safe_name(arg(req, "name"))),
            "parse_request" => ok(clip::parse_request(arg(req, "text"), req["now"].as_i64().unwrap_or(0))),
            "out_path" => {
                let now = &req["now"];
                r(if now.is_i64() { clip::out_path(arg(req, "videos"), arg(req, "name"), now.as_i64().unwrap()) }
                  else { Err("ValueError") })
            }
            _ => return None,
        })
    });
}
