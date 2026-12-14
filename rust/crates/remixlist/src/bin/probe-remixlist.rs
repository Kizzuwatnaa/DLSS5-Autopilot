//! probe-remixlist: core/remixlist.py's questions, answered by the port.

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py;
use dlss5_remixlist as rl;
use dlss5_core::py::val::truthy;
use serde_json::{json, Value};

fn entry(e: &rl::RemixMod) -> Value {
    json!({"game": e.game, "patterns": e.patterns, "mod": e.mod_, "url": e.url,
           "note": e.note, "installable": e.installable})
}

/// One part of the haystack: falsy goes, a str stays, anything else makes
/// " ".join raise TypeError.
fn part(v: &Value) -> Result<String, ()> {
    if !truthy(v) {
        return Ok(String::new());
    }
    v.as_str().map(str::to_string).ok_or(())
}

/// str(Path(s)): "" is "."
fn path_str(s: &str) -> String {
    let p = py::norm(s).to_string_lossy().into_owned();
    if p.is_empty() { ".".into() } else { p }
}

fn lib_game(g: &Value) -> rl::LibGame {
    let mut out = rl::LibGame::default();
    let name = part(&g["name"]);
    let exe = match &g["exe"] {
        Value::String(x) => Ok(py::name(&py::norm(x))),
        v if !truthy(v) => Ok(String::new()),
        _ => Err(()),
    };
    let folder: Result<String, ()> = match &g["folder"] {
        Value::String(x) => Ok(path_str(x)),
        v if !truthy(v) => Ok(String::new()),
        Value::Bool(true) => Ok("True".into()),
        v => Ok(v.to_string()),
    };
    match (name, exe, folder) {
        (Ok(n), Ok(e), Ok(f)) => {
            out.name = n;
            out.exe_name = e;
            out.folder = f;
        }
        _ => out.broken = true,
    }
    out
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "match" => match (part(&req["name"]), part(&req["exe"]), part(&req["folder"])) {
                (Ok(n), Ok(e), Ok(f)) => ok(rl::match_game(&n, &e, &f).map(entry)),
                _ => err("TypeError"),
            },
            "for_library" => {
                let games: Vec<rl::LibGame> =
                    req["games"].as_array().map(|a| a.iter().map(lib_game).collect()).unwrap_or_default();
                ok(rl::for_library(&games).into_iter().map(|(i, e)| json!([i, e.mod_])).collect::<Vec<_>>())
            }
            "tables" => ok(json!({
                "MODS": rl::MODS.iter().map(entry).collect::<Vec<_>>(),
                "BUILT_IN": rl::BUILT_IN.iter().map(entry).collect::<Vec<_>>(),
                "MORE": rl::MORE.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
                "RULE_OF_THUMB": rl::RULE_OF_THUMB,
            })),
            _ => return None,
        })
    });
}
