//! core/probe.py: what the in-game probe (dlss5-probe.json, written by the
//! ReShade add-on in src/probe next to the game exe) says about the last
//! launch. The file is another program's, so it is read like every foreign
//! writer's (#69): a whitelist of fields, each type-checked and dropped on
//! its own when it is wrong, and tied to the launch by its own clock
//! (started_utc), never by merely existing.

use std::io::Read;

use dlss5_core::py::json::{self as pyjson, is_surrogate_char, J};
use dlss5_core::py::repr::fixed;
use serde_json::{Map, Number, Value};

pub const HEARTBEAT: &str = "dlss5-probe.json";
pub const NAME: &str = "dlss5-probe";
pub const ADDON64: &str = "dlss5-probe.addon64";
pub const ADDON32: &str = "dlss5-probe.addon32";
pub const ADDONS: [&str; 2] = [ADDON64, ADDON32];
/// The name it registers with ReShade under (probe.cpp NAME).
pub const ADDON_NAME: &str = "dlss5-probe";
pub const CLIP_REQUEST: &str = "dlss5-clip-request.json";
pub const BENCH: &str = "dlss5-bench.json";
pub const BENCH_REQUEST: &str = "dlss5-bench-request.json";
/// Everything the add-on (and the window, for the requests) writes beside
/// the exe while the game runs. Uninstall removes them with the logs.
pub const FILES: [&str; 8] = [
    "dlss5-probe.json",
    "dlss5-probe.json.tmp",
    "dlss5-clip-request.json",
    "dlss5-clip-request.json.tmp",
    "dlss5-bench.json",
    "dlss5-bench.json.tmp",
    "dlss5-bench-request.json",
    "dlss5-bench-request.json.tmp",
];

/// A heartbeat is about 2 KB; anything far past that is not one.
pub const MAX_BYTES: usize = 256 * 1024;
/// The add-on's clock and the install record's are the same machine's.
pub const SKEW_S: f64 = 2.0;
/// A running game writes the heartbeat once a second.
pub const STALE_S: f64 = 5.0;

const INTS: [&str; 13] = [
    "reshade_api_version",
    "pid",
    "swapchains_inited",
    "presents",
    "reshade_presents",
    "effect_runtimes",
    "effect_runtimes_total",
    "effect_frames",
    "techniques_total",
    "frames_last_120",
    "effect_frames_last_120",
    "vram_used_mb",
    "vram_budget_mb",
];
const FLOATS: [&str; 4] = ["frame_ms_last", "frame_ms_avg", "frame_ms_avg_2s", "effects_cost_ms"];
const STRS: [(&str, usize); 4] = [("probe_version", 32), ("exe", 1024), ("user_note", 160), ("bench_msg", 200)];
const ENUMS: [(&str, &[&str]); 4] = [
    ("reason", &["init", "tick", "init_effect_runtime", "destroy_effect_runtime", "user_verdict", "shutdown", "bench"]),
    ("api", &["d3d9", "d3d10", "d3d11", "d3d12", "opengl", "vulkan", "unknown"]),
    ("user_verdict", &["works", "not_working"]),
    ("bench_state", &["idle", "running_on", "running_off", "done", "failed"]),
];
const TIMES: [&str; 4] = ["started_utc", "written_utc", "last_present_utc", "user_verdict_utc"];
/// The order read() hands the fields back in.
pub const KEYS: [&str; 32] = [
    "probe",
    "probe_version",
    "reshade_api_version",
    "pid",
    "exe",
    "reason",
    "api",
    "back_buffer",
    "swapchains_inited",
    "presents",
    "reshade_presents",
    "effect_runtimes",
    "effect_runtimes_total",
    "effect_frames",
    "frame_ms_last",
    "frame_ms_avg",
    "techniques_total",
    "techniques_enabled",
    "frames_last_120",
    "effect_frames_last_120",
    "frame_ms_avg_2s",
    "effects_cost_ms",
    "vram_used_mb",
    "vram_budget_mb",
    "bench_state",
    "bench_msg",
    "user_verdict",
    "user_verdict_utc",
    "user_note",
    "started_utc",
    "written_utc",
    "last_present_utc",
];
const MAX_INT: i64 = 1 << 53;
const MAX_FLOAT: f64 = 1e9;
pub const MAX_TECHNIQUES: usize = 64;
const TECH_LEN: usize = 300;

/// The effect files a route enables in ReShade's technique list. The
/// standalone and Uplift add-ons can run theirs without it being enabled
/// there, so only the feeder route needs one to count as drawn.
pub const FEED_FILES: [&str; 3] = ["dlss5_feed.fx:", "dlss5_aio_feed.fx:", "uplift.fx:"];
pub const NEEDS_FEED: [&str; 1] = ["feeder"];

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }).div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2).div_euclid(5) + d - 1;
    let doe = yoe * 365 + yoe.div_euclid(4) - yoe.div_euclid(100) + doy;
    era * 146097 + doe - 719468
}

/// '2026-12-12T20:15:30.004Z' as Unix seconds, None for anything else.
pub fn utc(text: &str) -> Option<f64> {
    let c: Vec<char> = text.chars().collect();
    let digits = |a: usize, n: usize| -> Option<i64> {
        let s = c.get(a..a + n)?;
        if !s.iter().all(|x| x.is_ascii_digit()) {
            return None;
        }
        s.iter().collect::<String>().parse().ok()
    };
    if c.len() < 20 || c[4] != '-' || c[7] != '-' || c[10] != 'T' || c[13] != ':' || c[16] != ':' {
        return None;
    }
    let (y, mo, d, h, mi, s) = (digits(0, 4)?, digits(5, 2)?, digits(8, 2)?, digits(11, 2)?, digits(14, 2)?, digits(17, 2)?);
    let rest = &c[19..];
    let frac = match rest {
        ['Z'] => None,
        ['.', mid @ .., 'Z'] if (1..=9).contains(&mid.len()) && mid.iter().all(|x| x.is_ascii_digit()) => {
            Some(format!("0.{}", mid.iter().collect::<String>()))
        }
        _ => return None,
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let dim = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !((1..=12).contains(&mo) && d >= 1 && d <= dim[(mo - 1) as usize] && h < 24 && mi < 60 && s < 60) {
        return None;
    }
    let whole = days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + s;
    let frac: f64 = match frac {
        Some(f) => f.parse().ok()?,
        None => 0.0,
    };
    Some(whole as f64 + frac)
}

fn clean_str(v: Option<&J>, limit: usize) -> Option<String> {
    // A lone surrogate from a \ud800 escape is not text anybody wrote.
    match v {
        Some(J::Str(s)) if !s.chars().any(is_surrogate_char) => Some(s.chars().take(limit).collect()),
        _ => None,
    }
}

fn clean_int(v: Option<&J>) -> Option<i64> {
    match v {
        Some(J::Int(i)) => i.to_i64().filter(|x| (0..=MAX_INT).contains(x)),
        _ => None,
    }
}

fn clean_float(v: Option<&J>) -> Option<f64> {
    match v {
        Some(J::Int(i)) => i.to_i64().filter(|x| (-1_000_000_000..=1_000_000_000).contains(x)).map(|x| x as f64),
        Some(J::Float(f)) if f.is_finite() && (-MAX_FLOAT..=MAX_FLOAT).contains(f) => Some(*f),
        _ => None,
    }
}

fn num_f(f: f64) -> Value {
    Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
}

/// The heartbeat's whitelisted fields, or None when it is not one.
pub fn parse(text: &str) -> Option<Map<String, Value>> {
    let Ok(J::Dict(data)) = pyjson::loads(text) else { return None };
    if !matches!(data.get_str("probe"), Some(J::Str(s)) if s == NAME) {
        return None;
    }
    let mut got = Map::new();
    got.insert("probe".into(), Value::String(NAME.into()));
    for k in INTS {
        if let Some(v) = clean_int(data.get_str(k)) {
            got.insert(k.into(), Value::from(v));
        }
    }
    for k in FLOATS {
        if let Some(v) = clean_float(data.get_str(k)) {
            got.insert(k.into(), num_f(v));
        }
    }
    for (k, limit) in STRS {
        if let Some(v) = clean_str(data.get_str(k), limit) {
            got.insert(k.into(), Value::String(v));
        }
    }
    for (k, allowed) in ENUMS {
        if let Some(J::Str(s)) = data.get_str(k) {
            if allowed.contains(&s.as_str()) {
                got.insert(k.into(), Value::String(s.clone()));
            }
        }
    }
    for k in TIMES {
        if let Some(J::Str(s)) = data.get_str(k) {
            if utc(s).is_some() {
                got.insert(k.into(), Value::String(s.clone()));
            }
        }
    }
    if let Some(J::Dict(bb)) = data.get_str("back_buffer") {
        let mut out = Map::new();
        for k in ["width", "height", "format"] {
            if let Some(v) = clean_int(bb.get_str(k)) {
                out.insert(k.into(), Value::from(v));
            }
        }
        if let Some(v) = clean_str(bb.get_str("format_name"), 40) {
            out.insert("format_name".into(), Value::String(v));
        }
        got.insert("back_buffer".into(), Value::Object(out));
    }
    if let Some(J::List(techs)) = data.get_str("techniques_enabled") {
        let list: Vec<Value> = techs
            .iter()
            .filter_map(|t| clean_str(Some(t), TECH_LEN))
            .take(MAX_TECHNIQUES)
            .map(Value::String)
            .collect();
        got.insert("techniques_enabled".into(), Value::Array(list));
    }
    // The verdict without its time, or the time without the verdict, is not
    // an answer.
    if !got.contains_key("user_verdict") || !got.contains_key("user_verdict_utc") {
        for k in ["user_verdict", "user_verdict_utc", "user_note"] {
            got.remove(k);
        }
    }
    let mut out = Map::new();
    for k in KEYS {
        if let Some(v) = got.remove(k) {
            out.insert(k.into(), v);
        }
    }
    Some(out)
}

/// The heartbeat in `folder` for a launch that started at or after `since`
/// (Unix seconds; the install time, or the launch), or None. Never fails.
pub fn read(folder: &str, since: Option<f64>, pid: Option<i64>) -> Option<Map<String, Value>> {
    let p = dlss5_core::py::path::pjoin(&dlss5_core::py::path::pathlib_str(folder), HEARTBEAT);
    let f = std::fs::File::open(&p).ok()?;
    let mut raw = Vec::new();
    f.take(MAX_BYTES as u64 + 1).read_to_end(&mut raw).ok()?;
    if raw.len() > MAX_BYTES {
        return None;
    }
    let text = String::from_utf8(raw).ok()?;
    let d = parse(&text)?;
    let started = utc(d.get("started_utc")?.as_str()?)?;
    if let Some(s) = since {
        if started < s - SKEW_S {
            return None; // an earlier launch's file
        }
    }
    if let Some(want) = pid {
        if d.get("pid").and_then(Value::as_i64) != Some(want) {
            return None;
        }
    }
    Some(d)
}

/// The enabled entries that are a DLSS 5 feed technique.
pub fn feed_techniques(d: &Map<String, Value>) -> Vec<String> {
    d.get("techniques_enabled")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|t| {
                    let low = t.to_ascii_lowercase();
                    FEED_FILES.iter().any(|f| low.starts_with(f))
                })
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

fn truthy_num(v: Option<&Value>) -> bool {
    v.and_then(Value::as_f64).map(|x| x != 0.0).unwrap_or(false)
}

/// "drawing", "frames-no-feed", "no-frames", "stalled" or "unknown". `now`
/// (Unix seconds) is for a game still running: a heartbeat that stopped
/// coming without a shutdown is "stalled".
pub fn state(d: &Map<String, Value>, route: &str, now: Option<f64>, stale_s: f64) -> &'static str {
    let Some(presents) = d.get("presents").and_then(Value::as_i64) else { return "unknown" };
    if presents == 0 {
        return "no-frames";
    }
    if NEEDS_FEED.contains(&route) && (!truthy_num(d.get("effect_frames")) || feed_techniques(d).is_empty()) {
        return "frames-no-feed";
    }
    if let Some(now) = now {
        if d.get("reason").and_then(Value::as_str) != Some("shutdown") {
            match d.get("last_present_utc").and_then(Value::as_str).and_then(utc) {
                Some(last) if now - last <= stale_s => {}
                _ => return "stalled",
            }
        }
    }
    "drawing"
}

/// (worked, note) when the person answered in the overlay during the launch
/// `d` describes, else None. The note is free text: show it, never parse it.
pub fn user_answer(d: Option<&Map<String, Value>>) -> Option<(bool, String)> {
    let d = d?;
    let v = d.get("user_verdict")?.as_str()?;
    if v != "works" && v != "not_working" {
        return None;
    }
    let note = d.get("user_note").and_then(Value::as_str).unwrap_or("").to_string();
    Some((v == "works", note))
}

fn mb(d: &Map<String, Value>, k: &str) -> Option<i64> {
    d.get(k).and_then(Value::as_i64)
}

/// 'VRAM: 6.8 of 8.0 GB budget', or "" when the probe could not read it.
pub fn vram_line(d: &Map<String, Value>) -> String {
    match (mb(d, "vram_used_mb"), mb(d, "vram_budget_mb")) {
        (Some(u), Some(b)) if b != 0 => format!("VRAM: {} of {} GB budget", fixed(u as f64 / 1024.0, 1), fixed(b as f64 / 1024.0, 1)),
        _ => String::new(),
    }
}

/// Usage above 90 % of the budget the driver gives the game.
pub fn vram_tight(d: &Map<String, Value>) -> bool {
    matches!((mb(d, "vram_used_mb"), mb(d, "vram_budget_mb")), (Some(u), Some(b)) if b != 0 && u * 10 > b * 9)
}

// What a bug report carries of the heartbeat (3.0): the counts, timings and
// the techniques, never the exe's path (it holds the person's user name),
// the pid, or the note somebody typed in the overlay.
pub const EXCERPT: &str = "dlss5-probe-excerpt.txt";
pub const REPORT_KEYS: [&str; 24] = [
    "probe_version", "reshade_api_version", "reason", "api",
    "back_buffer", "swapchains_inited", "presents", "reshade_presents",
    "effect_runtimes", "effect_frames", "frame_ms_avg", "frame_ms_avg_2s",
    "effects_cost_ms", "techniques_total", "techniques_enabled",
    "frames_last_120", "effect_frames_last_120", "vram_used_mb",
    "vram_budget_mb", "bench_state", "user_verdict", "started_utc",
    "written_utc", "last_present_utc",
];
pub const REPORT_TECHNIQUES: usize = 8;
const REPORT_TEXT: usize = 80;

/// One line of plain text: control characters become '?'.
fn printable(s: &str) -> String {
    s.chars().take(REPORT_TEXT).map(|c| if (c as u32) < 32 || c as u32 == 127 { '?' } else { c }).collect()
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::Number(n) if n.is_f64() => n.as_f64().map(dlss5_core::py::repr::float_repr),
        Value::Number(n) => Some(n.to_string()),
        Value::String(t) => Some(printable(t)),
        _ => None,
    }
}

/// The heartbeat's report fields as 'key: value' lines, in REPORT_KEYS
/// order; empty for no heartbeat. `d` is what read()/parse() returned.
pub fn report_lines(d: Option<&Map<String, Value>>) -> Vec<String> {
    let Some(d) = d.filter(|d| !d.is_empty()) else { return Vec::new() };
    let mut out = Vec::new();
    for k in REPORT_KEYS {
        let Some(v) = d.get(k) else { continue };
        let s = match k {
            "back_buffer" => {
                let Some(bb) = v.as_object() else { continue };
                let mut s = match (bb.get("width"), bb.get("height")) {
                    (Some(w), Some(h)) => format!("{}x{}", scalar(w).unwrap_or_default(), scalar(h).unwrap_or_default()),
                    _ => "?".to_string(),
                };
                if let Some(Value::String(f)) = bb.get("format_name") {
                    s.push(' ');
                    s.push_str(&printable(f));
                }
                if let Some(f) = bb.get("format") {
                    s.push_str(&format!(" (format {})", scalar(f).unwrap_or_default()));
                }
                s
            }
            "techniques_enabled" => {
                let Some(list) = v.as_array() else { continue };
                let names: Vec<String> =
                    list.iter().take(REPORT_TECHNIQUES).map(|t| printable(t.as_str().unwrap_or(""))).collect();
                let mut s = names.join(", ");
                if s.is_empty() {
                    s = "(none)".into();
                }
                if list.len() > REPORT_TECHNIQUES {
                    s.push_str(&format!(" (+{} more)", list.len() - REPORT_TECHNIQUES));
                }
                s
            }
            _ => match scalar(v) {
                Some(s) => s,
                None => continue,
            },
        };
        out.push(format!("{k}: {s}"));
    }
    out
}
