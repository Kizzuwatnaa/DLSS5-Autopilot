//! probe-games: core/games.py's questions, answered by the port.
//!
//! A request may move the world first: "env" (variables set for the one
//! question), "reg" (the registry read under HKCU\<reg>\HKLM|HKCU),
//! "drives" (C:\XboxGames and friends under <drives>\<letter>) and "prefs"
//! (the settings file). The answer carries what was logged and every
//! progress line.

use std::cell::RefCell;

use dlss5_core::probe::{arg, serve};
use dlss5_games::games::{self as g, Game};
use dlss5_games::testkit as tk;
use dlss5_games::hooks;
use dlss5_core::py::path as pp;
use serde_json::{json, Value};

fn s(v: &str) -> Value {
    Value::String(tk::mark(v))
}

fn sorted(v: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|x| x.to_string()).collect();
    v.sort();
    v
}

fn games_json(v: &[Game]) -> Value {
    Value::Array(v.iter().map(tk::game_json).collect())
}

fn answer(op: &str, req: &Value, progress: &dyn Fn(&str)) -> Option<Result<Value, String>> {
    let p = || pp::pathlib_str(arg(req, "path"));
    let e = |x: dlss5_core::py::err::PyErr| x.cls;
    Some(match op {
        "steam_root" => g::steam_root().map(|r| r.map(|x| s(&x)).unwrap_or(Value::Null)).map_err(e),
        "steam_libraries" => g::steam_libraries(&p()).map(|v| Value::Array(v.iter().map(|x| s(x)).collect())).map_err(e),
        "steam_at" => g::steam_at(Some(p())).map(|v| games_json(&v)).map_err(e),
        "scan" => {
            let r = match arg(req, "which") {
                "steam" => g::scan_steam(),
                "epic" => g::scan_epic(),
                "gog" => g::scan_gog(),
                "ea" => g::scan_ea(),
                "ubisoft" => g::scan_ubisoft(),
                "battlenet" => g::scan_battlenet(),
                "rockstar" => g::scan_rockstar(),
                "amazon" => g::scan_amazon(),
                "itch" => g::scan_itch(),
                "heroic" => g::scan_heroic(),
                "xbox" => g::scan_xbox(),
                "folders" => g::scan_folders(),
                "emulators" => g::scan_emulators(Some(progress)),
                _ => return None,
            };
            r.map(|v| games_json(&v)).map_err(e)
        }
        "list_games" => Ok(games_json(&g::list_games(Some(progress), req["emulators"].as_bool().unwrap_or(true)))),
        "scan_all" => g::scan_all(Some(progress)).map(|v| games_json(&v)).map_err(e),
        "quick_scan" => {
            let known: Vec<Game> = req["known"].as_array().map(|a| a.iter().map(tk::game_of).collect()).unwrap_or_default();
            g::quick_scan(known, Some(progress)).map(|(a, b)| json!([games_json(&a), games_json(&b)])).map_err(e)
        }
        "enrich" => {
            let mut x = tk::game_of(&req["game"]);
            g::enrich(&mut x, req["chosen"].as_bool().unwrap_or(false));
            Ok(tk::game_json(&x))
        }
        "manual" => g::manual(arg(req, "path")).map(|x| tk::game_json(&x)).map_err(e),
        "adopt" => {
            let mut x = tk::game_of(&req["game"]);
            g::adopt_previous_install(&mut x).map(|_| tk::game_json(&x)).map_err(e)
        }
        "installed" => {
            let x = tk::game_of(&req["game"]);
            let inst = match x.installed() {
                Ok(b) => json!(b),
                Err(er) => json!({ "err": er.cls }),
            };
            Ok(json!([s(&x.install_dir()), inst, s(&x.bit_label())]))
        }
        "same_exe_once" => {
            let v: Vec<Game> = req["games"].as_array().map(|a| a.iter().map(tk::game_of).collect()).unwrap_or_default();
            g::same_exe_once(v).map(|v| games_json(&v)).map_err(e)
        }
        "sort" => {
            let mut v: Vec<Game> = req["games"].as_array().map(|a| a.iter().map(tk::game_of).collect()).unwrap_or_default();
            g::sort_by_name(&mut v).map(|_| games_json(&v)).map_err(e)
        }
        "has_exe" => Ok(json!(g::has_exe(&p(), req["limit"].as_u64().unwrap_or(400) as usize))),
        "marked" => Ok(json!(g::marked(&p()))),
        "recorded_exe" => g::recorded_exe(&p()).map(|v| v.map(|x| s(&x)).unwrap_or(Value::Null)).map_err(e),
        "display_name" => Ok(s(&g::display_name(&p()))),
        "locked" => Ok(json!(g::is_locked_store_path(&p()))),
        "relative_to" => g::relative_to(&p(), arg(req, "other")).map(|x| s(&x)).map_err(e),
        "removable" => Ok(json!(g::is_removable(&p()))),
        "api_override" => Ok(s(&g::api_override(&p()))),
        "bitness_override" => g::bitness_override(&p()).map(|v| json!(v)).map_err(e),
        "set_api_override" | "set_bitness_override" => {
            let v = dlss5_core::py::json::from_serde(&req["value"]);
            let r = if op == "set_api_override" { g::set_api_override(&p(), &v) } else { g::set_bitness_override(&p(), &v) };
            let f = dlss5_prefs::file();
            let after = std::fs::read(&f).map(|b| dlss5_core::testkit::hex(&b)).unwrap_or_default();
            match r {
                Ok(()) => Ok(json!(["ok", after])),
                Err(x) => Ok(json!([x.cls, after])),
            }
        }
        "emu_api" => {
            let x = req.get("game").filter(|v| !v.is_null()).map(tk::game_of);
            let a = dlss5_core::py::json::from_serde(&req["api"]);
            let w = dlss5_core::py::json::from_serde(&req["why"]);
            let (a, w) = g::emu_api(x.as_ref(), &a, &w);
            Ok(json!([tk::j_value(&a), tk::j_value(&w)]))
        }
        "constants" => Ok(json!({
            "markers": g::MARKER_FILES, "xbox": g::XBOX_HINT, "xbox_exe": g::XBOX_EXE_HINT,
            "protected": g::EXE_PROTECTED_HINT, "chosen": g::XBOX_EXE_CHOSEN, "apis": g::APIS,
            "not_games": sorted(g::XBOX_NOT_GAMES), "generic": sorted(g::GENERIC_DIRS),
        })),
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
