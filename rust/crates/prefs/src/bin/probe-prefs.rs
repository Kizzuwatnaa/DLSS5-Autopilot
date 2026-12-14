//! probe-prefs: core/prefs.py's questions, answered by the port.
//!
//! One request is a script run from a fresh start (no last-good copy) on
//! the settings file inside this side's own folder (<dir>\rs; Python uses
//! <dir>\py), answered with every step's result and every file left.

use std::fs;
use std::path::{Path, PathBuf};

use dlss5_core::probe::{arg, ok, serve};
use dlss5_prefs as prefs;
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::testkit::{set_attrs, unhex, walk};
use serde_json::{json, Value};

fn render(v: &J) -> Value {
    match pyjson::dumps(v, None, true) {
        Ok(s) => json!({ "ok": s }),
        Err(e) => json!({ "err": e }),
    }
}

fn strs(v: &[PathBuf]) -> J {
    J::List(v.iter().map(|p| J::Str(p.to_string_lossy().into_owned())).collect())
}

fn res<T>(r: prefs::R<T>, f: impl FnOnce(T) -> J) -> Value {
    match r {
        Ok(v) => render(&f(v)),
        Err(e) => json!({ "err": e }),
    }
}

fn step(side: &Path, s: &Value) -> Value {
    let d = || arg(s, "d");
    match arg(s, "do") {
        "raw" => {
            let p = side.join(arg(s, "path"));
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(&p, unhex(arg(s, "hex")));
            Value::Null
        }
        "mkdir" => {
            let _ = fs::create_dir_all(side.join(arg(s, "path")));
            Value::Null
        }
        "attr" => {
            set_attrs(&side.join(arg(s, "path")), s["ro"].as_bool().unwrap_or(false), s["hidden"].as_bool().unwrap_or(false));
            Value::Null
        }
        "fresh" => {
            prefs::reset_good();
            Value::Null
        }
        "load" => res(prefs::load(), |v| v),
        "get" => {
            let dflt = if s.get("default").is_some() { pyjson::from_serde(&s["default"]) } else { J::Null };
            res(prefs::get(arg(s, "key"), dflt), |v| v)
        }
        "set" => res(prefs::set_(arg(s, "key"), pyjson::from_serde(&s["value"])), |_| J::Null),
        "save" => res(prefs::save(&pyjson::from_serde(&s["data"])), |_| J::Null),
        "installs" => res(prefs::installs(), |v| J::List(v.into_iter().map(J::Str).collect())),
        "add_install" => res(prefs::add_install(d()), |_| J::Null),
        "drop_install" => res(prefs::drop_install(d()), |_| J::Null),
        "vulkan_games" => res(prefs::vulkan_games(), J::List),
        "vulkan_games_or_none" => res(prefs::vulkan_games_or_none(), |v| v.map(J::List).unwrap_or(J::Null)),
        "add_vulkan_game" => res(prefs::add_vulkan_game(d()), |_| J::Null),
        "drop_vulkan_game" => res(prefs::drop_vulkan_game(d()), J::List),
        "openxr_games" => res(prefs::openxr_games(), J::List),
        "add_openxr_game" => res(prefs::add_openxr_game(d()), |_| J::Null),
        "drop_openxr_game" => res(prefs::drop_openxr_game(d()), J::List),
        "launch_args" => res(prefs::launch_args(d()), J::Str),
        "set_launch_args" => res(prefs::set_launch_args(d(), arg(s, "text")), J::Str),
        "remember_renodx" => {
            let p = s["path"].as_str().filter(|x| !x.is_empty()).map(dlss5_core::py::path::pathlib_str);
            res(prefs::remember_renodx(p.as_deref()), |_| J::Null)
        }
        "is_renodx" => render(&J::Bool(prefs::is_renodx(Path::new(arg(s, "path"))))),
        "is_renodx_sf" => render(&J::Bool(prefs::is_renodx_sf(Path::new(arg(s, "path"))))),
        // the app folder, home and USERPROFILE the Python side patches are
        // not read any more: find_renodx searches nothing (Moon Sweepers)
        "find_renodx" => res(prefs::find_renodx(s["sf"].as_bool().unwrap_or(false)), |(p, all)| {
            J::List(vec![p.map(|x| J::Str(x.to_string_lossy().into_owned())).unwrap_or(J::Null), strs(&all)])
        }),
        other => json!({ "err": format!("unknown step {other}") }),
    }
}

fn main() {
    // values nest up to Python's depth limit; dumping and dropping them
    // recurses, so the probe runs on a thread with room for that
    std::thread::Builder::new().stack_size(256 << 20).spawn(run).unwrap().join().unwrap();
}

fn run() {
    serve(|op, req| {
        Some(match op {
            "script" => {
                let side = PathBuf::from(arg(req, "dir")).join("rs");
                let _ = fs::create_dir_all(&side);
                prefs::set_file(PathBuf::from(dlss5_core::py::path::pjoin(&side.to_string_lossy(), arg(req, "file"))));
                prefs::reset_good();
                let steps: Vec<Value> = req["steps"].as_array().cloned().unwrap_or_default();
                let results: Vec<Value> = steps.iter().map(|s| step(&side, s)).collect();
                let files = walk(&side);
                ok(json!({ "steps": results, "files": files }))
            }
            "default_file" => ok(prefs::default_file().to_string_lossy()),
            _ => return None,
        })
    });
}
