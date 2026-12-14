//! core/ui/palette.py: Ctrl+K and the What's new card - two overlays the
//! shell opens over the page.
//!
//! The palette is one search box over everything a person can go to: the
//! pages, the games by name, what the game page on screen can do right now
//! (the same controller calls its buttons make) and the help menu's rows.
//! The card names what 3.0 added, once, the first start after an update.
//!
//! Both sit on the kit's layer stack, so they close the way every other
//! panel does: Esc, a click outside, the control that opened them (a second
//! Ctrl+K). Rows carry an id the app acts on ("page:dlss", "game:3",
//! "act:play", "help:doctor"); the shell handles "page:" and "palette".

use std::sync::Mutex;

use dlss5_ctl_game::{truthy, V};
use dlss5_i18n::t;
use eframe::egui::{self, CursorIcon, Id, Key, LayerId, Modifiers, Order, Rect, Sense, Ui, UiBuilder};

use crate::kit::{self, Area, Fld, Kind, Kit, KitState, Link, View};
use crate::rt::{Rt, St, UiCmd};
use crate::shell::Question;
use crate::theme::{self as T, px};

/// The version the What's new card describes (palette.WHATS_NEW).
pub const WHATS_NEW: &str = "3.0";

pub const PALETTE_TAG: &str = "palette";
pub const CARD_TAG: &str = "whatsnew";

// ================================================================ rows

/// One palette row (palette.Item); `id` is what a pick answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub glyph: String,
    pub label: String,
    pub hint: String,
    pub id: String,
    /// listed only once something is typed (the games)
    pub searched: bool,
}

impl Item {
    pub fn new(glyph: &str, label: &str, hint: &str, id: &str) -> Item {
        Item { glyph: glyph.into(), label: label.into(), hint: hint.into(), id: id.into(), searched: false }
    }
}

/// palette.matches: every word of the query inside the label, case ignored.
/// A label that starts with the query first, then one with a word that
/// starts with its first word, then the rest - each in the order it came.
pub fn matches(items: &[Item], query: &str, limit: usize) -> Vec<Item> {
    let q = query.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    if q.is_empty() {
        return items.iter().filter(|x| !x.searched).take(limit).cloned().collect();
    }
    let words: Vec<&str> = q.split(' ').collect();
    let mut ranked: Vec<(u8, usize, &Item)> = vec![];
    for (i, x) in items.iter().enumerate() {
        let low = x.label.to_lowercase();
        if !words.iter().all(|w| low.contains(w)) {
            continue;
        }
        let rank = if low.starts_with(&q) {
            0
        } else if low.split_whitespace().any(|p| p.starts_with(words[0])) {
            1
        } else {
            2
        };
        ranked.push((rank, i, x));
    }
    ranked.sort_by_key(|r| (r.0, r.1));
    ranked.into_iter().take(limit).map(|r| r.2.clone()).collect()
}

// ================================================================ the hook

/// What GAME_ACTIONS decide on (palette.game_facts).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GameFacts {
    pub installed: bool,
    pub video: bool,
    pub busy: bool,
    pub autopilot: bool,
    pub entering: bool,
    pub ok: bool,
    pub stale: i64,
    pub launching: bool,
    pub any_busy: bool,
    /// 3.0: the page's offers (repair_offer, rollback_offer, bench_offer,
    /// clip_offer) and whether the settings code row is there
    pub repair: bool,
    pub rollback: bool,
    pub bench: bool,
    pub clip: bool,
    pub code: bool,
}

/// One thing the game page can do, as a palette row: `label` and `shown`
/// read the facts, `run` makes the call the page's button makes.
#[derive(Clone, Copy)]
pub struct GameAction {
    pub id: &'static str,
    pub label: fn(&GameFacts) -> String,
    pub glyph: &'static str,
    pub shown: fn(&GameFacts) -> bool,
    pub run: fn(&Rt),
}

const BUSY_ACTIONS: [&str; 9] = ["installing", "autopilot", "stopping", "diagnosing", "uninstalling", "preview", "checking", "dlss", "remix"];

fn open_player(rt: &Rt) {
    rt.run(|st, sh| {
        let Some(g) = st.game.game.clone() else { return };
        if let Err(e) = sh.backend.video_launch(&g.install_dir(), None) {
            sh.handle.ask(Question::error("the player", &format!("could not start the player:\n{}", e.msg)));
        }
    });
}

/// The game page's buttons for the state on screen, in the order the page
/// draws them (gamepage actions, then features). A row the page would
/// draw greyed out is not offered.
pub const GAME_ACTIONS: &[GameAction] = &[
    GameAction { id: "stop", label: |_| t!("btn.stop"), glyph: "close", shown: |f| f.autopilot, run: |rt| rt.game(|g, v| {
        g.stop_autopilot(v);
        Ok(())
    }) },
    GameAction { id: "open_player", label: |_| t!("btn.open_player"), glyph: "play", shown: |f| !f.busy && f.video && f.installed, run: open_player },
    GameAction {
        id: "update",
        label: |f| t!("btn.update_n", n = f.stale),
        glyph: "download",
        shown: |f| !f.busy && !f.video && f.installed && f.stale > 0 && !f.entering && f.ok,
        run: |rt| rt.game(|g, v| g.install(v)),
    },
    GameAction { id: "play", label: |_| t!("btn.play"), glyph: "play", shown: |f| !f.busy && !f.video && f.installed && !f.launching, run: |rt| rt.game(|g, v| g.start_game(v)) },
    GameAction { id: "did_it_work", label: |_| t!("btn.did_it_work"), glyph: "check", shown: |f| !f.busy && !f.video && f.installed, run: |rt| rt.game(|g, v| {
        g.diagnose(v);
        Ok(())
    }) },
    GameAction {
        id: "install_again",
        label: |_| t!("btn.install_again"),
        glyph: "download",
        shown: |f| !f.busy && f.installed && !f.entering && (f.video || (f.stale == 0 && f.ok)),
        run: |rt| rt.game(|g, v| g.install(v)),
    },
    GameAction {
        id: "install",
        label: |_| t!("btn.install"),
        glyph: "download",
        shown: |f| !f.busy && !f.installed && !f.entering && (f.video || f.ok),
        run: |rt| rt.game(|g, v| g.install(v)),
    },
    GameAction {
        id: "autopilot",
        label: |_| t!("btn.autopilot"),
        glyph: "pilot",
        shown: |f| !f.busy && !f.video && !f.installed && !f.entering && f.ok,
        run: |rt| rt.game(|g, v| g.autopilot(v, None, true)),
    },
    // 3.0: the page's fix offers, then its feature row, then the
    // launch-arguments row's links - each only where the page shows it
    GameAction { id: "repair", label: |_| t!("btn.repair"), glyph: "download", shown: |f| !f.busy && f.repair, run: |rt| rt.game(|g, v| {
        g.repair(v);
        Ok(())
    }) },
    GameAction { id: "rollback", label: |_| t!("btn.rollback_worked"), glyph: "back", shown: |f| !f.busy && f.rollback, run: |rt| rt.game(|g, v| {
        g.rollback(v);
        Ok(())
    }) },
    GameAction { id: "settings", label: |_| t!("btn.settings"), glyph: "gear", shown: |f| !f.busy && !f.entering, run: |rt| rt.to_page("game", UiCmd::OpenSettings) },
    GameAction { id: "uninstall", label: |_| t!("btn.uninstall"), glyph: "trash", shown: |f| !f.busy && f.installed && !f.any_busy, run: |rt| rt.game(|g, v| g.uninstall(v)) },
    GameAction { id: "before_after", label: |_| t!("btn.before_after"), glyph: "compare", shown: |f| f.installed, run: |rt| rt.game(|g, v| {
        g.compare(v);
        Ok(())
    }) },
    GameAction { id: "bench", label: |_| t!("btn.bench"), glyph: "chip", shown: |f| !f.busy && f.bench, run: |rt| rt.game(|g, v| g.run_benchmark(v)) },
    GameAction { id: "card", label: |_| t!("btn.share_card"), glyph: "camera", shown: |f| !f.busy && f.installed && !f.video, run: |rt| rt.game(|g, v| {
        g.make_card(v);
        Ok(())
    }) },
    GameAction { id: "clip", label: |_| t!("btn.record_clip"), glyph: "video", shown: |f| !f.busy && f.clip, run: |rt| rt.game(|g, v| {
        g.record_clip(v);
        Ok(())
    }) },
    GameAction { id: "copy_code", label: |_| t!("btn.copy_code"), glyph: "copy", shown: |f| !f.busy && f.code && !f.video, run: |rt| rt.game(|g, v| {
        g.copy_code(v);
        Ok(())
    }) },
    GameAction { id: "paste_code", label: |_| t!("btn.paste_code"), glyph: "copy", shown: |f| !f.any_busy && f.code && !f.video, run: |rt| rt.game(|g, v| g.paste_code(v, None)) },
    GameAction { id: "steam", label: |_| t!("btn.add_to_steam"), glyph: "play", shown: |f| !f.any_busy && !f.video, run: |rt| rt.game(|g, v| {
        g.steam_shortcut(v);
        Ok(())
    }) },
    GameAction { id: "copy_line", label: |_| t!("btn.copy_line"), glyph: "copy", shown: |f| !f.busy && !f.video, run: |rt| rt.game(|g, v| {
        g.copy_launch(v, "line");
        Ok(())
    }) },
    GameAction { id: "copy_playnite", label: |_| t!("btn.copy_playnite"), glyph: "copy", shown: |f| !f.busy && !f.video, run: |rt| rt.game(|g, v| {
        g.copy_launch(v, "playnite");
        Ok(())
    }) },
    GameAction { id: "what_will_happen", label: |_| t!("btn.what_will_happen"), glyph: "info", shown: |_| true, run: |rt| rt.game(|g, v| g.preview(v)) },
    GameAction { id: "open_folder", label: |_| t!("btn.open_folder"), glyph: "folder", shown: |_| true, run: |rt| rt.game(|g, v| g.open_folder(v)) },
];

/// Actions added at start-up (add_game_action), with the id each goes before.
static EXTRA: Mutex<Vec<(GameAction, Option<&'static str>)>> = Mutex::new(Vec::new());

/// palette.add_game_action: add (or replace, by id) a game action; `before`
/// puts it ahead of that id, None at the end.
pub fn add_game_action(a: GameAction, before: Option<&'static str>) {
    let mut x = EXTRA.lock().unwrap_or_else(|e| e.into_inner());
    x.retain(|(b, _)| b.id != a.id);
    x.push((a, before));
}

/// GAME_ACTIONS with the added ones in their places.
pub fn game_actions() -> Vec<GameAction> {
    let extra = EXTRA.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut out: Vec<GameAction> = GAME_ACTIONS.iter().copied().filter(|a| !extra.iter().any(|(b, _)| b.id == a.id)).collect();
    for (a, before) in extra {
        match before.and_then(|b| out.iter().position(|x| x.id == b)) {
            Some(i) => out.insert(i, a),
            None => out.push(a),
        }
    }
    out
}

/// palette.game_facts: read the way gamepage's actions read it.
pub fn game_facts(st: &St) -> Option<GameFacts> {
    let gc = &st.game;
    let g = gc.game.as_ref()?;
    let busy = gc.busy && BUSY_ACTIONS.contains(&gc.action.as_str());
    let stale = dlss5_ctl::dget(&st.ctl.lib.stale, &g.install_dir()).and_then(|j| j.to_int().ok()).and_then(|i| i.to_i64()).unwrap_or(0);
    let ok = match gc.entry.as_ref().and_then(|e| e.ok.as_ref()) {
        Some(V::Array(a)) if !a.is_empty() => truthy(&a[0]),
        _ => true,
    };
    Some(GameFacts {
        installed: g.installed().unwrap_or(false),
        video: g.kind.as_str() == Some("video"),
        busy,
        autopilot: busy && gc.action == "autopilot",
        entering: gc.entering || gc.support.is_none(),
        ok,
        stale,
        launching: gc.launching,
        any_busy: gc.busy,
        repair: !gc.repair_offer().is_empty(),
        rollback: gc.rollback_offer(),
        bench: gc.bench_offer().unwrap_or(false),
        clip: gc.clip_offer(st.ctl.is_running(Some(&crate::gamepage::shared(st, g)))),
        code: gc.support.is_some(),
    })
}

/// The palette rows of the game on screen.
pub fn game_rows(st: &St) -> Vec<Item> {
    let Some(f) = game_facts(st) else { return vec![] };
    game_actions()
        .into_iter()
        .filter(|a| (a.shown)(&f))
        .map(|a| Item::new(a.glyph, &(a.label)(&f), &t!("palette.action"), &format!("act:{}", a.id)))
        .collect()
}

/// A picked "act:<id>": the same call the button makes.
pub fn run_action(rt: &Rt, id: &str) {
    if let Some(a) = game_actions().into_iter().find(|a| a.id == id) {
        (a.run)(rt);
    }
}

// ================================================================ the palette

/// What the palette said this frame.
pub enum PalSaid {
    Nothing,
    Pick(String),
}

/// The search box and its list, under the top edge of the page.
pub struct Palette {
    pub items: Vec<Item>,
    pub query: String,
    pub shown: Vec<Item>,
    pub sel: usize,
    pub offset: usize,
    first: bool,
    rows: usize,
}

pub const MAX_ROWS: usize = 8;

impl Palette {
    pub fn new(items: Vec<Item>) -> Palette {
        let shown = matches(&items, "", 60);
        Palette { items, query: String::new(), shown, sel: 0, offset: 0, first: true, rows: MAX_ROWS }
    }

    fn filter(&mut self) {
        self.shown = matches(&self.items, &self.query, 60);
        self.sel = 0;
        self.offset = 0;
    }

    fn step(&mut self, d: i64) {
        if self.shown.is_empty() {
            return;
        }
        self.sel = (self.sel as i64 + d).clamp(0, self.shown.len() as i64 - 1) as usize;
        if self.sel < self.offset {
            self.offset = self.sel;
        } else if self.sel >= self.offset + self.rows {
            self.offset = self.sel + 1 - self.rows;
        }
    }

    /// The wheel over the palette scrolls its list, never the page.
    pub fn wheel(&mut self, notches: f32) {
        if self.shown.len() > self.rows && notches != 0.0 {
            let step: i64 = if notches > 0.0 { -1 } else { 1 };
            self.offset = (self.offset as i64 + step).clamp(0, (self.shown.len() - self.rows) as i64) as usize;
            self.sel = self.sel.clamp(self.offset, self.offset + self.rows - 1);
        }
    }

    /// Draw over `content` (screen rect of the page). Returns its rect and
    /// what was picked.
    pub fn draw(&mut self, ui: &mut Ui, st: &mut KitState, content: Rect) -> (Rect, PalSaid) {
        let ctx = ui.ctx().clone();
        // the list keys, before the box sees them
        let (up, down, pgup, pgdn) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::PageUp),
                i.consume_key(Modifiers::NONE, Key::PageDown),
            )
        });
        let rows_f = self.rows as i64;
        if up {
            self.step(-1);
        }
        if down {
            self.step(1);
        }
        if pgup {
            self.step(-rows_f);
        }
        if pgdn {
            self.step(rows_f);
        }
        let (vw, vh) = (content.width(), content.height());
        let w = px(320.0).max(px(680.0).min(vw - px(48.0)));
        let x = px(8.0).max(((vw - w) / 2.0).floor());
        let y = px(12.0).max(px(80.0).min((vh / 8.0).floor()));
        let row = px(36.0);
        let top = px(68.0);
        let room = vh - y - top - px(20.0);
        self.rows = ((room / row).floor() as usize).clamp(2, MAX_ROWS);
        let n = self.rows.min(self.shown.len().saturating_sub(self.offset).max(1));
        let h = top + n as f32 * row + px(10.0);
        let view = View { clip: content, origin: content.min };
        let card = Rect::from_min_max(view.to_screen(x, y), view.to_screen(x + w, y + h));
        let layer = LayerId::new(Order::Middle, Id::unique("palette-layer"));
        let mut pui = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(content));
        pui.set_clip_rect(content);
        pui.interact(card, Id::unique("palette-card"), Sense::click());
        let mut said = PalSaid::Nothing;
        let mut k = Kit::new(&mut pui, st, Area::Card, view);
        k.rect(x, y, x + w, y + h, Some(T::SURF2), Some(T::LINE));
        let mut q = self.query.clone();
        let fa = k.field(x + px(14.0), y + px(14.0), w - px(28.0), &t!("palette.placeholder"), &mut q, Fld { glyph: Some("search"), enter: true, down: Some(false), key: Some("palette") });
        if self.first {
            self.first = false;
            if let Some(id) = fa.edit_id {
                ctx.memory_mut(|m| m.request_focus(id));
            }
        }
        if fa.changed {
            self.query = q;
            self.filter();
        }
        if fa.entered {
            if let Some(it) = self.shown.get(self.sel) {
                said = PalSaid::Pick(it.id.clone());
            }
        }
        let y0 = y + top;
        if self.shown.is_empty() {
            k.text(x + px(28.0), y0 + row / 2.0, &t!("palette.none"), T::DIM, 10.0, false, "w", None);
        }
        let end = (self.offset + self.rows).min(self.shown.len());
        for i in self.offset..end {
            let it = self.shown[i].clone();
            let ry = y0 + (i - self.offset) as f32 * row;
            let r = kit::tk_rect(x + px(6.0), ry, x + w - px(6.0), ry + row);
            let id = Id::unique(("palrow", i));
            let hit = k.hit(id, r, true, false, CursorIcon::PointingHand);
            if hit.hovered && ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                self.sel = i; // the pointer picks the row it moves over
            }
            let on = i == self.sel;
            k.rect(r.min.x, r.min.y, r.max.x, r.max.y, Some(if on { T::LINE } else { T::SURF2 }), None);
            k.glyph(x + px(28.0), ry + row / 2.0, &it.glyph, if on { T::AMBER } else { T::DIM }, 11.0, "center");
            let hint_w = if it.hint.is_empty() { 0.0 } else { T::width(&it.hint, T::mono(9.0, false)) };
            k.text(x + px(52.0), ry + row / 2.0, &T::fit(&it.label, T::mono(10.0, false), w - px(90.0) - hint_w), T::TEXT, 10.0, false, "w", None);
            if !it.hint.is_empty() {
                k.text(x + w - px(20.0), ry + row / 2.0, &it.hint, T::DIM, 9.0, false, "e", None);
            }
            k.register(id, Kind::Item, &it.label, r, true);
            if hit.clicked {
                said = PalSaid::Pick(it.id.clone());
            }
        }
        if self.shown.len() > self.rows {
            let kk = self.offset as f32 / (self.shown.len() - self.rows) as f32;
            let th = self.rows as f32 * row * self.rows as f32 / self.shown.len() as f32;
            let ty = y0 + (self.rows as f32 * row - th) * kk;
            k.rect(x + w - px(4.0), ty, x + w - px(1.0), ty + th, Some(T::MUTED), None);
        }
        k.register(Id::unique("palette-mark"), Kind::Mark, "palette", kit::tk_rect(x, y, x + w, y + h), true);
        st.views.remove(&Area::Card);
        (card, said)
    }
}

// ================================================================ What's new

/// One row of the card: name, words, and (action label, id) where there is
/// one place to open it from.
pub struct NewRow {
    pub name: String,
    pub words: String,
    pub act: Option<(String, String)>,
}

/// palette.whats_new_rows: the game page's new parts first (they have no
/// single place to open from), then the window's.
pub fn whats_new_rows() -> Vec<(String, Vec<NewRow>)> {
    let row = |n: &str, w: &str| NewRow { name: t!(n), words: t!(w), act: None };
    let langs = dlss5_i18n::choices().into_iter().filter(|(c, _)| c != "auto").map(|(_, l)| l).collect::<Vec<_>>().join(", ");
    let game = vec![
        row("whatsnew.probe", "whatsnew.probe_text"),
        row("whatsnew.bench", "whatsnew.bench_text"),
        row("whatsnew.share", "whatsnew.share_text"),
        row("whatsnew.code", "whatsnew.code_text"),
        row("whatsnew.worked", "whatsnew.worked_text"),
        row("whatsnew.diag", "whatsnew.diag_text"),
    ];
    let window = vec![
        NewRow { name: t!("nav.captures"), words: t!("whatsnew.captures_text"), act: Some((t!("whatsnew.open"), "page:captures".into())) },
        NewRow { name: t!("nav.deck"), words: t!("whatsnew.deck_text"), act: Some((t!("whatsnew.open"), "page:deck".into())) },
        NewRow { name: t!("whatsnew.lang"), words: langs, act: Some((t!("whatsnew.choose"), "help:lang".into())) },
        NewRow { name: "ctrl+k".into(), words: t!("keys.ctrl_k"), act: Some((t!("whatsnew.open"), "palette".into())) },
    ];
    vec![(t!("whatsnew.on_game"), game), (t!("whatsnew.window"), window)]
}

/// What the card said this frame.
pub enum CardSaid {
    Nothing,
    Close,
    Go(String),
}

/// Draw the What's new card over `content`. Returns its rect and what was clicked.
/// Taller than the view (a short window, a large scale): the rows scroll
/// under the title by `scroll` (the shell's wheel), clamped here.
pub fn draw_whats_new(ui: &mut Ui, st: &mut KitState, content: Rect, scroll: &mut f32) -> (Rect, CardSaid) {
    let (vw, vh) = (content.width(), content.height());
    let w = px(360.0).max(px(780.0).min(vw - px(48.0)));
    let x = px(8.0).max(((vw - w) / 2.0).floor());
    let y = px(24.0);
    let groups = whats_new_rows();
    let (f_name, f_text, f_act) = (T::mono(10.0, true), T::mono(9.0, false), T::mono(9.0, false));
    let pad = px(32.0);
    let act_w = groups.iter().flat_map(|(_, r)| r.iter()).filter_map(|r| r.act.as_ref()).map(|(a, _)| T::width(a, f_act)).fold(0.0, f32::max) + px(30.0);
    let name_w = (w * 0.4).floor().min(groups.iter().flat_map(|(_, r)| r.iter()).map(|r| T::width(&r.name, f_name)).fold(0.0, f32::max) + px(28.0));
    let room = w - 2.0 * pad - name_w - act_w;
    let view = View { clip: content, origin: content.min };
    let layer = LayerId::new(Order::Middle, Id::unique("whatsnew-layer"));
    let mut cui = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(content));
    cui.set_clip_rect(content);
    // the height first: the background goes under everything
    let mut h_rows = px(72.0);
    {
        let k = Kit::new(&mut cui, st, Area::Card, view);
        for (_, rows) in &groups {
            h_rows += px(14.0);
            for r in rows {
                let nh = k.measure(&r.name, f_name, Some(name_w - px(16.0))).height();
                let dh = k.measure(&r.words, f_text, Some(room)).height();
                h_rows += px(38.0).max(px(21.0) + nh.max(dh));
            }
            h_rows += px(22.0);
        }
    }
    let full = h_rows + px(8.0);
    let h = full.min((vh - y - px(16.0)).max(px(160.0)));
    let over = (full - h).max(0.0);
    *scroll = scroll.clamp(0.0, over);
    let card = Rect::from_min_max(view.to_screen(x, y), view.to_screen(x + w, y + h));
    cui.interact(card, Id::unique("whatsnew-card"), Sense::click());
    let mut said = CardSaid::Nothing;
    let mut k = Kit::new(&mut cui, st, Area::Card, view);
    k.rect(x, y, x + w, y + h, Some(T::SURF2), Some(T::LINE));
    k.text(x + pad, y + px(36.0), &t!("whatsnew.title"), T::TEXT, 12.0, true, "w", None);
    let (hit, _) = k.link(x + w - px(16.0), y + px(34.0), "", Link { glyph: Some("close"), colour: T::DIM, anchor_e: true, key: Some("whatsnew-close"), ..Default::default() });
    if hit.clicked {
        said = CardSaid::Close;
    }
    k.register(Id::unique("whatsnew-close-mark"), Kind::Mark, "whatsnew close", hit.rect, true);
    k.register(Id::unique("whatsnew-mark"), Kind::Mark, "whatsnew", kit::tk_rect(x, y, x + w, y + h), true);
    if over > 0.0 {
        let th = (h - px(64.0)) * (h - px(64.0)) / (full - px(64.0));
        let ty0 = y + px(56.0) + (h - px(64.0) - th) * (*scroll / over);
        k.rect(x + w - px(5.0), ty0, x + w - px(2.0), ty0 + th, Some(T::MUTED), None);
    }
    drop(k);
    // the rows: clipped under the title, moved up by the scroll
    let body = Rect::from_min_max(view.to_screen(x, y + px(52.0)), view.to_screen(x + w, y + h - px(4.0))).intersect(content);
    let bview = View { clip: body, origin: content.min - egui::vec2(0.0, *scroll) };
    let mut bui = cui.new_child(UiBuilder::new().layer_id(layer).max_rect(body));
    bui.set_clip_rect(body);
    let mut k = Kit::new(&mut bui, st, Area::Card, bview);
    let mut ty = y + px(72.0);
    for (heading, rows) in &groups {
        k.text(x + pad, ty, heading, T::DIM, 9.0, false, "w", None);
        ty += px(14.0);
        for r in rows {
            let top = ty;
            k.text_font(x + pad, top + px(10.0), &r.name, T::TEXT.c(), f_name, "nw", Some(name_w - px(16.0)));
            k.text_font(x + pad + name_w, top + px(11.0), &r.words, T::MUTED.c(), f_text, "nw", Some(room));
            let nh = k.measure(&r.name, f_name, Some(name_w - px(16.0))).height();
            let dh = k.measure(&r.words, f_text, Some(room)).height();
            if let Some((label, id)) = &r.act {
                let (h, _) = k.link(x + w - pad, top + px(19.0), label, Link { colour: T::AMBER, hot: T::TEXT, anchor_e: true, key: Some(id.as_str()), ..Default::default() });
                if h.clicked {
                    said = CardSaid::Go(id.clone());
                }
            }
            ty = top + px(38.0).max(px(21.0) + nh.max(dh));
            k.line(x + pad, ty, x + w - pad, ty, T::LINE);
        }
        ty += px(22.0);
    }
    drop(k);
    st.views.remove(&Area::Card);
    (card, said)
}
