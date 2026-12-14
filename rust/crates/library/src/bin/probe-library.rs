//! probe-library: core/library.py's questions, answered by the port. Every
//! question runs in its own side folder; "lib" names the cache file there.


use dlss5_core::probe::{arg, serve};
use dlss5_core::py::json::from_serde;
use dlss5_games::games::Game;
use dlss5_games::hooks;
use dlss5_games::testkit as tk;
use dlss5_library as lib;
use serde_json::{json, Value};

fn games_of(v: &Value) -> Vec<Game> {
    v.as_array().map(|a| a.iter().map(tk::game_of).collect()).unwrap_or_default()
}

fn rows_of(v: &Value) -> lib::Rows {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|r| ((r[0].as_str().unwrap_or("").to_string(), r[1].as_str().unwrap_or("").to_string()), from_serde(&r[2])))
                .collect()
        })
        .unwrap_or_default()
}

fn loaded(v: Option<lib::Loaded>) -> Value {
    match v {
        None => Value::Null,
        Some((games, rows, changed)) => json!([
            games.iter().map(tk::game_json).collect::<Vec<_>>(),
            rows.iter().map(|((f, e), r)| json!([tk::mark(f), tk::mark(e), tk::j_value(r)])).collect::<Vec<_>>(),
            changed.iter().map(|id| games.iter().position(|g| g.id == *id)).collect::<Vec<_>>(),
        ]),
    }
}

fn stamps(s: &[lib::Stamp]) -> Value {
    Value::Array(s.iter().map(|x| x.map(|(t, n)| json!([t, n])).unwrap_or(Value::Null)).collect())
}

fn answer(op: &str, req: &Value) -> Option<Result<Value, String>> {
    let sm = || from_serde(&req["sm"]);
    let e = |x: dlss5_core::py::err::PyErr| x.cls;
    Some(match op {
        "save" => {
            lib::save(&games_of(&req["games"]), &rows_of(&req["rows"]), arg(req, "version"), &sm());
            Ok(Value::Null)
        }
        "load" => Ok(loaded(lib::load(arg(req, "version"), &sm()))),
        "roundtrip" => {
            let gs = games_of(&req["games"]);
            lib::save(&gs, &rows_of(&req["rows"]), arg(req, "version"), &sm());
            Ok(loaded(lib::load(arg(req, "version"), &sm())))
        }
        "forget" => {
            lib::forget();
            Ok(Value::Null)
        }
        "stamp" => lib::stamp(&tk::game_of(&req["game"])).map(|s| stamps(&s)).map_err(e),
        "from_json" => lib::from_json(&from_serde(&req["d"])).map(|g| tk::game_json(&g)).map_err(e),
        "to_json" => lib::to_json(&tk::game_of(&req["game"]))
            .map(|(j, ok)| if ok { tk::j_value(&j) } else { json!("bytes") })
            .map_err(e),
        "file" => Ok(json!(lib::file())),
        _ => return None,
    })
}

fn main() {
    // library.FILE is fixed at import, from the environment the tool starts in
    let _ = lib::file();
    serve(|op, req| {
        let side = tk::side_setup(req);
        let req = side.as_ref().map(|(r, _)| r).unwrap_or(req);
        let saved = tk::enter(req);
        lib::set_file(req["lib"].as_str().map(str::to_string));
        hooks::capture(true);
        let r = answer(op, req);
        let logged = hooks::capture(false);
        lib::set_file(None);
        tk::leave(saved);
        let r = r?;
        let ans = match r {
            Ok(v) => json!({ "ok": { "r": v, "log": tk::log_json(&logged), "progress": Vec::<String>::new() } }),
            Err(c) => json!({ "err": c }),
        };
        Some(match &side {
            Some((_, root)) => tk::side_out(ans, root),
            None => ans,
        })
    });
}
