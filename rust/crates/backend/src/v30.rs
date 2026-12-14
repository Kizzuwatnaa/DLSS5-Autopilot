//! The 3.0 core calls by Python name: benchmark, the in-game probe, the
//! share card, settings codes, repair / rollback / crash protection, launch
//! arguments and the launchers, the Deck's streaming server, DLSS 5 on any
//! window, CheekyFoveatedDLSS, the amd route's card check, the clip, and
//! the community calls the 2.x page added after the table was diffed.
//!
//! The names the game page asks through its Core are in `calls::NAMES`
//! (the table _tools/rustdiff/backend.py records on the Python side);
//! `V30_NAMES` holds the others: the window's pages (deck, vr, video) and
//! the readers the page computes itself, registered for any caller. The
//! test checks every name the window's crates pass to c / call / call_with
//! against NAMES + WINDOW_NAMES + V30_NAMES.

use std::cell::RefCell;
use std::path::Path;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{from_serde, to_serde, J};
use dlss5_ctl_game::{pstr, truthy};
use dlss5_games::Game;
use serde_json::{json, Map, Value as V};

use crate::calls::{self, Cb};
use crate::*;

/// The names `v30` answers that are not in `calls::NAMES`.
pub const V30_NAMES: &[&str] = &[
    "autopilot.probe_verdict",
    "benchmark.available", "benchmark.probe_failed",
    "dlss.built_in_nr", "dlss.built_in_nr_note",
    "installer.headset_only",
    "mirror.default_dir", "mirror.prepare", "mirror.ready", "mirror.running_game", "mirror.start",
    "mirror.targets",
    "openxr.cheeky_layers",
    "probe.state", "probe.user_answer", "probe.vram_line", "probe.vram_tight",
    "reshade_ini.write_highlight_protect",
    "setcode.decode", "setcode.encode",
    "stream.add_game", "stream.detect", "stream.notes", "stream.remove_game",
];

/// These act on the machine at once (a launch, a download, a recording, an
/// install, Steam's shortcut list, a server's app list, a card in Pictures): the test checks
/// them by their arm and never calls them.
pub const V30_ACTS: &[&str] = &[
    "autopilot.steam_shortcut", "clip.record", "installer.repair", "installer.rollback", "mirror.prepare",
    "mirror.start", "sharecard.make", "stream.add_game", "stream.remove_game",
];

fn arg(args: &[V], i: usize) -> &V {
    args.get(i).unwrap_or(&V::Null)
}

/// keyword `k`: out of a trailing object at `i`, else the positional value
/// there (the page passes either shape)
fn kw_or<'a>(args: &'a [V], i: usize, k: &str) -> &'a V {
    match arg(args, i) {
        V::Object(m) => m.get(k).unwrap_or(&V::Null),
        x => x,
    }
}

fn opt_s(v: &V) -> Option<String> {
    match v {
        V::Null => None,
        x => Some(pstr(x)),
    }
}

fn opt_f(v: &V) -> Option<f64> {
    match v {
        V::Bool(_) => None,
        x => x.as_f64(),
    }
}

fn game(args: &[V], i: usize) -> PyResult<Game> {
    match arg(args, i) {
        V::Object(_) => Ok(game_of(arg(args, i))),
        _ => Err(PyErr::new("AttributeError", "'NoneType' object has no attribute 'install_dir'")),
    }
}

/// probe's dict argument; Python's d.get on anything else is AttributeError
fn heart(args: &[V], i: usize) -> PyResult<Map<String, V>> {
    match arg(args, i) {
        V::Object(m) => Ok(m.clone()),
        x => Err(PyErr::new("AttributeError", format!("'{}' object has no attribute 'get'", dlss5_core::py::val::type_name(x)))),
    }
}

fn pair(a: impl Into<V>, b: impl Into<V>) -> V {
    V::Array(vec![a.into(), b.into()])
}

fn s_or_null(s: Option<String>) -> V {
    s.map(V::String).unwrap_or(V::Null)
}

fn code_err(m: &str) -> PyErr {
    PyErr::new("CodeError", m)
}

/// stream.Server as dataclasses.asdict
pub fn server_json(s: &dlss5_stream::Server) -> V {
    json!({"kind": s.kind, "folder": s.folder, "exe": s.exe, "config": s.config, "apps": s.apps, "conf": s.conf,
           "version": s.version, "service": s.service, "running": s.running})
}

pub fn server_of(v: &V) -> Option<dlss5_stream::Server> {
    if !v.is_object() {
        return None;
    }
    let s = |k: &str| v.get(k).map(pstr).unwrap_or_default();
    let b = |k: &str| v.get(k).map(truthy).unwrap_or(false);
    Some(dlss5_stream::Server {
        kind: s("kind"),
        folder: s("folder"),
        exe: s("exe"),
        config: s("config"),
        apps: s("apps"),
        conf: s("conf"),
        version: s("version"),
        service: b("service"),
        running: b("running"),
    })
}

fn change_json(c: &dlss5_stream::Change) -> V {
    json!({"ok": c.ok, "action": c.action, "message": c.message, "backup": c.backup, "steps": c.steps})
}

fn stream_game(g: &Game) -> dlss5_stream::GameRef {
    dlss5_stream::GameRef { name: g.name.py_str(), folder: g.folder.clone(), exe: g.exe.clone() }
}

fn no_server() -> PyErr {
    PyErr::new("AttributeError", "'NoneType' object has no attribute 'apps'")
}

impl Backend {
    /// One 3.0 call, or None when `name` is not one of them.
    pub(crate) fn v30(&self, name: &str, args: &[V], cb: Cb<'_>) -> Option<PyResult<V>> {
        if !V30_NAMES.contains(&name) && !calls::NAMES.contains(&name) {
            return None;
        }
        Some(self.v30_call(name, args, cb))
    }

    /// installer.repair / installer.rollback: an install with the folder's
    /// own record, its events through the callback as installer.install's.
    fn job(&self, name: &str, g: &Game, cb: Cb<'_>) -> PyResult<V> {
        use dlss5_installer as ins;
        let cb = RefCell::new(cb);
        let mut rep = None;
        let mut step = |i: usize, n: usize, s: &str| (cb.borrow_mut())("step", vec![json!(i), json!(n), json!(s)]).map(|_| ());
        let mut prog = |x: i64, m: &str| {
            let _ = (cb.borrow_mut())("prog", vec![json!(x), json!(m)]);
        };
        let mut log = |t: &str| {
            let _ = (cb.borrow_mut())("log", vec![json!(t)]);
        };
        if name == "installer.repair" {
            ins::repair(g, &mut step, &mut prog, &mut log, &mut rep)?;
        } else {
            ins::rollback(g, &mut step, &mut prog, &mut log, &mut rep)?;
        }
        Ok(report_json(&rep.unwrap_or_default()))
    }

    fn v30_call(&self, name: &str, args: &[V], cb: Cb<'_>) -> PyResult<V> {
        use dlss5_installer as ins;
        let p = |i: usize| pstr(arg(args, i));
        Ok(match name {
            // ---------------------------------------------------- autopilot
            "autopilot.steam_running" => json!(dlss5_autopilot::steam_running()),
            "autopilot.shortcut_files" => json!(dlss5_autopilot::shortcut_files()),
            "autopilot.steam_shortcut" => {
                let g = game(args, 1)?;
                let (ok, said) = dlss5_autopilot::steam_shortcut(&p(0), &g, truthy(arg(args, 2)));
                pair(ok, said)
            }
            "autopilot.launch_line" => json!(dlss5_autopilot::launch_line(&game(args, 0)?)),
            "autopilot.playnite_action" => {
                let mut m = Map::new();
                for (k, x) in dlss5_autopilot::playnite_action(&game(args, 0)?) {
                    m.insert(k.to_string(), json!(x));
                }
                V::Object(m)
            }
            "autopilot.probe_verdict" => match dlss5_autopilot::probe_verdict(&game(args, 0)?) {
                Some((ok, note)) => pair(ok, note),
                None => V::Null,
            },

            // ---------------------------------------------------- benchmark
            "benchmark.request" => {
                let secs = match arg(args, 2) {
                    V::Null => dlss5_benchmark::DEFAULT_SECONDS,
                    V::Number(n) => n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64),
                    _ => {
                        let m = format!("a benchmark runs {} to {} seconds", dlss5_benchmark::MIN_SECONDS, dlss5_benchmark::MAX_SECONDS);
                        return Err(PyErr::new("ValueError", m));
                    }
                };
                json!(dlss5_benchmark::request(&p(0), opt_s(arg(args, 1)).as_deref(), secs, None)?)
            }
            "benchmark.cancel" => json!(dlss5_benchmark::cancel(&p(0), opt_s(arg(args, 1)).as_deref())),
            "benchmark.state" => {
                let (st, res, why) = dlss5_benchmark::state(&p(0), opt_s(arg(args, 1)).as_deref(), opt_f(kw_or(args, 2, "since")), None);
                json!([st, res.as_ref().map(to_serde).unwrap_or(V::Null), why])
            }
            "benchmark.remember" => {
                let r = match arg(args, 1) {
                    V::Null => None,
                    x => Some(from_serde(x)),
                };
                json!(dlss5_benchmark::remember(&p(0), r.as_ref(), &p(2)))
            }
            "benchmark.available" => json!(arg(args, 0).as_str().map(dlss5_benchmark::available).unwrap_or(false)),
            "benchmark.probe_failed" => s_or_null(dlss5_benchmark::probe_failed(arg(args, 0), arg(args, 1))),

            // ---------------------------------------------------- the clip
            "clip.record" => {
                let secs = opt_f(kw_or(args, 1, "seconds")).unwrap_or(dlss5_clip::DEFAULT_SECONDS);
                let videos = match arg(args, 1) {
                    V::Object(m) => m.get("videos").and_then(opt_s),
                    _ => opt_s(arg(args, 2)),
                };
                let out = dlss5_clip::record(&p(0), secs, videos.as_deref(), &mut |t: &str| {
                    let _ = cb("log", vec![json!(t)]);
                })?;
                json!(out)
            }

            // ---------------------------------------------------- community
            "community.page_settings" => {
                let s = match arg(args, 0) {
                    V::Null => None,
                    x => Some(from_serde(x)),
                };
                to_serde(&dlss5_dlss::community::page_settings(s.as_ref(), &p(1)))
            }
            "community.settings_of" => to_serde(&dlss5_dlss::community::settings_of(&from_serde(arg(args, 0)), &p(1))),
            "community.untried_note" => {
                let g = community_game(&game(args, 1)?);
                json!(dlss5_dlss::community::untried_note(&from_serde(arg(args, 0)), &g, &p(2))?)
            }
            "community.worked_settings" => {
                let g = community_game(&game(args, 1)?);
                let (s, n, of) = dlss5_dlss::community::worked_settings(&from_serde(arg(args, 0)), &g, &p(2));
                json!([to_serde(&s), to_serde(&J::Int(n)), to_serde(&J::Int(of))])
            }

            // ---------------------------------------------------- dlss
            "dlss.built_in_nr" => {
                let ev: Option<Vec<String>> = kw_or(args, 2, "evidence").as_array().map(|a| a.iter().map(pstr).collect());
                json!(dlss5_dlss::built_in_nr(&p(0), &p(1), ev.as_deref())?)
            }
            "dlss.built_in_nr_note" => json!(dlss5_dlss::built_in_nr_note(kw_or(args, 0, "sm").as_i64())),

            // ---------------------------------------------------- gpu
            "gpu.amd_card" => {
                let (n, a) = dlss5_gpu::amd_card();
                pair(s_or_null(n), a.map(|x| json!(x)).unwrap_or(V::Null))
            }
            "gpu.amd_refusal" => {
                let (n, a) = (opt_s(arg(args, 0)), opt_s(arg(args, 1)));
                s_or_null(dlss5_gpu::amd_refusal(n.as_deref(), a.as_deref()))
            }

            // ---------------------------------------------------- installer
            "installer.game_updated" => {
                let u = ins::game_updated(&game(args, 0)?);
                json!({"updated": u.updated, "gone": u.gone, "offer": u.offer, "text": u.text})
            }
            "installer.repair" | "installer.rollback" => {
                let g = game(args, 0)?;
                self.job(name, &g, cb)?
            }
            "installer.rollback_check" => {
                let (ok, vers, missing, text) = ins::rollback_check(&game(args, 0)?)?;
                json!({"ok": ok, "versions": to_serde(&J::Dict(vers)), "missing": missing, "text": text})
            }
            "installer.worked_versions" => to_serde(&ins::worked_versions(&p(0))),
            // [game] -> [name, why]; ("", "") with nothing to try
            "installer.alternate_proxy" => {
                let (n, why) = ins::alternate_proxy(&game(args, 0)?)?;
                json!([n, why])
            }
            // [kind, path, game, Options json] -> why the file cannot stand in, or ""
            "installer.own_file_problem" => {
                let opt = dlss5_installbase::Options::from_json(arg(args, 3));
                json!(ins::own_file_problem(&p(0), &from_serde(arg(args, 1)), &game(args, 2)?, &opt))
            }
            "gpu.list_adapters" => json!(dlss5_gpu::list_adapters()),
            "gpu.second_gpu_nr" => dlss5_gpu::second_gpu_nr(arg(args, 0).as_array().map(|a| a.as_slice()).unwrap_or(&[])),
            // [data, game, offer|null, klass, driver] -> [route]
            "community.untried_routes" => {
                let g = community_game(&game(args, 1)?);
                let offer: Option<Vec<String>> = arg(args, 2).as_array().map(|a| a.iter().map(pstr).collect());
                json!(dlss5_dlss::community::untried_routes(&from_serde(arg(args, 0)), &g, offer.as_deref(), &p(3), &p(4))?)
            }
            "installer.crash_offer" => {
                let (offer, text) = ins::crash_offer(&game(args, 0)?)?;
                json!({"offer": offer, "text": text})
            }
            "installer.remember_working" => {
                let src = match kw_or(args, 1, "source") {
                    V::Null => String::new(),
                    x => pstr(x),
                };
                to_serde(&ins::remember_working(&p(0), &src))
            }
            "installer.headset_only" => {
                json!(ins::headset_only(&game(args, 0)?, &dlss5_installbase::Options::from_json(arg(args, 1))))
            }

            // ---------------------------------------------------- DLSS 5 on any window
            "mirror.default_dir" => json!(dlss5_mirror::default_dir()),
            "mirror.ready" => json!(dlss5_mirror::ready(&p(0))),
            "mirror.running_game" => json!(dlss5_mirror::running_game()),
            "mirror.targets" => json!(dlss5_mirror::targets()),
            "mirror.prepare" => {
                let g = dlss5_mirror::prepare(&p(0), &mut |t: &str| {
                    let _ = cb("log", vec![json!(t)]);
                })?;
                game_json(&g)
            }
            "mirror.start" => json!(dlss5_mirror::start(&p(0), &p(1))?),

            // ---------------------------------------------------- the rest
            "openxr.cheeky_layers" => {
                V::Array(ins::openxr().cheeky_layers().into_iter().map(|(path, v)| pair(path, v)).collect())
            }
            "pe.cheeky_warning" => json!(dlss5_core::pe::cheeky_warning(Path::new(&p(0)))),
            "prefs.launch_args" => json!(dlss5_prefs::launch_args(&p(0)).map_err(calls::ec)?),
            "prefs.set_launch_args" => json!(dlss5_prefs::set_launch_args(&p(0), &p(1)).map_err(calls::ec)?),

            "probe.read" => {
                let since = opt_f(kw_or(args, 1, "since"));
                let pid = match arg(args, 1) {
                    V::Object(m) => m.get("pid").and_then(|x| x.as_i64()),
                    _ => arg(args, 2).as_i64(),
                };
                dlss5_probe::read(&p(0), since, pid).map(V::Object).unwrap_or(V::Null)
            }
            "probe.state" => {
                let d = heart(args, 0)?;
                let route = match kw_or(args, 1, "route") {
                    V::Null => String::new(),
                    x => pstr(x),
                };
                let stale = match arg(args, 1) {
                    V::Object(m) => m.get("stale_s").and_then(|x| x.as_f64()),
                    _ => arg(args, 3).as_f64(),
                };
                let now = match arg(args, 1) {
                    V::Object(m) => m.get("now").and_then(|x| x.as_f64()),
                    _ => arg(args, 2).as_f64(),
                };
                json!(dlss5_probe::state(&d, &route, now, stale.unwrap_or(dlss5_probe::STALE_S)))
            }
            "probe.user_answer" => {
                let d = arg(args, 0).as_object().cloned();
                match dlss5_probe::user_answer(d.as_ref()) {
                    Some((ok, note)) => pair(ok, note),
                    None => V::Null,
                }
            }
            "probe.vram_line" => json!(dlss5_probe::vram_line(&heart(args, 0)?)),
            "probe.vram_tight" => json!(dlss5_probe::vram_tight(&heart(args, 0)?)),

            "reshade_ini.write_highlight_protect" => {
                let dir = p(0);
                let dials = from_serde(kw_or(args, 2, "dials"));
                let file = dlss5_core::py::path::pjoin(&dir, "ReShadePreset.ini");
                json!(dlss5_reshade_ini::py_err(
                    dlss5_reshade_ini::write_highlight_protect(Path::new(&dir), truthy(arg(args, 1)), &dials),
                    &file
                )?)
            }

            "setcode.encode" => {
                let s = match arg(args, 1) {
                    V::Null => None,
                    x => Some(from_serde(x)),
                };
                json!(dlss5_setcode::encode(&p(0), s.as_ref()).map_err(code_err)?)
            }
            "setcode.decode" => {
                let c = opt_s(arg(args, 0));
                let (route, sets) = dlss5_setcode::decode(c.as_deref()).map_err(code_err)?;
                pair(route, to_serde(&sets))
            }

            "sharecard.make" => {
                let k = |n: &str| arg(args, 2).get(n).unwrap_or(&V::Null);
                let ks = |n: &str| match k(n) {
                    V::Null => String::new(),
                    x => pstr(x),
                };
                let bench = match k("bench") {
                    V::Null => None,
                    x => Some(from_serde(x)),
                };
                let clip = match k("clip") {
                    V::Null | V::Bool(true) => dlss5_sharecard::Clip::Auto,
                    V::Bool(false) => dlss5_sharecard::Clip::Off,
                    x => dlss5_sharecard::Clip::Frame(pstr(x)),
                };
                let exe = opt_s(arg(args, 1));
                json!(dlss5_sharecard::make(
                    &p(0),
                    exe.as_deref(),
                    &ks("route"),
                    &ks("gpu_name"),
                    &ks("driver"),
                    bench.as_ref(),
                    &ks("version"),
                    opt_s(k("pictures")).as_deref(),
                    opt_s(k("videos")).as_deref(),
                    clip,
                    k("now").as_i64(),
                )?)
            }

            "stream.detect" => V::Array(dlss5_stream::detect(None, None).iter().map(server_json).collect()),
            "stream.notes" => json!(dlss5_stream::notes(server_of(arg(args, 0)).as_ref())),
            // ---------------------------------------------------- net
            // ctl_game's site_slugs: the site's games/index.json, kept in the cache
            "net.cache_dir" => json!(self.net().cache_dir()?.to_string_lossy()),
            // bytes in core/; the page reads them as text
            "net.fetch_text" => json!(String::from_utf8_lossy(&self.net().fetch_text(&p(0))?)),
            "stream.add_game" => {
                // core/stream.add_game reads prefs.launch_args(game.install_dir)
                // ("" on any error); a GameRef has no install root, so the
                // adopted folder's arguments are read here from the full Game
                let gm = game(args, 0)?;
                let la = dlss5_prefs::launch_args(&gm.install_dir()).unwrap_or_default();
                let g = stream_game(&gm);
                let s = server_of(arg(args, 1)).ok_or_else(no_server)?;
                change_json(&dlss5_stream::add_game_args(&g, &s, "", "", Some(&la)))
            }
            "stream.remove_game" => {
                let g = stream_game(&game(args, 0)?);
                let s = server_of(arg(args, 1)).ok_or_else(no_server)?;
                change_json(&dlss5_stream::remove_game(&g, &s, ""))
            }

            _ => return Err(calls::unknown(name)),
        })
    }
}
