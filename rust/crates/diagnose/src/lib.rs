//! core/diagnose (everything but model.py, which is dlss5-diagnose-model):
//! read the logs a game left behind and say what happened.
//!
//! ```text
//! layer     whether ReShade reaches the game as a Vulkan layer
//! evidence  what the folder, the logs and the process say
//! process   what the game's process had in it: ours, and whose else
//! helper    the 64-bit helper a 32-bit game's feed hands frames to
//! live      the bridge's own log, tied to ReShade's session
//! routes    one reader per route
//! body      the text of a bug report
//! chain     analyse(), and the order it reads things in
//! ```
//!
//! What the Python reads from the MACHINE (the standalone log's path, the
//! Vulkan layer registry, the driver, the watcher's record, how Windows
//! starts the exe, the installs list, the event log, the clock) goes
//! through `Machine`, so the replay and the probe can answer it from a
//! report instead of from this PC - the same seams the replay tools patch
//! on the Python side.
#![allow(clippy::result_large_err, clippy::too_many_arguments)]

pub mod body;
pub mod chain;
pub mod evidence;
mod evidence2;
pub mod helper;
pub mod layer;
pub mod live;
pub mod process;
pub mod routes;

pub use dlss5_diagnose_model as model;

use std::path::PathBuf;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{Dict, J};
use dlss5_core::py::{self, path as pp};
use serde_json::Value;

pub use model::{Finding, Report, BAD, INFO, OK, WARN};

/// What the diagnosis asks the machine for.
pub trait Machine {
    /// model.STANDALONE_LOG
    fn standalone_log(&self) -> PyResult<String>;
    /// model._layer_state(man)
    fn layer_state(&self, man: &J) -> PyResult<(bool, bool)>;
    /// model._user_data_roots()
    fn user_data_roots(&self) -> Vec<String>;
    /// vulkan.name_clash()
    fn name_clash(&self) -> PyResult<Option<String>>;
    /// vulkan.reaches_elevated(x64)
    fn reaches_elevated(&self, x64: bool) -> PyResult<bool>;
    /// wincrash.start_flags(exe)
    fn start_flags(&self, exe: &str) -> String;
    /// wincrash.elevated()
    fn elevated(&self) -> bool;
    /// gpu.driver_version()
    fn driver_version(&self) -> Option<String>;
    /// watch.RECORD
    fn watch_record(&self) -> PathBuf;
    /// watch.inspect(folder, ours, exe)
    fn inspect(&self, folder: &str, ours: &Value, exe: &str) -> PyResult<Vec<dlss5_watch::Sighting>>;
    /// prefs.installs()
    fn installs(&self) -> PyResult<Vec<String>>;
    /// chain._other_standalone, when the caller replaces it (the replay
    /// does: the reporter's PC is not the one replaying); None reads prefs.
    fn other_standalone(&self, _install_dir: &str) -> Option<Vec<String>> {
        None
    }
    /// wincrash.last_crash(exe, since=since)
    fn last_crash(&self, exe: &str, since: f64) -> Option<dlss5_wincrash::Crash>;
    /// time.time()
    fn now(&self) -> f64;
}

/// This PC.
pub struct Real;

impl Machine for Real {
    fn standalone_log(&self) -> PyResult<String> {
        model::standalone_log()
    }
    fn layer_state(&self, man: &J) -> PyResult<(bool, bool)> {
        model::layer_state(&dlss5_vulkan::Vulkan::default(), man)
    }
    fn user_data_roots(&self) -> Vec<String> {
        model::user_data_roots()
    }
    fn name_clash(&self) -> PyResult<Option<String>> {
        dlss5_vulkan::Vulkan::default().name_clash()
    }
    fn reaches_elevated(&self, x64: bool) -> PyResult<bool> {
        dlss5_vulkan::Vulkan::default().reaches_elevated(x64)
    }
    fn start_flags(&self, exe: &str) -> String {
        dlss5_wincrash::start_flags(exe)
    }
    fn elevated(&self) -> bool {
        dlss5_wincrash::elevated()
    }
    fn driver_version(&self) -> Option<String> {
        dlss5_gpu::driver_version()
    }
    fn watch_record(&self) -> PathBuf {
        dlss5_watch::record_path()
    }
    fn inspect(&self, folder: &str, ours: &Value, exe: &str) -> PyResult<Vec<dlss5_watch::Sighting>> {
        dlss5_watch::inspect(&dlss5_watch::Live, folder, ours, exe)
    }
    fn installs(&self) -> PyResult<Vec<String>> {
        dlss5_prefs::installs().map_err(|e| PyErr::new(e, ""))
    }
    fn last_crash(&self, exe: &str, since: f64) -> Option<dlss5_wincrash::Crash> {
        // 14 days, as diagnose.windows_crash (wincrash.last_crash default): 30
        // here kept a 15-day-old Asobi crash Python had dropped (2026-12-07)
        dlss5_wincrash::last_crash(exe, since, 14)
    }
    fn now(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }
}

// ------------------------------------------------------------ helpers

static NULL: J = J::Null;

/// d.get(k) (None when absent)
pub fn g<'a>(d: &'a Dict, k: &str) -> &'a J {
    d.get_str(k).unwrap_or(&NULL)
}

/// str(v)
pub fn s(v: &J) -> String {
    dlss5_core::py::json::py_str(v)
}

/// str(v or "")
pub fn s_or(v: &J) -> String {
    if v.truthy() {
        s(v)
    } else {
        String::new()
    }
}

/// a == "x" for a json.loads value
pub fn is_str(v: &J, x: &str) -> bool {
    matches!(v, J::Str(t) if t == x)
}

/// s[:n], in characters
pub fn cut(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// s[-n:], in characters
pub fn tail_chars(s: &str, n: usize) -> &str {
    let count = s.chars().count();
    if count <= n {
        return s;
    }
    let skip = count - n;
    match s.char_indices().nth(skip) {
        Some((i, _)) => &s[i..],
        None => "",
    }
}

/// len(s) in characters
pub fn clen(s: &str) -> usize {
    s.chars().count()
}

/// Path(s).name for a recorded string
pub fn pname(s: &str) -> String {
    pp::name(&pp::pathlib_str(s))
}

/// str(Path(a) / b)
pub fn join(a: &str, b: &str) -> String {
    pp::pjoin(a, b)
}

/// str.rstrip()
pub fn rstrip(s: &str) -> &str {
    s.trim_end_matches(py::isspace)
}

/// int() of a run of decimal digits (any script), as re's \d took them
pub fn dec(s: &str) -> i64 {
    let mut v: i64 = 0;
    for c in s.chars() {
        let d = dlss5_core::py::chars::decimal(c).unwrap_or(0) as i64;
        v = v.saturating_mul(10).saturating_add(d);
    }
    v
}

/// int() of digits that may be too long for i64: the PyInt.
pub fn dec_big(s: &str) -> dlss5_core::py::int::PyInt {
    let digits: String =
        s.chars().map(|c| char::from_digit(dlss5_core::py::chars::decimal(c).unwrap_or(0), 10).unwrap()).collect();
    dlss5_core::py::int::PyInt::from_digits(false, &digits)
}

/// A timestamp out of a json.loads value, the way datetime.fromtimestamp
/// takes its argument.
pub fn ts_of(v: &J) -> PyResult<f64> {
    match v {
        J::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        J::Int(i) => i
            .to_f64()
            .filter(|f| f.is_finite())
            .ok_or_else(|| PyErr::new("OverflowError", "timestamp out of range for platform time_t")),
        J::Float(f) => Ok(*f),
        other => Err(PyErr::new(
            "TypeError",
            format!("'{}' object cannot be interpreted as an integer", other.type_name()),
        )),
    }
}

use dlss5_core::py::time::fromtimestamp;

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// datetime.fromtimestamp(t).strftime("%d %b %H:%M")
pub fn when(t: f64) -> PyResult<String> {
    let (_, mo, d, h, mi, _, _) = fromtimestamp(t)?;
    Ok(format!("{d:02} {} {h:02}:{mi:02}", MONTHS[(mo - 1) as usize]))
}

/// os.stat(p).st_mtime, None for an OSError
pub fn mtime(p: &str) -> Option<f64> {
    py::os::mtime(std::path::Path::new(p)).ok()
}

/// os.stat(p).st_size, None for an OSError
pub fn size(p: &str) -> Option<u64> {
    std::fs::metadata(p).ok().map(|m| m.len())
}

/// Path.is_file()
pub fn is_file(p: &str) -> bool {
    py::os::is_file(std::path::Path::new(p))
}

/// Path.is_dir()
pub fn is_dir(p: &str) -> bool {
    py::os::is_dir(std::path::Path::new(p))
}

/// The items of `v or ()` the way a for loop walks them.
pub fn items_or_empty(v: &J) -> PyResult<Vec<J>> {
    if !v.truthy() {
        return Ok(Vec::new());
    }
    dlss5_core::py::json::iter_j(v)
}

/// list(dict.fromkeys(v))
pub fn dedup(v: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for x in v {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// sep.join(items) of json.loads values: TypeError on a non-str item.
pub fn join_j(sep: &str, items: &[J]) -> PyResult<String> {
    let mut out: Vec<&str> = Vec::new();
    for (i, x) in items.iter().enumerate() {
        match x {
            J::Str(t) => out.push(t),
            other => {
                return Err(PyErr::new(
                    "TypeError",
                    format!("sequence item {i}: expected str instance, {} found", other.type_name()),
                ))
            }
        }
    }
    Ok(out.join(sep))
}

/// v.get(k) of a json.loads value that must be a dict (AttributeError
/// otherwise), None when absent.
pub fn jg<'a>(v: &'a J, k: &str) -> PyResult<&'a J> {
    match v {
        J::Dict(d) => Ok(g(d, k)),
        other => Err(PyErr::new("AttributeError", format!("'{}' object has no attribute 'get'", other.type_name()))),
    }
}
