//! The runtime between the pages and the controllers (app.py's App, its
//! queue and `_pump`).
//!
//! The controllers (dlss5-ctl-game's GameControl, dlss5-ctl's Ctl) live in
//! one `St` behind a mutex. Three kinds of code touch it:
//!
//! - the controller thread (`run`): every handler a person starts (a click,
//!   a pick, a key), every Msg a worker posts and every timer, one at a time
//!   and in order. A handler may ask a question (`View::ask`, a file
//!   picker): that blocks THIS thread until the person answers, while the
//!   window keeps drawing - Tk's nested wait_variable loop, without a nested
//!   loop. Post work with `Rt::run`, `Rt::game` or `Rt::ctl`.
//! - workers (`View::spawn`): a Job runs on its own thread and posts Msgs
//!   back to the controller thread's queue, so they arrive in order.
//! - the UI thread, while it draws: `Rt::try_st` (never blocks). While a
//!   handler holds the state (it is asking, or working) the page draws the
//!   shapes it drew last time (`Frame::draw`), so the window never freezes
//!   and never goes blank behind a dialog. Queries that take a View may run
//!   here with `Rt::win`; a question asked from the UI thread is refused
//!   (logged, answered as cancel) because it would wait for itself.
//!
//! Calls from GameControl into the rest of the app (forget_row,
//! dlss_reread, remember_library, ...) and from Ctl into the game page
//! (open_game, autopilot) cannot run inside the other's borrow; they are
//! queued in `AppState::later` and run right after the handler that made
//! them, on the controller thread, before anything else in the queue.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use dlss5_core::py::json::{from_serde, to_serde, J};
use dlss5_ctl::library::{BannerAct, LibraryView};
use dlss5_ctl::watch::{MenuAct, Toast as CToast, ToastAct, WatchView};
use dlss5_ctl::{dlss::DlssView, video::VideoView, Backend, Ctl, Report, G};
use dlss5_ctl_game::{CoreRef, Game, GameControl, PyErr, PyResult, V};
use eframe::egui::{self, epaint::ClippedShape, LayerId};

use crate::kit::Kit;
use crate::shell::{Action, Answer, Banner, Handle, Question, Tag, Toast};
use crate::theme::{self as T, Rgb};

pub type Backends = (CoreRef, Arc<dyn Backend>);

// ------------------------------------------------------------ app state

/// What a banner, toast or menu action does when picked.
#[derive(Clone)]
pub enum Act {
    Lib(BannerAct),
    Toast(ToastAct),
    Menu(MenuAct),
    /// app.py's own: report it (crash), update now / restart, try again,
    /// copy report, save zip, show it
    App(String),
}

/// A deferred call across the two controllers (see the module comment).
#[derive(Clone)]
pub enum Later {
    ForgetRow(Option<Game>),
    DlssReread(Option<Game>),
    RememberLibrary,
    WatchRefresh,
    CheckStale,
    OfferCrashReport,
    RememberPlan(Game, Vec<String>, Vec<String>),
    OpenGame(G),
    Autopilot(Vec<J>, bool),
    Diagnose,
}

/// App's own fields (app.py's __init__), beside the controllers'.
#[derive(Default)]
pub struct AppState {
    /// the game whose page is open (App.game), the library's shared object
    pub shown: Option<G>,
    pub update_url: Option<String>,
    pub update_ready: Option<String>,
    pub crash_shown: bool,
    pub later: Vec<Later>,
    /// banner key -> its actions; toast title -> its actions
    pub banner_acts: HashMap<String, Vec<Act>>,
    pub toast_acts: Vec<(String, Vec<Act>)>,
    /// the watch menu on screen: id and its acts
    pub menu: Option<(u64, Vec<Option<MenuAct>>)>,
    /// the report banner's body/folder/name (app.py's closures)
    pub report: Option<(String, Option<String>, String)>,
    /// GameControl's result was set from the watcher (set_game_result)
    pub game_result: Option<(Report, Option<J>, J, J)>,
}

pub struct St {
    pub game: GameControl,
    pub ctl: Ctl,
    pub app: AppState,
}

// ------------------------------------------------------------ what the UI thread is told

/// What the controllers ask of the window that only the UI thread can do.
#[derive(Clone, Debug, PartialEq)]
pub enum UiCmd {
    Refresh(String, bool),
    OpenSettings,
    OpenCompare(String, String),
    /// the watch menu: (id, labels/enabled, width, max_rows)
    RailMenu(u64, Vec<Option<(String, bool)>>, f32, usize),
    MenuPop,
    DrawRail,
    Withdraw,
    Deiconify,
    Lift,
    Destroy,
    TrayNew(String),
    TrayNotify(String, String, bool),
    TrayHide,
    RememberWindow,
    DlssProgress,
    VideoProgress,
    PaintProgress,
}

/// A picture a controller made (LibraryView::photo): RGB, w, h. The UI
/// thread turns it into a texture the first time it draws it.
pub struct Pic {
    pub rgb: Arc<Vec<u8>>,
    pub w: usize,
    pub h: usize,
    pub tex: Option<egui::TextureHandle>,
}

/// The parts every thread shares.
pub struct Shared {
    pub handle: Handle,
    pub ctx: egui::Context,
    tx: Sender<Work>,
    pub ui: Mutex<Vec<UiCmd>>,
    /// the page on screen ("" for none), kept by the UI thread
    pub page: Mutex<String>,
    pub pics: Mutex<BTreeMap<String, Pic>>,
    pub backend: Arc<dyn Backend>,
    pub core: CoreRef,
    pub log_path: String,
    ui_thread: ThreadId,
    /// the watch menu that is open, by its id (WatchView::menu_top)
    pub menu_open: Mutex<Option<u64>>,
    pub watching: AtomicBool,
    pub tray_ok: AtomicBool,
    next: AtomicU64,
    /// redraw generation per page (View::refresh)
    pub gen: Mutex<HashMap<String, u64>>,
    pub busy_handler: AtomicBool,
    /// a test or capture answers every question with this instead of asking
    pub auto_answer: Mutex<Option<bool>>,
    /// UiCmds for one page, by page name (the app routes them; the page
    /// takes them with Rt::inbox while it draws)
    pub inbox: Mutex<HashMap<String, Vec<UiCmd>>>,
    /// a dialog or a modal overlay is up (set by the app every frame): a
    /// page must not take typing under it
    pub dialog_up: AtomicBool,
    /// the pages taken off the rail (#293), as the shell holds them (set by
    /// the app every frame; prefs are not written in a check)
    pub rail_hidden: Mutex<std::collections::HashSet<String>>,
}

impl Shared {
    pub fn id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed) + 1
    }
    pub fn ui(&self, c: UiCmd) {
        self.ui.lock().unwrap_or_else(|e| e.into_inner()).push(c);
        self.ctx.request_repaint();
    }
    fn on_ui(&self) -> bool {
        std::thread::current().id() == self.ui_thread
    }
    pub fn post(&self, w: Work) {
        let _ = self.tx.send(w);
    }
}

// ------------------------------------------------------------ work

type StFn = Box<dyn FnOnce(&mut St, &Arc<Shared>) + Send>;

pub enum Work {
    Run(StFn),
    GMsg(dlss5_ctl_game::Msg),
    CMsg(dlss5_ctl::Msg),
    Later(Vec<Later>),
    GAfter(u64, u64, dlss5_ctl_game::Timer),
    GCancel(u64),
    CAfter(u64, dlss5_ctl::Timer),
    /// the Lookout queued events: drain Backend::lookout_msgs()
    Look,
    Quit,
}

/// The pages' way to the controllers.
#[derive(Clone)]
pub struct Rt {
    pub st: Arc<Mutex<St>>,
    pub sh: Arc<Shared>,
}

impl Rt {
    /// Build the controllers and start their thread. Called on the UI thread.
    pub fn start(handle: Handle, ctx: &egui::Context, b: Backends, log_path: &str) -> PyResult<Rt> {
        let (tx, rx) = channel();
        let game = GameControl::new(b.0.clone())?;
        let ctl = Ctl::new(&*b.1)?;
        let st = Arc::new(Mutex::new(St { game, ctl, app: AppState::default() }));
        let sh = Arc::new(Shared {
            handle,
            ctx: ctx.clone(),
            tx,
            ui: Mutex::new(vec![]),
            page: Mutex::new(String::new()),
            pics: Mutex::new(BTreeMap::new()),
            backend: b.1,
            core: b.0,
            log_path: log_path.to_string(),
            ui_thread: std::thread::current().id(),
            menu_open: Mutex::new(None),
            watching: AtomicBool::new(false),
            tray_ok: AtomicBool::new(false),
            next: AtomicU64::new(0),
            gen: Mutex::new(HashMap::new()),
            busy_handler: AtomicBool::new(false),
            auto_answer: Mutex::new(None),
            inbox: Mutex::new(HashMap::new()),
            dialog_up: AtomicBool::new(false),
            rail_hidden: Mutex::new(Default::default()),
        });
        let rt = Rt { st: st.clone(), sh: sh.clone() };
        // the Lookout's events reach the controller thread as they happen
        let tx = sh.tx.clone();
        sh.backend.lookout_wake(Box::new(move || {
            let _ = tx.send(Work::Look);
        }));
        std::thread::Builder::new()
            .name("dlss5-controllers".into())
            .spawn(move || controller_loop(st, sh, rx))
            .map_err(|e| PyErr::new("RuntimeError", e.to_string()))?;
        Ok(rt)
    }

    /// The state for drawing, or None while a handler holds it.
    pub fn try_st(&self) -> Option<MutexGuard<'_, St>> {
        match self.st.try_lock() {
            Ok(g) => Some(g),
            Err(std::sync::TryLockError::Poisoned(p)) => Some(p.into_inner()),
            Err(_) => None,
        }
    }

    /// Run `f` on the controller thread with the whole state.
    pub fn run(&self, f: impl FnOnce(&mut St, &Arc<Shared>) + Send + 'static) {
        self.sh.post(Work::Run(Box::new(f)));
    }

    /// A GameControl handler on the controller thread.
    pub fn game(&self, f: impl FnOnce(&mut GameControl, &mut dyn dlss5_ctl_game::View) -> PyResult<()> + Send + 'static) {
        self.run(move |st, sh| {
            let St { game, app, .. } = st;
            let mut w = Win::new(sh, None, app);
            let r = f(game, &mut w);
            report_err(sh, game, &mut w, r, "click");
        });
    }

    /// A Ctl handler on the controller thread.
    pub fn ctl(&self, f: impl FnOnce(&mut Ctl, &mut dyn dlss5_ctl::Window, &dyn Backend) -> PyResult<()> + Send + 'static) {
        self.run(move |st, sh| {
            let St { game, ctl, app } = st;
            let b = sh.backend.clone();
            let mut w = Win::new(sh, Some(game), app);
            if let Err(e) = f(ctl, &mut w, &*b) {
                internal_error(sh, &mut w, &e, "click", false);
            }
        });
    }

    /// A View for a query made while drawing (UI thread).
    pub fn win<'a>(&'a self, game: Option<&'a mut GameControl>, app: &'a mut AppState) -> Win<'a> {
        Win::new(&self.sh, game, app)
    }

    /// After a query on the UI thread queued cross calls, hand them over.
    pub fn flush_later(&self, app: &mut AppState) {
        if !app.later.is_empty() {
            let l = std::mem::take(&mut app.later);
            self.sh.post(Work::Later(l));
        }
    }

    pub fn take_ui(&self) -> Vec<UiCmd> {
        std::mem::take(&mut *self.sh.ui.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// What the app routed to this page since it last looked.
    pub fn inbox(&self, page: &str) -> Vec<UiCmd> {
        self.sh.inbox.lock().unwrap_or_else(|e| e.into_inner()).remove(page).unwrap_or_default()
    }

    pub fn to_page(&self, page: &str, c: UiCmd) {
        self.sh.inbox.lock().unwrap_or_else(|e| e.into_inner()).entry(page.to_string()).or_default().push(c);
        self.sh.ctx.request_repaint();
    }

    /// A dialog or modal overlay is up (last frame).
    pub fn dialog_open(&self) -> bool {
        self.sh.dialog_up.load(Ordering::Relaxed)
    }

    /// The pages off the rail, as the shell has them now.
    pub fn rail_hidden(&self) -> std::collections::HashSet<String> {
        self.sh.rail_hidden.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn backend(&self) -> &dyn Backend {
        &*self.sh.backend
    }

    pub fn core(&self) -> &CoreRef {
        &self.sh.core
    }

    pub fn gen(&self, page: &str) -> u64 {
        *self.sh.gen.lock().unwrap_or_else(|e| e.into_inner()).get(page).unwrap_or(&0)
    }

    /// A controller picture as a texture (made on first use, UI thread).
    pub fn pic(&self, ctx: &egui::Context, key: &str) -> Option<(egui::TextureId, f32, f32)> {
        let mut pics = self.sh.pics.lock().unwrap_or_else(|e| e.into_inner());
        let p = pics.get_mut(key)?;
        if p.tex.is_none() {
            p.tex = Some(crate::imaging::texture(ctx, key, &p.rgb, p.w, p.h));
        }
        p.tex.as_ref().map(|t| (t.id(), p.w as f32, p.h as f32))
    }

    pub fn quit(&self) {
        self.sh.post(Work::Quit);
    }
}

fn report_err(sh: &Arc<Shared>, game: &mut GameControl, w: &mut Win, r: PyResult<()>, what: &str) {
    if let Err(e) = r {
        let _ = game.core.call("log.exception", vec![serde_json::json!(format!("handling '{what}'"))]);
        internal_error(sh, w, &e, what, false);
    }
}

fn internal_error(sh: &Arc<Shared>, w: &mut Win, e: &PyErr, what: &str, ends: bool) {
    sh.backend.log_exception(&format!("handling '{what}': {}: {}", e.cls, e.msg));
    if ends {
        if let Some(g) = w.game.as_deref_mut() {
            g.busy = false;
        }
    }
    let lp = sh.log_path.clone();
    dlss5_ctl_game::View::write(w, &format!("!! internal error - see the log file ({lp})"), "err");
    dlss5_ctl_game::View::offer_crash_report(w);
}

// ------------------------------------------------------------ the controller thread

fn lock(st: &Mutex<St>) -> MutexGuard<'_, St> {
    st.lock().unwrap_or_else(|e| e.into_inner())
}

/// App's fields that both controllers hold a copy of: the job flag, the
/// card's sm, the verdicts and the plans. Ctl's are the truth between
/// handlers; GameControl gets them before each of its handlers and gives
/// them back after.
fn sync_in(st: &mut St) {
    let v = to_serde(&st.ctl.lib.verdicts);
    if let V::Object(m) = v {
        st.game.verdicts = m;
    }
    st.game.plans = to_serde(&J::Dict(st.ctl.watch.plans.clone()));
    if st.game.sm.is_none() {
        let sm = st.ctl.lib.sm.lock().map(|j| j.clone()).unwrap_or(J::Null);
        st.game.sm = sm.to_int().ok().and_then(|i| i.to_i64());
    }
}

fn sync_out(st: &mut St) {
    st.ctl.lib.verdicts = from_serde(&V::Object(st.game.verdicts.clone()));
    if let J::Dict(d) = from_serde(&st.game.plans) {
        st.ctl.watch.plans = d;
    }
}

fn controller_loop(st: Arc<Mutex<St>>, sh: Arc<Shared>, rx: Receiver<Work>) {
    // (due, id) -> timer; ctl timers carry id 0 and a unique sequence
    let mut gt: Vec<(Instant, u64, dlss5_ctl_game::Timer)> = vec![];
    let mut ct: Vec<(Instant, u64, dlss5_ctl::Timer)> = vec![];
    loop {
        let now = Instant::now();
        let next = gt.iter().map(|t| t.0).chain(ct.iter().map(|t| t.0)).min();
        let w = match next {
            Some(t) if t <= now => None,
            Some(t) => match rx.recv_timeout(t - now) {
                Ok(w) => Some(w),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(w) => Some(w),
                Err(_) => return,
            },
        };
        let now = Instant::now();
        let mut due_g = vec![];
        let mut due_c = vec![];
        if w.is_none() {
            gt.sort_by_key(|t| (t.0, t.1));
            while gt.first().map(|t| t.0 <= now).unwrap_or(false) {
                due_g.push(gt.remove(0).2);
            }
            ct.sort_by_key(|t| (t.0, t.1));
            while ct.first().map(|t| t.0 <= now).unwrap_or(false) {
                due_c.push(ct.remove(0).2);
            }
        }
        let mut items: Vec<Work> = vec![];
        if let Some(w) = w {
            match w {
                Work::GAfter(id, ms, t) => {
                    gt.push((now + Duration::from_millis(ms), id, t));
                    continue;
                }
                Work::GCancel(id) => {
                    gt.retain(|t| t.1 != id);
                    continue;
                }
                Work::CAfter(ms, t) => {
                    ct.push((now + Duration::from_millis(ms), sh.id(), t));
                    continue;
                }
                Work::Quit => return,
                o => items.push(o),
            }
        }
        sh.busy_handler.store(true, Ordering::Relaxed);
        let mut g = lock(&st);
        for t in due_g {
            step(&mut g, &sh, Step::GTimer(t));
        }
        for t in due_c {
            step(&mut g, &sh, Step::CTimer(t));
        }
        for w in items {
            match w {
                Work::Run(f) => {
                    sync_in(&mut g);
                    f(&mut g, &sh);
                    sync_out(&mut g);
                }
                Work::GMsg(m) => step(&mut g, &sh, Step::GMsg(m)),
                Work::CMsg(m) => step(&mut g, &sh, Step::CMsg(m)),
                Work::Later(l) => g.app.later.extend(l),
                Work::Look => {
                    for m in sh.backend.lookout_msgs() {
                        step(&mut g, &sh, Step::CMsg(m));
                    }
                }
                _ => {}
            }
            run_later(&mut g, &sh);
        }
        run_later(&mut g, &sh);
        drop(g);
        sh.busy_handler.store(false, Ordering::Relaxed);
        sh.ctx.request_repaint();
    }
}

enum Step {
    GMsg(dlss5_ctl_game::Msg),
    CMsg(dlss5_ctl::Msg),
    GTimer(dlss5_ctl_game::Timer),
    CTimer(dlss5_ctl::Timer),
}

fn step(st: &mut St, sh: &Arc<Shared>, s: Step) {
    sync_in(st);
    let St { game, ctl, app } = st;
    let b = sh.backend.clone();
    match s {
        Step::GMsg(m) => {
            let mut w = Win::new(sh, None, app);
            let lp = sh.log_path.clone();
            let _ = dlss5_ctl_game::pump(game, &mut w, m, &lp);
        }
        Step::GTimer(t) => {
            let mut w = Win::new(sh, None, app);
            game.timer(&mut w, t);
        }
        Step::CMsg(m) => {
            let kind = m.kind();
            let mut w = Win::new(sh, Some(game), app);
            if let Err(e) = ctl.handle(m, &mut w, &*b) {
                internal_error(sh, &mut w, &e, kind, dlss5_ctl_game::job_ends(kind));
            }
        }
        Step::CTimer(t) => {
            let mut w = Win::new(sh, Some(game), app);
            if let Err(e) = ctl.timer(t, &mut w, &*b) {
                internal_error(sh, &mut w, &e, "timer", false);
            }
        }
    }
    sync_out(st);
    run_later(st, sh);
}

/// Shared::G for a GameControl copy: the library's object with the same id
/// (its fields brought up to date), else a new one.
pub fn shared_g(ctl: &Ctl, app: &AppState, g: &Game) -> G {
    if let Some(s) = &app.shown {
        if s.r().id == g.id {
            *s.w() = g.clone();
            return s.clone();
        }
    }
    for s in &ctl.lib.all_games {
        if s.r().id == g.id {
            *s.w() = g.clone();
            return s.clone();
        }
    }
    G::new(g.clone())
}

fn run_later(st: &mut St, sh: &Arc<Shared>) {
    let mut guard = 0;
    while !st.app.later.is_empty() && guard < 64 {
        guard += 1;
        let todo = std::mem::take(&mut st.app.later);
        for l in todo {
            sync_in(st);
            let St { game, ctl, app } = st;
            let b = sh.backend.clone();
            let r: PyResult<()> = match l {
                Later::ForgetRow(g) => {
                    let sg = g.map(|g| shared_g(ctl, app, &g));
                    ctl.forget_row(sg.as_ref());
                    Ok(())
                }
                Later::DlssReread(g) => {
                    let sg = g.map(|g| shared_g(ctl, app, &g));
                    let mut w = Win::new(sh, Some(game), app);
                    ctl.dlss_reread(&mut w, &*b, sg.as_ref())
                }
                Later::RememberLibrary => ctl.remember_library(&*b),
                Later::WatchRefresh => {
                    let mut w = Win::new(sh, Some(game), app);
                    ctl.watch_refresh(&mut w, &*b)
                }
                Later::CheckStale => {
                    let mut w = Win::new(sh, Some(game), app);
                    ctl.check_stale(&mut w);
                    Ok(())
                }
                Later::OfferCrashReport => {
                    offer_crash_report(sh, app);
                    Ok(())
                }
                Later::RememberPlan(g, plan, tried) => {
                    let sg = shared_g(ctl, app, &g);
                    let p: Vec<J> = plan.iter().map(|s| J::s(s)).collect();
                    let t: Vec<J> = tried.iter().map(|s| J::s(s)).collect();
                    ctl.remember_plan(&*b, &sg, &p, &t)
                }
                Later::OpenGame(g) => {
                    app.shown = Some(g.clone());
                    let copy = g.r().clone();
                    let mut w = Win::new(sh, None, app);
                    let r = game.enter_game(&mut w, copy);
                    sh.handle.show("game");
                    r
                }
                Later::Autopilot(routes, ask) => {
                    let rs: Vec<String> = routes.iter().map(dlss5_ctl::pstr).collect();
                    let mut w = Win::new(sh, None, app);
                    game.autopilot(&mut w, Some(rs), ask)
                }
                Later::Diagnose => {
                    let mut w = Win::new(sh, None, app);
                    game.diagnose(&mut w);
                    Ok(())
                }
            };
            sync_out(st);
            if let Err(e) = r {
                let St { game, app, .. } = st;
                let mut w = Win::new(sh, Some(game), app);
                internal_error(sh, &mut w, &e, "later", false);
            }
        }
    }
}

/// app.offer_crash_report: once per run.
pub fn offer_crash_report(sh: &Arc<Shared>, app: &mut AppState) {
    if app.crash_shown {
        return;
    }
    app.crash_shown = true;
    app.banner_acts.insert("crash".into(), vec![Act::App("report it".into())]);
    sh.handle.banner(Banner {
        key: "crash".into(),
        // the act stays the English name app_act matches; the words are translated
        text: dlss5_i18n::t("crash.banner", &[]),
        actions: vec![Action { label: dlss5_i18n::t("btn.report_it", &[]), primary: true }],
        colour: T::WARN,
    });
}

// ------------------------------------------------------------ the View

/// The window as the controllers see it.
pub struct Win<'a> {
    pub sh: &'a Arc<Shared>,
    pub game: Option<&'a mut GameControl>,
    pub app: &'a mut AppState,
}

impl<'a> Win<'a> {
    pub fn new(sh: &'a Arc<Shared>, game: Option<&'a mut GameControl>, app: &'a mut AppState) -> Win<'a> {
        Win { sh, game, app }
    }

    fn blocked(&self, what: &str) -> bool {
        if self.sh.on_ui() {
            self.sh.backend.log_write(&format!("refused a question asked while drawing: {what}"));
            return true;
        }
        false
    }

    /// A picker under auto-answer is not shown; its title is recorded as
    /// "picker: <title>" in dialogs::OPENED so a check can see it was asked.
    fn picked_auto(&self, title: &str) -> bool {
        if self.auto().is_none() {
            return false;
        }
        if let Ok(mut o) = crate::dialogs::OPENED.lock() {
            o.push(format!("picker: {title}"));
        }
        true
    }

    fn auto(&self) -> Option<bool> {
        *self.sh.auto_answer.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ask_q(&mut self, q: Question) -> Answer {
        if self.blocked(&q.title) {
            return if q.entry.is_some() { Answer::Text(None) } else { Answer::Yes(false) };
        }
        if let Some(a) = self.auto() {
            return if q.entry.is_some() { Answer::Text(None) } else { Answer::Yes(a) };
        }
        self.sh.handle.ask(q)
    }

    fn colour(name: &str) -> Rgb {
        match name {
            "warn" | "WARN" => T::WARN,
            "ok" | "OK" => T::OK,
            "muted" | "MUTED" => T::MUTED,
            _ => T::AMBER,
        }
    }
}

fn refresh(sh: &Shared, page: &str, soft: bool) {
    *sh.gen.lock().unwrap_or_else(|e| e.into_inner()).entry(page.to_string()).or_insert(0) += 1;
    sh.ui(UiCmd::Refresh(page.into(), soft));
}

struct GPost(Sender<Work>, egui::Context);
impl dlss5_ctl_game::Post for GPost {
    fn post(&self, m: dlss5_ctl_game::Msg) {
        let _ = self.0.send(Work::GMsg(m));
        self.1.request_repaint();
    }
}

impl dlss5_ctl_game::View for Win<'_> {
    fn write(&mut self, text: &str, tag: &str) {
        self.sh.handle.write(text, Tag::parse(tag));
    }
    fn refresh(&mut self, page: &str, soft: bool) {
        refresh(self.sh, page, soft);
    }
    fn paint_progress(&mut self) -> bool {
        self.sh.ui(UiCmd::PaintProgress);
        true
    }
    fn open_settings(&mut self) {
        self.sh.ui(UiCmd::OpenSettings);
    }
    fn status(&mut self, text: &str) {
        self.sh.handle.status(text);
    }
    fn busy(&mut self, text: &str) {
        self.sh.handle.busy(text);
    }
    fn toggle_log(&mut self, open: bool) {
        self.sh.handle.cmd(crate::shell::Cmd::ToggleLog(Some(open)));
    }
    fn ask(&mut self, title: &str, text: &str, ok: &str, cancel: &str, danger: bool) -> bool {
        let q = Question { ok: crate::shell::default_word(ok), cancel: Some(crate::shell::default_word(cancel)), danger, ..Question::ask(title, text) };
        matches!(self.ask_q(q), Answer::Yes(true))
    }
    fn ask_text(&mut self, title: &str, prompt: &str) -> Option<String> {
        match self.ask_q(Question::text(title, prompt, "")) {
            Answer::Text(t) => t,
            _ => None,
        }
    }
    fn ask_text_initial(&mut self, title: &str, prompt: &str, initial: &str) -> Option<String> {
        match self.ask_q(Question::text(title, prompt, initial)) {
            Answer::Text(t) => t,
            _ => None,
        }
    }
    fn clipboard(&mut self, text: &str) -> bool {
        // app._to_clipboard: put it there and read it back
        matches!(self.sh.core.call("app.to_clipboard", vec![serde_json::json!(text)]), Ok(serde_json::Value::Bool(true)))
    }
    fn error(&mut self, title: &str, text: &str) {
        let _ = self.ask_q(Question::error(title, text));
    }
    fn info(&mut self, title: &str, text: &str) {
        let _ = self.ask_q(Question::info(title, text));
    }
    fn pick_file(&mut self, title: &str, filetypes: &[(&str, &str)]) -> Option<String> {
        if self.blocked(title) || self.picked_auto(title) {
            return None;
        }
        crate::dialogs::open_file(title, filetypes)
    }
    fn pick_files(&mut self, title: &str, filetypes: &[(&str, &str)]) -> Vec<String> {
        if self.blocked(title) || self.picked_auto(title) {
            return vec![];
        }
        crate::dialogs::open_files(title, filetypes)
    }
    fn open_url(&mut self, url: &str) -> Result<(), String> {
        crate::dialogs::open_url(url)
    }
    fn open_compare(&mut self, dir: &str, name: &str) -> Result<(), String> {
        self.sh.ui(UiCmd::OpenCompare(dir.into(), name.into()));
        Ok(())
    }
    fn after(&mut self, ms: u64, t: dlss5_ctl_game::Timer) -> u64 {
        let id = self.sh.id();
        self.sh.post(Work::GAfter(id, ms, t));
        id
    }
    fn after_cancel(&mut self, id: u64) {
        self.sh.post(Work::GCancel(id));
    }
    fn spawn(&mut self, job: dlss5_ctl_game::Job) {
        let p = GPost(self.sh.tx.clone(), self.sh.ctx.clone());
        let _ = std::thread::Builder::new().name("dlss5-job".into()).spawn(move || job(&p));
    }
    fn forget_row(&mut self, g: Option<&Game>) {
        self.app.later.push(Later::ForgetRow(g.cloned()));
    }
    fn dlss_reread(&mut self, g: Option<&Game>) {
        self.app.later.push(Later::DlssReread(g.cloned()));
    }
    fn remember_library(&mut self) {
        self.app.later.push(Later::RememberLibrary);
    }
    fn watch_refresh(&mut self) {
        self.app.later.push(Later::WatchRefresh);
    }
    fn check_stale(&mut self) {
        self.app.later.push(Later::CheckStale);
    }
    fn watch_on(&mut self) -> bool {
        self.sh.watching.load(Ordering::Relaxed)
    }
    fn offer_crash_report(&mut self) {
        offer_crash_report(self.sh, self.app);
    }
    fn remember_plan(&mut self, g: &Game, plan: &[String], tried: &[String]) {
        self.app.later.push(Later::RememberPlan(g.clone(), plan.to_vec(), tried.to_vec()));
    }
}

impl dlss5_ctl::View for Win<'_> {
    fn status(&mut self, text: &str) {
        self.sh.handle.status(text);
    }
    fn busy(&mut self, text: &str) {
        self.sh.handle.busy(text);
    }
    fn error(&mut self, title: &str, text: &str) {
        let _ = self.ask_q(Question::error(title, text));
    }
    fn info(&mut self, title: &str, text: &str) {
        let _ = self.ask_q(Question::info(title, text));
    }
    fn ask(&mut self, title: &str, text: &str, yes: &str, no: &str, danger: bool) -> bool {
        let q = Question { ok: crate::shell::default_word(yes), cancel: Some(crate::shell::default_word(no)), danger, ..Question::ask(title, text) };
        matches!(self.ask_q(q), Answer::Yes(true))
    }
    fn show(&mut self, page: &str) {
        self.sh.handle.show(page);
    }
    fn write(&mut self, text: &str, tag: &str) {
        self.sh.handle.write(text, Tag::parse(tag));
    }
    fn refresh(&mut self, page: &str, soft: bool) {
        refresh(self.sh, page, soft);
    }
    fn page(&self) -> String {
        self.sh.page.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn spawn(&mut self, job: dlss5_ctl::Job) {
        let tx = self.sh.tx.clone();
        let ctx = self.sh.ctx.clone();
        let b = self.sh.backend.clone();
        let _ = std::thread::Builder::new().name("dlss5-job".into()).spawn(move || {
            let mut post = |m: dlss5_ctl::Msg| {
                let _ = tx.send(Work::CMsg(m));
                ctx.request_repaint();
            };
            job(&*b, &mut post);
        });
    }
    fn after(&mut self, ms: u64, t: dlss5_ctl::Timer) {
        self.sh.post(Work::CAfter(ms, t));
    }
    fn job_busy(&self) -> bool {
        self.game.as_ref().map(|g| g.busy).unwrap_or(false)
    }
    fn set_job_busy(&mut self, on: bool) {
        if let Some(g) = self.game.as_deref_mut() {
            g.busy = on;
        }
    }
    fn job_action(&self) -> String {
        self.game.as_ref().map(|g| g.action.clone()).unwrap_or_default()
    }
    fn set_job_action(&mut self, a: &str) {
        if let Some(g) = self.game.as_deref_mut() {
            g.action = a.to_string();
        }
    }
    fn shown_game(&self) -> Option<G> {
        let g = self.game.as_ref()?.game.as_ref()?;
        match &self.app.shown {
            Some(s) if s.r().id == g.id => Some(s.clone()),
            _ => Some(G::new(g.clone())),
        }
    }
    fn open_game(&mut self, g: &G) {
        self.app.later.push(Later::OpenGame(g.clone()));
    }
    fn offer_crash_report(&mut self) {
        offer_crash_report(self.sh, self.app);
    }
    fn forget_diagnosis(&mut self) {
        if let Some(g) = self.game.as_deref_mut() {
            g.forget_diagnosis();
        }
    }
}

impl LibraryView for Win<'_> {
    fn banner(&mut self, key: &str, text: &str, actions: &[(String, BannerAct, bool)]) {
        self.app.banner_acts.insert(key.into(), actions.iter().map(|a| Act::Lib(a.1)).collect());
        self.sh.handle.banner(Banner {
            key: key.into(),
            text: text.into(),
            actions: actions.iter().map(|a| Action { label: a.0.clone(), primary: a.2 }).collect(),
            colour: T::AMBER,
        });
    }
    fn unbanner(&mut self, key: &str) {
        self.app.banner_acts.remove(key);
        self.sh.handle.unbanner(key);
    }
    fn ask_open_file(&mut self, title: &str, filetypes: &[(&str, &str)]) -> String {
        if self.blocked(title) || self.picked_auto(title) {
            return String::new();
        }
        crate::dialogs::open_file(title, filetypes).unwrap_or_default()
    }
    fn ask_directory(&mut self, title: &str) -> String {
        if self.blocked(title) || self.picked_auto(title) {
            return String::new();
        }
        crate::dialogs::pick_folder(title).unwrap_or_default()
    }
    fn photo(&mut self, buf: &[u8], w: i64, h: i64) -> PyResult<String> {
        let (w, h) = (w.max(0) as usize, h.max(0) as usize);
        if w == 0 || h == 0 || buf.len() < w * h * 3 {
            return Err(PyErr::new("TclError", "couldn't recognize image data"));
        }
        let key = format!("pyimage{}", self.sh.id());
        self.sh.pics.lock().unwrap_or_else(|e| e.into_inner()).insert(
            key.clone(),
            Pic { rgb: Arc::new(buf[..w * h * 3].to_vec()), w, h, tex: None },
        );
        Ok(key)
    }
    fn drop_backdrops(&mut self, prefix: &str) {
        self.sh.pics.lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| !k.starts_with(&format!("backdrop:{prefix}")));
    }
    fn clear_backdrops(&mut self) {
        self.sh.pics.lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| !k.starts_with("backdrop:"));
    }
    fn game_community_unset(&self) -> bool {
        self.game.as_ref().map(|g| g.community.is_none()).unwrap_or(true)
    }
    fn set_game_community(&mut self, data: &J) {
        if let Some(g) = self.game.as_deref_mut() {
            g.community = Some(to_serde(data));
        }
    }
}

impl DlssView for Win<'_> {
    fn dlss_progress(&mut self) {
        self.sh.ui(UiCmd::DlssProgress);
    }
    fn dlss_job_progress(&mut self) {
        self.sh.ui(UiCmd::DlssProgress);
    }
}

impl VideoView for Win<'_> {
    fn open_folder(&mut self, path: &str) {
        let _ = crate::dialogs::open_url(path);
    }
    fn paint_progress(&mut self) -> PyResult<bool> {
        self.sh.ui(UiCmd::VideoProgress);
        Ok(true)
    }
}

impl WatchView for Win<'_> {
    fn set_watching(&mut self, on: bool, text: &str) {
        self.sh.watching.store(on, Ordering::Relaxed);
        self.sh.handle.watching(Some((on, text.to_string())));
    }
    fn draw_rail(&mut self) {
        self.sh.ui(UiCmd::DrawRail);
    }
    fn menu_top(&self) -> Option<u64> {
        *self.sh.menu_open.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn menu_pop(&mut self) {
        *self.sh.menu_open.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.app.menu = None;
        self.sh.ui(UiCmd::MenuPop);
    }
    fn rail_menu(&mut self, items: &[Option<dlss5_ctl::watch::MenuItem>], _anchor: &str, width: i64, max_rows: i64) -> u64 {
        let id = self.sh.id();
        self.app.menu = Some((id, items.iter().map(|i| i.as_ref().map(|i| i.act.clone())).collect()));
        *self.sh.menu_open.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
        let labels = items.iter().map(|i| i.as_ref().map(|i| (i.label.clone(), i.enabled))).collect();
        self.sh.ui(UiCmd::RailMenu(id, labels, crate::theme::px(width as f64), max_rows.max(1) as usize));
        id
    }
    fn toast(&mut self, t: &CToast) {
        self.app.toast_acts.retain(|x| x.0 != t.title);
        self.app.toast_acts.push((t.title.clone(), t.actions.iter().map(|a| Act::Toast(a.1.clone())).collect()));
        self.sh.handle.toast(Toast {
            title: t.title.clone(),
            text: t.text.clone(),
            actions: t.actions.iter().map(|a| Action { label: a.0.clone(), primary: a.2 }).collect(),
            accent: Win::colour(t.accent),
            timeout_ms: t.timeout.max(0) as u64,
            glyph: t.glyph.to_string(),
        });
    }
    fn tray_new(&mut self, title: &str) {
        self.sh.ui(UiCmd::TrayNew(title.into()));
    }
    fn tray_show(&mut self) -> PyResult<bool> {
        Ok(crate::tray::available())
    }
    fn tray_notify(&mut self, title: &str, text: &str, warn: bool) {
        self.sh.ui(UiCmd::TrayNotify(title.into(), text.into(), warn));
    }
    fn tray_hide(&mut self) {
        self.sh.ui(UiCmd::TrayHide);
    }
    fn withdraw(&mut self) {
        self.sh.ui(UiCmd::Withdraw);
    }
    fn deiconify(&mut self) {
        self.sh.ui(UiCmd::Deiconify);
    }
    fn lift(&mut self) {
        self.sh.ui(UiCmd::Lift);
    }
    fn focus_force(&mut self) -> PyResult<()> {
        self.sh.ui(UiCmd::Lift);
        Ok(())
    }
    fn destroy(&mut self) {
        self.sh.ui(UiCmd::Destroy);
    }
    fn remember_window(&mut self) -> PyResult<()> {
        self.sh.ui(UiCmd::RememberWindow);
        Ok(())
    }
    fn autopilot(&mut self, routes: &[J], ask: bool) {
        self.app.later.push(Later::Autopilot(routes.to_vec(), ask));
    }
    fn diagnose(&mut self) {
        self.app.later.push(Later::Diagnose);
    }
    fn support_ready(&self) -> bool {
        self.game.as_ref().map(|g| g.support.is_some()).unwrap_or(false)
    }
    fn set_game_result(&mut self, rep: &Report, crash: &Option<J>, measured: &J, result: &J) {
        if let Some(g) = self.game.as_deref_mut() {
            g.last_crash = crash.as_ref().map(to_serde);
            g.measured = if measured.truthy() { Some(to_serde(measured)) } else { None };
            g.result = Some(to_serde(result));
        }
        self.app.game_result = Some((rep.clone(), crash.clone(), measured.clone(), result.clone()));
    }
}

// ------------------------------------------------------------ the last frame

/// The shapes a page drew the last time it had the state, for the frames
/// in which a handler holds it.
#[derive(Default)]
pub struct Frame {
    shapes: Vec<ClippedShape>,
    pub h: f32,
}

impl Frame {
    /// Draw with the state, or repeat the last frame without it.
    pub fn draw(&mut self, rt: &Rt, kit: &mut Kit, f: impl FnOnce(&mut Kit, &mut St) -> f32) -> f32 {
        let layer: LayerId = kit.ui.layer_id();
        let ctx = kit.ctx();
        match rt.try_st() {
            Some(mut st) => {
                let start = ctx.graphics(|g| g.get(layer).map(|l| l.next_idx().0).unwrap_or(0));
                self.h = f(kit, &mut st);
                rt.flush_later(&mut st.app);
                self.shapes = ctx.graphics(|g| {
                    g.get(layer).map(|l| l.all_entries().skip(start).cloned().collect()).unwrap_or_default()
                });
            }
            None => {
                let shapes = self.shapes.clone();
                ctx.graphics_mut(|g| {
                    let l = g.entry(layer);
                    for s in shapes {
                        l.add(s.clip_rect, s.shape);
                    }
                });
                ctx.request_repaint_after(Duration::from_millis(30));
            }
        }
        self.h
    }
}
