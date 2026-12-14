//! probe-diagnose_model: core/diagnose/model.py's questions, answered by
//! the port. Pattern answers are in characters, as Python counts them.

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::json::{from_serde, py_str, J};
use dlss5_diagnose_model as m;
use dlss5_core::testkit as tk;
use serde_json::{json, Map, Value};

fn chars_at(hay: &str, byte: usize) -> usize {
    hay[..byte].chars().count()
}

fn span(hay: &str, x: &m::M) -> Value {
    let groups: Vec<Value> = x
        .groups
        .iter()
        .map(|g| match g {
            Some((a, b)) => json!([chars_at(hay, *a), chars_at(hay, *b), &hay[*a..*b]]),
            None => Value::Null,
        })
        .collect();
    json!([chars_at(hay, x.start), chars_at(hay, x.end), groups])
}

fn strs(v: &[&str]) -> Value {
    json!(v)
}

fn consts() -> Value {
    let mut o = Map::new();
    let mut put = |k: &str, v: Value| {
        o.insert(k.to_string(), v);
    };
    put("FEED_LOG", json!(m::FEED_LOG));
    put("HOST_LOG", json!(m::HOST_LOG));
    put("RESHADE_LOG", json!(m::RESHADE_LOG));
    put("BRIDGE_LOG", json!(m::BRIDGE_LOG));
    put("MANIFEST", json!(m::MANIFEST));
    put("OK", json!([m::OK, m::WARN, m::BAD, m::INFO]));
    put("UPSTREAM_ADDON_NAME", json!(m::UPSTREAM_ADDON_NAME));
    put("UPSTREAM_PANEL", json!(m::UPSTREAM_PANEL));
    put("NATIVE_ADDON_NAME", json!(m::NATIVE_ADDON_NAME));
    put("STANDALONE_ADDON_NAME", json!(m::STANDALONE_ADDON_NAME));
    put("UPLIFT_ADDON_NAME", json!(m::UPLIFT_ADDON_NAME));
    put("STANDALONE_PANEL", json!(m::STANDALONE_PANEL));
    put("_STANDALONE_SESSION", json!(m::STANDALONE_SESSION));
    put("_STANDALONE_NO_RUNTIME", json!(m::STANDALONE_NO_RUNTIME));
    put("FEED_SHADERS", strs(m::FEED_SHADERS));
    put("_DEPTH_HINT", json!(m::DEPTH_HINT));
    put("_COMPILER_FIX", json!(m::COMPILER_FIX));
    put("NEVER_RAN_SAID", strs(m::NEVER_RAN_SAID));
    put("_RESHADE_SESSION", json!(m::RESHADE_SESSION));
    put("_OURS_IN_STACK", strs(m::OURS_IN_STACK));
    put("_NGX_IN_STACK", strs(m::NGX_IN_STACK));
    put("LEGACY_MANIFESTS", strs(m::LEGACY_MANIFESTS));
    put("_OUR_MARKS", strs(m::OUR_MARKS));
    put("_INSTALL_FRAMES", strs(m::INSTALL_FRAMES));
    let mut shared: Vec<&str> = m::SHARED_MODULES.to_vec();
    shared.sort();
    put("_SHARED_MODULES", json!(shared));
    put("_CRASH_CAUSES", json!(m::CRASH_CAUSES));
    put("_CORE_NAMES", strs(m::CORE_NAMES));
    put("OPTI_LOG", json!(m::OPTI_LOG));
    put("_INPUT_SEEN", strs(m::INPUT_SEEN));
    put("_INPUT_NEVER", strs(m::INPUT_NEVER));
    put("VULKAN_LAYER", json!(m::VULKAN_LAYER));
    put("_RAN_LOOK", strs(m::RAN_LOOK));
    put("_RAN_PARENTS", json!(m::RAN_PARENTS));
    put("_RAN_ENTRIES", json!(m::RAN_ENTRIES));
    put("_RAN_PER_DIR", json!(m::RAN_PER_DIR));
    put("_RAN_SECONDS", json!(m::RAN_SECONDS));
    let mut skip: Vec<&str> = m::RAN_SKIP.to_vec();
    skip.sort();
    put("_RAN_SKIP", json!(skip));
    put("_RAN_SKIP_SUFFIX", strs(m::RAN_SKIP_SUFFIX));
    put("_RAN_SKIP_PART", strs(m::RAN_SKIP_PART));
    put("_RAN_NOT_EVIDENCE", strs(m::RAN_NOT_EVIDENCE));
    put("_RAN_MARGIN", json!(m::RAN_MARGIN));
    put("_RAN_CONTAINERS", strs(m::RAN_CONTAINERS));
    put("_RAN_NOT_A_NAME", strs(m::RAN_NOT_A_NAME));
    put("_RESHADE_KEEP", strs(m::RESHADE_KEEP));
    put("_RESHADE_GOT_GOING", strs(m::RESHADE_GOT_GOING));
    put("_RESHADE_STARTED", json!(m::RESHADE_STARTED));
    put("_RESHADE_FIRM", strs(m::RESHADE_FIRM));
    put("_RESHADE_ALSO", strs(m::RESHADE_ALSO));
    put("_RESHADE_DECIDES", strs(m::RESHADE_DECIDES));
    put("PROVIDER_FX", json!(m::PROVIDER_FX));
    put("RR_RUNTIME", json!(m::RR_RUNTIME));
    put("_BACKUP_SUFFIX", json!(m::BACKUP_SUFFIX));
    let pats: Vec<Value> = m::patterns().iter().map(|(n, p)| json!([n, p.py])).collect();
    put("patterns", json!(pats));
    Value::Object(o)
}

fn regex(text: &str) -> Value {
    let mut o = Map::new();
    for (name, p) in m::patterns() {
        let all: Vec<Value> = p.finditer(text).iter().map(|x| span(text, x)).collect();
        let first = p.search(text).map(|x| span(text, &x)).unwrap_or(Value::Null);
        o.insert(name.to_string(), json!({ "search": first, "finditer": all }));
    }
    o.insert("sub".into(), json!(m::HOOK_ADDRESSES.sub("", text)));
    Value::Object(o)
}

fn report(req: &Value) -> Value {
    let mut r = m::Report::default();
    if let Some(init) = req["init"].as_object() {
        for (k, v) in init {
            match k.as_str() {
                "ran" => r.ran = v.as_bool().unwrap_or(false),
                "verdict" => r.verdict = v.as_str().unwrap_or("").into(),
                "route" => r.route = v.as_str().unwrap_or("").into(),
                "log_time" => r.log_time = v.as_str().unwrap_or("").into(),
                "never_ran" => r.never_ran = v.as_bool().unwrap_or(false),
                "no_record" => r.no_record = v.as_bool().unwrap_or(false),
                _ => return err("TypeError"),
            }
        }
    }
    for a in req["adds"].as_array().into_iter().flatten() {
        let s = |i: usize| a[i].as_str().unwrap_or("").to_string();
        r.add(&s(0), &s(1), &s(2));
    }
    let f: Vec<Value> =
        r.findings.iter().map(|f| json!({"level": f.level, "title": f.title, "detail": f.detail})).collect();
    ok(json!({"ran": r.ran, "verdict": r.verdict, "route": r.route, "findings": f, "log_time": r.log_time,
              "never_ran": r.never_ran, "no_record": r.no_record}))
}

fn field(f: &Value, k: &str) -> String {
    match f.get(k) {
        Some(v) => py_str(&from_serde(v)),
        None => String::new(),
    }
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "consts" => ok(consts()),
            "re" => ok(regex(req["text"].as_str().unwrap_or(""))),
            "report" => report(req),
            "drop_never_ran" => {
                let keep: Vec<usize> = req["findings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter(|(_, f)| !m::says_never_ran(&field(f, "title"), &field(f, "detail")))
                    .map(|(i, _)| i)
                    .collect();
                ok(keep)
            }
            "drop_never_ran_findings" => {
                let fs: Vec<m::Finding> = req["findings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|f| m::Finding::new(f[0].as_str().unwrap_or(""), f[1].as_str().unwrap_or(""), f[2].as_str().unwrap_or("")))
                    .collect();
                ok(m::drop_never_ran(&fs).iter().map(|f| json!([f.level, f.title, f.detail])).collect::<Vec<_>>())
            }
            "install_modules" => ok(m::install_modules()),
            "install_modules_fallback" => ok(m::install_modules_fallback()),
            "user_data_roots" | "standalone_log" => {
                let env = tk::set_env(req);
                let r = if op == "standalone_log" {
                    m::standalone_log().map(ok).unwrap_or_else(|e| err(&e.cls))
                } else {
                    ok(m::user_data_roots())
                };
                tk::restore_env(env);
                r
            }
            "layer_state" => {
                tk::build(req);
                let env = tk::set_env(req);
                let v = if req["live"].as_bool() == Some(true) {
                    dlss5_vulkan::Vulkan::default()
                } else {
                    dlss5_vulkan::Vulkan {
                        reg: Box::new(tk::memory(&req["reg"])),
                        key: dlss5_vulkan::LAYER_KEY.into(),
                        elevated: false,
                    }
                };
                let man: J = from_serde(&req["man"]);
                let r = match m::layer_state(&v, &man) {
                    Ok(x) => ok(x),
                    Err(e) => err(&e.cls),
                };
                tk::restore_env(env);
                let files = tk::after(req);
                json!({"ok": {"r": r, "files": files}})
            }
            _ => return None,
        })
    });
}
