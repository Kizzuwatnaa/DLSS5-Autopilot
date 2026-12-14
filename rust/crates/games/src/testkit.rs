//! What the probes of games, emulators and library share: a Game to and
//! from the request's JSON, the world a request moves (env, registry,
//! drives, settings file) and the marker a lone surrogate is printed as.

use dlss5_core::py::json::{self as pyjson, J};
use serde_json::{json, Value};

use crate::emulators;
use crate::games::{Game, Name};
use crate::hooks;
use dlss5_core::py::path as pp;

pub use dlss5_core::testkit::{j_value, mark, side_out, side_setup};

pub fn name_json(n: &Name) -> Value {
    match n {
        Name::J(J::Str(s)) => Value::String(mark(s)),
        Name::J(j) => json!({ "py": j.type_name(), "str": mark(&pyjson::py_str(j)) }),
        Name::Bytes(_) => json!({ "py": "bytes", "str": mark(&n.py_str()) }),
    }
}

fn opt(v: &Option<String>) -> Value {
    v.as_ref().map(|x| Value::String(mark(x))).unwrap_or(Value::Null)
}

pub fn game_json(g: &Game) -> Value {
    json!({
        "name": name_json(&g.name),
        "folder": mark(&g.folder),
        "exe": opt(&g.exe),
        "bitness": j_value(&g.bitness),
        "api": j_value(&g.api),
        "api_why": j_value(&g.api_why),
        "api_detected": j_value(&g.api_detected),
        "source": j_value(&g.source),
        "candidates": g.candidates.iter().map(|c| mark(c)).collect::<Vec<_>>(),
        "error": j_value(&g.error),
        "emu": g.emu.map(|p| p.key),
        "install_root": opt(&g.install_root),
        "kind": j_value(&g.kind),
        "exe_warning": j_value(&g.exe_warning),
    })
}

/// A Game out of a request: {"name", "folder", "exe", ...}; a name given as
/// {"bytes": hex} is bytes.
pub fn game_of(v: &Value) -> Game {
    let name = match &v["name"] {
        Value::Object(o) if o.contains_key("bytes") => {
            Name::Bytes(dlss5_core::testkit::unhex(o["bytes"].as_str().unwrap_or("")))
        }
        Value::Null if v.get("name").is_none() => Name::s("x"),
        other => Name::J(pyjson::from_serde(other)),
    };
    let mut g = Game::new(name, &pp::pathlib_str(v["folder"].as_str().unwrap_or("")), v["source"].as_str().unwrap_or("Manual"));
    g.exe = v["exe"].as_str().map(pp::pathlib_str);
    g.install_root = v["install_root"].as_str().map(pp::pathlib_str);
    g.candidates = v["candidates"].as_array().map(|a| a.iter().filter_map(|c| c.as_str()).map(pp::pathlib_str).collect()).unwrap_or_default();
    g.emu = v["emu"].as_str().and_then(emulators::by_key);
    for (k, slot) in [
        ("bitness", &mut g.bitness),
        ("api", &mut g.api),
        ("api_why", &mut g.api_why),
        ("api_detected", &mut g.api_detected),
        ("error", &mut g.error),
        ("exe_warning", &mut g.exe_warning),
        ("kind", &mut g.kind),
    ] {
        if let Some(x) = v.get(k) {
            *slot = pyjson::from_serde(x);
        }
    }
    g
}

pub fn log_json(lines: &[(String, String)]) -> Value {
    Value::Array(
        lines
            .iter()
            // how long a game took is the clock's answer, not the port's
            .filter(|(_, t)| !t.starts_with("inspected "))
            .map(|(l, t)| json!([l, mark(t)]))
            .collect(),
    )
}

pub struct Saved(Vec<(String, Option<std::ffi::OsString>)>, Option<std::path::PathBuf>);

/// Move the world the way the request says; leave() puts it back. The
/// settings file is the one prefs.FILE was at import: before the env moves.
pub fn enter(req: &Value) -> Saved {
    static DEFAULT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let default = DEFAULT.get_or_init(dlss5_prefs::default_file).clone();
    let mut saved = Vec::new();
    let cwd = match req["cwd"].as_str() {
        Some(d) => {
            let old = std::env::current_dir().ok();
            let _ = std::env::set_current_dir(d);
            old
        }
        None => None,
    };
    saved.extend(dlss5_core::testkit::set_env(req));
    hooks::set_registry(req["reg"].as_str().map(str::to_string));
    hooks::set_drives(req["drives"].as_str().map(str::to_string));
    match req["prefs"].as_str() {
        Some(f) => dlss5_prefs::set_file(std::path::PathBuf::from(f)),
        None => dlss5_prefs::set_file(default),
    }
    dlss5_prefs::reset_good();
    Saved(saved, cwd)
}

pub fn leave(s: Saved) {
    dlss5_core::testkit::restore_env(s.0);
    if let Some(d) = s.1 {
        let _ = std::env::set_current_dir(d);
    }
    hooks::set_registry(None);
    hooks::set_drives(None);
}

