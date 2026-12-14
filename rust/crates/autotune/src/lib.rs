//! Aim for a frame rate, instead of guessing at a percentage. A port of
//! core/autotune.py; the module docstring there carries the reasoning.
//!
//! Neural rendering has one dial that costs frames: the resolution the
//! model runs at. The add-ons already write down what a session cost:
//!
//! * the feeder logs "N frames: feed CPU X ms/frame ... Y fps" - the frame
//!   rate the person actually had;
//! * the OptiScaler forks log "DLSS-NR cost: 7.41 ms total = 7.23 ms model"
//!   every frame the model draws - the cost of the dial itself.
//!
//! The frame time splits into a part the dial does not touch and a part
//! that scales with the area: frame_ms(r) = base + k * r^2. Two sessions at
//! two resolutions solve base and k exactly; one session gives a bounded
//! step, and says so. Nothing here changes anything during a game: both
//! add-ons read their config once, at startup.

use std::cmp::Ordering;
use std::path::Path;
use std::sync::OnceLock;

use dlss5_core::py::int::{self as pyint, PyInt};
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::py::os as pyos;
use dlss5_core::py::path::{self as pypath, pjoin};
use dlss5_prefs::{self as prefs, R};
use regex::Regex;

pub const MIN_RES: i64 = 25;
pub const MAX_RES: i64 = 100;
/// A first suggestion moves by at most this much: enough to be felt, small
/// enough that a wrong guess does not ruin the next session.
pub const FIRST_STEP: i64 = 15;
/// Two sessions at resolutions closer than this are, for the arithmetic, the
/// same point: solving from them turns measurement noise into a huge k.
pub const MIN_SPREAD: i64 = 5;
/// How much of the target frame the model may take when the frame rate
/// itself was never logged (the OptiScaler route logs the model's cost, not
/// the game's fps). A rule of thumb, and named as one wherever it is shown.
pub const BUDGET_SHARE: f64 = 0.25;
/// The work areas a cost table is printed for, plus whatever this session
/// ran at. Three rows bracket the dial; twenty rows are a table nobody reads.
pub const SHOWN_AREAS: [i64; 3] = [50, 75, 100];
/// Two sessions this far apart may be published as a measured cost. The
/// solve itself accepts MIN_SPREAD, which is enough to print a table the
/// person can disbelieve - it is not enough to put a number in front of
/// strangers: at 5% apart, ordinary run-to-run noise solves to a model that
/// costs a fifth of a millisecond.
pub const SHARE_SPREAD: i64 = 15;
pub const HISTORY_KEY: &str = "autotune";
pub const MAX_SAMPLES: usize = 8;
/// How many games' histories are kept. Every diagnosis of a game on a route
/// with a work area records one now, not only the ones where a frame rate
/// was typed, and settings.json is read and written whole.
pub const MAX_GAMES: usize = 60;
/// How many shared results a game's measured row needs before it may stand
/// in for a second session: the bar the shared note already uses
/// (community.MIN_MEASURED). Fewer is one or two other machines, not a
/// number for the game.
pub const SHARED_MIN: i64 = 3;
/// A config written this long after the log stopped is a config written for
/// the NEXT session, not the one that was played. A minute of slack: an
/// install writes the cfg and the game may still be flushing its log.
pub const CONFIG_GRACE: f64 = 60.0;

fn feed_perf() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let d = pyint::decimal_class();
        Regex::new(&format!("([{d}]+) frames: feed CPU ([{d}.,]+) ms/frame[^\\n]*?([{d}.,]+) fps")).unwrap()
    })
}

// "cost: 7.41 ms total = 7.23 ms model", then wilsjo2's
// "elapsed: 6.07 ms total, 5.91 ms model" (#168, #311) - the word and the
// joiner are the fork's to change
fn opti_cost() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let (d, s) = (pyint::decimal_class(), pyint::SPACE_CLASS);
        Regex::new(&format!(
            "DLSS-NR (?:cost|elapsed):[{s}]*([{d}.,]+) ms total(?:[{s}]*[=,][{s}]*([{d}.,]+) ms model)?"
        ))
        .unwrap()
    })
}

/// re.IGNORECASE for a literal word, as Python's re folds it (i also
/// matches U+0130/U+0131, k U+212A, s U+017F).
fn ci(word: &str) -> String {
    word.chars()
        .map(|c| match c.to_ascii_lowercase() {
            'i' => "[Ii\\x{130}\\x{131}]".to_string(),
            'k' => "[Kk\\x{212A}]".to_string(),
            's' => "[Ss\\x{17F}]".to_string(),
            l if l.is_ascii_alphabetic() => format!("[{}{}]", l.to_ascii_uppercase(), l),
            _ => regex::escape(&c.to_string()),
        })
        .collect()
}

fn setting_re(word: &str) -> Regex {
    let (d, s) = (pyint::decimal_class(), pyint::SPACE_CLASS);
    Regex::new(&format!("(?m)^[{s}]*{}[{s}]*=[{s}]*([{d}.,]+)", ci(word))).unwrap()
}

fn working_scale() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| setting_re("WorkingScale"))
}

fn work_resolution() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| setting_re("work_resolution"))
}

/// What one session actually cost.
#[derive(Clone, Debug)]
pub struct Measured {
    pub route: String,
    pub resolution: i64,
    pub fps: Option<f64>,
    pub model_ms: Option<f64>,
    pub frames: PyInt,
    pub source: String,
    /// Did the work area come from the file the add-on read, or is it the
    /// slider's value because nothing could be read? A guess is fine for a
    /// table on screen and is not fine in a published record that the next
    /// person sets their game by.
    pub from_config: bool,
}

impl Measured {
    pub fn new(route: &str, resolution: i64) -> Measured {
        Measured {
            route: route.into(),
            resolution,
            fps: None,
            model_ms: None,
            frames: PyInt::zero(),
            source: String::new(),
            from_config: true,
        }
    }

    pub fn frame_ms(&self) -> Option<f64> {
        match self.fps {
            Some(f) if f != 0.0 => Some(1000.0 / f),
            _ => None,
        }
    }
}

/// What the model costs at one work area, in this game, on this card.
#[derive(Clone, Debug)]
pub struct Cost {
    pub resolution: i64,
    pub model_ms: f64,
    pub fps: Option<f64>,
    /// this row is a session, not arithmetic
    pub played: bool,
}

#[derive(Clone, Debug)]
pub struct Suggestion {
    pub resolution: i64,
    pub lines: Vec<String>,
    /// solved from two points, not stepped
    pub exact: bool,
}

fn truthy(f: Option<f64>) -> bool {
    matches!(f, Some(x) if x != 0.0)
}

/// A number out of a file somebody else's program wrote, or None.
///
/// Both add-ons are C++ and both format with the machine's locale, so
/// "0,75" is a real thing to find in a config; and a truncated line can
/// leave "1.2.3" where a frame rate belongs. Neither may raise here - one
/// is a number to read, the other is a session to skip.
pub fn num(s: &str) -> Option<f64> {
    let s = dlss5_core::py::strip(s).replace(',', ".");
    if s.matches('.').count() > 1 {
        return None;
    }
    // FIXED (autotune-inf): inf/nan/an over-long number is no number either;
    // core/ handed it on and round()/int() raised OverflowError out of
    // ran_at_exact and measure.
    pyint::parse_float_str(&s).ok().filter(|x| x.is_finite())
}

fn median(xs: &[f64]) -> f64 {
    let mut xs = xs.to_vec();
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let n = xs.len();
    if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    }
}

/// Read one session out of the logs already trimmed to its last run.
///
/// The caller passes the text because the log readers, the session
/// splitting and the "which run is this" rules all live in diagnose, and
/// there is no reason to have a second copy of them here.
pub fn measure(text_feed: &str, text_opti: &str, route: &str, resolution: i64) -> R<Option<Measured>> {
    if route == "optiscaler" {
        let costs: Vec<f64> = opti_cost()
            .captures_iter(text_opti)
            .filter_map(|m| num(m.get(2).or(m.get(1)).map(|x| x.as_str()).unwrap_or("")))
            .collect();
        if costs.is_empty() {
            return Ok(None);
        }
        let mut m = Measured::new(route, resolution);
        m.model_ms = Some(median(&costs));
        m.frames = PyInt::from_i64(costs.len() as i64);
        m.source = "the model's own cost lines".into();
        return Ok(Some(m));
    }
    // the settled rate, not the loading screen
    let Some(m) = feed_perf().captures_iter(text_feed).last() else { return Ok(None) };
    let fps = num(&m[3]);
    let frames = num(&m[1]);
    let (Some(fps), Some(frames)) = (fps, frames) else { return Ok(None) };
    let mut out = Measured::new(route, resolution);
    out.fps = Some(fps);
    out.frames = PyInt::from_f64(frames)?;
    out.source = "the feed's frame-rate line".into();
    Ok(Some(out))
}

/// The file this route's add-on reads its work area from.
pub fn config_name(route: &str) -> &'static str {
    if route == "optiscaler" {
        "OptiScaler.ini"
    } else {
        "dlss5-feed.cfg"
    }
}

/// Was the work area written after the session it would be read for?
///
/// An install rewrites the config. Pressing "did it work?" afterwards
/// without playing again reads the NEW work area against the OLD log, and
/// what comes out of that is a frame rate attributed to a setting nobody
/// played at - then published.
pub fn written_after(install_dir: &str, route: &str, log_path: &str) -> bool {
    let cfg = pjoin(&pypath::pathlib_str(install_dir), config_name(route));
    match (pyos::mtime(Path::new(&cfg)), pyos::mtime(Path::new(&pypath::pathlib_str(log_path)))) {
        (Ok(a), Ok(b)) => a > b + CONFIG_GRACE,
        _ => false,
    }
}

/// The work area in the add-on's own config, or None if it is not there.
///
/// None means "nobody knows", which is a different answer from any number
/// - see ran_at() for why the difference matters now.
pub fn ran_at_exact(install_dir: &str, route: &str) -> R<Option<i64>> {
    let d = pypath::pathlib_str(install_dir);
    let (file, re, scale) = if route == "optiscaler" {
        ("OptiScaler.ini", working_scale(), 100.0)
    } else {
        ("dlss5-feed.cfg", work_resolution(), 1.0)
    };
    let Ok(txt) = pyos::read_text_replace(Path::new(&pjoin(&d, file))) else { return Ok(None) };
    let v = re.captures(&txt).and_then(|m| num(&m[1]));
    match v {
        // FIXED (autotune-inf): 1e307 * 100 is inf too - nobody knows.
        Some(v) => Ok(clamp_f(v * scale).ok()),
        None => Ok(None),
    }
}

/// The work area the session really ran at, read from the config file.
///
/// The slider in the window is live state and a route change rewrites it,
/// so it says what the NEXT install would use, not what this session used.
/// The add-ons read these two files at startup, which makes them the only
/// record of it - the fallback is the slider, and a session measured
/// against the fallback is not published (Measured.from_config).
pub fn ran_at(install_dir: &str, route: &str, fallback: i64) -> R<i64> {
    Ok(ran_at_exact(install_dir, route)?.unwrap_or(fallback))
}

// ------------------------------------------------------------- the history

fn key(install_dir: &str) -> String {
    install_dir.to_lowercase()
}

pub fn history(install_dir: &str) -> R<Vec<J>> {
    let all = prefs::get(HISTORY_KEY, J::Null)?;
    // FIXED (autotune-dict): a hand-edited "autotune" that is not a dict is
    // no history (core/ raised AttributeError / ValueError / TypeError).
    let J::Dict(d) = all else { return Ok(Vec::new()) };
    Ok(match d.get_str(&key(install_dir)) {
        Some(J::List(rows)) => rows.iter().filter(|r| matches!(r, J::Dict(_))).cloned().collect(),
        _ => Vec::new(),
    })
}

fn history_dict() -> R<Dict> {
    // FIXED (autotune-dict): only a dict is a history; core/'s dict() of a
    // string/number raised, and a list of pairs let non-string keys into
    // settings.json.
    match prefs::get(HISTORY_KEY, J::Null)? {
        J::Dict(d) => Ok(d),
        _ => Ok(Dict::new()),
    }
}

fn opt_f(v: Option<f64>) -> J {
    v.map(J::Float).unwrap_or(J::Null)
}

/// Keep one sample per resolution, per route - the newest wins.
///
/// Per route, because the two routes do not measure the same thing: the
/// feeder writes a frame rate and the OptiScaler fork writes the model's
/// own cost. A session on one used to overwrite the other's point at the
/// same work area, and the two-point solve quietly lost a leg.
pub fn remember_at(install_dir: &str, m: &Measured, now: f64) -> R<()> {
    let mut all = history_dict()?;
    let k = J::Str(key(install_dir));
    let cur = all.get(&k).cloned().filter(J::truthy).unwrap_or(J::List(Vec::new()));
    let res = J::Int(PyInt::from_i64(m.resolution));
    let route = J::s(&m.route);
    let mut rows: Vec<J> = cur
        .iter_py()?
        .into_iter()
        .filter(|r| match r {
            J::Dict(d) => {
                let same_res = d.get_str("resolution").map(|x| pyjson::py_eq(x, &res)).unwrap_or(false);
                let r_route = d.get_str("route").filter(|x| x.truthy()).cloned().unwrap_or_else(|| route.clone());
                !(same_res && pyjson::py_eq(&r_route, &route))
            }
            _ => false,
        })
        .collect();
    let at = PyInt::from_f64(now)?;
    let mut row = Dict::new();
    row.set(J::s("resolution"), res);
    row.set(J::s("fps"), opt_f(m.fps));
    row.set(J::s("model_ms"), opt_f(m.model_ms));
    row.set(J::s("route"), route);
    row.set(J::s("at"), J::Int(at));
    rows.push(J::Dict(row));
    let keep = rows.len().saturating_sub(MAX_SAMPLES);
    all.set(k, J::List(rows.split_off(keep)));
    if all.len() > MAX_GAMES {
        // item[1] is whatever is in the file under that game's key.
        // Same file, same junk: settings.json is read back off a disk,
        // and a raise here happens inside the diagnosis.
        let mut keyed: Vec<(PyInt, (J, J))> = Vec::new();
        for (gk, gv) in all.0.into_iter() {
            let mut best: Option<PyInt> = None;
            if let J::List(rows) = &gv {
                for r in rows {
                    let J::Dict(d) = r else { continue };
                    let Some(a) = d.get_str("at") else { continue };
                    let v = match a {
                        J::Int(i) => i.clone(),
                        // FIXED (autotune-inf): an "at" of Infinity/NaN is
                        // no time (core/'s int() raised past 60 games).
                        J::Float(f) if !f.is_finite() => continue,
                        J::Float(f) => PyInt::from_f64(*f)?,
                        _ => continue,
                    };
                    if best.as_ref().map(|b| v.cmp(b) == Ordering::Greater).unwrap_or(true) {
                        best = Some(v);
                    }
                }
            }
            keyed.push((best.unwrap_or_else(PyInt::zero), (gk, gv)));
        }
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        let skip = keyed.len() - MAX_GAMES;
        let mut d = Dict::new();
        for (_, (gk, gv)) in keyed.into_iter().skip(skip) {
            d.set(gk, gv);
        }
        all = d;
    }
    prefs::set_(HISTORY_KEY, J::Dict(all))
}

pub fn remember(install_dir: &str, m: &Measured) -> R<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    remember_at(install_dir, m, now)
}

pub fn forget(install_dir: &str) -> R<()> {
    let mut all = history_dict()?;
    if let Some(v) = all.pop(&J::Str(key(install_dir))) {
        if !matches!(v, J::Null) {
            prefs::set_(HISTORY_KEY, J::Dict(all))?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------ the arithmetic

/// round() of a float, clamped: Err for what round() raises on.
pub fn clamp_f(r: f64) -> R<i64> {
    if r.is_nan() {
        return Err("ValueError");
    }
    if r.is_infinite() {
        return Err("OverflowError");
    }
    let x = r.round_ties_even();
    Ok(x.clamp(MIN_RES as f64, MAX_RES as f64) as i64)
}

pub fn clamp_i(r: i64) -> i64 {
    r.clamp(MIN_RES, MAX_RES)
}

/// float ** 2, OverflowError where Python raises it.
fn pow2(x: f64) -> R<f64> {
    let y = x.powf(2.0);
    if y.is_infinite() && x.is_finite() {
        return Err("OverflowError");
    }
    Ok(y)
}

/// float ** 0.5: a negative base gives Python a complex number, which the
/// round() after it refuses (TypeError).
fn pow05(x: f64) -> R<f64> {
    if x.is_nan() {
        return Ok(x);
    }
    if x.is_infinite() {
        return Ok(f64::INFINITY);
    }
    if x < 0.0 {
        return Err("TypeError");
    }
    Ok(x.powf(0.5))
}

/// int / 100.0
fn int_over_100(i: &PyInt) -> R<f64> {
    Ok(i.to_f64().ok_or("OverflowError")? / 100.0)
}

/// (base, k) from two (resolution %, frame ms) points, or None.
pub fn solve(points: &[(PyInt, f64)]) -> R<Option<(f64, f64)>> {
    if points.len() < 2 {
        return Ok(None);
    }
    let ((r1, t1), (r2, t2)) = (&points[0], &points[points.len() - 1]);
    if r1.sub(r2).abs().cmp_i64(MIN_SPREAD) == Ordering::Less {
        return Ok(None);
    }
    let a1 = pow2(int_over_100(r1)?)?;
    let a2 = pow2(int_over_100(r2)?)?;
    if (a1 - a2).abs() < 1e-9 {
        return Ok(None);
    }
    let k = (t1 - t2) / (a1 - a2);
    let base = t1 - k * a1;
    // A model that costs nothing, or a base frame time that is negative,
    // means the two sessions were not comparable - a different scene, a
    // different resolution, a driver change. Step instead of pretending.
    if k <= 0.05 || base <= 0.0 {
        return Ok(None);
    }
    Ok(Some((base, k)))
}

/// (base ms, model ms at 100%) for this game, or None.
///
/// `base` is the part of the frame the work area does not touch. It is
/// None on the routes that log the model's own cost without a frame rate:
/// the model's cost still goes with the area there, but what is left of
/// the frame was never measured, and inventing it is how a tool ends up
/// printing a frame rate nobody had.
pub fn split(rows: &[J], latest: Option<&Measured>) -> R<Option<(Option<f64>, f64)>> {
    let Some(latest) = latest else { return Ok(None) };
    if truthy(latest.fps) {
        return Ok(solve(&points(rows, &latest.route)?)?.map(|(b, k)| (Some(b), k)));
    }
    if let Some(ms) = latest.model_ms.filter(|x| *x != 0.0) {
        if latest.resolution != 0 {
            let area = pow2(latest.resolution as f64 / 100.0)?;
            if area > 0.0 {
                return Ok(Some((None, ms / area)));
            }
        }
    }
    Ok(None)
}

/// (work area, frame ms) per session, from what was written down.
///
/// The rows come back out of prefs.json, which is a file on a disk: a
/// hand-edited or half-written one has strings and nulls in it, and this
/// is called from the diagnosis, where a raise costs the crash correction
/// that runs after it.
pub fn points(rows: &[J], route: &str) -> R<Vec<(PyInt, f64)>> {
    let mut out: Vec<(PyInt, f64)> = Vec::new();
    for r in rows {
        let J::Dict(d) = r else { continue };
        // Only this route's sessions: a frame rate measured on the feeder
        // and one measured under OptiScaler are two different games.
        if !route.is_empty() {
            let rr = d.get_str("route").filter(|x| x.truthy()).cloned().unwrap_or_else(|| J::s(route));
            if !pyjson::py_eq(&rr, &J::s(route)) {
                continue;
            }
        }
        let Some(rv) = d.get_str("resolution") else { continue };
        // FIXED (autotune-inf): a resolution/fps that overflows, and a
        // non-finite fps, are a junk row to skip, like any other (core/
        // let OverflowError out of the diagnosis).
        let Ok(res) = rv.to_int() else { continue };
        let Some(fv) = d.get_str("fps") else { continue };
        let fps = match fv.to_float() {
            Ok(f) if f.is_finite() => f,
            _ => continue,
        };
        if !res.is_zero() && fps > 0.0 {
            let ms = 1000.0 / fps;
            match out.iter_mut().find(|(x, _)| *x == res) {
                Some(e) => e.1 = ms,
                None => out.push((res, ms)),
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// What each work area costs, from the split. Empty when there is none.
pub fn costs(rows: &[J], latest: Option<&Measured>, areas: &[i64]) -> R<Vec<Cost>> {
    let Some((base, k)) = split(rows, latest)? else { return Ok(Vec::new()) };
    let Some(latest) = latest else { return Ok(Vec::new()) };
    let mut rs: Vec<i64> = areas.iter().map(|&x| clamp_i(x)).collect();
    rs.push(clamp_i(latest.resolution));
    rs.sort();
    rs.dedup();
    let mut out = Vec::new();
    for r in rs {
        let ms = k * pow2(r as f64 / 100.0)?;
        let fps = match base {
            Some(b) if b != 0.0 => {
                let den = b + ms;
                if den == 0.0 {
                    return Err("ZeroDivisionError");
                }
                Some(1000.0 / den)
            }
            _ => None,
        };
        let played = latest.resolution != 0 && r == clamp_i(latest.resolution);
        out.push(Cost { resolution: r, model_ms: ms, fps, played });
    }
    Ok(out)
}

/// f"{x:.{prec}f}"
pub fn ff(x: f64, prec: usize) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    format!("{x:.prec$}")
}

/// The cost table as lines. This is the number, not the advice.
///
/// Every other tool in this ecosystem sets this dial by feel. The
/// add-ons write down what it really cost, so it can be read out instead
/// of guessed at - and what the other settings would cost follows from
/// the same two sessions the suggestion is solved from.
pub fn cost_lines(rows: &[J], latest: Option<&Measured>) -> R<Vec<String>> {
    let table = costs(rows, latest, &SHOWN_AREAS)?;
    let Some(latest) = latest else { return Ok(Vec::new()) };
    if table.is_empty() {
        return Ok(Vec::new());
    }
    // The log prints "=== what the work area costs here ===" above this,
    // so saying it again here is the same sentence twice, one line apart.
    let mut out = vec!["in this game, on this card:".to_string()];
    // Where the route logs the model's own cost there is no frame rate, and
    // the number is the model. Where it is solved from two frame rates - the
    // feeder - it is everything that grows with the work area: the model and
    // the feed together. The shared result says so; this is the screen, where
    // the number is largest and read most often, so it says so too.
    let what = if table[0].fps.is_none() { "of model" } else { "of model and feed" };
    for c in &table {
        let mut line = format!("  {:>3}%   {:>5} ms {what}", c.resolution, ff(c.model_ms, 1));
        if truthy(c.fps) {
            line += &format!("   ->  {:>3} fps", ff(c.fps.unwrap(), 0));
        }
        if c.played {
            line += "   (this session)";
        }
        out.push(line);
    }
    if table[0].fps.is_none() {
        out.push(
            "this route writes down what the model cost but not your frame rate, so there is no fps here - only the cost of the dial itself."
                .into(),
        );
    }
    if !latest.from_config {
        // The row marked "(this session)" is the slider's number, not the
        // add-on's. Said here, because the table otherwise reads as a
        // measurement of a setting nobody confirmed.
        out.push(
            "the work area above is the slider's: the add-on's own config could not be read, so which setting this session ran at is not certain."
                .into(),
        );
    }
    Ok(out)
}

/// round(x, n) for a float
pub fn round_n(x: f64, n: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.n$}").parse().unwrap_or(x)
}

/// The measured part of a shared result: {"res": 75, "ms": 7.2, ...}.
///
/// "ms" is the model's own cost where the route logs it (OptiScaler). On
/// the feeder it is solved from frame rates at two work areas, so it is
/// all of what grows with the area - model, feed and shaders - an upper
/// bound on the model, and every sentence that prints it says so.
///
/// Only what was measured, or solved from measurements. Empty when the
/// session did not say enough: a published number that was guessed at is
/// worse than no number, because the next person reads it as somebody's
/// real setting.
pub fn shared(rows: &[J], latest: Option<&Measured>) -> R<Vec<(&'static str, J)>> {
    let Some(latest) = latest else { return Ok(Vec::new()) };
    if latest.resolution == 0 {
        return Ok(Vec::new());
    }
    if !latest.from_config {
        // The work area is the slider's, because the add-on's config could
        // not be read. Good enough for a table on screen, not good enough
        // to publish as what somebody ran.
        return Ok(Vec::new());
    }
    let res = clamp_i(latest.resolution);
    let mut out: Vec<(&'static str, J)> = vec![("res", J::Int(PyInt::from_i64(res)))];
    if truthy(latest.fps) {
        out.push(("fps", J::Float(round_n(latest.fps.unwrap(), 1))));
    }
    let mut ms = latest.model_ms;
    if ms.is_none() {
        let pts = points(rows, &latest.route)?;
        let wide = !pts.is_empty()
            && pts[pts.len() - 1].0.sub(&pts[0].0).abs().cmp_i64(SHARE_SPREAD) != Ordering::Less;
        if wide {
            if let Some((_, k)) = split(rows, Some(latest))? {
                ms = Some(k * pow2(res as f64 / 100.0)?);
            }
        }
    }
    if let Some(ms) = ms {
        out.push(("ms", J::Float(round_n(ms, 2))));
    }
    if out.len() > 1 {
        Ok(out)
    } else {
        Ok(Vec::new())
    }
}

/// (work area, fps, results) the shared list has for this game, or None.
///
/// `entry` is the game's entry in the published compatibility list
/// (community.for_game). Its measured row is the median of what the people
/// it worked for ran at - on their cards, not this one - so it is a point
/// to solve from until this machine has two of its own, and only on the
/// route it was measured on: a feeder frame rate says nothing about
/// OptiScaler. The list is a file somebody else's program wrote, so every
/// field is checked before it is a number.
pub fn shared_point(entry: Option<&J>, route: &str) -> Option<(i64, f64, PyInt)> {
    let Some(J::Dict(e)) = entry else { return None };
    let Some(J::Dict(rows)) = e.get_str("measured") else { return None };
    if route.is_empty() {
        return None;
    }
    let Some(J::Dict(row)) = rows.get_str(route) else { return None };
    let n = match row.get_str("n") {
        Some(J::Int(i)) if i.cmp_i64(SHARED_MIN) != Ordering::Less => i.clone(),
        _ => return None,
    };
    let res = match row.get_str("res") {
        Some(J::Int(i)) => match i.to_i64() {
            Some(x) if (1..=100).contains(&x) => x,
            _ => return None,
        },
        _ => return None,
    };
    let fps = match row.get_str("fps") {
        Some(J::Int(i)) => i.to_f64()?,
        Some(J::Float(f)) => *f,
        _ => return None,
    };
    if !fps.is_finite() || fps <= 0.0 {
        return None;
    }
    Some((res, fps, n))
}

/// The resolution to run next, and why - or None with nothing to say.
pub fn suggest(rows: &[J], target_fps: f64, current: i64, route: &str, latest: Option<&Measured>) -> R<Option<Suggestion>> {
    suggest_with(rows, target_fps, current, route, latest, None)
}

/// suggest() with this game's entry in the shared list. With one session
/// of the person's own, its measured row on the same route is the second
/// point; from two own sessions on, it is not read at all.
pub fn suggest_with(rows: &[J], target_fps: f64, current: i64, route: &str, latest: Option<&Measured>,
                    entry: Option<&J>) -> R<Option<Suggestion>> {
    let _ = route;
    let Some(latest) = latest else { return Ok(None) };
    // FIXED (autotune-suggest): a target that is not a positive number has
    // nothing to aim at (a negative one made a complex number and round()
    // raised TypeError).
    if !(target_fps > 0.0 && target_fps.is_finite()) {
        return Ok(None);
    }
    let target_ms = 1000.0 / target_fps;
    let t0 = ff(target_fps, 0);

    if truthy(latest.fps) {
        let now_fps = latest.fps.unwrap();
        let pts = points(rows, &latest.route)?;
        if let Some((base, k)) = solve(&pts)? {
            let head = target_ms - base;
            if head <= 0.0 {
                // `base` is the part of the frame the dial does not touch,
                // extrapolated - not a measurement of the game with the
                // model off, and the wording must not say it is. The
                // suggestion stays where it is, too: offering "set it to
                // 25%" under a sentence saying the dial is not the problem
                // is the tool arguing with itself.
                return Ok(Some(Suggestion {
                    resolution: current,
                    lines: vec![format!(
                        "{} fps at {}%. Even at the smallest work area this game does not reach {t0} fps here - about {} fps with everything the work area drives taken out - so the work area is not what is holding it back.",
                        ff(now_fps, 0),
                        latest.resolution,
                        ff(1000.0 / base, 0)
                    )],
                    exact: false,
                }));
            }
            let want = clamp_f(100.0 * pow05(head / k)?)?;
            return Ok(Some(Suggestion {
                resolution: want,
                lines: vec![
                    format!(
                        "{} fps at {}% ({} frames, from {}).",
                        ff(now_fps, 0),
                        latest.resolution,
                        latest.frames,
                        latest.source
                    ),
                    format!(
                        "Two sessions at different work areas are enough to split the frame: {} ms the work area does not touch, {} ms that grows with it - the model and the feed together - at full size.",
                        ff(base, 1),
                        ff(k, 1)
                    ),
                    if want != current {
                        format!("{want}% should land on {t0} fps.")
                    } else {
                        format!("{current}% is already the right setting for {t0} fps.")
                    },
                ],
                exact: true,
            }));
        }
        // One session of the person's own: the shared results for this
        // game on this route are the other point. Only a solve whose fixed
        // part fits inside the target frame is used - "the work area is not
        // what is holding it back" is not a thing to say from other
        // people's cards.
        let got = if pts.len() <= 1 { shared_point(entry, &latest.route) } else { None };
        if let Some((s_res, s_fps, s_n)) = got {
            let mine = match pts.first() {
                Some(p) => p.clone(),
                None => (PyInt::from_i64(latest.resolution), 1000.0 / now_fps),
            };
            let s_key = PyInt::from_i64(s_res);
            let mut both = vec![(s_key.clone(), 1000.0 / s_fps)];
            if mine.0 == s_key {
                both[0].1 = mine.1;
            } else {
                both.push(mine);
            }
            both.sort_by(|a, b| a.0.cmp(&b.0));
            if let Some((base, k)) = solve(&both)? {
                if target_ms - base > 0.0 {
                    let want = clamp_f(100.0 * pow05((target_ms - base) / k)?)?;
                    return Ok(Some(Suggestion {
                        resolution: want,
                        lines: vec![
                            format!(
                                "{} fps at {}% ({} frames, from {}).",
                                ff(now_fps, 0),
                                latest.resolution,
                                latest.frames,
                                latest.source
                            ),
                            format!(
                                "This session and {s_n} shared results for this game ({} fps at {s_res}%, on other people's cards) split the frame: {} ms the work area does not touch, {} ms that grows with it - the model and the feed together - at full size.",
                                ff(s_fps, 0),
                                ff(base, 1),
                                ff(k, 1)
                            ),
                            if want != current {
                                format!("{want}% should land on {t0} fps.")
                            } else {
                                format!("{current}% is already the right setting for {t0} fps.")
                            },
                            "A second session of your own at a different work area replaces the shared results.".to_string(),
                        ],
                        exact: true,
                    }));
                }
            }
        }
        // Not solvable: either one session, or two that cannot be told
        // apart (too close together, or disagreeing about the physics).
        // Saying "first measurement" in the second case is false, and the
        // promise that the next session will solve it has already failed
        // once.
        let (want, why) = if now_fps < target_fps * 0.97 {
            (clamp_i(current - FIRST_STEP), format!("below {t0}"))
        } else if now_fps > target_fps * 1.15 && current < MAX_RES {
            (clamp_i(current + FIRST_STEP), format!("comfortably above {t0}"))
        } else {
            return Ok(Some(Suggestion {
                resolution: current,
                lines: vec![format!("{} fps at {current}% - that is your target. Nothing to change.", ff(now_fps, 0))],
                exact: false,
            }));
        };
        let seen = points(rows, &latest.route)?.len();
        return Ok(Some(Suggestion {
            resolution: want,
            lines: vec![
                format!("{} fps at {}% ({} frames), {why}.", ff(now_fps, 0), latest.resolution, latest.frames),
                if seen <= 1 {
                    format!(
                        "One session is not enough to work the setting out, so this is a step rather than a calculation: try {want}%. A second session at a different work area is what the arithmetic needs."
                    )
                } else {
                    format!(
                        "The sessions recorded for this game are too alike to split the frame between the model and everything else, so this is a step rather than a calculation: try {want}%."
                    )
                },
            ],
            exact: false,
        }));
    }

    if let Some(model_ms) = latest.model_ms.filter(|x| *x != 0.0) {
        // FIXED (autotune-suggest): a model cost that is not a positive
        // number was not measured; nothing to say.
        if !(model_ms > 0.0 && model_ms.is_finite()) {
            return Ok(None);
        }
        // No frame rate in this route's log - only what the model itself
        // cost. Aim at a share of the target frame and say so plainly.
        let budget = target_ms * BUDGET_SHARE;
        let want = clamp_f(latest.resolution as f64 * pow05(budget / model_ms)?)?;
        let share = model_ms / target_ms * 100.0;
        let mut lines = vec![
            format!(
                "The model cost {} ms a frame at {}% {}",
                ff(model_ms, 1),
                latest.resolution,
                if latest.frames.cmp_i64(1) != Ordering::Equal {
                    format!("({} frames measured).", latest.frames)
                } else {
                    "(one frame measured - play a little longer for a steadier number).".to_string()
                }
            ),
            format!(
                "At {t0} fps a frame is {} ms, so the model was taking {}% of it.",
                ff(target_ms, 1),
                ff(share, 0)
            ),
        ];
        if want == current {
            lines.push(format!(
                "{current}% keeps it near a quarter of the frame, which is the rule of thumb here - nothing to change."
            ));
        } else {
            lines.push(format!(
                "{want}% brings it to about {} ms, a quarter of the frame. This route logs the model's cost but not your frame rate, so that share is a rule of thumb, not a measurement of the fps you will get.",
                ff(budget, 1)
            ));
        }
        return Ok(Some(Suggestion { resolution: want, lines, exact: false }));
    }
    Ok(None)
}
