//! probe-drivernote: core/drivernote.py's questions, answered by the port.
//! `data` comes in as JSON text read with json.loads' own model; folders
//! are built in the request's scratch dir, the settings file sits there.
#![allow(clippy::result_large_err)]

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_drivernote::{check_driver_change, driver_change_notes, installed, Record};
use dlss5_games::testkit::game_of;
use dlss5_net::testkit::setup;
use serde_json::{json, Value};

fn data(req: &Value) -> Result<Option<J>, String> {
    match req["data"].as_str() {
        Some(t) => pyjson::loads_py(t).map(Some).map_err(|e| e.cls.to_string()),
        None => Ok(None),
    }
}

fn record(v: &Value) -> Record {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Record {
        name: s("name"),
        exe: s("exe"),
        route: s("route"),
        klass: s("klass"),
        renodx: s("renodx"),
        offer: v["offer"].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()),
    }
}

fn record_json(r: &Record) -> Value {
    json!({"name": r.name, "exe": r.exe, "route": r.route, "klass": r.klass,
           "renodx": r.renodx, "offer": r.offer})
}

fn main() {
    serve(|op, req| {
        let dir = setup(req);
        if !dir.as_os_str().is_empty() {
            dlss5_prefs::set_file(dir.join("settings.json"));
            dlss5_prefs::reset_good();
        }
        let d = match data(req) {
            Ok(d) => d,
            Err(c) => return Some(err(&c)),
        };
        let games: Vec<_> = req["games"].as_array().map(|a| a.iter().map(game_of).collect()).unwrap_or_default();
        let st = |k: &str| req[k].as_str().unwrap_or("").to_string();
        Some(match op {
            "notes" => {
                let recs: Vec<Record> = req["installs"].as_array().map(|a| a.iter().map(record).collect()).unwrap_or_default();
                match driver_change_notes(&st("old"), &st("new"), &recs, &d.unwrap_or(J::Null)) {
                    Ok(v) => ok(v),
                    Err(e) => err(&e.cls),
                }
            }
            "installed" => match installed(&games, d.as_ref(), &st("driver")) {
                Ok(v) => ok(v.iter().map(record_json).collect::<Vec<_>>()),
                Err(e) => err(&e.cls),
            },
            "check" => {
                let notes = check_driver_change(&games, d, req["driver"].as_str());
                let pref = dlss5_prefs::get(dlss5_drivernote::PREF_KEY, J::Null).map(|v| pyjson::to_serde(&v)).unwrap_or(Value::Null);
                ok(json!({"notes": notes, "pref": pref}))
            }
            _ => return None,
        })
    });
}
