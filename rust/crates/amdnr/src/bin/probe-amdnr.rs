//! probe-amdnr: core/amdnr.py's decisions, answered by the port.

use dlss5_amdnr as a;
use dlss5_core::probe::{err, ok, serve};
use serde_json::{json, Value};

fn s<'a>(req: &'a Value, k: &str) -> Option<&'a str> {
    req[k].as_str()
}

fn hex(v: &Value) -> Vec<u8> {
    let h = v.as_str().unwrap_or("");
    (0..h.len() / 2).map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap_or(0)).collect()
}

fn main() {
    serve(|op, req| {
        Some(match op {
            "consts" => ok(json!({
                "ROUTE": a::ROUTE, "REPO": a::REPO, "LIST_API": a::LIST_API, "SKIP": a::SKIP,
                "DIR": a::DIR, "INI": a::INI, "LOG": a::LOG, "CRASH": a::CRASH,
                "ADDON64": a::ADDON64, "ADDON32": a::ADDON32, "ASI": a::ASI, "PROBE": a::PROBE,
                "HAND_RECORD": a::HAND_RECORD, "HAND_BACKUP": a::HAND_BACKUP,
                "SUB_OPTI": a::SUB_OPTI, "SUB_RESHADE": a::SUB_RESHADE, "OPTI_PLUGIN": a::OPTI_PLUGIN,
                "OPTI_KEYS": a::OPTI_KEYS.iter().map(|(x, y, z)| json!([x, y, z])).collect::<Vec<_>>(),
                "MODEL_SHA": a::MODEL_SHA.iter().map(|(x, y)| json!([x, y])).collect::<Vec<_>>(),
                "EXTRACTOR": a::EXTRACTOR, "INT4_TOOL": a::INT4_TOOL, "TOOL_SECONDS": a::TOOL_SECONDS,
                "UNPACK": a::UNPACK, "DLSSNR_PICKS": a::DLSSNR_PICKS,
                "NETS": [a::SMALL, a::SILVER, a::SMALL_OPT, a::SILVER_OPT],
            })),
            "asset_bits" => ok(a::asset_bits(s(req, "name").unwrap_or(""))),
            "pick_asset" => match a::pick_asset(&req["rels"], req["bits"].as_i64().unwrap_or(0)) {
                Ok(v) => ok(v.map(|(t, n, u, h)| json!([t, n, u, h]))),
                Err(e) => err(&e.cls),
            },
            "sub_route" => ok(a::sub_route(s(req, "api"), req["bits"].as_i64(), req["native"].as_bool().unwrap_or(false), s(req, "upscaler").unwrap_or(""))),
            "why_not" => ok(a::why_not(s(req, "api"), req["bits"].as_i64())),
            "start_model" => {
                let names: Vec<String> = req["names"].as_array().map(|v| v.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                ok(a::start_model(&names))
            }
            "ini_edit" => match a::ini_edit(s(req, "raw").unwrap_or(""), s(req, "sub").unwrap_or(""), s(req, "model").unwrap_or("")) {
                Ok(v) => ok(v),
                Err(e) => err(&e.cls),
            },
            "opti_ini" => match a::opti_ini(s(req, "raw").unwrap_or("")) {
                Ok(v) => ok(v),
                Err(e) => err(&e.cls),
            },
            "read_log" => {
                let r = a::read_log(s(req, "text").unwrap_or(""));
                ok(json!({"loaded": r.loaded, "ran": r.ran, "why": r.why}))
            }
            "dlssnr_entry" => ok(a::dlssnr_entry(&req["entries"], s(req, "want").unwrap_or(""))),
            "refusal" => ok(a::refusal(
                s(req, "api"),
                req["bits"].as_i64(),
                req["native"].as_bool().unwrap_or(false),
                s(req, "upscaler").unwrap_or(""),
                std::path::Path::new(s(req, "root").unwrap_or("")),
                s(req, "card"),
                s(req, "arch"),
                req["ignore"].as_bool().unwrap_or(false),
            )),
            "delta" => match a::delta(&hex(&req["base"]), &hex(&req["diff"])) {
                Ok(v) => ok(v.iter().map(|b| format!("{b:02x}")).collect::<String>()),
                Err(e) => err(&e.cls),
            },
            _ => return None,
        })
    });
}
