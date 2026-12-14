//! probe-stream: core/stream.py's questions, answered by the port. A
//! question that reads or writes folders runs in its own side folder.

use dlss5_core::probe::{arg, serve};
use dlss5_core::py::path as pp;
use dlss5_core::testkit::{hex, j_value, mark, restore_env, set_env, side_out, side_setup};
use dlss5_stream as st;
use serde_json::{json, Value};

fn s(v: &str) -> Value {
    Value::String(mark(v))
}

fn server_json(x: &st::Server) -> Value {
    json!({"kind": s(&x.kind), "folder": s(&x.folder), "exe": s(&x.exe), "config": s(&x.config),
           "apps": s(&x.apps), "conf": s(&x.conf), "version": s(&x.version), "service": x.service,
           "running": x.running, "apps_ok": x.apps_ok()})
}

fn change_json(c: &st::Change) -> Value {
    json!({"ok": c.ok, "action": c.action, "message": s(&c.message), "backup": s(&c.backup),
           "steps": c.steps.iter().map(|x| s(x)).collect::<Vec<_>>()})
}

fn game(req: &Value) -> st::GameRef {
    st::GameRef {
        name: arg(req, "name").to_string(),
        folder: pp::pathlib_str(arg(req, "folder")),
        exe: req["exe"].as_str().map(pp::pathlib_str),
    }
}

fn server(v: &Value) -> st::Server {
    let g = |k: &str| v[k].as_str().unwrap_or("").to_string();
    st::Server {
        kind: g("kind"),
        folder: g("folder"),
        exe: g("exe"),
        config: g("config"),
        apps: g("apps"),
        conf: g("conf"),
        version: g("version"),
        service: v["service"].as_bool().unwrap_or(false),
        running: v["running"].as_bool().unwrap_or(false),
    }
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(|x| x.as_str().unwrap_or("").to_string()).collect()
}

fn answer(op: &str, req: &Value) -> Option<Value> {
    Some(match op {
        "conf_value" => json!(st::conf_value(arg(req, "text"), arg(req, "key"))),
        "service_folder" => s(&st::service_folder(arg(req, "img"))),
        "plan" => match st::plan_add_game(&game(req), arg(req, "appid"), arg(req, "uuid"), arg(req, "args")) {
            Some(e) => j_value(&e),
            None => Value::Null,
        },
        "notes" => {
            let sv = if req["server"].is_null() { None } else { Some(server(&req["server"])) };
            json!(st::notes(sv.as_ref()))
        }
        "detect" => {
            let svcs: Option<Vec<(String, String)>> = req["services"].as_array().map(|a| {
                a.iter().map(|p| (p[0].as_str().unwrap_or("").to_string(), p[1].as_str().unwrap_or("").to_string())).collect()
            });
            let run: Option<Vec<String>> = if req["running"].is_null() { None } else { Some(strs(&req["running"])) };
            Value::Array(st::detect(svcs.as_deref(), run.as_deref()).iter().map(server_json).collect())
        }
        "steam_appid" => s(&st::steam_appid(&game(req))),
        "add" => change_json(&st::add_game_args(&game(req), &server(&req["server"]), arg(req, "now"), arg(req, "uuid"), req["args"].as_str())),
        "remove" => change_json(&st::remove_game(&game(req), &server(&req["server"]), arg(req, "now"))),
        _ => return None,
    })
}

fn main() {
    serve(|op, req| {
        if req["dir"].is_string() {
            let (req, root) = side_setup(req)?;
            let old = set_env(&req);
            let a = answer(op, &req).map(|v| json!({"ok": v}));
            restore_env(old);
            let a = a?;
            let out = side_out(a, &root).to_string();
            // apps.json holds the side folder JSON-escaped (doubled backslashes)
            let esc = hex(root.replace('\\', "\\\\").as_bytes());
            serde_json::from_str(&out.replace(&esc, &hex(b"{side}"))).ok()
        } else {
            answer(op, req).map(|v| json!({"ok": v}))
        }
    });
}
