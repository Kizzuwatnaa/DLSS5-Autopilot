//! What the game page's one card says about the last session.
//! Port of core/sessioncard.py.
//!
//! Pure: nothing here words a verdict - the headline is the diagnosis' own
//! sentence, the findings are its own, the offered route is the one the
//! watcher kept with the answer. What is added is the number the session
//! cost, when the logs carried one.
//!
//! The inputs are JSON values read the way Python reads them: `measured` is
//! an object whose keys stand for autotune.Measured's attributes (anything
//! else has none of them), and an exception Python would raise comes back
//! as Err(class name).

use dlss5_core::py::val as pyval;
use dlss5_verdicts::outcome;
use serde_json::{json, Map, Value};

pub const DOT: &str = "  \u{b7}  ";

type R<T> = Result<T, &'static str>;

/// getattr(m, name, default) for a value standing in for Measured.
fn attr<'a>(m: &'a Value, name: &str) -> Option<&'a Value> {
    m.as_object().and_then(|o| o.get(name))
}

/// What the session cost, from what was measured - or "".
///
/// OptiScaler logs the model's own cost per frame; the feeder logs a frame
/// rate and a running frame count. The cost lines count readings, not
/// frames, so only the feeder's number is printed as frames. A work area
/// the add-on's config did not confirm is the slider's, not a measurement.
pub fn stat_line(m: &Value) -> R<String> {
    if m.is_null() {
        return Ok(String::new());
    }
    let mut bits: Vec<String> = Vec::new();
    let null = Value::Null;
    let ms = attr(m, "model_ms").unwrap_or(&null);
    let fps = attr(m, "fps").unwrap_or(&null);
    if !ms.is_null() {
        bits.push(format!("{} ms of model a frame", pyval::fixed_of(ms, 1)?));
    } else if pyval::truthy(fps) {
        bits.push(format!("{} fps", pyval::fixed_of(fps, 0)?));
    }
    let zero = json!(0);
    let yes = json!(true);
    let res = attr(m, "resolution").unwrap_or(&zero);
    if !bits.is_empty() && pyval::truthy(res) && pyval::truthy(attr(m, "from_config").unwrap_or(&yes)) {
        bits.push(format!("{}% work area", pyval::int_of(res)?));
    }
    let frames = attr(m, "frames").unwrap_or(&zero);
    if !bits.is_empty() && pyval::truthy(fps) && pyval::truthy(frames) {
        bits.push(format!("{} frames", pyval::grouped(&pyval::int_of(frames)?)));
    }
    Ok(bits.join(DOT))
}

/// str(result.get("title", ""))
fn title(result: &Map<String, Value>) -> String {
    result.get("title").map(pyval::str_of).unwrap_or_default()
}

/// ok / failed / unsure for a diagnosis result.
pub fn state_of(result: &Value) -> R<&'static str> {
    let Some(r) = result.as_object() else { return Err("AttributeError") };
    if pyval::truthy(r.get("ok").unwrap_or(&Value::Null)) {
        return Ok("ok");
    }
    if outcome(&title(r)).is_none() {
        return Ok("unsure");
    }
    Ok("failed")
}

/// list(v) for a JSON value
fn list_of(v: &Value) -> R<Vec<Value>> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(o) => Ok(o.keys().map(|k| Value::String(k.clone())).collect()),
        _ => Err("TypeError"),
    }
}

/// The card, or None when there is nothing to say.
///
/// `result` is the page's result dict (only kind "diagnosis" is a session),
/// `entry` the verdict kept for this folder (it carries the offered route),
/// `measured` a Measured or null, `running` the name of the game while the
/// watcher has seen it start and not close.
pub fn build(result: &Value, entry: &Value, measured: &Value, running: &Value) -> R<Option<Value>> {
    if pyval::truthy(running) {
        return Ok(Some(json!({"state": "running",
            "headline": format!("{} is running", pyval::str_of(running)), "stat": "",
            "findings": [], "next": "", "why": ""})));
    }
    let Some(r) = result.as_object() else { return Ok(None) };
    if r.get("kind") != Some(&json!("diagnosis")) {
        return Ok(None);
    }
    let state = state_of(result)?;
    let (mut nxt, mut why) = (String::new(), String::new());
    if state == "failed" {
        if let Some(e) = entry.as_object() {
            let or_empty = |k: &str| match e.get(k) {
                Some(v) if pyval::truthy(v) => pyval::str_of(v),
                _ => String::new(),
            };
            nxt = or_empty("next");
            if !nxt.is_empty() {
                why = or_empty("why");
            }
        }
    }
    let stat = if state == "ok" { stat_line(measured)? } else { String::new() };
    let findings = match r.get("findings") {
        Some(f) if pyval::truthy(f) => list_of(f)?,
        _ => Vec::new(),
    };
    Ok(Some(json!({"state": state, "headline": title(r), "stat": stat,
        "findings": findings, "next": nxt, "why": why})))
}
