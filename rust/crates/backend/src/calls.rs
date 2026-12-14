//! The game page's core calls, by Python name, over the ported crates.
//! Arguments are what ctl_game sends (a game is its `gj`, Options are
//! asdict, keyword arguments one trailing object); answers are the Python
//! return value as JSON (a dataclass as its fields; anticheat's Finding
//! with present/summary/found).

use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{from_serde, to_serde, Dict, J};
use dlss5_ctl_game::{pstr, truthy};
use dlss5_games::Game;
use serde_json::{json, Map, Value as V};

use crate::*;

/// Every name the game page calls (ctl_game's HANDOFF table). `dispatch`
/// answers each; anything else is a LookupError. The 3.0 names here are
/// answered by `v30.rs`; _tools/rustdiff/backend.py records exactly this
/// table on the Python side, so a name the Rust page asks through its Core
/// belongs here, and one it computes itself (probe.state, setcode.encode,
/// dlss.built_in_nr, benchmark.available) does not.
pub const NAMES: &[&str] = &[
    "anticheat.detect",
    "autopilot.launch_line", "autopilot.may_start", "autopilot.plan", "autopilot.plan_reasons",
    "autopilot.playnite_action", "autopilot.run", "autopilot.shortcut_files", "autopilot.start",
    "autopilot.steam_running", "autopilot.steam_shortcut", "autopilot.summary",
    "autotune.cost_lines", "autotune.history", "autotune.measure", "autotune.ran_at_exact", "autotune.remember",
    "autotune.shared", "autotune.suggest", "autotune.written_after",
    "benchmark.cancel", "benchmark.remember", "benchmark.request", "benchmark.state",
    "clip.record",
    "community.advice", "community.cached", "community.class_line", "community.driver_note", "community.fetch",
    "community.for_game", "community.issue_url", "community.measured_note", "community.next_route",
    "community.page_settings", "community.record", "community.settings_of", "community.untried_note",
    "community.untried_routes", "community.worked_settings",
    "components.check", "components.summary",
    "diagnose._installed_at", "diagnose._last_feed_session", "diagnose._last_run", "diagnose._manifest",
    "diagnose._opti_log", "diagnose._tail", "diagnose.analyse", "diagnose.chain._other_standalone",
    "dlss.detect",
    "feedcfg.write",
    "games._recorded_exe", "games.api_override", "games.enrich", "games.set_api_override",
    "games.set_bitness_override",
    "gpu.amd_card", "gpu.amd_refusal", "gpu.detect", "gpu.driver_version", "gpu.hdr_on", "gpu.list_adapters",
    "gpu.no_dlss_here", "gpu.other_vendor", "gpu.second_gpu_nr",
    "gpupref.hybrid",
    "installer._previous_manifest", "installer.alternate_proxy", "installer.check_supported", "installer.crash_offer", "installer.game_updated",
    "installer.install", "installer.last_failure", "installer.machine_leftover_text",
    "installer.options_from_manifest", "installer.other_ngx_hooks", "installer.own_file_problem", "installer.plan", "installer.preview",
    "installer.preview_lines", "installer.reliability", "installer.remember_working", "installer.repair",
    "installer.rollback", "installer.rollback_check", "installer.uninstall", "installer.wants_dxvk",
    "installer.worked_versions",
    "log.exception", "log.write",
    "mfg.applies",
    "net.cache_dir", "net.disk_full_message", "net.fetch_text", "net.is_disk_full",
    "optiscaler.enable_nr", "optiscaler.is_optiscaler",
    "ownfg.available", "ownfg.forget", "ownfg.forgotten", "ownfg.identify", "ownfg.store",
    "pe.cheeky_warning", "pe.detect_api",
    "prefs.find_renodx", "prefs.get", "prefs.is_renodx_sf", "prefs.launch_args", "prefs.remember_renodx",
    "prefs.set_", "prefs.set_launch_args", "prefs.vulkan_games_or_none",
    "probe.read",
    "profiles.delete", "profiles.describe", "profiles.is_builtin", "profiles.list_profiles", "profiles.load",
    "profiles.save",
    "reengine.detected",
    "reshade_ini.overlay_key_name",
    "sharecard.make",
    "sources.feeder_releases", "sources.last_fallback", "sources.rhi_catalog",
    "time.time",
    "vulkan.machine_leftover",
    "watch.Recorder", "watch.Recorder.add", "watch.last_sighting",
    "wincrash.describe", "wincrash.last_crash",
];

pub type Cb<'a> = &'a mut dyn FnMut(&str, Vec<V>) -> PyResult<V>;

/// The call's arguments, read the way ctl_game wrote them.
struct A<'a>(&'a [V]);

impl A<'_> {
    fn v(&self, i: usize) -> &V {
        self.0.get(i).unwrap_or(&V::Null)
    }
    fn s(&self, i: usize) -> String {
        pstr(self.v(i))
    }
    fn j(&self, i: usize) -> J {
        from_serde(self.v(i))
    }
    fn opt_j(&self, i: usize) -> Option<J> {
        match self.v(i) {
            V::Null => None,
            x => Some(from_serde(x)),
        }
    }
    fn game(&self, i: usize) -> PyResult<Game> {
        match self.v(i) {
            V::Object(_) => Ok(game_of(self.v(i))),
            _ => Err(PyErr::new("AttributeError", "'NoneType' object has no attribute 'install_dir'")),
        }
    }
    /// keyword `k` out of the trailing object at `i`
    fn kw(&self, i: usize, k: &str) -> &V {
        self.v(i).get(k).unwrap_or(&V::Null)
    }
    fn strs(&self, i: usize) -> Vec<String> {
        self.v(i).as_array().map(|a| a.iter().map(pstr).collect()).unwrap_or_default()
    }
    fn opt_strs(&self, i: usize) -> Option<Vec<String>> {
        self.v(i).as_array().map(|a| a.iter().map(pstr).collect())
    }
    fn list_j(&self, i: usize) -> Vec<J> {
        self.v(i).as_array().map(|a| a.iter().map(from_serde).collect()).unwrap_or_default()
    }
}

fn pair(a: impl Into<V>, b: impl Into<V>) -> V {
    V::Array(vec![a.into(), b.into()])
}

fn s_or_null(s: Option<String>) -> V {
    s.map(V::String).unwrap_or(V::Null)
}

fn pe_err(e: dlss5_core::pe::PeError) -> PyErr {
    match e {
        dlss5_core::pe::PeError::Pe(m) => PyErr::new("PEError", m),
        other => PyErr::new("TypeError", other.to_string()),
    }
}

/// A crate error that carries only the class name.
pub(crate) fn ec(c: &'static str) -> PyErr {
    PyErr::new(c, "")
}

fn dict_v(d: Dict) -> V {
    to_serde(&J::Dict(d))
}

/// The real Hooks of autopilot.run, with the page's own (options, log,
/// stop, install) reached through the call's callback.
struct PageHooks<'a, 'b> {
    cb: RefCell<Cb<'b>>,
    world: &'a dyn dlss5_autopilot::World,
}

impl dlss5_autopilot::Hooks for PageHooks<'_, '_> {
    fn install(&self, _game: &Game, opt: &dlss5_installer::Options) -> PyResult<dlss5_installer::Report> {
        let r = (self.cb.borrow_mut())("install", vec![json!(opt.path), opt.to_json()])?;
        Ok(report_of(&r))
    }
    fn options(&self, _opt: &dlss5_installer::Options, route: &str) -> PyResult<dlss5_installer::Options> {
        let o = (self.cb.borrow_mut())("options", vec![json!(route)])?;
        Ok(dlss5_installbase::Options::from_json(&o))
    }
    fn wait(&self, root: &str, ours: &V, exe: &str, seconds: f64, tick: &mut dyn FnMut() -> bool) -> PyResult<Vec<dlss5_watch::Sighting>> {
        dlss5_watch::wait_for(self.world.sys(), root, ours, exe, seconds, 6.0, Some(&mut |_s, _p| tick()))
    }
    fn start(&self, game: &Game) -> (bool, String) {
        dlss5_autopilot::start(self.world, game)
    }
    fn log(&self, text: &str, kind: &str) {
        let _ = (self.cb.borrow_mut())("log", vec![json!(text), json!(kind)]);
    }
    fn stop(&self) -> bool {
        (self.cb.borrow_mut())("stop", vec![]).map(|v| truthy(&v)).unwrap_or(false)
    }
    fn closed(&self, folder: &str, exe: &str) -> bool {
        dlss5_autopilot::wait_closed(self.world, folder, exe, self, dlss5_autopilot::CLOSE_SECONDS)
    }
}

impl Backend {
    fn recorder(&self, fresh: bool) -> Arc<dlss5_watch::Recorder> {
        let mut r = self.recorder.lock().unwrap_or_else(|e| e.into_inner());
        if fresh || r.is_none() {
            if let Some(old) = r.take() {
                old.stop();
            }
            *r = Some(Arc::new(dlss5_watch::Recorder::new(4.0, 8.0)));
        }
        r.clone().unwrap()
    }

    fn cache_arg(&self, v: &V) -> Option<String> {
        match v.as_str() {
            Some("<cache>") => Some(self.net().cache.to_string_lossy().into_owned()),
            Some(s) => Some(s.to_string()),
            None => None,
        }
    }

    /// One core call by its Python name.
    pub fn dispatch(&self, name: &str, args: &[V], cb: Cb<'_>) -> PyResult<V> {
        use dlss5_installer as ins;
        let a = A(args);
        let p = |i: usize| a.s(i);
        Ok(match name {
            "anticheat.detect" => finding_json(&dlss5_anticheat::detect(Path::new(&p(0)), Path::new(&p(1)))),

            "autopilot.may_start" => {
                let (ok, why) = dlss5_autopilot::may_start(&*self.world, &a.game(0)?, false);
                pair(ok, why)
            }
            "autopilot.plan" => {
                let offer = a.strs(1);
                let data = a.opt_j(2);
                let g = a.game(3).ok();
                let klass = pstr(a.kw(4, "klass"));
                let driver = match a.kw(4, "driver") { V::Null => String::new(), x => pstr(x) };
                json!(dlss5_autopilot::plan(&p(0), Some(&offer), data.as_ref(), g.as_ref(), dlss5_autopilot::MAX_ATTEMPTS as i64, &klass, &driver))
            }
            "autopilot.plan_reasons" => {
                let data = a.opt_j(1);
                let g = a.game(2).ok();
                let klass = pstr(a.kw(3, "klass"));
                let driver = match a.kw(3, "driver") { V::Null => String::new(), x => pstr(x) };
                let r = dlss5_autopilot::plan_reasons(&a.strs(0), data.as_ref(), g.as_ref(), &klass, &driver);
                V::Array(r.into_iter().map(|(x, y)| pair(x, y)).collect())
            }
            "autopilot.run" => {
                let g = a.game(0)?;
                let opt = dlss5_installbase::Options::from_json(a.v(1));
                let hooks = PageHooks { cb: RefCell::new(cb), world: &*self.world };
                outcome_json(&dlss5_autopilot::run(&g, &opt, &a.strs(2), &*self.world, &hooks)?)
            }
            "autopilot.start" => {
                let (ok, why) = dlss5_autopilot::start(&*self.world, &a.game(0)?);
                pair(ok, why)
            }
            "autopilot.summary" => json!(dlss5_autopilot::summary(&outcome_of(a.v(0)))),

            "autotune.cost_lines" => json!(dlss5_autotune::cost_lines(&a.list_j(0), measured_of(a.v(1)).as_ref()).map_err(ec)?),
            "autotune.history" => V::Array(dlss5_autotune::history(&p(0)).map_err(ec)?.iter().map(to_serde).collect()),
            "autotune.measure" => {
                let m = dlss5_autotune::measure(&p(0), &p(1), &p(2), a.v(3).as_i64().unwrap_or(0)).map_err(ec)?;
                m.as_ref().map(measured_json).unwrap_or(V::Null)
            }
            "autotune.ran_at_exact" => json!(dlss5_autotune::ran_at_exact(&p(0), &p(1)).map_err(ec)?),
            "autotune.remember" => {
                let m = measured_of(a.v(1)).ok_or_else(|| PyErr::new("AttributeError", "'NoneType' object has no attribute 'route'"))?;
                dlss5_autotune::remember(&p(0), &m).map_err(ec)?;
                V::Null
            }
            "autotune.shared" => {
                let r = dlss5_autotune::shared(&a.list_j(0), measured_of(a.v(1)).as_ref()).map_err(ec)?;
                let mut m = Map::new();
                for (k, x) in r {
                    m.insert(k.to_string(), to_serde(&x));
                }
                V::Object(m)
            }
            "autotune.suggest" => {
                let target = a.v(1).as_f64().unwrap_or(0.0);
                let cur = a.v(2).as_i64().unwrap_or(0);
                // the 6th argument is the game's shared entry (community.for_game):
                // with one session of the person's own it is the second point
                let entry = a.opt_j(5);
                let r = dlss5_autotune::suggest_with(&a.list_j(0), target, cur, &p(3), measured_of(a.v(4)).as_ref(),
                                                     entry.as_ref()).map_err(ec)?;
                r.as_ref().map(suggestion_json).unwrap_or(V::Null)
            }
            "autotune.written_after" => json!(dlss5_autotune::written_after(&p(0), &p(1), &p(2))),

            "community.advice" => json!(dlss5_dlss::community::advice(a.opt_j(0).as_ref(), &p(1), &p(2))?),
            "community.cached" => to_serde(&dlss5_dlss::community::cached(&self.net())?),
            "community.class_line" => {
                let offer = a.opt_strs(3);
                json!(dlss5_dlss::community::class_line(&a.j(0), &p(1), &p(2), offer.as_deref())?)
            }
            "community.driver_note" => json!(dlss5_dlss::community::driver_note(&a.j(0), &p(1), &p(2))?),
            "community.fetch" => to_serde(&dlss5_dlss::community::fetch(&self.net(), false)?),
            "community.for_game" => {
                let data = a.j(0);
                let g = community_game(&a.game(1)?);
                dlss5_dlss::community::for_game(&data, &g)?.map(to_serde).unwrap_or(V::Null)
            }
            "community.issue_url" => json!(dlss5_dlss::community::issue_url(&a.j(0), &p(1))?),
            "community.measured_note" => json!(dlss5_dlss::community::measured_note(a.opt_j(0).as_ref(), &p(1))?),
            "community.next_route" => {
                let offer = a.opt_strs(3);
                let g = community_game(&a.game(1)?);
                json!(dlss5_dlss::community::next_route(&a.j(0), &g, &p(2), offer.as_deref(), &p(4))?)
            }
            "community.record" => {
                let g = community_game(&a.game(0)?);
                let k = |n: &str| pstr(a.kw(3, n));
                let opt = |n: &str| match a.kw(3, n) {
                    V::Null => None,
                    x => Some(from_serde(x)),
                };
                let (measured, settings, bench) = (opt("measured"), opt("settings"), opt("bench"));
                to_serde(&dlss5_dlss::community::record_full(
                    &g, &p(1), &a.j(2), &k("api"), &k("build"), &from_serde(a.kw(3, "gpu_sm")), &k("gpu_name"),
                    &k("driver"), &k("version"), measured.as_ref(), &k("said_by"), &k("upscaler"), settings.as_ref(),
                    bench.as_ref(),
                )?)
            }

            "components.check" => {
                let net = self.net();
                let items = dlss5_components::check(&dlss5_components::Live { net: &net }, &p(0))?;
                V::Array(items.iter().map(item_json).collect())
            }
            "components.summary" => {
                let items: Vec<_> = a.v(0).as_array().map(|l| l.iter().map(item_of).collect()).unwrap_or_default();
                json!(dlss5_components::summary(&items))
            }

            "diagnose._installed_at" => json!(dlss5_diagnose::evidence::installed_at(&p(0))),
            "diagnose._last_feed_session" => json!(dlss5_diagnose::evidence::last_feed_session(&p(0))),
            "diagnose._last_run" => json!(dlss5_diagnose::routes::last_run(&p(0))),
            "diagnose._manifest" => dict_v(dlss5_diagnose::evidence::manifest(&p(0))),
            "diagnose._opti_log" => s_or_null(dlss5_diagnose::evidence::opti_log(&p(0))),
            "diagnose._tail" => {
                let limit = match a.v(1) {
                    V::String(s) if s == "TAIL_OPTI" => dlss5_diagnose::evidence::TAIL_OPTI,
                    V::Number(n) => n.as_u64().unwrap_or(dlss5_diagnose::evidence::TAIL_FEED),
                    _ => dlss5_diagnose::evidence::TAIL_FEED,
                };
                json!(dlss5_diagnose::evidence::tail(&p(0), limit))
            }
            "diagnose.analyse" => {
                let lf = if a.v(1).is_null() { String::new() } else { p(1) };
                dreport_json(&dlss5_diagnose::chain::analyse(&*self.machine, &p(0), &lf)?)
            }
            "diagnose.chain._other_standalone" => json!(dlss5_diagnose::chain::other_standalone(&*self.machine, &p(0))),

            "dlss.detect" => {
                let exe = a.kw(5, "exe").as_str().map(String::from);
                let driver = a.kw(5, "driver").as_str().map(String::from);
                let shared = match a.kw(5, "shared") {
                    V::Null => None,
                    x => Some(from_serde(x)),
                };
                let api = a.v(2).as_str().map(String::from);
                let s = dlss5_dlss::detect(
                    &p(0), &p(1), api.as_deref(), a.v(3).as_i64(), a.v(4).as_i64(), driver.as_deref(), shared.as_ref(),
                    match &exe {
                        Some(e) => dlss5_dlss::Exe::Path(e),
                        None => dlss5_dlss::Exe::None,
                    },
                )?;
                support_json(&s)
            }

            "feedcfg.write" => {
                let r = dlss5_feedcfg::write(Path::new(&p(0)), Some(a.v(1)), None).map_err(|c| PyErr::new(c, ""))?;
                json!(r.to_string_lossy())
            }

            "games._recorded_exe" => s_or_null(dlss5_games::games::recorded_exe(&p(0))?),
            "games.api_override" => json!(dlss5_games::games::api_override(&p(0))),
            "games.enrich" => {
                let mut g = a.game(0)?;
                dlss5_games::games::enrich(&mut g, truthy(a.kw(1, "chosen")));
                game_json(&g)
            }
            "games.set_api_override" => {
                dlss5_games::games::set_api_override(&p(0), &a.j(1))?;
                V::Null
            }
            "games.set_bitness_override" => {
                dlss5_games::games::set_bitness_override(&p(0), &a.j(1))?;
                V::Null
            }

            "gpu.detect" => {
                let (n, sm) = dlss5_gpu::detect();
                pair(json!(n), json!(sm))
            }
            "gpu.driver_version" => s_or_null(dlss5_gpu::driver_version()),
            "gpu.hdr_on" => json!(dlss5_gpu::hdr_on()),
            "gpu.no_dlss_here" => s_or_null(dlss5_gpu::no_dlss_here()),
            "gpu.other_vendor" => json!(dlss5_gpu::other_vendor()),
            "gpupref.hybrid" => json!(dlss5_gpupref::hybrid()),

            "installer._previous_manifest" => ins::previous_manifest(&p(0))?.map(|j| to_serde(&j)).unwrap_or(V::Null),
            "installer.check_supported" => {
                let (ok, why) = ins::check_supported(&a.game(0)?);
                pair(ok, to_serde(&why))
            }
            "installer.install" => {
                let g = a.game(0)?;
                let mut opt = dlss5_installbase::Options::from_json(a.v(1));
                let cb = RefCell::new(cb);
                let mut rep = None;
                ins::install(
                    &g,
                    &mut opt,
                    &mut |i, n, s| (cb.borrow_mut())("step", vec![json!(i), json!(n), json!(s)]).map(|_| ()),
                    &mut |x, m| {
                        let _ = (cb.borrow_mut())("prog", vec![json!(x), json!(m)]);
                    },
                    &mut |t| {
                        let _ = (cb.borrow_mut())("log", vec![json!(t)]);
                    },
                    &mut rep,
                )?;
                report_json(&rep.unwrap_or_default())
            }
            "installer.last_failure" => json!(ins::last_failure(&p(0))),
            "installer.machine_leftover_text" => json!(ins::machine_leftover_text(&a.strs(0))),
            "installer.options_from_manifest" => ins::options_from_manifest(&p(0))?.as_ref().map(dlss5_installbase::Options::to_json).unwrap_or(V::Null),
            "installer.other_ngx_hooks" => json!(ins::other_ngx_hooks(&p(0), &p(1))),
            "installer.plan" => json!(ins::plan(&a.game(0)?, &dlss5_installbase::Options::from_json(a.v(1)))?),
            "installer.preview" => preview_json(&ins::preview(&a.game(0)?, &dlss5_installbase::Options::from_json(a.v(1)))?),
            "installer.preview_lines" => json!(ins::preview_lines(&preview_of(a.v(0)))),
            "installer.reliability" => {
                let route = if a.v(1).is_null() { ins::FEEDER.to_string() } else { p(1) };
                let (l, w) = ins::reliability(&a.game(0)?, &route, "", false);
                pair(l, w)
            }
            "installer.uninstall" => {
                let g = a.game(0)?;
                json!(ins::uninstall(&g, &mut |t| {
                    let _ = cb("log", vec![json!(t)]);
                })?)
            }
            "installer.wants_dxvk" => json!(ins::wants_dxvk(&a.game(0)?)),

            "log.exception" => {
                dlss5_core::log::error(&p(0), "");
                V::Null
            }
            "log.write" => {
                dlss5_core::log::write(&p(0), &p(1));
                V::Null
            }

            "mfg.applies" => {
                let gd = if a.v(3).is_null() { None } else { Some(p(3)) };
                let (ok, why) = dlss5_mfg::applies(a.v(0).as_i64(), &p(1), &p(2), gd.as_deref())?;
                pair(ok, why)
            }

            "net.disk_full_message" => {
                let e = err_of(a.v(0));
                let gd = if a.v(1).is_null() { None } else { Some(p(1)) };
                let cd = self.cache_arg(a.v(2));
                json!(dlss5_net::net::disk_full_message(&e, gd.as_deref(), cd.as_deref()))
            }
            "net.is_disk_full" => {
                let e = if a.v(0).is_null() { None } else { Some(err_of(a.v(0))) };
                json!(dlss5_net::net::is_disk_full(e.as_ref()))
            }

            "optiscaler.enable_nr" => {
                let settings = a.kw(1, "settings").clone();
                dlss5_optiscaler::enable_nr(&p(0), &mut |t| {
                    let _ = cb("log", vec![json!(t)]);
                }, &settings)?;
                V::Null
            }
            "optiscaler.is_optiscaler" => json!(dlss5_optiscaler::is_optiscaler(&p(0))),

            "ownfg.available" => json!(dlss5_ownfg::available()?),
            "ownfg.forget" => {
                dlss5_ownfg::forget(&p(0));
                V::Null
            }
            "ownfg.forgotten" => json!(dlss5_ownfg::forgotten(&p(0))),
            "ownfg.identify" => {
                let (key, files) = dlss5_ownfg::identify(&a.strs(0))?;
                let mut m = Map::new();
                for (d, f) in files {
                    m.insert(d, json!(f));
                }
                pair(key, V::Object(m))
            }
            "ownfg.store" => {
                let files: Vec<(String, String)> =
                    a.v(1).as_object().map(|o| o.iter().map(|(k, x)| (k.clone(), pstr(x))).collect()).unwrap_or_default();
                json!(dlss5_ownfg::store(&p(0), &files)?)
            }

            "pe.detect_api" => {
                if a.v(0).is_null() {
                    // Path(None)
                    return Err(PyErr::new("TypeError", "expected str, bytes or os.PathLike object, not NoneType"));
                }
                let (api, why) = dlss5_core::pe::detect_api(Path::new(&p(0))).map_err(pe_err)?;
                pair(api, why)
            }

            "prefs.find_renodx" => {
                let (one, all) = dlss5_prefs::find_renodx(truthy(a.kw(0, "sf"))).map_err(ec)?;
                let ps = |x: &std::path::PathBuf| json!(x.to_string_lossy());
                pair(one.as_ref().map(ps).unwrap_or(V::Null), V::Array(all.iter().map(ps).collect()))
            }
            "prefs.get" => to_serde(&dlss5_prefs::get(&p(0), J::Null).map_err(ec)?),
            "prefs.is_renodx_sf" => json!(dlss5_prefs::is_renodx_sf(Path::new(&p(0)))),
            "prefs.remember_renodx" => {
                let x = if a.v(0).is_null() { None } else { Some(p(0)) };
                dlss5_prefs::remember_renodx(x.as_deref()).map_err(ec)?;
                V::Null
            }
            "prefs.set_" => {
                dlss5_prefs::set_(&p(0), a.j(1)).map_err(ec)?;
                V::Null
            }
            "prefs.vulkan_games_or_none" => dlss5_prefs::vulkan_games_or_none().map_err(ec)?.map(|l| V::Array(l.iter().map(to_serde).collect())).unwrap_or(V::Null),

            "profiles.delete" => {
                dlss5_profiles::delete(&p(0))?;
                V::Null
            }
            "profiles.describe" => json!(dlss5_profiles::describe(&dlss5_installbase::Options::from_json(a.v(0)))?),
            "profiles.is_builtin" => json!(dlss5_profiles::is_builtin(&p(0))),
            "profiles.list_profiles" => json!(dlss5_profiles::list_profiles()?),
            "profiles.load" => dlss5_profiles::load(&p(0))?.to_json(),
            "profiles.save" => json!(dlss5_profiles::save(&p(0), &dlss5_installbase::Options::from_json(a.v(1)))?),

            "reengine.detected" => json!(dlss5_reengine::detected(Path::new(&p(0)))),
            "reshade_ini.overlay_key_name" => {
                let d = if a.v(0).is_null() { "Home".to_string() } else { p(0) };
                json!(dlss5_reshade_ini::overlay_key_name(&d).map_err(ec)?)
            }

            "sources.feeder_releases" => {
                V::Array(self.net().feeder_releases()?.into_iter().map(|(t, pre)| pair(t, pre)).collect())
            }
            "sources.last_fallback" => s_or_null(self.net().last_fallback()),
            "sources.rhi_catalog" => {
                let mut m = Map::new();
                for (fam, es) in self.net().rhi_catalog(false)? {
                    m.insert(fam, V::Array(es.iter().map(|e| e.to_json()).collect()));
                }
                V::Object(m)
            }

            "time.time" => json!((self.clock)()),
            "vulkan.machine_leftover" => json!(dlss5_vulkan::Vulkan::default().machine_leftover()),

            "watch.Recorder" => {
                self.recorder(true);
                V::Null
            }
            "watch.Recorder.add" => {
                let ours = a.v(1).clone();
                self.recorder(false).add(&p(0), &ours, &pstr(a.kw(2, "exe")))?;
                V::Null
            }
            "watch.last_sighting" => {
                let since = a.v(1).as_f64().unwrap_or(0.0);
                to_serde(&dlss5_watch::last_sighting(&p(0), since, &dlss5_watch::record_path())?)
            }

            "wincrash.describe" => {
                let c = crash_of(a.v(0));
                match dlss5_wincrash::describe(c.as_ref(), &p(1), &a.strs(2)) {
                    Some((t, d)) => pair(t, d),
                    None => V::Null,
                }
            }
            "wincrash.last_crash" => {
                let since = a.kw(1, "since").as_f64().unwrap_or(0.0);
                dlss5_wincrash::last_crash(&p(0), since, 14).as_ref().map(crash_json).unwrap_or(V::Null)
            }

            other => match self.window(other, args, &mut *cb) {
                Some(r) => r?,
                None => match self.v30(other, args, cb) {
                    Some(r) => r?,
                    None => return Err(unknown(name)),
                },
            },
        })
    }
}

/// An exception the page handed back as [class, str(e)].
fn err_of(v: &V) -> PyErr {
    match v {
        V::Array(a) => PyErr::new(a.first().and_then(|x| x.as_str()).unwrap_or("Exception"), a.get(1).map(pstr).unwrap_or_default()),
        other => PyErr::new("Exception", pstr(other)),
    }
}

pub(crate) fn unknown(name: &str) -> PyErr {
    PyErr::new("LookupError", format!("backend: no core call named {name:?}"))
}

impl dlss5_ctl_game::Core for Backend {
    fn call(&self, name: &str, args: Vec<V>) -> PyResult<V> {
        self.dispatch(name, &args, &mut |_, _| Ok(V::Null))
    }
    fn call_with(&self, name: &str, args: Vec<V>, cb: &mut dyn FnMut(&str, Vec<V>) -> PyResult<V>) -> PyResult<V> {
        self.dispatch(name, &args, cb)
    }
}
