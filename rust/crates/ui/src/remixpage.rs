//! The port of core/ui/remixpage.py: which of your games have an RTX Remix
//! mod, and the rest of them.
//!
//! A few Remix builds carry DLSS 5 inside their own renderer; this tool
//! switches it on. Where a project publishes a complete install and the
//! game is in the library, the mod is fetched and put in from here.
//!
//! The Python page's workers ("remixhave", "remixed" on app.q) are this
//! page's own threads and channel. The core is reached by Python name
//! through GameControl's Core (`rt.core().call`):
//!
//! - `remixlist.BUILT_IN`, `remixlist.MODS` () -> [mod]; `remixlist.MORE` () -> [[label, url]]
//! - `remixlist.for_library` ([game]) -> [[index into the list, mod]]
//! - `remix.is_remix_game` (dir) -> bool
//! - `remixdl.installed` (dir) -> record or null
//! - `remixdl.install` (url, dir) with call_with hooks ("log", [text]) and
//!   ("prog", [done, total]) -> [written file]; NotAModError is its own class
//! - `remixdl.remove` (dir) with ("log", [text]) -> [removed file]
//!
//! A mod is {"game", "mod", "url", "note", "installable"}; a game is
//! dlss5_ctl_game::gj.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dlss5_ctl::G;
use dlss5_ctl_game::{CoreRef, V};
use eframe::egui::{self, Align2, CursorIcon};
use serde_json::json;

use dlss5_i18n::t;
use crate::kit::{Btn, BtnKind, Kind, Kit, Link};
use crate::rt::{self, Frame, Rt, Win};
use crate::shell::{Cmd, Page, Tag};
use crate::theme::{self as T, px, Rgb};

#[derive(Clone, Debug, PartialEq)]
struct Mod {
    game: String,
    mod_: String,
    url: String,
    note: String,
    installable: bool,
}

impl Mod {
    fn of(v: &V) -> Option<Mod> {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        if !v.is_object() {
            return None;
        }
        Some(Mod {
            game: s("game"),
            mod_: s("mod"),
            url: s("url"),
            note: s("note"),
            installable: v.get("installable").and_then(|x| x.as_bool()).unwrap_or(false),
        })
    }
    /// Python's id(m): one table entry
    fn same(&self, o: &Mod) -> bool {
        self == o
    }
}

fn mods_of(v: &V) -> Vec<Mod> {
    v.as_array().map(|a| a.iter().filter_map(Mod::of).collect()).unwrap_or_default()
}

#[derive(Default, Clone)]
struct Tables {
    built_in: Vec<Mod>,
    mods: Vec<Mod>,
    more: Vec<(String, String)>,
}

enum Msg {
    Tables(Tables),
    Lib(u64, Vec<(G, Mod)>),
    Have(HashMap<String, bool>, HashMap<String, bool>),
    Done(Mod, bool, String),
}

/// What the page and its handlers on the controller thread share.
#[derive(Default)]
struct Shared {
    busy_mod: Option<String>,
    /// mod url -> (label, colour)
    state: HashMap<String, (String, Rgb)>,
    /// the mod url a removal is running for
    dropped: Option<String>,
    /// game folder -> a mod this tool wrote is in it
    ours: HashMap<String, bool>,
}

pub struct RemixPage {
    pub rt: Rt,
    frame: Frame,
    sh: Arc<Mutex<Shared>>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    tables: Option<Tables>,
    tables_asked: bool,
    /// the library's signature the owned list was read for, and that list
    sig: Option<u64>,
    owned: Vec<(G, Mod)>,
    tries: u32,
    next_try: Option<Instant>,
}

impl RemixPage {
    pub fn new(rt: Rt) -> RemixPage {
        let (tx, rx) = channel();
        RemixPage {
            rt,
            frame: Frame::default(),
            sh: Arc::new(Mutex::new(Shared::default())),
            tx,
            rx,
            tables: None,
            tables_asked: false,
            sig: None,
            owned: vec![],
            tries: 0,
            next_try: None,
        }
    }

    fn take(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Tables(t) => self.tables = Some(t),
                Msg::Lib(sig, owned) => {
                    if self.sig == Some(sig) {
                        self.owned = owned;
                    }
                }
                Msg::Have(have, ours) => {
                    let mut s = lock(&self.sh);
                    s.ours = ours;
                    for (url, present) in have {
                        let working = s.state.get(&url).map(|x| x.0 == "working...").unwrap_or(false);
                        if present && !working {
                            s.state.insert(url, ("already in".into(), T::MUTED));
                        }
                    }
                }
                Msg::Done(m, ok, text) => self.done(m, ok, text),
            }
        }
    }

    fn done(&mut self, m: Mod, ok: bool, text: String) {
        {
            let mut s = lock(&self.sh);
            s.busy_mod = None;
            if s.dropped.as_deref() == Some(m.url.as_str()) {
                // a removal, not an install. Taken out, the row offers the install
                // again; half out, it must not offer "retry", which downloads the
                // mod and writes it over what is still there.
                if ok {
                    s.state.remove(&m.url);
                } else {
                    s.state.insert(m.url.clone(), ("already in".into(), T::MUTED));
                }
            } else {
                let st = if ok { ("installed".to_string(), T::OK) } else { ("retry".to_string(), T::WARN) };
                s.state.insert(m.url.clone(), st);
            }
            s.dropped = None;
        }
        self.rt.run(move |st, sh| {
            if st.game.action == "remix" {
                st.game.busy = false;
                st.game.action = String::new();
                st.game.job_game = None;
            }
            sh.handle.write(&text, if ok { Tag::Ok } else { Tag::Err });
            sh.handle.status(&text);
        });
    }
}

fn lock(m: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn sig_of(games: &[G]) -> u64 {
    let mut h = DefaultHasher::new();
    for g in games {
        let r = g.r();
        r.name.to_string().hash(&mut h);
        r.folder.hash(&mut h);
        r.exe.hash(&mut h);
    }
    h.finish()
}

/// remixlist.for_library over these games: [(game, mod)].
fn for_library(core: &CoreRef, games: &[G]) -> Vec<(G, Mod)> {
    let list: Vec<V> = games.iter().map(|g| dlss5_ctl_game::gj(&g.r())).collect();
    let Ok(ans) = core.call("remixlist.for_library", vec![V::Array(list)]) else { return vec![] };
    let mut out = vec![];
    for p in ans.as_array().cloned().unwrap_or_default() {
        let Some(pair) = p.as_array() else { continue };
        if pair.len() != 2 {
            continue;
        }
        let Some(i) = pair[0].as_u64() else { continue };
        let (Some(g), Some(m)) = (games.get(i as usize), Mod::of(&pair[1])) else { continue };
        out.push((g.clone(), m));
    }
    out
}

/// The owned list, and which of those games already have a mod in - a
/// folder read per game, so on a worker.
fn look(core: &CoreRef, sig: u64, games: &[G]) -> Vec<Msg> {
    let owned = for_library(core, games);
    let mut have = HashMap::new();
    let mut ours = HashMap::new();
    for (g, m) in &owned {
        let dir = g.install_dir();
        let present = core.call("remix.is_remix_game", vec![json!(dir)]).map(|v| truthy(&v)).unwrap_or(false);
        have.insert(m.url.clone(), present);
        // the record beside the mod, read here and not in draw(): a file
        // read per row per frame is what made the library stutter when it
        // was done that way
        let mine = core.call("remixdl.installed", vec![json!(dir)]).map(|v| truthy(&v)).unwrap_or(false);
        ours.insert(dir, mine);
    }
    vec![Msg::Lib(sig, owned), Msg::Have(have, ours)]
}

fn open_url(url: &str) {
    let u = url.to_string();
    let _ = std::thread::Builder::new().name("dlss5-open-url".into()).spawn(move || {
        let _ = crate::dialogs::open_url(&u);
    });
}

fn spawn(ctx: &egui::Context, tx: &Sender<Msg>, f: impl FnOnce() -> Vec<Msg> + Send + 'static) {
    let (ctx, tx) = (ctx.clone(), tx.clone());
    let _ = std::thread::Builder::new().name("dlss5-remix".into()).spawn(move || {
        for m in f() {
            let _ = tx.send(m);
        }
        ctx.request_repaint();
    });
}

impl Page for RemixPage {
    fn name(&self) -> &str {
        "remix"
    }
    fn rail(&self) -> usize {
        3
    }

    /// Which owned games already have a mod in - a folder walk, so on a worker.
    fn shown(&mut self) {
        self.tries = 0;
        // read the owned list and which of them have a mod in again on the
        // next draw (the library may also still be loading: a change of it
        // reads them again too)
        self.sig = None;
    }

    fn draw(&mut self, kit: &mut Kit, _cmds: &mut Vec<Cmd>, width: f32) -> f32 {
        let rt = self.rt.clone();
        let _ = rt.inbox("remix");
        self.take();
        let ctx = kit.ctx();
        if !self.tables_asked {
            self.tables_asked = true;
            let core = rt.core().clone();
            spawn(&ctx, &self.tx, move || {
                let get = |n: &str| core.call(n, vec![]).unwrap_or(V::Null);
                let more = get("remixlist.MORE")
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|p| {
                                let p = p.as_array()?;
                                Some((p.first()?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string()))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                vec![Msg::Tables(Tables { built_in: mods_of(&get("remixlist.BUILT_IN")), mods: mods_of(&get("remixlist.MODS")), more })]
            });
        }
        let tx = self.tx.clone();
        let RemixPage { frame, sh, tables, sig, owned, tries, next_try, .. } = self;
        let tables = tables.clone().unwrap_or_default();
        frame.draw(&rt, kit, |kit, st| {
            // the owned list follows the library (Python read it on every draw)
            let s = sig_of(&st.ctl.lib.all_games);
            if *sig != Some(s) {
                *sig = Some(s);
                let games = st.ctl.lib.all_games.clone();
                let core = rt.core().clone();
                spawn(&kit.ctx(), &tx, move || look(&core, s, &games));
            }
            let mut waiting = false;
            let h = draw_page(kit, st, &rt, sh, &tx, &tables, owned, &mut waiting, width);
            if !waiting {
                // every cover is in: the next wait (a rescan, new games) gets its
                // own 20 tries - the count never went back and later ones had none
                *tries = 0;
                *next_try = None;
            } else if *tries < 20 {
                // a cover is still being read: draw again once it has landed
                let due = next_try.map(|t| Instant::now() >= t).unwrap_or(true);
                if due {
                    *tries += 1;
                    *next_try = Some(Instant::now() + Duration::from_millis(500));
                }
                kit.ctx().request_repaint_after(Duration::from_millis(500));
            }
            h
        })
    }
}

use dlss5_core::py::val::truthy;

#[allow(clippy::too_many_arguments)]
fn draw_page(kit: &mut Kit, st: &mut rt::St, rt: &Rt, sh: &Arc<Mutex<Shared>>, tx: &Sender<Msg>, tables: &Tables,
             owned: &[(G, Mod)], waiting: &mut bool, width: f32) -> f32 {
    let pad = px(44.0);
    let w = width - 2.0 * pad;
    // the same header as the library: a title, one muted line under it
    kit.text(pad, px(50.0), &t!("title.remix"), T::TEXT, 22.0, true, "w", None);
    kit.text(pad + px(2.0), px(84.0), &t!("page.remix_sub"), T::MUTED, 10.0, false, "w", None);
    let mut y = px(130.0);
    let r = kit.text(pad, y, &t!("remix.how"), T::DIM, 9.0, false, "nw", Some(w));
    y += r.height().max(px(16.0)) + px(30.0);
    let mut mine: Vec<(G, Mod)> = vec![];
    for (g, m) in owned {
        if !mine.iter().any(|(_, x)| x.same(m)) {
            mine.push((g.clone(), m.clone()));
        }
    }
    if !mine.is_empty() {
        y = heading(kit, &t!("remix.in_library"), pad, y, w, Some(mine.len()));
        for (g, m) in &mine {
            y = owned_row(kit, st, rt, sh, tx, g, m, pad, y, w, waiting);
        }
    } else if !st.ctl.have_library() {
        kit.text(pad, y + px(6.0), &t!("page.remix_scan_first"), T::DIM, 9.0, false, "w", None);
        y += px(40.0);
    }
    y = heading(kit, &t!("remix.built_in"), pad, y + px(12.0), w, None);
    y = tiles(kit, &tables.built_in, pad, y, w);
    y = heading(kit, &t!("remix.community"), pad, y + px(12.0), w, None);
    let rest: Vec<Mod> = tables.mods.iter().filter(|m| !mine.iter().any(|(_, x)| x.same(m))).cloned().collect();
    y = tiles(kit, &rest, pad, y, w);
    y += px(18.0);
    let mut x = pad;
    let more = t!("page.remix_more");
    kit.text(x, y, &more, T::DIM, 9.0, false, "w", None);
    x += T::width(&more, T::mono(9.0, false)) + px(22.0);
    for (label, url) in &tables.more {
        let (h, wid) = kit.link(x, y, label, Link { glyph: Some("link"), colour: T::AMBER, ..Default::default() });
        if h.clicked {
            open_url(url);
        }
        x += wid + px(28.0);
    }
    y + px(60.0)
}

fn heading(kit: &mut Kit, text: &str, x: f32, y: f32, w: f32, count: Option<usize>) -> f32 {
    let f = T::mono(9.0, true);
    kit.text(x, y, text, T::MUTED, 9.0, true, "w", None);
    let mut tx = x + T::width(text, f);
    if let Some(n) = count {
        let s = n.to_string();
        kit.text(tx + px(10.0), y, &s, T::AMBER, 9.0, true, "w", None);
        tx += px(10.0) + T::width(&s, f);
    }
    kit.line(tx + px(14.0), y, x + w, y, T::LINE);
    y + px(26.0)
}

/// A game of yours that has a mod: its cover, what the mod is, and the one thing to do.
#[allow(clippy::too_many_arguments)]
fn owned_row(kit: &mut Kit, st: &mut rt::St, rt: &Rt, sh: &Arc<Mutex<Shared>>, tx: &Sender<Msg>, g: &G, m: &Mod,
             x: f32, y: f32, w: f32, waiting: &mut bool) -> f32 {
    let (cw, ch) = (px(76.0), px(114.0));
    let h = ch + px(20.0);
    kit.rect(x, y, x + w, y + h, Some(T::SURF), None);
    kit.rect(x, y, x + px(3.0), y + h, Some(T::OK), None);
    let cov = {
        let rt::St { game, ctl, app } = st;
        let mut win = rt.win(Some(game), app);
        ctl.cover(&mut win, rt.backend(), g, cw as i64, ch as i64)
    };
    let pic = cov
        .as_ref()
        .filter(|c| c.kind == "cover" && !c.levels.is_empty())
        .and_then(|c| rt.pic(&kit.ctx(), c.levels.last().unwrap()));
    match pic {
        Some((tex, iw, ih)) => kit.image(tex, x + px(18.0), y + px(10.0), iw, ih, Align2::LEFT_TOP),
        None => {
            if cov.is_none() {
                *waiting = true;
            }
            kit.rect(x + px(18.0), y + px(10.0), x + px(18.0) + cw, y + px(10.0) + ch, Some(T::SURF2), None);
        }
    }
    let tx0 = x + px(18.0) + cw + px(22.0);
    kit.text(tx0, y + px(34.0), &g.name(), T::TEXT, 12.0, true, "w", None);
    kit.text(tx0, y + px(60.0), &m.mod_, T::MUTED, 9.0, false, "w", None);
    let right = x + w - px(18.0);
    let room = right - px(280.0) - tx0;
    if !m.note.is_empty() {
        kit.text(tx0, y + px(84.0), &T::fit(&m.note, T::mono(9.0, false), room), T::DIM, 9.0, false, "w", None);
    }
    let (hh, _) = kit.link(right, y + h - px(24.0), &t!("remix.open_page"), Link {
        glyph: Some("link"),
        colour: T::MUTED,
        anchor_e: true,
        key: Some(&format!("open|{}", m.url)),
        ..Default::default()
    });
    if hh.clicked {
        open_url(&m.url);
    }
    let by = y + px(22.0);
    if m.installable {
        let (label, busy_none, ours) = {
            let s = lock(sh);
            let label = s.state.get(&m.url).map(|x| x.0.clone()).unwrap_or_else(|| "download & install".into());
            (label, s.busy_mod.is_none(), s.ours.get(&g.install_dir()).copied().unwrap_or(false))
        };
        if label == "already in" || label == "installed" {
            kit.glyph(right - px(150.0), by + px(17.0), "check", T::OK, 11.0, "w");
            kit.text(right - px(126.0), by + px(17.0), &t!("remix.mod_in"), T::OK, 10.0, false, "w", None);
            // only a mod THIS tool wrote can be taken back out: the record
            // beside it says which files were written and what they replaced
            if ours {
                let remove_tip = t!("remix.remove_tip");
                let (hh, _) = kit.link(right - px(150.0), by + px(46.0), &t!("btn.remove"), Link {
                    glyph: Some("trash"),
                    colour: T::WARN,
                    hot: T::TEXT,
                    tip: &remove_tip,
                    key: Some(&format!("remove|{}", m.url)),
                    ..Default::default()
                });
                if hh.clicked {
                    drop_mod(rt, sh, tx, m, g);
                }
            }
        } else {
            // the state holds English words (compared above); drawn translated
            let shown = match label.as_str() {
                "download & install" => t!("remix.download_install"),
                "working..." => t!("remix.working"),
                "retry" => t!("remix.retry"),
                _ => label.clone(),
            };
            let hb = kit.button(right - px(260.0), by, px(260.0), &shown, Btn {
                glyph: Some("download"),
                kind: if label == "download & install" { BtnKind::Primary } else { BtnKind::Secondary },
                h: Some(px(38.0)),
                size: 10.0,
                enabled: busy_none,
                key: Some(&format!("fetch|{}", m.url)),
                ..Default::default()
            });
            if hb.clicked {
                fetch(rt, sh, tx, m, g);
            }
        }
    } else {
        kit.text(right, by + px(17.0), &t!("remix.from_page"), T::DIM, 9.0, false, "e", None);
    }
    y + h + px(12.0)
}

/// Every other project as a tile; the whole tile opens its page.
fn tiles(kit: &mut Kit, mods: &[Mod], x: f32, y: f32, w: f32) -> f32 {
    if mods.is_empty() {
        return y;
    }
    let cols = (((w + px(14.0)) / px(380.0)).floor() as usize).clamp(1, 3);
    let gap = px(14.0);
    let tw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let th = px(84.0);
    for (i, m) in mods.iter().enumerate() {
        let (col, row) = (i % cols, i / cols);
        let tx = x + col as f32 * (tw + gap);
        let ty = y + row as f32 * (th + gap);
        let id = kit.id_for(Kind::Item, &m.game, Some(&format!("mod|{}|{}", m.game, m.url)));
        let rect = crate::kit::tk_rect(tx, ty, tx + tw, ty + th);
        let hit = kit.hit(id, rect, true, false, CursorIcon::PointingHand);
        kit.rect(tx, ty, tx + tw, ty + th, Some(if hit.hovered { T::SURF2 } else { T::SURF }), None);
        kit.text(tx + px(18.0), ty + px(24.0), &T::fit(&m.game, T::mono(10.0, true), tw - px(56.0)), T::TEXT, 10.0, true, "w", None);
        kit.text(tx + px(18.0), ty + px(46.0), &T::fit(&m.mod_, T::mono(9.0, false), tw - px(36.0)), T::MUTED, 9.0, false, "w", None);
        if !m.note.is_empty() {
            kit.text(tx + px(18.0), ty + px(66.0), &T::fit(&m.note, T::mono(8.0, false), tw - px(36.0)), T::DIM, 8.0, false, "w", None);
        }
        kit.glyph(tx + tw - px(22.0), ty + px(24.0), "link", if hit.hovered { T::AMBER } else { T::DIM }, 10.0, "center");
        kit.register(id, Kind::Link, &m.game, rect, true);
        kit.tip(&hit, &t!("remix.tile_tip"));
        if hit.clicked {
            open_url(&m.url);
        }
    }
    let rows = mods.len().div_ceil(cols);
    y + rows as f32 * (th + gap) + px(8.0)
}


fn fetch(rt: &Rt, sh: &Arc<Mutex<Shared>>, tx: &Sender<Msg>, m: &Mod, g: &G) {
    let (sh, tx, m, g) = (sh.clone(), tx.clone(), m.clone(), g.clone());
    rt.run(move |st, rsh| {
        if lock(&sh).busy_mod.is_some() {
            return;
        }
        if st.game.busy {
            // an install, uninstall or DLSS update is writing somewhere; a mod
            // unpacked into the same folder meanwhile races it
            let rt::St { game, app, .. } = st;
            dlss5_ctl::View::info(&mut Win::new(rsh, Some(game), app), &t!("title.remix"), &t!("ask.wait_job"));
            return;
        }
        {
            let mut s = lock(&sh);
            s.busy_mod = Some(m.url.clone());
            s.state.insert(m.url.clone(), ("working...".into(), T::AMBER));
        }
        st.game.busy = true;
        st.game.action = "remix".into();
        st.game.job_game = Some(g.r().clone());
        let core = rsh.core.clone();
        let handle = rsh.handle.clone();
        let dir = g.install_dir();
        spawn(&rsh.ctx, &tx, move || {
            // Two shapes reach "prog": (bytes, bytes) from the download, and
            // (percent, "unpacking i/n") while it unpacks. One line per 5
            // percent, not one per 256 KB chunk.
            let mut said_pct: i64 = -1;
            let mut said_at: Option<Instant> = None;
            let game = m.game.clone();
            let mut cb = |what: &str, args: Vec<V>| -> dlss5_ctl_game::PyResult<V> {
                match what {
                    "log" => {
                        let t = args.first().and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                        handle.write(&t, Tag::Plain);
                    }
                    "prog" => {
                        let done = args.first().cloned().unwrap_or(V::Null);
                        let total = args.get(1).cloned().unwrap_or(V::Null);
                        let (pct, text) = if let Some(t) = total.as_str() {
                            (done.as_f64().unwrap_or(0.0) as i64, format!("{game}: {t}"))
                        } else {
                            let (d, t) = (done.as_f64().unwrap_or(0.0), total.as_f64().unwrap_or(0.0));
                            let pct = if t != 0.0 { (d * 100.0 / t).floor() as i64 } else { 0 };
                            (pct, format!("{game}: {pct}%  {} / {}", dlss5_net::net::human(d), dlss5_net::net::human(t)))
                        };
                        let recent = said_at.map(|a| a.elapsed() < Duration::from_secs(2)).unwrap_or(false);
                        if pct == said_pct || (pct < 100 && pct - said_pct < 5 && recent) {
                            return Ok(V::Null);
                        }
                        said_pct = pct;
                        said_at = Some(Instant::now());
                        handle.write(&text, Tag::Plain);
                    }
                    _ => {}
                }
                Ok(V::Null)
            };
            let r = core.call_with("remixdl.install", vec![json!(m.url), json!(dir)], &mut cb);
            let msg = match r {
                Ok(written) => {
                    let n = written.as_array().map(|a| a.len()).unwrap_or(0);
                    Msg::Done(m.clone(), true, format!("{}: installed, {n} files - rescan and the game comes up on the remix route", m.game))
                }
                Err(e) if e.cls == "NotAModError" => Msg::Done(m.clone(), false, format!("{}: {}", m.game, e.msg)),
                Err(e) => {
                    let _ = core.call("log.exception", vec![json!("fetching a remix mod")]);
                    Msg::Done(m.clone(), false, format!("{}: {}: {}", m.game, e.cls, e.msg))
                }
            };
            vec![msg]
        });
    });
}

/// Take a mod this tool installed back out of the game folder.
fn drop_mod(rt: &Rt, sh: &Arc<Mutex<Shared>>, tx: &Sender<Msg>, m: &Mod, g: &G) {
    let (sh, tx, m, g) = (sh.clone(), tx.clone(), m.clone(), g.clone());
    rt.run(move |st, rsh| {
        if lock(&sh).busy_mod.is_some() {
            return;
        }
        let rt::St { game, app, .. } = st;
        if game.busy {
            dlss5_ctl::View::info(&mut Win::new(rsh, Some(&mut *game), &mut *app), &t!("title.remix"), &t!("ask.wait_job"));
            return;
        }
        let core = rsh.core.clone();
        let dir = g.install_dir();
        let rec = core.call("remixdl.installed", vec![json!(dir)]).unwrap_or(V::Null);
        let n = rec.get("files").and_then(|f| f.as_array()).map(|a| a.len()).unwrap_or(0);
        let name = g.name();
        // {mod} is a keyword to the t!/tn! macros: the call itself
        let text = dlss5_i18n::tn("remix.remove_ask", n as i64, &[("mod", &m.mod_), ("game", &name)]);
        if !dlss5_ctl::View::ask(&mut Win::new(rsh, Some(&mut *game), &mut *app), &t!("ask.remove_mod.title"), &text, &t!("btn.remove"), &t!("btn.keep"), true) {
            return;
        }
        {
            let mut s = lock(&sh);
            if s.busy_mod.is_some() {
                return;
            }
            s.busy_mod = Some(m.url.clone());
            s.dropped = Some(m.url.clone());
            s.state.insert(m.url.clone(), ("working...".into(), T::AMBER));
        }
        game.busy = true;
        game.action = "remix".into();
        game.job_game = Some(g.r().clone());
        let handle = rsh.handle.clone();
        spawn(&rsh.ctx, &tx, move || {
            let mut cb = |what: &str, args: Vec<V>| -> dlss5_ctl_game::PyResult<V> {
                if what == "log" {
                    let t = args.first().and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                    handle.write(&t, Tag::Plain);
                }
                Ok(V::Null)
            };
            let msg = match core.call_with("remixdl.remove", vec![json!(dir)], &mut cb) {
                Ok(gone) => {
                    let n = gone.as_array().map(|a| a.len()).unwrap_or(0);
                    Msg::Done(m.clone(), true, format!("{}: the mod is out, {n} files - rescan to see the game's routes again", m.game))
                }
                Err(e) if e.cls == "NotAModError" => Msg::Done(m.clone(), false, format!("{}: {}", m.game, e.msg)),
                Err(e) => {
                    let _ = core.call("log.exception", vec![json!("removing a remix mod")]);
                    Msg::Done(m.clone(), false, format!("{}: {}: {}", m.game, e.cls, e.msg))
                }
            };
            vec![msg]
        });
    });
}
