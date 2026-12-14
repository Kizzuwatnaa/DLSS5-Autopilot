//! probe-diagnose: core/diagnose's questions, answered by the port.
//!
//! Every request may carry "machine": what the Python side patches
//! (STANDALONE_LOG, _layer_state, the watcher's RECORD, wincrash, vulkan,
//! gpu, prefs, chain._other_standalone, time.time). Values that JSON
//! cannot carry (NaN, huge ints) come as JSON text ("man", "rec") and are
//! read with json.loads on both sides.

use std::path::PathBuf;

use dlss5_core::probe::{err, ok, serve};
use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{self as pj, Dict, J};
use dlss5_diagnose as d;
use d::{evidence as ev, helper, layer, live, process, Finding, Machine, Report};
use serde_json::{json, Value};

struct Stub(Value);

impl Stub {
    fn s(&self, k: &str) -> String {
        self.0[k].as_str().unwrap_or("").to_string()
    }
    fn b(&self, k: &str) -> bool {
        self.0[k].as_bool().unwrap_or(false)
    }
}

impl Machine for Stub {
    fn standalone_log(&self) -> PyResult<String> {
        Ok(dlss5_core::py::path::pathlib_str(&self.s("standalone_log")))
    }
    fn layer_state(&self, _man: &J) -> PyResult<(bool, bool)> {
        let l = &self.0["layer"];
        Ok((l[0].as_bool().unwrap_or(true), l[1].as_bool().unwrap_or(true)))
    }
    fn user_data_roots(&self) -> Vec<String> {
        self.0["user_data_roots"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(dlss5_core::py::path::pathlib_str)).collect())
            .unwrap_or_default()
    }
    fn name_clash(&self) -> PyResult<Option<String>> {
        match &self.0["name_clash"] {
            Value::String(s) if s == "!err" => Err(PyErr::new("OSError", "x")),
            Value::String(s) => Ok(Some(s.clone())),
            _ => Ok(None),
        }
    }
    fn reaches_elevated(&self, _x64: bool) -> PyResult<bool> {
        Ok(self.b("reaches_elevated"))
    }
    fn start_flags(&self, _exe: &str) -> String {
        self.s("start_flags")
    }
    fn elevated(&self) -> bool {
        self.b("elevated")
    }
    fn driver_version(&self) -> Option<String> {
        self.0["driver"].as_str().map(str::to_string)
    }
    fn watch_record(&self) -> PathBuf {
        PathBuf::from(self.s("record"))
    }
    fn inspect(&self, _folder: &str, _ours: &Value, _exe: &str) -> PyResult<Vec<dlss5_watch::Sighting>> {
        if self.0["inspect_err"].as_bool().unwrap_or(false) {
            return Err(PyErr::new("OSError", "x"));
        }
        let sv = |v: &Value| -> Vec<String> {
            v.as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
        };
        Ok(self.0["sightings"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|x| dlss5_watch::Sighting {
                proc: dlss5_watch::Proc {
                    pid: x["proc"]["pid"].as_u64().unwrap_or(1) as u32,
                    ppid: x["proc"]["ppid"].as_u64().unwrap_or(0) as u32,
                    name: x["proc"]["name"].as_str().unwrap_or("").into(),
                    path: x["proc"]["path"].as_str().unwrap_or("").into(),
                },
                loaded: dlss5_watch::Loaded {
                    pid: x["loaded"]["pid"].as_u64().unwrap_or(1) as u32,
                    exe: x["loaded"]["exe"].as_str().unwrap_or("").into(),
                    paths: sv(&x["loaded"]["paths"]),
                    refused: x["loaded"]["refused"].as_str().unwrap_or("").into(),
                },
                ours: sv(&x["ours"]),
                elsewhere: sv(&x["elsewhere"]),
                missing: sv(&x["missing"]),
                graphics: sv(&x["graphics"]),
            })
            .collect())
    }
    fn installs(&self) -> PyResult<Vec<String>> {
        Ok(self.0["installs"]
            .as_array()
            .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
            .unwrap_or_default())
    }
    fn other_standalone(&self, _install_dir: &str) -> Option<Vec<String>> {
        self.0["other_standalone"]
            .as_array()
            .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
    }
    fn last_crash(&self, _exe: &str, _since: f64) -> Option<dlss5_wincrash::Crash> {
        let c = &self.0["crash"];
        if !c.is_object() {
            return None;
        }
        let f = |k: &str| c[k].as_str().unwrap_or("").to_string();
        Some(dlss5_wincrash::Crash {
            when: f("when"),
            exe: f("exe"),
            module: f("module"),
            code: f("code"),
            provider: f("provider"),
        })
    }
    fn now(&self) -> f64 {
        self.0["now"].as_f64().unwrap_or(0.0)
    }
}

fn arg<'a>(req: &'a Value, k: &str) -> &'a str {
    req[k].as_str().unwrap_or("")
}

fn pth(req: &Value, k: &str) -> String {
    dlss5_core::py::path::pathlib_str(arg(req, k))
}

/// A value sent as JSON text, read with json.loads.
fn jtext(req: &Value, k: &str) -> J {
    pj::loads(arg(req, k)).unwrap_or(J::Null)
}

/// The manifest: a dict, or the AttributeError man.get raises.
fn man(req: &Value) -> Result<Dict, Value> {
    match jtext(req, "man") {
        J::Dict(d) => Ok(d),
        _ => Err(err("AttributeError")),
    }
}

fn rep_in(req: &Value) -> Report {
    let r = &req["rep"];
    let mut rep = Report {
        ran: r["ran"].as_bool().unwrap_or(false),
        verdict: r["verdict"].as_str().unwrap_or("").into(),
        route: r["route"].as_str().unwrap_or("").into(),
        log_time: r["log_time"].as_str().unwrap_or("").into(),
        never_ran: r["never_ran"].as_bool().unwrap_or(false),
        no_record: r["no_record"].as_bool().unwrap_or(false),
        findings: Vec::new(),
    };
    for f in r["findings"].as_array().cloned().unwrap_or_default() {
        rep.findings.push(Finding::new(
            f[0].as_str().unwrap_or(""),
            f[1].as_str().unwrap_or(""),
            f[2].as_str().unwrap_or(""),
        ));
    }
    rep
}

fn rep_out(rep: &Report) -> Value {
    json!({
        "ran": rep.ran, "verdict": rep.verdict, "route": rep.route, "log_time": rep.log_time,
        "never_ran": rep.never_ran, "no_record": rep.no_record,
        "findings": rep.findings.iter().map(|f| json!([f.level, f.title, f.detail])).collect::<Vec<_>>(),
    })
}

fn py<T: serde::Serialize>(r: PyResult<T>) -> Value {
    match r {
        Ok(v) => ok(v),
        Err(e) => err(&e.cls),
    }
}

fn strs(req: &Value, k: &str) -> Vec<String> {
    req[k].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
}

fn run_json(r: &live::BridgeRun) -> Value {
    json!({
        "version": r.version, "attached": r.attached, "frames": r.frames, "first": r.first,
        "fps": r.fps, "unfocused": r.unfocused, "stop": r.stop, "stop_line": r.stop_line,
        "module": r.module, "path": r.path, "crashed": r.crashed, "called": r.called,
        "asked_none": r.asked_none, "on_d3d12": r.on_d3d12, "recorded": r.recorded,
        "refused": r.refused, "failed": r.failed,
    })
}

fn run_from(v: &Value) -> live::BridgeRun {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let b = |k: &str| v[k].as_bool().unwrap_or(false);
    live::BridgeRun {
        version: s("version"),
        attached: s("attached"),
        frames: v["frames"].as_i64().unwrap_or(0),
        first: s("first"),
        fps: s("fps"),
        unfocused: b("unfocused"),
        stop: s("stop"),
        stop_line: s("stop_line"),
        module: s("module"),
        path: s("path"),
        crashed: b("crashed"),
        called: b("called"),
        asked_none: b("asked_none"),
        on_d3d12: b("on_d3d12"),
        recorded: v["recorded"].as_i64().unwrap_or(0),
        refused: s("refused"),
        failed: v["failed"].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").into()).collect()).unwrap_or_default(),
    }
}

fn layer_ops(op: &str, req: &Value, m: &Stub) -> Option<Value> {
    Some(match op {
        "through_layer" => match man(req) {
            Ok(d) => ok(layer::through_layer(&d)),
            Err(e) => e,
        },
        "addon_in" => py(layer::addon_in(&jtext(req, "names"))),
        "layer_clash" => match man(req) {
            Ok(d) => ok(layer::layer_clash(m, &d)),
            Err(e) => e,
        },
        "layer_detail" => match man(req) {
            Ok(d) => py(layer::layer_detail(&strs(req, "loaded"), &strs(req, "missing"), &d, arg(req, "tense"))),
            Err(e) => e,
        },
        "dxvk_files" => match man(req) {
            Ok(d) => py(layer::dxvk_files(&d)),
            Err(e) => e,
        },
        _ => return None,
    })
}

fn helper_ops(op: &str, req: &Value) -> Option<Value> {
    let t = arg(req, "text");
    let h = arg(req, "htext");
    Some(match op {
        "session" => ok(helper::helper_session(t)),
        "excerpt" => ok(helper::helper_excerpt(t, req["n"].as_u64().unwrap_or(14) as usize)),
        "verdict" => {
            let mut rep = rep_in(req);
            let r = helper::helper_verdict(&mut rep, h);
            ok(json!([r, rep_out(&rep)]))
        }
        "clock" => ok(helper::clock(t)),
        "same_launch" => ok(helper::helper_same_launch(t, h, &pth(req, "feed"), &pth(req, "host"))),
        "fed" => {
            let mut rep = rep_in(req);
            let r = helper::fed_the_helper(&mut rep, t, h, req["stale"].as_bool().unwrap_or(false));
            ok(json!([r, rep_out(&rep)]))
        }
        _ => return None,
    })
}

fn process_ops(op: &str, req: &Value, m: &Stub) -> Option<Value> {
    Some(match op {
        "older" => ok(process::sighting_is_older_than_the_last_launch(&pth(req, "dir"), &jtext(req, "at"))),
        "loaded_note" => match man(req) {
            Ok(d) => {
                let mut rep = rep_in(req);
                match process::loaded_note(m, &pth(req, "dir"), &d, &mut rep) {
                    Ok(()) => ok(rep_out(&rep)),
                    Err(e) => err(&e.cls),
                }
            }
            Err(e) => e,
        },
        "route_owns" => ok(process::route_owns(arg(req, "name"), arg(req, "route"))),
        "foreign_hooks" => ok(process::foreign_hooks(&strs(req, "loaded"), arg(req, "route"))),
        "name_foreign_hooks" => {
            let mut rep = rep_in(req);
            process::name_foreign_hooks(&mut rep, &strs(req, "foreign"));
            ok(rep_out(&rep))
        }
        _ => return None,
    })
}

fn live_ops(op: &str, req: &Value) -> Option<Value> {
    let t = arg(req, "text");
    Some(match op {
        "bridge_text" => ok(live::bridge_text(
            &pth(req, "path"),
            req["head"].as_u64().unwrap_or(65_536),
            req["tail"].as_u64().unwrap_or(1_000_000),
        )),
        "session" => ok(live::bridge_session(t)),
        "read_bridge" => ok(live::read_bridge(t).as_ref().map(run_json)),
        "drop_carried" => ok(live::drop_carried(t)),
        "own" => ok(live::own(t)),
        "quote" => ok(live::quote(t, req["width"].as_u64().unwrap_or(160) as usize)),
        "tied" => ok(live::tied(t, arg(req, "rtext"))),
        "bridge_run" => ok(live::bridge_run(&pth(req, "dir"), arg(req, "rtext")).as_ref().map(run_json)),
        "verdict" => {
            let mut rep = rep_in(req);
            let run = run_from(&req["run"]);
            let r = live::bridge_verdict(
                &mut rep,
                &run,
                arg(req, "panel"),
                arg(req, "rtext"),
                req["synthetic"].as_bool().unwrap_or(false),
            );
            ok(json!([r, rep_out(&rep)]))
        }
        "excerpt" => ok(live::bridge_excerpt(
            t,
            req["n"].as_u64().unwrap_or(6) as usize,
            req["budget"].as_u64().unwrap_or(900) as usize,
            req["width"].as_u64().unwrap_or(200) as usize,
        )),
        _ => return None,
    })
}

fn evidence_ops(op: &str, req: &Value, _m: &Stub) -> Option<Value> {
    let t = arg(req, "text");
    Some(match op {
        "strip_ngx" => ok(ev::strip_ngx(t)),
        "upstream_named" => ok(ev::upstream_named(t)),
        "standalone_named" => ok(ev::standalone_named(t)),
        "area" => ok(ev::area(t).to_string()),
        "biggest" => ok(ev::biggest(&strs(req, "sizes"))),
        "near" => py(ev::near(arg(req, "a"), arg(req, "b"), req["tol"].as_f64().unwrap_or(0.10))),
        "tail" => ok(ev::tail(&pth(req, "path"), req["limit"].as_u64().unwrap_or(ev::TAIL_FEED))),
        "last_session" => ok(ev::last_session(t)),
        "last_feed_session" => ok(ev::last_feed_session(t)),
        "attached" => ok(ev::attached(t)),
        "reshade_died_early" => ok(ev::reshade_died_early(t)),
        "nrpre_picks" => ok(ev::nrpre_picks(&strs(req, "lines"))),
        "same_launch" => ok(ev::same_launch(&pth(req, "a"), &pth(req, "b"), req["tol"].as_f64().unwrap_or(300.0))),
        "fault_chain" => ok(ev::fault_chain(t, req["kind"].as_str())),
        "in_" => ok(ev::in_(t, &strs(req, "group").iter().map(String::as_str).collect::<Vec<_>>())),
        "family" => ok(ev::family(t)),
        "installed_at" => ok(ev::installed_at(&pth(req, "dir"))),
        "manifest_file" => ok(ev::manifest_file(&pth(req, "dir"))),
        "live_evidence" | "remembered" | "opti_sighting" | "wrong_api" | "starter" | "not_drawing"
        | "layer_gone" | "stale_install" | "addon_switch" | "crash_verdict" | "net_stop"
        | "shader_failures" | "no_log_written" | "layer_not_reached" => {
            let man = match man(req) {
                Ok(d) => d,
                Err(e) => return Some(e),
            };
            let mut rep = rep_in(req);
            let dir = pth(req, "dir");
            let r: PyResult<Value> = match op {
                "live_evidence" => ev::live_evidence(_m, &dir, &man, &mut rep).map(Value::from),
                "remembered" => ev::remembered_evidence(_m, &dir, &man, &mut rep, jtext(req, "seen")).map(Value::from),
                "opti_sighting" => {
                    ev::opti_sighting(_m, &dir, &man, &mut rep, req["logging_on"].as_bool().unwrap_or(false)).map(Value::from)
                }
                "wrong_api" => {
                    let gr = if req["graphics"].is_null() { None } else { Some(jtext(req, "graphics")) };
                    Ok(Value::from(ev::wrong_api_verdict(&dir, &man, &mut rep, arg(req, "running"), arg(req, "app"), gr.as_ref(), arg(req, "when"))))
                }
                "starter" => Ok(Value::from(ev::starter_verdict(&dir, &man, &mut rep, arg(req, "running"), arg(req, "when"), &jtext(req, "modules"), &jtext(req, "graphics")))),
                "not_drawing" => Ok(Value::from(ev::not_drawing_yet(&man, &mut rep, arg(req, "running"), arg(req, "when"), &jtext(req, "modules"), &jtext(req, "graphics")))),
                "layer_gone" => ev::layer_gone(_m, &man).map(|x| json!(x)),
                "stale_install" => {
                    ev::stale_install(&mut rep, &man);
                    Ok(Value::Null)
                }
                "addon_switch" => Ok(Value::from(ev::addon_switch(&dir, &mut rep))),
                "crash_verdict" => Ok(Value::from(ev::crash_verdict(&mut rep, arg(req, "text")))),
                "net_stop" => Ok(Value::from(ev::net_stop(&mut rep, arg(req, "text")))),
                "shader_failures" => {
                    ev::shader_failures(arg(req, "text"), arg(req, "tech"), &mut rep);
                    Ok(Value::Null)
                }
                "no_log_written" => Ok(Value::from(ev::no_log_written(&mut rep, arg(req, "running"), arg(req, "when"), &strs(req, "ours"), arg(req, "app")))),
                _ => Ok(Value::from(ev::layer_not_reached(&mut rep, arg(req, "running"), arg(req, "when"), arg(req, "app")))),
            };
            match r {
                Ok(v) => ok(json!([v, rep_out(&rep)])),
                Err(e) => err(&e.cls),
            }
        }
        "not_ngx_runtimes" => py(ev::not_ngx_runtimes(&jtext(req, "paths")).map(|v| pj::to_serde(&J::List(v)))),
        "same_dir" => ok(ev::same_dir(arg(req, "a"), arg(req, "b"))),
        "relpath" => py(dlss5_core::py::path::relpath(arg(req, "a"), arg(req, "b"))),
        "commonpath" => py(dlss5_core::py::path::commonpath(&strs(req, "paths"))),
        "loaded_block" => py(ev::loaded_block(_m, Some(&pth(req, "dir")))),
        "process_says_not_dxgi" => match man(req) {
            Ok(d) => {
                let gr = if req["graphics"].is_null() { None } else { Some(jtext(req, "graphics")) };
                ok(ev::process_says_not_dxgi(&d, gr.as_ref()))
            }
            Err(e) => e,
        },
        "engine_says_not_dxgi" => match man(req) {
            Ok(d) => ok(ev::engine_says_not_dxgi(&pth(req, "dir"), &d)),
            Err(e) => e,
        },
        "launcher_installed" => ok(ev::launcher_installed("", t)),
        "route_from_files" => ok(ev::route_from_files(&pth(req, "dir"))),
        "anything_of_ours" => ok(ev::anything_of_ours(&pth(req, "dir"))),
        "exc_line" => ok(ev::exc_line(t)),
        "install_crash" => ok(ev::install_crash(t)),
        "net_cause" => ok(ev::net_cause(t)),
        "route" => ok(pj::to_serde(&ev::route(&pth(req, "dir")))),
        "fresh" => ok(ev::fresh(&pth(req, "path"), req["since"].as_f64().unwrap_or(0.0))),
        "addons" | "missing_addons" | "missing_core" | "dxvk_gone" | "feed_shaders" => match man(req) {
            Ok(d) => {
                let dir = pth(req, "dir");
                match op {
                    "addons" => py(ev::addons(&d)),
                    "missing_addons" => py(ev::missing_addons(&dir, &d)),
                    "missing_core" => py(ev::missing_core(&dir, &d)),
                    "dxvk_gone" => py(ev::dxvk_gone(&dir, &d)),
                    _ => py(ev::feed_shaders(Some(&dir), Some(&d))),
                }
            }
            Err(e) => e,
        },
        "opti_log" => ok(ev::opti_log(&pth(req, "dir"))),
        "user_data_names" => ok(ev::user_data_names(&pth(req, "dir"), arg(req, "exe"))),
        "game_ran" => ok(ev::game_ran(_m, &pth(req, "dir"), arg(req, "exe"), req["since"].as_f64().unwrap_or(0.0), &strs(req, "ours"))),
        "windows_crash" => ok(ev::windows_crash(_m, &pth(req, "dir"), arg(req, "exe")).map(|(c, (a, b))| {
            json!([[c.when, c.exe, c.module, c.code, c.provider], [a, b]])
        })),
        "manifest" => ok(pj::dumps(&J::Dict(ev::manifest(&pth(req, "dir"))), None, true).unwrap_or_default()),
        _ => return None,
    })
}

fn routes_ops(op: &str, req: &Value, m: &Stub) -> Option<Value> {
    use d::routes as r;
    let t = arg(req, "text");
    let man_opt = || -> Result<Option<Dict>, Value> {
        if req["man"].is_null() {
            Ok(None)
        } else {
            man(req).map(Some)
        }
    };
    Some(match op {
        "last_run" => ok(r::last_run(t)),
        "is_note" => ok(r::is_note(t)),
        "one_frame" => ok(r::one_frame(t)),
        "section" => ok(r::section(t, arg(req, "name"))),
        "overlay_key" => ok(r::overlay_key(arg(req, "default"))),
        "check_inputs" => {
            let mut rep = rep_in(req);
            r::check_inputs(t, arg(req, "upscaler"), &mut rep);
            ok(rep_out(&rep))
        }
        "display_filter_window" => match man(req) {
            Ok(d) => ok(r::display_filter_window(&d, &pth(req, "dir"))),
            Err(e) => e,
        },
        "opti_checklist" => match man(req) {
            Ok(d) => py(r::opti_checklist(m, &pth(req, "dir"), &d)),
            Err(e) => e,
        },
        "optiscaler" | "remix" | "uplift" | "upstream" | "standalone" => {
            let mo = match man_opt() {
                Ok(x) => x,
                Err(e) => return Some(e),
            };
            let mut rep = rep_in(req);
            let dir = pth(req, "dir");
            let dir_opt = if req["dir"].is_null() { None } else { Some(dir.as_str()) };
            let since = req["since"].as_f64().unwrap_or(0.0);
            let res: PyResult<()> = match op {
                "optiscaler" => r::analyse_optiscaler(m, &dir, &mut rep, since, mo.as_ref()),
                "remix" => r::analyse_remix(&dir, &mut rep, since, mo.as_ref().unwrap_or(&Dict::new())),
                "uplift" => {
                    r::analyse_uplift(&mut rep, arg(req, "rtext"), dir_opt);
                    Ok(())
                }
                "upstream" => r::analyse_upstream(&mut rep, arg(req, "rtext")),
                _ => r::analyse_standalone(m, &mut rep, since, req["reshade_ran"].as_bool().unwrap_or(false), dir_opt, mo.as_ref()),
            };
            match res {
                Ok(()) => ok(rep_out(&rep)),
                Err(e) => err(&e.cls),
            }
        }
        _ => return None,
    })
}

fn game_from(v: &Value) -> Option<dlss5_games::games::Game> {
    if !v.is_object() {
        return None;
    }
    let mut gm = dlss5_games::games::Game::new(
        dlss5_games::games::Name::J(pj::from_serde(&v["name"])),
        &dlss5_core::py::path::pathlib_str(v["folder"].as_str().unwrap_or("")),
        "Manual",
    );
    gm.exe = v["exe"].as_str().map(dlss5_core::py::path::pathlib_str);
    gm.bitness = pj::from_serde(&v["bitness"]);
    if !v["api"].is_null() {
        gm.api = pj::from_serde(&v["api"]);
    }
    if !v["api_why"].is_null() {
        gm.api_why = pj::from_serde(&v["api_why"]);
    }
    if !v["kind"].is_null() {
        gm.kind = pj::from_serde(&v["kind"]);
    }
    Some(gm)
}

fn crash_from(v: &Value) -> Option<dlss5_wincrash::Crash> {
    if !v.is_object() {
        return None;
    }
    let f = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Some(dlss5_wincrash::Crash { when: f("when"), exe: f("exe"), module: f("module"), code: f("code"), provider: f("provider") })
}

fn body_ops(op: &str, req: &Value, m: &Stub) -> Option<Value> {
    use d::body as b;
    let t = arg(req, "text");
    let opt = |k: &str| req[k].as_str().map(dlss5_core::py::path::pathlib_str);
    Some(match op {
        "reshade_excerpt" => ok(b::reshade_excerpt(t, req["n"].as_u64().unwrap_or(25) as usize, req["budget"].as_u64().unwrap_or(1500) as usize)),
        "keyed_lines" => {
            let kind: Box<dyn Fn(&str) -> String> = match arg(req, "kind") {
                "opti" => Box::new(b::opti_kind),
                "feed" => Box::new(b::feed_kind),
                _ => Box::new(b::standalone_kind),
            };
            ok(b::keyed_lines(
                t,
                &*kind,
                req["n"].as_u64().unwrap_or(20) as usize,
                req["budget"].as_u64().unwrap_or(900) as usize,
                req["width"].as_u64().unwrap_or(200) as usize,
            ))
        }
        "kinds" => ok(json!([b::standalone_kind(t), b::opti_kind(t), b::feed_kind(t)])),
        "last_lines" => ok(b::last_lines(t, req["n"].as_u64().unwrap_or(15) as usize, None, req["width"].as_u64().unwrap_or(200) as usize)),
        "block" => ok(b::block(arg(req, "title"), &strs(req, "lines"), req["budget"].as_u64().unwrap_or(900) as usize)),
        "their_provider" => match man(req) {
            Ok(dd) => py(b::their_provider(&pth(req, "dir"), arg(req, "prov"), &dd)),
            Err(e) => e,
        },
        "dlss_record_root" => ok(b::dlss_record_root(&pth(req, "dir"), opt("game_root").as_deref())),
        "presence" => match man(req) {
            Ok(dd) => py(b::presence(m, &pth(req, "dir"), &dd, arg(req, "route"), opt("game_root").as_deref())),
            Err(e) => e,
        },
        "tool_log_lines" => ok(b::tool_log_lines(t, arg(req, "game_name"), arg(req, "dir"), req["n"].as_u64().unwrap_or(15) as usize)),
        "has_dial" => ok(b::has_dial(game_from(&req["game"]).as_ref(), arg(req, "route"))),
        "work_area" => ok(b::work_area(opt("dir").as_deref(), arg(req, "route"), game_from(&req["game"]).as_ref())),
        "contract" => ok(b::contract(opt("dir").as_deref(), arg(req, "route"))),
        "said_started" => ok(b::said_started(t)),
        "event_line" => ok(b::event_line(crash_from(&req["crash"]).as_ref())),
        "event_module" => ok(b::event_module(t)),
        "refused_reason" => ok(b::refused_reason(m, &pth(req, "dir"))),
        "anticheat_named" => ok(b::anticheat_named(&pth(req, "dir"), opt("folder").as_deref())),
        "answered" => {
            let mut rep = rep_in(req);
            b::answered(&mut rep, arg(req, "started"), &strs(req, "presence"), arg(req, "kind"), arg(req, "event"), arg(req, "protected"), arg(req, "anticheat"));
            ok(rep_out(&rep))
        }
        "start_lines" => ok(b::start_lines(m, game_from(&req["game"]).as_ref())),
        "issue_url" => ok(b::issue_url(arg(req, "repo"), arg(req, "title"), arg(req, "body"), req["limit"].as_u64().unwrap_or(7800) as usize, req["pasted"].as_bool().unwrap_or(true))),
        "issue_body" => {
            let gm = game_from(&req["game"]);
            let rep = if req["rep"].is_null() { None } else { Some(rep_in(req)) };
            let answers = match &req["answers"] {
                Value::Object(_) => match pj::from_serde(&req["answers"]) {
                    J::Dict(dd) => Some(dd),
                    _ => None,
                },
                _ => None,
            };
            let cr = crash_from(&req["crash"]);
            ok(b::issue_body(
                m,
                arg(req, "version"),
                arg(req, "gpu_name"),
                &pj::from_serde(&req["sm"]),
                arg(req, "driver"),
                gm.as_ref(),
                arg(req, "route"),
                rep.as_ref(),
                arg(req, "tail"),
                arg(req, "log_path"),
                req["dir"].as_str(),
                arg(req, "last_error"),
                arg(req, "session_error"),
                answers.as_ref(),
                cr.as_ref(),
            ))
        }
        _ => return None,
    })
}

fn chain_ops(op: &str, req: &Value, m: &Stub) -> Option<Value> {
    use d::{body as b, chain as c};
    Some(match op {
        "replay" => {
            let a = &req["args"];
            let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
            let dir = pth(req, "dir");
            let rep = match c::analyse(m, &dir, &s("last_error")) {
                Ok(r) => r,
                Err(e) => return Some(err(&e.cls)),
            };
            let first = rep_out(&rep);
            let mut ans = rep.clone();
            let pres: Vec<String> =
                a["presence"].as_array().map(|v| v.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default();
            b::answered(&mut ans, &s("started"), &pres, &s("kind"), &s("event"), &s("refused"), &s("anticheat"));
            let gm = game_from(&a["game"]);
            let mut answers = Dict::new();
            answers.set(J::s("started"), J::Str(s("started")));
            answers.set(J::s("happened"), J::s("x"));
            let body = b::issue_body(
                m,
                "2.1.1",
                "NVIDIA GeForce RTX 4060 Ti",
                &J::Int(dlss5_core::py::int::PyInt::from_i64(89)),
                "621.40",
                gm.as_ref(),
                &s("route"),
                Some(&rep),
                "",
                r"C:\x\autopilot.log",
                Some(arg(req, "dir")),
                &s("last_error"),
                "",
                Some(&answers),
                None,
            );
            ok(json!({"analyse": first, "answered": rep_out(&ans), "body": body}))
        }
        "analyse" => match c::analyse(m, &pth(req, "dir"), arg(req, "last_error")) {
            Ok(r) => ok(rep_out(&r)),
            Err(e) => err(&e.cls),
        },
        "addon_voices" => ok(c::addon_voices(arg(req, "text"), arg(req, "route"))),
        _ => return None,
    })
}

fn main() {
    serve(|op, req| {
        let m = Stub(req["machine"].clone());
        let (module, f) = op.split_once('.').unwrap_or(("", op));
        match module {
            "layer" => layer_ops(f, req, &m),
            "helper" => helper_ops(f, req),
            "process" => process_ops(f, req, &m),
            "live" => live_ops(f, req),
            "evidence" => evidence_ops(f, req, &m),
            "routes" => routes_ops(f, req, &m),
            "body" => body_ops(f, req, &m),
            "chain" => chain_ops(f, req, &m),
            _ => None,
        }
    });
}
