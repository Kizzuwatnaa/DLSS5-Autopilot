//! The port of core/ui/app.py: the pages, the start, the routing of the
//! shell's events and of what the controllers ask the window, help, the
//! bug report, the self-update banner and the single-window rule.
//!
//! The controllers run on rt's controller thread; this file is the UI
//! thread's half (`on_frame`) plus the App-level handlers that rt runs.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use dlss5_core::py::json::J;
use dlss5_ctl::Msg as CMsg;
use dlss5_i18n::t;
use eframe::egui;
use serde_json::{json, Value};

use crate::app::{self, RunOptions};
use crate::kit::{Kind, MenuItem};
use crate::rt::{self, Act, Backends, Rt, Shared, St, UiCmd, Win};
use crate::shell::{Action, Banner, Event, Question, Shell, Tag};
use crate::theme as T;

pub const REPO_URL: &str = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot";
pub const MACHINE_CLEANED: &str =
    "removed: our ReShade Vulkan layer from the all-users list (no Vulkan install left)";
pub const MUTEX_NAME: &str = "Local\\DLSS5AutopilotWindow";

/// How the window starts (everything off = the tool's own start).
#[derive(Default)]
pub struct Opts {
    pub run: RunOptions,
    /// the page to open instead of the library (a capture or a check)
    pub page: Option<String>,
    /// no update check, no board/shared fetch, no dlss background read,
    /// no settle (a capture or a check: nothing starts on its own)
    pub quiet: bool,
    /// answer every question with this instead of asking (checks)
    pub auto_answer: Option<bool>,
    /// the log file's path for "see the log file (...)"
    pub log_path: String,
    /// _machine_cleanup's answer, made before the window (the caller runs it)
    pub cleaned: bool,
}

/// Called every frame after the app's own routing: a capture or a check
/// drives the window from here (return false to close it).
pub type Driver = Box<dyn FnMut(&mut Shell, &egui::Context, &Rt) -> bool>;

/// The UI thread's part of the App.
pub struct WinApp {
    pub rt: Rt,
    /// the watch menu on screen: (rt id, kit owner)
    menu: Option<(u64, egui::Id)>,
    allow_close: bool,
    hidden: bool,
    owner_set: bool,
}

/// Open the window and run it until it closes.
pub fn run(opts: Opts, b: Backends, driver: Option<Driver>) -> eframe::Result {
    let cell: Rc<RefCell<Option<WinApp>>> = Rc::new(RefCell::new(None));
    let c2 = cell.clone();
    let Opts { run: ropts, page, quiet, auto_answer, log_path, cleaned } = opts;
    let mut driver = driver;
    app::run_with(
        ropts,
        move |shell, ctx| {
            let rt = match Rt::start(shell.handle(ctx), ctx, b, &log_path) {
                Ok(rt) => rt,
                Err(e) => {
                    crate::rt_log(&format!("building the main window: {}: {}", e.cls, e.msg));
                    return;
                }
            };
            *rt.sh.auto_answer.lock().unwrap_or_else(|e| e.into_inner()) = auto_answer;
            shell.watching = Some((false, "watch off".into()));
            shell.add(Box::new(crate::libpage::LibraryPage::new(rt.clone())));
            crate::gamepage::set_report_bug(Arc::new(|rt: &Rt, kind: &str| {
                let kind = kind.to_string();
                rt.run(move |st, sh| report_bug(st, sh, &kind));
            }));
            shell.add(Box::new(crate::gamepage::GamePage::new(rt.clone())));
            shell.add(Box::new(crate::dlsspage::DlssPage::new(rt.clone())));
            shell.add(Box::new(crate::vidpage::VideoPage::new(rt.clone())));
            shell.add(Box::new(crate::remixpage::RemixPage::new(rt.clone())));
            shell.add(Box::new(crate::vrpage::VrPage::new(rt.clone())));
            shell.add(Box::new(crate::deckpage::DeckPage::new(rt.clone())));
            shell.add(Box::new(crate::capturespage::CapturesPage::new(rt.clone())));
            shell.help_items = help_items(&rt);
            let prt = rt.clone();
            shell.palette_source = Some(Box::new(move || palette_items(&prt)));
            open_start(shell, &rt, page.as_deref());
            // 3.0's new parts, named once
            whats_new_start(shell);
            if cleaned {
                shell.status(MACHINE_CLEANED);
                shell.write(MACHINE_CLEANED, Tag::Ok);
            }
            rt.ctl(|c, v, b| c.watch_refresh(v, b));
            if !quiet {
                check_update(&rt);
                rt.ctl(|c, v, _b| {
                    c.load_board();
                    c.load_shared(v);
                    v.after(5000, dlss5_ctl::Timer::DlssBackground);
                    Ok(())
                });
                settle_update(&rt);
                // what a new NVIDIA driver did to the installed routes, once
                // the library has its games
                driver_note_tick(rt.clone(), 0);
            }
            *c2.borrow_mut() = Some(WinApp { rt, menu: None, allow_close: false, hidden: false, owner_set: false });
        },
        Box::new(move |shell, ctx| {
            let mut b = cell.borrow_mut();
            let Some(w) = b.as_mut() else { return };
            w.frame(shell, ctx);
            if let Some(d) = driver.as_mut() {
                if !d(shell, ctx, &w.rt) {
                    w.allow_close = true;
                    w.rt.quit();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }),
        Some(Box::new(|shell, ctx| {
            // after the shell: the overlays' controls register after kit.begin()
            crate::compareui::draw(shell, ctx);
            crate::reportui::draw(shell, ctx);
        })),
    )
}

/// app._open_start: the saved library at once, a scan when there is none.
fn open_start(shell: &mut Shell, rt: &Rt, page: Option<&str>) {
    // on a Steam Deck the deck page is what the window is for
    let deck = page.is_none() && crate::deckpage::on_deck() && !shell.rail_hidden().contains("deck");
    shell.show(page.unwrap_or(if deck { "deck" } else { "library" }), false);
    rt.ctl(|c, v, b| {
        let at_start = b.prefs_get("scan_on_start").map(|j| j.truthy()).unwrap_or(true);
        let mut opened = false;
        if at_start {
            match c.load_cached(v, b) {
                Ok(o) => opened = o,
                Err(e) => b.log_exception(&format!("opening on the saved library: {}", e.msg)),
            }
        }
        if !opened && at_start && b.library_file_exists().unwrap_or(false) {
            c.scan(v, false);
        }
        Ok(())
    });
}

impl WinApp {
    fn frame(&mut self, shell: &mut Shell, ctx: &egui::Context) {
        let rt = self.rt.clone();
        if !self.owner_set {
            if let Some(h) = crate::win::own_window(crate::shell::TITLE) {
                crate::dialogs::OWNER.store(h as isize, Ordering::Relaxed);
                self.owner_set = true;
            }
        }
        *rt.sh.page.lock().unwrap_or_else(|e| e.into_inner()) = shell.page_name().unwrap_or_default();
        *rt.sh.rail_hidden.lock().unwrap_or_else(|e| e.into_inner()) = shell.rail_hidden();
        rt.sh.dialog_up.store(shell.dialog_open() || crate::reportui::is_open() || crate::compareui::is_open(), Ordering::Relaxed);
        for c in rt.take_ui() {
            self.ui_cmd(shell, ctx, c);
        }
        // the watch menu's pick
        if let Some((id, owner)) = self.menu {
            if let Some(i) = shell.kit.take_pick(owner) {
                self.menu = None;
                *rt.sh.menu_open.lock().unwrap_or_else(|e| e.into_inner()) = None;
                rt.run(move |st, sh| {
                    let act = match &st.app.menu {
                        Some((mid, acts)) if *mid == id => acts.get(i).cloned().flatten(),
                        _ => None,
                    };
                    st.app.menu = None;
                    if let Some(a) = act {
                        let St { game, ctl, app } = st;
                        let b = sh.backend.clone();
                        let mut w = Win::new(sh, Some(game), app);
                        let _ = ctl.menu_pick(&mut w, &*b, &a);
                    }
                });
            } else if !shell.kit.layers.iter().any(|l| l.tag == format!("menu{owner:?}")) {
                self.menu = None;
                *rt.sh.menu_open.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
        // the language menu's pick (help > language)
        if let Some(i) = shell.kit.take_pick(egui::Id::unique(LANG_MENU)) {
            if let Some((code, _)) = dlss5_i18n::choices().get(i) {
                set_language(shell, ctx, &rt, code);
            }
        }
        for e in std::mem::take(&mut shell.events) {
            self.event(shell, ctx, e);
        }
    }

    fn ui_cmd(&mut self, shell: &mut Shell, ctx: &egui::Context, c: UiCmd) {
        let rt = &self.rt;
        match c {
            UiCmd::Refresh(page, _soft) => {
                rt.to_page(&page, UiCmd::Refresh(page.clone(), _soft));
                ctx.request_repaint();
            }
            UiCmd::OpenSettings | UiCmd::PaintProgress => rt.to_page("game", c),
            UiCmd::DlssProgress => rt.to_page("dlss", c),
            UiCmd::VideoProgress => rt.to_page("video", c),
            UiCmd::OpenCompare(dir, name) => crate::compareui::open(rt, &dir, &name),
            UiCmd::RailMenu(id, items, width, rows) => {
                let owner = egui::Id::unique(("watch-menu", id));
                let anchor = shell.kit.find("nav_watch", Some(Kind::Item)).map(|c| c.id).unwrap_or(egui::Id::NULL);
                let items = items
                    .into_iter()
                    .map(|i| i.map(|(label, enabled)| MenuItem { label, enabled }))
                    .collect();
                shell.rail_menu(owner, items, anchor, width, rows);
                self.menu = Some((id, owner));
            }
            UiCmd::MenuPop => {
                if let Some((_, owner)) = self.menu.take() {
                    let tag = format!("menu{owner:?}");
                    shell.kit.remove(&tag);
                }
            }
            UiCmd::DrawRail => ctx.request_repaint(),
            UiCmd::Withdraw => {
                self.hidden = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
            UiCmd::Deiconify | UiCmd::Lift => {
                self.hidden = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                if !crate::app::offscreen() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
            UiCmd::Destroy => {
                self.allow_close = true;
                crate::tray::hide();
                rt.quit();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            UiCmd::TrayNew(title) => {
                let ok = crate::tray::show(&rt.sh, &title);
                rt.sh.tray_ok.store(ok, Ordering::Relaxed);
                if !ok && self.hidden {
                    // Ctl asked tray_show() before the icon existed; it did not
                    // come up, so the window must not stay hidden
                    self.hidden = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                }
            }
            UiCmd::TrayNotify(t, x, warn) => crate::tray::notify(&t, &x, warn),
            UiCmd::TrayHide => crate::tray::hide(),
            UiCmd::RememberWindow => shell.remember_window(),
        }
    }

    fn event(&mut self, _shell: &mut Shell, ctx: &egui::Context, e: Event) {
        let rt = self.rt.clone();
        match e {
            Event::Watch => rt.ctl(|c, v, b| c.toggle_watch(v, b)),
            Event::Help(i) => {
                if let Some(id) = HELP_ROWS.get(i) {
                    help_go(_shell, &rt, id);
                }
            }
            Event::Go(id) => {
                if let Some(h) = id.strip_prefix("help:") {
                    help_go(_shell, &rt, h);
                } else if let Some(a) = id.strip_prefix("act:") {
                    crate::palette::run_action(&rt, a);
                } else if let Some(i) = id.strip_prefix("game:").and_then(|i| i.parse::<usize>().ok()) {
                    rt.run(move |st, _| {
                        if let Some(g) = st.ctl.lib.all_games.get(i).cloned() {
                            st.app.later.push(crate::rt::Later::OpenGame(g));
                        }
                    });
                }
            }
            Event::Banner { key, action } => rt.run(move |st, sh| {
                let act = st.app.banner_acts.get(&key).and_then(|a| a.get(action)).cloned();
                if let Some(a) = act {
                    do_act(st, sh, a, &key);
                }
            }),
            Event::Toast { action, title } => rt.run(move |st, sh| {
                let act = st.app.toast_acts.iter().rev().find(|t| t.0 == title).and_then(|t| t.1.get(action)).cloned();
                if let Some(a) = act {
                    do_act(st, sh, a, "");
                }
            }),
            Event::Answer { .. } => {}
            Event::Closing => {
                crate::reportui::closing();
                crate::compareui::close();
                if !self.allow_close {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    rt.ctl(|c, v, b| c.on_close(v, b));
                }
            }
        }
    }
}

/// A banner's or toast's action, on the controller thread.
fn do_act(st: &mut St, sh: &Arc<Shared>, a: Act, key: &str) {
    let b = sh.backend.clone();
    let St { game, ctl, app } = st;
    match a {
        Act::Lib(x) => {
            let mut w = Win::new(sh, Some(game), app);
            let _ = ctl.banner_pick(&mut w, &*b, x);
        }
        Act::Toast(x) => {
            let mut w = Win::new(sh, Some(game), app);
            ctl.toast_pick(&mut w, &*b, &x);
        }
        Act::Menu(x) => {
            let mut w = Win::new(sh, Some(game), app);
            let _ = ctl.menu_pick(&mut w, &*b, &x);
        }
        Act::App(name) => app_act(st, sh, &name, key),
    }
}

// ------------------------------------------------------------ driver note

/// app.DRIVERNOTE_WAIT: ticks of 500 ms a running scan is waited for.
pub const DRIVERNOTE_WAIT: u32 = 240;

/// The lines of this start's driver notice, for its toast's "show it".
static DRIVER_NOTES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// app._driver_note_tick: once per start, wait out a running scan (the
/// games' names come from the library), then ask drivernote off the UI and
/// controller threads.
pub fn driver_note_tick(rt: Rt, tries: u32) {
    let rt2 = rt.clone();
    rt.run(move |st, sh| {
        if st.ctl.lib.scanning && tries < DRIVERNOTE_WAIT {
            let _ = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(500));
                driver_note_tick(rt2, tries + 1);
            });
            return;
        }
        let games: Vec<dlss5_ctl::Game> = st.ctl.lib.all_games.iter().map(|g| g.r().clone()).collect();
        let sh2 = sh.clone();
        let _ = std::thread::spawn(move || {
            let notes = dlss5_drivernote::check_driver_change(&games, None, None);
            sh2.post(rt::Work::Run(Box::new(move |st, sh| on_drivernote(st, sh, notes))));
        });
    });
}

/// app._on_drivernote: the lines stay English (counts, route ids); the
/// frame is translated. They go to the log as well, where they outlive the
/// toast.
pub fn on_drivernote(st: &mut St, sh: &Arc<Shared>, notes: Vec<String>) {
    let notes: Vec<String> = notes.into_iter().filter(|n| !n.is_empty()).collect();
    if notes.is_empty() {
        return;
    }
    for line in &notes {
        sh.handle.write(line, Tag::Warn);
    }
    *DRIVER_NOTES.lock().unwrap_or_else(|e| e.into_inner()) = notes;
    let title = t!("drivernote.title");
    st.app.toast_acts.retain(|x| x.0 != title);
    st.app.toast_acts.push((title.clone(), vec![Act::App("drivernote".into())]));
    sh.handle.toast(crate::shell::Toast {
        actions: vec![Action { label: t!("btn.show_it"), primary: true }],
        timeout_ms: 30000,
        ..crate::shell::Toast::new(&title, &t!("drivernote.text"))
    });
}

fn app_act(st: &mut St, sh: &Arc<Shared>, name: &str, _key: &str) {
    match name {
        "report it" => report_bug(st, sh, "crash"),
        "drivernote" => {
            let text = DRIVER_NOTES.lock().unwrap_or_else(|e| e.into_inner()).join("\n\n");
            if sh.auto_answer.lock().map(|a| a.is_none()).unwrap_or(true) {
                sh.handle.ask(Question::info(&t!("drivernote.title"), &text));
            }
        }
        "update now" | "restart into it" | "try again" => do_update(st, sh),
        "copy report" => {
            let ok = st.app.report.as_ref().map(|r| to_clipboard(sh, &r.0)).unwrap_or(false);
            sh.handle.status(&if ok { t!("status.report_clipboard") } else { t!("status.report_no_clipboard") });
        }
        "save zip" => {
            let Some((body, dir, gname)) = st.app.report.clone() else { return };
            match sh.core.call("reportout.save_zip", vec![json!(body), json!(dir), json!(gname)]) {
                Ok(Value::String(p)) if !p.is_empty() => {
                    let file = std::path::Path::new(&p).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or(p.clone());
                    report_banner(st, sh, &t!("status.zip_saved", file = file), Some(p));
                }
                _ => sh.handle.status(&t!("status.zip_failed")),
            }
        }
        n if n.starts_with("show:") => show_file(&n[5..]),
        _ => {}
    }
}

/// app._to_clipboard: put it there and read it back (egui's clipboard is the
/// UI thread's; the controller thread goes through the core).
fn to_clipboard(sh: &Arc<Shared>, text: &str) -> bool {
    matches!(sh.core.call("app.to_clipboard", vec![json!(text)]), Ok(Value::Bool(true)))
}

fn report_banner(st: &mut St, sh: &Arc<Shared>, text: &str, saved: Option<String>) {
    let mut actions = vec![];
    let mut acts = vec![];
    if let Some(p) = saved {
        actions.push(Action { label: t!("btn.show_it"), primary: true });
        acts.push(Act::App(format!("show:{p}")));
    }
    // the label is translated, the act stays the English name app_act matches
    for (l, key) in [("copy report", "btn.copy_report"), ("save zip", "btn.save_zip")] {
        actions.push(Action { label: t!(key), primary: false });
        acts.push(Act::App(l.into()));
    }
    st.app.banner_acts.insert("report".into(), acts);
    sh.handle.banner(Banner { key: "report".into(), text: text.into(), actions, colour: T::AMBER });
}

/// app.report_bug: the questions, then the pre-filled issue. Nothing is
/// sent; the browser shows it and the person decides. Works with no game.
pub fn report_bug(st: &mut St, sh: &Arc<Shared>, kind: &str) {
    let (card, sm) = match sh.backend.gpu_detect() {
        Ok(J::List(l)) if l.len() == 2 => (dlss5_ctl::pstr(&l[0]), l[1].clone()),
        _ => ("unknown".to_string(), J::Null),
    };
    let on_game = sh.page.lock().map(|p| p.as_str() == "game").unwrap_or(false);
    let g = if on_game { st.game.game.clone() } else { None };
    let gname = g.as_ref().map(|g| g.name.py_str()).unwrap_or_default();
    let title = format!(
        "{}{}",
        match kind {
            "crash" => "crash: ",
            "notwork" => "not working: ",
            _ => "bug: ",
        },
        gname
    );
    let answers = crate::reportui::ask(sh, &gname);
    if answers.is_none() {
        return;
    }
    let install_dir = g.as_ref().map(|g| g.install_dir());
    let req = json!({
        "kind": kind, "title": title, "card": card, "sm": dlss5_core::py::json::to_serde(&sm),
        "game": g.as_ref().map(dlss5_ctl_game::gj), "install_dir": install_dir,
        "route": st.game.route, "answers": answers,
        "last_diag": if g.is_some() { st.game.last_diag.clone() } else { None },
        "last_crash": if g.is_some() { st.game.last_crash.clone() } else { None },
        "repo": REPO_URL,
    });
    // diagnose.issue_body + issue_url + reportout.deliver, as one call
    match sh.core.call("app.report_bug", vec![req]) {
        Ok(done) => {
            let text = done.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string();
            let body = done.get("body").and_then(|t| t.as_str()).unwrap_or("").to_string();
            st.app.report = Some((body, install_dir, gname));
            report_banner(st, sh, &text, None);
        }
        Err(e) => sh.backend.log_exception(&format!("report: {}: {}", e.cls, e.msg)),
    }
}

// ------------------------------------------------------------ help

/// app.HELP_ROWS: the help menu's rows by id, in this order.
pub const HELP_ROWS: [&str; 10] = ["how", "compat", "doctor", "report", "suggest", "log", "keys", "palette", "whatsnew", "lang"];

/// app.help_rows: (id, label, key hint) for each help row that does something.
pub fn help_rows() -> Vec<(&'static str, String, &'static str)> {
    HELP_ROWS
        .iter()
        .map(|id| {
            let label = match *id {
                "how" => t!("help.how_it_works"),
                "compat" => t!("help.compat_list"),
                "doctor" => t!("help.doctor"),
                "report" => t!("help.report_bug"),
                "suggest" => t!("help.suggest"),
                "log" => t!("help.open_log"),
                "keys" => t!("help.shortcuts"),
                "palette" => t!("help.palette"),
                "whatsnew" => t!("help.whats_new"),
                _ => language_row(),
            };
            (*id, label, if *id == "palette" { "ctrl+k" } else { "" })
        })
        .collect()
}

/// A help row by id, from the menu or the palette.
fn help_go(shell: &mut Shell, rt: &Rt, id: &str) {
    match id {
        "palette" => shell.open_palette(),
        "whatsnew" => shell.show_whats_new(),
        "lang" => choose_language(shell),
        _ => help_pick(rt, id),
    }
}

/// app._whats_new_start: the card shows once per palette::WHATS_NEW, to
/// someone who used an earlier version (a remembered window says so). A
/// first start only marks it seen.
pub fn whats_new_start(shell: &mut Shell) {
    let seen = dlss5_prefs::get("whats_new", J::Null).ok().and_then(|j| j.as_str().map(str::to_string));
    if seen.as_deref() == Some(crate::palette::WHATS_NEW) {
        return;
    }
    let upgraded = !matches!(dlss5_prefs::get("window", J::Null), Ok(J::Null) | Err(_));
    if upgraded && shell.dialog_open() {
        // a question is up: the card waits for it (Shell::frame), and is
        // not marked seen before anybody saw it
        shell.whats_new_due = true;
        return;
    }
    let _ = dlss5_prefs::set_("whats_new", J::s(crate::palette::WHATS_NEW));
    if upgraded {
        shell.show_whats_new();
    }
}

/// app.PAGE_ROWS: (page, glyph, label key, key hint).
pub const PAGE_ROWS: [(&str, &str, &str, &str); 7] = [
    ("library", "game", "nav.games", "ctrl+h"),
    ("dlss", "chip", "nav.dlss", ""),
    ("video", "video", "nav.video", ""),
    ("remix", "remix", "nav.remix", ""),
    ("vr", "headset", "nav.vr", ""),
    ("deck", "deck", "nav.deck", ""),
    ("captures", "camera", "nav.captures", ""),
];

/// app.palette_items: what the game on screen can do, the pages, the games
/// by name (once something is typed), then help.
pub fn palette_items(rt: &Rt) -> Vec<crate::palette::Item> {
    use crate::palette::Item;
    let mut out = vec![];
    let on_game = rt.sh.page.lock().map(|p| p.as_str() == "game").unwrap_or(false);
    let st = rt.try_st();
    if let (true, Some(st)) = (on_game, st.as_ref()) {
        out.extend(crate::palette::game_rows(st));
    }
    let hidden = rt.rail_hidden();
    for (page, glyph, key, hint) in PAGE_ROWS {
        if hidden.contains(page) {
            continue;
        }
        let hint = if hint.is_empty() { t!("palette.page") } else { hint.to_string() };
        out.push(Item::new(glyph, &t!(key), &hint, &format!("page:{page}")));
    }
    if let Some(st) = st.as_ref() {
        for (i, g) in st.ctl.lib.all_games.iter().enumerate() {
            out.push(Item { searched: true, ..Item::new("game", &g.r().name.py_str(), &t!("palette.game"), &format!("game:{i}")) });
        }
    }
    for (id, label, _) in help_rows() {
        if id != "palette" {
            out.push(Item::new("help", &label, &t!("nav.help"), &format!("help:{id}")));
        }
    }
    out
}

/// app.help_items: (label, enabled) for the menu; the action is help_go's.
pub fn help_items(rt: &Rt) -> Vec<(String, bool)> {
    let card = match rt.backend().gpu_detect() {
        Ok(J::List(l)) if !l.is_empty() => {
            let drv = rt.backend().driver_version().ok().filter(|d| d.truthy()).map(|d| dlss5_ctl::pstr(&d));
            t!("help.card", card = dlss5_ctl::pstr(&l[0]), driver = drv.unwrap_or_else(|| "?".into()))
        }
        _ => t!("help.card_unread"),
    };
    let mut v: Vec<(String, bool)> = help_rows().into_iter().map(|(_, l, k)| (crate::kit::keyed(&l, k), true)).collect();
    v.push((String::new(), false)); // the separator
    v.push((format!("v{}  \u{00b7}  {card}", dlss5_update::VERSION), false));
    v
}

/// The key names stay as printed on the keyboard; what they do is translated.
pub const SHORTCUT_KEYS: [(&str, &str); 8] = [
    ("arrows", "keys.arrows"),
    ("enter", "keys.enter"),
    ("esc", "keys.esc"),
    ("backspace", "keys.backspace"),
    ("ctrl+f", "keys.ctrl_f"),
    ("shift+f10", "keys.shift_f10"),
    ("ctrl+h", "keys.ctrl_h"),
    ("ctrl+k", "keys.ctrl_k"),
];

/// app.shortcut_text
pub fn shortcut_text() -> String {
    SHORTCUT_KEYS.iter().map(|(k, key)| format!("{k:<12}{}", t!(key))).collect::<Vec<_>>().join("\n")
}

const LANG_MENU: &str = "lang-menu";

/// app.language_row: the setting's name, then the language picked in its
/// own name ("auto ..." when following Windows).
pub fn language_row() -> String {
    let s = dlss5_i18n::setting();
    let name = dlss5_i18n::choices().into_iter().find(|(c, _)| c == s).map(|(_, l)| l).unwrap_or_else(|| s.to_string());
    format!("{}: {name}", t!("set.language"))
}

/// app.choose_language: auto first, then each language in its own name; the
/// one picked carries a dot.
fn choose_language(shell: &mut Shell) {
    shell.kit.close_all();
    let s = dlss5_i18n::setting();
    let items: Vec<Option<MenuItem>> = dlss5_i18n::choices()
        .into_iter()
        .map(|(c, l)| MenuItem::new(format!("{}{l}", if c == s { "\u{2022} " } else { "  " })))
        .collect();
    let n = items.len();
    let anchor = shell.kit.find("nav_help", Some(Kind::Item)).map(|c| c.id).unwrap_or(egui::Id::NULL);
    shell.rail_menu(egui::Id::unique(LANG_MENU), items, anchor, T::px(300.0), n);
}

/// app.set_language: store the pick ("auto" = follow Windows) and redraw
/// every word. egui draws every frame from t(), so only what was built once
/// is built again: the help menu's rows, the pages' per-width caches and the
/// CJK font order. The tray icon's tooltip was set when the icon was made:
/// with the icon up, a toast says the rest shows on the next start.
fn set_language(shell: &mut Shell, ctx: &egui::Context, rt: &Rt, code: &str) {
    let before = dlss5_i18n::current();
    let now = dlss5_i18n::set_lang(code);
    dlss5_core::log::write(&format!("window language: {code} ({now})"), "");
    if now == before {
        return;
    }
    shell.help_items = help_items(rt);
    shell.relabel();
    crate::fonts::relang(ctx);
    if rt.sh.tray_ok.load(Ordering::Relaxed) {
        shell.toast(crate::shell::Toast::new(&t!("set.language"), &t!("set.language.restart")));
    }
    ctx.request_repaint();
}

fn help_pick(rt: &Rt, id: &str) {
    match id {
        "how" => {
            let _ = crate::dialogs::open_url(&format!("{REPO_URL}#which-route-a-game-gets"));
        }
        "compat" => {
            let _ = crate::dialogs::open_url(dlss5_dlss::community::PAGE_URL);
        }
        // the log doctor reads a pasted log in the browser: next to the list it feeds
        "doctor" => {
            let _ = crate::dialogs::open_url(&format!("{}doctor/", dlss5_dlss::community::PAGE_URL));
        }
        "report" => rt.run(|st, sh| report_bug(st, sh, "bug")),
        "suggest" => {
            let rt = rt.clone();
            rt.run(|_st, sh| suggest(sh));
        }
        "log" => {
            let p = dlss5_core::log::path();
            let _ = crate::dialogs::open_url(&p.to_string_lossy());
        }
        "keys" => rt.run(|_st, sh| {
            if sh.auto_answer.lock().map(|a| a.is_none()).unwrap_or(true) {
                sh.handle.ask(Question::info(&t!("keys.title"), &shortcut_text()));
            }
        }),
        _ => {}
    }
}

fn quote(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~/".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn suggest(sh: &Arc<Shared>) {
    let (name, sm) = match sh.backend.gpu_detect() {
        Ok(J::List(l)) if l.len() == 2 => (dlss5_ctl::pstr(&l[0]), dlss5_ctl::pstr(&l[1])),
        _ => ("unknown".into(), "None".into()),
    };
    let body = format!(
        "**What would you like it to do**\n\n\n**Why / which game**\n\n\n---\n- version: {}\n- gpu: {name} (sm_{sm})\n",
        dlss5_update::VERSION
    );
    let _ = crate::dialogs::open_url(&format!(
        "{REPO_URL}/issues/new?labels=enhancement&title={}&body={}",
        quote("idea: "),
        quote(&body)
    ));
}

// ------------------------------------------------------------ the update

fn check_update(rt: &Rt) {
    let sh = rt.sh.clone();
    let _ = std::thread::Builder::new().name("dlss5-update".into()).spawn(move || {
        let Ok(a) = sh.core.call("update.check", vec![]) else { return };
        let Some(l) = a.as_array() else { return };
        if l.len() < 3 || !l[0].as_bool().unwrap_or(false) {
            return;
        }
        let latest = l[1].as_str().unwrap_or("").to_string();
        let url = l[2].as_str().map(str::to_string);
        let running = matches!(sh.core.call("selfupdate.running_exe", vec![]), Ok(Value::String(_)));
        let auto = sh.backend.prefs_get("auto_update").map(|j| j.truthy()).unwrap_or(true);
        let l2 = latest.clone();
        let sh2 = sh.clone();
        sh.post(rt::Work::Run(Box::new(move |st, _| {
            st.app.update_url = url;
            let text = format!(
                "{}{}",
                t!("banner.update_out", latest = l2, current = dlss5_update::VERSION),
                if running && auto { t!("banner.downloading_tail") } else { String::new() }
            );
            update_banner(st, &sh2, &text, "update now", false);
        })));
        if !running || !auto {
            return;
        }
        match sh.core.call("selfupdate.fetch", vec![]) {
            Ok(Value::String(exe)) => {
                let sh2 = sh.clone();
                sh.post(rt::Work::Run(Box::new(move |st, _| {
                    st.app.update_ready = Some(exe);
                    update_banner(st, &sh2, &t!("banner.update_ready", latest = latest), "restart into it", false);
                })));
            }
            Ok(_) => {}
            Err(e) => sh.backend.log_write(&format!("auto-update download failed: {}", e.msg)),
        }
    });
}

/// `action` is the English name app_act matches; the button shows it translated.
fn update_banner(st: &mut St, sh: &Arc<Shared>, text: &str, action: &str, warn: bool) {
    let word = match action {
        "update now" => t!("btn.update_now"),
        "restart into it" => t!("btn.restart_into"),
        "try again" => t!("btn.try_again"),
        a => a.to_string(),
    };
    let actions = if action.is_empty() { vec![] } else { vec![Action { label: word, primary: true }] };
    st.app.banner_acts.insert("update".into(), if action.is_empty() { vec![] } else { vec![Act::App(action.to_string())] });
    sh.handle.banner(Banner { key: "update".into(), text: text.into(), actions, colour: if warn { T::WARN } else { T::AMBER } });
}

/// app.do_update (on the controller thread: it may ask).
fn do_update(st: &mut St, sh: &Arc<Shared>) {
    if st.game.busy {
        return;
    }
    if let Some(p) = &st.app.update_ready {
        if !std::path::Path::new(p).is_file() {
            st.app.update_ready = None;
        }
    }
    if let Some(exe) = st.app.update_ready.clone() {
        update_banner(st, sh, &t!("busy.restarting"), "", false);
        restart_into(st, sh, &exe);
        return;
    }
    if !matches!(sh.core.call("selfupdate.running_exe", vec![]), Ok(Value::String(_))) {
        let _ = crate::dialogs::open_url(st.app.update_url.as_deref().unwrap_or(dlss5_update::RELEASES_PAGE));
        return;
    }
    let q = Question {
        ok: t!("btn.update"),
        cancel: Some(t!("btn.not_now")),
        ..Question::ask(&t!("ask.update_restart.title"), &t!("ask.update_restart.body"))
    };
    if !sh.handle.ask_yes(q) {
        return;
    }
    st.game.busy = true;
    update_banner(st, sh, &t!("busy.downloading_update"), "", false);
    let sh2 = sh.clone();
    let _ = std::thread::spawn(move || {
        // the banner counts the download in percent, one step at a time
        let mut said: i64 = -1;
        let shp = sh2.clone();
        let mut cb = |what: &str, args: Vec<Value>| -> dlss5_ctl_game::PyResult<Value> {
            if what == "prog" {
                let d = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0);
                let t = args.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0);
                let pct = if t > 0.0 { (d * 100.0 / t).floor() as i64 } else { -1 };
                if pct >= 0 && pct != said {
                    said = pct;
                    let sh4 = shp.clone();
                    shp.post(rt::Work::Run(Box::new(move |st, _| {
                        update_banner(st, &sh4, &format!("{}  {pct}%", t!("busy.downloading_update")), "", false);
                    })));
                }
            }
            Ok(Value::Null)
        };
        let r = sh2.core.call_with("selfupdate.fetch", vec![], &mut cb);
        let sh3 = sh2.clone();
        sh2.post(rt::Work::Run(Box::new(move |st, _| match r {
            Ok(Value::String(exe)) => {
                update_banner(st, &sh3, &t!("busy.restarting"), "", false);
                restart_into(st, &sh3, &exe);
            }
            Ok(_) => updfail(st, &sh3, "no build came back"),
            Err(e) => updfail(st, &sh3, &e.msg),
        })));
    });
}

fn restart_into(st: &mut St, sh: &Arc<Shared>, exe: &str) {
    sh.ui(UiCmd::RememberWindow);
    if let Err(e) = sh.core.call("selfupdate.apply_and_restart", vec![json!(exe)]) {
        sh.backend.log_write(&format!("update not applied: {}", e.msg));
        st.game.busy = false;
        st.app.update_ready = None;
        sh.handle.busy("");
        update_banner(st, sh, &t!("status.update_failed", error = e.msg), "try again", true);
    }
}

fn updfail(st: &mut St, sh: &Arc<Shared>, text: &str) {
    st.game.busy = false;
    sh.handle.busy("");
    update_banner(st, sh, &t!("status.update_failed", error = text), "try again", true);
}

fn settle_update(rt: &Rt) {
    let sh = rt.sh.clone();
    let _ = std::thread::spawn(move || match sh.core.call("selfupdate.settle", vec![]) {
        Ok(Value::Array(l)) => {
            for p in l {
                sh.backend.log_write(&format!("removed the previous build: {}", p.as_str().unwrap_or("")));
            }
        }
        Ok(_) => {}
        Err(_) => sh.backend.log_exception("removing the previous build"),
    });
}

// ------------------------------------------------------------ one window

/// app.already_open: the window is open in another process -> bring it
/// forward and do not open a second. Any failure opens the window.
pub fn already_open() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    // started by an update (selfupdate::swap_in_place): the old build is
    // still on its way out and holds the window; wait for it, at most 20 s
    if let Some(pid) = std::env::var("DLSS5_WAIT_PID").ok().and_then(|v| v.parse::<u32>().ok()) {
        std::env::remove_var("DLSS5_WAIT_PID");
        unsafe {
            use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                WaitForSingleObject(h, 20_000);
                windows_sys::Win32::Foundation::CloseHandle(h);
            }
        }
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        let name = w(MUTEX_NAME);
        let h = windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if h.is_null() {
            return false;
        }
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false; // held for the life of the process
        }
        let title = w(crate::shell::TITLE);
        let main = FindWindowW(std::ptr::null(), title.as_ptr());
        if !main.is_null() && IsWindowVisible(main) != 0 {
            if IsIconic(main) != 0 {
                ShowWindow(main, SW_RESTORE);
            }
            SetForegroundWindow(main);
            return true;
        }
        // the tray's window is message-only: FindWindowW never sees those
        let cls = w("dlss5AutopilotTray");
        let tray = windows_sys::Win32::UI::WindowsAndMessaging::FindWindowExW(
            windows_sys::Win32::UI::WindowsAndMessaging::HWND_MESSAGE,
            std::ptr::null_mut(),
            cls.as_ptr(),
            std::ptr::null(),
        );
        if !tray.is_null() {
            PostMessageW(tray, crate::tray::WM_TRAY, 0, windows_sys::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP as isize);
            return true;
        }
    }
    false
}

/// The window as dlss5_app::main's start_window: one window, then run.
pub fn start_window(b: Backends, log_path: &str) -> i32 {
    dlss5_core::log::write(&format!("window (rust) v{}", dlss5_update::VERSION), "");
    if already_open() {
        dlss5_core::log::write("already open - brought the running window forward", "");
        return 0;
    }
    let opts = Opts { log_path: log_path.into(), ..Default::default() };
    let r = run(opts, b, None);
    if let Err(e) = r {
        dlss5_core::log::write(&format!("building the main window: {e}"), "err");
        return 1;
    }
    dlss5_core::log::write("closed normally", "");
    0
}

/// app._show_file: Explorer with the file selected.
fn show_file(p: &str) {
    let _ = std::process::Command::new("explorer").arg("/select,").arg(p.replace('/', "\\")).spawn();
}

#[allow(dead_code)]
fn _cmsg(_: CMsg) {}

