//! probe-emulators: core/emulators.py's questions, answered by the port.
//! The world a request moves is the same as probe-games' (env, reg,
//! drives); a question that writes runs in its own side folder.

use std::cell::RefCell;

use dlss5_core::probe::{arg, serve};
use dlss5_core::testkit::{hex, unhex};
use dlss5_games::emulators as em;
use dlss5_games::testkit as tk;
use dlss5_games::hooks;
use dlss5_core::py::{path as pp, text as pytext};
use serde_json::{json, Value};

fn s(v: &str) -> Value {
    Value::String(tk::mark(v))
}

fn strs(v: &[String]) -> Value {
    Value::Array(v.iter().map(|x| s(x)).collect())
}

fn answer(op: &str, req: &Value, progress: &dyn Fn(&str)) -> Option<Result<Value, String>> {
    let e = |x: dlss5_core::py::err::PyErr| x.cls;
    let exe = || pp::pathlib_str(arg(req, "exe"));
    let prof = || em::by_key(arg(req, "key"));
    Some(match op {
        "profiles" => Ok(Value::Array(
            em::PROFILES
                .iter()
                .map(|p| json!([p.key, p.name, p.system, p.exes, p.d3d, p.renderer_hint, p.note]))
                .collect(),
        )),
        "profile_for" => Ok(json!(em::profile_for(&exe()).map(|p| p.key))),
        "search_roots" => Ok(strs(&em::search_roots())),
        "registry_locations" => em::registry_locations().map(|v| strs(&v)).map_err(e),
        "scan" => em::scan(Some(progress))
            .map(|v| Value::Array(v.iter().map(|(p, x)| json!([p.key, s(x)])).collect()))
            .map_err(e),
        "locate" => em::locate(arg(req, "key"), &exe()).map(|v| strs(&v)).map_err(e),
        "backend_status" => em::backend_status(prof()?, &exe())
            .map(|(n, c)| json!([s(&n), c.map(|x| s(&x))]))
            .map_err(e),
        "set_backend" => em::set_backend(prof()?, &exe()).map(|v| strs(&v)).map_err(e),
        "restore_backend" => em::restore_backend(prof()?, &exe()).map(|v| strs(&v)).map_err(e),
        "lines" => {
            let b = em::backend(arg(req, "key"))?;
            let text = pytext::decode_escape(&unhex(arg(req, "hex")));
            let lines = pytext::splitlines_keep(&text);
            let raw = em::raw_value(&lines, b);
            let set = em::set_value(&lines, b, arg(req, "value")).concat();
            Ok(json!({
                "n": lines.len(),
                "find": em::find_line(&lines, b),
                "raw": raw.as_ref().map(|r| s(r)),
                "human": s(&em::human(b, raw.as_deref())),
                "human_of": s(&em::human(b, Some(arg(req, "value")))),
                "set": hex(&pytext::encode_escape(&set)),
            }))
        }
        "cycle" => {
            // set, look, set again, restore, look: each step's answer or class
            let p = prof()?;
            let x = exe();
            let st = |r: Result<(String, Option<String>), dlss5_core::py::err::PyErr>| match r {
                Ok((n, c)) => json!([s(&n), c.map(|v| s(&v))]),
                Err(er) => json!({ "err": er.cls }),
            };
            let ls = |r: Result<Vec<String>, dlss5_core::py::err::PyErr>| match r {
                Ok(v) => strs(&v),
                Err(er) => json!({ "err": er.cls }),
            };
            Ok(json!([
                ls(em::set_backend(p, &x)),
                st(em::backend_status(p, &x)),
                ls(em::set_backend(p, &x)),
                ls(em::restore_backend(p, &x)),
                st(em::backend_status(p, &x)),
                ls(em::restore_backend(p, &x)),
            ]))
        }
        "is_header" => Ok(json!(em::is_header(arg(req, "line"), arg(req, "section")))),
        "constants" => Ok(json!({ "suffix": em::BACKUP_SUFFIX })),
        _ => return None,
    })
}

fn main() {
    serve(|op, req| {
        let side = tk::side_setup(req);
        let req = side.as_ref().map(|(r, _)| r).unwrap_or(req);
        let saved = tk::enter(req);
        hooks::capture(true);
        let lines = RefCell::new(Vec::<String>::new());
        let progress = |m: &str| lines.borrow_mut().push(tk::mark(m));
        let r = answer(op, req, &progress);
        let logged = hooks::capture(false);
        tk::leave(saved);
        let r = r?;
        let ans = match r {
            Ok(v) => json!({ "ok": { "r": v, "log": tk::log_json(&logged), "progress": lines.into_inner() } }),
            Err(c) => json!({ "err": c }),
        };
        Some(match &side {
            Some((_, root)) => tk::side_out(ans, root),
            None => ans,
        })
    });
}
