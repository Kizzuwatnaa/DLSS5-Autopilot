//! core/ui/ctl_watch.py: the watcher in the window - games starting and
//! closing, the answer waiting when they close, and the next route offered
//! when this one did not work.
//!
//! Opt-in beyond the window: with "keep watching in the tray" on, closing the
//! window leaves an icon in the notification area and the answers arrive as
//! Windows notifications. Off (the default), closing the window quits.
//!
//! WatchView (on top of View): the rail's watch label and redraw, the rail
//! menu (`MenuItem`s whose `MenuAct` comes back through `Ctl::menu_pick`;
//! `menu_top` names the menu on top, `rail_menu` returns the new one's id),
//! toasts (`ToastAct` back through `Ctl::toast_pick`), the tray icon
//! (new/show/notify/hide), the main window (withdraw, deiconify, lift,
//! focus_force, destroy, remember_window), and what the game page owns:
//! autopilot(routes, ask), whether its support is read, and the answer it
//! shows after a watched close (set_game_result).
//!
//! WatchCore (on top of Core): the Lookout (set_games/start/stop/count; its
//! events come back as Msg::Look), diagnose.analyse with
//! installer.last_failure, diagnose.windows_crash, autopilot.plan, and the
//! ctl_game helpers this module imports (crash_is_this_session,
//! fault_while_closing, fault_in_this_folder, note_closing_fault,
//! waiting_verdict, crashed_waiting, _measure_session).

use std::collections::BTreeSet;

use dlss5_core::py::ops::contains;
use dlss5_core::py::json::py_str;
use dlss5_core::py::{self as py, path as pp};
use dlss5_dlss::community::{game_class, route_name};

use super::*;

pub const OPTI: &str = "optiscaler";
pub const FEEDER: &str = "feeder";
pub const BAD: &str = "bad";
/// seconds "try <route>" waits for the game's page to be read
pub const TRY_WAIT: f64 = 10.0;
pub const CLOSING_FAULT_NOTE: &str = "        OptiScaler's log or the standalone add-on's ends with the game releasing \
its DLSS resources, tearing its graphics device down, or OptiScaler unloading - what the log shows when a game is on \
its way out - and Windows recorded the fault within seconds of that. It is read as a fault from closing, after the \
session, and does not count against the result.";

pub trait WatchView {
    fn set_watching(&mut self, on: bool, text: &str);
    fn draw_rail(&mut self);
    fn menu_top(&self) -> Option<u64>;
    fn menu_pop(&mut self);
    fn rail_menu(&mut self, items: &[Option<MenuItem>], anchor: &str, width: i64, max_rows: i64) -> u64;
    fn toast(&mut self, t: &Toast);
    fn tray_new(&mut self, title: &str);
    fn tray_show(&mut self) -> PyResult<bool>;
    fn tray_notify(&mut self, title: &str, text: &str, warn: bool);
    fn tray_hide(&mut self);
    fn withdraw(&mut self);
    fn deiconify(&mut self);
    fn lift(&mut self);
    fn focus_force(&mut self) -> PyResult<()>;
    fn destroy(&mut self);
    fn remember_window(&mut self) -> PyResult<()>;
    fn autopilot(&mut self, routes: &[J], ask: bool);
    /// the game page's 'did it work?' (GameControl.diagnose)
    fn diagnose(&mut self);
    /// the game page's support is read (GameControl.support is not None)
    fn support_ready(&self) -> bool;
    fn set_game_result(&mut self, rep: &Report, crash: &Option<J>, measured: &J, result: &J);
}

pub trait WatchCore {
    fn lookout_set_games(&self, gs: &[G]) -> PyResult<J>;
    fn lookout_start(&self) -> PyResult<()>;
    fn lookout_stop(&self) -> PyResult<()>;
    fn lookout_count(&self) -> PyResult<J>;
    fn last_failure(&self, folder: &str) -> PyResult<J>;
    fn diagnose_analyse(&self, folder: &str, last_failure: &J) -> PyResult<Report>;
    /// (crash or None, said)
    fn windows_crash(&self, folder: &str, exe: &str) -> PyResult<(Option<J>, J)>;
    fn autopilot_plan(&self, rec: &J, options: &[J], shared: &J, g: &G, klass: &str, driver: &str) -> PyResult<J>;
    fn crash_is_this_session(&self, crash: &J, install_dir: &str) -> PyResult<J>;
    fn fault_while_closing(&self, install_dir: &str, crash: &J) -> PyResult<J>;
    fn fault_in_this_folder(&self, crash: &J, install_dir: &str) -> PyResult<J>;
    fn note_closing_fault(&self, rep: &Report, crash: &J) -> PyResult<J>;
    fn waiting_verdict(&self, rep: &Report) -> PyResult<J>;
    fn crashed_waiting(&self, module: &str) -> PyResult<J>;
    fn measure_session(&self, folder: &str, route: &str, n: i64) -> PyResult<J>;
    /// autopilot.probe_verdict(game): the probe's user verdict for the last
    /// launch; a "works" records the working versions (installer.remember_working).
    fn probe_verdict(&self, _g: &G) -> PyResult<J> {
        Ok(J::Null)
    }
    /// What the Lookout saw since the last call, as queue messages (the
    /// window drains them when `lookout_wake`'s function is called).
    fn lookout_msgs(&self) -> Vec<crate::Msg> {
        Vec::new()
    }
    /// `f` is called from the Lookout's thread after each event it queued.
    fn lookout_wake(&self, _f: Box<dyn Fn() + Send + Sync>) {}
    /// clip.poll(target, on_log): the in-game tab's 'record' request made
    /// into a clip, or None when the game asked for none. Blocks for the
    /// clip's length: called on a worker.
    fn clip_poll(&self, target: &str, on_log: &mut dyn FnMut(&str)) -> PyResult<J> {
        let _ = (target, on_log);
        Ok(J::Null)
    }
}

#[derive(Clone, Debug)]
pub enum MenuAct {
    WatchGames(bool),
    WatchBackground(bool),
    Nothing,
}

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub label: String,
    pub act: MenuAct,
    pub enabled: bool,
}

#[derive(Clone)]
pub enum ToastAct {
    Open(G),
    TryNext(G, String),
    /// 'did it work?': open the game and read its logs
    Check(G),
}

#[derive(Clone)]
pub struct Toast {
    pub title: String,
    pub text: String,
    pub actions: Vec<(String, ToastAct, bool)>,
    pub accent: &'static str,
    pub glyph: &'static str,
    pub timeout: i64,
}

pub struct Watch {
    pub tray: bool,
    pub hidden_to_tray: bool,
    /// folders the watcher saw start and not yet close
    pub running: BTreeSet<String>,
    /// ...and when (a 'did it work?' after that outranks the card)
    pub running_since: Vec<(String, f64)>,
    pub plans: Dict,
    pub try_token: Option<u64>,
    pub next_token: u64,
    pub watch_menu: Option<u64>,
    pub pending_open: Option<(G, Toast)>,
}

impl Watch {
    pub fn new(c: &dyn Backend) -> Watch {
        let plans = c.prefs_get("autopilot_plans");
        // a hand-edited entry that is not a plan is dropped, not raised on
        let mut d = Dict::new();
        if let Some(J::Dict(p)) = plans {
            for (k, x) in p.0 {
                if is_dict(&x) {
                    d.set(k, x);
                }
            }
        }
        Watch {
            tray: false,
            hidden_to_tray: false,
            running: BTreeSet::new(),
            running_since: vec![],
            plans: d,
            try_token: None,
            next_token: 0,
            watch_menu: None,
            pending_open: None,
        }
    }
}

/// normcase(abspath(folder))
pub fn folder_key(folder: &str) -> String {
    pp::normcase(&pp::abspath(folder))
}

/// Did the game run with this install? The diagnosis says so itself
/// (`ran`), or its answer does not rest on there being no log (`never_ran`
/// False), or the watcher saw the game start and close - which refutes
/// "Not started since the install".
pub fn ran(rep: &Report, seen: bool) -> bool {
    rep.ran || seen || !rep.never_ran
}

/// The routes this game is offered, in the order autopilot would try them -
/// only worth the folder walk when the answer is one another route could
/// change. Worker thread. `seen`: the watcher saw it run.
pub fn offered_routes(c: &dyn Backend, g: Option<&G>, rep: &Report, sm: &J, seen: bool) -> J {
    let Some(g) = g else { return J::List(vec![]) };
    if !ran(rep, seen) || !dlss5_verdicts::route_failed(&rep.verdict) {
        return J::List(vec![]);
    }
    let r = (|| -> PyResult<J> {
        let shared = c.community_cached()?;
        let bits = if g.bitness().truthy() { g.bitness() } else { ji(0) };
        let driver = c.driver_version()?;
        let sup = c.dlss_detect(&g.install_dir(), &g.folder(), &g.api(), &bits, sm, &driver, &shared, &g.exe_str())?;
        let rec = attr(&sup, "recommended")?.clone();
        let opts = attr(&sup, "options")?;
        let opts = if opts.truthy() { iter_j(opts)? } else { vec![] };
        let api = g.api();
        let api_s = if api.truthy() { pstr(&api) } else { String::new() };
        let up = attr(&sup, "upscaler")?.as_str().unwrap_or("").to_string();
        let klass = game_class(Some(&api_s), attr(&sup, "native_dlss")?.truthy(), &up);
        let shared = if shared.truthy() { shared } else { J::Null };
        let drv = c.driver_version()?;
        let drv = if drv.truthy() { pstr(&drv) } else { String::new() };
        c.autopilot_plan(&rec, &opts, &shared, g, &klass, &drv)
    })();
    r.unwrap_or_else(|_| {
        c.log_exception(&format!("routes for {}", g.name()));
        J::List(vec![])
    })
}

/// What the session just closed cost, for the card. Worker thread; None
/// when the route logs nothing to read or the game did not run.
fn card_measure(c: &dyn Backend, g: Option<&G>, folder: &str, rep: &Report) -> J {
    let Some(g) = g else { return J::Null };
    if !rep.ran {
        return J::Null;
    }
    let r = (|| -> PyResult<J> {
        let man = c.manifest(&py::norm(folder).to_string_lossy())?;
        let man = if man.truthy() { man } else { J::Dict(Dict::new()) };
        let route = str_or_empty(get_py(&man, "path")?);
        if route == OPTI {
        } else if route == FEEDER {
            let dx = get_py(&man, "dxvk")?.map(|x| x.truthy()).unwrap_or(false);
            if !(jeq(&g.bitness(), &ji(64)) && jeq(&g.api(), &js("DX11")) && !dx) {
                return Ok(J::Null);
            }
        } else {
            return Ok(J::Null);
        }
        c.measure_session(folder, &route, 100)
    })();
    r.unwrap_or(J::Null)
}

pub fn first_words(text: &str, n: usize) -> String {
    let t = text.split(py::isspace).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    if t.chars().count() <= n {
        t
    } else {
        let cut: String = t.chars().take(n - 1).collect();
        format!("{}\u{2026}", cut.trim_end_matches(py::isspace))
    }
}

impl Ctl {
    pub fn watch_on(&self, c: &dyn Backend) -> bool {
        c.prefs_get("watch_games").unwrap_or(J::Bool(true)).truthy()
    }

    /// Watch every installed game in the library (after a scan, install, uninstall).
    pub fn watch_refresh(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        if !self.watch_on(c) {
            c.lookout_stop()?;
            // nothing will say 'closed' any more: a card left at 'is running'
            // would stay there, over every later result (gate 2.1.0)
            self.watch.running.clear();
            self.watch.running_since.clear();
            return self.paint_watch(v, c);
        }
        let n = c.lookout_set_games(&self.lib.all_games)?;
        // a folder no longer watched never sends 'closed' either
        let watched: BTreeSet<String> =
            self.lib.all_games.iter().filter(|g| g.installed()).map(|g| folder_key(&g.install_dir())).collect();
        self.watch.running.retain(|k| watched.contains(k));
        let running = self.watch.running.clone();
        self.watch.running_since.retain(|(k, _)| running.contains(k));
        if n.truthy() {
            c.lookout_start()?;
        }
        self.paint_watch(v, c)
    }

    fn paint_watch(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        let n = if self.watch_on(c) { c.lookout_count()? } else { ji(0) };
        let text = if n.truthy() { format!("watching {}", pstr(&n)) } else { "watch off".into() };
        v.set_watching(n.truthy(), &text);
        v.draw_rail();
        Ok(())
    }

    pub fn toggle_watch(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        let top = v.menu_top();
        if top.is_some() && self.watch.watch_menu == top {
            v.menu_pop();
            return Ok(());
        }
        let on = self.watch_on(c);
        let bg = c.prefs_get("watch_background").unwrap_or(J::Bool(false)).truthy();
        let n = c.lookout_count()?;
        let items = vec![
            Some(MenuItem {
                label: format!("{}watch installed games ({}) while the tool is open", if on { "\u{2022} " } else { "  " }, pstr(&n)),
                act: MenuAct::WatchGames(on),
                enabled: true,
            }),
            Some(MenuItem {
                label: format!("{}keep watching in the tray when the window is closed", if bg { "\u{2022} " } else { "  " }),
                act: MenuAct::WatchBackground(bg),
                enabled: true,
            }),
            None,
            Some(MenuItem {
                label: "when a watched game closes, its logs are read and the answer shown".into(),
                act: MenuAct::Nothing,
                enabled: false,
            }),
        ];
        self.watch.watch_menu = Some(v.rail_menu(&items, "nav_watch", 560, 8));
        Ok(())
    }

    pub fn menu_pick(&mut self, v: &mut dyn Window, c: &dyn Backend, act: &MenuAct) -> PyResult<()> {
        match act {
            MenuAct::WatchGames(on) => {
                c.prefs_set("watch_games", &J::Bool(!on))?;
                self.watch_refresh(v, c)
            }
            MenuAct::WatchBackground(bg) => c.prefs_set("watch_background", &J::Bool(!bg)),
            MenuAct::Nothing => Ok(()),
        }
    }

    // ------------------------------------------------------------ events
    pub fn game_at(&self, folder: &str) -> Option<G> {
        let key = py::norm(folder).to_string_lossy().into_owned();
        self.lib.all_games.iter().find(|g| g.has_exe() && same_path(&g.install_dir(), &key)).cloned()
    }

    /// What is rewriting this folder right now, or "". An install,
    /// uninstall or autopilot pass on this game, a DLSS update in the folder
    /// it sits in, or an "update all" (busy with no action of one game).
    pub fn job_on(&self, v: &dyn Window, folder: &str) -> String {
        let key = folder_key(folder);
        if v.job_busy() {
            let action = v.job_action();
            if action.is_empty() {
                return "update all".into();
            }
            if let Some(g) = v.shown_game() {
                if key == folder_key(&g.install_dir()) || key == folder_key(&g.folder()) {
                    return action;
                }
            }
        }
        if let Some(job) = &self.dlss.job {
            if !job.is_empty() {
                let j = folder_key(job);
                if key == j || key.starts_with(&format!("{}\\", j.trim_end_matches('\\'))) {
                    return "the dlss update".into();
                }
            }
        }
        String::new()
    }

    pub(crate) fn on_look(&mut self, v: &mut dyn Window, c: &dyn Backend, kind: &str, folder: &str) -> PyResult<()> {
        let g = self.game_at(folder);
        let name = g.as_ref().map(|g| g.name()).unwrap_or_else(|| pp::name(&py::norm(folder).to_string_lossy()));
        let key = folder_key(folder);
        if kind == "started" {
            self.watch.running.insert(key.clone());
            let now = c.time();
            if let Some(slot) = self.watch.running_since.iter_mut().find(|(k, _)| *k == key) {
                slot.1 = now;
            } else {
                self.watch.running_since.push((key, now));
            }
            v.status(&dlss5_i18n::t!("toast.started_watching", game = name));
            if let (Some(s), Some(g)) = (v.shown_game(), &g) {
                if s.is(g) {
                    v.refresh("game", true);
                }
            }
            v.write(&format!("> {name} started - the watcher read what it loaded"), "ok");
            self.clip_watch(v, folder);
            return Ok(());
        }
        self.watch.running.remove(&key);
        self.watch.running_since.retain(|(k, _)| *k != key);
        // A pass that waits for the game to close is rewriting this folder:
        // reading it now answered from half an install, overwrote the result
        // and offered the very route being installed.
        let job = self.job_on(v, folder);
        if !job.is_empty() {
            v.write(&format!("> {name} closed while {job} runs on it - that job gives the answer"), "");
            return Ok(());
        }
        // closed: read the logs back, off the window thread
        v.status(&dlss5_i18n::t!("toast.closed_reading", game = name));
        let sm = self.sm(c);
        let folder = folder.to_string();
        v.spawn(Box::new(move |c, post| {
            let p = py::norm(&folder).to_string_lossy().into_owned();
            let rep = (|| -> PyResult<Report> {
                let lf = c.last_failure(&p)?;
                c.diagnose_analyse(&p, &lf)
            })();
            let Ok(rep) = rep else {
                c.log_exception("reading a watched game's logs");
                return;
            };
            // Windows' fault record, as "did it work?" reads it: without it the
            // watcher said "working" about a session that ended in a crash.
            let mut crash = None;
            let exe = g.as_ref().and_then(|g| g.exe()).map(|e| pp::name(&e)).unwrap_or_default();
            if !exe.is_empty() {
                crash = c.windows_crash(&p, &exe).map(|x| x.0).unwrap_or(None);
            }
            // the person's own answer in the probe's overlay tab: a "works"
            // records the versions that worked, as "did it work?" yes does
            if let Some(gg) = g.as_ref() {
                if c.probe_verdict(gg).is_err() {
                    c.log_exception("reading the probe's verdict");
                }
            }
            let offered = offered_routes(c, g.as_ref(), &rep, &sm, true);
            let measured = card_measure(c, g.as_ref(), &folder, &rep);
            post(Msg::LookDiag(folder, rep, offered, crash, measured));
        }));
        Ok(())
    }

    // ------------------------------------------------------------ in-game clips
    /// While a watched game runs, the in-game tab's 'record' request (a file
    /// the add-on writes in the game folder) is looked for once a second;
    /// the clip itself is made on a worker.
    pub(crate) fn clip_watch(&mut self, v: &mut dyn Window, folder: &str) {
        v.after(CLIP_POLL_MS, Timer::ClipPoll { folder: folder.to_string() });
    }

    pub(crate) fn clip_tick(&mut self, v: &mut dyn Window, folder: &str) {
        if !self.watch.running.contains(&folder_key(folder)) {
            return;
        }
        let g = self.game_at(folder);
        let target = match g.as_ref().and_then(|g| g.exe()) {
            Some(e) if !e.is_empty() => e,
            _ => py::norm(folder).to_string_lossy().into_owned(),
        };
        let folder = folder.to_string();
        v.spawn(Box::new(move |c, post| {
            let mut logs: Vec<String> = vec![];
            let r = c.clip_poll(&target, &mut |t| logs.push(format!("  {t}")));
            for l in logs {
                post(Msg::Log(l, String::new()));
            }
            match r {
                Ok(out) => post(Msg::ClipPoll(folder, if out.truthy() { py_str(&out) } else { String::new() }, String::new())),
                Err(e) => post(Msg::ClipPoll(folder, String::new(), if e.msg.is_empty() { e.cls.clone() } else { e.msg.clone() })),
            }
        }));
    }

    pub(crate) fn on_clippoll(&mut self, v: &mut dyn Window, folder: String, out: String, err: String) -> PyResult<()> {
        let g = self.game_at(&folder);
        let name = g.as_ref().map(|g| g.name()).unwrap_or_else(|| pp::name(&py::norm(&folder).to_string_lossy()));
        if !out.is_empty() {
            v.write(&format!("> {name}: clip saved - {out}"), "ok");
            v.status(&format!("clip saved: {}", pp::name(&out)));
        } else if !err.is_empty() {
            v.write(&format!("[fail] {name}: no clip - {err}"), "err");
        }
        if self.watch.running.contains(&folder_key(&folder)) {
            self.clip_watch(v, &folder);
        }
        Ok(())
    }

    pub fn is_running(&self, g: Option<&G>) -> bool {
        g.map(|g| self.watch.running.contains(&folder_key(&g.install_dir()))).unwrap_or(false)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn on_lookdiag(&mut self, v: &mut dyn Window, c: &dyn Backend, folder: String, mut rep: Report,
                              offered: J, crash: Option<J>, measured: J) -> PyResult<()> {
        let mut crash = crash;
        let Some(g) = self.game_at(&folder) else { return Ok(()) };
        let job = self.job_on(v, &folder);
        if !job.is_empty() {
            // a job started while the logs were being read
            v.write(&format!("> {} closed while {job} runs on it - that job gives the answer", g.name()), "");
            return Ok(());
        }
        let d = g.install_dir();
        if let Some(cr) = &crash {
            if !c.crash_is_this_session(cr, &d)?.truthy() {
                crash = None; // an earlier launch's fault
            }
        }
        let mut closing = J::Null;
        if let Some(cr) = &crash {
            if c.fault_while_closing(&d, cr)?.truthy() {
                // #289: shown - under the answer, and in the report - and not counted
                closing = c.note_closing_fault(&rep, cr)?;
                crash = None;
            }
        }
        let module = match &crash {
            Some(cr) => str_or_empty(dget(cr, "module")),
            None => String::new(),
        };
        let at_mod = if module.is_empty() { ".".to_string() } else { format!(" in {module}.") };
        let mut said = rep.verdict.clone();
        if let Some(cr) = &crash {
            // the game page's wording (crash_overrides), so the two answers agree
            if said.starts_with("Working") {
                said = format!("It ran, and then the game crashed - Windows recorded the fault{at_mod}");
            } else if rep.never_ran && c.fault_in_this_folder(cr, &d)?.truthy() {
                said = format!("It started, and nothing here recorded the session - Windows recorded the fault{at_mod}");
            } else if c.waiting_verdict(&rep)?.truthy() && !rep.never_ran {
                said = pstr(&c.crashed_waiting(&module)?);
                rep.findings.retain(|f| !format!("{} {}", f.title, f.detail).contains("play once and check again"));
            }
        }
        let working = said.starts_with("Working") && crash.is_none();
        let (nxt, why) = self.next_route(c, &g, &rep, &offered)?;
        if said != rep.verdict {
            // #294 #295: the report prints rep.verdict, and it said "Working."
            // beside Windows' fault record - the correction lived in `said`
            // alone. After next_route, which reads the verdict the offered
            // routes were worked out from.
            if rep.never_ran {
                rep.never_ran = false;
                let kept: Vec<Finding> = rep
                    .findings
                    .iter()
                    .filter(|f| !f.title.starts_with("If you DID start it") && !f.title.starts_with("The likeliest reason:"))
                    .cloned()
                    .collect();
                rep.findings = dlss5_diagnose_model::drop_never_ran(&kept);
            }
            rep.verdict = said.clone();
            let exe = crash.as_ref().and_then(|cr| dget(cr, "exe")).map(pstr).unwrap_or_else(|| "the game".into());
            rep.add(BAD, &format!("Windows recorded {exe} faulting{at_mod}"), "");
        }
        let mut entry = jdict(vec![
            ("ok", J::Bool(working)),
            ("said", js(&said.chars().take(90).collect::<String>())),
            ("fps", J::Null),
        ]);
        if nxt.truthy() {
            // Kept with the answer, so "try <route>" outlives a restart. Every
            // other writer of this entry (install, uninstall, autopilot, did
            // it work?) replaces or drops it, and the offer with it.
            dset(&mut entry, "next", nxt.clone());
            dset(&mut entry, "why", js(&why));
        }
        dset(&mut self.lib.verdicts, &d, entry);
        c.prefs_set("last_verdicts", &self.lib.verdicts)?;
        if v.shown_game().map(|s| s.is(&g)).unwrap_or(false) {
            let findings: Vec<J> = rep
                .findings
                .iter()
                .filter(|f| f.level == "bad" || f.level == "warn")
                .take(3)
                .map(|f| J::List(vec![js(&f.level), js(&f.title)]))
                .collect();
            let result = jdict(vec![
                ("kind", js("diagnosis")),
                ("ok", J::Bool(working)),
                ("ran", J::Bool(rep.ran)),
                ("title", js(&said)),
                ("at", J::Float(c.time())),
                ("findings", J::List(findings)),
            ]);
            let m = if working { measured.clone() } else { J::Null };
            v.set_game_result(&rep, &crash, &m, &result);
        }
        v.write("", "");
        v.write(&format!("=== {} closed: {said} ===", g.name()), if working { "ok" } else { "warn" });
        if closing.truthy() {
            v.write(&format!("[--]   {}", pstr(&closing)), "");
            v.write(CLOSING_FAULT_NOTE, "");
        }
        let title = dlss5_i18n::t!("toast.closed", game = g.name());
        let text = if crash.is_some() {
            format!(
                "{}{}",
                if module.is_empty() { dlss5_i18n::t!("toast.crashed") } else { dlss5_i18n::t!("toast.crashed_in", module = module) },
                if why.is_empty() { String::new() } else { format!(" - {why}") }
            )
        } else if working {
            dlss5_i18n::t!("toast.working")
        } else if !why.is_empty() {
            why.clone()
        } else {
            first_words(&dlss5_i18n::verdict(&rep.verdict, None), 60)
        };
        let nx = pstr(&nxt);
        let mut actions = vec![(dlss5_i18n::t!("btn.did_it_work"), ToastAct::Check(g.clone()), !nxt.truthy())];
        if nxt.truthy() {
            // try_next runs the rest of the pass from nxt: with more than one
            // route left that is autopilot going on, and it says so
            let plan = self.watch.plans.get(&js(&g.install_dir())).cloned().unwrap_or(J::Null);
            let plan = if is_dict(&plan) { plan } else { J::Dict(Dict::new()) };
            let done = iter_j(&route_list(dget(&plan, "tried"))).unwrap_or_default();
            let left = iter_j(&route_list(dget(&plan, "routes")))
                .unwrap_or_default()
                .into_iter()
                .filter(|r| !done.iter().any(|t| jeq(t, r)))
                .count();
            let label = if left > 1 { dlss5_i18n::t!("btn.try_rest") } else { dlss5_i18n::t!("btn.try_route", route = route_name(&nx)) };
            actions.insert(0, (label, ToastAct::TryNext(g.clone(), nx.clone()), true));
        }
        let toast = Toast {
            title: title.clone(),
            text: text.clone(),
            actions,
            accent: if working { library::OK } else { library::WARN },
            glyph: if working { "check" } else { "warn" },
            timeout: 15000,
        };
        if self.watch.hidden_to_tray && self.watch.tray {
            let more = if nxt.truthy() { format!(" - {}", dlss5_i18n::t!("toast.open_to_try", route = route_name(&nx))) } else { String::new() };
            v.tray_notify(&title, &format!("{text}{more}"), !working);
            // opening the window from the tray lands on this game with the same answer and offer
            self.watch.pending_open = Some((g.clone(), toast));
        } else {
            v.toast(&toast);
        }
        v.refresh("library", true);
        v.refresh("game", true);
        Ok(())
    }

    /// (route, why) when this verdict is one another route could change and
    /// a route is left to try: the rest of this game's autopilot pass, or -
    /// for a game that was installed by hand - the routes it is offered.
    pub fn next_route(&mut self, c: &dyn Backend, g: &G, rep: &Report, offered: &J) -> PyResult<(J, String)> {
        if !ran(rep, true) || !dlss5_verdicts::route_failed(&rep.verdict) {
            return Ok((js(""), String::new()));
        }
        let man = c.manifest(&g.install_dir())?;
        let man = if man.truthy() { man } else { J::Dict(Dict::new()) };
        let p = get_py(&man, "path")?.cloned().unwrap_or(J::Null);
        let route = if p.truthy() { pstr(&p) } else { rep.route.clone() };
        let key = js(&g.install_dir());
        let plan = self.watch.plans.get(&key).cloned().unwrap_or(J::Null);
        let plan = if !is_dict(&plan) || !plan.truthy() {
            if !offered.truthy() {
                return Ok((js(""), String::new()));
            }
            // Kept, so "try <route>" continues from here and a later close
            // does not offer the route that just failed again.
            let tried = if route.is_empty() { vec![] } else { vec![js(&route)] };
            self.remember_plan(c, g, &iter_j(offered)?, &tried)?;
            self.watch.plans.get(&key).cloned().unwrap()
        } else {
            let tried0 = route_list(dget(&plan, "tried"));
            if !route.is_empty() && !contains(&tried0, &route)? {
                let routes = iter_j(&route_list(dget(&plan, "routes")))?;
                let mut tried = iter_j(&tried0)?;
                tried.push(js(&route));
                self.remember_plan(c, g, &routes, &tried)?;
                self.watch.plans.get(&key).cloned().unwrap()
            } else {
                plan
            }
        };
        let mut tried = iter_j(&route_list(dget(&plan, "tried")))?;
        if tried.iter().any(|x| !pj::hashable(x)) {
            return Err(PyErr::new("TypeError", "unhashable type"));
        }
        if !route.is_empty() {
            tried.push(js(&route));
        }
        let all = iter_j(&route_list(dget(&plan, "routes")))?;
        if all.iter().any(|x| !pj::hashable(x)) {
            return Err(PyErr::new("TypeError", "unhashable type"));
        }
        let left: Vec<J> = all.into_iter().filter(|r| !tried.iter().any(|t| jeq(t, r))).collect();
        if left.is_empty() {
            return Ok((js(""), String::new()));
        }
        Ok((left[0].clone(), dlss5_verdicts::why_next(&rep.verdict, &route_name(&route))))
    }

    /// Open the game and continue its pass from `route`. Waits for the page
    /// to be read, at most TRY_WAIT, and only while this game stays open.
    pub fn try_next(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G, route: &str) {
        if v.job_busy() {
            let a = v.job_action();
            v.status(&format!(
                "busy with {} - try {} when it ends",
                if a.is_empty() { "another job" } else { a.as_str() },
                route_name(route)
            ));
            return;
        }
        let plan = self.watch.plans.get(&js(&g.install_dir())).cloned().unwrap_or(J::Null);
        let plan = if is_dict(&plan) { plan } else { J::Dict(Dict::new()) };
        let tried = iter_j(&route_list(dget(&plan, "tried"))).unwrap_or_default();
        let mut routes: Vec<J> = iter_j(&route_list(dget(&plan, "routes")))
            .unwrap_or_default()
            .into_iter()
            .filter(|r| !tried.iter().any(|t| jeq(t, r)))
            .collect();
        if let Some(i) = routes.iter().position(|r| jeq(r, &js(route))) {
            routes = routes[i..].to_vec();
        }
        v.open_game(g);
        self.watch.next_token += 1;
        let token = self.watch.next_token;
        self.watch.try_token = Some(token);
        let deadline = c.monotonic() + TRY_WAIT;
        v.after(200, Timer::TryGo { token, g: g.clone(), route: route.into(), routes, deadline });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_go(&mut self, v: &mut dyn Window, c: &dyn Backend, token: u64, g: G, route: String,
                         routes: Vec<J>, deadline: f64) {
        if self.watch.try_token != Some(token) {
            return; // a newer "try" replaced this one
        }
        if !v.shown_game().map(|s| s.is(&g)).unwrap_or(false) {
            self.watch.try_token = None; // another game was opened: not this one's install
            return;
        }
        if !v.support_ready() {
            if c.monotonic() < deadline {
                v.after(200, Timer::TryGo { token, g, route, routes, deadline });
                return;
            }
            self.watch.try_token = None;
            v.status(&format!(
                "{} could not be read in time - press autopilot on its page to try {}",
                g.name(),
                route_name(&route)
            ));
            return;
        }
        self.watch.try_token = None;
        if v.job_busy() {
            let a = v.job_action();
            v.status(&format!(
                "busy with {} - try {} when it ends",
                if a.is_empty() { "another job" } else { a.as_str() },
                route_name(&route)
            ));
            return;
        }
        v.autopilot(&routes, false);
    }

    /// The toast's 'did it work?': open the game and read its logs once its
    /// page is read - the same wait, and the same give-up, as try_next.
    pub fn check_game(&mut self, v: &mut dyn Window, c: &dyn Backend, g: &G) {
        v.open_game(g);
        self.watch.next_token += 1;
        let token = self.watch.next_token;
        self.watch.try_token = Some(token);
        let deadline = c.monotonic() + TRY_WAIT;
        v.after(200, Timer::CheckGo { token, g: g.clone(), deadline });
    }

    pub(crate) fn check_go(&mut self, v: &mut dyn Window, c: &dyn Backend, token: u64, g: G, deadline: f64) {
        if self.watch.try_token != Some(token) {
            return;
        }
        if !v.shown_game().map(|s| s.is(&g)).unwrap_or(false) {
            self.watch.try_token = None;
            return;
        }
        if !v.support_ready() {
            if c.monotonic() < deadline {
                v.after(200, Timer::CheckGo { token, g, deadline });
                return;
            }
            self.watch.try_token = None;
            v.status(&format!("{} could not be read in time - press 'did it work?' on its page", g.name()));
            return;
        }
        self.watch.try_token = None;
        if v.job_busy() {
            let a = v.job_action();
            v.status(&format!(
                "busy with {} - press 'did it work?' when it ends",
                if a.is_empty() { "another job" } else { a.as_str() }
            ));
            return;
        }
        v.diagnose();
    }

    pub fn toast_pick(&mut self, v: &mut dyn Window, c: &dyn Backend, act: &ToastAct) {
        match act {
            ToastAct::Open(g) => v.open_game(g),
            ToastAct::TryNext(g, r) => self.try_next(v, c, g, r),
            ToastAct::Check(g) => self.check_game(v, c, g),
        }
    }

    pub fn remember_plan(&mut self, c: &dyn Backend, g: &G, routes: &[J], tried: &[J]) -> PyResult<()> {
        self.watch.plans.set(js(&g.install_dir()), jdict(vec![("routes", J::List(routes.to_vec())), ("tried", J::List(tried.to_vec()))]));
        c.prefs_set("autopilot_plans", &J::Dict(self.watch.plans.clone()))
    }

    // ------------------------------------------------------------ the tray
    pub fn on_close(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        // Never the reason the window does not close.
        let _ = v.remember_window();
        if c.prefs_get("watch_background").unwrap_or(J::Bool(false)).truthy()
            && self.watch_on(c)
            && c.lookout_count()?.truthy()
        {
            if !self.watch.tray {
                v.tray_new("DLSS 5 Autopilot - watching your games");
                self.watch.tray = true;
            }
            if v.tray_show()? {
                self.watch.hidden_to_tray = true;
                v.withdraw();
                let n = c.lookout_count()?;
                v.tray_notify(
                    &dlss5_i18n::t!("toast.still_watching"),
                    &dlss5_i18n::tn!("toast.still_watching_text", pstr(&n).parse::<i64>().unwrap_or(0)),
                    false,
                );
                return Ok(());
            }
        }
        self.quit(v, c);
        Ok(())
    }

    pub(crate) fn on_tray(&mut self, v: &mut dyn Window, c: &dyn Backend, ev: &str) -> PyResult<()> {
        if ev == "open" {
            self.watch.hidden_to_tray = false;
            v.deiconify();
            v.lift();
            let _ = v.focus_force();
            if let Some((g, toast)) = self.watch.pending_open.take() {
                v.open_game(&g);
                v.after(400, Timer::TrayToast(toast));
            }
        } else if ev == "quit" {
            self.quit(v, c);
        }
        Ok(())
    }

    pub fn quit(&mut self, v: &mut dyn Window, c: &dyn Backend) {
        let _ = (|| -> PyResult<()> {
            c.lookout_stop()?;
            if self.watch.tray {
                v.tray_hide();
            }
            Ok(())
        })();
        v.destroy();
    }
}

/// `x or []`
/// FIXED (ctl-watch-plan): a plan's "routes"/"tried" as written by
/// remember_plan: a list of route names. A hand-edited string made `in` a
/// substring test and list() split it into letters; a number or a dict in
/// it raised. Anything else is no list, and non-text entries are dropped.
fn route_list(v: Option<&J>) -> J {
    match v {
        Some(J::List(l)) => J::List(l.iter().filter(|x| matches!(x, J::Str(_))).cloned().collect()),
        _ => J::List(vec![]),
    }
}

/// CLIP_POLL_MS: the in-game 'record' request is looked for once a second
pub const CLIP_POLL_MS: u64 = 1000;
