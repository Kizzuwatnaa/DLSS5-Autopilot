//! What happened to everybody else in this game, before you install - the
//! port of core/community.py. People press "it worked" / "it did not"; that
//! opens a GitHub issue carrying one machine-readable block; a workflow adds
//! them up into docs/compatibility.json, and every tool reads that file.
//!
//! The published file is a download that may be hand-edited, cut or
//! wrongly typed, so everything here reads json.loads' own value model (J)
//! and fails the way the Python fails on the same value.

use std::cmp::Ordering;
use std::path::Path;
use std::sync::Mutex;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::int::PyInt;
pub use dlss5_core::py::json::dumps_compact_sorted;
use dlss5_core::py::json::{self as pyjson, Dict, J};
use dlss5_core::py::path as pp;
use dlss5_core::py::repr::fixed;
use dlss5_core::py::{fs as pyfs, os as pyos, strip, text};
use dlss5_net::Net;

use crate::pyops::{self, cmp, get, get_or, idiv, imul, int, int_or0, is_dict, items, or_empty, values, Op};
use crate::Exe;

/// The name the route dropdown shows: the shared results keep the short
/// keys, and "the standalone route" sent people looking for an entry the
/// list calls standalone-dlssnr (gate 2.0.6).
pub fn route_name(route: &str) -> String {
    match crate::label(route) {
        Some(l) => l.split(" - ").next().unwrap_or("").to_string(),
        None => route.to_string(),
    }
}

/// raw.githubusercontent, not the API: no rate limit worth speaking of.
pub const FEED_URL: &str = "https://raw.githubusercontent.com/Kizzuwatnaa/DLSS5-Autopilot/main/docs/compatibility.json";
pub const CACHE_NAME: &str = "compatibility.json";
/// The same results as a page people can search (#304).
pub const PAGE_URL: &str = "https://kizzuwatnaa.github.io/DLSS5-Autopilot/";
pub const FRESH_SECONDS: f64 = 6.0 * 3600.0;
/// Below this many reports a line about "what worked for others" is noise.
pub const MIN_REPORTS: i64 = 5;
/// A measurement below this count is one person's machine.
pub const MIN_MEASURED: i64 = 3;
pub const MARKER: &str = "autopilot-report";
/// A class of games is one api plus what the game ships to upscale with;
/// the api alone compares two kinds of game, not two routes.
pub const UPSCALER_CLASSES: [&str; 4] = ["dlss", "fsr", "xess", "none"];
/// The class moves the recommendation only with this many results on both
/// routes AND ranges that do not overlap (class_pick).
pub const MIN_CLASS: i64 = 20;
/// A driver's count within one route, before it is said at all.
pub const MIN_DRIVER: i64 = 10;
// The settings a shared result carries (ISTEK-ANALIZI #8). Short keys,
// because every byte of the record goes into an issue URL with a cap:
// pa passes, st style, pr preset, mv motion-vector provider, wa work area,
// nr the dlssnr build, ob the OptiScaler fork, fg frame generation. A
// whitelist with a range for every number: the record is read back out of
// an issue anybody can write.
pub const SET_INTS: [(&str, i64, i64); 5] = [("pa", 1, 10), ("pr", 0, 63), ("st", 0, 15), ("mv", 0, 15), ("wa", 25, 100)];
pub const SET_TAGS: [&str; 2] = ["nr", "ob"];
pub const SET_KEYS: [&str; 8] = ["fg", "mv", "nr", "ob", "pa", "pr", "st", "wa"];
// No "<" or ">": the record sits in an HTML comment, and "-->" inside a
// value would end it early.
pub const TAG_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._+-() ";
pub const TAG_MAX: usize = 40;
// "Apply what worked" is offered when this many working results on the
// route in this game agree on every setting. Two people are not a finding.
pub const MIN_SETTINGS: i64 = 3;
// The benchmark a shared result may carry (3.0, core/benchmark.py): the
// probe add-on's run with DLSS 5 on and off, as frame rates, and the size
// and length it ran at. A range for every value: the record is read back
// out of an issue anybody can write.
pub const BENCH_FPS: (i64, i64) = (1, 2000);
pub const BENCH_INTS: [(&str, i64, i64); 3] = [("w", 320, 16384), ("h", 240, 16384), ("s", 10, 300)];
pub const BENCH_KEYS: [&str; 5] = ["on", "off", "w", "h", "s"];
// A per-game table on the page, not a database.
pub const MAX_BENCH_ROWS: usize = 40;

/// What a caller passes as `game`: its exe (a Path), name and api.
#[derive(Clone, Debug, Default)]
pub struct Game {
    pub exe: Option<String>,
    pub name: Option<String>,
    pub api: Option<String>,
}

impl Game {
    /// getattr(getattr(game, "exe", None), "name", "") or ""
    pub fn exe_name(&self) -> String {
        match &self.exe {
            Some(e) => pp::name(&pp::pathlib_str(e)),
            None => String::new(),
        }
    }
}

fn s(v: &str) -> J {
    J::s(v)
}

fn dict(pairs: Vec<(&str, J)>) -> J {
    J::Dict(Dict(pairs.into_iter().map(|(k, v)| (s(k), v)).collect()))
}

fn ps(v: &J) -> String {
    pyjson::py_str(v)
}

fn lt_i(i: &PyInt, v: i64) -> bool {
    i.cmp_i64(v) == Ordering::Less
}

/// 'DX12/dlss', 'DX11/none'... - the key the published tables use.
pub fn game_class(api: Option<&str>, native_dlss: bool, upscaler: &str) -> String {
    let up = if native_dlss {
        "dlss"
    } else if upscaler == "fsr" || upscaler == "xess" {
        upscaler
    } else {
        "none"
    };
    let api = strip(api.unwrap_or("")).to_uppercase();
    if api.is_empty() {
        String::new()
    } else {
        format!("{api}/{up}")
    }
}

/// A whole number in [lo, hi] out of a value somebody else wrote, or None.
pub fn small(v: Option<&J>, lo: i64, hi: i64) -> Option<PyInt> {
    match v? {
        J::Int(i) if i.cmp_i64(lo) != Ordering::Less && i.cmp_i64(hi) != Ordering::Greater => Some(i.clone()),
        // NaN fails the range test
        J::Float(f) if *f >= lo as f64 && *f <= hi as f64 && f.fract() == 0.0 => Some(PyInt::from_i64(*f as i64)),
        _ => None,
    }
}

fn tag(v: Option<&J>) -> Option<&str> {
    match v? {
        J::Str(x) if !x.is_empty() && x.chars().count() <= TAG_MAX && x.chars().all(|c| TAG_CHARS.contains(c)) => Some(x),
        _ => None,
    }
}

/// The settings keys of `raw` that pass their check, in SET_KEYS order;
/// {} for anything that is not a dict. Everything else is dropped.
pub fn clean_settings(raw: Option<&J>) -> J {
    let mut out = Dict::new();
    let Some(J::Dict(d)) = raw else { return J::Dict(out) };
    for key in SET_KEYS {
        let v = d.get_str(key);
        if key == "fg" {
            if let Some(J::Bool(b)) = v {
                out.set(s(key), J::Bool(*b));
            }
        } else if let Some(&(_, lo, hi)) = SET_INTS.iter().find(|x| x.0 == key) {
            if let Some(n) = small(v, lo, hi) {
                out.set(s(key), J::Int(n));
            }
        } else if let Some(x) = tag(v) {
            out.set(s(key), s(x));
        }
    }
    J::Dict(out)
}

/// A frame rate in BENCH_FPS out of a value somebody else wrote, to one
/// decimal, or None.
fn bench_fps(v: Option<&J>) -> Option<f64> {
    let (lo, hi) = BENCH_FPS;
    let f = match v? {
        J::Int(i) => {
            if i.cmp_i64(lo) == Ordering::Less || i.cmp_i64(hi) == Ordering::Greater {
                return None;
            }
            i.to_f64()?
        }
        // NaN fails the range test
        J::Float(f) if *f >= lo as f64 && *f <= hi as f64 => *f,
        _ => return None,
    };
    Some(pyops::round_digits(f, 1))
}

/// The benchmark keys of `raw` that pass their check, in BENCH_KEYS order;
/// {} unless both frame rates do - a benchmark is the comparison.
pub fn clean_bench(raw: Option<&J>) -> J {
    let mut out = Dict::new();
    let Some(J::Dict(d)) = raw else { return J::Dict(out) };
    let (Some(on), Some(off)) = (bench_fps(d.get_str("on")), bench_fps(d.get_str("off"))) else {
        return J::Dict(out);
    };
    out.set(s("on"), J::Float(on));
    out.set(s("off"), J::Float(off));
    for (key, lo, hi) in BENCH_INTS {
        if let Some(n) = small(d.get_str(key), lo, hi) {
            out.set(s(key), J::Int(n));
        }
    }
    J::Dict(out)
}

/// What a shared benchmark says: "58.3 fps with DLSS 5 on, 72.1 fps off,
/// at 1920x1080, 60 s run". "" when there is none.
pub fn bench_words(bench: Option<&J>) -> String {
    let b = clean_bench(bench);
    let J::Dict(d) = &b else { return String::new() };
    let (Some(on), Some(off)) = (d.get_str("on"), d.get_str("off")) else { return String::new() };
    let mut out = format!("{} fps with DLSS 5 on, {} fps off", ps(on), ps(off));
    if let (Some(w), Some(h)) = (d.get_str("w"), d.get_str("h")) {
        out += &format!(", at {}x{}", ps(w), ps(h));
    }
    if let Some(x) = d.get_str("s") {
        out += &format!(", {} s run", ps(x));
    }
    out
}

fn median(xs: &[f64]) -> f64 {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// The compatibility page's "benchmarks by graphics card" rows for one game:
/// one per card, route and size, the middle of its frame rates. Every value
/// came out of an issue and is checked here; at most MAX_BENCH_ROWS, the
/// ones with the most results, sorted by card, route, size.
pub fn bench_rows(samples: Option<&J>) -> J {
    type Key = (String, String, i64, i64);
    let mut groups: Vec<(Key, Vec<(f64, f64)>)> = Vec::new();
    if let Some(J::List(l)) = samples {
        for smp in l {
            let J::Dict(d) = smp else { continue };
            let (Some(J::Str(gpu)), Some(J::Str(route))) = (d.get_str("gpu"), d.get_str("route")) else { continue };
            let rn = route.chars().count();
            if !gpu.chars().all(|c| (' '..='~').contains(&c))
                || !(2..=20).contains(&rn)
                || !route.chars().all(|c| c.is_ascii_lowercase() || c == '_')
            {
                continue;
            }
            let g = gpu.replace("NVIDIA ", "").replace("GeForce ", "");
            let g: String = g.trim_matches(' ').chars().take(40).collect();
            let g = g.trim_matches(' ').to_string();
            let b = clean_bench(d.get_str("bench"));
            let J::Dict(bd) = &b else { continue };
            if g.is_empty() || bd.is_empty() {
                continue;
            }
            let num = |k: &str| match bd.get_str(k) {
                Some(J::Int(i)) => i.to_i64().unwrap_or(0),
                _ => 0,
            };
            let fl = |k: &str| match bd.get_str(k) {
                Some(J::Float(f)) => *f,
                _ => 0.0,
            };
            let key = (g, route.clone(), num("w"), num("h"));
            let pair = (fl("on"), fl("off"));
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => v.push(pair),
                None => groups.push((key, vec![pair])),
            }
        }
    }
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by(|&a, &b| groups[b].1.len().cmp(&groups[a].1.len()).then_with(|| groups[a].0.cmp(&groups[b].0)));
    order.truncate(MAX_BENCH_ROWS);
    order.sort_by(|&a, &b| groups[a].0.cmp(&groups[b].0));
    J::List(
        order
            .into_iter()
            .map(|i| {
                let ((gpu, route, w, h), v) = &groups[i];
                let ons: Vec<f64> = v.iter().map(|x| x.0).collect();
                let offs: Vec<f64> = v.iter().map(|x| x.1).collect();
                dict(vec![
                    ("gpu", s(gpu)),
                    ("route", s(route)),
                    ("w", int(*w)),
                    ("h", int(*h)),
                    ("n", int(v.len() as i64)),
                    ("on", J::Float(pyops::round_digits(median(&ons), 1))),
                    ("off", J::Float(pyops::round_digits(median(&offs), 1))),
                ])
            })
            .collect(),
    )
}

fn dget<'a>(d: &'a J, key: &str) -> Option<&'a J> {
    match d {
        J::Dict(x) => x.get_str(key),
        _ => None,
    }
}

/// The settings that matter for `route`, out of an install record
/// (installer's MANIFEST). Read one key at a time and checked: the record
/// is a file, and a future installer that writes more into it must not
/// widen what a shared result carries.
pub fn settings_of(man: &J, route: &str) -> J {
    if !is_dict(man) {
        return J::Dict(Dict::new());
    }
    let route = if route.is_empty() {
        match dget(man, "path") {
            Some(J::Str(p)) => p.as_str(),
            _ => "",
        }
    } else {
        route
    };
    let empty = J::Dict(Dict::new());
    let sub = |k: &str| match dget(man, k) {
        Some(v @ J::Dict(_)) => v,
        _ => &empty,
    };
    let zero = int(0);
    let mut raw = Dict::new();
    let mut put = |k: &str, v: Option<&J>| {
        if let Some(v) = v {
            raw.set(s(k), v.clone());
        }
    };
    put("nr", dget(sub("components"), "dlssnr"));
    let off = J::Bool(false);
    if route == "optiscaler" {
        let nr = sub("nr");
        put("pa", dget(nr, "Passes"));
        put("st", Some(dget(nr, "Style").unwrap_or(&zero)));
        put("pr", Some(dget(nr, "Preset").unwrap_or(&zero)));
        let wa = match dget(nr, "WorkingScale") {
            Some(J::Int(i)) if i.cmp_i64(1) == Ordering::Equal => Some(int(100)),
            Some(J::Float(f)) if *f > 0.0 && *f <= 1.0 => pyops::round_int(f * 100.0).ok().map(J::Int),
            _ => None,
        };
        put("wa", wa.as_ref());
        put("ob", dget(man, "opti_build"));
        // off before the key existed
        put("fg", Some(dget(man, "fg").unwrap_or(&off)));
    } else if route != "remix" {
        let feed = sub("feed_cfg");
        put("mv", dget(man, "provider"));
        put("fg", Some(dget(man, "mfg").unwrap_or(&off)));
        if route == "feeder" {
            // what the feeder runs at when the key is left out
            let hundred = int(100);
            put("pr", Some(dget(feed, "preset").unwrap_or(&zero)));
            put("wa", Some(dget(feed, "work_resolution").unwrap_or(&hundred)));
        } else if let Some(p) = dget(feed, "preset") {
            put("pr", Some(p));
        }
    }
    clean_settings(Some(&J::Dict(raw)))
}

/// worked_settings()'s dict as the game page's own setting names, for
/// "apply what worked". The page still checks every value against the
/// dropdown it lands in.
pub fn page_settings(settings: Option<&J>, route: &str) -> J {
    let c = clean_settings(settings);
    let names: &[(&str, &str)] = if route == "optiscaler" {
        &[("st", "nr_style"), ("pr", "nr_preset"), ("wa", "workres"), ("ob", "opti_build"), ("nr", "dlssnr"), ("fg", "fg")]
    } else {
        &[("pr", "preset"), ("wa", "workres"), ("mv", "provider"), ("nr", "dlssnr"), ("fg", "mfg")]
    };
    let mut out = Dict::new();
    let J::Dict(cd) = &c else { unreachable!() };
    for (k, v) in &cd.0 {
        if let Some((_, n)) = names.iter().find(|x| Some(x.0) == k.as_str()) {
            out.set(s(n), v.clone());
        }
    }
    if route == "optiscaler" {
        if let Some(J::Int(p)) = cd.get_str("pa") {
            match p.to_i64() {
                // 1 is how auto is written
                Some(1) => out.set(s("nr_passes"), int(0)),
                Some(n @ (2 | 3)) => out.set(s("nr_passes"), int(n)),
                _ => {}
            }
        }
    }
    J::Dict(out)
}

/// The one block a shared result carries. Nothing identifying in it; the
/// measured keys are taken one at a time so a caller cannot widen what
/// leaves the machine by handing in a bigger dict.
#[allow(clippy::too_many_arguments)]
pub fn record(
    game: &Game,
    route: &str,
    result: &J,
    api: &str,
    build: &str,
    gpu_sm: &J,
    gpu_name: &str,
    driver: &str,
    version: &str,
    measured: Option<&J>,
    said_by: &str,
    upscaler: &str,
) -> PyResult<J> {
    record_settings(game, route, result, api, build, gpu_sm, gpu_name, driver, version, measured, said_by, upscaler, None)
}

/// record() with `settings` (settings_of the install record): the dials it
/// was installed with, under "set", only the whitelisted keys.
#[allow(clippy::too_many_arguments)]
pub fn record_settings(
    game: &Game,
    route: &str,
    result: &J,
    api: &str,
    build: &str,
    gpu_sm: &J,
    gpu_name: &str,
    driver: &str,
    version: &str,
    measured: Option<&J>,
    said_by: &str,
    upscaler: &str,
    settings: Option<&J>,
) -> PyResult<J> {
    record_full(game, route, result, api, build, gpu_sm, gpu_name, driver, version, measured, said_by, upscaler, settings, None)
}

/// record() with `settings` and `bench` (benchmark.share_fields of the
/// probe's last run: frame rates with DLSS 5 on and off and the size,
/// under "bench", clean_bench).
#[allow(clippy::too_many_arguments)]
pub fn record_full(
    game: &Game,
    route: &str,
    result: &J,
    api: &str,
    build: &str,
    gpu_sm: &J,
    gpu_name: &str,
    driver: &str,
    version: &str,
    measured: Option<&J>,
    said_by: &str,
    upscaler: &str,
    settings: Option<&J>,
    bench: Option<&J>,
) -> PyResult<J> {
    let exe = game.exe_name();
    let name: String = game.name.clone().unwrap_or_default().chars().take(80).collect();
    let api = if !api.is_empty() { api.to_string() } else { game.api.clone().unwrap_or_default() };
    let mut rec = vec![
        ("v", int(1)),
        ("exe", s(&exe.to_lowercase())),
        ("game", s(&name)),
        ("api", s(&api.to_uppercase())),
        ("route", s(route)),
        ("build", s(build)),
        ("sm", s(&if gpu_sm.truthy() { format!("sm_{}", ps(gpu_sm)) } else { String::new() })),
        ("gpu", s(&gpu_name.chars().take(40).collect::<String>())),
        ("driver", s(driver)),
        ("tool", s(version)),
        ("result", result.clone()), // "worked" | "failed"
    ];
    let m = or_empty(measured);
    for key in ["res", "ms", "fps"] {
        let value = get(m, key)?;
        if let Some(v @ (J::Int(_) | J::Float(_))) = value {
            // The work area is a whole percent - "a 75.0% work area" in a
            // published list reads as a precision nobody has.
            let out = if key == "res" {
                J::Int(pyops::int_of(v)?)
            } else {
                J::Float(pyops::round_digits(match v {
                    J::Float(f) => *f,
                    J::Int(i) => pyops::ifloat(i)?,
                    _ => unreachable!(),
                }, 2))
            };
            rec.push((key, out));
        }
    }
    if said_by == "person" || said_by == "crash" {
        rec.push(("by", s(said_by)));
    }
    if UPSCALER_CLASSES.contains(&upscaler) {
        rec.push(("up", s(upscaler)));
    }
    let mut chosen = clean_settings(settings);
    let ran_at = rec.iter().find(|(k, _)| *k == "res").map(|(_, v)| v.clone());
    if let (J::Dict(d), Some(res)) = (&mut chosen, ran_at) {
        if d.get(&s("wa")).is_some() {
            // installed at 75, turned down in the ini and measured there (#1110)
            d.set(s("wa"), res);
            chosen = clean_settings(Some(&chosen));
        }
    }
    if chosen.truthy() {
        rec.push(("set", chosen));
    }
    let ran = clean_bench(bench);
    if ran.truthy() {
        rec.push(("bench", ran));
    }
    Ok(dict(rec))
}

/// The verdict line a shared result was written with, or "" - the only
/// thing in a pre-2.0.5 record that says whether the tool saw the outcome.
pub fn said_verdict(body: &str) -> String {
    let b = body.replace("\r\n", "\n");
    let parts: Vec<&str> = b.splitn(3, "\n\n").collect();
    if parts.len() < 3 || parts[1].trim_start_matches(dlss5_core::py::isspace).starts_with("- api:") {
        return String::new();
    }
    strip(parts[1]).to_string()
}

/// Does this record go into the list as an answer? One written before
/// 2.0.5 on a verdict that could not see the outcome was filed "failed"
/// whatever happened (#414 said "WORKED FINE"): an unknown, left out.
pub fn counts(rec: &J, body: &str) -> PyResult<bool> {
    if let Some(J::Str(by)) = get(rec, "by")? {
        if by == "person" || by == "crash" {
            return Ok(true);
        }
    }
    let said = said_verdict(body);
    // A setup mistake says nothing about the route, and counting it
    // "failed" steers the next person away from one that works (gate 2.0.8).
    if !said.is_empty() && dlss5_verdicts::not_a_route(&said) {
        return Ok(false);
    }
    // Only the stages that cannot see: a verdict nobody mapped is not
    // evidence of an unseen outcome (#193, gate 2.0.5).
    Ok(said.is_empty()
        || !dlss5_verdicts::UNSEEN.contains(&dlss5_verdicts::stage(&said).0.as_str())
        || dlss5_verdicts::outcome(&said).is_some())
}

/// The record as it goes into an issue: visible, and parseable.
pub fn block(rec: &J) -> PyResult<String> {
    Ok(format!("\n\n<!-- {MARKER}\n{}\n{MARKER} -->\n", dumps_compact_sorted(rec)?))
}

/// Read a record back out of an issue body. Used by the workflow.
pub fn parse(t: &str) -> PyResult<Option<J>> {
    let open = format!("<!-- {MARKER}");
    let Some(start) = t.find(&open) else { return Ok(None) };
    let close = format!("{MARKER} -->");
    // no closing line (#963): the rest of the body, which still has to be
    // one JSON object and nothing else
    let end = t[start + 1..].find(&close).map(|e| e + start + 1).unwrap_or(t.len());
    // text[start + len(open):end] is "" when the closing marker overlaps
    // the opening one
    let from = start + open.len();
    let raw = if end > from { strip(&t[from..end]) } else { "" };
    // Every error is "not a record", RecursionError too: an issue body is
    // anybody's text ('[' x 100000, gate 3.0). loads_py has its own depth
    // limit and returns it as an error - no stack overflow.
    let Ok(rec) = pyjson::loads_py(raw) else { return Ok(None) };
    let mut rec = rec;
    let J::Dict(d) = &mut rec else { return Ok(None) };
    match d.get_str("v") {
        Some(v) if pyjson::py_eq(v, &int(1)) => {}
        _ => return Ok(None),
    }
    match d.get_str("result") {
        Some(J::Str(r)) if r == "worked" || r == "failed" => {}
        _ => return Ok(None),
    }
    if let Some(v) = d.get_str("set") {
        // Somebody else's hands were on this: only the keys and values the
        // tool itself writes are kept, and an empty set is no set.
        let chosen = clean_settings(Some(v));
        if chosen.truthy() {
            d.set(s("set"), chosen);
        } else {
            d.pop(&s("set"));
        }
    }
    if let Some(v) = d.get_str("bench") {
        let ran = clean_bench(Some(v));
        if ran.truthy() {
            d.set(s("bench"), ran);
        } else {
            d.pop(&s("bench"));
        }
    }
    Ok(Some(rec))
}

// ------------------------------------------------------------ the cached copy

fn cache_path(net: &Net) -> PyResult<String> {
    Ok(pp::pjoin(&net.cache_dir()?.to_string_lossy(), CACHE_NAME))
}

/// json.loads(p.read_text(encoding="utf8")) with `except (OSError,
/// ValueError)`: None for what that catches. FIXED (community-fetch): None
/// for RecursionError too (core/ let it out of fetch/cached, both "never
/// raises"), and None for anything that is not a dict - fetch() had no
/// dict check, so a cache holding [1] reached every caller's data.get.
fn read_cache(p: &str) -> PyResult<Option<J>> {
    let Ok(text) = pyos::read_text_py(Path::new(p)) else { return Ok(None) };
    match pyjson::loads_py(&text) {
        Ok(v) if is_dict(&v) => Ok(Some(v)),
        _ => Ok(None),
    }
}

/// cache_path(), or None when the cache folder cannot be made - FIXED
/// (community-fetch): a FILE named cache where the folder goes raised
/// FileExistsError out of fetch()/cached(); advice not had is not shown.
fn cache_path_or_none(net: &Net) -> Option<String> {
    cache_path(net).ok()
}

/// A count out of the published file or a hand-edited copy of it.
/// FIXED (community-counts, the #69 class): a number stays what it is; a
/// string is int() of it, else 0; NaN/Infinity and anything else is 0.
/// core/ added two strings together ("3" + "2"), raised TypeError on a
/// None or a list, and OverflowError/ValueError on Infinity/NaN.
fn cnt(v: &J) -> J {
    match v {
        J::Int(_) | J::Bool(_) => v.clone(),
        J::Float(f) if f.is_finite() => v.clone(),
        J::Str(_) => J::Int(pyops::int_of(v).unwrap_or_else(|_| PyInt::zero())),
        _ => J::Int(PyInt::zero()),
    }
}

fn cget(r: &J, key: &str) -> PyResult<J> {
    let zero = int(0);
    Ok(cnt(get_or(r, key, &zero)?))
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// The published aggregate, cached on disk. {} when it cannot be had. This
/// is advice: advice that fails to download is simply not shown.
pub fn fetch(net: &Net, force: bool) -> PyResult<J> {
    // community-fetch: no cache folder is no cache, the live list is still asked
    let p = cache_path_or_none(net);
    if let (false, Some(p)) = (force, &p) {
        if let Ok(mt) = pyos::mtime(Path::new(p)) {
            if now() - mt < FRESH_SECONDS {
                if let Some(v) = read_cache(p)? {
                    return Ok(v);
                }
            }
        }
    }
    let got = (|| -> PyResult<J> {
        let raw = text::decode_utf8(&net.fetch_text(FEED_URL)?)?;
        let data = pyjson::loads_py(&raw)?;
        if !is_dict(&data) {
            return Err(PyErr::new("ValueError", "not an object"));
        }
        if let Some(p) = &p {
            if pyfs::mkdirs(&pp::parent(p)).is_ok() {
                let _ = pyfs::write_bytes(p, raw.replace('\n', "\r\n").as_bytes());
            }
        }
        Ok(data)
    })();
    match (got, &p) {
        (Ok(d), _) => Ok(d),
        (Err(_), Some(p)) => Ok(read_cache(p)?.unwrap_or_else(|| pyops::EMPTY.clone())),
        (Err(_), None) => Ok(pyops::EMPTY.clone()),
    }
}

static CACHED: Mutex<Option<(i128, J)>> = Mutex::new(None);

/// Forget the parsed copy cached() keeps.
pub fn reset_cached() {
    *CACHED.lock().unwrap() = None;
}

/// The list as it was last fetched, from disk only, {} when there is none.
/// The route recommendation runs on every game entry and may not wait on
/// the network; the parsed file is kept until the file itself changes.
pub fn cached(net: &Net) -> PyResult<J> {
    let Some(p) = cache_path_or_none(net) else { return Ok(pyops::EMPTY.clone()) };
    let Ok(stamp) = pyos::mtime_ns(Path::new(&p)) else { return Ok(pyops::EMPTY.clone()) };
    if let Some((st, d)) = CACHED.lock().unwrap().as_ref() {
        if *st == stamp {
            return Ok(d.clone());
        }
    }
    let Some(data) = read_cache(&p)? else { return Ok(pyops::EMPTY.clone()) };
    let data = if is_dict(&data) { data } else { pyops::EMPTY.clone() };
    *CACHED.lock().unwrap() = Some((stamp, data.clone()));
    Ok(data)
}

// ------------------------------------------------------------------ reading

/// The entry for this game, keyed by executable name.
pub fn for_game<'a>(data: &'a J, game: &Game) -> PyResult<Option<&'a J>> {
    let exe = game.exe_name();
    if exe.is_empty() {
        return Ok(None);
    }
    get(or_empty(get(data, "games")?), &exe.to_lowercase())
}

/// How many shared results this executable has, over every route.
pub fn reports_for(data: &J, exe: Exe) -> PyResult<PyInt> {
    let name = exe.name();
    let entry = if name.is_empty() { None } else { get(or_empty(get(or_empty(Some(data)), "games")?), &name.to_lowercase())? };
    let routes = or_empty(get(or_empty(entry), "routes")?);
    let mut total = PyInt::zero();
    for r in values(routes)? {
        if is_dict(r) {
            total = total.add(&rate(Some(r))?.1);
        }
    }
    Ok(total)
}

/// sorted(..., key=..., reverse=True) over keys that may not compare.
fn sort_desc_by(keys: &[J]) -> PyResult<Vec<usize>> {
    let mut idx: Vec<usize> = (0..keys.len()).collect();
    idx.reverse();
    let mut idx = dlss5_core::py::val::sort_indices(idx, |a, b| cmp(&keys[a], &keys[b], Op::Lt))?;
    idx.reverse();
    Ok(idx)
}

/// Plain lines about what other people found. Empty when there is no
/// finding - a route with three reports behind it gets no sentence.
pub fn advice(entry: Option<&J>, route: &str, driver: &str) -> PyResult<Vec<String>> {
    let Some(entry) = entry.filter(|e| e.truthy()) else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    let routes = or_empty(get(entry, "routes")?);
    let zero = int(0);
    let vals = values(routes)?;
    let total = pyops::sum(
        vals.iter()
            .filter(|r| is_dict(r))
            .map(|r| pyops::add(&cget(r, "worked")?, &cget(r, "failed")?)),
    )?;
    if cmp(&total, &int(MIN_REPORTS), Op::Lt)? {
        return Ok(Vec::new());
    }
    let mut ranked: Vec<(&J, J, J)> = Vec::new();
    let mut keys = Vec::new();
    for (name, r) in items(routes)? {
        if is_dict(r) {
            ranked.push((name, cget(r, "worked")?, cget(r, "failed")?));
        }
    }
    for (_, w, f) in &ranked {
        keys.push(J::List(vec![w.clone(), pyops::neg(f)?]));
    }
    let order = sort_desc_by(&keys)?;
    let best = order.first().map(|&i| (ranked[i].0, &ranked[i].1, &ranked[i].2));
    match best {
        Some((n, w, f)) if w.truthy() => out.push(format!(
            "{} reports for this game. The {} route worked in {} of them{}.",
            ps(&total),
            route_name(&ps(n)),
            ps(w),
            if f.truthy() { format!(" and failed in {}", ps(f)) } else { String::new() }
        )),
        _ => out.push(format!("{} reports for this game, and no route is reported working.", ps(&total))),
    }
    if !route.is_empty() && pyops::has_key(routes, route) {
        let mine = get(routes, route)?.unwrap();
        let (w, f) = (&cget(mine, "worked")?, &cget(mine, "failed")?);
        if f.truthy() && !w.truthy() {
            out.push(format!("The route chosen here ({}) failed in all {} of its reports.", route_name(route), ps(f)));
        } else if let Some((bn, bw, _)) = best {
            let w_or = if w.truthy() { w } else { &zero };
            if ps(bn) != route && cmp(bw, w_or, Op::Gt)? {
                out.push(format!("The route chosen here ({}) worked in {} of its reports.", route_name(route), ps(w)));
            }
        }
    }
    let bad = get(or_empty(get(entry, "drivers")?), driver)?;
    if let Some(bad @ J::Dict(_)) = bad {
        let (w, f) = (&cget(bad, "worked")?, &cget(bad, "failed")?);
        if cmp(f, &int(MIN_REPORTS), Op::Ge)? && cmp(f, &pyops::mul_k(w, 2)?, Op::Gt)? {
            // Say what it is a share of: a driver's own tally can be larger
            // than any one route's.
            let mut allf = PyInt::zero();
            for r in values(routes)? {
                if is_dict(r) {
                    allf = allf.add(&int_or0(&cget(or_empty(Some(r)), "failed")?)?);
                }
            }
            out.push(if cmp(&J::Int(allf.clone()), f, Op::Ge)? {
                format!("{} of the {allf} failures reported here were on driver {driver}.", ps(f))
            } else {
                format!("{} failures reported here were on driver {driver}.", ps(f))
            });
        }
    }
    Ok(out)
}

/// What this game really cost other people, or "": the work area, and the
/// model's milliseconds and the frame rate where the results carried them.
pub fn measured_note(entry: Option<&J>, route: &str) -> PyResult<String> {
    let rows = or_empty(get(or_empty(entry), "measured")?);
    if !is_dict(rows) {
        return Ok(String::new());
    }
    let count = |row: &J| -> PyResult<PyInt> {
        match get(row, "n").ok().flatten() {
            // FIXED (community-counts): Infinity/NaN counts nothing
            Some(J::Float(f)) if is_dict(row) && !f.is_finite() => Ok(PyInt::zero()),
            Some(n @ (J::Int(_) | J::Float(_))) if is_dict(row) => pyops::int_of(n),
            _ => Ok(PyInt::zero()),
        }
    };
    let pick: Option<(String, &J)> = match get(rows, route)? {
        Some(r @ J::Dict(_)) if !route.is_empty() => Some((route.to_string(), r)),
        _ => {
            let mut best: Option<(String, &J, PyInt)> = None;
            let mut cs = Vec::new();
            for (n, r) in items(rows)? {
                if is_dict(r) {
                    cs.push((ps(n), r, count(r)?));
                }
            }
            for (n, r, c) in cs {
                if best.as_ref().is_none_or(|b| c > b.2) {
                    best = Some((n, r, c));
                }
            }
            best.map(|(n, r, _)| (n, r))
        }
    };
    let Some((name, row)) = pick else { return Ok(String::new()) };
    let n = count(row)?;
    let res = get(row, "res")?;
    let res = match res {
        // FIXED (community-counts): a work area of Infinity/NaN is none
        Some(J::Float(f)) if !f.is_finite() => return Ok(String::new()),
        Some(r @ (J::Int(_) | J::Float(_) | J::Bool(_))) if !lt_i(&n, MIN_MEASURED) && r.truthy() => r,
        _ => return Ok(String::new()),
    };
    // `n` counts the results that said which work area they ran at; the
    // cost and the frame rate are medians over whichever carried them.
    let mut line = format!(
        "{n} shared results where this game worked on the {name} route say what they ran at: a {}% work area",
        pyops::int_of(res)?
    );
    let number = |key: &str| -> PyResult<Option<f64>> {
        match get(row, key)? {
            // FIXED (community-counts): NaN/Infinity is no measurement
            Some(J::Float(f)) if *f != 0.0 && f.is_finite() => Ok(Some(*f)),
            Some(J::Int(i)) if !i.is_zero() => Ok(Some(pyops::ifloat(i)?)),
            _ => Ok(None),
        }
    };
    let (ms, fps) = (number("ms")?, number("fps")?);
    if let Some(ms) = ms {
        if name == "feeder" {
            // The feeder logs no model cost: its number is everything that
            // grows with the area, an upper bound on the model's own share.
            line += &format!(". The model and the feed together cost about {} ms a frame there", fixed(ms, 1));
        } else {
            line += &format!(". The model cost about {} ms a frame there", fixed(ms, 1));
        }
    }
    if let Some(fps) = fps {
        line += &format!(", at around {} fps", fixed(fps, 0));
    }
    Ok(line + ".")
}

/// Every game's numbers added up: {"routes", "drivers", "games", "reports"}.
pub fn totals(data: &J) -> PyResult<J> {
    let mut acc: [Vec<(J, PyInt, PyInt)>; 2] = [Vec::new(), Vec::new()];
    let mut games = 0i64;
    for entry in values(or_empty(get(data, "games")?))? {
        if !is_dict(entry) {
            continue;
        }
        games += 1;
        for (k, kind) in ["routes", "drivers"].iter().enumerate() {
            for (name, r) in items(or_empty(get(entry, kind)?))? {
                if !is_dict(r) {
                    continue;
                }
                let pos = match acc[k].iter().position(|(n, _, _)| pyjson::key_eq(n, name)) {
                    Some(p) => p,
                    None => {
                        acc[k].push((name.clone(), PyInt::zero(), PyInt::zero()));
                        acc[k].len() - 1
                    }
                };
                let w = int_or0(&cget(r, "worked")?)?;
                acc[k][pos].1 = acc[k][pos].1.add(&w);
                let f = int_or0(&cget(r, "failed")?)?;
                acc[k][pos].2 = acc[k][pos].2.add(&f);
            }
        }
    }
    let table = |v: &Vec<(J, PyInt, PyInt)>| -> J {
        J::Dict(Dict(
            v.iter().map(|(n, w, f)| (n.clone(), dict(vec![("worked", J::Int(w.clone())), ("failed", J::Int(f.clone()))]))).collect(),
        ))
    };
    let reports = acc[0].iter().fold(PyInt::zero(), |a, (_, w, f)| a.add(&w.add(f)));
    Ok(dict(vec![
        ("routes", table(&acc[0])),
        ("drivers", table(&acc[1])),
        ("games", int(games)),
        ("reports", J::Int(reports)),
    ]))
}

/// (worked, tried) for one {"worked": n, "failed": n} entry.
pub fn rate(counts: Option<&J>) -> PyResult<(PyInt, PyInt)> {
    let c = or_empty(counts);
    let w = int_or0(&cget(c, "worked")?)?;
    let f = int_or0(&cget(c, "failed")?)?;
    let n = w.add(&f);
    Ok((w, n))
}

/// What this driver does across every game, or "", said with its
/// denominator. With a route, the count inside that route; another driver
/// is named only when it is newer, has MIN_DRIVER results there and its
/// range clears this one's - across all routes a rate is mostly route mix.
pub fn driver_note(data: &J, driver: &str, route: &str) -> PyResult<String> {
    if driver.is_empty() {
        return Ok(String::new());
    }
    if !route.is_empty() {
        return driver_in_route(data, driver, route);
    }
    let t = totals(data)?;
    let all = or_empty(get(&t, "drivers")?);
    let (w, n) = rate(get(all, driver)?)?;
    if lt_i(&n, MIN_REPORTS) {
        return Ok(String::new());
    }
    let mut best: Option<(String, PyInt, PyInt, f64)> = None;
    for (d, c) in items(all)? {
        let (bw, bn) = rate(Some(c))?;
        if lt_i(&bn, MIN_REPORTS) {
            continue;
        }
        let key = if bn.is_zero() { 0.0 } else { idiv(&bw, &bn)? };
        if best.as_ref().is_none_or(|b| key > b.3) {
            best = Some((ps(d), bw, bn, key));
        }
    }
    let mut line = format!("On driver {driver}, {w} of {n} shared results worked.");
    if let Some((bd, bw, bn, _)) = best {
        if bd != driver && imul(&bw, &n) > imul(&w, &bn) {
            line += &format!(" The best reported driver is {bd}: {bw} of {bn}.");
        }
    }
    Ok(line)
}

/// How much a rate is worth, given how few results are behind it: the lower
/// end of a 95% Wilson interval. Two of two is a higher rate than nine of
/// twelve and a worse bet.
pub fn confidence(worked: &PyInt, tried: &PyInt) -> PyResult<f64> {
    if tried.cmp_i64(0) != Ordering::Greater {
        return Ok(0.0);
    }
    // a hand-edited file can say 10 of 1, and did
    let mut w = if worked < tried { worked.clone() } else { tried.clone() };
    if w.cmp_i64(0) == Ordering::Less {
        w = PyInt::zero();
    }
    // FIXED (community-counts): a hand-edited count too big for a float is
    // not a count anybody reported, so it is worth nothing (the ceiling is
    // then 1.0, no information either way). core/ raised OverflowError.
    if pyops::ifloat(tried).is_err() || pyops::ifloat(&imul(&imul(&PyInt::from_i64(4), tried), tried)).is_err() {
        return Ok(0.0);
    }
    let z = 1.96f64;
    let phat = idiv(&w, tried)?;
    let tf = || pyops::ifloat(tried);
    let denom = 1.0 + z * z / tf()?;
    let centre = phat + z * z / pyops::ifloat(&imul(&PyInt::from_i64(2), tried))?;
    let four = imul(&imul(&PyInt::from_i64(4), tried), tried);
    let spread = z * (phat * (1.0 - phat) / tf()? + z * z / pyops::ifloat(&four)?).powf(std::hint::black_box(0.5));
    let v = (centre - spread) / denom;
    Ok(if v > 0.0 { v } else { 0.0 })
}

/// The upper end of the same interval: the best this rate could be.
pub fn ceiling(worked: &PyInt, tried: &PyInt) -> PyResult<f64> {
    if tried.cmp_i64(0) != Ordering::Greater {
        return Ok(1.0);
    }
    let mut w = if worked < tried { worked.clone() } else { tried.clone() };
    if w.cmp_i64(0) == Ordering::Less {
        w = PyInt::zero();
    }
    Ok(1.0 - confidence(&tried.sub(&w), tried)?)
}

/// {route: {"worked": n, "failed": n}} for one row of a published table
/// (2.0.6 on); a list published before has none.
pub fn table(data: &J, name: &str, key: &str) -> PyResult<J> {
    let t = get(or_empty(Some(data)), name)?;
    if !t.is_some_and(is_dict) {
        return Ok(pyops::EMPTY.clone());
    }
    let row = get(or_empty(t), key)?;
    match row {
        Some(J::Dict(d)) => Ok(J::Dict(Dict(d.0.iter().filter(|(_, c)| is_dict(c)).cloned().collect()))),
        _ => Ok(pyops::EMPTY.clone()),
    }
}

/// tuple(int(x) for x in str(v).split(".")), () on ValueError
pub fn driver_key(v: &str) -> Vec<PyInt> {
    let mut out = Vec::new();
    for x in v.split('.') {
        match PyInt::parse_str(x) {
            Ok(i) => out.push(i),
            Err(_) => return Vec::new(),
        }
    }
    out
}

/// Python tuple `>` for (float, str, int, int)
fn tuple_gt(a: &(f64, String, PyInt, PyInt), b: &(f64, String, PyInt, PyInt)) -> bool {
    if a.0 != b.0 {
        return a.0 > b.0;
    }
    if a.1 != b.1 {
        return a.1 > b.1;
    }
    if a.2 != b.2 {
        return a.2 > b.2;
    }
    a.3 > b.3
}

/// max() of such tuples: the first of the largest
fn tuple_max(v: Vec<(f64, String, PyInt, PyInt)>) -> Option<(f64, String, PyInt, PyInt)> {
    let mut best: Option<(f64, String, PyInt, PyInt)> = None;
    for x in v {
        if best.as_ref().is_none_or(|b| tuple_gt(&x, b)) {
            best = Some(x);
        }
    }
    best
}

fn driver_in_route(data: &J, driver: &str, route: &str) -> PyResult<String> {
    let t = get(or_empty(Some(data)), "by_driver")?;
    if let Some(table_v @ J::Dict(td)) = t {
        if !td.is_empty() {
            let (w, n) = rate(get(&table(data, "by_driver", driver)?, route)?)?;
            if lt_i(&n, MIN_DRIVER) {
                return Ok(String::new());
            }
            let mut line = format!("Shared results with the {} route on driver {driver}: {w} of {n} worked.", route_name(route));
            let mine = driver_key(driver);
            let mut better = Vec::new();
            for (other, _) in items(table_v)? {
                let o = ps(other);
                if mine.is_empty() || driver_key(&o) <= mine {
                    continue; // never an older driver
                }
                let (w2, n2) = rate(get(&table(data, "by_driver", &o)?, route)?)?;
                if !lt_i(&n2, MIN_DRIVER) && confidence(&w2, &n2)? > ceiling(&w, &n)? {
                    better.push((confidence(&w2, &n2)?, o, w2, n2));
                }
            }
            if let Some((_, other, w2, n2)) = tuple_max(better) {
                line += &format!(" On {other}: {w2} of {n2}.");
            }
            return Ok(line);
        }
    }
    // An older list: the driver across every route, with no comparison.
    let tt = totals(data)?;
    let (w, n) = rate(get(or_empty(get(&tt, "drivers")?), driver)?)?;
    if lt_i(&n, MIN_DRIVER) {
        return Ok(String::new());
    }
    Ok(format!("On driver {driver}, {w} of {n} shared results worked (all routes)."))
}

/// {route: counts} for a class of games (game_class), or {}.
pub fn class_counts(data: &J, klass: &str) -> PyResult<J> {
    if klass.is_empty() {
        return Ok(pyops::EMPTY.clone());
    }
    table(data, "by_class", klass)
}

/// (route, why) when the shared results for games like this one clearly
/// favour another offered route over `current`: MIN_CLASS results on both
/// and the other's lowest plausible rate above this one's highest (95%
/// Wilson, both ends). Two overlapping ranges are not a finding.
pub fn class_pick(data: &J, klass: &str, offer: Option<&[String]>, current: &str) -> PyResult<(String, String)> {
    let rows = class_counts(data, klass)?;
    let (w, n) = rate(get(&rows, current)?)?;
    if !rows.truthy() || lt_i(&n, MIN_CLASS) {
        return Ok((String::new(), String::new()));
    }
    let mut best: Option<(f64, String, PyInt, PyInt)> = None;
    for name in offer.unwrap_or(&[]) {
        if name == current {
            continue;
        }
        let (w2, n2) = rate(get(&rows, name)?)?;
        if !lt_i(&n2, MIN_CLASS) && confidence(&w2, &n2)? > ceiling(&w, &n)? {
            let c = confidence(&w2, &n2)?;
            if best.as_ref().is_none_or(|b| c > b.0) {
                best = Some((c, name.clone(), w2, n2));
            }
        }
    }
    let Some((_, name, w2, n2)) = best else { return Ok((String::new(), String::new())) };
    let why = format!(
        "Shared results for {}: the {} route worked in {w2} of {n2}, the {} route in {w} of {n}.",
        class_words(klass),
        route_name(&name),
        route_name(current)
    );
    Ok((name, why))
}

/// 'DX12/dlss' -> 'DirectX 12 games with their own DLSS'.
pub fn class_words(klass: &str) -> String {
    let (api, up) = match klass.split_once('/') {
        Some((a, u)) => (a, u),
        None => (klass, ""),
    };
    let tail = match up {
        "dlss" => " with their own DLSS",
        "fsr" => " with FSR and no DLSS",
        "xess" => " with XeSS and no DLSS",
        "none" => " with no DLSS, FSR or XeSS",
        _ => "",
    };
    let name = match api.to_uppercase().as_str() {
        "DX8" => "DirectX 8".to_string(),
        "DX9" => "DirectX 9".into(),
        "DX10" => "DirectX 10".into(),
        "DX11" => "DirectX 11".into(),
        "DX12" => "DirectX 12".into(),
        "VULKAN" => "Vulkan".into(),
        "OPENGL" => "OpenGL".into(),
        "UNKNOWN" => "unread-API".into(),
        _ => api.to_string(),
    };
    format!("{name} games{tail}")
}

/// The counts for this route in this class of games, with the offered
/// route that did best beside it, or "". Said, never acted on.
pub fn class_line(data: &J, klass: &str, route: &str, offer: Option<&[String]>) -> PyResult<String> {
    let rows = class_counts(data, klass)?;
    let (w, n) = rate(get(&rows, route)?)?;
    if lt_i(&n, MIN_REPORTS) {
        return Ok(String::new());
    }
    let mut line = format!("Shared results for {}: the {} route worked in {w} of {n}.", class_words(klass), route_name(route));
    let mut others = Vec::new();
    for o in offer.unwrap_or(&[]) {
        if o == route || lt_i(&rate(get(&rows, o)?)?.1, MIN_REPORTS) {
            continue;
        }
        let (w2, n2) = rate(get(&rows, o)?)?;
        let c = confidence(&w2, &n2)?;
        let (w2, n2) = rate(get(&rows, o)?)?;
        others.push((c, o.clone(), w2, n2));
    }
    if let Some((_, o, w2, n2)) = tuple_max(others) {
        line += &format!(" The {} route: {w2} of {n2}.", route_name(&o));
    }
    Ok(line)
}

/// `offer`, ordered by what other people's results say, best first, each
/// with the counts that put it there ("" for a route nobody has reported):
/// this game first, then that route in games like this one (or every game),
/// then the order offered. It never drops a route and never adds one.
///
/// With the person's `driver`, a route whose results ON THAT DRIVER are
/// clearly worse than its results everywhere (driver_bad) drops below the
/// routes that are not, and stays above the untried ones: 616.64 ran the
/// feeder in 4 of 18, against 103 of 197 across all drivers, and that one
/// finding was a sentence the autopilot never acted on.
pub fn rank_routes(data: &J, game: &Game, offer: Option<&[String]>, klass: &str, driver: &str) -> PyResult<Vec<(String, String)>> {
    let entry = or_empty(for_game(data, game)?);
    let here = or_empty(get(entry, "routes")?);
    let t = totals(data)?;
    let mut everywhere = or_empty(get(or_empty(Some(&t)), "routes")?).clone();
    let alike = class_counts(data, klass)?;
    let offer = offer.unwrap_or(&[]);
    // One yardstick for every route: half class, half every game would put
    // a route's DX12-with-DLSS rate against another's over every kind.
    let mut any = false;
    for o in offer {
        if !lt_i(&rate(get(&alike, o)?)?.1, MIN_REPORTS) {
            any = true;
            break;
        }
    }
    let place = if any {
        everywhere = alike;
        format!("in {}", class_words(klass))
    } else {
        "across every game shared".to_string()
    };
    let mut scored: Vec<(i64, f64, PyInt, usize, String, String)> = Vec::new();
    for (i, name) in offer.iter().enumerate() {
        let (w, n) = rate(get(here, name)?)?;
        let (w2, n2) = rate(get(&everywhere, name)?)?;
        let row = if !w.is_zero() {
            // somebody got THIS game going
            (4, confidence(&w, &n)?, n.clone(), format!("{w} of {n} in this game"))
        } else if !w2.is_zero() && !lt_i(&n2, MIN_REPORTS) {
            let why = format!("{w2} of {n2} {place}");
            let bad = driver_bad(data, driver, name)?;
            if bad.is_empty() {
                (3, confidence(&w2, &n2)?, n2.clone(), why)
            } else {
                (2, confidence(&w2, &n2)?, n2.clone(), format!("{why}; {bad}"))
            }
        } else if !n.is_zero() {
            // tried here and never once worked: below a route nobody has
            // tried, or with three attempts the untried one is never reached
            (0, 0.0, n.neg(), format!("0 of {n} in this game"))
        } else {
            (1, 0.0, PyInt::zero(), String::new())
        };
        scored.push((row.0, row.1, row.2, i, name.clone(), row.3));
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal))
            .then(b.2.cmp(&a.2))
            .then(a.3.cmp(&b.3))
    });
    Ok(scored.into_iter().map(|x| (x.4, x.5)).collect())
}

/// 'on driver X: w of n' when this route's shared results on `driver` are
/// clearly below its results on every driver, else "". Clearly: MIN_DRIVER
/// results on that driver, and the highest rate they allow is below the
/// lowest rate the route's whole record allows (95% Wilson, both ends).
pub fn driver_bad(data: &J, driver: &str, route: &str) -> PyResult<String> {
    if driver.is_empty() || route.is_empty() {
        return Ok(String::new());
    }
    let (w, n) = rate(get(&table(data, "by_driver", driver)?, route)?)?;
    if lt_i(&n, MIN_DRIVER) {
        return Ok(String::new());
    }
    let t = totals(data)?;
    let (w2, n2) = rate(get(or_empty(get(or_empty(Some(&t)), "routes")?), route)?)?;
    if lt_i(&n2, MIN_REPORTS) || ceiling(&w, &n)? >= confidence(&w2, &n2)? {
        return Ok(String::new());
    }
    Ok(format!("on driver {driver}: {w} of {n}"))
}

/// One sentence naming the route to try next, or "". Nobody was ever told
/// to try the second one, so the data that would prove a route worth
/// recommending could not come into being.
pub fn next_route(data: &J, game: &Game, tried: &str, offer: Option<&[String]>, klass: &str) -> PyResult<String> {
    if tried.is_empty() {
        return Ok(String::new());
    }
    let allowed: Vec<&String> = offer.unwrap_or(&[]).iter().filter(|r| !r.is_empty()).collect();
    let ok = |n: &str| allowed.is_empty() || allowed.iter().any(|a| a.as_str() == n);
    let entry = for_game(data, game)?;
    let routes = or_empty(get(or_empty(entry), "routes")?);
    // This game first: a route that worked HERE beats any general rate.
    let mut here: Vec<(String, PyInt, PyInt)> = Vec::new();
    for (n, r) in items(routes)? {
        let n = ps(n);
        if n == tried || rate(Some(r))?.0.is_zero() || !ok(&n) {
            continue;
        }
        let (w, t) = rate(Some(r))?;
        here.push((n, w, t));
    }
    if !here.is_empty() {
        let mut keyed = Vec::new();
        for x in here {
            let k = if x.2.is_zero() { 0.0 } else { idiv(&x.1, &x.2)? };
            keyed.push((x, k));
        }
        keyed.sort_by(|a, b| b.0 .1.cmp(&a.0 .1).then(b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal)));
        let (n, w, t) = &keyed[0].0;
        return Ok(format!(
            "In this game the {} route is reported working by {w} of {t}. Try that next - pick it in the route dropdown and install again.",
            route_name(n)
        ));
    }
    // Otherwise games like this one when enough of them are in the list
    // (rank_routes reads the same table), else the whole set.
    let tt = totals(data)?;
    let mut all = or_empty(get(&tt, "routes")?).clone();
    let mut place = "Across every game shared".to_string();
    let alike = class_counts(data, klass)?;
    let mut any = false;
    for (n, c) in items(&alike)? {
        let n = ps(n);
        if n != tried && ok(&n) && !lt_i(&rate(Some(c))?.1, MIN_REPORTS) {
            any = true;
            break;
        }
    }
    if any {
        all = alike;
        place = format!("Across {}", class_words(klass));
    }
    let (mine_w, mine_n) = rate(get(&all, tried)?)?;
    let mut ranked: Vec<((String, PyInt, PyInt), f64)> = Vec::new();
    for (n, c) in items(&all)? {
        let n = ps(n);
        if n == tried || lt_i(&rate(Some(c))?.1, MIN_REPORTS) || !ok(&n) {
            continue;
        }
        let (w, t) = rate(Some(c))?;
        let k = if t.is_zero() { 0.0 } else { idiv(&w, &t)? };
        ranked.push(((n, w, t), k));
    }
    if ranked.is_empty() {
        return Ok(String::new());
    }
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
    let (n, w, t) = &ranked[0].0;
    if !mine_n.is_zero() && imul(w, &mine_n) <= imul(&mine_w, t) {
        return Ok(String::new()); // nothing on offer does better
    }
    Ok(format!(
        "Nobody has reported this game yet. {place}, the {} route worked in {w} of {t} tries{} - it is the next one to try.",
        route_name(n),
        if mine_n.is_zero() { String::new() } else { format!(", against {mine_w} of {mine_n} for {}", route_name(tried)) }
    ))
}

/// urllib.parse.quote(s): UTF-8, then %XX for all but letters, digits, _.-~/
fn quote(s: &str) -> PyResult<String> {
    if s.chars().any(pyjson::is_surrogate_char) {
        return Err(PyErr::new("UnicodeEncodeError", "surrogates not allowed"));
    }
    Ok(text::quote_from_bytes(s.as_bytes()))
}

/// A pre-filled issue that carries the record. Nothing is posted by the
/// tool itself - the person reads it in their browser and decides.
pub fn issue_url(rec: &J, note: &str) -> PyResult<String> {
    let g = |k: &str| -> PyResult<J> { Ok(get(rec, k)?.cloned().unwrap_or(J::Null)) };
    let or = |a: J, b: J| if a.truthy() { a } else { b };
    let result = g("result")?;
    let verb = if pyjson::py_eq(&result, &s("worked")) { "worked" } else { "did not work" };
    let title = format!("result: {} - {verb}", ps(&or(or(g("game")?, g("exe")?), s("?"))));
    let by = g("by")?;
    let up = g("up")?;
    if !pyjson::hashable(&up) {
        return Err(PyErr::new("TypeError", format!("unhashable type: '{}'", up.type_name())));
    }
    let ships = match &up {
        J::Str(u) if u == "dlss" => "- the game ships: DLSS\n",
        J::Str(u) if u == "fsr" => "- the game ships: FSR, no DLSS\n",
        J::Str(u) if u == "xess" => "- the game ships: XeSS, no DLSS\n",
        J::Str(u) if u == "none" => "- the game ships: no DLSS, FSR or XeSS\n",
        _ => "",
    };
    let dash = |v: J| ps(&or(v, s("-")));
    let note = strip(note);
    let mut body = format!("**{}** {verb} on the `{}` route.\n\n", ps(&or(g("game")?, g("exe")?)), ps(&g("route")?));
    if !note.is_empty() {
        body += &format!("{note}\n\n");
    }
    if pyjson::py_eq(&by, &s("person")) {
        body += "The tool could not see this from the logs; the person who played it said so.\n\n";
    }
    if pyjson::py_eq(&by, &s("crash")) {
        body += "Windows recorded the game crashing in this session.\n\n";
    }
    body += &format!("- api: {}\n", dash(g("api")?));
    body += ships;
    body += &format!("- build: {}\n", dash(g("build")?));
    body += &format!("- gpu: {} ({}), driver {}\n", dash(g("gpu")?), dash(g("sm")?), dash(g("driver")?));
    body += &format!("- tool: {}\n", dash(g("tool")?));
    if g("res")?.truthy() {
        body += &format!("- measured: {}% work area", ps(&g("res")?));
        if g("ms")?.truthy() {
            if pyjson::py_eq(&g("route")?, &s("feeder")) {
                body += &format!(", {} ms a frame for the model and feed together", ps(&g("ms")?));
            } else {
                body += &format!(", {} ms of model a frame", ps(&g("ms")?));
            }
        }
        if g("fps")?.truthy() {
            body += &format!(", {} fps", ps(&g("fps")?));
        }
        body += "\n";
    }
    let bw = bench_words(get(rec, "bench")?);
    if !bw.is_empty() {
        body += &format!("- benchmark: {bw}\n");
    }
    body += "\nThe block below is what the compatibility list reads. Once a game has five results, the next person with it is told which route worked most often on it; three results on the same route that worked and carried a measurement tell them what those sessions ran at, and three that worked with the same settings offer those settings to them. Delete it if you would rather not share it - the rest of the report still stands.";
    body += &block(rec)?;
    Ok(format!(
        "https://github.com/{}/issues/new?labels=result&title={}&body={}",
        dlss5_update::REPO,
        quote(&title)?,
        quote(&body)?
    ))
}

// ------------------------------------------------------- what worked, set how

/// The most common settings among `sets`: {"n", "of", "set"}, or {} when
/// none said any. A tie goes to the combination that sorts first, so a
/// rebuild publishes the same row.
pub fn settings_row(sets: Option<&J>) -> PyResult<J> {
    let mut tally: std::collections::BTreeMap<String, (i64, J)> = std::collections::BTreeMap::new();
    if let Some(J::List(l)) = sets {
        for raw in l {
            let c = clean_settings(Some(raw));
            if !c.truthy() {
                continue;
            }
            let key = dumps_compact_sorted(&c)?;
            tally.entry(key).or_insert((0, c)).0 += 1;
        }
    }
    if tally.is_empty() {
        return Ok(J::Dict(Dict::new()));
    }
    let of: i64 = tally.values().map(|x| x.0).sum();
    let mut best: Option<&(i64, J)> = None;
    for v in tally.values() {
        if best.is_none_or(|b| v.0 > b.0) {
            best = Some(v);
        }
    }
    let (n, set) = best.unwrap();
    Ok(dict(vec![("n", int(*n)), ("of", int(of)), ("set", set.clone())]))
}

/// (settings, agreeing, of) - the settings MIN_SETTINGS or more people's
/// working results on `route` in this game agree on, for "apply what
/// worked (N of M)"; ({}, 0, 0) when there is no such finding. Never fails:
/// the published file is a download.
pub fn worked_settings(data: &J, game: &Game, route: &str) -> (J, PyInt, PyInt) {
    let none = || (J::Dict(Dict::new()), PyInt::zero(), PyInt::zero());
    let exe = game.exe_name();
    let entry = if exe.is_empty() { None } else { dget(data, "games").and_then(|g| dget(g, &exe.to_lowercase())) };
    let Some(row @ J::Dict(_)) = entry.and_then(|e| dget(e, "settings")).and_then(|r| dget(r, route)) else {
        return none();
    };
    let c = clean_settings(dget(row, "set"));
    let n = small(dget(row, "n"), 0, 1_000_000_000);
    let of = small(dget(row, "of"), 0, 1_000_000_000);
    match (n, of) {
        (Some(n), Some(of)) if c.truthy() && n.cmp(&of) != Ordering::Greater && !lt_i(&n, MIN_SETTINGS) => (c, n, of),
        _ => none(),
    }
}

/// The routes in `offer` nobody has shared a result for in this game, in
/// rank_routes() order, each once. A route in NEVER_AUTO is never in it:
/// this is the list a stuck game is walked through.
pub fn untried_routes(data: &J, game: &Game, offer: Option<&[String]>, klass: &str, driver: &str) -> PyResult<Vec<String>> {
    let ranked = rank_routes(data, game, offer, klass, driver)?;
    let here = or_empty(get(or_empty(for_game(data, game)?), "routes")?);
    let mut out: Vec<String> = Vec::new();
    for (name, _why) in ranked {
        if !name.is_empty() && !out.contains(&name) && !crate::NEVER_AUTO.contains(&name.as_str()) && rate(get(here, &name)?)?.1.is_zero() {
            out.push(name);
        }
    }
    Ok(out)
}

/// "Nobody has shared a result for <route> in this game yet." - said only
/// when every route reported for this game failed and `route` has no
/// result here; "" otherwise.
pub fn untried_note(data: &J, game: &Game, route: &str) -> PyResult<String> {
    if route.is_empty() {
        return Ok(String::new());
    }
    let here = or_empty(get(or_empty(for_game(data, game)?), "routes")?);
    let mut tried = Vec::new();
    for c in values(here)? {
        if is_dict(c) {
            tried.push(rate(Some(c))?);
        }
    }
    if !tried.iter().any(|(_, n)| !n.is_zero()) || tried.iter().any(|(w, _)| !w.is_zero()) {
        return Ok(String::new());
    }
    if !rate(get(here, route)?)?.1.is_zero() {
        return Ok(String::new());
    }
    Ok(format!("Nobody has shared a result for {} in this game yet.", route_name(route)))
}
