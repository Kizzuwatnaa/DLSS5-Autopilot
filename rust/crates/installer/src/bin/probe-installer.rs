//! probe-installer: core/installer.py's questions, answered by the port.
//! Phase 1: the decisions and the record readers (see HANDOFF.md).
//! "gpu": [name, sm] and "no_dlss" stand in for the card; "prefs" points
//! the settings file at the scratch folder.

use dlss5_core::probe::{arg, serve};
use dlss5_core::py::err::PyResult;
use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{self as pyjson, J};
use dlss5_core::testkit::mark;
use dlss5_games::testkit::game_of;
use dlss5_installer as ins;
use serde_json::{json, Value};

fn s(v: &str) -> Value {
    Value::String(mark(v))
}

fn strs(v: &[String]) -> Value {
    Value::Array(v.iter().map(|x| s(x)).collect())
}

fn res<T>(r: PyResult<T>, f: impl FnOnce(T) -> Value) -> Value {
    match r {
        Ok(v) => json!({ "ok": f(v) }),
        Err(e) => json!({ "err": e.cls }),
    }
}

fn int_json(i: &PyInt) -> Value {
    match i.to_i64() {
        Some(v) => json!(v),
        None => json!({ "bigint": i.to_string() }),
    }
}

/// testkit::j_value, with an int past i64 as {"bigint": digits}.
fn j_value(v: &J) -> Value {
    match v {
        J::Str(x) => s(x),
        J::Int(i) => int_json(i),
        J::List(l) => Value::Array(l.iter().map(j_value).collect()),
        J::Dict(d) => {
            let mut m = serde_json::Map::new();
            for (k, x) in &d.0 {
                m.insert(mark(&pyjson::py_str(k)), j_value(x));
            }
            Value::Object(m)
        }
        other => pyjson::to_serde(other),
    }
}

fn opts_json(o: &ins::Options) -> Value {
    j_value(&o.asdict())
}

fn set_world(req: &Value) {
    *ins::PROBE_DIR.lock().unwrap() = Some(req["probe_dir"].as_str().unwrap_or("C:\\dlss5-rustdiff-no-probe").to_string());
    let gpu = req.get("gpu").map(|g| (g[0].as_str().map(String::from), g[1].as_i64()));
    let nd = req.get("no_dlss").map(|v| v.as_str().map(String::from));
    ins::set_gpu(gpu, nd);
    if let Some(p) = req["prefs"].as_str() {
        dlss5_prefs::set_file(std::path::PathBuf::from(p));
        dlss5_prefs::reset_good();
    }
    ins::set_running(req["running"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()));
    ins::set_other_gpu(req["other_gpu"].as_str().map(String::from));
    ins::set_wave_b_files(req["crashes"].as_str().map(Into::into), req["sightings"].as_str().map(Into::into));
    if let Some(c) = req["cache"].as_str() {
        let table = req.get("net").cloned().unwrap_or(json!({}));
        let fake = dlss5_net::fetch::Fake::new(table, json!({"exc": {"cls": "URLError", "reason": "no network in the diff"}}));
        let api = req["api_cache"].as_str().unwrap_or("");
        ins::set_net(Some(dlss5_net::net::Net::new(Box::new(fake), c.into(), api.into())));
    }
    if req.get("reg").is_some() {
        ins::set_registry(Some((dlss5_core::testkit::memory(&req["reg"]), req["elevated"].as_bool().unwrap_or(false))));
    } else {
        ins::set_registry(None);
    }
}

fn pv_json(pv: &ins::Preview) -> Value {
    json!({"steps": strs(&pv.steps), "writes": strs(&pv.writes), "backups": strs(&pv.backups),
           "removes": strs(&pv.removes), "outside": strs(&pv.outside), "blockers": strs(&pv.blockers),
           "warnings": strs(&pv.warnings)})
}

fn answer(op: &str, req: &Value) -> Option<Value> {
    set_world(req);
    let ok = |v: Value| Some(json!({ "ok": v }));
    match op {
        "consts" => ok(json!({
            "OTHER_NGX_HOOKS": ins::OTHER_NGX_HOOKS, "RESHADE_PROXIES": ins::RESHADE_PROXIES,
            "RESHADE_PROXY_HELP": ins::RESHADE_PROXY_HELP.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "RUNTIME_ARTIFACTS": ins::RUNTIME_ARTIFACTS, "ROLLBACK_HEADS": ins::ROLLBACK_HEADS,
            "ROUTE_ADDONS": ins::route_addons().iter().map(|(r, n)| json!([r, n])).collect::<Vec<_>>(),
            "names": [ins::MANIFEST, ins::UPLIFT_RESHADE_MIN, ins::FEEDER_ADDON64, ins::FEEDER_ADDON32, ins::FEEDER_HOST,
                ins::FEEDER_FX, ins::RENODX, ins::RENODX_SF, ins::UPSTREAM_ADDON, ins::STANDALONE_ADDON,
                ins::STANDALONE_BRIDGE, ins::STANDALONE_FX, ins::UPLIFT_DIR, ins::DLSSG, ins::DLSSD, ins::VORT_FX,
                ins::VORT_TEXTURE, ins::DLSSNR, ins::DLSS, ins::HOST_DIR, ins::FEEDER_HELPER64, ins::FEEDER_HELPER_MIN,
                ins::REMIX_RUNTIME, ins::REMIX_NVNGX, ins::SHADERS, ins::INCLUDE, ins::VORT_INCLUDE, ins::TEXTURES,
                ins::BRIDGE_ADDON, ins::LEGACY_BRIDGE_ADDON, ins::BRIDGE_CFG, ins::BACKUP_SUFFIX, ins::SUPERSEDED_SUFFIX,
                ins::SIDELINE_SUFFIX, ins::ORPHAN_SUFFIX, ins::OPTI_LOG_DIR, ins::VULKAN_LAYER, ins::LUMENITE_MARKER,
                ins::NO_RECORD_HEAD, ins::RECORD_LOST_HEAD, ins::MFG_NO_DLSSG, ins::MFG_FSR_FG],
            "SIDELINE": ins::SIDELINE, "LEGACY_MANIFESTS": ins::LEGACY_MANIFESTS,
            "LEGACY_BACKUP_SUFFIXES": ins::LEGACY_BACKUP_SUFFIXES,
            "LUMENITE_PROVIDER_FX": ins::LUMENITE_PROVIDER_FX.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "LUMENITE_INCLUDES": ins::LUMENITE_INCLUDES, "LUMENITE_TEXTURES": ins::LUMENITE_TEXTURES,
            "FAILURE_KEEP": ins::FAILURE_KEEP, "levels": [ins::STABLE, ins::BETA, ins::EXPERIMENTAL],
            "defaults": opts_json(&ins::Options::default()),
        })),
        "reliability" => {
            let g = game_of(&req["game"]);
            let (l, w) = ins::reliability(&g, arg(req, "path"), arg(req, "upscaler"), req["remix_swap"].as_bool().unwrap_or(false));
            ok(json!([l, w]))
        }
        "proxy_name" => ok(s(&ins::proxy_name(&pyjson::from_serde(&req["api"]), arg(req, "chosen")))),
        "route" => {
            let g = game_of(&req["game"]);
            let o = ins::Options::from_json(&req["opt"]);
            let via = ins::via_dxvk(&g, &o);
            let (sup, why) = ins::check_supported(&g);
            ok(json!({
                "known_api": j_value(&ins::known_api(&g)), "wants": ins::wants_dxvk(&g),
                "uses": ins::uses_dxvk(&g, &o), "api": ins::dxvk_api(&g, &o),
                "via": [j_value(&via.api), j_value(&via.api_why)], "split": ins::split(&g, &o),
                "feeder_addon": ins::feeder_addon(&g, &o), "supported": [sup, j_value(&why)],
                "needs_dlss": ins::opti_needs_dlss(&o), "launcher": s(&ins::launcher_warning(&g)),
                "plan": res(ins::plan(&g, &o), |v| strs(&v)),
                "proxy": s(&ins::proxy_name(&via.api, &o.reshade_proxy)),
            }))
        }
        "fov_ini" => {
            let api = req.get("api").map(pyjson::from_serde).unwrap_or(J::Null);
            let mut out = Vec::new();
            for f in req["fovs"].as_array().into_iter().flatten() {
                for nr in [false, true] {
                    out.push(s(&ins::foveated_ini(&pyjson::from_serde(f), &api, nr)));
                }
            }
            ok(Value::Array(out))
        }
        "fov_members" => {
            let names: Vec<String> = req["names"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let mut out = Vec::new();
            for b in req["bases"].as_array().into_iter().flatten() {
                for ld in ["dxgi.dll", "version.dll"] {
                    for vk in [false, true] {
                        let m = ins::foveated_members(&names, b.as_str().unwrap_or(""), ld, vk);
                        out.push(Value::Array(m.iter().map(|(a, r)| json!([s(a), s(r)])).collect()));
                    }
                }
            }
            ok(Value::Array(out))
        }
        "fov" => {
            let root = arg(req, "root");
            let g = game_of(&req["game"]);
            let o = ins::Options::from_json(&req["opt"]);
            let (lv, why) = ins::reliability(&g, ins::FOVEATED, "", false);
            ok(json!({
                "is_rec": res(ins::is_foveated_record(root), |v| json!(v)),
                "record": res(ins::foveated_record(root), |v| j_value(&v)),
                "loader": res(ins::foveated_loader(root), |v| s(&v)),
                "refusal": res(ins::foveated_refusal(&g, &o), |v| s(&v)),
                "names": res(ins::cheeky_names(&g, &o), |v| strs(&v)),
                "hook": json!({"ok": s(&ins::hook_warning(root, ins::FOVEATED))}),
                "plan": res(ins::plan(&g, &o), |v| strs(&v)),
                "rel": [s(lv), s(&why)],
                "dxvk": s(&ins::dxvk_api(&g, &o)),
                "opts": res(ins::options_from_manifest(root), |v| v.map(|o| opts_json(&o)).unwrap_or(Value::Null)),
            }))
        }
        "folder" => {
            let root = arg(req, "root");
            let g = game_of(&req["game"]);
            let o = ins::Options::from_json(&req["opt"]);
            let pre: Vec<String> = req["pre"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let mut hooks = serde_json::Map::new();
            for p in ["", ins::STANDALONE, ins::UPLIFT, ins::OPTI, ins::FEEDER] {
                hooks.insert(p.to_string(), json!([strs(&ins::other_ngx_hooks(root, p)), s(&ins::hook_warning(root, p))]));
            }
            let proxies: Vec<bool> = ins::RESHADE_PROXIES.iter().map(|n| ins::is_reshade(&dlss5_core::py::path::pjoin(root, n))).collect();
            let (trex, flav, swap) = ins::remix_state(&g, &o);
            ok(json!({
                "manifest": res(ins::previous_manifest(root), |v| v.map(|j| j_value(&j)).unwrap_or(Value::Null)),
                "route": res(ins::previous_route(root), |v| v.map(|j| j_value(&j)).unwrap_or(Value::Null)),
                "ours": res(ins::previously_ours(root), |v| strs(&v)),
                "hooks": hooks,
                "opts": res(ins::options_from_manifest(root), |v| v.map(|o| opts_json(&o)).unwrap_or(Value::Null)),
                "mode_switch": res(ins::mode_switch(root, &g, &o), |v| json!(v)),
                "lumenite": [ins::foreign_lumenite(root, &[], ins::LUMENITE_MARKER), ins::foreign_lumenite(root, &pre, ins::LUMENITE_MARKER),
                             ins::foreign_lumenite(root, &[], ins::VORT_FX), ins::foreign_lumenite(root, &pre, ins::VORT_FX)],
                "is_reshade": proxies,
                "remix": [trex, flav, swap],
            }))
        }
        "texts" => {
            let l = |k: &str| -> Vec<String> { req[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() };
            let rep = ins::Report {
                written: l("written"), sidelined: l("sidelined"), notes: l("notes"),
                remix: req.get("remix").map(pyjson::from_serde).unwrap_or(J::Dict(Default::default())),
                ..Default::default()
            };
            ok(json!([s(&ins::no_record_text(&rep)), s(&ins::finish_record_text(&rep))]))
        }
        "record_lost" => {
            let w: Vec<J> = req["warnings"].as_array().map(|a| a.iter().map(pyjson::from_serde).collect()).unwrap_or_default();
            ok(json!(ins::record_lost(&w)))
        }
        "cause_of" => ok(s(&ins::cause_of(arg(req, "text"), arg(req, "cls")))),
        "ver" => {
            let v = |x: &[PyInt]| Value::Array(x.iter().map(int_json).collect());
            ok(json!({
                "ver": v(&ins::ver(arg(req, "s"))),
                "vkey": res(ins::vkey(arg(req, "s")), |k| v(&k)),
                "swapped": s(&ins::swapped(arg(req, "s"), arg(req, "label"))),
            }))
        }
        "win64" => {
            let (a, b) = ins::is_win64_dll(arg(req, "path"), req["least"].as_u64().unwrap_or(200_000));
            ok(json!([a, s(&b)]))
        }
        "foreign_addons" => ok(json!(ins::foreign_addons(arg(req, "keep")))),
        "preview_lines" => {
            let l = |k: &str| -> Vec<String> { req["pv"][k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() };
            let pv = ins::Preview {
                steps: l("steps"), writes: l("writes"), backups: l("backups"), removes: l("removes"),
                outside: l("outside"), blockers: l("blockers"), warnings: l("warnings"),
            };
            ok(strs(&ins::preview_lines(&pv)))
        }
        "failure" => {
            ins::forget_failures();
            ins::set_clock(Some(1000.0));
            let mk = |c: &Value, m: &Value| dlss5_core::py::err::PyErr::new(c.as_str().unwrap_or(""), m.as_str().unwrap_or(""));
            let mut out = Vec::new();
            for st in req["steps"].as_array().into_iter().flatten() {
                match st[0].as_str().unwrap_or("") {
                    "now" => ins::set_clock(st[1].as_f64()),
                    "note" => {
                        let mut e = mk(&st[2], &st[3]);
                        if st.get(4).is_some() {
                            e.cause = Some(Box::new(mk(&st[4], &st[5])));
                        }
                        ins::note_failure(st[1].as_str().unwrap_or(""), &e);
                    }
                    "clear" => ins::clear_failure(st[1].as_str().unwrap_or("")),
                    _ => out.push(s(&ins::last_failure(st[1].as_str().unwrap_or("")))),
                }
            }
            ins::set_clock(None);
            ins::forget_failures();
            ok(Value::Array(out))
        }
        "refuse" => {
            let g = game_of(&req["game"]);
            let o = ins::Options::from_json(&req["opt"]);
            let r = if req["which"].as_str() == Some("preflight") { ins::preflight(&g) } else { ins::refuse_first(&g, &o) };
            ok(match r {
                Ok(()) => json!("reached"),
                Err(e) => json!({"err": e.cls, "msg": s(&e.msg)}),
            })
        }
        "wave_b" => {
            let g = game_of(&req["game"]);
            let o = ins::Options::from_json(&req["opt"]);
            let root = g.install_dir();
            let per: Vec<Value> = ["dlssnr", "optiscaler", "reshade", "feeder", "bogus"]
                .iter()
                .map(|k| {
                    let v = match &o.own_files {
                        J::Dict(d) => d.get_str(k).cloned().unwrap_or(J::Null),
                        _ => J::Null,
                    };
                    json!([s(&ins::own_file_problem(k, &v, &g, &o)), ins::own(&o, k).map(|p| s(&p))])
                })
                .collect();
            let man = res(ins::previous_manifest(&root), |v| v.map(|j| j_value(&j)).unwrap_or(Value::Null));
            let tried = match ins::previous_manifest(&root) {
                Ok(Some(m)) => res(ins::tried_proxies(&m), |v| strs(&v)),
                Ok(None) => json!(null),
                Err(e) => json!({"err": e.cls}),
            };
            let (amd_t, amd_l) = ins::amd_switches(arg(req, "amd_ini"), o.hud_untouched, o.nr_off);
            ok(json!({
                "files": s(&ins::own_files_problem(&g, &o)), "per": per,
                "nr_off": s(&ins::nr_off_problem(&o)), "hud": ins::hud_applies(&g, &o), "look": ins::look_applies(&o),
                "launch": j_value(&ins::launch_crash(&root)),
                "offer": res(ins::crash_offer(&g), |(a, b)| json!([a, s(&b)])),
                "alt": res(ins::alternate_proxy(&g), |(a, b)| json!([a, s(&b)])),
                "man": man, "tried": tried,
                "choices": ins::proxy_choices(arg(req, "route"), arg(req, "api")),
                "amd": [s(&amd_t), amd_l],
                "switch": ins::nr_switch_of(&o.path),
            }))
        }
        "own_zip" => {
            // each side its own cache: a zip the other side made is not this side's
            let cache = std::path::Path::new(arg(req, "dir")).join("rs").join("cache");
            let fake = dlss5_net::fetch::Fake::new(json!({}), json!({"exc": {"cls": "URLError", "reason": "none"}}));
            ins::set_net(Some(dlss5_net::net::Net::new(Box::new(fake), cache, "".into())));
            let src = arg(req, "src");
            let e = ins::own_dlssnr_entry(src);
            let p = ins::own_package(src);
            let sha = |p: &str| match std::fs::read(p) {
                Ok(b) => dlss5_net::net::sha256_bytes(&b),
                Err(_) => String::new(),
            };
            ok(json!({
                "entry": res(e, |v| json!([s(v["label"].as_str().unwrap_or("")),
                                        s(&dlss5_core::py::path::name(v["url"].as_str().unwrap_or(""))),
                                        sha(v["url"].as_str().unwrap_or(""))])),
                "pkg": res(p, |v| json!([s(&dlss5_core::py::path::name(&v)), sha(&v)])),
            }))
        }
        "remember" => {
            let f = std::path::Path::new(arg(req, "dir")).join("rs").join("launch-crashes.json");
            let _ = std::fs::remove_file(&f);
            ins::set_wave_b_files(Some(f), None);
            let mut out = Vec::new();
            for st in req["steps"].as_array().into_iter().flatten() {
                let root = st[0].as_str().unwrap_or("");
                let r_ = ins::remember_launch_crash(root, st[1].as_f64().unwrap_or(0.0), st[2].as_str().unwrap_or(""),
                                                    st[3].as_str().unwrap_or(""));
                out.push(match r_ {
                    Ok(()) => j_value(&ins::launch_crash(root)),
                    Err(e) => json!({"err": e.cls}),
                });
            }
            let f = ins::launch_crashes_file();
            ok(json!({"steps": out, "file": std::fs::read(&f).map(|b| s(&String::from_utf8_lossy(&b))).unwrap_or(Value::Null)}))
        }
        "pre" => Some(json!({ "ok": side::pre(req) })),
        "uninstall" => Some(json!({ "ok": side::uninstall(req) })),
        "install" => Some(json!({ "ok": side::install(req) })),
        "update_all" => Some(json!({ "ok": side::update_all(req) })),
        "preview" => {
            let g = game_of(&req["game"]);
            let o = ins::Options::from_json(&req["opt"]);
            Some(res(ins::preview(&g, &o), |pv| pv_json(&pv)))
        }
        _ => None,
    }
}

#[path = "probe-installer/side.rs"]
mod side;

fn main() {
    serve(answer);
}
