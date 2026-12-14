//! The library page (core/ui/libpage.py): covers, search, filters, one
//! glance at every game.
//!
//! Immediate mode: everything is drawn from Ctl's state every frame, but
//! what the cards say (counts, visible, card, cover) is worked out once per
//! change - a new redraw generation from the controller (View::refresh), a
//! new query, filter, view or width - because each card asks about nine
//! files. Covers are read by the controller's own jobs (Msg::Cover ->
//! LibraryView::photo); this page only turns the pixels into a texture.
//!
//! Hovering a cover lifts it in the game's own colour and warms the page's
//! glow towards that colour. The glow is 40 flat bands recoloured in place
//! (the Tk lesson: a gradient image rebuilt per frame made scrolling
//! stutter), and hover effects wait while the wheel moves the page.

#![allow(clippy::result_large_err)] // PyErr is a whole Python exception, as in dlss5-ctl

use std::collections::HashMap;
use std::time::{Duration, Instant};

use dlss5_core::py::json::J;
use dlss5_ctl::library::{card_words, Card, CoverEntry, PictureAct, ARCH, FILTERS, SORTS};
use dlss5_ctl::{pstr, G};
use eframe::egui::{self, Align2, CursorIcon, Id, Key, Modifiers, Pos2, Rect};

use dlss5_i18n::{t, tn};
use crate::kit::{tk_rect, Btn, BtnKind, Fld, Kind, Kit, Link, Menu, MenuItem};
use crate::motion::{ease_out, mix, Motion};
use crate::rt::{self, Frame, Rt};
use crate::shell::{Cmd, Page, HIDEABLE};
use crate::theme::{self as T, px, Rgb};

/// A filter tab's word; the controller keeps the English id (libpage.tab_word).
fn tab_word(f: &str) -> String {
    match f {
        "all" => t!("lib.tab_all"),
        "installed" => t!("lib.tab_installed"),
        "working" => t!("lib.tab_working"),
        "needs a look" => t!("lib.tab_look"),
        "update" => t!("lib.tab_update"),
        o => o.to_string(),
    }
}

fn sort_word(key: &str) -> String {
    match key {
        "" => t!("lib.sort_scan"),
        "name" => t!("lib.sort_name"),
        "source" => t!("lib.sort_source"),
        "api" => t!("lib.sort_api"),
        "route" => t!("lib.sort_route"),
        "status" => t!("lib.sort_status"),
        o => SORTS.iter().find(|s| s.0 == o).map(|s| s.1).unwrap_or(o).to_string(),
    }
}

fn arch_word(key: &str) -> String {
    match key {
        "all" => t!("lib.arch_all"),
        "64" => t!("lib.arch_64"),
        "32" => t!("lib.arch_32"),
        o => ARCH.iter().find(|a| a.0 == o).map(|a| a.1).unwrap_or(o).to_string(),
    }
}

fn page_word(p: &str) -> String {
    dlss5_i18n::t_or(&format!("nav.{p}"), p, &[])
}

/// What a menu row does when picked.
#[derive(Clone)]
enum Act {
    Scan(bool),
    PickFolder,
    Search,
    UpdateAll,
    Sort(String),
    Arch(String),
    ToggleHidden,
    ScanOnStart(bool),
    OnlineArt(bool),
    SidebarMenu,
    RailHidden(String, bool),
    Open(G),
    SetHidden(G, bool),
    Remove(G),
    Rename(G),
    NameBack(G),
    OpenFolder(String),
    Picture(G, PictureAct),
    Uninstall(G),
}

/// What the grid was worked out from; a change means work it out again.
#[derive(Clone, PartialEq)]
struct GridKey {
    gen: u64,
    query: String,
    filter: String,
    arch: String,
    show_hidden: bool,
    sort: String,
    desc: bool,
    scanning: bool,
    scan_failed: String,
    cw: i64,
    ch: i64,
    games: usize,
}

/// counts, visible, each card, each cover, each shown name
type Worked = (Vec<(&'static str, i64)>, Vec<G>, Vec<Card>, Vec<Option<CoverEntry>>, Vec<String>);

struct Grid {
    key: GridKey,
    n: Vec<(&'static str, i64)>,
    shown: Vec<G>,
    names: Vec<String>,
    info: Vec<Card>,
    covers: Vec<Option<CoverEntry>>,
    have: bool,
}

impl Grid {
    fn n(&self, k: &str) -> i64 {
        self.n.iter().find(|x| x.0 == k).map(|x| x.1).unwrap_or(0)
    }
}

/// A card as last drawn: what the keyboard and the glow need.
#[derive(Clone)]
struct CardView {
    g: G,
    rect: Rect,
    accent: Rgb,
}

/// One card's lift, animated between two values.
#[derive(Clone, Copy)]
struct Heat {
    from: f64,
    to: f64,
    start: Instant,
    ms: f64,
}

impl Heat {
    fn at(&self) -> f64 {
        let k = (self.start.elapsed().as_secs_f64() * 1000.0 / self.ms).min(1.0);
        self.from + (self.to - self.from) * ease_out(k)
    }
    fn moving(&self) -> bool {
        self.start.elapsed().as_secs_f64() * 1000.0 < self.ms
    }
}

/// The page's own state, apart from the Frame so the draw closure can hold both.
struct Local {
    search: String,
    search_init: bool,
    search_edit: Option<Id>,
    typed_at: Option<Instant>,
    focus_search: bool,
    /// a key reached the page this frame (the shell found no dialog and no
    /// text box with the keyboard): typed characters go to the search box
    type_ok: bool,
    sel: Option<usize>,
    cols: usize,
    cards: Vec<CardView>,
    heat: HashMap<String, Heat>,
    glow_from: (Rgb, f64),
    glow_to: (Rgb, f64),
    glow_start: Option<Instant>,
    /// the selection whose glow starts after a short rest
    rest: Option<(usize, Instant)>,
    grid: Option<Grid>,
    menu: Option<(Id, Vec<Option<Act>>)>,
    /// a card whose menu opens once the cards are known (at the pointer, or by its corner)
    want_card_menu: Option<(usize, Option<Pos2>)>,
    want_scroll: Option<usize>,
    layer_open: bool,
    /// where the view menu opened (the sidebar menu opens there too)
    view_y: f32,
}

pub struct LibraryPage {
    pub rt: Rt,
    frame: Frame,
    loc: Local,
}

impl LibraryPage {
    /// After a language change: the grid's worked-out cards hold the words
    /// of the language they were read in; drop them so the next frame asks again.
    pub fn forget_cache(&mut self) {
        self.loc.grid = None;
    }

    pub fn new(rt: Rt) -> LibraryPage {
        LibraryPage {
            rt,
            frame: Frame::default(),
            loc: Local {
                search: String::new(),
                search_init: false,
                search_edit: None,
                typed_at: None,
                focus_search: false,
                type_ok: false,
                sel: None,
                cols: 1,
                cards: vec![],
                heat: HashMap::new(),
                glow_from: (T::BG, 0.0),
                glow_to: (T::BG, 0.0),
                glow_start: None,
                rest: None,
                grid: None,
                menu: None,
                want_card_menu: None,
                want_scroll: None,
                layer_open: false,
                view_y: 0.0,
            },
        }
    }
}

/// (pad, card w, card h, columns, gap) for this width (libpage.metrics).
///
/// Python kept at least two columns, which at 350% in a narrow window cut
/// the second card off; one column is used when two would not fit whole.
fn metrics(width: f32) -> (f32, f32, f32, usize, f32) {
    let pad = px(44.0);
    let (cw, ch) = (px(176.0), px(264.0));
    let gap_min = px(22.0);
    let room = width - 2.0 * pad;
    let mut cols = ((room + gap_min) / (cw + gap_min)).floor().max(1.0) as usize;
    if cols < 2 && room >= 2.0 * cw + px(8.0) {
        cols = 2;
    }
    let gap = if cols > 1 { (room - cols as f32 * cw) / (cols - 1) as f32 } else { 0.0 };
    (pad, cw, ch, cols, gap)
}

fn colour_of(j: &J) -> Option<Rgb> {
    match j {
        J::Str(s) => Rgb::parse(s),
        _ => None,
    }
}

fn mark(on: bool) -> &'static str {
    if on {
        "\u{2022} "
    } else {
        "  "
    }
}

impl Local {
    // ------------------------------------------------------------ hover and glow
    fn glow_now(&self) -> (Rgb, f64) {
        match self.glow_start {
            Some(t) => {
                let k = ease_out((t.elapsed().as_secs_f64() * 1000.0 / 520.0).min(1.0));
                let (c0, a0) = self.glow_from;
                let (c1, a1) = self.glow_to;
                (mix(c0, c1, k), a0 + (a1 - a0) * k)
            }
            None => self.glow_to,
        }
    }

    fn glow_moving(&self) -> bool {
        self.glow_start.is_some_and(|t| t.elapsed() < Duration::from_millis(520))
    }

    fn start_glow(&mut self, colour: Rgb) {
        self.glow_from = self.glow_now();
        self.glow_to = (colour, 34.0);
        self.glow_start = Some(Instant::now());
    }

    fn heat_of(&self, key: &str) -> f64 {
        self.heat.get(key).map(|h| h.at()).unwrap_or(0.0)
    }

    fn heat_to(&mut self, i: usize, to: f64, ms: f64) {
        let Some(c) = self.cards.get(i) else { return };
        let key = c.g.folder();
        let from = self.heat_of(&key);
        self.heat.insert(key, Heat { from, to, start: Instant::now(), ms });
    }

    fn select(&mut self, i: usize, glow: bool) {
        if i >= self.cards.len() {
            return;
        }
        if let Some(s) = self.sel {
            if s != i && s < self.cards.len() {
                self.heat_to(s, 0.0, 320.0);
            }
        }
        if self.sel != Some(i) || self.heat_of(&self.cards[i].g.folder()) < 1.0 {
            self.heat_to(i, 1.0, 220.0);
        }
        self.sel = Some(i);
        if glow {
            self.rest = Some((i, Instant::now()));
        }
    }

    // ------------------------------------------------------------ the grid's answers
    #[allow(clippy::too_many_arguments)]
    fn work_out(&mut self, rt: &Rt, st: &mut rt::St, key: GridKey) {
        if self.grid.as_ref().is_some_and(|g| g.key == key) {
            return;
        }
        let rt::St { game, ctl, app } = st;
        let b = rt.backend();
        let have = ctl.have_library();
        let (cw, ch) = (key.cw, key.ch);
        let mut w = rt.win(Some(game), app);
        let r = ctl.card_pass(|ctl| -> dlss5_ctl::PyResult<Worked> {
            let n = ctl.counts(&mut w, b)?;
            let shown = ctl.visible(&mut w, b)?;
            let mut info = Vec::with_capacity(shown.len());
            let mut covers = Vec::with_capacity(shown.len());
            let mut names = Vec::with_capacity(shown.len());
            for g in &shown {
                info.push(ctl.card(&mut w, b, g)?);
                covers.push(ctl.cover(&mut w, b, g, cw, ch));
                names.push(ctl.shown_name(b, g));
            }
            Ok((n, shown, info, covers, names))
        });
        let (n, shown, info, covers, names) = match r {
            Ok(x) => x,
            Err(e) => {
                b.log_exception(&format!("drawing the library: {}: {}", e.cls, e.msg));
                (vec![], vec![], vec![], vec![], vec![])
            }
        };
        if self.sel.is_some_and(|s| s >= shown.len()) {
            self.sel = None;
        }
        self.grid = Some(Grid { key, n, shown, names, info, covers, have });
    }

    // ------------------------------------------------------------ draw
    fn draw(&mut self, rt: &Rt, kit: &mut Kit, st: &mut rt::St, cmds: &mut Vec<Cmd>, width: f32) -> f32 {
        let ctx = kit.ctx();
        let (pad, cw, ch, cols, gap) = metrics(width);
        self.cols = cols;
        if !self.search_init {
            self.search_init = true;
            self.search = st.ctl.lib.query.clone();
        }
        // the typed query reaches the controller after a short pause
        if let Some(t) = self.typed_at {
            if t.elapsed() >= Duration::from_millis(120) {
                self.typed_at = None;
                st.ctl.lib.query = self.search.clone();
            } else {
                ctx.request_repaint_after(Duration::from_millis(120) - t.elapsed());
            }
        }
        let lib = &st.ctl.lib;
        let key = GridKey {
            gen: rt.gen("library"),
            query: lib.query.clone(),
            filter: lib.filter.clone(),
            arch: lib.arch.clone(),
            show_hidden: lib.show_hidden,
            sort: lib.sort.clone(),
            desc: lib.sort_desc,
            scanning: lib.scanning,
            scan_failed: lib.scan_failed.clone(),
            cw: cw as i64,
            ch: ch as i64,
            games: lib.all_games.len(),
        };
        self.work_out(rt, st, key);
        self.take_menu_pick(rt, kit, st, cmds);

        // ---- the glow, under everything
        let (gc, ga) = self.glow_now();
        let (bands, gh) = (40, px(340.0));
        for b in 0..bands {
            let y0 = (gh * b as f32 / bands as f32).floor();
            let y1 = (gh * (b + 1) as f32 / bands as f32).floor() + 1.0;
            let k = ga / 255.0 * (1.0 - (b as f64 + 0.5) / bands as f64);
            kit.rect(0.0, y0, width, y1, Some(mix(T::BG, gc, k)), None);
        }

        // ---- the header: title, count, search, add, scan
        let title = t!("title.games");
        let (scan_label, add_label, search_hint) = (t!("btn.scan"), t!("btn.add_game"), t!("lib.search"));
        kit.text(pad, px(50.0), &title, T::TEXT, 22.0, true, "w", None);
        let mut bw = px(132.0).max(T::width(&scan_label, T::mono(11.0, false)) + px(62.0));
        let left = pad + T::width(&title, T::mono(22.0, true)) + px(32.0);
        let hint = T::width(&search_hint, T::mono(10.0, false)) + px(76.0);
        let mut aw = T::width(&add_label, T::mono(11.0, false)) + px(62.0);
        if width - pad - bw - px(12.0) - aw - px(12.0) - left < px(150.0).max(hint) {
            aw = px(46.0);
        }
        // the scan button keeps its word until even the icon-only add would
        // not leave the title room
        if width - pad - bw - px(12.0) - aw < left {
            bw = px(46.0);
        }
        let bx = width - pad - bw;
        let scan = kit.button(bx, px(36.0), bw, if bw > px(46.0) { scan_label.as_str() } else { "" },
                              Btn { glyph: Some("scan"), h: Some(px(44.0)), tip: &t!("tip.scan"), ..Default::default() });
        let ax = bx - px(12.0) - aw;
        let add = kit.button(ax, px(36.0), aw, if aw > px(46.0) { add_label.as_str() } else { "" },
                             Btn { glyph: Some("add"), h: Some(px(44.0)), tip: &t!("tip.add_game"), ..Default::default() });
        // A search box narrower than px(150) is no search box (the 350%
        // check, dlss5-measure-what-the-person-needs): it gets a row of its
        // own under the count line instead.
        let mut fw = px(360.0).min(ax - px(12.0) - left);
        let (fx, fy, dy, count_room);
        if fw >= px(150.0) {
            fx = ax - px(12.0) - fw;
            fy = px(38.0);
            dy = 0.0;
            count_room = fx - px(16.0) - pad;
        } else {
            fw = width - 2.0 * pad;
            fx = pad;
            fy = px(104.0);
            dy = px(56.0);
            // the count line still stops short of the buttons above it
            count_room = ax - px(16.0) - pad;
        }
        if self.focus_search {
            self.focus_search = false;
            if let Some(id) = self.search_edit {
                ctx.memory_mut(|m| m.request_focus(id));
            }
        }
        // a printable key outside a text box starts a search with it
        // A key that reached Page::key this frame means the shell found no
        // dialog and no text box with the keyboard. A character with no key
        // of its own (an IME, a dead-key letter) comes as text alone; it is
        // taken while nothing has the focus and no dialog is up.
        let text_only = ctx.input(|i| {
            !i.events.iter().any(|e| matches!(e, egui::Event::Key { .. }))
                && i.events.iter().any(|e| matches!(e, egui::Event::Text(_)))
        }) && ctx.memory(|m| m.focused()).is_none();
        if (self.type_ok || text_only) && kit.st.top().is_none() && !rt.dialog_open() {
            let typed: String = ctx.input(|i| {
                if i.modifiers.ctrl || i.modifiers.alt {
                    return String::new();
                }
                i.events
                    .iter()
                    .filter_map(|e| if let egui::Event::Text(t) = e { Some(t.clone()) } else { None })
                    .collect::<String>()
            });
            let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
            if !typed.is_empty() {
                if let Some(id) = self.search_edit {
                    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
                    self.search.push_str(&typed);
                    self.typed_at = Some(Instant::now());
                    self.sel = None;
                    ctx.memory_mut(|m| m.request_focus(id));
                    let mut s = egui::text_edit::TextEditState::load(&ctx, id).unwrap_or_default();
                    let end = egui::text::CCursor::new(self.search.chars().count());
                    s.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                    s.store(&ctx, id);
                }
            }
        }
        self.type_ok = false;
        let f = kit.field(fx, fy, fw, &search_hint, &mut self.search, Fld::default());
        self.search_edit = f.edit_id;
        if f.changed {
            self.typed_at = Some(Instant::now());
            self.sel = None;
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        if f.entered && !self.cards.is_empty() {
            if let Some(id) = f.edit_id {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            self.select(0, true);
        }

        let Some(grid) = self.grid.take() else { return 0.0 };
        let lib = &st.ctl.lib;
        let total = grid.n("all");
        let mut said = vec![if grid.shown.len() as i64 != total {
            tn!("lib.count_some", total, shown = grid.shown.len())
        } else {
            tn!("lib.count_all", total)
        }];
        if grid.n("installed") > 0 {
            said.push(t!("lib.count_dlss", n = grid.n("installed")));
        }
        // a scan that stopped says so where the games are, not only in the log
        if !lib.scan_failed.is_empty() && !lib.scanning {
            said.push(lib.scan_failed.clone());
        }
        let line = T::fit(&said.join("  \u{b7}  "), T::mono(10.0, false), (width - 2.0 * pad).min(count_room));
        kit.text(pad + px(2.0), px(84.0), &line, T::MUTED, 10.0, false, "w", None);

        if scan.clicked {
            self.open_scan_menu(kit, st, scan);
        }
        if add.clicked {
            rt.ctl(|c, v, b| c.pick_folder(v, b));
        }

        // ---- the filter tabs; they wrap, nothing else in the header does
        let row0 = px(124.0) + dy;
        let right = width - pad - px(90.0);
        let mut y = row0;
        let mut x = pad;
        let mut tabs = vec![];
        for fl in FILTERS {
            let nf = grid.n(fl);
            if ["working", "needs a look", "update"].contains(&fl) && nf == 0 && lib.filter != fl {
                continue;
            }
            let on = lib.filter == fl;
            let font = T::mono(10.0, on);
            let mut wid = T::width(&tab_word(fl), font);
            let with_n = fl != "all" && nf > 0;
            if with_n {
                wid += px(8.0) + T::width(&nf.to_string(), T::mono(10.0, true));
            }
            if x > pad && x + wid + px(34.0) > right {
                x = pad;
                y += px(36.0);
            }
            tabs.push((fl, x, y, on, nf, with_n, wid));
            x += wid + px(30.0);
        }
        let first_end = tabs.iter().filter(|t| t.2 == row0).map(|t| t.1 + t.6).fold(pad, f32::max);
        let mut clicked_filter = None;
        for (fl, x, y, on, nf, with_n, _wid) in &tabs {
            let font = T::mono(10.0, *on);
            let word = tab_word(fl);
            let lw = T::width(&word, font);
            let rect = tk_rect(x - px(6.0), y - px(14.0), x + lw + px(34.0), y + px(16.0));
            let id = kit.id_for(Kind::Item, &word, Some(&format!("flt|{fl}")));
            let h = kit.hit(id, rect, true, false, CursorIcon::PointingHand);
            let col = if *on { T::AMBER } else if h.hovered { T::TEXT } else { T::MUTED };
            kit.text_font(*x, *y, &word, col.c(), font, "w", None);
            if *with_n {
                let colour = match *fl {
                    "update" => T::AMBER,
                    "needs a look" => T::WARN,
                    "working" => T::OK,
                    _ => T::DIM,
                };
                kit.text(x + lw + px(8.0), *y, &nf.to_string(), colour, 10.0, true, "w", None);
            }
            if *on {
                kit.rect(*x, y + px(13.0), x + lw, y + px(15.0), Some(T::AMBER), None);
            }
            kit.register(id, Kind::Item, &word, rect, true);
            if h.clicked {
                clicked_filter = Some(fl.to_string());
            }
        }
        if let Some(fl) = clicked_filter {
            rt.ctl(move |c, v, _| {
                c.set_filter(v, &fl);
                Ok(())
            });
        }
        // the view menu: architecture, hidden games, sort, scan at start
        let (vh, _) = kit.link(width - pad, row0, &t!("lib.view"), Link { glyph: Some("more"), anchor_e: true, tip: &t!("lib.view_tip"), ..Default::default() });
        if vh.clicked {
            self.open_view_menu(rt, kit, &grid, st, vh.id, row0 + px(20.0));
        }
        let mut last_row = y;
        if lib.arch != "all" || lib.show_hidden || !lib.sort.is_empty() {
            let mut bits = vec![];
            if lib.arch != "all" {
                bits.push(arch_word(&lib.arch));
            }
            if lib.show_hidden {
                bits.push(t!("lib.hidden_shown"));
            }
            if !lib.sort.is_empty() {
                let desc = if lib.sort_desc { format!(" {}", t!("lib.sort_desc")) } else { String::new() };
                bits.push(t!("lib.sort_by", label = sort_word(&lib.sort)) + &desc);
            }
            let s = bits.join("  \u{b7}  ");
            let bw = T::width(&s, T::mono(9.0, false));
            if first_end + px(16.0) <= right - bw {
                kit.text(right, row0, &s, T::DIM, 9.0, false, "e", None);
            } else {
                // under the tabs, where it cannot sit on one
                last_row += px(30.0);
                kit.text(width - pad, last_row, &T::fit(&s, T::mono(9.0, false), width - 2.0 * pad), T::DIM, 9.0, false, "e", None);
            }
        }
        // the scanning line: a short bar travelling across
        if lib.scanning {
            let by = last_row + px(26.0);
            kit.rect(pad, by, width - pad, by + px(2.0), Some(T::SURF), None);
            if !kit.st.motion.busy("lib-sweep") {
                kit.st.motion.run("lib-sweep", 1400);
            }
            let k = kit.st.motion.at("lib-sweep").unwrap_or(0.0) as f32;
            let span = (width - 2.0 * pad - px(120.0)).max(0.0);
            let bx = pad + span * k;
            kit.rect(bx, by, bx + px(120.0), by + px(2.0), Some(T::AMBER), None);
        }
        let top = px(150.0) + dy + (last_row - row0);

        // ---- the grid
        self.layer_open = kit.st.top().is_some();
        let h = if grid.shown.is_empty() {
            self.cards.clear();
            self.empty(rt, kit, st, &grid, top, width)
        } else {
            self.grid_draw(rt, kit, &grid, top, pad, cw, ch, cols, gap)
        };
        // keyboard asks, handled where the cards are known
        if let Some(i) = self.want_scroll.take() {
            if let Some(c) = self.cards.get(i) {
                let vis = kit.visible();
                if c.rect.min.y < vis.min.y + px(20.0) || c.rect.max.y > vis.max.y - px(20.0) {
                    cmds.push(Cmd::ScrollTo((c.rect.min.y - px(160.0)).max(0.0)));
                }
            }
        }
        if let Some((i, at)) = self.want_card_menu.take() {
            if let Some(c) = self.cards.get(i).cloned() {
                let at = at.unwrap_or(Pos2::new(c.rect.min.x + px(24.0), c.rect.min.y + px(24.0)));
                self.open_card_menu(rt, kit, st, &c.g, at.x, at.y);
            }
        }
        // the glow follows a selection that rested a moment
        if let Some((i, t)) = self.rest {
            if t.elapsed() >= Duration::from_millis(90) {
                self.rest = None;
                if self.sel == Some(i) {
                    if let Some(c) = self.cards.get(i) {
                        let a = c.accent;
                        self.start_glow(a);
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(90) - t.elapsed());
            }
        }
        if self.glow_moving() || self.heat.values().any(|h| h.moving()) {
            ctx.request_repaint_after(Motion::FRAME);
        }
        self.grid = Some(grid);
        h
    }

    #[allow(clippy::too_many_arguments)]
    fn grid_draw(&mut self, rt: &Rt, kit: &mut Kit, grid: &Grid, top: f32, pad: f32, cw: f32, ch: f32, cols: usize, gap: f32) -> f32 {
        let ctx = kit.ctx();
        let vis = kit.visible();
        let scrolling = kit.st.motion.busy("scroll");
        // Tk lights a card on <Enter>, which needs the pointer to move: cards
        // drawn under a pointer that stays still (the click on 'find my
        // games' sits where the first card lands) are not selected
        let moved = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_))));
        let row_h = ch + px(64.0);
        let mut cards = Vec::with_capacity(grid.shown.len());
        let mut hovered = None;
        let mut open = None;
        let mut menu_at = None;
        for (i, g) in grid.shown.iter().enumerate() {
            let (r, col) = (i / cols, i % cols);
            let x = (pad + col as f32 * (cw + gap)).floor();
            let y = top + r as f32 * row_h;
            let info = &grid.info[i];
            let cov = grid.covers[i].as_ref();
            let accent = cov.and_then(|c| colour_of(&c.accent)).unwrap_or(T::AMBER);
            let rect = tk_rect(x - px(4.0), y - px(4.0), x + cw + px(4.0), y + ch + px(50.0));
            cards.push(CardView { g: g.clone(), rect, accent });
            // only the cards on screen (and a row around it) are drawn
            if rect.max.y < vis.min.y - row_h || rect.min.y > vis.max.y + row_h {
                continue;
            }
            let name = grid.names.get(i).cloned().unwrap_or_else(|| g.name());
            let id = kit.id_for(Kind::Item, &name, Some(&format!("card|{}", g.folder())));
            let hit = kit.hit(id, rect, true, false, CursorIcon::PointingHand);
            let heat = self.heat_of(&g.folder());
            let ring = mix(T::BG, accent, heat);
            if heat > 0.02 {
                kit.rect_w(x - px(4.0), y - px(4.0), x + cw + px(4.0), y + ch + px(4.0), None, Some(ring), px(2.0));
                let mid = kit.id_for(Kind::Mark, "focus ring", Some(&format!("ring|{}", g.folder())));
                kit.register(mid, Kind::Mark, "focus ring", rect, false);
            }
            let mut drew = false;
            if let Some(c) = cov {
                if c.kind == "cover" {
                    let levels: Vec<String> = if info.dim { c.dim.iter().cloned().collect() } else { c.levels.clone() };
                    if !levels.is_empty() {
                        let k = (heat * (levels.len() - 1) as f64).round() as usize;
                        if let Some((tex, _, _)) = rt.pic(&ctx, &levels[k.min(levels.len() - 1)]) {
                            kit.image(tex, x, y, cw, ch, Align2::LEFT_TOP);
                            drew = true;
                        }
                    }
                }
            }
            if !drew {
                kit.rect(x, y, x + cw, y + ch, Some(T::SURF), None);
                let icon = cov.filter(|c| c.kind == "icon").and_then(|c| c.levels.first());
                match icon.and_then(|k| rt.pic(&ctx, k)) {
                    Some((tex, iw, ih)) => kit.image(tex, x + cw / 2.0, y + ch / 2.0 - px(12.0), iw, ih, Align2::CENTER_CENTER),
                    None => {
                        kit.glyph(x + cw / 2.0, y + ch / 2.0 - px(12.0), "game", T::LINE, 30.0, "center");
                    }
                }
            }
            if drew && heat <= 0.02 {
                // a hairline holds dark covers off the dark ground
                kit.rect(x, y, x + cw - px(1.0), y + ch - px(1.0), None, Some(T::LINE));
            }
            let mut colour = Rgb::parse(info.colour).unwrap_or(T::MUTED);
            let name_col = if info.dim { T::DIM } else { T::TEXT };
            let mut nx = x;
            // installed is the one status worth seeing from across the room
            let installed_ok = pstr(&info.status) == "installed";
            if installed_ok {
                colour = T::OK;
            } else if !info.dot && colour == T::MUTED {
                colour = T::DIM;
            }
            if info.dot {
                // square markers: the terminal's sharp corners
                kit.rect(x, y + ch + px(15.0), x + px(8.0), y + ch + px(23.0), Some(colour), None);
                nx = x + px(16.0);
            }
            let nf = T::mono(10.0, true);
            kit.text_font(nx, y + ch + px(19.0), &T::fit(&name, nf, x + cw - nx), mix(name_col, accent, heat).c(), nf, "w", None);
            let status = card_words(&pstr(&info.status));
            if !status.is_empty() && installed_ok {
                kit.rect(x, y + ch + px(38.0), x + px(6.0), y + ch + px(44.0), Some(T::OK), None);
                kit.text(x + px(13.0), y + ch + px(41.0), &T::fit(&status, T::mono(8.0, false), cw - px(13.0)), colour, 8.0, false, "w", None);
            } else if !status.is_empty() {
                kit.text(x, y + ch + px(41.0), &T::fit(&status, T::mono(8.0, false), cw), colour, 8.0, false, "w", None);
            }
            kit.register(id, Kind::Item, &name, rect, true);
            // not while the wheel moves the page: every cover passing under
            // the pointer would light up and pull the glow along
            if hit.hovered && !scrolling && moved {
                hovered = Some(i);
            }
            if hit.clicked {
                open = Some(g.clone());
            }
            if hit.right {
                let at = ctx.input(|i| i.pointer.interact_pos()).map(|p| kit.view.from_screen(p));
                menu_at = Some((g.clone(), at.unwrap_or(rect.min)));
            }
        }
        self.cards = cards;
        // a card that is not the selection settles back (a search, a new
        // view or a moved pointer left it lifted)
        for i in 0..self.cards.len() {
            if Some(i) != self.sel && self.heat.get(&self.cards[i].g.folder()).is_some_and(|h| h.to > 0.0) {
                self.heat_to(i, 0.0, 320.0);
            }
        }
        if let Some(i) = hovered {
            if self.sel != Some(i) {
                self.select(i, true);
            }
        }
        if let Some(g) = open {
            rt.ctl(move |_, v, _| {
                v.open_game(&g);
                Ok(())
            });
        }
        if let Some((g, at)) = menu_at {
            if let Some(i) = self.cards.iter().position(|c| c.g.is(&g)) {
                self.select(i, true);
            }
            if let Some(i) = self.cards.iter().position(|c| c.g.is(&g)) {
                self.want_card_menu = Some((i, Some(at)));
            }
        }
        let rows = grid.shown.len().div_ceil(cols);
        let foot = top + rows as f32 * row_h + px(10.0);
        // only what the person can act on: games that are hidden, and where to get them back
        let lib_hidden = grid.n("hidden");
        if lib_hidden > 0 && !grid.key.show_hidden {
            kit.text(pad, foot, &tn!("lib.hidden", lib_hidden), T::DIM, 9.0, false, "w", None);
        }
        foot + px(40.0)
    }

    fn empty(&mut self, rt: &Rt, kit: &mut Kit, st: &mut rt::St, grid: &Grid, top: f32, width: f32) -> f32 {
        let pad = px(44.0);
        let room = width - 2.0 * pad;
        if !grid.have {
            if st.ctl.lib.scanning {
                let r = wrapped(kit, pad, top + px(40.0), &t!("lib.finding"), T::TEXT, 14.0, true, room);
                wrapped(kit, pad, (top + px(74.0)).max(r + px(18.0)), &t!("lib.finding_where"),
                        T::MUTED, 10.0, false, room);
                return top + px(200.0);
            }
            let r = wrapped(kit, pad, top + px(40.0), &t!("lib.empty_title"), T::TEXT, 16.0, true, room);
            let r = wrapped(kit, pad, (top + px(76.0)).max(r + px(22.0)),
                            &t!("lib.empty_text"), T::MUTED, 10.0, false, room);
            let y = (top + px(110.0)).max(r + px(20.0));
            // measured: the words differ per language, the English sizes are the floor
            let (find_label, add_label) = (t!("btn.find_games"), t!("btn.add_game"));
            let find_w = px(240.0).max(T::width(&find_label, T::mono(11.0, true)) + px(62.0));
            let add_w = px(220.0).max(T::width(&add_label, T::mono(11.0, false)) + px(62.0));
            let find = kit.button(pad, y, find_w, &find_label, Btn { glyph: Some("search"), kind: BtnKind::Primary, ..Default::default() });
            // the second button goes under the first when the row has no room
            let (ax, ay) = if pad + find_w + px(12.0) + add_w <= width - pad { (pad + find_w + px(12.0), y) } else { (pad, y + px(58.0)) };
            let add = kit.button(ax, ay, add_w, &add_label, Btn { glyph: Some("add"), ..Default::default() });
            if find.clicked {
                rt.ctl(|c, v, _| {
                    c.scan(v, true);
                    Ok(())
                });
            }
            if add.clicked {
                rt.ctl(|c, v, b| c.pick_folder(v, b));
            }
            let mut y = ay + px(90.0);
            for (line, colour) in [(t!("lib.best_1"), T::DIM), (t!("lib.best_2"), T::DIM), (t!("lib.best_3"), T::AMBER)] {
                let r = wrapped(kit, pad, y, &line, colour, 9.0, false, room);
                y = (y + px(22.0)).max(r + px(12.0));
            }
            return y + px(60.0);
        }
        let lib = &st.ctl.lib;
        let q = lib.query.trim().to_string();
        let hidden = grid.n("hidden");
        let msg = if !q.is_empty() {
            t!("lib.no_match", q = q)
        } else if lib.filter != "all" {
            t!("lib.no_filter", filter = tab_word(&lib.filter))
        } else if hidden > 0 && !lib.show_hidden {
            tn!("lib.all_hidden", hidden)
        } else {
            t!("lib.no_view")
        };
        kit.text(pad, top + px(40.0), &T::fit(&msg, T::mono(12.0, false), room), T::MUTED, 12.0, false, "w", None);
        let (reset, _) = kit.link(pad, top + px(76.0), &t!("lib.show_all"), Link { glyph: Some("refresh"), colour: T::AMBER, hot: T::TEXT, ..Default::default() });
        if reset.clicked {
            self.search.clear();
            self.typed_at = None;
            rt.ctl(|c, v, _| {
                c.lib.filter = "all".into();
                c.lib.arch = "all".into();
                c.lib.show_hidden = false;
                c.lib.query = String::new();
                v.refresh("library", false);
                Ok(())
            });
        }
        // A row of its own, and only when a search found nothing: that is
        // the moment a game the scanners do not know about is being looked
        // for (#374).
        if !q.is_empty() {
            let (add, _) = kit.link(pad, top + px(106.0), &t!("lib.add_link"),
                                    Link { glyph: Some("add"), tip: &t!("lib.add_tip"), ..Default::default() });
            if add.clicked {
                rt.ctl(|c, v, b| c.pick_folder(v, b));
            }
            return top + px(190.0);
        }
        top + px(160.0)
    }

    // ------------------------------------------------------------ menus
    fn open(&mut self, kit: &mut Kit, owner: Id, x: f32, y: f32, items: Vec<(String, Option<Act>)>, mut m: Menu) {
        // as many rows as the page shows below or above the place (at 350%
        // a 16-row menu under the view link showed one row; the rest scroll)
        let vis = kit.visible();
        let below = ((vis.max.y - y - px(16.0)) / px(34.0)).floor().max(0.0) as usize;
        let above = ((y - vis.min.y - px(58.0)) / px(34.0)).floor().max(0.0) as usize;
        m.max_rows = m.max_rows.min(below.max(above)).max(3);
        let rows = items.iter().map(|(l, a)| if a.is_none() && l.is_empty() { None } else { MenuItem::new(l.clone()) }).collect();
        self.menu = Some((owner, items.into_iter().map(|(_, a)| a).collect()));
        kit.menu(owner, x, y, rows, m);
    }

    fn open_scan_menu(&mut self, kit: &mut Kit, st: &rt::St, scan: crate::kit::Hit) {
        let Some(owner) = scan.id else { return };
        let mut items = vec![
            (t!("lib.menu_rescan"), Some(Act::Scan(false))),
            (t!("lib.menu_full"), Some(Act::Scan(true))),
            (t!("lib.menu_add"), Some(Act::PickFolder)),
            (t!("lib.menu_search"), Some(Act::Search)),
        ];
        // the number update all acts on, not the update tab's (#anti-cheat cards stay)
        if let Ok((todo, _)) = st.ctl.update_targets() {
            if !todo.is_empty() {
                items.push((t!("lib.menu_update_all", n = todo.len()), Some(Act::UpdateAll)));
            }
        }
        let r = scan.rect;
        self.open(kit, owner, r.max.x - px(380.0), r.max.y + px(4.0), items,
                  Menu { opener: Some(owner), width: Some(px(380.0)), ..Default::default() });
    }

    fn open_view_menu(&mut self, rt: &Rt, kit: &mut Kit, grid: &Grid, st: &rt::St, owner: Option<Id>, y: f32) {
        let Some(owner) = owner else { return };
        let b = rt.backend();
        let lib = &st.ctl.lib;
        let mut items: Vec<(String, Option<Act>)> = vec![];
        for (key, _label) in SORTS {
            let m = if !key.is_empty() && key == lib.sort {
                format!("  {}", if lib.sort_desc { t!("lib.sort_desc") } else { t!("lib.sort_asc") })
            } else {
                String::new()
            };
            items.push((t!("lib.sort", label = sort_word(key)) + &m, Some(Act::Sort(key.into()))));
        }
        items.push((String::new(), None));
        for (key, _label) in ARCH {
            items.push((format!("{}{}", mark(lib.arch == key), arch_word(key)), Some(Act::Arch(key.into()))));
        }
        items.push((String::new(), None));
        let nh = grid.n("hidden");
        items.push((if lib.show_hidden { t!("lib.hidden_hide", n = nh) } else { t!("lib.hidden_show", n = nh) }, Some(Act::ToggleHidden)));
        let at_start = b.prefs_get("scan_on_start").map(|v| v.truthy()).unwrap_or(true);
        items.push((format!("{}{}", mark(at_start), t!("lib.scan_on_start")), Some(Act::ScanOnStart(!at_start))));
        // the one setting that sends something, so it says so where it is switched
        let online = matches!(b.prefs_get("online_art"), Some(J::Bool(true)));
        items.push((format!("{}{}", mark(online), t!("lib.online_art")), Some(Act::OnlineArt(!online))));
        let hidden = rt.rail_hidden();
        let shown: Vec<String> = HIDEABLE.iter().copied().filter(|p| !hidden.contains(*p)).map(page_word).collect();
        let pages = if shown.is_empty() { t!("lib.sidebar_none") } else { shown.join(", ") };
        items.push((t!("lib.sidebar", pages = pages), Some(Act::SidebarMenu)));
        let vx2 = kit.visible().max.x;
        self.view_y = y;
        self.open(kit, owner, vx2 - px(44.0) - px(400.0), y, items,
                  Menu { opener: Some(owner), width: Some(px(400.0)), max_rows: 16, ..Default::default() });
    }

    fn open_sidebar_menu(&mut self, rt: &Rt, kit: &mut Kit, y: f32) {
        let hidden = rt.rail_hidden();
        let items = HIDEABLE
            .iter()
            .map(|p| {
                let off = hidden.contains(*p);
                (format!("{}{}", mark(!off), t!("lib.in_sidebar", page = page_word(p))), Some(Act::RailHidden(p.to_string(), !off)))
            })
            .collect();
        let vx2 = kit.visible().max.x;
        let owner = Id::unique("library-sidebar-menu");
        self.open(kit, owner, vx2 - px(44.0) - px(400.0), y, items, Menu { width: Some(px(400.0)), ..Default::default() });
    }

    fn open_card_menu(&mut self, rt: &Rt, kit: &mut Kit, st: &mut rt::St, g: &G, x: f32, y: f32) {
        let b = rt.backend();
        let hid = st.ctl.hidden(b).contains(&g.folder());
        // One way out of the list. A game added by hand leaves the list of
        // added folders; a scanned one would come back with the next scan, so
        // removing it hides it, and the label says so. Nothing on disk moves.
        let out = if hid {
            (t!("lib.card_unhide"), Some(Act::SetHidden(g.clone(), false)))
        } else if st.ctl.added_by_hand(g) {
            (t!("lib.card_remove"), Some(Act::Remove(g.clone())))
        } else {
            (t!("lib.card_hide"), Some(Act::Remove(g.clone())))
        };
        let mut items: Vec<(String, Option<Act>)> = vec![
            (t!("lib.card_open"), Some(Act::Open(g.clone()))),
            out,
            (t!("lib.card_folder"), Some(Act::OpenFolder(g.install_dir()))),
            (String::new(), None),
            (t!("lib.card_rename"), Some(Act::Rename(g.clone()))),
        ];
        if st.ctl.renamed(b, g) {
            items.push((t!("lib.card_name_back"), Some(Act::NameBack(g.clone()))));
        }
        match st.ctl.picture_items(b, g) {
            Ok(p) => items.extend(p.into_iter().map(|(l, a)| (l, Some(Act::Picture(g.clone(), a))))),
            Err(e) => b.log_exception(&format!("the picture menu: {}: {}", e.cls, e.msg)),
        }
        if g.installed() {
            // the install comes out from here too, without opening the
            // game's settings (#259); "uninstall" alone reads as the game
            items.push((String::new(), None));
            items.push((t!("lib.card_uninstall"), Some(Act::Uninstall(g.clone()))));
        }
        // as wide as its longest row: Russian and Spanish rows ran past 300 px
        let w = items.iter().map(|(l, _)| T::width(l, T::mono(10.0, false)) + px(48.0)).fold(px(300.0), f32::max);
        let owner = Id::unique("library-card-menu");
        self.open(kit, owner, x, y, items, Menu { width: Some(w), max_rows: 12, ..Default::default() });
    }

    fn take_menu_pick(&mut self, rt: &Rt, kit: &mut Kit, _st: &mut rt::St, cmds: &mut Vec<Cmd>) {
        let Some((owner, _)) = &self.menu else { return };
        let owner = *owner;
        let Some(i) = kit.st.take_pick(owner) else {
            if !kit.st.is_open(&format!("menu{:?}", owner)) {
                self.menu = None;
            }
            return;
        };
        let acts = self.menu.take().map(|m| m.1).unwrap_or_default();
        let Some(Some(act)) = acts.get(i).cloned() else { return };
        match act {
            Act::Scan(full) => rt.ctl(move |c, v, _| {
                c.scan(v, full);
                Ok(())
            }),
            Act::PickFolder => rt.ctl(|c, v, b| c.pick_folder(v, b)),
            Act::Search => self.focus_search = true,
            Act::UpdateAll => rt.ctl(|c, v, _| c.update_all(v)),
            Act::Sort(k) => rt.ctl(move |c, v, b| c.set_sort(v, b, &k)),
            Act::Arch(k) => rt.ctl(move |c, v, b| c.set_arch(v, b, &k)),
            Act::ToggleHidden => rt.ctl(|c, v, _| {
                c.lib.show_hidden = !c.lib.show_hidden;
                v.refresh("library", false);
                Ok(())
            }),
            Act::ScanOnStart(on) => rt.ctl(move |_, _, b| b.prefs_set("scan_on_start", &J::Bool(on))),
            Act::OnlineArt(on) => rt.ctl(move |c, v, b| c.set_online_art(v, b, on)),
            Act::SidebarMenu => {
                let y = self.view_y;
                self.open_sidebar_menu(rt, kit, y);
            }
            Act::RailHidden(p, hide) => {
                cmds.push(Cmd::SetRailHidden(p, hide));
            }
            Act::Open(g) => rt.ctl(move |_, v, _| {
                v.open_game(&g);
                Ok(())
            }),
            Act::SetHidden(g, h) => rt.ctl(move |c, v, b| c.set_hidden(v, b, &g, h)),
            Act::Remove(g) => rt.ctl(move |c, v, b| c.remove_game(v, b, &g)),
            Act::NameBack(g) => rt.ctl(move |c, v, b| c.rename_game(v, b, &g, "")),
            // the question waits on the controller thread, never on the frame
            Act::Rename(g) => rt.run(move |st, sh| {
                let b = sh.backend.clone();
                let shown = st.ctl.shown_name(&*b, &g);
                let auto = *sh.auto_answer.lock().unwrap_or_else(|e| e.into_inner());
                let name = if auto.is_some() {
                    None
                } else {
                    sh.handle.ask_text(&t!("lib.rename_title", game = shown), &t!("lib.rename_body", original = g.name()), &shown)
                };
                if let Some(n) = name {
                    let rt::St { game, ctl, app } = st;
                    let mut w = rt::Win::new(sh, Some(game), app);
                    if let Err(e) = ctl.rename_game(&mut w, &*b, &g, &n) {
                        b.log_exception(&format!("renaming a game: {}: {}", e.cls, e.msg));
                    }
                }
            }),
            Act::OpenFolder(p) => rt.run(move |_, _| {
                let _ = crate::dialogs::open_url(&p);
            }),
            Act::Picture(g, a) => rt.ctl(move |c, v, _| c.picture_pick(v, &g, a)),
            Act::Uninstall(g) => {
                rt.ctl(move |_, v, _| {
                    v.open_game(&g);
                    Ok(())
                });
                rt.game(|gc, v| gc.uninstall(v));
            }
        }
    }
}

/// Tk's create_text anchored "w" at (x, y), wrapped to `room` when it does
/// not fit on one line (at 350% the empty state's lines are wider than the
/// window); the first line keeps its place. The bottom back.
#[allow(clippy::too_many_arguments)]
fn wrapped(kit: &Kit, x: f32, y: f32, s: &str, colour: Rgb, size: f32, bold: bool, room: f32) -> f32 {
    let font = T::mono(size, bold);
    if T::width(s, font) <= room {
        return kit.text(x, y, s, colour, size, bold, "w", None).max.y;
    }
    let half = kit.measure("Ag", font, None).height() / 2.0;
    kit.text(x, y - half, s, colour, size, bold, "nw", Some(room)).max.y
}

impl Page for LibraryPage {
    fn name(&self) -> &str {
        "library"
    }
    fn relabel(&mut self) {
        self.forget_cache();
    }
    fn rail(&self) -> usize {
        0
    }
    fn draw(&mut self, kit: &mut Kit, cmds: &mut Vec<Cmd>, width: f32) -> f32 {
        let rt = self.rt.clone();
        let _ = rt.inbox("library"); // a refresh is a new generation (rt.gen)
        let loc = &mut self.loc;
        self.frame.draw(&rt, kit, |kit, st| loc.draw(&rt, kit, st, cmds, width))
    }
    fn shown(&mut self) {
        self.loc.sel = None;
    }
    fn key(&mut self, key: Key, mods: Modifiers) -> bool {
        let l = &mut self.loc;
        if l.layer_open {
            return false;
        }
        let n = l.cards.len();
        let d: Option<i64> = match key {
            Key::ArrowLeft => Some(-1),
            Key::ArrowRight => Some(1),
            Key::ArrowUp => Some(-(l.cols as i64)),
            Key::ArrowDown => Some(l.cols as i64),
            _ => None,
        };
        if let Some(d) = d {
            if n == 0 {
                return false;
            }
            let i = match l.sel {
                None => 0,
                Some(s) => (s as i64 + d).clamp(0, n as i64 - 1) as usize,
            };
            l.select(i, true);
            l.want_scroll = Some(i);
            return true;
        }
        if key == Key::Enter {
            if let Some(s) = l.sel.filter(|s| *s < n) {
                let g = l.cards[s].g.clone();
                self.rt.ctl(move |_, v, _| {
                    v.open_game(&g);
                    Ok(())
                });
                return true;
            }
            return false;
        }
        // the right-click menu from the keyboard: Shift+F10 or the Menu key
        if (key == Key::Menu || (key == Key::F10 && mods.shift)) && n > 0 {
            let i = l.sel.filter(|s| *s < n).unwrap_or(0);
            l.select(i, true);
            l.want_card_menu = Some((i, None));
            return true;
        }
        if mods.ctrl && key == Key::F {
            l.focus_search = true;
            return true;
        }
        // 'add a game' from the keyboard; the folder dialog opens on the
        // controller thread, never inside the key
        if mods.ctrl && key == Key::O {
            self.rt.ctl(|c, v, b| c.pick_folder(v, b));
            return true;
        }
        if !mods.ctrl && !mods.alt {
            l.type_ok = true;
        }
        false
    }
}
