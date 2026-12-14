//! Writing dlss5-feed.cfg (and dlss5-bridge.cfg). Port of core/feedcfg.py.
//!
//! The add-on creates this file itself, but writing it up front means the
//! first launch already uses the right settings. Keys were verified against
//! the dlss5-feed.addon64 binary and the DLSS5-Feeder documentation.
//!
//! The feeder path is always DLAA: it sees the finished full-resolution
//! frame at the end of the ReShade chain, so there is no low-resolution
//! source to upscale from. The real performance knob is work_resolution.
//!
//! Settings are JSON values read the way Python reads a dict of them;
//! an exception Python would raise comes back as Err(class name).


use std::path::{Path, PathBuf};

use dlss5_core::py::os::{self as pyos, WriteErr};
use dlss5_core::py::val as pyval;
use serde_json::{json, Value};

pub const NAME: &str = "dlss5-feed.cfg";

type R<T> = Result<T, &'static str>;

// DLSS preset hint. Per the DLSS5-Feeder troubleshooting table: if you see
// warping around flames or transparent objects, try 5 or 6 (the older CNN).
pub const PRESETS: &[(i64, &str)] = &[
    // Feeder 2.0.0: "preset=0 now means DLSS preset L" (it was the DLL's own
    // pick, K, before). The number written is the same either way.
    (0, "Default (preset L from feeder 2.0.0, K before)"),
    (5, "Preset E - legacy CNN (helps with flame/transparency warping)"),
    (6, "Preset F - legacy CNN"),
    (10, "Preset J - transformer"),
    (11, "Preset K - transformer"),
    (12, "Preset L - 2nd-gen transformer"),
    (13, "Preset M - 2nd-gen transformer"),
];

pub const HDR: &[(i64, &str)] = &[(-1, "Auto"), (0, "Force SDR"), (1, "Force HDR")];
pub const DEPTH: &[(i64, &str)] = &[(-1, "Follow ReShade"), (0, "Force non-inverted"), (1, "Force inverted")];
pub const MODE: &[(i64, &str)] = &[(2, "Full DLSS (normal)"), (1, "Transport test only"), (0, "Off")];

/// TABLE.get(n) for an integer given as its decimal text.
fn lookup(table: &[(i64, &'static str)], n: &str) -> Option<&'static str> {
    table.iter().find(|(k, _)| k.to_string() == n).map(|(_, v)| *v)
}

/// The ordered dict the module builds: Python keys (str, or whatever a list
/// of pairs handed dict.update) to values.
pub type Dict = Vec<(Value, Value)>;

pub fn defaults() -> Dict {
    [
        ("enabled", json!(1)),
        ("mode", json!(2)),
        ("hdr", json!(-1)),
        ("depth_inverted", json!(-1)),
        ("flags", json!(-1)),
        ("reset_every", json!(0)),
        ("warmup_rebuild", json!(180)),
        ("rebuild", json!(0)),
        ("log_frames", json!(3)),
        ("create_delay", json!(60)),
        ("preset", json!(0)),
        ("work_resolution", json!(100)),
        ("mv_scale_x", json!(1.0)),
        ("mv_scale_y", json!(1.0)),
    ]
    .into_iter()
    .map(|(k, v)| (Value::String(k.into()), v))
    .collect()
}

fn num_key(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// Python dict-key equality: 1 == 1.0 == True, a str only equals a str.
fn key_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Null, Value::Null) => true,
        _ => match (num_key(a), num_key(b)) {
            (Some(x), Some(y)) => x == y,
            _ => false,
        },
    }
}

fn set(d: &mut Dict, k: Value, v: Value) {
    match d.iter_mut().find(|(x, _)| key_eq(x, &k)) {
        Some(slot) => slot.1 = v,
        None => d.push((k, v)),
    }
}

/// dict.update(other) for a truthy JSON value: a mapping, or an iterable of
/// two-item iterables.
fn update(d: &mut Dict, other: &Value) -> R<()> {
    match other {
        Value::Object(o) => {
            for (k, v) in o {
                set(d, Value::String(k.clone()), v.clone());
            }
            Ok(())
        }
        Value::String(_) => Err("ValueError"), // every element is one character
        Value::Array(items) => {
            for it in items {
                let pair: Vec<Value> = match it {
                    Value::Array(a) => a.clone(),
                    Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
                    Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
                    _ => return Err("TypeError"),
                };
                if pair.len() != 2 {
                    return Err("ValueError");
                }
                if matches!(pair[0], Value::Array(_) | Value::Object(_)) {
                    return Err("TypeError"); // unhashable
                }
                set(d, pair[0].clone(), pair[1].clone());
            }
            Ok(())
        }
        _ => Err("TypeError"),
    }
}

fn get<'a>(d: &'a Dict, k: &str) -> Option<&'a Value> {
    d.iter().find(|(x, _)| x.as_str() == Some(k)).map(|(_, v)| v)
}

/// A number out of a config value, whatever locale wrote it.
///
/// This file is written by the add-on as well as by us, and the add-on is
/// C++: its printf follows whatever locale the host process has set. A game
/// or emulator that calls setlocale - PCSX2 does, through Qt - makes it
/// write `mv_scale_x=1,000`, and reading that back with float() raised
/// ValueError out of the middle of an install, so nothing was installed at
/// all (issue #69). A comma where a full stop belongs is not a reason to
/// fail an install.
pub fn number(v: &Value, fallback: f64) -> f64 {
    if let Some(x) = num_key(v) {
        return x;
    }
    let s = pyval::str_of(v);
    let s = dlss5_core::py::strip(&s);
    pyval::parse_float(s).or_else(|| pyval::parse_float(&s.replace(',', "."))).unwrap_or(fallback)
}

/// The cfg's text, None on OSError. FIXED (feedcfg-bom): a UTF-8 BOM is
/// dropped and a UTF-16 file decoded as UTF-16 (core/ reads both as UTF-8:
/// the first key kept the BOM, so that setting was lost and a BOM landed
/// mid-file, and a UTF-16 cfg came back as keys full of NULs).
fn read_text(path: &Path) -> Option<String> {
    let b = std::fs::read(path).ok()?;
    Some(dlss5_core::py::text::fold_newlines(&dlss5_core::fixes::decode_text(&b)))
}

pub fn read(path: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let Some(text) = read_text(path) else { return out };
    for line in dlss5_core::py::splitlines(&text) {
        let line = dlss5_core::py::strip(line);
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') || !line.contains('=') {
            continue;
        }
        let (k, v) = line.split_once('=').unwrap_or((line, ""));
        let (k, v) = (dlss5_core::py::strip(k).to_string(), dlss5_core::py::strip(v).to_string());
        match out.iter_mut().find(|(x, _)| *x == k) {
            Some(slot) => slot.1 = v,
            None => out.push((k, v)),
        }
    }
    out
}

/// Path.write_text(text, encoding="utf8"): "\n" goes out as "\r\n", and
/// the C runtime's CREATE_ALWAYS refuses an existing hidden or system file
/// with access denied, where Rust's File::create would write it.
///
/// FIXED (feedcfg-hidden): an existing hidden or system cfg is written with
/// those bits lifted and put back; core/ raised PermissionError.
fn write_text(p: &Path, text: &str) -> R<()> {
    dlss5_core::fixes::lift_hidden(p, || pyos::write_text(p, text)).map_err(|e| match e {
        WriteErr::Os(e) => pyos::io_class(&e),
        WriteErr::Encode => "UnicodeEncodeError",
    })
}

/// Create/update dlss5-feed.cfg, preserving keys we do not manage.
pub fn write(dir: &Path, settings: Option<&Value>, host_window: Option<&Value>) -> R<PathBuf> {
    let p = dir.join(NAME);
    let mut cur = defaults();
    for (k, v) in read(&p) {
        set(&mut cur, Value::String(k), Value::String(v)); // the user's existing values
    }
    if let Some(s) = settings.filter(|s| pyval::truthy(s)) {
        update(&mut cur, s)?;
    }
    if let Some(h) = host_window.filter(|h| !h.is_null()) {
        set(&mut cur, json!("host_window"), json!(if pyval::truthy(h) { 1 } else { 0 }));
    }
    let base = defaults();
    let mut lines = Vec::new();
    for (k, v) in &cur {
        let mv = pyval::is_float(v) || {
            let Some(ks) = k.as_str() else { return Err("AttributeError") };
            ks.starts_with("mv_scale")
        };
        if mv {
            let b = k
                .as_str()
                .and_then(|ks| get(&base, ks))
                .filter(|b| pyval::truthy(b))
                .map(|b| number(b, 0.0))
                .unwrap_or(0.0);
            lines.push(format!("{}={}", one_line(&pyval::str_of(k)), pyval::fixed(number(v, b), 3)));
        } else {
            lines.push(format!("{}={}", one_line(&pyval::str_of(k)), one_line(&pyval::str_of(v))));
        }
    }
    write_text(&p, &(lines.join("\n") + "\n"))?;
    Ok(p)
}

/// FIXED (feedcfg-newline): a key or value holding a line break is written
/// with spaces instead; core/ wrote it as extra `key=value` lines.
fn one_line(s: &str) -> String {
    dlss5_core::fixes::one_line(s)
}

/// number() for describe(). FIXED (feedcfg-inf, #69's class): a value the
/// add-on wrote back as inf/nan/1e400 is read as the fallback; core/'s
/// int() raised OverflowError/ValueError out of the install.
fn finite(v: &Value, fallback: f64) -> f64 {
    let x = number(v, fallback);
    if x.is_finite() { x } else { fallback }
}

fn whole(v: &Value, fallback: f64) -> R<String> {
    pyval::int_of_float(finite(v, fallback))
}

fn sget<'a>(s: &'a serde_json::Map<String, Value>, k: &str, default: &'a Value) -> &'a Value {
    s.get(k).unwrap_or(default)
}

/// Human-readable summary lines for the log.
pub fn describe(settings: &Value) -> R<Vec<String>> {
    let Some(s) = settings.as_object() else { return Err("AttributeError") };
    let mut out = Vec::new();
    // Every value here can have come back out of the .cfg the add-on writes,
    // so none of them is trusted to be a number this locale can parse (#69).
    let wr = whole(sget(s, "work_resolution", &json!(100)), 100.0)?;
    if wr != "100" {
        out.push(format!(
            "work_resolution={wr}% (smaller neural work area - higher fps, slightly less detail)"
        ));
    }
    let pr = whole(sget(s, "preset", &json!(0)), 0.0)?;
    if pr != "0" {
        out.push(format!("preset={pr} ({})", lookup(PRESETS, &pr).unwrap_or("?")));
    }
    let hd = whole(sget(s, "hdr", &json!(-1)), -1.0)?;
    if hd != "-1" {
        out.push(format!("hdr={hd} ({})", lookup(HDR, &hd).unwrap_or("None")));
    }
    let di = whole(sget(s, "depth_inverted", &json!(-1)), -1.0)?;
    if di != "-1" {
        out.push(format!("depth_inverted={di} ({})", lookup(DEPTH, &di).unwrap_or("None")));
    }
    for ax in ["x", "y"] {
        let v = finite(sget(s, &format!("mv_scale_{ax}"), &json!(1.0)), 1.0);
        if (v - 1.0).abs() > 1e-6 {
            out.push(format!("mv_scale_{ax}={}", pyval::fixed(v, 3)));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- bridge cfg

pub const BRIDGE_NAME: &str = "dlss5-bridge.cfg";

// The bridge's own cost knobs. Its synthetic contract runs the NVIDIA
// driver's hardware optical flow engine instead of a ReShade shader.
pub const OFA_GRID: &[(i64, &str)] = &[
    (2, "2 - default, balanced"),
    (4, "4 - coarser grid, cheapest"),
    (1, "1 - finest grid, most expensive"),
    (0, "0 - optical flow off (no motion vectors)"),
];
pub const OFA_PERF: &[(i64, &str)] =
    &[(20, "fast - default"), (10, "medium"), (5, "slow - best quality, most expensive")];

/// Sensible starting point.
///
/// A game with no DLSS of its own needs the substitute contract, and the
/// bridge's own README (1.4.12) is plain that `synth=1` is what allows it -
/// `synth_after` is only the delay before it is built. Writing synth_after
/// alone installed a bridge that waited for a contract it was never allowed
/// to build. Said either way: a folder first installed as a game without
/// DLSS keeps its synth through a later install that found the game's DLSS.
pub fn bridge_defaults(native_dlss: bool) -> Value {
    if native_dlss {
        return json!({"vk_mirror": 1, "synth": 0, "synth_after": 0});
    }
    json!({"vk_mirror": 1, "synth": 1, "synth_after": 3})
}

// From 1.4.0 the bridge replaces, at attach and before reading it, any
// settings file whose first line is not "# dlss5-bridge <its own version>"
// or "# dlss5-bridge keep" - with its built-in defaults, synth_after=0 among
// them (#127). "keep" is the bridge's own way of saying the file is meant
// to outlive a version.
pub const BRIDGE_STAMP: &str = "# dlss5-bridge keep";
// What survives from a file the bridge wrote itself: the choices a person
// makes in its panel or by hand, carried only when they differ from the
// bridge's own default - a default carried under "keep" is a default frozen.
pub const BRIDGE_CARRY: &[(&str, &str)] = &[
    ("ofa_grid", "2"),
    ("ofa_perf", "20"),
    ("mv_sign_x", "0"),
    ("mv_sign_y", "0"),
    ("source", "auto"),
    ("synth", "0"),
    // set by hand, and the bridge's README names unwrap=2 as the value to
    // try when a session that should work does not
    ("unwrap", "1"),
    ("vk_sync", "0"),
    ("vk_present", "0"),
];

/// A panel value that is not the bridge's default.
fn chosen(k: &str, v: &str) -> bool {
    let Some((_, base)) = BRIDGE_CARRY.iter().find(|(x, _)| *x == k) else { return false };
    if k == "source" {
        return dlss5_core::py::strip(v).to_lowercase() != *base;
    }
    let b = pyval::parse_float(base).unwrap_or(0.0);
    number(&Value::String(v.into()), b) != b
}

/// Create dlss5-bridge.cfg, preserving anything already in it.
pub fn write_bridge(dir: &Path, settings: Option<&Value>) -> R<PathBuf> {
    let p = dir.join(BRIDGE_NAME);
    let mut old = read(&p);
    let first = read_text(&p)
        .map(|t| dlss5_core::py::strip(t.split('\n').next().unwrap_or("")).to_string())
        .unwrap_or_default();
    if first.starts_with("# dlss5-bridge ") && first != BRIDGE_STAMP {
        old.retain(|(k, v)| chosen(k, v));
    }
    let mut cur: Dict = old.into_iter().map(|(k, v)| (Value::String(k), Value::String(v))).collect();
    if let Some(s) = settings.filter(|s| pyval::truthy(s)) {
        update(&mut cur, s)?;
    }
    let body: Vec<String> = cur
        .iter()
        .map(|(k, v)| format!("{}={}", one_line(&pyval::str_of(k)), one_line(&pyval::str_of(v))))
        .collect();
    let text = format!(
        "{BRIDGE_STAMP}\n# written by dlss5-autopilot; the line above keeps it across bridge versions\n{}\n",
        body.join("\n")
    );
    write_text(&p, &text)?;
    Ok(p)
}

pub fn describe_bridge(settings: &Value) -> R<Vec<String>> {
    let Some(s) = settings.as_object() else { return Err("AttributeError") };
    let mut out = Vec::new();
    if whole(sget(s, "synth", &json!(0)), 0.0)? != "0" {
        out.push(format!(
            "synth=1, synth_after={} (substitute contract on - the game has no DLSS of its own)",
            pyval::str_of(sget(s, "synth_after", &json!(0)))
        ));
    }
    for (key, base, table) in [("ofa_grid", 2.0, OFA_GRID), ("ofa_perf", 20.0, OFA_PERF)] {
        let g = s.get(key).unwrap_or(&Value::Null);
        if g.is_null() {
            continue;
        }
        let n = whole(g, base)?;
        if n != format!("{base:.0}") {
            out.push(format!("{key}={} ({})", pyval::str_of(g), lookup(table, &n).unwrap_or("?")));
        }
    }
    Ok(out)
}
