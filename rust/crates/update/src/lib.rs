//! Self-update check - the port of core/update.py.
//!
//! Asks GitHub whether a newer release of this tool exists. It never
//! replaces itself silently - a running .exe cannot be overwritten safely,
//! and quietly swapping a binary is exactly the behaviour you should not
//! trust from a tool like this. The user gets a notice and a button that
//! opens the release page. Failing is not an error: no internet simply
//! means no notice.
//!
//! core/update.py reads and writes two settings through core/prefs.py
//! (dlss5-prefs).
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dlss5_core::py::json::{to_serde, J};
use dlss5_core::py::val::{self as pyval, get_opt, truthy};
use dlss5_net::{Net, PyErr, PyResult};
use serde_json::{json, Value};

pub const VERSION: &str = "3.0.0";
pub const REPO: &str = "Kizzuwatnaa/DLSS5-Autopilot";
pub const API: &str = "https://api.github.com/repos/Kizzuwatnaa/DLSS5-Autopilot/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/releases/latest";
pub const CACHE_HOURS: f64 = 6.0;

/// The Rust build's own release asset. Deliberate divergence (PORTING.md):
/// a Rust build updates only to a Rust build and never downloads the
/// Python one. A bare .exe, not a .zip: every Python copy fetches the first
/// .zip of a release, so it can never pick this one up.
pub const RUST_ASSET: &str = "DLSS5-Autopilot-rs.exe";

/// The release lists the Rust build (an asset named exactly RUST_ASSET).
pub fn has_rust_asset(rel: &Value) -> bool {
    rel.get("assets").and_then(|a| a.as_array()).is_some_and(|a| {
        a.iter().any(|x| x.get("name").and_then(|n| n.as_str()) == Some(RUST_ASSET))
    })
}

/// 'v1.2.3' -> (1, 2, 3); unparseable -> (0,)
pub fn parse(v: &Value) -> PyResult<Vec<i64>> {
    let s = match v {
        Value::String(s) => s.as_str(),
        _ if !truthy(v) => "",
        _ => {
            return Err(PyErr::new(
                "TypeError",
                format!("expected string or bytes-like object, got '{}'", pyval::type_name(v)),
            ))
        }
    };
    let nums = pyval::ints_in(s);
    Ok(if nums.is_empty() { vec![0] } else { nums })
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_secs_f64()
}

/// A prefs error (a class name) raised through check's `try`.
fn raised(cls: &'static str) -> PyErr {
    PyErr::new(cls, "")
}

/// (update_available, latest_version, page_url).
///
/// The result is cached for a few hours. GitHub allows 60 anonymous API
/// calls an hour per address; spending one on every single launch would
/// eat into the allowance an install actually needs.
///
/// Returns (False, VERSION, page) on any failure - a failed check must
/// never block the tool.
pub fn check(net: &Net, force: bool) -> (bool, Value, Value) {
    check_with(net, force, "", false)
}

/// check() for the Rust build: its own cache keys (update_latest_rs,
/// update_checked_at_rs: a Python copy sharing settings.json caches what
/// it saw), and a release without RUST_ASSET reads as this version - no
/// banner offers a build the updater would refuse to fetch.
pub fn check_rs(net: &Net, force: bool) -> (bool, Value, Value) {
    check_with(net, force, "_rs", true)
}

fn check_with(net: &Net, force: bool, suffix: &str, rust: bool) -> (bool, Value, Value) {
    let page = || json!(RELEASES_PAGE);
    let k_latest = format!("update_latest{suffix}");
    let k_seen = format!("update_checked_at{suffix}");
    if !force {
        let cached = (|| -> PyResult<Option<(bool, Value, Value)>> {
            let seen = dlss5_prefs::get(&k_seen, J::Int(dlss5_core::py::int::PyInt::zero())).map_err(raised)?;
            let cached = to_serde(&dlss5_prefs::get(&k_latest, J::Null).map_err(raised)?);
            if truthy(&cached) && (now() - seen.to_float().map_err(raised)?) < CACHE_HOURS * 3600.0 {
                let newer = parse(&cached)? > parse(&json!(VERSION))?;
                return Ok(Some((newer, cached, page())));
            }
            Ok(None)
        })();
        if let Ok(Some(x)) = cached {
            return x;
        }
    }
    let live = (|| -> PyResult<(bool, Value, Value)> {
        let mut rel = net.json_get(API)?;
        if rust && rel.is_object() && !has_rust_asset(&rel) {
            rel["tag_name"] = json!(VERSION);
        }
        let t = get_opt(&rel, "tag_name")?;
        let tag = if truthy(t) { t.clone() } else { json!("") };
        let latest = pyval::as_str(&tag, "lstrip")?.trim_start_matches(['v', 'V']).to_string();
        if latest.is_empty() {
            return Ok((false, json!(VERSION), page()));
        }
        dlss5_prefs::set_(&k_latest, J::Str(latest.clone())).map_err(raised)?;
        dlss5_prefs::set_(&k_seen, J::Float(now())).map_err(raised)?;
        let newer = parse(&json!(latest))? > parse(&json!(VERSION))?;
        let h = get_opt(&rel, "html_url")?;
        Ok((newer, json!(latest), if truthy(h) { h.clone() } else { page() }))
    })();
    live.unwrap_or_else(|_| (false, json!(VERSION), page()))
}
