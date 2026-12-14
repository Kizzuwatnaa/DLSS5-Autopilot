//! The port of core/ui/gamepage.py: a game's page - its own art, one action
//! in focus, and what happened.
//!
//! The backdrop is the game's Steam hero, sharp at its own aspect, rendered
//! on a worker (art::find + imaging::backdrop); until it lands the page is
//! plain and fades up when it does. Settings open in place under the actions
//! (setpanel.rs), and the result of the last action - an install, a pass of
//! autopilot, a diagnosis - is a short block with its own buttons, the full
//! account being in the log.
//!
//! State is GameControl's (st.game) and, for what app.py's other mixins
//! answered (verdict_of, stale, watch_on, dlss_line, picture_items,
//! try_next, is_running), Ctl's (st.ctl). Every click posts its handler to
//! the controller thread (rt.game / rt.ctl / rt.run).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, OnceLock};

use dlss5_ctl::library::PictureAct;
use dlss5_i18n::{t, tn};
use dlss5_ctl::G;
use dlss5_ctl_game::{at, gj, items, pstr, truthy, Game, V};
use eframe::egui::{self, layers::ShapeIdx, Color32, CornerRadius, Id, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use serde_json::json;

use crate::art::{self, ArtGame};
use crate::imaging;
use crate::kit::{tk_rect, Btn, BtnKind, Hit, Kit, Link, Menu, MenuItem};
use crate::motion::mix;
use crate::rt::{Frame, Later, Pic, Rt, St, UiCmd};
use crate::setpanel;
use crate::shell::{Cmd, Page, Question};
use crate::theme::{self as T, px, Rgb};

/// app.report_bug(kind): the report dialog is the app's (winapp), not this
/// page's. The app sets it once; until then the buttons say so in the log.
pub type ReportBug = Arc<dyn Fn(&Rt, &str) + Send + Sync>;
static REPORT_BUG: OnceLock<ReportBug> = OnceLock::new();

pub fn set_report_bug(f: ReportBug) {
    let _ = REPORT_BUG.set(f);
}

fn report_bug(rt: &Rt, kind: &str) {
    match REPORT_BUG.get() {
        Some(f) => f(rt, kind),
        None => rt.sh.handle.write("report a bug: not wired in this window yet", crate::shell::Tag::Warn),
    }
}

/// What one draw needs: the kit, the state, the runtime and the shell's commands.
pub struct D<'a, 'k> {
    pub kit: &'a mut Kit<'k>,
    pub st: &'a mut St,
    pub rt: &'a Rt,
    pub cmds: &'a mut Vec<Cmd>,
}

struct Shot {
    key: String,
    buf: Option<Vec<u8>>,
    w: i32,
    h: i32,
    band: i32,
    logo: bool,
}

#[derive(Clone, Copy)]
struct Meta {
    frames: bool,
    band: f32,
    logo: bool,
    w: f32,
    h: f32,
}

struct Inner {
    settings_open: bool,
    steps_open: bool,
    fade_in: bool,
    meta: HashMap<String, Meta>,
    busy_art: HashSet<String>,
    tx: Sender<Shot>,
    rx: Receiver<Shot>,
    width: f32,
    settings_y: Option<f32>,
    others_y: Option<f32>,
    /// (from, to) of the scroll that brings the opened settings into view
    scroll_anim: Option<(f32, f32)>,
    toggle_now: bool,
    pic_menu: Option<(Id, Vec<PictureAct>, G)>,
    /// the 'settings code' menu: copy / paste
    code_menu: Option<Id>,
    /// the settings panel's top and bottom (page coordinates), as last drawn
    panel: Option<(f32, f32)>,
    /// layers open at the end of the last draw, and whether the press now
    /// down closed one (that click goes nowhere)
    layers_before: usize,
    press_closed_layer: bool,
}

pub struct GamePage {
    pub rt: Rt,
    frame: Frame,
    inner: Inner,
}

impl GamePage {
    pub fn new(rt: Rt) -> GamePage {
        let (tx, rx) = channel();
        GamePage {
            rt,
            frame: Frame::default(),
            inner: Inner {
                settings_open: false,
                steps_open: false,
                fade_in: true,
                meta: HashMap::new(),
                busy_art: HashSet::new(),
                tx,
                rx,
                width: 0.0,
                settings_y: None,
                others_y: None,
                scroll_anim: None,
                toggle_now: false,
                pic_menu: None,
                code_menu: None,
                panel: None,
                layers_before: 0,
                press_closed_layer: false,
            },
        }
    }
}

const SCROLL_KEY: &str = "game-settings-scroll";
const FADE_KEY: &str = "game-backdrop";

impl Page for GamePage {
    fn name(&self) -> &str {
        "game"
    }
    fn rail(&self) -> usize {
        0
    }
    fn draw(&mut self, kit: &mut Kit, cmds: &mut Vec<Cmd>, width: f32) -> f32 {
        let rt = self.rt.clone();
        for c in rt.inbox("game") {
            if c == UiCmd::OpenSettings {
                self.inner.settings_open = true;
            }
            // PaintProgress / Refresh: this page is drawn from state every
            // frame, so the percentage and the line under it are current.
        }
        let inner = &mut self.inner;
        inner.drain(&rt);
        // the scroll that brings the opened settings into view (motion "scroll", 320 ms)
        if let Some((from, to)) = inner.scroll_anim {
            match kit.st.motion.at(SCROLL_KEY) {
                Some(k) => {
                    cmds.push(Cmd::ScrollTo(from + (to - from) * k as f32));
                    if k >= 1.0 {
                        inner.scroll_anim = None;
                    } else {
                        kit.ctx().request_repaint();
                    }
                }
                None => inner.scroll_anim = None,
            }
        }
        self.frame.draw(&rt, kit, |kit, st| {
            let mut d = D { kit, st, rt: &rt, cmds };
            let h = inner.page(&mut d, width);
            inner.click_outside(kit);
            h
        })
    }
    fn back(&mut self) -> bool {
        if self.inner.settings_open {
            self.inner.settings_open = false;
            return true;
        }
        false
    }
    fn shown(&mut self) {
        self.inner.settings_open = false;
        self.inner.steps_open = false;
        self.inner.fade_in = true;
    }
}

// ------------------------------------------------------------ helpers

fn f(size: f32, bold: bool) -> T::Font {
    T::mono(size, bold)
}

fn w_of(s: &str, size: f32, bold: bool) -> f32 {
    T::width(s, f(size, bold))
}

fn join_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn art_game(g: &Game) -> ArtGame {
    ArtGame {
        name: g.name.py_str(),
        folder: g.folder.clone(),
        exe: g.exe.as_ref().map(PathBuf::from),
        source: dlss5_ctl::pstr(&g.source),
        kind: g.kind.as_str().unwrap_or("game").to_string(),
    }
}

/// The library's shared object for this game (Python's one object), else a new one.
pub(crate) fn shared(st: &St, g: &Game) -> G {
    crate::rt::shared_g(&st.ctl, &st.app, g)
}

/// community.route_name: the route dropdown's label up to " - ".
/// 3.0's readouts: what the probe saw in the last launch, its VRAM line,
/// the benchmark's frame rates (gamepage._cells30).
fn cells30(gc: &dlss5_ctl_game::GameControl) -> Vec<(String, String, Rgb, Option<Rgb>, String)> {
    let mut out = vec![];
    if let Some(pv) = gc.probe_view() {
        let st = pstr(&pv["state"]);
        let word = match st.as_str() {
            "drawing" => Some(("probe.drawing", T::OK)),
            "no-frames" => Some(("probe.no_frames", T::WARN)),
            "frames-no-feed" => Some(("probe.no_feed", T::AMBER)),
            "stalled" => Some(("probe.stalled", T::AMBER)),
            _ => None,
        };
        if let Some((k, col)) = word {
            out.push((t!("strip.in_game"), dlss5_i18n::t(k, &[]), col, None, String::new()));
        }
        let vram = pstr(&pv["vram"]);
        if !vram.is_empty() && !pv["vram"].is_null() {
            // 'VRAM: 6.8 of 8.0 GB budget' -> '6.8 / 8.0 GB'
            let nums: Vec<&str> = vram.split([' ', ':']).filter(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).collect();
            let val = if nums.len() >= 2 { format!("{} / {} GB", nums[0], nums[1]) } else { vram.clone() };
            out.push((t!("strip.vram"), val, if truthy(&pv["tight"]) { T::AMBER } else { T::TEXT }, None, String::new()));
        }
    }
    if let Some(b) = gc.bench_view() {
        match at(&b, "state").as_str() {
            Some("pending") => out.push((t!("strip.bench"), t!("bench.running"), T::AMBER, None, String::new())),
            Some("ok") if !b["on"].is_null() => {
                let r = |v: &V| format!("{:.0}", v.as_f64().unwrap_or(0.0));
                out.push((t!("strip.bench"), t!("bench.fps", on = r(&b["on"]), off = r(&b["off"])), T::TEXT, None, String::new()));
            }
            _ => {}
        }
    }
    out
}

/// A benchmark that ended without a result: what the probe (or the reader)
/// said, verbatim, when it can be run again (gamepage._bench_failed).
fn bench_failed(gc: &dlss5_ctl_game::GameControl) -> Option<String> {
    let b = gc.bench_view()?;
    let st = at(&b, "state").as_str().unwrap_or("");
    let why = pstr(&b["why"]);
    if !["failed", "lost", "bad", "stale", "other"].contains(&st) || why.is_empty() {
        return None;
    }
    gc.bench_offer().unwrap_or(false).then_some(why)
}

/// One box with one button and the sentence that says why (gamepage._offer_box).
#[allow(clippy::too_many_arguments)]
fn offer_box(d: &mut D, text: &str, label: &str, glyph: &str, pad: f32, y: f32, width: f32, accent: Rgb) -> (f32, bool) {
    offer_box_kind(d, text, label, glyph, pad, y, width, accent, BtnKind::Primary)
}

#[allow(clippy::too_many_arguments)]
fn offer_box_kind(d: &mut D, text: &str, label: &str, glyph: &str, pad: f32, y: f32, width: f32, accent: Rgb, kind: BtnKind) -> (f32, bool) {
    let w = (width - 2.0 * pad).min(px(980.0));
    let top = y;
    let under = Under::new(d.kit);
    let bw = w_of(label, 10.0, false) + px(60.0);
    let h = d.kit.button(pad + px(20.0), y + px(12.0), bw, label, Btn { glyph: Some(glyph), h: Some(px(38.0)), size: 10.0, accent, kind, ..Default::default() });
    let room = w - bw - px(60.0);
    let r = d.kit.text(pad + bw + px(40.0), y + px(12.0), &join_ws(text), T::TEXT, 9.0, false, "nw", Some(room));
    let y = (y + px(62.0)).max(r.max.y + px(14.0));
    under.set(d.kit, pad, top, pad + w, y, mix(T::BG, T::SURF, 0.9), mix(T::SURF, T::AMBER, 0.4), T::AMBER);
    (y + px(14.0), h.clicked)
}

fn route_name(route: &str) -> String {
    dlss5_dlss::community::route_name(route)
}

/// max(0, int(v)), 0 where int() would raise.
fn n_of(v: &V) -> i64 {
    let n = match v {
        V::Bool(b) => *b as i64,
        V::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|x| x.is_finite()).map(|x| x.trunc() as i64)).unwrap_or(0),
        V::String(s) => s.trim().replace('_', "").parse::<i64>().unwrap_or(0),
        _ => 0,
    };
    n.max(0)
}

/// float(v or 0), 0.0 where float() would raise.
fn float_of(v: &V) -> f64 {
    match v {
        V::Bool(b) => *b as i64 as f64,
        V::Number(n) => n.as_f64().unwrap_or(0.0),
        V::String(s) if !s.is_empty() => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// A Tk rectangle drawn later under what is drawn now (Tk's tag_lower):
/// three placeholders, filled in once the block's height is known.
struct Under(ShapeIdx, ShapeIdx, ShapeIdx);

impl Under {
    fn new(kit: &Kit) -> Under {
        let p = kit.painter();
        Under(p.add(Shape::Noop), p.add(Shape::Noop), p.add(Shape::Noop))
    }
    fn screen(kit: &Kit, x1: f32, y1: f32, x2: f32, y2: f32) -> Rect {
        let r = tk_rect(x1, y1, x2, y2);
        Rect::from_min_max(kit.view.to_screen(r.min.x, r.min.y), kit.view.to_screen(r.max.x, r.max.y))
    }
    /// the box (fill + an outline tinted by `tint`): no coloured bar beside
    /// it - the glyph in the box carries the colour
    #[allow(clippy::too_many_arguments)]
    fn set(&self, kit: &Kit, x1: f32, y1: f32, x2: f32, y2: f32, fill: Rgb, outline: Rgb, tint: Rgb) {
        let p = kit.painter();
        let r = Under::screen(kit, x1, y1, x2, y2);
        p.set(self.0, Shape::rect_filled(r, CornerRadius::ZERO, fill.c()));
        let r1 = Rect::from_min_max(r.min, r.max + Vec2::splat(1.0));
        let edge = if tint == outline { outline } else { mix(fill, tint, 0.35) };
        p.set(self.1, Shape::rect_stroke(r1, CornerRadius::ZERO, Stroke::new(1.0, edge.c()), StrokeKind::Inside));
        p.set(self.2, Shape::Noop);
    }
}

/// gamepage.headline: a note split into a few words to read first and the rest.
pub fn headline(text: &str) -> (String, String) {
    let t = join_ws(text);
    let chars: Vec<char> = t.chars().collect();
    for sep in [": ", " - "] {
        if let Some(bi) = t.find(sep) {
            let i = t[..bi].chars().count();
            if i > 0 && i <= 56 {
                let rest: String = chars[i + sep.chars().count()..].iter().collect();
                return (chars[..i].iter().collect(), rest);
            }
        }
    }
    if chars.len() <= 64 {
        return (t, String::new());
    }
    // t.rfind(" ", 0, 56)
    let cut = chars[..56].iter().rposition(|c| *c == ' ').filter(|c| *c > 20).unwrap_or(56);
    let head: String = chars[..cut].iter().collect();
    let rest: String = chars[cut..].iter().collect();
    (head + "\u{2026}", rest.trim().to_string())
}

/// sessioncard.build(result, entry, measured, running)
fn card_build(result: &V, entry: &V, measured: &V, running: &str) -> Option<V> {
    dlss5_sessioncard::build(result, entry, measured, &json!(running)).ok().flatten()
}

/// The controller's action names; each is drawn as busy.<name> in the
/// window's language.
const BUSY_ACTIONS: &[&str] = &[
    "installing", "autopilot", "stopping", "diagnosing", "uninstalling", "preview", "checking", "dlss", "remix",
];

/// The action row: buttons left to right, the next row when one does not fit.
struct Row {
    x: f32,
    y: f32,
    pad: f32,
    width: f32,
    h: f32,
    accent: Rgb,
}

impl Row {
    #[allow(clippy::too_many_arguments)]
    fn btn(&mut self, kit: &mut Kit, label: &str, glyph: &str, primary: bool, w: Option<f32>, enabled: bool, tip: &str) -> Hit {
        let w = w.unwrap_or_else(|| w_of(label, 11.0, primary) + px(70.0));
        // no room on this row: the next button goes under it (uninstall hung
        // off the right edge at 250% scaling, and there is no sideways scroll)
        if self.x > self.pad && self.x + w > self.width - self.pad {
            self.x = self.pad;
            self.y += self.h + px(12.0);
        }
        let kind = if primary { BtnKind::Primary } else { BtnKind::Secondary };
        let hit = kit.button(self.x, self.y, w, label, Btn { glyph: Some(glyph), kind, accent: self.accent, h: Some(self.h), enabled, tip, ..Default::default() });
        self.x += w + px(12.0);
        hit
    }
}

// ------------------------------------------------------------ the page

impl Inner {
    fn key(folder: &str, width: f32) -> String {
        format!("backdrop:{folder}|{}", width as i64)
    }

    fn keep_only(&mut self, rt: &Rt, key: &str) {
        self.meta.retain(|k, _| k == key);
        rt.sh.pics.lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| !k.starts_with("backdrop:") || k == key);
    }

    /// What the workers sent: a backdrop for the game on screen is kept.
    fn drain(&mut self, rt: &Rt) {
        while let Ok(s) = self.rx.try_recv() {
            self.busy_art.remove(&s.key);
            let current = match rt.try_st() {
                Some(st) => st.game.game.as_ref().map(|g| Inner::key(&g.folder, if self.width > 0.0 { self.width } else { s.w as f32 })) == Some(s.key.clone()),
                // a handler holds the state: keep it, the next draw decides
                None => true,
            };
            if !current {
                continue; // the person moved on (another game, another width) before it landed
            }
            self.keep_only(rt, &s.key);
            let frames = s.buf.is_some();
            let (rgb, w, h) = match s.buf {
                Some(b) => (b, s.w.max(1) as usize, s.h.max(1) as usize),
                // a marker: the controller's drop_backdrops removes it with
                // the rest when the pictures change, and the page renders again
                None => (vec![0, 0, 0], 1, 1),
            };
            rt.sh.pics.lock().unwrap_or_else(|e| e.into_inner()).insert(s.key.clone(), Pic { rgb: Arc::new(rgb), w, h, tex: None });
            self.meta.insert(s.key, Meta { frames, band: s.band as f32, logo: s.logo, w: s.w as f32, h: s.h as f32 });
            self.fade_in = true;
        }
    }

    /// (frames drawn, band height, logo drawn) or None while it renders.
    fn backdrop(&mut self, rt: &Rt, ctx: &egui::Context, g: &Game, width: f32, view_h: f32) -> Option<Meta> {
        let key = Inner::key(&g.folder, width);
        if let Some(m) = self.meta.get(&key).copied() {
            if rt.sh.pics.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&key) {
                return Some(m);
            }
            self.meta.remove(&key); // new pictures for this game (drop_backdrops)
        }
        // only the page on screen keeps its pictures: every game visited and
        // every width the window was dragged through kept a full set
        self.keep_only(rt, &key);
        if self.busy_art.contains(&key) {
            return None;
        }
        self.busy_art.insert(key.clone());
        let h = px(900.0).max(view_h) as i32;
        let wi = width as i32;
        // the band leaves the actions on screen: at most 40% of the view
        imaging::HERO_MAX.store((view_h * 0.40) as i32, std::sync::atomic::Ordering::Relaxed);
        let pad = px(44.0) as i32;
        let ag = art_game(g);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let (p200, p480, p170, p260) = (px(200.0) as i32, px(480.0) as i32, px(170.0) as i32, px(260.0) as i32);
        let (p76, p24) = (px(76.0) as i32, px(24.0) as i32);
        let _ = std::thread::Builder::new().name("dlss5-backdrop".into()).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let a = art::find(&ag);
                if let Some(hero) = &a.hero {
                    let mut band_guess = (wi as i64 * 620 / 1920) as i32;
                    let cap = imaging::HERO_MAX.load(std::sync::atomic::Ordering::Relaxed);
                    if cap > 0 {
                        band_guess = band_guess.min(cap);
                    }
                    // the logo sits under the back button, however short the band is
                    let (ly, lh) = if cap > 0 {
                        let top = (band_guess - p200).max(p76);
                        (top, p170.min(band_guess - top - p24).max(p24))
                    } else {
                        (band_guess - p200, p170)
                    };
                    imaging::backdrop(Some(hero), a.blur.as_deref(), a.logo.as_deref(), wi, h, T::BG,
                                      Some((pad, ly, p480, lh)), 0.62)
                } else if let Some(logo) = &a.logo {
                    // a logo chosen (or found) for a game with no background
                    // was never drawn (#18): it goes on the plain page
                    let band = p260.max((wi as f64 * 0.2) as i32);
                    let (b, _band, l) = imaging::backdrop(None, None, Some(logo), wi, h, T::BG,
                                                          Some((pad, band - p200, p480, p170)), 0.62);
                    (b, band, l)
                } else {
                    (None, 0, false)
                }
            }));
            let (buf, band, logo) = r.unwrap_or((None, 0, false));
            let _ = tx.send(Shot { key, buf, w: wi, h, band, logo });
            ctx.request_repaint();
        });
        None
    }

    fn page(&mut self, d: &mut D, width: f32) -> f32 {
        self.width = width;
        let Some(g) = d.st.game.game.clone() else { return 0.0 };
        let pad = px(44.0);
        let ctx = d.kit.ctx();
        let view_h = d.kit.visible().height();
        let bd = self.backdrop(d.rt, &ctx, &g, width, view_h);
        let band;
        let mut logo = false;
        // peek, not find: find walks Steam's libraries and reads the cover
        let accent = art::peek(&art_game(&g)).and_then(|a| a.accent).unwrap_or(T::AMBER);
        let key = Inner::key(&g.folder, width);
        match bd {
            Some(m) if m.frames => {
                band = m.band;
                logo = m.logo;
                if self.fade_in {
                    self.fade_in = false;
                    d.kit.st.motion.run(FADE_KEY, 420);
                }
                // three steps of the fade are enough to read as one
                let k = d.kit.st.motion.at(FADE_KEY).unwrap_or(1.0);
                let b = [0.3, 0.7, 1.0][((k * 3.0) as usize).min(2)];
                if k < 1.0 {
                    ctx.request_repaint();
                }
                if let Some((tex, _, _)) = d.rt.pic(&ctx, &key) {
                    let r = Under::screen(d.kit, 0.0, 0.0, m.w, m.h);
                    let tint = Color32::from_gray((b * 255.0f64).round() as u8);
                    d.kit.painter().image(tex, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
                }
            }
            _ => band = px(260.0).max((width as f64 * 0.2) as i64 as f32),
        }
        // a real button, readable over any art
        let back_label = t!("btn.back_games");
        let back_tip = t!("tip.back_games");
        // measured: "games" is 5 columns in English and longer in the others
        let back_w = px(128.0).max(w_of(&back_label, 10.0, false) + px(66.0));
        let back = d.kit.button(pad, px(22.0), back_w, &back_label, Btn {
            glyph: Some("back"), h: Some(px(38.0)), size: 10.0, tip: &back_tip, nav: true, ..Default::default()
        });
        if back.clicked {
            d.cmds.push(Cmd::Home);
        }
        // the pictures are the game's own business: opposite the back button
        let pic_label = t!("btn.change_picture");
        let pic_tip = t!("tip.change_picture");
        let pw = w_of(&pic_label, 10.0, false) + px(66.0);
        if let Some((owner, acts, sg)) = &self.pic_menu {
            if let Some(i) = d.kit.st.take_pick(*owner) {
                if let Some(act) = acts.get(i).copied() {
                    let sg = sg.clone();
                    d.rt.ctl(move |c, v, _b| c.picture_pick(v, &sg, act));
                }
            }
        }
        // opposite the back button while both fit on the row; under it when
        // they would overlap (a narrow window at 350%)
        let (px_, py_) = if width - pad - pw >= pad + back_w + px(12.0) { (width - pad - pw, px(22.0)) } else { (pad, px(22.0) + px(38.0) + px(10.0)) };
        let pic = d.kit.button(px_, py_, pw, &pic_label, Btn {
            glyph: Some("camera"), h: Some(px(38.0)), size: 10.0, tip: &pic_tip, ..Default::default()
        });
        if pic.clicked {
            let sg = shared(d.st, &g);
            if let (Ok(list), Some(owner)) = (d.st.ctl.picture_items(d.rt.backend(), &sg), pic.id) {
                let labels = list.iter().map(|(l, _)| MenuItem::new(l.clone())).collect();
                d.kit.menu(owner, (width - pad - px(300.0)).max(0.0), py_ + px(44.0), labels,
                           Menu { opener: Some(owner), width: Some(px(300.0)), ..Default::default() });
                self.pic_menu = Some((owner, list.into_iter().map(|x| x.1).collect(), sg));
            }
        }
        // the name, unless the art carries the game's own logo
        if !logo {
            let tf = f(if width > px(900.0) { 30.0 } else { 22.0 }, true);
            // the person's own name for it (library rename)
            let shown = d.st.ctl.shown_name(d.rt.backend(), &shared(d.st, &g));
            d.kit.text_font(pad, band - px(70.0), &T::fit(&shown, tf, width - 2.0 * pad), T::TEXT.c(), tf, "w", None);
        }
        // the readout strip: api, route (in the cover's colour), driver, last run, others
        let mut y = self.strip(d, &g, pad, band + px(8.0), width, accent);
        y = self.community(d, pad, y, width, accent);
        let installed = g.installed().unwrap_or(false);
        y = self.status(d, &g, installed, pad, y, width);
        y = self.fix_offers(d, pad, y, width, accent);
        y = self.actions(d, &g, installed, pad, y, width, accent);
        let card = self.card(d, &g);
        let running = card.as_ref().is_some_and(|c| at(c, "state") == "running");
        y = self.features(d, &g, installed, running, pad, y, width, accent);
        if self.toggle_now {
            self.toggle_now = false;
            self.toggle_settings(d);
        }
        if self.settings_open {
            let (ny, close) = setpanel::draw(d, pad, y + px(10.0), width - 2.0 * pad, accent);
            self.panel = Some((y + px(10.0), ny));
            y = ny;
            if close {
                self.toggle_settings(d);
            }
        }
        y += px(16.0);
        let in_card = card.as_ref().is_some_and(|c| at(c, "state") == "failed" && truthy(at(c, "next"))) && !d.st.game.busy && installed;
        if !in_card {
            y = self.offer(d, &g, installed, pad, y, width, accent);
        }
        y = self.result(d, &g, installed, card.as_ref(), pad, y, width, accent);
        y = self.others(d, &g, pad, y + px(10.0), width, accent);
        y + px(60.0)
    }

    /// The settings close on a click outside them that lands on nothing
    /// (small conveniences: every panel closes on a click outside, on Esc and
    /// on a second click of the control that opened it).
    fn click_outside(&mut self, kit: &mut Kit) {
        let (pressed, clicked, pos) = kit.ctx().input(|i| (i.pointer.primary_pressed(), i.pointer.primary_clicked(), i.pointer.interact_pos()));
        if pressed {
            self.press_closed_layer = self.layers_before > 0;
        }
        if clicked && self.settings_open && !self.press_closed_layer && kit.st.layers.is_empty() {
            if let (Some(p), Some((top, bottom))) = (pos, self.panel) {
                let on_control = kit.st.controls.iter().any(|c| c.rect.contains(p));
                let a = kit.view.from_screen(p);
                if kit.view.clip.contains(p) && !on_control && (a.y < top || a.y > bottom) {
                    self.settings_open = false;
                }
            }
        }
        self.layers_before = kit.st.layers.len();
    }

    fn toggle_settings(&mut self, d: &mut D) {
        self.settings_open = !self.settings_open;
        if self.settings_open {
            if let Some(sy) = self.settings_y {
                let target = (sy - px(120.0)).max(0.0);
                let start = d.kit.visible().min.y;
                self.scroll_anim = Some((start, target));
                d.kit.st.motion.run(SCROLL_KEY, 320);
                d.kit.ctx().request_repaint();
            }
        }
    }

    // ------------------------------------------------------------ parts
    #[allow(clippy::too_many_arguments)]
    fn status(&mut self, d: &mut D, g: &Game, installed: bool, pad: f32, y: f32, width: f32) -> f32 {
        let mut y = y;
        let mut lines: Vec<(Rgb, String)> = vec![];
        let gc = &d.st.game;
        let entry = gc.entry.as_ref();
        if gc.entering {
            lines.push((T::DIM, "reading the game...".into()));
        } else {
            let ok = entry.and_then(|e| e.ok.as_ref());
            if let Some(V::Array(a)) = ok {
                if a.len() == 2 && !truthy(&a[0]) {
                    lines.push((T::WARN, pstr(&a[1])));
                }
            }
            let sg = shared(d.st, g);
            let v = d.st.ctl.verdict_of(&sg);
            let n_stale = dlss5_ctl::dget(&d.st.ctl.lib.stale, &g.install_dir()).cloned().unwrap_or(dlss5_ctl::ji(0));
            let gc = &d.st.game;
            if n_stale.truthy() {
                // not "a newer build": a part can need installing again while
                // its version number has not moved at all (#196, #364, #325)
                let n = n_stale.to_int().ok().and_then(|i| i.to_i64()).unwrap_or(0);
                lines.push((T::AMBER, tn!("page.parts_stale", n)));
            } else if v.is_some() || installed {
                // the strip says it
            } else if let Some(v) = v {
                let okv = dlss5_ctl::truthy(dlss5_ctl::dget(&v, "ok"));
                let said = match dlss5_ctl::dget(&v, "said") {
                    Some(s) => dlss5_ctl::pstr(s),
                    None => "needs a look".into(),
                };
                let fps = dlss5_ctl::dget(&v, "fps").filter(|x| x.truthy());
                let mut t = format!("last run: {}", if okv { "working".to_string() } else { said });
                if let (true, Some(fps)) = (okv, fps) {
                    t += &format!("  \u{b7}  {} fps", dlss5_ctl::pstr(fps));
                }
                lines.push((if okv { T::OK } else { T::WARN }, t));
            } else if installed {
                lines.push((T::MUTED, "installed".into()));
            } else if let Some(s) = gc.entry.as_ref().and_then(|e| e.stopped.clone()).filter(|s| !s.is_empty()) {
                // the failed first install, taken back out: its reason
                lines.push((T::WARN, format!("the last install was taken back out: {s}")));
            }
        }
        let fm = f(10.0, false);
        for (colour, text) in lines {
            let dot = colour == T::OK || colour == T::WARN || colour == T::AMBER;
            let mut x = pad;
            if dot {
                // square markers: the terminal's sharp corners
                d.kit.rect(pad, y - px(3.0), pad + px(7.0), y + px(4.0), Some(colour), None);
                x = pad + px(18.0);
            }
            // up to two lines, then an ellipsis: the full text is in the log
            let room = width - x - pad;
            let (mut first, mut second) = (String::new(), String::new());
            for wd in text.split_whitespace() {
                let cand = format!("{first} {wd}").trim().to_string();
                if second.is_empty() && T::width(&cand, fm) <= room {
                    first = cand;
                } else {
                    second = format!("{second} {wd}").trim().to_string();
                }
            }
            d.kit.text(x, y, &first, colour, 10.0, false, "w", None);
            if !second.is_empty() {
                y += px(22.0);
                d.kit.text(x, y, &T::fit(&second, fm, room), colour, 10.0, false, "w", None);
            }
            y += px(28.0);
        }
        let notes = d.st.game.notes.clone();
        if !d.st.game.entering {
            for (kind, text) in notes.iter().take(3) {
                y = self.callout(d, kind, text, pad, y, width);
            }
        }
        if notes.len() > 3 {
            let (h, _) = d.kit.link(pad, y, &format!("{} more notes in the log", notes.len() - 3), Link { colour: T::DIM, ..Default::default() });
            if h.clicked {
                d.cmds.push(Cmd::ToggleLog(Some(true)));
            }
            y += px(26.0);
        }
        y + px(14.0)
    }

    fn callout(&mut self, d: &mut D, kind: &str, text: &str, pad: f32, y: f32, width: f32) -> f32 {
        let colour = match kind {
            "bad" => T::WARN,
            "driver" | "warn" => T::AMBER,
            _ => T::MUTED,
        };
        let glyph = if matches!(kind, "bad" | "driver" | "warn") { "warn" } else { "info" };
        let (head, rest) = headline(text);
        let w = (width - 2.0 * pad).min(px(980.0));
        let h = px(40.0);
        // the glyph carries the colour; no bar beside the note
        d.kit.rect(pad, y - px(4.0), pad + w, y + h - px(4.0), Some(T::SURF), Some(mix(T::SURF, colour, 0.28)));
        let cy = y + h / 2.0 - px(4.0);
        d.kit.glyph(pad + px(22.0), cy, glyph, colour, 11.0, "center");
        let hf = f(10.0, true);
        let mut x = pad + px(42.0);
        let more_w = px(70.0);
        let head_fit = T::fit(&head, hf, w - (x - pad) - more_w - px(20.0));
        d.kit.text_font(x, cy, &head_fit, T::TEXT.c(), hf, "w", None);
        x += T::width(&head_fit, hf) + px(14.0);
        let room = pad + w - more_w - px(12.0) - x;
        let shown = if !rest.is_empty() && room > px(80.0) { T::fit(&rest, f(9.0, false), room) } else { String::new() };
        if !shown.is_empty() {
            d.kit.text(x, cy, &shown, T::MUTED, 9.0, false, "w", None);
        }
        if shown != rest || head_fit != head {
            let (hit, _) = d.kit.link(pad + w - px(14.0), cy, "more", Link { colour: T::DIM, anchor_e: true, size: 9.0, ..Default::default() });
            if hit.clicked {
                d.cmds.push(Cmd::Ask(Question::info(&head, &join_ws(text)), d.rt.sh.id()));
            }
        }
        y + h + px(8.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn actions(&mut self, d: &mut D, g: &Game, installed: bool, pad: f32, y: f32, width: f32, accent: Rgb) -> f32 {
        let h = px(48.0);
        let mut row = Row { x: pad, y, pad, width, h, accent };
        let gc = &d.st.game;
        let busy_label = BUSY_ACTIONS.iter().find(|k| **k == gc.action).map(|k| dlss5_i18n::t(&format!("busy.{k}"), &[]));
        let job = gc.job_game.clone();
        if let (true, Some(label), Some(job)) = (gc.busy, busy_label.as_deref(), job.as_ref()) {
            if job.id != g.id {
                // the job belongs to another game (an autopilot pass waiting
                // for it to close, say): this page says so and leads back
                let label = format!("{label}: {}", job.name.py_str());
                let bw = px(560.0).min(w_of(&label, 11.0, false) + px(70.0));
                let shown = T::fit(&label, f(11.0, false), bw - px(70.0));
                let is_auto = gc.action == "autopilot";
                if row.btn(d.kit, &shown, "back", false, Some(bw), true, &t!("tip.open_that_game")).clicked {
                    let job = job.clone();
                    d.rt.run(move |st, _sh| {
                        let sg = shared(st, &job);
                        st.app.later.push(Later::OpenGame(sg));
                    });
                }
                if is_auto && row.btn(d.kit, &t!("btn.stop"), "close", false, None, true, "").clicked {
                    d.rt.game(|g, v| {
                        g.stop_autopilot(v);
                        Ok(())
                    });
                }
                return row.y + h + px(24.0);
            }
        }
        if let (true, Some(base)) = (gc.busy, busy_label.as_deref()) {
            let prog = gc.progress.clone();
            let mut label = base.to_string();
            if let Some((p, _)) = &prog {
                label = format!("{label}  \u{b7}  {}%", pstr(p));
            }
            let is_auto = gc.action == "autopilot";
            let w = px(360.0);
            if row.x > row.pad && row.x + w > row.width - row.pad {
                row.x = row.pad;
                row.y += h + px(12.0);
            }
            let progress = prog.as_ref().map(|(p, _)| (float_of(p) / 100.0) as f32);
            d.kit.button(row.x, row.y, w, &label, Btn { glyph: Some("refresh"), kind: BtnKind::Primary, accent, h: Some(h), progress, ..Default::default() });
            row.x += w + px(12.0);
            if is_auto && row.btn(d.kit, &t!("btn.stop"), "close", false, None, true, "").clicked {
                d.rt.game(|g, v| {
                    g.stop_autopilot(v);
                    Ok(())
                });
            }
            if let Some((_, m)) = &prog {
                // drawn even while empty, so the next progress lands in place
                let m = if truthy(m) { pstr(m) } else { String::new() };
                d.kit.text(pad, row.y + h + px(18.0), &T::fit(&m, f(9.0, false), width - 2.0 * pad), T::DIM, 9.0, false, "w", None);
                return row.y + h + px(40.0);
            }
            return row.y + h + px(24.0);
        }
        let entering = gc.entering || gc.support.is_none();
        let ok = match gc.entry.as_ref().and_then(|e| e.ok.as_ref()) {
            Some(V::Array(a)) if !a.is_empty() => truthy(&a[0]),
            _ => true,
        };
        let n_stale = dlss5_ctl::dget(&d.st.ctl.lib.stale, &g.install_dir()).cloned().unwrap_or(dlss5_ctl::ji(0));
        let launching = gc.launching;
        let busy = gc.busy;
        let play_tip = &t!("tip.play");
        let work_tip = &t!("tip.did_it_work");
        let install = |d: &mut D| d.rt.game(|g, v| g.install(v));
        let play = |d: &mut D| d.rt.game(|g, v| g.start_game(v));
        let check = |d: &mut D| d.rt.game(|g, v| {
            g.diagnose(v);
            Ok(())
        });
        if g.kind.as_str() == Some("video") {
            if installed {
                if row.btn(d.kit, &t!("btn.open_player"), "play", true, None, true, "").clicked {
                    let dir = g.install_dir();
                    d.rt.ctl(move |_c, v, b| {
                        if let Err(e) = b.video_launch(&dir, None) {
                            v.error("the player", &format!("could not start the player:\n{}", e.msg));
                        }
                        Ok(())
                    });
                }
                if row.btn(d.kit, &t!("btn.install_again"), "download", false, None, !entering, "").clicked {
                    install(d);
                }
            } else if row.btn(d.kit, &t!("btn.install"), "download", true, None, !entering, "").clicked {
                install(d);
            }
        } else if installed && n_stale.truthy() {
            // an installed game with newer parts is still installed: the
            // update leads, and play and the check stay beside it
            let label = t!("btn.update_n", n = dlss5_ctl::pstr(&n_stale));
            if row.btn(d.kit, &label, "download", true, None, !entering && ok, &t!("tip.update")).clicked {
                install(d);
            }
            if row.btn(d.kit, &t!("btn.play"), "play", false, None, !launching, play_tip).clicked {
                play(d);
            }
            if row.btn(d.kit, &t!("btn.did_it_work"), "check", false, None, true, work_tip).clicked {
                check(d);
            }
        } else if installed {
            if row.btn(d.kit, &t!("btn.play"), "play", true, None, !launching, play_tip).clicked {
                play(d);
            }
            if row.btn(d.kit, &t!("btn.did_it_work"), "check", false, None, true, work_tip).clicked {
                check(d);
            }
            if row.btn(d.kit, &t!("btn.install_again"), "download", false, None, !entering && ok, "").clicked {
                install(d);
            }
        } else {
            if row.btn(d.kit, &t!("btn.install"), "download", true, None, !entering && ok, "").clicked {
                install(d);
            }
            if row.btn(d.kit, &t!("btn.autopilot"), "pilot", false, None, !entering && ok, &t!("tip.autopilot")).clicked {
                d.rt.game(|g, v| g.autopilot(v, None, true));
            }
        }
        // where the settings open from: the scroll that brings them into view starts here
        let s = row.btn(d.kit, &t!("btn.settings"), "gear", false, None, !entering, "");
        self.settings_y = Some(s.rect.min.y);
        if s.clicked {
            self.toggle_now = true;
        }
        // the way out, next to the way in (#259)
        if installed && row.btn(d.kit, &t!("btn.uninstall"), "trash", false, None, !busy, &t!("tip.uninstall")).clicked {
            d.rt.game(|g, v| g.uninstall(v));
        }
        row.y + h + px(24.0)
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn features(&mut self, d: &mut D, g: &Game, installed: bool, running: bool, pad: f32, y: f32, width: f32, accent: Rgb) -> f32 {
        #[derive(Clone, Copy)]
        enum Act {
            Compare,
            Preview,
            Folder,
            Dlss,
            Bench,
            BenchCancel,
            Card,
            Clip,
            Code,
        }
        let mut y = y;
        let mut x = pad;
        let mut items: Vec<(&str, String, Rgb, Option<Act>)> = vec![];
        // what the watcher really does for this game: only installed games
        // are watched, and only while watching is on
        if installed {
            let watching = d.st.ctl.watch_on(d.rt.backend());
            items.push(("eye", if watching { "watching this game" } else { "watch off" }.into(), if watching { T::OK } else { T::DIM }, None));
            // the working answer's row has it while that row is on screen
            if running || !d.st.game.compare_in_result().unwrap_or(false) {
                items.push(("compare", t!("btn.before_after"), T::MUTED, Some(Act::Compare)));
            }
        }
        // 3.0: the probe's benchmark, the share card, the clip, the settings code
        let video = dlss5_core::py::json::to_serde(&g.kind).as_str() == Some("video");
        let gc = &d.st.game;
        match gc.bench_view() {
            Some(b) if at(&b, "state").as_str() == Some("pending") => items.push(("close", t!("btn.bench_cancel"), T::AMBER, Some(Act::BenchCancel))),
            _ if bench_failed(gc).is_some() => {}  // the box under the strip has it
            _ if gc.bench_offer().unwrap_or(false) => items.push(("chip", t!("btn.bench"), accent, Some(Act::Bench))),
            _ => {}
        }
        if installed && !video {
            items.push(("camera", t!("btn.share_card"), T::MUTED, Some(Act::Card)));
        }
        if gc.clip_offer(running) {
            items.push(("video", t!("btn.record_clip"), accent, Some(Act::Clip)));
        }
        if gc.support.is_some() && !video {
            items.push(("copy", t!("btn.settings_code"), T::MUTED, Some(Act::Code)));
        }
        items.push(("info", t!("btn.what_will_happen"), T::MUTED, Some(Act::Preview)));
        items.push(("folder", t!("btn.open_folder"), T::MUTED, Some(Act::Folder)));
        if let Some(owner) = self.code_menu {
            if let Some(i) = d.kit.st.take_pick(owner) {
                if i == 0 {
                    d.rt.game(|g, v| {
                        g.copy_code(v);
                        Ok(())
                    });
                } else {
                    d.rt.game(|g, v| g.paste_code(v, None));
                }
                self.code_menu = None;
            }
        }
        // the game ships an older DLSS than NVIDIA's newest (the dlss page's last scan)
        let sg = shared(d.st, g);
        let dl = d.st.ctl.dlss_line(d.rt.backend(), &sg).unwrap_or_default();
        if !dl.is_empty() {
            let quiet = d.st.ctl.dlss_line_quiet(d.rt.backend(), &sg).unwrap_or(false); // an anti-cheat game: shown, not suggested
            items.insert(0, ("download", format!("{dl}  update"), if quiet { T::MUTED } else { accent }, Some(Act::Dlss)));
        }
        let right = width - pad;
        for (glyph, label, colour, act) in items {
            let wanted = px(22.0) + w_of(&label, 9.0, false);
            if x > pad && x + wanted > right {
                x = pad;
                y += px(30.0); // no room on this row: the rest go under it
            }
            let wid = match act {
                Some(act) => {
                    let (h, wid) = d.kit.link(x, y, &label, Link { glyph: Some(glyph), colour, hot: T::TEXT, ..Default::default() });
                    if h.clicked {
                        match act {
                            Act::Bench => d.rt.game(|g, v| g.run_benchmark(v)),
                            Act::BenchCancel => d.rt.game(|g, v| {
                                g.cancel_benchmark(v);
                                Ok(())
                            }),
                            Act::Card => d.rt.game(|g, v| {
                                g.make_card(v);
                                Ok(())
                            }),
                            Act::Clip => d.rt.game(|g, v| {
                                g.record_clip(v);
                                Ok(())
                            }),
                            Act::Code => {
                                if let Some(owner) = h.id {
                                    let labels = vec![MenuItem::new(t!("btn.copy_code")), MenuItem::new(t!("btn.paste_code"))];
                                    d.kit.menu(owner, x.max(0.0), y + px(16.0), labels,
                                               Menu { opener: Some(owner), width: Some(px(260.0)), ..Default::default() });
                                    self.code_menu = Some(owner);
                                }
                            }
                            Act::Compare => d.rt.game(|g, v| {
                                g.compare(v);
                                Ok(())
                            }),
                            Act::Preview => d.rt.game(|g, v| g.preview(v)),
                            Act::Folder => d.rt.game(|g, v| g.open_folder(v)),
                            Act::Dlss => {
                                let sg = sg.clone();
                                d.rt.ctl(move |c, v, b| c.dlss_update_from_game(v, b, &sg));
                            }
                        }
                    }
                    wid
                }
                None => {
                    d.kit.glyph(x, y, glyph, colour, 11.0, "w");
                    d.kit.text(x + px(22.0), y, &label, colour, 9.0, false, "w", None);
                    wanted
                }
            };
            x += wid + px(30.0);
        }
        y + px(34.0)
    }

    /// One line of an answer, over as many rows as it needs.
    fn wrapped(d: &mut D, text: &str, x: f32, y: f32, room: f32, colour: Rgb) -> f32 {
        // the glyph beside it sits on the first row's middle, so the text
        // starts half a row higher
        let r = d.kit.text(x, y - px(8.0), &join_ws(text), colour, 9.0, false, "nw", Some(room));
        r.max.y + px(14.0)
    }

    /// The session card's content (sessioncard.build) for this game, or None.
    fn card(&self, d: &mut D, g: &Game) -> Option<V> {
        let sg = shared(d.st, g);
        let gc = &d.st.game;
        let mut running = if d.st.ctl.is_running(Some(&sg)) { g.name.py_str() } else { String::new() };
        // "did it work?" pressed while the game runs is the answer the
        // person asked for: it outranks the running card (gate 2.1.0)
        let r = gc.result.clone().unwrap_or(V::Null);
        let fk = dlss5_ctl::watch::folder_key(&g.install_dir());
        let since = d.st.ctl.watch.running_since.iter().find(|x| x.0 == fk).map(|x| x.1).unwrap_or(f64::INFINITY);
        if !running.is_empty() && at(&r, "kind") == "diagnosis" && float_of(at(&r, "at")) >= since {
            running.clear();
        }
        let entry = gc.verdicts.get(&g.install_dir()).cloned().unwrap_or(V::Null);
        let measured = gc.card_measured.clone().unwrap_or(V::Null);
        card_build(&r, &entry, &measured, &running)
    }

    fn running(d: &mut D, card: &V, pad: f32, y: f32, width: f32) -> f32 {
        let w = (width - 2.0 * pad).min(px(980.0));
        let top = y;
        let under = Under::new(d.kit);
        d.kit.glyph(pad + px(20.0), y + px(24.0), "pilot", T::AMBER, 11.0, "w");
        d.kit.text(pad + px(46.0), y + px(24.0), &pstr(at(card, "headline")), T::MUTED, 11.0, true, "w", None);
        let y = top + px(48.0);
        under.set(d.kit, pad, top, pad + w, y, mix(T::BG, T::SURF, 0.9), T::LINE, T::AMBER);
        y + px(10.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn result(&mut self, d: &mut D, g: &Game, installed: bool, card: Option<&V>, pad: f32, y: f32, width: f32, accent: Rgb) -> f32 {
        if let Some(c) = card {
            if at(c, "state") == "running" {
                return Inner::running(d, c, pad, y, width);
            }
        }
        let Some(r) = d.st.game.result.clone() else { return y };
        if !truthy(&r) {
            return y;
        }
        let kind = pstr(at(&r, "kind"));
        let kind = if r.get("kind").is_none() { String::new() } else { kind };
        let w = (width - 2.0 * pad).min(px(980.0));
        let top = y;
        let mut y = y;
        let under = Under::new(d.kit);
        let ok = match r.get("ok") {
            Some(v) => truthy(v),
            None => kind == "installed" || kind == "removed",
        };
        let warnings: Vec<String> = items(at(&r, "warnings")).iter().map(pstr).filter(|s| !s.trim().is_empty()).collect();
        let mut colour = if ok { T::OK } else if ["diagnosis", "autopilot", "failed"].contains(&kind.as_str()) { T::WARN } else { T::MUTED };
        if card.is_some_and(|c| at(c, "state") == "unsure") {
            colour = T::AMBER; // the logs cannot tell: not a failure
        }
        if ok && !warnings.is_empty() {
            colour = T::AMBER; // installed, with something to read first
        }
        // stored and compared in English; its headline is drawn in the window's language
        let mut title = dlss5_i18n::verdict(&r.get("title").map(pstr).unwrap_or_default(), None);
        if ok && !warnings.is_empty() {
            title = tn!("result.warnings", warnings.len(), title = title);
        }
        // the title is the verdict, with its instruction at the end: wrapped, never cut
        // the verdict's own glyph: tick, cross, warning
        let gl = if colour == T::OK { "check" } else if colour == T::WARN { "cross" } else if colour == T::AMBER { "warn" } else { "info" };
        d.kit.glyph(pad + px(20.0), y + px(23.0), gl, colour, 12.0, "w");
        let tx = pad + px(48.0);
        let tb = d.kit.text(tx, y + px(14.0), &join_ws(&title), colour, 12.0, true, "nw", Some(w - px(68.0)));
        y = (y + px(42.0)).max(tb.max.y + px(8.0));
        for text in warnings.iter().take(4) {
            let (head, rest) = headline(text);
            d.kit.glyph(pad + px(20.0), y, "warn", T::AMBER, 10.0, "w");
            let line = if rest.is_empty() { head } else { format!("{head} - {rest}") };
            y = Inner::wrapped(d, &line, pad + px(44.0), y, w - px(64.0), T::TEXT);
        }
        if warnings.len() > 4 {
            d.kit.text(pad + px(44.0), y, &tn!("page.more_in_details", warnings.len() - 4), T::DIM, 9.0, false, "w", None);
            y += px(24.0);
        }
        let busy = d.st.game.busy;
        let mut offered = String::new();
        if kind == "diagnosis" {
            if let Some(c) = card {
                let stat = pstr(at(c, "stat"));
                if !stat.is_empty() {
                    d.kit.text(pad + px(20.0), y - px(4.0), &stat, T::TEXT, 10.0, false, "w", None);
                    y += px(26.0);
                }
            }
            for fnd in items(at(&r, "findings")) {
                let (level, text) = match &fnd {
                    V::Array(a) if a.len() == 2 => (pstr(&a[0]), pstr(&a[1])),
                    _ => continue,
                };
                let bad = level == "bad";
                d.kit.glyph(pad + px(20.0), y, if bad { "cross" } else { "warn" }, if bad { T::WARN } else { T::AMBER }, 10.0, "w");
                y = Inner::wrapped(d, &text, pad + px(44.0), y, w - px(64.0), T::MUTED);
            }
            if let Some(c) = card {
                if !busy && installed {
                    offered = pstr(at(c, "next"));
                }
                let why = pstr(at(c, "why"));
                if !offered.is_empty() && !why.is_empty() {
                    y = Inner::wrapped(d, &why, pad + px(20.0), y + px(6.0), w - px(40.0), T::MUTED);
                }
            }
        } else if kind == "autopilot" {
            let mut x = pad + px(20.0);
            for t in items(at(&r, "tries")) {
                let tok = truthy(at(&t, "ok"));
                let route = pstr(at(&t, "route"));
                d.kit.glyph(x, y, if tok { "check" } else { "cross" }, if tok { T::OK } else { T::WARN }, 11.0, "w");
                d.kit.text(x + px(22.0), y, &route, if tok { T::TEXT } else { T::MUTED }, 10.0, tok, "w", None);
                x += px(22.0) + w_of(&route, 10.0, true) + px(34.0);
            }
            y += px(30.0);
        } else if kind == "failed" {
            // a refusal says what to pick instead in its last words
            let detail = r.get("detail").map(pstr).unwrap_or_default();
            y = Inner::wrapped(d, &detail, pad + px(20.0), y, w - px(40.0), T::MUTED);
        }
        let steps_all = d.st.game.steps.clone();
        if (kind == "installed" || kind == "autopilot") && !steps_all.is_empty() {
            let steps: Vec<&(String, String)> = steps_all.iter().filter(|s| s.0 == "step").collect();
            let shown: Vec<&&(String, String)> = if self.steps_open { steps.iter().collect() } else { steps.iter().take(3).collect() };
            d.kit.text(pad + px(20.0), y + px(4.0), &t!("page.in_the_game"), T::DIM, 9.0, false, "w", None);
            y += px(28.0);
            for (i, (_k, text)) in shown.iter().enumerate() {
                d.kit.text(pad + px(20.0), y, &format!("{}", i + 1), accent, 9.0, true, "w", None);
                y = Inner::wrapped(d, text, pad + px(44.0), y, w - px(64.0), T::TEXT) - px(4.0);
            }
            let warns: Vec<&(String, String)> = steps_all.iter().filter(|s| s.0 == "warn").collect();
            if self.steps_open {
                for (_k, text) in &warns {
                    d.kit.glyph(pad + px(20.0), y, "warn", T::AMBER, 10.0, "w");
                    y = Inner::wrapped(d, text, pad + px(44.0), y, w - px(64.0), T::MUTED) - px(4.0);
                }
            }
            if steps.len() > 3 || !warns.is_empty() {
                let (label, glyph) = if self.steps_open { ("fewer", "up") } else { ("all steps and warnings", "down") };
                let (h, _) = d.kit.link(pad + px(20.0), y + px(4.0), label, Link { glyph: Some(glyph), colour: T::DIM, ..Default::default() });
                if h.clicked {
                    self.steps_open = !self.steps_open;
                }
                y += px(30.0);
            }
        }
        // the buttons that belong to the result
        #[derive(Clone)]
        enum A {
            TryNext(String),
            Rest,
            Share,
            Compare,
            WorkArea,
            Tune,
            Report(&'static str),
            SeenExe,
            Details,
            Rollback,
        }
        let mut by = y + px(10.0);
        let mut x = pad + px(20.0);
        let mut acts: Vec<(String, A, &str)> = vec![];
        // the next thing to try after a failure, first: the offered route, or
        // the autopilot pass over the routes this game has not had yet
        let rest = !(kind == "diagnosis" && !offered.is_empty()) && d.st.game.rest_offer().unwrap_or(false);
        if rest {
            acts.push((t!("btn.try_rest"), A::Rest, "pilot"));
        }
        if kind == "diagnosis" {
            if !offered.is_empty() {
                acts.push((t!("btn.try_route", route = route_name(&offered)), A::TryNext(offered.clone()), "pilot"));
            }
            if d.st.game.share_offer() {
                acts.push((t!("btn.share_result"), A::Share, "people"));
            }
            if d.st.game.compare_in_result().unwrap_or(false) {
                acts.push((t!("btn.before_after"), A::Compare, "compare"));
            }
            if d.st.game.work_area_offer().unwrap_or(false) {
                acts.push((format!("try work area {}%", dlss5_ctl_game::WORK_TRY), A::WorkArea, "gear"));
            }
            if let Some(t) = &d.st.game.tune {
                acts.push((format!("set the work area to {}%", pstr(at(t, "resolution"))), A::Tune, "gear"));
            }
            if d.st.game.rollback_offer() {
                acts.push((t!("btn.rollback_worked"), A::Rollback, "back"));
            }
            if !ok {
                acts.push(("report a bug".into(), A::Report("notwork"), "bug"));
            }
        }
        if let Some(seen) = &d.st.game.seen_exe {
            let name = Path::new(seen).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            acts.push((format!("use {name}"), A::SeenExe, "refresh"));
        }
        if kind == "failed" {
            acts.push(("report a bug".into(), A::Report("bug"), "bug"));
        }
        acts.push(("details".into(), A::Details, "down"));
        let lead = if rest || (kind == "diagnosis" && !offered.is_empty()) { acts.first().map(|a| a.0.clone()) } else { None };
        for (label, act, glyph) in acts {
            let bw = w_of(&label, 10.0, false) + px(60.0);
            if x > pad + px(20.0) && x + bw > pad + w - px(20.0) {
                // no room left: the rest under it
                x = pad + px(20.0);
                by += px(38.0) + px(10.0);
            }
            let primary = lead.as_deref() == Some(label.as_str());
            let kind_b = if primary { BtnKind::Primary } else { BtnKind::Secondary };
            let h = d.kit.button(x, by, bw, &label, Btn { glyph: Some(glyph), kind: kind_b, h: Some(px(38.0)), size: 10.0, accent, ..Default::default() });
            if h.clicked {
                match act {
                    A::TryNext(route) => {
                        let sg = shared(d.st, g);
                        d.rt.ctl(move |c, v, b| {
                            c.try_next(v, b, &sg, &route);
                            Ok(())
                        });
                    }
                    A::Rest => d.rt.game(|g, v| g.autopilot_rest(v)),
                    A::Share => d.rt.game(|g, v| g.share_result(v)),
                    A::Compare => d.rt.game(|g, v| {
                        g.compare(v);
                        Ok(())
                    }),
                    A::WorkArea => d.rt.game(|g, v| g.try_work_area(v)),
                    A::Tune => d.rt.game(|g, v| g.apply_tune(v)),
                    A::Report(k) => report_bug(d.rt, k),
                    A::SeenExe => d.rt.game(|g, v| g.use_seen_exe(v)),
                    A::Rollback => d.rt.game(|g, v| {
                        g.rollback(v);
                        Ok(())
                    }),
                    A::Details => d.cmds.push(Cmd::ToggleLog(Some(true))),
                }
            }
            x += bw + px(10.0);
        }
        let y = by + px(38.0) + px(16.0);
        under.set(d.kit, pad, top, pad + w, y, mix(T::BG, T::SURF, 0.9), T::LINE, colour);
        y + px(10.0)
    }

    /// The next route the watcher offered when this game closed and the
    /// route it had did not work - kept with the game's verdict.
    #[allow(clippy::too_many_arguments)]
    fn offer(&mut self, d: &mut D, g: &Game, installed: bool, pad: f32, y: f32, width: f32, accent: Rgb) -> f32 {
        let v = d.st.game.verdicts.get(&g.install_dir()).cloned().unwrap_or(V::Null);
        let route = match v.get("next") {
            Some(V::String(s)) if !s.is_empty() => s.clone(),
            _ => return y,
        };
        if d.st.game.busy || !installed {
            return y;
        }
        let why = match v.get("why") {
            Some(x) if truthy(x) => pstr(x),
            _ => String::new(),
        };
        let w = (width - 2.0 * pad).min(px(980.0));
        let top = y;
        let under = Under::new(d.kit);
        let label = t!("btn.try_route", route = route);
        let try_tip = t!("tip.try_route");
        let bw = w_of(&label, 10.0, false) + px(60.0);
        let h = d.kit.button(pad + px(20.0), y + px(12.0), bw, &label, Btn {
            glyph: Some("pilot"), h: Some(px(38.0)), size: 10.0, accent, kind: BtnKind::Primary,
            tip: &try_tip, ..Default::default()
        });
        if h.clicked {
            let sg = shared(d.st, g);
            let route = route.clone();
            d.rt.ctl(move |c, v, b| {
                c.try_next(v, b, &sg, &route);
                Ok(())
            });
        }
        let mut bottom = y + px(62.0);
        if !why.is_empty() {
            // beside the button while it fits one row, under it when it does not
            let room = w - bw - px(60.0);
            let text = join_ws(&why);
            let one = w_of(&text, 9.0, false) <= room;
            let r = if one {
                d.kit.text(pad + bw + px(40.0), y + px(31.0), &text, T::MUTED, 9.0, false, "w", Some(room))
            } else {
                d.kit.text(pad + bw + px(40.0), y + px(12.0), &text, T::MUTED, 9.0, false, "nw", Some(room))
            };
            bottom = bottom.max(r.max.y + px(14.0));
        }
        let y = bottom;
        under.set(d.kit, pad, top, pad + w, y, mix(T::BG, T::SURF, 0.9), T::LINE, T::AMBER);
        y + px(12.0)
    }

    /// The readout strip: what the tool knows about this game, as readouts.
    /// The route is drawn in the game's own cover colour with its level as a
    /// calm square; the driver goes amber when a driver note is up; red is
    /// for a failed last run only.
    #[allow(clippy::too_many_arguments)]
    fn strip(&mut self, d: &mut D, g: &Game, pad: f32, y: f32, width: f32, accent: Rgb) -> f32 {
        let gc = &d.st.game;
        let level = gc.level(None);
        let installed = g.installed().unwrap_or(false);
        // (label, value, its colour, the level square, a muted word after it)
        let mut cells: Vec<(String, String, Rgb, Option<Rgb>, String)> = vec![];
        let bits = if g.bitness.truthy() { g.bit_label() } else { "?-bit".into() };
        cells.push((t!("strip.api"), format!("{}  {}", T::api_name(g.api.as_str()), bits), T::TEXT, None, String::new()));
        if gc.support.is_some() && !gc.route.is_empty() {
            cells.push((t!("strip.route"), gc.route.clone(), accent, Some(T::level_colour(&level)), level.clone()));
        }
        let drv = gc.core.call("gpu.driver_version", vec![]).ok().filter(truthy).map(|v| pstr(&v)).unwrap_or_default();
        if !drv.is_empty() {
            let noted = gc.notes.iter().any(|(k, _)| k == "driver");
            cells.push((t!("strip.driver"), drv, if noted { T::AMBER } else { T::TEXT }, None, String::new()));
        }
        let sg = shared(d.st, g);
        let v = d.st.ctl.verdict_of(&sg);
        let gc = &d.st.game;
        let (lr, lc) = match &v {
            Some(v) => {
                let okv = dlss5_ctl::truthy(dlss5_ctl::dget(v, "ok"));
                let fps = dlss5_ctl::dget(v, "fps").filter(|x| x.truthy()).map(dlss5_ctl::pstr);
                if okv {
                    (match fps { Some(f) => format!("working  {f} fps"), None => "working".into() }, T::OK)
                } else {
                    let said = dlss5_ctl::dget(v, "said").map(dlss5_ctl::pstr).unwrap_or_else(|| "needs a look".into());
                    let l = said.to_lowercase();
                    let short = if l.contains("crash") { "crashed" } else if l.contains("never") || l.contains("did not load") { "did not load" } else { "needs a look" };
                    (short.to_string(), T::WARN)
                }
            }
            None if installed => ("not run yet".into(), T::MUTED),
            None => ("not installed".into(), T::DIM),
        };
        cells.push((t!("strip.last_run"), lr, lc, None, String::new()));
        cells.extend(cells30(gc));
        let lab = T::mono(8.0, false);
        let val = T::mono(11.0, true);
        let cpad = px(16.0);
        let h = px(56.0);
        let room = (width - 2.0 * pad).min(px(1100.0));
        let mut x = pad;
        let mut y = y;
        let mut row_start = true;
        let top = y;
        let wf = T::mono(10.0, false);
        for (label, value, colour, dot, word) in cells.iter() {
            let ww = if word.is_empty() { 0.0 } else { px(12.0) + T::width(word, wf) };
            let vw = T::width(value, val) + ww + if dot.is_some() { px(14.0) } else { 0.0 };
            let cw = vw.max(T::width(label, lab)) + 2.0 * cpad;
            // no room on this row (350% and up): the cell goes under the others
            if !row_start && x + cw > pad + room {
                x = pad;
                y += h;
            }
            if !row_start && x > pad {
                d.kit.line(x, y + px(10.0), x, y + h - px(10.0), T::LINE);
            }
            d.kit.text_font(x + cpad, y + px(17.0), label, T::DIM.c(), lab, "w", None);
            let mut vx = x + cpad;
            if let Some(dc) = dot {
                d.kit.rect(vx, y + px(35.0), vx + px(6.0), y + px(41.0), Some(*dc), None);
                vx += px(14.0);
            }
            let vr = d.kit.text_font(vx, y + px(38.0), &T::fit(value, val, pad + room - vx - cpad - ww), colour.c(), val, "w", None);
            if !word.is_empty() {
                d.kit.text_font(vr.max.x + px(12.0), y + px(38.0), word, T::MUTED.c(), wf, "w", None);
            }
            x += cw;
            row_start = false;
        }
        let right = if y > top { pad + room } else { x };
        d.kit.rect(pad, top, right.max(pad + px(200.0)), y + h, None, Some(T::LINE));
        y + h + px(22.0)
    }

    /// The line under the strip: what the shared results say for this game,
    /// 'apply what worked', and the game's page on the site.
    fn community(&mut self, d: &mut D, pad: f32, y: f32, width: f32, accent: Rgb) -> f32 {
        let gc = &d.st.game;
        let Some(line) = gc.community_line() else { return y };
        if gc.entering {
            return y;
        }
        let ok = truthy(&line["ok"]);
        let text = t!("page.community_line", ok = pstr(&line["ok"]), n = pstr(&line["n"]), route = route_name(&pstr(&line["route"])));
        d.kit.glyph(pad + px(4.0), y + px(6.0), "people", if ok { accent } else { T::MUTED }, 11.0, "w");
        let mut x = pad + px(30.0);
        let fnt = T::mono(10.0, false);
        let shown = T::fit(&text, fnt, width - 2.0 * pad - px(30.0));
        d.kit.text_font(x, y + px(6.0), &shown, if ok { T::TEXT.c() } else { T::MUTED.c() }, fnt, "w", None);
        x += T::width(&shown, fnt) + px(24.0);
        let offer = gc.worked_offer().ok().flatten();
        let mut by = y + px(6.0);
        if let Some((_todo, n, m)) = offer {
            let label = t!("btn.apply_worked", n = pstr(&n), m = pstr(&m));
            let tip = t!("tip.apply_worked");
            let bw = w_of(&label, 10.0, false) + px(60.0);
            if x + bw > width - pad {
                x = pad + px(30.0);
                by += px(40.0);
            }
            let h = d.kit.button(x, by - px(17.0), bw, &label, Btn { glyph: Some("check"), h: Some(px(34.0)), size: 10.0, accent, tip: &tip, ..Default::default() });
            if h.clicked {
                d.rt.game(|g, v| g.apply_worked(v));
            }
            x += bw + px(20.0);
        }
        let label = t!("btn.site_page");
        let tip = t!("tip.site_page");
        let lw = w_of(&label, 10.0, false) + px(24.0);
        if x + lw > width - pad {
            x = pad + px(30.0);
            by += px(40.0);
        }
        let (h, _) = d.kit.link(x, by, &label, Link { glyph: Some("people"), colour: T::MUTED, hot: T::TEXT, tip: &tip, ..Default::default() });
        if h.clicked {
            d.rt.game(|g, v| {
                g.open_site(v);
                Ok(())
            });
        }
        let mut y = by + px(34.0);
        // every route reported here failed: the ones nobody has tried yet
        let untried = d.st.game.untried_line();
        if !untried.is_empty() {
            let r = d.kit.text(pad + px(30.0), y - px(8.0), &untried, T::MUTED, 9.0, false, "nw", Some(width - 2.0 * pad - px(30.0)));
            y = r.max.y + px(14.0);
        }
        y
    }

    /// A box with one button for what the tool can put right by itself: a
    /// game update that took our files out, a crash on launch.
    fn fix_offers(&mut self, d: &mut D, pad: f32, y: f32, width: f32, accent: Rgb) -> f32 {
        let mut y = y;
        let repair = d.st.game.repair_offer();
        if !repair.is_empty() {
            let (ny, clicked) = offer_box(d, &repair, &t!("btn.repair"), "download", pad, y, width, accent);
            if clicked {
                d.rt.game(|g, v| {
                    g.repair(v);
                    Ok(())
                });
            }
            y = ny;
        }
        let crash = d.st.game.crash_offer_text();
        if !crash.is_empty() {
            let (ny, clicked) = offer_box(d, &crash, &t!("btn.install_nr_off"), "warn", pad, y, width, accent);
            if clicked {
                d.rt.game(|g, v| g.install_nr_off(v));
            }
            y = ny;
        }
        // the game ran and never loaded the proxy: the next name
        let alt = d.st.game.alt_proxy_offer();
        if !alt.is_empty() {
            let label = t!("btn.alt_proxy", name = d.st.game.alt_proxy_name());
            let (ny, clicked) = offer_box(d, &alt, &label, "refresh", pad, y, width, accent);
            if clicked {
                d.rt.game(|g, v| g.use_alt_proxy(v));
            }
            y = ny;
        }
        if let Some(why) = bench_failed(&d.st.game) {
            // a retry, not a fix: it does not take the lead from 'play'
            let (ny, clicked) = offer_box_kind(d, &why, &t!("btn.bench"), "chip", pad, y, width, accent, BtnKind::Secondary);
            if clicked {
                d.rt.game(|g, v| g.run_benchmark(v));
            }
            y = ny;
        }
        y
    }

    fn others(&mut self, d: &mut D, g: &Game, pad: f32, y: f32, width: f32, accent: Rgb) -> f32 {
        let gc = &d.st.game;
        let rows = if gc.others_for == g.install_dir() { gc.others.clone() } else { None };
        let Some(rows) = rows.filter(|r| !r.is_empty()) else { return y };
        let mut y = y;
        self.others_y = Some(y);
        let heading = &t!("page.worked_for_others");
        d.kit.text(pad, y + px(10.0), heading, T::DIM, 9.0, false, "w", None);
        // the same shared results, added up: how many people, how many got
        // it working, and how it went on the driver THIS machine has. Every
        // read is defended: the file is written from bodies people type by hand
        let data = gc.community.clone().filter(truthy).unwrap_or_else(|| json!({}));
        let entry = gc.core.call("community.for_game", vec![data, gj(g)]).unwrap_or(V::Null);
        let routes_in = match at(&entry, "routes") {
            V::Object(m) => m.clone(),
            _ => Default::default(),
        };
        let totals: Vec<(i64, i64)> = routes_in.values().filter(|v| v.is_object()).map(|v| (n_of(at(v, "worked")), n_of(at(v, "failed")))).collect();
        let n_ok: i64 = totals.iter().map(|t| t.0).sum();
        let n_all: i64 = totals.iter().map(|t| t.0 + t.1).sum();
        let mut head = String::new();
        if n_all != 0 {
            head = tn!("page.shared_results", n_all, ok = n_ok);
            let drv = gc.core.call("gpu.driver_version", vec![]).ok().filter(truthy).map(|v| pstr(&v)).unwrap_or_default();
            if let V::Object(drivers) = at(&entry, "drivers") {
                if let Some(mine) = drivers.get(&drv).filter(|m| m.is_object()) {
                    let (mw, mf) = (n_of(at(mine, "worked")), n_of(at(mine, "failed")));
                    if mw + mf != 0 {
                        head += &format!("  \u{b7}  on driver {drv}: {mw} of {}", mw + mf);
                    }
                }
            }
        }
        let f9 = f(9.0, false);
        if !head.is_empty() {
            d.kit.text(pad + T::width(heading, f9) + px(22.0), y + px(10.0), &T::fit(&head, f9, width - 2.0 * pad - px(220.0)), T::MUTED, 9.0, false, "w", None);
        }
        y += px(40.0);
        let bw = px(300.0).min(width - 2.0 * pad - px(260.0));
        let measured = match at(&entry, "measured") {
            V::Object(m) => m.clone(),
            _ => Default::default(),
        };
        for (i, (route, ok, n)) in rows.iter().take(5).enumerate() {
            d.kit.text(pad, y, &T::fit(&route_name(route), f9, px(146.0)), T::MUTED, 9.0, false, "w", None);
            let bx = pad + px(150.0);
            d.kit.rect(bx, y - px(3.0), bx + bw, y + px(3.0), Some(T::SURF2), None);
            d.kit.rect(bx, y - px(3.0), bx + bw * *ok as f32 / (*n).max(1) as f32, y + px(3.0), Some(if i == 0 { accent } else { T::MUTED }), None);
            d.kit.text(bx + bw + px(16.0), y, &t!("page.n_of_m", n = ok, m = n), if i == 0 { T::TEXT } else { T::MUTED }, 9.0, false, "w", None);
            let m = measured.get(route).filter(|m| m.is_object()).cloned().unwrap_or_else(|| json!({}));
            let fps = float_of(at(&m, "fps"));
            if fps > 0.0 {
                let res = n_of(at(&m, "res"));
                let nr = n_of(at(&m, "n"));
                let n_rep = if nr == 0 { 1 } else { nr }.max(1);
                let mut said = format!("{} fps", dlss5_core::py::val::fixed(fps, 0));
                if res != 0 {
                    said += &format!(" at {res}%");
                }
                said += &format!("  {}", tn!("page.n_reports", n_rep));
                d.kit.text(bx + bw + px(110.0), y, &said, T::DIM, 9.0, false, "w", None);
            }
            y += px(30.0);
        }
        if n_all != 0 {
            d.kit.text(pad, y + px(6.0), &T::fit(
                "counts, not a promise: a route that worked for somebody else can still fail here, and one that failed for them can work",
                f9, width - 2.0 * pad), T::DIM, 9.0, false, "w", None);
            y += px(30.0);
        }
        y
    }
}
