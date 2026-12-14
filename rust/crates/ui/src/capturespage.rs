//! The port of core/ui/capturespage.py: on/off screenshots, clips,
//! benchmark cards and share cards, per game, under the names the library
//! shows.
//!
//! The files are the person's own, written by the probe add-on (Pictures\
//! DLSS5-Autopilot) and by clip.py (Videos\DLSS5-Autopilot). This page only
//! lists them: a card opens the file, the folder mark shows it in Explorer.
//! Listing and thumbnails run on workers; the grouping is dlss5_ctl::media.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use dlss5_ctl::media::{self, Group, Item};
use eframe::egui::{Align2, CursorIcon, TextureHandle};

use dlss5_i18n::t;
use crate::kit::{tk_rect, Kind, Kit, Link};
use crate::rt::Rt;
use crate::shell::{Cmd, Handle, Page};
use crate::theme::{self as T, px};

/// cards per game before "show all"
const SHOWN: usize = 8;
/// thumbnails decoded per visit at most
const THUMBS: usize = 80;

fn glyph_of(kind: &str) -> &'static str {
    match kind {
        "onoff" => "camera",
        "clip" => "play",
        "card" => "people",
        _ => "screen",
    }
}

/// A capture's kind in the window's language (media keeps the English).
fn kind_word(kind: &str) -> String {
    match kind {
        "onoff" => t!("cap.kind_onoff"),
        "clip" => t!("cap.kind_clip"),
        "bench" => t!("cap.kind_bench"),
        "card" => t!("cap.kind_card"),
        o => media::kind_label(o).to_string(),
    }
}

/// Where the captures live. DLSS5_CAPTURE_ROOT stands in for the profile
/// folder in the test harnesses.
pub fn folders() -> Vec<PathBuf> {
    let home = std::env::var_os("DLSS5_CAPTURE_ROOT")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE"))
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default();
    media::PLACES.iter().map(|p| home.join(p).join(media::FOLDER)).collect()
}

/// A flat listing of each folder within a time budget, like every other walk.
fn listing(dirs: &[PathBuf], budget: Duration) -> (Vec<(String, String, u64)>, Vec<bool>) {
    let (mut files, mut there) = (vec![], vec![]);
    let end = Instant::now() + budget;
    for d in dirs {
        let ok = d.is_dir();
        there.push(ok);
        if !ok {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            if Instant::now() > end {
                break;
            }
            let Ok(md) = e.metadata() else { continue };
            if md.is_file() {
                files.push((e.path().to_string_lossy().to_string(), e.file_name().to_string_lossy().to_string(), md.len()));
            }
        }
    }
    (files, there)
}

enum Msg {
    Read(Vec<Group>, Vec<bool>),
    Thumb(String, Option<Vec<u8>>, i32, i32),
}

/// A game's name asked for by show_game, taken by the page when it draws.
static ASKED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Open the page on one game's captures (a game page's way in).
pub fn show_game(handle: &Handle, name: &str) {
    *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(name.to_string());
    handle.cmd(Cmd::Show("captures".into()));
}

pub struct CapturesPage {
    pub rt: Rt,
    read_wanted: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    read: Option<(Vec<Group>, Vec<bool>)>,
    reading: bool,
    /// a game's name: only its captures
    pub only: Option<String>,
    open_all: HashSet<String>,
    thumbs: HashMap<String, Option<TextureHandle>>,
    tsize: (i32, i32),
}

impl CapturesPage {
    pub fn new(rt: Rt) -> CapturesPage {
        let (tx, rx) = channel();
        CapturesPage { rt, read_wanted: true, tx, rx, read: None, reading: false, only: None, open_all: HashSet::new(), thumbs: HashMap::new(), tsize: (0, 0) }
    }

    fn look(&mut self, games: Vec<(String, String, String)>) {
        if self.reading {
            return;
        }
        self.reading = true;
        let (tx, ctx) = (self.tx.clone(), self.rt.sh.ctx.clone());
        let _ = std::thread::Builder::new().name("dlss5-captures-look".into()).spawn(move || {
            let (files, there) = listing(&folders(), Duration::from_secs(5));
            let _ = tx.send(Msg::Read(media::group(&files, &games), there));
            ctx.request_repaint();
        });
    }

    /// Decode the screenshots' thumbnails on a worker, one message each.
    fn start_thumbs(&mut self) {
        let (tw, th) = (px(288.0) as i32, px(162.0) as i32);
        self.tsize = (tw, th);
        let want: Vec<String> = self
            .read
            .as_ref()
            .map(|r| r.0.iter().flat_map(|g| g.items.iter()).filter(|i| i.kind != "clip" && !self.thumbs.contains_key(&i.path)).map(|i| i.path.clone()).take(THUMBS).collect())
            .unwrap_or_default();
        if want.is_empty() {
            return;
        }
        let (tx, ctx) = (self.tx.clone(), self.rt.sh.ctx.clone());
        let _ = std::thread::Builder::new().name("dlss5-captures-thumbs".into()).spawn(move || {
            for p in want {
                let buf = crate::imaging::picture(Path::new(&p), tw, th, T::SURF, false, 0.5, 0);
                let _ = tx.send(Msg::Thumb(p, buf, tw, th));
                ctx.request_repaint();
            }
        });
    }
}

fn games_of(rt: &Rt) -> Option<Vec<(String, String, String)>> {
    let mut st = rt.try_st()?;
    let b = rt.backend();
    let games = st.ctl.lib.all_games.clone();
    Some(
        games
            .iter()
            .map(|g| {
                let stem = g.exe().map(|e| Path::new(&e).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()).unwrap_or_default();
                let dir = Path::new(&g.install_dir()).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                (st.ctl.shown_name(b, g), stem, dir)
            })
            .collect(),
    )
}

fn open_path(p: &str) {
    let u = p.to_string();
    let _ = std::thread::Builder::new().name("dlss5-open-file".into()).spawn(move || {
        let _ = crate::dialogs::open_url(&u);
    });
}

/// Explorer with the file selected (checks record it instead).
fn show_in_folder(p: &str) {
    if std::env::var_os("DLSS5_UI_NO_BROWSER").is_some() {
        if let Ok(mut o) = crate::dialogs::OPENED.lock() {
            o.push(format!("select: {p}"));
        }
        return;
    }
    let _ = std::process::Command::new("explorer").arg("/select,").arg(p).spawn();
}

fn mark(kit: &mut Kit, label: &str, x: f32, y: f32) {
    let id = kit.id_for(Kind::Mark, label, None);
    kit.register(id, Kind::Mark, label, tk_rect(x, y - px(8.0), x + px(8.0), y + px(8.0)), false);
}

impl Page for CapturesPage {
    fn name(&self) -> &str {
        "captures"
    }
    fn rail(&self) -> usize {
        6
    }

    fn shown(&mut self) {
        // the look starts in draw, once the library it is for is known
        self.read_wanted = true;
    }

    fn draw(&mut self, kit: &mut Kit, _cmds: &mut Vec<Cmd>, width: f32) -> f32 {
        let rt = self.rt.clone();
        let _ = rt.inbox("captures");
        let mut got = false;
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Read(g, t) => {
                    self.read = Some((g, t));
                    self.reading = false;
                    got = true;
                }
                Msg::Thumb(p, buf, w, h) => {
                    let tex = match buf {
                        Some(b) if (w, h) == self.tsize => Some(crate::imaging::texture(&kit.ctx(), &format!("cap|{p}"), &b, w as usize, h as usize)),
                        _ => None,
                    };
                    self.thumbs.insert(p, tex);
                }
            }
        }
        if got {
            self.start_thumbs();
        }
        if let Some(name) = ASKED.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.only = Some(name);
        }
        if self.read_wanted && !self.reading {
            if let Some(games) = games_of(&rt) {
                self.read_wanted = false;
                self.look(games);
            }
        }
        let mut act: Option<Act> = None;
        let h = draw_page(kit, self, width, &mut act);
        match act {
            Some(Act::ShowAll(g)) => {
                self.open_all.insert(g);
            }
            Some(Act::Clear) => self.only = None,
            None => {}
        }
        h
    }
}

enum Act {
    ShowAll(String),
    Clear,
}

fn draw_page(kit: &mut Kit, p: &CapturesPage, width: f32, act: &mut Option<Act>) -> f32 {
    let pad = px(44.0);
    let w = (width - 2.0 * pad).min(px(1600.0));
    kit.text(pad, px(50.0), &t!("title.captures"), T::TEXT, 22.0, true, "w", None);
    kit.text(pad + px(2.0), px(84.0), &T::fit(&t!("cap.sub"), T::mono(10.0, false), w), T::MUTED, 10.0, false, "w", None);
    let mut y = px(130.0);
    let dirs = folders();
    let there: Vec<bool> = match &p.read {
        Some((_, t)) => t.clone(),
        None => dirs.iter().map(|d| d.is_dir()).collect(),
    };
    let mut x = pad;
    for ((d, ok), label) in dirs.iter().zip(there.iter()).zip([t!("cap.open_pictures"), t!("cap.open_videos")]) {
        if *ok {
            let ds = d.to_string_lossy().to_string();
            let (h, wid) = kit.link(x, y, &label, Link { glyph: Some("folder"), colour: T::AMBER, tip: &ds, ..Default::default() });
            if h.clicked {
                open_path(&ds);
            }
            x += wid + px(30.0);
        }
    }
    if x > pad {
        y += px(44.0);
    }
    let Some((groups, there)) = &p.read else {
        kit.text(pad, y, &t!("cap.reading"), T::DIM, 9.0, false, "w", None);
        return y + px(60.0);
    };
    let mut shown_groups: Vec<&Group> = groups.iter().collect();
    if let Some(only) = &p.only {
        shown_groups.retain(|g| g.game == *only);
        let f = T::mono(10.0, true);
        kit.text(pad, y, &T::fit(only, f, px(600.0)), T::TEXT, 10.0, true, "w", None);
        let (h, _) = kit.link(pad + T::width(only, f).min(px(600.0)) + px(24.0), y, &t!("cap.all_games"), Link { glyph: Some("back"), colour: T::AMBER, ..Default::default() });
        if h.clicked {
            *act = Some(Act::Clear);
        }
        y += px(40.0);
    }
    if shown_groups.is_empty() {
        let head = if let Some(only) = &p.only {
            t!("cap.none_of", game = only)
        } else if !there.iter().any(|t| *t) {
            t!("cap.none")
        } else {
            t!("cap.none_here")
        };
        return empty(kit, pad, y, w, &head);
    }
    let (cw, ch) = (px(288.0), px(162.0));
    let gap = px(18.0);
    let cols = (((w + gap) / (cw + gap)).floor() as usize).max(1);
    for gr in shown_groups {
        let f = T::mono(11.0, true);
        let name = &gr.game;
        kit.text(pad, y, &T::fit(name, f, w - px(120.0)), if gr.known { T::TEXT } else { T::MUTED }, 11.0, true, "w", None);
        mark(kit, &format!("group: {name}"), pad, y);
        let nx = pad + T::width(name, f).min(w - px(120.0)) + px(14.0);
        let n = gr.items.len().to_string();
        kit.text(nx, y, &n, T::DIM, 9.0, false, "w", None);
        kit.line(nx + T::width(&n, T::mono(9.0, false)) + px(14.0), y, pad + w, y, T::LINE);
        y += px(26.0);
        let all = p.open_all.contains(name);
        let show: &[Item] = if all { &gr.items } else { &gr.items[..gr.items.len().min(SHOWN)] };
        for (i, it) in show.iter().enumerate() {
            let (col, row) = (i % cols, i / cols);
            let cx = pad + col as f32 * (cw + gap);
            let cy = y + row as f32 * (ch + px(64.0));
            card(kit, p, cx, cy, cw, ch, it);
        }
        let rows = show.len().div_ceil(cols);
        y += rows as f32 * (ch + px(64.0));
        if show.len() < gr.items.len() {
            let lab = t!("cap.show_all", n = gr.items.len());
            let (h, _) = kit.link(pad, y, &lab, Link { glyph: Some("more"), colour: T::AMBER, key: Some(&format!("capall|{name}")), ..Default::default() });
            if h.clicked {
                *act = Some(Act::ShowAll(name.clone()));
            }
            y += px(40.0);
        }
        y += px(20.0);
    }
    y + px(30.0)
}

fn card(kit: &mut Kit, p: &CapturesPage, x: f32, y: f32, w: f32, h: f32, it: &Item) {
    let label = format!("open {}", it.name);
    let id = kit.id_for(Kind::Link, &label, Some(&format!("cap|{}", it.path)));
    let rect = tk_rect(x, y, x + w, y + h);
    let hit = kit.hit(id, rect, true, false, CursorIcon::PointingHand);
    kit.rect(x, y, x + w, y + h, Some(T::SURF), None);
    match p.thumbs.get(&it.path) {
        Some(Some(tex)) => kit.image(tex.id(), x + w / 2.0, y + h / 2.0, p.tsize.0 as f32, p.tsize.1 as f32, Align2::CENTER_CENTER),
        _ => {
            kit.glyph(x + w / 2.0, y + h / 2.0, glyph_of(it.kind), T::DIM, 22.0, "center");
        }
    }
    kit.rect(x, y, x + w, y + h, None, Some(if hit.hovered { T::MUTED } else { T::LINE }));
    kit.register(id, Kind::Link, &label, rect, true);
    kit.tip(&hit, &it.name);
    if hit.clicked {
        open_path(&it.path);
    }
    let ty = y + h + px(18.0);
    // the two made to be shown to others (a benchmark card, a share card) in amber
    let amber = it.kind == "bench" || it.kind == "card";
    kit.rect(x, ty - px(3.0), x + px(6.0), ty + px(3.0), Some(if amber { T::AMBER } else { T::MUTED }), None);
    let lab = kind_word(it.kind);
    let lw = T::width(&lab, T::mono(9.0, true));
    kit.text(x + px(14.0), ty, &T::fit(&lab, T::mono(9.0, true), w - px(14.0)), T::TEXT, 9.0, true, "w", None);
    // the check's name for the kind stays English, whatever the window's language
    mark(kit, &format!("kind: {}", media::kind_label(it.kind)), x, ty);
    kit.text(x + px(14.0) + lw + px(12.0), ty, &T::fit(&it.shown, T::mono(9.0, false), (w - lw - px(26.0)).max(0.0)), T::MUTED, 9.0, false, "w", None);
    kit.text(x + px(14.0), ty + px(22.0), &it.size, T::DIM, 8.0, false, "w", None);
    let (fh, _) = kit.link(x + w, ty + px(22.0), &t!("cap.folder"), Link {
        glyph: Some("folder"),
        colour: T::DIM,
        size: 8.0,
        anchor_e: true,
        tip: &t!("cap.folder_tip"),
        key: Some(&format!("capdir|{}", it.path)),
        ..Default::default()
    });
    if fh.clicked {
        show_in_folder(&it.path);
    }
}

fn empty(kit: &mut Kit, pad: f32, y: f32, w: f32, head: &str) -> f32 {
    let h = px(150.0);
    kit.rect(pad, y, pad + w, y + h, Some(T::SURF), None);
    kit.glyph(pad + px(40.0), y + px(46.0), "camera", T::DIM, 20.0, "center");
    kit.text(pad + px(76.0), y + px(46.0), head, T::TEXT, 11.0, true, "w", None);
    mark(kit, &format!("state: {head}"), pad + px(76.0), y + px(46.0));
    kit.text(pad + px(76.0), y + px(72.0), &t!("cap.how"), T::MUTED, 9.0, false, "nw", Some(w - px(110.0)));
    y + h + px(40.0)
}
