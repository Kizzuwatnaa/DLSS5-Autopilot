//! ctl's Backend: the library, DLSS, video and watch controllers' core,
//! over the same crates the game page's calls reach (most go through
//! `dispatch`, so both pages read one answer).

use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::json::{from_serde, to_serde, Dict, J};
use dlss5_ctl::library::{LibraryCore, Loaded};
use dlss5_ctl::dlss::DlssCore;
use dlss5_ctl::video::{Prog, VideoCore};
use dlss5_ctl::watch::WatchCore;
use dlss5_ctl::{Entry, Msg, Report, Rows, UReport, G};
use dlss5_games::Game;
use serde_json::{json, Value as V};

use crate::*;

fn gv(g: &G) -> V {
    game_json(&g.r())
}

fn fs(s: &str) -> V {
    json!(s)
}

fn fj(j: &J) -> V {
    to_serde(j)
}

impl Backend {
    /// A dispatch answer as ctl's J.
    fn dj(&self, name: &str, args: Vec<V>) -> PyResult<J> {
        self.dispatch(name, &args, &mut |_, _| Ok(V::Null)).map(|v| from_serde(&v))
    }

    fn du_world<'a>(&self, net: &'a dlss5_net::Net) -> dlss5_dlssupdate::World<'a> {
        dlss5_dlssupdate::World { net, sys: &dlss5_watch::Live }
    }

    fn visual(&self, what: &str) -> PyResult<&Arc<dyn Visual>> {
        self.visual.as_ref().ok_or_else(|| not_here(what))
    }

    /// The Lookout's events as the window's queue messages.
    pub fn take_lookout_msgs(&self) -> Vec<Msg> {
        self.lookout_events()
            .into_iter()
            .map(|e| match e {
                dlss5_lookout::Event::Started { folder, .. } => Msg::Look("started".into(), folder),
                dlss5_lookout::Event::Closed { folder, .. } => Msg::Look("closed".into(), folder),
            })
            .collect()
    }

    fn the_lookout(&self) -> Arc<dlss5_lookout::Lookout> {
        let mut l = self.lookout.lock().unwrap_or_else(|e| e.into_inner());
        if l.is_none() {
            let ev = self.events.clone();
            let wake = self.wake.clone();
            let on: dlss5_lookout::OnEvent = Box::new(move |e| {
                ev.lock().unwrap_or_else(|x| x.into_inner()).push(e.clone());
                if let Some(w) = wake.lock().unwrap_or_else(|x| x.into_inner()).as_ref() {
                    w();
                }
                Ok(())
            });
            *l = Some(Arc::new(dlss5_lookout::Lookout::new(
                on,
                dlss5_lookout::POLL,
                dlss5_lookout::SETTLE,
                Arc::new(dlss5_watch::Live),
                dlss5_watch::record_path(),
            )));
        }
        l.clone().unwrap()
    }
}

/// Games a scan answered, as the library's shared objects: a game the
/// library already holds (same id) stays that object (`is`).
fn adopt(known: &[G], gs: Vec<Game>) -> Vec<G> {
    gs.into_iter()
        .map(|g| match known.iter().find(|k| k.r().id == g.id) {
            Some(k) => {
                *k.w() = g;
                k.clone()
            }
            None => G::new(g),
        })
        .collect()
}

fn games_of(gs: &[G]) -> Vec<Game> {
    gs.iter().map(|g| g.r().clone()).collect()
}

impl dlss5_ctl::Core for Backend {
    fn log_exception(&self, msg: &str) {
        dlss5_core::log::error(msg, "");
    }
    fn log_write(&self, text: &str) {
        dlss5_core::log::write(text, "");
    }
    fn time(&self) -> f64 {
        (self.clock)()
    }
    fn monotonic(&self) -> f64 {
        (self.mono)()
    }
    fn format_exc(&self, e: &PyErr) -> String {
        dlss5_ctl_game::tb(e)
    }
    fn prefs_get(&self, key: &str) -> Option<J> {
        let all = dlss5_prefs::load().ok()?;
        match &all {
            J::Dict(d) => d.get_str(key).cloned(),
            _ => None,
        }
    }
    fn prefs_set(&self, key: &str, v: &J) -> PyResult<()> {
        dlss5_prefs::set_(key, v.clone()).map_err(crate::calls::ec)
    }
    fn gpu_detect(&self) -> PyResult<J> {
        self.dj("gpu.detect", vec![])
    }
    fn driver_version(&self) -> PyResult<J> {
        self.dj("gpu.driver_version", vec![])
    }
    fn community_cached(&self) -> PyResult<J> {
        self.dj("community.cached", vec![])
    }
    fn dlss_detect(&self, install_dir: &str, folder: &str, api: &J, bits: &J, sm: &J, driver: &J, shared: &J,
                   exe: &str) -> PyResult<J> {
        let exe = if exe.is_empty() || exe == "None" { V::Null } else { json!(exe) };
        self.dj("dlss.detect", vec![fs(install_dir), fs(folder), fj(api), fj(bits), fj(sm),
                                    json!({"driver": fj(driver), "shared": fj(shared), "exe": exe})])
    }
    fn manifest(&self, install_dir: &str) -> PyResult<J> {
        self.dj("diagnose._manifest", vec![fs(install_dir)])
    }
}

impl LibraryCore for Backend {
    fn check_supported(&self, g: &G) -> PyResult<J> {
        self.dj("installer.check_supported", vec![gv(g)])
    }
    fn reliability(&self, g: &G, route: &J) -> PyResult<J> {
        self.dj("installer.reliability", vec![gv(g), fj(route)])
    }
    fn anticheat_detect(&self, install_dir: &str, folder: &str) -> PyResult<J> {
        self.dj("anticheat.detect", vec![fs(install_dir), fs(folder)])
    }
    fn community_fetch(&self) -> PyResult<J> {
        self.dj("community.fetch", vec![])
    }
    fn art_find(&self, g: &G) -> PyResult<J> {
        self.visual("art.find")?.art_find(&g.r())
    }
    fn art_peek(&self, g: &G) -> PyResult<J> {
        self.visual("art.peek")?.art_peek(&g.r())
    }
    fn art_choose(&self, g: &G, kind: &str, path: &str) -> PyResult<J> {
        self.visual("art.choose")?.art_choose(&g.r(), kind, path)
    }
    fn art_reset(&self, g: &G) -> PyResult<()> {
        self.visual("art.reset")?.art_reset(&g.r())
    }
    fn art_retry(&self) -> PyResult<()> {
        self.visual("art.retry")?.art_retry()
    }
    fn art_forget(&self) -> PyResult<()> {
        self.visual("art.forget")?.art_forget()
    }
    fn covers_undecided(&self) -> PyResult<J> {
        Ok(J::Bool(dlss5_covers::undecided()?))
    }
    fn picture(&self, path: &str, w: i64, h: i64) -> PyResult<Option<Vec<u8>>> {
        self.visual("imaging.picture")?.picture(path, w, h)
    }
    fn exe_icon(&self, exe: &str, size: i64) -> PyResult<Option<Vec<u8>>> {
        self.visual("imaging.exe_icon")?.exe_icon(exe, size)
    }
    fn brightness(&self, buf: &[u8], k: f64) -> Vec<u8> {
        match &self.visual {
            Some(v) => v.brightness(buf, k),
            None => buf.to_vec(),
        }
    }
    fn library_save(&self, games: &[G], rows: &Rows, sm: &J) -> PyResult<()> {
        dlss5_library::save(&games_of(games), rows, dlss5_update::VERSION, sm);
        Ok(())
    }
    fn library_load(&self, sm: &J) -> PyResult<Option<Loaded>> {
        let Some((gs, rows, changed)) = dlss5_library::load(dlss5_update::VERSION, sm) else { return Ok(None) };
        let gs: Vec<G> = gs.into_iter().map(G::new).collect();
        let ch = gs.iter().filter(|g| changed.contains(&g.r().id)).cloned().collect();
        Ok(Some((gs, rows, ch)))
    }
    fn library_file_exists(&self) -> PyResult<bool> {
        Ok(Path::new(&dlss5_library::file()).is_file())
    }
    fn video_known(&self) -> PyResult<Option<G>> {
        Ok(dlss5_video::known()?.map(G::new))
    }
    fn games_enrich(&self, g: &G) -> PyResult<()> {
        dlss5_games::games::enrich(&mut g.w(), false);
        Ok(())
    }
    fn quick_scan(&self, known: &[G], progress: &mut dyn FnMut(&str)) -> PyResult<(Vec<G>, Vec<G>)> {
        let p = RefCell::new(progress);
        let say = |m: &str| (p.borrow_mut())(m);
        let (gs, fresh) = dlss5_games::games::quick_scan(games_of(known), Some(&say))?;
        let gs = adopt(known, gs);
        let fresh = adopt(&gs, fresh);
        Ok((gs, fresh))
    }
    fn scan_all(&self, progress: &mut dyn FnMut(&str)) -> PyResult<Vec<G>> {
        let p = RefCell::new(progress);
        let say = |m: &str| (p.borrow_mut())(m);
        Ok(dlss5_games::games::scan_all(Some(&say))?.into_iter().map(G::new).collect())
    }
    fn games_manual(&self, path: &str) -> PyResult<G> {
        Ok(G::new(dlss5_games::games::manual(path)?))
    }
    fn same_exe_once(&self, gs: Vec<G>) -> PyResult<Vec<G>> {
        let kept = dlss5_games::games::same_exe_once(games_of(&gs))?;
        Ok(kept.iter().filter_map(|k| gs.iter().find(|g| g.r().id == k.id).cloned()).collect())
    }
    fn stale_counts(&self, roots: &[String]) -> PyResult<J> {
        let net = self.net();
        let r = dlss5_components::stale_counts(&dlss5_components::Live { net: &net }, roots);
        let mut d = Dict::default();
        for (k, n) in r {
            d.set(J::s(&k), dlss5_ctl::ji(n as i64));
        }
        Ok(J::Dict(d))
    }
    fn update_all(&self, targets: &[G], post: &mut dyn FnMut(Msg)) -> (Vec<G>, String) {
        let games = games_of(targets);
        // each message is posted as the loop reaches it (Python put them on
        // the queue from the worker one by one)
        let mut each = |text: &str, kind: &str| {
            if kind == "scan" {
                post(Msg::Scan(text.to_string()));
            } else {
                post(Msg::Log(text.to_string(), kind.to_string()));
            }
        };
        let out = dlss5_installer::update_all_each(&games, &mut |t| dlss5_core::log::write(t, ""), &mut each);
        let done = out.done.iter().filter_map(|n| targets.iter().find(|g| &g.name() == n).cloned()).collect();
        (done, out.stopped)
    }
}

impl DlssCore for Backend {
    fn du_load_cache(&self) -> PyResult<J> {
        dlss5_dlssupdate::load_cache()
    }
    fn du_save_cache(&self, data: &J) -> PyResult<()> {
        dlss5_dlssupdate::save_cache(data)
    }
    fn du_scan(&self, g: &G, fresh: bool) -> PyResult<Vec<Entry>> {
        dlss5_dlssupdate::scan(&g.r(), fresh)
    }
    fn du_anticheat_info(&self, g: &G) -> PyResult<J> {
        let (a, b) = dlss5_dlssupdate::anticheat_info(&g.r());
        Ok(J::List(vec![J::s(&a), J::s(&b)]))
    }
    fn du_running(&self, g: &G, procs: &J) -> PyResult<J> {
        let net = self.net();
        let all = procs_of(procs);
        Ok(J::s(&dlss5_dlssupdate::running(&self.du_world(&net), &g.r(), all.as_deref())))
    }
    fn du_held(&self, g: &G) -> PyResult<J> {
        Ok(J::Bool(dlss5_dlssupdate::held(&g.r())))
    }
    fn du_set_held(&self, g: &G, on: bool) -> PyResult<()> {
        dlss5_dlssupdate::set_held(&g.r(), on)
    }
    fn du_newest(&self, refresh: bool) -> PyResult<J> {
        let net = self.net();
        let r = dlss5_dlssupdate::newest(&self.du_world(&net), None, refresh)?;
        let mut d = Dict::default();
        for (k, x) in r {
            d.set(J::s(&k), x);
        }
        Ok(J::Dict(d))
    }
    fn du_update(&self, g: &G, families: &J, allow: bool, progress: &mut dyn FnMut(i64, i64)) -> PyResult<UReport> {
        let net = self.net();
        let fam = if matches!(families, J::Null) { None } else { Some(families) };
        dlss5_dlssupdate::update(&self.du_world(&net), &g.r(), fam, None, allow, None, Some(progress))
    }
    fn du_restore(&self, g: &G) -> PyResult<UReport> {
        let net = self.net();
        dlss5_dlssupdate::restore(&self.du_world(&net), &g.r(), None)
    }
    fn watch_procs(&self) -> PyResult<J> {
        Ok(J::List(dlss5_watch::procs().iter().map(proc_j).collect()))
    }
}

/// watch.Proc as [pid, ppid, name, path] (a namedtuple in Python).
fn proc_j(p: &dlss5_watch::Proc) -> J {
    J::List(vec![dlss5_ctl::ji(p.pid as i64), dlss5_ctl::ji(p.ppid as i64), J::s(&p.name), J::s(&p.path)])
}

fn procs_of(v: &J) -> Option<Vec<dlss5_watch::Proc>> {
    let J::List(l) = v else { return None };
    Some(
        l.iter()
            .filter_map(|x| match x {
                J::List(f) if f.len() == 4 => Some(dlss5_watch::Proc {
                    pid: pint(&f[0]),
                    ppid: pint(&f[1]),
                    name: jstr(&f[2]),
                    path: jstr(&f[3]),
                }),
                _ => None,
            })
            .collect(),
    )
}

fn pint(j: &J) -> u32 {
    match j {
        J::Int(i) => i.to_i64().unwrap_or(0) as u32,
        _ => 0,
    }
}

/// ctl's Prog as video's two callbacks.
fn with_prog<T>(on: &mut dyn FnMut(Prog), f: impl FnOnce(&dyn Fn(i64, &str), &dyn Fn(&str)) -> T) -> T {
    let on = RefCell::new(on);
    let prog = |p: i64, m: &str| (on.borrow_mut())(Prog::P(dlss5_ctl::ji(p), J::s(m)));
    let say = |t: &str| (on.borrow_mut())(Prog::Log(t.to_string()));
    f(&prog, &say)
}

impl VideoCore for Backend {
    fn video_default_dir(&self) -> PyResult<String> {
        Ok(dlss5_video::default_dir())
    }
    fn video_prepare(&self, folder: &str, on: &mut dyn FnMut(Prog)) -> PyResult<G> {
        let net = self.net();
        with_prog(on, |p, s| dlss5_video::prepare(&net, folder, Some(p), Some(s))).map(G::new)
    }
    fn video_launch(&self, dir: &str, file: Option<&str>) -> PyResult<()> {
        self.video.launch(dir, file.unwrap_or(""))
    }
    fn video_clipboard_url(&self) -> PyResult<J> {
        let v = self.visual("video.clipboard_url")?.clone();
        Ok(J::s(&dlss5_video::clipboard_url(|| v.clipboard())))
    }
    fn video_play_url(&self, dir: &str, url: &str) -> PyResult<()> {
        self.video.play_url(dir, url)
    }
    fn video_has_ffmpeg(&self, dir: &str) -> PyResult<J> {
        Ok(J::Bool(dlss5_video::has_ffmpeg(dir)?))
    }
    fn video_ensure_ffmpeg(&self, dir: &str, on: &mut dyn FnMut(Prog)) -> PyResult<()> {
        let net = self.net();
        with_prog(on, |p, s| dlss5_video::ensure_ffmpeg(&net, dir, Some(p), Some(s))).map(|_| ())
    }
    fn video_download(&self, dir: &str, url: &str, full: bool, on: &mut dyn FnMut(Prog)) -> PyResult<J> {
        with_prog(on, |p, s| self.video.download(dir, url, Some(p), Some(s), full)).map(|x| J::s(&x))
    }
    fn video_process(&self, dir: &str, file: &str, scale: &J, style: &J, on: &mut dyn FnMut(Prog)) -> PyResult<J> {
        let net = self.net();
        let scale = jstr(scale);
        with_prog(on, |p, s| self.video.process(&net, dir, file, &scale, style, &J::Float(1.0), Some(p), Some(s)))
            .map(|x| J::s(&x))
    }
    fn video_toggle_nr(&self) -> PyResult<J> {
        Ok(J::Bool(self.video.toggle_nr()))
    }
    fn video_list_cameras(&self, dir: &str) -> PyResult<J> {
        Ok(J::List(self.video.list_cameras(dir).iter().map(|x| J::s(x)).collect()))
    }
    fn video_list_screens(&self) -> PyResult<J> {
        Ok(J::List(self.video.list_screens().iter().map(|x| J::s(x)).collect()))
    }
    fn video_start_capture(&self, kind: &str, dir: &str, target: &str) -> PyResult<()> {
        if kind == "webcam" {
            self.video.start_webcam(dir, target, "1280x720", 30).map(|_| ())
        } else {
            self.video.start_screen(dir, target, 30).map(|_| ())
        }
    }
    fn video_feed_frames_since(&self, dir: &str, t0: f64) -> PyResult<J> {
        let (n, alive) = dlss5_video::feed_frames_since(dir, t0)?;
        Ok(J::List(vec![J::Int(n), J::Bool(alive)]))
    }
    fn video_capture_frames_sent(&self) -> PyResult<J> {
        Ok(dlss5_ctl::ji(self.video.capture_frames_sent() as i64))
    }
    fn video_stop_webcam(&self) -> PyResult<()> {
        self.video.stop_webcam();
        Ok(())
    }
}

impl WatchCore for Backend {
    /// autopilot.probe_verdict(game): the person's answer in the probe's
    /// overlay tab for the last launch; a "works" records the versions that
    /// worked. [worked, note], or None when there is no answer.
    fn probe_verdict(&self, g: &G) -> PyResult<J> {
        Ok(match dlss5_autopilot::probe_verdict(&g.r()) {
            Some((ok, note)) => J::List(vec![J::Bool(ok), J::s(&note)]),
            None => J::Null,
        })
    }
    /// clip.poll(target, on_log): the clip the in-game tab asked for, or None.
    fn clip_poll(&self, target: &str, on_log: &mut dyn FnMut(&str)) -> PyResult<J> {
        Ok(dlss5_clip::poll(target, on_log)?.map(|p| J::s(&p)).unwrap_or(J::Null))
    }
    fn lookout_msgs(&self) -> Vec<Msg> {
        self.take_lookout_msgs()
    }
    fn lookout_wake(&self, f: Box<dyn Fn() + Send + Sync>) {
        *self.wake.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }
    fn lookout_set_games(&self, gs: &[G]) -> PyResult<J> {
        Ok(dlss5_ctl::ji(self.the_lookout().set_games(&games_of(gs)) as i64))
    }
    fn lookout_start(&self) -> PyResult<()> {
        self.the_lookout().start();
        Ok(())
    }
    fn lookout_stop(&self) -> PyResult<()> {
        self.the_lookout().stop();
        Ok(())
    }
    fn lookout_count(&self) -> PyResult<J> {
        Ok(dlss5_ctl::ji(self.the_lookout().count() as i64))
    }
    fn last_failure(&self, folder: &str) -> PyResult<J> {
        self.dj("installer.last_failure", vec![fs(folder)])
    }
    fn diagnose_analyse(&self, folder: &str, lf: &J) -> PyResult<Report> {
        let lf = if matches!(lf, J::Null) { String::new() } else { jstr(lf) };
        dlss5_diagnose::chain::analyse(&*self.machine, folder, &lf)
    }
    fn windows_crash(&self, folder: &str, exe: &str) -> PyResult<(Option<J>, J)> {
        Ok(match dlss5_diagnose::evidence::windows_crash(&*self.machine, folder, exe) {
            Some((c, (t, d))) => (Some(from_serde(&crash_json(&c))), J::List(vec![J::s(&t), J::s(&d)])),
            None => (None, J::Null),
        })
    }
    fn autopilot_plan(&self, rec: &J, options: &[J], shared: &J, g: &G, klass: &str, driver: &str) -> PyResult<J> {
        let offer: Vec<String> = options.iter().map(jstr).collect();
        let data = if shared.truthy() { Some(shared) } else { None };
        let g = g.r();
        Ok(J::List(
            dlss5_autopilot::plan(&jstr(rec), Some(&offer), data, Some(&g), dlss5_autopilot::MAX_ATTEMPTS as i64, klass, driver)
                .iter()
                .map(|x| J::s(x))
                .collect(),
        ))
    }
    fn crash_is_this_session(&self, crash: &J, d: &str) -> PyResult<J> {
        Ok(J::Bool(dlss5_ctl_game::crash_is_this_session(self, &fj(crash), d)))
    }
    fn fault_while_closing(&self, d: &str, crash: &J) -> PyResult<J> {
        Ok(J::Bool(dlss5_ctl_game::fault_while_closing(self, d, &fj(crash))?))
    }
    fn fault_in_this_folder(&self, crash: &J, d: &str) -> PyResult<J> {
        Ok(J::Bool(dlss5_ctl_game::fault_in_this_folder(&fj(crash), d)))
    }
    fn note_closing_fault(&self, rep: &Report, crash: &J) -> PyResult<J> {
        let mut r = dreport_json(rep);
        Ok(J::s(&dlss5_ctl_game::note_closing_fault(Some(&mut r), &fj(crash))))
    }
    fn waiting_verdict(&self, rep: &Report) -> PyResult<J> {
        Ok(J::Bool(dlss5_ctl_game::waiting_verdict(Some(&dreport_json(rep)))))
    }
    fn crashed_waiting(&self, module: &str) -> PyResult<J> {
        Ok(J::s(&dlss5_ctl_game::crashed_waiting(module)))
    }
    fn measure_session(&self, folder: &str, route: &str, n: i64) -> PyResult<J> {
        Ok(self.measure_session_v(folder, route, &json!(n)).map(|m| from_serde(&m)).unwrap_or(J::Null))
    }
}

impl Backend {
    /// ctl_game's _measure_session (diag.rs measure_session), the same core
    /// calls in the same order.
    pub fn measure_session_v(&self, at_: &str, route: &str, fallback: &V) -> Option<V> {
        let c = |n: &str, a: Vec<V>| self.dispatch(n, &a, &mut |_, _| Ok(V::Null));
        let r = (|| -> PyResult<V> {
            let feed_log = dlss5_core::py::path::pjoin(at_, dlss5_diagnose_model::FEED_LOG);
            let tail = c("diagnose._tail", vec![json!(feed_log), json!("TAIL_FEED")])?;
            let feed_txt = c("diagnose._last_feed_session", vec![tail])?;
            let opti_p = c("diagnose._opti_log", vec![json!(at_)])?;
            let opti_txt = if dlss5_ctl_game::truthy(&opti_p) {
                let t = c("diagnose._tail", vec![opti_p.clone(), json!("TAIL_OPTI")])?;
                c("diagnose._last_run", vec![t])?
            } else {
                json!("")
            };
            let mut exact = c("autotune.ran_at_exact", vec![json!(at_), json!(route)])?;
            let log_path = if route == "optiscaler" { opti_p.clone() } else { json!(feed_log) };
            if !exact.is_null() && !log_path.is_null()
                && dlss5_ctl_game::truthy(&c("autotune.written_after", vec![json!(at_), json!(route), log_path])?)
            {
                exact = V::Null;
            }
            let res = if exact.is_null() { fallback.clone() } else { exact.clone() };
            let mut m = c("autotune.measure", vec![feed_txt, opti_txt, json!(route), res])?;
            if !m.is_null() && exact.is_null() {
                if let V::Object(o) = &mut m {
                    o.insert("from_config".into(), json!(false));
                }
            }
            Ok(m)
        })();
        match r {
            Ok(m) if !m.is_null() => Some(m),
            _ => None,
        }
    }
}
