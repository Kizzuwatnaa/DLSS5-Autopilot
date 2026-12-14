//! The window around the pages: rail, scrolling content, banner, log drawer,
//! status line, toasts and dialogs (core/ui/shell.py).
//!
//! Pages are objects with `draw(kit, width) -> height`; the shell calls it
//! every frame, so every page is a function of its state and never a pile of
//! widgets that drift out of step with it.
//!
//! Order of closing, everywhere: an open dialog, then an open menu or panel
//! (the kit's layers), then the log drawer, then the page's own back. Esc
//! walks that order one step per press; the rail and the back arrow jump
//! over it.
//!
//! Controllers run off the UI thread and talk to the window through a
//! `Handle` (Send + Clone): status, log lines, toasts, banners, and
//! questions that block the asking thread until the person answers - the
//! Tk shell's `ask()` waited the same way, inside the Tk loop.

use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, text::LayoutJob, Color32, CursorIcon, Id, Key, LayerId, Modifiers, Order, Pos2, Rect, Sense, TextureHandle,
    Ui, UiBuilder, Vec2,
};

use crate::fonts;
use dlss5_i18n::t;
use crate::kit::{self, Area, Btn, BtnKind, Kind, Kit, KitState, Layer, LayerKind, Link, MenuItem, View};
use crate::motion::mix;
use crate::theme::{self as T, px, Rgb};

pub const TITLE: &str = "DLSS 5 Autopilot";

/// What a page can ask of the shell while it draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Show(String),
    Home,
    Back,
    Status(String),
    Busy(String),
    ScrollTo(f32),
    Toast(Toast),
    Banner(Banner),
    Unbanner(String),
    Ask(Question, u64),
    Log(String, Tag),
    ToggleLog(Option<bool>),
    SetRailHidden(String, bool),
}

/// A page: `draw` from state, `back` for Esc/Backspace.
pub trait Page {
    fn name(&self) -> &str;
    /// which rail item lights up: an index into RAIL_ITEMS
    fn rail(&self) -> usize {
        0
    }
    /// Draw at this width; return the content height.
    fn draw(&mut self, kit: &mut Kit, cmds: &mut Vec<Cmd>, width: f32) -> f32;
    fn shown(&mut self) {}
    /// The window's language changed: forget words built once (a header
    /// drawn once per width). Every other word is read at draw time.
    fn relabel(&mut self) {}
    fn hidden(&mut self) {}
    fn back(&mut self) -> bool {
        false
    }
    fn key(&mut self, _key: Key, _mods: Modifiers) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tag {
    #[default]
    Plain,
    Ok,
    Err,
    Warn,
    Head,
}

impl Tag {
    pub fn parse(s: &str) -> Tag {
        match s {
            "ok" => Tag::Ok,
            "err" => Tag::Err,
            "warn" => Tag::Warn,
            "head" => Tag::Head,
            _ => Tag::Plain,
        }
    }
    fn colour(self) -> Rgb {
        match self {
            Tag::Plain => T::MUTED,
            Tag::Ok => T::OK,
            Tag::Err => T::WARN,
            Tag::Warn => T::AMBER,
            Tag::Head => T::TEXT,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub label: String,
    pub primary: bool,
}

/// A line across the top: an update, a crash.
#[derive(Clone, Debug, PartialEq)]
pub struct Banner {
    pub key: String,
    pub text: String,
    pub actions: Vec<Action>,
    pub colour: Rgb,
}

/// A card in the corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub title: String,
    pub text: String,
    pub actions: Vec<Action>,
    pub accent: Rgb,
    pub timeout_ms: u64,
    pub glyph: String,
}

impl Toast {
    pub fn new(title: &str, text: &str) -> Toast {
        Toast { title: title.into(), text: text.into(), actions: vec![], accent: T::AMBER, timeout_ms: 9000, glyph: "info".into() }
    }
}

/// A question inside the window's look. Enter = ok, Esc or a click outside = cancel.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub ok: String,
    pub cancel: Option<String>,
    pub danger: bool,
    pub accent: Rgb,
    pub glyph: Option<String>,
    /// Some(initial) asks for a line of text (ask_text)
    pub entry: Option<String>,
}

impl Question {
    pub fn ask(title: &str, text: &str) -> Question {
        Question { title: title.into(), text: text.into(), ok: t!("btn.ok"), cancel: Some(t!("btn.cancel")), danger: false, accent: T::AMBER, glyph: None, entry: None }
    }
    pub fn info(title: &str, text: &str) -> Question {
        Question { cancel: None, ..Question::ask(title, text) }
    }
    pub fn error(title: &str, text: &str) -> Question {
        Question { cancel: None, accent: T::WARN, glyph: Some("warn".into()), ..Question::ask(title, text) }
    }
    pub fn text(title: &str, prompt: &str, initial: &str) -> Question {
        Question { ok: t!("btn.save"), entry: Some(initial.into()), ..Question::ask(title, prompt) }
    }
}

/// A dialog button word: the defaults "ok" and "cancel" in the window's
/// language, a caller's own label as it came (shell.py ask() does the same).
pub fn default_word(s: &str) -> String {
    match s {
        "ok" => t!("btn.ok"),
        "cancel" => t!("btn.cancel"),
        _ => s.to_string(),
    }
}

/// The watcher's rail word in the window's language. The controller keeps
/// writing the English ("watch off" / "watching N"); only the drawing
/// translates it (shell.py watch_label).
pub fn watch_label(label: &str) -> String {
    if label == "watch off" {
        return t!("nav.watch_off");
    }
    if let Some(n) = label.strip_prefix("watching ") {
        return t!("nav.watching", n = n);
    }
    label.to_string()
}

/// How a question was answered: Python's True/False, or the text (None when
/// cancelled or left empty).
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Yes(bool),
    Text(Option<String>),
}

/// What happened in the shell that the application decides about.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Watch,
    Help(usize),
    Banner { key: String, action: usize },
    Toast { action: usize, title: String },
    Answer { token: u64, answer: Answer },
    Closing,
    /// a palette row or a What's new action the app acts on: "game:<i>",
    /// "act:<id>", "help:<id>" (the shell does "page:" and "palette" itself)
    Go(String),
}

/// Messages from other threads.
pub enum Msg {
    Cmd(Cmd),
    Ask(Question, Sender<Answer>),
    Watching(Option<(bool, String)>),
    Help(Vec<(String, bool)>),
    ClearLog,
}

/// The window, from any thread.
#[derive(Clone)]
pub struct Handle {
    tx: Sender<Msg>,
    ctx: egui::Context,
}

impl Handle {
    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        self.ctx.request_repaint();
    }
    pub fn cmd(&self, c: Cmd) {
        self.send(Msg::Cmd(c));
    }
    pub fn status(&self, text: &str) {
        self.cmd(Cmd::Status(text.into()));
    }
    pub fn busy(&self, text: &str) {
        self.cmd(Cmd::Busy(text.into()));
    }
    pub fn write(&self, text: &str, tag: Tag) {
        self.cmd(Cmd::Log(text.into(), tag));
    }
    pub fn clear_log(&self) {
        self.send(Msg::ClearLog);
    }
    pub fn toast(&self, t: Toast) {
        self.cmd(Cmd::Toast(t));
    }
    pub fn banner(&self, b: Banner) {
        self.cmd(Cmd::Banner(b));
    }
    pub fn unbanner(&self, key: &str) {
        self.cmd(Cmd::Unbanner(key.into()));
    }
    pub fn show(&self, page: &str) {
        self.cmd(Cmd::Show(page.into()));
    }
    pub fn home(&self) {
        self.cmd(Cmd::Home);
    }
    pub fn watching(&self, w: Option<(bool, String)>) {
        self.send(Msg::Watching(w));
    }
    pub fn help(&self, items: Vec<(String, bool)>) {
        self.send(Msg::Help(items));
    }
    /// A modal question. Blocks until answered - never call it on the UI thread.
    pub fn ask(&self, q: Question) -> Answer {
        let (tx, rx) = channel();
        self.send(Msg::Ask(q.clone(), tx));
        // The window closing is an answer to whatever it was asking.
        rx.recv().unwrap_or(if q.entry.is_some() { Answer::Text(None) } else { Answer::Yes(false) })
    }
    pub fn ask_yes(&self, q: Question) -> bool {
        matches!(self.ask(q), Answer::Yes(true))
    }
    pub fn ask_text(&self, title: &str, prompt: &str, initial: &str) -> Option<String> {
        match self.ask(Question::text(title, prompt, initial)) {
            Answer::Text(t) => t,
            _ => None,
        }
    }
    pub fn repaint(&self) {
        self.ctx.request_repaint();
    }
}

struct Dialog {
    q: Question,
    reply: Option<Sender<Answer>>,
    token: u64,
    text: String,
    opened: Instant,
    focused_once: bool,
}

struct ToastState {
    t: Toast,
    tag: String,
    born: Instant,
    closing: Option<Instant>,
}

/// The rail's shapes, roomiest first; draw_rail takes the first one that
/// fits the window's height. One fixed layout needed 580 px at 100%, so at
/// 175% on a 1080p laptop, or in any window dragged shorter, the pages ran
/// down into watch and help and a click on video landed on watch.
///   pages:  labels, logo, logo y, first y, step, hit above, hit below,
///           glyph size, glyph dy, label dy
///   bottom: watch and help (from the bottom), hit above, hit below watch,
///           hit below help, label dy, glyph dy
#[derive(Clone, Copy, Debug)]
pub struct RailTop {
    pub labels: bool,
    pub logo: bool,
    pub logo_y: f64,
    pub first: f64,
    pub step: f64,
    pub up: f64,
    pub down: f64,
    pub gsize: f32,
    pub gdy: f64,
    pub ldy: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct RailBottom {
    pub w_off: f64,
    pub h_off: f64,
    pub bup: f64,
    pub wdown: f64,
    pub hdown: f64,
    pub bldy: f64,
    pub bgdy: f64,
}

const fn top(labels: bool, logo: bool, v: [f64; 8]) -> RailTop {
    RailTop { labels, logo, logo_y: v[0], first: v[1], step: v[2], up: v[3], down: v[4], gsize: v[5] as f32, gdy: v[6], ldy: v[7] }
}
const fn bot(v: [f64; 7]) -> RailBottom {
    RailBottom { w_off: v[0], h_off: v[1], bup: v[2], wdown: v[3], hdown: v[4], bldy: v[5], bgdy: v[6] }
}

pub const RAIL_SHAPES: [(RailTop, RailBottom); 4] = [
    (top(true, true, [42.0, 122.0, 72.0, 28.0, 32.0, 17.0, -4.0, 20.0]), bot([116.0, 52.0, 22.0, 34.0, 30.0, 22.0, 0.0])),
    (top(true, true, [30.0, 88.0, 56.0, 23.0, 27.0, 14.0, -9.0, 18.0]), bot([92.0, 40.0, 18.0, 28.0, 26.0, 17.0, -3.0])),
    (top(false, true, [30.0, 80.0, 42.0, 19.0, 19.0, 15.0, 0.0, 0.0]), bot([62.0, 24.0, 18.0, 18.0, 18.0, 0.0, 0.0])),
    (top(false, false, [0.0, 26.0, 42.0, 19.0, 19.0, 15.0, 0.0, 0.0]), bot([62.0, 24.0, 18.0, 18.0, 18.0, 0.0, 0.0])),
];
pub const RAIL_GAP: f64 = 6.0; // between the last page and watch

/// A page's `rail` is its index here: "dlss" sits after the games it is about.
pub const RAIL_ITEMS: [(&str, &str, &str); 7] = [
    ("library", "game", "games"),
    ("dlss", "chip", "dlss"),
    ("video", "video", "video"),
    ("remix", "remix", "remix"),
    ("vr", "headset", "vr"),
    ("deck", "deck", "deck"),
    ("captures", "camera", "captures"),
];
/// The pages a person can take off the rail (#293). Games and dlss stay:
/// one is home, the other is where every game's DLSS files are.
pub const HIDEABLE: [&str; 5] = ["video", "remix", "vr", "deck", "captures"];

/// (page shape, bottom shape, pages drawn) for a rail `h` px tall with `n`
/// pages. Past the last shape the pages that do not fit go behind a "more"
/// item, so nothing is ever drawn on top of anything else.
pub fn rail_shape(h: f32, n: usize) -> (RailTop, RailBottom, usize) {
    for (t, b) in RAIL_SHAPES {
        let last = t.first + (n as f64 - 1.0) * t.step + t.down;
        if px(last + RAIL_GAP) <= h - px(b.w_off + b.wdown) {
            return (t, b, n);
        }
    }
    let (t, b) = RAIL_SHAPES[3];
    let room = h - px(b.w_off + b.wdown + RAIL_GAP + t.first + t.down);
    let step = px(t.step).max(1.0);
    let fits = ((room / step).floor() as i64 + 1).max(1) as usize;
    (t, b, n.min(fits))
}

pub const SHELL_MOTION: [&str; 3] = ["drawer", "toast", "scroll"];

/// The window shell. Own one, add pages, call `frame` from the app's ui().
pub struct Shell {
    pub kit: KitState,
    pages: Vec<Box<dyn Page>>,
    page: Option<usize>,
    pub history: Vec<String>,
    pub content_h: f32,
    pub scroll: f32,
    scroll_from: f32,
    scroll_target: f32,
    wheel_at: Option<Instant>,
    pub status_text: String,
    pub busy_text: String,
    pub banners: Vec<Banner>,
    pub watching: Option<(bool, String)>,
    pub help_items: Vec<(String, bool)>,
    pub log: Vec<(String, Tag)>,
    pub log_open: bool,
    pub log_share: f32,
    drawer_from: f32,
    drawer_to: f32,
    drawer_h: f32,
    drag: Option<(f32, f32)>,
    drawer_unsized: bool,
    pub log_popped: bool,
    toast: Option<ToastState>,
    toast_n: u64,
    dialogs: Vec<Dialog>,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    pub events: Vec<Event>,
    rail_hidden_cache: Option<HashSet<String>>,
    logo: Option<TextureHandle>,
    logo_tried: bool,
    content_rect: Rect,
    root_h: f32,
    root_w: f32,
    help_menu_open: bool,
    rail_hint: Option<(String, f32)>,
    /// the window's place, kept while it is in the normal state (remember_window)
    pub geometry: Option<(i64, i64, i64, i64)>,
    pub zoomed: bool,
    pub minimized: bool,
    next_token: u64,
    pending_cmds: Vec<Cmd>,
    /// remember window/log/rail state in settings.json (off for captures)
    pub persist: bool,
    /// the Ctrl+K palette on screen, if any
    pub palette: Option<crate::palette::Palette>,
    /// its rows, asked for each time it opens (the app sets it)
    pub palette_source: Option<Box<dyn FnMut() -> Vec<crate::palette::Item>>>,
    /// the What's new card is on screen
    pub whats_new: bool,
    pub whats_new_scroll: f32,
    /// the card is owed but a question was up when it was due
    pub whats_new_due: bool,
}

impl Shell {
    pub fn new() -> Shell {
        let (tx, rx) = channel();
        let log_share = match dlss5_prefs::get("log_share", dlss5_core::py::json::J::Null) {
            Ok(dlss5_core::py::json::J::Float(f)) => f as f32,
            Ok(dlss5_core::py::json::J::Int(i)) => i.to_i64().unwrap_or(0) as f32,
            _ => 0.0,
        };
        Shell {
            kit: KitState::default(),
            pages: Vec::new(),
            page: None,
            history: Vec::new(),
            content_h: 0.0,
            scroll: 0.0,
            scroll_from: 0.0,
            scroll_target: 0.0,
            wheel_at: None,
            status_text: "ready".into(),
            busy_text: String::new(),
            banners: Vec::new(),
            watching: None,
            help_items: Vec::new(),
            log: Vec::new(),
            log_open: false,
            log_share: if (0.1..=0.9).contains(&log_share) { log_share } else { 0.0 },
            drawer_from: 1.0,
            drawer_to: 1.0,
            drawer_h: 0.0,
            drag: None,
            drawer_unsized: false,
            log_popped: false,
            toast: None,
            toast_n: 0,
            dialogs: Vec::new(),
            rx,
            tx,
            events: Vec::new(),
            rail_hidden_cache: None,
            logo: None,
            logo_tried: false,
            content_rect: Rect::NOTHING,
            root_h: 0.0,
            root_w: 0.0,
            help_menu_open: false,
            rail_hint: None,
            geometry: None,
            zoomed: false,
            minimized: false,
            next_token: 1,
            pending_cmds: Vec::new(),
            persist: true,
            palette: None,
            palette_source: None,
            whats_new: false,
            whats_new_scroll: 0.0,
            whats_new_due: false,
        }
    }

    pub fn handle(&self, ctx: &egui::Context) -> Handle {
        Handle { tx: self.tx.clone(), ctx: ctx.clone() }
    }

    // ============================================================ pages
    pub fn add(&mut self, page: Box<dyn Page>) {
        let name = page.name().to_string();
        self.pages.retain(|p| p.name() != name);
        self.pages.push(page);
    }

    fn index(&self, name: &str) -> Option<usize> {
        self.pages.iter().position(|p| p.name() == name)
    }

    /// app.relabel: every page forgets the words it built once; the next
    /// frame draws the rest in the new language.
    pub fn relabel(&mut self) {
        for p in self.pages.iter_mut() {
            p.relabel();
        }
    }

    pub fn page_name(&self) -> Option<String> {
        self.page.map(|i| self.pages[i].name().to_string())
    }

    pub fn page_mut(&mut self, name: &str) -> Option<&mut Box<dyn Page>> {
        let i = self.index(name)?;
        Some(&mut self.pages[i])
    }

    pub fn show(&mut self, name: &str, remember: bool) {
        let Some(i) = self.index(name) else { return };
        self.kit.close_all();
        self.kit.hide_tip();
        if let Some(cur) = self.page {
            if cur != i {
                self.pages[cur].hidden();
                if remember {
                    let n = self.pages[cur].name().to_string();
                    self.history.push(n);
                    let len = self.history.len();
                    if len > 10 {
                        self.history.drain(..len - 10);
                    }
                }
            }
        }
        self.page = Some(i);
        self.scroll = 0.0;
        self.kit.motion.stop("scroll");
        self.kit.motion.stop_all(&SHELL_MOTION);
        self.pages[i].shown();
    }

    pub fn home(&mut self) {
        self.history.clear();
        self.show("library", false);
    }

    pub fn back(&mut self) {
        if let Some(i) = self.page {
            if self.pages[i].back() {
                return;
            }
        }
        let hidden = self.rail_hidden();
        while let Some(name) = self.history.pop() {
            if self.index(&name).is_some() && !hidden.contains(&name) && self.page_name().as_deref() != Some(&name) {
                self.show(&name, false);
                return;
            }
        }
        if self.page_name().as_deref() != Some("library") {
            self.home();
        }
    }

    // ============================================================ rail state
    /// The rail items switched off. settings.json is a file a person can
    /// edit, so only names that can be hidden count.
    pub fn rail_hidden(&mut self) -> HashSet<String> {
        if let Some(c) = &self.rail_hidden_cache {
            return c.clone();
        }
        let v = dlss5_prefs::get("rail_hidden", dlss5_core::py::json::J::Null).unwrap_or(dlss5_core::py::json::J::Null);
        let mut out = HashSet::new();
        if let dlss5_core::py::json::J::List(l) = v {
            for x in l {
                if let Some(s) = x.as_str() {
                    if HIDEABLE.contains(&s) {
                        out.insert(s.to_string());
                    }
                }
            }
        }
        self.rail_hidden_cache = Some(out.clone());
        out
    }

    pub fn set_rail_hidden(&mut self, name: &str, hide: bool) {
        if !HIDEABLE.contains(&name) {
            return;
        }
        let mut now = self.rail_hidden();
        if hide {
            now.insert(name.to_string());
        } else {
            now.remove(name);
        }
        let list: Vec<dlss5_core::py::json::J> =
            HIDEABLE.iter().filter(|x| now.contains(**x)).map(|x| dlss5_core::py::json::J::s(x)).collect();
        if self.persist {
            let _ = dlss5_prefs::set_("rail_hidden", dlss5_core::py::json::J::List(list));
        }
        self.rail_hidden_cache = Some(now);
        if hide {
            // Back must not land on a page the rail no longer shows, and the
            // page on screen goes home with it.
            self.history.retain(|h| h != name);
            if self.page_name().as_deref() == Some(name) {
                self.home();
            }
        }
    }

    // ============================================================ commands
    fn apply(&mut self, c: Cmd) {
        match c {
            Cmd::Show(n) => self.show(&n, true),
            Cmd::Home => self.home(),
            Cmd::Back => self.back(),
            Cmd::Status(t) => self.status_text = t,
            Cmd::Busy(t) => self.busy_text = t,
            Cmd::ScrollTo(y) => self.scroll_to(y),
            Cmd::Toast(t) => self.toast(t),
            Cmd::Banner(b) => match self.banners.iter_mut().find(|x| x.key == b.key) {
                Some(x) => *x = b,
                None => self.banners.push(b),
            },
            Cmd::Unbanner(k) => self.banners.retain(|b| b.key != k),
            Cmd::Ask(q, token) => self.dialogs.push(Dialog::new(q, None, token)),
            Cmd::Log(t, tag) => self.write(&t, tag),
            Cmd::ToggleLog(v) => self.toggle_log(v),
            Cmd::SetRailHidden(n, h) => self.set_rail_hidden(&n, h),
        }
    }

    /// A question asked from the UI thread: the answer comes back as
    /// Event::Answer with this token.
    pub fn ask(&mut self, q: Question) -> u64 {
        let t = self.next_token;
        self.next_token += 1;
        self.dialogs.push(Dialog::new(q, None, t));
        t
    }

    pub fn status(&mut self, text: &str) {
        self.status_text = text.into();
    }

    pub fn write(&mut self, text: &str, tag: Tag) {
        self.log.push((text.to_string(), tag));
        let n = self.log.len();
        if n > 5000 {
            self.log.drain(..n - 5000);
        }
    }

    // ============================================================ scrolling
    /// The page's area on screen (last frame).
    pub fn content_area(&self) -> Rect {
        self.content_rect
    }

    pub fn scroll_to(&mut self, y: f32) {
        let view = self.content_rect.height().max(1.0);
        self.kit.motion.stop("scroll");
        self.scroll = y.clamp(0.0, (self.content_h - view).max(0.0));
    }

    /// The wheel moved the page in the last moment.
    pub fn scrolling(&self) -> bool {
        self.kit.motion.busy("scroll") || self.wheel_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250))
    }

    fn wheel(&mut self, ctx: &egui::Context, drawer: Rect) {
        let (lines, points, at) = ctx.input(|i| {
            let mut lines = 0.0f32;
            let mut points = 0.0f32;
            for e in &i.events {
                if let egui::Event::MouseWheel { unit, delta, .. } = e {
                    match unit {
                        egui::MouseWheelUnit::Line => lines += delta.y,
                        egui::MouseWheelUnit::Page => lines += delta.y * 3.0,
                        egui::MouseWheelUnit::Point => points += delta.y,
                    }
                }
            }
            (lines, points, i.pointer.hover_pos())
        });
        if lines == 0.0 && points == 0.0 {
            return;
        }
        let Some(at) = at else { return };
        if self.kit.wheel_menu(at, lines + if points != 0.0 { points.signum() } else { 0.0 }) {
            return;
        }
        // the palette scrolls its list, and nothing scrolls under a card
        if let Some(p) = &mut self.palette {
            p.wheel(lines + if points != 0.0 { points.signum() } else { 0.0 });
            return;
        }
        if self.whats_new {
            // a card taller than the window scrolls its rows (draw_whats_new clamps)
            self.whats_new_scroll -= lines * px(60.0) + points;
            return;
        }
        if drawer.contains(at) || !self.content_rect.contains(at) || !self.dialogs.is_empty() || self.kit.layers.iter().any(|l| l.modal) {
            return; // the log scrolls itself
        }
        let view = self.content_rect.height();
        if self.content_h <= view {
            return;
        }
        let step = -(lines * px(90.0)) - points;
        // glide to where the notches add up to, instead of jumping a notch
        // at a time: a fast flick keeps adding to the same target
        let base = if self.kit.motion.busy("scroll") { self.scroll_target } else { self.scroll };
        self.scroll_target = (base + step).clamp(0.0, self.content_h - view);
        self.scroll_from = self.scroll;
        self.wheel_at = Some(Instant::now());
        self.kit.hide_tip();
        self.kit.motion.run("scroll", 160);
    }

    // ============================================================ log
    fn drawer_height(&self) -> f32 {
        let total = self.root_h;
        if self.log_share > 0.0 {
            return (total * self.log_share).floor();
        }
        px(160.0).max(px(320.0).min((total * 0.32).floor()))
    }

    pub fn toggle_log(&mut self, open: Option<bool>) {
        let want = open.unwrap_or(!self.log_open);
        if want == self.log_open {
            return;
        }
        self.log_open = want;
        // asked before the first frame: the drawer's height waits for the window's
        self.drawer_unsized = self.root_h < 1.0;
        self.drawer_from = self.drawer_h.max(1.0);
        self.drawer_to = if want { self.drawer_height() } else { 1.0 };
        self.kit.motion.run("drawer", 220);
    }

    fn log_text(&self) -> String {
        self.log.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join("\n")
    }

    fn set_share(&mut self, v: f32) {
        self.log_share = v;
        if self.log_open {
            self.drawer_h = self.drawer_height();
            self.drawer_to = self.drawer_h;
        }
        if self.persist {
            let _ = dlss5_prefs::set_("log_share", dlss5_core::py::json::J::Float(v as f64));
        }
    }

    // ============================================================ toast
    /// A card in the corner. One toast at a time: the one before goes at once.
    pub fn toast(&mut self, t: Toast) {
        if let Some(old) = self.toast.take() {
            self.kit.remove(&old.tag);
            self.kit.motion.stop(&old.tag);
        }
        self.toast_n += 1;
        let tag = format!("toast{}", self.toast_n);
        self.kit.push(Layer { tag: tag.clone(), opener: None, modal: false, kind: LayerKind::Toast, rect: Rect::NOTHING, area: Area::Content });
        self.kit.motion.run(&tag, 320);
        self.toast = Some(ToastState { t, tag, born: Instant::now(), closing: None });
    }

    /// Send the toast away - its own layer only.
    pub fn toast_out(&mut self) {
        if let Some(ts) = &mut self.toast {
            if ts.closing.is_none() {
                ts.closing = Some(Instant::now());
                self.kit.remove(&ts.tag);
                let k = format!("{}out", ts.tag);
                self.kit.motion.run(&k, 240);
            }
        }
    }

    // ============================================================ the frame
    /// Draw the whole window for this frame.
    pub fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        fonts::set_context(&ctx);
        if self.whats_new_due && !self.dialog_open() {
            self.whats_new_due = false;
            crate::winapp::whats_new_start(self);
        }
        // messages from other threads
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Cmd(c) => self.apply(c),
                Msg::Ask(q, tx) => self.dialogs.push(Dialog::new(q, Some(tx), 0)),
                Msg::Watching(w) => self.watching = w,
                Msg::Help(h) => self.help_items = h,
                Msg::ClearLog => self.log.clear(),
            }
        }
        for c in std::mem::take(&mut self.pending_cmds) {
            self.apply(c);
        }
        let full = ui.max_rect();
        self.root_w = full.width();
        self.root_h = full.height();
        if self.drawer_unsized {
            self.drawer_unsized = false;
            if self.log_open {
                self.drawer_to = self.drawer_height();
            }
        }
        ctx.input(|i| {
            let v = i.viewport();
            self.zoomed = v.maximized.unwrap_or(false);
            self.minimized = v.minimized.unwrap_or(false);
            if !self.zoomed && !self.minimized {
                if let (Some(inner), Some(outer)) = (v.inner_rect, v.outer_rect) {
                    self.geometry = Some((inner.width().round() as i64, inner.height().round() as i64, outer.min.x.round() as i64, outer.min.y.round() as i64));
                }
            }
        });
        ui.painter().rect_filled(full, 0.0, T::BG.c());
        self.kit.begin(&ctx);
        let rw = px(84.0);
        let rail = Rect::from_min_max(full.min, Pos2::new(full.min.x + rw, full.max.y));
        let right = Rect::from_min_max(Pos2::new(rail.max.x, full.min.y), full.max);
        let row = px(44.0);
        let banner = Rect::from_min_size(right.min, Vec2::new(right.width(), row * self.banners.len() as f32));
        let bottom = Rect::from_min_max(Pos2::new(right.min.x, right.max.y - px(34.0)), right.max);
        // the drawer
        if let Some(k) = self.kit.motion.at("drawer") {
            self.drawer_h = self.drawer_from + (self.drawer_to - self.drawer_from) * k as f32;
            if k >= 1.0 && !self.kit.motion.busy("drawer") {
                self.kit.motion.forget("drawer");
                if !self.log_open {
                    self.drawer_h = 0.0;
                }
            }
        } else if !self.log_open {
            self.drawer_h = 0.0;
        }
        let dh = self.drawer_h.max(0.0).min(bottom.min.y - banner.max.y - 1.0).floor();
        let drawer = Rect::from_min_max(Pos2::new(right.min.x, bottom.min.y - dh), Pos2::new(right.max.x, bottom.min.y));
        let content = Rect::from_min_max(Pos2::new(right.min.x, banner.max.y), Pos2::new(right.max.x, drawer.min.y));
        self.content_rect = content;

        self.keys(&ctx);
        self.wheel(&ctx, drawer);
        if let Some(k) = self.kit.motion.at("scroll") {
            self.scroll = (self.scroll_from + (self.scroll_target - self.scroll_from) * k as f32).round();
            if !self.kit.motion.busy("scroll") {
                self.kit.motion.forget("scroll");
            }
        }
        let view_h = content.height().max(1.0);
        self.scroll = self.scroll.clamp(0.0, (self.content_h - view_h).max(0.0));

        // ---- the page
        let mut cmds = Vec::new();
        let toast_said;
        {
            let mut cui = ui.new_child(UiBuilder::new().max_rect(content));
            cui.set_clip_rect(content);
            cui.painter().rect_filled(content, 0.0, T::BG.c());
            let origin = Pos2::new(content.min.x, content.min.y - self.scroll);
            let mut kit = Kit::new(&mut cui, &mut self.kit, Area::Content, View { clip: content, origin });
            let w = px(400.0).max(content.width());
            let h = match self.page {
                Some(i) => self.pages[i].draw(&mut kit, &mut cmds, w),
                None => 0.0,
            };
            self.content_h = h.max(view_h);
            // the page's scrollbar: a thin thumb, dragged or wheeled
            if self.content_h > view_h + 1.0 {
                let top = self.scroll;
                let th = px(30.0).max(view_h * view_h / self.content_h);
                let y = top + (view_h - th) * (top / (self.content_h - view_h));
                let x = content.width() - px(5.0);
                let grab = kit::tk_rect(x - px(4.0), y, x + px(5.0), y + th);
                let screen = Rect::from_min_max(kit.view.to_screen(grab.min.x, grab.min.y), kit.view.to_screen(grab.max.x, grab.max.y));
                let resp = kit.ui.interact(screen, Id::unique("shell-thumb"), Sense::drag());
                let hot = resp.hovered() || resp.dragged();
                if resp.dragged() {
                    let dy = resp.drag_delta().y;
                    let per = (self.content_h - view_h) / (view_h - th).max(1.0);
                    self.scroll = (self.scroll + dy * per).clamp(0.0, self.content_h - view_h);
                    kit.st.motion.stop("scroll");
                }
                let col = if hot { T::MUTED } else { T::LINE };
                kit.rect(x, y + px(2.0), x + px(3.0), y + th - px(2.0), Some(col), None);
                kit.register(Id::unique("shell-thumb-mark"), Kind::Mark, "scroll thumb", grab, false);
            }
            draw_rail_hint(&self.rail_hint, &mut kit);
            toast_said = draw_toast(&self.toast, &mut kit);
        }
        match toast_said {
            ToastSaid::Gone => self.toast = None,
            ToastSaid::Close => self.toast_out(),
            ToastSaid::Action(i, title) => {
                self.toast_out();
                self.events.push(Event::Toast { action: i, title });
            }
            ToastSaid::Nothing => {}
        }
        // ---- banner, bottom, drawer, rail
        if !self.banners.is_empty() {
            self.draw_banners(ui, banner);
        }
        self.draw_bottom(ui, bottom);
        if dh >= 1.0 {
            self.draw_drawer(ui, drawer);
        }
        self.draw_rail(ui, rail);
        // ---- the shell's cards (Ctrl+K, What's new), under the menus
        self.draw_cards(ui, content);
        // ---- above everything
        {
            let mut oui = ui.new_child(UiBuilder::new().max_rect(full).layer_id(LayerId::new(Order::Foreground, Id::unique("shell-over"))));
            kit::draw_overlays(&mut oui, &mut self.kit);
        }
        self.draw_dialog(ui, full);
        if self.log_popped {
            self.pop_log_window(&ctx);
        }
        self.kit.end(&ctx);
        if self.kit.background_clicked && self.log_open && content.contains(ctx.input(|i| i.pointer.interact_pos()).unwrap_or(Pos2::ZERO)) {
            // a click on empty page closes the log drawer, like every other panel
            self.toggle_log(Some(false));
        }
        // close the help menu record when its menu is gone
        if self.help_menu_open && !self.kit.layers.iter().any(|l| l.tag == format!("menu{:?}", Id::unique("help-menu"))) {
            self.help_menu_open = false;
        }
        for c in cmds {
            self.pending_cmds.push(c);
        }
        if !self.pending_cmds.is_empty() {
            ctx.request_repaint();
        }
        if let Some(ts) = &self.toast {
            if ts.closing.is_none() && ts.t.timeout_ms > 0 {
                let left = Duration::from_millis(ts.t.timeout_ms).saturating_sub(ts.born.elapsed());
                if left.is_zero() {
                    self.toast_out();
                } else {
                    ctx.request_repaint_after(left);
                }
            }
        }
        // a toast closed by a click outside it slides out like one that timed out
        if let Some(ts) = &self.toast {
            if ts.closing.is_none() && !self.kit.is_open(&ts.tag) {
                let tag = ts.tag.clone();
                if let Some(t) = &mut self.toast {
                    t.closing = Some(Instant::now());
                }
                self.kit.motion.run(&format!("{tag}out"), 240);
            }
        }
    }

    // ============================================================ keys
    fn keys(&mut self, ctx: &egui::Context) {
        let esc = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let in_text = ctx.memory(|m| m.focused()).is_some() && ctx.egui_wants_keyboard_input();
        if esc {
            if let Some(d) = self.dialogs.last() {
                let cancel = if d.q.entry.is_some() { Answer::Text(None) } else { Answer::Yes(false) };
                self.finish_dialog(cancel);
                return;
            }
            if let Some(top) = self.kit.top() {
                if !top.tag.starts_with("toast") {
                    // a menu closes even with the caret in the search box: a
                    // key that does nothing where the person is looking reads
                    // as a stuck window
                    self.kit.hide_tip();
                    self.kit.pop();
                    return;
                }
            }
            if let Some((fid, has_text)) = self.kit.focused_field(ctx) {
                if has_text {
                    self.kit.clear_field(fid); // the field clears itself first
                    return;
                }
                // empty: leave the box, and the same key does what it does
                // anywhere else in the window
                ctx.memory_mut(|m| m.surrender_focus(fid));
            }
            self.kit.hide_tip();
            if self.kit.top().is_some() {
                self.kit.pop();
                if self.toast.is_some() {
                    self.toast_out();
                }
            } else if self.log_open {
                self.toggle_log(Some(false));
            } else {
                self.back();
            }
            return;
        }
        // a dialog, or a modal layer (the report questions, the compare card),
        // takes every other key: nothing reaches the page or the rail under it
        if !self.dialogs.is_empty() || self.kit.layers.iter().any(|l| l.modal) {
            // ...Ctrl+K included: taken here, so a dialog's text box never
            // reads it as egui's delete-to-end-of-line
            ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K));
            return;
        }
        // Ctrl+K from anywhere, a search box included; a second one closes it
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.open_palette();
            return;
        }
        let (bs, ctrl_h, keys) = ctx.input(|i| {
            let keys: Vec<(Key, Modifiers)> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect();
            (i.key_pressed(Key::Backspace), i.modifiers.ctrl && i.key_pressed(Key::H), keys)
        });
        if in_text {
            return;
        }
        if bs {
            if self.kit.top().is_none() {
                self.back();
            }
            return;
        }
        if ctrl_h {
            self.home();
            return;
        }
        if let Some(i) = self.page {
            for (k, m) in keys {
                self.pages[i].key(k, m);
            }
        }
    }

    // ============================================================ rail
    fn draw_rail(&mut self, ui: &mut Ui, area: Rect) {
        let ctx = ui.ctx().clone();
        let mut rui = ui.new_child(UiBuilder::new().max_rect(area));
        rui.set_clip_rect(area);
        rui.painter().rect_filled(area, 0.0, T::RAIL.c());
        let rw = px(84.0);
        let h = area.height();
        let active_idx = self.page.map(|i| self.pages[i].rail()).unwrap_or(0).min(RAIL_ITEMS.len() - 1);
        let active = RAIL_ITEMS[active_idx].0;
        let hidden = self.rail_hidden();
        let shown: Vec<(&str, &str, &str)> = RAIL_ITEMS.iter().copied().filter(|it| !hidden.contains(it.0)).collect();
        let (t, b, fits) = rail_shape(h, shown.len());
        let (mut shown, mut more) = (shown, Vec::new());
        if fits < shown.len() {
            more = shown.split_off(fits - 1);
        }
        if t.logo && !self.logo_tried {
            self.logo_tried = true;
            let n = px(36.0) as i32;
            if let Some(buf) = crate::imaging::picture(&crate::win::ico_path(), n, n, T::RAIL, false, 0.5, 0) {
                self.logo = Some(crate::imaging::texture(&ctx, "logo", &buf, n as usize, n as usize));
            }
        }
        let logo = self.logo.clone();
        let mut nav: Option<String> = None;
        let mut rail_menu: Option<String> = None;
        let mut hint: Option<(String, f32)> = None;
        let watch;
        let help;
        {
            let mut k = Kit::new(&mut rui, &mut self.kit, Area::Rail, View { clip: area, origin: area.min });
            k.line(rw - 1.0, 0.0, rw - 1.0, h, T::LINE);
            if t.logo {
                if let Some(tex) = &logo {
                    let s = px(36.0);
                    k.image(tex.id(), rw / 2.0, px(t.logo_y), s, s, egui::Align2::CENTER_CENTER);
                    let r = kit::tk_rect(rw / 2.0 - s / 2.0, px(t.logo_y) - s / 2.0, rw / 2.0 + s / 2.0, px(t.logo_y) + s / 2.0);
                    let id = Id::unique("rail-logo");
                    if k.hit(id, r, true, true, CursorIcon::PointingHand).clicked {
                        nav = Some("library".into());
                    }
                }
            }
            // the words are read at draw time: a language switch shows on the next frame
            let mut items: Vec<(String, &str, String)> = shown.iter().map(|(p, g, l)| (p.to_string(), *g, t!(&format!("nav.{l}")))).collect();
            if !more.is_empty() {
                items.push(("more".into(), "more", t!("nav.more")));
            }
            let more_names: Vec<&str> = more.iter().map(|m| m.0).collect();
            for (i, (page, glyph, label)) in items.iter().enumerate() {
                let y = px(t.first + i as f64 * t.step);
                let on = page == active || (page == "more" && more_names.contains(&active));
                let r = kit::tk_rect(px(4.0), y - px(t.up), rw - px(4.0), y + px(t.down));
                let id = Id::unique(("nav", page.as_str()));
                let hit = k.hit(id, r, true, true, CursorIcon::PointingHand);
                if on {
                    k.rect(0.0, y - px(t.up - 2.0), px(3.0), y + px(t.down - 2.0), Some(T::AMBER), None);
                }
                let col = if on { T::TEXT } else if hit.hovered || k.st.forced_hot.iter().any(|l| l == label) { T::MUTED } else { T::DIM };
                let label = label.as_str();
                k.glyph(rw / 2.0, y + px(t.gdy), glyph, col, t.gsize, "center");
                let key = rail_key(page);
                if t.labels {
                    k.text(rw / 2.0, y + px(t.ldy), label, col, 8.0, false, "center", None);
                    k.tip(&hit, key);
                } else if hit.hovered {
                    hint = Some((if key.is_empty() { label.to_string() } else { format!("{label}   {key}") }, area.min.y + y));
                }
                k.st.controls.push(kit::Control { id, kind: kit::Kind::Item, label: format!("nav_{page}"), rect: r.translate(area.min.to_vec2()), enabled: true });
                if hit.clicked {
                    if page == "more" {
                        rail_menu = Some("more".into());
                    } else {
                        nav = Some(page.clone());
                    }
                }
                if hit.right && HIDEABLE.contains(&page.as_str()) {
                    rail_menu = Some(format!("hide:{page}"));
                }
            }
            // watcher and help at the bottom
            let (on, label) = self.watching.clone().unwrap_or((false, "watch off".into()));
            let label = watch_label(&label);
            let y = h - px(b.w_off);
            let r = kit::tk_rect(px(4.0), y - px(b.bup), rw - px(4.0), y + px(b.wdown));
            let hit = k.hit(Id::unique("nav_watch"), r, true, true, CursorIcon::PointingHand);
            k.st.controls.push(kit::Control { id: Id::unique("nav_watch"), kind: kit::Kind::Item, label: "nav_watch".into(), rect: r.translate(area.min.to_vec2()), enabled: true });
            let col = if on { T::OK } else { T::DIM };
            k.glyph(rw / 2.0, y + px(b.bgdy), "eye", col, 14.0, "center");
            if t.labels {
                k.text(rw / 2.0, y + px(b.bldy), &label, col, 7.0, false, "center", None);
            } else if hit.hovered {
                hint = Some((label.clone(), area.min.y + y));
            }
            watch = hit.clicked;
            let y = h - px(b.h_off);
            let r = kit::tk_rect(px(4.0), y - px(b.bup), rw - px(4.0), y + px(b.hdown));
            let hit = k.hit(Id::unique("nav_help"), r, true, true, CursorIcon::PointingHand);
            k.st.controls.push(kit::Control { id: Id::unique("nav_help"), kind: kit::Kind::Item, label: "nav_help".into(), rect: r.translate(area.min.to_vec2()), enabled: true });
            let col = if hit.hovered { T::MUTED } else { T::DIM };
            k.glyph(rw / 2.0, y + px(b.bgdy), "help", col, 13.0, "center");
            if t.labels {
                k.text(rw / 2.0, y + px(b.bldy), &t!("nav.help"), col, 7.0, false, "center", None);
            } else if hit.hovered {
                hint = Some((t!("nav.help"), area.min.y + y));
            }
            help = hit.clicked;
        }
        self.rail_hint = hint;
        if let Some(p) = nav {
            self.kit.close_all();
            if p == "library" {
                self.home();
            } else if self.index(&p).is_some() {
                self.show(&p, true);
            }
        }
        if watch {
            self.events.push(Event::Watch);
        }
        if help {
            self.open_help();
        }
        match rail_menu.as_deref() {
            Some("more") => {
                self.kit.close_all();
                let items = more.iter().map(|(_, _, l)| MenuItem::new(t!(&format!("nav.{l}")))).collect();
                self.rail_menu(Id::unique("rail-more"), items, Id::unique(("nav", "more")), px(260.0), more.len());
            }
            Some(s) if s.starts_with("hide:") => {
                let page = s[5..].to_string();
                self.kit.close_all();
                let items = vec![
                    MenuItem::new(t!("nav.hide", page = t!(&format!("nav.{page}")))),
                    MenuItem::off(t!("nav.hide_back")),
                ];
                self.rail_menu(Id::unique(("rail-hide", page.as_str())), items, Id::unique(("nav", page.as_str())), px(440.0), 2);
            }
            _ => {}
        }
        // menu picks from the rail's own menus
        if let Some(i) = self.kit.take_pick(Id::unique("rail-more")) {
            if let Some((p, _, _)) = more.get(i) {
                let p = p.to_string();
                self.kit.close_all();
                self.show(&p, true);
            }
        }
        for p in HIDEABLE {
            if self.kit.take_pick(Id::unique(("rail-hide", p))) == Some(0) {
                self.set_rail_hidden(p, true);
            }
        }
        if let Some(i) = self.kit.take_pick(Id::unique("help-menu")) {
            self.events.push(Event::Help(i));
        }
    }

}

/// The key that does what a rail item does (shell.RAIL_KEYS).
pub fn rail_key(page: &str) -> &'static str {
    match page {
        "library" => "ctrl+h",
        _ => "",
    }
}

impl Shell {
    // ============================================================ Ctrl+K, What's new
    /// The search over pages, games, the game's actions and help. Open
    /// already: closed (the second Ctrl+K).
    pub fn open_palette(&mut self) {
        use crate::palette::PALETTE_TAG;
        if self.palette.is_some() {
            self.close_palette();
            return;
        }
        self.kit.close_all();
        self.kit.hide_tip();
        self.whats_new = false;
        let items = self.palette_source.as_mut().map(|f| f()).unwrap_or_default();
        self.palette = Some(crate::palette::Palette::new(items));
        self.kit.push(Layer { tag: PALETTE_TAG.into(), opener: None, modal: false, kind: LayerKind::Panel, rect: self.content_rect, area: Area::Card });
    }

    pub fn close_palette(&mut self) {
        self.kit.remove(crate::palette::PALETTE_TAG);
        self.palette = None;
    }

    pub fn show_whats_new(&mut self) {
        self.close_palette();
        self.kit.close_all();
        self.whats_new = true;
        self.whats_new_scroll = 0.0;
        self.kit.push(Layer { tag: crate::palette::CARD_TAG.into(), opener: None, modal: false, kind: LayerKind::Panel, rect: self.content_rect, area: Area::Card });
    }

    pub fn close_whats_new(&mut self) {
        self.kit.remove(crate::palette::CARD_TAG);
        self.whats_new = false;
    }

    /// A palette pick or a card action: pages and the palette here, the
    /// rest to the app.
    pub fn go(&mut self, id: &str) {
        if let Some(p) = id.strip_prefix("page:") {
            self.kit.close_all();
            if p == "library" {
                self.home();
            } else {
                self.show(p, true);
            }
        } else if id == "palette" {
            self.open_palette();
        } else {
            self.events.push(Event::Go(id.to_string()));
        }
    }

    fn draw_cards(&mut self, ui: &mut Ui, content: Rect) {
        use crate::palette::{CardSaid, PalSaid, CARD_TAG, PALETTE_TAG};
        // closed from outside (Esc, a click outside, a page change): forget it
        if self.palette.is_some() && !self.kit.is_open(PALETTE_TAG) {
            self.palette = None;
        }
        if self.whats_new && !self.kit.is_open(CARD_TAG) {
            self.whats_new = false;
        }
        if self.whats_new {
            let (rect, said) = crate::palette::draw_whats_new(ui, &mut self.kit, content, &mut self.whats_new_scroll);
            self.kit.set_rect(CARD_TAG, rect);
            match said {
                CardSaid::Close => self.close_whats_new(),
                CardSaid::Go(id) => {
                    self.close_whats_new();
                    self.go(&id);
                }
                CardSaid::Nothing => {}
            }
        }
        if let Some(mut p) = self.palette.take() {
            let (rect, said) = p.draw(ui, &mut self.kit, content);
            self.kit.set_rect(PALETTE_TAG, rect);
            match said {
                PalSaid::Pick(id) => {
                    self.kit.remove(PALETTE_TAG);
                    self.go(&id);
                }
                PalSaid::Nothing => self.palette = Some(p),
            }
            // (no repaint of its own: input and the field ask for frames)
        }
    }
}

fn draw_rail_hint(hint: &Option<(String, f32)>, kit: &mut Kit) {
    {
        let Some((text, screen_y)) = hint else { return };
        let y = screen_y - kit.view.origin.y;
        let pad = px(8.0);
        let x = kit.visible().min.x + px(8.0) + pad;
        let b = kit.measure(text, T::mono(9.0, false), None);
        let (x1, y1) = (x, y - b.height() / 2.0);
        kit.rect(x1 - pad, y1 - px(4.0), x1 + b.width() + pad, y1 + b.height() + px(4.0), Some(T::SURF2), Some(T::LINE));
        kit.text(x, y, text, T::TEXT, 9.0, false, "w", None);
    }
}

impl Shell {
    pub fn open_help(&mut self) {
        let mine = Id::unique("help-menu");
        if self.help_menu_open && self.kit.top().is_some_and(|l| l.tag == format!("menu{:?}", mine)) {
            self.kit.pop();
            self.help_menu_open = false;
            return;
        }
        if self.help_items.is_empty() {
            return;
        }
        // an empty disabled row is the rule between the rows and the version
        let items = self
            .help_items
            .iter()
            .map(|(l, en)| if l.is_empty() && !*en { None } else { Some(MenuItem { label: l.clone(), enabled: *en }) })
            .collect();
        self.rail_menu(mine, items, Id::unique("nav_help"), px(300.0), 12);
        self.help_menu_open = true;
    }

    /// A menu that opens beside the rail item that asked for it, its bottom
    /// level with the item's, never under the window's bottom edge.
    pub fn rail_menu(&mut self, owner: Id, items: Vec<Option<MenuItem>>, rail_item: Id, width: f32, max_rows: usize) {
        let Some(view) = self.kit.views.get(&Area::Content).copied() else { return };
        let rail = self.kit.controls.iter().find(|c| c.id == rail_item).map(|c| c.rect);
        let rail_bottom = rail.map(|r| r.max.y).unwrap_or(view.clip.max.y);
        let item_bottom = rail_bottom - view.origin.y;
        let rows = items.len().min(max_rows);
        let h = rows as f32 * px(34.0) + px(8.0);
        let vis = view.visible();
        let y = (vis.min.y + px(8.0)).max(item_bottom.min(vis.max.y - px(8.0)) - h - 1.0);
        let row = px(34.0);
        let state = kit::MenuState {
            owner,
            items,
            x: vis.min.x + px(8.0),
            y,
            w: width,
            h,
            row,
            rows,
            offset: 0,
            current: None,
            accent: T::AMBER,
            area: Area::Content,
        };
        let rect = Rect::from_min_max(view.to_screen(state.x, y), view.to_screen(state.x + width, y + h));
        self.kit.layers.retain(|l| !matches!(l.kind, LayerKind::Menu(_)));
        // the rail item is the opener: a second click on it closes the menu
        // and does not open it again (the layer rule's swallow)
        let opener = if rail_item == Id::NULL { None } else { Some(rail_item) };
        self.kit.push(Layer { tag: format!("menu{:?}", owner), opener, modal: false, kind: LayerKind::Menu(state), rect, area: Area::Content });
    }

    // ============================================================ bottom
    fn draw_bottom(&mut self, ui: &mut Ui, area: Rect) {
        let mut bui = ui.new_child(UiBuilder::new().max_rect(area));
        bui.set_clip_rect(area);
        let mut k = Kit::new(&mut bui, &mut self.kit, Area::Bottom, View { clip: area, origin: area.min });
        let w = area.width();
        let h = px(34.0);
        k.line(px(24.0), 0.0, w - px(24.0), 0.0, T::LINE);
        let text = if self.busy_text.is_empty() { &self.status_text } else { &self.busy_text };
        // stored English, drawn in the window's language
        let ready = t!("status.ready");
        let text = if text == "ready" { &ready } else { text };
        let col = if self.busy_text.is_empty() { T::DIM } else { T::AMBER };
        k.text(px(44.0), h / 2.0, &T::fit(text, T::mono(9.0, false), w - px(200.0)), col, 9.0, false, "w", None);
        let glyph = if self.log_open { "down" } else { "up" };
        let (hit, _) = k.link(w - px(44.0), h / 2.0, &t!("shell.log"), Link { glyph: Some(glyph), colour: T::DIM, hot: T::TEXT, anchor_e: true, ..Default::default() });
        if hit.clicked {
            self.toggle_log(None);
        }
    }

    // ============================================================ drawer
    fn draw_drawer(&mut self, ui: &mut Ui, area: Rect) {
        let ctx = ui.ctx().clone();
        let head = Rect::from_min_size(area.min, Vec2::new(area.width(), px(34.0).min(area.height())));
        let body = Rect::from_min_max(Pos2::new(area.min.x, head.max.y), area.max);
        let mut dui = ui.new_child(UiBuilder::new().max_rect(area));
        dui.set_clip_rect(area);
        dui.painter().rect_filled(area, 0.0, T::LOG_BG.c());
        let mut act: Option<&str> = None;
        {
            // the head drags the drawer taller or shorter; a double click
            // puts it back to its own size
            let drag = dui.interact(head, Id::unique("log-head"), Sense::click_and_drag());
            if drag.hovered() {
                ctx.set_cursor_icon(CursorIcon::ResizeVertical);
            }
            if drag.drag_started() {
                self.drag = Some((ctx.input(|i| i.pointer.interact_pos().map(|p| p.y)).unwrap_or(0.0), self.drawer_h));
            }
            if drag.dragged() {
                if let (Some((y0, h0)), Some(p)) = (self.drag, ctx.input(|i| i.pointer.interact_pos())) {
                    let h = (h0 + (y0 - p.y)).clamp(px(90.0), (self.root_h * 0.8).floor());
                    self.drawer_h = h;
                    self.drawer_to = h;
                    self.kit.motion.stop("drawer");
                }
            }
            if drag.drag_stopped() && self.drag.is_some() {
                self.drag = None;
                let total = self.root_h.max(1.0);
                let v = (self.drawer_h / total * 1000.0).round() / 1000.0;
                self.set_share(v);
            }
            if drag.double_clicked() {
                self.set_share(0.0);
            }
            let mut k = Kit::new(&mut dui, &mut self.kit, Area::LogHead, View { clip: head, origin: head.min });
            let w = head.width();
            let y = px(17.0);
            k.line(0.0, 0.0, w, 0.0, T::LINE);
            k.rect(w / 2.0 - px(20.0), px(5.0), w / 2.0 + px(20.0), px(7.0), Some(T::LINE), None);
            k.text(px(40.0), y, &t!("title.log"), T::DIM, 9.0, false, "w", None);
            let mut x = w - px(40.0);
            for (label, key, glyph) in [("close", "btn.close", "down"), ("pop out", "log.pop_out", "link"), ("open file", "log.open_file", "folder"), ("copy", "log.copy", "copy"), ("clear", "log.clear", "trash")] {
                let (hit, wid) = k.link(x, y, &t!(key), Link { glyph: Some(glyph), colour: T::DIM, anchor_e: true, ..Default::default() });
                if hit.clicked {
                    act = Some(label);
                }
                x -= wid + px(28.0);
            }
        }
        match act {
            Some("close") => self.toggle_log(Some(false)),
            Some("pop out") => self.log_popped = true,
            Some("open file") => {
                let p = dlss5_core::log::path();
                if !p.is_file() {
                    dlss5_core::log::write("log opened from the window", "");
                }
                let _ = std::process::Command::new("explorer").arg("/select,").arg(&p).spawn();
            }
            Some("copy") => {
                ctx.copy_text(self.log_text());
                self.status(&t!("status.log_clipboard"));
            }
            Some("clear") => self.log.clear(),
            _ => {}
        }
        if body.height() >= 1.0 {
            let mut lui = dui.new_child(UiBuilder::new().max_rect(body));
            lui.set_clip_rect(body);
            log_view(&mut lui, &self.log, px(40.0), px(4.0), "drawer");
        }
    }

    fn pop_log_window(&mut self, ctx: &egui::Context) {
        let lines = self.log.clone();
        let vid = egui::ViewportId::from_hash_of("log-window");
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("{TITLE} - {}", t!("title.log")))
            .with_inner_size(Vec2::new(px(900.0), px(600.0)));
        let closed = ctx.show_viewport_immediate(vid, builder, |ui, _class| {
            let r = ui.max_rect();
            ui.painter().rect_filled(r, 0.0, T::LOG_BG.c());
            log_view(ui, &lines, px(16.0), px(10.0), "popped");
            ui.ctx().input(|i| i.viewport().close_requested())
        });
        if closed {
            self.log_popped = false;
        }
    }

    // ============================================================ banner
    fn draw_banners(&mut self, ui: &mut Ui, area: Rect) {
        let mut bui = ui.new_child(UiBuilder::new().max_rect(area));
        bui.set_clip_rect(area);
        let mut clicked: Option<(String, Option<usize>)> = None;
        {
            let mut k = Kit::new(&mut bui, &mut self.kit, Area::Banner, View { clip: area, origin: area.min });
            let row = px(44.0);
            let w = area.width();
            for (i, b) in self.banners.iter().enumerate() {
                let y = i as f32 * row;
                let bg = mix(T::BG, b.colour, 0.10);
                k.rect(0.0, y, w, y + row, Some(bg), None);
                k.rect(0.0, y, px(3.0), y + row, Some(b.colour), None);
                k.text(px(44.0), y + row / 2.0, &b.text, T::TEXT, 9.0, false, "w", None);
                let mut x = w - px(44.0);
                let (hit, wid) = k.link(x, y + row / 2.0, "", Link { glyph: Some("close"), colour: T::DIM, anchor_e: true, key: Some(&b.key), ..Default::default() });
                if hit.clicked {
                    clicked = Some((b.key.clone(), None));
                }
                x -= wid + px(20.0);
                for (ai, a) in b.actions.iter().enumerate().rev() {
                    let bw = T::width(&a.label, T::mono(9.0, true)) + px(28.0);
                    let kind = if a.primary { BtnKind::Primary } else { BtnKind::Secondary };
                    let hit = k.button(x - bw, y + px(8.0), bw, &a.label, Btn { kind, accent: b.colour, h: Some(row - px(16.0)), size: 9.0, ..Default::default() });
                    if hit.clicked {
                        clicked = Some((b.key.clone(), Some(ai)));
                    }
                    x -= bw + px(10.0);
                }
            }
        }
        match clicked {
            Some((key, None)) => self.banners.retain(|b| b.key != key),
            Some((key, Some(a))) => self.events.push(Event::Banner { key, action: a }),
            None => {}
        }
    }

}

enum ToastSaid {
    Nothing,
    Gone,
    Close,
    Action(usize, String),
}

// ============================================================ toast
fn draw_toast(toast: &Option<ToastState>, kit: &mut Kit) -> ToastSaid {
    {
        let Some(ts) = toast else { return ToastSaid::Nothing };
        let (t, tag) = (ts.t.clone(), ts.tag.clone());
        let out = ts.closing.is_some();
        // wide enough for its buttons: two long labels ran past the card
        let bws: Vec<f32> = t.actions.iter().map(|a| T::width(&a.label, T::mono(10.0, true)) + px(32.0)).collect();
        let w = px(400.0).max(px(44.0) + bws.iter().sum::<f32>() + px(10.0) * bws.len().saturating_sub(1) as f32);
        let lines = 1.0 + if t.text.is_empty() { 0.0 } else { 1.0 };
        let h = px(28.0) * lines + px(34.0) + if t.actions.is_empty() { 0.0 } else { px(44.0) };
        let vis = kit.visible();
        let (bx, by) = (vis.max.x - w - px(28.0), vis.max.y - h - px(20.0));
        let shift = if out {
            match kit.st.motion.at(&format!("{tag}out")) {
                Some(k) if k < 1.0 || kit.st.motion.busy(&format!("{tag}out")) => (px(460.0) * k as f32).floor(),
                _ => {
                    kit.st.motion.forget(&format!("{tag}out"));
                    return ToastSaid::Gone;
                }
            }
        } else {
            let k = kit.st.motion.at(&tag).unwrap_or(1.0);
            ((w + px(60.0)) * (1.0 - k as f32)).floor()
        };
        let x = bx + shift;
        let y = by;
        let screen = Rect::from_min_max(kit.view.to_screen(x, y), kit.view.to_screen(x + w, y + h));
        kit.st.set_rect(&tag, screen);
        // the card is drawn over the page: its own layer, so egui's widgets
        // under it (a text box) do not take its clicks
        let layer = LayerId::new(Order::Foreground, Id::unique(("toast", tag.as_str())));
        let clip = kit.view.clip;
        let mut tui = kit.ui.new_child(UiBuilder::new().layer_id(layer).max_rect(clip));
        tui.set_clip_rect(clip);
        let mut k = Kit::new(&mut tui, kit.st, Area::Overlay, kit.view);
        k.ui.interact(screen, Id::unique(("toast-bg", tag.as_str())), Sense::click());
        k.rect(x, y, x + w, y + h, Some(T::SURF2), Some(T::LINE));
        k.rect(x, y, x + px(3.0), y + h, Some(t.accent), None);
        k.glyph(x + px(22.0), y + px(26.0), &t.glyph, t.accent, 11.0, "w");
        k.text(x + px(46.0), y + px(26.0), &T::fit(&t.title, T::mono(10.0, true), w - px(90.0)), T::TEXT, 10.0, true, "w", None);
        let (close, _) = k.link(x + w - px(16.0), y + px(24.0), "", Link { glyph: Some("close"), colour: T::DIM, anchor_e: true, key: Some("toast-close"), ..Default::default() });
        if !t.text.is_empty() {
            k.text(x + px(22.0), y + px(54.0), &T::fit(&t.text, T::mono(9.0, false), w - px(40.0)), T::MUTED, 9.0, false, "w", None);
        }
        let mut bx2 = x + px(22.0);
        let mut action = None;
        for (i, a) in t.actions.iter().enumerate() {
            let bw = bws[i];
            let kind = if a.primary { BtnKind::Primary } else { BtnKind::Secondary };
            if k.button(bx2, y + h - px(44.0), bw, &a.label, Btn { kind, accent: t.accent, h: Some(px(32.0)), size: 10.0, key: Some("toast"), ..Default::default() }).clicked {
                action = Some(i);
            }
            bx2 += bw + px(10.0);
        }
        k.st.views.remove(&Area::Overlay);
        if let (Some(i), false) = (action, out) {
            return ToastSaid::Action(i, t.title.clone());
        }
        if close.clicked && !out {
            return ToastSaid::Close;
        }
        ToastSaid::Nothing
    }
}

impl Shell {
    // ============================================================ dialogs
    fn finish_dialog(&mut self, a: Answer) {
        if let Some(d) = self.dialogs.pop() {
            match d.reply {
                Some(tx) => {
                    let _ = tx.send(a);
                }
                None => self.events.push(Event::Answer { token: d.token, answer: a }),
            }
        }
    }

    fn draw_dialog(&mut self, ui: &mut Ui, full: Rect) {
        if self.dialogs.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let layer = LayerId::new(Order::Foreground, Id::unique("dialog"));
        let mut dui = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(full));
        dui.set_clip_rect(full);
        // the dim over the whole window; a click on it is cancel
        dui.painter().rect_filled(full, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 140));
        let scrim = dui.interact(full, Id::unique("dialog-scrim"), Sense::click());
        let n = self.dialogs.len();
        let d = &mut self.dialogs[n - 1];
        let q = d.q.clone();
        let (rw, rh) = (full.width(), full.height());
        let mut w = px(560.0).min((rw * 0.9).floor());
        let f = T::mono(10.0, false);
        let tall = |w: f32| {
            let g = fonts::galley(&ctx, &q.text, f, Color32::WHITE, Some(w - px(64.0)));
            let lines = g.rows.len().max(1) as f32;
            px(74.0) + lines * fonts::tk_px(f).linespace + px(90.0) + if q.entry.is_some() { px(52.0) } else { 0.0 }
        };
        let mut h = tall(w);
        // #302: the card was cut to 85% of the window and a long text lost
        // its end in a small one: it grows wider first
        if h > (rh * 0.85).floor() {
            w = w.max(px(860.0).min((rw * 0.96).floor()));
            h = tall(w);
        }
        h = h.min(rh - px(16.0));
        let cx = full.min.x + ((rw - w) / 2.0).floor();
        let cy = full.min.y + ((rh - h) / 2.0).floor().max(0.0);
        let card = Rect::from_min_size(Pos2::new(cx, cy), Vec2::new(w, h));
        let card_resp = dui.interact(card, Id::unique("dialog-card"), Sense::click());
        let mut answer: Option<Answer> = None;
        let mut text = d.text.clone();
        let first = !d.focused_once;
        d.focused_once = true;
        let _opened = d.opened;
        {
            let mut k = Kit::new(&mut dui, &mut self.kit, Area::Dialog, View { clip: full, origin: card.min });
            k.rect(0.0, 0.0, w - 1.0, h - 1.0, Some(T::SURF2), Some(T::LINE));
            k.rect(0.0, 0.0, px(3.0), h, Some(q.accent), None);
            let mut x = px(32.0);
            if let Some(g) = &q.glyph {
                k.glyph(x, px(38.0), g, q.accent, 13.0, "w");
                x += px(28.0);
            }
            k.text(x, px(38.0), &q.title, T::TEXT, 12.0, true, "w", None);
            k.text_font(px(32.0), px(66.0), &q.text, T::MUTED.c(), f, "nw", Some(w - px(64.0)));
            if q.entry.is_some() {
                let fa = k.field(px(32.0), h - px(122.0), w - px(64.0), "", &mut text, kit::Fld { glyph: None, enter: true, down: Some(false), key: Some("dialog") });
                if first {
                    if let Some(id) = fa.edit_id {
                        ctx.memory_mut(|m| m.request_focus(id));
                        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
                        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
                        state.cursor.set_char_range(Some(all));
                        egui::TextEdit::store_state(&ctx, id, state);
                    }
                }
                if fa.entered {
                    let v = text.trim().to_string();
                    answer = Some(Answer::Text(if v.is_empty() { None } else { Some(v) }));
                }
            }
            let mut bx = w - px(32.0);
            let by = h - px(62.0);
            let ok_w = T::width(&q.ok, T::mono(11.0, true)) + px(44.0);
            bx -= ok_w;
            let kind = if q.danger { BtnKind::Danger } else { BtnKind::Primary };
            if k.button(bx, by, ok_w, &q.ok, Btn { kind, accent: q.accent, h: Some(px(40.0)), key: Some("dialog-ok"), ..Default::default() }).clicked {
                answer = Some(if q.entry.is_some() {
                    let v = text.trim().to_string();
                    Answer::Text(if v.is_empty() { None } else { Some(v) })
                } else {
                    Answer::Yes(true)
                });
            }
            if let Some(c) = &q.cancel {
                let cw = T::width(c, T::mono(11.0, false)) + px(44.0);
                if k.button(bx - cw - px(12.0), by, cw, c, Btn { h: Some(px(40.0)), key: Some("dialog-cancel"), ..Default::default() }).clicked {
                    answer = Some(if q.entry.is_some() { Answer::Text(None) } else { Answer::Yes(false) });
                }
            }
        }
        let _ = card_resp;
        if let Some(d) = self.dialogs.last_mut() {
            d.text = text;
        }
        if answer.is_none() && scrim.clicked() {
            answer = Some(if q.entry.is_some() { Answer::Text(None) } else { Answer::Yes(false) });
        }
        if answer.is_none() && q.entry.is_none() && ctx.input(|i| i.key_pressed(Key::Enter)) {
            answer = Some(Answer::Yes(true));
        }
        if let Some(a) = answer {
            self.finish_dialog(a);
            ctx.request_repaint();
        }
    }

    /// The window is closing: every question on screen is answered the way
    /// cancelling it answers it (a worker waiting on one must not hang), and
    /// the window's size and place are remembered.
    /// A dialog is up (checks read this).
    pub fn dialog_open(&self) -> bool {
        !self.dialogs.is_empty()
    }

    /// The title of the dialog on top.
    /// The text typed into the top dialog's box (the checks read it).
    pub fn dialog_text(&self) -> Option<String> {
        self.dialogs.last().map(|d| d.text.clone())
    }

    pub fn dialog_title(&self) -> Option<String> {
        self.dialogs.last().map(|d| d.q.title.clone())
    }

    pub fn closing(&mut self) {
        while let Some(d) = self.dialogs.last() {
            let a = if d.q.entry.is_some() { Answer::Text(None) } else { Answer::Yes(false) };
            self.finish_dialog(a);
        }
        self.remember_window();
        self.events.push(Event::Closing);
    }

    /// A minimised window says nothing about where it belongs, and a
    /// maximised one keeps the size it had before, for the day it is restored.
    pub fn remember_window(&mut self) {
        use dlss5_core::py::int::PyInt;
        use dlss5_core::py::json::{Dict, J};
        if !self.persist || self.minimized {
            return;
        }
        let was = dlss5_prefs::get("window", J::Null).unwrap_or(J::Null);
        let mut now = match &was {
            J::Dict(d) => d.clone(),
            _ => Dict::new(),
        };
        now.set(J::s("zoomed"), J::Bool(self.zoomed));
        if !self.zoomed {
            if let Some((w, h, x, y)) = self.geometry {
                for (k, v) in [("w", w), ("h", h), ("x", x), ("y", y)] {
                    now.set(J::s(k), J::Int(PyInt::from_i64(v)));
                }
            }
        }
        let now = J::Dict(now);
        if dlss5_core::py::json::dumps_compact_sorted(&now).ok() != dlss5_core::py::json::dumps_compact_sorted(&was).ok() {
            let _ = dlss5_prefs::set_("window", now);
        }
    }
}

impl Default for Shell {
    fn default() -> Self {
        Shell::new()
    }
}

impl Dialog {
    fn new(q: Question, reply: Option<Sender<Answer>>, token: u64) -> Dialog {
        let text = q.entry.clone().unwrap_or_default();
        Dialog { q, reply, token, text, opened: Instant::now(), focused_once: false }
    }
}

/// The log's lines in their colours, selectable, scrolled to the end as
/// lines arrive. Tk's Text had spacing1=2 and word wrap.
fn log_view(ui: &mut Ui, lines: &[(String, Tag)], padx: f32, pady: f32, salt: &str) {
    let f = T::mono(9.0, false);
    let ctx = ui.ctx().clone();
    let id = fonts::font_id(f);
    let adv = fonts::tk_px(f).adv - ctx.fonts_mut(|fo| fo.glyph_width(&id, 'M'));
    let ls = fonts::tk_px(f).linespace + 2.0;
    let mut job = LayoutJob::default();
    for (i, (t, tag)) in lines.iter().enumerate() {
        let s = if i + 1 < lines.len() { format!("{t}\n") } else { t.clone() };
        job.append(&s, 0.0, egui::TextFormat { font_id: id.clone(), color: tag.colour().c(), extra_letter_spacing: adv, line_height: Some(ls), ..Default::default() });
    }
    let r = ui.max_rect();
    let inner = Rect::from_min_max(Pos2::new(r.min.x + padx, r.min.y + pady), Pos2::new(r.max.x - padx, r.max.y - pady));
    job.wrap.max_width = inner.width().max(10.0);
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner));
    egui::ScrollArea::vertical()
        .id_salt(("log", salt))
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.add(egui::Label::new(job).selectable(true).wrap());
        });
}
