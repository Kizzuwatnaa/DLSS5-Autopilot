//! The port of core/ui/dlsspage.py: which DLSS each game ships, how far
//! behind NVIDIA's newest it is, and one button to move it forward or back.
//!
//! One row per game that ships NVIDIA's runtimes. A row that is behind
//! carries the accent on its left edge and a primary button; an anti-cheat
//! game is dimmed and names its anti-cheat; a running game says so instead
//! of offering a swap that Windows would refuse. The page opens on the last
//! scan and scans again on its own when that is old or the library has new
//! games.
//!
//! Drawn every frame from Ctl's dlss state (ctl/src/dlss.rs). The rows are
//! read from the controller only when something moved (the page's refresh
//! generation, the scan/job flags, the results, the library's size):
//! `dlss_rows` reads prefs per game, and egui draws on every mouse move.

use dlss5_core::py::json::J;
use dlss5_ctl::dlss::Row;
use dlss5_ctl::{dget, is_dict, pstr, truthy, Entry, G};
use eframe::egui::{Align2, CursorIcon, Key, Modifiers};

use dlss5_i18n::{t, tn};
use crate::kit::{tk_rect, Btn, BtnKind, Kind, Kit, Link};
use crate::rt::{self, Frame, Rt};
use crate::shell::{Cmd, Page};
use crate::theme::{self as T, px, Rgb};

use dlss5_dlssupdate::{outdated, INSTALL, MISSING, UPDATED};

fn short(family: &str) -> &str {
    match family {
        "dlss" => "super resolution",
        "dlssg" => "frame generation",
        "dlssd" => "ray reconstruction",
        o => o,
    }
}

fn ago(now: f64, t: &J) -> String {
    let t = t.to_float().unwrap_or(0.0);
    let s = (now - t).max(0.0);
    if s < 90.0 {
        return t!("dlss.just_now");
    }
    if s < 5400.0 {
        let n = (s / 60.0).floor() as i64;
        return tn!("dlss.min_ago", n);
    }
    if s < 36.0 * 3600.0 {
        let n = (s / 3600.0).floor() as i64;
        return tn!("dlss.hours_ago", n);
    }
    tn!("dlss.days_ago", (s / 86400.0).floor() as i64)
}

/// What the rows rest on, read from the controller when it moved.
struct Model {
    key: String,
    have_lib: bool,
    rows: Vec<Row>,
    todo: usize,
    news: J,
    at: J,
    seen_n: i64,
    x86: J,
    offline: bool,
}

pub struct DlssPage {
    pub rt: Rt,
    frame: Frame,
    model: Model,
    layer_open: bool,
}

impl Default for Model {
    fn default() -> Self {
        Model { key: String::new(), have_lib: false, rows: vec![], todo: 0, news: J::Null, at: J::Null, seen_n: 0, x86: J::Null, offline: false }
    }
}

impl DlssPage {
    pub fn new(rt: Rt) -> DlssPage {
        DlssPage { rt, frame: Frame::default(), model: Model::default(), layer_open: false }
    }
}

fn read_model(st: &mut rt::St, rt: &Rt, key: String) -> Model {
    let b = rt.backend();
    let ctl = &mut st.ctl;
    let have_lib = ctl.have_library();
    let rows = ctl.dlss_rows(b).unwrap_or_default();
    let todo = rows
        .iter()
        .filter(|r| !r.behind.is_empty() && r.anticheat.is_empty() && !r.held.truthy() && r.running.is_empty())
        .count();
    let news = ctl.dlss_newest(b).unwrap_or(J::Null);
    let data = ctl.dlss_state(b).map(|d| d.clone()).unwrap_or(J::Null);
    let at = dget(&data, "at").cloned().unwrap_or(J::Null);
    let seen_n = match dget(&data, "seen") {
        Some(J::List(l)) => l.len() as i64,
        Some(J::Dict(d)) => d.len() as i64,
        Some(J::Str(s)) => s.chars().count() as i64,
        _ => 0,
    };
    let x86 = dget(&data, "x86").cloned().unwrap_or(J::Null);
    let offline = truthy(dget(&data, "offline"));
    Model { key, have_lib, rows, todo, news, at, seen_n, x86, offline }
}

/// The scan's "reading n of m  -  name".
fn progress_text(seen: &J) -> String {
    let (i, n, name) = match seen {
        J::List(l) if l.len() == 3 => (
            l[0].to_int().ok().and_then(|v| v.to_i64()).unwrap_or(0),
            l[1].to_int().ok().and_then(|v| v.to_i64()).unwrap_or(0),
            pstr(&l[2]),
        ),
        _ => (0, 0, String::new()),
    };
    format!("reading {} of {n}", (i + 1).min(n)) + &if name.is_empty() { String::new() } else { format!("  \u{b7}  {name}") }
}

impl Page for DlssPage {
    fn name(&self) -> &str {
        "dlss"
    }
    fn rail(&self) -> usize {
        1
    }

    fn shown(&mut self) {
        self.rt.ctl(|c, v, b| {
            if c.dlss_due(b)? {
                c.dlss_scan(v, b, false)
            } else {
                // a game closed since the scan must not stay "running"
                c.dlss_recheck_running(v, b)
            }
        });
    }

    fn key(&mut self, key: Key, _mods: Modifiers) -> bool {
        if self.layer_open {
            return false;
        }
        if key == Key::F5 {
            self.rt.ctl(|c, v, b| c.dlss_scan(v, b, true));
            return true;
        }
        false
    }

    fn draw(&mut self, kit: &mut Kit, cmds: &mut Vec<Cmd>, width: f32) -> f32 {
        let rt = self.rt.clone();
        // DlssProgress (the scan's count, the job's percent) is read live below
        let _ = rt.inbox("dlss");
        self.layer_open = kit.st.top().is_some();
        let model = &mut self.model;
        self.frame.draw(&rt, kit, |kit, st| {
            let key = format!(
                "{}|{}|{:?}|{}|{}|{}|{}",
                rt.gen("dlss"),
                st.ctl.dlss.scanning,
                st.ctl.dlss.job,
                st.ctl.dlss.results.len(),
                st.ctl.lib.all_games.len(),
                st.ctl.lib.scanning,
                st.game.busy
            );
            if model.key != key {
                *model = read_model(st, &rt, key);
            }
            draw_page(kit, cmds, st, &rt, model, width)
        })
    }
}

fn draw_page(kit: &mut Kit, cmds: &mut Vec<Cmd>, st: &mut rt::St, rt: &Rt, m: &Model, width: f32) -> f32 {
    let pad = px(44.0);
    let scanning = st.ctl.dlss.scanning;
    let job = st.ctl.dlss.job.clone();
    let app_busy = st.game.busy;
    let busy = job.is_some() || scanning;
    kit.text(pad, px(58.0), &t!("title.dlss"), T::TEXT, 24.0, true, "w", None);
    let mut right = width - pad;
    if m.todo > 0 {
        let label = format!("update all ({})", m.todo);
        let bw = T::width(&label, T::mono(11.0, true)) + px(70.0);
        let h = kit.button(right - bw, px(36.0), bw, &label, Btn {
            glyph: Some("download"),
            kind: BtnKind::Primary,
            h: Some(px(44.0)),
            enabled: !busy && !app_busy,
            ..Default::default()
        });
        if h.clicked {
            rt.ctl(|c, v, b| c.dlss_update_all(v, b));
        }
        right -= bw + px(24.0);
    }
    if m.have_lib && m.at.truthy() {
        let (h, _) = kit.link(right, px(58.0), "check again", Link {
            glyph: Some("refresh"),
            anchor_e: true,
            colour: if busy { T::DIM } else { T::MUTED },
            tip: if busy { "wait for the current job" } else { "reads every game's dlss files again" },
            ..Default::default()
        });
        if h.clicked && !busy {
            rt.ctl(|c, v, b| c.dlss_scan(v, b, true));
        }
    }
    // what this does, and the one caution, in a line
    let say = "NVIDIA's newest dlss files for your games; the game's own stay beside them.";
    let warn = "online games: keep their own.";
    let f = T::mono(10.0, false);
    let room = width - 2.0 * pad;
    kit.text(pad, px(96.0), &T::fit(say, f, room), T::MUTED, 10.0, false, "w", None);
    let sw = T::width(say, f) + T::width("  ", f);
    let mut y = if sw + T::width(warn, f) <= room {
        kit.text(pad + sw, px(96.0), warn, T::AMBER, 10.0, false, "w", None);
        px(138.0)
    } else {
        kit.text(pad, px(118.0), warn, T::AMBER, 10.0, false, "w", None);
        px(158.0)
    };
    y = band(kit, st, rt, m, pad, y, width);
    if !m.have_lib {
        return empty(kit, cmds, rt, pad, y, "no games yet",
                     "find your games first; this page then reads which dlss each one ships.",
                     Some(("go to games", Act::Home, "game")));
    }
    if m.rows.is_empty() {
        if scanning {
            return empty(kit, cmds, rt, pad, y, "reading your games...", "", None);
        }
        if !m.at.truthy() {
            return empty(kit, cmds, rt, pad, y, "not checked yet", "reads which dlss each of your games ships.",
                         Some(("check my games", Act::Scan, "search")));
        }
        // 32-bit games are skipped, not read: they are not "checked"
        let n = m.seen_n - m.x86.to_int().ok().and_then(|v| v.to_i64()).unwrap_or(0);
        if n <= 0 {
            return empty(kit, cmds, rt, pad, y, "no 64-bit games in the library", "", None);
        }
        let t = tn!("dlss.none_ship", n);
        return empty(kit, cmds, rt, pad, y, &t, "", None);
    }
    let behind = m.rows.iter().filter(|r| !r.behind.is_empty()).count() as i64;
    let news_any = matches!(&m.news, J::Dict(d) if !d.is_empty());
    let (head, col) = if !news_any {
        ("the newest builds could not be read - versions are shown as found".to_string(), T::DIM)
    } else if behind > 0 {
        let mut h = tn!("dlss.behind", behind);
        let todo = m.todo as i64;
        if todo != behind {
            let held = behind - todo;
            if todo > 0 {
                h += &format!("  \u{b7}  {todo} to update now, {held} need a look first");
            } else {
                h += &format!("  \u{b7}  {held} need a look first");
            }
        }
        (h, T::AMBER)
    } else {
        ("every game is on NVIDIA's newest".to_string(), T::OK)
    };
    kit.text(pad, y, &head, col, 10.0, true, "w", None);
    y += px(30.0);
    let mut waiting = false;
    for r in &m.rows {
        let (ny, w8) = row(kit, st, rt, r, pad, y, width);
        y = ny;
        waiting = waiting || w8;
    }
    if waiting {
        // a cover is being read on a worker: look again once it may have landed
        kit.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
    y + px(60.0)
}

/// The scan progress while it runs, else what the numbers rest on.
fn band(kit: &mut Kit, st: &mut rt::St, rt: &Rt, m: &Model, pad: f32, y: f32, width: f32) -> f32 {
    if st.ctl.dlss.scanning {
        let t = T::fit(&progress_text(&st.ctl.dlss.seen), T::mono(9.0, false), width - px(88.0));
        kit.text(pad, y, &t, T::AMBER, 9.0, false, "w", None);
        kit.rect(pad, y + px(14.0), width - pad, y + px(16.0), Some(T::SURF), None);
        // the sweep: 1400 ms across, again while the scan runs
        let k = match kit.st.motion.at("dlss_sweep") {
            Some(k) if k < 1.0 => k,
            _ => {
                kit.st.motion.run("dlss_sweep", 1400);
                kit.st.motion.at("dlss_sweep").unwrap_or(0.0)
            }
        } as f32;
        let span = width - 2.0 * pad - px(120.0);
        let x = pad + span * k;
        kit.rect(x, y + px(14.0), x + px(120.0), y + px(16.0), Some(T::AMBER), None);
        kit.ctx().request_repaint();
        return y + px(46.0);
    }
    if !m.at.truthy() {
        return y + px(10.0);
    }
    let mut bits: Vec<String> = vec![];
    let mut vers: Vec<String> = vec![];
    if let J::Dict(d) = &m.news {
        for (_, v) in d.0.iter() {
            if is_dict(v) {
                let s = dget(v, "version").map(pstr).unwrap_or_default();
                if !s.is_empty() && !vers.contains(&s) {
                    vers.push(s);
                }
            }
        }
    }
    vers.sort();
    if !vers.is_empty() {
        bits.push(format!("newest from nvidia: {}", vers.join(" / ")));
    }
    let n = m.seen_n;
    bits.push(tn!("dlss.checked", n, ago = ago(rt.backend().time(), &m.at)));
    if m.x86.truthy() {
        let x = m.x86.to_int().ok().and_then(|v| v.to_i64()).unwrap_or(0);
        bits.push(tn!("dlss.skipped_32", x));
    }
    if m.offline {
        bits.push("offline: newest from an earlier check".into());
    }
    let line = T::fit(&bits.join("  \u{b7}  "), T::mono(9.0, false), width - 2.0 * pad);
    kit.text(pad, y, &line, T::DIM, 9.0, false, "w", None);
    y + px(40.0)
}

enum Act {
    Home,
    Scan,
}

#[allow(clippy::too_many_arguments)]
fn empty(kit: &mut Kit, cmds: &mut Vec<Cmd>, rt: &Rt, pad: f32, y: f32, title: &str, line: &str,
         action: Option<(&str, Act, &str)>) -> f32 {
    kit.text(pad, y + px(10.0), title, T::TEXT, 14.0, true, "w", None);
    if !line.is_empty() {
        kit.text(pad, y + px(44.0), line, T::MUTED, 10.0, false, "w", None);
    }
    if let Some((label, act, glyph)) = action {
        let bw = T::width(label, T::mono(11.0, true)) + px(70.0);
        let h = kit.button(pad, y + px(78.0), bw, label, Btn { glyph: Some(glyph), kind: BtnKind::Primary, ..Default::default() });
        if h.clicked {
            match act {
                Act::Home => cmds.push(Cmd::Home),
                Act::Scan => rt.ctl(|c, v, b| c.dlss_scan(v, b, false)),
            }
        }
        return y + px(180.0);
    }
    y + px(120.0)
}

fn open_game(rt: &Rt, g: &G) {
    let g = g.clone();
    rt.ctl(move |_c, v, _b| {
        v.open_game(&g);
        Ok(())
    });
}

/// One game's row; (the next row's y, a cover is still being read).
fn row(kit: &mut Kit, st: &mut rt::St, rt: &Rt, r: &Row, pad: f32, y: f32, width: f32) -> (f32, bool) {
    let g = &r.g;
    let folder = g.folder();
    let entries = &r.entries;
    let dim = !r.anticheat.is_empty() || r.held.truthy();
    let running = !r.running.is_empty();
    let has_behind = !r.behind.is_empty();
    let top = y;
    // One line per build: RE Engine keeps a second copy of each runtime
    // under _storage_, and six lines for three runtimes read as six.
    let mut lines: Vec<((String, String, String, String), Entry, usize)> = vec![];
    for e in entries {
        let k = (e.family.clone(), e.version.clone(), e.state.clone(), e.original.clone());
        match lines.iter_mut().find(|l| l.0 == k) {
            Some(l) => l.2 += 1,
            None => lines.push((k, e.clone(), 1)),
        }
    }
    let mut h = px(96.0).max(px(52.0) + lines.len() as f32 * px(24.0) + px(10.0));
    let result = st.ctl.dlss.results.iter().find(|x| x.0 == folder).map(|x| x.1.clone());
    if let Some((ok, _)) = &result {
        h += if *ok { px(24.0) } else { px(44.0) };
    }
    let is_job = st.ctl.dlss.job.as_deref() == Some(folder.as_str());
    let free = !(st.ctl.dlss.job.is_some() || st.ctl.dlss.scanning || st.game.busy);
    // left edge: the accent where there is something to do
    if has_behind && !dim && !running {
        kit.rect(pad, top + px(8.0), pad + px(3.0), top + h - px(8.0), Some(T::AMBER), None);
    }
    // a small cover, when one is already cached (it is read on a worker)
    let (tw, th) = (px(48.0), px(72.0));
    let tx = pad + px(16.0);
    let cov = {
        let rt::St { game, ctl, app } = st;
        let mut w = rt.win(Some(game), app);
        ctl.cover(&mut w, rt.backend(), g, tw as i64, th as i64)
    };
    let waiting = cov.is_none();
    let mut drawn = false;
    if let Some(cov) = &cov {
        if !cov.levels.is_empty() {
            let key = match (&cov.dim, dim) {
                (Some(d), true) => d.clone(),
                _ => cov.levels[2.min(cov.levels.len() - 1)].clone(),
            };
            if let Some((tex, iw, ih)) = rt.pic(&kit.ctx(), &key) {
                if cov.kind == "icon" {
                    kit.rect(tx, top + px(12.0), tx + tw, top + px(12.0) + th, Some(T::SURF), None);
                    kit.image(tex, tx + tw / 2.0, top + px(12.0) + th / 2.0, iw, ih, Align2::CENTER_CENTER);
                } else {
                    kit.image(tex, tx, top + px(12.0), iw, ih, Align2::LEFT_TOP);
                }
                drawn = true;
            }
        }
    }
    if !drawn {
        kit.rect(tx, top + px(12.0), tx + tw, top + px(12.0) + th, Some(T::SURF), None);
        kit.glyph(tx + tw / 2.0, top + px(12.0) + th / 2.0, "game", T::LINE, 14.0, "center");
    }
    let x = tx + tw + px(22.0);
    let bw = px(170.0);
    let room = width - pad - bw - px(24.0) - x;
    // the name opens the game's own page
    let nf = T::mono(11.0, true);
    let name = T::fit(&g.name(), nf, room);
    let nw = T::width(&name, nf);
    let id = kit.id_for(Kind::Item, "dlssname", Some(&format!("dlssname|{folder}")));
    let nrect = tk_rect(x, top + px(26.0) - px(12.0), x + nw, top + px(26.0) + px(12.0));
    let hit = kit.hit(id, nrect, true, false, CursorIcon::PointingHand);
    let colour = if dim { T::DIM } else { T::TEXT };
    kit.text(x, top + px(26.0), &name, if hit.hovered { T::AMBER } else { colour }, 11.0, true, "w", None);
    kit.register(id, Kind::Item, &name, nrect, true);
    if hit.clicked {
        open_game(rt, g);
    }
    let mx = x + nw + px(18.0);
    let tag_room = (x + room - mx).max(0.0);
    let f8 = T::mono(8.0, false);
    if !r.anticheat.is_empty() && tag_room > px(30.0) {
        kit.text(mx, top + px(27.0), &T::fit(&r.anticheat.to_lowercase(), f8, tag_room), T::AMBER, 8.0, false, "w", None);
    } else if r.held.truthy() && tag_room > px(30.0) {
        kit.text(mx, top + px(27.0), &T::fit("kept by you", f8, tag_room), T::AMBER, 8.0, false, "w", None);
    } else if running && tag_room > px(30.0) {
        kit.text(mx, top + px(27.0), &T::fit(&format!("running: {}", r.running), f8, tag_room), T::WARN, 8.0, false, "w", None);
    }
    let mut ly = top + px(54.0);
    for (_, e, copies) in &lines {
        let new = dget(&r.news, &e.family).cloned().unwrap_or(J::Null);
        entry_line(kit, e, &new, x, ly, room, dim, *copies);
        ly += px(24.0);
    }
    let f9 = T::mono(9.0, false);
    if let Some((ok, text)) = &result {
        if *ok {
            kit.text(x, ly + px(2.0), &T::fit(text, f9, room), T::OK, 9.0, false, "w", None);
        } else {
            // the reason and what to do: two lines, the rest is in the log
            let (mut first, mut second) = (String::new(), String::new());
            for wd in text.split_whitespace() {
                let cand = format!("{first} {wd}").trim().to_string();
                if second.is_empty() && T::width(&cand, f9) <= room {
                    first = cand;
                } else {
                    second = format!("{second} {wd}").trim().to_string();
                }
            }
            kit.text(x, ly + px(2.0), &first, T::WARN, 9.0, false, "w", None);
            if !second.is_empty() {
                kit.text(x, ly + px(22.0), &T::fit(&second, f9, room), T::WARN, 9.0, false, "w", None);
            }
        }
    }
    // the action column
    let bx = width - pad - bw;
    let by = top + px(12.0);
    if is_job {
        let pct = st.ctl.dlss.pct;
        let label = if pct < 0 { t!("busy.working") } else { format!("{pct}%") };
        kit.button(bx, by, bw, &label, Btn {
            glyph: Some("refresh"),
            kind: BtnKind::Primary,
            h: Some(px(38.0)),
            size: 10.0,
            progress: if pct >= 0 { Some(pct as f32 / 100.0) } else { None },
            key: Some("dlss-job"),
            ..Default::default()
        });
    } else if has_behind {
        let tip = if dim {
            format!("{}: asks first", if r.anticheat.is_empty() { "kept by you" } else { r.anticheat.as_str() })
        } else if running {
            "close the game first".to_string()
        } else {
            String::new()
        };
        let hh = kit.button(bx, by, bw, &t!("btn.update"), Btn {
            glyph: Some(if dim { "warn" } else { "download" }),
            kind: if dim || running { BtnKind::Secondary } else { BtnKind::Primary },
            h: Some(px(38.0)),
            size: 10.0,
            enabled: free,
            tip: &tip,
            key: Some(&format!("update|{folder}")),
            ..Default::default()
        });
        if hh.clicked {
            let g = g.clone();
            rt.ctl(move |c, v, b| c.dlss_update(v, b, &g, &J::Null));
        }
    } else if matches!(&r.news, J::Dict(d) if !d.is_empty())
        && entries.iter().any(|e| e.state != INSTALL)
        && entries.iter().filter(|e| e.state != INSTALL).all(|e| !e.version.is_empty())
    {
        kit.glyph(bx + px(4.0), by + px(19.0), "check", T::OK, 11.0, "w");
        kit.text(bx + px(28.0), by + px(19.0), &t!("page.dlss_newest"), T::OK, 9.0, false, "w", None);
    } else if !entries.is_empty() && entries.iter().all(|e| e.state == INSTALL) {
        // every runtime here is the DLSS 5 install's swap: its build is
        // chosen in the game's settings, not on this page
        let (hh, _) = kit.link(bx + px(4.0), by + px(19.0), "game settings", Link {
            glyph: Some("gear"),
            colour: T::MUTED,
            tip: "the dlss 5 install picked this build",
            key: Some(&format!("settings|{folder}")),
            ..Default::default()
        });
        if hh.clicked {
            open_game(rt, g);
        }
    }
    let held = r.held.truthy();
    if ((has_behind && r.anticheat.is_empty()) || held) && !is_job {
        // "update all" takes every game that is behind unless it is marked
        // here (#856). An anti-cheat game is left out already.
        let (hh, _) = kit.link(bx + px(4.0), by + px(50.0), if held { "allow updates" } else { "keep its own" }, Link {
            glyph: Some(if held { "check" } else { "hide" }),
            colour: if free { T::MUTED } else { T::DIM },
            tip: if held { "update all takes this game again" } else { "update all leaves this game's dlss files as they are" },
            key: Some(&format!("hold|{folder}")),
            ..Default::default()
        });
        if hh.clicked && free {
            let g = g.clone();
            rt.ctl(move |c, v, b| c.dlss_toggle_hold(v, b, &g));
        }
    }
    if r.restorable && !is_job {
        let (hh, _) = kit.link(bx + px(4.0), by + px(72.0), &t!("btn.restore"), Link {
            glyph: Some("back"),
            colour: if free { T::MUTED } else { T::DIM },
            tip: "puts the game's own files back",
            key: Some(&format!("restore|{folder}")),
            ..Default::default()
        });
        if hh.clicked && free {
            let g = g.clone();
            rt.ctl(move |c, v, _b| {
                c.dlss_restore(v, &g);
                Ok(())
            });
        }
    }
    kit.line(pad + px(16.0), top + h, width - pad, top + h, T::LINE);
    (top + h + px(10.0), waiting)
}

#[allow(clippy::too_many_arguments)]
fn entry_line(kit: &mut Kit, e: &Entry, new: &J, x: f32, y: f32, room: f32, dim: bool, copies: usize) {
    let f = T::mono(9.0, false);
    kit.text(x, y, short(&e.family), if dim { T::DIM } else { T::MUTED }, 9.0, false, "w", None);
    let mut vx = x + T::width("ray reconstruction", f) + px(22.0);
    let mut parts: Vec<(String, Rgb)> = vec![];
    if e.state == MISSING {
        // gone from where the game loads it; the game's own is beside that place
        parts.push(("missing".into(), T::WARN));
        parts.push(("   restore original puts the game's own back".into(), T::DIM));
    } else {
        let ver = if e.version.is_empty() { "no version stamp".to_string() } else { e.version.clone() };
        parts.push((ver, if dim || e.version.is_empty() { T::DIM } else { T::TEXT }));
        if outdated(e, Some(new)).unwrap_or(false) {
            let nv = dget(new, "version").map(pstr).unwrap_or_default();
            parts.push((format!("  ->  {nv}"), if dim { T::DIM } else { T::AMBER }));
        }
        if e.state == UPDATED {
            if e.backup.is_some() {
                let t = if e.original.is_empty() {
                    "   game's own kept".to_string()
                } else {
                    format!("   game's own {} kept", e.original)
                };
                parts.push((t, T::DIM));
            } else {
                parts.push(("   the game's own backup is gone".into(), T::WARN));
            }
        } else if e.state == INSTALL {
            parts.push(("   set by the dlss 5 install".into(), T::DIM));
        }
        if copies > 1 {
            parts.push((format!("   {copies} copies"), T::DIM));
        }
    }
    for (text, colour) in parts {
        let left = x + room - vx;
        if left <= px(20.0) {
            break;
        }
        let text = T::fit(&text, f, left);
        kit.text(vx, y, &text, colour, 9.0, false, "w", None);
        vx += T::width(&text, f);
    }
}
