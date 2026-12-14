//! core/benchmark.py: the DLSS 5 benchmark. The app asks the probe add-on
//! for a run with dlss5-bench-request.json beside the game's exe; the probe
//! writes dlss5-bench.json there. The result is a file another program
//! wrote: every key is taken one at a time, checked against a range, and
//! everything else is dropped. What a person reads is frame rates (owner
//! 2026-12-13: "say FPS, not ms"); one millisecond number stays, the cost a
//! frame.
#![allow(clippy::result_large_err)]

use std::cmp::Ordering;
use std::io::Read;
use std::sync::OnceLock;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::py::ops::round_digits;
use dlss5_core::py::path as pp;
use dlss5_dlss::community::small;
use regex::Regex;

pub const RESULT: &str = "dlss5-bench.json";
pub const REQUEST: &str = "dlss5-bench-request.json";
pub const PROBE: &str = "dlss5-probe";
pub const DEFAULT_SECONDS: i64 = 60;
pub const MIN_SECONDS: i64 = 10;
pub const MAX_SECONDS: i64 = 300;
/// A result file bigger than this is not one the probe wrote.
pub const MAX_BYTES: usize = 64 * 1024;
/// A result older than this is not about the install on disk now.
pub const MAX_AGE: i64 = 30 * 86400;
/// The probe's clock and ours are one machine's, but a file written while
/// the request was being moved into place can carry the second before.
pub const SKEW: i64 = 5;
/// How long after a request's own length a run may still be on its way:
/// the person has to start the game, load in and stand somewhere first.
pub const LOST_AFTER: i64 = 15 * 60;
pub const MIN_FRAMES: i64 = 30;
pub const MAX_FRAMES: i64 = 100_000_000;
pub const FRAME_MS: (f64, f64) = (0.1, 2000.0);
pub const SIZE: [(&str, i64, i64); 2] = [("width", 320, 16384), ("height", 240, 16384)];
pub const APIS: [&str; 6] = ["d3d9", "d3d10", "d3d11", "d3d12", "opengl", "vulkan"];
const TECH_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._:+- ";
const EXE_BAD: &str = "/\\:*?\"<>|";

pub const NONE: &str = "No benchmark has run in this game yet.";
pub const FAILED: &str = "The probe stopped the benchmark.";
/// The routes a benchmark can measure: only the feeder route enables DLSS 5
/// as a ReShade technique, and the probe measures by switching ReShade's
/// effects off (core/benchmark.py ROUTES).
pub const ROUTES: [&str; 1] = ["feeder"];
/// A heartbeat this soon after the request can still be the last run's.
pub const PICKED_UP_S: f64 = 3.0;
pub const PENDING: &str = "The benchmark is running - keep the game in front with DLSS 5 on until the probe says it is done.";
pub const LOST: &str = "A benchmark was asked for and no result came back. Is the probe add-on installed in this game, and was the game in front?";
pub const STALE: &str = "The benchmark result in the game folder is from an earlier run.";
pub const OLD: &str = "The benchmark result in the game folder is more than 30 days old.";

fn bad(why: &str) -> String {
    format!("The benchmark file in the game folder could not be read ({why}).")
}

fn s(v: &str) -> J {
    J::s(v)
}

fn int(v: i64) -> J {
    J::Int(PyInt::from_i64(v))
}

fn small_i(v: Option<&J>, lo: i64, hi: i64) -> Option<i64> {
    small(v, lo, hi).and_then(|i| i.to_i64())
}

/// A finite number out of a value somebody else wrote, as a float, or None.
fn num(v: Option<&J>) -> Option<f64> {
    match v? {
        J::Int(i) => {
            let lim = 1i64 << 53;
            if i.cmp_i64(-lim) == Ordering::Less || i.cmp_i64(lim) == Ordering::Greater {
                return None;
            }
            i.to_f64()
        }
        J::Float(f) if f.is_finite() => Some(*f),
        _ => None,
    }
}

fn ms(v: Option<&J>) -> Option<f64> {
    let x = num(v)?;
    if !(FRAME_MS.0..=FRAME_MS.1).contains(&x) {
        return None;
    }
    Some(round_digits(x, 3))
}

/// One half of the run: {"frames", "avg_ms", "p1_low_ms"?}, or None.
fn side(v: Option<&J>) -> Option<J> {
    let Some(J::Dict(d)) = v else { return None };
    let frames = small_i(d.get_str("frames"), MIN_FRAMES, MAX_FRAMES)?;
    let avg = ms(d.get_str("avg_ms"))?;
    let mut out = Dict::new();
    out.set(s("frames"), int(frames));
    out.set(s("avg_ms"), J::Float(avg));
    // the 1% low is the slow end of the run: a "low" faster than the
    // average is not one
    if let Some(low) = ms(d.get_str("p1_low_ms")) {
        if low >= avg {
            out.set(s("p1_low_ms"), J::Float(low));
        }
    }
    Some(J::Dict(out))
}

/// ASCII lower case: an exe name is compared without the language's case rules.
fn lower(v: &str) -> String {
    v.chars().map(|c| c.to_ascii_lowercase()).collect()
}

fn exe_name(v: Option<&J>) -> Option<String> {
    let Some(J::Str(x)) = v else { return None };
    let n = x.chars().count();
    if !(5..=120).contains(&n) || x.chars().any(|c| EXE_BAD.contains(c) || (c as u32) < 0x20) {
        return None;
    }
    let tail: String = x.chars().skip(n - 4).collect();
    if lower(&tail) != ".exe" {
        return None;
    }
    Some(x.clone())
}

fn version_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[0-9]{1,3}(\.[0-9]{1,3}){1,3}$").unwrap())
}

fn loads(text: &str) -> Option<J> {
    pyjson::loads_py(text.trim_start_matches('\u{feff}')).ok()
}

/// (state, result, why), as parse() and state() answer.
pub type Answer = (String, Option<J>, String);

fn ans(st: &str, r: Option<J>, why: &str) -> Answer {
    (st.to_string(), r, why.to_string())
}

/// (state, result, why) for the text of a result file: "ok", "stale",
/// "other" or "bad".
pub fn parse(text: &str, now: f64, since: Option<f64>, exe: &str) -> Answer {
    if text.chars().count() > MAX_BYTES {
        return ans("bad", None, &bad("too big"));
    }
    let Some(J::Dict(d)) = loads(text) else { return ans("bad", None, &bad("not JSON")) };
    if !matches!(d.get_str("probe"), Some(J::Str(p)) if p == PROBE) {
        return ans("bad", None, &bad("not written by the probe"));
    }
    let pv = match d.get_str("probe_version") {
        Some(J::Str(v)) if version_re().is_match(v) => v.clone(),
        _ => return ans("bad", None, &bad("no probe version")),
    };
    let utc = match num(d.get_str("utc")) {
        Some(u) if (0.0..8589934592.0).contains(&u) => u,
        _ => return ans("bad", None, &bad("no time")),
    };
    if utc > now + SKEW as f64 {
        return ans("bad", None, &bad("dated in the future"));
    }
    let (Some(on), Some(off)) = (side(d.get_str("on")), side(d.get_str("off"))) else {
        return ans("bad", None, &bad("no frame times for DLSS 5 on and off"));
    };
    let name = exe_name(d.get_str("exe"));
    if let Some(n) = &name {
        if !exe.is_empty() && lower(n) != lower(exe) {
            return ans("other", None, &format!("The benchmark result in the game folder is from {n}, not {exe}."));
        }
    }
    if let Some(since) = since {
        if utc < since - SKEW as f64 {
            return ans("stale", None, STALE);
        }
    }
    if utc < now - MAX_AGE as f64 {
        return ans("stale", None, OLD);
    }
    let mut out = Dict::new();
    out.set(s("probe_version"), s(&pv));
    out.set(s("utc"), int(utc as i64));
    if let Some(J::Str(api)) = d.get_str("api") {
        if APIS.contains(&api.as_str()) {
            out.set(s("api"), s(api));
        }
    }
    for (key, lo, hi) in SIZE {
        if let Some(n) = small_i(d.get_str(key), lo, hi) {
            out.set(s(key), int(n));
        }
    }
    if let Some(n) = small_i(d.get_str("seconds"), MIN_SECONDS, MAX_SECONDS) {
        out.set(s("seconds"), int(n));
    }
    out.set(s("on"), on);
    out.set(s("off"), off);
    if let Some(J::Str(t)) = d.get_str("feed_technique") {
        let n = t.chars().count();
        if n > 0 && n <= 80 && t.chars().all(|c| TECH_CHARS.contains(c)) {
            out.set(s("feed_technique"), s(t));
        }
    }
    if let Some(n) = name {
        out.set(s("exe"), s(&n));
    }
    if let Some(n) = small_i(d.get_str("work_area"), 25, 100) {
        out.set(s("work_area"), int(n));
    }
    ans("ok", Some(J::Dict(out)), "")
}

/// (seconds, utc) of a request file, or None.
pub fn parse_request(text: &str) -> Option<(i64, i64)> {
    let Some(J::Dict(d)) = loads(text) else { return None };
    let sec = small_i(d.get_str("seconds"), MIN_SECONDS, MAX_SECONDS)?;
    let utc = small_i(d.get_str("utc"), 0, 1i64 << 33)?;
    Some((sec, utc))
}

/// The folder the probe writes in: the executable's own.
pub fn folder_of(game_dir: &str, exe: Option<&str>) -> String {
    match exe {
        Some(e) if !e.is_empty() => pp::parent(&pp::pathlib_str(e)),
        _ => pp::pathlib_str(game_dir),
    }
}

/// The file's text; None when there is no file. A file over `cap` bytes,
/// or not UTF-8, comes back as text parse() turns down.
fn read_text(p: &str, cap: usize) -> Option<String> {
    let f = std::fs::File::open(p).ok()?;
    if f.metadata().map(|m| m.is_dir()).unwrap_or(false) {
        return None;
    }
    let mut raw = Vec::new();
    f.take(cap as u64 + 1).read_to_end(&mut raw).ok()?;
    if raw.len() > cap {
        return Some(" ".repeat(MAX_BYTES + 1));
    }
    Some(String::from_utf8(raw).unwrap_or_else(|_| "-".into()))
}

fn now_f() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Ask the probe in this game for a run of `seconds`. Returns the request's
/// time - hand it to state()/read() as `since`. ValueError for a length out
/// of range, BenchError when the folder cannot be written.
pub fn request(game_dir: &str, exe: Option<&str>, seconds: i64, now: Option<i64>) -> PyResult<i64> {
    if !(MIN_SECONDS..=MAX_SECONDS).contains(&seconds) {
        return Err(PyErr::new("ValueError", format!("a benchmark runs {MIN_SECONDS} to {MAX_SECONDS} seconds")));
    }
    let now = now.unwrap_or_else(|| now_f() as i64);
    let folder = folder_of(game_dir, exe);
    let tmp = pp::pjoin(&folder, &format!("{REQUEST}.tmp"));
    let dst = pp::pjoin(&folder, REQUEST);
    let body = format!("{{\"seconds\": {seconds}, \"utc\": {now}}}");
    if std::fs::write(&tmp, body.as_bytes()).and_then(|_| std::fs::rename(&tmp, &dst)).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err(PyErr::new("BenchError", format!("Could not ask the game for a benchmark: {folder} cannot be written to.")));
    }
    Ok(now)
}

/// Take an unanswered request back. True when there was one.
pub fn cancel(game_dir: &str, exe: Option<&str>) -> bool {
    std::fs::remove_file(pp::pjoin(&folder_of(game_dir, exe), REQUEST)).is_ok()
}

/// (state, result, why) of the game's benchmark: parse()'s states, and
/// "none", "pending" (a request is waiting and its run cannot have ended
/// long ago) and "lost" (a request is older than its run plus LOST_AFTER).
pub fn state(game_dir: &str, exe: Option<&str>, since: Option<f64>, now: Option<f64>) -> Answer {
    let now = now.unwrap_or_else(now_f);
    let folder = folder_of(game_dir, exe);
    let want = match exe {
        Some(e) if !e.is_empty() => pp::name(&pp::pathlib_str(e)),
        _ => String::new(),
    };
    let req = read_text(&pp::pjoin(&folder, REQUEST), 4096).and_then(|t| parse_request(&t));
    let since = since.or(req.map(|r| r.1 as f64));
    let got = read_text(&pp::pjoin(&folder, RESULT), MAX_BYTES).map(|t| parse(&t, now, since, &want));
    if let Some(g) = &got {
        if g.0 == "ok" {
            return g.clone();
        }
    }
    if let Some((sec, utc)) = req {
        if now <= (utc + sec + LOST_AFTER) as f64 {
            return ans("pending", None, PENDING);
        }
        return ans("lost", None, LOST);
    }
    if let Some(g) = got {
        return g;
    }
    ans("none", None, NONE)
}

/// The cleaned result when there is a current one, else None.
pub fn read(game_dir: &str, exe: Option<&str>, since: Option<f64>, now: Option<f64>) -> Option<J> {
    let (st, r, _) = state(game_dir, exe, since, now);
    if st == "ok" {
        r
    } else {
        None
    }
}

fn get<'a>(d: &'a J, k: &str) -> Option<&'a J> {
    match d {
        J::Dict(x) => x.get_str(k),
        _ => None,
    }
}

/// parse()'s result checked again: the page hands in whatever it kept, and
/// a copy somebody edited must not fail.
fn clean(result: Option<&J>) -> Option<J> {
    let r @ J::Dict(_) = result? else { return None };
    let on = side(get(r, "on"))?;
    let off = side(get(r, "off"))?;
    let mut out = Dict::new();
    out.set(s("on"), on);
    out.set(s("off"), off);
    for (key, lo, hi) in SIZE {
        if let Some(n) = small_i(get(r, key), lo, hi) {
            out.set(s(key), int(n));
        }
    }
    if let Some(n) = small_i(get(r, "seconds"), MIN_SECONDS, MAX_SECONDS) {
        out.set(s("seconds"), int(n));
    }
    if let Some(J::Str(api)) = get(r, "api") {
        if APIS.contains(&api.as_str()) {
            out.set(s("api"), s(api));
        }
    }
    if let Some(n) = small_i(get(r, "work_area"), 25, 100) {
        out.set(s("work_area"), int(n));
    }
    Some(J::Dict(out))
}

fn f(v: Option<&J>) -> Option<f64> {
    match v? {
        J::Float(x) => Some(*x),
        _ => None,
    }
}

fn fps(ms: Option<f64>) -> Option<f64> {
    ms.filter(|m| *m != 0.0).map(|m| round_digits(1000.0 / m, 1))
}

fn fl(x: f64) -> String {
    pyjson::py_str(&J::Float(x))
}

/// Frame rates for display.
#[derive(Clone, Debug)]
pub struct Summary {
    pub on_fps: f64,
    pub off_fps: f64,
    pub cost_ms: f64,
    pub on_low_fps: Option<f64>,
    pub off_low_fps: Option<f64>,
    pub lines: Vec<String>,
}

impl Summary {
    /// As the Python dict: {"on_fps", "off_fps", "cost_ms", "on_low_fps",
    /// "off_low_fps", "lines"}.
    pub fn to_j(&self) -> J {
        let opt = |v: Option<f64>| v.map(J::Float).unwrap_or(J::Null);
        let mut d = Dict::new();
        d.set(s("on_fps"), J::Float(self.on_fps));
        d.set(s("off_fps"), J::Float(self.off_fps));
        d.set(s("cost_ms"), J::Float(self.cost_ms));
        d.set(s("on_low_fps"), opt(self.on_low_fps));
        d.set(s("off_low_fps"), opt(self.off_low_fps));
        d.set(s("lines"), J::List(self.lines.iter().map(|l| s(l)).collect()));
        J::Dict(d)
    }
}

/// Frame rates for display; None for anything that is not a run.
pub fn summary(result: Option<&J>) -> Option<Summary> {
    let r = clean(result)?;
    let (on, off) = (get(&r, "on")?, get(&r, "off")?);
    let (on_ms, off_ms) = (f(get(on, "avg_ms"))?, f(get(off, "avg_ms"))?);
    let on_fps = fps(Some(on_ms))?;
    let off_fps = fps(Some(off_ms))?;
    let cost = round_digits(on_ms - off_ms, 2);
    let on_low = fps(f(get(on, "p1_low_ms")));
    let off_low = fps(f(get(off, "p1_low_ms")));
    let low = |v: Option<f64>| v.map(|x| format!(" (1% low {})", fl(x))).unwrap_or_default();
    let mut lines = vec![
        format!("DLSS 5 on: {} fps{}", fl(on_fps), low(on_low)),
        format!("DLSS 5 off: {} fps{}", fl(off_fps), low(off_low)),
    ];
    if cost > 0.0 {
        lines.push(format!("DLSS 5 costs {} ms a frame", fl(cost)));
    } else {
        lines.push("No cost measured: the run with DLSS 5 on was as fast as the one without".into());
    }
    let mut size = Vec::new();
    if let (Some(w), Some(h)) = (get(&r, "width"), get(&r, "height")) {
        size.push(format!("{}x{}", pyjson::py_str(w), pyjson::py_str(h)));
    }
    if let Some(a) = get(&r, "api") {
        size.push(pyjson::py_str(a));
    }
    if let Some(x) = get(&r, "seconds") {
        size.push(format!("{} s run", pyjson::py_str(x)));
    }
    if !size.is_empty() {
        lines.push(size.join(", "));
    }
    Some(Summary { on_fps, off_fps, cost_ms: cost, on_low_fps: on_low, off_low_fps: off_low, lines })
}

/// What a shared result carries of this run (community::record_full's
/// `bench`). {} when it is not a run.
pub fn share_fields(result: Option<&J>) -> J {
    let (Some(r), Some(sm)) = (clean(result), summary(result)) else { return J::Dict(Dict::new()) };
    let mut d = Dict::new();
    d.set(s("on"), J::Float(sm.on_fps));
    d.set(s("off"), J::Float(sm.off_fps));
    d.set(s("w"), get(&r, "width").cloned().unwrap_or(J::Null));
    d.set(s("h"), get(&r, "height").cloned().unwrap_or(J::Null));
    d.set(s("s"), get(&r, "seconds").cloned().unwrap_or(J::Null));
    dlss5_dlss::community::clean_bench(Some(&J::Dict(d)))
}

/// Whether a benchmark on this route measures DLSS 5 (ROUTES).
pub fn available(route: &str) -> bool {
    ROUTES.contains(&route)
}

/// benchmark.probe_failed: the probe's own reason, verbatim, when its
/// heartbeat says the run asked for at `since` failed. None otherwise.
pub fn probe_failed(heart: &serde_json::Value, since: &serde_json::Value) -> Option<String> {
    let h = heart.as_object()?;
    if h.get("bench_state").and_then(|v| v.as_str()) != Some("failed") {
        return None;
    }
    let since = since.as_f64()?;
    let written = dlss5_probe::utc(h.get("written_utc")?.as_str()?)?;
    if written < since + PICKED_UP_S {
        return None;
    }
    match h.get("bench_msg").and_then(|v| v.as_str()) {
        Some(m) if !m.trim().is_empty() => Some(m.to_string()),
        _ => Some(FAILED.to_string()),
    }
}

/// The run as an autotune sample, when it says what work area it ran at:
/// {"route", "resolution", "fps", "frames", "source"}. None otherwise.
pub fn measured(result: Option<&J>, route: &str) -> Option<J> {
    let r = clean(result)?;
    let sm = summary(result)?;
    if route.is_empty() {
        return None;
    }
    let wa = get(&r, "work_area")?.clone();
    let frames = get(get(&r, "on")?, "frames")?.clone();
    let mut d = Dict::new();
    d.set(s("route"), s(route));
    d.set(s("resolution"), wa);
    d.set(s("fps"), J::Float(sm.on_fps));
    d.set(s("frames"), frames);
    d.set(s("source"), s("benchmark"));
    Some(J::Dict(d))
}

/// Put the run into autotune's history for this game. True when it was one.
pub fn remember(install_dir: &str, result: Option<&J>, route: &str) -> bool {
    let Some(m) = measured(result, route) else { return false };
    let i = |k: &str| match get(&m, k) {
        Some(J::Int(n)) => n.clone(),
        _ => PyInt::zero(),
    };
    let mm = dlss5_autotune::Measured {
        route: route.to_string(),
        resolution: i("resolution").to_i64().unwrap_or(0),
        fps: f(get(&m, "fps")),
        model_ms: None,
        frames: i("frames"),
        source: "benchmark".into(),
        from_config: true,
    };
    dlss5_autotune::remember(install_dir, &mm).is_ok()
}
